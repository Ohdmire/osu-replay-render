//! Results screen (lazer `osu.Game/Screens/Ranking`), drawn as the STATIC
//! end state of every entrance animation: the selected score's
//! `ScorePanel` in `PanelState.Expanded` with the accuracy gauge full,
//! all rank badges shown, the rank letter up and every counter at its
//! final value (lazer `FinishTransforms` state).
//!
//! Layout ports (all in the root container's 1024x768 virtual units,
//! scaled by `Mapper::virt`):
//!
//! - `ResultsScreen`: a grid of [content | bottom bar]; the bar is
//!   `TwoLayerButton.SIZE_EXTENDED.Y` (50) tall over `#333`.
//! - `ScorePanelList` centres the (single) panel in the content row
//!   (height 768 - 50 = 718).
//! - `ScorePanel`: 360x586 with a +20 vertical fudge; the top layer
//!   (`ExpandedPanelTopContent`: avatar + username) slides up
//!   `EXPANDED_TOP_LAYER_HEIGHT / 2` and the middle layer down the same,
//!   leaving a 53px strip visible above the panel body.
//! - `ExpandedPanelMiddleContent`: title/artist, the 230px
//!   `AccuracyCircle`, the rolling total score, star rating +
//!   difficulty icon + mods, difficulty name / creator, then the
//!   statistics grid (`AccuracyStatistic`, `ComboStatistic`,
//!   `PerformanceStatistic` + `HitResultStatistic` rows).
//!
//! Rank math: `ScoreProcessor.RankFromScore` cutoffs, osu!'s S/X miss
//! downgrade and `ModHidden.AdjustRank` (silver SH/XH).

use crate::draw::{draw_ttf_text, draw_ttf_text_alt, ttf_measure, ttf_measure_alt, Atlas, Blend, Colour, DrawList, TtfFont};
use crate::game::GameData;
use crate::scene::{Assets, Mapper};
use crate::skin::SkinTexture;
use osu_replay_judge::mods::Mods;
use osu_replay_judge::score::HitResult;

/// Which results screen `scene` draws after gameplay.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ResultsStyle {
    /// lazer `Screens/Ranking` expanded score panel. Historical default.
    #[default]
    Lazer,
    /// osu!stable ranking screen: `ranking-panel` / grade sprites / hit
    /// bursts laid out in the 768-tall skin coordinate space.
    Stable,
}

// -- ScorePanel ---------------------------------------------------------------

const EXPANDED_WIDTH: f32 = 360.0;
const EXPANDED_HEIGHT: f32 = 586.0;
pub const EXPANDED_TOP_LAYER_HEIGHT: f32 = 53.0;
const CORNER_RADIUS: f32 = 20.0;
/// `ScorePanel`'s `vertical_fudge`: the audio content sits 20 below the
/// tracking container's centre.
const VERTICAL_FUDGE: f32 = 20.0;
/// `TwoLayerButton.SIZE_EXTENDED.Y`: the results screen's bottom bar.
const BOTTOM_BAR_HEIGHT: f32 = 50.0;
const MIDDLE_PADDING: f32 = 10.0;
/// `StatisticsPanel.SIDE_PADDING`.
const SIDE_PADDING: f32 = 20.0;

// -- AccuracyCircle -----------------------------------------------------------

/// `ScoreProcessor` accuracy cutoffs (osu! standard).
const ACC_X: f64 = 1.0;
const ACC_S: f64 = 0.95;
const ACC_A: f64 = 0.9;
const ACC_B: f64 = 0.8;
const ACC_C: f64 = 0.7;
/// The D badge sits at 60% (`AccuracyCircle` hardcodes its own cutoff;
/// `ScoreProcessor.accuracy_cutoff_d` is 0 for the rank check itself).
const ACC_D_BADGE: f64 = 0.6;
/// SS is displayed as a 1% region, otherwise it would be invisible.
const VIRTUAL_SS_PERCENTAGE: f64 = 0.01;
/// Width of the spacing between grade circles, in accuracy fraction.
const GRADE_SPACING_PERCENTAGE: f64 = 2.0 / 360.0;
/// `AccuracyCircle`'s box inside the middle content.
const CIRCLE_SIZE: f32 = 230.0;
/// The gauge visually fills slightly past the target; the final alignment
/// nudge (`visual_alignment_offset`).
const VISUAL_ALIGNMENT_OFFSET: f64 = 0.001;

/// `ScoreRank` (display order: D < C < B < A < S < SH < X < XH).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Rank {
    D,
    C,
    B,
    A,
    S,
    SH,
    X,
    XH,
}

impl Rank {
    /// `OsuColour.ForRank`.
    pub fn colour(self) -> Colour {
        match self {
            Rank::X | Rank::XH => Colour::from_hex(0xDE31AE),
            Rank::S | Rank::SH => Colour::from_hex(0x02B5C3),
            Rank::A => Colour::from_hex(0x88DA20),
            Rank::B => Colour::from_hex(0xE3B130),
            Rank::C => Colour::from_hex(0xFF8E5D),
            Rank::D => Colour::from_hex(0xFF5A5A),
        }
    }

    /// `DrawableRank.GetRankLetter`.
    pub fn letter(self) -> &'static str {
        match self {
            Rank::X | Rank::XH => "SS",
            Rank::S | Rank::SH => "S",
            Rank::A => "A",
            Rank::B => "B",
            Rank::C => "C",
            Rank::D => "D",
        }
    }

    /// `ScoreRank` `LocalisableDescription` (`BeatmapsStrings.Rank*`),
    /// displayed by `BreakInfo.GradeDisplay`.
    pub fn description(self) -> &'static str {
        match self {
            Rank::XH => "Silver SS",
            Rank::X => "SS",
            Rank::SH => "Silver S",
            Rank::S => "S",
            Rank::A => "A",
            Rank::B => "B",
            Rank::C => "C",
            Rank::D => "D",
        }
    }

    /// `DrawableRank.GetRankLetterColour` (the letter ON the badge).
    fn letter_colour(self) -> (Colour, Colour) {
        match self {
            Rank::XH | Rank::SH => (Colour::from_hex(0xFFFFFF), Colour::from_hex(0xAFDFF0)),
            Rank::X | Rank::S => (Colour::from_hex(0xFFE7A8), Colour::from_hex(0xFFB800)),
            Rank::A => (Colour::from_hex(0x275227), Colour::from_hex(0x275227)),
            Rank::B => (Colour::from_hex(0x553A2B), Colour::from_hex(0x553A2B)),
            Rank::C => (Colour::from_hex(0x473625), Colour::from_hex(0x473625)),
            Rank::D => (Colour::from_hex(0x512525), Colour::from_hex(0x512525)),
        }
    }

    fn badge_letter_colour(self) -> Colour {
        let (top, bottom) = self.letter_colour();
        Colour::lerp(top, bottom, 0.5)
    }

    /// `ScoreProcessor.RankFromScore` + `OsuScoreProcessor` miss downgrade
    /// + `ModHidden.AdjustRank` / `ModFlashlight.AdjustRank`.
    pub fn from_score(accuracy: f64, misses: i64, silver: bool) -> Rank {
        let mut rank = if accuracy == ACC_X {
            Rank::X
        } else if accuracy >= ACC_S {
            Rank::S
        } else if accuracy >= ACC_A {
            Rank::A
        } else if accuracy >= ACC_B {
            Rank::B
        } else if accuracy >= ACC_C {
            Rank::C
        } else {
            Rank::D
        };
        // osu!: an S/SS with any miss is an A.
        if matches!(rank, Rank::S | Rank::X) && misses > 0 {
            rank = Rank::A;
        }
        if silver {
            rank = match rank {
                Rank::X => Rank::XH,
                Rank::S => Rank::SH,
                other => other,
            };
        }
        rank
    }

    /// osu!stable (classic osu!standard) grade rules based on 300/50/miss
    /// ratios over `great + ok + meh + misses`.
    ///
    /// - `SS`/`X`: 100% 300s (also returned when `total == 0`)
    /// - `S`: >90% 300s, <=1% 50s, and 0 misses
    /// - `A`: (>80% 300s and 0 misses) or >90% 300s
    /// - `B`: (>70% 300s and 0 misses) or >80% 300s
    /// - `C`: >60% 300s
    /// - `D`: otherwise
    ///
    /// Uses `i128` cross-multiplication to avoid floating-point rounding drift
    /// at exact ratio boundaries. Silver variants (`XH`/`SH`) apply when
    /// Hidden or Flashlight is active.
    pub fn from_stable_score(great: i64, ok: i64, meh: i64, misses: i64, silver: bool) -> Rank {
        let g = great.max(0) as i128;
        let o = ok.max(0) as i128;
        let m = meh.max(0) as i128;
        let miss = misses.max(0) as i128;
        let total = g + o + m + miss;

        let mut rank = if total == 0 || g == total {
            Rank::X
        } else if g * 10 > total * 9 && m * 100 <= total && miss == 0 {
            Rank::S
        } else if (g * 10 > total * 8 && miss == 0) || g * 10 > total * 9 {
            Rank::A
        } else if (g * 10 > total * 7 && miss == 0) || g * 10 > total * 8 {
            Rank::B
        } else if g * 10 > total * 6 {
            Rank::C
        } else {
            Rank::D
        };

        if silver {
            rank = match rank {
                Rank::X => Rank::XH,
                Rank::S => Rank::SH,
                other => other,
            };
        }
        rank
    }

    /// Compute the grade for a loaded replay using osu!stable rules when
    /// `game.classic` is true, and osu!lazer accuracy-based rules otherwise.
    pub fn for_game(game: &GameData) -> Rank {
        let great = stat_count(&game.final_statistics, HitResult::Great) as i64;
        let ok = stat_count(&game.final_statistics, HitResult::Ok) as i64;
        let meh = stat_count(&game.final_statistics, HitResult::Meh) as i64;
        let misses = stat_count(&game.final_statistics, HitResult::Miss) as i64;
        let silver = game.mods.hidden || game.mods.flashlight;
        if game.classic {
            Rank::from_stable_score(great, ok, meh, misses, silver)
        } else {
            Rank::from_score(game.final_accuracy, misses, silver)
        }
    }
}

/// `OsuColour.ForHitResult` (the statistic header colours).
fn colour_for_hit_result(result: HitResult) -> Colour {
    match result {
        HitResult::Miss | HitResult::LargeTickMiss => Colour::from_hex(0xED1121),
        HitResult::Meh => Colour::from_hex(0xFFCC22),
        HitResult::Ok => Colour::from_hex(0x88B300),
        HitResult::Good => Colour::from_hex(0xB3D944),
        HitResult::SmallTickHit | HitResult::LargeTickHit | HitResult::SliderTailHit | HitResult::Great => {
            Colour::from_hex(0x66CCFF)
        }
        _ => Colour::from_hex(0x99EEFF),
    }
}

/// Star-rating spectrum (`OsuColour.STAR_DIFFICULTY_SPECTRUM`).
/// The pill background and the difficulty name use this. The two stops
/// at 0.1 are intentional: below 0.1 is grey, 0.1 itself is already blue
/// (`SampleFromLinearGradient` skips a zero-width segment).
pub(crate) fn star_colour(stars: f64) -> Colour {
    const STOPS: [(f64, u32); 13] = [
        (0.1, 0xAAAAAA),
        (0.1, 0x4290FB),
        (1.25, 0x4FC0FF),
        (2.0, 0x4FFFD5),
        (2.5, 0x7CFF4F),
        (3.3, 0xF6F05C),
        (4.2, 0xFF8068),
        (4.9, 0xFF4E6F),
        (5.8, 0xC645B8),
        (6.7, 0x6563DE),
        (7.7, 0x18158E),
        (9.0, 0x000000),
        (10.0, 0x000000),
    ];
    sample_gradient(&STOPS, stars)
}

/// Star-rating text (`OsuColour.ForStarDifficultyText`), the colour of the
/// number and the star icon — not the pill. Below 6.5 the text is black at
/// 75%; from 6.5 up to 9 it is `Orange1`; at 9 and above it walks
/// `STAR_DIFFICULTY_TEXT_SPECTRUM`. The value is rounded to 2 decimals
/// first, the same way the other ports compare the cutoffs.
pub(crate) fn star_text_colour(stars: f64) -> Colour {
    const TEXT_STOPS: [(f64, u32); 5] = [
        (9.0, 0xF6F05C),
        (9.9, 0xFF8068),
        (10.6, 0xFF4E6F),
        (11.5, 0xC645B8),
        (12.4, 0x6563DE),
    ];
    let stars = (stars * 100.0).round() / 100.0;
    if stars < 6.5 {
        return Colour::from_hex(0x000000).opacity(0.75);
    }
    if stars < 9.0 {
        return Colour::from_hex(0xFFD966);
    }
    sample_gradient(&TEXT_STOPS, stars)
}

/// `ColourUtils.SampleFromLinearGradient` plus framework `Color4` interpolation
/// (sRGB → linear → lerp → sRGB). A stop is used only while `stars` is still
/// below the next stop, so two stops that share a position collapse to the
/// later colour.
fn sample_gradient(stops: &[(f64, u32)], stars: f64) -> Colour {
    let stars = (stars * 100.0).round() / 100.0;
    if stars < stops[0].0 {
        return Colour::from_hex(stops[0].1);
    }
    for w in stops.windows(2) {
        let (p0, c0) = w[0];
        let (p1, c1) = w[1];
        if stars >= p1 {
            continue;
        }
        let t = if p1 <= p0 { 0.0 } else { ((stars - p0) / (p1 - p0)) as f32 };
        return Colour::lerp_linear(Colour::from_hex(c0), Colour::from_hex(c1), t.clamp(0.0, 1.0));
    }
    Colour::from_hex(stops[stops.len() - 1].1)
}

// -- ModDisplay ----------------------------------------------------------------

/// `ModIcon.MOD_ICON_SIZE` (80) times `ModDisplay.MOD_ICON_SCALE` (0.6):
/// the gameplay HUD chip (`HUDOverlay`'s top-right `ModDisplay`).
pub const GAMEPLAY_MOD_BOX: f32 = 48.0;
/// Expanded `ModDisplay` spacing (`TransformSpacingTo(5, -10)`).
pub const GAMEPLAY_MOD_GAP: f32 = 5.0;

/// One active mod, in lazer `Mods.AsOrdered` order (`ModType`, then acronym).
pub struct ModChip {
    /// Shown in tests and available to callers. The badge itself is a sprite.
    #[allow(dead_code)]
    pub acronym: &'static str,
    /// `OsuColour.ForModType`.
    pub colour: u32,
    /// Index into `MOD_ICON_NAMES` / `Region::ModIcon`.
    pub icon: u16,
    /// Stable skin element. `None` for mods a legacy skin has no sprite
    /// for (Classic). A present name is used only when the user skin
    /// actually ships the file.
    pub legacy: Option<&'static str>,
}

/// Mods that should draw an icon, matching osu!lazer `ModExtensions.AsOrdered()`
/// (`osu.Game/Rulesets/Mods/ModExtensions.cs`: `OrderBy(m => m.Type).ThenBy(m => m.Acronym)`).
/// NC replaces DT and PF replaces SD, matching `OsuRuleset.ConvertFromLegacyMods`.
pub fn active_mods(mods: &Mods) -> Vec<ModChip> {
    active_mods_with_lazer(mods, false)
}

pub fn active_mods_with_lazer(mods: &Mods, traceable: bool) -> Vec<ModChip> {
    let lm = crate::game::LazerMods {
        traceable,
        ..Default::default()
    };
    active_mods_full(mods, &lm)
}

pub fn active_mods_full(mods: &Mods, lazer: &crate::game::LazerMods) -> Vec<ModChip> {
    let mut v = Vec::new();
    // DifficultyReduction (Lime1): DC, EZ, HT, NF.
    let lime = 0xB2FF66;
    // DifficultyIncrease (Red1): AC, BL, DT, FL, HD, HR, NC, PF, SD, TC.
    let red = 0xFF6666;
    // Conversion (Purple1): AL, SG (CL is added only in lazer `results::draw` for stable replays).
    let purple = 0x8C66FF;
    // Automation (Blue1): SO.
    let blue = 0x66CCFF;
    // Fun (Pink1): MU, NS.
    let pink = 0xFF66AB;
    // System (Yellow): SV2, TD.
    let yellow = 0xFFCC22;
    let push = |v: &mut Vec<ModChip>, acronym, colour, icon, legacy: Option<&'static str>| {
        v.push(ModChip { acronym, colour, icon, legacy });
    };
    if lazer.daycore {
        push(&mut v, "DC", lime, 16, None);
    }
    if mods.easy {
        push(&mut v, "EZ", lime, 0, Some("selection-mod-easy"));
    }
    if mods.half_time && !lazer.daycore {
        push(&mut v, "HT", lime, 8, Some("selection-mod-halftime"));
    }
    if mods.no_fail {
        push(&mut v, "NF", lime, 1, Some("selection-mod-nofail"));
    }
    if lazer.accuracy_challenge {
        push(&mut v, "AC", red, 17, None);
    }
    if lazer.blinds {
        push(&mut v, "BL", red, 15, None);
    }
    if mods.double_time && !mods.nightcore {
        push(&mut v, "DT", red, 6, Some("selection-mod-doubletime"));
    }
    if mods.flashlight {
        push(&mut v, "FL", red, 9, Some("selection-mod-flashlight"));
    }
    if mods.hidden {
        push(&mut v, "HD", red, 2, Some("selection-mod-hidden"));
    }
    if mods.hard_rock {
        push(&mut v, "HR", red, 3, Some("selection-mod-hardrock"));
    }
    if mods.nightcore {
        push(&mut v, "NC", red, 7, Some("selection-mod-nightcore"));
    }
    if mods.perfect {
        push(&mut v, "PF", red, 5, Some("selection-mod-perfect"));
    } else if mods.sudden_death {
        push(&mut v, "SD", red, 4, Some("selection-mod-suddendeath"));
    }
    if lazer.traceable {
        push(&mut v, "TC", red, 14, None);
    }
    if lazer.alternate {
        push(&mut v, "AL", purple, 18, None);
    }
    if lazer.single_tap {
        push(&mut v, "SG", purple, 19, None);
    }
    if mods.spun_out {
        push(&mut v, "SO", blue, 10, Some("selection-mod-spunout"));
    }
    if lazer.muted {
        push(&mut v, "MU", pink, 20, None);
    }
    if lazer.no_scope {
        push(&mut v, "NS", pink, 21, None);
    }
    if mods.score_v2 {
        push(&mut v, "SV2", yellow, 12, Some("selection-mod-scorev2"));
    }
    if mods.touch_device {
        push(&mut v, "TD", yellow, 13, Some("selection-mod-touchdevice"));
    }
    v
}

