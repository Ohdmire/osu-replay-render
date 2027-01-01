//! Beatmap storyboard layer (`--storyboard`): renders the map's storyboard
//! (difficulty `.osu` `[Events]` merged with the set's shared `.osb`, the
//! osu! stable semantics) through the `osu-storyboard-render` library.
//!
//! The storyboard is composited into two offscreen Rgba8Unorm textures —
//! below (Background/Fail/Pass/Foreground, lazer underlay) and above
//! (Overlay proxy only) the playfield — and GPU-copied every frame
//! into full-frame atlas slots (`Region::Storyboard` /
//! `Region::StoryboardForeground`). The scene blits those slots as
//! premultiplied coverage so additive sprites add light onto the
//! background instead of replacing it. No readback, no extra scene passes.
//!
//! Background replacement (lazer `Storyboard.ReplacesBackground` +
//! `Player.storyboardReplacesBackground`): when the storyboard's
//! Background layer contains an element referencing the beatmap's own
//! background file, the host must NOT draw `Region::Background` — the
//! storyboard draws that image itself. See [`ParsedStoryboard::replaces_background`].
//!
//! Storyboard video (lazer `StoryboardVideo` / `DrawableStoryboardVideo`):
//! the first `Video,offset,"file"` element renders in the dedicated Video
//! layer (behind the Background layer), centred, cover-filling the screen,
//! fading in 500ms from its start time and out 500ms before its end.
//! Frames arrive either from an ffmpeg rawvideo pipe (desktop CLI) or a
//! JNI mailbox fed by Kotlin's MediaCodec (Android) — both land in a
//! single wgpu texture updated in place (`write_texture`).

use crate::draw::{Atlas, Region};
use osu_storyboard_render::osb::model::Layer;
use osu_storyboard_render::osb::timeline::{CompiledStoryboard, FailState, TriggerEvent, TriggerKind};
use osu_storyboard_render::render::renderer::{
    build_draws_filtered, prefetch_textures as sb_prefetch_textures,
    prefetch_textures_cancellable as sb_prefetch_textures_cancellable, Draw, GpuInstance,
    Renderer as SbRenderer,
};
use osu_storyboard_render::render::texture::Assets as SbAssets;
#[cfg(not(target_os = "android"))]
use std::io::Read;
use std::path::PathBuf;

/// 素材集(磁盘 / 内存 / 回调字节)。re-export 供零拷贝宿主构建
/// [`SbAssets::resolver`] 入参而无需直接依赖 osu-storyboard-render。
pub use osu_storyboard_render::render::texture::Assets;

/// storyboard 贴图的 GPU 内存预算(解码后 RGBA 字节)。视频式逐帧动画的
/// storyboard 可引用上千张独立贴图,超出预算按 LRU 淘汰,下次用到重传;
/// 被淘汰贴图集中回归的一帧会整批重新上线,预算越大越不容易触发,
/// 可用 `SB_GPU_MB` 环境变量(MB,0 = 不限)按机器显存放大换流畅。
#[cfg(not(target_os = "android"))]
const GPU_BUDGET: usize = 512 << 20;
#[cfg(target_os = "android")]
const GPU_BUDGET: usize = 256 << 20;
/// CPU 解码缓存预算(字节);同上,超限随机淘汰换重解码。
#[cfg(not(target_os = "android"))]
const CACHE_BUDGET: usize = 384 << 20;
#[cfg(target_os = "android")]
const CACHE_BUDGET: usize = 192 << 20;

/// 每路视频在精灵渲染器里的独立纹理键。
fn video_texture_key(index: usize) -> String {
    format!("\0sb-video:{index}")
}

/// 谱面视频元素（对齐 lazer `StoryboardVideo`：支持多条视频同时/分段播放）。
#[derive(Clone, Debug)]
pub struct VideoInfo {
    /// 对应 `CompiledStoryboard::compiled_videos` 的下标。
    pub compiled_index: usize,
    pub path: PathBuf,
    /// `Video,offset,"file"` 的 offset(map 毫秒)。
    pub start_ms: f64,
    /// 视频时长(毫秒);0 = 未知(无结尾淡出)。
    pub duration_ms: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// 色彩矩阵(bt601/bt709/bt2020,ffprobe color_space;未知按 bt601)。
    /// NV12 管道在 GPU 转换时用,须与 ffmpeg 转 RGBA 时的矩阵一致。
    pub color_matrix: ColorMatrix,
    /// 是否 full range(ffprobe color_range=pc);默认 limited(tv)。
    pub full_range: bool,
}

/// YUV→RGB 色彩矩阵(视频流元数据)。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    #[default]
    Bt601,
    Bt709,
    Bt2020,
}

impl ColorMatrix {
    /// (Kr, Kb) 系数。
    fn kr_kb(self) -> (f32, f32) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
        }
    }
}

/// Parsed storyboard, GPU-independent: built before the renderer exists so
/// `build_atlas` can reserve the composite slots.
pub struct ParsedStoryboard {
    compiled: CompiledStoryboard,
    assets: SbAssets,
    foreground: bool,
    replaces_background: bool,
    videos: Vec<VideoInfo>,
    /// SB 声音采样(lazer StoryboardSampleInfo:时刻 + 路径 + 音量),
    /// 宿主按播放头跨过触发(tutorial 的语音讲解即此)。
    pub samples: Vec<osu_parse::storyboard::model::Sample>,
    /// lazer `DrawableStoryboard` 的宽屏判定特例:故事板只有视频元素时
    /// 即使谱面 `WidescreenStoryboard: 0` 也按 16:9 容器布局(老图常见,
    /// 视频独占故事板)。视口若按 4:3 处理,视频会被放得更大、裁掉更多,
    /// 看起来像异常拉伸。
    video_only: bool,
    /// `[General] UseSkinSprites`.
    use_skin_sprites: bool,
}

/// 在目录里大小写不敏感地找文件名(视频/素材常与声明大小写不符)。
fn resolve_file(dir: &std::path::Path, name: &str) -> Option<PathBuf> {
    let norm = osu_parse::clean_filename(name);
    let direct = dir.join(&norm);
    if direct.is_file() {
        return Some(direct);
    }
    let lower = norm.to_lowercase();
    if lower.contains('/') {
        let mut cur = dir.to_path_buf();
        for seg in lower.split('/').filter(|s| !s.is_empty()) {
            let next = std::fs::read_dir(&cur)
                .ok()?
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .find(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_lowercase() == seg)
                })?;
            cur = next;
        }
        return cur.is_file().then_some(cur);
    }
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_lowercase() == lower)
                .unwrap_or(false)
        })
}

/// ffprobe 视频流参数：使用 `-of default=noprint_wrappers=1` 输出 `key=value`，
/// 避免 `-of csv=p=0` 忽略 `-show_entries` 列序导致的字段错位。
/// `ffprobe` 为宿主注入的完整路径(danser 发行包/手动路径场景 PATH 里
/// 没有),None 时退回 PATH。
#[cfg(not(target_os = "android"))]
fn probe_video(info: &mut VideoInfo, ffprobe: Option<&std::path::Path>) {
    let bin = ffprobe.unwrap_or_else(|| std::path::Path::new("ffprobe"));
    let mut cmd = std::process::Command::new(bin);
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,avg_frame_rate,r_frame_rate,duration,color_space,color_range:stream_side_data=rotation:format=duration",
        "-of",
        "default=noprint_wrappers=1",
    ])
    .arg(&info.path);
    // 后台宿主(壁纸)不起控制台窗口;其余平台/场景无副作用
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(out) = cmd.output() else { return };
    if !out.status.success() {
        return;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_ffprobe_kv(&stdout, info);
}

#[cfg(not(target_os = "android"))]
fn parse_ffprobe_kv(output: &str, info: &mut VideoInfo) {
    let parse_rate = |r: &str| match r.split_once('/') {
        Some((a, b)) => match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            (Ok(num), Ok(den)) if den > 0.0 => num / den,
            _ => 0.0,
        },
        None => r.trim().parse::<f64>().unwrap_or(0.0),
    };

    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut avg_fps: Option<f64> = None;
    let mut base_fps: Option<f64> = None;
    let mut duration_s: Option<f64> = None;
    let mut color_space: Option<&str> = None;
    let mut color_range: Option<&str> = None;
    let mut rotation: Option<f32> = None;

    for raw in output.lines() {
        let Some((key, val)) = raw.split_once('=') else { continue };
        let key = key.trim();
        let val = val.trim();
        if val.is_empty() || val.eq_ignore_ascii_case("N/A") {
            continue;
        }
        match key {
            "width" => {
                if width.is_none() {
                    width = val.parse().ok();
                }
            }
            "height" => {
                if height.is_none() {
                    height = val.parse().ok();
                }
            }
            "avg_frame_rate" => {
                if avg_fps.is_none() {
                    avg_fps = Some(parse_rate(val));
                }
            }
            "r_frame_rate" => {
                if base_fps.is_none() {
                    base_fps = Some(parse_rate(val));
                }
            }
            "duration" => {
                if duration_s.is_none() {
                    duration_s = val.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
                }
            }
            "color_space" => {
                if color_space.is_none() {
                    color_space = Some(val);
                }
            }
            "color_range" => {
                if color_range.is_none() {
                    color_range = Some(val);
                }
            }
            "rotation" => {
                if rotation.is_none() {
                    rotation = val.parse::<f32>().ok().filter(|v| v.is_finite());
                }
            }
            _ => {}
        }
    }

    if let (Some(w), Some(h)) = (width, height) {
        info.width = w;
        info.height = h;
    }
    // avg_frame_rate 可能为假(无 nb_frames 的容器按 1000fps 报,如
    // MEMORIA 的 fz.flv):≥240fps 或 0 时回退 r_frame_rate,再不可信给 25。
    if avg_fps.is_some() || base_fps.is_some() {
        info.fps = avg_fps
            .filter(|v| (1.0..=240.0).contains(v))
            .or_else(|| base_fps.filter(|v| (1.0..=240.0).contains(v)))
            .unwrap_or(25.0);
    }
    // 显示矩阵旋转(手机拍摄视频):ffmpeg rawvideo 输出的帧已按元数据
    // 转置,而 stream width/height 是编码方向尺寸 —— ±90°/±270° 时必须
    // 交换宽高,否则帧按错误尺寸上传纹理,画面错乱变形。
    if let Some(rot) = rotation {
        if (rot.round() as i32).rem_euclid(180) == 90 {
            std::mem::swap(&mut info.width, &mut info.height);
        }
    }
    // 色彩元数据(NV12 GPU 转换用):未知/缺失按 bt601 limited,与
    // ffmpeg swscale 对无标记流的默认一致。
    if let Some(cs) = color_space {
        info.color_matrix = match cs {
            "bt709" => ColorMatrix::Bt709,
            "bt2020nc" | "bt2020c" => ColorMatrix::Bt2020,
            _ => ColorMatrix::Bt601,
        };
    }
    if let Some(cr) = color_range {
        info.full_range = match cr {
            "pc" => true,
            "tv" => false,
            _ => info.full_range,
        };
    }
    if let Some(s) = duration_s {
        info.duration_ms = s * 1000.0;
    }
}

/// Parses the beatmap's storyboard (no GPU state). `None` when the map has
/// none (no Events elements besides the old-style background row, which
/// the host already draws as `Region::Background`). `beatmap_background`
/// is the `[Events]` background filename parsed with the beatmap.
pub fn parse_beatmap(
    map_path: &std::path::Path,
    beatmap_background: Option<&str>,
) -> Option<ParsedStoryboard> {
    parse_beatmap_bins(map_path, beatmap_background, None)
}

/// [`parse_beatmap`] + ffprobe 注入:宿主解析出的 ffprobe 完整路径
/// (danser 发行包、设置页手动路径等 PATH 之外的来源);None 时退回
/// PATH 查找。ffmpeg 的注入见 [`StoryboardLayer::set_video_bins`]。
pub fn parse_beatmap_bins(
    map_path: &std::path::Path,
    beatmap_background: Option<&str>,
    ffprobe: Option<&std::path::Path>,
) -> Option<ParsedStoryboard> {
    let loaded = osu_storyboard_render::loader::load_beatmap(map_path, true)?;
    let root = loaded.root.clone();
    let story = loaded.story;

    // 解析全部视频元素（对齐 lazer `Video` 层多元素），桌面侧顺手 ffprobe
    // 尺寸/帧率/时长（Android 由 Kotlin MediaExtractor 上报）。
    let mut videos = Vec::new();
    for (compiled_index, v) in story.videos.iter().enumerate() {
        match resolve_file(&root, &v.path) {
            Some(path) => videos.push(VideoInfo {
                compiled_index,
                path,
                start_ms: v.start_time,
                duration_ms: 0.0,
                width: 0,
                height: 0,
                fps: 0.0,
                color_matrix: ColorMatrix::default(),
                full_range: false,
            }),
            None => {
                eprintln!("storyboard: 视频文件未找到: {} (map root: {:?})", v.path, root);
            }
        }
    }
    finish_storyboard(story, videos, beatmap_background, ffprobe, SbAssets::disk(&root))
}

