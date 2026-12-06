# osu-replay-render

用 wgpu 渲染 osu!standard 回放的 **lib + CLI** 二合一 crate,皮肤实现
osu!lazer 的 **Argon** 默认皮肤。判定与游戏状态来自
[osu-replay-judge](../osu-replay-judge)(逐事件与 lazer 全等的判定模拟器)。
支持两种使用方式:CLI 离屏渲染出视频/PNG;作为库嵌入其他程序做
**实时预览**——离屏读回(`Renderer::render_deferred` + `read_oldest_into`)
跨平台,由宿主把 RGBA 帧送到自己的展示层;Windows 下另有
`SurfaceRenderer` 窗口直渲(`#[cfg(windows)]`,零拷贝 present,高帧率)。
OPP 两者都用:Windows 走 `SurfaceRenderer` 原生直渲(创建失败自动回退
canvas),其他平台走离屏读回 + canvas。

## 用法

```
osu_replay_render <beatmap.osu> [replay.osr] [options]
```

| 选项 | 说明 |
| --- | --- |
| `--autoplay` | **Autoplay mod**：不输入 .osr,由谱面直接生成回放（本地移植 lazer `OsuAutoGenerator`）。判定引擎照常判定生成帧（SS/满血/UR 0）;只负责生成回放,不对 HUD 做任何处理（玩家名显示 lazer 的 autoplay 署名 `osu!`） |
| `--hd <auto\|on\|off>` | Hidden 视觉覆盖：**on** 强制开启（物件提前淡出、缩圈隐藏，首个物件保留），**off** 即使回放自带 HD 也以全可见渲染，缺省 **auto** 跟随回放自身 mods。纯视觉覆盖——判定/分数仍按回放真实 mods 计算（HD 本就不影响判定）。裸 `--hd` 等价 `on`；config 键 `"hd"` 接受 `"auto"/"on"/"off"` |
| `--out <file.mp4>` | 管道输出到 ffmpeg 编码为 mp4。默认 `auto`→HEVC NVENC p1/CQ30（无 HEVC 时 H.264 NVENC p1/CQ26，无 NVENC 时 x264 superfast/CRF22）；GPU NV12 直喂，编码慢时由有界队列自然背压 |
| `--png-dir <dir>` | 输出 PNG 帧序列到目录 |
| `--size <WxH>` | 输出分辨率，默认 1920x1080 |
| `--fps <n>` | 输出帧率 1..480，默认 60（与游戏帧一一对应；其他帧率对光标做插值采样） |
| `--start <ms>` / `--end <ms>` | 渲染回放时间区间（毫秒） |
| `--score classic` | HUD 显示经典分（默认 standardised）。按 lazer `ScoringMode.Classic` 的 `GetDisplayScore`：把 standardised 总分经 `ScoreInfoExtensions.convertStandardisedToClassic` 换算（osu!std: `(objectCount² × 32.57 + 100000) × total / 1e6`），**不是** stable 的 ScoreV1。spinner 的 bonus tick（standardised 10/50）本来就在总分里，所以也会被换算（每个 tick 只增加很小的换算分，示例中约 +1）；stable 的 100/1000 直接加分没有实现 |
| `--skin <argon\|argon-pro\|dir>` | 内置皮肤**仅保留 Argon Pro**（刻意不保留普通 Argon；`argon` 与 `argon-pro` 等价，均使用无 GREAT/PERFECT 判定文字、滑条身体透明度 0.92、ArgonPro 音效）；传**皮肤目录**（解包的 .osk / 游戏 `Skins/<name>`）即启用该皮肤：玩法元素之外，**HUD 的分数/准确率/连击计数器、HP 血条（scorebar-\*，新旧两种样式）与按键计数（inputoverlay-\*）**也换用皮肤自己的贴图（lazer `LegacyScoreCounter`/`LegacyAccuracyCounter`/`LegacyDefaultComboCounter`/`LegacyHealthDisplay`/`LegacyKeyCounterDisplay` 的移植；皮肤缺哪块就回退哪块的 Argon Pro 实现，UR 条始终用本渲染器的实现） |
| `--argon-hud` | 有皮肤目录时仍强制 Argon HUD(默认皮肤提供哪块 HUD 元素就用哪块) |
| `--skin-colours` | **强制用皮肤 combo 色**覆盖谱面 `[Colours]`（stable 行为，= lazer 关闭「Beatmap skins」设定）。默认相反：谱面自带 `[Colours]` 时优先谱面色（lazer 默认行为，`LegacyBeatmapSkin` 先应答查找），皮肤 combo 色仅在谱面未配色时生效 |
| `--encoder <auto\|x264\|x265\|nvenc\|hevc-nvenc>` | 视频编码器。默认 `auto`：**hevc_nvenc p1 + CQ30 + NV12** → 不可用时 **h264_nvenc p1 + CQ26** → 再无 NVENC 用 **libx264 superfast + CRF22**（均为实测性价比档）。`hevc-nvenc` 是 HEVC 硬件编码（同档更快、文件更小，但需播放器/剪辑软件支持 HEVC）。所有路径都优先 GPU NV12 直喂，省掉 CPU swscale |
| `--preset <name>` | 编码速度档：x264/x265 用 `ultrafast/.../placebo`，NVENC 用 `p1..p7`（p1 最快、p7 最清晰）。默认 NVENC `p1`、x264 `superfast`、x265 `fast` |
| `--tune <name>` | x264 tune（`animation/film/...`）或 NVENC `hq/ll/ull`；NVENC 默认 `ull`（低延迟、最快） |
| `--crf <n>` | x264/x265 质量，默认 **22**（越大体积越小） |
| `--cq <n>` | NVENC 质量，默认 **30（HEVC）/ 26（H.264）**（与 x264 的 CRF 不等价；越大体积越小，速度基本不变） |
| `--rc <vbr\|constqp\|cbr>` | NVENC 码率控制，默认 `vbr`；`cbr` 的码率需经 `--ffmpeg-extra -b:v ...` 传入 |
| `--qp <n>` | `--rc constqp` 时的固定 QP |
| `--gop <n>` | 关键帧间隔（默认交给编码器） |
| `--ffmpeg-extra <arg>` | 追加任意 ffmpeg 参数，可重复；**最后应用**，可覆盖上面的默认 |
| `--quality <n>` | 旧参数，等价于同时设置 `--crf n` 和 `--cq n` |
| `--hud <on\|off>` | 玩法 HUD 显隐（分数/准确率/连击/血条/UR 条/按键显示/PP 计数器），默认 **on**;`off` 时玩法物件与光标照常渲染。裸 `--hud` 等价 `on`;真值别名 `true/false/1/0`。与 `--autoplay` 互相独立（autoplay 不再隐含关 HUD）。config 键为 JSON 布尔 `"hud"`;库嵌入方用 `HudState.visible` |
| `--guides <on\|off>` | UR 条的窗口引导线（判定色色轴），默认 **on**。裸 `--guides` 等价 `on`；config 键 `"guides"` |
| `--pp <on\|off>` | 实时 PP 计数器（lazer 的 legacy HUD 本没有 PP，渲染器默认给所有皮肤额外显示），默认 **on**。裸 `--pp` 等价 `on`；config 键 `"pp"`；库嵌入方用 `HudState.pp_display` |
| `--audio [file]` | 输出混入 BGM（AAC 192k）：带路径用指定文件；不带值自动取谱面 `[General] AudioFilename`（相对谱面目录）。音频位置 = 回放时间 − 偏移；负的起始位置用前置静音（adelay）补齐（复刻 lazer 负时间不播歌的行为）。DT/HT 自动 `atempo` 变速**不变调**（时长随 rate 压缩、音调保持原曲,刻意偏离游戏内变调行为）;NC 保持游戏内 `asetrate` 变速**变调**（nightcore 的升调是其本体,音效仍原速） |
| `--audio-offset <ms>` | BGM 对齐偏移，默认 **0**；需要时手动传入（内部按 lazer 语义 ×rate） |
| `--bgm-volume <0..1>` | BGM 增益,默认 **0.6**(osu! 默认 `VolumeMusic`,`OsuGame.GetFrameworkConfigDefaults` 覆盖 framework 的 1.0) |
| `--hitsounds-volume <0..1>` | 音效总线增益,默认 **0.6**(osu! 默认 `VolumeEffect`)。音效按谱面 authored 电平播放,仅在编码处以 tanh 软拐点代替硬削波 |
| `--master-volume <0..1>` | 混合后主音量,默认 **0.6**(osu! 默认 `VolumeUniversal`)。游戏链路为通道×主音量(0.6×0.6=每总线 0.36),默认下音乐+音效峰约 0.72,基本不削波;要更响的成片可提到 1.0 |
| `--hitsounds` | 导出时离线合成**单独一条音效轨**并混入输出(与 `--audio` BGM 经 `amix` 求和,`normalize=0` 保持原始比例;无 BGM 时音效轨即音轨)。复刻 lazer 游戏音频语义:仅命中判定触发(`ArmedState.Hit`,miss 不发声);音色/音量按 .osu 采样数据解析(时间点 bank/音量、对象 hitSample、滑条 edgeSounds/edgeSets;采样点取 `CONTROL_POINT_LENIENCY` 5ms 语义);圆点=hitnormal+whistle/finish/clap,滑条=头/反复/尾节点音+slidertick+跟踪期 sliderslide/sliderwhistle 循环(跟踪断开即截断);音量下限 5%、声像随物件 X(`PositionalHitsoundsLevel` 0.8)、采样**原速回放**——任何 mod 下都不变调(含 NC),DT/HT/NC 只压缩触发时机;MISS 不触发物件音,连击归零播 `combobreak`(`ComboEffects`:旧 combo>20 或首次中断,`AlwaysPlayFirstComboBreak` 默认开;该样本 ArgonPro 集没有,按查找链取 Argon 集)。音源为 **ArgonPro** 资源集(内嵌):所有 gameplay 查找都命中该集、查找链不再下落——其滑条滑动循环音(sliderslide/sliderwhistle)是空条目=**静音**,即 ArgonPro 不播滑条滑动声;头/尾/反复节点音与 slidertick 为真采样,正常播放 |
| `--bg <on\|off>` | 谱面背景图（`[Events]` 的 `0,0,"..."`，相对谱面目录，PNG/JPEG）全屏铺满，默认 **on**；裸 `--bg` 等价 `on`。**`--storyboard`/`--video` 任一开启时强制隐藏**（此开关随之无效，层自己铺满背景）；两者全关时正常生效 |
| `--bg-opacity <0..1>` | 背景不透明度，默认 **0.3** = 1 − DimLevel（lazer `OsuSetting.DimLevel` 默认 0.7，与游戏内"背景暗度"语义一致） |
| `--storyboard <on\|off>` | 渲染谱面故事板（`.osu` `[Events]` + 同目录共用 `.osb` 合并，osu! 稳定版语义；依赖 [osu-storyboard-render](../osu-storyboard-render) 库），默认 **off**；裸 `--storyboard` 等价 `on`。Background/Fail/Pass 层合成在游戏区**下方**，随背景暗度一起变暗（`--bg-opacity`；背景关闭时全亮）；Foreground/Overlay 层画在游戏区**上方**、HUD 之下，不变暗。回放渲染无失败状态，Fail/Pass 取 Pass 层。合成层分辨率取输出尺寸（封顶 1080p），逐帧 GPU 拷入图集，无回读。音效元素不渲染；`T` 触发器不激活 |
| `--video <on\|off>` | 渲染谱面**故事板视频**（`Video,offset,"file"` 元素，lazer Video 层：Background 之下、居中 cover 铺满、起始 500ms 淡入/结尾 500ms 淡出），默认 **off**；裸 `--video` 等价 `on`；config 键 `"video"`。与 `--storyboard` 相互独立：只开视频不画故事板精灵。桌面端经 **ffmpeg rawvideo（RGBA）管道**逐帧解码、按渲染时刻帧对齐上纹理 |
| `--results <secs>` | 玩法结束后追加结算界面（lazer `Screens/Ranking`）：**展开状态的 ScorePanel** 静态终帧——顶部头像/用户名条、标题/作者、准确率环（背景环 + 渐变计量表 + D~SS 分级色环 + 达成档位徽章 + 大档位字母）、总分、星数胶囊/模式图标/Mod 徽章、难度名与作者、ACCURACY/COMBO/PP 与判定统计行（GREAT/OK/MEH/MISS 及 L TICK/SLIDER TAIL/BONUS 行），底部 #333 按钮栏。背景为谱面背景图的高斯模糊副本（lazer `ResultsScreen` 的 `BACKGROUND_BLUR` σ=10px@1080p）按 `Gray(0.5)` 压暗铺满，与 lazer 一致；谱面无背景图时为清屏色。不做入场动画（准确率环/计数器直接呈终值）；rank 按 `RankFromScore` 截断 + osu! miss 降级 + HD 银牌计算。默认 **4 秒**；带音频导出时音轨自动以静音补齐到结算屏结束。`--results off` 关闭。**`--results-only`** 则完全不渲染玩法、只输出结算屏（海报/预览模式，时长同样由 `--results` 控制；单图示例：`--results-only --png-dir out --fps 1 --results 1`） |
| `--results-style <lazer\|stable>` | 结算界面样式，默认 **lazer**（展开 ScorePanel）。**stable** 画 osu!stable 结算屏：谱面背景、左上曲名、`ranking-title`、`ranking-panel`（左上 (0,102)）、分数与 300/100/50/激/喝/miss、max combo / accuracy、`ranking-graph` 打击偏移点、FC 时 `ranking-perfect`、右侧大评级（距右边缘 192px）、`selection-mod-*`。皮肤缺哪张图就用文字和色块补上。分数用经典分。config 键 `"results_style"` |
| `--avatar <image>` | 结算屏头像图片（jpg/png）：居中裁方 + 预圆角（与占位框同为 20/80 圆角），画在头像框里；不传时沿用玩家首字母占位。等价 config 键 `"avatar"` |
| `--config <file.json>` | JSON 配置文件：键与 CLI 长参数一一对应（snake_case），如 `{"avatar": "a.png", "out": "x.mp4", "results": 5, "results_only": true, "bg": true, "bg_opacity": 0.3, "skin": "dir", "size": "1920x1080", "fps": 60, "hd": "on", "hitsounds": true, "master_volume": 0.8, "ffmpeg_extra": ["-movflags", "+faststart"]}`。config 先应用，**显式 CLI 参数始终覆盖 config**（与出现顺序无关） |
| `--limit <n>` | 最多渲染 n 帧（测试用） |
| `--render-only` | 只渲染+提交，不回读、不编码；用于测 GPU 渲染时长（配合 `--limit`） |
| `--no-gpu-yuv` | 强制走 BGRA 回读（A/B 对比/验证 NV12 用） |