fn lazer_results_mods(game: &GameData) -> Vec<ModChip> {
    let mut mods = active_mods_full(&game.mods, &game.lazer_mods);
    if game.classic {
        // Lazer's Classic (CL) badge is shown exclusively on the lazer
        // results screen for stable replays, in `ModExtensions.AsOrdered()`
        // order (Conversion: after AL, before SG / SO / MU / NS / SV2 / TD).
        let pos = mods
            .iter()
            .position(|m| matches!(m.acronym, "SG" | "SO" | "MU" | "NS" | "SV2" | "TD"))
            .unwrap_or(mods.len());
        mods.insert(
            pos,
            ModChip {
                acronym: "CL",
                colour: 0x8C66FF,
                icon: 11,
                legacy: None,
            },
        );
    }
    mods
}

/// Sizing for [`draw_mod_icon`]. Lengths are virtual units; `scale` is
/// `Mapper::virt` (virtual unit to screen px).
pub enum ModIconFit {
    /// Lazer `ModIcon`: the hex (or a user `selection-mod-*`) fits in a
    /// square of side `box`.
    Box { side: f32, scale: f32 },
    /// Stable ranking: a user `selection-mod-*` at its authored display
    /// size. A skin that omits the element falls back to the osu-resources
    /// hex of side `fallback`.
    Native { scale: f32, fallback: f32 },
}

/// Draw one mod.
///
/// The user skin wins when it has the matching `selection-mod-*` (stable
/// skins ship these as full-colour badges). Otherwise the chip is lazer's
/// `ModIcon`: `Icons/BeatmapDetails/mod-icon` tinted with the mod-type
/// colour, and the `Icons/Mods/mod-*` glyph at
/// `Interpolation.ValueAt(0.1, Black, backgroundColour)`.
pub fn draw_mod_icon(list: &mut DrawList, assets: &Assets, center_virtual: [f32; 2], fit: ModIconFit, chip: &ModChip) {
    let scale = match fit {
        ModIconFit::Box { scale, .. } | ModIconFit::Native { scale, .. } => scale,
    };
    let center = [center_virtual[0] * scale, center_virtual[1] * scale];
    if let Some(name) = chip.legacy {
        if let Some(tex) = assets.skin.legacy_texture(name) {
            let (dw, dh) = (tex.display_width().max(1.0), tex.display_height().max(1.0));
            let (w, h) = match fit {
                ModIconFit::Box { side, scale } => {
                    let k = side / dw.max(dh);
                    (dw * k * scale, dh * k * scale)
                }
                ModIconFit::Native { scale, .. } => (dw * scale, dh * scale),
            };
            list.image(assets.atlas, tex.region, center, [w, h], 0.0, Colour::WHITE, Blend::Alpha);
            return;
        }
    }
    let side = match fit {
        ModIconFit::Box { side, .. } => side,
        ModIconFit::Native { fallback, .. } => fallback,
    };
    let col = Colour::from_hex(chip.colour);
    // Glyph sits flush with the hex: the 135-wide asset's hex is 131×92,
    // and the component is square so the height ratio uses 135 too.
    list.image(
        assets.atlas,
        crate::draw::Region::ModIconBg,
        center,
        [side * scale, side * (100.0 / 135.0) * scale],
        0.0,
        col,
        Blend::Alpha,
    );
    list.image(
        assets.atlas,
        crate::draw::Region::ModIcon(chip.icon),
        center,
        [side * (131.0 / 135.0) * scale, side * (92.0 / 135.0) * scale],
        0.0,
        Colour::lerp(Colour::from_hex(0x000000), col, 0.1),
        Blend::Alpha,
    );
}

// -- Formatting -----------------------------------------------------------------

/// `"N0"`: thousands-separated integer.
fn fmt_thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    let neg = n < 0;
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{}", out)
    } else {
        out
    }
}

/// `FormatUtils.FormatAccuracy`: floored to 4 decimals, then "0.00%" — a
/// 99.9999% play must never display as 100.00%.
fn fmt_accuracy(a: f64) -> String {
    let floored = (a * 10_000.0).floor() / 10_000.0;
    format!("{:.2}%", floored * 100.0)
}

/// `FormatUtils.FormatStarRating`: floored to 2 decimals.
fn fmt_stars(s: f64) -> String {
    let floored = (s * 100.0).floor() / 100.0;
    format!("{:.2}", floored)
}

// -- Text helpers ----------------------------------------------------------------

/// Ink height of a string (px at the given size).
fn text_h_with(font: &TtfFont, alt: bool, text: &str, size: f32, spacing: f32) -> f32 {
    let (_, top, bottom) = if alt {
        ttf_measure_alt(font, text, size, spacing)
    } else {
        ttf_measure(font, text, size, spacing)
    };
    (bottom - top).max(0.0)
}

/// Sprite line-box height: ink plus a little leading (framework SpriteText
/// reserves the full glyph line box).
fn line_h(font: &TtfFont, text: &str, size: f32) -> f32 {
    text_h_with(font, false, text, size, 0.0) + size * 0.2
}

fn line_h_alt(font: &TtfFont, text: &str, size: f32) -> f32 {
    text_h_with(font, true, text, size, 0.0) + size * 0.2
}

/// Hard-truncates to `max_w` px (TruncatingSpriteText; no ellipsis).
fn trunc_with(font: &TtfFont, alt: bool, text: &str, size: f32, spacing: f32, max_w: f32) -> String {
    let measure = |s: &str| {
        if alt {
            ttf_measure_alt(font, s, size, spacing).0
        } else {
            ttf_measure(font, s, size, spacing).0
        }
    };
    if measure(text) <= max_w {
        return text.to_string();
    }
    let mut s = text.to_string();
    while !s.is_empty() {
        s.pop();
        if measure(&s) <= max_w {
            break;
        }
    }
    s
}

fn trunc(font: &TtfFont, text: &str, size: f32, spacing: f32, max_w: f32) -> String {
    trunc_with(font, false, text, size, spacing, max_w)
}

/// Draws a string whose ink colour blends vertically from `top` to
/// `bottom` (per-glyph, by splitting each glyph quad at its midline —
/// lazer's `ColourInfo.GradientVertical` on a sprite text).
#[allow(clippy::too_many_arguments)]
fn draw_gradient_text(
    list: &mut DrawList,
    atlas: &Atlas,
    font: &TtfFont,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    top: Colour,
    bottom: Colour,
    spacing: f32,
) {
    let em = TtfFont::class_for(size_px);
    let scale = size_px / em as f32;
    let mut width = 0.0f32;
    for c in text.chars() {
        if let Some(g) = font.glyphs.get(&(c, em)) {
            width += g.advance * scale + spacing;
        }
    }
    if !text.is_empty() {
        width -= spacing;
    }
    let mut top_ink = f32::MAX;
    let mut bot_ink = f32::MIN;
    for c in text.chars() {
        if let Some(g) = font.glyphs.get(&(c, em)) {
            top_ink = top_ink.min(g.yoff);
            bot_ink = bot_ink.max(g.yoff + g.h);
        }
    }
    if top_ink == f32::MAX {
        return;
    }
    let baseline = center[1] - (top_ink + bot_ink) * 0.5 * scale;
    let mid = (top_ink + bot_ink) * 0.5;
    let mut pen_x = center[0] - width * 0.5;
    let ah = atlas.height as f32;
    for c in text.chars() {
        let g = match font.glyphs.get(&(c, em)) {
            Some(g) => g,
            None => continue,
        };
        let x = pen_x + g.xoff * scale;
        let y0 = baseline + g.yoff * scale;
        let h_full = g.h * scale;
        // Split v at the glyph's midpoint relative to the string's ink band
        // so all glyphs share one horizontal gradient line.
        let split = ((mid - g.yoff) / g.h).clamp(0.12, 0.88);
        let w = g.w * scale;
        list.set_blend(Blend::Alpha);
        list.image_sub(
            atlas,
            crate::draw::Region::Glyph { weight: 0, c, em },
            [x + w * 0.5, y0 + h_full * split * 0.5],
            [w, h_full * split],
            0.0,
            top,
            Blend::Alpha,
            0.0,
            0.0,
            1.0,
            split,
        );
        list.image_sub(
            atlas,
            crate::draw::Region::Glyph { weight: 0, c, em },
            [x + w * 0.5, y0 + h_full * (split + 1.0) * 0.5],
            [w, h_full * (1.0 - split)],
            0.0,
            bottom,
            Blend::Alpha,
            0.0,
            split,
            1.0,
            1.0,
        );
        pen_x += g.advance * scale + spacing;
    }
}

// -- Statistics model -------------------------------------------------------------

fn stat_count(stats: &[(HitResult, i32)], r: HitResult) -> i32 {
    stats.iter().find(|(s, _)| *s == r).map(|&(_, c)| c).unwrap_or(0)
}

/// One `HitResultStatistic` for the bottom grids.
struct HitStat {
    result: HitResult,
    name: &'static str,
    count: i32,
    /// `GetStatisticsForDisplay`: null for the classic accuracy judgements,
    /// the maximum count for the tick/bonus types.
    max_count: Option<i32>,
}

impl HitStat {
    /// `ScoreInfo.GetStatisticsForDisplay` for osu!standard, in
    /// `EnumExtensions.GetValuesInOrder` order: the accuracy judgements
    /// first, then the completion counts (only when the map has any).
    fn rows(stats: &[(HitResult, i32)], max_stats: &[(HitResult, i32)]) -> (Vec<HitStat>, Vec<HitStat>) {
        let mut row1 = Vec::new();
        for (r, name) in [
            (HitResult::Great, "GREAT"),
            (HitResult::Ok, "OK"),
            (HitResult::Meh, "MEH"),
            (HitResult::Miss, "MISS"),
        ] {
            row1.push(HitStat { result: r, name, count: stat_count(stats, r), max_count: None });
        }
        let mut row2 = Vec::new();
        for (r, name) in [
            (HitResult::LargeTickHit, "L TICK"),
            (HitResult::SmallTickHit, "S TICK"),
            (HitResult::SliderTailHit, "SLIDER TAIL"),
            (HitResult::LargeBonus, "L BONUS"),
            (HitResult::SmallBonus, "S BONUS"),
        ] {
            let max = stat_count(max_stats, r);
            if max > 0 {
                row2.push(HitStat { result: r, name, count: stat_count(stats, r), max_count: Some(max) });
            }
        }
        (row1, row2)
    }
}

// -- The screen -------------------------------------------------------------------

/// Everything the painter needs beyond `GameData`: the score display mode
/// and whether the atlas carries a (blurred) beatmap background / a
/// custom avatar image.
pub struct ResultsView<'a> {
    pub game: &'a GameData,
    /// Show the lazer `ScoringMode.Classic` display total (the standardised
    /// score converted through `ScoreInfoExtensions`), not stable ScoreV1.
    pub classic_score: bool,
    /// The atlas carries the (pre-blurred) beatmap background.
    pub has_bg: bool,
    /// The atlas carries the custom avatar (`--avatar` / config).
    pub has_avatar: bool,
}

/// `PlayedOnText` format (`d MMMM yyyy HH:mm`, 24-hour) from the .osr's
/// .NET ticks (100 ns since 0001-01-01, stored as a UTC instant),
/// rendered in the system's local time like lazer's `ToLocalTime()`.
fn format_played_on(ticks: u64) -> String {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    // .NET epoch (0001-01-01) is 62135596800 s before 1970-01-01.
    let secs = (ticks / 10_000_000) as i64 - 62_135_596_800;
    let wall = secs + local_utc_offset(secs) as i64;
    let days = wall.div_euclid(86_400);
    let sod = wall.rem_euclid(86_400);
    let (hh, mm) = (sod / 3600, (sod % 3600) / 60);
    // Civil-from-days (Howard Hinnant): days since 1970-01-01 -> y/m/d.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("Played on {} {} {} {:02}:{:02}", d, MONTHS[(m - 1) as usize], y, hh, mm)
}

/// The system zone's UTC offset (seconds) in effect at `unix_secs`,
/// read from the TZif database at `/etc/localtime` (v1 32-bit block for
/// old data, v2+ 64-bit block when present). UTC (0) when unavailable.
fn local_utc_offset(unix_secs: i64) -> i32 {
    let Ok(data) = std::fs::read("/etc/localtime") else { return 0 };
    if data.len() < 44 || &data[0..4] != b"TZif" {
        return 0;
    }
    let version = data[4];
    // `tzif_block` expects `counts_pos` at the count array, i.e. header
    // start + 20 (magic 4 + version 1 + reserved 15).
    let try_block = |counts_pos: usize, time_size: usize| -> Option<(Vec<i64>, Vec<i32>, i32)> {
        let (t, o, f, _) = tzif_block(&data, counts_pos, time_size)?;
        Some((t, o, f))
    };
    // Preferred: the v2+ 64-bit block. "Slim" files truncate the v1 data,
    // so its counts can't locate the second header — scan for the next
    // TZif magic instead of trusting them.
    let mut best = try_block(20, 4);
    if version >= b'2' {
        let mut from = 4;
        while let Some(p) = find_sub(&data, from, b"TZif") {
            if let Some(b) = try_block(p + 20, 8) {
                best = Some(b);
                break;
            }
            from = p + 1;
        }
    }
    let Some((times, offsets, fallback)) = best else { return 0 };
    let idx = times.partition_point(|&t| t <= unix_secs);
    if idx == 0 { fallback } else { offsets[idx - 1] }
}

