//! Library surface of the replay renderer, used by the CLI (`main.rs`) and
//! by external embedders (e.g. the OPP live preview) that render frames on
//! demand into a window or read pixels back.

pub mod autoplay;
pub mod draw;
pub mod game;
pub mod hitsound;
pub mod hud;
pub mod intro;
pub mod pp;
pub mod render;
pub mod results;
pub mod scene;
/// Note-lock shake (`ShakeContainer` / `DrawableExtensions.Shake`): 30ms
/// per swing, 8px, five segments — visual only, driven by the judge's
/// `ClickAction.Shake` events.
pub mod shake;
/// Beatmap storyboard layer (`.osu` Events + shared `.osb`): rendered by
/// the osu-storyboard-render library into two offscreen composites
/// (below/above the playfield) and GPU-copied into atlas slots each frame.
pub mod storyboard;
/// osu!(lazer) skinning abstraction port: user skin directories
/// (`--skin <dir>`) with the built-in argon skin as fallback.
pub mod skin;
/// 原生窗口直渲(窗口 surface,跨平台:Windows Win32 / Linux Xlib)。
/// 宿主以 raw window handle 传入自己的窗口;句柄类型经
/// [`raw_window_handle`] 再导出,宿主无需直接依赖该 crate。
pub mod surface;

pub use raw_window_handle;

/// 超分模式(视频帧 / BG):FSR 1 或 Anime4K。
pub use osu_storyboard_render::render::upscale::UpscaleMode;
pub use game::{bpm_at, judgement_counts_at, slider_breaks_at};
pub use hud::SbCounterMode;

use draw::{Atlas, Image, Region, TtfFont};
use skin::SkinTexture;

/// 谱面背景一次性超分(BG 为静态图,放大一次进图集,零每帧成本)。
/// **在调用方传入的设备上执行**(壁纸端 = 主渲染设备):曾在内部临时
/// 创建第二个 wgpu 设备,同进程反复建/销设备与 dx12 驱动的生命周期
/// 交错会偶发致命设备错误(切换曲目时崩溃),已移除。`Off` / 源两维
/// 都不小于目标时原样返回。目标为**等比例覆盖**场景分辨率的尺寸
/// (随后 build_atlas 的 cover_crop 照常裁切 —— 直接放大到
/// (target.0, target.1) 会把非 16:9 源图拉伸变形)。
pub fn upscale_bg(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bg: Option<Image>,
    mode: UpscaleMode,
    target: (u32, u32),
) -> Option<Image> {
    let bg = bg?;
    if mode == UpscaleMode::Off
        || bg.width == 0
        || bg.height == 0
        || (bg.width >= target.0 && bg.height >= target.1)
        || target.0 == 0
        || target.1 == 0
    {
        return Some(bg);
    }
    // 等比例放大到覆盖目标(两维都 >= target),保持源宽高比
    let scale = (target.0 as f32 / bg.width as f32)
        .max(target.1 as f32 / bg.height as f32)
        .max(1.0);
    let cover = (
        ((bg.width as f32 * scale).round() as u32).max(target.0),
        ((bg.height as f32 * scale).round() as u32).max(target.1),
    );
    let (w, h, out) = osu_storyboard_render::render::upscale::upscale_image(
        device,
        queue,
        (bg.width, bg.height, &bg.rgba),
        mode,
        cover,
    );
    Some(Image { width: w, height: h, rgba: out.into_owned() })
}

/// Exo 2 (SIL OFL 1.1, see assets/fonts/OFL-Exo2.txt): the text family,
/// embedded and final — there is deliberately no font-switching mechanism.
/// Weight-for-weight match with the four Exo 2 weights the UI parameters
/// were tuned against (both families measured via OS/2 `usWeightClass`:
/// Light 300, Regular 400, SemiBold 600, Bold 700), so every size/spacing
/// constant keeps its original meaning. The commercial Exo 2 is neither
/// embedded nor loaded at runtime.
const EXO2_BOLD_FONT: &[u8] = include_bytes!("../assets/fonts/Exo2-Bold.ttf");
const EXO2_SEMIBOLD_FONT: &[u8] = include_bytes!("../assets/fonts/Exo2-SemiBold.ttf");
/// Light: the expanded panel's score counter (`TotalScoreCounter`,
/// Exo 2 60 Light fixedWidth in the lazer reference being replicated).
const EXO2_LIGHT_FONT: &[u8] = include_bytes!("../assets/fonts/Exo2-Light.ttf");
/// Regular: the judgement/statistic counter values
/// (`StatisticCounter`, Exo 2 20 fixedWidth in the lazer reference).
const EXO2_REGULAR_FONT: &[u8] = include_bytes!("../assets/fonts/Exo2-Regular.ttf");

/// Glyph-region weights (`Region::Glyph::weight`).
pub const WEIGHT_SEMIBOLD: u8 = 0;
pub const WEIGHT_BOLD: u8 = 1;
pub const WEIGHT_LIGHT: u8 = 2;
/// Reserved glyph weight for optional runtime-loaded Venera numeric font.
pub const WEIGHT_VENERA: u8 = 3;
pub const WEIGHT_REGULAR: u8 = 4;