/// 零拷贝宿主(osu!lazer 内容寻址库):谱面文本与素材路径由宿主回调
/// 提供,渲染端不要求谱面目录真实存在、也不做任何复制。
///
/// - `osu_text` / `osb_text`:难度 `.osu` 与谱组共享 `.osb` 的内容;
/// - `resolve_path`:storyboard 相对文件名 → 实际文件路径(视频解码用,
///   大小写不敏感匹配由宿主负责);
/// - `assets`:宿主构建的素材集(通常 [`SbAssets::resolver`] 字节回调)。
pub fn parse_beatmap_sourced(
    osu_text: &str,
    osb_text: Option<&str>,
    beatmap_background: Option<&str>,
    resolve_path: &dyn Fn(&str) -> Option<PathBuf>,
    ffprobe: Option<&std::path::Path>,
    assets: SbAssets,
) -> Option<ParsedStoryboard> {
    let story = osu_storyboard_render::loader::load_from_texts(osu_text, osb_text, true)?;
    let mut videos = Vec::new();
    for (compiled_index, v) in story.videos.iter().enumerate() {
        match resolve_file_name(resolve_path, &v.path) {
            Some(path) => videos.push(VideoInfo {
                compiled_index,
                path,
                start_ms: v.start_time,
                duration_ms: 0.0,
                width: 0,
                height: 0,
                fps: 0.0,
                color_matrix: ColorMatrix::default(),
                full_range: false,
            }),
            None => {
                eprintln!("storyboard: 视频文件未解析到: {}", v.path);
            }
        }
    }
    finish_storyboard(story, videos, beatmap_background, ffprobe, assets)
}

/// 视频文件名经宿主回调解析(原样;失败回退去掉目录部分再试)。
fn resolve_file_name(resolve: &dyn Fn(&str) -> Option<PathBuf>, name: &str) -> Option<PathBuf> {
    let norm = osu_parse::clean_filename(name);
    resolve(&norm)
        .or_else(|| resolve(name))
        .or_else(|| norm.rsplit('/').next().and_then(|base| resolve(base)))
}

