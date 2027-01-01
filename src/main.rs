//! osu_replay_render: offscreen osu! replay renderer (wgpu + Argon Pro skin).
//!
//! Usage:
//!   osu_replay_render <beatmap.osu> [replay.osr] [options]
//!
//! Options:
//!   --autoplay             Generate the replay from the beatmap (lazer
//!                          OsuAutoGenerator port) - no .osr needed
//!   --hud [on|off]         Gameplay HUD visibility, default on; `off` hides
//!                          score/accuracy/combo/health/UR bar/key overlay/
//!                          PP counter (`--hud` alone = on)
//!   --out <file.mp4>       Pipe frames to ffmpeg and encode (default if given)
//!   --png-dir <dir>        Write PNG frames to a directory instead
//!   --encoder <name>       auto (default: hevc-nvenc -> hevc-vaapi ->
//!                          nvenc -> vaapi -> x264) | x264 | x265 |
//!                          nvenc | hevc-nvenc | vaapi | hevc-vaapi
//!   --preset <name>        x264/x265 preset, NVENC p1..p7, or VAAPI
//!                          compression level (auto default: p1 NVENC /
//!                          superfast x264 / fast x265)
//!   --tune <name>          x264 tune or NVENC hq/ll/ull (NVENC default ull;
//!                          ignored by VAAPI)
//!   --crf <n>              x264/x265 quality (default 22)
//!   --cq <n>               NVENC quality (default 30 HEVC / 26 H.264);
//!                          also accepted as VAAPI QP when --qp is absent
//!   --rc vbr|constqp|cbr   NVENC/VAAPI rate control (default vbr for NVENC,
//!                          constqp for VAAPI)
//!   --qp <n>               Fixed QP for VAAPI (default 24) or NVENC
//!                          --rc constqp
//!   --gop <n>              keyframe interval
//!   --ffmpeg-extra <arg>   extra ffmpeg argument (repeatable, applied last)
//!   --render-only          Benchmark: render+submit only (no readback/encode)
//!   --no-gpu-yuv           Force BGRA readback (A/B validation of NV12)
//!   --size <WxH>           Output size (default 1920x1080)
//!   --fps <n>              Output fps (default 60; frames are sampled from
//!                          the 60fps game-frame snapshots)
//!   --start <ms>           Start time in replay ms (default: beginning)
//!   --end <ms>             End time in replay ms (default: end)
//!   --score classic        Show classic (stable-style) score
//!   --skin <dir|argon|argon-pro>
//!                          Render with built-in Argon Pro (`argon` and
//!                          `argon-pro` are equivalent aliases; plain Argon
//!                          is deliberately omitted), or a user skin: an
//!                          unpacked .osk directory (skin.ini + sprites; @2x,
//!                          animation frames and number fonts resolved like
//!                          lazer, missing elements fall back to Argon Pro)
//!   --audio-offset <ms>    BGM alignment offset (default 0)
//!   --hitsounds            Synthesize the hitsound track (user skin
//!                          samples mixed with the built-in ArgonPro set,
//!                          lazer gameplay-audio parity) and mix it into
//!                          the export, amix-summed with --audio when
//!                          present
//!   --hitsounds-volume <0..1>
//!                          Hitsound bus gain, lazer's Effect channel
//!                          (VolumeEffect, default 0.6)
//!   --hitsounds-mixer-volume <0..1>
//!                          Gameplay mixer gain (OsuSetting.HitsoundVolume
//!                          on DrawableRuleset.Audio, default 0.6);
//!                          Gameplay/combobreak sits outside that mixer
//!   --skin-colours         Force the user skin's combo colours over the
//!                          beatmap's [Colours] (stable behaviour, lazer
//!                          "Beatmap skins" off). Default: the beatmap's
//!                          colours win; the skin's only apply when the
//!                          beatmap ships none
//!   --guides [on|off]      UR bar window guide lines (default on)
//!   --pp [on|off]          Live PP counter (default on)
//!   --hit-anim [on|off]    osu! hit animations (default on; off = the
//!                          reduced-animation mode, hit circles fade over
//!                          60ms instead of the pop pieces)
//!   --offset-heatmap       Live hit-offset heatmap overlay (default
//!                          off): the results screen's AccuracyHeatmap
//!                          accumulating over gameplay
//!   --break-lighten [on|off]
//!                          Lighten the background by 0.3 during breaks
//!                          (800ms eased; lazer LightenDuringBreaks).
//!                          Default on
//!   --hd [auto|on|off]     Hidden visual override (default auto: follow the
//!                          replay's own mods)
//!   --fl [auto|on|off]     Flashlight visual override (default auto: follow the
//!                          replay's own mods; complete OsuModFlashlight overlay)
//!   --kiai-flash [on|off]  Legacy Kiai beat-synced circle flashing (intentional
//!                          opt-in implementation; default off)
//!   --bg [on|off]          Beatmap background image (default on)
//!   --storyboard [on|off]  Storyboard sprite layers (default off)
//!   --video [on|off]       Storyboard video layer (default off; frames are
//!                          decoded through an ffmpeg rawvideo pipe)
//!   --video-hwaccel <mode> Video decode hardware acceleration:
//!                          auto (default) | off | vaapi | d3d11va |
//!                          videotoolbox | cuda; auto picks by platform,
//!                          failure falls back to CPU decode
//!   --results <secs|off>   Results screen seconds appended after gameplay
//!   --results-style <lazer|stable>
//!                          Results screen look (default lazer). stable is
//!                          the osu!stable ranking panel (skin ranking-*)
//!                          (default 4; `off` disables)
//!   --results-only         Render ONLY the results screen (poster mode:
//!                          no gameplay frames; pair with --png-dir for a
//!                          single preview image, e.g. --results-only
//!                          --png-dir out --fps 1 --results 1)
//!   --limit <n>            Render at most n frames (testing)
//!   --cursor [on|off]      Cursor rendering (default on; off = no cursor
//!                          and no trail at all)

use osu_replay_render::{build_atlas_with_fonts, decode_image_file, draw, draw::Image, game, hitsound, render::{ReadbackFrame, ReadbackKind, Renderer}, scene, skin, FontOverrides};

use scene::{Assets, SceneState};

/// Hidden mod visual override.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HdMode {
    /// Follow the replay's own mods (default).
    Auto,
    /// `--hd`: force HD visuals on regardless of the replay's mods.
    On,
    /// `--hd off`: force HD visuals off even when the replay has the mod.
    Off,
}

/// Traceable mod visual override.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TcMode {
    /// Follow the replay's own mods (default).
    Auto,
    /// `--tc`: force TC visuals on regardless of the replay's mods.
    On,
    /// `--tc off` / `--no-tc`: force TC visuals off even when the replay has the mod.
    Off,
}

/// Flashlight mod visual override.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FlMode {
    /// Follow the replay's own mods (default).
    Auto,
    /// `--fl`: force FL visuals on regardless of the replay's mods.
    On,
    /// `--fl off`: force FL visuals off even when the replay has the mod.
    Off,
}

/// Blinds mod visual override.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BlMode {
    Auto,
    On,
    Off,
}

/// No Scope mod visual override.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NsMode {
    Auto,
    On,
    Off,
}

struct Options {
    out: Option<String>,
    png_dir: Option<String>,
    width: u32,
    height: u32,
    fps: f64,
    start: Option<f64>,
    end: Option<f64>,
    classic_score: Option<bool>,
    /// User skin directory (`--skin <dir>`): legacy skin rendering;
    /// `None` uses the built-in Argon Pro skin (plain Argon is
    /// deliberately omitted; `"argon"` and `"argon-pro"` both resolve here).
    skin_dir: Option<std::path::PathBuf>,
    /// auto (default: probe hevc_nvenc, hevc_vaapi, h264_nvenc,
    /// h264_vaapi, then x264; HEVC before H.264) | x264 | x265 | nvenc | hevc-nvenc |
    /// vaapi | hevc-vaapi.
    encoder: String,
    /// Backward-compatible `--quality`: sets both `crf` and `cq`.
    quality: u32,
    /// Encoder speed preset (x264/x265: medium/veryfast/...; NVENC:
    /// p1..p7; VAAPI: numeric compression level).
    preset: Option<String>,
    /// Encoder tune (x264: animation/film/...; NVENC: hq/ll/ull).
    tune: Option<String>,
    /// x264/x265 CRF.
    crf: Option<u32>,
    /// NVENC CQ (default 30 for HEVC, 26 for H.264); VAAPI QP fallback.
    cq: Option<u32>,
    /// NVENC rate control: vbr (default) | constqp | cbr.
    rc: Option<String>,
    /// Fixed QP for VAAPI (default 24) or NVENC `--rc constqp`.
    qp: Option<u32>,
    /// Keyframe interval.
    gop: Option<u32>,
    /// When set: render a single frame at this time and dump geometry JSON.
    probe: Option<f64>,
    limit: Option<usize>,
    ffmpeg_extra: Vec<String>,
    /// Benchmark: render + submit only, no readback/encode.
    render_only: bool,
    /// Force the BGRA readback path (A/B validation of the NV12 path).
    no_gpu_yuv: bool,
    /// Whether the UR bar's window guide lines (colour axis) render.
    /// Default on; `--guides off` disables them.
    guides: bool,
    /// Whether the gameplay HUD renders (score/accuracy/combo/health/UR
    /// bar/key overlay/PP counter). Default on; `--hud off` hides it all
    /// (independent of `--autoplay`, which no longer touches the HUD).
    hud: bool,
    /// Whether the live PP counter renders. Default on; `--pp off` hides it.
    pp: bool,
    /// Whether the live BPM counter renders. Default on; `--bpm off` / `--no-bpm` hides it.
    bpm: bool,
    /// Whether the Argon Pro live judgement counters render. Default on; `--judgement-counter off` / `--no-judgement-counter` hides it.
    judgement_counter: bool,
    /// `SB` (sliderbreak) row inside judgement counters (`auto | on | off`).
    /// Default `auto`: auto-enabled for stable/classic replays and hidden
    /// for lazer/autoplay replays.
    sb_counter: osu_replay_render::SbCounterMode,
    /// Whether the Argon Pro bottom song progress bar renders. Default on.
    song_progress: bool,
    /// Whether the Argon Pro difficulty/strain wave progress overlay renders. Default on.
    strain_graph: bool,
    /// Flowing key press waterfall bars aligned above the key counter
    /// (`FlowKeyCounterDisplay`, lazer PR #38760). Default off; `--key-flow` enables it.
    key_flow: bool,
    /// Flow traversal / growth duration in real-time ms (`250..=4000`, default 500).
    key_flow_duration: f64,
    /// Optional BGM muxed into the output (`--audio [file]`; without a
    /// value the beatmap's own audio is used).
    audio: Option<String>,
    /// Whether the beatmap background image renders (`--bg on|off`,
    /// default on). Force-hidden while `--storyboard`/`--video` is on
    /// (the switch has no effect there); normal otherwise.
    bg: bool,
    /// Background opacity 0..1 (lazer: 1 - DimLevel, default DimLevel 0.7).
    bg_opacity: f32,
    /// Render the beatmap storyboard sprite layers (`--storyboard`): the
    /// `.osu` Events + shared `.osb` composite, below-layers dimmed with
    /// `bg_opacity` (osu! dims the storyboard with the background;
    /// undimmed at 1.0 when the background is off), Foreground/Overlay
    /// layers over the playfield.
    storyboard: bool,
    /// Render the storyboard video layer (`--video`): independent of
    /// `--storyboard`, decoded through an ffmpeg rawvideo pipe (RGBA)
    /// and pumped frame-exact by the render loop.
    video: bool,
    /// Video decode hardware acceleration (`--video-hwaccel`, default
    /// auto): passes `-hwaccel` to the decode ffmpeg; falls back to
    /// CPU decode automatically if hardware decode fails to start.
    video_hwaccel: osu_replay_render::storyboard::VideoHwaccel,
    /// Cursor size multiplier 0.1..=2 (lazer `GameplayCursorSize`,
    /// default 1). Scales the cursor and trail for every skin path.
    cursor_size: f32,
    /// Optional manual audio offset in ms (audio file position =
    /// replay_time - offset). Default 0; `--audio-offset` overrides.
    audio_offset: Option<f64>,
    /// Optional user-supplied Torus `.otf`/`.ttf` directory (`--torus-dir <dir>`):
    /// overrides the embedded Exo 2 text & counter weights without bundling
    /// non-OFL fonts in git. `None` uses the built-in Exo 2 weights.
    torus_dir: Option<std::path::PathBuf>,
    /// Optional user-supplied Venera `.otf`/`.ttf` file or directory
    /// (`--venera-font <path>`): overrides the numeric/rank display font.
    /// `None` uses `Fonts::bold` (Exo 2 Bold or user Torus Bold).
    venera_font: Option<std::path::PathBuf>,
    /// Autoplay mod: generate the replay from the beatmap itself (lazer
    /// `OsuAutoGenerator` port) instead of reading an .osr — beatmap
    /// preview without a replay file.
    autoplay: bool,
    /// Force the Hidden mod visuals (`--hd`), overriding the replay's own
    /// mods: objects fade out before their hit time, approach circles are
    /// hidden (except the first object's). Visual only — judgement/score
    /// stay computed from the replay's actual mods (HD changes no
    /// judgement anyway).
    hd: HdMode,
    /// Force the Traceable mod visuals (`--tc [auto|on|off]` / `--no-tc`),
    /// overriding the replay's own mods. Visual only — score/PP/judgement
    /// stay computed from the replay's actual mods.
    tc: TcMode,
    /// Force the Flashlight mod visuals (`--fl [auto|on|off]`), overriding the
    /// replay's own mods. Visual only — score/judgement/rank stay from the
    /// replay's actual mods.
    fl: FlMode,
    /// Force Blinds mod visuals (`--bl [auto|on|off]` / `--no-bl`).
    bl: BlMode,
    /// Force No Scope mod visuals (`--ns [auto|on|off]` / `--no-ns`).
    ns: NsMode,
    fl_follow_delay: f64,
    fl_size: f32,
    fl_combo_size: bool,
    /// Legacy Kiai beat-synced flashing (`--kiai-flash [on|off]`).
    /// Deliberate opt-in implementation: default OFF (`false`).
    kiai_flash: bool,
    /// Synthesize the hitsound track (ArgonPro skin samples, lazer
    /// gameplay-audio parity: hit-only judgements, beatmap volumes/banks,
    /// slider loops, samples at their natural rate — no DT/HT pitch
    /// shift) and mix it into the export (`--hitsounds`).
    hitsounds: bool,
    /// Hitsound bus gain 0..1 (`--hitsounds-volume`, default 0.6 =
    /// `VolumeEffect`, see `OsuGame.GetFrameworkConfigDefaults`).
    hitsounds_volume: f32,
    /// Gameplay mixer gain 0..1 (`--hitsounds-mixer-volume`, default 0.6 =
    /// `OsuSetting.HitsoundVolume`, bound to `DrawableRuleset.Audio`). The
    /// game's hitsound chain is HitsoundVolume x VolumeEffect x
    /// VolumeUniversal; `Gameplay/combobreak` sits outside that mixer.
    hitsounds_mixer_volume: f32,
    /// BGM gain 0..1 (`--bgm-volume`, default 0.6 = `VolumeMusic`).
    bgm_volume: f32,
    /// Master gain applied to the final mixed audio 0..1
    /// (`--master-volume`, default 0.6 = `VolumeUniversal`). The game's
    /// music bus is channel x master (0.6 x 0.6); hitsounds additionally take
    /// the gameplay mixer layer.
    master_volume: f32,
    /// Force the user skin's combo colours over the beatmap's `[Colours]`
    /// (`--skin-colours`; stable behaviour, = lazer's "Beatmap skins"
    /// setting off). Default: the beatmap's colours win and the skin's
    /// only apply when the beatmap ships none.
    skin_colours: bool,
    /// Upscale mode for video frames & the background (`--upscale`).
    upscale: osu_replay_render::UpscaleMode,
    /// Keep the Argon HUD even with a user skin (`--argon-hud`); by
    /// default the skin's own score/accuracy/combo/health/key pieces are
    /// used when it provides them.
    argon_hud: bool,
    /// osu! hit animations (`--hit-anim [on|off]`, default on = lazer).
    /// Off = the reduced-animation mode (#38371): judged-hit circles
    /// fade out over 60ms instead of the pop animations.
    hit_anim: bool,
    /// Live hit-offset heatmap overlay (`--offset-heatmap`, default
    /// off): the results screen's `AccuracyHeatmap` accumulating over
    /// gameplay at the bottom centre.
    offset_heatmap: bool,
    /// Break-time background lightening (`--break-lighten [on|off]`,
    /// default on = lazer): during breaks the background dim lightens
    /// by 0.3, easing over 800ms OutQuint (lazer `LightenDuringBreaks`).
    break_lighten: bool,
    /// Cursor rendering (`--cursor [on|off]`, default on): off draws no
    /// cursor and no trail at all.
    show_cursor: bool,
    /// `OsuRulesetSetting.SnakingInSliders` (`--snaking-in`, default on).
    snaking_in: bool,
    /// `OsuRulesetSetting.SnakingOutSliders` (`--snaking-out`, default on).
    snaking_out: bool,
    /// `OsuRulesetSetting.ShowCursorTrail` (`--cursor-trail`, default on).
    show_cursor_trail: bool,
    /// `OsuRulesetSetting.ShowCursorRipples` (`--cursor-ripples`, default off).
    show_cursor_ripples: bool,
    /// Seconds of the (static, expanded) results screen appended after
    /// gameplay (`--results <secs|off>`; default 4, `off` = 0).
    results: f64,
    /// Render ONLY the results screen, no gameplay frames
    /// (`--results-only`; duration still set by `--results`).
    results_only: bool,
    /// `lazer` (default) or `stable` ranking screen (`--results-style`).
    results_style: osu_replay_render::results::ResultsStyle,
    /// Custom results-screen / HUD avatar image (`--avatar <image>` / config
    /// `avatar`): cover-cropped square with rounded corners.
    avatar: Option<String>,
    /// Showcase mode (`--showcase`): enables Showcase Intro + gameplay HUD
    /// vertical-stacked lazer avatar & username.
    showcase: bool,
    /// Gameplay HUD vertical-stacked lazer avatar + username (`--hud-avatar on|off`).
    hud_avatar: bool,
    /// Custom player name override (`--player-name <name>`).
    player_name: Option<String>,
    /// Showcase Intro duration in seconds (`--intro <secs|off>`, default 0 unless `--showcase`).
    intro_secs: f64,
    /// Render ONLY the Showcase Intro frame(s) (`--intro-only`).
    intro_only: bool,
    /// Whether `--intro-only` static poster expands the bottom beatmap specs drawer.
    intro_expanded: bool,
    /// Override full-bleed cover poster mode (`--cover-fill` / config `cover_fill`).
    /// When `None`, static `--intro-only` screenshots (`--png-dir`, no `--out`)
    /// default to the full-bleed translucent cover poster while video intros
    /// default to the opaque card style.
    intro_cover_fill: Option<bool>,
    /// Custom horizontal cover strip image for Showcase Intro (`--intro-cover <image>`).
    intro_cover: Option<String>,
    /// External Showcase Intro metadata (populated from `--config` `intro` object).
    intro_spec: osu_replay_render::intro::ShowcaseIntro,
}

