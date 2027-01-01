# osu-replay-render

用 wgpu 渲染 osu!standard 回放的 **lib + CLI** crate：内置 **Argon Pro** 皮肤，支持自定义 Legacy 皮肤（`--skin <dir>`），判定与输入状态来自 [osu-replay-judge](https://github.com/Ohdmire/osu-replay-judge)，PP 来自 `rosu-pp`。

- **CLI 导出**：GPU 直出 NV12 管道交给 `ffmpeg` 编码 MP4，或输出 PNG 序列。
- **库嵌入**：跨平台离屏读回（`Renderer`）或原生窗口直渲（`SurfaceRenderer`）。

## CLI 用法

```bash
osu_replay_render <beatmap.osu> [replay.osr] [options]
```

```bash
osu_replay_render map.osu replay.osr --out out.mp4
osu_replay_render map.osu replay.osr --png-dir frames --size 1280x720 --fps 30 --start 10000 --end 20000
osu_replay_render map.osu --autoplay --audio --hitsounds --out preview.mp4
osu_replay_render map.osu replay.osr --results-only --png-dir out --fps 1 --results 1
```

### 输出与时间轴

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--out <file.mp4>` | — | 经 `ffmpeg` 编码输出 MP4 |
| `--png-dir <dir>` | — | 输出 PNG 序列 |
| `--size <WxH>` | `1920x1080` | 分辨率（偶宽高走 GPU NV12，奇宽高回退 BGRA） |
| `--fps <n>` | `60` | 帧率（`1..480`） |
| `--start <ms>` / `--end <ms>` | 全程 | 渲染时间区间（毫秒） |
| `--config <file.json>` | — | JSON 配置（CLI 参数优先覆盖） |
| `--limit <n>` | — | 最多渲染 `n` 帧 |
| `--probe` | `off` | 输出环境/探测信息 |
| `--render-only` | `off` | 仅提交 GPU 渲染，不回读不编码 |
| `--no-gpu-yuv` | `off` | 禁用 GPU NV12，强制 BGRA 回读 |

### 玩法与 Mod 视觉

lazer 回放自动应用 `AL` / `SG` 输入拦截（屏蔽错误按键的命中、光标扩张与水波纹，保留按键计数，并在错误按键时让光标红闪 1000ms）。

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--autoplay` | `off` | 按谱面生成 Autoplay 回放 |
| `--hd <auto\|on\|off>` | `auto` | Hidden 视觉（裸 `--hd` 等价 `on`） |
| `--tc <auto\|on\|off>` | `auto` | Traceable 视觉（支持 `--no-tc`） |
| `--fl <auto\|on\|off>` | `auto` | Flashlight 视觉 |
| `--fl-follow-delay <ms>` | `120` | FL 光圈跟随延迟 |
| `--fl-size <0.5..2.0>` | `1.0` | FL 光圈倍率 |
| `--fl-combo-size <on\|off>` | `on` | FL 是否随连击缩小视野 |
| `--bl <auto\|on\|off>` | `auto` | Blinds 视觉（支持 `--no-bl`） |
| `--ns <auto\|on\|off>` | `auto` | No Scope 视觉（支持 `--no-ns`） |
| `--hit-anim <on\|off>` | `on` | 命中动画（`off` 为 60ms 简化淡出） |
| `--snaking-in <on\|off>` | `on` | 滑条蛇形入场 |
| `--snaking-out <on\|off>` | `on` | 滑条蛇形退场 |
| `--cursor <on\|off>` | `on` | 光标与轨迹总开关 |
| `--cursor-size <0.1..2.0>` | `1.0` | 光标尺寸倍率 |
| `--cursor-trail <on\|off>` | `on` | 光标轨迹显隐 |
| `--cursor-ripples <on\|off>` | `off` | 点击水波纹 |

### 皮肤、背景与故事板

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--skin <argon\|argon-pro\|dir>` | `argon-pro` | 内置 Argon Pro，或传入解包皮肤目录（缺元素回退 Argon Pro） |
| `--argon-hud` | `off` | 使用自定义皮肤时仍用 Argon HUD |
| `--skin-colours` | `off` | 强制用皮肤 combo 色覆盖谱面 `[Colours]` |
| `--torus-dir <dir>` | — | 外挂 Torus 字体目录（别名 `--torus-fonts` / `--font-dir`，默认回退内置 Exo 2） |
| `--venera-font <path>` | — | 外挂 Venera 字体文件或目录（别名 `--venera`，默认回退 `bold`） |
| `--bg <on\|off>` | `on` | 谱面背景图显隐 |
| `--bg-opacity <0..1>` | `0.3` | 背景不透明度（`1 - DimLevel`） |
| `--break-lighten <on\|off>` | `on` | 休息段背景提亮 |
| `--storyboard <on\|off>` | `off` | 渲染 `.osu [Events]` + `.osb` 故事板 |
| `--video <on\|off>` | `off` | 渲染故事板视频层（桌面 NV12 管道解码，超分时走 RGBA） |
| `--video-hwaccel <auto\|off\|vaapi\|d3d11va\|videotoolbox\|cuda>` | `auto` | 视频硬解，不可用时自动回退 CPU |
| `--upscale <off\|fsr\|anime4k>` | `off` | 背景/视频超分（需启用 `upscale` feature） |
| `--kiai-flash <on\|off>` | `off` | Kiai 节拍闪烁 |

### HUD、开场与结算屏

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--hud <on\|off>` | `on` | 玩法 HUD 总开关 |
| `--score classic` | standardised | 显示按 `Classic` 换算的经典分 |
| `--guides <on\|off>` | `on` | UR 条判定窗口引导线 |
| `--pp <on\|off>` | `on` | 实时 PP 计数器 |
| `--bpm <on\|off>` | `on` | 实时 BPM 计数器（支持 `--no-bpm`） |
| `--judgement-counter <on\|off>` | `on` | 判定计数（支持 `--no-judgement-counter`） |
| `--sb-counter <auto\|on\|off>` | `auto` | `SB` 计数行（支持 `--no-sb-counter`） |
| `--song-progress <on\|off>` | `on` | 底部歌曲进度条（支持 `--no-song-progress`） |
| `--strain-graph <on\|off>` | — | 难度曲线显隐（支持 `--no-strain-graph`） |
| `--key-flow <on\|off>` | `off` | 按键瀑布流（支持 `--no-key-flow`） |
| `--key-flow-duration <ms>` | `500` | 瀑布流时长（`250..=4000`） |
| `--offset-heatmap <on\|off>` | `off` | 打击偏移热力图 |
| `--intro <secs\|off>` | — | 玩法前开场时长（`0..60` 秒） |
| `--intro-only` | `off` | 仅渲染开场 |
| `--intro-expanded <on\|off>` | — | 开场面板展开状态 |
| `--intro-cover <image>` / `--cover-fill` | — | 开场自定义封面与填充模式 |
| `--showcase` / `--hud-avatar <on\|off>` / `--player-name <str>` | — | 展示模式、HUD 头像与玩家名覆盖 |
| `--results <secs\|off>` | `4` | 结算屏时长（`0..300` 秒） |
| `--results-only` | `off` | 仅渲染结算屏 |
| `--results-style <lazer\|stable>` | `lazer` | 结算屏风格 |
| `--avatar <image>` | — | 自定义头像 |

### 音频与视频编码

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--audio [file]` | — | 混入 BGM（不传路径时读取谱面 `AudioFilename`，DT/HT 变速不变调，NC 升调） |
| `--audio-offset <ms>` | `0` | BGM 偏移 |
| `--hitsounds` | `off` | 合成音效轨并混入输出 |
| `--bgm-volume` / `--hitsounds-volume` / `--hitsounds-mixer-volume` / `--master-volume` | `0.6` | 各音轨音量增益（`0..1`） |
| `--encoder <auto\|hevc-nvenc\|nvenc\|vaapi\|hevc-vaapi\|x264\|x265>` | `auto` | 自动按 `hevc_nvenc → hevc_vaapi → h264_nvenc → h264_vaapi → libx264` 探测 |
| `--preset <name>` / `--tune <name>` / `--rc <vbr\|constqp\|cbr>` | 自动 | 编码器预设、调优与码率控制 |
| `--cq <n>` / `--crf <n>` / `--qp <n>` / `--gop <n>` | `30`/`26`、`22`、`24`、自动 | 质量、QP 与关键帧间隔 |
| `--ffmpeg-extra <arg>` | — | 追加任意 `ffmpeg` 参数（可重复） |

## 作为库使用

```rust
use osu_replay_render::{build_atlas, CLEAR, draw, game, render, scene, skin};

let game = game::load("map.osu", "replay.osr")?;
let mut resolved_skin = skin::load_skin(None)?;
let (atlas, fonts) = build_atlas(None, None, None, &mut resolved_skin, 8192, None);

let mut renderer = render::Renderer::new(1280, 720, &atlas);
let mut state = scene::SceneState::new(&game, 1280, 720);
let mut list = draw::DrawList::new();

let assets = scene::Assets {
    atlas: &atlas,
    bold: &fonts.bold,
    semibold: &fonts.semibold,
    light: &fonts.light,
    venera: &fonts.venera,
    regular: &fonts.regular,
    skin: &resolved_skin,
};

let snap = game::snapshot_at(&game, 12345.0);
list.clear();
state.build_frame(&game, &assets, &snap, &mut list);
list.finish();

renderer.render_deferred(&list, CLEAR);
if renderer.pending_len() > 0 {
    let mut bgra = Vec::new();
    renderer.read_oldest_into(&mut bgra);
}
```

`surface::SurfaceRenderer` 支持 `raw-window-handle` 0.6 窗口直渲；`upscale_bg` 可对静态背景做 FSR / Anime4K 超分。

## 开发与验证

- 模块：`lib.rs`、`main.rs`、`game.rs`、`scene.rs`、`hud.rs`、`intro.rs`、`results.rs`、`skin/`、`hitsound.rs`、`storyboard.rs`、`autoplay.rs`、`shake.rs`、`pp.rs`、`draw.rs`、`render.rs`、`surface.rs`。
- 架构：解析式 SDF 无 MSAA 渲染（滑条本体 `R16Float` 预通道）+ 3 槽位 GPU NV12 异步回读编码。
- 验证：`cargo test --release`、`scripts/check-nv12.sh`、`scripts/check-stable-results.sh`。

## 许可与版权

- 源代码：[MIT](LICENSE)
- `assets/` 中的纹理、图标与音效来自 [ppy/osu-resources](https://github.com/ppy/osu-resources)（CC BY-NC 4.0）
- `assets/fonts/Exo2-*.ttf` 为 **Exo 2** 字体（[SIL OFL 1.1](assets/fonts/OFL-Exo2.txt)）；Torus / Venera 未随仓库提供，可通过 `--torus-dir` / `--venera-font` 加载