/// Finds the next `needle` occurrence in `haystack` at or after `from`.
fn find_sub(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// Parses one TZif data block at `pos`: returns (transition times,
/// per-transition offsets, default offset = first non-DST type).
fn tzif_block(data: &[u8], pos: usize, time_size: usize) -> Option<(Vec<i64>, Vec<i32>, i32, usize)> {
    let u32be = |o: usize| -> Option<u32> { Some(u32::from_be_bytes(data.get(o..o + 4)?.try_into().ok()?)) };
    let mut counts = [0usize; 6];
    for (i, c) in counts.iter_mut().enumerate() {
        *c = u32be(pos + i * 4)? as usize;
    }
    let [isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt] = counts;
    let mut pos = pos + 24;
    let mut times = Vec::with_capacity(timecnt.min(1 << 20));
    for i in 0..timecnt {
        let o = pos + i * time_size;
        let b = data.get(o..o + time_size)?;
        times.push(if time_size == 8 {
            i64::from_be_bytes(b.try_into().ok()?)
        } else {
            i32::from_be_bytes(b.try_into().ok()?) as i64
        });
    }
    pos += timecnt * time_size;
    let mut indices = Vec::with_capacity(timecnt.min(1 << 20));
    for i in 0..timecnt {
        indices.push(*data.get(pos + i)?);
    }
    pos += timecnt;
    let mut types = Vec::with_capacity(typecnt.min(1 << 16));
    let mut fallback = 0i32;
    for i in 0..typecnt {
        let o = pos + i * 6;
        let utoff = i32::from_be_bytes(data.get(o..o + 4)?.try_into().ok()?);
        let isdst = *data.get(o + 4)?;
        if i == 0 || (isdst == 0 && fallback == 0) {
            fallback = utoff;
        }
        types.push(utoff);
    }
    pos += typecnt * 6 + charcnt + leapcnt * (4 + time_size) + isstdcnt + isutcnt;
    let offsets = indices.into_iter().map(|ti| types[ti as usize]).collect();
    Some((times, offsets, fallback, pos))
}

/// `AccuracyCircle`'s final gauge target with all the alignment nudges
/// (`LoadComplete`: notch avoidance, virtual-SS clamp, visual offset).
fn accuracy_gauge_target(accuracy: f64, rank: Rank, failed_s: bool) -> f64 {
    if failed_s {
        return ACC_S - GRADE_SPACING_PERCENTAGE / 2.0 - VISUAL_ALIGNMENT_OFFSET;
    }
    let mut target = accuracy;
    for p in [ACC_S, ACC_A, ACC_B, ACC_C] {
        if (p - target).abs() < GRADE_SPACING_PERCENTAGE / 2.0 {
            let dir = if target >= p { 1.0 } else { -1.0 };
            target = p + dir * GRADE_SPACING_PERCENTAGE / 2.0;
            break;
        }
    }
    if matches!(rank, Rank::X | Rank::XH) {
        target = 1.0;
    } else {
        target = target.min(ACC_X - VIRTUAL_SS_PERCENTAGE - GRADE_SPACING_PERCENTAGE / 2.0);
    }
    if target < 1.0 && target >= VISUAL_ALIGNMENT_OFFSET {
        target -= VISUAL_ALIGNMENT_OFFSET;
    }
    target
}

/// Angle (degrees, draw.rs convention: 0 = +x, y down, positive clockwise)
/// of an accuracy on the gauge: top at 100%, sweeping counter-clockwise
/// (`RankBadge.circlePosition`: `-PI/2 - (1 - p) * 2PI`).
fn angle_for_accuracy(a: f64) -> f32 {
    -90.0 - (1.0 - a) as f32 * 360.0
}

/// Draws one vertical-gradient arc segment set (the accuracy gauge's
/// `ColourInfo.GradientVertical(#7CF6FF, #BAFFA9)`).
fn draw_gradient_arc(
    list: &mut DrawList,
    centre: [f32; 2],
    band_radius: f32,
    thickness: f32,
    box_r: f32,
    sweep: f64,
) {
    let (c0, c1) = (Colour::from_hex(0x7CF6FF), Colour::from_hex(0xBAFFA9));
    let segs = 96;
    let start = -450.0f32;
    let r_in = band_radius - thickness * 0.5;
    let r_out = band_radius + thickness * 0.5;
    let pt = |rad: f32, a_deg: f32| -> [f32; 2] {
        let (sn, cs) = a_deg.to_radians().sin_cos();
        [centre[0] + rad * cs, centre[1] + rad * sn]
    };
    // framework `GradientVertical`: the colour varies with the vertex's Y
    // across the drawable box (top #7CF6FF -> bottom #BAFFA9). Per-vertex
    // colours keep the band continuous - no segment seams.
    let col_at = |y: f32| -> Colour {
        let t = ((y - (centre[1] - box_r)) / (2.0 * box_r)).clamp(0.0, 1.0);
        Colour::lerp(c0, c1, t)
    };
    for i in 0..segs {
        let f0 = i as f32 / segs as f32;
        let f1 = (i + 1) as f32 / segs as f32;
        let a0 = start + f0 * sweep as f32 * 360.0;
        let a1 = start + f1 * sweep as f32 * 360.0;
        let (pi0, po0) = (pt(r_in, a0), pt(r_out, a0));
        let (pi1, po1) = (pt(r_in, a1), pt(r_out, a1));
        list.quad_gradient(
            &[pi0, po0, po1, pi1],
            [col_at(pi0[1]), col_at(po0[1]), col_at(po1[1]), col_at(pi1[1])],
            Blend::Alpha,
        );
    }
}

/// Full-screen beatmap background for the results screen. Lazer blurs it
/// and tints `Gray(0.5)`; stable draws the raw cover. The beatmap image
/// alone — not the last gameplay frame.
pub fn draw_backdrop(style: ResultsStyle, view: &ResultsView, assets: &Assets, m: &Mapper, list: &mut DrawList) {
    if !view.has_bg {
        return;
    }
    let (region, colour) = match style {
        ResultsStyle::Lazer => (crate::draw::Region::BackgroundBlurred, Colour::rgb(0.5, 0.5, 0.5)),
        ResultsStyle::Stable => (crate::draw::Region::Background, Colour::rgb(0.75, 0.75, 0.75)),
    };
    let rect = assets.atlas.region_rect(region);
    let (rw, rh) = (rect.x1 - rect.x0, rect.y1 - rect.y0);
    let k = (m.screen_w / rw).max(m.screen_h / rh);
    list.image(
        assets.atlas,
        region,
        [m.screen_w * 0.5, m.screen_h * 0.5],
        [rw * k, rh * k],
        0.0,
        colour,
        Blend::Alpha,
    );
}

/// The full results screen. `mapper` supplies the virtual-unit scale.
pub fn draw(view: &ResultsView, assets: &Assets, m: &Mapper, list: &mut DrawList) {
    let game = view.game;
    let s = m.virt; // virtual unit -> screen px
    let cw = m.screen_w / s; // canvas width in virtual units (1365.33 at 16:9)
    let px = |v: [f32; 2]| -> [f32; 2] { [v[0] * s, v[1] * s] };
    // Score values.
    let silver = game.mods.hidden || game.mods.flashlight;
    let rank = Rank::for_game(game);
    let failed_s = game.final_accuracy >= ACC_S && rank == Rank::A;
    let score = if view.classic_score { game.final_classic_score } else { game.final_score };

    // Blurred beatmap image at Gray(0.5). Painted again at full opacity
    // by `draw_backdrop` before this fade, so the plate does not reveal
    // the playfield underneath.
    draw_backdrop(ResultsStyle::Lazer, view, assets, m, list);

    // ------------------------------------------------------------------
    // Bottom bar (`ResultsScreen`'s bottom grid row: #333 box).
    // ------------------------------------------------------------------
    let bar_top = 768.0 - BOTTOM_BAR_HEIGHT;
    list.quad_gradient(
        &[px([0.0, bar_top]), px([cw, bar_top]), px([cw, 768.0]), px([0.0, 768.0])],
        [
            Colour::from_hex(0x333333),
            Colour::from_hex(0x333333),
            Colour::from_hex(0x333333),
            Colour::from_hex(0x333333),
        ],
        Blend::Alpha,
    );

    // ------------------------------------------------------------------
    // ScorePanel, detached to the LEFT edge (`StatisticsPanel` visible:
    // `MoveToX(StatisticsPanel.SIDE_PADDING)`), vertically centred in the
    // content row + the vertical fudge.
    // ------------------------------------------------------------------
    let c = [SIDE_PADDING + EXPANDED_WIDTH * 0.5, (768.0 - BOTTOM_BAR_HEIGHT) * 0.5 + VERTICAL_FUDGE];

    // Top layer strip (#444 -> #333): 360 x 53 sitting above the body.
    // Lazer `ScorePanel` expanded: the top layer (120 tall) moves UP by
    // 53/2 and the middle layer DOWN by 53/2, so the visible 53-unit
    // strip's bottom edge sits FLUSH on the body's top edge — no gap.
    let strip_c = [c[0], c[1] - EXPANDED_HEIGHT * 0.5];
    list.rounded_rect(
        px(strip_c),
        [EXPANDED_WIDTH * s, EXPANDED_TOP_LAYER_HEIGHT * s],
        CORNER_RADIUS * s,
        Colour::from_hex(0x444444),
        Colour::from_hex(0x333333),
        Blend::Alpha,
    );

    // Middle layer (#555 -> #333) + the user-cover white wash.
    let body_c = [c[0], c[1] + EXPANDED_TOP_LAYER_HEIGHT * 0.5];
    let body_size = [EXPANDED_WIDTH * s, EXPANDED_HEIGHT * s];
    list.rounded_rect(
        px(body_c),
        body_size,
        CORNER_RADIUS * s,
        Colour::from_hex(0x555555),
        Colour::from_hex(0x333333),
        Blend::Alpha,
    );
    list.rounded_rect(
        px(body_c),
        body_size,
        CORNER_RADIUS * s,
        Colour::from_hex(0xFFFFFF).opacity(0.28),
        Colour::from_hex(0x444444).opacity(0.0),
        Blend::Alpha,
    );

    // ------------------------------------------------------------------
    // Top layer content: avatar + username. `ExpandedPanelTopContent`
    // anchors its CENTRE to the strip's top edge, so the avatar straddles
    // the panel's top.
    // ------------------------------------------------------------------
    let user = if game.player.is_empty() { "osu!" } else { game.player.as_str() };
    let user_h = line_h(assets.semibold, user, 16.0);
    // Avatar contained from the strip's TOP EDGE downward (lazer lets it
    // straddle above; here it must not reach the very top).
    let strip_top = strip_c[1] - EXPANDED_TOP_LAYER_HEIGHT * 0.5;
    // Lazer `ExpandedPanelTopContent`: the 80-unit avatar + username flow
    // is centred on the top layer's TopCentre (26.5 above the panel top),
    // so the avatar straddles the strip and the username ends just above
    // the body. Header positions track the strip's new, flush placement.
    let header_up = 50.5;
    let avatar_c = [c[0], strip_top + 40.0 - header_up];
    list.rounded_rect(
        px(avatar_c),
        [80.0 * s, 80.0 * s],
        CORNER_RADIUS * s,
        Colour::from_hex(0x6B6B7A),
        Colour::from_hex(0x3A3A44),
        Blend::Alpha,
    );
    // Custom avatar (`--avatar` / config `avatar`): the atlas carries it
    // cover-cropped square with pre-masked rounded corners; drawn over
    // the placeholder box (its corners show through the mask).
    // Placeholder otherwise: the player's initial (no network fetch).
    if view.has_avatar {
        list.image(
            assets.atlas,
            crate::draw::Region::Avatar,
            px(avatar_c),
            [80.0 * s, 80.0 * s],
            0.0,
            Colour::WHITE,
            Blend::Alpha,
        );
    } else {
        let initial = user.chars().next().map(|ch| ch.to_uppercase().next().unwrap_or(ch)).unwrap_or('?');
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            &initial.to_string(),
            px(avatar_c),
            34.0 * s,
            Colour::WHITE.opacity(0.85),
            0.0,
            Blend::Alpha,
        );
    }
    let username_c = [c[0], strip_top + 80.0 - header_up + user_h * 0.5 + 4.0];
    draw_ttf_text(
        list,
        assets.atlas,
        assets.semibold,
        false,
        user,
        px(username_c),
        16.0 * s,
        Colour::WHITE,
        0.0,
        Blend::Alpha,
    );

    // "Played on ..." (lazer `PlayedOnText`: size 10 SemiBold anchored to
    // the bottom centre of the expanded panel; format `d MMMM yyyy HH:mm`).
    if let Some(ticks) = game.played_at_ticks {
        let text = format_played_on(ticks);
        let by = body_c[1] + EXPANDED_HEIGHT * 0.5 - 14.0;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            &text,
            px([c[0], by]),
            10.0 * s,
            Colour::WHITE,
            0.0,
            Blend::Alpha,
        );
    }

    // ------------------------------------------------------------------
    // Middle content.
    // ------------------------------------------------------------------
    let inner_w = EXPANDED_WIDTH - MIDDLE_PADDING * 2.0;
    let mut y = body_c[1] - EXPANDED_HEIGHT * 0.5 + MIDDLE_PADDING;

    // Measure the fixed-height blocks for the fit pass.
    let title = trunc_with(assets.semibold, true, &game.map_meta.title, 20.0, 0.0, inner_w);
    let artist = trunc(assets.semibold, &game.map_meta.artist, 14.0, 0.0, inner_w);
    let title_h = line_h_alt(assets.semibold, &title, 20.0);
    let artist_h = line_h(assets.semibold, &artist, 14.0);
    let score_text = fmt_thousands(score);
    let score_raw_w = ttf_measure(assets.light, &score_text, 60.0, -5.0).0;
    let score_scale = if score_raw_w > inner_w && score_raw_w > 0.0 {
        inner_w / score_raw_w
    } else {
        1.0
    };
    let score_size = 60.0 * score_scale;
    let score_spacing = -5.0 * score_scale;
    let score_h = line_h(assets.light, &score_text, score_size) + 5.0;
    let diff = trunc(assets.semibold, &game.map_meta.version, 16.0, 0.0, inner_w);
    let diff_h = line_h(assets.semibold, &diff, 16.0);
    let creator_line = if game.map_meta.creator.is_empty() {
        String::new()
    } else {
        format!("mapped by {}", game.map_meta.creator)
    };
    let creator_name = if creator_line.is_empty() { String::new() } else { game.map_meta.creator.clone() };
    let creator_h = if creator_line.is_empty() { 0.0 } else { line_h(assets.regular, &creator_line, 12.0) };
    let mods = lazer_results_mods(game);
    let mods_row_h = if mods.is_empty() { 22.0 } else { 40.0 };

    let (row1, row2) = HitStat::rows(&game.final_statistics, &game.final_maximum_statistics);
    let counter_h = |t: &str| line_h(assets.regular, t, 20.0);
    let r1_h = 12.0 + counter_h("0") + 2.0;
    let r2_h = if row2.is_empty() { 0.0 } else { 12.0 + counter_h("0") + 2.0 };
    let top_stats_h = 12.0 + counter_h("0") + 2.0;

    let fixed = title_h
        + artist_h
        + CIRCLE_SIZE
        + score_h
        + mods_row_h
        + diff_h
        + creator_h
        + top_stats_h
        + r1_h
        + r2_h
        + 2.0 * 5.0;
    // Compress the flexible gaps when the content overflows the panel
    // (lazer masks the overflow instead; fitting looks better in a video).
    let avail = EXPANDED_HEIGHT - MIDDLE_PADDING * 2.0;
    let slack = (avail - fixed).max(0.0);
    let circle_margin = slack.min(40.0).max(6.0);
    let flow_gap = (slack - circle_margin).min(20.0).max(4.0);

    // Metadata (`title` uses `OsuFont.TorusAlternate`).
    draw_ttf_text_alt(
        list,
        assets.atlas,
        assets.semibold,
        false,
        &title,
        px([c[0], y + title_h * 0.5]),
        20.0 * s,
        Colour::WHITE,
        0.0,
        Blend::Alpha,
    );
    y += title_h;
    if !artist.is_empty() {
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            &artist,
            px([c[0], y + artist_h * 0.5]),
            14.0 * s,
            Colour::WHITE,
            0.0,
            Blend::Alpha,
        );
        y += artist_h;
    }
    y += circle_margin;

    // ------------------------------------------------------------------
    // AccuracyCircle (230x230), final animation state.
    // ------------------------------------------------------------------
    let cc = [c[0], y + CIRCLE_SIZE * 0.5];
    let cs = CIRCLE_SIZE * s;
    let r_out = cs * 0.5;

    // Background circle: gray(47), alpha 0.5, InnerRadius 0.21.
    let bg_thickness = 0.21 * r_out;
    list.ring(
        px(cc),
        r_out,
        bg_thickness,
        Colour::from_hex(0x2F2F2F).opacity(0.5),
        Colour::from_hex(0x2F2F2F).opacity(0.5),
        Blend::Alpha,
    );

    // Graded circles: a 0.8-sized box inset by 2.5 each side.
    let g_quad = CIRCLE_SIZE * 0.8 - 5.0;
    let g_r = g_quad * 0.5 * s;
    let g_thickness = 0.05 * g_r;
    let g_band = g_r - g_thickness * 0.5;
    let inset = GRADE_SPACING_PERCENTAGE * 0.5;
    for (start, end, col) in [
        (0.0, ACC_C, Rank::D.colour()),
        (ACC_C, ACC_B, Rank::C.colour()),
        (ACC_B, ACC_A, Rank::B.colour()),
        (ACC_A, ACC_S, Rank::A.colour()),
        (ACC_S, ACC_X - VIRTUAL_SS_PERCENTAGE, Rank::S.colour()),
        (ACC_X - VIRTUAL_SS_PERCENTAGE, 1.0, Rank::X.colour()),
    ] {
        // Clockwise from the segment's start to its end accuracy
        // (matching the gauge sweep and the badge positions).
        let a0 = angle_for_accuracy(start + inset);
        let a1 = angle_for_accuracy(end - inset);
        if a1 - a0 <= 0.05 {
            continue;
        }
        list.arc(px(cc), g_band, g_thickness, a0, a1, col, Blend::Alpha);
    }

    // Accuracy gauge: full sweep to the adjusted target.
    let target = accuracy_gauge_target(game.final_accuracy, rank, failed_s);
    let acc_thickness = 0.2 * r_out;
    draw_gradient_arc(list, px(cc), r_out - acc_thickness * 0.5, acc_thickness, r_out, target);

    // Rank badges around the gauge. The badge container is the circle box
    // padded -20 horizontally / -15 vertically (elliptical placement), and
    // each badge sits at `lerpa(cutoff, nextCutoff, 0.25|0.5)` (X exactly
    // at 100%).
    let bx = (CIRCLE_SIZE * 0.5 + 20.0) * s;
    let by = (CIRCLE_SIZE * 0.5 + 15.0) * s;
    let wide_rank = assets.venera.is_wide_numeric();
    let (badge_size, badge_spacing) = if wide_rank {
        (10.0 * s, -0.5)
    } else {
        (11.5 * s, 0.0)
    };
    for (pos, b_rank) in [
        (ACC_D_BADGE + (ACC_C - ACC_D_BADGE) * 0.5, Rank::D),
        (ACC_C + (ACC_B - ACC_C) * 0.5, Rank::C),
        (ACC_B + (ACC_A - ACC_B) * 0.5, Rank::B),
        (ACC_A + (ACC_S - ACC_A) * 0.25, Rank::A),
        (ACC_S + (ACC_X - VIRTUAL_SS_PERCENTAGE - ACC_S) * 0.25, Rank::S),
        (ACC_X, Rank::X),
    ] {
        // Badges above the achieved rank stay hidden; the failed-S state
        // pulls the S badge away.
        let badge_rank = if silver {
            match b_rank {
                Rank::X => Rank::XH,
                Rank::S => Rank::SH,
                other => other,
            }
        } else {
            b_rank
        };
        if badge_rank > rank {
            continue;
        }
        if failed_s && b_rank == Rank::S {
            continue;
        }
        let ang = angle_for_accuracy(pos).to_radians();
        let bc = [cc[0] * s + ang.cos() * bx, cc[1] * s + ang.sin() * by];
        // Soft additive glow (the badge's EdgeEffect).
        list.glow(bc, 16.0 * s, badge_rank.colour().opacity(0.18));
        list.rounded_rect(
            bc,
            [28.0 * s, 14.0 * s],
            7.0 * s,
            badge_rank.colour(),
            badge_rank.colour(),
            Blend::Alpha,
        );
        draw_ttf_text(
            list,
            assets.atlas,
            assets.venera,
            true,
            b_rank.letter(),
            bc,
            badge_size,
            b_rank.badge_letter_colour(),
            badge_spacing,
            Blend::Alpha,
        );
    }

    // Rank letter (lazer `RankText`: OsuFont.Numeric = Venera, size 76,
    // spacing -15, white with the rank-coloured glow; adapted for Exo 2 / Torus).
    let (rank_size, rank_spacing) = if wide_rank {
        (76.0 * s, -15.0)
    } else {
        (86.0 * s, -2.0 * s)
    };
    list.glow(px(cc), 95.0 * s, rank.colour().opacity(0.30));
    let rank_font = assets.venera;
    draw_ttf_text(
        list,
        assets.atlas,
        rank_font,
        true,
        rank.letter(),
        px(cc),
        rank_size,
        Colour::WHITE,
        rank_spacing,
        Blend::Alpha,
    );

    y += CIRCLE_SIZE;

    // Total score (lazer `TotalScoreCounter`: TorusAlternate 60 LIGHT fixedWidth,
    // scaled down proportionally when long classic scores exceed `inner_w`,
    // matching `ArgonTotalScorePanel.cs:186`).
    let score_font = assets.light;
    draw_ttf_text_alt(
        list,
        assets.atlas,
        score_font,
        false,
        &score_text,
        px([c[0], y + (score_h - 5.0) * 0.5]),
        score_size * s,
        Colour::WHITE,
        score_spacing,
        Blend::Alpha,
    );
    y += score_h;

    // ------------------------------------------------------------------
    // Star rating pill + difficulty icon + mods (spacing 5).
    // ------------------------------------------------------------------
    let row_c = y + mods_row_h * 0.5;
    let mut rx = c[0];
    // Measure the row to centre it as a whole.
    let stars = game.stars;
    let star_text = if stars.is_nan() { "-".to_string() } else { fmt_stars(stars) };
    let pill_w = 12.0 + 8.0 + 3.0 + ttf_measure(assets.bold, &star_text, 14.4, -1.4).0.max(25.0) + 12.0;
    let mod_w = |n: usize| if n == 0 { 0.0 } else { n as f32 * 40.0 + (n - 1) as f32 * 5.0 };
    let row_w = pill_w + 5.0 + if mods.is_empty() { 0.0 } else { 5.0 + mod_w(mods.len()) };
    rx -= row_w * 0.5;
    // Star rating pill.
    let pill_c = [rx + pill_w * 0.5, row_c];
    list.rounded_rect(
        px(pill_c),
        [pill_w * s, 22.0 * s],
        11.0 * s,
        star_colour(stars),
        star_colour(stars),
        Blend::Alpha,
    );
    draw_star(list, px([rx + 12.0 + 4.0, row_c]), 4.2 * s, star_text_colour(stars));
    draw_ttf_text(
        list,
        assets.atlas,
        assets.bold,
        true,
        &star_text,
        px([rx + 12.0 + 8.0 + 3.0 + ttf_measure(assets.bold, &star_text, 14.4, -1.4).0.max(25.0) * 0.5, row_c + 0.8]),
        14.4 * s,
        star_text_colour(stars),
        -1.4,
        Blend::Alpha,
    );
    rx += pill_w + 5.0;
    // Mod chips. Lazer sizes `ModIcon` (80) by `ModDisplay.MOD_ICON_SCALE`
    // (0.6) and then by this row's `Scale = 0.5`, which is 24. The row
    // here uses 40 so the badges stay readable next to the 22-tall star
    // pill. A user skin's `selection-mod-*` replaces the hex for that mod.
    if !mods.is_empty() {
        rx += 5.0;
        for chip in &mods {
            draw_mod_icon(list, assets, [rx + 20.0, row_c], ModIconFit::Box { side: 40.0, scale: s }, chip);
            rx += 45.0;
        }
    }
    y += mods_row_h;

    // Difficulty name + "mapped by".
    draw_ttf_text(
        list,
        assets.atlas,
        assets.semibold,
        false,
        &diff,
        px([c[0], y + diff_h * 0.5]),
        16.0 * s,
        Colour::WHITE,
        0.0,
        Blend::Alpha,
    );
    y += diff_h;
    if !creator_line.is_empty() {
        // "mapped by " regular + the creator's name semibold
        // (lazer's OsuTextFlowContainer weight override).
        let w_prefix = ttf_measure(assets.regular, "mapped by ", 12.0, 0.0).0;
        let w_name = ttf_measure(assets.semibold, &creator_name, 12.0, 0.0).0;
        let x0 = c[0] - (w_prefix + w_name) * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.regular,
            false,
            "mapped by ",
            px([x0 + w_prefix * 0.5, y + creator_h * 0.5]),
            12.0 * s,
            Colour::from_hex(0xDDDDDD),
            0.0,
            Blend::Alpha,
        );
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            &creator_name,
            px([x0 + w_prefix + w_name * 0.5, y + creator_h * 0.5]),
            12.0 * s,
            Colour::from_hex(0xDDDDDD),
            0.0,
            Blend::Alpha,
        );
        y += creator_h;
    }
    y += flow_gap;

    // ------------------------------------------------------------------
    // Statistics grids.
    // ------------------------------------------------------------------
    let col_gap = 0.0; // GridContainer: equal columns, no spacing.
    let draw_stat = |list: &mut DrawList, x0: f32, w: f32, ytop: f32, header: &str, hcol: Colour, value: &str, suffix: Option<&str>, perfect: bool| {
        let cx = x0 + w * 0.5;
        // Header pill (#222, height 12, fully rounded).
        list.rounded_rect(
            px([cx, ytop + 6.0]),
            [w * s, 12.0 * s],
            6.0 * s,
            Colour::from_hex(0x222222),
            Colour::from_hex(0x222222),
            Blend::Alpha,
        );
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            header,
            px([cx, ytop + 6.0]),
            12.0 * s,
            hcol,
            0.0,
            Blend::Alpha,
        );
        // Value counter (+ optional /max suffix and PERFECT tag): the whole
        // run is centred under the header.
        let vh = line_h(assets.regular, value, 20.0);
        let vy = ytop + 12.0 + 2.0 + vh * 0.5;
        let vw = ttf_measure(assets.regular, value, 20.0, -2.0).0;
        let perfect_w = if perfect {
            10.0 + ttf_measure(assets.semibold, "PERFECT", 11.0, 0.0).0
        } else {
            0.0
        };
        let mut vx = cx - (vw + suffix_w(assets, suffix) + perfect_w) * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.regular,
            false,
            value,
            px([vx + vw * 0.5, vy]),
            20.0 * s,
            Colour::WHITE,
            -2.0,
            Blend::Alpha,
        );
        vx += vw;
        if let Some(sfx) = suffix {
            let sw = ttf_measure(assets.regular, sfx, 12.0, -2.0).0;
            vx += 2.0;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.regular,
                false,
                sfx,
                px([vx + sw * 0.5, vy + vh * 0.5 - 6.0]),
                12.0 * s,
                Colour::WHITE,
                -2.0,
                Blend::Alpha,
            );
            vx += sw;
        }
        if perfect {
            vx += 10.0;
            draw_gradient_text(
                list,
                assets.atlas,
                assets.semibold,
                "PERFECT",
                px([vx + 21.0, vy - 1.0]),
                11.0 * s,
                Colour::from_hex(0x66FFCC),
                Colour::from_hex(0xFF9AD7),
                0.0,
            );
        }
    };

    // Top row: accuracy / combo / pp.
    let top_w = (inner_w - col_gap * 2.0) / 3.0;
    let acc_str = fmt_accuracy(game.final_accuracy);
    let combo = game.final_max_combo;
    let combo_max = game.max_combo_achievable;
    let combo_val = combo.to_string();
    let combo_sfx = format!("/{}", combo_max);
    let pp_val = if game.pp.is_nan() { "0".to_string() } else { format!("{}", game.pp.round()) };
    let th = 12.0 + 2.0 + line_h(assets.regular, "0", 20.0);
    draw_stat(
        list,
        c[0] - inner_w * 0.5,
        top_w,
        y,
        "ACCURACY",
        Colour::WHITE,
        &acc_str,
        None,
        false,
    );
    draw_stat(
        list,
        c[0] - inner_w * 0.5 + top_w + col_gap,
        top_w,
        y,
        "COMBO",
        Colour::WHITE,
        &combo_val,
        Some(&combo_sfx),
        combo == combo_max,
    );
    draw_stat(
        list,
        c[0] - inner_w * 0.5 + (top_w + col_gap) * 2.0,
        top_w,
        y,
        "PP",
        Colour::WHITE,
        &pp_val,
        None,
        false,
    );
    y += th + 5.0;

    // Hit-result rows.
    let draw_row = |list: &mut DrawList, row: &[HitStat], y: f32| {
        if row.is_empty() {
            return;
        }
        let w = inner_w / row.len() as f32;
        for (i, st) in row.iter().enumerate() {
            let sfx = st.max_count.map(|m| format!("/{}", m));
            draw_stat(
                list,
                c[0] - inner_w * 0.5 + w * i as f32,
                w,
                y,
                st.name,
                colour_for_hit_result(st.result),
                &st.count.to_string(),
                sfx.as_deref(),
                false,
            );
        }
    };
    draw_row(list, &row1, y);
    y += th + 5.0;
    draw_row(list, &row2, y);

    // ------------------------------------------------------------------
    // StatisticsPanel (expanded state): the extended statistics to the
    // right of the detached panel.
    // ------------------------------------------------------------------
    draw_statistics(game, assets, m, list, cw);
}