#[derive(serde::Deserialize, Default)]
struct IntroJson {
    duration: Option<f64>,
    expanded: Option<bool>,
    cover_fill: Option<bool>,
    cover: Option<String>,
    player_name: Option<String>,
    pp: Option<f64>,
    fc_pp: Option<f64>,
    rank: Option<String>,
    accuracy: Option<f64>,
    max_combo: Option<i32>,
    map_max_combo: Option<i32>,
    misses: Option<i32>,
    slider_breaks: Option<i32>,
    count_300: Option<i32>,
    count_100: Option<i32>,
    count_50: Option<i32>,
    mods: Option<Vec<String>>,
    client_mode: Option<String>,
    played_at: Option<String>,
    beatmap_id: Option<u64>,
    status: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    version: Option<String>,
    creator: Option<String>,
    stars: Option<f64>,
    cs: Option<f64>,
    ar: Option<f64>,
    od: Option<f64>,
    hp: Option<f64>,
    bpm: Option<f64>,
    length_sec: Option<u32>,
}

/// `--config <file.json>`: every key mirrors the matching CLI flag
/// (snake_case). Explicit CLI flags win over the config regardless of
/// the order they appear in.
#[derive(serde::Deserialize)]
struct ConfigJson {
    out: Option<String>,
    png_dir: Option<String>,
    size: Option<String>,
    fps: Option<f64>,
    start: Option<f64>,
    end: Option<f64>,
    score: Option<String>,
    skin: Option<String>,
    encoder: Option<String>,
    quality: Option<u32>,
    preset: Option<String>,
    tune: Option<String>,
    crf: Option<u32>,
    cq: Option<u32>,
    rc: Option<String>,
    qp: Option<u32>,
    gop: Option<u32>,
    limit: Option<usize>,
    guides: Option<bool>,
    hud: Option<bool>,
    pp: Option<bool>,
    bpm: Option<bool>,
    judgement_counter: Option<bool>,
    #[serde(alias = "slider_break_counter")]
    sb_counter: Option<serde_json::Value>,
    song_progress: Option<bool>,
    strain_graph: Option<bool>,
    #[serde(alias = "flow_key_counter")]
    key_flow: Option<bool>,
    #[serde(alias = "flow_duration")]
    key_flow_duration: Option<f64>,
    audio: Option<String>,
    bg: Option<bool>,
    bg_opacity: Option<f32>,
    storyboard: Option<bool>,
    /// `--video`: storyboard video layer on/off.
    video: Option<bool>,
    /// `--video-hwaccel`: auto|off|vaapi|d3d11va|videotoolbox|cuda.
    video_hwaccel: Option<String>,
    cursor_size: Option<f32>,
    audio_offset: Option<f64>,
    #[serde(alias = "torus_fonts", alias = "font_dir")]
    torus_dir: Option<String>,
    #[serde(alias = "venera")]
    venera_font: Option<String>,
    autoplay: Option<bool>,
    hd: Option<String>,
    tc: Option<String>,
    fl: Option<String>,
    bl: Option<String>,
    ns: Option<String>,
    fl_follow_delay: Option<f64>,
    fl_size: Option<f32>,
    fl_combo_size: Option<bool>,
    kiai_flash: Option<bool>,
    hitsounds: Option<bool>,
    hitsounds_volume: Option<f32>,
    hitsounds_mixer_volume: Option<f32>,
    bgm_volume: Option<f32>,
    master_volume: Option<f32>,
    skin_colours: Option<bool>,
    argon_hud: Option<bool>,
    hit_anim: Option<bool>,
    offset_heatmap: Option<bool>,
    break_lighten: Option<bool>,
    show_cursor: Option<bool>,
    snaking_in: Option<bool>,
    snaking_out: Option<bool>,
    show_cursor_trail: Option<bool>,
    show_cursor_ripples: Option<bool>,
    results: Option<f64>,
    results_only: Option<bool>,
    results_style: Option<String>,
    avatar: Option<String>,
    showcase: Option<bool>,
    hud_avatar: Option<bool>,
    player_name: Option<String>,
    intro_only: Option<bool>,
    intro_expanded: Option<bool>,
    cover_fill: Option<bool>,
    intro_cover: Option<String>,
    intro: Option<IntroJson>,
    ffmpeg_extra: Option<Vec<String>>,
}

/// `--hud <value>` / `--guides` / `--pp` / `--bg` / ...: `on`/`off`, with
/// `true`/`false`/`1`/`0` aliases (config mirrors them as JSON booleans).
fn parse_results_style(v: &str) -> Result<osu_replay_render::results::ResultsStyle, String> {
    match v {
        "lazer" => Ok(osu_replay_render::results::ResultsStyle::Lazer),
        "stable" => Ok(osu_replay_render::results::ResultsStyle::Stable),
        other => Err(format!("--results-style must be lazer or stable (got {other})")),
    }
}

fn parse_hud_value(v: &str) -> Result<bool, String> {
    match v {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        other => Err(format!("--hud must be on or off (got {})", other)),
    }
}

/// Shared optional-value matcher for the `--flag [on|off]` family: bare
/// `--flag` means on, `--flag on|off` (true/false aliases) overrides.
fn parse_on_off(args: &[String], i: &mut usize, flag: &str) -> Result<bool, String> {
    match args.get(*i + 1) {
        Some(v) if !v.starts_with("--") => {
            let v = v.clone();
            *i += 1;
            match v.as_str() {
                "on" | "true" | "1" => Ok(true),
                "off" | "false" | "0" => Ok(false),
                other => Err(format!("--{flag} must be on or off (got {other})")),
            }
        }
        _ => Ok(true),
    }
}

/// `--skin` value shared by the CLI flag and the config's `skin` key.
///
/// Deliberate implementation choice: the built-in Argon skin is exclusively
/// Argon Pro (`ArgonProSkin`); plain Argon is deliberately removed, `"argon"`
/// and `"argon-pro"` both resolve to `skin_dir = None` (Argon Pro), and
/// user legacy skin directories fall back to Argon Pro on missing elements.
fn set_skin(opts: &mut Options, skin: &str) -> Result<(), String> {
    if skin == "argon" || skin == "argon-pro" {
        opts.skin_dir = None;
    } else {
        // A user skin directory (unpacked .osk): legacy skin rendering
        // with per-element Argon Pro fallbacks.
        let p = std::path::Path::new(skin);
        if !p.is_dir() {
            return Err(format!("skin: not a directory: {} (or argon|argon-pro)", skin));
        }
        opts.skin_dir = Some(p.to_path_buf());
    }
    Ok(())
}