/// 两个解析入口的共享装配:视频探测、接管型背景剔除、背景抑制判定、
/// 时间轴编译与素材缓存预算。
fn finish_storyboard(
    mut story: osu_parse::storyboard::model::Storyboard,
    mut videos: Vec<VideoInfo>,
    beatmap_background: Option<&str>,
    ffprobe: Option<&std::path::Path>,
    mut assets: SbAssets,
) -> Option<ParsedStoryboard> {
    #[cfg(not(target_os = "android"))]
    {
        // 多条 Video 行可能复用同一视频文件，按路径缓存 ffprobe 结果避免重复启动进程。
        let mut probe_cache: std::collections::HashMap<PathBuf, (u32, u32, f64, f64, ColorMatrix, bool)> =
            std::collections::HashMap::new();
        for v in &mut videos {
            if let Some(&(w, h, fps, dur, matrix, full)) = probe_cache.get(&v.path) {
                v.width = w;
                v.height = h;
                v.fps = fps;
                v.duration_ms = dur;
                v.color_matrix = matrix;
                v.full_range = full;
                continue;
            }
            probe_video(v, ffprobe);
            probe_cache.insert(
                v.path.clone(),
                (v.width, v.height, v.fps, v.duration_ms, v.color_matrix, v.full_range),
            );
            if v.width == 0 || v.height == 0 {
                // probe 失败将导致 pump_video 永不解码(width 门槛),必须
                // 留下诊断线索(常见原因:ffprobe 不在 PATH/注入目录)。
                eprintln!(
                    "storyboard: ffprobe 视频参数探测失败({:?}),该视频禁用;ffprobe bin = {:?}",
                    v.path,
                    ffprobe.unwrap_or_else(|| std::path::Path::new("ffprobe"))
                );
            }
        }
    }

    // 背景抑制(lazer `Storyboard.ReplacesBackground`):Background 层存在
    // 引用谱面背景文件的元素。旧版背景行已被 loader 剔除(lazer 的解码器
    // 同样不把它算作 storyboard 元素),因此这里比较的是 .osb/手写精灵。
    //
    // 注意:不得先剔除"裸背景副本"(无命令、Background 层、引用背景文件
    // 的精灵,如 world.execute(me);)再判定——判定必须基于完整元素表,
    // 否则 replaces_background 恒 false,宿主错误地画出自己的背景。
    // 该精灵按 lazer 语义保留:由故事板自己绘制这张背景(随故事板暗度
    // 衰减),宿主背景层因 replaces_background=true 隐藏,不存在双重绘制。
    let replaces_background = beatmap_background
        .map(|bg| {
            let bg = osu_storyboard_render::render::texture::normalize_path(bg).to_lowercase();
            story.elements.iter().any(|e| {
                e.sprite().layer == Layer::Background
                    && osu_storyboard_render::render::texture::normalize_path(&e.sprite().path)
                        .to_lowercase()
                        == bg
            })
        })
        .unwrap_or(false);

    // lazer `Player.createOverlayComponents` 只把 Overlay 代理到物件上方。
    // Foreground 留在 underlay，和 Background/Fail/Pass 一起画在游玩区后面。
    let foreground = story.elements.iter().any(|e| e.sprite().layer == Layer::Overlay);
    // lazer onlyHasVideoElements:背景行已被 loader 剔除、接管型背景裸
    // 精灵已在上面剔除,剩下的元素为空且带视频 = 只有视频的故事板。
    let video_only = story.elements.is_empty() && !story.videos.is_empty();
    let compiled_samples = story.samples.clone();
    let use_skin_sprites = story.use_skin_sprites;
    let compiled = CompiledStoryboard::compile(story);
    // CPU 解码缓存预算:SB_CACHE_MB 环境变量覆盖(嵌入式/壁纸宿主可调低
    // 换内存;缺省与独立渲染器一致)。视频式逐帧动画的 storyboard 可引用
    // 上千张贴图,预算只是上限,用到才占。
    let budget = std::env::var("SB_CACHE_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|mb| mb.saturating_mul(1024 * 1024))
        .unwrap_or(CACHE_BUDGET);
    assets.set_cache_budget(budget);
    Some(ParsedStoryboard {
            samples: compiled_samples,
            compiled,
            assets,
            foreground,
            replaces_background,
            videos,
            video_only,
            use_skin_sprites,
        })
}

impl ParsedStoryboard {
    /// Whether the storyboard has any drawable sprites or videos (as opposed to
    /// sample-only storyboards that only carry audio events).
    pub fn has_visuals(&self) -> bool {
        !self.compiled.elements.is_empty() || !self.videos.is_empty()
    }

    /// Whether the storyboard uses Foreground/Overlay layers (drives the
    /// `Region::StoryboardForeground` atlas slot and the scene's above-
    /// playfield draw).
    pub fn has_foreground(&self) -> bool {
        self.foreground
    }

    pub fn use_skin_sprites(&self) -> bool {
        self.use_skin_sprites
    }

    /// Skin images for `UseSkinSprites`. Ignored when the flag is off.
    pub fn set_skin_files(&mut self, files: std::collections::HashMap<String, std::path::PathBuf>) {
        if self.use_skin_sprites {
            self.assets.set_skin_files(files);
        }
    }

    /// Whether the host must hide `Region::Background` while this
    /// storyboard renders (lazer `storyboardReplacesBackground`).
    pub fn replaces_background(&self) -> bool {
        self.replaces_background
    }

    /// All resolved storyboard videos in declaration order.
    pub fn videos(&self) -> &[VideoInfo] {
        &self.videos
    }

    /// Builds the GPU layer on the host's device/queue. `width`/`height`
    /// must match the reserved atlas slots.
    pub fn into_layer(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
    ) -> StoryboardLayer {
        let mut sb = SbRenderer::new(device, queue);
        // GPU 预算环境覆盖(SB_GPU_MB,MB;0 = 不限):淘汰触发的整批
        // 重上线是"卡一下再顺畅"的来源,显存富余的宿主应放大预算。
        let gpu_budget = std::env::var("SB_GPU_MB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .map(|mb| if mb == 0 { usize::MAX } else { mb.saturating_mul(1024 * 1024) })
            .unwrap_or(GPU_BUDGET);
        sb.set_gpu_budget(gpu_budget);
        let videos = self
            .videos
            .into_iter()
            .enumerate()
            .map(|(idx, info)| VideoState {
                info,
                texture_key: video_texture_key(idx),
                source: None,
                finished: false,
                frame_pts: f64::NEG_INFINITY,
                spawn_attempts: 0,
                #[cfg(not(target_os = "android"))]
                last_frame: None,
                #[cfg(not(target_os = "android"))]
                last_frame_nv12: false,
                #[cfg(not(target_os = "android"))]
                retry_from_ms: None,
                #[cfg(not(target_os = "android"))]
                hwaccel_failed: false,
                #[cfg(not(target_os = "android"))]
                nv12_conv: None,
            })
            .collect();
        let replaces_bg = self.replaces_background;
        StoryboardLayer {
            compiled: self.compiled,
            dim: 1.0,
            assets: self.assets,
            sb,
            foreground: self.foreground,
            width,
            height,
            videos,
            ffmpeg_bin: None,
            video_only: self.video_only,
            replaces_bg,
            elements_enabled: true,
            passing: true,
            video_enabled: true,
            video_hwaccel: VideoHwaccel::Auto,
            video_upscale_on: false,
            video_sync: false,
            #[cfg(not(target_os = "android"))]
            device: device.clone(),
            #[cfg(not(target_os = "android"))]
            queue: queue.clone(),
        }
    }
}

/// 视频解码硬件加速方式(`--video-hwaccel`):给解码 ffmpeg 在 `-i`
/// 前加 `-hwaccel` 参数。帧仍经 rawvideo RGBA 管道回内存(硬解省的是
/// 解码 CPU,不是搬运);硬解起不来/无首帧时自动回退 CPU 解码。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoHwaccel {
    /// 按平台选:Linux→vaapi(需 /dev/dri/renderD128)、Windows→d3d11va、
    /// macOS→videotoolbox、其他→off。
    #[default]
    Auto,
    /// 不加参数,纯 CPU 解码(旧行为)。
    Off,
    Vaapi,
    D3d11va,
    VideoToolbox,
    Cuda,
}

impl VideoHwaccel {
    /// 解析 CLI/config 字符串(auto|off|vaapi|d3d11va|videotoolbox|cuda)。
    pub fn parse(v: &str) -> Option<Self> {
        match v {
            "auto" => Some(Self::Auto),
            "off" => Some(Self::Off),
            "vaapi" => Some(Self::Vaapi),
            "d3d11va" => Some(Self::D3d11va),
            "videotoolbox" => Some(Self::VideoToolbox),
            "cuda" => Some(Self::Cuda),
            _ => None,
        }
    }

    /// 落到具体的 ffmpeg `-hwaccel` 值;None = 不加参数(CPU 解码)。
    /// Auto 在 Linux 上要求 render 节点存在,否则直接 CPU,不浪费一次
    /// 失败重试;显式指定的方式则照传,失败走回退链。
    fn resolve(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Vaapi => Some("vaapi"),
            Self::D3d11va => Some("d3d11va"),
            Self::VideoToolbox => Some("videotoolbox"),
            Self::Cuda => Some("cuda"),
            Self::Auto => {
                #[cfg(target_os = "linux")]
                {
                    if std::path::Path::new("/dev/dri/renderD128").exists() {
                        Some("vaapi")
                    } else {
                        None
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    Some("d3d11va")
                }
                #[cfg(target_os = "macos")]
                {
                    Some("videotoolbox")
                }
                #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
                {
                    None
                }
            }
        }
    }
}

/// 桌面视频源:ffmpeg rawvideo(RGBA)管道 + 独立读帧线程。
///
/// 读帧在后台线程进行,整帧经有界通道交付(通道满 → 读线程阻塞,
/// ffmpeg 的 stdout 缓冲随之填满、解码自然限速);泵端只做非阻塞
/// `try_recv` —— ffmpeg 冷启动(百 MB 级静态 exe 首次执行的 Defender
/// 扫描 + 冷页载入)出首帧可达数秒到数十秒,若在事件循环里同步等,
/// 整个壁纸会冻住而音乐照播(音频在独立线程),解冻后管道还会因
/// "落后超阈值"被按当前时刻 `-ss` 重起,从未显示过的视频开头被
/// 整体跳过(首播裁头)。
#[cfg(not(target_os = "android"))]
struct VideoPipe {
    /// None = 测试伪造的管道(无真实进程)。
    child: Option<std::process::Child>,
    /// 读帧线程 → 泵:整帧 RGBA;`None` = EOF/读错误(终结标记,FIFO)。
    frames: std::sync::mpsc::Receiver<Option<Vec<u8>>>,
    /// 下一帧的 map 时间(ms)。
    next_pts_ms: f64,
    step_ms: f64,
    /// 管道 spawn 时刻(启动超时判据)。
    spawned_at: std::time::Instant,
    /// 首帧产出时刻 = 解码真正开始。落后重起(respawn)的宽限从这起算,
    /// 而非 spawn:首帧还在路上的冷启动等待不算"落后",不能据此重起。
    first_frame_at: Option<std::time::Instant>,
    /// 最近一次取到帧的 map 时间(ms)。
    last_pts_ms: f64,
    /// 本管道是否带了 `-hwaccel` 参数(首帧前失败时据此回退 CPU)。
    hwaccel: bool,
    /// 管道像素格式:true = NV12(桌面默认,帧字节 w*h*3/2),
    /// false = RGBA(超分开启时,走库内 write_frame 超分链)。
    nv12: bool,
    /// 回收已替换的帧缓冲，避免读帧线程每帧重新分配多 MB Vec。
    recycle_tx: std::sync::mpsc::SyncSender<Vec<u8>>,
}

/// NV12 一帧字节数:Y 平面 w*h + UV 平面 ceil(w/2)*ceil(h/2)*2。
fn nv12_frame_len(w: u32, h: u32) -> usize {
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    (w * h + cw * ch * 2) as usize
}

/// 计算实际传递给 ffmpeg `-ss` 的 seek 秒数与对应的首帧 map PTS(ms)。
/// 仅当 `seek_s > 0.01` 时才附带 `-ss`，未跳过时 `next_pts_ms` 保持在 `start_ms`。
fn initial_video_seek_and_pts(start_ms: f64, from_map_ms: f64) -> (f64, f64) {
    let raw_seek_s = ((from_map_ms - start_ms).max(0.0) / 1000.0).max(0.0);
    let actual_seek_s = if raw_seek_s > 0.01 { raw_seek_s } else { 0.0 };
    let next_pts_ms = start_ms + actual_seek_s * 1000.0;
    (actual_seek_s, next_pts_ms)
}

/// 读帧线程通道容量:解码追帧(快进补播)时限制在途帧的内存
/// (720p RGBA ≈ 3.7MB/帧),读满即背压。
#[cfg(not(target_os = "android"))]
const VIDEO_FRAME_QUEUE: usize = 6;

#[cfg(not(target_os = "android"))]
impl VideoPipe {
    /// `ffmpeg` 为宿主注入的完整路径;None 时退回 PATH。
    fn spawn(
        info: &VideoInfo,
        from_map_ms: f64,
        ffmpeg: Option<&std::path::Path>,
        hwaccel: VideoHwaccel,
        nv12: bool,
    ) -> Option<VideoPipe> {
        let bin = ffmpeg.unwrap_or_else(|| std::path::Path::new("ffmpeg"));
        let fps = if info.fps > 0.0 { info.fps } else { 30.0 };
        let (actual_seek_s, next_pts_ms) = initial_video_seek_and_pts(info.start_ms, from_map_ms);
        let mut cmd = std::process::Command::new(bin);
        cmd.args(["-v", "error", "-nostdin"]).stdout(std::process::Stdio::piped());
        // 硬解参数必须在 -i 前;-ss 同为输入选项,共存不影响快速 seek。
        // 只加 -hwaccel 时 ffmpeg 自动 hwdownload;NV12 是硬解原生格式,
        // hwdownload 后零转换直达管道。
        let hw = hwaccel.resolve();
        if let Some(hw) = hw {
            cmd.args(["-hwaccel", hw]);
            if hw == "vaapi" && std::path::Path::new("/dev/dri/renderD128").exists() {
                cmd.args(["-hwaccel_device", "/dev/dri/renderD128"]);
            }
        }
        if actual_seek_s > 0.0 {
            cmd.arg("-ss").arg(format!("{actual_seek_s:.3}"));
        }
        // -i 必不可少:裸路径会被 ffmpeg 当作输出文件,因"没有输入流"
        // 立即退出,管道一个字节都读不到(stderr 已丢弃,完全静默)。
        // 输出侧强制 CFR 与 `-r fps` 对齐 `step_ms = 1000 / fps`，消除 VFR 漂移。
        cmd.arg("-i")
            .arg(&info.path)
            .args(["-fps_mode", "cfr", "-r"])
            .arg(format!("{fps:.6}"))
            .args(["-f", "rawvideo", "-pix_fmt", if nv12 { "nv12" } else { "rgba" }, "-"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // 后台宿主(壁纸)不起控制台窗口;其余平台/场景无副作用
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                // spawn 失败会被当成"视频已耗尽"静默跳过,必须留诊断
                // (常见原因:ffmpeg 不在 PATH/注入路径)。
                eprintln!(
                    "storyboard: 视频解码管道启动失败({:?}): {error}",
                    info.path
                );
                return None;
            }
        };
        let stdout = child.stdout.take()?;
        let frame_len = if nv12 {
            nv12_frame_len(info.width, info.height)
        } else {
            (info.width * info.height * 4) as usize
        };
        let (recycle_tx, recycle_rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE + 2);
        let frames = Self::spawn_frame_reader(stdout, frame_len, recycle_rx);
        let step_ms = 1000.0 / fps;
        log::info!("[video-probe] spawn: -ss {actual_seek_s:.3}s next_pts={next_pts_ms:.0}ms step={step_ms:.1}ms");
        Some(VideoPipe {
            child: Some(child),
            frames,
            next_pts_ms,
            step_ms,
            spawned_at: std::time::Instant::now(),
            first_frame_at: None,
            last_pts_ms: f64::NEG_INFINITY,
            hwaccel: hw.is_some(),
            nv12,
            recycle_tx,
        })
    }

    /// 读帧线程:整帧读满即投递;EOF/错误投递 `None` 终结。接收端
    /// (VideoPipe)被丢弃时 send 失败,线程随管道关闭自然退出。
    fn spawn_frame_reader(
        mut stdout: std::process::ChildStdout,
        frame_len: usize,
        recycle_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    ) -> std::sync::mpsc::Receiver<Option<Vec<u8>>> {
        let (tx, rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE);
        std::thread::spawn(move || {
            let take_buf = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| {
                rx.try_recv()
                    .ok()
                    .filter(|b| b.len() == frame_len)
                    .unwrap_or_else(|| vec![0u8; frame_len])
            };
            let mut buf = take_buf(&recycle_rx);
            let mut off = 0;
            loop {
                match stdout.read(&mut buf[off..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        off += n;
                        if off == buf.len() {
                            let next = take_buf(&recycle_rx);
                            let frame = std::mem::replace(&mut buf, next);
                            if tx.send(Some(frame)).is_err() {
                                return; // 接收端已丢弃
                            }
                            off = 0;
                        }
                    }
                }
            }
            let _ = tx.send(None);
        });
        rx
    }

    /// 落后重起判定(纯决策,便于测试):解码未开始(无首帧)→ 永不
    /// 重起 —— 首帧在路上的冷启动等待不是落后,按当前时刻 `-ss` 重起
    /// 会裁掉从未显示过的开头。解码已在跑(出过帧)且落后超阈值、距
    /// 首帧超宽限 → 重起(慢于实时的解码/大前跳 seek:同步优先于完整,
    /// 壁纸语义)。宽限同样自首帧起算:`-ss` 落点关键帧可能在目标前
    /// 数秒(大 GOP,如 Button 的首个 19.8s),补帧期(4 帧/拍,远快于
    /// 实时)不算落后,否则会反复重起在同一关键帧。
    fn needs_respawn(&self, t: f64) -> bool {
        let Some(first) = self.first_frame_at else { return false };
        t - self.next_pts_ms > StoryboardLayer::RESPAWN_BEHIND_MS
            && first.elapsed() > StoryboardLayer::RESPAWN_GRACE
    }

    /// 启动超时:spawn 后这么久仍未出首帧 = 进程被挂起/AV 拦截一类,
    /// 按启动失败处理(原 seek 目标重试,不裁开头)。
    fn startup_timed_out(&self) -> bool {
        self.first_frame_at.is_none() && self.spawned_at.elapsed() > StoryboardLayer::VIDEO_STARTUP_TIMEOUT
    }

    /// 测试用假管道:不启动 ffmpeg,帧由测试经返回的 sender 投递。
    /// `spawned_at`/`first_frame_at` 由测试按场景预置。
    #[cfg(test)]
    fn fake(
        next_pts_ms: f64,
        step_ms: f64,
        spawned_at: std::time::Instant,
        first_frame_at: Option<std::time::Instant>,
    ) -> (Self, std::sync::mpsc::SyncSender<Option<Vec<u8>>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE);
        let (recycle_tx, _recycle_rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE + 2);
        (
            VideoPipe {
                child: None,
                frames: rx,
                next_pts_ms,
                step_ms,
                spawned_at,
                first_frame_at,
                last_pts_ms: f64::NEG_INFINITY,
                hwaccel: false,
                nv12: false,
                recycle_tx,
            },
            tx,
        )
    }

    #[cfg(test)]
    fn fake_with_recycle(
        next_pts_ms: f64,
        step_ms: f64,
    ) -> (
        Self,
        std::sync::mpsc::SyncSender<Option<Vec<u8>>>,
        std::sync::mpsc::Receiver<Vec<u8>>,
    ) {
        let (tx, rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE);
        let (recycle_tx, recycle_rx) = std::sync::mpsc::sync_channel(VIDEO_FRAME_QUEUE + 2);
        (
            VideoPipe {
                child: None,
                frames: rx,
                next_pts_ms,
                step_ms,
                spawned_at: std::time::Instant::now(),
                first_frame_at: None,
                last_pts_ms: f64::NEG_INFINITY,
                hwaccel: false,
                nv12: false,
                recycle_tx,
            },
            tx,
            recycle_rx,
        )
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for VideoPipe {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // 读帧线程持有 stdout:子进程被杀 → 管道断开 → read 返回 → 线程退出
    }
}

/// 视频运行时:源(管道或 Android 邮箱投递的帧)+ 状态。
struct VideoState {
    info: VideoInfo,
    /// 在 `SbRenderer` 中独立的纹理键（避免多路视频互相覆盖）。
    texture_key: String,
    /// 桌面:ffmpeg 管道(Android 编译期排除)。None = 尚未启动。
    #[cfg(not(target_os = "android"))]
    source: Option<VideoPipe>,
    /// Android:Kotlin MediaCodec 经 JNI 投递的最新帧(w, h, rgba)。
    #[cfg(target_os = "android")]
    source: Option<(u32, u32, Vec<u8>)>,
    /// 解码器已耗尽(管道 EOF)。
    finished: bool,
    /// 当前纹理里帧的 map 时间(ms);NEG_INFINITY = 尚无帧。
    frame_pts: f64,
    /// ffmpeg 管道启动尝试数(首帧前被外部干掉时有限重试)。
    spawn_attempts: u32,
    /// 最近入纹理的帧(超分链热切时重推;Android 邮箱路径不用)。
    #[cfg(not(target_os = "android"))]
    last_frame: Option<Vec<u8>>,
    /// last_frame 是否为 NV12(false = RGBA,超分管道)。
    #[cfg(not(target_os = "android"))]
    last_frame_nv12: bool,
    /// 失败重试的保留 seek 目标(map ms):首帧前管道死亡/启动超时的
    /// 重试必须落回原目标 —— 按"当前渲染时刻"重试会把从未显示过的
    /// 开头裁掉。消费后清空。
    #[cfg(not(target_os = "android"))]
    retry_from_ms: Option<f64>,
    /// 硬解已失败过(首帧前 EOF/超时/spawn 失败):后续管道一律 CPU
    /// 解码,不再重试硬解。reset_video 不清——同机同驱动,失败结论不变。
    #[cfg(not(target_os = "android"))]
    hwaccel_failed: bool,
    /// 每路视频独立的 NV12→RGBA GPU 转换器（独立 Y/UV/输出纹理与色彩矩阵 uniform）。
    #[cfg(not(target_os = "android"))]
    nv12_conv: Option<Nv12Converter>,
}

#[cfg(not(target_os = "android"))]
impl VideoState {
    /// 非阻塞推进解码:最多 `max` 帧、直到 `t` 或管道暂空。返回
    /// (本拍取到的帧数, 是否耗尽 EOF)。时间戳按恒定帧率推进
    /// (rawvideo 无 pts),首帧到达时记 `first_frame_at`。
    fn drain(&mut self, t: f64, max: u32) -> (u32, bool) {
        self.drain_with_prestart(t, max, false)
    }

    fn drain_with_prestart(&mut self, t: f64, max: u32, allow_first_prestart: bool) -> (u32, bool) {
        let mut eof = false;
        let mut popped = 0u32;
        let Some(pipe) = self.source.as_mut() else { return (0, false) };
        while popped < max {
            let need_prestart = allow_first_prestart && self.frame_pts == f64::NEG_INFINITY && popped == 0;
            if pipe.next_pts_ms > t && !need_prestart {
                break;
            }
            match pipe.frames.try_recv() {
                Ok(Some(frame)) => {
                    pipe.first_frame_at.get_or_insert_with(std::time::Instant::now);
                    pipe.last_pts_ms = pipe.next_pts_ms;
                    pipe.next_pts_ms += pipe.step_ms;
                    self.frame_pts = pipe.last_pts_ms;
                    self.last_frame_nv12 = pipe.nv12;
                    if let Some(old) = self.last_frame.replace(frame) {
                        let _ = pipe.recycle_tx.try_send(old);
                    }
                    popped += 1;
                }
                Ok(None) => {
                    eof = true;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    eof = true;
                    break;
                }
            }
        }
        (popped, eof)
    }

    /// 离线导出同步推进解码：阻塞等待帧到达直到 `pipe.next_pts_ms > t` 或管道结束/超时。
    #[cfg(test)]
    fn drain_blocking(&mut self, t: f64) -> (u32, bool) {
        self.drain_blocking_with_prestart(t, false)
    }

    fn drain_blocking_with_prestart(&mut self, t: f64, allow_first_prestart: bool) -> (u32, bool) {
        let mut eof = false;
        let mut popped = 0u32;
        let Some(pipe) = self.source.as_mut() else { return (0, false) };
        loop {
            let need_prestart = allow_first_prestart && self.frame_pts == f64::NEG_INFINITY && popped == 0;
            if pipe.next_pts_ms > t && !need_prestart {
                break;
            }
            match pipe.frames.recv_timeout(StoryboardLayer::VIDEO_STARTUP_TIMEOUT) {
                Ok(Some(frame)) => {
                    pipe.first_frame_at.get_or_insert_with(std::time::Instant::now);
                    pipe.last_pts_ms = pipe.next_pts_ms;
                    pipe.next_pts_ms += pipe.step_ms;
                    self.frame_pts = pipe.last_pts_ms;
                    self.last_frame_nv12 = pipe.nv12;
                    if let Some(old) = self.last_frame.replace(frame) {
                        let _ = pipe.recycle_tx.try_send(old);
                    }
                    popped += 1;
                }
                Ok(None)
                | Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
                | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    eof = true;
                    break;
                }
            }
        }
        (popped, eof)
    }

    /// 首帧前管道死亡(EOF):丢弃管道并把原 seek 目标留给重试。返回
    /// true = 已登记重试;false = 已出过帧,应走正常耗尽(finished)。
    /// 典型症状:安全软件首次放行前拦截 ffmpeg(表现为"第二次播放才
    /// 出视频")—— 按当前时刻重试会裁开头,必须原位重试。
    fn retry_before_first_frame(&mut self) -> bool {
        if self.frame_pts != f64::NEG_INFINITY {
            return false;
        }
        if let Some(pipe) = self.source.as_ref() {
            self.retry_from_ms = Some(pipe.next_pts_ms);
        }
        self.source = None;
        true
    }

    /// 本次 spawn 实际用的硬解方式:硬解失败过就永久 CPU。
    fn effective_hwaccel(&self, want: VideoHwaccel) -> VideoHwaccel {
        if self.hwaccel_failed {
            VideoHwaccel::Off
        } else {
            want
        }
    }

    /// 首帧前失败且本管道带了硬解参数:标记硬解失败、恢复重试额度,
    /// 让下一次 spawn 走 CPU 解码。返回是否刚标记(供日志)。
    fn note_hwaccel_failure(&mut self, pipe_had_hwaccel: bool) -> bool {
        if pipe_had_hwaccel && !self.hwaccel_failed {
            self.hwaccel_failed = true;
            self.spawn_attempts = 0;
            eprintln!("storyboard: 视频硬解失败,回退 CPU 解码");
            true
        } else {
            false
        }
    }
}