fn suffix_w(assets: &Assets, suffix: Option<&str>) -> f32 {
    match suffix {
        Some(sfx) => ttf_measure(assets.regular, sfx, 12.0, -2.0).0,
        None => 0.0,
    }
}

/// A filled five-point star (FontAwesome `star`, 8px at unit scale).
pub(crate) fn draw_star(list: &mut DrawList, centre: [f32; 2], r: f32, colour: Colour) {
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(10);
    for i in 0..10 {
        let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let rad = if i % 2 == 0 { r } else { r * 0.45 };
        pts.push([centre[0] + ang.cos() * rad, centre[1] + ang.sin() * rad]);
    }
    list.polygon(&pts, colour, Blend::Alpha);
}

// ---------------------------------------------------------------------------
// StatisticsPanel (expanded): the extended statistics to the right of the
// detached score panel (`Screens/Ranking/Statistics`).
// ---------------------------------------------------------------------------

/// `StatisticItem.FONT_SIZE`.
const STAT_FONT: f32 = 13.0;
/// `HitEventTimingDistributionGraph`: bins per side.
const TIMING_BINS: usize = 50;
/// `AccuracyHeatmap` constants.
const HEATMAP_POINTS: i32 = 33;
const HEATMAP_INNER: f32 = 0.8;
const HEATMAP_ROTATION: f32 = 45.0;

/// One `StatisticItemContainer`: rounded gradient box + top/bottom
/// highlight strips + header, returning the content area (virtual units).
fn stat_item_box(
    list: &mut DrawList,
    m: &Mapper,
    x: f32,
    y: f32,
    w: f32,
    content_h: f32,
    header: &str,
    assets: &Assets,
) -> ([f32; 2], [f32; 2]) {
    let s = m.virt;
    // Outer padding 5, inner padding 2, content padding 15 (top 40).
    let box_x = x + 5.0;
    let box_y = y + 5.0;
    let box_w = w - 10.0;
    let box_h = 4.0 + 40.0 + content_h + 15.0;
    let (bx, by) = (box_x * s, box_y * s);
    let (bw, bh) = (box_w * s, box_h * s);
    let r = 20.0 * s;
    // Gradient body.
    list.rounded_rect(
        [bx + bw * 0.5, by + bh * 0.5],
        [bw, bh],
        r,
        Colour::from_hex(0x404040).opacity(0.8),
        Colour::from_hex(0x2E2E2E).opacity(0.95),
        Blend::Alpha,
    );
    // Top highlight (30px, fading down) and bottom shadow (20px, fading
    // up), clipped to the rounded corners.
    list.rounded_rect(
        [bx + bw * 0.5, by + 15.0 * s],
        [bw, 30.0 * s],
        r,
        Colour::from_hex(0x404040),
        Colour::from_hex(0x404040).opacity(0.0),
        Blend::Alpha,
    );
    list.rounded_rect(
        [bx + bw * 0.5, by + bh - 10.0 * s],
        [bw, 20.0 * s],
        r,
        Colour::from_hex(0x2E2E2E).opacity(0.0),
        Colour::from_hex(0x2E2E2E),
        Blend::Alpha,
    );
    // Header (Exo 2 Bold 16, left-aligned at margin 12/8).
    let hw = ttf_measure(assets.bold, header, 16.0 * s, 0.0).0;
    draw_ttf_text(
        list,
        assets.atlas,
        assets.bold,
        true,
        header,
        [bx + 12.0 * s + hw * 0.5, by + (8.0 + 11.0) * s],
        16.0 * s,
        Colour::WHITE,
        0.0,
        Blend::Alpha,
    );
    // Content area (virtual units).
    let cx = box_x + 2.0 + 15.0;
    let cy = box_y + 2.0 + 40.0;
    ([cx, cy], [box_w - 4.0 - 30.0, content_h])
}