/// Applies the config over the current options (config wins over the
/// defaults; CLI wins over the config since it is applied afterwards).
fn apply_config(opts: &mut Options, c: ConfigJson) -> Result<(), String> {
    if c.out.is_some() { opts.out = c.out; }
    if c.png_dir.is_some() { opts.png_dir = c.png_dir; }
    if let Some(s) = c.size {
        let mut it = s.split('x');
        opts.width = it.next().and_then(|v| v.parse().ok()).ok_or("config size: bad WxH")?;
        opts.height = it.next().and_then(|v| v.parse().ok()).ok_or("config size: bad WxH")?;
    }
    if let Some(v) = c.fps { opts.fps = v; }
    if c.start.is_some() { opts.start = c.start; }
    if c.end.is_some() { opts.end = c.end; }
    if let Some(v) = c.score {
        match v.as_str() {
            "classic" => opts.classic_score = Some(true),
            "standardised" | "standardized" | "lazer" => opts.classic_score = Some(false),
            "auto" => opts.classic_score = None,
            _ => {}
        }
    }
    if let Some(v) = c.skin {
        set_skin(opts, &v)?;
    }
    if let Some(v) = c.encoder {
        if !matches!(v.as_str(), "auto" | "x264" | "x265" | "nvenc" | "hevc-nvenc" | "vaapi" | "hevc-vaapi") {
            return Err("config encoder must be auto, x264, x265, nvenc, hevc-nvenc, vaapi or hevc-vaapi".into());
        }
        opts.encoder = v;
    }
    if let Some(v) = c.quality {
        opts.quality = v;
        opts.crf = Some(v);
        opts.cq = Some(v);
    }
    if let Some(v) = c.preset { opts.preset = Some(v); }
    if let Some(v) = c.tune { opts.tune = Some(v); }
    if let Some(v) = c.crf { opts.crf = Some(v); }
    if let Some(v) = c.cq { opts.cq = Some(v); }
    if let Some(v) = c.rc { opts.rc = Some(v); }
    if let Some(v) = c.qp { opts.qp = Some(v); }
    if let Some(v) = c.gop { opts.gop = Some(v); }
    if let Some(v) = c.limit { opts.limit = Some(v); }
    if let Some(v) = c.guides { opts.guides = v; }
    if let Some(v) = c.hud { opts.hud = v; }
    if let Some(v) = c.pp { opts.pp = v; }
    if let Some(v) = c.bpm { opts.bpm = v; }
    if let Some(v) = c.judgement_counter { opts.judgement_counter = v; }
    if let Some(v) = c.sb_counter {
        opts.sb_counter = match v {
            serde_json::Value::Bool(true) => osu_replay_render::SbCounterMode::On,
            serde_json::Value::Bool(false) => osu_replay_render::SbCounterMode::Off,
            serde_json::Value::String(s) => match s.as_str() {
                "on" => osu_replay_render::SbCounterMode::On,
                "off" => osu_replay_render::SbCounterMode::Off,
                "auto" => osu_replay_render::SbCounterMode::Auto,
                other => return Err(format!("config sb_counter must be auto, on or off (got {})", other)),
            },
            other => return Err(format!("config sb_counter must be auto, on, off or bool (got {})", other)),
        };
    }
    if let Some(v) = c.song_progress { opts.song_progress = v; }
    if let Some(v) = c.strain_graph { opts.strain_graph = v; }
    if let Some(v) = c.key_flow { opts.key_flow = v; }
    if let Some(v) = c.key_flow_duration {
        if !(250.0..=4000.0).contains(&v) {
            return Err(format!("config key_flow_duration must be within 250..=4000 (got {})", v));
        }
        opts.key_flow_duration = v;
    }
    if c.audio.is_some() { opts.audio = c.audio; }
    if let Some(v) = c.bg { opts.bg = v; }
    if let Some(v) = c.bg_opacity { opts.bg_opacity = v; }
    if let Some(v) = c.storyboard { opts.storyboard = v; }
    if let Some(v) = c.video { opts.video = v; }
    if let Some(v) = c.video_hwaccel {
        opts.video_hwaccel = osu_replay_render::storyboard::VideoHwaccel::parse(&v)
            .ok_or_else(|| format!("config video_hwaccel must be auto, off, vaapi, d3d11va, videotoolbox or cuda (got {v})"))?;
    }
    if let Some(v) = c.cursor_size { opts.cursor_size = v; }
    if c.audio_offset.is_some() { opts.audio_offset = c.audio_offset; }
    if let Some(d) = c.torus_dir { opts.torus_dir = Some(std::path::PathBuf::from(d)); }
    if let Some(v) = c.venera_font { opts.venera_font = Some(std::path::PathBuf::from(v)); }
    if let Some(true) = c.autoplay { opts.autoplay = true; }
    if let Some(v) = c.hd {
        opts.hd = match v.as_str() {
            "on" => HdMode::On,
            "off" => HdMode::Off,
            "auto" => HdMode::Auto,
            other => return Err(format!("config hd must be auto, on or off (got {})", other)),
        };
    }
    if let Some(v) = c.tc {
        opts.tc = match v.as_str() {
            "on" => TcMode::On,
            "off" => TcMode::Off,
            "auto" => TcMode::Auto,
            other => return Err(format!("config tc must be auto, on or off (got {})", other)),
        };
    }
    if let Some(v) = c.fl {
        opts.fl = match v.as_str() {
            "on" => FlMode::On,
            "off" => FlMode::Off,
            "auto" => FlMode::Auto,
            other => return Err(format!("config fl must be auto, on or off (got {})", other)),
        };
    }
    if let Some(v) = c.bl {
        opts.bl = match v.as_str() {
            "on" => BlMode::On,
            "off" => BlMode::Off,
            "auto" => BlMode::Auto,
            other => return Err(format!("config bl must be auto, on or off (got {})", other)),
        };
    }
    if let Some(v) = c.ns {
        opts.ns = match v.as_str() {
            "on" => NsMode::On,
            "off" => NsMode::Off,
            "auto" => NsMode::Auto,
            other => return Err(format!("config ns must be auto, on or off (got {})", other)),
        };
    }
    if let Some(v) = c.fl_follow_delay { opts.fl_follow_delay = v; }
    if let Some(v) = c.fl_size { opts.fl_size = v; }
    if let Some(v) = c.fl_combo_size { opts.fl_combo_size = v; }
    if let Some(v) = c.kiai_flash { opts.kiai_flash = v; }
    if let Some(true) = c.hitsounds { opts.hitsounds = true; }
    if let Some(v) = c.hitsounds_volume { opts.hitsounds_volume = v; }
    if let Some(v) = c.hitsounds_mixer_volume { opts.hitsounds_mixer_volume = v; }
    if let Some(v) = c.bgm_volume { opts.bgm_volume = v; }
    if let Some(v) = c.master_volume { opts.master_volume = v; }
    if let Some(true) = c.skin_colours { opts.skin_colours = true; }
    if let Some(true) = c.argon_hud { opts.argon_hud = true; }
    if let Some(v) = c.hit_anim { opts.hit_anim = v; }
    if let Some(v) = c.offset_heatmap { opts.offset_heatmap = v; }
    if let Some(v) = c.break_lighten { opts.break_lighten = v; }
    if let Some(v) = c.show_cursor { opts.show_cursor = v; }
    if let Some(v) = c.snaking_in { opts.snaking_in = v; }
    if let Some(v) = c.snaking_out { opts.snaking_out = v; }
    if let Some(v) = c.show_cursor_trail { opts.show_cursor_trail = v; }
    if let Some(v) = c.show_cursor_ripples { opts.show_cursor_ripples = v; }
    if let Some(v) = c.results { opts.results = v; }
    if let Some(true) = c.results_only {
        opts.results_only = true;
        if opts.results <= 0.0 {
            opts.results = 4.0;
        }
    }
    if c.avatar.is_some() { opts.avatar = c.avatar; }
    if let Some(true) = c.showcase {
        opts.showcase = true;
        opts.hud_avatar = true;
        if opts.intro_secs <= 0.0 {
            opts.intro_secs = 4.2;
        }
    }
    if let Some(v) = c.hud_avatar { opts.hud_avatar = v; }
    if c.player_name.is_some() { opts.player_name = c.player_name; }
    if let Some(true) = c.intro_only {
        opts.intro_only = true;
        if opts.intro_secs <= 0.0 {
            opts.intro_secs = 4.2;
        }
    }
    if let Some(v) = c.intro_expanded { opts.intro_expanded = v; }
    if let Some(v) = c.cover_fill { opts.intro_cover_fill = Some(v); }
    if c.intro_cover.is_some() { opts.intro_cover = c.intro_cover; }
    if let Some(ic) = c.intro {
        if let Some(d) = ic.duration {
            opts.intro_secs = d.max(0.0);
        } else if opts.intro_secs <= 0.0 {
            opts.intro_secs = 4.2;
        }
        if let Some(e) = ic.expanded { opts.intro_expanded = e; }
        if let Some(cf) = ic.cover_fill { opts.intro_cover_fill = Some(cf); }
        if ic.cover.is_some() { opts.intro_cover = ic.cover; }
        if ic.player_name.is_some() { opts.intro_spec.player_name = ic.player_name; }
        if ic.pp.is_some() { opts.intro_spec.pp = ic.pp; }
        if ic.fc_pp.is_some() { opts.intro_spec.fc_pp = ic.fc_pp; }
        if let Some(rk) = ic.rank {
            opts.intro_spec.rank = osu_replay_render::intro::parse_rank(&rk);
        }
        if ic.accuracy.is_some() { opts.intro_spec.accuracy = ic.accuracy; }
        if ic.max_combo.is_some() { opts.intro_spec.max_combo = ic.max_combo; }
        if ic.map_max_combo.is_some() { opts.intro_spec.map_max_combo = ic.map_max_combo; }
        if ic.misses.is_some() { opts.intro_spec.misses = ic.misses; }
        if ic.slider_breaks.is_some() { opts.intro_spec.slider_breaks = ic.slider_breaks; }
        if ic.count_300.is_some() { opts.intro_spec.count_300 = ic.count_300; }
        if ic.count_100.is_some() { opts.intro_spec.count_100 = ic.count_100; }
        if ic.count_50.is_some() { opts.intro_spec.count_50 = ic.count_50; }
        if ic.mods.is_some() { opts.intro_spec.mods = ic.mods; }
        if ic.client_mode.is_some() { opts.intro_spec.client_mode = ic.client_mode; }
        if ic.played_at.is_some() { opts.intro_spec.played_at = ic.played_at; }
        if ic.beatmap_id.is_some() { opts.intro_spec.beatmap_id = ic.beatmap_id; }
        if ic.status.is_some() { opts.intro_spec.status = ic.status; }
        if ic.title.is_some() { opts.intro_spec.title = ic.title; }
        if ic.artist.is_some() { opts.intro_spec.artist = ic.artist; }
        if ic.version.is_some() { opts.intro_spec.version = ic.version; }
        if ic.creator.is_some() { opts.intro_spec.creator = ic.creator; }
        if ic.stars.is_some() { opts.intro_spec.stars = ic.stars; }
        if ic.cs.is_some() { opts.intro_spec.cs = ic.cs; }
        if ic.ar.is_some() { opts.intro_spec.ar = ic.ar; }
        if ic.od.is_some() { opts.intro_spec.od = ic.od; }
        if ic.hp.is_some() { opts.intro_spec.hp = ic.hp; }
        if ic.bpm.is_some() { opts.intro_spec.bpm = ic.bpm; }
        if ic.length_sec.is_some() { opts.intro_spec.length_sec = ic.length_sec; }
    }
    if let Some(v) = c.results_style {
        opts.results_style = parse_results_style(&v)?;
    }
    if let Some(v) = c.ffmpeg_extra { opts.ffmpeg_extra = v; }
    Ok(())
}

/// `--help`: 简短说明 + 编码推荐（完整选项见 README）。
fn help_text() -> &'static str {
    r#"osu_replay_render <beatmap.osu> [replay.osr] [options]

常用:
  --out <file.mp4>        导出 mp4（默认 HEVC NVENC；不可用时 H.264 NVENC；再试 VAAPI；最后回退 x264）
  --size <WxH>            分辨率，默认 1920x1080
  --fps <n>               帧率，默认 60
  --start/--end <ms>      只渲染片段；--results off 不追加结算屏
  --autoplay              不用回放，由谱面生成（谱面预览）

编码（默认即实测最高性价比）:
  --encoder auto|hevc-nvenc|nvenc|vaapi|hevc-vaapi|x264|x265
                          auto：hevc_nvenc → hevc_vaapi → h264_nvenc → h264_vaapi → x264（HEVC 优先）
  --preset <name>         NVENC p1..p7（默认 p1，p1 最快 / p7 最清晰）
                          x264 ultrafast..placebo（默认 superfast）
                          VAAPI 数字 compression level（不填用驱动默认）
  --tune <name>           NVENC hq|ll|ull（默认 ull）；x264 animation|film|...
                          VAAPI 忽略
  --cq <n>                NVENC 质量，默认 30（HEVC）/ 26（H.264）
                          22 = 更高画质，34 = 更小体积；VAAPI 无 --qp 时也作 QP
  --crf <n>               x264 质量，默认 22（18 更高画质，26 更小）
  --rc/--qp/--gop         码率控制 / 固定 QP（VAAPI 默认 QP24）/ 关键帧间隔
  --ffmpeg-extra <arg>    追加任意 ffmpeg 参数（最后应用，可覆盖默认）

推荐组合:
  最快:      --encoder hevc-nvenc --preset p1 --cq 30   （约 1.9x 于旧默认 p4/CQ22；需 HEVC 播放支持）
  高画质:    --encoder hevc-nvenc --preset p1 --cq 22   或 --encoder nvenc --preset p4 --cq 22
  仅 H.264:  --encoder nvenc --preset p1 --cq 26
  VAAPI 编码: --encoder vaapi --qp 24（Linux 核显/独显，设备 /dev/dri/renderD128；不可用回退 x264）
  CPU 编码:  --encoder x264 --preset superfast --crf 22
  体积优先:  --encoder nvenc --preset p4 --cq 30

其他: --skin --audio --hitsounds --bg --storyboard --video --video-hwaccel --hud --pp --hd --fl --kiai-flash ...
      完整说明见 README.md
"#
}