示例：

```
osu_replay_render map.osu replay.osr --out out.mp4
osu_replay_render map.osu replay.osr --png-dir frames --size 1280x720 --fps 30 --start 10000 --end 20000
osu_replay_render map.osu --autoplay --audio --out preview.mp4   # 谱面预览（无需回放文件）
```

改完结算屏后跑 `scripts/check-stable-results.sh`：用固定回放把 argon 和几套 legacy 皮肤各渲一张 stable 结算 PNG 到 `testset/results-check/`（该目录在 gitignore 里）。

帧时间轴与游戏内一致：60fps 时逐帧对应 lazer 的 FrameStability 游戏帧；
DT/HT 等 rate mod 的回放按真实游戏速度输出。渲染速度取决于编码器档位（本机 1080p：默认 hevc-nvenc p1/CQ30 约 707fps，
H.264 p4/CQ22 约 376fps，x264 superfast/CRF22 约 443fps；瓶颈在编码器，渲染+回读约 1.2ms/帧）。详见「渲染流水线」与「编码默认值怎么选」。

## 作为库使用（实时预览）

crate 同时提供 `[lib]`,渲染是**任意时刻 t 的纯函数**（`game::snapshot_at`
二分查找 + 光标插值），因此 seek/暂停/逐帧/倍速都是 O(1) 操作,天然适合
实时回放查看器:

```rust
use osu_replay_render::{build_atlas, draw, game, scene, surface};

// 一次性加载:判定引擎跑完整回放,得到逐帧快照时间轴。
let game = game::load("map.osu", "replay.osr")?;
let (atlas, bold, semibold) = build_atlas(None); // 可选背景图

// 方式一(跨平台,推荐):离屏渲染 + 读回 RGBA,宿主送到自己的展示层。
let mut renderer = render::Renderer::new(1280, 720, &atlas);

// 方式二(仅 Windows):窗口直渲,传 Win32 HWND,letterbox 上屏。
// let mut renderer = surface::SurfaceRenderer::new(1280, 720, &atlas, hwnd)?;
// renderer.resize(w, h);

let mut state = scene::SceneState::new(&game, 1280, 720);
let mut list = draw::DrawList::new();
let t = 12345.0; // 任意时刻,毫秒
let snap = game::snapshot_at(&game, t);
let assets = scene::Assets { atlas: &atlas, bold: &bold, semibold: &semibold };
list.clear();
state.build_frame(&game, &assets, &snap, &mut list);
list.finish();
renderer.render_deferred(&list, [0.055, 0.055, 0.075, 1.0]); // 提交本帧
if renderer.pending_len() > 0 {
    let mut bgra = Vec::new();
    renderer.read_oldest_into(&mut bgra); // 取上一帧读回(流水线,GPU 不空转)
    // BGRA(padded_row 对齐)→ RGBA(tight)后交给宿主,如 OPP 的 canvas。
}
```

- `SurfaceRenderer`（`src/surface.rs`）：复用离屏管线渲染到内部纹理,再用
  letterbox blit 上屏 + `present(Fifo)` vsync;支持任意窗口尺寸,与宿主
  WebView UI 共存（OPP 中配合 `WS_EX_TRANSPARENT` 原生子窗口实现点击穿透）。
- 帧间无状态依赖:每帧独立由 t 决定,可乱序/跳跃求值,无需快进模拟。
- `duration = snapshots.last().time`、起点 `snapshots.first().time`,
  seek 时 clamp 到该区间即可。