fn draw_statistics(game: &GameData, assets: &Assets, m: &Mapper, list: &mut DrawList, cw: f32) {
    let s = m.virt;
    // The panel's padded content area: Left = EXPANDED_WIDTH + 2*20,
    // Right = 20 (virtual units).
    let left = EXPANDED_WIDTH + SIDE_PADDING * 2.0;
    let content_w = cw - left - SIDE_PADDING;
    if content_w < 200.0 {
        return;
    }

    // -- Item heights (content) ------------------------------------------
    let ev = &game.results_hit_events;
    // lazer's timed hit events: hits only (misses exist on the heatmap as
    // `MissPoint` x-marks but carry no timing-graph / UR sample).
    let timed: Vec<crate::game::ResultsHitEvent> = ev
        .iter()
        .filter(|e| matches!(e.result, HitResult::Meh | HitResult::Ok | HitResult::Good | HitResult::Great | HitResult::Perfect))
        .copied()
        .collect();
    // Performance Breakdown rows.
    let breakdown = game.pp_breakdown.unwrap_or_default();
    let attr_rows: [(&str, f64, f64); 5] = [
        ("Aim", breakdown.0.aim, breakdown.1.aim),
        ("Speed", breakdown.0.speed, breakdown.1.speed),
        ("Accuracy", breakdown.0.accuracy, breakdown.1.accuracy),
        ("Flashlight Bonus", breakdown.0.flashlight, breakdown.1.flashlight),
        ("Reading", breakdown.0.reading, breakdown.1.reading),
    ];
    let shown: Vec<&(&str, f64, f64)> = attr_rows.iter().filter(|r| r.2.abs() > 1e-3).collect();
    let row_h = STAT_FONT * 1.25;
    let pb_content_h = (shown.len() as f32 * (row_h + 4.0)).max(2.0 * row_h + 6.0).max(96.0);

    // Fill the LEFT panel's vertical extent: top aligned with the panel's
    // top strip, bottom with the panel body (lazer centres a shorter
    // flow; stretched to match the panel reads better in a video).
    let panel_top = (768.0 - BOTTOM_BAR_HEIGHT) * 0.5 + VERTICAL_FUDGE
        - EXPANDED_HEIGHT * 0.5
        - EXPANDED_TOP_LAYER_HEIGHT * 0.5;
    let panel_h = EXPANDED_HEIGHT + EXPANDED_TOP_LAYER_HEIGHT;
    // Per-card chrome: outer padding 10 + inner padding 4 + header zone 45.
    let chrome = 59.0;
    // Visible breathing room between the cards (the flow slots touch;
    // the boxes' own 5px insets alone read as cramped).
    let gap = 8.0;
    let y0 = panel_top;
    // Bottom row: Hit Error Timeline over a subtle smooth difficulty
    // silhouette, with Miss / SB markers. Shown whenever UR events or
    // strain data are available.
    let has_strains = game.strain_aim_pts.len() > 1
        || game.strain_speed_pts.len() > 1
        || game.strain_reading_pts.len() > 1;
    let has_timeline = !game.ur_events.is_empty() || has_strains;
    let timeline_content_h = if has_timeline { 122.0 } else { 0.0 };
    // The graphs row takes whatever the breakdown and timeline rows leave.
    let row2_content = ((panel_h - pb_content_h - timeline_content_h)
        - 2.0 * chrome
        - if has_timeline { chrome + gap } else { 0.0 }
        - gap)
        .max(200.0);
    // Timing: graph (incl. its axis row) + gap + the two-line table.
    let graph_h = row2_content - 15.0 - 2.0 * row_h;
    // Heatmap: square side bounded by the content width and the height
    // left under the (15 + 2*FONT) caption strip.
    let heatmap_side_max = row2_content - 15.0 - STAT_FONT * 2.0;

    // ------------------------------------------------------------------
    // Row 1: Performance Breakdown (full width).
    // ------------------------------------------------------------------
    let (area, size) = stat_item_box(list, m, left, y0, content_w, pb_content_h, "Performance Breakdown", assets);
    {
        let chart_w = size[0] - 50.0 - 230.0;
        let right_x = area[0] + chart_w + 50.0;
        // The 3px #222 spacer pill centred in the 50px gap.
        list.rounded_rect(
            [(area[0] + chart_w + 25.0) * s, (area[1] + pb_content_h * 0.5) * s],
            [3.0 * s, pb_content_h * s],
            1.5 * s,
            Colour::from_hex(0x222222),
            Colour::from_hex(0x222222),
            Blend::Alpha,
        );
        // Rows: name | bar | percentage.
        let name_w = 110.0;
        let pct_w = 44.0;
        for (i, (name, achieved, max)) in shown.iter().enumerate() {
            let ry = area[1] + row_h * 0.5 + i as f32 * (row_h + 4.0);
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                name,
                [(area[0] + name_w * 0.5) * s, ry * s],
                STAT_FONT * s,
                Colour::WHITE,
                0.0,
                Blend::Alpha,
            );
            let bar_x0 = area[0] + name_w + 10.0;
            let bar_w = chart_w - name_w - 10.0 - pct_w - 10.0;
            let (bx, bw) = (bar_x0 * s, bar_w * s);
            list.rounded_rect(
                [bx + bw * 0.5, ry * s],
                [bw, 5.0 * s],
                2.5 * s,
                Colour::WHITE.opacity(0.5),
                Colour::WHITE.opacity(0.5),
                Blend::Alpha,
            );
            let len = (*achieved / max).clamp(0.0, 1.0) as f32;
            list.rounded_rect(
                [bx + bw * len * 0.5, ry * s],
                [bw * len, 5.0 * s],
                2.5 * s,
                Colour::from_hex(0x66FFCC),
                Colour::from_hex(0x66FFCC),
                Blend::Alpha,
            );
            let pct = format!("{}%", ((*achieved / max) * 100.0).round().clamp(0.0, 999.0));
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                &pct,
                [(area[0] + chart_w - pct_w * 0.5) * s, ry * s],
                STAT_FONT * s,
                Colour::WHITE,
                0.0,
                Blend::Alpha,
            );
        }
        // Right column: Achieved PP / Maximum.
        let round_away = |v: f64| (v + 0.5).floor() as i64;
        let rows = [
            ("Achieved PP", round_away(breakdown.0.total), Colour::from_hex(0x66FFCC)),
            ("Maximum", round_away(breakdown.1.total), Colour::from_hex(0xB3B3B3)),
        ];
        for (i, (label, value, col)) in rows.iter().enumerate() {
            let ry = area[1] + row_h * 0.5 + i as f32 * (row_h + 6.0);
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                label,
                [(right_x + 62.0) * s, ry * s],
                STAT_FONT * s,
                *col,
                0.0,
                Blend::Alpha,
            );
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                &value.to_string(),
                [(right_x + 230.0 - 40.0) * s, ry * s],
                STAT_FONT * s,
                *col,
                0.0,
                Blend::Alpha,
            );
        }
    }

    // ------------------------------------------------------------------
    // Row 2: Timing Distribution (left half) + Accuracy Heatmap (right).
    // ------------------------------------------------------------------
    let half_w = (content_w - gap) * 0.5;
    let y2 = y0 + pb_content_h + chrome + gap;
    let (t_area, t_size) = stat_item_box(list, m, left, y2, half_w, row2_content, "Timing Distribution", assets);
    let (h_area, h_size) = stat_item_box(list, m, left + half_w + gap, y2, half_w, row2_content, "Accuracy Heatmap", assets);

    // -- Timing distribution graph (`HitEventTimingDistributionGraph`).
    {
        let graph_x = t_area[0] + 5.0;
        let graph_w = t_size[0] - 10.0;
        let bars_h = graph_h - STAT_FONT;
        let bottom = t_area[1] + bars_h;
        // Bin size from the worst offset.
        let max_off = timed.iter().map(|e| e.offset.abs()).fold(0.0f64, f64::max);
        let bin_size = ((max_off / TIMING_BINS as f64).ceil() as i64).max(1) as f64;
        let total_bins = TIMING_BINS * 2 + 1;
        // (result, count) per bin, stacked bottom-up in display order.
        let order = [
            HitResult::Perfect,
            HitResult::Great,
            HitResult::Good,
            HitResult::Ok,
            HitResult::Meh,
        ];
        let mut bins: Vec<[i32; 5]> = vec![[0; 5]; total_bins];
        let mut max_count: i32 = 0;
        for e in &timed {
            let idx = (TIMING_BINS as f64 + (e.offset / bin_size).round()) as i64;
            if idx < 0 || idx >= total_bins as i64 {
                continue;
            }
            let slot = order.iter().position(|r| *r == e.result).unwrap_or(1);
            let b = &mut bins[idx as usize];
            b[slot] += 1;
            max_count = max_count.max(b.iter().sum());
        }
        let bin_w = graph_w / total_bins as f32;
        for (i, b) in bins.iter().enumerate() {
            let bx = graph_x + bin_w * (i as f32 + 0.5);
            let total: i32 = b.iter().sum();
            if total == 0 {
                // Grey dot at the 2% minimum height.
                list.disc(
                    [bx * s, (bottom - bars_h * 0.01) * s],
                    (bin_w * 0.28).max(1.2) * s,
                    Colour::from_hex(0x808080).opacity(0.5),
                    Colour::from_hex(0x808080).opacity(0.5),
                    Blend::Alpha,
                );
                continue;
            }
            let mut acc = 0.0f32;
            for (slot, &count) in b.iter().enumerate() {
                if count == 0 {
                    continue;
                }
                let frac = count as f32 / max_count as f32;
                let h = frac * bars_h;
                let y = bottom - acc - h * 0.5;
                let colour = if i == TIMING_BINS && slot == 0 {
                    Colour::WHITE
                } else {
                    colour_for_hit_result(order[slot])
                };
                list.rounded_rect(
                    [bx * s, y * s],
                    [(bin_w * 0.72).max(1.5) * s, h.max(1.5) * s],
                    (bin_w * 0.36).max(0.75) * s,
                    colour,
                    colour,
                    Blend::Alpha,
                );
                acc += h;
            }
        }
        // Axis: "0" centred, ±steps fading outward. The outermost labels
        // are clamped into the graph box so their halves stay inside the
        // card (lazer lets them overhang the padded edges).
        let max_value = TIMING_BINS as f64 * bin_size;
        let axis_y = t_area[1] + graph_h - STAT_FONT * 0.5;
        let cx = graph_x + graph_w * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            "0",
            [cx * s, axis_y * s],
            STAT_FONT * s,
            Colour::WHITE,
            0.0,
            Blend::Alpha,
        );
        for i in 1..=5 {
            let p = i as f32 / 5.0;
            let alpha = (1.0 - p * 0.8).max(0.0);
            let value = (max_value / 5.0 * i as f64).round() as i64;
            for dir in [-1.0f32, 1.0] {
                let label = format!("{}{}", if dir < 0.0 { "-" } else { "+" }, value);
                let lw = ttf_measure(assets.semibold, &label, STAT_FONT, 0.0).0;
                let lx = (cx + dir * p * graph_w * 0.5)
                    .clamp(graph_x + lw * 0.5, graph_x + graph_w - lw * 0.5);
                draw_ttf_text(
                    list,
                    assets.atlas,
                    assets.semibold,
                    false,
                    &label,
                    [lx * s, axis_y * s],
                    STAT_FONT * s,
                    Colour::WHITE.opacity(alpha),
                    0.0,
                    Blend::Alpha,
                );
            }
        }
        // Simple statistic table: Average Hit Error / Unstable Rate.
        // Derived from `game.ur_events` (`AffectsUnstableRate`: all hits with
        // non-empty `HitWindows`, including Classic slider heads `LargeTickHit`),
        // so the results screen matches both the live HUD UR and osu!lazer's
        // `HitEventExtensions.CalculateAverageHitError` / `CalculateUnstableRate`.
        let table_y = t_area[1] + graph_h + 15.0;
        let (avg, ur) = hit_error_stats_from_ur(&game.ur_events, game.rate);
        let avg_text = match avg {
            Some(v) => format!("{:.2} ms {}", v.abs(), if v < 0.0 { "early" } else { "late" }),
            None => "(not available)".to_string(),
        };
        let ur_text = match ur {
            Some(v) => format!("{:.2}", v),
            None => "(not available)".to_string(),
        };
        for (i, (name, value)) in [("Average Hit Error", avg_text.as_str()), ("Unstable Rate", ur_text.as_str())].iter().enumerate() {
            let ry = table_y + row_h * 0.5 + i as f32 * row_h;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                name,
                [(t_area[0] + ttf_measure(assets.semibold, name, STAT_FONT, 0.0).0 * 0.5) * s, ry * s],
                STAT_FONT * s,
                Colour::WHITE,
                0.0,
                Blend::Alpha,
            );
            let vw = ttf_measure(assets.bold, &value, STAT_FONT, 0.0).0;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                &value,
                [(t_area[0] + t_size[0] - vw * 0.5) * s, ry * s],
                STAT_FONT * s,
                Colour::WHITE,
                0.0,
                Blend::Alpha,
            );
        }
    }

    // -- Accuracy heatmap (`AccuracyHeatmap`).
    {
        // Square side: fit the content box (width-bound when narrow),
        // centred both ways (lazer: Anchor Centre + FillMode Fit).
        let inner_w = h_size[0];
        let side = heatmap_side_max.min(inner_w);
        let hc = [h_area[0] + inner_w * 0.5, h_area[1] + row2_content * 0.5];
        draw_accuracy_heatmap(list, m, assets, hc, side, ev, true);
    }


    // ------------------------------------------------------------------
    // Bottom row: Hit Error Timeline - per-hit timing offset scatter
    // over time (`game.ur_events`, converted back to beatmap-clock ms to
    // match `Timing Distribution` and `game.hit_windows`), overlaid on a
    // subtle smooth combined difficulty silhouette, with Miss/SB markers.
    // ------------------------------------------------------------------
    if has_timeline {
        let aim_pts = &game.strain_aim_pts;
        let speed_pts = &game.strain_speed_pts;
        let reading_pts = &game.strain_reading_pts;
        let y3 = y2 + row2_content + chrome + gap;
        let (d_area, d_size) = stat_item_box(list, m, left, y3, content_w, timeline_content_h, "Hit Error Timeline", assets);

        // Header-row right-aligned inline legend.
        let legend_y = (y3 + 21.0) * s;
        let legend_font = 10.5;
        let diff_col = Colour::from_hex(0x8FA8C8);
        let miss_colour = Colour::from_hex(0xED1121);
        let sb_colour = Colour::from_hex(0xFFAA33);
        let mut items: Vec<(&str, Colour, u8)> = Vec::new(); // kind: 0=bar, 1=dot, 2=cross, 3=diamond
        if has_strains {
            items.push(("DIFF", diff_col.opacity(0.55), 0));
        }
        items.push(("300", colour_for_hit_result(HitResult::Great), 1));
        items.push(("100", colour_for_hit_result(HitResult::Ok), 1));
        items.push(("50", colour_for_hit_result(HitResult::Meh), 1));
        if !game.full_miss_times.is_empty() {
            items.push(("MISS", miss_colour, 2));
        }
        if !game.slider_break_times.is_empty() {
            items.push(("SB", sb_colour, 3));
        }
        let mut rx = left + content_w - 16.0;
        for &(label, col, kind) in items.iter().rev() {
            let lw = ttf_measure(assets.semibold, label, legend_font, 0.0).0;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                label,
                [(rx - lw * 0.5) * s, legend_y],
                legend_font * s,
                col.opacity(col.a.max(0.85)),
                0.0,
                Blend::Alpha,
            );
            let ix = (rx - lw - 7.5) * s;
            match kind {
                0 => {
                    list.rounded_rect(
                        [ix - 2.0 * s, legend_y],
                        [10.0 * s, 5.0 * s],
                        1.5 * s,
                        col,
                        col,
                        Blend::Alpha,
                    );
                }
                1 => {
                    list.disc([ix, legend_y], 3.0 * s, col, col, Blend::Alpha);
                }
                2 => {
                    for rot in [45.0f32, -45.0] {
                        let (sn, cs) = rot.to_radians().sin_cos();
                        let e = 3.2 * s;
                        list.capsule(
                            [ix - cs * e, legend_y - sn * e],
                            [ix + cs * e, legend_y + sn * e],
                            0.95 * s,
                            col,
                            Blend::Alpha,
                        );
                    }
                }
                _ => {
                    let r = 3.2 * s;
                    list.quad_gradient(
                        &[[ix, legend_y - r], [ix + r, legend_y], [ix, legend_y + r], [ix - r, legend_y]],
                        [col; 4],
                        Blend::Alpha,
                    );
                }
            }
            rx -= lw + (if kind == 0 { 24.0 } else { 20.0 });
        }

        // Plot geometry (reserve left strip for Y-axis labels).
        let left_axis_w = 34.0;
        let gx0 = d_area[0] + left_axis_w;
        let gw = (d_size[0] - left_axis_w - 4.0).max(40.0);
        let top_pad = 6.0;
        let x_strip = 14.0;
        let plot_h = (timeline_content_h - top_pad - x_strip).max(40.0);
        let plot_top = d_area[1] + top_pad;
        let plot_bot = plot_top + plot_h;
        let center_y = plot_top + plot_h * 0.5;

        // Unified time span covering objects, UR events, and strain points.
        let mut t0 = game
            .objects
            .first()
            .map(|o| o.start_time)
            .unwrap_or(f64::INFINITY);
        let mut t1 = game
            .objects
            .last()
            .map(|o| o.end_time)
            .unwrap_or(f64::NEG_INFINITY);
        for e in &game.ur_events {
            t0 = t0.min(e.time);
            t1 = t1.max(e.time);
        }
        for pts in [aim_pts.as_slice(), speed_pts.as_slice(), reading_pts.as_slice()] {
            if let Some(&(t, _)) = pts.first() {
                t0 = t0.min(t);
            }
            if let Some(&(t, _)) = pts.last() {
                t1 = t1.max(t);
            }
        }
        if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
            t0 = 0.0;
            t1 = 1.0;
        }
        let span = (t1 - t0).max(1.0);
        let x_at = |t: f64| -> f32 { (((t - t0) / span).clamp(0.0, 1.0) * gw as f64) as f32 };

        // Y-axis scale in beatmap-clock ms (matching Timing Distribution).
        let rate = game.rate.max(1e-6);
        let max_obs = game
            .ur_events
            .iter()
            .map(|e| (e.offset * rate).abs())
            .fold(0.0f64, f64::max);
        let great_w = game.hit_windows.0.max(15.0);
        let y_max = ((max_obs.max(great_w * 1.2) / 10.0).ceil() * 10.0).clamp(30.0, 200.0);
        let y_at = |ms: f64| -> f32 {
            center_y - ((ms / y_max).clamp(-1.0, 1.0) as f32) * (plot_h * 0.5)
        };

        // Layer 1 (Back): subtle smooth combined difficulty silhouette.
        if has_strains {
            const N: usize = 96;
            let mut weighted = [0.0f32; N];
            let mut weights = [0.0f32; N];
            let accumulate = |pts: &[(f64, f64)], weight: f32, out: &mut [f32; N], w_out: &mut [f32; N]| {
                let max_v = pts.iter().map(|p| p.1).fold(0.0f64, f64::max);
                if max_v <= 1e-9 {
                    return;
                }
                let mut local = [0.0f32; N];
                for &(t, v) in pts {
                    let u = ((t - t0) / span).clamp(0.0, 1.0);
                    let b = ((u * N as f64) as usize).min(N - 1);
                    local[b] = local[b].max((v / max_v) as f32);
                }
                for i in 0..N {
                    if local[i] > 0.0 {
                        out[i] += local[i] * weight;
                        w_out[i] += weight;
                    }
                }
            };
            accumulate(aim_pts, 0.55, &mut weighted, &mut weights);
            accumulate(speed_pts, 0.45, &mut weighted, &mut weights);
            accumulate(reading_pts, 0.25, &mut weighted, &mut weights);
            let mut bins = [0.0f32; N];
            for i in 0..N {
                if weights[i] > 0.0 {
                    bins[i] = weighted[i] / weights[i];
                }
            }
            for _ in 0..2 {
                let prev = bins;
                for i in 0..N {
                    let l = prev[i.saturating_sub(1)];
                    let c = prev[i];
                    let r = prev[(i + 1).min(N - 1)];
                    bins[i] = 0.25 * l + 0.5 * c + 0.25 * r;
                }
            }
            let max_b = bins.iter().copied().fold(0.0f32, f32::max).max(1e-6);
            let top_fill = diff_col.opacity(0.18);
            let bot_fill = diff_col.opacity(0.02);
            let sil_h = plot_h * 0.90;
            let mut contour: Vec<[f32; 2]> = Vec::with_capacity(N);
            for i in 0..N {
                let u = i as f32 / (N - 1) as f32;
                let px = (gx0 + u * gw) * s;
                let py = (plot_bot - (bins[i] / max_b).clamp(0.0, 1.0) * sil_h) * s;
                contour.push([px, py]);
            }
            let base_px = plot_bot * s;
            for i in 0..(N - 1) {
                let p0 = contour[i];
                let p1 = contour[i + 1];
                list.quad_gradient(
                    &[p0, p1, [p1[0], base_px], [p0[0], base_px]],
                    [top_fill, top_fill, bot_fill, bot_fill],
                    Blend::Alpha,
                );
            }
            let contour_col = Colour::from_hex(0xA8C8E8).opacity(0.32);
            list.stroke_band(&contour, 1.15 * s, 0.0, contour_col, contour_col, 1.0);
        }

        // Layer 2: ±great reference band, 0ms centerline, baseline, and Y-axis ticks.
        if great_w < y_max * 0.96 {
            let gy_top = y_at(great_w) * s;
            let gy_bot = y_at(-great_w) * s;
            let x0_px = gx0 * s;
            let x1_px = (gx0 + gw) * s;
            let band_col = Colour::from_hex(0x66CCFF).opacity(0.05);
            list.quad_gradient(
                &[[x0_px, gy_top], [x1_px, gy_top], [x1_px, gy_bot], [x0_px, gy_bot]],
                [band_col; 4],
                Blend::Alpha,
            );
            let edge_col = Colour::from_hex(0x66CCFF).opacity(0.16);
            list.capsule([x0_px, gy_top], [x1_px, gy_top], 0.6 * s, edge_col, Blend::Alpha);
            list.capsule([x0_px, gy_bot], [x1_px, gy_bot], 0.6 * s, edge_col, Blend::Alpha);
        }
        list.capsule(
            [gx0 * s, center_y * s],
            [(gx0 + gw) * s, center_y * s],
            0.8 * s,
            Colour::WHITE.opacity(0.32),
            Blend::Alpha,
        );
        list.capsule(
            [gx0 * s, plot_bot * s],
            [(gx0 + gw) * s, plot_bot * s],
            0.6 * s,
            Colour::WHITE.opacity(0.18),
            Blend::Alpha,
        );

        let axis_font = 10.5;
        let ticks: [(String, f32, f32); 3] = [
            (format!("+{}", y_max as i64), plot_top + 4.0, 0.55),
            ("0".to_string(), center_y, 0.85),
            (format!("-{}", y_max as i64), plot_bot - 4.0, 0.55),
        ];
        for (lbl, ly, alpha) in ticks {
            let lw = ttf_measure(assets.semibold, &lbl, axis_font, 0.0).0;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                &lbl,
                [(gx0 - 6.0 - lw * 0.5) * s, ly * s],
                axis_font * s,
                Colour::WHITE.opacity(alpha),
                0.0,
                Blend::Alpha,
            );
        }

        // Layer 3: Hit error scatter dots (2 passes so 100/50 sit on top of 300).
        for e in &game.ur_events {
            if matches!(e.result, HitResult::Ok | HitResult::Good | HitResult::Meh) {
                continue;
            }
            let px = (gx0 + x_at(e.time)) * s;
            let py = y_at(e.offset * rate) * s;
            let col = colour_for_hit_result(e.result).opacity(0.80);
            list.disc([px, py], 1.85 * s, col, col, Blend::Alpha);
        }
        for e in &game.ur_events {
            if !matches!(e.result, HitResult::Ok | HitResult::Good | HitResult::Meh) {
                continue;
            }
            let px = (gx0 + x_at(e.time)) * s;
            let py = y_at(e.offset * rate) * s;
            let col = colour_for_hit_result(e.result).opacity(0.96);
            list.disc([px, py], 2.35 * s, col, col, Blend::Alpha);
        }

        // Layer 4 (Top): Miss & SB markers.
        let draw_marker_line = |list: &mut DrawList, mx: f32, line_col: Colour| {
            let (dash, dgap) = (5.0 * s, 4.0 * s);
            let mut y = plot_top * s;
            let base_px = plot_bot * s;
            while y < base_px {
                let y2 = (y + dash).min(base_px);
                if y2 > y + 0.5 {
                    list.capsule([mx, y], [mx, y2], 0.8 * s, line_col, Blend::Alpha);
                }
                y += dash + dgap;
            }
        };

        for &t in &game.slider_break_times {
            if t < t0 || t > t1 {
                continue;
            }
            let mx = (gx0 + x_at(t)) * s;
            draw_marker_line(list, mx, sb_colour.opacity(0.50));
            let my = (plot_bot + 7.5) * s;
            let r = 4.2 * s;
            list.quad_gradient(
                &[[mx, my - r], [mx + r, my], [mx, my + r], [mx - r, my]],
                [sb_colour; 4],
                Blend::Alpha,
            );
        }

        for &t in &game.full_miss_times {
            if t < t0 || t > t1 {
                continue;
            }
            let mx = (gx0 + x_at(t)) * s;
            draw_marker_line(list, mx, miss_colour.opacity(0.55));
            let my = (plot_bot + 7.5) * s;
            for rot in [45.0f32, -45.0] {
                let (sn, cs) = rot.to_radians().sin_cos();
                let e = 4.5 * s;
                list.capsule(
                    [mx - cs * e, my - sn * e],
                    [mx + cs * e, my + sn * e],
                    1.1 * s,
                    miss_colour,
                    Blend::Alpha,
                );
            }
        }
    }
}