fn parse_args() -> Result<(Options, String, Option<String>), String> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", help_text());
        std::process::exit(0);
    }
    // `--autoplay` (Autoplay mod, beatmap preview) makes the replay file
    // optional; positionals stay "map first, replay second, then flags".
    let autoplay = args.iter().any(|a| a == "--autoplay");
    let min_args = if autoplay { 2 } else { 3 };
    if args.len() < min_args {
        return Err(format!("usage: {} <beatmap.osu> [replay.osr] [--autoplay] [--hud on|off] [--hd auto|on|off] [--tc auto|on|off] [--bl auto|on|off] [--ns auto|on|off] [--out file.mp4] [--png-dir dir] [--size WxH] [--fps n] [--start ms] [--end ms] [--score classic] [--skin argon|argon-pro|dir] [--argon-hud] [--guides on|off] [--pp on|off] [--audio [file.mp3]] [--audio-offset ms] [--bg on|off] [--bg-opacity 0..1] [--storyboard on|off] [--video on|off] [--video-hwaccel auto|off|vaapi|d3d11va|videotoolbox|cuda] [--cursor-size 0.1..=2] [--hitsounds] [--hitsounds-volume 0..1] [--hitsounds-mixer-volume 0..1] [--skin-colours] [--upscale off|fsr|anime4k] [--results secs|off] [--results-style lazer|stable] [--results-only] [--avatar image] [--encoder auto|x264|x265|nvenc|hevc-nvenc|vaapi|hevc-vaapi] [--preset name] [--tune name] [--crf n] [--cq n] [--rc vbr|constqp|cbr] [--qp n] [--gop n] [--ffmpeg-extra arg] [--render-only] [--no-gpu-yuv] [--config file.json] [--limit n]  (--help 查看编码推荐)", args.get(0).map(|s| s.as_str()).unwrap_or("osu_replay_render")));
    }
    let map_path = args[1].clone();
    let replay_path = if autoplay { None } else { Some(args[2].clone()) };
    let mut opts = Options {
        out: None,
        png_dir: None,
        width: 1920,
        height: 1080,
        fps: 60.0,
        start: None,
        end: None,
        classic_score: None,
        skin_dir: None,
        encoder: "auto".to_string(),
        quality: 18,
        preset: None,
        tune: None,
        crf: None,
        cq: None,
        rc: None,
        qp: None,
        gop: None,
        probe: None,
        limit: None,
        ffmpeg_extra: Vec::new(),
        render_only: false,
        no_gpu_yuv: false,
        guides: true,
        hud: true,
        pp: true,
        bpm: true,
        judgement_counter: true,
        sb_counter: osu_replay_render::SbCounterMode::Auto,
        song_progress: true,
        strain_graph: true,
        key_flow: false,
        key_flow_duration: 500.0,
        audio: None,
        bg: true,
        bg_opacity: 0.3,
        storyboard: false,
        video: false,
        video_hwaccel: osu_replay_render::storyboard::VideoHwaccel::Auto,
        cursor_size: 1.0,
        audio_offset: None,
        torus_dir: None,
        venera_font: None,
        autoplay,
        hd: HdMode::Auto,
        tc: TcMode::Auto,
        fl: FlMode::Auto,
        bl: BlMode::Auto,
        ns: NsMode::Auto,
        fl_follow_delay: 120.0,
        fl_size: 1.0,
        fl_combo_size: true,
        kiai_flash: false,
        hitsounds: false,
        hitsounds_volume: 0.6,
        hitsounds_mixer_volume: 0.6,
        bgm_volume: 0.6,
        master_volume: 0.6,
        skin_colours: false,
        upscale: osu_replay_render::UpscaleMode::Off,
        argon_hud: false,
        hit_anim: true,
        offset_heatmap: false,
        break_lighten: true,
        show_cursor: true,
        snaking_in: true,
        snaking_out: true,
        show_cursor_trail: true,
        show_cursor_ripples: false,
        results: 4.0,
        results_only: false,
        results_style: osu_replay_render::results::ResultsStyle::Lazer,
        avatar: None,
        showcase: false,
        hud_avatar: false,
        player_name: None,
        intro_secs: 0.0,
        intro_only: false,
        intro_expanded: true,
        intro_cover_fill: None,
        intro_cover: None,
        intro_spec: osu_replay_render::intro::ShowcaseIntro::default(),
    };
    // `--config <file.json>` pre-pass: the JSON provides base values;
    // explicit CLI flags win over it regardless of order. Relative
    // `avatar` paths resolve against the config file's directory.
    let mut i = min_args;
    while i < args.len() {
        if args[i] == "--config" {
            i += 1;
            let path = args.get(i).ok_or("--config needs a JSON file")?;
            let text = std::fs::read_to_string(path).map_err(|e| format!("--config: cannot read {}: {}", path, e))?;
            let cfg: ConfigJson =
                serde_json::from_str(&text).map_err(|e| format!("--config: bad JSON in {}: {}", path, e))?;
            let mut cfg = cfg;
            if let Some(a) = &cfg.avatar {
                if std::path::Path::new(a).is_relative() {
                    let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("."));
                    let joined = dir.join(a);
                    if joined.exists() {
                        cfg.avatar = Some(joined.to_string_lossy().into_owned());
                    }
                }
            }
            if let Some(c_path) = &cfg.intro_cover {
                if std::path::Path::new(c_path).is_relative() {
                    let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("."));
                    let joined = dir.join(c_path);
                    if joined.exists() {
                        cfg.intro_cover = Some(joined.to_string_lossy().into_owned());
                    }
                }
            }
            if let Some(ic) = &mut cfg.intro {
                if let Some(c_path) = &ic.cover {
                    if std::path::Path::new(c_path).is_relative() {
                        let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("."));
                        let joined = dir.join(c_path);
                        if joined.exists() {
                            ic.cover = Some(joined.to_string_lossy().into_owned());
                        }
                    }
                }
            }
            apply_config(&mut opts, cfg)?;
        }
        i += 1;
    }
    let mut i = min_args;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                opts.out = args.get(i).cloned();
            }
            "--png-dir" => {
                i += 1;
                opts.png_dir = args.get(i).cloned();
            }
            "--fps" => {
                i += 1;
                opts.fps = args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --fps")?;
                if opts.fps < 1.0 || opts.fps > 480.0 {
                    return Err("--fps must be within 1..480".into());
                }
            }
            "--size" => {
                i += 1;
                let s = args.get(i).ok_or("--size needs WxH")?;
                let mut it = s.split('x');
                opts.width = it.next().and_then(|v| v.parse().ok()).ok_or("bad --size")?;
                opts.height = it.next().and_then(|v| v.parse().ok()).ok_or("bad --size")?;
            }
            "--start" => {
                i += 1;
                opts.start = args.get(i).and_then(|v| v.parse().ok());
            }
            "--end" => {
                i += 1;
                opts.end = args.get(i).and_then(|v| v.parse().ok());
            }
            "--score" => {
                i += 1;
                match args.get(i).map(|s| s.as_str()) {
                    Some("classic") => opts.classic_score = Some(true),
                    Some("standardised") | Some("standardized") | Some("lazer") => opts.classic_score = Some(false),
                    Some("auto") => opts.classic_score = None,
                    _ => {}
                }
            }
            "--skin" => {
                i += 1;
                let skin = args.get(i).cloned().ok_or("--skin needs a value")?;
                set_skin(&mut opts, &skin)?;
            }
            "--encoder" => {
                i += 1;
                let enc = args.get(i).cloned().ok_or("--encoder needs a value")?;
                if !matches!(enc.as_str(), "auto" | "x264" | "x265" | "nvenc" | "hevc-nvenc" | "vaapi" | "hevc-vaapi") {
                    return Err("--encoder must be auto, x264, x265, nvenc, hevc-nvenc, vaapi or hevc-vaapi".into());
                }
                opts.encoder = enc;
            }
            "--quality" => {
                i += 1;
                let q = args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --quality")?;
                opts.quality = q;
                opts.crf = Some(q);
                opts.cq = Some(q);
            }
            "--preset" => {
                i += 1;
                opts.preset = Some(args.get(i).cloned().ok_or("--preset needs a value")?);
            }
            "--tune" => {
                i += 1;
                opts.tune = Some(args.get(i).cloned().ok_or("--tune needs a value")?);
            }
            "--crf" => {
                i += 1;
                opts.crf = Some(args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --crf")?);
            }
            "--cq" => {
                i += 1;
                opts.cq = Some(args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --cq")?);
            }
            "--rc" => {
                i += 1;
                let rc = args.get(i).cloned().ok_or("--rc needs a value")?;
                if !matches!(rc.as_str(), "vbr" | "constqp" | "cbr") {
                    return Err("--rc must be vbr, constqp or cbr".into());
                }
                opts.rc = Some(rc);
            }
            "--qp" => {
                i += 1;
                opts.qp = Some(args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --qp")?);
            }
            "--gop" => {
                i += 1;
                opts.gop = Some(args.get(i).and_then(|v| v.parse().ok()).ok_or("bad --gop")?);
            }
            "--ffmpeg-extra" => {
                i += 1;
                opts.ffmpeg_extra.push(args.get(i).cloned().ok_or("--ffmpeg-extra needs a value")?);
            }
            "--render-only" => opts.render_only = true,
            "--no-gpu-yuv" => opts.no_gpu_yuv = true,
            "--probe" => {
                i += 1;
                opts.probe = args.get(i).and_then(|v| v.parse().ok());
            }
            "--limit" => {
                i += 1;
                opts.limit = args.get(i).and_then(|v| v.parse().ok());
            }
            "--guides" => {
                opts.guides = parse_on_off(&args, &mut i, "guides")?;
            }
            "--hud" => {
                // Optional value: bare `--hud` means on (the default);
                // `--hud on|off` (true/false aliases) overrides.
                opts.hud = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        i += 1;
                        parse_hud_value(v)?
                    }
                    _ => true,
                };
            }
            "--pp" => {
                opts.pp = parse_on_off(&args, &mut i, "pp")?;
            }
            "--bpm" => {
                opts.bpm = parse_on_off(&args, &mut i, "bpm")?;
            }
            "--no-bpm" => {
                opts.bpm = false;
            }
            "--judgement-counter" => {
                opts.judgement_counter = parse_on_off(&args, &mut i, "judgement-counter")?;
            }
            "--no-judgement-counter" => {
                opts.judgement_counter = false;
            }
            "--sb-counter" | "--slider-break-counter" => {
                opts.sb_counter = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => osu_replay_render::SbCounterMode::On,
                            "off" | "false" | "0" => osu_replay_render::SbCounterMode::Off,
                            "auto" => osu_replay_render::SbCounterMode::Auto,
                            other => return Err(format!("--sb-counter must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => osu_replay_render::SbCounterMode::On,
                };
            }
            "--no-sb-counter" | "--no-slider-break-counter" => {
                opts.sb_counter = osu_replay_render::SbCounterMode::Off;
            }
            "--song-progress" => {
                opts.song_progress = parse_on_off(&args, &mut i, "song-progress")?;
            }
            "--no-song-progress" => {
                opts.song_progress = false;
            }
            "--strain-graph" => {
                opts.strain_graph = parse_on_off(&args, &mut i, "strain-graph")?;
            }
            "--no-strain-graph" => {
                opts.strain_graph = false;
            }
            "--key-flow" | "--flow-key-counter" => {
                opts.key_flow = parse_on_off(&args, &mut i, "key-flow")?;
            }
            "--no-key-flow" | "--no-flow-key-counter" => {
                opts.key_flow = false;
            }
            "--key-flow-duration" => {
                i += 1;
                let v: f64 = args
                    .get(i)
                    .and_then(|s| s.parse().ok())
                    .ok_or("bad --key-flow-duration (expected ms in 250..=4000)")?;
                if !(250.0..=4000.0).contains(&v) {
                    return Err("--key-flow-duration must be within 250..=4000".into());
                }
                opts.key_flow_duration = v;
            }
            "--audio" => {
                // Optional value: an explicit file, else the beatmap's own
                // audio (resolved later once the map path is known).
                opts.audio = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        i += 1;
                        Some(v.clone())
                    }
                    Some(_) | None => Some(String::new()),
                };
            }
            "--bg" => {
                opts.bg = parse_on_off(&args, &mut i, "bg")?;
            }
            "--storyboard" => {
                opts.storyboard = parse_on_off(&args, &mut i, "storyboard")?;
            }
            "--video" => {
                opts.video = parse_on_off(&args, &mut i, "video")?;
            }
            "--video-hwaccel" => {
                i += 1;
                let v = args.get(i).ok_or("--video-hwaccel needs a value")?;
                opts.video_hwaccel =
                    osu_replay_render::storyboard::VideoHwaccel::parse(v).ok_or_else(|| {
                        format!("--video-hwaccel must be auto, off, vaapi, d3d11va, videotoolbox or cuda (got {v})")
                    })?;
            }
            "--bg-opacity" => {
                i += 1;
                opts.bg_opacity = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --bg-opacity (expected 0..1)")?;
                if !(0.0..=1.0).contains(&opts.bg_opacity) {
                    return Err("--bg-opacity must be within 0..1".into());
                }
            }
            "--cursor-size" => {
                i += 1;
                opts.cursor_size = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --cursor-size (expected 0.1..=2)")?;
                if !(0.1..=2.0).contains(&opts.cursor_size) {
                    return Err("--cursor-size must be within 0.1..=2 (lazer GameplayCursorSize)".into());
                }
            }
            "--audio-offset" => {
                i += 1;
                opts.audio_offset = Some(
                    args.get(i)
                        .and_then(|v| v.parse().ok())
                        .ok_or("bad --audio-offset (expected milliseconds)")?,
                );
            }
            "--autoplay" => {
                opts.autoplay = true;
            }
            "--torus-dir" | "--torus-fonts" | "--font-dir" => {
                i += 1;
                let dir = args.get(i).ok_or("--torus-dir requires a directory path")?;
                opts.torus_dir = Some(std::path::PathBuf::from(dir));
            }
            "--venera-font" | "--venera" => {
                i += 1;
                let path = args.get(i).ok_or("--venera-font requires a file or directory path")?;
                opts.venera_font = Some(std::path::PathBuf::from(path));
            }
            "--hd" => {
                // Optional value: bare `--hd` means on; `--hd auto` restores
                // following the replay's own mods.
                opts.hd = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => HdMode::On,
                            "off" | "false" | "0" => HdMode::Off,
                            "auto" => HdMode::Auto,
                            other => return Err(format!("--hd must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => HdMode::On,
                };
            }
            "--tc" => {
                opts.tc = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => TcMode::On,
                            "off" | "false" | "0" => TcMode::Off,
                            "auto" => TcMode::Auto,
                            other => return Err(format!("--tc must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => TcMode::On,
                };
            }
            "--no-tc" => {
                opts.tc = TcMode::Off;
            }
            "--fl" => {
                opts.fl = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => FlMode::On,
                            "off" | "false" | "0" => FlMode::Off,
                            "auto" => FlMode::Auto,
                            other => return Err(format!("--fl must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => FlMode::On,
                };
            }
            "--bl" => {
                opts.bl = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => BlMode::On,
                            "off" | "false" | "0" => BlMode::Off,
                            "auto" => BlMode::Auto,
                            other => return Err(format!("--bl must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => BlMode::On,
                };
            }
            "--no-bl" => {
                opts.bl = BlMode::Off;
            }
            "--ns" => {
                opts.ns = match args.get(i + 1) {
                    Some(v) if !v.starts_with("--") => {
                        let v = v.clone();
                        i += 1;
                        match v.as_str() {
                            "on" | "true" | "1" => NsMode::On,
                            "off" | "false" | "0" => NsMode::Off,
                            "auto" => NsMode::Auto,
                            other => return Err(format!("--ns must be auto, on or off (got {})", other)),
                        }
                    }
                    _ => NsMode::On,
                };
            }
            "--no-ns" => {
                opts.ns = NsMode::Off;
            }
            "--fl-follow-delay" => {
                i += 1;
                opts.fl_follow_delay = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --fl-follow-delay (expected ms)")?;
                if opts.fl_follow_delay < 0.0 {
                    return Err("--fl-follow-delay must be >= 0".into());
                }
            }
            "--fl-size" => {
                i += 1;
                opts.fl_size = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --fl-size (expected 0.5..=2.0)")?;
                if !(0.5..=2.0).contains(&opts.fl_size) {
                    return Err("--fl-size must be within 0.5..=2.0".into());
                }
            }
            "--fl-combo-size" => {
                opts.fl_combo_size = parse_on_off(&args, &mut i, "fl-combo-size")?;
            }
            "--kiai-flash" => {
                opts.kiai_flash = parse_on_off(&args, &mut i, "kiai-flash")?;
            }
            "--hitsounds" => {
                opts.hitsounds = true;
            }
            "--upscale" => {
                let m = args.get(i + 1).cloned().unwrap_or_default();
                opts.upscale = osu_replay_render::UpscaleMode::parse(&m);
                if cfg!(not(feature = "upscale")) && opts.upscale != osu_replay_render::UpscaleMode::Off {
                    eprintln!("warning: --upscale ignored (built without 'upscale' feature)");
                    opts.upscale = osu_replay_render::UpscaleMode::Off;
                }
                i += 1;
            }
            "--skin-colours" => {
                opts.skin_colours = true;
            }
            "--argon-hud" => {
                opts.argon_hud = true;
            }
            "--hit-anim" => {
                opts.hit_anim = parse_on_off(&args, &mut i, "hit-anim")?;
            }
            "--offset-heatmap" => {
                opts.offset_heatmap = parse_on_off(&args, &mut i, "offset-heatmap")?;
            }
            "--break-lighten" => {
                opts.break_lighten = parse_on_off(&args, &mut i, "break-lighten")?;
            }
            "--cursor" => {
                opts.show_cursor = parse_on_off(&args, &mut i, "cursor")?;
            }
            "--snaking-in" => {
                opts.snaking_in = parse_on_off(&args, &mut i, "snaking-in")?;
            }
            "--snaking-out" => {
                opts.snaking_out = parse_on_off(&args, &mut i, "snaking-out")?;
            }
            "--cursor-trail" => {
                opts.show_cursor_trail = parse_on_off(&args, &mut i, "cursor-trail")?;
            }
            "--cursor-ripples" => {
                opts.show_cursor_ripples = parse_on_off(&args, &mut i, "cursor-ripples")?;
            }
            "--results" => {
                i += 1;
                let v = args.get(i).cloned().ok_or("--results needs seconds or off")?;
                opts.results = if v == "off" || v == "false" || v == "0" {
                    0.0
                } else {
                    v.parse::<f64>().map_err(|_| "bad --results (expected seconds or off)")?
                };
                if opts.results < 0.0 || opts.results > 300.0 {
                    return Err("--results must be within 0..300 seconds".into());
                }
            }
            "--results-only" => {
                opts.results_only = true;
                if opts.results <= 0.0 {
                    opts.results = 4.0;
                }
            }
            "--results-style" => {
                i += 1;
                let v = args.get(i).cloned().ok_or("--results-style needs lazer or stable")?;
                opts.results_style = parse_results_style(&v)?;
            }
            "--avatar" => {
                i += 1;
                opts.avatar = Some(args.get(i).cloned().ok_or("--avatar needs an image path")?);
            }
            "--showcase" => {
                opts.showcase = true;
                opts.hud_avatar = true;
                if opts.intro_secs <= 0.0 {
                    opts.intro_secs = 4.2;
                }
            }
            "--hud-avatar" => {
                opts.hud_avatar = parse_on_off(&args, &mut i, "hud-avatar")?;
            }
            "--player-name" => {
                i += 1;
                opts.player_name = Some(args.get(i).cloned().ok_or("--player-name needs a string")?);
            }
            "--intro" => {
                i += 1;
                let v = args.get(i).cloned().ok_or("--intro needs seconds or off")?;
                opts.intro_secs = if v == "off" || v == "false" || v == "0" {
                    0.0
                } else {
                    v.parse::<f64>().map_err(|_| "bad --intro (expected seconds or off)")?
                };
                if opts.intro_secs < 0.0 || opts.intro_secs > 60.0 {
                    return Err("--intro must be within 0..60 seconds".into());
                }
            }
            "--intro-only" => {
                opts.intro_only = true;
                if opts.intro_secs <= 0.0 {
                    opts.intro_secs = 4.2;
                }
            }
            "--intro-expanded" => {
                opts.intro_expanded = parse_on_off(&args, &mut i, "intro-expanded")?;
            }
            "--cover-fill" => {
                opts.intro_cover_fill = Some(true);
            }
            "--intro-cover" => {
                i += 1;
                opts.intro_cover = Some(args.get(i).cloned().ok_or("--intro-cover needs an image path")?);
            }
            "--config" => {
                // Consumed by the pre-pass; skip its value here.
                i += 1;
            }
            "--master-volume" => {
                i += 1;
                opts.master_volume = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --master-volume (expected 0..1)")?;
                if !(0.0..=1.0).contains(&opts.master_volume) {
                    return Err("--master-volume must be within 0..1".into());
                }
            }
            "--hitsounds-volume" => {
                i += 1;
                opts.hitsounds_volume = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --hitsounds-volume (expected 0..1)")?;
                if !(0.0..=1.0).contains(&opts.hitsounds_volume) {
                    return Err("--hitsounds-volume must be within 0..1".into());
                }
            }
            "--hitsounds-mixer-volume" => {
                i += 1;
                opts.hitsounds_mixer_volume = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --hitsounds-mixer-volume (expected 0..1)")?;
                if !(0.0..=1.0).contains(&opts.hitsounds_mixer_volume) {
                    return Err("--hitsounds-mixer-volume must be within 0..1".into());
                }
            }
            "--bgm-volume" => {
                i += 1;
                opts.bgm_volume = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or("bad --bgm-volume (expected 0..1)")?;
                if !(0.0..=1.0).contains(&opts.bgm_volume) {
                    return Err("--bgm-volume must be within 0..1".into());
                }
            }
            other => return Err(format!("unknown argument: {}", other)),
        }
        i += 1;
    }
    Ok((opts, map_path, replay_path))
}

enum Output {
    /// GPU frames go to a dedicated writer thread through a bounded
    /// channel. The thread maps each frame's buffer, waits only for the
    /// submission that filled it, writes to ffmpeg, unmaps, and returns the
    /// ring slot. No full-frame CPU staging copy.
    Ffmpeg {
        tx: Option<std::sync::mpsc::SyncSender<ReadbackFrame>>,
        handle: Option<std::thread::JoinHandle<std::io::Result<()>>>,
    },
    PngDir(String),
    /// `--render-only`: no readback and no encoder (benchmark/diagnostic).
    Null,
}

/// Map one readback frame, write it to ffmpeg, unmap. BGRA rows may be
/// 256-byte padded; YUV is already packed.
fn write_readback_frame(
    frame: &ReadbackFrame,
    stdin: &mut impl std::io::Write,
    device: &wgpu::Device,
    scratch: &mut Vec<u8>,
) -> std::io::Result<()> {
    let slice = frame.buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: Some(frame.submission.clone()),
        timeout: None,
    });
    let data = slice
        .get_mapped_range()
        .map_err(std::io::Error::other)?;
    let result = match frame.kind {
        ReadbackKind::Bgra => {
            let row_bytes = frame.width as usize * 4;
            if frame.stride as usize == row_bytes {
                stdin.write_all(&data[..frame.bytes])
            } else {
                scratch.clear();
                scratch.reserve(frame.bytes);
                for row in 0..frame.height as usize {
                    let start = row * frame.stride as usize;
                    scratch.extend_from_slice(&data[start..start + row_bytes]);
                }
                stdin.write_all(scratch)
            }
        }
        ReadbackKind::Yuv => {
            let (w, h, stride) = (
                frame.width as usize,
                frame.height as usize,
                frame.stride as usize,
            );
            if stride == w {
                stdin.write_all(&data[..frame.bytes])
            } else {
                scratch.clear();
                scratch.reserve(frame.bytes);
                for row in 0..h {
                    let s = row * stride;
                    scratch.extend_from_slice(&data[s..s + w]);
                }
                let uv_off = stride * h;
                if frame.interleaved {
                    for row in 0..h / 2 {
                        let s = uv_off + row * stride;
                        scratch.extend_from_slice(&data[s..s + w]);
                    }
                } else {
                    let cw = w / 2;
                    for row in 0..h / 2 {
                        let s = uv_off + row * (stride / 2);
                        scratch.extend_from_slice(&data[s..s + cw]);
                    }
                    let v_off = uv_off + (stride / 2) * (h / 2);
                    for row in 0..h / 2 {
                        let s = v_off + row * (stride / 2);
                        scratch.extend_from_slice(&data[s..s + cw]);
                    }
                }
                stdin.write_all(scratch)
            }
        }
    };
    drop(data);
    frame.buffer.unmap();
    result
}