- 离屏读回路径（`Renderer::render` / `render_deferred` + `read_oldest`
  三缓冲流水线）保持不变,CLI 与嵌入式逐帧导出均可用。

## 已实现（Argon）

- **圆**：四层渐变圆身（外填充/外渐变/内渐变/内填充）、白描边、combo
  数字（Exo 2 Bold，替代 lazer 的 Exo 2）、approach circle、命中动画复刻
  `ArgonMainCirclePiece.updateStateTransforms`：填充层 150ms OutQuint
  隐藏、数字 75ms 消失、外渐变延迟 12.5ms 变白（80ms）后线性淡出
  （150ms）、描边弹性收缩至 0.8×（400ms OutElasticHalf）+ 800ms 颜色
  渐变；色块闪光（FlashPiece 辉光，framework EdgeEffect `Hollow=false`
  数学：内部全亮、外侧二次衰减，半径 `OBJECT_RADIUS×0.6`）150ms
  OutQuint 弹入后 150ms 弹出——**色块远早于圈消失**；整块（描边圈）
  640ms（`fade_out_time×0.8`）OutQuad 淡出，圈最后消失；miss 100ms
  快速淡出。
- **滑条**：蛇形进入/退出（`ProgressAt` 镜像语义）、深色身体 + accent
  描边（20% 带宽）、滑条球（白环 + 渐变填充 + 方向箭头，入场
  200ms OutQuint 弹入；结束时按 `ArgonSliderBall` 源码**叠加 50ms
  OutQuint 额外淡出**（"intentionally pile on an extra FadeOut to make
  it happen much faster"），箭头同时收缩至 0.9×）、follow circle
  （2.4x 展开/释放/结束动画 + tick 脉冲）、tick 分数点、折返箭头
  （白色胶囊 + FontAwesome AngleDoubleRight 双箭头：几何量取自框架
  FontAwesome5 图集（BMFont 字模 74×60 vs 单 chevron 49×81——每个
  chevron 为单字高的 60/81,中心距 ~6.2u,边缘相接不重叠），颜色
  `accentColour.Darken(4)`（组合色 ×0.2 的深色调,非纯黑）、300ms
  脉冲、首折返延迟淡入）、滑条头圆。尾部圆在
  Argon 皮肤中不可见（与 lazer 一致），身体收缩即尾动画。
- **Spinner**（按 `ArgonSpinnerDisc`/`SpinnerRotationTracker` 源码重写）：
  384u 大圆盘、25 个刻度标记（跟随**真实旋转的毫秒级阻尼**
  `Damp(0.99^elapsed_ms)` + 缓慢环境旋转；命中时额外 +180°）、弹出
  两阶段（0.5p-0.75p 到 0.3/0.2，p-1.5p 到 0.8/1.0）、顶部/底部圆弧
  （完成后 0.31→0.50 加粗，40ms 半衰期阻尼）、左右进度弧（静态背景
  完成时瞬时消失，进度弧 40ms 半衰期 + 青色辉光）、中心双环（tracking
  时 80→40 收缩，完成后冻结）、进度辉光填充（完成后每整圈脉冲闪烁）、
  SPM 计数（595ms 窗口，自首次 tracking 起淡入）、bonus 计数弹出
  （打满显示 MAX 2.8× 弹出）。
- **判定**：文字（GREAT/OK/MEH/MISS…，lazer Argon 单词风格、结果色、
  加色混合、miss 下落旋转）、环形爆炸粒子（按结果数量/距离缩放）、
  slider break 小圆点。
- **Note lock 抖动**（`ShakeContainer` / `DrawableExtensions.Shake`）：
  按下被 hit policy 拒绝（`ClickAction.Shake`：上一个物件还没判完、或
  点击落在 400ms miss 窗口之外）时物件左右抖动。判定端在
  `Engine.shakes` 记录 `(时间, 物件, 是否滑条头)`；渲染端按物件时间轴
  求偏移：`ShakeContainer.ShakeDuration = 30`、`8px`，120ms 五段
  `+8 OutSine → −8 → +8 → −8 InOutSine → 0 InSine`；同一物件在抖动中
  再次被拒会从当前偏移重新开始（framework `MoveToX` 绝对目标 + 新
  transform 截断旧序列的语义）。圆的 `ShakeContainer` 在 CS 缩放容器内，
  偏移乘物件 `Scale`，震动圆身/描边/combo 数字/approach circle。滑条头
  同时抖两个容器（`DrawableSliderHead.Shake` 再调
  `DrawableSlider.Shake`）：头部同样乘 `Scale`；body/tick/repeat/tail
  的容器没有 CS 缩放，偏移就是 8 个 playfield 单位。球与 follow circle
  在两个容器之外，不抖。
- **Follow points**（`ArgonFollowPoint` 逐元素复刻）：间距 32u 的
  双 chevron——前箭头 `GradientVertical(#FC618F→#BB1A41)` 加色混合,
  后箭头为其 `Gray(0.2)` 乘入渐变（每通道 ×0.2,近似不可见的深色
  回声）,中心错开半个 sprite（X=4,Size 8）;chevron 几何按 FA5
  ChevronRight 真实字模（臂与轴 atan(0.5/0.605)≈40°,轴向深度
  0.605×字高,描边 48/512×box）。渐进滑入 + 淡出。
- **光标**：粉渐变环 + 内白环 + 中心点 + 青色辉光，按下弹性放大；
  光标轨迹（加色、(1-age)^4 衰减、300ms 生命）。
- **HD（Hidden mod）**：复刻 `OsuModHidden`——非滑条物件（含滑条头/tick）
  淡入改为 `preempt×0.4`（滑条身体保持默认淡入以对齐 stable），圆/滑条头在
  `[start−preempt+fadeIn, +0.3×preempt]` 线性淡出（打击前 30% preempt 完全
  隐形）；滑条身体自默认淡入结束到 `EndTime` 整段 `Easing.Out` 长淡出，球与
  follow circle 不淡（球悬浮在隐形轨道上，与 lazer 一致）；tick 在
  `min(preempt−150, 1000)ms` 窗口内淡至自身时刻；spinner 在 `EndTime` 之后才
  以 `0.3×preempt` 淡出；approach circle 全部隐藏（仅全图首个非 spinner 物件
  保留，`IncreaseFirstObjectVisibility` 默认开，其缩圈淡入用 HD 调整后的
  `TimeFadeIn×2`）；折返箭头不受影响（Argon 的 repeat `CirclePiece` 为
  `Empty()`）。HD 不改变任何判定（判定端仅用于分数系数 ×1.04），mods 位来自
  回放文件自动启用。