/// `HitEventExtensions.CalculateAverageHitError` (raw beatmap-clock offsets —
/// NO rate division) + `CalculateUnstableRate` (10 x stddev with each offset
/// divided by `gameplay_rate`: DT 1.5x divides UR by 1.5, HT 0.75x divides by
/// 0.75). Uses `game.ur_events` directly so the event set (`has_windows &&
/// is_hit`, including Classic slider heads `LargeTickHit`) matches the live
/// HUD UR counter and lazer's `AffectsUnstableRate` exactly.
fn hit_error_stats_from_ur(ur_events: &[crate::game::UrEvent], rate: f64) -> (Option<f64>, Option<f64>) {
    let Some(last) = ur_events.last() else {
        return (None, None);
    };
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    // `UrEvent.mean` is the mean of `time_offset / rate`; multiply back by
    // `rate` to recover `CalculateAverageHitError` (raw `TimeOffset.Average()`).
    (Some(last.mean * rate), Some(last.ur))
}

/// `AccuracyHeatmap` port shared by the results screen and the live
/// gameplay overlay: dark inner disc (0.8 portion) with white border, the
/// 45° overshoot/undershoot axis (cross axis dimmed 0.6), the '+'
/// crosshair at the overshoot tip, and the 33×33 point grid - green
/// `HitPoint`s inside the inner circle (alpha/lightness by count vs
/// peak), red `MissPoint` x-marks outside. `centre`/`side` are VIRTUAL
/// units; `labels` draws the Overshoot/Undershoot captions (skip for the
/// smaller live overlay).
pub(crate) fn draw_accuracy_heatmap(
    list: &mut DrawList,
    m: &Mapper,
    assets: &Assets,
    centre: [f32; 2],
    side: f32,
    events: &[crate::game::ResultsHitEvent],
    labels: bool,
) {
    let s = m.virt;
    let (hx, hy) = (centre[0] * s, centre[1] * s);
    let hs = side * s;
    // Inner circle: dark fill + white border (0.8 portion).
    let inner_r = HEATMAP_INNER * hs * 0.5;
    list.disc([hx, hy], inner_r, Colour::from_hex(0x202624), Colour::from_hex(0x202624), Blend::Alpha);
    list.ring([hx, hy], inner_r, 2.0 * s, Colour::WHITE, Colour::WHITE, Blend::Alpha);
    // The movement axis (up-right/down-left diagonal, the direction
    // `FindRelativeHitPosition` normalises onto) at full alpha; the
    // crossing diagonal dimmed. Screen y is down, so up-right is
    // (cos45, -sin45). Stroke = lazer's `line_thickness` 2.
    let axis = [0.70710678, -0.70710678];
    let half_len = (HEATMAP_INNER + 0.2) * hs * 0.5;
    for (dir, alpha) in [(axis, 1.0), ([-axis[1], axis[0]], 0.6)] {
        let p0 = [hx - dir[0] * half_len, hy - dir[1] * half_len];
        let p1 = [hx + dir[0] * half_len, hy + dir[1] * half_len];
        list.capsule(p0, p1, 2.0 * s, Colour::WHITE.opacity(alpha), Blend::Alpha);
    }
    // End ticks at the overshoot (up-right) tip: Height-10 Width-2
    // circles rotated ±45 WITHIN the 45°-rotated container, i.e.
    // horizontal + vertical on screen (a '+' crosshair).
    let (ex, ey) = (hx + axis[0] * half_len, hy + axis[1] * half_len);
    for (dx, dy) in [(1.0f32, 0.0), (0.0, 1.0)] {
        let p0 = [ex - dx * 5.0 * s, ey - dy * 5.0 * s];
        let p1 = [ex + dx * 5.0 * s, ey + dy * 5.0 * s];
        list.capsule(p0, p1, 2.0 * s, Colour::WHITE, Blend::Alpha);
    }
    // The point grid (33x33); only non-zero cells render.
    let mut grid = vec![0i32; (HEATMAP_POINTS * HEATMAP_POINTS) as usize];
    let centre_g = (HEATMAP_POINTS - 1) as f32 * 0.5;
    let local_inner = centre_g * HEATMAP_INNER;
    let mut peak = 0i32;
    for e in events {
        let Some(last) = e.last_pos else { continue };
        let rel = find_relative_hit_position(last, e.pos, e.cursor, e.radius as f64, HEATMAP_ROTATION);
        let px = centre_g + local_inner * rel[0];
        let py = centre_g + local_inner * rel[1];
        let c = px.round() as i32;
        let r = py.round() as i32;
        if c < 0 || r < 0 || c >= HEATMAP_POINTS || r >= HEATMAP_POINTS {
            continue;
        }
        let cell = &mut grid[(r * HEATMAP_POINTS + c) as usize];
        *cell += 1;
        peak = peak.max(*cell);
    }
    let cell = hs / HEATMAP_POINTS as f32;
    // (hx, hy) is the square's CENTRE; the grid spans it from the
    // top-left corner at (hx - hs/2, hy - hs/2).
    let (gx, gy) = (hx - hs * 0.5, hy - hs * 0.5);
    for r in 0..HEATMAP_POINTS {
        for c in 0..HEATMAP_POINTS {
            let count = grid[(r * HEATMAP_POINTS + c) as usize];
            if count == 0 {
                continue;
            }
            // `GridPoint` hit test: distance from the grid centre
            // (16.5, 16.5) against the 0.8 inner radius (16.5 * 0.8),
            // exactly the drawn circle's radius.
            let grid_centre = HEATMAP_POINTS as f32 * 0.5;
            let dx = c as f32 + 0.5 - grid_centre;
            let dy = r as f32 + 0.5 - grid_centre;
            let dist = (dx * dx + dy * dy).sqrt();
            let is_hit = dist <= grid_centre * HEATMAP_INNER;
            let cx = gx + (c as f32 + 0.5) * cell;
            let cy = gy + (r as f32 + 0.5) * cell;
            if is_hit {
                // HitPoint: alpha/colour by count vs peak.
                let mut amount = 0.2 * (count as f32 / 10.0).min(1.0);
                amount += 0.8 * count as f32 / peak.max(1) as f32;
                amount = crate::draw::Easing::OutQuint.apply(amount.min(1.0) as f64) as f32;
                let alpha = (amount / 0.95).min(1.0);
                let base = Colour::from_hex(0x66FFCC);
                let colour = if amount > 0.95 { base.lighten((amount - 0.95).min(1.0)) } else { base };
                list.disc(
                    [cx, cy],
                    cell * 0.5,
                    colour.opacity(alpha),
                    colour.opacity(alpha),
                    Blend::Alpha,
                );
            } else {
                // MissPoint: an x-mark in red.
                let col = Colour::from_hex(0xFF6666).opacity(0.8);
                let e = cell * 0.28;
                for rot in [45.0f32, -45.0] {
                    let (sn, cs) = rot.to_radians().sin_cos();
                    list.capsule(
                        [cx - cs * e, cy - sn * e],
                        [cx + cs * e, cy + sn * e],
                        0.8 * s,
                        col,
                        Blend::Alpha,
                    );
                }
            }
        }
    }
    // Overshoot / Undershoot labels: lazer anchors upright text at the
    // axis tips (`Origin = Anchor.BottomLeft` / `Anchor.TopRight`,
    // `Y = ±(inner + ext)/2`, `Padding = 2`): Overshoot's bottom-left
    // corner just past the up-right tip, Undershoot's top-right just
    // past the down-left tip. Both line segments END at the tips, so
    // the text stays clear of the diagonals and the ticks.
    if labels {
        let (ow, o_top, o_bot) = ttf_measure(assets.semibold, "Overshoot", 12.0 * s, 0.0);
        let oh = o_bot - o_top;
        let (tx, ty) = (hx + axis[0] * half_len, hy + axis[1] * half_len);
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            "Overshoot",
            [tx + 2.0 * s + ow * 0.5, ty - 2.0 * s - oh * 0.5],
            12.0 * s,
            Colour::WHITE,
            0.0,
            Blend::Alpha,
        );
        let (uw, u_top, u_bot) = ttf_measure(assets.semibold, "Undershoot", 12.0 * s, 0.0);
        let uh = u_bot - u_top;
        let (ux, uy) = (hx - axis[0] * half_len, hy - axis[1] * half_len);
        draw_ttf_text(
            list,
            assets.atlas,
            assets.semibold,
            false,
            "Undershoot",
            [ux - 2.0 * s - uw * 0.5, uy + 2.0 * s + uh * 0.5],
            12.0 * s,
            Colour::WHITE,
            0.0,
            Blend::Alpha,
        );
    }
}

/// `AccuracyHeatmap.FindRelativeHitPosition`: the hit point normalised
/// against the previous-object -> this-object movement, rotated by
/// `rotation` degrees.
pub(crate) fn find_relative_hit_position(
    previous: [f32; 2],
    next: [f32; 2],
    hit: [f32; 2],
    radius: f64,
    rotation: f32,
) -> [f32; 2] {
    let angle1 = ((next[1] - hit[1]) as f64).atan2((hit[0] - next[0]) as f64);
    let angle2 = ((next[1] - previous[1]) as f64).atan2((previous[0] - next[0]) as f64);
    let final_angle = angle2 - angle1;
    let dist = (((hit[0] - next[0]).powi(2) + (hit[1] - next[1]).powi(2)).sqrt() as f64) / radius;
    let rotated = final_angle - rotation.to_radians() as f64;
    [-dist as f32 * rotated.cos() as f32, -dist as f32 * rotated.sin() as f32]
}

// -- osu!stable ranking screen ------------------------------------------------
//
// Skin-element positions are the v2 values from the osu! skinning spec,
// in the same 768-tall virtual space the lazer results screen uses
// (`Mapper::virt`: a 1080p frame is 1365.33 x 768). Sprites draw at their
// authored display size (`@2x` already halved). Missing sprites fall back
// to flat shapes and the embedded fonts so the screen still renders
// without a legacy skin.

fn vx(v: f32, s: f32) -> f32 {
    v * s
}

fn solid(list: &mut DrawList, s: f32, x: f32, y: f32, w: f32, h: f32, colour: Colour) {
    let p = |a, b| [vx(a, s), vx(b, s)];
    list.quad_gradient(
        &[p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)],
        [colour, colour, colour, colour],
        Blend::Alpha,
    );
}

fn text_left(
    list: &mut DrawList,
    assets: &Assets,
    font: &TtfFont,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    colour: Colour,
    s: f32,
) {
    if text.is_empty() {
        return;
    }
    let (w, top, bot) = ttf_measure(font, text, size, 0.0);
    let h = (bot - top).max(1.0);
    draw_ttf_text(
        list,
        assets.atlas,
        font,
        false,
        text,
        [vx(x + w * 0.5, s), vx(y + h * 0.5, s)],
        size * s,
        colour,
        0.0,
        Blend::Alpha,
    );
}

fn text_center(
    list: &mut DrawList,
    assets: &Assets,
    font: &TtfFont,
    text: &str,
    cx: f32,
    cy: f32,
    size: f32,
    colour: Colour,
    s: f32,
) {
    draw_ttf_text(
        list,
        assets.atlas,
        font,
        false,
        text,
        [vx(cx, s), vx(cy, s)],
        size * s,
        colour,
        0.0,
        Blend::Alpha,
    );
}

fn sprite(list: &mut DrawList, atlas: &Atlas, tex: SkinTexture, x: f32, y: f32, s: f32) -> [f32; 2] {
    let (w, h) = (tex.display_width(), tex.display_height());
    list.image(
        atlas,
        tex.region,
        [vx(x + w * 0.5, s), vx(y + h * 0.5, s)],
        [w * s, h * s],
        0.0,
        Colour::WHITE,
        Blend::Alpha,
    );
    [w, h]
}

fn sprite_center(list: &mut DrawList, atlas: &Atlas, tex: SkinTexture, cx: f32, cy: f32, s: f32) -> [f32; 2] {
    let (w, h) = (tex.display_width(), tex.display_height());
    list.image(
        atlas,
        tex.region,
        [vx(cx, s), vx(cy, s)],
        [w * s, h * s],
        0.0,
        Colour::WHITE,
        Blend::Alpha,
    );
    [w, h]
}

/// Score-font run (`score-0`..`score-9`, skin `ScoreOverlap`). `None` when
/// the skin has no score font — the caller draws TTF instead.
/// `monospaced` aligns ASCII digits to `{prefix}-5`'s width (`danser-go`
/// score font `monospaced=true` for score / `false` for combo/acc/hits).
#[allow(clippy::too_many_arguments)]
fn draw_score_font(
    list: &mut DrawList,
    assets: &Assets,
    text: &str,
    x: f32,
    y: f32,
    s: f32,
    glyph_scale: f32,
    overlap_override: Option<f32>,
    center: bool,
    y_is_top: bool,
    monospaced: bool,
) -> Option<f32> {
    let skin = assets.skin;
    let prefix = crate::skin::get_font_prefix(skin, crate::skin::texture::LegacyFont::Score);
    let overlap = overlap_override
        .unwrap_or_else(|| crate::skin::get_font_overlap(skin, crate::skin::texture::LegacyFont::Score));
    let mut glyphs: Vec<(char, SkinTexture)> = Vec::with_capacity(text.len());
    for c in text.chars() {
        let name = match c {
            '0'..='9' => format!("{prefix}-{c}"),
            '.' => format!("{prefix}-dot"),
            '%' => format!("{prefix}-percent"),
            'x' | 'X' => format!("{prefix}-x"),
            ',' => continue,
            _ => return None,
        };
        glyphs.push((c, skin.legacy_texture(&name)?));
    }
    if glyphs.is_empty() {
        return Some(0.0);
    }
    let scale = glyph_scale.max(0.01);
    let mono_w = skin
        .legacy_texture(&format!("{prefix}-5"))
        .map(|t| t.display_width());
    let slot_width = |(c, tex): (char, &SkinTexture)| -> f32 {
        if monospaced && c.is_ascii_digit() {
            mono_w.unwrap_or_else(|| tex.display_width()) * scale
        } else {
            tex.display_width() * scale
        }
    };
    let mut width = 0.0;
    for (i, &(c, ref tex)) in glyphs.iter().enumerate() {
        width += slot_width((c, tex));
        if i + 1 != glyphs.len() {
            width -= overlap * scale;
        }
    }
    let mut pen = if center { x - width * 0.5 } else { x };
    let h0 = glyphs[0].1.display_height() * scale;
    for (i, &(c, ref tex)) in glyphs.iter().enumerate() {
        let w = tex.display_width() * scale;
        let h = tex.display_height() * scale;
        let slot = slot_width((c, tex));
        let draw_x = if monospaced && c.is_ascii_digit() {
            pen + (slot - w) * 0.5
        } else {
            pen
        };
        let cy = if y_is_top { y + h * 0.5 } else { y - (h0 - h) * 0.5 };
        list.image(
            assets.atlas,
            tex.region,
            [vx(draw_x + w * 0.5, s), vx(cy, s)],
            [w * s, h * s],
            0.0,
            Colour::WHITE,
            Blend::Alpha,
        );
        pen += slot;
        if i + 1 != glyphs.len() {
            pen -= overlap * scale;
        }
    }
    Some(width)
}

/// Computes osu!stable `CountGeki` and `CountKatu` from combo-grouped object
/// judgements (`danser-go/app/rulesets/osu/ruleset.go:601-636`).
pub fn compute_geki_katu(game: &GameData) -> (u32, u32) {
    let n = game.objects.len();
    let mut geki = 0u32;
    let mut katu = 0u32;
    let mut current_katu = 0u32;
    let mut current_bad = 0u32;
    let mut all_clicked = true;

    for (i, obj) in game.objects.iter().enumerate() {
        let res = obj.body_judged.map(|(_, r)| r);
        match res {
            Some(HitResult::Great | HitResult::Perfect) => {}
            Some(HitResult::Ok | HitResult::Good) => current_katu += 1,
            Some(HitResult::Meh) => current_bad += 1,
            _ => {
                all_clicked = false;
                current_bad += 1;
            }
        }
        let combo_ends = i + 1 == n || game.objects[i + 1].new_combo;
        if combo_ends {
            if all_clicked && matches!(res, Some(HitResult::Great | HitResult::Perfect | HitResult::Ok | HitResult::Good)) {
                if current_katu == 0 && current_bad == 0 {
                    geki += 1;
                } else if current_bad == 0 {
                    katu += 1;
                }
            }
            current_katu = 0;
            current_bad = 0;
            all_clicked = true;
        }
    }
    (geki, katu)
}