impl Output {
    fn is_async(&self) -> bool {
        matches!(self, Output::Ffmpeg { .. })
    }

    /// BGRA (padded rows) -> PNG. Only used by `--png-dir`.
    fn write_png(
        &mut self,
        buf: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        index: usize,
    ) -> std::io::Result<()> {
        let Output::PngDir(dir) = self else {
            return Ok(());
        };
        let path = format!("{}/frame_{:06}.png", dir, index);
        let file = std::fs::File::create(&path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        // Convert BGRA -> RGBA rows.
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for row in 0..height {
            let src = (row * stride) as usize;
            for x in 0..width {
                let s = src + (x * 4) as usize;
                let d = ((row * width + x) * 4) as usize;
                rgba[d] = buf[s + 2];
                rgba[d + 1] = buf[s + 1];
                rgba[d + 2] = buf[s];
                rgba[d + 3] = buf[s + 3];
            }
        }
        writer.write_image_data(&rgba)?;
        Ok(())
    }

    /// Drops the sender (EOF for the writer thread), then joins it.
    fn finish(mut self) {
        if let Output::Ffmpeg { tx, handle } = &mut self {
            drop(tx.take());
            match handle.take().unwrap().join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    eprintln!("ffmpeg writer error: {}", e);
                    std::process::exit(1);
                }
                Err(_) => {
                    eprintln!("ffmpeg writer panicked");
                    std::process::exit(1);
                }
            }
        }
    }
}

/// Bound of the frame queue to the ffmpeg writer thread (frames).
const WRITER_QUEUE: usize = 3;

/// First audio stream's sample rate (Hz), for the Nightcore `asetrate`
/// pitch-up. Falls back to 44100 when ffprobe is missing or fails.
fn probe_sample_rate(path: &str) -> u32 {
    std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=sample_rate", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(44_100)
}

/// Default GOP length: 2 seconds of video at the target fps so NVENC
/// (which defaults to `-tune ull`) emits regular keyframes instead of a
/// single infinite-GOP IDR that breaks seeking and causes player stalls.
fn default_gop(fps: f64) -> u32 {
    (fps * 2.0).round().max(1.0) as u32
}

/// Only pin `-video_track_timescale` when fps is effectively an integer;
/// for fractional rates (e.g. 59.94 / 29.97), Pass 1's MP4 container already
/// carries the exact timescale and `-c:v copy` preserves it verbatim.
fn video_track_timescale(fps: f64) -> Option<u32> {
    if fps.is_finite() && fps >= 1.0 && (fps - fps.round()).abs() < 1e-6 {
        Some(fps.round() as u32)
    } else {
        None
    }
}