- **HUD**：楔形块、分数/准确率/连击计数器（由内嵌 Exo 2 运行时生成的
  计数贴图 + ink 对齐度量，替代 argon-counter 官方 sprite，无线框底）、数字滚动（250ms）、连击弹出/miss
  变红、血条（judge 判定引擎的 lazer `HealthProcessor` 移植：DR 相关扣
  血表、combo 尾加成、break 段无 drain、满血模拟解 drain rate —— 见
  osu-replay-judge v0.2.0；渲染端 200ms OutQuint 平滑追宽 + 受伤闪红）、**UR 条**（水平置于屏幕底部
  居中，按 lazer `BarHitErrorMeter` 源码移植：刻度为**加色混合**判定
  色竖线（100ms 弹入至 0.6 后 5s 淡出收缩，最多 50 个）、判定色窗口
  引导线色轴（中心 Great 蓝向外 Ok 绿、Meh 黄，最外端渐隐；`--guides off`
  可关闭，默认渲染）、Great 色中心圆标记、**EMA 均值小箭头**（指数
  移动平均 0.9/0.1，800ms OutQuint 滑动指向）、条上方实时 UR 数值；
  UR 事件集与 `ScoreProcessor.unstable_rate` 完全一致（`has_windows &&
  is_hit`，offset/rate），Welford 增量累计）、**PP 计数器**
  （`ArgonPerformancePointsCounter`：ACC 正下方、整数 + 蓝色 "PP" 标签
  （Exo 2 Bold 12, Blue0），250ms 滚动；数据来自
  `rosu-pp` 的 `OsuGradualPerformance` 逐物件推进——judge 判定时间轴
  逐事件折入累计 `OsuScoreState`，每个顶层物件判完推进一次，即
  「每次判定后的实时 PP」，与 lazer 游戏内计数器每 `NewJudgement`
  重算的语义一致；**所有皮肤都显示**（对 lazer 的偏离：legacy 皮肤的
  MainHUD 容器本无 PP 计数器——legacy 布局下它挂在 legacy ACC 行下方）；
  stable 回放走 `lazer(false)` 稳定语义（tick 不计
  acc），lazer 回放计入 slider tick/repeat/tail 命中——rosu-pp 为
  lazer 计算器的移植，数值与原版"大致相同"而非逐位一致）。

## 已实现（自定义皮肤 HUD，`--skin <dir>`）

皮肤目录下,HUD 五件套按 lazer 对应组件逐行移植（坐标为 lazer
1024x768 HUD 空间,`STABLE_MAGIC_SCALE_FACTOR` 1.6 已折入常量;
皮肤缺某块元素时该块回退 argon,`--argon-hud` 可整体强制 Argon）：

- **分数计数器**（`LegacyScoreCounter`）：右上 Anchor TopRight、Scale
  0.96、边距 10,score 字体数字 FixedWidth（'5' 定宽 − ScoreOverlap）,
  按 standardised/classic 补零到 6/8 位;比例滚动（1000·|Δ| ms Out,
  首值瞬时显示不播滚动）。
- **准确率计数器**（`LegacyAccuracyCounter`）：TopRight、Scale
  0.6×0.96、边距 9/17,固定钉在分数行下方（`MainHUD` 容器回调语义）;
  `FormatAccuracy` 文本（向下取整 4 位小数防 89.9999% 显示成 90%）,
  `.`/`%`/`,`/`x` 走 `{prefix}-dot/-percent/-comma/-x` 字形,缺字形跳过
  且不推进 pen（framework `TextBuilder` 语义）。
- **连击计数器**（`LegacyDefaultComboCounter`）：左下 BottomLeft、
  Scale 1.28、边距 10,Combo 字体 `{n}x`；每次 +1 触发**加色大弹出**
  （新值文本 1.56→1 缩放、0.6→0 淡出,300ms 线性）与显示值小脉冲
  （1→1.1→1,50+50ms In/Out）,显示值在 160ms 后步进（
  `big_pop_out_duration − 140` 的调度步进）;断连按比例时长滚动归零
  （差值 ×20ms,线性）并 100ms 淡出。
- **HP 血条**（`LegacyHealthDisplay`）：`scorebar-bg` 贴屏幕左上角,
  `scorebar-colour`（可帧行）按 HP 水平裁切、200ms OutQuint 平滑追宽;
  **新样式**（皮肤提供 `scorebar-marker`）填充/圆盘 marker 按血量着色
  （>0.5 白→0.5 黑→0.2 红的插值曲线,marker ≥0.5 加色混合）,偏移
  (7.5,7.8)×1.6;**旧样式**用 `scorebar-ki/kidanger/kidanger2` 三态
  切换（0.5/0.2 阈值）,偏移 (3,10)×1.6,marker 骑在填充上沿;掉血时
  marker 加色爆闪（120ms Out,血量 ≥0.5 时爆到 2 倍）,回血时 bulge
  （1.2→0.8,150ms）。
- **按键计数**（`LegacyKeyCounterDisplay`）：右缘垂直一列 46x46 盒
  （CentreRight 锚、TopRight 原点、(0,−40)×1.6,间距 1.8）,
  `inputoverlay-background` 横条贴图旋转 90° 缩放 (1.05,1) 挂在列后;
  `inputoverlay-key` 盒子按下压扁到 0.75（160ms Out）,前两键点亮
  #ffde00、第三键 #f8009e;盒内先显示键名,首次按下后永久切换为累计
  按压次数（`scoreentry` 字体,染色 `[Colours] InputOverlayText`
  ?? 黑）;皮肤不带 entry 数字时保留键名（对 lazer 空白行为的小偏离,
  注释已标注）。

## 资产