/// Renders danser-go's translucent stats box next to `ranking-graph` when
/// there is horizontal clearance before the bottom-right PP display.
fn draw_stable_stats_box(
    list: &mut DrawList,
    assets: &Assets,
    game: &GameData,
    gx: f32,
    gy: f32,
    cw: f32,
    s: f32,
) {
    let ticks_hit = stat_count(&game.final_statistics, HitResult::LargeTickHit);
    let ticks_max = stat_count(&game.final_maximum_statistics, HitResult::LargeTickHit);
    let ends_hit = stat_count(&game.final_statistics, HitResult::SliderTailHit);
    let ends_max = stat_count(&game.final_maximum_statistics, HitResult::SliderTailHit);

    let rate = if game.rate.is_finite() && game.rate > 0.0 { game.rate } else { 1.0 };
    let (mut neg_sum, mut neg_n, mut pos_sum, mut pos_n) = (0.0f64, 0u64, 0.0f64, 0u64);
    for ev in &game.ur_events {
        let raw_off = ev.offset * rate;
        if raw_off < 0.0 {
            neg_sum += raw_off;
            neg_n += 1;
        } else if raw_off > 0.0 {
            pos_sum += raw_off;
            pos_n += 1;
        }
    }
    let avg_neg = if neg_n > 0 { neg_sum / neg_n as f64 } else { 0.0 };
    let avg_pos = if pos_n > 0 { pos_sum / pos_n as f64 } else { 0.0 };
    let (_, ur_opt) = hit_error_stats_from_ur(&game.ur_events, rate);

    let mut lines: Vec<String> = Vec::with_capacity(6);
    if ticks_max > 0 {
        lines.push(format!("Slider ticks: {ticks_hit}/{ticks_max}"));
    }
    if ends_max > 0 {
        lines.push(format!("Slider ends: {ends_hit}/{ends_max}"));
    }
    lines.push("Accuracy:".to_string());
    lines.push(format!("Error: {avg_neg:.2}ms - +{avg_pos:.2}ms avg"));
    if (rate - 1.0).abs() > 1e-4 {
        lines.push(format!(
            "           ({:.2}ms - +{:.2}ms)",
            avg_neg / rate,
            avg_pos / rate
        ));
    }
    if let Some(ur) = ur_opt {
        lines.push(format!("Unstable Rate: {ur:.2}"));
    }

    let font_sz = 12.0;
    let mut box_w = 0.0f32;
    for line in &lines {
        box_w = box_w.max(ttf_measure(assets.regular, line, font_sz, 0.0).0 + 14.0);
    }
    let sx = gx + 28.0 + 298.0;
    if sx + box_w >= cw - 295.0 || lines.is_empty() {
        return;
    }
    let box_h = lines.len() as f32 * 14.0 + 10.0;
    let sy = (gy + 8.0 + 137.6 * 0.5) - box_h * 0.5;

    solid(list, s, sx, sy, box_w, box_h, Colour::from_hex(0x000000).opacity(0.8));
    let bw = 1.5;
    solid(list, s, sx, sy, box_w, bw, Colour::WHITE);
    solid(list, s, sx, sy + box_h - bw, box_w, bw, Colour::WHITE);
    solid(list, s, sx, sy, bw, box_h, Colour::WHITE);
    solid(list, s, sx + box_w - bw, sy, bw, box_h, Colour::WHITE);

    for (i, line) in lines.iter().enumerate() {
        text_left(list, assets, assets.regular, line, sx + 6.0, sy + 5.0 + i as f32 * 14.0, font_sz, Colour::WHITE, s);
    }
}


/// osu!stable ranking screen.
///
/// Positions follow stable's 640×480 osu!pixels scaled by g0v0
/// `LegacySkin.STABLE_MAGIC_SCALE_FACTOR` (1.6) into this renderer's
/// 768-tall virtual space, matching danser-go `RankingPanel` & wiki anchors
/// (`ranking-panel` at y=102 v2 / 74 v1, `ranking-grade` 192px from right edge,
/// `ranking-graph` at (256, 608 v2 / 576 v1)). Top header bar draws last on top.
pub fn draw_stable(view: &ResultsView, assets: &Assets, m: &Mapper, list: &mut DrawList) {
    /// stable osu!pixel → virtual unit (`STABLE_MAGIC_SCALE_FACTOR`).
    const K: f32 = 1.6;
    let game = view.game;
    let s = m.virt;
    let cw = m.screen_w / s;
    let skin = assets.skin;
    let v2 = crate::skin::Skin::configuration(skin).effective_legacy_version() >= 2.0;
    let score_scale = if v2 { 1.3 } else { 1.05 };
    let big_h = 20.0 * score_scale * K;
    let small_h = 17.0 * score_scale * K;
    let misses = stat_count(&game.final_statistics, HitResult::Miss) as i64;
    let rank = Rank::for_game(game);
    let score = if view.classic_score { game.final_classic_score } else { game.final_score };
    let great = stat_count(&game.final_statistics, HitResult::Great);
    let ok = stat_count(&game.final_statistics, HitResult::Ok);
    let meh = stat_count(&game.final_statistics, HitResult::Meh);
    let miss = stat_count(&game.final_statistics, HitResult::Miss);
    let (geki, katu) = compute_geki_katu(game);

    draw_backdrop(ResultsStyle::Stable, view, assets, m, list);

    let fit = |list: &mut DrawList, tex: SkinTexture, x: f32, y: f32, target_h: f32, centre: bool| {
        let nh = tex.display_height().max(1.0);
        let h = if target_h > 0.0 { target_h } else { nh };
        let w = tex.display_width() * (h / nh);
        let (cx, cy) = if centre {
            (x, y)
        } else {
            (x + w * 0.5, y + h * 0.5)
        };
        list.image(
            assets.atlas,
            tex.region,
            [vx(cx, s), vx(cy, s)],
            [w * s, h * s],
            0.0,
            Colour::WHITE,
            Blend::Alpha,
        );
        [w, h]
    };

    // Panel at authored display size (`v2`: (0, 102), `v1`: (0, 74)).
    let panel = [0.0_f32, if v2 { 102.0 } else { 74.0 }];
    if let Some(tex) = skin.legacy_texture("ranking-panel") {
        fit(list, tex, panel[0], panel[1], 0.0, false);
    } else {
        solid(list, s, panel[0], panel[1], 622.0, 505.0, Colour::from_hex(0x1C2430).opacity(0.9));
    }

    // danser ranking.go: score is centred, skin digits at 1.3×, monospaced, overlap -2.
    let pad = if view.classic_score { 8 } else { 6 };
    let score_text = format!("{:0width$}", score.abs(), width = pad);
    if draw_score_font(list, assets, &score_text, 220.0 / 0.625, 94.0 / 0.625, s, 1.3, Some(-2.0), true, false, true).is_none() {
        text_center(list, assets, assets.light, &score_text, 220.0 / 0.625, 94.0 / 0.625, big_h, Colour::WHITE, s);
    }

    let score_prefix = crate::skin::get_font_prefix(skin, crate::skin::texture::LegacyFont::Score);
    let use_x_suffix = skin
        .legacy_texture(&format!("{score_prefix}-x"))
        .is_some_and(|t| t.display_width() > 2.0 && t.display_width() <= t.display_height() * 1.35);

    // Hit icons at half authored size, centred. Counts use the skin score
    // font at 1.12×, top-left, 64px to the right of the icon.
    let img1 = 40.0 / 0.625;
    let img2 = 240.0 / 0.625;
    let row_y = [160.0 / 0.625, 220.0 / 0.625, 280.0 / 0.625];
    let num_dx = 40.0 / 0.625;
    let num_dy = if v2 { -16.0 / 0.625 } else { -25.0 / 0.625 };
    let rows = [
        ("hit300", great, img1, row_y[0]),
        ("hit100", ok, img1, row_y[1]),
        ("hit50", meh, img1, row_y[2]),
        ("hit300g", geki as i32, img2, row_y[0]),
        ("hit100k", katu as i32, img2, row_y[1]),
        ("hit0", miss, img2, row_y[2]),
    ];
    for (name, count, x, y) in rows {
        if let Some(tex) = skin
            .legacy_texture(name)
            .or_else(|| skin.legacy_texture(&format!("{name}-0")))
        {
            let h = tex.display_height() * 0.5;
            fit(list, tex, x, y, h, true);
        } else {
            solid(list, s, x - 16.0, y - 12.0, 32.0, 24.0, Colour::from_hex(0xFFFFFF).opacity(0.15));
        }
        let digits = if use_x_suffix { format!("{count}x") } else { count.to_string() };
        let nx = x + num_dx;
        let ny = y + num_dy;
        if draw_score_font(list, assets, &digits, nx, ny, s, 1.12, None, false, true, false).is_none()
            && (!use_x_suffix
                || draw_score_font(list, assets, &count.to_string(), nx, ny, s, 1.12, None, false, true, false).is_none())
        {
            text_left(list, assets, assets.semibold, &digits, nx, ny, small_h, Colour::WHITE, s);
        }
    }

    let row4 = 320.0 / 0.625;
    let combo_x = 80.0 / 0.625 - 65.0 / 0.625;
    let combo_y = row4 + 10.0 / 0.625;
    let combo_num = format!("{}x", game.final_max_combo);
    if draw_score_font(list, assets, &combo_num, combo_x, combo_y, s, 1.12, None, false, true, false).is_none()
        && draw_score_font(list, assets, &game.final_max_combo.to_string(), combo_x, combo_y, s, 1.12, None, false, true, false).is_none()
    {
        text_left(list, assets, assets.semibold, &combo_num, combo_x, combo_y, small_h, Colour::WHITE, s);
    }
    let (combo_label, acc_label) = if v2 { ((8.0, 480.0), (291.0, 480.0)) } else { ((8.0, 500.0), (291.0, 500.0)) };
    if let Some(tex) = skin.legacy_texture("ranking-maxcombo") {
        if tex.display_width() > 2.0 && tex.display_height() > 2.0 {
            fit(list, tex, combo_label.0, combo_label.1, 0.0, false);
        }
    } else {
        text_left(list, assets, assets.regular, "max combo", combo_label.0, combo_label.1, 14.0, Colour::WHITE, s);
    }

    let acc = fmt_accuracy(game.final_accuracy);
    let acc_x = 280.0 / 0.625 - 86.0 / 0.625;
    if draw_score_font(list, assets, &acc, acc_x, combo_y, s, 1.12, None, false, true, false).is_none()
        && draw_score_font(list, assets, acc.trim_end_matches('%'), acc_x, combo_y, s, 1.12, None, false, true, false).is_none()
    {
        text_left(list, assets, assets.semibold, &acc, acc_x, combo_y, small_h, Colour::WHITE, s);
    }
    if let Some(tex) = skin.legacy_texture("ranking-accuracy") {
        if tex.display_width() > 2.0 && tex.display_height() > 2.0 {
            fit(list, tex, acc_label.0, acc_label.1, 0.0, false);
        }
    } else {
        text_left(list, assets, assets.regular, "accuracy", acc_label.0, acc_label.1, 14.0, Colour::WHITE, s);
    }

    let (gx, gy) = (256.0, if v2 { 608.0 } else { 576.0 });
    let (gw, gh) = if let Some(tex) = skin.legacy_texture("ranking-graph") {
        let size = fit(list, tex, gx, gy, 0.0, false);
        (size[0], size[1])
    } else {
        solid(list, s, gx, gy, 308.0, 148.0, Colour::from_hex(0x101418).opacity(0.85));
        (308.0, 148.0)
    };
    let _ = (gw, gh);
    let info = &game.health;
    let t0 = info.drain_start;
    let t1 = info.drain_end.max(info.events.last().map(|e| e.0).unwrap_or(t0));
    if t1 > t0 {
        let buckets = 48;
        let mut samples: Vec<(f64, f64)> = Vec::with_capacity(buckets + 1);
        for i in 0..=buckets {
            let t = t0 + (t1 - t0) * (i as f64) / buckets as f64;
            samples.push((t, crate::game::health_at(game, t).clamp(0.0, 1.0)));
        }

        let danger = 0.5;
        let mut draw_seg = |ax: f32, ay: f32, bx: f32, by: f32, col: Colour| {
            let (dx, dy) = (bx - ax, by - ay);
            let len = (dx * dx + dy * dy).sqrt().max(0.001);
            let (nx, ny) = (-dy / len * 1.4, dx / len * 1.4);
            let p = |x: f32, y: f32| [vx(x, s), vx(y, s)];
            list.quad_gradient(
                &[
                    p(ax + nx, ay + ny),
                    p(bx + nx, by + ny),
                    p(bx - nx, by - ny),
                    p(ax - nx, ay - ny),
                ],
                [col, col, col, col],
                Blend::Alpha,
            );
        };
        let xy = |t: f64, hp: f64| -> (f32, f32) {
            let u = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) as f32;
            let x = gx + 8.0 + 298.0 * u;
            let y = gy + 8.0 + 137.6 * (1.0 - hp.clamp(0.0, 1.0) as f32);
            (x, y)
        };
        let green = Colour::from_hex(0x33FF33);
        let red = Colour::from_hex(0xFF3333);
        for w in samples.windows(2) {
            let (t_a, hp_a) = w[0];
            let (t_b, hp_b) = w[1];
            let (ax, ay) = xy(t_a, hp_a);
            let (bx, by) = xy(t_b, hp_b);
            let low_a = hp_a <= danger;
            let low_b = hp_b <= danger;
            if low_a == low_b {
                draw_seg(ax, ay, bx, by, if low_a { red } else { green });
            } else {
                let denom = hp_b - hp_a;
                let f = if denom.abs() < 1e-6 { 0.5 } else { (danger - hp_a) / denom };
                let f = f.clamp(0.0, 1.0) as f32;
                let mx = ax + (bx - ax) * f;
                let my = ay + (by - ay) * f;
                if low_a {
                    draw_seg(ax, ay, mx, my, red);
                    draw_seg(mx, my, bx, by, green);
                } else {
                    draw_seg(ax, ay, mx, my, green);
                    draw_seg(mx, my, bx, by, red);
                }
            }
        }
    }

    draw_stable_stats_box(list, assets, game, gx, gy, cw, s);

    // danser PP: centred at (screenWidth - 204, 638), size 61, with a 1px shadow.
    if game.pp.is_finite() {
        let pp = format!("{}pp", game.pp.round() as i64);
        text_center(list, assets, assets.semibold, &pp, cw - 203.0, 639.0, 61.0, Colour::from_hex(0x000000).opacity(0.5), s);
        text_center(list, assets, assets.semibold, &pp, cw - 204.0, 638.0, 61.0, Colour::WHITE, s);
    }

    let is_perfect = misses == 0
        && game.max_combo_achievable > 0
        && game.final_max_combo >= game.max_combo_achievable;
    if is_perfect {
        if let Some(tex) = skin.legacy_texture("ranking-perfect") {
            if tex.display_width() > 2.0 && tex.display_height() > 2.0 {
                let (px_perf, py_perf) = if v2 { (416.0, 688.0) } else { (320.0, 688.0) };
                fit(list, tex, px_perf, py_perf, 0.0, true);
            }
        }
    }

    let rank_name = match rank {
        Rank::XH => "ranking-XH",
        Rank::SH => "ranking-SH",
        Rank::X => "ranking-X",
        Rank::S => "ranking-S",
        Rank::A => "ranking-A",
        Rank::B => "ranking-B",
        Rank::C => "ranking-C",
        Rank::D => "ranking-D",
    };
    let (rcx, rcy) = (cw - 120.0 * K, if v2 { 320.0 } else { 272.0 });
    let rank_h = if let Some(tex) = skin.legacy_texture(rank_name) {
        fit(list, tex, rcx, rcy, 0.0, true)[1]
    } else {
        text_center(list, assets, assets.venera, rank.letter(), rcx, rcy, 140.0, rank.colour(), s);
        140.0
    };

    let mut mx = cw - 64.0;
    let my = 416.0;
    for chip in active_mods_full(&game.mods, &game.lazer_mods).into_iter().rev() {
        draw_mod_icon(list, assets, [mx, my], ModIconFit::Native { scale: s, fallback: 80.0 }, &chip);
        mx -= 32.0;
    }
    let _ = rank_h;

    // Top black header bar + "ranking-title" + 3 beatmap/player lines drawn ON TOP
    // (`danser-go/ranking.go:142-158`: depth 999/1000 above panel/grade).
    solid(list, s, 0.0, 0.0, cw, 96.0, Colour::from_hex(0x000000).opacity(0.8));
    if let Some(tex) = skin.legacy_texture("ranking-title") {
        if tex.display_width() > 2.0 && tex.display_height() > 2.0 {
            let w = tex.display_width();
            fit(list, tex, cw - 32.0 - w, 0.0, 0.0, false);
        }
    } else {
        let (w, _, _) = ttf_measure(assets.semibold, "ranking", 32.0, 0.0);
        text_left(list, assets, assets.semibold, "ranking", cw - 32.0 - w, 16.0, 32.0, Colour::WHITE, s);
    }

    let header_w = (cw - 420.0).max(200.0);
    let beatmap_name = {
        let diff = if game.map_meta.version.is_empty() {
            String::new()
        } else {
            format!(" [{}]", game.map_meta.version)
        };
        let artist = game.map_meta.artist.as_str();
        let title = game.map_meta.title.as_str();
        let line = if artist.is_empty() {
            format!("{title}{diff}")
        } else if title.is_empty() {
            format!("{artist}{diff}")
        } else {
            format!("{artist} - {title}{diff}")
        };
        trunc(assets.semibold, &line, 30.0, 0.0, header_w)
    };
    text_left(list, assets, assets.semibold, &beatmap_name, 5.0, 4.0, 30.0, Colour::WHITE, s);
    if !game.map_meta.creator.is_empty() {
        let by = trunc(assets.regular, &format!("Beatmap by {}", game.map_meta.creator), 22.0, 0.0, header_w);
        text_left(list, assets, assets.regular, &by, 5.0, 36.0, 22.0, Colour::WHITE, s);
    }
    let played = if let Some(ticks) = game.played_at_ticks {
        format!("Played by {} on {}", game.player, format_played_on(ticks).trim_start_matches("Played on "))
    } else if game.player.is_empty() {
        String::new()
    } else {
        format!("Played by {}", game.player)
    };
    if !played.is_empty() {
        let played = trunc(assets.regular, &played, 22.0, 0.0, header_w);
        text_left(list, assets, assets.regular, &played, 5.0, 60.0, 22.0, Colour::WHITE, s);
    }
}