/// NV12→RGBA GPU 转换器:桌面管道帧双平面上传(Y: R8, UV: Rg8),
/// compute 按色彩矩阵转成 RGBA 纹理供精灵合成采样。相比 RGBA 管道
/// 省 5/8 的管道/上传字节与 CPU 格式转换;代价是一次全帧 compute。
#[cfg(not(target_os = "android"))]
struct Nv12Converter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    size: (u32, u32),
    y_tex: Option<wgpu::Texture>,
    uv_tex: Option<wgpu::Texture>,
    out_tex: Option<wgpu::Texture>,
    bind: Option<wgpu::BindGroup>,
    registered: bool,
}

#[cfg(not(target_os = "android"))]
const NV12_WGSL: &str = r#"
struct Params {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    offset: vec4<f32>,
    size: vec2<u32>,
    _pad: vec2<u32>,
};
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var y_tex: texture_2d<f32>;
@group(0) @binding(2) var uv_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var out_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.size.x || gid.y >= params.size.y) { return; }
    let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(params.size);
    let y = textureSampleLevel(y_tex, samp, uv, 0.0).r;
    let cbcr = textureSampleLevel(uv_tex, samp, uv, 0.0).rg;
    let yuv = vec3<f32>(y, cbcr.x, cbcr.y) - params.offset.xyz;
    let rgb = vec3<f32>(
        dot(params.m0.xyz, yuv),
        dot(params.m1.xyz, yuv),
        dot(params.m2.xyz, yuv),
    );
    textureStore(out_tex, vec2<i32>(gid.xy), vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
}
"#;

#[cfg(not(target_os = "android"))]
fn pack_nv12_params(w: u32, h: u32, matrix: ColorMatrix, full_range: bool) -> [u8; 80] {
    let (kr, kb) = matrix.kr_kb();
    let kg = 1.0 - kr - kb;
    let (ys, uvs, yoff) = if full_range {
        (1.0f32, 1.0f32, 0.0f32)
    } else {
        (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0)
    };
    let rv = 2.0 * (1.0 - kr) * uvs;
    let gu = -2.0 * kb * (1.0 - kb) / kg * uvs;
    let gv = -2.0 * kr * (1.0 - kr) / kg * uvs;
    let bu = 2.0 * (1.0 - kb) * uvs;
    let mut buf = [0f32; 20];
    buf[0..3].copy_from_slice(&[ys, 0.0, rv]);
    buf[4..7].copy_from_slice(&[ys, gu, gv]);
    buf[8..11].copy_from_slice(&[ys, bu, 0.0]);
    buf[12..15].copy_from_slice(&[yoff, 0.5, 0.5]);
    let mut bytes = [0u8; 80];
    for (i, f) in buf.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
    }
    bytes[64..68].copy_from_slice(&w.to_le_bytes());
    bytes[68..72].copy_from_slice(&h.to_le_bytes());
    bytes
}

