# osu-replay-render

用 wgpu 渲染 osu!standard 回放的 **lib + CLI** 二合一 crate：内置 **Argon Pro** 皮肤，支持加载自定义 Legacy 皮肤（`--skin <dir>`），判定与游戏状态来自 [osu-replay-judge](https://github.com/Ohdmire/osu-replay-judge)，PP 来自 `rosu-pp`。

支持两种使用方式：
- **CLI 离线导出**：GPU 直出 NV12 管道喂给 `ffmpeg` 编码 MP4（或导出 PNG 序列）。
- **库嵌入实时预览**：跨平台离屏读回（`Renderer`）或原生窗口直渲（`SurfaceRenderer`，支持 Windows Win32 / Linux X11 & Wayland）。

## CLI 用法

```bash
osu_replay_render <beatmap.osu> [replay.osr] [options]
```

常用示例：

```bash
osu_replay_render map.osu replay.osr --out out.mp4
osu_replay_render map.osu replay.osr --png-dir frames --size 1280x720 --fps 30 --start 10000 --end 20000
osu_replay_render map.osu --autoplay --audio --hitsounds --out preview.mp4
osu_replay_render map.osu replay.osr --results-only --png-dir out --fps 1 --results 1
```

### 输出与时间轴

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--out <file.mp4>` | — | 管道输出到 `ffmpeg` 编码为 MP4 |
| `--png-dir <dir>` | — | 输出 PNG 帧序列到目录 |
| `--size <WxH>` | `1920x1080` | 输出分辨率（偶宽高走 GPU NV12，奇宽高回退 BGRA） |
| `--fps <n>` | `60` | 输出帧率（`1..480`），对光标做插值采样 |
| `--start <ms>` / `--end <ms>` | 全程 | 渲染回放时间区间（毫秒） |
| `--config <file.json>` | — | JSON 配置文件（键名为参数 `snake_case`），显式 CLI 参数始终覆盖配置 |
| `--limit <n>` | — | 最多渲染 `n` 帧（测试用） |
| `--render-only` | `off` | 只渲染并提交 GPU，不回读不编码（测渲染耗时） |
| `--no-gpu-yuv` | `off` | 禁用 GPU NV12，强制走 BGRA 回读 |

### 玩法与 Mod 视觉

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--autoplay` | `off` | 无需 `.osr`，按谱面生成 Autoplay 回放（移植 lazer `OsuAutoGenerator`） |
| `--hd <auto\|on\|off>` | `auto` | Hidden 视觉覆盖（纯视觉，不改判定/分数；裸 `--hd` 等价 `on`） |
| `--fl <auto\|on\|off>` | `auto` | Flashlight 视觉覆盖（纯视觉，裸 `--fl` 等价 `on`） |
| `--fl-follow-delay <ms>` | `120` | FL 光圈跟随延迟 |
| `--fl-size <0.5..2.0>` | `1.0` | FL 光圈大小倍率 |
| `--fl-combo-size <on\|off>` | `on` | FL 是否随连击缩小视野 |
| `--hit-anim <on\|off>` | `on` | 命中弹出动画；`off` 为 60ms 简化淡出 |
| `--snaking-in <on\|off>` | `on` | 滑条蛇形入场 |
| `--snaking-out <on\|off>` | `on` | 滑条蛇形退场 |
| `--cursor <on\|off>` | `on` | 光标与轨迹总开关 |
| `--cursor-size <0.1..2.0>` | `1.0` | 光标尺寸倍率 |
| `--cursor-trail <on\|off>` | `on` | 光标轨迹显隐 |
| `--cursor-ripples <on\|off>` | `off` | 点击光标水波纹 |

### 皮肤、背景与故事板

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--skin <argon\|argon-pro\|dir>` | `argon-pro` | 内置 Argon Pro（`argon` 与之等价），或传入解包皮肤目录（缺元素逐块回退 Argon Pro） |
| `--argon-hud` | `off` | 使用自定义皮肤目录时仍强制使用 Argon HUD |
| `--skin-colours` | `off` | 强制用皮肤 combo 色覆盖谱面 `[Colours]`（默认优先谱面色） |
| `--torus-dir <dir>` | — | 运行期加载用户本地提供的 Torus（及同目录 Venera）`.otf`/`.ttf` 字体目录（别名 `--torus-fonts` / `--font-dir`）；未指定或缺失字重时自动回退内置 Exo 2 |
| `--venera-font <path>` | — | 运行期加载用户本地提供的 Venera 字体文件或目录（别名 `--venera`）；未指定时自动回退至 `bold`（内置 Exo 2 Bold 或外挂 Torus Bold） |
| `--bg <on\|off>` | `on` | 谱面背景图显隐（`--storyboard` 或 `--video` 开启时由其层接管） |
| `--bg-opacity <0..1>` | `0.3` | 背景不透明度（`1 - DimLevel`） |
| `--break-lighten <on\|off>` | `on` | 休息段背景自动提亮 |
| `--storyboard <on\|off>` | `off` | 渲染 `.osu` `[Events]` + `.osb` 故事板（由 `osu-storyboard-render` 驱动） |
| `--video <on\|off>` | `off` | 渲染故事板视频层（与 `--storyboard` 独立，经 ffmpeg 解码） |
| `--video-hwaccel <auto\|off\|vaapi\|d3d11va\|videotoolbox\|cuda>` | `auto` | 视频解码硬解：给解码 ffmpeg 在 `-i` 前加 `-hwaccel`。`auto` 按平台选（Linux→vaapi，需 `/dev/dri/renderD128`；Windows→d3d11va；macOS→videotoolbox），`off` 为纯 CPU 解码（旧行为）；硬解起不来/无首帧时自动回退 CPU 解码，不裁视频开头。桌面解码管道输出 NV12（双平面上传 Y: R8 + UV: Rg8，GPU 按视频色彩矩阵转 RGBA；超分开启时仍走 RGBA 管道，Android MediaCodec 路径不变）。参考实测（Ryzen 7 5700U 核显，Marisa 带视频谱面 1080p 纯渲染 6001 帧）：RGBA 管道 + VAAPI 约 698 fps，NV12 管道 + VAAPI 约 784 fps（+12.4%）；CPU 解码 438→588 fps（+34%）；截帧与 RGBA 版逐像素一致 |
| `--upscale <off\|fsr\|anime4k>` | `off` | 背景图与故事板视频超分（FSR 1 / Anime4K） |
| `--kiai-flash <on\|off>` | `off` | Kiai 节拍闪烁效果 |

### HUD 与结算屏

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--hud <on\|off>` | `on` | 玩法 HUD 总开关（分数/ACC/连击/血条/UR 条/按键/PP） |
| `--score classic` | standardised | HUD 显示按 lazer `Classic` 换算后的经典分 |
| `--guides <on\|off>` | `on` | UR 条判定窗口引导线 |
| `--pp <on\|off>` | `on` | 实时 PP 计数器（基于 `rosu-pp` 逐物件推进） |
| `--bpm <on\|off>` | `on` | 实时 BPM 计数器（位于准度下方，默认 Exo 2 Bold，可通过 `--venera-font` 外挂 Venera；`--no-bpm` 关闭） |
| `--judgement-counter <on\|off>` | `on` | Argon Pro 判定计数（`GREAT / OK / MEH / MISS`；`--no-judgement-counter` 关闭） |
| `--sb-counter <auto\|on\|off>` | `auto` | 判定计数第 5 行 `SB`（SliderBreak）：`auto` 在 stable / classic 回放时自动显示，lazer / autoplay 自动隐藏；裸 `--sb-counter` 等价 `on` |
| `--song-progress <on\|off>` | `on` | Argon Pro 底部歌曲进度条与内嵌密度曲线（`--no-song-progress` 关闭） |
| `--key-flow <on\|off>` | `off` | 在按键计数器（`Z/X/C`）上方渲染 `FlowKeyCounterDisplay` 按键条状瀑布流（`--no-key-flow` 关闭） |
| `--key-flow-duration <ms>` | `500` | 按键瀑布流生长/上滑时长（`250..=4000` 实时毫秒） |
| `--offset-heatmap <on\|off>` | `off` | 玩法底部实时叠加打击偏移热力图 |
| `--results <secs\|off>` | `4` | 玩法结束后追加结算屏时长（秒）；`off` 关闭 |
| `--results-only` | `off` | 仅渲染结算屏（不渲染玩法帧） |
| `--results-style <lazer\|stable>` | `lazer` | 结算屏风格：lazer 展开 ScorePanel 或 stable 样式 |
| `--avatar <image>` | — | 结算屏自定义头像（jpg/png，自动裁方圆角） |

### 音频与音效

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--audio [file]` | — | 混入 BGM（AAC 192k）；不传路径时自动读取谱面 `AudioFilename`。DT/HT 变速不变调，NC 保持升调 |
| `--audio-offset <ms>` | `0` | BGM 手动对齐偏移 |
| `--hitsounds` | `off` | 离线合成 Argon Pro 音效轨并混入输出（支持采样 bank/音量、滑条循环、声像定位、原速播放） |
| `--bgm-volume <0..1>` | `0.6` | BGM 音量增益 |
| `--hitsounds-volume <0..1>` | `0.6` | 音效总线增益（`VolumeEffect`） |
| `--hitsounds-mixer-volume <0..1>` | `0.6` | 玩法音效混音器增益（`HitsoundVolume`） |
| `--master-volume <0..1>` | `0.6` | 混音后主音量增益（`VolumeUniversal`） |

### 视频编码

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--encoder <auto\|hevc-nvenc\|nvenc\|vaapi\|hevc-vaapi\|x264\|x265>` | `auto` | 自动探测（HEVC 优先）：`hevc_nvenc` (p1/CQ30) → `hevc_vaapi` → `h264_nvenc` (p1/CQ26) → `h264_vaapi`（VAAPI 默认 QP24，设备 `/dev/dri/renderD128`）→ `libx264` (superfast/CRF22)。显式 VAAPI 不可用时回退 x264。参考实测（Ryzen 7 5700U 核显，Marisa 带视频 1080p60 完整编码管线 6001 帧）：x264 约 140 fps，H.264 VAAPI 约 146 fps，HEVC VAAPI 约 189 fps（+35%，文件大小与 x264 相当） |
| `--preset <name>` | 自动 | NVENC `p1..p7`（默认 `p1`）；x264/x265 `ultrafast..placebo`（默认 `superfast`/`fast`）；VAAPI 数字 compression level（不填用驱动默认） |
| `--tune <name>` | 自动 | NVENC `hq\|ll\|ull`（默认 `ull`）；x264 `animation\|film\|...`；VAAPI 忽略 |
| `--cq <n>` | `30` / `26` | NVENC 质量（HEVC 默认 30，H.264 默认 26；如 22 更高画质）；VAAPI 无 `--qp` 时也作 QP |
| `--crf <n>` | `22` | x264/x265 质量（默认 22） |
| `--rc <vbr\|constqp\|cbr>` | `vbr` / VAAPI `constqp` | NVENC/VAAPI 码率控制；VAAPI `cbr` 时码率由 `--ffmpeg-extra -b:v ...` 给 |
| `--qp <n>` | VAAPI `24` | VAAPI 固定 QP；NVENC `--rc constqp` 时的固定 QP |
| `--gop <n>` | 自动 | 关键帧间隔 |
| `--ffmpeg-extra <arg>` | — | 追加任意 `ffmpeg` 参数（可重复，最后应用） |

---

## 作为库使用（实时预览）

渲染是**任意时刻 `t` 的纯函数**（`game::snapshot_at` 二分查找 + 光标插值），seek、暂停、倍速均为 O(1) 操作，适合嵌入实时预览器或壁纸程序：

```rust
use osu_replay_render::{build_atlas, CLEAR, draw, game, render, scene, skin};

// 1. 加载谱面与回放（或使用 game::load_autoplay）
let game = game::load("map.osu", "replay.osr")?;
let mut resolved_skin = skin::load_skin(None)?;
let (atlas, fonts) = build_atlas(None, None, None, &mut resolved_skin, 8192, None);

// 2. 跨平台离屏渲染器（或使用 surface::SurfaceRenderer 直渲原生窗口）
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

let t = 12345.0; // 毫秒
let snap = game::snapshot_at(&game, t);
list.clear();
state.build_frame(&game, &assets, &snap, &mut list);
list.finish();

renderer.render_deferred(&list, CLEAR);
if renderer.pending_len() > 0 {
    let mut bgra = Vec::new();
    renderer.read_oldest_into(&mut bgra);
}
```

- **窗口直渲**：`surface::SurfaceRenderer` 接收 `raw-window-handle` 0.6 窗口/显示句柄，在窗口尺寸与格式匹配时直接渲染进 swapchain，其余情况自动 letterbox blit。
- **扩展接口**：`GameData` 暴露 `preview_time`、`kiai_points` / `kiai_ranges`；`upscale_bg` 可对静态背景图做一次性 FSR / Anime4K 超分。

---

## 架构与资产

- **无 MSAA SDF 渲染**：圆环、圆盘、胶囊、圆弧等全部采用解析式抗锯齿 SDF 图元；滑条身体使用每体一张 `R16Float` SDF 预通道，在单次场景 pass 中按 `OsuPlayfield` 层级合成。
- **异步回读流水线**：CLI 视频导出使用 GPU compute 将 `Bgra8` 转为 `NV12`（BT.601 limited），经 3 槽位有界 ring 交由独立 writer 线程异步 `map_async` + `wait_for_submission_index` 写入 `ffmpeg`，渲染线程不阻塞在 CPU 拷贝。
- **内嵌资产**：`assets/` 通过 `include_bytes!` 编入二进制，运行时零外部文件依赖（可选通过 `--torus-dir` / `--venera-font` 运行期外挂 Torus / Venera 字体）。

## 资产来源与版权声明

`assets/` 目录下的资源均归属其各自版权方与上游开源许可，**不随本项目源代码的 MIT 许可一并重新授权**：

- **`assets/cursor/`、`assets/modicons/`、`assets/spinner/`、`assets/sounds/Argon/`、`assets/sounds/ArgonPro/`**：
  来源于 [ppy/osu-resources](https://github.com/ppy/osu-resources)（osu!lazer 官方皮肤纹理、Mod 图标与 Argon / Argon Pro 打击音效），**版权归 ppy Pty Ltd 所有**，遵循上游 `osu-resources` 的原始许可协议（CC BY-NC 4.0 / 各目录对应许可条款）。
- **`assets/fonts/Exo2-*.ttf` 与 `assets/fonts/OFL-Exo2.txt`**：
  开源字体 **Exo 2**（Natanael Gama），采用 SIL Open Font License 1.1（[OFL-Exo2.txt](assets/fonts/OFL-Exo2.txt)），作为默认内置文本、HUD 计数器与数值/评级回退字体。
- **Torus / Venera 字体说明（未随仓库分发）**：
  osu!lazer UI 使用的 **Torus**（商业授权字体）与 **Venera**（`Venera-500.otf`，源于 ppy/osu-web）**均不包含、不提交也不分发在本仓库中**（`.gitignore` 已屏蔽 `assets/fonts/Torus*` 与 `assets/fonts/Venera*`）。如用户自行持有相应字体文件，可通过 `--torus-dir <dir>` / `--font-dir <dir>` 与 `--venera-font <file|dir>`（或库接口 `FontOverrides::from_dir` / `FontOverrides::load_venera`）在运行期加载；未指定时默认使用内置 Exo 2（`venera` 槽位回退 `bold`）。

## 开发与验证

- **源码模块**：`lib.rs`（库入口与图集构建）、`main.rs`（CLI 与编码管线）、`game.rs`（判定时间轴与快照）、`scene.rs`（玩法与特效渲染）、`hud.rs`（HUD 组件）、`results.rs`（lazer/stable 结算屏）、`skin/`（皮肤解析与 Legacy HUD）、`hitsound.rs`（离线音效合成）、`storyboard.rs`（故事板与视频层）、`autoplay.rs`、`shake.rs`、`pp.rs`、`draw.rs`、`render.rs`、`surface.rs`。
- **预览原型**：`examples/player_window.rs`（基于 `winit` 的独立实时播放器）。
- **验证脚本**：
  - `cargo test --release`（含 `tests/nv12_validation.rs` 等单元测试）
  - `scripts/check-nv12.sh`（NV12 与 BGRA 对比及 PSNR/SSIM 校验）
  - `scripts/check-stable-results.sh`（结算屏回归截图生成到 `testset/results-check/`）

## 许可

- 本项目源代码采用 [MIT](LICENSE) 许可。
- osu! 为 **ppy Pty Ltd** 的游戏与商标；本项目为独立第三方工具，与 ppy Pty Ltd 无官方关联。