#[cfg(test)]
mod tests {
    use super::active_mods;
    use osu_replay_judge::mods::legacy_bits;
    use osu_replay_judge::mods::Mods;

    #[test]
    fn active_mods_follow_lazer_type_then_acronym_order() {
        // EZ+NF (reduction), DT+HD+HR (increase); Classic (CL) is omitted from `active_mods_full`.
        let bits = legacy_bits::EASY
            | legacy_bits::NOFAIL
            | legacy_bits::HIDDEN
            | legacy_bits::HARDROCK
            | legacy_bits::DOUBLETIME;
        let mods = Mods::from_legacy(bits, true).unwrap();
        let names: Vec<_> = active_mods(&mods).iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["EZ", "NF", "DT", "HD", "HR"]);

        let hd_dt = Mods::from_legacy(legacy_bits::HIDDEN | legacy_bits::DOUBLETIME, false).unwrap();
        let names: Vec<_> = active_mods(&hd_dt).iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["DT", "HD"]);

        // NC sorts alphabetically after HR under DifficultyIncrease (`AsOrdered()`).
        let hd_hr_nc_fl = Mods::from_legacy(
            legacy_bits::HIDDEN | legacy_bits::HARDROCK | legacy_bits::NIGHTCORE | legacy_bits::FLASHLIGHT,
            false,
        )
        .unwrap();
        let names: Vec<_> = active_mods(&hd_hr_nc_fl).iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["FL", "HD", "HR", "NC"]);

        let ez_hd_ht = Mods::from_legacy(
            legacy_bits::EASY | legacy_bits::HIDDEN | legacy_bits::HALFTIME,
            false,
        )
        .unwrap();
        let names: Vec<_> = active_mods(&ez_hd_ht).iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["EZ", "HT", "HD"]);
    }

    #[test]
    fn nightcore_and_perfect_replace_their_base_mods() {
        let bits = legacy_bits::NIGHTCORE | legacy_bits::DOUBLETIME | legacy_bits::PERFECT | legacy_bits::SUDDENDEATH;
        let mods = Mods::from_legacy(bits, false).unwrap();
        let names: Vec<_> = active_mods(&mods).iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["NC", "PF"]);
        assert!(active_mods(&mods).iter().all(|m| m.legacy.is_some()));
        let classic = Mods::from_legacy(0, true).unwrap();
        assert!(active_mods(&classic).is_empty());

        // TC sorts alphabetically after SD/PF under DifficultyIncrease (`0xFF6666`, icon 14, no legacy sprite).
        let sd_hr = Mods::from_legacy(legacy_bits::HARDROCK | legacy_bits::SUDDENDEATH, false).unwrap();
        let chips = super::active_mods_with_lazer(&sd_hr, true);
        let names: Vec<_> = chips.iter().map(|m| m.acronym).collect();
        assert_eq!(names, ["HR", "SD", "TC"]);
        assert_eq!(chips[2].colour, 0xFF6666);
        assert_eq!(chips[2].icon, 14);
        assert!(chips[2].legacy.is_none());

        // All 7 additional lazer Ranked mods in exact `ModExtensions.AsOrdered()` order.
        let mut lm = crate::game::LazerMods::default();
        lm.daycore = true;
        lm.accuracy_challenge = true;
        lm.blinds = true;
        lm.traceable = true;
        lm.alternate = true;
        lm.single_tap = true;
        lm.muted = true;
        lm.no_scope = true;
        let base = Mods::from_legacy(legacy_bits::HALFTIME | legacy_bits::EASY, true).unwrap();
        let full = super::active_mods_full(&base, &lm);
        let full_names: Vec<_> = full.iter().map(|m| m.acronym).collect();
        assert_eq!(full_names, ["DC", "EZ", "AC", "BL", "TC", "AL", "SG", "MU", "NS"]);
        assert_eq!(full[0].colour, 0xB2FF66); // DC replaces HT (DifficultyReduction)
        assert_eq!(full[2].colour, 0xFF6666); // AC (DifficultyIncrease)
        assert_eq!(full[3].colour, 0xFF6666); // BL (DifficultyIncrease)
        assert_eq!(full[5].colour, 0x8C66FF); // AL (Conversion)
        assert_eq!(full[7].colour, 0xFF66AB); // MU (Fun / Pink1)
        assert_eq!(full[8].colour, 0xFF66AB); // NS (Fun / Pink1)
    }

    fn near(c: super::Colour, hex: u32, alpha: f32) {
        let e = super::Colour::from_hex(hex).opacity(alpha);
        assert!((c.r - e.r).abs() < 0.02, "r {} vs {}", c.r, e.r);
        assert!((c.g - e.g).abs() < 0.02, "g {} vs {}", c.g, e.g);
        assert!((c.b - e.b).abs() < 0.02, "b {} vs {}", c.b, e.b);
        assert!((c.a - e.a).abs() < 0.02, "a {} vs {}", c.a, e.a);
    }

    #[test]
    fn star_pill_and_text_use_different_curves() {
        // Below 0.1 is grey; 0.1 itself is the blue stop (zero-width segment).
        near(super::star_colour(0.05), 0xAAAAAA, 1.0);
        near(super::star_colour(0.1), 0x4290FB, 1.0);
        near(super::star_colour(2.5), 0x7CFF4F, 1.0);
        // Text: black 75% under 6.5, Orange1 until 9, then the text spectrum.
        near(super::star_text_colour(5.0), 0x000000, 0.75);
        near(super::star_text_colour(6.51), 0xFFD966, 1.0);
        near(super::star_text_colour(9.0), 0xF6F05C, 1.0);
        // 6.51 pill is between magenta and purple, not the text orange.
        let pill = super::star_colour(6.51);
        let text = super::star_text_colour(6.51);
        assert!((pill.r - text.r).abs() + (pill.g - text.g).abs() + (pill.b - text.b).abs() > 0.4);
    }

    #[test]
    fn results_hit_error_stats_match_lazer_dt_and_classic_heads() {
        use crate::game::UrEvent;
        use osu_replay_judge::score::HitResult;
        // Two hits under DT (rate 1.5): raw offsets +30ms and -15ms
        // -> real offsets +20ms and -10ms -> mean_real = +5ms, mean_raw = +7.5ms,
        // stddev_real = 15ms -> UR = 150. Includes Classic `LargeTickHit`.
        let rate = 1.5;
        let ur_events = vec![
            UrEvent { time: 100.0, offset: 30.0 / rate, result: HitResult::Great, ur: 0.0, mean: 20.0 },
            UrEvent { time: 200.0, offset: -15.0 / rate, result: HitResult::LargeTickHit, ur: 150.0, mean: 5.0 },
        ];
        let (avg, ur) = super::hit_error_stats_from_ur(&ur_events, rate);
        assert!((avg.unwrap() - 7.5).abs() < 1e-9, "avg hit error should be raw 7.5ms, got {:?}", avg);
        assert!((ur.unwrap() - 150.0).abs() < 1e-9, "DT UR should be converted 150, got {:?}", ur);
    }

    #[test]
    fn compute_geki_katu_follows_combo_end_rules() {
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:8
ApproachRate:9
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,100,1000,5,0,0:0:0:0:
150,100,1500,1,0,0:0:0:0:
200,100,2000,5,0,0:0:0:0:
250,100,2500,1,0,0:0:0:0:
300,100,3000,5,0,0:0:0:0:
350,100,3500,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).expect("load");
        // Group 1 (0..=1): all Great -> Geki
        game.objects[0].body_judged = Some((1000.0, osu_replay_judge::score::HitResult::Great));
        game.objects[1].body_judged = Some((1500.0, osu_replay_judge::score::HitResult::Great));
        // Group 2 (2..=3): Ok + Great -> Katu
        game.objects[2].body_judged = Some((2000.0, osu_replay_judge::score::HitResult::Ok));
        game.objects[3].body_judged = Some((2500.0, osu_replay_judge::score::HitResult::Great));
        // Group 3 (4..=5): Meh + Great -> neither
        game.objects[4].body_judged = Some((3000.0, osu_replay_judge::score::HitResult::Meh));
        game.objects[5].body_judged = Some((3500.0, osu_replay_judge::score::HitResult::Great));
        assert_eq!(super::compute_geki_katu(&game), (1, 1));
    }

    #[test]
    fn rank_from_score_upgrades_to_silver_with_flashlight() {
        use super::Rank;
        use osu_replay_judge::mods::{legacy_bits, Mods};

        let fl_only = Mods::from_legacy(legacy_bits::FLASHLIGHT, false).unwrap();
        assert!(fl_only.flashlight && !fl_only.hidden);
        let silver = fl_only.hidden || fl_only.flashlight;
        assert_eq!(Rank::from_score(1.0, 0, silver), Rank::XH);
        assert_eq!(Rank::from_score(0.95, 0, silver), Rank::SH);
        assert_eq!(Rank::from_score(0.95, 1, silver), Rank::A);
        assert_eq!(Rank::from_score(1.0, 0, false), Rank::X);
        assert_eq!(Rank::from_score(0.95, 0, false), Rank::S);
    }

    #[test]
    fn rank_from_stable_score_follows_classic_ratios_and_boundaries() {
        use super::Rank;

        // SS / SSH (including empty total == 0).
        assert_eq!(Rank::from_stable_score(0, 0, 0, 0, false), Rank::X);
        assert_eq!(Rank::from_stable_score(0, 0, 0, 0, true), Rank::XH);
        assert_eq!(Rank::from_stable_score(100, 0, 0, 0, false), Rank::X);
        assert_eq!(Rank::from_stable_score(100, 0, 0, 0, true), Rank::XH);

        // Diverges from lazer: 92x300, 8x100 = 94.67% acc -> stable S, lazer A.
        let acc_9467 = (92.0 * 300.0 + 8.0 * 100.0) / (100.0 * 300.0);
        assert_eq!(Rank::from_score(acc_9467, 0, false), Rank::A);
        assert_eq!(Rank::from_stable_score(92, 8, 0, 0, false), Rank::S);
        assert_eq!(Rank::from_stable_score(92, 8, 0, 0, true), Rank::SH);

        // Diverges from lazer: 95x300, 3x100, 2x50 = 96.33% acc, 0 miss -> stable A (>1% 50s), lazer S.
        let acc_9633 = (95.0 * 300.0 + 3.0 * 100.0 + 2.0 * 50.0) / (100.0 * 300.0);
        assert_eq!(Rank::from_score(acc_9633, 0, false), Rank::S);
        assert_eq!(Rank::from_stable_score(95, 3, 2, 0, false), Rank::A);

        // Exact boundary checks.
        assert_eq!(Rank::from_stable_score(90, 10, 0, 0, false), Rank::A); // == 90% 300s is not S
        assert_eq!(Rank::from_stable_score(91, 8, 1, 0, false), Rank::S); // == 1% 50s is still S
        assert_eq!(Rank::from_stable_score(91, 7, 2, 0, false), Rank::A); // > 1% 50s drops to A
        assert_eq!(Rank::from_stable_score(91, 8, 0, 1, false), Rank::A); // >90% 300s with miss -> A
        assert_eq!(Rank::from_stable_score(81, 19, 0, 0, false), Rank::A); // >80% 300s, 0 miss -> A
        assert_eq!(Rank::from_stable_score(80, 20, 0, 0, false), Rank::B); // == 80% 300s, 0 miss -> B
        assert_eq!(Rank::from_stable_score(81, 18, 0, 1, false), Rank::B); // >80% 300s with miss -> B
        assert_eq!(Rank::from_stable_score(71, 29, 0, 0, false), Rank::B); // >70% 300s, 0 miss -> B
        assert_eq!(Rank::from_stable_score(70, 30, 0, 0, false), Rank::C); // == 70% 300s, 0 miss -> C
        assert_eq!(Rank::from_stable_score(61, 39, 0, 0, false), Rank::C); // >60% 300s -> C
        assert_eq!(Rank::from_stable_score(60, 40, 0, 0, false), Rank::D); // == 60% 300s -> D

        // Silver does not alter A/B/C/D.
        assert_eq!(Rank::from_stable_score(91, 8, 0, 1, true), Rank::A);
        assert_eq!(Rank::from_stable_score(80, 20, 0, 0, true), Rank::B);
        assert_eq!(Rank::from_stable_score(61, 39, 0, 0, true), Rank::C);
        assert_eq!(Rank::from_stable_score(60, 40, 0, 0, true), Rank::D);
    }

    #[test]
    fn lazer_results_mods_inserts_classic_in_lazer_order_for_stable_only() {
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:9
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,100,1000,1,0,0:0:0:0:
";
        let acronyms = |classic: bool, mods: Mods| -> Vec<&'static str> {
            let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
            game.classic = classic;
            game.mods = mods;
            super::lazer_results_mods(&game).into_iter().map(|m| m.acronym).collect()
        };

        // Stable NoMod -> ["CL"]
        assert_eq!(acronyms(true, Mods::from_legacy(0, true).unwrap()), ["CL"]);

        // Stable EZ + HD + SO + SV2 -> ["EZ", "HD", "CL", "SO", "SV2"]
        let bits = legacy_bits::EASY | legacy_bits::HIDDEN | legacy_bits::SPUN_OUT | legacy_bits::SCOREV2;
        assert_eq!(
            acronyms(true, Mods::from_legacy(bits, true).unwrap()),
            ["EZ", "HD", "CL", "SO", "SV2"]
        );

        // Non-stable (even with mods.classic = true) -> no "CL"
        assert!(acronyms(false, Mods::from_legacy(0, true).unwrap()).is_empty());
        assert_eq!(
            acronyms(false, Mods::from_legacy(bits, true).unwrap()),
            ["EZ", "HD", "SO", "SV2"]
        );
    }

    #[test]
    fn classic_icon_only_renders_on_lazer_results_for_stable_replay() {
        use super::list_has_region;
        use crate::draw::{DrawList, Region};
        use crate::scene::{Assets, Mapper};

        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:9
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,100,1000,1,0,0:0:0:0:
";
        let mut skin = crate::skin::load_skin(None).unwrap();
        let (atlas, fonts) = crate::build_atlas(None, None, None, &mut skin, 4096, None);
        let assets = Assets {
            atlas: &atlas,
            bold: &fonts.bold,
            semibold: &fonts.semibold,
            light: &fonts.light,
            venera: &fonts.venera,
            regular: &fonts.regular,
            skin: &skin,
        };
        let mapper = Mapper::new(1920, 1080);

        let render = |classic: bool, mods: Mods, stable_screen: bool| {
            let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
            game.classic = classic;
            game.mods = mods;
            let view = super::ResultsView {
                game: &game,
                classic_score: classic,
                has_bg: false,
                has_avatar: false,
            };
            let mut list = DrawList::new();
            if stable_screen {
                super::draw_stable(&view, &assets, &mapper, &mut list);
            } else {
                super::draw(&view, &assets, &mapper, &mut list);
            }
            list
        };

        // Stable NoMod replay.
        let stable_nm = Mods::from_legacy(0, true).unwrap();
        let lazer_res_nm = render(true, stable_nm.clone(), false);
        assert!(list_has_region(&lazer_res_nm, &atlas, Region::ModIcon(11)));
        let stable_res_nm = render(true, stable_nm, true);
        assert!(!list_has_region(&stable_res_nm, &atlas, Region::ModIcon(11)));
        assert!(!list_has_region(&stable_res_nm, &atlas, Region::ModIconBg));

        // Stable HD replay.
        let stable_hd = Mods::from_legacy(legacy_bits::HIDDEN, true).unwrap();
        let lazer_res_hd = render(true, stable_hd.clone(), false);
        assert!(list_has_region(&lazer_res_hd, &atlas, Region::ModIcon(11)));
        assert!(list_has_region(&lazer_res_hd, &atlas, Region::ModIcon(2)));
        let stable_res_hd = render(true, stable_hd, true);
        assert!(!list_has_region(&stable_res_hd, &atlas, Region::ModIcon(11)));
        assert!(list_has_region(&stable_res_hd, &atlas, Region::ModIcon(2)));

        // Non-stable replays (both normal and defensively with mods.classic = true).
        let lazer_nm = Mods::from_legacy(0, false).unwrap();
        let non_stable_normal = render(false, lazer_nm, false);
        assert!(!list_has_region(&non_stable_normal, &atlas, Region::ModIcon(11)));

        let defensive_cl = Mods::from_legacy(0, true).unwrap();
        let non_stable_cl = render(false, defensive_cl, false);
        assert!(!list_has_region(&non_stable_cl, &atlas, Region::ModIcon(11)));
    }
}

#[cfg(test)]
pub(crate) fn list_has_region(
    list: &crate::draw::DrawList,
    atlas: &crate::draw::Atlas,
    region: crate::draw::Region,
) -> bool {
    let rect = atlas.region_rect(region);
    let aw = atlas.width as f32;
    let ah = atlas.height as f32;
    let expected = [rect.x0 / aw, rect.y0 / ah, rect.x1 / aw, rect.y1 / ah];
    let eps = 1e-5;
    list.vertices.chunks_exact(4).any(|q| {
        (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-4
            && (q[0].uv[0] - expected[0]).abs() < eps
            && (q[0].uv[1] - expected[1]).abs() < eps
            && (q[2].uv[0] - expected[2]).abs() < eps
            && (q[2].uv[1] - expected[3]).abs() < eps
    })
}