fn main() {
    let (opts, map_path, replay_path) = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {}", e);
            std::process::exit(2);
        }
    };

    let game = match &replay_path {
        Some(rp) => {
            eprintln!("loading {} + {}", map_path, rp);
            game::load(&map_path, rp)
        }
        None => {
            eprintln!("loading {} (autoplay preview)", map_path);
            game::load_autoplay(&map_path, 0, false, true)
        }
    };
    let mut game = match game {
        Ok(g) => g,
        Err(e) => {
            eprintln!("error: {}", e);
            std::process::exit(1);
        }
    };
    // HD override: by default (Auto) the visuals follow the replay's own
    // mods; `--hd`/`--no-hd` force them on/off (visual override only —
    // score/judgement always come from the replay's actual mods).
    match opts.hd {
        HdMode::Auto => {}
        HdMode::On => game.hidden = true,
        HdMode::Off => game.hidden = false,
    }
    match opts.tc {
        TcMode::Auto => {}
        TcMode::On => {
            game.traceable = true;
            game.lazer_mods.traceable = true;
            // `OsuModTraceable.IncompatibleMods` includes `IHidesApproachCircles`.
            if opts.hd == HdMode::Auto {
                game.hidden = false;
            }
        }
        TcMode::Off => {
            game.traceable = false;
            game.lazer_mods.traceable = false;
        }
    }
    match opts.fl {
        FlMode::Auto => {}
        FlMode::On => game.flashlight = true,
        FlMode::Off => game.flashlight = false,
    }
    match opts.bl {
        BlMode::Auto => {}
        BlMode::On => {
            game.lazer_mods.blinds = true;
            // `OsuModBlinds.IncompatibleMods` includes `OsuModFlashlight`.
            if opts.fl == FlMode::Auto {
                game.flashlight = false;
            }
        }
        BlMode::Off => game.lazer_mods.blinds = false,
    }
    match opts.ns {
        NsMode::Auto => {}
        NsMode::On => game.lazer_mods.no_scope = true,
        NsMode::Off => game.lazer_mods.no_scope = false,
    }
    let (mut c300, mut c100, mut c50, mut cmiss) = (0i32, 0i32, 0i32, 0i32);
    for &(res, count) in &game.final_statistics {
        match res {
            osu_replay_judge::score::HitResult::Great => c300 += count,
            osu_replay_judge::score::HitResult::Ok => c100 += count,
            osu_replay_judge::score::HitResult::Meh => c50 += count,
            osu_replay_judge::score::HitResult::Miss => cmiss += count,
            _ => {}
        }
    }
    eprintln!(
        "player: {} | objects: {} | snapshots: {} | final score: {} (max combo {}) | counts: 300={} 100={} 50={} miss={} | acc: {:.2}% | pp: {} / {} max | stars: {}",
        game.player,
        game.objects.len(),
        game.snapshots.len(),
        game.final_score,
        game.final_max_combo,
        c300,
        c100,
        c50,
        cmiss,
        game.final_accuracy * 100.0,
        if game.pp.is_nan() { "-".to_string() } else { format!("{:.2}", game.pp) },
        if game.pp_max.is_nan() { "-".to_string() } else { format!("{:.2}", game.pp_max) },
        if game.stars.is_nan() { "-".to_string() } else { format!("{:.2}", game.stars) },
    );

    // Resolve optional BGM: explicit file, or the beatmap's own audio
    // (`AudioFilename`, relative to the map).
    let map_dir = std::path::Path::new(&map_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let audio_path: Option<String> = match &opts.audio {
        Some(explicit) if !explicit.is_empty() => {
            if !std::path::Path::new(explicit).exists() {
                eprintln!("error: audio file not found: {}", explicit);
                std::process::exit(1);
            }
            Some(explicit.clone())
        }
        Some(_) => {
            let name = game.map_audio.clone().unwrap_or_else(|| "audio.mp3".to_string());
            let p = map_dir.join(&name);
            if p.exists() {
                eprintln!("audio: {} (from beatmap)", p.display());
                Some(p.to_string_lossy().into_owned())
            } else {
                eprintln!("warning: beatmap audio not found: {} - rendering without BGM", p.display());
                None
            }
        }
        None => None,
    };

    // Storyboard (`--storyboard`) / storyboard video (`--video`): parse
    // before the atlas when either is on so the composite slots can be
    // reserved; the GPU layer attaches after the renderer and the two
    // halves are toggled independently (elements vs video layer).
    // 解析必须先于背景解码:背景接管(ReplacesBackground)判定决定背景图
    // 是否还要加载(被接管的谱面由故事板自己绘制那张背景,如 execute me)。
    let mut sb_parsed = if opts.storyboard || opts.video {
        let parsed = osu_replay_render::storyboard::parse_beatmap(
            std::path::Path::new(&map_path),
            game.map_background.as_deref(),
        );
        if let Some(p) = &parsed {
            for (i, v) in p.videos().iter().enumerate() {
                eprintln!(
                    "storyboard video #{i}: {} ({}x{}@{:.3}, starts {}ms{})",
                    v.path.display(),
                    v.width,
                    v.height,
                    v.fps,
                    v.start_ms,
                    if v.duration_ms > 0.0 { format!(", {:.1}s", v.duration_ms / 1000.0) } else { String::new() }
                );
            }
            if p.replaces_background() {
                eprintln!("storyboard replaces the background (lazer ReplacesBackground)");
            }
        }
        if parsed.is_none() {
            eprintln!("warning: beatmap has no storyboard - rendering without one");
        }
        parsed
    } else {
        None
    };
    let sb_replaces = sb_parsed.as_ref().is_some_and(|p| p.replaces_background());

    // Resolve the beatmap background: the `[Events]` background image,
    // decoded into the atlas (raw + pre-blurred copy). Gameplay draws it
    // full-screen at `--bg-opacity` when `--bg` is on (default
    // 1 - DimLevel 0.7, matching lazer). The results screen always uses
    // this image — lazer the blurred copy — even when a storyboard
    // replaces the background during play. The storyboard frame and the
    // cursor on it are not the results backdrop.
    let bg_image: Option<Image> = match game.map_background.clone() {
        Some(name) => {
            let p = map_dir.join(&name);
            match decode_image_file(&p) {
                Ok(img) => {
                    eprintln!("background: {} ({}x{})", p.display(), img.width, img.height);
                    Some(img)
                }
                Err(e) => {
                    eprintln!("warning: {} - rendering without background", e);
                    None
                }
            }
        }
        None => {
            if opts.bg {
                eprintln!("warning: beatmap has no background image - rendering without background");
            }
            None
        }
    };

    let has_bg = bg_image.is_some();
    // Composite slot size: the output resolution, capped at 1080p so huge
    // renders don't balloon the atlas (the scene upsamples linearly).
    let sb_slot = (
        opts.width.min(1920).max(1) & !1,
        opts.height.min(1080).max(1) & !1,
    );
    let storyboard_slots = sb_parsed
        .as_ref()
        .filter(|p| p.has_visuals())
        .map(|p| osu_replay_render::StoryboardSlots {
            width: sb_slot.0,
            height: sb_slot.1,
            foreground: p.has_foreground(),
        });

    // Skin resolution (`--skin <dir>`: user legacy skin with argon
    // fallbacks). Default combo colours: the beatmap's `[Colours]` win
    // (lazer "Beatmap skins" on); `--skin-colours` forces the skin's.
    let mut resolved_skin = match skin::load_skin(opts.skin_dir.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {}", e);
            std::process::exit(1);
        }
    };
    game::apply_skin_combo_colours(&mut game, &resolved_skin, opts.skin_colours);

    // Custom results-screen avatar (`--avatar <image>` / config
    // `avatar`): decoded into the atlas, pre-cropped and pre-rounded.
    let avatar_image: Option<Image> = match &opts.avatar {
        Some(p) => match decode_image_file(std::path::Path::new(p)) {
            Ok(img) => {
                eprintln!("avatar: {} ({}x{})", p, img.width, img.height);
                Some(img)
            }
            Err(e) => {
                eprintln!("warning: {} - falling back to the initial placeholder", e);
                None
            }
        },
        None => None,
    };

    // Pack at the adapter's native 2D-texture dimension (16384+ on desktop
    // GPUs; `Limits::default()` would otherwise cap the atlas at the
    // GLES-compat floor of 8192 and push big skins into the uniform
    // downscale path, which shrinks every sprite's on-screen size - lazer
    // never downscales sub-8192 sprites). Devices limited to 8192 fall
    // back to that downscale inside build_atlas.
    let font_overrides = if opts.torus_dir.is_some() || opts.venera_font.is_some() {
        let mut overrides = match &opts.torus_dir {
            Some(dir) => match FontOverrides::from_dir(dir) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {}", e);
                    std::process::exit(1);
                }
            },
            None => FontOverrides::default(),
        };
        if let Some(vp) = &opts.venera_font {
            if let Err(e) = overrides.load_venera(vp) {
                eprintln!("error: {}", e);
                std::process::exit(1);
            }
        }
        let label = match (&opts.torus_dir, &opts.venera_font) {
            (Some(d), Some(v)) => format!("{}, venera={}", d.display(), v.display()),
            (Some(d), None) => d.display().to_string(),
            (None, Some(v)) => format!("venera={}", v.display()),
            (None, None) => unreachable!(),
        };
        eprintln!("fonts: {} ({})", label, overrides.summary());
        Some(overrides)
    } else {
        None
    };

    // Optional Showcase Intro cover strip (`--intro-cover` / config `intro.cover`).
    // When Intro is enabled and no explicit cover is passed, falls back to the
    // beatmap background so `Region::IntroCover` is always cleanly strip-cropped.
    let intro_enabled = opts.intro_only || opts.intro_secs > 0.0;
    let use_cover_fill = opts
        .intro_cover_fill
        .unwrap_or(opts.intro_only && opts.out.is_none());
    // Full-bleed cover posters draw the beatmap background directly (no strip).
    let intro_cover_image: Option<Image> = if intro_enabled && !use_cover_fill {
        match &opts.intro_cover {
            Some(p) => match decode_image_file(std::path::Path::new(p)) {
                Ok(img) => {
                    eprintln!("intro-cover: {} ({}x{})", p, img.width, img.height);
                    Some(img)
                }
                Err(e) => {
                    eprintln!("warning: {} - falling back to beatmap background for intro cover", e);
                    bg_image.clone()
                }
            },
            None => bg_image.clone(),
        }
    } else {
        None
    };

    let atlas_max_dim = Renderer::probe_max_texture_dimension_2d();
    let (atlas, fonts) = osu_replay_render::build_atlas_full(
        bg_image.clone(),
        Some(opts.width as f32 / opts.height.max(1) as f32),
        avatar_image.clone(),
        intro_cover_image.clone(),
        &mut resolved_skin,
        atlas_max_dim,
        storyboard_slots,
        font_overrides.as_ref(),
    );
    eprintln!("atlas: {}x{} (max_dim {atlas_max_dim})", atlas.width, atlas.height);

    let mut renderer = Renderer::new(opts.width, opts.height, &atlas);
    // BG 超分(`--upscale`):主渲染设备上一次性放大(无第二设备 —— 同
    // 进程反复建/销临时设备与 dx12 生命周期交错会偶发致命错误),
    // 放大后重打包图集热换
    let upscale = if cfg!(not(feature = "upscale")) && opts.upscale != osu_replay_render::UpscaleMode::Off {
        eprintln!("warning: --upscale ignored (built without 'upscale' feature)");
        osu_replay_render::UpscaleMode::Off
    } else {
        opts.upscale
    };
    if upscale != osu_replay_render::UpscaleMode::Off {
        if let Some(up) = osu_replay_render::upscale_bg(
            renderer.device(),
            renderer.queue(),
            bg_image.clone(),
            upscale,
            (opts.width, opts.height),
        ) {
            let (atlas2, _) = osu_replay_render::build_atlas_full(
                Some(up),
                Some(opts.width as f32 / opts.height.max(1) as f32),
                avatar_image.clone(),
                intro_cover_image.clone(),
                &mut resolved_skin,
                atlas_max_dim,
                storyboard_slots,
                font_overrides.as_ref(),
            );
            eprintln!("atlas (upscaled {:?}): {}x{}", upscale, atlas2.width, atlas2.height);
            renderer.set_atlas(&atlas2);
        }
    }
    // Storyboard GPU layer on the renderer's device; below-layers dim with
    // the background (osu! DimLevel semantics), full when it is off.
    if let Some(parsed) = sb_parsed.as_mut() {
        if parsed.use_skin_sprites() {
            if let Some(files) = resolved_skin.legacy().map(|s| s.image_files().clone()) {
                parsed.set_skin_files(files);
            }
        }
    }
    let mut sb_layer = sb_parsed.filter(|p| p.has_visuals()).map(|p| {
        let events = osu_replay_render::storyboard::gameplay_trigger_events(&game);
        let mut layer = p.into_layer(renderer.device(), renderer.queue(), sb_slot.0, sb_slot.1);
        layer.arm_triggers(&events);
        layer
    });
    // Independent halves: `--storyboard` drives the sprite layers,
    // `--video` the video layer (either alone still creates the layer).
    if let Some(sb) = &mut sb_layer {
        sb.set_elements_enabled(opts.storyboard);
        sb.set_video_enabled(opts.video);
        sb.set_video_hwaccel(opts.video_hwaccel);
        sb.set_video_sync(true);
        // 视频通道超分(`--upscale`):原帧 → FSR/Anime4K → 槽位分辨率
        sb.set_video_upscale(upscale, sb_slot);
    }
    let mut state = SceneState::new(&game, opts.width, opts.height);
    state.hud.ur_guides = opts.guides;
    state.hud.visible = opts.hud;
    state.hud.pp_display = opts.pp;
    state.hud.bpm_display = opts.bpm;
    state.hud.judgement_counter = opts.judgement_counter;
    state.hud.slider_break_counter = opts.sb_counter;
    state.hud.song_progress = opts.song_progress;
    state.hud.strain_graph = opts.strain_graph;
    state.hud.show_player_avatar = opts.hud_avatar;
    state.hud.player_name_override = opts.player_name.clone();
    state.hud.key_flow = opts.key_flow;
    state.hud.key_flow_duration_ms = opts.key_flow_duration;
    state.hud.argon_hud = opts.argon_hud;
    state.hit_animations = opts.hit_anim;
    state.hud.offset_heatmap = opts.offset_heatmap;
    state.break_lighten = opts.break_lighten;
    // Storyboard `ReplacesBackground`: gameplay does not also paint the
    // raw image (the storyboard draws it). Results still has `has_bg`.
    state.bg_opacity = if has_bg && opts.bg && !sb_replaces { Some(opts.bg_opacity) } else { None };
    // 任一层(元素/视频)激活即画故事板合成槽位;亮度跟随背景(--bg off
    // 时全亮 1.0)。
    let sb_active = sb_layer.as_ref().is_some_and(|l| l.elements_enabled() || l.video_enabled());
    let sb_dim = if opts.bg { opts.bg_opacity } else { 1.0 };
    state.storyboard = if sb_active { Some(sb_dim) } else { None };
    // 暗度预乘进精灵绘制(槽位合成不再乘,见 StoryboardLayer::set_dim)
    if let Some(sb) = &mut sb_layer {
        sb.set_dim(sb_dim);
    }
    state.storyboard_fg = sb_layer.as_ref().is_some_and(|l| l.elements_enabled() && l.has_foreground());
    // 背景规则(lazer `Storyboard.ReplacesBackground`):仅当故事板
    // Background 层存在引用谱面背景文件的元素时才隐藏背景图;
    // Crack Traxxxx 一类"仅 Foreground 小效果"的谱面背景保持可见。
    state.sb_replaces_bg = sb_layer.as_ref().is_some_and(|l| l.replaces_background());
    state.has_bg = has_bg;
    state.has_avatar = opts.avatar.is_some();
    state.cursor_size = opts.cursor_size;
    state.show_cursor = opts.show_cursor;
    state.snaking_in = opts.snaking_in;
    state.snaking_out = opts.snaking_out;
    state.show_cursor_trail = opts.show_cursor_trail;
    state.show_cursor_ripples = opts.show_cursor_ripples;
    state.fl_follow_delay = opts.fl_follow_delay;
    state.fl_size_multiplier = opts.fl_size;
    state.fl_combo_based_size = opts.fl_combo_size;
    state.kiai_flash = opts.kiai_flash;
    state.hud.set_classic_score(opts.classic_score.unwrap_or(game.classic));

    // Frame selection: sample the replay cleanly on a uniform drift-free
    // output-FPS grid (decoupled from 16.67ms `game.snapshots`, avoiding the
    // `with_lead_in` -> gameplay seam under DT and preserving true raw-replay
    // cursor + interpolated spinner motion at any FPS including 60fps).
    let start = opts.start.unwrap_or(f64::NEG_INFINITY);
    let end = opts.end.unwrap_or(f64::INFINITY);
    let first_snap = game.snapshots.first().map(|s| s.time).unwrap_or(0.0);
    let last_snap = game.snapshots.last().map(|s| s.time).unwrap_or(0.0);

    let mut frame_times: Vec<f64> = Vec::new();
    let step = 1000.0 / opts.fps * game.rate;
    let t0 = first_snap.max(start.min(last_snap));
    let t_end = last_snap.min(end);
    if t0 <= t_end && step > 0.0 {
        let mut i = 0u64;
        loop {
            let t = t0 + i as f64 * step;
            if t > t_end + 1e-6 {
                break;
            }
            frame_times.push(t);
            i += 1;
        }
    }
    let frame_times = match opts.limit {
        Some(l) => frame_times.into_iter().take(l).collect::<Vec<_>>(),
        None => frame_times,
    };

    if frame_times.is_empty() {
        eprintln!("error: no frames to render");
        std::process::exit(1);
    }

    // Results screen (`--results`, default 4s): appended after gameplay as
    // the static expanded end-state (lazer ResultsScreen, no entrance
    // animations). The frames are duplicates of the last gameplay time —
    // `state.results_at` switches the scene builder over. `--results-only`
    // drops the gameplay frames entirely and renders JUST the results
    // screen (poster/preview generation).
    let results_frames = (opts.results * opts.fps).round() as usize;
    let mut frame_times = frame_times;
    // Showcase Intro (`--showcase` / `--intro <secs>` / `--intro-only`):
    // prepended before gameplay (or rendered alone for static poster/cover export).
    let mut intro_spec = opts.intro_spec.clone();
    intro_spec.duration = opts.intro_secs;
    intro_spec.expanded = opts.intro_expanded;
    intro_spec.cover_fill = use_cover_fill;
    if intro_spec.player_name.is_none() {
        intro_spec.player_name = opts.player_name.clone();
    }
    if let Some(bg) = &bg_image {
        intro_spec.bg_luma = osu_replay_render::image_mean_luma(bg, 0.0);
    }
    if let Some(cov) = &intro_cover_image {
        let strip = osu_replay_render::rounded_cover_strip(cov, 820.0 / 148.0, 14.0 / 148.0);
        intro_spec.cover_bottom_luma = osu_replay_render::image_mean_luma(&strip, 0.55);
    } else if let (true, Some(bg)) = (use_cover_fill, &bg_image) {
        intro_spec.cover_bottom_luma = osu_replay_render::image_mean_luma(bg, 0.55);
    }

    let intro_frames: usize = if opts.intro_only {
        intro_spec.static_poster = opts.out.is_none();
        let n = if opts.out.is_some() {
            (opts.intro_secs * opts.fps).round().max(1.0) as usize
        } else {
            1
        };
        let first = frame_times[0];
        frame_times.clear();
        for _ in 0..n {
            frame_times.push(first);
        }
        eprintln!(
            "intro-only: {} frames ({:.1}s, poster={}, expanded={}, cover_fill={})",
            n, opts.intro_secs, intro_spec.static_poster, intro_spec.expanded, intro_spec.cover_fill
        );
        n
    } else if opts.intro_secs > 0.0 && !opts.results_only {
        let n = (opts.intro_secs * opts.fps).round() as usize;
        let first = frame_times[0];
        let mut prefixed = Vec::with_capacity(n + frame_times.len());
        prefixed.resize(n, first);
        prefixed.extend_from_slice(&frame_times);
        frame_times = prefixed;
        eprintln!("intro: +{} frames ({:.1}s)", n, opts.intro_secs);
        n
    } else {
        0
    };

    if opts.results_only {
        let last = *frame_times.last().unwrap();
        let n = results_frames.max(1);
        frame_times.clear();
        for _ in 0..n {
            frame_times.push(last);
        }
        state.results_at = Some(last);
        state.results_style = opts.results_style;
        eprintln!(
            "results-only: {} frames ({:.1}s, {:?})",
            n, opts.results, opts.results_style
        );
    } else if results_frames > 0 && !opts.intro_only {
        let last = *frame_times.last().unwrap();
        for _ in 0..results_frames {
            frame_times.push(last);
        }
        state.results_at = Some(last);
        state.results_style = opts.results_style;
        // Sequential handover: the gameplay fades out (0.35s), then the
        // results screen fades in (0.45s). `--results-only` leaves both
        // counts at 0, so the poster frame is already fully visible.
        state.results_fade_frames = (0.35 * opts.fps).round() as u32;
        state.results_fadein_frames = (0.45 * opts.fps).round() as u32;
        eprintln!(
            "results: +{} frames ({:.1}s, {:?}, fade-out 0.35s + fade-in 0.45s)",
            results_frames, opts.results, opts.results_style
        );
    }

    if opts.hitsounds && opts.out.is_none() {
        eprintln!("warning: --hitsounds needs --out (video export) - ignoring");
    }

    // Hitsound track (`--hitsounds`): synthesized offline from the
    // judgement timeline plus the .osu sample data parsed with the beatmap
    // (hit-only triggers, beatmap banks/volumes, slider slide loops,
    // samples at their natural rate — rate mods only compress the trigger
    // times), on the export's wall timeline so it muxes 1:1 with the
    // video. Written as a temp WAV, mixed into the output in the second
    // pass below.
    let intro_wall_secs = intro_frames as f64 / opts.fps;
    let hits_path: Option<String> = if opts.hitsounds && opts.out.is_some() {
        let t0 = frame_times[0];
        let wall_secs = frame_times.len() as f64 / opts.fps;
        let gameplay_frames = if opts.results_only || opts.intro_only {
            0
        } else {
            frame_times.len().saturating_sub(intro_frames + results_frames)
        };
        let gameplay_secs = gameplay_frames as f64 / opts.fps;
        // 谱面自带采样层(LegacyBeatmapSkin):谱面集目录内文件优先于
        // 皮肤,custom sample bank 索引决定参与与否(lazer 同款链)。
        let beatmap_store = hitsound::DirectorySampleStore::new(&map_dir);
        let wav = hitsound::render_track_wav_f32_with_intro(
            &game,
            &game.sample_data,
            t0,
            intro_wall_secs,
            gameplay_secs,
            wall_secs,
            game.rate,
            opts.hitsounds_volume,
            opts.hitsounds_mixer_volume,
            &resolved_skin,
            Some(&beatmap_store),
        );
        let p = format!("{}.hits.wav", opts.out.as_ref().unwrap());
        std::fs::write(&p, wav).unwrap_or_else(|e| panic!("write {}: {}", p, e));
        let kind = if resolved_skin.is_legacy() {
            "beatmap/user skin mixed with ArgonPro"
        } else {
            "beatmap samples + ArgonPro"
        };
        if intro_frames > 0 {
            eprintln!(
                "hitsounds: {} ({kind}, {:.1}s intro + {:.1}s gameplay / {:.1}s total)",
                p, intro_wall_secs, gameplay_secs, wall_secs
            );
        } else {
            eprintln!(
                "hitsounds: {} ({kind}, {:.1}s gameplay / {:.1}s total)",
                p, gameplay_secs, wall_secs
            );
        }
        Some(p)
    } else {
        None
    };

    // auto: HEVC NVENC -> HEVC VAAPI -> H.264 NVENC -> H.264 VAAPI -> x264
    // (all HEVC options before all H.264 options).
    // Each candidate gets a tiny test encode so a listed-but-broken encoder
    // (old driver, missing codec/device) still falls through instead of
    // failing the export. An explicitly requested VAAPI encoder uses the
    // same probe and falls back to x264 when the device is unavailable.
    const VAAPI_DEVICE: &str = "/dev/dri/renderD128";
    let probe_encoder = |codec: &str, vaapi: bool| {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-v", "error"]);
        if vaapi {
            if !std::path::Path::new(VAAPI_DEVICE).exists() {
                return false;
            }
            cmd.args(["-vaapi_device", VAAPI_DEVICE]);
        }
        cmd.args(["-f", "lavfi", "-i", "nullsrc=s=256x256:d=0.04"]);
        if vaapi {
            cmd.args(["-vf", "format=nv12,hwupload"]);
        }
        cmd.args(["-c:v", codec, "-f", "null", "-"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|st| st.success())
            .unwrap_or(false)
    };
    let auto_pick = opts.encoder == "auto";
    let encoder = if auto_pick {
        if probe_encoder("hevc_nvenc", false) {
            "hevc-nvenc"
        } else if probe_encoder("hevc_vaapi", true) {
            "hevc-vaapi"
        } else if probe_encoder("h264_nvenc", false) {
            "nvenc"
        } else if probe_encoder("h264_vaapi", true) {
            "vaapi"
        } else {
            "x264"
        }
    } else if matches!(opts.encoder.as_str(), "vaapi" | "hevc-vaapi") {
        let codec = if opts.encoder == "hevc-vaapi" { "hevc_vaapi" } else { "h264_vaapi" };
        if probe_encoder(codec, true) {
            opts.encoder.as_str()
        } else {
            eprintln!(
                "warning: --encoder {} unavailable ({} / {VAAPI_DEVICE}); falling back to x264",
                opts.encoder, codec
            );
            "x264"
        }
    } else {
        opts.encoder.as_str()
    };
    // Encoder strategy: measured "best value" defaults (see README §encoding):
    //   hevc-nvenc p1 / CQ30 / ull   -> 1080p ~707 fps, smallest file
    //   nvenc      p1 / CQ26 / ull   -> 1080p ~656 fps, H.264 compatible
    //   x264       superfast / CRF22 -> 1080p ~480 fps, same look as veryfast/18
    //   x265       fast / CRF22
    //   VAAPI      fixed QP24 by default; --preset <n> maps to the driver's
    //              compression level when supplied.
    let is_nvenc = matches!(encoder, "nvenc" | "hevc-nvenc");
    let is_vaapi = matches!(encoder, "vaapi" | "hevc-vaapi");
    let is_hw = is_nvenc || is_vaapi;
    let codec = match encoder {
        "nvenc" => "h264_nvenc",
        "hevc-nvenc" => "hevc_nvenc",
        "vaapi" => "h264_vaapi",
        "hevc-vaapi" => "hevc_vaapi",
        "x265" => "libx265",
        _ => "libx264",
    };
    let (default_preset, default_tune, default_cq, default_crf) = match encoder {
        "hevc-nvenc" => ("p1", Some("ull"), 30, 22),
        "nvenc" => ("p1", Some("ull"), 26, 22),
        "vaapi" | "hevc-vaapi" => ("", None, 24, 22),
        "x265" => ("fast", None, 22, 22),
        _ => ("superfast", None, 22, 22),
    };
    let preset = opts.preset.clone().unwrap_or_else(|| default_preset.to_string());
    let tune = opts
        .tune
        .clone()
        .or_else(|| default_tune.map(str::to_string));
    // GPU YUV is only valid for the ffmpeg path and word-aligned dimensions.
    let use_yuv = opts.out.is_some()
        && opts.png_dir.is_none()
        && !opts.no_gpu_yuv
        && renderer.yuv_ready();
    if opts.out.is_some() && opts.png_dir.is_none() && !renderer.yuv_ready() {
        eprintln!(
            "note: {}x{} is not %8/even; GPU YUV disabled, using BGRA readback",
            opts.width, opts.height
        );
    }

    let mut output = if opts.render_only {
        Output::Null
    } else if let Some(dir) = &opts.png_dir {
        std::fs::create_dir_all(dir).expect("create png dir");
        Output::PngDir(dir.clone())
    } else if let Some(out) = &opts.out {
        let in_pix_fmt = if use_yuv {
            "nv12"
        } else if is_hw {
            "bgr0"
        } else {
            "bgra"
        };
        let mut encode_args: Vec<String> = Vec::new();
        if is_vaapi {
            // Input may already be NV12 (GPU readback) or BGRA/BGR0; the
            // filter normalizes it before uploading to a VAAPI surface.
            encode_args.push("-vf".into());
            encode_args.push("format=nv12,hwupload".into());
        }
        encode_args.push("-c:v".into());
        encode_args.push(codec.into());
        if is_vaapi {
            if let Some(level) = opts.preset.as_deref().and_then(|v| v.parse::<u32>().ok()) {
                encode_args.push("-compression_level".into());
                encode_args.push(level.to_string());
            }
        } else {
            encode_args.push("-preset".into());
            encode_args.push(preset.clone());
            if let Some(t) = &tune {
                encode_args.push("-tune".into());
                encode_args.push(t.clone());
            }
        }
        if is_vaapi {
            // Default to constant QP. With --rc cbr, leave bitrate control
            // to --ffmpeg-extra (-b:v ...), matching the NVENC CBR path.
            if opts.rc.as_deref() != Some("cbr") {
                let qp = opts.qp.or(opts.cq).unwrap_or(default_cq);
                encode_args.push("-qp".into());
                encode_args.push(qp.to_string());
            }
        } else if is_nvenc {
            let rc = opts.rc.clone().unwrap_or_else(|| "vbr".to_string());
            encode_args.push("-rc".into());
            encode_args.push(rc.clone());
            match rc.as_str() {
                "constqp" => {
                    let qp = opts.qp.or(opts.cq).unwrap_or(20);
                    encode_args.push("-qp".into());
                    encode_args.push(qp.to_string());
                }
                "cbr" => {
                    // Bitrate must come from --ffmpeg-extra (-b:v ...).
                    if let Some(cq) = opts.cq {
                        encode_args.push("-cq".into());
                        encode_args.push(cq.to_string());
                    }
                }
                _ => {
                    let cq = opts.cq.unwrap_or(default_cq);
                    encode_args.push("-cq".into());
                    encode_args.push(cq.to_string());
                    encode_args.push("-b:v".into());
                    encode_args.push("0".into());
                }
            }
            if codec == "hevc_nvenc" {
                encode_args.push("-pix_fmt".into());
                encode_args.push("yuv420p".into());
            }
        } else {
            let crf = opts.crf.unwrap_or(default_crf);
            encode_args.push("-crf".into());
            encode_args.push(crf.to_string());
            encode_args.push("-pix_fmt".into());
            encode_args.push("yuv420p".into());
        }
        let gop = opts.gop.unwrap_or_else(|| default_gop(opts.fps));
        encode_args.push("-g".into());
        encode_args.push(gop.to_string());
        encode_args.push("-movflags".into());
        encode_args.push("+faststart".into());
        // User extras last so they can override any default above.
        encode_args.extend(opts.ffmpeg_extra.iter().cloned());

        let (quality_label, quality_value) = if is_vaapi {
            ("qp", opts.qp.or(opts.cq).unwrap_or(default_cq))
        } else if is_nvenc {
            ("cq", opts.cq.unwrap_or(default_cq))
        } else {
            ("crf", opts.crf.unwrap_or(default_crf))
        };
        eprintln!(
            "encoder: {} (codec {codec}, preset {}, tune {}, quality {quality_label}/{quality_value}, input {in_pix_fmt}, yuv {use_yuv})",
            encoder,
            if preset.is_empty() { "-" } else { &preset },
            tune.as_deref().unwrap_or("-"),
        );
        if auto_pick {
            eprintln!(
                "hint: auto -> {}{} {}{} (best speed/size). Use --encoder nvenc/vaapi for H.264, --cq/--qp/--crf to tune quality.",
                encoder,
                if preset.is_empty() { String::new() } else { format!(" {preset}") },
                quality_label.to_uppercase(),
                quality_value
            );
        }

        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.arg("-y");
        if is_vaapi {
            cmd.arg("-vaapi_device").arg(VAAPI_DEVICE);
        }
        cmd
            .arg("-f").arg("rawvideo")
            .arg("-pix_fmt").arg(in_pix_fmt)
            .arg("-s").arg(format!("{}x{}", opts.width, opts.height))
            .arg("-r").arg(format!("{}", opts.fps))
            .arg("-i").arg("-");
        cmd.args(&encode_args);
        // With BGM or hitsounds the audio is muxed in a SECOND ffmpeg pass
        // after rendering (see below): muxing audio directly on the raw
        // pipe can grow ffmpeg's interleave queue without bound when fed
        // fast.
        let video_tmp = if audio_path.is_some() || hits_path.is_some() {
            format!("{}.video.tmp.mp4", out)
        } else {
            out.clone()
        };
        let mut child = cmd
            .arg(&video_tmp)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::fs::File::create("ffmpeg_err.log").unwrap())
            .spawn()
            .expect("failed to spawn ffmpeg (is it on PATH? or use --png-dir)");

        // Reader thread: owns ffmpeg stdin + the wgpu device handle. It maps
        // each submitted frame, waits only for that frame's submission,
        // writes, unmaps, and returns the ring slot.
        let (tx, rx) = std::sync::mpsc::sync_channel::<ReadbackFrame>(WRITER_QUEUE);
        let (ret_tx, ret_rx) = std::sync::mpsc::channel::<(ReadbackKind, usize)>();
        let device = renderer.device().clone();
        let handle = std::thread::spawn(move || {
            let mut stdin = child.stdin.take().expect("ffmpeg stdin");
            let mut scratch = Vec::new();
            for frame in rx {
                let kind = frame.kind;
                let slot = frame.slot;
                let result = write_readback_frame(&frame, &mut stdin, &device, &mut scratch);
                let _ = ret_tx.send((kind, slot));
                result?;
            }
            drop(stdin); // EOF -> ffmpeg finishes the encode
            let status = child.wait()?;
            if !status.success() {
                return Err(std::io::Error::other(format!("ffmpeg exited with {:?}", status.code())));
            }
            Ok(())
        });
        renderer.enable_async_readback(tx.clone(), ret_rx);
        Output::Ffmpeg { tx: Some(tx), handle: Some(handle) }
    } else {
        eprintln!("no output specified; use --out <file.mp4> or --png-dir <dir>");
        std::process::exit(2);
    };
    if use_yuv && !opts.render_only {
        renderer.release_bgra_readback();
    }
    let async_export = output.is_async();

    let total = frame_times.len();
    let t0 = std::time::Instant::now();
    let mut list = draw::DrawList::new();
    let assets = Assets { atlas: &atlas, bold: &fonts.bold, semibold: &fonts.semibold, light: &fonts.light, venera: &fonts.venera, regular: &fonts.regular, skin: &resolved_skin };
    let stats = std::env::var("RENDER_STATS").is_ok();
    let (mut s_build, mut s_submit) = (0.0f64, 0.0f64);
    let mut written = 0usize;

    for (n, &ft) in frame_times.iter().enumerate() {
        let ta = std::time::Instant::now();
        list.clear();
        if n < intro_frames {
            let elapsed_secs = n as f64 / opts.fps;
            osu_replay_render::intro::draw_intro(
                &intro_spec,
                &game,
                &assets,
                &state.mapper,
                &mut list,
                elapsed_secs,
                state.has_bg,
                state.has_avatar,
            );
        } else {
            let snap = game::snapshot_at(&game, ft);
            state.build_frame(&game, &assets, &snap, &mut list);
        }
        list.finish();
        if let Some(pt) = opts.probe {
            if (ft - pt).abs() < 30.0 {
                state.probe_dump(&game, ft, "probe.json");
            }
        }
        let tb = std::time::Instant::now();
        // Storyboard composites first: the atlas copies are queue-ordered
        // ahead of the scene submission below.
        if n >= intro_frames {
            if let Some(sb) = &mut sb_layer {
                let bright = crate::scene::effective_brightness(sb_dim, state.break_lighten, &game, ft);
                sb.set_dim(bright);
                sb.set_passing(game::health_at(&game, ft) >= 0.5);
                sb.render(ft, &mut renderer, &atlas);
            }
        }
        if opts.render_only {
            renderer.render_submit_only(&list, osu_replay_render::CLEAR);
        } else if use_yuv {
            renderer.render_deferred_yuv(&list, osu_replay_render::CLEAR, true);
        } else {
            renderer.render_deferred(&list, osu_replay_render::CLEAR);
        }
        let tc = std::time::Instant::now();
        if opts.render_only {
            // submit only; wait_idle() drains at the end.
        } else if !async_export {
            // PNG path: synchronous readback; PNG compression dominates.
            if renderer.pending_len() >= 1 {
                let mut buf = Vec::new();
                renderer.read_oldest_into(&mut buf);
                if let Err(e) = output.write_png(&buf, opts.width, opts.height, renderer.padded_row, written) {
                    eprintln!("error writing frame {}: {}", written, e);
                    std::process::exit(1);
                }
                written += 1;
            }
        } else {
            written += 1;
        }
        let td = std::time::Instant::now();
        s_build += tb.duration_since(ta).as_secs_f64();
        s_submit += tc.duration_since(tb).as_secs_f64();
        let _ = td;
        if n % 300 == 0 || n + 1 == total {
            eprintln!(
                "frame {}/{} (t={:.0}ms) elapsed {:.1}s",
                n + 1,
                total,
                ft,
                t0.elapsed().as_secs_f32()
            );
        }
    }
    if stats {
        eprintln!(
            "stats: build {:.2}s ({:.2}ms/f) | submit {:.2}s ({:.2}ms/f) | total {:.2}s",
            s_build, s_build * 1000.0 / total as f64,
            s_submit, s_submit * 1000.0 / total as f64,
            t0.elapsed().as_secs_f64()
        );
    }

    if opts.render_only {
        renderer.wait_idle();
        output.finish();
    } else if async_export {
        // Drop the render-thread sender, then let the writer drain and join.
        renderer.disable_async_readback();
        output.finish();
    } else {
        // Drain the last synchronous PNG frame(s).
        while renderer.pending_len() > 0 {
            let mut buf = Vec::new();
            renderer.read_oldest_into(&mut buf);
            if let Err(e) = output.write_png(&buf, opts.width, opts.height, renderer.padded_row, written) {
                eprintln!("error writing final frame: {}", e);
                std::process::exit(1);
            }
            written += 1;
        }
        output.finish();
    }

    // Second pass: mux the audio into the video (stream copy + AAC).
    // Audio file position = replay_time - offset*rate (offset is a
    // wall-time ms value, multiplied by the gameplay rate like lazer's
    // OffsetCorrectionClock). When that position is negative the replay
    // clock has not reached the track start yet — lazer holds the track
    // stopped and starts it once the file position crosses 0, reproduced
    // here by delaying the audio with leading silence (adelay) instead of
    // clamping the seek to 0 (the clamp started the music |t0| early and
    // silently disabled the offset for renders starting at t=0). Rate
    // mods tempo-stretch the track with atempo — the pitch stays intact,
    // a deliberate deviation from lazer's Track rate adjustment (which
    // resamples, pitch and tempo together) — except Nightcore, which
    // keeps the game's resampled pitch-up. The hitsound track is a
    // separate audio stream: with BGM present both are summed with amix
    // (normalize=0 keeps the levels as authored).
    if audio_path.is_some() || hits_path.is_some() {
        if let Some(out) = &opts.out {
            let offset = opts.audio_offset.unwrap_or(0.0);
            let rate = game.rate;
            let first = frame_times.first().map(|t| *t).unwrap_or(0.0);
            let seek_ms = first - offset * rate;
            let intro_delay_map_ms = intro_wall_secs * 1000.0 * rate;
            let tmp = format!("{}.video.tmp.mp4", out);
            if let Some(audio) = &audio_path {
                if intro_frames > 0 {
                    eprintln!(
                        "muxing audio: {} (offset {}ms, rate {}, file start {}ms, intro delay {:.3}s)",
                        audio,
                        offset,
                        rate,
                        seek_ms.max(0.0),
                        intro_wall_secs
                    );
                } else {
                    eprintln!("muxing audio: {} (offset {}ms, rate {}, file start {}ms)", audio, offset, rate, seek_ms.max(0.0));
                }
            }
            let mut cmd = std::process::Command::new("ffmpeg");
            cmd.arg("-y")
                .arg("-v").arg("error")
                .arg("-i").arg(&tmp);
            let mut bgm_filters: Vec<String> = Vec::new();
            let mut muted_cmd_path: Option<String> = None;
            if let Some(audio) = &audio_path {
                if (opts.bgm_volume - 1.0).abs() > 1e-6 {
                    bgm_filters.push(format!("volume={:.4}", opts.bgm_volume));
                }
                if seek_ms >= 0.0 {
                    cmd.arg("-ss").arg(format!("{:.3}", seek_ms / 1000.0));
                    if intro_delay_map_ms > 0.5 {
                        // Delay BGM past the prepended Showcase Intro. Kept
                        // BEFORE atempo/asetrate (in map ms) so rate scaling
                        // compresses it to exact `intro_wall_secs` wall time.
                        bgm_filters.push(format!("adelay={}:all=1", intro_delay_map_ms.round() as i64));
                    }
                } else {
                    // Negative file position: pad silence so the music
                    // begins exactly when the replay clock reaches the
                    // offset (plus any prepended Showcase Intro). The delay
                    // is inserted on the file (map) timeline and must be
                    // pushed BEFORE atempo, which compresses it to exact
                    // wall ms; atempo ahead of adelay stalls the graph's
                    // inter-stream sync under -shortest (ffmpeg 9) and
                    // mangles the mux.
                    let total_delay_map_ms = (-seek_ms) + intro_delay_map_ms;
                    bgm_filters.push(format!("adelay={}:all=1", total_delay_map_ms.round() as i64));
                }
                if (rate - 1.0).abs() > 1e-9 {
                    if game.nightcore || game.lazer_mods.daycore {
                        // Nightcore (1.5x) / Daycore (0.75x) scale pitch and tempo together.
                        let sr = probe_sample_rate(audio);
                        bgm_filters.push(format!("asetrate={},aresample={}", (sr as f64 * rate).round() as i64, sr));
                    } else {
                        // DT/HT: tempo-only stretch — atempo keeps the
                        // music's pitch, a deliberate deviation from the
                        // game, whose track rate adjustment resamples
                        // (pitch and tempo together). DT 1.5 / HT 0.75
                        // are within atempo's 0.5..100 range.
                        bgm_filters.push(format!("atempo={:.6}", rate));
                    }
                }
                if game.lazer_mods.muted {
                    if game.lazer_mods.muted_combo_count <= 0 && !game.lazer_mods.muted_inverse {
                        bgm_filters.push("volume=0".to_string());
                    } else {
                        // Emit 50ms-stepped `asendcmd` volume commands targeting a
                        // named `volume@muted` instance so `--bgm-volume` is never
                        // overwritten by `AVFILTER_CMD_FLAG_ONE`.
                        let tl = osu_replay_render::game::muted_volume_timeline(&game);
                        let wall_dur = frame_times.len() as f64 / opts.fps;
                        let intro_wall = intro_delay_map_ms / 1000.0 / rate.max(1e-6);
                        let script = build_muted_sendcmd_script(&tl, first, intro_wall, rate, wall_dur);
                        if !script.is_empty() {
                            let p = format!("{tmp}.muted.cmd");
                            if std::fs::write(&p, script).is_ok() {
                                let esc = p.replace('\\', "/").replace(':', "\\:");
                                bgm_filters.push(muted_bgm_filter_spec(&esc));
                                muted_cmd_path = Some(p);
                            }
                        }
                    }
                }
                cmd.arg("-i").arg(audio);
            }
            // Sum stage: plain float summation like the game's BASS mixer
            // (no limiter, no normalization), followed by the master
            // volume (`VolumeUniversal`) on the final mix — the game's
            // chain is per-channel volume x master, i.e. 0.6 x 0.6 at
            // osu! defaults. Overs clip exactly where the game's DAC
            // would.
            let master = if (opts.master_volume - 1.0).abs() > 1e-6 {
                format!(",volume={:.4}", opts.master_volume)
            } else {
                String::new()
            };
            // Always pad/trim audio to the exact rendered video duration so
            // short BGM never causes trailing video frames to be dropped, and
            // long BGM on clipped segments trims cleanly (never pass -shortest).
            let audio_dur_tail = format!("apad,atrim=duration={:.6}", frame_times.len() as f64 / opts.fps);
            match (&audio_path, &hits_path) {
                (Some(_), Some(hits)) => {
                    cmd.arg("-i").arg(hits);
                    // Ensure stereo layout on BGM before `amix` so mono BGM
                    // tracks never collapse stereo-panned hitsounds to mono.
                    let mut bgm_chain = bgm_filters.clone();
                    bgm_chain.push("aformat=channel_layouts=stereo".to_string());
                    let head = format!("[1:a]{}[bgm];[bgm][2:a]", bgm_chain.join(","));
                    cmd.arg("-filter_complex").arg(format!("{head}amix=inputs=2:normalize=0{master},{audio_dur_tail}[aout]"));
                    cmd.arg("-map").arg("0:v").arg("-map").arg("[aout]");
                }
                (Some(_), None) => {
                    let mut filters = bgm_filters.clone();
                    if !master.is_empty() {
                        filters.push(master.trim_start_matches(',').to_string());
                    }
                    filters.push(audio_dur_tail.clone());
                    cmd.arg("-af").arg(filters.join(","));
                    cmd.arg("-map").arg("0:v").arg("-map").arg("1:a");
                }
                (None, Some(hits)) => {
                    cmd.arg("-i").arg(hits);
                    let mut filters = Vec::new();
                    if !master.is_empty() {
                        filters.push(master.trim_start_matches(',').to_string());
                    }
                    filters.push(audio_dur_tail.clone());
                    cmd.arg("-af").arg(filters.join(","));
                    cmd.arg("-map").arg("0:v").arg("-map").arg("1:a");
                }
                (None, None) => unreachable!(),
            }
            cmd.arg("-c:v").arg("copy");
            // For integer FPS, pin the video track timescale to the fps so each
            // frame is exactly one tick and the container reports exact fps
            // (e.g. 60/1 instead of 1000000/16667); for fractional FPS, leave
            // Pass 1's timescale untouched so 59.94/29.97 are not rounded.
            if let Some(ts) = video_track_timescale(opts.fps) {
                cmd.arg("-video_track_timescale").arg(ts.to_string());
            }
            cmd.arg("-c:a").arg("aac").arg("-b:a").arg("192k");
            let status = cmd
                .arg("-movflags").arg("+faststart")
                .arg(out)
                .status()
                .expect("ffmpeg audio mux");
            let keep_tmp = std::env::var("HITSOUND_DEBUG").is_ok();
            if !keep_tmp {
                let _ = std::fs::remove_file(&tmp);
                if let Some(p) = muted_cmd_path {
                    let _ = std::fs::remove_file(&p);
                }
                if let Some(hits) = &hits_path {
                    let _ = std::fs::remove_file(hits);
                }
            }
            if !status.success() {
                eprintln!("error: audio mux failed");
                std::process::exit(1);
            }
        }
    }
    eprintln!("done: {} frames in {:.1}s", total, t0.elapsed().as_secs_f32());
}