/// 场景清屏色:纯黑。壁纸与视频导出的统一底色 —— 暗场(无背景图/背景
/// 未覆盖/收尾空帧)必须是不带色调的真黑,宿主不要再各自硬编码偏灰值。
pub const CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// Optional user-supplied font overrides (e.g. commercial Torus / Venera
/// `.otf`/`.ttf` files loaded at runtime; never bundled in git). Any `None`
/// slot falls back to the embedded SIL OFL Exo 2 font (`venera` falls back to
/// `bold`). Explicit `alt_*` overrides populate `OsuFont.TorusAlternate`; when
/// omitted, `GSUB` `ss01` alternates inside the base font files (as shipped by
/// Torus `.otf`) are used automatically.
#[derive(Clone, Default, Debug)]
pub struct FontOverrides {
    pub bold: Option<Vec<u8>>,
    pub semibold: Option<Vec<u8>>,
    pub light: Option<Vec<u8>>,
    pub regular: Option<Vec<u8>>,
    pub alt_bold: Option<Vec<u8>>,
    pub alt_semibold: Option<Vec<u8>>,
    pub alt_light: Option<Vec<u8>>,
    pub alt_regular: Option<Vec<u8>>,
    /// Counter digit font (retained for backwards API compatibility).
    pub counter: Option<Vec<u8>>,
    /// Optional numeric display font override (e.g. `Venera-500.otf`). When
    /// `None`, `Fonts::venera` reuses `Fonts::bold` (Exo 2 Bold or Torus Bold).
    pub venera: Option<Vec<u8>>,
}