#[cfg(not(target_os = "android"))]
impl Nv12Converter {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nv12 convert"),
            source: wgpu::ShaderSource::Wgsl(NV12_WGSL.into()),
        });
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nv12 convert layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nv12 convert pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nv12 convert pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nv12 sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12 params"),
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            sampler,
            params,
            size: (0, 0),
            y_tex: None,
            uv_tex: None,
            out_tex: None,
            bind: None,
            registered: false,
        }
    }

    fn make_tex(
        device: &wgpu::Device,
        label: &str,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// 上传一帧 NV12 并转换;输出纹理新建/重建时返回其克隆供注册,
    /// 尺寸不变时返回 None(compute 原地更新,槽位已绑同一张)。
    fn convert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        frame: &[u8],
        matrix: ColorMatrix,
        full_range: bool,
    ) -> Option<wgpu::Texture> {
        if frame.len() < nv12_frame_len(w, h) {
            return None;
        }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        if self.size != (w, h) {
            self.size = (w, h);
            self.registered = false;
            self.y_tex = Some(Self::make_tex(
                device, "video nv12 y", w, h,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            ));
            self.uv_tex = Some(Self::make_tex(
                device, "video nv12 uv", cw, ch,
                wgpu::TextureFormat::Rg8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            ));
            self.out_tex = Some(Self::make_tex(
                device, "video nv12 out", w, h,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_DST,
            ));
            let y_view = self.y_tex.as_ref().unwrap().create_view(&Default::default());
            let uv_view = self.uv_tex.as_ref().unwrap().create_view(&Default::default());
            let out_view = self.out_tex.as_ref().unwrap().create_view(&Default::default());
            self.bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nv12 convert bind"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&y_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&uv_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&out_view) },
                ],
            }));
            let bytes = pack_nv12_params(w, h, matrix, full_range);
            queue.write_buffer(&self.params, 0, &bytes);
        }
        let y_len = (w * h) as usize;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.y_tex.as_ref().unwrap(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &frame[..y_len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.uv_tex.as_ref().unwrap(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &frame[y_len..y_len + (cw * ch * 2) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(cw * 2),
                rows_per_image: Some(ch),
            },
            wgpu::Extent3d { width: cw, height: ch, depth_or_array_layers: 1 },
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nv12 convert"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nv12 convert pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, self.bind.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        queue.submit([encoder.finish()]);
        if self.registered {
            None
        } else {
            self.registered = true;
            self.out_tex.clone()
        }
    }
}

/// The GPU half: the library's sprite renderer, compositing directly
/// into the host atlas slots, all on the host renderer's device/queue.
pub struct StoryboardLayer {
    compiled: CompiledStoryboard,
    /// 故事板暗度(lazer DimLevel 的 RGB 预乘):在精灵绘制时逐实例乘入,
    /// 而非合成槽位时整体乘——中间纹理会被叠加类精灵饱和钳制,先乘暗度
    /// 才能保住色调(lazer 同样乘在 Drawable 颜色上直绘帧缓冲)。
    dim: f32,
    assets: SbAssets,
    sb: SbRenderer,
    /// 是否预留了 Foreground/Overlay 上层槽位(Region::StoryboardForeground)。
    foreground: bool,
    width: u32,
    height: u32,
    videos: Vec<VideoState>,
    /// 视频解码 ffmpeg 路径(None = PATH);由宿主在首次渲染前注入。
    ffmpeg_bin: Option<PathBuf>,
    /// lazer 特例:只有视频元素的故事板按 16:9 视口布局(见
    /// ParsedStoryboard::video_only)。
    video_only: bool,
    /// lazer `storyboardReplacesBackground`:宿主不应再画 Region::Background。
    replaces_bg: bool,
    /// 元素层开关(`--storyboard`):off 时只画视频层,精灵层全部跳过。
    elements_enabled: bool,
    /// lazer `DrawableStoryboard`：`health >= 0.5` 为 Pass，否则 Fail。
    passing: bool,
    /// 视频层开关(`--video`):off 时不解码也不画视频。
    video_enabled: bool,
    /// 视频解码硬解方式(`--video-hwaccel`,默认 auto)。
    video_hwaccel: VideoHwaccel,
    /// 视频超分是否开启:开启时管道走 RGBA(库内超分链吃 RGBA),
    /// 关闭时走 NV12 + 本层 GPU 转换。
    video_upscale_on: bool,
    /// 离线导出同步解码模式：阻塞等待帧追上当前渲染时刻 `t`。
    video_sync: bool,
    /// 转换器用的 device/queue 克隆(into_layer 注入)。
    #[cfg(not(target_os = "android"))]
    device: wgpu::Device,
    #[cfg(not(target_os = "android"))]
    queue: wgpu::Queue,
}

impl StoryboardLayer {
    /// 合成层视口是否按宽屏(lazer `DrawableStoryboard` 的宽度 = 高 ×
    /// 16/9 或 4/3):谱面 `WidescreenStoryboard` 为真,或故事板只有
    /// 视频元素(`onlyHasVideoElements` 特例,老图视频独占时 lazer 无视
    /// 谱面标记按宽屏布局)。
    fn view_widescreen(&self) -> bool {
        self.compiled.widescreen || self.video_only
    }

    pub fn has_foreground(&self) -> bool {
        self.foreground
    }

    /// 背景抑制(lazer `storyboardReplacesBackground`)。
    pub fn replaces_background(&self) -> bool {
        self.replaces_bg
    }

    /// 谱面视频信息列表（按声明顺序）。
    pub fn videos(&self) -> impl ExactSizeIterator<Item = &VideoInfo> {
        self.videos.iter().map(|v| &v.info)
    }

    /// 元素层开关(`--storyboard`):off 时本层只承载视频。
    pub fn set_elements_enabled(&mut self, on: bool) {
        self.elements_enabled = on;
    }

    /// 故事板暗度(= 背景亮度;精灵绘制时 RGB 预乘)。
    pub fn set_dim(&mut self, dim: f32) {
        self.dim = dim.clamp(0.0, 1.0);
    }

    /// `DrawableStoryboard`：血量 ≥ 0.5 显示 Pass 层，否则显示 Fail 层。
    pub fn set_passing(&mut self, passing: bool) {
        self.passing = passing;
    }

    fn fail_state(&self) -> FailState {
        if self.passing { FailState::Pass } else { FailState::Fail }
    }
}

/// Passing/Failing edges, hit judgements, and hit-sample bursts for
/// `StoryboardTriggerController`. The initial passing=true does not emit
/// an event (`BindValueChanged` is not invoked on bind).
pub fn gameplay_trigger_events(game: &crate::game::GameData) -> Vec<TriggerEvent> {
    use osu_replay_judge::score::hit_result_ext;
    let mut events = Vec::new();
    let mut prev_pass = true;
    let mut knots = vec![game.health.drain_start, game.health.drain_end];
    for e in &game.health.events {
        knots.push(e.0);
    }
    for &(a, b) in &game.health.no_drain {
        knots.push(a);
        knots.push(b);
    }
    knots.sort_by(f64::total_cmp);
    knots.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    for w in knots.windows(2) {
        let (t0, t1) = (w[0], w[1]);
        if t1 <= t0 {
            continue;
        }
        let h0 = crate::game::health_at(game, t0);
        let h1 = crate::game::health_at(game, t1);
        let p0 = h0 >= 0.5;
        let p1 = h1 >= 0.5;
        if p0 == p1 {
            continue;
        }
        let frac = if (h1 - h0).abs() < 1e-9 { 0.0 } else { ((0.5 - h0) / (h1 - h0)).clamp(0.0, 1.0) };
        let t = t0 + (t1 - t0) * frac;
        let now = p1;
        if now != prev_pass {
            events.push(TriggerEvent {
                time: t,
                kind: if now { TriggerKind::Passing } else { TriggerKind::Failing },
            });
            prev_pass = now;
        }
    }
    for ev in &game.events {
        if hit_result_ext::is_hit(ev.result) && hit_result_ext::is_scorable(ev.result) {
            events.push(TriggerEvent { time: ev.time, kind: TriggerKind::HitObjectHit });
        }
    }
    for group in crate::hitsound::trigger_sample_groups(game) {
        events.push(TriggerEvent {
            time: group.time_ms,
            kind: TriggerKind::Samples(group.samples),
        });
    }
    events
}

impl StoryboardLayer {
    /// 把已发生的 Passing/Failing/HitObjectHit/HitSound 展开进精灵命令。
    /// 只应在开画前调用一次。
    pub fn arm_triggers(&mut self, events: &[TriggerEvent]) {
        if events.is_empty() {
            return;
        }
        for el in &mut self.compiled.elements {
            el.apply_triggers(events);
        }
        for v in &mut self.compiled.compiled_videos {
            v.apply_triggers(events);
        }
    }

    pub fn elements_enabled(&self) -> bool {
        self.elements_enabled
    }

    /// 视频解码用的 ffmpeg 完整路径(宿主解析:手动路径 > PATH > danser
    /// 发行包);None 时库内退回 PATH 查找。须在首次渲染前设置。
    pub fn set_video_bins(&mut self, ffmpeg: Option<&std::path::Path>) {
        self.ffmpeg_bin = ffmpeg.map(std::path::Path::to_path_buf);
    }

    /// 视频层开关(`--video`):off 时不解码(Android 侧邮箱也随之静默)
    /// 也不画视频。
    pub fn set_video_enabled(&mut self, on: bool) {
        self.video_enabled = on;
    }

    /// 视频解码硬解方式(`--video-hwaccel`):须在首次渲染前设置;
    /// 硬解失败会自动回退 CPU 解码,见 VideoState::hwaccel_failed。
    pub fn set_video_hwaccel(&mut self, hwaccel: VideoHwaccel) {
        self.video_hwaccel = hwaccel;
    }

    /// 离线导出同步解码模式：开启后 `pump_video` 阻塞等待解码帧追上当前渲染时刻 `t`
    ///（零丢开头、零掉拍、不因渲染快于实时而误判落后重起）。默认 `false`（实时壁纸非阻塞模式）。
    pub fn set_video_sync(&mut self, sync: bool) {
        self.video_sync = sync;
    }

    /// 视频通道超分(FSR/Anime4K):原帧经放大链后以 `target`(SB 合成
    /// 槽分辨率)进入合成,替代合成器内部的线性拉伸。透传 SbRenderer。
    pub fn set_video_upscale(
        &mut self,
        mode: osu_storyboard_render::render::upscale::UpscaleMode,
        target: (u32, u32),
    ) {
        self.video_upscale_on = cfg!(feature = "upscale")
            && !matches!(
                mode,
                osu_storyboard_render::render::upscale::UpscaleMode::Off
            );
        self.sb.set_video_upscale(mode, target);
        // 立刻重建当前帧:暂停时 pump_video 不出帧(时钟冻结),新链
        // 要等下一帧才会被采样 —— 把最近入纹理的帧重推过新链,
        // 切滤镜在暂停状态下也即时可见。管道已重置(seek/循环)时无
        // 留档帧,等新帧自然到来。
        for idx in 0..self.videos.len() {
            let (w, h, key, active) = {
                let v = &self.videos[idx];
                (v.info.width, v.info.height, v.texture_key.clone(), v.source.is_some())
            };
            if !active || w == 0 || h == 0 {
                continue;
            }
            #[cfg(not(target_os = "android"))]
            if let Some(frame) = self.videos[idx].last_frame.clone() {
                if self.videos[idx].last_frame_nv12 {
                    // NV12 留档帧:超分链吃 RGBA,格式不符——重置该路管道,
                    // 下一拍按新格式 respawn(暂停时等新帧)。
                    if self.video_upscale_on {
                        let v = &mut self.videos[idx];
                        v.source = None;
                        v.finished = false;
                        v.frame_pts = f64::NEG_INFINITY;
                        v.spawn_attempts = 0;
                        v.last_frame = None;
                        v.retry_from_ms = None;
                        v.nv12_conv = None;
                        self.sb.remove_texture(&key);
                    } else {
                        self.push_nv12_frame_for(idx, w, h, &frame);
                    }
                } else {
                    self.sb.write_frame(&key, w, h, &frame);
                }
            }
            #[cfg(target_os = "android")]
            if let Some((fw, fh, rgba)) = self.videos[idx].source.as_ref() {
                self.sb.write_frame(&key, *fw, *fh, rgba);
            }
        }
    }

    /// 预取 storyboard 贴图(按元素起播时刻排序,动画展开全部帧),直到
    /// GPU 预算或 `deadline`。宿主在起播前调用:帧动画式 SB 单拍激活
    /// 数百张新贴图,惰性加载会让那一帧同步解码整批——首播卡一下、回看
    /// 不卡的根因;预取后首播与回看一致。返回本次上传的张数。
    pub fn prefetch_textures(&mut self, deadline: Option<std::time::Instant>) -> usize {
        sb_prefetch_textures(&mut self.sb, &mut self.assets, &self.compiled, deadline)
    }

    /// [`Self::prefetch_textures`] 的可取消版本：每张贴图上传前检查 `cancelled()`，
    /// 命中则立即中止返回已上传张数。
    pub fn prefetch_textures_cancellable<F: FnMut() -> bool>(
        &mut self,
        deadline: Option<std::time::Instant>,
        cancelled: F,
    ) -> usize {
        sb_prefetch_textures_cancellable(&mut self.sb, &mut self.assets, &self.compiled, deadline, cancelled)
    }

    pub fn video_enabled(&self) -> bool {
        self.video_enabled
    }

    /// 重置视频解码状态(循环重播 / 倒退 seek 后由宿主调用):丢弃 ffmpeg
    /// 管道与耗尽标记,清掉帧时间戳;下次 [`render`] 接近视频开始时会按
    /// 当前时间 `-ss` 重新起播。不重置的话管道只能向前推帧,时间倒退后
    /// 视频会冻在旧帧上。重试计数一并清零 —— 上一轮用完的重试额度不能
    /// 带进新一轮(否则循环重播直接被判"已耗尽",视频消失)。
    pub fn reset_video(&mut self) {
        for v in &mut self.videos {
            v.source = None;
            v.finished = false;
            v.frame_pts = f64::NEG_INFINITY;
            v.spawn_attempts = 0;
            #[cfg(not(target_os = "android"))]
            {
                v.last_frame = None;
                v.retry_from_ms = None;
                v.nv12_conv = None;
            }
            self.sb.remove_texture(&v.texture_key);
        }
    }

    /// Android 侧投递指定视频槽的一帧解码视频(GL 读回)。缓冲应已为顶左行序
    /// (与桌面 ffmpeg 路径一致),方向由读回端保证,绘制不翻。
    pub fn write_video_frame(&mut self, index: usize, w: u32, h: u32, rgba: &[u8]) {
        if let Some(v) = self.videos.get_mut(index) {
            self.sb.write_frame(&v.texture_key, w, h, rgba);
            v.info.width = v.info.width.max(w);
            v.info.height = v.info.height.max(h);
            #[cfg(target_os = "android")]
            {
                v.source = Some((w, h, rgba.to_vec()));
            }
        }
    }

    /// 标记指定视频槽的时长(Kotlin MediaExtractor 探明后上报;驱动结尾淡出)。
    pub fn set_video_duration(&mut self, index: usize, ms: f64) {
        if let Some(v) = self.videos.get_mut(index) {
            v.info.duration_ms = ms;
        }
    }

    /// Renders the storyboard at map time `t` (ms) and copies the two
    /// composites into the atlas slots of `out`. Call before the frame's
    /// scene submission; the copies are queue-ordered ahead of it.
    ///
    /// Fail/Pass: a replay renderer has no fail state — the Pass layer
    /// shows (a passing run), like the standalone renderer's default.
    pub fn render(&mut self, t: f64, out: &mut crate::render::Renderer, atlas: &Atlas) {
        self.render_ext(t, out, atlas, &[]);
    }

    /// [`render`] + Android 外部投递的视频帧列表 `(video_index, width, height, rgba)`。
    pub fn render_ext(
        &mut self,
        t: f64,
        out: &mut crate::render::Renderer,
        atlas: &Atlas,
        ext_frames: &[(usize, u32, u32, &[u8])],
    ) {
        let dim = self.dim;
        for &(idx, w, h, rgba) in ext_frames {
            self.write_video_frame(idx, w, h, rgba);
        }
        if self.video_enabled {
            self.pump_video(t);
        }

        let fail = self.fail_state();
        let mut below_draws = if self.elements_enabled {
            // underlay：Background/Fail/Pass/Foreground。只有 Overlay 走上槽。
            build_draws_filtered(
                &mut self.sb,
                &mut self.assets,
                &self.compiled,
                t,
                fail,
                dim,
                |layer| !matches!(layer, Layer::Overlay),
            )
        } else {
            Vec::new()
        };
        if self.video_enabled {
            merge_video_layer_draws(&mut below_draws, self.video_draws(t));
        }
        // 直接渲进图集槽位(REPLACE 四边形区域清屏 + viewport 映射),
        // 省掉独立 below/above 纹理与每帧 copy_into_atlas
        let rect = atlas.region_rect(Region::Storyboard);
        let (x, y) = (rect.x0 as u32, rect.y0 as u32);
        let (w, h) = ((rect.x1 - rect.x0) as u32, (rect.y1 - rect.y0) as u32);
        self.sb.render_subrect(
            out.atlas_view(),
            wgpu::TextureFormat::Rgba8Unorm,
            self.width,
            self.height,
            self.view_widescreen(),
            &below_draws,
            [0.0, 0.0, 0.0, 0.0],
            Some((x, y, w, h)),
        );

        if self.foreground {
            let above_draws = if self.elements_enabled {
                build_draws_filtered(
                    &mut self.sb,
                    &mut self.assets,
                    &self.compiled,
                    t,
                    fail,
                    dim,
                    |layer| matches!(layer, Layer::Overlay),
                )
            } else {
                Vec::new()
            };
            let rect = atlas.region_rect(Region::StoryboardForeground);
            let (x, y) = (rect.x0 as u32, rect.y0 as u32);
            let (w, h) = ((rect.x1 - rect.x0) as u32, (rect.y1 - rect.y0) as u32);
            self.sb.render_subrect(
                out.atlas_view(),
                wgpu::TextureFormat::Rgba8Unorm,
                self.width,
                self.height,
                self.view_widescreen(),
                &above_draws,
                [0.0, 0.0, 0.0, 0.0],
                Some((x, y, w, h)),
            );
        }
    }

    /// 视频落后当前渲染时刻超过此值(ms)且已出过首帧时,丢弃管道并按
    /// 当前时间 `-ss` 重起(关键帧快 seek)。否则大前跳 seek 后的顺序
    /// 补帧追帧期过长;解码慢于实时的视频会持续偏移。
    const RESPAWN_BEHIND_MS: f64 = 1500.0;

    /// 落后重起的宽限:距**首帧**(不是 spawn——首帧在路上的冷启动等待
    /// 不是落后)超过此时长才允许重起。覆盖 `-ss` 落点关键帧在目标前
    /// 数秒的大 GOP 补帧期(4 帧/拍,远快于实时)。
    const RESPAWN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

    /// 管道启动超时:spawn 后这么久仍未出首帧 = 进程被挂起/AV 拦截一类,
    /// 按启动失败处理(保留 seek 目标重试;重试额度用尽则放弃视频)。
    const VIDEO_STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

    /// 判断某路视频在 `start_ms` 之前是否因显式 `F` 变换而提前可见。
    #[cfg(not(target_os = "android"))]
    fn is_video_visible_before_start(&self, idx: usize, t: f64) -> bool {
        let v = &self.videos[idx];
        if t >= v.info.start_ms {
            return false;
        }
        self.compiled
            .compiled_videos
            .get(v.info.compiled_index)
            .and_then(|cv| cv.state_at(t, v.info.duration_ms))
            .is_some_and(|st| st.alpha > 0.0001)
    }

    /// NV12 帧入指定视频槽纹理:独立双平面上传 + GPU 转 RGBA,输出纹理注册进
    /// 该路专属视频槽位(尺寸不变时零重绑,compute 原地更新)。
    #[cfg(not(target_os = "android"))]
    fn push_nv12_frame_for(&mut self, idx: usize, w: u32, h: u32, frame: &[u8]) {
        let device = &self.device;
        let queue = &self.queue;
        let v = &mut self.videos[idx];
        let (matrix, full) = (v.info.color_matrix, v.info.full_range);
        if v.nv12_conv.is_none() {
            v.nv12_conv = Some(Nv12Converter::new(device));
        }
        let conv = v.nv12_conv.as_mut().unwrap();
        if let Some(tex) = conv.convert(device, queue, w, h, frame, matrix, full) {
            self.sb.set_frame_texture(&v.texture_key, tex, w, h);
        }
    }

    /// 推进桌面全部视频解码器到时刻 t(非阻塞读帧直到追上或达单拍上限;
    /// 播放完毕的视频立即释放管道、转换器与纹理槽)。
    #[cfg(not(target_os = "android"))]
    fn pump_video(&mut self, t: f64) {
        for idx in 0..self.videos.len() {
            let (w, h, start_ms, dur_ms, finished) = {
                let v = &self.videos[idx];
                (v.info.width, v.info.height, v.info.start_ms, v.info.duration_ms, v.finished)
            };
            if w == 0 || h == 0 {
                continue;
            }
            if dur_ms > 0.0 && t >= start_ms + dur_ms {
                let v = &mut self.videos[idx];
                if v.source.is_some() || v.last_frame.is_some() || v.nv12_conv.is_some() || !v.finished {
                    v.source = None;
                    v.finished = true;
                    v.last_frame = None;
                    v.nv12_conv = None;
                    self.sb.remove_texture(&v.texture_key);
                }
                continue;
            }
            if finished {
                continue;
            }
            let visible_before_start = self.is_video_visible_before_start(idx, t);
            if self.video_sync {
                if t < start_ms && !visible_before_start {
                    continue;
                }
                let mut pushed = false;
                for _ in 0..2 {
                    let v = &mut self.videos[idx];
                    if v.source.is_none() {
                        if v.spawn_attempts >= 2 {
                            v.finished = true;
                            break;
                        }
                        v.spawn_attempts += 1;
                        let from = v.retry_from_ms.take().unwrap_or(t);
                        let info = v.info.clone();
                        let ffmpeg = self.ffmpeg_bin.clone();
                        let hw = v.effective_hwaccel(self.video_hwaccel);
                        v.source = VideoPipe::spawn(&info, from, ffmpeg.as_deref(), hw, !self.video_upscale_on);
                        if v.source.is_none() {
                            if v.note_hwaccel_failure(hw.resolve().is_some()) {
                                v.retry_from_ms = Some(from);
                                continue;
                            } else {
                                v.finished = true;
                                break;
                            }
                        }
                    }
                    let pipe_had_hw = v.source.as_ref().is_some_and(|p| p.hwaccel);
                    let (popped, eof) = v.drain_blocking_with_prestart(t, visible_before_start);
                    if eof && v.retry_before_first_frame() {
                        v.note_hwaccel_failure(pipe_had_hw);
                        continue;
                    } else if eof {
                        v.finished = true;
                        v.source = None;
                    }
                    if popped > 0 {
                        pushed = true;
                    }
                    break;
                }
                if pushed {
                    if let Some(frame) = self.videos[idx].last_frame.take() {
                        let nv12 = self.videos[idx].last_frame_nv12;
                        let key = self.videos[idx].texture_key.clone();
                        if nv12 {
                            self.push_nv12_frame_for(idx, w, h, &frame);
                        } else {
                            self.sb.write_frame(&key, w, h, &frame);
                        }
                        self.videos[idx].last_frame = Some(frame);
                    }
                }
                continue;
            }
            let ffmpeg = self.ffmpeg_bin.clone();
            let want_hw = self.video_hwaccel;
            let nv12_mode = !self.video_upscale_on;
            let mut pushed = false;
            {
                let v = &mut self.videos[idx];
                if v.source.is_none() {
                    // 懒启动:接近视频开始或提前可见时再 spawn,-ss 直接跳到当前渲染位置。
                    if t + 1000.0 < v.info.start_ms && !visible_before_start {
                        continue;
                    }
                    if v.spawn_attempts >= 2 {
                        v.finished = true;
                        continue;
                    }
                    v.spawn_attempts += 1;
                    let from = v.retry_from_ms.take().unwrap_or(t);
                    let info = v.info.clone();
                    let hw = v.effective_hwaccel(want_hw);
                    v.source = VideoPipe::spawn(&info, from, ffmpeg.as_deref(), hw, nv12_mode);
                    if v.source.is_none() {
                        if v.note_hwaccel_failure(hw.resolve().is_some()) {
                            v.retry_from_ms = Some(from);
                        } else {
                            v.finished = true;
                        }
                    }
                    continue;
                }
                if let Some(pipe) = v.source.as_ref() {
                    if pipe.startup_timed_out() {
                        eprintln!(
                            "storyboard: 视频管道 {:?} 未出首帧,按启动失败原位重试",
                            v.info.path
                        );
                        let from = pipe.next_pts_ms;
                        let had_hw = pipe.hwaccel;
                        v.source = None;
                        v.retry_from_ms = Some(from);
                        v.note_hwaccel_failure(had_hw);
                        continue;
                    }
                    if pipe.needs_respawn(t) {
                        log::info!(
                            "[video-probe] respawn #{idx}: t={} next_pts={} behind={:.0}ms",
                            t,
                            pipe.next_pts_ms,
                            t - pipe.next_pts_ms
                        );
                        v.source = None;
                        v.spawn_attempts = 0;
                        continue;
                    }
                }
                const PUMP_MAX_FRAMES: u32 = 4;
                let pipe_had_hw = v.source.as_ref().is_some_and(|p| p.hwaccel);
                let (popped, eof) = v.drain_with_prestart(t, PUMP_MAX_FRAMES, visible_before_start);
                if eof && v.retry_before_first_frame() {
                    v.note_hwaccel_failure(pipe_had_hw);
                } else if eof {
                    // 已出过帧的正常耗尽:立刻释放子进程，保留最后一帧显示到结束
                    v.finished = true;
                    v.source = None;
                }
                if popped > 0 {
                    pushed = true;
                }
            }
            if pushed {
                if let Some(frame) = self.videos[idx].last_frame.take() {
                    let nv12 = self.videos[idx].last_frame_nv12;
                    let key = self.videos[idx].texture_key.clone();
                    if nv12 {
                        self.push_nv12_frame_for(idx, w, h, &frame);
                    } else {
                        self.sb.write_frame(&key, w, h, &frame);
                    }
                    self.videos[idx].last_frame = Some(frame);
                }
            }
        }
    }

    /// 起播前预热所有临近/提前可见的视频管道:按起播时刻 spawn + 有界等首帧(至多
    /// `deadline`)。须在 `set_video_bins` 之后调用。
    #[cfg(not(target_os = "android"))]
    pub fn prewarm_video(&mut self, from_map_ms: f64, deadline: std::time::Instant) {
        let _ = self.prewarm_video_cancellable(from_map_ms, deadline, || false);
    }

    /// [`Self::prewarm_video`] 的可取消版本：等待首帧期间每轮轮询检查
    /// `cancelled()`，命中则立即丢弃并终止所有已启动的 `ffmpeg` 子进程，返回 `true`。
    #[cfg(not(target_os = "android"))]
    pub fn prewarm_video_cancellable<F: FnMut() -> bool>(
        &mut self,
        from_map_ms: f64,
        deadline: std::time::Instant,
        mut cancelled: F,
    ) -> bool {
        if !self.video_enabled {
            return false;
        }
        if cancelled() {
            return true;
        }
        let mut eligible = Vec::new();
        for idx in 0..self.videos.len() {
            let v = &self.videos[idx];
            if v.source.is_some() || v.finished || v.info.width == 0 || v.info.height == 0 {
                continue;
            }
            if v.info.duration_ms > 0.0 && from_map_ms >= v.info.start_ms + v.info.duration_ms {
                continue;
            }
            if from_map_ms + 1000.0 >= v.info.start_ms || self.is_video_visible_before_start(idx, from_map_ms) {
                eligible.push(idx);
            }
        }
        if eligible.is_empty() {
            return false;
        }
        let ffmpeg = self.ffmpeg_bin.clone();
        let want_hw = self.video_hwaccel;
        let nv12_mode = !self.video_upscale_on;
        let mut pending: Vec<usize> = Vec::new();
        for idx in eligible {
            if cancelled() {
                for p in pending {
                    self.videos[p].source = None;
                }
                return true;
            }
            let (info, hw) = {
                let v = &mut self.videos[idx];
                v.spawn_attempts += 1;
                (v.info.clone(), v.effective_hwaccel(want_hw))
            };
            match VideoPipe::spawn(&info, from_map_ms, ffmpeg.as_deref(), hw, nv12_mode) {
                Some(pipe) => {
                    self.videos[idx].source = Some(pipe);
                    pending.push(idx);
                }
                None => {
                    let v = &mut self.videos[idx];
                    if v.note_hwaccel_failure(hw.resolve().is_some()) {
                        v.retry_from_ms = Some(from_map_ms);
                    } else {
                        v.finished = true;
                    }
                }
            }
        }
        let spawned = pending.clone();
        while !pending.is_empty() {
            if cancelled() {
                for idx in spawned {
                    self.videos[idx].source = None;
                }
                return true;
            }
            let mut still_pending = Vec::with_capacity(pending.len());
            for idx in pending {
                let v = &mut self.videos[idx];
                let (_, eof) = v.drain(f64::INFINITY, 1);
                if eof {
                    let pipe_had_hw = v.source.as_ref().is_some_and(|p| p.hwaccel);
                    if v.retry_before_first_frame() {
                        v.note_hwaccel_failure(pipe_had_hw);
                        eprintln!(
                            "storyboard: 预热管道首帧前结束({:?}),交还泵重试",
                            v.info.path
                        );
                    } else {
                        v.finished = true;
                        v.source = None;
                    }
                } else if v.frame_pts == f64::NEG_INFINITY {
                    still_pending.push(idx);
                }
            }
            pending = still_pending;
            if pending.is_empty() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            if cancelled() {
                for idx in spawned {
                    self.videos[idx].source = None;
                }
                return true;
            }
        }
        for idx in spawned {
            let (w, h, key, frame_opt, nv12) = {
                let v = &self.videos[idx];
                (v.info.width, v.info.height, v.texture_key.clone(), v.last_frame.clone(), v.last_frame_nv12)
            };
            if let Some(frame) = frame_opt {
                if nv12 {
                    self.push_nv12_frame_for(idx, w, h, &frame);
                } else {
                    self.sb.write_frame(&key, w, h, &frame);
                }
            }
        }
        false
    }

    /// Android:邮箱帧由 render_ext 落纹理,这里只更新时间戳。
    #[cfg(target_os = "android")]
    fn pump_video(&mut self, _t: f64) {}

    /// 生成全部可见视频层的 draw（对齐 lazer `DrawableStoryboardVideo`：居中、无遮罩、
    /// 无顶层 `S` 命令时 Fill 铺满，有顶层 `S` 命令时按原始像素尺寸缩放；
    /// 叠加 `V/M/MX/MY/R/C/P(H,V,A)/L/T` 变换与起始/结尾 500ms 淡入淡出）。
    fn video_draws(&self, t: f64) -> Vec<Draw> {
        let mut draws = Vec::new();
        let widescreen = self.view_widescreen();
        for v in &self.videos {
            if self.sb.texture(&v.texture_key).is_none() {
                continue; // 还没有任何帧
            }
            let (w, h) = (v.info.width, v.info.height);
            if w == 0 || h == 0 {
                continue;
            }
            let Some(cv) = self.compiled.compiled_videos.get(v.info.compiled_index) else {
                continue;
            };
            let Some(st) = cv.state_at(t, v.info.duration_ms) else {
                continue;
            };
            if st.alpha <= 0.0001 {
                continue;
            }
            let draw_scale_x = (if st.flip_h { -st.scale } else { st.scale }) * st.vec_scale_x;
            let draw_scale_y = (if st.flip_v { -st.scale } else { st.scale }) * st.vec_scale_y;
            if draw_scale_x == 0.0 || draw_scale_y == 0.0 || !st.x.is_finite() || !st.y.is_finite() {
                continue;
            }
            let base_size = if cv.has_scale_command {
                [w as f32, h as f32]
            } else {
                video_cover_size(w, h, self.width, self.height, widescreen)
            };
            let size = [base_size[0] * draw_scale_x, base_size[1] * draw_scale_y];
            let pos = [320.0 + st.x, 240.0 + st.y];
            let dimmed = osu_storyboard_render::osb::timeline::multiply_srgb_gray(st.colour, self.dim);
            draws.push(Draw {
                texture: v.texture_key.clone(),
                additive: st.additive,
                dim: self.dim,
                masked: false,
                order: cv.order,
                instance: GpuInstance {
                    pos,
                    size,
                    anchor: [0.5, 0.5],
                    rotation: st.rotation,
                    color: [dimmed[0], dimmed[1], dimmed[2], st.alpha],
                    flip: [0.0, 0.0],
                    _pad: [0.0; 3],
                },
            });
        }
        draws
    }
}

/// 将 `Video` 元素的 draw 与 `below_draws` 前端同属 `Video` 层（`!masked`）的
/// 精灵/动画按声明顺序 `order` 稳定归并，还原 lazer `StoryboardVideoLayer` 的精确 Z 序。
fn merge_video_layer_draws(below_draws: &mut Vec<Draw>, video_draws: Vec<Draw>) {
    if video_draws.is_empty() {
        return;
    }
    let video_prefix = below_draws.iter().take_while(|d| !d.masked).count();
    let inserted = video_draws.len();
    below_draws.splice(video_prefix..video_prefix, video_draws);
    below_draws[..video_prefix + inserted].sort_by_key(|d| d.order);
}

/// 视频层显示尺寸(lazer `DrawableStoryboardVideo`:`RelativeSizeAxes.Both`
/// + `FillMode.Fill`,即等比放大到铺满视口、超出部分裁切、锚点居中)。
/// 坐标系为 osu! storyboard 的 640×480(高固定 480;宽屏时视口宽按合成
/// 层纵横比扩展,非宽屏固定 4:3)。返回 (宽, 高)。
fn video_cover_size(video_w: u32, video_h: u32, layer_w: u32, layer_h: u32, widescreen: bool) -> [f32; 2] {
    let view_w = if widescreen {
        480.0 * layer_w as f32 / layer_h.max(1) as f32
    } else {
        640.0
    };
    let scale = (view_w / video_w as f32).max(480.0 / video_h as f32);
    [video_w as f32 * scale, video_h as f32 * scale]
}

#[cfg(test)]
mod opp_video_chain_tests {
    use super::*;

    /// 端到端验证(本机需 ffmpeg/ffprobe):Video 行解析 → ffprobe 探测
    /// (注入绝对路径)→ ffmpeg 管道按帧解码出 RGBA。
    #[test]
    fn video_chain_resolves_probes_and_decodes() {
        if std::process::Command::new("ffprobe")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_err()
        {
            eprintln!("skip: ffprobe 不可用");
            return;
        }
        let dir = std::env::temp_dir().join("opp-sb-video-test");
        std::fs::create_dir_all(&dir).expect("dirs");
        let video = dir.join("v.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=10", "-pix_fmt", "yuv420p", "-y"])
            .arg(&video)
            .status()
            .expect("ffmpeg lavfi");
        assert!(made.success(), "生成测试视频失败(缺 lavfi?)");
        let osu = dir.join("test.osu");
        std::fs::write(
            &osu,
            "osu file format v14\n[Events]\nVideo,0,\"v.mp4\"\n",
        )
        .expect("write osu");

        // PATH 探测 + 注入探测(用 which 结果模拟宿主解析的绝对路径)。
        let parsed = parse_beatmap(&osu, None).expect("storyboard 解析");
        let info = parsed.videos().first().expect("video 元素解析");
        assert_eq!(info.compiled_index, 0);
        assert_eq!((info.width, info.height), (160, 120), "ffprobe 探测尺寸");
        assert!(info.duration_ms > 900.0, "ffprobe 探测时长");

        let mut info2 = info.clone();
        probe_video(&mut info2, None);
        assert_eq!((info2.width, info2.height), (160, 120), "注入路径探测");

        // 读帧线程 + 非阻塞 drain:等首帧(阻塞式 recv 兜底测试超时)。
        let mut state = VideoState {
            info: info2.clone(),
            texture_key: video_texture_key(0),
            source: Some(VideoPipe::spawn(&info2, 0.0, None, VideoHwaccel::Off, true).expect("解码管道启动")),
            finished: false,
            frame_pts: f64::NEG_INFINITY,
            spawn_attempts: 1,
            last_frame: None,
            last_frame_nv12: false,
            retry_from_ms: None,
            hwaccel_failed: false,
            nv12_conv: None,
        };
        let (popped, _) = poll_first_frame(&mut state, std::time::Duration::from_secs(10));
        assert!(popped > 0, "读出第一帧 RGBA");
        assert_eq!(state.last_frame.as_ref().unwrap().len(), 160 * 120 * 3 / 2, "NV12 帧尺寸");
        drop(state);
        // -ss 起播路径(懒启动从中途 spawn)同样要能出帧。
        let mut seeked = VideoState {
            info: info2.clone(),
            texture_key: video_texture_key(0),
            source: Some(VideoPipe::spawn(&info2, 500.0, None, VideoHwaccel::Off, true).expect("seek 管道启动")),
            finished: false,
            frame_pts: f64::NEG_INFINITY,
            spawn_attempts: 1,
            last_frame: None,
            last_frame_nv12: false,
            retry_from_ms: None,
            hwaccel_failed: false,
            nv12_conv: None,
        };
        let (popped, _) = poll_first_frame(&mut seeked, std::time::Duration::from_secs(10));
        assert!(popped > 0, "seek 后读出帧 RGBA");

        // 显示矩阵旋转:ffmpeg rawvideo 已转置输出帧,probe 必须交换宽高,
        // 否则 write_frame 按错误尺寸上传,画面错乱变形。
        let plain = dir.join("plain.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-y"])
            .arg(&plain)
            .status()
            .expect("ffmpeg plain");
        if status.success() {
            let rotated = dir.join("rotated.mp4");
            let ok = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-nostdin", "-display_rotation", "90", "-i"])
                .arg(&plain)
                .args(["-c", "copy", "-y"])
                .arg(&rotated)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                let mut rot = VideoInfo {
                    compiled_index: 0,
                    path: rotated,
                    start_ms: 0.0,
                    duration_ms: 0.0,
                    width: 0,
                    height: 0,
                    fps: 0.0,
                    color_matrix: ColorMatrix::default(),
                    full_range: false,
                };
                probe_video(&mut rot, None);
                assert_eq!((rot.width, rot.height), (120, 160), "旋转视频交换宽高");
            } else {
                eprintln!("skip: 本机 ffmpeg 不支持 -display_rotation 转封装");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 测试辅助:轮询 drain 直到出首帧/EOF/超时(模拟泵的逐拍推进)。
    fn poll_first_frame(v: &mut VideoState, timeout: std::time::Duration) -> (u32, bool) {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let (popped, eof) = v.drain(f64::INFINITY, 1);
            if popped > 0 || eof || std::time::Instant::now() >= deadline {
                return (popped, eof);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// 测试用 VideoState(桌面字段全预置)。
    fn fake_state(pipe: VideoPipe) -> VideoState {
        VideoState {
            info: VideoInfo {
                compiled_index: 0,
                path: PathBuf::from("fake.mp4"),
                start_ms: 0.0,
                duration_ms: 0.0,
                width: 160,
                height: 120,
                fps: 25.0,
                color_matrix: ColorMatrix::default(),
                full_range: false,
            },
            texture_key: video_texture_key(0),
            source: Some(pipe),
            finished: false,
            frame_pts: f64::NEG_INFINITY,
            spawn_attempts: 1,
            last_frame: None,
            last_frame_nv12: false,
            retry_from_ms: None,
            hwaccel_failed: false,
            nv12_conv: None,
        }
    }

    /// 首播裁头回归:冷启动(首帧未到)时,无论落后多少、spawn 多久,
    /// 都不得判"落后重起"—— 那会按当前时刻 -ss 重起,把从未显示过的
    /// 开头整体裁掉(实测 Button (Flask) 的 optc.flv 首个 GOP 19.8s,
    /// 冷 ffmpeg 首帧 >5s 即触发)。
    #[test]
    fn cold_start_wait_is_never_respawn() {
        let spawned_at = std::time::Instant::now() - std::time::Duration::from_secs(20);
        let (pipe, _tx) = VideoPipe::fake(0.0, 40.0, spawned_at, None);
        // 渲染时钟已走 60s(阻塞式旧实现里 = 首帧等了 60s),管道 next_pts 仍为 0
        assert!(!pipe.needs_respawn(60_000.0), "首帧未到 = 冷启动等待,不是落后");
        // 启动超时未到(30s):继续等
        assert!(!pipe.startup_timed_out());
    }

    /// 启动超时(进程挂起/AV 拦截):按启动失败处理 —— 原目标重试,
    /// 不是 -ss 当前时刻。
    #[test]
    fn startup_timeout_requires_retry_not_seek() {
        let spawned_at = std::time::Instant::now() - (StoryboardLayer::VIDEO_STARTUP_TIMEOUT + std::time::Duration::from_secs(1));
        let (pipe, _tx) = VideoPipe::fake(0.0, 40.0, spawned_at, None);
        assert!(pipe.startup_timed_out(), "超时未出首帧应判启动失败");
    }

    /// 解码确实落后(已出帧、超宽限):应重起(同步优先于完整)。
    #[test]
    fn decoding_behind_after_grace_respawns() {
        let first_frame_at = std::time::Instant::now() - std::time::Duration::from_secs(6);
        let (pipe, _tx) = VideoPipe::fake(0.0, 40.0, std::time::Instant::now(), Some(first_frame_at));
        assert!(pipe.needs_respawn(2_000.0), "已出帧且落后 2s、距首帧超宽限 → 重起");
    }

    /// -ss 落点关键帧在目标前数秒(大 GOP 补帧期):宽限内不重起
    /// (否则反复重起在同一关键帧)。
    #[test]
    fn gop_catchup_within_grace_is_not_behind() {
        let first_frame_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let (pipe, _tx) = VideoPipe::fake(0.0, 40.0, std::time::Instant::now(), Some(first_frame_at));
        assert!(!pipe.needs_respawn(60_000.0), "距首帧未超宽限 → 补帧期,不重起");
    }

    /// 首帧前管道死亡(AV 拦截 ffmpeg):重试必须保留原 seek 目标,
    /// 不得改用"当前渲染时刻"(否则开头被裁)。
    #[test]
    fn eof_before_first_frame_preserves_seek_target() {
        let (pipe, tx) = VideoPipe::fake(5_000.0, 40.0, std::time::Instant::now(), None);
        let mut state = fake_state(pipe);
        tx.send(None).unwrap(); // 立即 EOF
        let (_, eof) = state.drain(1e9, 4);
        assert!(eof);
        assert!(state.retry_before_first_frame(), "首帧前 EOF 应登记重试");
        assert!(state.source.is_none(), "死亡管道已丢弃");
        assert_eq!(state.retry_from_ms, Some(5_000.0), "重试落回原 seek 目标(不是当前时刻)");

        // 已出过帧的 EOF:不登记重试,走正常耗尽
        let (pipe2, tx2) = VideoPipe::fake(0.0, 40.0, std::time::Instant::now(), None);
        let mut state2 = fake_state(pipe2);
        tx2.send(Some(vec![0u8; 160 * 120 * 4])).unwrap();
        tx2.send(None).unwrap();
        let _ = state2.drain(1e9, 4);
        assert!(!state2.retry_before_first_frame(), "已出帧 → 正常耗尽(finished)");
    }

    /// drain 时间戳推进与 EOF 报告:恒定帧率步进,本批最后一帧留档。
    #[test]
    fn drain_advances_pts_and_reports_eof() {
        let (pipe, tx) = VideoPipe::fake(0.0, 40.0, std::time::Instant::now(), None);
        let mut state = fake_state(pipe);
        let frame = vec![7u8; 160 * 120 * 4];
        tx.send(Some(frame.clone())).unwrap();
        tx.send(Some(frame.clone())).unwrap();
        tx.send(None).unwrap();
        let (popped, eof) = state.drain(1e9, 4);
        assert_eq!((popped, eof), (2, true), "2 帧 + EOF 一次取尽");
        assert_eq!(state.frame_pts, 40.0, "最后一帧时间 = 0 + 1×step");
        assert_eq!(state.source.as_ref().unwrap().next_pts_ms, 80.0);
        assert!(state.last_frame.as_ref().unwrap().iter().all(|&b| b == 7));
        // 单拍上限:再投帧也不超 max
        tx.send(Some(frame)).unwrap();
        let (popped, _) = state.drain(1e9, 1);
        assert_eq!(popped, 1);
    }

    /// 冷启动结束的衔接:迟到帧到达 → drain 消费并记 first_frame_at,
    /// 宽限从这一刻起算(此前等待期永不重起)。
    #[test]
    fn late_first_frame_flips_into_decoding_with_fresh_grace() {
        let spawned_at = std::time::Instant::now() - std::time::Duration::from_secs(20);
        let (pipe, tx) = VideoPipe::fake(0.0, 40.0, spawned_at, None);
        let mut state = fake_state(pipe);
        // 等待期:渲染时钟已 20s,帧未到 —— 非阻塞空转,不判落后
        let (popped, eof) = state.drain(20_000.0, 4);
        assert_eq!((popped, eof), (0, false), "无帧可取,空转");
        // 首帧迟到到达(读帧线程投递)
        tx.send(Some(vec![1u8; 160 * 120 * 4])).unwrap();
        let (popped, _) = state.drain(20_000.0, 4);
        assert_eq!(popped, 1, "迟到帧立即被消费");
        let pipe = state.source.as_ref().unwrap();
        assert!(pipe.first_frame_at.is_some(), "首帧时刻已记录");
        assert!(!pipe.needs_respawn(20_000.0), "宽限自首帧重新起算,补帧期不重起");
    }

    /// 视频显示尺寸严格等比(lazer DrawableStoryboardVideo:
    /// RelativeSizeAxes.Both + FillMode.Fill = 等比铺满、超出裁切)。
    #[test]
    fn video_cover_size_preserves_aspect_ratio() {
        let ratio = |s: [f32; 2]| s[0] / s[1];
        // 16:9 视频在 16:9 层:恰好铺满。
        let full = video_cover_size(1280, 720, 1280, 720, true);
        assert!((full[0] - 853.333).abs() < 0.5 && (full[1] - 480.0).abs() < 0.01);
        // 4:3 视频在 16:9 层:宽撑满、高超出裁切,宽高比不变。
        let mut wide_layer = video_cover_size(640, 480, 1280, 720, true);
        assert!(wide_layer[0] >= 853.32 && wide_layer[1] > 480.0);
        assert!((ratio(wide_layer) - 640.0 / 480.0).abs() < 1e-3);
        // 16:9 视频在 4:3 视口(非宽屏图):高撑满、宽超出,宽高比不变。
        wide_layer = video_cover_size(1280, 720, 1280, 720, false);
        assert!((wide_layer[1] - 480.0).abs() < 1e-3 && wide_layer[0] > 640.0);
        assert!((ratio(wide_layer) - 1280.0 / 720.0).abs() < 1e-3);
        // 旋转修正后的竖屏视频在 16:9 层:等比、宽撑满、高超出裁切。
        let portrait = video_cover_size(720, 1280, 1280, 720, true);
        assert!((portrait[0] - 853.333).abs() < 0.5 && portrait[1] > 480.0);
        assert!((ratio(portrait) - 720.0 / 1280.0).abs() < 1e-3);
    }

    /// lazer `DrawableStoryboard` 特例:只有视频元素的故事板即使
    /// `WidescreenStoryboard: 0` 也按 16:9 视口布局(osu.Game
    /// DrawableStoryboard.cs 的 onlyHasVideoElements 分支);视口若按
    /// 4:3 处理,视频会被放得更大、裁掉更多,观感为异常拉伸。
    #[test]
    fn video_only_storyboard_forces_widescreen_view() {
        let dir = std::env::temp_dir().join("opp-sb-videoonly-test");
        std::fs::create_dir_all(&dir).expect("dirs");
        let osu = dir.join("nonwide-videoonly.osu");
        std::fs::write(
            &osu,
            "osu file format v14\n[General]\nWidescreenStoryboard: 0\n[Events]\nVideo,0,\"v.mp4\"\n",
        )
        .expect("write osu");
        let parsed = parse_beatmap(&osu, None).expect("只有视频的故事板可解析");
        assert!(parsed.video_only, "只有视频 → 强制宽屏视口");
        assert!(parsed.compiled.widescreen, "osu-parse 0.3.0 已直接对齐 lazer onlyHasVideoElements → 宽屏");

        // 对照:同一张图多一个精灵(视频文件缺失不影响判定)→ 保持 4:3。
        let osu2 = dir.join("nonwide-sprites.osu");
        std::fs::write(
            &osu2,
            "osu file format v14\n[General]\nWidescreenStoryboard: 0\n[Events]\nVideo,0,\"v.mp4\"\nSprite,Background,Centre,\"a.png\",320,240\n",
        )
        .expect("write osu2");
        let parsed2 = parse_beatmap(&osu2, None).expect("带精灵的故事板可解析");
        assert!(!parsed2.video_only, "有精灵 → 按谱面标记 4:3");
        assert!(!parsed2.compiled.widescreen, "有精灵 → 保持谱面标记 4:3");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_ffprobe_kv_reads_bt709_full_range_fps_duration_and_rotation() {
        let mut info = VideoInfo {
            compiled_index: 0,
            path: PathBuf::from("v.mp4"),
            start_ms: 0.0,
            duration_ms: 0.0,
            width: 0,
            height: 0,
            fps: 0.0,
            color_matrix: ColorMatrix::default(),
            full_range: false,
        };
        let out = "\
width=1920
height=1080
color_range=pc
color_space=bt709
r_frame_rate=24/1
avg_frame_rate=30/1
duration=N/A
rotation=-90
duration=12.5
";
        parse_ffprobe_kv(out, &mut info);
        assert_eq!((info.width, info.height), (1080, 1920), "rotation=-90 应交换宽高");
        assert!((info.fps - 30.0).abs() < 1e-6);
        assert_eq!(info.color_matrix, ColorMatrix::Bt709);
        assert!(info.full_range);
        assert!((info.duration_ms - 12_500.0).abs() < 1e-3);
    }

    #[test]
    fn probe_video_detects_bt709_full_range_end_to_end() {
        if std::process::Command::new("ffprobe")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_err()
        {
            eprintln!("skip: ffprobe 不可用");
            return;
        }
        let dir = std::env::temp_dir().join("opp-sb-video-bt709-test");
        std::fs::create_dir_all(&dir).expect("dirs");
        let video = dir.join("bt709_pc.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v", "error", "-nostdin",
                "-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=10",
                "-vf", "scale=out_color_matrix=bt709:out_range=pc",
                "-pix_fmt", "yuv420p",
                "-colorspace", "bt709",
                "-color_range", "pc",
                "-y",
            ])
            .arg(&video)
            .status()
            .expect("ffmpeg bt709");
        assert!(made.success(), "生成 bt709 pc 测试视频失败");
        let mut info = VideoInfo {
            compiled_index: 0,
            path: video,
            start_ms: 0.0,
            duration_ms: 0.0,
            width: 0,
            height: 0,
            fps: 0.0,
            color_matrix: ColorMatrix::default(),
            full_range: false,
        };
        probe_video(&mut info, None);
        assert_eq!((info.width, info.height), (160, 120));
        assert!((info.fps - 10.0).abs() < 1e-3);
        assert_eq!(info.color_matrix, ColorMatrix::Bt709);
        assert!(info.full_range);
        assert!(info.duration_ms > 900.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nv12_params_size_lands_at_wgsl_offset_64() {
        let bytes = pack_nv12_params(1280, 720, ColorMatrix::Bt709, false);
        assert_eq!(bytes.len(), 80);
        assert_eq!(u32::from_le_bytes(bytes[64..68].try_into().unwrap()), 1280);
        assert_eq!(u32::from_le_bytes(bytes[68..72].try_into().unwrap()), 720);
        let ys = f32::from_le_bytes(bytes[0..4].try_into().unwrap());
        assert!(ys > 1.0, "limited-range luma scale should be > 1.0, got {ys}");
        let off_u = f32::from_le_bytes(bytes[52..56].try_into().unwrap());
        assert_eq!(off_u, 0.5);
    }

    #[test]
    fn drain_blocking_waits_for_frames_up_to_t() {
        let (pipe, tx) = VideoPipe::fake(0.0, 40.0, std::time::Instant::now(), None);
        let mut state = fake_state(pipe);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let _ = tx.send(Some(vec![1u8; 4]));
            let _ = tx.send(Some(vec![2u8; 4]));
            let _ = tx.send(Some(vec![3u8; 4]));
        });
        let (popped, eof) = state.drain_blocking(40.0);
        assert!(!eof);
        assert_eq!(popped, 2, "must block until both frames at pts=0 and pts=40 are consumed");
        assert_eq!(state.frame_pts, 40.0);
        assert_eq!(state.last_frame.as_deref(), Some(&[2u8; 4][..]));
        handle.join().unwrap();
    }

    #[test]
    fn small_seek_does_not_shift_initial_pts() {
        let (seek_s, next_pts_ms) = initial_video_seek_and_pts(1000.0, 1008.0);
        assert_eq!(seek_s, 0.0);
        assert_eq!(next_pts_ms, 1000.0);

        let (seek_s2, next_pts_ms2) = initial_video_seek_and_pts(1000.0, 1500.0);
        assert!((seek_s2 - 0.5).abs() < 1e-9);
        assert!((next_pts_ms2 - 1500.0).abs() < 1e-6);
    }

    #[test]
    fn drain_recycles_displaced_frame_buffers() {
        let (pipe, tx, recycle_rx) = VideoPipe::fake_with_recycle(0.0, 40.0);
        let mut state = fake_state(pipe);
        tx.send(Some(vec![1u8; 8])).unwrap();
        tx.send(Some(vec![2u8; 8])).unwrap();
        let (popped, eof) = state.drain(40.0, 4);
        assert_eq!((popped, eof), (2, false));
        let recycled = recycle_rx.try_recv().expect("old frame buffer recycled");
        assert_eq!(recycled, vec![1u8; 8]);
        assert_eq!(state.last_frame.as_deref(), Some(&[2u8; 8][..]));

        let (pipe2, tx2, recycle_rx2) = VideoPipe::fake_with_recycle(0.0, 40.0);
        let mut state2 = fake_state(pipe2);
        tx2.send(Some(vec![3u8; 8])).unwrap();
        tx2.send(Some(vec![4u8; 8])).unwrap();
        let (popped2, eof2) = state2.drain_blocking(40.0);
        assert_eq!((popped2, eof2), (2, false));
        let recycled2 = recycle_rx2.try_recv().expect("old frame buffer recycled in blocking drain");
        assert_eq!(recycled2, vec![3u8; 8]);
        assert_eq!(state2.last_frame.as_deref(), Some(&[4u8; 8][..]));
    }

    #[test]
    fn multi_video_parsing_probing_and_missing_first_video() {
        if std::process::Command::new("ffprobe")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_err()
        {
            eprintln!("skip: ffprobe 不可用");
            return;
        }
        let dir = std::env::temp_dir().join(format!("opp-sb-multi-video-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dirs");
        let make_vid = |name: &str, size: &str| {
            let p = dir.join(name);
            let ok = std::process::Command::new("ffmpeg")
                .args([
                    "-v", "error", "-nostdin",
                    "-f", "lavfi", "-i", &format!("testsrc=duration=0.5:size={size}:rate=10"),
                    "-pix_fmt", "yuv420p", "-y",
                ])
                .arg(&p)
                .status()
                .expect("ffmpeg lavfi");
            assert!(ok.success(), "生成测试视频 {name} 失败");
            p
        };
        let _v0 = make_vid("v0.mp4", "160x120");
        let _v1 = make_vid("v1.mp4", "128x96");

        // 两条不同视频 + 重复引用同一视频文件（probe_cache 命中）
        let osu = dir.join("multi.osu");
        std::fs::write(
            &osu,
            "osu file format v14\n[Events]\n\
             Video,0,\"v0.mp4\"\n\
             Video,500,\"v1.mp4\"\n\
             Video,1000,\"v0.mp4\"\n",
        )
        .unwrap();
        let parsed = parse_beatmap(&osu, None).expect("multi video parsed");
        assert_eq!(parsed.videos().len(), 3);
        assert_eq!(parsed.videos()[0].compiled_index, 0);
        assert_eq!(parsed.videos()[1].compiled_index, 1);
        assert_eq!(parsed.videos()[2].compiled_index, 2);
        assert_eq!((parsed.videos()[0].width, parsed.videos()[0].height), (160, 120));
        assert_eq!((parsed.videos()[1].width, parsed.videos()[1].height), (128, 96));
        assert_eq!((parsed.videos()[2].width, parsed.videos()[2].height), (160, 120));

        // 首个视频文件缺失时，第 2 条视频仍能正确解析并保留 compiled_index == 1（与自身变换绑定）
        let osu_missing = dir.join("missing_first.osu");
        std::fs::write(
            &osu_missing,
            "osu file format v14\n[Events]\n\
             Video,0,\"missing.mp4\"\n\
             Video,1000,\"v1.mp4\"\n \
             S,0,1000,2000,0.5,0.5\n",
        )
        .unwrap();
        let parsed_missing = parse_beatmap(&osu_missing, None).expect("missing first parsed");
        assert_eq!(parsed_missing.videos().len(), 1);
        assert_eq!(parsed_missing.videos()[0].compiled_index, 1);
        assert_eq!((parsed_missing.videos()[0].width, parsed_missing.videos()[0].height), (128, 96));
        assert!(parsed_missing.compiled.compiled_videos[1].has_scale_command);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_video_layer_draws_interleaves_with_video_sprites_by_order() {
        let mk = |tex: &str, masked: bool, order: usize| Draw {
            texture: tex.to_string(),
            additive: false,
            dim: 1.0,
            masked,
            order,
            instance: GpuInstance {
                pos: [0.0, 0.0],
                size: [1.0, 1.0],
                anchor: [0.5, 0.5],
                rotation: 0.0,
                color: [1.0, 1.0, 1.0, 1.0],
                flip: [0.0, 0.0],
                _pad: [0.0; 3],
            },
        };
        let mut below = vec![mk("s0", false, 1), mk("bg", true, 3)];
        let videos = vec![mk("v0", false, 0), mk("v1", false, 2)];
        merge_video_layer_draws(&mut below, videos);
        let names: Vec<&str> = below.iter().map(|d| d.texture.as_str()).collect();
        let masked: Vec<bool> = below.iter().map(|d| d.masked).collect();
        assert_eq!(names, vec!["v0", "s0", "v1", "bg"]);
        assert_eq!(masked, vec![false, false, false, true]);
    }

    #[test]
    fn replaces_background_and_resolve_file_name_collapse_double_backslashes() {
        let osu_norm = "osu file format v14\n[Events]\nSprite,Background,Centre,\"sb/bg.jpg\",320,240\n F,0,0,1000,1\n";
        let p1 = parse_beatmap_sourced(osu_norm, None, Some("sb\\\\bg.jpg"), &|_| None, None, Assets::memory(Default::default()))
            .expect("parsed");
        assert!(p1.replaces_background());

        let osu_raw = "osu file format v14\n[Events]\nSprite,Background,Centre,\"sb\\\\bg.jpg\",320,240\n F,0,0,1000,1\n";
        let p2 = parse_beatmap_sourced(osu_raw, None, Some("sb/bg.jpg"), &|_| None, None, Assets::memory(Default::default()))
            .expect("parsed");
        assert!(p2.replaces_background());

        let resolved = resolve_file_name(
            &|name| (name == "sb/video.mp4").then(|| PathBuf::from("/virtual/sb/video.mp4")),
            "sb\\\\video.mp4",
        );
        assert_eq!(resolved, Some(PathBuf::from("/virtual/sb/video.mp4")));
    }

    #[test]
    fn sample_only_storyboard_has_no_visuals() {
        let osu = "osu file format v14\n[Events]\n0,0,\"bg.jpg\",0,0\nSample,1000,0,\"voice.wav\",100\n";
        let parsed = parse_beatmap_sourced(osu, None, Some("bg.jpg"), &|_| None, None, Assets::memory(Default::default()))
            .expect("sample-only storyboard should parse");
        assert_eq!(parsed.samples.len(), 1);
        assert!(!parsed.has_visuals());
    }
}