`assets/`(全部经 `include_bytes!` 内嵌进二进制,**运行时不依赖 CWD**,
可直接被其他程序作为库调用):
- `fonts/Exo2-*.ttf` — **文字字体（唯一、内嵌、不可切换）**：Exo 2，
  SIL OFL 1.1（见 `OFL-Exo2.txt`）。与 lazer 所用 Exo 2 按权重一一对应
  （OS/2 `usWeightClass` 实测：Light 300 / Regular 400 / SemiBold 600 /
  Bold 700），所有字号/字距参数按原 Exo 2 权重调校、直接沿用；ab_glyph
  启动时按 24/48/96 三档 em 栅格化进图集。商业字体 Exo 2 不内嵌、也无
  外部导入机制。
- HUD 计数器数字**贴图**（分数/准确率/combo/PP 数值）**没有 PNG 资产**——
  启动时由 `draw::counter_digit_images` 从内嵌 Exo 2 SemiBold 直接光栅化
  （240×240 盒、数字墨高 178 的 CounterDraw 排版规格），替代 osu-resources
  的 `argon-counter-*`（CC-BY-NC 非商业许可）sprite；argonic 线框底不再
  绘制。
- `cursor/cursortrail.png` — 官方光标轨迹点。
- `cursor/cursor-smoke.png` — 官方烟迹粒子（64×64，来自 osu-resources；
  烟迹渲染实现后直接可用）。
- `spinner/spinner-glow.png` — 官方 spinner 侧弧辉光渐变条（1×107；
  lazer 中由 `ArgonSpinnerProgressArc.ProgressFill` 配合 SpinnerGlow
  shader 做径向采样——当前渲染器用加色 SDF 弧近似该辉光，此纹理留作
  后续实现对应 shader 时使用）。

> Argon/Argon-Pro 皮肤其余元素（圆、描边、辉光、滑条、spinner、光标
> 等）在 lazer 中全部为**程序化矢量绘制**（osu-resources 中除
> `argon-counter-*`、`approachcircle`、`repeat-edge-piece`、
> `cursortrail`、`cursor-smoke`、`spinner-glow` 外无 argon 纹理，
> `ring-glow`/`disc`/`number` 等仅用于 classic/legacy 皮肤，menu-cursor
> 仅菜单用），已在渲染器中以 SDF/图元逐一直接复刻，无可再提取的纹理
> 资产。

## 渲染架构

- wgpu 离屏，**无 MSAA（1x）**：圆环/圆盘/胶囊/圆弧等 SDF 图元自带
  解析式 0.75px 抗锯齿；滑条 body 用 **每体一张 R16Float SDF layer**
  预通道，再在**单个场景 pass** 里按绘制顺序合成（不再每个 body 做两次
  全屏 MSAA load/store）。纹理精灵的边缘靠图集自带的 alpha。
- 帧输出三条路：
  1. **CLI 视频**：GPU 直接把 Bgra8 场景转成 **NV12**（BT.601 limited），
     3 个 readback ring 交给 writer 线程。**任意偶宽/偶高都走 NV12**：
     宽度向上补齐到 8 的倍数做 compute，writer 按行裁回真实宽度；
     奇宽/奇高才回退 BGRA。NV12 模式下 BGRA ring 会被释放。
  2. **CLI PNG**：同步 BGRA 回读 + PNG 编码。
  3. **窗口预览**：`SurfaceRenderer` 在窗口尺寸等于场景尺寸且 surface 为
     `Bgra8Unorm` 时**直接渲进 swapchain**，跳过离屏 target + 全屏 blit；
     其他尺寸/格式保留 letterbox blit。预览不分配 readback ring。
- 编码：`nvenc`/`hevc-nvenc` 原生吃 NV12；`x264`/`x265` 也直接吃 NV12，
  不再走 CPU swscale。编码参数全部可调，默认取实测的速度/体积/画质
  平衡档（见下表）。
- 每帧 CPU 侧构建 `DrawList`：SDF 圆环/圆盘/辉光/胶囊/圆弧、纹理
  四边形、滑条身体（SDF 预通道），按 alpha/加色混合分段绘制，绘制顺序
  复刻 `OsuPlayfield` 层级（spinner → follow points → 判定爆炸 →
  物件(早者在上) → 判定文字 → approach → 光标 → HUD）。
- 游戏状态：判定引擎跑完整回放后输出逐帧快照（光标插值位置、按键、
  slider tracking、spinner 旋转/进度）+ 判定事件时间轴，渲染端据此
  求值任意时刻的视觉状态（`game::snapshot_at` 支持任意输出帧率）。

## 渲染流水线（离屏 CLI 路径）

渲染、回读、编码三级流水，渲染线程只做「构建场景 + 提交」：

1. **异步 GPU 回读**：每帧提交后，把
   `ReadbackFrame { Arc<Buffer>, SubmissionIndex, ... }` 直接交给 writer
   线程。writer 在**自己的线程**里 `map_async` →
   `poll(WaitForSubmissionIndex)` → `write_all(ffmpeg stdin)` → `unmap` →
   把 ring slot 还回渲染线程。渲染线程不再 map，也不做 8/33 MB 的整帧
   CPU 拷贝。
2. **只等该 slot 的 submission**：旧实现用 `poll(Wait)`，语义是等
   **最近一次 submit**，会把刚提交的下一帧也算进去，等于每次回读多等
   一帧 GPU。改成按 slot 的 `SubmissionIndex` 等待后，回读等待在
   1080p/4K/8K 下实测下降约 **36–49%**。
3. **双重背压**：3 个 readback slot + 深度 3 的有界 channel；编码慢时
   渲染线程阻塞在 slot/send 上，而不是让 GPU 队列或内存无限增长。
4. **PNG 模式**仍走同步 `read_oldest_into`，不启用异步 writer。

实测（i5-12500H + RTX 3050 Ti Laptop，ReI [Rain] 30–40 s，600 帧
1080p / 120 帧 4K；同一次会话内交替跑，绝对值受笔记本功耗/温度影响）：