fn build_muted_sendcmd_script(
    tl: &[(f64, f64, f64)],
    first_map_ms: f64,
    intro_wall_secs: f64,
    rate: f64,
    wall_dur: f64,
) -> String {
    let step = 0.05f64;
    let mut script = String::new();
    let mut wt = 0.0f64;
    let mut last_v = -1.0f64;
    while wt <= wall_dur {
        let map_t = first_map_ms + (wt - intro_wall_secs) * 1000.0 * rate;
        let v = osu_replay_render::game::eval_muted_volume(tl, map_t);
        if (v - last_v).abs() >= 0.004 || last_v < 0.0 {
            script.push_str(&format!("{wt:.3} volume@muted volume {v:.4};\n"));
            last_v = v;
        }
        wt += step;
    }
    script
}

fn muted_bgm_filter_spec(escaped_cmd_path: &str) -> String {
    format!("asendcmd=f='{escaped_cmd_path}',volume@muted=1.0:eval=frame")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_gop_is_two_seconds() {
        assert_eq!(default_gop(60.0), 120);
        assert_eq!(default_gop(59.94), 120);
        assert_eq!(default_gop(30.0), 60);
        assert_eq!(default_gop(120.0), 240);
        assert_eq!(default_gop(0.2), 1);
    }

    #[test]
    fn video_track_timescale_preserves_fractional_fps() {
        assert_eq!(video_track_timescale(60.0), Some(60));
        assert_eq!(video_track_timescale(120.0), Some(120));
        assert_eq!(video_track_timescale(30.0), Some(30));
        assert_eq!(video_track_timescale(59.94), None);
        assert_eq!(video_track_timescale(29.97), None);
        assert_eq!(video_track_timescale(23.976), None);
        assert_eq!(video_track_timescale(0.0), None);
    }

    #[test]
    fn muted_bgm_filter_targets_named_volume_instance() {
        let tl = vec![(f64::NEG_INFINITY, 1.0, 1.0), (100.0, 1.0, 0.0)];
        let script = build_muted_sendcmd_script(&tl, 0.0, 0.0, 1.0, 0.3);
        assert!(!script.is_empty());
        for line in script.lines() {
            assert!(line.contains(" volume@muted volume "), "unexpected command: {line}");
            assert!(!line.contains(" volume volume "), "bare volume target found: {line}");
        }
        let spec = muted_bgm_filter_spec("/tmp/a.cmd");
        assert_eq!(spec, "asendcmd=f='/tmp/a.cmd',volume@muted=1.0:eval=frame");
    }
}