impl FontOverrides {
    /// Load recognized Torus (or OTF/TTF) font weights from `dir` (recursing
    /// at most one subdirectory level). Returns `Err` if `dir` cannot be read,
    /// contains invalid font data, or has no recognized font files.
    pub fn from_dir(dir: &std::path::Path) -> Result<Self, String> {
        if !dir.is_dir() {
            return Err(format!("font directory does not exist: {}", dir.display()));
        }

        let mut files = Vec::new();
        let entries = std::fs::read_dir(dir)
            .map_err(|e| format!("failed to read font dir {}: {}", dir.display(), e))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                files.push(p);
            } else if p.is_dir() {
                if let Ok(sub) = std::fs::read_dir(&p) {
                    for s in sub.flatten() {
                        if s.path().is_file() {
                            files.push(s.path());
                        }
                    }
                }
            }
        }
        files.sort();

        let mut thin: Option<Vec<u8>> = None;
        let mut medium: Option<Vec<u8>> = None;
        let mut heavy: Option<Vec<u8>> = None;
        let mut alt_thin: Option<Vec<u8>> = None;
        let mut alt_medium: Option<Vec<u8>> = None;
        let mut alt_heavy: Option<Vec<u8>> = None;
        let mut out = Self::default();
        let mut matched = 0usize;

        for path in files {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if ext != "otf" && ext != "ttf" {
                continue;
            }
            let stem_norm: String = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let load_checked = |p: &std::path::Path| -> Result<Vec<u8>, String> {
                let bytes = std::fs::read(p)
                    .map_err(|e| format!("failed to read font {}: {}", p.display(), e))?;
                ab_glyph::FontArc::try_from_vec(bytes.clone())
                    .map_err(|e| format!("invalid font {}: {}", p.display(), e))?;
                Ok(bytes)
            };

            if stem_norm.contains("venera") {
                out.venera = Some(load_checked(&path)?);
                matched += 1;
                continue;
            }

            if stem_norm.contains("alternate") {
                if stem_norm.ends_with("light") {
                    out.alt_light = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm.ends_with("thin") {
                    alt_thin = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm == "torusalternate" || stem_norm.ends_with("regular") {
                    out.alt_regular = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm.ends_with("semibold") {
                    out.alt_semibold = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm.ends_with("medium") {
                    alt_medium = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm.ends_with("bold") {
                    out.alt_bold = Some(load_checked(&path)?);
                    matched += 1;
                } else if stem_norm.ends_with("heavy") {
                    alt_heavy = Some(load_checked(&path)?);
                    matched += 1;
                }
                continue;
            }

            if stem_norm == "toruslight" || stem_norm.ends_with("light") {
                out.light = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torusthin" || stem_norm.ends_with("thin") {
                thin = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torusregular" || stem_norm == "torus" || stem_norm.ends_with("regular") {
                out.regular = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torussemibold" || stem_norm.ends_with("semibold") {
                out.semibold = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torusmedium" || stem_norm.ends_with("medium") {
                medium = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torusbold" || stem_norm.ends_with("bold") {
                out.bold = Some(load_checked(&path)?);
                matched += 1;
            } else if stem_norm == "torusheavy" || stem_norm.ends_with("heavy") {
                heavy = Some(load_checked(&path)?);
                matched += 1;
            }
        }

        if matched == 0 {
            return Err(format!(
                "no Torus/Venera .otf/.ttf font files found in {}",
                dir.display()
            ));
        }

        if out.light.is_none() {
            out.light = thin;
        }
        if out.semibold.is_none() {
            out.semibold = medium;
        }
        if out.bold.is_none() {
            out.bold = heavy.or_else(|| out.semibold.clone());
        }
        if out.alt_light.is_none() {
            out.alt_light = alt_thin;
        }
        if out.alt_semibold.is_none() {
            out.alt_semibold = alt_medium;
        }
        if out.alt_bold.is_none() {
            out.alt_bold = alt_heavy.or_else(|| out.alt_semibold.clone());
        }
        if out.counter.is_none() {
            out.counter = out.semibold.clone().or_else(|| out.regular.clone());
        }

        Ok(out)
    }

    /// Load an optional numeric font override (e.g. `Venera-500.otf`) from a
    /// font file or a directory (scanning top-level and 1-level subdirs for
    /// a `.otf`/`.ttf` file whose normalized stem contains `"venera"`).
    pub fn load_venera(&mut self, path: &std::path::Path) -> Result<(), String> {
        let load_checked = |p: &std::path::Path| -> Result<Vec<u8>, String> {
            let bytes = std::fs::read(p)
                .map_err(|e| format!("failed to read font {}: {}", p.display(), e))?;
            ab_glyph::FontArc::try_from_vec(bytes.clone())
                .map_err(|e| format!("invalid font {}: {}", p.display(), e))?;
            Ok(bytes)
        };

        if path.is_file() {
            self.venera = Some(load_checked(path)?);
            return Ok(());
        }
        if path.is_dir() {
            let mut files = Vec::new();
            let entries = std::fs::read_dir(path)
                .map_err(|e| format!("failed to read font dir {}: {}", path.display(), e))?;
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    files.push(p);
                } else if p.is_dir() {
                    if let Ok(sub) = std::fs::read_dir(&p) {
                        for s in sub.flatten() {
                            if s.path().is_file() {
                                files.push(s.path());
                            }
                        }
                    }
                }
            }
            files.sort();
            for p in files {
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext != "otf" && ext != "ttf" {
                    continue;
                }
                let stem_norm: String = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                if stem_norm.contains("venera") {
                    self.venera = Some(load_checked(&p)?);
                    return Ok(());
                }
            }
            return Err(format!(
                "no Venera .otf/.ttf font file found in {}",
                path.display()
            ));
        }
        Err(format!("venera font path does not exist: {}", path.display()))
    }

    /// Summary of overridden weights for logging.
    pub fn summary(&self) -> String {
        let mark = |on: bool| if on { "custom" } else { "exo2" };
        let venera_mark = if self.venera.is_some() {
            "custom"
        } else if self.bold.is_some() {
            "bold"
        } else {
            "exo2"
        };
        let alt_mark = |explicit: bool, base: bool| {
            if explicit {
                "alt-file"
            } else if base {
                "ss01/auto"
            } else {
                "exo2"
            }
        };
        format!(
            "bold={}, semibold={}, regular={}, light={}, venera={}, alt=[b:{}, sb:{}, r:{}, l:{}]",
            mark(self.bold.is_some()),
            mark(self.semibold.is_some()),
            mark(self.regular.is_some()),
            mark(self.light.is_some()),
            venera_mark,
            alt_mark(self.alt_bold.is_some(), self.bold.is_some()),
            alt_mark(self.alt_semibold.is_some(), self.semibold.is_some()),
            alt_mark(self.alt_regular.is_some(), self.regular.is_some()),
            alt_mark(self.alt_light.is_some(), self.light.is_some()),
        )
    }
}

/// The five text font slots packed into the atlas (Exo 2 or user Torus family,
/// plus optional user Venera for numeric displays; falls back to `bold`).
#[derive(Clone)]
pub struct Fonts {
    /// Exo 2 Bold (emphasis, avatar placeholder).
    pub bold: TtfFont,
    /// Exo 2 SemiBold (labels, counters).
    pub semibold: TtfFont,
    /// Exo 2 Light: the score counter (`TotalScoreCounter`, Exo 2 60 Light).
    pub light: TtfFont,
    /// Numeric display font (`RankText`, `BPMCounter`, `UR`, countdown):
    /// user-supplied Venera when loaded, otherwise clones `bold`.
    pub venera: TtfFont,
    /// Exo 2 Regular: the judgement/statistic counter values.
    pub regular: TtfFont,
}
const CURSOR_TRAIL_PNG: &[u8] = include_bytes!("../assets/cursor/cursortrail.png");
const CURSOR_SMOKE_PNG: &[u8] = include_bytes!("../assets/cursor/cursor-smoke.png");

/// Built-in lazer mod icons (`osu-resources` `Textures/Icons/Mods`,
/// MIT-licensed). Index order matches `Region::ModIcon`.
pub const MOD_ICON_NAMES: [&str; 22] = [
    "easy",
    "no-fail",
    "hidden",
    "hard-rock",
    "sudden-death",
    "perfect",
    "double-time",
    "nightcore",
    "half-time",
    "flashlight",
    "spun-out",
    "classic",
    "score-v2",
    "touch-device",
    "traceable",
    "blinds",
    "daycore",
    "accuracy-challenge",
    "alternate",
    "single-tap",
    "muted",
    "no-scope",
];
const MOD_ICON_PNGS: [&[u8]; 22] = [
    include_bytes!("../assets/modicons/mod-easy.png"),
    include_bytes!("../assets/modicons/mod-no-fail.png"),
    include_bytes!("../assets/modicons/mod-hidden.png"),
    include_bytes!("../assets/modicons/mod-hard-rock.png"),
    include_bytes!("../assets/modicons/mod-sudden-death.png"),
    include_bytes!("../assets/modicons/mod-perfect.png"),
    include_bytes!("../assets/modicons/mod-double-time.png"),
    include_bytes!("../assets/modicons/mod-nightcore.png"),
    include_bytes!("../assets/modicons/mod-half-time.png"),
    include_bytes!("../assets/modicons/mod-flashlight.png"),
    include_bytes!("../assets/modicons/mod-spun-out.png"),
    include_bytes!("../assets/modicons/mod-classic.png"),
    include_bytes!("../assets/modicons/mod-score-v2.png"),
    include_bytes!("../assets/modicons/mod-touch-device.png"),
    include_bytes!("../assets/modicons/mod-traceable.png"),
    include_bytes!("../assets/modicons/mod-blinds.png"),
    include_bytes!("../assets/modicons/mod-daycore.png"),
    include_bytes!("../assets/modicons/mod-accuracy-challenge.png"),
    include_bytes!("../assets/modicons/mod-alternate.png"),
    include_bytes!("../assets/modicons/mod-single-tap.png"),
    include_bytes!("../assets/modicons/mod-muted.png"),
    include_bytes!("../assets/modicons/mod-no-scope.png"),
];
const MOD_ICON_BG_PNG: &[u8] = include_bytes!("../assets/modicons/mod-icon.png");
const REPEAT_EDGE_PNG: &[u8] = include_bytes!("../assets/cursor/repeat-edge-piece.png");
const APPROACH_CIRCLE_PNG: &[u8] = include_bytes!("../assets/cursor/approachcircle.png");
/// `osu-resources` `Textures/Gameplay/osu/spinner-glow.png`: the 1x107 white
/// ramp sampled by `sh_SpinnerGlow.fs` (the Argon spinner side-bar halo).
const SPINNER_GLOW_PNG: &[u8] = include_bytes!("../assets/spinner/spinner-glow.png");
/// `osu-resources` `Skins/Legacy/slidertickmiss@2x.png` & `sliderendmiss@2x.png`
/// (`DefaultLegacySkin` fallback for legacy skins missing these sprites).
const LEGACY_SLIDER_TICK_MISS_PNG: &[u8] = include_bytes!("../assets/legacy/slidertickmiss@2x.png");
const LEGACY_SLIDER_END_MISS_PNG: &[u8] = include_bytes!("../assets/legacy/sliderendmiss@2x.png");
/// `osu-resources` `Textures/Gameplay/osu/blinds-panel.png` (4x downscaled
/// to 328x512 RGBA for `OsuModBlinds`).
const BLINDS_PANEL_PNG: &[u8] = include_bytes!("../assets/blinds-panel.png");

/// Lazer `ResultsScreen.BACKGROUND_BLUR` (blur sigma) expressed in
/// virtual 1024x768 canvas units: 10 screen px at 1080p is
/// `10 * 768 / 1080` units (the canvas scale is height-bound at 16:9).
const RESULTS_BG_BLUR_UNITS: f32 = 10.0 * 768.0 / 1080.0;

/// Separable 3-pass box blur — the standard fast gaussian approximation.
/// `sigma` is in image pixels; the buffer is RGBA8.
fn blur_image(img: &Image, sigma: f32) -> Image {
    let mut out = img.rgba.clone();
    if sigma <= 0.05 || img.width < 2 || img.height < 2 {
        return Image { width: img.width, height: img.height, rgba: out };
    }
    // Box half-width whose triple pass matches the gaussian: one box pass
    // over [-r, r] has variance r(r+2)/6, three passes r(r+2)/2.
    let r = (((2.0 * sigma * sigma + 1.0).sqrt()) as usize).max(1);
    let (w, h) = (img.width as usize, img.height as usize);
    let mut tmp = vec![0u8; out.len()];
    for _ in 0..3 {
        box_blur_axis(&out, &mut tmp, w, h, r, true);
        box_blur_axis(&tmp, &mut out, w, h, r, false);
    }
    Image { width: img.width, height: img.height, rgba: out }
}

/// One box-blur pass along x (`horizontal`) or y on RGBA8, edge-clamped
/// (sliding window sum, O(1) per pixel).
fn box_blur_axis(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let div = (2 * r + 1) as u32;
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    for line in 0..lines {
        let base = if horizontal { line * w * 4 } else { line * 4 };
        let stride = if horizontal { 4 } else { w * 4 };
        for c in 0..4 {
            let at = |i: usize| src[base + i * stride + c] as u32;
            let mut sum: u32 = (0..=r).map(|i| at(i.min(len - 1))).sum();
            sum += at(0) * r as u32;
            for i in 0..len {
                dst[base + i * stride + c] = (sum / div) as u8;
                let add = at((i + r + 1).min(len - 1));
                let sub = at(i.saturating_sub(r));
                sum = sum + add - sub;
            }
        }
    }
}

/// Prepares a custom results-screen avatar: cover-crop to a square and
/// pre-mask the rounded corners (radius = `corner_ratio` of the side;
/// the renderer draws it over the placeholder box whose 80-unit square
/// uses `CORNER_RADIUS` 20, hence 0.25).
pub fn rounded_avatar(img: &Image, corner_ratio: f32) -> Image {
    // Cover-crop to a square (centre).
    let side = img.width.min(img.height) as i64;
    let x0 = (img.width as i64 - side) / 2;
    let y0 = (img.height as i64 - side) / 2;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    for row in 0..side {
        let src = ((y0 + row) * img.width as i64 + x0) as usize * 4;
        let dst = (row * side) as usize * 4;
        rgba[dst..dst + side as usize * 4].copy_from_slice(&img.rgba[src..src + side as usize * 4]);
    }
    // Rounded-corner alpha mask (per-pixel distance to the corner arc).
    let r = (side as f32 * corner_ratio).min(side as f32 * 0.5);
    for row in 0..side {
        for col in 0..side {
            let (x, y) = (col as f32 + 0.5, row as f32 + 0.5);
            // The nearest corner-arc centre: the point clamped into
            // [r, side - r] on both axes.
            let (cx, cy) = (x.min(side as f32 - r).max(r), y.min(side as f32 - r).max(r));
            let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
            if d > r {
                let a = ((r + 1.0 - d).clamp(0.0, 1.0) * 255.0) as u32;
                let i = (row * side + col) as usize * 4 + 3;
                rgba[i] = (rgba[i] as u32 * a / 255) as u8;
            }
        }
    }
    Image { width: side as u32, height: side as u32, rgba }
}

/// Atlas slots reserved for the storyboard composites (`--storyboard`):
/// two full-frame regions the storyboard layer renders into GPU-side
/// every frame (below = Background/Fail/Pass, above = Foreground/Overlay
/// when present). Sized to the output resolution; larger renders sample
/// the slots upscaled rather than growing the atlas.
#[derive(Clone, Copy, Debug)]
pub struct StoryboardSlots {
    pub width: u32,
    pub height: u32,
    /// Reserve the above-playfield slot too (the map's storyboard has
    /// Foreground/Overlay elements).
    pub foreground: bool,
}

/// Builds the atlas (fonts, counter digits, cursor pieces, skin
/// textures, optional background) plus the two font wrappers needed by
/// the scene builder. Skin textures are packed as `Region::Skin(i)`
/// entries and their handles handed back to the skin so its
/// `get_texture` serves atlas regions.
/// BREAKING (0.7.0): returns `(Atlas, Fonts)` — the extra Exo 2 Light /
/// Venera fonts back the results screen's score counter and rank letter.
/// `avatar_image` (`--avatar` / config `avatar`) is packed as
/// Cover-crop to the target aspect (w/h, centre crop). lazer's
/// BackgroundScreen fills the screen aspect-preserving (framework
/// `FillMode.Fill` = CSS cover): the beatmap background is pre-cropped
/// to the render aspect at atlas build, so any full-screen draw of
/// `Region::Background` [`BackgroundBlurred`] crops like lazer instead
/// of stretching. No-op when the aspect already matches.
pub fn cover_crop(img: Image, aspect: f32) -> Image {
    if !aspect.is_finite() || aspect <= 0.0 {
        return img;
    }
    let cur = img.width as f32 / img.height as f32;
    let (w, h) = if (cur - aspect).abs() < 1e-3 {
        return img;
    } else if cur > aspect {
        // Too wide: crop the width, keep every row.
        (((img.height as f32 * aspect).round() as u32).clamp(1, img.width), img.height)
    } else {
        // Too tall: crop the height, keep every column.
        (img.width, ((img.width as f32 / aspect).round() as u32).clamp(1, img.height))
    };
    let x0 = (img.width - w) / 2;
    let y0 = (img.height - h) / 2;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in y0..y0 + h {
        let s = ((row * img.width + x0) * 4) as usize;
        rgba.extend_from_slice(&img.rgba[s..s + (w * 4) as usize]);
    }
    Image { width: w, height: h, rgba }
}

/// Prepares a horizontal cover strip for the Showcase Intro: cover-crops to
/// `target_aspect` (biased slightly upward at `center_y = 0.23` so character
/// faces stay framed) and masks rounded corners.
pub fn rounded_cover_strip(img: &Image, target_aspect: f32, corner_ratio_h: f32) -> Image {
    let w = img.width;
    let h = img.height;
    let aspect = w as f32 / h.max(1) as f32;
    let (cw, ch, x0, y0) = if aspect > target_aspect {
        let cw = ((h as f32 * target_aspect).round() as u32).clamp(1, w);
        (cw, h, (w - cw) / 2, 0)
    } else {
        let ch = ((w as f32 / target_aspect).round() as u32).clamp(1, h);
        let y0 = (((h - ch) as f32 * 0.23).round() as u32).min(h - ch);
        (w, ch, 0, y0)
    };
    let r = (ch as f32 * corner_ratio_h).max(1.0);
    let mut rgba = Vec::with_capacity((cw * ch * 4) as usize);
    for row in 0..ch {
        let sy = y0 + row;
        for col in 0..cw {
            let sx = x0 + col;
            let idx = ((sy * w + sx) * 4) as usize;
            let px = col as f32 + 0.5;
            let py = row as f32 + 0.5;
            let dx = (r - px).max(px - (cw as f32 - r)).max(0.0);
            let dy = (r - py).max(py - (ch as f32 - r)).max(0.0);
            let dist = (dx * dx + dy * dy).sqrt() - r;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            let a = (img.rgba[idx + 3] as f32 * cov).round() as u8;
            rgba.extend_from_slice(&[img.rgba[idx], img.rgba[idx + 1], img.rgba[idx + 2], a]);
        }
    }
    Image { width: cw, height: ch, rgba }
}

/// Computes average perceptual luminance (0..1) of an image slice starting at
/// `y_start_frac` (`0.0` = full image, `0.55` = bottom 45%).
pub fn image_mean_luma(img: &Image, y_start_frac: f32) -> f32 {
    if img.width == 0 || img.height == 0 {
        return 0.35;
    }
    let y0 = ((img.height as f32 * y_start_frac).floor() as u32).min(img.height - 1);
    let step_x = (img.width / 64).max(1);
    let step_y = ((img.height - y0) / 36).max(1);
    let mut sum = 0.0f64;
    let mut count = 0u64;
    let mut y = y0;
    while y < img.height {
        let mut x = 0;
        while x < img.width {
            let idx = ((y * img.width + x) * 4) as usize;
            let r = img.rgba[idx] as f64 / 255.0;
            let g = img.rgba[idx + 1] as f64 / 255.0;
            let b = img.rgba[idx + 2] as f64 / 255.0;
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
            x += step_x;
        }
        y += step_y;
    }
    if count == 0 { 0.35 } else { (sum / count as f64) as f32 }
}

/// Builds the texture atlas: skin sprites, fonts, counters, `--bg`
/// (pre-cropped to `bg_aspect`, see [cover_crop]),
/// `Region::Avatar`: cover-cropped square, pre-masked rounded corners.
/// `storyboard` (`--storyboard`) reserves the full-frame storyboard
/// composite slots (`Region::Storyboard` [+ `StoryboardForeground`]).
pub fn build_atlas(
    bg_image: Option<Image>,
    bg_aspect: Option<f32>,
    avatar_image: Option<Image>,
    skin: &mut dyn skin::SkinTextureSource,
    max_dim: u32,
    storyboard: Option<StoryboardSlots>,
) -> (Atlas, Fonts) {
    build_atlas_with_fonts(bg_image, bg_aspect, avatar_image, skin, max_dim, storyboard, None)
}

/// Same as [`build_atlas`], with optional runtime font overrides (e.g.
/// user-supplied Torus `.otf`/`.ttf` weights).
pub fn build_atlas_with_fonts(
    bg_image: Option<Image>,
    bg_aspect: Option<f32>,
    avatar_image: Option<Image>,
    skin: &mut dyn skin::SkinTextureSource,
    max_dim: u32,
    storyboard: Option<StoryboardSlots>,
    font_overrides: Option<&FontOverrides>,
) -> (Atlas, Fonts) {
    build_atlas_full(bg_image, bg_aspect, avatar_image, None, skin, max_dim, storyboard, font_overrides)
}

/// Same as [`build_atlas_with_fonts`], plus an optional Showcase Intro cover
/// strip image (`Region::IntroCover`).
#[allow(clippy::too_many_arguments)]
pub fn build_atlas_full(
    bg_image: Option<Image>,
    bg_aspect: Option<f32>,
    avatar_image: Option<Image>,
    intro_cover_image: Option<Image>,
    skin: &mut dyn skin::SkinTextureSource,
    max_dim: u32,
    storyboard: Option<StoryboardSlots>,
    font_overrides: Option<&FontOverrides>,
) -> (Atlas, Fonts) {
    let bold_bytes = font_overrides.and_then(|f| f.bold.as_deref()).unwrap_or(EXO2_BOLD_FONT);
    let semibold_bytes = font_overrides.and_then(|f| f.semibold.as_deref()).unwrap_or(EXO2_SEMIBOLD_FONT);
    let light_bytes = font_overrides.and_then(|f| f.light.as_deref()).unwrap_or(EXO2_LIGHT_FONT);
    let regular_bytes = font_overrides.and_then(|f| f.regular.as_deref()).unwrap_or(EXO2_REGULAR_FONT);
    let counter_bytes = font_overrides.and_then(|f| f.counter.as_deref()).unwrap_or(semibold_bytes);

    let alt_bold_bytes = font_overrides.and_then(|f| f.alt_bold.as_deref());
    let alt_semibold_bytes = font_overrides.and_then(|f| f.alt_semibold.as_deref());
    let alt_light_bytes = font_overrides.and_then(|f| f.alt_light.as_deref());
    let alt_regular_bytes = font_overrides.and_then(|f| f.alt_regular.as_deref());

    let (mut bold, mut bold_images) = TtfFont::rasterize_with_alt(bold_bytes, alt_bold_bytes, WEIGHT_BOLD);
    let (mut semibold, mut semibold_images) =
        TtfFont::rasterize_with_alt(semibold_bytes, alt_semibold_bytes, WEIGHT_SEMIBOLD);
    let (mut light, mut light_images) = TtfFont::rasterize_with_alt(light_bytes, alt_light_bytes, WEIGHT_LIGHT);
    let mut venera_override = font_overrides
        .and_then(|f| f.venera.as_deref())
        .map(|bytes| TtfFont::rasterize(bytes, WEIGHT_VENERA));
    let (mut regular, mut regular_images) =
        TtfFont::rasterize_with_alt(regular_bytes, alt_regular_bytes, WEIGHT_REGULAR);

    let mut images: Vec<(Region, Image)> = Vec::new();
    if let Some(img) = bg_image {
        // lazer covers (aspect-fill): crop to the render aspect up front so
        // the full-screen draws in scene/results crop instead of stretch.
        let img = match bg_aspect {
            Some(a) => cover_crop(img, a),
            None => img,
        };
        // Results-screen copy: lazer's `ResultsScreen` blurs the beatmap
        // background with `BACKGROUND_BLUR = 10` (the framework blur
        // SIGMA in screen px; 10 px at 1080p = 7.11 virtual units) and
        // fades it to `Gray(0.5)`. The blur is baked here in the image's
        // own pixels so the drawn sigma is that many virtual units.
        let sigma = RESULTS_BG_BLUR_UNITS * img.width as f32 / 1365.3333;
        let blurred = blur_image(&img, sigma);
        images.push((Region::Background, img));
        images.push((Region::BackgroundBlurred, blurred));
    }
    if let Some(avatar) = avatar_image {
        images.push((Region::Avatar, rounded_avatar(&avatar, 0.25)));
    }
    if let Some(cover) = intro_cover_image {
        images.push((Region::IntroCover, rounded_cover_strip(&cover, 820.0 / 148.0, 14.0 / 148.0)));
    }
    // Storyboard composite slots: transparent placeholders — the layer
    // overwrites them GPU-side every frame (copy_texture_to_texture).
    if let Some(slots) = storyboard {
        let blank = |w, h| Image { width: w, height: h, rgba: vec![0u8; (w * h * 4) as usize] };
        images.push((Region::Storyboard, blank(slots.width, slots.height)));
        if slots.foreground {
            images.push((Region::StoryboardForeground, blank(slots.width, slots.height)));
        }
    }
    images.append(&mut bold_images);
    images.append(&mut semibold_images);
    images.append(&mut light_images);
    if let Some((_, ref mut venera_images)) = venera_override {
        images.append(venera_images);
    }
    images.append(&mut regular_images);

    // HUD counter digits: procedural segmented `argon-counter-*` sprites
    // (`0..=9`, `52x240` dot, `%`, `x`, and `wireframes` at index 13).
    for (n, img) in draw::counter_digit_images(counter_bytes).into_iter().enumerate() {
        let region = match n {
            0..=9 => Region::CounterDigit(b'0' + n as u8),
            10 => Region::CounterDot,
            11 => Region::CounterPercent,
            12 => Region::CounterX,
            _ => Region::CounterWireframe,
        };
        images.push((region, img));
    }
    {
        let (w, h, rgba) = decode_png_bytes(CURSOR_TRAIL_PNG).expect("embedded png");
        images.push((Region::CursorTrail, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(CURSOR_SMOKE_PNG).expect("embedded png");
        images.push((Region::CursorSmoke, Image { width: w, height: h, rgba }));
    }
    {
        let (break_glow, break_blur) = draw::break_arrow_images();
        images.push((Region::BreakArrowGlow, break_glow));
        images.push((Region::BreakArrowBlur, break_blur));
    }
    {
        let (w, h, rgba) = decode_png_bytes(REPEAT_EDGE_PNG).expect("embedded png");
        images.push((Region::RepeatEdge, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(APPROACH_CIRCLE_PNG).expect("embedded png");
        images.push((Region::ApproachCircle, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(SPINNER_GLOW_PNG).expect("embedded png");
        images.push((Region::SpinnerGlow, Image { width: w, height: h, rgba }));
    }
    for (i, png) in MOD_ICON_PNGS.iter().enumerate() {
        let (w, h, rgba) = decode_png_bytes(png).expect("embedded mod icon png");
        images.push((Region::ModIcon(i as u16), Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(MOD_ICON_BG_PNG).expect("embedded mod icon bg png");
        images.push((Region::ModIconBg, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(LEGACY_SLIDER_TICK_MISS_PNG).expect("embedded legacy slidertickmiss png");
        images.push((Region::LegacySliderTickMiss, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(LEGACY_SLIDER_END_MISS_PNG).expect("embedded legacy sliderendmiss png");
        images.push((Region::LegacySliderEndMiss, Image { width: w, height: h, rgba }));
    }
    {
        let (w, h, rgba) = decode_png_bytes(BLINDS_PANEL_PNG).expect("embedded blinds-panel png");
        images.push((Region::BlindsPanel, Image { width: w, height: h, rgba }));
    }

    // Skin textures (`--skin <dir>` / built-in argon sprites): decode,
    // pack, then hand the atlas handles back to the skin.
    // Skin textures (`--skin <dir>` / built-in argon sprites): decode,
    // pack, then hand the atlas handles back to the skin. Packing is
    // capped at `max_dim` per axis (the GPU texture limit of the target
    // device): the packer first widens 4096 -> max_dim, and a skin that
    // still overflows is uniformly downscaled (lazer's
    // `MaxDimensionLimitedTextureLoaderStore` semantics: the display size
    // shrinks with the pixels) until it fits.
    let skin_images = skin.texture_images();
    let mut scale = 1.0f32;
    let (atlas, skin_regions) = loop {
        let mut images = images.clone();
        let mut skin_regions: Vec<(String, SkinTexture)> = Vec::with_capacity(skin_images.len());
        for (i, (name, img)) in skin_images.iter().enumerate() {
            let region = Region::Skin(i as u32);
            let scaled = if scale >= 1.0 { img.clone() } else { skin::legacy::downscale(img, scale) };
            images.push((region, scaled.clone()));
            skin_regions.push((
                name.clone(),
                SkinTexture {
                    region,
                    width: scaled.width,
                    height: scaled.height,
                    scale_adjust: if scale >= 1.0 { 1.0 } else { scale },
                },
            ));
        }
        match Atlas::try_build(&images, max_dim) {
            Some(atlas) => break (atlas, skin_regions),
            None => {
                let new_scale = scale * 0.9;
                eprintln!(
                    "atlas: {}x{} overflow at max_dim {max_dim}, downscaling skin textures to {:.0}%",
                    max_dim, max_dim, new_scale * 100.0
                );
                scale = new_scale;
            }
        }
    };
    skin.assign_regions(&skin_regions);
    if std::env::var("ATLAS_DEBUG").is_ok() {
        for r in [Region::CounterDigit(b'5'), Region::Glyph { weight: WEIGHT_BOLD, c: 'G', em: 24 }, Region::Glyph { weight: WEIGHT_BOLD, c: 'G', em: 96 }, Region::Glyph { weight: WEIGHT_SEMIBOLD, c: '5', em: 48 }] {
            let rect = atlas.region_rect(r);
            let ink = atlas.ink(r);
            eprintln!("ATLAS {:?}: rect=({:.0},{:.0},{:.0},{:.0}) ink=({:.0},{:.0},{:.0},{:.0})", r, rect.x0, rect.y0, rect.x1, rect.y1, ink[0], ink[1], ink[2], ink[3]);
        }
    }
    bold.patch_rects(&atlas, WEIGHT_BOLD);
    semibold.patch_rects(&atlas, WEIGHT_SEMIBOLD);
    light.patch_rects(&atlas, WEIGHT_LIGHT);
    let venera = if let Some((mut v, _)) = venera_override {
        v.patch_rects(&atlas, WEIGHT_VENERA);
        v
    } else {
        bold.clone()
    };
    regular.patch_rects(&atlas, WEIGHT_REGULAR);
    if std::env::var("ATLAS_DUMP").is_ok() {
        let file = std::fs::File::create("atlas_dump.png").unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), atlas.width, atlas.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&atlas.rgba).unwrap();
        eprintln!("atlas dumped: {}x{}", atlas.width, atlas.height);
    }
    (atlas, Fonts { bold, semibold, light, venera, regular })
}

/// Decodes a PNG or JPEG file into an atlas image (RGBA).
///
/// Malformed or placeholder-empty files (some skins ship 0-byte pngs to
/// disable an element) surface as `Err` instead of panicking - the
/// framework's `TextureLoaderStore.Get` swallows decode exceptions and
/// reports the texture as missing, so callers skip them the same way.
/// ImageSharp detects the format from the file content rather than the
/// extension, so a png-extension miss retries as jpeg.
pub fn decode_image_file(path: &std::path::Path) -> Result<Image, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let lower = path.to_string_lossy().to_lowercase();
    if !lower.ends_with(".png") {
        if let Ok(img) = decode_jpeg_bytes(&bytes) {
            return Ok(img);
        }
    }
    match decode_png_bytes(&bytes) {
        Ok((w, h, rgba)) => Ok(Image { width: w, height: h, rgba }),
        Err(png_err) => decode_jpeg_bytes(&bytes)
            .map_err(|jpeg_err| format!("{}: png: {}; jpeg: {}", path.display(), png_err, jpeg_err)),
    }
}

fn decode_jpeg_bytes(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let info = decoder.info().ok_or("jpeg missing info")?;
    let (w, h) = (info.width as u32, info.height as u32);
    let rgba = match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            let mut v = Vec::with_capacity((w * h * 4) as usize);
            for px in &pixels {
                v.extend_from_slice(&[*px, *px, *px, 255]);
            }
            v
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            let mut v = Vec::with_capacity((w * h * 4) as usize);
            for px in pixels.chunks_exact(3) {
                v.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            v
        }
        other => return Err(format!("unsupported jpeg pixel format {:?}", other)),
    };
    Ok(Image { width: w, height: h, rgba })
}

pub fn decode_png_bytes(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // EXPAND: paletted (Indexed) skins decode to RGB, their tRNS chunks
    // to a real alpha channel - old skins ship both.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    // 16-bit PNGs (Photoshop-exported skins ship them, e.g. whole
    // scoreentry sets) decode to 2-byte samples; EXPAND does not reduce
    // bit depth. Take the high byte of each sample and expand to 8-bit
    // RGBA, exactly like the 8-bit paths below.
    let sixteen = info.bit_depth == png::BitDepth::Sixteen;
    match info.color_type {
        png::ColorType::Rgba if !sixteen => Ok((w, h, buf)),
        png::ColorType::Rgba => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(8) {
                rgba.extend_from_slice(&[px[0], px[2], px[4], px[6]]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::GrayscaleAlpha if !sixteen => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(2) {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(4) {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[2]]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::Grayscale if !sixteen => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in &buf {
                rgba.extend_from_slice(&[*px, *px, *px, 255]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(2) {
                rgba.extend_from_slice(&[px[0], px[0], px[0], 255]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::Rgb if !sixteen => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Ok((w, h, rgba))
        }
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for px in buf.chunks_exact(6) {
                rgba.extend_from_slice(&[px[0], px[2], px[4], 255]);
            }
            Ok((w, h, rgba))
        }
        other => Err(format!(
            "unsupported png colour type {:?} depth {:?}",
            other, info.bit_depth
        )),
    }
}

#[cfg(test)]
mod font_override_tests {
    use super::*;

    #[test]
    fn default_venera_slot_falls_back_to_exo2_bold() {
        let mut skin = skin::load_skin(None).unwrap();
        let (_atlas, fonts) = build_atlas(None, None, None, &mut skin, 4096, None);
        assert!(
            !fonts.venera.is_wide_numeric(),
            "default Exo 2 Bold fallback must not report wide Venera proportions"
        );
        for token in ["0", "5", "9", "SS", "S", "A", "B", "C", "D", "BPM", "UR"] {
            let (w, _, _) = draw::ttf_measure(&fonts.venera, token, 24.0, 0.0);
            assert!(w > 0.0, "default venera fallback missing glyph width for {token}");
        }
    }

    #[test]
    fn font_overrides_load_venera_and_from_dir() {
        let mut fo = FontOverrides::default();
        assert_eq!(fo.summary(), "bold=exo2, semibold=exo2, regular=exo2, light=exo2, venera=exo2, alt=[b:exo2, sb:exo2, r:exo2, l:exo2]");
        assert!(fo.load_venera(std::path::Path::new("/nonexistent_venera_font_xyz.otf")).is_err());

        let dir = std::env::temp_dir().join(format!("orr_venera_override_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let bad_file = dir.join("Venera-bad.otf");
        std::fs::write(&bad_file, b"not a font").unwrap();
        assert!(fo.load_venera(&bad_file).is_err());
        let _ = std::fs::remove_file(&bad_file);

        let valid_venera = dir.join("Venera-500.ttf");
        std::fs::write(&valid_venera, EXO2_BOLD_FONT).unwrap();

        fo.load_venera(&valid_venera).unwrap();
        assert!(fo.venera.is_some());
        assert!(fo.summary().contains("venera=custom"));

        let from_dir = FontOverrides::from_dir(&dir).unwrap();
        assert!(from_dir.venera.is_some());
        assert!(from_dir.bold.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