| 配置（新代码，1080p 600 帧） | 耗时 | 文件 |
|---|---|---|
| NVENC p5 CQ18（旧默认档） | 7.3–7.7 ms/帧 | 16 MB |
| **NVENC p4 CQ22（新默认）** | **5.45–5.55 ms/帧** | **11 MB** |
| x264 medium CRF18 | 10.0–10.5 ms/帧 | 5 MB |
| **x264 veryfast CRF18** | **5.6–5.8 ms/帧** | **5 MB** |
| **HEVC NVENC p4 CQ22** | **5.0–5.1 ms/帧** | 9 MB |

4K（120 帧）：新默认 NVENC p4 CQ22 ≈ 26 ms/帧（3 MB），x264 veryfast
≈ 34 ms/帧（1 MB）。**同样的 p4/CQ22 档位下，只把输入从 BGRA 换成
GPU NV12，1080p 数据通路从 ~4.45 ms/帧降到 ~1.13 ms/帧（−75%）**；
这是 1080p 提升有限、4K 提升明显（约 −18%）的原因。

### 编码默认值怎么选

`auto`（默认）按 **HEVC NVENC → H.264 NVENC → x264** 探测，参数取实测性价比最高的组合。
以下为本机 1080p / ReI（251 s）全流程实测（RTX 3050 Ti Laptop + i5-12500H）：

| 设置 | 速度 | 251 s 体积 | 说明 |
|---|---:|---:|---|
| **hevc-nvenc p1 CQ30（默认 auto）** | ~707 fps（21 s） | 161 MB | 最快且最小；SSIM 0.991 |
| hevc-nvenc p1 CQ22 | ~703 fps（21 s） | 384 MB | 画质接近无损（SSIM 0.996） |
| nvenc p1 CQ26 | ~656 fps（23 s） | 247 MB | 仅 H.264 时的性价比档 |
| nvenc p4 CQ22 | ~376 fps（40 s） | 279 MB | 兼容性最好（旧默认） |
| hevc-nvenc p4 CQ22 | ~362 fps（42 s） | 245 MB | 同速、体积略小 |
| **x264 superfast CRF22（默认 CPU）** | ~443 fps（34 s） | 201 MB | 无 NVENC 时；比 veryfast/18 快 33% |
| x264 veryfast CRF18 | ~334 fps（45 s） | 135 MB | 体积最小 |

- **默认 `auto`**：HEVC NVENC p1/CQ30（约 707 fps、161 MB）；HEVC 不可用用
  H.264 NVENC p1/CQ26；无 NVENC 用 x264 superfast/CRF22。`--encoder nvenc`
  可强制 H.264（兼容性最好）。
- **CQ/CRF 每 +6 约减半码率**：数值越大体积越小、画质越低。CQ30/CRF22
  是体积-画质甜点；要更高画质用 CQ22/CRF18。
- **速度主要由 preset 决定**：NVENC p4→p1 约 +80%；x264 veryfast→superfast 约 +33%。
- **分段并行**：单 NVENC 引擎下收益很小（p1 双进程约 +6%，p4 无收益）；
  x264 已吃满 CPU，无收益。

### NV12 覆盖与结果验证

- **覆盖范围**：`width % 2 == 0 && height % 2 == 0` 全部走 GPU NV12，
  包括 1366×768（宽度不是 8 的倍数，compute 内补齐到 1368 后按行裁回）。
  只有奇宽/奇高才回退 BGRA。
- **性能对比**（同会话，ReI，NVENC p4 CQ22 / x264 veryfast CRF18）：

| 分辨率 / 编码器 | NV12 | BGRA | 提升 |
|---|---|---|---|
| 1366×768 NVENC | 4.23 ms/帧 | 5.60 ms/帧 | **+32%** |
| 1366×768 x264 | 5.52 ms/帧 | 6.90 ms/帧 | **+25%** |
| 1920×1080 NVENC | 5.9–6.0 ms/帧 | 7.4–7.6 ms/帧 | **+23%** |
| 1920×1080 x264 | 6.15 ms/帧 | 8.40 ms/帧 | **+37%** |
| 3840×2160 NVENC | 28.5 ms/帧 | 35.5–37.1 ms/帧 | **+27%** |
| 3840×2160 x264 | 61.4 ms/帧 | 66.8 ms/帧 | +9% |

- **正确性验证**：`scripts/check-nv12.sh <map> <replay> [size] [frames] [encoder]`
  会分别用 NV12 / `--no-gpu-yuv` 渲染同一段，检查尺寸/pix_fmt、
  near-black 帧、平均亮度、PSNR/SSIM。当前结果：

| 分辨率 / 编码器 | PSNR | SSIM | YAVG | near-black |
|---|---|---|---|---|
| 1366×768 NVENC | 54.96 dB | 0.9978 | 89.79 | 0 |
| 1920×1080 NVENC | 55.09 dB | 0.9979 | 89.77 | 0 |
| 2560×1440 NVENC | 58.55 dB | 0.9990 | 89.77 | 0 |
| 3840×2160 NVENC | 59.97 dB | 0.9993 | 89.78 | 0 |
| 1920×1080 x264 | 50.32 dB | 0.9953 | 89.79 | 0 |

  另有 `tests/nv12_validation.rs`：用高对比色块在 1280×720 / 1366×768 /
  1920×1080 上比较 BGRA 与 NV12，要求 PSNR > 32 dB 且非黑屏。
  `cargo test --release` 会一起跑。

## 故事板 / 视频层成本

故事板（`--storyboard`/`--video`）走 `osu-storyboard-render` 独立渲染器：
每帧把 640×480（宽屏扩展）场景渲进图集的 1920×1080 子矩形，再由主场景
采样。用 `--render-only` 在 1080p 下测得的**同会话增量**：

| 场景 | 渲染增量 | 默认编码端到端增量 |
|---|---|---|
| 空故事板（只有区域清屏 + atlas load/store） | **+0.6 ms/帧** | +0.2 ms/帧（多数被编码掩盖） |
| 50 个全屏级精灵（1200×671） | **+2.7 ms/帧** | +0.9 ms/帧 |
| 200 个全屏级精灵 | **+7.1 ms/帧** | +5.0 ms/帧 |
| 1000 个全屏级精灵 | **+30 ms/帧** | 渲染成为绝对瓶颈 |
| 1000 个 64×64 小精灵 | ~0 ms/帧 | ~0 |
| 720p 故事板视频 | +0.7 ms/帧 | +0.5 ms/帧 |
| 视频 + FSR | +0.9 ms/帧 | +1.1 ms/帧 |
| 视频 + Anime4K | +3.3 ms/帧 | +4.6 ms/帧 |

结论：
- **典型稀疏故事板（几十个精灵）不是瓶颈**：固定开销约 0.6 ms/帧，
  端到端大多被编码器掩盖。
- **密集/生成式故事板才是瓶颈**：成本与覆盖像素（overdraw）成正比，
  而不是 draw call 数——1000 个小精灵几乎免费，1000 个全屏精灵可达
  +30 ms/帧；200 个全屏精灵就足以超过 1080p NVENC 的编码时间。
- 故事板槽位封顶 1080p，所以 4K 输出下它的绝对成本与 1080p 接近；
  4K 基础场景更重，相对占比反而更小（50 精灵 +2.1 ms/帧）。
- 视频层本身很轻（720p +0.5 ms/帧），但 **Anime4K 视频超分** 是例外
  （+4.6 ms/帧），4K/低端 GPU 上应谨慎开启。

可优化点（`osu-storyboard-render`）：
1. 故事板改用**独立 1920×1080 纹理/纹理数组层**，不要渲进整张
   4096×2048 图集子矩形；当前 `LoadOp::Load + Store` 会触碰整张图集，
   且子矩形模式必须用巨型透明四边形清屏。独立槽位还能让图集缩小。
2. below/above 两个槽位**合并到一个 render pass**（动态 viewport），
   或提供 `render_into(&mut CommandEncoder)` 让宿主与主场景共用一次
   submit；目前每槽位独立 `queue.submit`。
3. 在 `build_draws_filtered` 增加**离屏 AABB 剔除**；alpha≤0.002 已剔除，
   但完全在 640×480 容器外的全屏精灵仍会走实例/光栅化。
4. 4K 导出可把故事板槽位降到 720p/900p 再在场景里放大（密集 SB 的
   fill 成本约降 2–2.25×），代价是故事板清晰度。
5. 视频上传从 RGBA 改 NV12（3.7→1.8 MB/帧），或对 4K 只保留 FSR、
   慎用 Anime4K。

## Autoplay 谱面预览（`--autoplay`）

`src/autoplay.rs` 是 lazer `OsuAutoGenerator` 的逐行移植
（`osu.Game.Rulesets.Osu/Replays/OsuAutoGenerator.cs`、
`OsuAutoGeneratorBase.cs`、`HasPathWithRepeatsExtensions.cs`）,
按谱面直接生成 `ReplayFrame` 序列喂给判定引擎——判定、HP、combo、
UR、光标轨迹、按键显示全部走既有回放路径,无需 .osr 文件。

保真细节:

- 移动 `Easing.Out`（框架语义 = OutQuad `t(2−t)`）,帧间隔
  `1000/60ms`;反应等待 `preempt − 100ms`（`getReactionTime`）。
- 双键交替:间隔 < 266ms（约快于 225BPM 单双）时递增
  `buttonIndex` 交替左右键;与前一帧按键冲突时强制换手并重写
  后续帧（`addHitObjectClickFrames` 的索引操作全部照抄）。
- 滑条跟随走 span 折返进度（`ProgressAt`/`SpanAt`:奇数 span 反向）,
  非简单 `position_at(j/duration)`。
- 转盘:切线入场（含原版"Y 旋转读已更新 X"的语句顺序怪癖）,
  0.05 rad/ms（≈477 RPM）,入场方向决定旋转方向,外部进入时
  改 `Easing.In` 立即起转。
- 松键帧 = 物件结束 + `KEY_UP_DELAY` 50ms（转盘再 +1ms）;
  0 spins 转盘整物件跳过;时间戳插值保序（`FindInsertionIndex`
  跳过相等时间的语义用 `partition_point` 等价实现）。
- 键位帧在游戏内表示为 `OsuAction.LeftButton/RightButton`,这里
  映射到 `ReplayFrame` 的 `left`/`right` 位。

验证:ReI [Rain]（1111 物件）autoplay 全图 = 满连 1432x、
100.00%、满血,HUD/判定特效与真回放渲染无差异。

## 依赖

- Rust (`cargo build --release`)
- ffmpeg 在 PATH（`--out` 模式需要;库/surface 路径不需要）
- 判定引擎：`osu-replay-judge`（git dependency，master 分支；HP 处理器
  双路径 + break 解析 + note-lock `Engine::shakes`）
- PP 计算：`rosu-pp`（[Apeuriox fork](https://github.com/Apeuriox/rosu-pp)
  的 `pp-rework-202607` 分支，lazer 难度/表现计算器的 Rust 移植）
- 作为库嵌入时:宿主窗口需提供原生窗口句柄(当前为 Win32 HWND;
  `raw-window-handle` 0.6)

## 开发

- 源码结构：`lib.rs`（库入口:图集构建/资产解码,全部贴图内嵌）、
  `main.rs`（CLI/编码管线）、`surface.rs`（窗口 surface 直渲 +
  letterbox blit,实时预览用）、`game.rs`（judge 输出 → 渲染
  视图 + UR/HP 时间轴）、`autoplay.rs`（lazer `OsuAutoGenerator`
  的逐行移植,`--autoplay` 谱面预览）、`scene.rs`（Argon 皮肤全部
  视觉逻辑）、`shake.rs`（note-lock 抖动波形）、`hud.rs`（计数器/血条/UR 条）、`draw.rs`（SDF
  图元/缓动/字体/图集）、`render.rs`（wgpu 离屏渲染器 + WGSL
  shader + readback 流水线）。
- 所有动画时序均以 osu!lazer 源码（`osu.Game.Rulesets.Osu/Skinning/Argon/`
  等）与 osu-framework（`Interpolation.Damp` 系列为**毫秒指数**语义）
  为准；调参前先对照源文件注释。
- 实际嵌入示例：[OPP](../OPP) 的 `src-tauri/src/live_render.rs`
  （Tauri 原生子窗口 + 播放线程 + seek/play/pause 命令,前端配合
  DOM 位置上报与可拖动进度条）。

## 许可

[MIT](LICENSE)
