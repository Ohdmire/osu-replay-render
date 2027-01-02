//! Showcase Intro screen: animated cover-ready opening card with full-bleed
//! horizontal cover strip (with centered title and bottom-right Lazer/Stable
//! watermark), player identity & mods, centered star-rating / PP / accuracy /
//! combo, adaptive 3-state
//! Miss / SliderBreak / Rank column, and downward-expanding beatmap specs
//! drawer. All coordinates live in the 1024x768 virtual canvas (`Mapper::virt`,
//! 820-unit width) so both 16:9 and 4:3 render completely without clipping.

use crate::draw::{draw_ttf_text, ttf_measure, value_at, Blend, Colour, DrawList, Easing, Region, TtfFont};
use crate::game::GameData;
use crate::results::{active_mods_full, draw_mod_icon, draw_star, star_colour, star_text_colour, ModChip, ModIconFit, Rank};
use crate::scene::{Assets, Mapper};
use osu_replay_judge::mods::Mods;
use osu_replay_judge::score::HitResult;

/// Configuration / externally supplied metadata for the Showcase Intro screen.
/// Every display field is optional and falls back to the parsed beatmap/replay.
#[derive(Clone, Debug)]
pub struct ShowcaseIntro {
    /// Total intro duration in seconds (0 = disabled). Default 4.2s.
    pub duration: f64,
    /// When true (e.g. `--intro-only`), draws the static poster frame directly
    /// without entrance/exit animations.
    pub static_poster: bool,
    /// Whether the downward beatmap specs drawer is shown in static poster mode.
    pub expanded: bool,
    /// When true, renders the standalone full-bleed cover/thumbnail poster
    /// (`draw_cover_poster`): beatmap background fills the frame, info floats
    /// on translucent glass cards. The video intro (`cover_fill = false`) is
    /// untouched.
    pub cover_fill: bool,
    /// Average luminance (0..1) of the beatmap background (for bright/white BG adaptation).
    pub bg_luma: f32,
    /// Average luminance (0..1) of the bottom 45% of the cover strip (for adaptive title scrim).
    pub cover_bottom_luma: f32,

    pub player_name: Option<String>,
    pub pp: Option<f64>,
    pub fc_pp: Option<f64>,
    pub rank: Option<Rank>,
    /// Accuracy in 0..=100 (or 0..=1 if <= 1.0).
    pub accuracy: Option<f64>,
    pub max_combo: Option<i32>,
    pub map_max_combo: Option<i32>,
    pub misses: Option<i32>,
    pub slider_breaks: Option<i32>,
    pub count_300: Option<i32>,
    pub count_100: Option<i32>,
    pub count_50: Option<i32>,
    /// Explicit mod acronyms (e.g. `["HD", "DT"]`). `None` uses `game.mods`.
    pub mods: Option<Vec<String>>,
    /// `"LAZER"` or `"STABLE"`. `None` derives from `game.classic`.
    pub client_mode: Option<String>,
    pub played_at: Option<String>,

    // Beatmap metadata overrides (base/unmodified beatmap values; active mods
    // are applied on top when rendering the CS/AR/OD/HP/BPM/LEN chips).
    pub beatmap_id: Option<u64>,
    pub status: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub version: Option<String>,
    pub creator: Option<String>,
    pub stars: Option<f64>,
    pub cs: Option<f64>,
    pub ar: Option<f64>,
    pub od: Option<f64>,
    pub hp: Option<f64>,
    pub bpm: Option<f64>,
    pub length_sec: Option<u32>,
}

impl Default for ShowcaseIntro {
    fn default() -> Self {
        Self {
            duration: 4.2,
            static_poster: false,
            expanded: true,
            cover_fill: false,
            bg_luma: 0.35,
            cover_bottom_luma: 0.35,
            player_name: None,
            pp: None,
            fc_pp: None,
            rank: None,
            accuracy: None,
            max_combo: None,
            map_max_combo: None,
            misses: None,
            slider_breaks: None,
            count_300: None,
            count_100: None,
            count_50: None,
            mods: None,
            client_mode: None,
            played_at: None,
            beatmap_id: None,
            status: None,
            title: None,
            artist: None,
            version: None,
            creator: None,
            stars: None,
            cs: None,
            ar: None,
            od: None,
            hp: None,
            bpm: None,
            length_sec: None,
        }
    }
}

/// Parse a rank string (`"XH"`, `"X"`, `"SS"`, `"SH"`, `"S"`, `"A"`, `"B"`, `"C"`, `"D"`).
pub fn parse_rank(s: &str) -> Option<Rank> {
    match s.trim().to_ascii_uppercase().as_str() {
        "XH" | "SSH" => Some(Rank::XH),
        "X" | "SS" => Some(Rank::X),
        "SH" => Some(Rank::SH),
        "S" => Some(Rank::S),
        "A" => Some(Rank::A),
        "B" => Some(Rank::B),
        "C" => Some(Rank::C),
        "D" => Some(Rank::D),
        _ => None,
    }
}

fn mods_from_acronyms(list: &[String]) -> (Mods, crate::game::LazerMods) {
    let mut m = Mods::from_legacy(0, false).unwrap();
    let mut lm = crate::game::LazerMods::default();
    for s in list {
        match s.trim().to_ascii_uppercase().as_str() {
            "EZ" => m.easy = true,
            "NF" => m.no_fail = true,
            "HT" => m.half_time = true,
            "DC" => {
                lm.daycore = true;
                m.half_time = true;
            }
            "HD" => m.hidden = true,
            "HR" => m.hard_rock = true,
            "SD" => m.sudden_death = true,
            "PF" => m.perfect = true,
            "DT" => m.double_time = true,
            "NC" => {
                m.nightcore = true;
                m.double_time = true;
            }
            "FL" => m.flashlight = true,
            "SO" => m.spun_out = true,
            "CL" => m.classic = true,
            "SV2" => m.score_v2 = true,
            "TD" => m.touch_device = true,
            "TC" => lm.traceable = true,
            "BL" => lm.blinds = true,
            "AC" => lm.accuracy_challenge = true,
            "AL" => lm.alternate = true,
            "SG" => lm.single_tap = true,
            "MU" => lm.muted = true,
            "NS" => lm.no_scope = true,
            _ => {}
        }
    }
    if m.double_time {
        m.rate = 1.5;
    } else if m.half_time {
        m.rate = 0.75;
    }
    (m, lm)
}

fn fmt_thousands(n: i32) -> String {
    let s = n.abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn fit_text_ellipsis(font: &TtfFont, text: &str, max_sz: f32, min_sz: f32, max_w: f32) -> (String, f32) {
    let mut sz = max_sz;
    while sz >= min_sz {
        let (w, _, _) = ttf_measure(font, text, sz, 0.0);
        if w <= max_w {
            return (text.to_string(), sz);
        }
        sz -= 1.0;
    }
    let sz = min_sz;
    let mut chars: Vec<char> = text.chars().collect();
    while chars.len() > 2 {
        chars.pop();
        let cand: String = chars.iter().collect::<String>() + "...";
        let (w, _, _) = ttf_measure(font, &cand, sz, 0.0);
        if w <= max_w {
            return (cand, sz);
        }
    }
    (text.chars().take(2).collect::<String>() + "...", sz)
}

#[allow(clippy::too_many_arguments)]
fn draw_ink_centered(
    list: &mut DrawList,
    assets: &Assets,
    font: &TtfFont,
    bold: bool,
    text: &str,
    center: [f32; 2],
    size: f32,
    colour: Colour,
    shadow: Option<(Colour, [f32; 2])>,
) {
    if text.is_empty() {
        return;
    }
    if let Some((sc, off)) = shadow {
        draw_ttf_text(
            list,
            assets.atlas,
            font,
            bold,
            text,
            [center[0] + off[0], center[1] + off[1]],
            size,
            sc,
            0.0,
            Blend::Alpha,
        );
    }
    draw_ttf_text(list, assets.atlas, font, bold, text, center, size, colour, 0.0, Blend::Alpha);
}

#[allow(clippy::too_many_arguments)]
fn draw_card_frame(
    list: &mut DrawList,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    r: f32,
    v: f32,
    fill_top: Colour,
    fill_bot: Colour,
    border_col: Colour,
    border_w: f32,
) {
    // Soft elevation shadow (stays crisp on both dark & pure white backgrounds)
    list.rounded_rect(
        [cx, cy + 4.5 * v],
        [w + 8.0 * v, h + 10.0 * v],
        r + 3.0 * v,
        Colour::from_hex(0x000000).opacity(0.30),
        Colour::from_hex(0x000000).opacity(0.38),
        Blend::Alpha,
    );
    // Outer dark hairline for bright/white background separation
    list.rounded_rect(
        [cx, cy],
        [w + border_w * 2.0 + 2.0 * v, h + border_w * 2.0 + 2.0 * v],
        r + border_w + 1.0 * v,
        Colour::from_hex(0x080C16).opacity(0.55),
        Colour::from_hex(0x080C16).opacity(0.55),
        Blend::Alpha,
    );
    // Accent border ring
    list.rounded_rect(
        [cx, cy],
        [w + border_w * 2.0, h + border_w * 2.0],
        r + border_w,
        border_col,
        border_col,
        Blend::Alpha,
    );
    // Frosted dark glass body
    list.rounded_rect([cx, cy], [w, h], r, fill_top, fill_bot, Blend::Alpha);
}

fn stat_count(stats: &[(HitResult, i32)], target: HitResult) -> i32 {
    stats.iter().find(|(r, _)| *r == target).map(|(_, c)| *c).unwrap_or(0)
}

/// Fully resolved display data (external overrides -> `GameData` fallbacks).
struct CoverData<'a> {
    player_name: &'a str,
    title: &'a str,
    artist: &'a str,
    version: &'a str,
    stars: f64,
    pp: f64,
    fc_pp: Option<f64>,
    acc_pct: f64,
    max_combo: i32,
    map_max_combo: i32,
    count_300: i32,
    count_100: i32,
    count_50: i32,
    misses: i32,
    slider_breaks: i32,
    mod_chips: Vec<ModChip>,
    rank: Rank,
    mode_text: &'a str,
    is_stable: bool,
    played_at: &'a str,
}

fn resolve_cover_data<'a>(spec: &'a ShowcaseIntro, game: &'a GameData) -> CoverData<'a> {
    let pick = |o: &'a Option<String>, f: &'a str| o.as_deref().filter(|s| !s.is_empty()).unwrap_or(f);
    let player_name = pick(&spec.player_name, if game.player.is_empty() { "Player" } else { game.player.as_str() });
    let acc_pct = match spec.accuracy {
        Some(a) if a <= 1.0 => a * 100.0,
        Some(a) => a,
        None => game.final_accuracy * 100.0,
    };
    let count_300 = spec.count_300.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Great));
    let count_100 = spec.count_100.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Ok));
    let count_50 = spec.count_50.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Meh));
    let misses = spec.misses.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Miss));
    let mod_chips: Vec<ModChip> = match &spec.mods {
        Some(list_s) => {
            let (m, lm) = mods_from_acronyms(list_s);
            active_mods_full(&m, &lm)
        }
        None => active_mods_full(&game.mods, &game.lazer_mods),
    };
    let silver = mod_chips.iter().any(|c| matches!(c.acronym, "HD" | "FL"));
    let client_label = spec
        .client_mode
        .as_deref()
        .unwrap_or(if game.classic { "STABLE" } else { "LAZER" });
    let is_stable = client_label.eq_ignore_ascii_case("STABLE");
    let rank = spec.rank.unwrap_or_else(|| {
        if is_stable {
            Rank::from_stable_score(
                count_300 as i64,
                count_100 as i64,
                count_50 as i64,
                misses as i64,
                silver,
            )
        } else {
            Rank::from_score((acc_pct / 100.0).clamp(0.0, 1.0), misses as i64, silver)
        }
    });
    let mode_text = if is_stable {
        "Stable"
    } else if client_label.eq_ignore_ascii_case("LAZER") {
        "Lazer"
    } else {
        client_label
    };
    CoverData {
        player_name,
        title: pick(&spec.title, game.map_meta.title.as_str()),
        artist: pick(&spec.artist, game.map_meta.artist.as_str()),
        version: pick(&spec.version, game.map_meta.version.as_str()),
        stars: spec.stars.unwrap_or(game.stars),
        pp: spec.pp.unwrap_or(game.pp),
        fc_pp: spec.fc_pp.or(if game.pp_max.is_finite() { Some(game.pp_max) } else { None }),
        acc_pct,
        max_combo: spec.max_combo.unwrap_or(game.final_max_combo),
        map_max_combo: spec.map_max_combo.unwrap_or(game.max_combo_achievable),
        count_300,
        count_100,
        count_50,
        misses,
        slider_breaks: spec
            .slider_breaks
            .unwrap_or_else(|| game.slider_breaks_at(f64::INFINITY) as i32),
        mod_chips,
        rank,
        mode_text,
        is_stable,
        played_at: spec.played_at.as_deref().unwrap_or(""),
    }
}

/// Left-aligned ink text; returns the drawn width.
#[allow(clippy::too_many_arguments)]
fn draw_ink_left(
    list: &mut DrawList,
    assets: &Assets,
    font: &TtfFont,
    bold: bool,
    text: &str,
    x: f32,
    cy: f32,
    size: f32,
    colour: Colour,
    shadow: Option<(Colour, [f32; 2])>,
) -> f32 {
    let w = ttf_measure(font, text, size, 0.0).0;
    draw_ink_centered(list, assets, font, bold, text, [x + w * 0.5, cy], size, colour, shadow);
    w
}

/// Right-aligned ink text; returns the drawn width.
#[allow(clippy::too_many_arguments)]
fn draw_ink_right(
    list: &mut DrawList,
    assets: &Assets,
    font: &TtfFont,
    bold: bool,
    text: &str,
    x_right: f32,
    cy: f32,
    size: f32,
    colour: Colour,
    shadow: Option<(Colour, [f32; 2])>,
) -> f32 {
    let w = ttf_measure(font, text, size, 0.0).0;
    draw_ink_centered(list, assets, font, bold, text, [x_right - w * 0.5, cy], size, colour, shadow);
    w
}

/// Translucent "glass" card: the beatmap background stays visible through
/// the body (`alpha` ~0.35..0.55), with a soft drop shadow, a faint white
/// inner rim and an accent border so it reads on both dark and bright art.
#[allow(clippy::too_many_arguments)]
fn draw_glass_card(
    list: &mut DrawList,
    center: [f32; 2],
    size: [f32; 2],
    r: f32,
    s: f32,
    tint: Colour,
    alpha: f32,
    accent: Colour,
    accent_w: f32,
) {
    let half = [size[0] * 0.5, size[1] * 0.5];
    list.edge_shadow_rrect([center[0], center[1] + 6.0 * s], half, r, 22.0 * s, 0.0, Colour::from_hex(0x000000).opacity(0.16));
    list.rounded_rect(center, size, r, tint.opacity(alpha * 0.82), tint.opacity((alpha * 1.15).min(1.0)), Blend::Alpha);
    list.rrect_border(center, half, r, accent_w, 0.0, accent);
    list.rrect_border(
        center,
        [half[0] - accent_w, half[1] - accent_w],
        (r - accent_w).max(0.0),
        1.0 * s,
        0.0,
        Colour::WHITE.opacity(0.10),
    );
}

/// Layered outer halo around a rounded rect (hero emphasis).
fn draw_halo(list: &mut DrawList, center: [f32; 2], size: [f32; 2], r: f32, s: f32, colour: Colour) {
    for (off, a) in [(3.0f32, 0.30f32), (7.0, 0.16), (12.0, 0.08), (18.0, 0.035)] {
        let o = off * s;
        list.rrect_border(
            center,
            [size[0] * 0.5 + o, size[1] * 0.5 + o],
            r + o,
            4.0 * s,
            0.0,
            colour.opacity(a * colour.a),
        );
    }
}

/// Direction of a beatmap difficulty stat change under active mods
/// (`Higher` -> red, `Lower` -> green, `Same` -> neutral white).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StatTrend {
    Same,
    Higher,
    Lower,
}

struct SpecChip {
    label: &'static str,
    display: String,
    width_ref_a: String,
    width_ref_b: String,
    trend: StatTrend,
    /// `0.0..=1.0` roll/color transition progress (`0.0` for unchanged stats).
    progress: f32,
    /// `0.0..=1.0` bell-curve pulse during animation (`0.0` on static posters).
    pulse: f32,
}

fn rate_adjusted_ar(ar: f64, rate: f64) -> f64 {
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let preempt = if ar < 5.0 { 1800.0 - 120.0 * ar } else { 1200.0 - 150.0 * (ar - 5.0) };
    let eff = preempt / r;
    if eff > 1200.0 {
        (1800.0 - eff) / 120.0
    } else {
        5.0 + (1200.0 - eff) / 150.0
    }
}

fn rate_adjusted_od(od: f64, rate: f64) -> f64 {
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let hw300 = (80.0 - 6.0 * od) / r;
    (80.0 - hw300) / 6.0
}

fn clean_f32_stat(v: f32) -> f64 {
    ((v as f64) * 100.0).round() / 100.0
}

fn apply_difficulty_mods_f64(
    cs: f64,
    ar: f64,
    od: f64,
    hp: f64,
    hard_rock: bool,
    easy: bool,
) -> (f64, f64, f64, f64) {
    let (mut cs, mut ar, mut od, mut hp) = (cs, ar, od, hp);
    if hard_rock {
        cs = (cs * 1.3).min(10.0);
        ar = (ar * 1.4).min(10.0);
        od = (od * 1.4).min(10.0);
        hp = (hp * 1.4).min(10.0);
    }
    if easy {
        cs *= 0.5;
        ar *= 0.5;
        od *= 0.5;
        hp *= 0.5;
    }
    (cs, ar, od, hp)
}

fn fmt_one_decimal(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r:.1}")
}

fn resolve_spec_chips(
    spec: &ShowcaseIntro,
    game: &GameData,
    t: f64,
    static_poster: bool,
    anim_start: f64,
) -> Vec<SpecChip> {
    // 1. Resolve one single canonical base (unmodified) value per stat.
    //    External metadata (`spec.*`, e.g. from osu! API) supplies the base
    //    value when present; otherwise we fall back to the parsed `.osu` map.
    let map_base = game.map_base_difficulty;
    let pick_stat = |ovr: Option<f64>, fallback: f32| -> f64 {
        let fb = clean_f32_stat(fallback);
        match ovr {
            Some(v) if v.is_finite() && (v != 0.0 || fb == 0.0) => v,
            _ => fb,
        }
    };
    let base_cs = pick_stat(spec.cs, map_base.cs);
    let base_ar = pick_stat(spec.ar, map_base.ar);
    let base_od = pick_stat(spec.od, map_base.od);
    let base_hp = pick_stat(spec.hp, map_base.hp);
    let base_bpm = spec
        .bpm
        .filter(|v| v.is_finite() && *v > 0.0)
        .or_else(|| game.base_dominant_bpm());
    let base_len = spec
        .length_sec
        .filter(|&l| l > 0)
        .or_else(|| game.base_length_sec());

    // 2. Resolve active mods (explicit `spec.mods` override or replay mods).
    let (hard_rock, easy, mod_rate) = if let Some(list_s) = &spec.mods {
        let (m, _) = mods_from_acronyms(list_s);
        let r = if m.rate.is_finite() && m.rate > 0.0 { m.rate } else { 1.0 };
        (m.hard_rock, m.easy, r)
    } else {
        let r = if game.rate.is_finite() && game.rate > 0.0 { game.rate } else { 1.0 };
        (game.mods.hard_rock, game.mods.easy, r)
    };

    // 3. Apply active mods directly to those SAME base values.
    //    Every trend (Higher/Lower/Same) and roll animation (`base -> eff`)
    //    strictly reflects ONLY the effect of mods on the current base data,
    //    never a cross-source diff between API metadata and `.osu` heuristics.
    let (m_cs, m_ar, m_od, m_hp) =
        apply_difficulty_mods_f64(base_cs, base_ar, base_od, base_hp, hard_rock, easy);
    let (eff_cs, eff_ar, eff_od, eff_hp) = (
        m_cs,
        rate_adjusted_ar(m_ar, mod_rate),
        rate_adjusted_od(m_od, mod_rate),
        m_hp,
    );

    let four = [
        ("CS", base_cs, eff_cs),
        ("AR", base_ar, eff_ar),
        ("OD", base_od, eff_od),
        ("HP", base_hp, eff_hp),
    ];

    let mut chips = Vec::with_capacity(6);
    let mut anim_idx = 0usize;
    let mut roll_anim = |trend: StatTrend| -> (f32, f32) {
        if trend == StatTrend::Same {
            (0.0, 0.0)
        } else if static_poster {
            (1.0, 0.0)
        } else {
            let t0 = anim_start + anim_idx as f64 * 0.075;
            anim_idx += 1;
            let p = value_at(t, t0, t0 + 0.62, 0.0, 1.0, Easing::OutCubic) as f32;
            let pulse = (p * std::f32::consts::PI).sin().max(0.0);
            (p, pulse)
        }
    };

    for (label, b_val, target) in four {
        let delta = target - b_val;
        let trend = if delta > 0.05 {
            StatTrend::Higher
        } else if delta < -0.05 {
            StatTrend::Lower
        } else {
            StatTrend::Same
        };
        let (progress, pulse) = roll_anim(trend);
        let cur = if trend == StatTrend::Same {
            target
        } else {
            b_val + delta * progress as f64
        };
        chips.push(SpecChip {
            label,
            display: fmt_one_decimal(cur),
            width_ref_a: fmt_one_decimal(b_val),
            width_ref_b: fmt_one_decimal(target),
            trend,
            progress,
            pulse,
        });
    }

    if let Some(b_val) = base_bpm {
        let target = b_val * mod_rate;
        let delta = target - b_val;
        let trend = if delta > 0.5 {
            StatTrend::Higher
        } else if delta < -0.5 {
            StatTrend::Lower
        } else {
            StatTrend::Same
        };
        let (progress, pulse) = roll_anim(trend);
        let cur = if trend == StatTrend::Same {
            target
        } else {
            b_val + delta * progress as f64
        };
        chips.push(SpecChip {
            label: "BPM",
            display: format!("{}", cur.round() as i64),
            width_ref_a: format!("{}", b_val.round() as i64),
            width_ref_b: format!("{}", target.round() as i64),
            trend,
            progress,
            pulse,
        });
    }

    if let Some(b_val) = base_len {
        let target = ((b_val as f64) / mod_rate).round().max(0.0) as u32;
        let delta = target as f64 - b_val as f64;
        let trend = if delta > 0.5 {
            StatTrend::Higher
        } else if delta < -0.5 {
            StatTrend::Lower
        } else {
            StatTrend::Same
        };
        let (progress, pulse) = roll_anim(trend);
        let cur = if trend == StatTrend::Same {
            target
        } else {
            (b_val as f64 + delta * progress as f64).round().max(0.0) as u32
        };
        let fmt_len = |secs: u32| format!("{:02}:{:02}", secs / 60, secs % 60);
        chips.push(SpecChip {
            label: "LEN",
            display: fmt_len(cur),
            width_ref_a: fmt_len(b_val),
            width_ref_b: fmt_len(target),
            trend,
            progress,
            pulse,
        });
    }
    chips
}

/// Colors + animation offsets for a beatmap spec chip:
/// higher stat -> vivid red (`#FF6B78`), lower stat -> vivid green (`#6CEFA0`),
/// unchanged -> crisp white.
fn spec_chip_visuals(
    chip: &SpecChip,
    neutral_fill: Colour,
    neutral_border: Colour,
    neutral_val: Colour,
    scale: f32,
) -> (Colour, Colour, Colour, Option<(Colour, [f32; 2])>, f32, f32) {
    let p = chip.progress;
    let pulse = chip.pulse;
    match chip.trend {
        StatTrend::Same => (neutral_fill, neutral_border, neutral_val, None, 0.0, 1.0),
        StatTrend::Higher | StatTrend::Lower => {
            let (text_hi, accent, dir) = if chip.trend == StatTrend::Higher {
                (Colour::from_hex(0xFF6B78), Colour::from_hex(0xFF5464), -1.0f32)
            } else {
                (Colour::from_hex(0x6CEFA0), Colour::from_hex(0x4AE68A), 1.0f32)
            };
            let val_col = Colour::lerp(neutral_val, text_hi, p);
            let border_col = Colour::lerp(neutral_border, accent.opacity(0.58 + 0.34 * pulse), p);
            let fill_col = Colour::lerp(
                neutral_fill,
                Colour::lerp(neutral_fill, accent, 0.24 + 0.14 * pulse).opacity((neutral_fill.a + 0.08 * p + 0.08 * pulse).min(0.95)),
                p,
            );
            let glow = if p > 0.02 {
                Some((accent.opacity(0.42 * p + 0.28 * pulse), [0.0, 1.5 * scale]))
            } else {
                None
            };
            let dy = dir * 2.6 * scale * pulse;
            let sz_mul = 1.0 + 0.13 * pulse;
            (fill_col, border_col, val_col, glow, dy, sz_mul)
        }
    }
}

/// Renders one beatmap spec chip at left edge `x`, center `cy`, returning its width.
#[allow(clippy::too_many_arguments)]
fn draw_spec_chip(
    list: &mut DrawList,
    assets: &Assets,
    chip: &SpecChip,
    x: f32,
    cy: f32,
    chip_h: f32,
    chip_r: f32,
    pad_x: f32,
    kv_gap: f32,
    k_sz: f32,
    v_sz: f32,
    border_w: f32,
    neutral_fill: Colour,
    neutral_border: Colour,
    neutral_val: Colour,
    scale: f32,
    max_right: f32,
) -> Option<f32> {
    let kw = ttf_measure(assets.bold, chip.label, k_sz, 0.0).0;
    let vw_slot = ttf_measure(assets.bold, &chip.width_ref_a, v_sz, 0.0)
        .0
        .max(ttf_measure(assets.bold, &chip.width_ref_b, v_sz, 0.0).0);
    let w = pad_x + kw + kv_gap + vw_slot + pad_x;
    if x + w > max_right {
        return None;
    }
    let (fill_col, border_col, val_col, val_shadow, dy, sz_mul) =
        spec_chip_visuals(chip, neutral_fill, neutral_border, neutral_val, scale);
    let cx = x + w * 0.5;
    list.rounded_rect([cx, cy], [w, chip_h], chip_r, fill_col, fill_col, Blend::Alpha);
    list.rrect_border([cx, cy], [w * 0.5, chip_h * 0.5], chip_r, border_w, 0.0, border_col);
    draw_ink_centered(
        list,
        assets,
        assets.bold,
        true,
        chip.label,
        [x + pad_x + kw * 0.5, cy],
        k_sz,
        Colour::from_hex(0x7ABAF0),
        None,
    );
    draw_ink_centered(
        list,
        assets,
        assets.bold,
        true,
        &chip.display,
        [x + pad_x + kw + kv_gap + vw_slot * 0.5, cy + dy],
        v_sz * sz_mul,
        val_col,
        val_shadow,
    );
    Some(w)
}

/// Full-bleed standalone cover / thumbnail (`--cover-fill`).
///
/// The beatmap background fills the whole frame at full brightness using
/// aspect-preserving cover-fill (never stretched); all information floats on
/// top as translucent glass:
/// * top-center: title / artist floating symmetrically along the central axis
///   over a balanced top scrim;
/// * top-right: subtle Lazer / Stable watermark;
/// * wide aspect (`w/h >= 1.55`, e.g. 16:9): bottom single-row layout — player
///   hero card | taller centered PP hero card (star rating + difficulty + PP +
///   ACC/Combo) | rank + miss/slider-break card;
/// * compact aspect (`w/h < 1.55`, e.g. 4:3): two-tier pyramid layout — PP hero
///   card centered in the middle band above a spacious two-card row (player hero
///   card on the left, rank + miss/slider-break card on the right), eliminating
///   the empty vertical void while keeping the surrounding artwork open;
/// * bottom strip: beatmap specs (CS/AR/OD/HP/BPM/LEN) on the left | 300/100/50/X on the right.
#[allow(clippy::too_many_arguments)]
fn draw_cover_poster(
    spec: &ShowcaseIntro,
    game: &GameData,
    assets: &Assets,
    m: &Mapper,
    list: &mut DrawList,
    elapsed_secs: f64,
    has_bg: bool,
    has_avatar: bool,
) {
    let d = resolve_cover_data(spec, game);
    let sw = m.screen_w;
    let sh = m.screen_h;
    let aspect = sw / sh.max(1.0);
    let compact_aspect = aspect < 1.55;
    let u = sh / 1080.0;
    let margin = 44.0 * u;
    let cw = sw - margin * 2.0;
    let s = if compact_aspect {
        u.min(cw / 1200.0)
    } else {
        u.min(cw / 1480.0)
    };
    let x0 = margin;
    let x1 = sw - margin;

    let dur = spec.duration.max(0.5);
    let st = spec.static_poster;
    let t = if st { dur * 0.5 } else { elapsed_secs.clamp(0.0, dur) };
    let anim = |a: f64, b: f64| -> f32 {
        if st { 1.0 } else { value_at(t, a, b, 0.0, 1.0, Easing::OutCubic) as f32 }
    };
    let slide = |a: f64, b: f64, from: f32| -> f32 {
        if st { 0.0 } else { value_at(t, a, b, from as f64, 0.0, Easing::OutQuint) as f32 }
    };

    // ---- 1. Full-bleed aspect-preserving background at full brightness ----
    let zoom = if st { 1.0 } else { value_at(t, 0.0, dur, 1.0, 1.04, Easing::InOutSine) as f32 };
    let dim_end = if st { 0.0 } else { value_at(t, (dur - 0.55).max(0.0), dur, 0.0, 0.58, Easing::InOutSine) as f32 };
    let bg_gain = 1.0 - dim_end;
    if has_bg && assets.atlas.has(Region::Background) {
        let r = assets.atlas.region_rect(Region::Background);
        let bw = (r.x1 - r.x0).max(1.0);
        let bh = (r.y1 - r.y0).max(1.0);
        let fit = (sw / bw).max(sh / bh) * zoom;
        list.image(
            assets.atlas,
            Region::Background,
            [sw * 0.5, sh * 0.5],
            [bw * fit, bh * fit],
            0.0,
            Colour { r: bg_gain, g: bg_gain, b: bg_gain, a: 1.0 },
            Blend::Alpha,
        );
    } else {
        list.quad_gradient(
            &[[0.0, 0.0], [sw, 0.0], [sw, sh], [0.0, sh]],
            [
                Colour::from_hex(0x1B2440),
                Colour::from_hex(0x2A1B40),
                Colour::from_hex(0x0D1222),
                Colour::from_hex(0x0D1222),
            ],
            Blend::Alpha,
        );
    }

    let exit_a = if st {
        1.0f32
    } else {
        value_at(t, (dur - 0.65).max(0.0), (dur - 0.15).max(0.1), 1.0, 0.0, Easing::InOutSine) as f32
    };
    if exit_a <= 0.002 {
        return;
    }
    let prev_alpha = list.global_alpha;
    let ink = Colour::from_hex(0x060912);
    let cyan = Colour::from_hex(0x66CCFF);
    let shadow_txt = Some((Colour::from_hex(0x000000).opacity(0.85), [0.0, 2.5 * s]));

    // ---- 2. Readability scrims (adaptive to bright art) ----
    let bright = ((spec.bg_luma - 0.30) / 0.45).clamp(0.0, 1.0);
    let bright_bot = ((spec.cover_bottom_luma - 0.30) / 0.45).clamp(0.0, 1.0).max(bright * 0.7);
    list.global_alpha = prev_alpha * exit_a;
    let grad = |list: &mut DrawList, ya: f32, yb: f32, aa: f32, ab: f32| {
        list.quad_gradient(
            &[[0.0, ya], [sw, ya], [sw, yb], [0.0, yb]],
            [ink.opacity(aa), ink.opacity(aa), ink.opacity(ab), ink.opacity(ab)],
            Blend::Alpha,
        );
    };
    let top_a = 0.58 + 0.24 * bright;
    grad(list, 0.0, 120.0 * u, top_a, top_a * 0.52);
    grad(list, 120.0 * u, 250.0 * u, top_a * 0.52, 0.0);
    let bot_a = 0.70 + 0.18 * bright_bot;
    if compact_aspect {
        grad(list, sh * 0.48, sh * 0.76, 0.0, bot_a * 0.48);
        grad(list, sh * 0.76, sh, bot_a * 0.48, bot_a * 0.90);
    } else {
        grad(list, sh * 0.40, sh * 0.66, 0.0, bot_a * 0.55);
        grad(list, sh * 0.66, sh, bot_a * 0.55, bot_a);
    }

    // ---- 3. Top-center: title & artist + Top-right: subtle client watermark ----
    let a_top = anim(0.05, 0.50) * exit_a;
    let top_dy = slide(0.05, 0.55, -24.0 * s);
    if a_top > 0.002 {
        let wm_sz = 48.0 * s;
        let (wm_w, wm_a, wm_b) = ttf_measure(assets.bold, d.mode_text, wm_sz, 0.0);
        let wm_h = (wm_b - wm_a).max(0.0);

        // Centered Title & Artist along the vertical axis matching the PP hero card
        list.global_alpha = prev_alpha * a_top;
        let max_w = (sw - 2.0 * (margin + wm_w + 34.0 * s)).max(sw * 0.52);
        let title_max = if compact_aspect { 72.0 * s } else { 78.0 * s };
        let (title_s, title_sz) = fit_text_ellipsis(assets.bold, d.title, title_max, 38.0 * s, max_w);
        let title_cy = margin + title_sz * 0.48 + top_dy;
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &title_s,
            [sw * 0.5, title_cy],
            title_sz,
            Colour::WHITE,
            Some((Colour::from_hex(0x000000).opacity(0.85), [0.0, 3.5 * s])),
        );
        let artist_max = if compact_aspect { 29.0 * s } else { 31.0 * s };
        let (artist_s, artist_sz) = fit_text_ellipsis(assets.semibold, d.artist, artist_max, 18.0 * s, max_w);
        let artist_cy = title_cy + title_sz * 0.52 + 26.0 * s;
        draw_ink_centered(
            list,
            assets,
            assets.semibold,
            false,
            &artist_s,
            [sw * 0.5, artist_cy],
            artist_sz,
            Colour::from_hex(0xDCEBFF),
            shadow_txt,
        );

        // Top-right subtle client watermark
        list.global_alpha = prev_alpha * a_top * 0.72;
        let wm_col = if d.is_stable { Colour::from_hex(0xFFF2C6) } else { Colour::from_hex(0xFFE0F0) };
        draw_ink_right(
            list,
            assets,
            assets.bold,
            true,
            d.mode_text,
            x1,
            margin + wm_h * 0.5 + top_dy,
            wm_sz,
            wm_col.opacity(0.85),
            Some((Colour::from_hex(0x000000).opacity(0.55), [0.0, 2.5 * s])),
        );
    }

    // ---- 5. Card cluster geometry (wide 1-row vs 4:3 2-tier pyramid) ----
    let gap = 18.0 * s;
    let strip_h = 62.0 * s;
    let strip_y1 = sh - margin;
    let strip_y0 = strip_y1 - strip_h;
    let row_y1 = strip_y0 - gap;
    let card_r = 22.0 * s;
    let glass = Colour::from_hex(0x0B1220);
    let glass_a = 0.42 + 0.12 * bright_bot;

    let (player_rect, pp_rect, rank_rect) = if compact_aspect {
        let row2_h = 204.0 * s;
        let row2_y0 = row_y1 - row2_h;
        let player_w = (cw - gap) * 0.59;
        let rank_w = cw - gap - player_w;
        let pp_w = (cw * 0.54).clamp(540.0 * s, 740.0 * s);
        let pp_h = 346.0 * s;
        let tier_gap = 22.0 * s;
        let pp_y0 = row2_y0 - tier_gap - pp_h;
        (
            [x0, row2_y0, player_w, row2_h],
            [sw * 0.5 - pp_w * 0.5, pp_y0, pp_w, pp_h],
            [x0 + player_w + gap, row2_y0, rank_w, row2_h],
        )
    } else {
        let side_h = 292.0 * s;
        let center_h = 378.0 * s;
        let center_w = (cw * 0.37).max(420.0 * s);
        let side_w = (cw - center_w - gap * 2.0) * 0.5;
        (
            [x0, row_y1 - side_h, side_w, side_h],
            [sw * 0.5 - center_w * 0.5, row_y1 - center_h, center_w, center_h],
            [x1 - side_w, row_y1 - side_h, side_w, side_h],
        )
    };

    // 5A. Player hero card
    let a_l = anim(0.22, 0.62) * exit_a;
    let l_dx = slide(0.22, 0.72, -40.0 * s);
    if a_l > 0.002 {
        list.global_alpha = prev_alpha * a_l;
        let lx0 = player_rect[0] + l_dx;
        let ly0 = player_rect[1];
        let pw = player_rect[2];
        let ph = player_rect[3];
        let lcx = lx0 + pw * 0.5;
        draw_glass_card(list, [lcx, ly0 + ph * 0.5], [pw, ph], card_r, s, glass, glass_a, cyan.opacity(0.55), 1.6 * s);

        // Pop-out avatar with glowing gradient ring
        let (av, av_x0, av_y0) = if compact_aspect {
            let av = (216.0 * s).min(pw * 0.32);
            (av, lx0 + 22.0 * s, ly0 + ph - 16.0 * s - av)
        } else {
            let av = (244.0 * s).min(pw * 0.44);
            (av, lx0 + 26.0 * s, ly0 - 58.0 * s)
        };
        let av_c = [av_x0 + av * 0.5, av_y0 + av * 0.5];
        list.glow(av_c, av * 0.95, cyan.opacity(0.22));
        list.edge_shadow_rrect([av_c[0], av_c[1] + 6.0 * s], [av * 0.5 + 6.0 * s, av * 0.5 + 6.0 * s], av * 0.27, 18.0 * s, 0.0, Colour::from_hex(0x000000).opacity(0.35));
        let ring = av + 12.0 * s;
        list.rounded_rect(av_c, [ring, ring], ring * 0.27, Colour::from_hex(0x8FE0FF), Colour::from_hex(0xB58CFF), Blend::Alpha);
        let inner = av + 4.0 * s;
        list.rounded_rect(av_c, [inner, inner], inner * 0.26, ink, ink, Blend::Alpha);
        if has_avatar && assets.atlas.has(Region::Avatar) {
            list.image(assets.atlas, Region::Avatar, av_c, [av, av], 0.0, Colour::WHITE, Blend::Alpha);
        } else {
            list.rounded_rect(av_c, [av, av], av * 0.25, Colour::from_hex(0x3A455A), Colour::from_hex(0x232B3A), Blend::Alpha);
            let ch = d.player_name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
            draw_ink_centered(list, assets, assets.bold, true, &ch, av_c, av * 0.45, Colour::WHITE, None);
        }

        // Name block to the right of the avatar
        let tx = av_x0 + av + 26.0 * s;
        let mods_x_right = lx0 + pw - 26.0 * s;
        let max_name_w = (mods_x_right - tx).max(60.0 * s);
        let (lbl_y, name_y, name_max_sz, date_y) = if compact_aspect {
            (ly0 + 30.0 * s, ly0 + 76.0 * s, 56.0 * s, ly0 + 116.0 * s)
        } else {
            (ly0 + 40.0 * s, ly0 + 96.0 * s, 64.0 * s, ly0 + 148.0 * s)
        };
        draw_ink_left(list, assets, assets.bold, true, "PLAYER", tx, lbl_y, 16.5 * s, cyan, None);
        let (name_s, name_sz) = fit_text_ellipsis(assets.bold, d.player_name, name_max_sz, 24.0 * s, max_name_w);
        draw_ink_left(
            list,
            assets,
            assets.bold,
            true,
            &name_s,
            tx - 2.0 * s,
            name_y,
            name_sz,
            Colour::WHITE,
            Some((cyan.opacity(0.55), [0.0, 3.0 * s])),
        );
        if !d.played_at.is_empty() {
            let (dt_s, dt_sz) = fit_text_ellipsis(assets.semibold, d.played_at, 18.5 * s, 13.0 * s, max_name_w);
            draw_ink_left(list, assets, assets.semibold, false, &dt_s, tx, date_y, dt_sz, Colour::from_hex(0xB8CCE6), None);
        }

        // Mods row: right-aligned inside the player card.
        let n = d.mod_chips.len().min(7);
        let chip_gap = 8.0 * s;
        let col_w = (mods_x_right - tx).max(60.0 * s);
        let pref_side = if compact_aspect { 56.0 * s } else { 62.0 * s };
        let in_col = compact_aspect
            || n == 0
            || (n as f32 * pref_side + (n.saturating_sub(1)) as f32 * chip_gap) <= col_w;
        let (mods_cy, tray_w) = if compact_aspect {
            (ly0 + ph - 46.0 * s, col_w)
        } else if in_col {
            (ly0 + 230.0 * s, col_w)
        } else {
            (ly0 + (av_y0 + av - ly0 + ph) * 0.5, pw - 52.0 * s)
        };
        if d.mod_chips.is_empty() {
            let nm_h = if compact_aspect { 40.0 * s } else { 44.0 * s };
            let nm_w = 144.0 * s;
            let nm_cx = mods_x_right - nm_w * 0.5;
            list.rounded_rect([nm_cx, mods_cy], [nm_w, nm_h], nm_h * 0.5, ink.opacity(0.45), ink.opacity(0.45), Blend::Alpha);
            list.rrect_border([nm_cx, mods_cy], [nm_w * 0.5, nm_h * 0.5], nm_h * 0.5, 1.2 * s, 0.0, Colour::WHITE.opacity(0.25));
            draw_ink_centered(list, assets, assets.bold, true, "NO MOD", [nm_cx, mods_cy], 17.5 * s, Colour::from_hex(0xC8DAF0), None);
        } else {
            let side = pref_side.min((tray_w - (n.saturating_sub(1)) as f32 * chip_gap) / n.max(1) as f32);
            let icons_w = n as f32 * side + (n.saturating_sub(1)) as f32 * chip_gap;
            let mut mx = mods_x_right - icons_w + side * 0.5;
            for chip in d.mod_chips.iter().take(n) {
                draw_mod_icon(list, assets, [mx, mods_cy], ModIconFit::Box { side, scale: 1.0 }, chip);
                mx += side + chip_gap;
            }
        }
    }

    // 5B. PP hero card (centered centerpiece, haloed)
    let a_c = anim(0.12, 0.52) * exit_a;
    let c_dy = slide(0.12, 0.62, 30.0 * s);
    if a_c > 0.002 {
        list.global_alpha = prev_alpha * a_c;
        let center_w = pp_rect[2];
        let center_h = pp_rect[3];
        let cx_mid = pp_rect[0] + center_w * 0.5;
        let cy0 = pp_rect[1] + c_dy;
        let ccy = cy0 + center_h * 0.5;
        let ky = center_h / (378.0 * s);
        let kf = ky.powf(0.5);
        let r = card_r + 4.0 * s;
        draw_halo(list, [cx_mid, ccy], [center_w, center_h], r, s, cyan.opacity(0.9));
        draw_glass_card(list, [cx_mid, ccy], [center_w, center_h], r, s, Colour::from_hex(0x0C1A30), glass_a + 0.08, cyan.opacity(0.95), 2.4 * s);

        // Centered Star Rating pill + [Difficulty] at top of PP hero card
        let stars = if d.stars.is_finite() { d.stars } else { 0.0 };
        let pill_col = star_colour(stars);
        let pill_txt = star_text_colour(stars);
        let pill_h = 40.0 * kf * s;
        let pill_cy = cy0 + 38.0 * ky * s;
        let sr_str = if d.stars.is_finite() { format!("{:.2}", d.stars) } else { "-".into() };
        let sr_sz = 25.0 * kf * s;
        let sr_w = ttf_measure(assets.bold, &sr_str, sr_sz, 0.0).0;
        let star_r = 10.0 * kf * s;
        let sr_gap = 7.0 * s;
        let inner_w = star_r * 2.0 + sr_gap + sr_w;
        let pill_w = (inner_w + 38.0 * s).max(134.0 * kf * s);
        list.rounded_rect([cx_mid, pill_cy], [pill_w, pill_h], pill_h * 0.5, pill_col, pill_col, Blend::Alpha);
        let sr_start = cx_mid - inner_w * 0.5;
        draw_star(list, [sr_start + star_r, pill_cy], star_r, pill_txt);
        draw_ink_left(list, assets, assets.bold, true, &sr_str, sr_start + star_r * 2.0 + sr_gap, pill_cy, sr_sz, pill_txt, None);

        let diff_raw = format!("[{}]", d.version);
        let (diff_s, diff_sz) = fit_text_ellipsis(assets.bold, &diff_raw, 28.0 * kf * s, 17.0 * s, center_w - 44.0 * s);
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &diff_s,
            [cx_mid, cy0 + 82.0 * ky * s],
            diff_sz,
            Colour::WHITE,
            Some((pill_col.opacity(0.85), [0.0, 2.0 * s])),
        );
        list.rounded_rect([cx_mid, cy0 + 106.0 * ky * s], [center_w - 56.0 * s, 1.2 * s], 0.0, cyan.opacity(0.28), cyan.opacity(0.28), Blend::Alpha);

        let pp_now = if !d.pp.is_finite() {
            0.0
        } else if st {
            d.pp
        } else {
            value_at(t, 0.22, 0.95, 0.0, d.pp, Easing::OutCubic)
        };
        let pp_str = if d.pp.is_finite() { format!("{}", pp_now.round() as i64) } else { "-".into() };
        let unit_sz = 48.0 * kf * s;
        let u_w = ttf_measure(assets.bold, "pp", unit_sz, 0.0).0;
        let (pp_fit, pp_sz) = fit_text_ellipsis(assets.bold, &pp_str, 136.0 * kf * s, 72.0 * s, center_w - 60.0 * s - u_w);
        let pp_w = ttf_measure(assets.bold, &pp_fit, pp_sz, 0.0).0;
        let unit_gap = 10.0 * s;
        let pp_x = cx_mid - (pp_w + unit_gap + u_w) * 0.5;
        let pp_cy = cy0 + 178.0 * ky * s;
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &pp_fit,
            [pp_x + pp_w * 0.5, pp_cy],
            pp_sz,
            Colour::WHITE,
            Some((cyan.opacity(0.60), [0.0, 4.0 * s])),
        );
        let (_, pa, pb) = ttf_measure(assets.bold, &pp_fit, pp_sz, 0.0);
        let (_, ua, ub) = ttf_measure(assets.bold, "pp", unit_sz, 0.0);
        let pp_base = pp_cy + (pb - pa) * 0.5;
        let unit_cy = pp_base - (ub - ua) * 0.5;
        draw_ink_centered(list, assets, assets.bold, true, "pp", [pp_x + pp_w + unit_gap + u_w * 0.5, unit_cy], unit_sz, cyan, None);

        let is_fc = d.misses == 0 && d.slider_breaks == 0;
        let sub_cy = cy0 + 252.0 * ky * s;
        if is_fc {
            draw_ink_centered(list, assets, assets.bold, true, "FULL COMBO", [cx_mid, sub_cy], 20.0 * kf * s, Colour::from_hex(0x86F4C4), None);
        } else if let Some(fc) = d.fc_pp {
            let fc_s = format!("IF FC  {} pp", fc.round() as i64);
            draw_ink_centered(list, assets, assets.bold, true, &fc_s, [cx_mid, sub_cy], 20.0 * kf * s, Colour::from_hex(0xB0DEFF), None);
        }

        // ACC | COMBO
        let div_y = cy0 + 278.0 * ky * s;
        list.rounded_rect([cx_mid, div_y], [center_w - 56.0 * s, 1.2 * s], 0.0, cyan.opacity(0.30), cyan.opacity(0.30), Blend::Alpha);
        let lab_y = cy0 + 304.0 * ky * s;
        let val_y = cy0 + 340.0 * ky * s;
        let acc_cx = cx_mid - center_w * 0.25;
        let cmb_cx = cx_mid + center_w * 0.25;
        list.rounded_rect([cx_mid, (lab_y + val_y) * 0.5], [1.2 * s, 56.0 * ky * s], 0.0, cyan.opacity(0.30), cyan.opacity(0.30), Blend::Alpha);
        draw_ink_centered(list, assets, assets.bold, true, "ACCURACY", [acc_cx, lab_y], 15.0 * s, Colour::from_hex(0x8ACCF8), None);
        draw_ink_centered(list, assets, assets.bold, true, &format!("{:.2}%", d.acc_pct), [acc_cx, val_y], 38.0 * kf * s, Colour::WHITE, None);
        draw_ink_centered(list, assets, assets.bold, true, "COMBO", [cmb_cx, lab_y], 15.0 * s, Colour::from_hex(0x8ACCF8), None);
        let cmb_s = if d.map_max_combo > 0 {
            format!("{}/{}x", fmt_thousands(d.max_combo), fmt_thousands(d.map_max_combo))
        } else {
            format!("{}x", fmt_thousands(d.max_combo))
        };
        let (cmb_fit, cmb_sz) = fit_text_ellipsis(assets.bold, &cmb_s, 38.0 * kf * s, 22.0 * s, center_w * 0.46);
        draw_ink_centered(list, assets, assets.bold, true, &cmb_fit, [cmb_cx, val_y], cmb_sz, Colour::WHITE, None);
    }

    // 5C. Rank + miss / slider-break card
    let a_r = anim(0.28, 0.68) * exit_a;
    let r_dx = slide(0.28, 0.78, 40.0 * s);
    if a_r > 0.002 {
        list.global_alpha = prev_alpha * a_r;
        let rx0 = rank_rect[0] + r_dx;
        let ry0 = rank_rect[1];
        let rw = rank_rect[2];
        let rh = rank_rect[3];
        let rcy = ry0 + rh * 0.5;
        let rk = (rh / (292.0 * s)).clamp(0.68, 1.0);
        let rkf = rk.powf(0.55);
        let rank_col = d.rank.colour();
        let rank_letter = d.rank.letter();
        let rank_text_col = match d.rank {
            Rank::XH | Rank::SH => Colour::from_hex(0xE2F6FF),
            Rank::X | Rank::S => Colour::from_hex(0xFFE7A8),
            _ => rank_col,
        };
        draw_glass_card(
            list,
            [rx0 + rw * 0.5, rcy],
            [rw, rh],
            card_r,
            s,
            Colour::lerp(glass, rank_col, 0.18),
            glass_a,
            rank_col.opacity(0.85),
            1.6 * s,
        );
        let is_fc = d.misses == 0 && d.slider_breaks == 0;
        let rank_cx = if is_fc { rx0 + rw * 0.5 } else { rx0 + rw * 0.29 };
        let rank_sz = if is_fc {
            if rank_letter.len() > 1 { 128.0 } else { 160.0 }
        } else if rank_letter.len() > 1 {
            86.0
        } else {
            118.0
        } * rkf * s;
        let lbl_y = ry0 + 36.0 * rk.sqrt() * s;
        let rank_cy = ry0 + rh * 0.57;
        draw_ink_centered(list, assets, assets.bold, true, "RANK", [rank_cx, lbl_y], 16.5 * s, rank_text_col.opacity(0.92), None);
        list.glow([rank_cx, rank_cy], rank_sz * 0.95, rank_col.opacity(0.28));
        draw_ink_centered(
            list,
            assets,
            assets.venera,
            true,
            rank_letter,
            [rank_cx, rank_cy],
            rank_sz,
            rank_text_col,
            Some((rank_col.opacity(0.70), [0.0, 4.0 * s])),
        );
        if !is_fc {
            let mx_c = rx0 + rw * 0.75;
            list.rounded_rect([rx0 + rw * 0.54, rcy], [1.2 * s, rh - 52.0 * rk * s], 0.0, Colour::WHITE.opacity(0.16), Colour::WHITE.opacity(0.16), Blend::Alpha);
            let (label, value, col, glow_c, foot, foot_col) = if d.misses > 0 {
                (
                    "MISS",
                    d.misses,
                    Colour::from_hex(0xFF6670),
                    Colour::from_hex(0xFF142D),
                    if d.slider_breaks > 0 { format!("{} SB", d.slider_breaks) } else { String::new() },
                    Colour::from_hex(0xFFB84D),
                )
            } else {
                (
                    "SLIDER BREAK",
                    d.slider_breaks,
                    Colour::from_hex(0xFFBC48),
                    Colour::from_hex(0xD26E0A),
                    "0 MISS".to_string(),
                    Colour::from_hex(0x92EEB0),
                )
            };
            let max_lab_w = rw * 0.42;
            let (lab_s, lab_sz) = fit_text_ellipsis(assets.bold, label, 16.5 * s, 11.0 * s, max_lab_w);
            draw_ink_centered(list, assets, assets.bold, true, &lab_s, [mx_c, lbl_y], lab_sz, Colour::lerp(col, Colour::WHITE, 0.35), None);
            draw_ink_centered(
                list,
                assets,
                assets.bold,
                true,
                &value.to_string(),
                [mx_c, ry0 + rh * 0.52],
                96.0 * rkf * s,
                col,
                Some((glow_c.opacity(0.60), [0.0, 4.0 * s])),
            );
            if !foot.is_empty() {
                draw_ink_centered(list, assets, assets.bold, true, &foot, [mx_c, ry0 + rh - 34.0 * rk.sqrt() * s], 24.0 * rkf * s, foot_col, Some((Colour::from_hex(0x000000).opacity(0.6), [0.0, 2.0 * s])));
            }
        }
    }

    // 5D. Bottom info strip: beatmap specs (left) | hit counts (right)
    let a_s = anim(0.40, 0.85) * exit_a;
    let s_dy = slide(0.40, 0.90, 16.0 * s);
    if a_s > 0.002 {
        list.global_alpha = prev_alpha * a_s;
        let scy = strip_y0 + strip_h * 0.5 + s_dy;
        draw_glass_card(list, [sw * 0.5, scy], [cw, strip_h], strip_h * 0.5, s, glass, glass_a, Colour::WHITE.opacity(0.18), 1.2 * s);

        // Hit counts (right)
        let hits = [
            ("300", d.count_300, Colour::from_hex(0x66CCFF)),
            ("100", d.count_100, Colour::from_hex(0xB3D944)),
            ("50", d.count_50, Colour::from_hex(0xFFCC22)),
            ("X", d.misses, Colour::from_hex(0xFF6670)),
        ];
        let mut rx = x1 - 28.0 * s;
        for (lab, n, col) in hits.iter().rev() {
            let vw = draw_ink_right(list, assets, assets.bold, true, &n.to_string(), rx, scy, 22.0 * s, Colour::WHITE, None);
            rx -= vw + 7.0 * s;
            let lw = draw_ink_right(list, assets, assets.bold, true, lab, rx, scy, 17.0 * s, *col, None);
            rx -= lw + 22.0 * s;
        }

        // Beatmap specs chips (left; red = increased, green = decreased, animated roll)
        let chips = resolve_spec_chips(spec, game, t, st, 0.78);
        let k_sz = 15.0 * s;
        let v_sz = 19.0 * s;
        let chip_h = 38.0 * s;
        let chip_r = chip_h * 0.5;
        let mut cx = x0 + 14.0 * s;
        let right_bound = rx - 10.0 * s;
        for chip in &chips {
            let Some(w) = draw_spec_chip(
                list,
                assets,
                chip,
                cx,
                scy,
                chip_h,
                chip_r,
                15.0 * s,
                7.0 * s,
                k_sz,
                v_sz,
                1.15 * s,
                Colour::WHITE.opacity(0.10),
                Colour::WHITE.opacity(0.14),
                Colour::WHITE,
                s,
                right_bound,
            ) else {
                break;
            };
            cx += w + 8.0 * s;
        }
    }

    list.global_alpha = prev_alpha;
}

/// Renders one frame of the Showcase Intro at `elapsed_secs` (`0.0..=spec.duration`).
pub fn draw_intro(
    spec: &ShowcaseIntro,
    game: &GameData,
    assets: &Assets,
    m: &Mapper,
    list: &mut DrawList,
    elapsed_secs: f64,
    has_bg: bool,
    has_avatar: bool,
) {
    if spec.cover_fill {
        draw_cover_poster(spec, game, assets, m, list, elapsed_secs, has_bg, has_avatar);
        return;
    }
    let v = m.virt;
    let dur = spec.duration.max(0.5);
    let t = if spec.static_poster { dur * 0.5 } else { elapsed_secs.clamp(0.0, dur) };

    // --- 1. Full-screen crisp beatmap background (with gentle Ken-Burns zoom + end dim) ---
    let zoom = if spec.static_poster {
        1.0
    } else {
        value_at(t, 0.0, dur, 1.0, 1.04, Easing::InOutSine) as f32
    };
    let base_bg_gain = if spec.bg_luma > 0.65 { 0.85 } else { 0.76 };
    let dim_end = if spec.static_poster {
        0.0
    } else {
        value_at(t, (dur - 0.55).max(0.0), dur, 0.0, 0.58, Easing::InOutSine) as f32
    };
    let bg_gain = base_bg_gain * (1.0 - dim_end);
    if has_bg {
        list.image(
            assets.atlas,
            Region::Background,
            [m.screen_w * 0.5, m.screen_h * 0.5],
            [m.screen_w * zoom, m.screen_h * zoom],
            0.0,
            Colour { r: bg_gain, g: bg_gain, b: bg_gain, a: 1.0 },
            Blend::Alpha,
        );
    } else {
        list.rounded_rect(
            [m.screen_w * 0.5, m.screen_h * 0.5],
            [m.screen_w, m.screen_h],
            0.0,
            Colour::from_hex(0x10141F),
            Colour::from_hex(0x10141F),
            Blend::Alpha,
        );
    }

    // Whole-group uniform fade-out (no exit collapse/scale animation)
    let exit_a = if spec.static_poster {
        1.0f32
    } else {
        value_at(t, (dur - 0.65).max(0.0), (dur - 0.15).max(0.1), 1.0, 0.0, Easing::InOutSine) as f32
    };
    if exit_a <= 0.002 {
        return;
    }

    // Resolve data (external overrides -> GameData fallbacks)
    let player_name = spec
        .player_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(if game.player.is_empty() { "Player" } else { game.player.as_str() });
    let title = spec
        .title
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(game.map_meta.title.as_str());
    let artist = spec
        .artist
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(game.map_meta.artist.as_str());
    let version = spec
        .version
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(game.map_meta.version.as_str());
    let creator = spec
        .creator
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(game.map_meta.creator.as_str());
    let stars = spec.stars.unwrap_or(game.stars);
    let stars_safe = if stars.is_finite() { stars } else { 0.0 };

    let target_pp = spec.pp.unwrap_or(game.pp);
    let fc_pp = spec.fc_pp.or(if game.pp_max.is_finite() { Some(game.pp_max) } else { None });
    let acc_pct = match spec.accuracy {
        Some(a) if a <= 1.0 => a * 100.0,
        Some(a) => a,
        None => game.final_accuracy * 100.0,
    };
    let max_combo = spec.max_combo.unwrap_or(game.final_max_combo);
    let map_max_combo = spec.map_max_combo.unwrap_or(game.max_combo_achievable);
    let count_300 = spec.count_300.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Great));
    let count_100 = spec.count_100.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Ok));
    let count_50 = spec.count_50.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Meh));
    let misses = spec.misses.unwrap_or_else(|| stat_count(&game.final_statistics, HitResult::Miss));
    let slider_breaks = spec
        .slider_breaks
        .unwrap_or_else(|| game.slider_breaks_at(f64::INFINITY) as i32);

    let mod_chips: Vec<ModChip> = match &spec.mods {
        Some(list_s) => {
            let (m, lm) = mods_from_acronyms(list_s);
            active_mods_full(&m, &lm)
        }
        None => active_mods_full(&game.mods, &game.lazer_mods),
    };
    let silver = mod_chips.iter().any(|c| matches!(c.acronym, "HD" | "FL"));
    let client_label = spec
        .client_mode
        .as_deref()
        .unwrap_or(if game.classic { "STABLE" } else { "LAZER" });
    let is_stable = client_label.eq_ignore_ascii_case("STABLE");
    let rank = spec.rank.unwrap_or_else(|| {
        if is_stable {
            Rank::from_stable_score(
                count_300 as i64,
                count_100 as i64,
                count_50 as i64,
                misses as i64,
                silver,
            )
        } else {
            Rank::from_score((acc_pct / 100.0).clamp(0.0, 1.0), misses as i64, silver)
        }
    });
    let mode_text = if is_stable {
        "Stable"
    } else if client_label.eq_ignore_ascii_case("LAZER") {
        "Lazer"
    } else {
        client_label
    };

    let status_str = spec.status.as_deref().unwrap_or("RANKED");
    let map_id_str = spec.beatmap_id.map(|id| format!("  ·  #{id}")).unwrap_or_default();
    let played_str = spec.played_at.as_deref().unwrap_or("");

    // Virtual 1024x768 safe bounds: cluster_w = 820*v (fits both 16:9 and 4:3 with 102v margins!)
    let mid_x = m.screen_w * 0.5;
    let cluster_w = 820.0 * v;
    let cx0 = mid_x - cluster_w * 0.5;
    let cx1 = cx0 + cluster_w;
    let top_y = 160.0 * v;

    let prev_alpha = list.global_alpha;

    // =========================================================================
    // STAGE 1: FULL-BLEED HORIZONTAL COVER STRIP + FLOATING CENTERED TITLE
    // =========================================================================
    let head_h = 148.0 * v;
    let head_y0 = top_y;
    let head_y1 = head_y0 + head_h;
    let h_a = if spec.static_poster {
        1.0f32
    } else {
        value_at(t, 0.04, 0.42, 0.0, 1.0, Easing::OutCubic) as f32
    } * exit_a;
    let h_dy = if spec.static_poster {
        0.0f32
    } else {
        value_at(t, 0.04, 0.48, -26.0 * v as f64, 0.0, Easing::OutQuint) as f32
    };

    if h_a > 0.002 {
        list.global_alpha = prev_alpha * h_a;
        let hy_c = head_y0 + head_h * 0.5 + h_dy;
        draw_card_frame(
            list,
            mid_x,
            hy_c,
            cluster_w,
            head_h,
            14.0 * v,
            v,
            Colour::from_hex(0x0E131F).opacity(0.95),
            Colour::from_hex(0x0A0E18).opacity(0.95),
            Colour::WHITE.opacity(0.45),
            1.4 * v,
        );
        // Full-bleed horizontal cover strip image
        let cover_region = if assets.atlas.has(Region::IntroCover) {
            Region::IntroCover
        } else {
            Region::Background
        };
        if assets.atlas.has(cover_region) {
            list.image(
                assets.atlas,
                cover_region,
                [mid_x, hy_c],
                [cluster_w, head_h],
                0.0,
                Colour::WHITE,
                Blend::Alpha,
            );
        }
        // Adaptive bottom scrim for title readability (ramps up on bright/white covers)
        let scrim_t = ((spec.cover_bottom_luma - 0.35) / 0.55).clamp(0.0, 1.0);
        let scrim_max_a = 0.60 + 0.28 * scrim_t;
        let scrim_h = (78.0 * v).min(head_h * 0.65);
        let sy0 = head_y1 + h_dy - scrim_h;
        let sy1 = head_y1 + h_dy;
        list.quad_gradient(
            &[[cx0, sy0], [cx1, sy0], [cx1, sy1], [cx0, sy1]],
            [
                Colour::from_hex(0x080C16).opacity(0.0),
                Colour::from_hex(0x080C16).opacity(0.0),
                Colour::from_hex(0x080C16).opacity(scrim_max_a),
                Colour::from_hex(0x080C16).opacity(scrim_max_a),
            ],
            Blend::Alpha,
        );
        // Large semi-transparent render-mode watermark in bottom-right of cover strip
        let wm_sz = 44.0 * v;
        let (wm_w, wm_top, wm_bot) = ttf_measure(assets.bold, mode_text, wm_sz, 0.0);
        let wm_h = (wm_bot - wm_top).max(0.0);
        let wm_pos = [cx1 - 18.0 * v - wm_w * 0.5, sy1 - 10.0 * v - wm_h * 0.5];
        let wm_col = if is_stable {
            Colour::from_hex(0xFFF2C6).opacity(0.34)
        } else {
            Colour::from_hex(0xFFE0F0).opacity(0.34)
        };
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            mode_text,
            wm_pos,
            wm_sz,
            wm_col,
            Some((Colour::from_hex(0x000000).opacity(0.25), [0.0, 1.5 * v])),
        );
        // Centered Title & Artist floating cleanly near bottom of cover strip
        let (title_s, title_sz) = fit_text_ellipsis(assets.bold, title, 31.0 * v, 19.0 * v, cluster_w - 48.0 * v);
        let (artist_s, artist_sz) =
            fit_text_ellipsis(assets.semibold, artist, 13.0 * v, 10.0 * v, cluster_w - 64.0 * v);
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &title_s,
            [mid_x, sy1 - 36.0 * v],
            title_sz,
            Colour::WHITE,
            Some((Colour::from_hex(0x000000).opacity(0.92), [0.0, 2.0 * v])),
        );
        draw_ink_centered(
            list,
            assets,
            assets.semibold,
            false,
            &artist_s,
            [mid_x, sy1 - 14.0 * v],
            artist_sz,
            Colour::from_hex(0xD0E6FF).opacity(0.96),
            Some((Colour::from_hex(0x000000).opacity(0.88), [0.0, 1.5 * v])),
        );
    }

    // =========================================================================
    // STAGE 2: HERO CORE ROW (Left: Player+Mods | Center: Star+Diff+PP+ACC+Combo | Right: Miss/SB+Rank)
    // =========================================================================
    let row2_y0 = head_y1 + 10.0 * v;
    let row2_h = 186.0 * v;
    let gap = 11.0 * v;
    let left_w = 232.0 * v;
    let center_w = 350.0 * v;
    let right_w = cluster_w - left_w - center_w - gap * 2.0; // 216*v

    let lx0 = cx0;
    let px0 = lx0 + left_w + gap;
    let px1 = px0 + center_w;
    let rx0 = px1 + gap;

    // --- 2A. LEFT CARD: PLAYER AVATAR + NAME + MODS (or NO MOD) ---
    let l_a = if spec.static_poster {
        1.0f32
    } else {
        value_at(t, 0.26, 0.62, 0.0, 1.0, Easing::OutCubic) as f32
    } * exit_a;
    let l_dx = if spec.static_poster {
        0.0f32
    } else {
        value_at(t, 0.26, 0.72, 34.0 * v as f64, 0.0, Easing::OutQuint) as f32
    };

    if l_a > 0.002 {
        list.global_alpha = prev_alpha * l_a;
        let lcx = lx0 + left_w * 0.5 + l_dx;
        let lcy = row2_y0 + row2_h * 0.5;
        draw_card_frame(
            list,
            lcx,
            lcy,
            left_w,
            row2_h,
            16.0 * v,
            v,
            Colour::from_hex(0x0C121E).opacity(0.91),
            Colour::from_hex(0x0A101B).opacity(0.93),
            Colour::from_hex(0x66CCFF).opacity(0.55),
            1.5 * v,
        );

        let no_mods = mod_chips.is_empty();
        let av_s = (if no_mods { 82.0 } else { 76.0 }) * v;
        let av_x0 = lx0 + l_dx + if no_mods { 16.0 * v } else { 14.0 * v };
        let av_y0 = row2_y0 + (if no_mods { 26.0 } else { 18.0 }) * v;
        let av_c = [av_x0 + av_s * 0.5, av_y0 + av_s * 0.5];

        list.rounded_rect(
            av_c,
            [av_s + 3.5 * v, av_s + 3.5 * v],
            av_s * 0.27,
            Colour::from_hex(0x66CCFF).opacity(0.85),
            Colour::from_hex(0x66CCFF).opacity(0.85),
            Blend::Alpha,
        );
        if has_avatar && assets.atlas.has(Region::Avatar) {
            list.image(assets.atlas, Region::Avatar, av_c, [av_s, av_s], 0.0, Colour::WHITE, Blend::Alpha);
        } else {
            list.rounded_rect(
                av_c,
                [av_s, av_s],
                av_s * 0.25,
                Colour::from_hex(0x3A455A),
                Colour::from_hex(0x232B3A),
                Blend::Alpha,
            );
            let ch = player_name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".into());
            draw_ink_centered(list, assets, assets.bold, true, &ch, av_c, 34.0 * v, Colour::WHITE, None);
        }

        let ptx = av_x0 + av_s + 12.0 * v;
        let max_name_w = (lx0 + l_dx + left_w) - ptx - 12.0 * v;
        let (p_name_s, p_name_sz) = fit_text_ellipsis(assets.bold, player_name, 23.0 * v, 14.0 * v, max_name_w);
        let p_lbl_sz = 9.5 * v;
        let p_lbl_w = ttf_measure(assets.bold, "PLAYER", p_lbl_sz, 0.0).0;
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            "PLAYER",
            [ptx + p_lbl_w * 0.5, av_y0 + av_s * 0.21],
            p_lbl_sz,
            Colour::from_hex(0x66CCFF).opacity(0.92),
            None,
        );
        let p_name_w = ttf_measure(assets.bold, &p_name_s, p_name_sz, 0.0).0;
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &p_name_s,
            [ptx + p_name_w * 0.5, av_y0 + av_s * 0.50],
            p_name_sz,
            Colour::WHITE,
            Some((Colour::from_hex(0x000000).opacity(0.75), [0.0, 2.0 * v])),
        );
        if !played_str.is_empty() {
            let (dt_s, dt_sz) = fit_text_ellipsis(assets.semibold, played_str, 11.5 * v, 9.0 * v, max_name_w);
            let dt_w = ttf_measure(assets.semibold, &dt_s, dt_sz, 0.0).0;
            draw_ink_centered(
                list,
                assets,
                assets.semibold,
                false,
                &dt_s,
                [ptx + dt_w * 0.5, av_y0 + av_s * 0.81],
                dt_sz,
                Colour::from_hex(0xA8C2E2).opacity(0.88),
                None,
            );
        }

        if no_mods {
            let nm_y = row2_y0 + 145.0 * v;
            let nm_w = left_w - 32.0 * v;
            let nm_h = 30.0 * v;
            list.rounded_rect(
                [lcx, nm_y],
                [nm_w + 2.0 * v, nm_h + 2.0 * v],
                nm_h * 0.5 + 1.0 * v,
                Colour::from_hex(0x94B2DA).opacity(0.28),
                Colour::from_hex(0x94B2DA).opacity(0.28),
                Blend::Alpha,
            );
            list.rounded_rect(
                [lcx, nm_y],
                [nm_w, nm_h],
                nm_h * 0.5,
                Colour::from_hex(0x162032).opacity(0.88),
                Colour::from_hex(0x121B2B).opacity(0.88),
                Blend::Alpha,
            );
            draw_ink_centered(
                list,
                assets,
                assets.bold,
                true,
                "NO MOD",
                [lcx, nm_y],
                11.5 * v,
                Colour::from_hex(0xB8D0EC).opacity(0.88),
                None,
            );
        } else {
            let tray_y = row2_y0 + 143.0 * v;
            let tray_w = left_w - 26.0 * v;
            let tray_h = 60.0 * v;
            list.rounded_rect(
                [lcx, tray_y],
                [tray_w, tray_h],
                12.0 * v,
                Colour::from_hex(0x080D18).opacity(0.68),
                Colour::from_hex(0x080D18).opacity(0.68),
                Blend::Alpha,
            );
            let n = mod_chips.len().min(4);
            let base_side: f32 = if n <= 2 { 45.0 } else if n == 3 { 40.0 } else { 35.0 };
            let chip_gap = if n <= 2 { 6.0 } else { 4.0 };
            let max_side = ((tray_w / v - 20.0 - (n.saturating_sub(1)) as f32 * chip_gap) / n.max(1) as f32).max(20.0);
            let chip_side = base_side.min(max_side);
            let icons_w = n as f32 * chip_side + (n.saturating_sub(1)) as f32 * chip_gap;
            let tray_right_v = (lcx + tray_w * 0.5) / v;
            let mut mx = tray_right_v - 10.0 - icons_w + chip_side * 0.5;
            let my = tray_y / v;
            for chip in mod_chips.iter().take(n) {
                draw_mod_icon(list, assets, [mx, my], ModIconFit::Box { side: chip_side, scale: v }, chip);
                mx += chip_side + chip_gap;
            }
        }
    }

    // --- 2B. CENTER CARD: [ ★ X.XX ] [ • LAZER/STABLE ] + [Diff] + PP + ACC | COMBO ---
    let c_a = if spec.static_poster {
        1.0f32
    } else {
        value_at(t, 0.18, 0.56, 0.0, 1.0, Easing::OutCubic) as f32
    } * exit_a;
    let c_dy = if spec.static_poster {
        0.0f32
    } else {
        value_at(t, 0.18, 0.65, 24.0 * v as f64, 0.0, Easing::OutQuint) as f32
    };

    if c_a > 0.002 {
        list.global_alpha = prev_alpha * c_a;
        let ccx = px0 + center_w * 0.5;
        let ccy = row2_y0 + row2_h * 0.5 + c_dy;
        let cy0 = row2_y0 + c_dy;

        draw_card_frame(
            list,
            ccx,
            ccy,
            center_w,
            row2_h,
            17.0 * v,
            v,
            Colour::from_hex(0x10203A).opacity(0.93),
            Colour::from_hex(0x0B1528).opacity(0.94),
            Colour::from_hex(0x66CCFF).opacity(0.95),
            2.0 * v,
        );

        // Top centered Star Rating pill: [ ★ 7.42 ]
        let sr_pill_col = star_colour(stars_safe);
        let sr_text_col = star_text_colour(stars_safe);
        let pill_w = 104.0 * v;
        let pair_h = 28.0 * v;
        let pill_cy = cy0 + 11.0 * v + pair_h * 0.5;
        let sr_cx = ccx;
        list.rounded_rect([sr_cx, pill_cy], [pill_w, pair_h], pair_h * 0.5, sr_pill_col, sr_pill_col, Blend::Alpha);
        let sr_str = if stars.is_finite() { format!("{stars:.2}") } else { "-".into() };
        let sr_sz = 18.0 * v;
        let sr_w = ttf_measure(assets.bold, &sr_str, sr_sz, 0.0).0;
        let star_r = 7.6 * v;
        let sr_gap = 5.5 * v;
        let sr_g_start = sr_cx - (star_r * 2.0 + sr_gap + sr_w) * 0.5;
        draw_star(list, [sr_g_start + star_r, pill_cy], star_r, sr_text_col);
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &sr_str,
            [sr_g_start + star_r * 2.0 + sr_gap + sr_w * 0.5, pill_cy],
            sr_sz,
            sr_text_col,
            None,
        );

        // Full-width centered Difficulty Name (auto-shrink + ellipsis fallback)
        let diff_raw = format!("[{version}]");
        let (diff_s, diff_sz) = fit_text_ellipsis(assets.bold, &diff_raw, 19.5 * v, 13.0 * v, center_w - 28.0 * v);
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &diff_s,
            [ccx, cy0 + 52.0 * v],
            diff_sz,
            Colour::WHITE,
            Some((sr_pill_col.opacity(0.85), [0.0, 1.5 * v])),
        );

        // Subtle divider
        list.rounded_rect(
            [ccx, cy0 + 67.0 * v],
            [center_w - 32.0 * v, 1.0 * v],
            0.0,
            Colour::from_hex(0x66CCFF).opacity(0.24),
            Colour::from_hex(0x66CCFF).opacity(0.24),
            Blend::Alpha,
        );

        // Rolling Hero PP
        let pp_now = if !target_pp.is_finite() {
            0.0
        } else if spec.static_poster {
            target_pp
        } else {
            value_at(t, 0.22, 0.95, 0.0, target_pp, Easing::OutCubic)
        };
        let pp_str = if target_pp.is_finite() {
            format!("{}", pp_now.round() as i64)
        } else {
            "-".into()
        };
        let pp_sz = 54.0 * v;
        let unit_sz = 22.0 * v;
        let pp_w = ttf_measure(assets.bold, &pp_str, pp_sz, 0.0).0;
        let u_w = ttf_measure(assets.bold, "PP", unit_sz, 0.0).0;
        let pp_start = ccx - (pp_w + 6.0 * v + u_w) * 0.5;
        let pp_cy = cy0 + 96.0 * v;
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &pp_str,
            [pp_start + pp_w * 0.5, pp_cy],
            pp_sz,
            Colour::WHITE,
            Some((Colour::from_hex(0x66CCFF).opacity(0.55), [0.0, 2.5 * v])),
        );
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            "PP",
            [pp_start + pp_w + 6.0 * v + u_w * 0.5, pp_cy + 10.0 * v],
            unit_sz,
            Colour::from_hex(0x66CCFF),
            None,
        );

        // Sub-line: FULL COMBO (when 0 miss & 0 sb) or IF FC: XXX PP
        let is_fc = misses == 0 && slider_breaks == 0;
        if is_fc {
            draw_ink_centered(
                list,
                assets,
                assets.bold,
                true,
                "FULL COMBO",
                [ccx, cy0 + 126.0 * v],
                11.2 * v,
                Colour::from_hex(0x86F4C4).opacity(0.94),
                None,
            );
        } else if let Some(fc) = fc_pp {
            let fc_s = format!("IF FC: {} PP", fc.round() as i64);
            draw_ink_centered(
                list,
                assets,
                assets.bold,
                true,
                &fc_s,
                [ccx, cy0 + 126.0 * v],
                11.2 * v,
                Colour::from_hex(0xB0DEFF).opacity(0.92),
                None,
            );
        }

        // Secondary-important sub-box: ACCURACY | COMBO
        let sub_y0 = cy0 + 138.0 * v;
        let sub_h = (row2_h - 148.0 * v).max(34.0 * v);
        let sub_cy = sub_y0 + sub_h * 0.5;
        let sub_w = center_w - 24.0 * v;
        list.rounded_rect(
            [ccx, sub_cy],
            [sub_w + 2.0 * v, sub_h + 2.0 * v],
            11.0 * v,
            Colour::from_hex(0x66CCFF).opacity(0.30),
            Colour::from_hex(0x66CCFF).opacity(0.30),
            Blend::Alpha,
        );
        list.rounded_rect(
            [ccx, sub_cy],
            [sub_w, sub_h],
            10.0 * v,
            Colour::from_hex(0x08101E).opacity(0.80),
            Colour::from_hex(0x08101E).opacity(0.80),
            Blend::Alpha,
        );
        list.rounded_rect(
            [ccx, sub_cy],
            [1.0 * v, sub_h - 12.0 * v],
            0.0,
            Colour::from_hex(0x66CCFF).opacity(0.28),
            Colour::from_hex(0x66CCFF).opacity(0.28),
            Blend::Alpha,
        );

        let acc_cx = ccx - sub_w * 0.25;
        let cmb_cx = ccx + sub_w * 0.25;
        draw_ink_centered(list, assets, assets.bold, true, "ACCURACY", [acc_cx, sub_y0 + sub_h * 0.29], 8.5 * v, Colour::from_hex(0x8ACCF8).opacity(0.88), None);
        let acc_s = format!("{acc_pct:.2}%");
        draw_ink_centered(list, assets, assets.bold, true, &acc_s, [acc_cx, sub_y0 + sub_h * 0.72], 19.0 * v, Colour::WHITE, None);

        draw_ink_centered(list, assets, assets.bold, true, "COMBO", [cmb_cx, sub_y0 + sub_h * 0.29], 8.5 * v, Colour::from_hex(0x8ACCF8).opacity(0.88), None);
        let cmb_s = if map_max_combo > 0 {
            format!("{} / {}x", fmt_thousands(max_combo), fmt_thousands(map_max_combo))
        } else {
            format!("{}x", fmt_thousands(max_combo))
        };
        let (cmb_fit, cmb_sz) = fit_text_ellipsis(assets.bold, &cmb_s, 17.5 * v, 12.5 * v, sub_w * 0.46);
        draw_ink_centered(list, assets, assets.bold, true, &cmb_fit, [cmb_cx, sub_y0 + sub_h * 0.72], cmb_sz, Colour::WHITE, None);
    }

    // --- 2C. RIGHT COLUMN: ADAPTIVE 3-STATE MISS/SB + RANK ---
    let r_a = if spec.static_poster {
        1.0f32
    } else {
        value_at(t, 0.28, 0.66, 0.0, 1.0, Easing::OutCubic) as f32
    } * exit_a;
    let r_dx = if spec.static_poster {
        0.0f32
    } else {
        value_at(t, 0.28, 0.76, -34.0 * v as f64, 0.0, Easing::OutQuint) as f32
    };

    if r_a > 0.002 {
        list.global_alpha = prev_alpha * r_a;
        let rcy = row2_y0 + row2_h * 0.5;
        let is_pure_fc = misses == 0 && slider_breaks == 0;

        let rank_col = rank.colour();
        let rank_letter = rank.letter();
        let rank_text_col = match rank {
            Rank::XH | Rank::SH => Colour::from_hex(0xE2F6FF),
            Rank::X | Rank::S => Colour::from_hex(0xFFE7A8),
            _ => rank_col,
        };

        if is_pure_fc {
            // 0 miss & 0 sb: remove Miss/SB card and stretch Rank across full right column!
            let rkcx = rx0 + right_w * 0.5 + r_dx;
            draw_card_frame(
                list,
                rkcx,
                rcy,
                right_w,
                row2_h,
                16.0 * v,
                v,
                Colour::lerp(Colour::from_hex(0x0E1620), rank_col, 0.16).opacity(0.92),
                Colour::from_hex(0x0B111A).opacity(0.94),
                rank_col.opacity(0.92),
                1.8 * v,
            );
            draw_ink_centered(list, assets, assets.bold, true, "RANK", [rkcx, row2_y0 + 23.0 * v], 12.5 * v, rank_text_col.opacity(0.9), None);
            draw_ink_centered(
                list,
                assets,
                assets.venera,
                true,
                rank_letter,
                [rkcx, row2_y0 + 106.0 * v],
                (if rank_letter.len() > 1 { 66.0 } else { 82.0 }) * v,
                rank_text_col,
                Some((rank_col.opacity(0.65), [0.0, 3.0 * v])),
            );
        } else {
            // Split right column: Miss/SB card (115*v) + Rank card (91*v)
            let miss_w = 115.0 * v;
            let sub_gap = 10.0 * v;
            let rank_w = right_w - miss_w - sub_gap;
            let mcx = rx0 + miss_w * 0.5 + r_dx;
            let rkcx = rx0 + miss_w + sub_gap + rank_w * 0.5 + r_dx * 1.15;

            if misses > 0 {
                // Red MISS card + plain amber "{N}SB" text if sb > 0
                let red = Colour::from_hex(0xFF606C);
                draw_card_frame(
                    list,
                    mcx,
                    rcy,
                    miss_w,
                    row2_h,
                    16.0 * v,
                    v,
                    Colour::from_hex(0x2A0E16).opacity(0.92),
                    Colour::from_hex(0x1B0A10).opacity(0.94),
                    red.opacity(0.90),
                    1.5 * v,
                );
                draw_ink_centered(list, assets, assets.bold, true, "MISS", [mcx, row2_y0 + 21.0 * v], 10.5 * v, Colour::from_hex(0xFFA8AE), None);
                draw_ink_centered(
                    list,
                    assets,
                    assets.bold,
                    true,
                    &misses.to_string(),
                    [mcx, row2_y0 + 92.0 * v],
                    68.0 * v,
                    Colour::from_hex(0xFF6670),
                    Some((Colour::from_hex(0xFF142D).opacity(0.65), [0.0, 3.0 * v])),
                );
                if slider_breaks > 0 {
                    let py = row2_y0 + 158.0 * v;
                    let sb_s = format!("{slider_breaks}SB");
                    let (sb_fit, sb_sz) = fit_text_ellipsis(assets.bold, &sb_s, 14.5 * v, 10.5 * v, miss_w - 16.0 * v);
                    draw_ink_centered(
                        list,
                        assets,
                        assets.bold,
                        true,
                        &sb_fit,
                        [mcx, py],
                        sb_sz,
                        Colour::from_hex(0xFFB84D),
                        Some((Colour::from_hex(0x000000).opacity(0.75), [0.0, 1.5 * v])),
                    );
                }
            } else {
                // 0 miss & slider_breaks > 0: Amber SLIDER BREAK card + green "0 MISS"
                let amb = Colour::from_hex(0xFFB644);
                draw_card_frame(
                    list,
                    mcx,
                    rcy,
                    miss_w,
                    row2_h,
                    16.0 * v,
                    v,
                    Colour::from_hex(0x2C1C0C).opacity(0.92),
                    Colour::from_hex(0x1C1208).opacity(0.94),
                    amb.opacity(0.92),
                    1.5 * v,
                );
                draw_ink_centered(list, assets, assets.bold, true, "SLIDER BREAK", [mcx, row2_y0 + 21.0 * v], 10.0 * v, Colour::from_hex(0xFFD68C), None);
                draw_ink_centered(
                    list,
                    assets,
                    assets.bold,
                    true,
                    &slider_breaks.to_string(),
                    [mcx, row2_y0 + 92.0 * v],
                    68.0 * v,
                    Colour::from_hex(0xFFBC48),
                    Some((Colour::from_hex(0xD26E0A).opacity(0.65), [0.0, 3.0 * v])),
                );
                draw_ink_centered(list, assets, assets.bold, true, "0 MISS", [mcx, row2_y0 + 158.0 * v], 10.0 * v, Colour::from_hex(0x92EEB0), None);
            }

            // Compact Rank card
            draw_card_frame(
                list,
                rkcx,
                rcy,
                rank_w,
                row2_h,
                16.0 * v,
                v,
                Colour::lerp(Colour::from_hex(0x0E1620), rank_col, 0.16).opacity(0.92),
                Colour::from_hex(0x0B111A).opacity(0.94),
                rank_col.opacity(0.90),
                1.5 * v,
            );
            draw_ink_centered(list, assets, assets.bold, true, "RANK", [rkcx, row2_y0 + 21.0 * v], 11.0 * v, rank_text_col.opacity(0.9), None);
            draw_ink_centered(
                list,
                assets,
                assets.venera,
                true,
                rank_letter,
                [rkcx, row2_y0 + 106.0 * v],
                (if rank_letter.len() > 1 { 48.0 } else { 64.0 }) * v,
                rank_text_col,
                Some((rank_col.opacity(0.65), [0.0, 3.0 * v])),
            );
        }
    }

    // =========================================================================
    // STAGE 3: DOWNWARD-EXPANDING BEATMAP SPECS DRAWER
    // =========================================================================
    let exp_p = if spec.static_poster {
        if spec.expanded { 1.0f32 } else { 0.0f32 }
    } else {
        value_at(t, 0.70, 1.18, 0.0, 1.0, Easing::OutQuint) as f32
    };

    if exp_p > 0.01 {
        let drw_a = exp_p * exit_a;
        list.global_alpha = prev_alpha * drw_a;
        let exp_h = 60.0 * v;
        let dy_slide = (-16.0 * v) * (1.0 - exp_p);
        let exp_y0 = row2_y0 + row2_h + 10.0 * v + dy_slide;
        let exp_cy = exp_y0 + exp_h * 0.5;

        draw_card_frame(
            list,
            mid_x,
            exp_cy,
            cluster_w,
            exp_h,
            13.0 * v,
            v,
            Colour::from_hex(0x0B0F19).opacity(0.92),
            Colour::from_hex(0x090D16).opacity(0.94),
            Colour::from_hex(0x66CCFF).opacity(0.45),
            1.0 * v,
        );
        // Top drawer handle accent
        list.rounded_rect(
            [mid_x, exp_y0 + 4.5 * v],
            [60.0 * v, 2.3 * v],
            1.2 * v,
            Colour::from_hex(0x66CCFF).opacity(0.65),
            Colour::from_hex(0x66CCFF).opacity(0.65),
            Blend::Alpha,
        );

        // Left: Status + Beatmap ID + Mapper
        let top_row_y = exp_y0 + exp_h * 0.36;
        let bot_row_y = exp_y0 + exp_h * 0.69;
        let status_dot_col = match status_str.to_ascii_uppercase().as_str() {
            "LOVED" => Colour::from_hex(0xFF66AA),
            "QUALIFIED" => Colour::from_hex(0x66CCFF),
            "PENDING" | "WIP" => Colour::from_hex(0xFFCC22),
            _ => Colour::from_hex(0xB2FF66),
        };
        list.disc([cx0 + 20.5 * v, top_row_y], 3.5 * v, status_dot_col, status_dot_col, Blend::Alpha);
        let st_line = format!("{status_str}{map_id_str}");
        let st_sz = 11.5 * v;
        let st_w = ttf_measure(assets.bold, &st_line, st_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.bold, true, &st_line, [cx0 + 30.0 * v + st_w * 0.5, top_row_y], st_sz, Colour::from_hex(0xEBF5FF), None);
        let map_by = format!("mapped by {creator}");
        let (mb_fit, mb_sz) = fit_text_ellipsis(assets.semibold, &map_by, 11.5 * v, 9.5 * v, 175.0 * v);
        let mb_w = ttf_measure(assets.semibold, &mb_fit, mb_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.semibold, false, &mb_fit, [cx0 + 17.0 * v + mb_w * 0.5, bot_row_y], mb_sz, Colour::from_hex(0xA6C0E0).opacity(0.9), None);

        // Right: 300 / 100 / 50 hits (measure first so chips never overlap)
        let hits_s = format!("300: {count_300}   100: {count_100}   50: {count_50}");
        let hits_sz = 11.5 * v;
        let hw = ttf_measure(assets.semibold, &hits_s, hits_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.semibold, false, &hits_s, [cx1 - 17.0 * v - hw * 0.5, top_row_y], hits_sz, Colour::from_hex(0xD6E4F6), None);
        let bs_sz = 9.5 * v;
        let bs_w = ttf_measure(assets.bold, "BEATMAP SPECS", bs_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.bold, true, "BEATMAP SPECS", [cx1 - 17.0 * v - bs_w * 0.5, bot_row_y], bs_sz, Colour::from_hex(0x66CCFF).opacity(0.82), None);

        // Middle: CS / AR / OD / HP / BPM / LEN chips (red = increased, green = decreased, animated roll)
        let chips = resolve_spec_chips(spec, game, t, spec.static_poster, 1.08);
        let mut sx = cx0 + 202.0 * v;
        let chips_max_x = cx1 - 24.0 * v - hw.max(bs_w);
        let chip_cy = exp_y0 + exp_h * 0.50;
        let chip_h = 27.0 * v;
        let k_sz = 10.0 * v;
        let v_sz = 12.8 * v;
        for chip in &chips {
            let Some(cw_chip) = draw_spec_chip(
                list,
                assets,
                chip,
                sx,
                chip_cy,
                chip_h,
                7.2 * v,
                8.5 * v,
                4.5 * v,
                k_sz,
                v_sz,
                1.0 * v,
                Colour::from_hex(0x161E2E).opacity(0.85),
                Colour::WHITE.opacity(0.16),
                Colour::from_hex(0xF6FAFF),
                v,
                chips_max_x,
            ) else {
                break;
            };
            sx += cw_chip + 5.5 * v;
        }

        // Bottom lead-in progress bar
        let bar_y = exp_y0 + exp_h - 3.5 * v;
        let bar_w = cluster_w - 26.0 * v;
        list.rounded_rect([mid_x, bar_y], [bar_w, 2.5 * v], 1.2 * v, Colour::WHITE.opacity(0.12), Colour::WHITE.opacity(0.12), Blend::Alpha);
        let prog = if spec.static_poster { 0.65 } else { (t / (dur - 0.5).max(0.5)).clamp(0.0, 1.0) as f32 };
        if prog > 0.005 {
            let pw = bar_w * prog;
            list.rounded_rect([cx0 + 13.0 * v + pw * 0.5, bar_y], [pw, 2.5 * v], 1.2 * v, Colour::from_hex(0x66CCFF).opacity(0.88), Colour::from_hex(0x66CCFF).opacity(0.88), Blend::Alpha);
        }
    }

    list.global_alpha = prev_alpha;
}

#[cfg(test)]
mod tests {
    use super::{draw_intro, ShowcaseIntro};
    use crate::draw::{Colour, DrawList};
    use crate::scene::{Assets, Mapper};

    fn minimal_game() -> crate::game::GameData {
        let map = "\
osu file format v14

[General]
Mode: 0

[Metadata]
Title:Test Song
Artist:Test Artist
Creator:Mapper
Version:Insane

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
100,200,1000,1,0,0:0:0:0:
";
        crate::game::load_autoplay_content(map, 0, false, false).unwrap()
    }

    #[test]
    fn intro_renders_cover_watermark_and_centers_star_pill() {
        let game = minimal_game();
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
        let v = mapper.virt;
        let mid_x = mapper.screen_w * 0.5;
        let head_y0 = 160.0 * v;
        let head_y1 = head_y0 + 148.0 * v;

        for (mode, dot_hex, wm_hex) in [
            ("LAZER", 0xFF76B6u32, 0xFFE0F0u32),
            ("STABLE", 0xFFD966u32, 0xFFF2C6u32),
        ] {
            let mut spec = ShowcaseIntro::default();
            spec.static_poster = true;
            spec.expanded = true;
            spec.client_mode = Some(mode.into());
            spec.stars = Some(6.48);

            let mut list = DrawList::new();
            draw_intro(&spec, &game, &assets, &mapper, &mut list, 2.1, false, false);

            let dot_col = Colour::from_hex(dot_hex);
            let wm_col = Colour::from_hex(wm_hex);

            // Center card client dot disc must no longer be emitted.
            let has_client_dot = list.vertices.chunks_exact(4).any(|q| {
                let c = q[0].color;
                (q[0].aux[0] - 2.0).abs() < 1e-4
                    && (c[0] - dot_col.r).abs() < 0.02
                    && (c[1] - dot_col.g).abs() < 0.02
                    && (c[2] - dot_col.b).abs() < 0.02
            });
            assert!(!has_client_dot, "old {mode} client badge dot must be removed");

            // Star pill (width 104*v, height 28*v) must be centered on screen midline.
            // `rounded_rect` pads vertices by `radius + 1.5` and stores exact `[hw, hh]` in `color2`.
            let star_pill_cx = list.vertices.chunks_exact(4).find_map(|q| {
                let w = q[0].color2[0] * 2.0;
                let h = q[0].color2[1] * 2.0;
                let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
                if (q[0].aux[0] - crate::draw::MODE_ROUNDED).abs() < 1e-4
                    && (w - 104.0 * v).abs() < 1.0 * v
                    && (h - 28.0 * v).abs() < 1.0 * v
                    && cy > 318.0 * v
                    && cy < 365.0 * v
                {
                    Some((q[0].pos[0] + q[2].pos[0]) * 0.5)
                } else {
                    None
                }
            });
            let pill_cx = star_pill_cx.expect("star rating pill should exist");
            // Center card spans x in [mid_x - 410v + 232v + 11v, + 350v], so its center is mid_x + 8v.
            let expected_ccx = mid_x + 8.0 * v;
            assert!((pill_cx - expected_ccx).abs() < 1.5 * v, "{mode}: pill_cx={pill_cx} expected_ccx={expected_ccx}");

            // Semi-transparent watermark text vertices in bottom-right of cover strip.
            let wm_quads = list
                .vertices
                .chunks_exact(4)
                .filter(|q| {
                    let cx = (q[0].pos[0] + q[2].pos[0]) * 0.5;
                    let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
                    let c = q[0].color;
                    q[0].aux[0].abs() < 1e-4
                        && cx > mid_x + 200.0 * v
                        && cy > head_y0 + 80.0 * v
                        && cy < head_y1
                        && (c[3] - 0.34).abs() < 0.03
                        && (c[0] - wm_col.r).abs() < 0.03
                        && (c[1] - wm_col.g).abs() < 0.03
                        && (c[2] - wm_col.b).abs() < 0.03
                })
                .count();
            assert!(wm_quads >= 5, "{mode}: expected >=5 watermark glyph quads, got {wm_quads}");
        }
    }

    #[test]
    fn cover_fill_poster_is_full_bleed_with_translucent_centered_pp_card() {
        let game = minimal_game();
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

        for (w_px, h_px) in [(1920u32, 1080u32), (1440u32, 1080u32)] {
            let mapper = Mapper::new(w_px, h_px);
            let mut spec = ShowcaseIntro::default();
            spec.static_poster = true;
            spec.cover_fill = true;

            let mut list = DrawList::new();
            draw_intro(&spec, &game, &assets, &mapper, &mut list, 2.1, false, false);

            let (sw, sh) = (mapper.screen_w, mapper.screen_h);
            let compact = (sw / sh) < 1.55;
            let u = sh / 1080.0;
            let margin = 44.0 * u;
            let cw = sw - margin * 2.0;
            let s = if compact { u.min(cw / 1200.0) } else { u.min(cw / 1480.0) };
            let (center_w, center_h) = if compact {
                ((cw * 0.54).clamp(540.0 * s, 740.0 * s), 346.0 * s)
            } else {
                ((cw * 0.37).max(420.0 * s), 378.0 * s)
            };

            // The first quad covers the whole frame (full-bleed backdrop).
            let q0 = &list.vertices[0..4];
            let (minx, maxx) = (q0.iter().map(|v| v.pos[0]).fold(f32::MAX, f32::min), q0.iter().map(|v| v.pos[0]).fold(f32::MIN, f32::max));
            let (miny, maxy) = (q0.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min), q0.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max));
            assert!(minx <= 0.5 && miny <= 0.5 && maxx >= sw - 0.5 && maxy >= sh - 0.5, "{w_px}x{h_px}: backdrop must fill the frame");

            // PP hero card: centered on the screen midline, translucent body.
            let pp_card = list.vertices.chunks_exact(4).find(|q| {
                let w = q[0].color2[0] * 2.0;
                let h = q[0].color2[1] * 2.0;
                (q[0].aux[0] - crate::draw::MODE_ROUNDED).abs() < 1e-4
                    && (w - center_w).abs() < 1.0
                    && (h - center_h).abs() < 1.0
            });
            let q = pp_card.expect("PP hero card body should exist");
            let cx = (q[0].pos[0] + q[2].pos[0]) * 0.5;
            assert!((cx - sw * 0.5).abs() < 1.0, "{w_px}x{h_px}: PP card must be centered (cx={cx})");
            assert!(q[0].color[3] < 0.7 && q[2].color[3] < 0.8, "{w_px}x{h_px}: PP card must be translucent");
            let top = q[0].pos[1].min(q[2].pos[1]);
            if compact {
                // 4:3 pyramid puts PP card in the middle band above the lower row.
                assert!(top > sh * 0.25 && top < sh * 0.45, "{w_px}x{h_px}: 4:3 PP card should anchor middle band (top={top})");
            } else {
                // 16:9 keeps the info row in the lower half so panoramic art dominates.
                assert!(top > sh * 0.45, "{w_px}x{h_px}: 16:9 info row must stay in the lower half (top={top})");
            }
        }
    }

    #[test]
    fn spec_chips_highlight_higher_red_lower_green_and_animate_roll() {
        let game = minimal_game(); // CS 4, AR 9, OD 5, HP 5

        // HR increases all 4 -> Higher (red); static poster is at progress=1.0
        let mut hr = ShowcaseIntro::default();
        hr.mods = Some(vec!["HR".into()]);
        let chips = super::resolve_spec_chips(&hr, &game, 2.0, true, 1.0);
        assert_eq!(chips[0].trend, super::StatTrend::Higher); // CS 4 -> 5.2
        assert_eq!(chips[1].trend, super::StatTrend::Higher); // AR 9 -> 10.0
        assert_eq!(chips[2].trend, super::StatTrend::Higher); // OD 5 -> 7.0
        assert_eq!(chips[3].trend, super::StatTrend::Higher); // HP 5 -> 7.0
        assert!((chips[0].progress - 1.0).abs() < 1e-5);
        assert_eq!(chips[0].display, "5.2");
        let (_, _, red_col, _, _, _) = super::spec_chip_visuals(
            &chips[0],
            Colour::WHITE.opacity(0.1),
            Colour::WHITE.opacity(0.15),
            Colour::WHITE,
            1.0,
        );
        assert!(red_col.r > 0.9 && red_col.g < 0.5, "higher stat must be red: {red_col:?}");

        // HT lowers AR/OD (green), leaves CS/HP unchanged (Same)
        let mut ht = ShowcaseIntro::default();
        ht.mods = Some(vec!["HT".into()]);
        let pre = super::resolve_spec_chips(&ht, &game, 0.5, false, 1.0);
        assert_eq!(pre[0].trend, super::StatTrend::Same);
        assert_eq!(pre[1].trend, super::StatTrend::Lower);
        assert_eq!(pre[1].display, "9.0"); // starts at base AR before t=1.0
        assert!(pre[1].progress.abs() < 1e-5);

        let mid = super::resolve_spec_chips(&ht, &game, 1.25, false, 1.0);
        assert!(mid[1].progress > 0.2 && mid[1].progress < 0.95);
        assert!(mid[1].pulse > 0.1, "mid-roll should pulse");
        let mid_ar: f64 = mid[1].display.parse().unwrap();
        assert!(mid_ar < 9.0 && mid_ar > 7.7, "AR should roll smoothly down: {mid_ar}");

        let end = super::resolve_spec_chips(&ht, &game, 2.5, false, 1.0);
        assert!((end[1].progress - 1.0).abs() < 1e-5);
        assert!(end[1].pulse < 1e-4);
        let (_, _, green_col, _, _, _) = super::spec_chip_visuals(
            &end[1],
            Colour::WHITE.opacity(0.1),
            Colour::WHITE.opacity(0.15),
            Colour::WHITE,
            1.0,
        );
        assert!(green_col.g > 0.85 && green_col.r < 0.5, "lower stat must be green: {green_col:?}");
        // HT lowers BPM (120 -> 90, Lower/green) and lengthens LEN (if non-zero)
        let bpm_ht = end.iter().find(|c| c.label == "BPM").unwrap();
        assert_eq!(bpm_ht.trend, super::StatTrend::Lower);
        assert_eq!(bpm_ht.display, "90");

        // DT raises BPM (120 -> 180, Higher/red) and shortens LEN (180 -> 120, Lower/green)
        let mut dt = ShowcaseIntro::default();
        dt.mods = Some(vec!["DT".into()]);
        dt.length_sec = Some(180);
        let mut g_long = minimal_game();
        g_long.objects.push(g_long.objects[0].clone());
        g_long.objects[1].start_time = 180_000.0;
        g_long.objects[1].end_time = 180_000.0;
        let dt_chips = super::resolve_spec_chips(&dt, &g_long, 2.5, true, 1.0);
        let bpm_dt = dt_chips.iter().find(|c| c.label == "BPM").unwrap();
        let len_dt = dt_chips.iter().find(|c| c.label == "LEN").unwrap();
        assert_eq!(bpm_dt.trend, super::StatTrend::Higher);
        assert_eq!(bpm_dt.display, "180");
        assert_eq!(len_dt.trend, super::StatTrend::Lower);
        assert_eq!(len_dt.display, "02:00");

        // Studio/API callers pass raw unmodded base values alongside DT mods:
        // must still compute mod-adjusted effective stats & red/green trends.
        let mut raw_api = ShowcaseIntro::default();
        raw_api.mods = Some(vec!["DT".into()]);
        raw_api.cs = Some(4.0);
        raw_api.ar = Some(9.0);
        raw_api.od = Some(5.0);
        raw_api.hp = Some(5.0);
        raw_api.bpm = Some(120.0);
        raw_api.length_sec = Some(180);
        let api_chips = super::resolve_spec_chips(&raw_api, &g_long, 2.5, true, 1.0);
        assert_eq!(api_chips[0].trend, super::StatTrend::Same); // CS 4.0
        assert_eq!(api_chips[1].trend, super::StatTrend::Higher); // AR 9 -> 10.3
        assert_eq!(api_chips[2].trend, super::StatTrend::Higher); // OD 5 -> 7.8
        assert_eq!(api_chips[4].trend, super::StatTrend::Higher); // BPM 120 -> 180
        assert_eq!(api_chips[4].display, "180");
        assert_eq!(api_chips[5].trend, super::StatTrend::Lower); // LEN 180 -> 120
        assert_eq!(api_chips[5].display, "02:00");

        // HR (rate = 1.0) with API total_length / bpm differing slightly from
        // playable span must NEVER mark BPM or LEN as changed.
        let mut hr_api = ShowcaseIntro::default();
        hr_api.mods = Some(vec!["HR".into()]);
        hr_api.cs = Some(4.0);
        hr_api.ar = Some(9.0);
        hr_api.od = Some(5.0);
        hr_api.hp = Some(5.0);
        hr_api.bpm = Some(122.0);
        hr_api.length_sec = Some(190); // > g_long's 180s playable span
        let hr_chips = super::resolve_spec_chips(&hr_api, &g_long, 2.5, true, 1.0);
        assert_eq!(hr_chips[0].trend, super::StatTrend::Higher); // CS
        assert_eq!(hr_chips[4].trend, super::StatTrend::Same); // BPM unchanged at 1.0x
        assert_eq!(hr_chips[4].display, "122");
        assert_eq!(hr_chips[5].trend, super::StatTrend::Same); // LEN unchanged at 1.0x
        assert_eq!(hr_chips[5].display, "03:10");
    }

    #[test]
    fn all_mod_combinations_compute_exact_six_stats_and_trends() {
        use super::StatTrend::{Higher as H, Lower as L, Same as S};

        let make_game = |cs: f32, ar: f32, od: f32, hp: f32| -> crate::game::GameData {
            let mut g = minimal_game();
            g.map_base_difficulty.cs = cs;
            g.map_base_difficulty.ar = ar;
            g.map_base_difficulty.od = od;
            g.map_base_difficulty.hp = hp;
            g.map_difficulty = g.map_base_difficulty;
            g.objects.push(g.objects[0].clone());
            g.objects[1].start_time = 180_000.0;
            g.objects[1].end_time = 180_000.0; // 180s total_length (0..180s), 120 BPM
            g
        };

        let run = |g: &crate::game::GameData, mods: &[&str]| -> (Vec<super::StatTrend>, Vec<String>) {
            let mut spec = ShowcaseIntro::default();
            spec.mods = Some(mods.iter().map(|m| (*m).to_string()).collect());
            let chips = super::resolve_spec_chips(&spec, g, 2.5, true, 1.0);
            assert_eq!(chips.len(), 6);
            (
                chips.iter().map(|c| c.trend).collect(),
                chips.iter().map(|c| c.display.clone()).collect(),
            )
        };

        // 1. Standard map: CS 3.5, AR 8.0, OD 8.0, HP 6.0, 120 BPM, 03:00
        let g = make_game(3.5, 8.0, 8.0, 6.0);
        assert_eq!(run(&g, &[]).0, vec![S, S, S, S, S, S]);
        assert_eq!(
            run(&g, &["HD", "FL", "NF", "SD", "PF", "SO", "CL", "SV2", "TD", "TC", "BL", "AC", "AL", "SG", "MU", "NS"]).0,
            vec![S, S, S, S, S, S]
        );
        // HR: CS 3.5 * 1.3 = 4.55 -> 4.6 (no f32 4.5499997 truncation!)
        let (tr, val) = run(&g, &["HR"]);
        assert_eq!(tr, vec![H, H, H, H, S, S]);
        assert_eq!(val, vec!["4.6", "10.0", "10.0", "8.4", "120", "03:00"]);

        let (tr, val) = run(&g, &["EZ"]);
        assert_eq!(tr, vec![L, L, L, L, S, S]);
        assert_eq!(val, vec!["1.8", "4.0", "4.0", "3.0", "120", "03:00"]);

        for m in ["DT", "NC"] {
            let (tr, val) = run(&g, &[m]);
            assert_eq!(tr, vec![S, H, H, S, H, L]);
            assert_eq!(val, vec!["3.5", "9.7", "9.8", "6.0", "180", "02:00"]);
        }
        for m in ["HT", "DC"] {
            let (tr, val) = run(&g, &[m]);
            assert_eq!(tr, vec![S, L, L, S, L, H]);
            assert_eq!(val, vec!["3.5", "6.3", "6.2", "6.0", "90", "04:00"]);
        }

        // HR + DT / NC: order-independent
        let (tr1, val1) = run(&g, &["HR", "DT"]);
        let (tr2, val2) = run(&g, &["NC", "HR"]);
        assert_eq!(tr1, vec![H, H, H, H, H, L]);
        assert_eq!(val1, vec!["4.6", "11.0", "11.1", "8.4", "180", "02:00"]);
        assert_eq!((tr1, val1), (tr2, val2));

        // HR + HT / DC crossing behavior on AR & OD:
        // base 8.0 -> HR 10 -> HT 9.0 / 8.9 (Higher!)
        let (tr, val) = run(&g, &["HR", "HT"]);
        assert_eq!(tr, vec![H, H, H, H, L, H]);
        assert_eq!(val, vec!["4.6", "9.0", "8.9", "8.4", "90", "04:00"]);
        // base AR 9.0 -> HR 10 -> HT 9.0 (Same!), base OD 9.5 -> HR 10 -> HT 8.9 (Lower!)
        let g_hi = make_game(4.0, 9.0, 9.5, 10.0);
        let (tr, val) = run(&g_hi, &["HR", "DC"]);
        assert_eq!(tr, vec![H, S, L, S, L, H]); // HP 10 capped -> Same!
        assert_eq!(val, vec!["5.2", "9.0", "8.9", "10.0", "90", "04:00"]);

        // EZ + DT / NC crossing behavior on AR & OD:
        // base 8.0 -> EZ 4.0 -> DT 7.1 (Lower!)
        let (tr, val) = run(&g, &["EZ", "DT"]);
        assert_eq!(tr, vec![L, L, L, L, H, L]);
        assert_eq!(val, vec!["1.8", "7.1", "7.1", "3.0", "180", "02:00"]);
        // base AR 4.0, OD 5.0 -> EZ 2.0/2.5 -> DT 6.1/6.1 (Higher!)
        let g_lo = make_game(4.0, 4.0, 5.0, 4.0);
        let (tr, val) = run(&g_lo, &["EZ", "NC"]);
        assert_eq!(tr, vec![L, H, H, L, H, L]);
        assert_eq!(val, vec!["2.0", "6.1", "6.1", "2.0", "180", "02:00"]);

        // EZ + HT / DC: negative AR/OD allowed, no "-0.0"
        // AR 2 -> EZ 1 (1680ms) -> HT (2240ms) -> (1800 - 2240)/120 = -3.67 -> -3.7
        let g_low2 = make_game(2.0, 2.0, 2.0, 2.0);
        let (tr, val) = run(&g_low2, &["EZ", "HT"]);
        assert_eq!(tr, vec![L, L, L, L, L, H]);
        assert_eq!(val, vec!["1.0", "-3.7", "-3.1", "1.0", "90", "04:00"]);
        assert_eq!(super::fmt_one_decimal(-0.02), "0.0");

        // Variable-BPM map with raw API BPM differing by >1.5 from base_dominant_bpm under DT
        let mut var_bpm = ShowcaseIntro::default();
        var_bpm.mods = Some(vec!["DT".into()]);
        var_bpm.bpm = Some(128.0); // base_dominant_bpm is 120.0 (diff = 8.0)
        let chips = super::resolve_spec_chips(&var_bpm, &g, 2.5, true, 1.0);
        let bpm_c = chips.iter().find(|c| c.label == "BPM").unwrap();
        assert_eq!(bpm_c.trend, H);
        assert_eq!(bpm_c.display, "192"); // 128 * 1.5

        // Pure mod-effect invariant: under NoMod, arbitrary API base values
        // differing from `.osu` must NEVER produce a fake Higher/Lower diff.
        let mut nomod_api = ShowcaseIntro::default();
        nomod_api.mods = Some(vec![]);
        nomod_api.cs = Some(5.0);
        nomod_api.ar = Some(9.2);
        nomod_api.od = Some(8.5);
        nomod_api.hp = Some(4.5);
        nomod_api.bpm = Some(199.0);
        nomod_api.length_sec = Some(215);
        let nm_chips = super::resolve_spec_chips(&nomod_api, &g, 2.5, true, 1.0);
        assert_eq!(nm_chips.iter().map(|c| c.trend).collect::<Vec<_>>(), vec![S, S, S, S, S, S]);
        assert_eq!(
            nm_chips.iter().map(|c| c.display.as_str()).collect::<Vec<_>>(),
            vec!["5.0", "9.2", "8.5", "4.5", "199", "03:35"]
        );
    }

    #[test]
    fn intro_and_cover_poster_hide_classic_mod_icon() {
        use crate::draw::Region;
        use crate::results::list_has_region;
        use osu_replay_judge::mods::{legacy_bits, Mods};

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

        let mut game = minimal_game();
        game.classic = true;
        game.mods = Mods::from_legacy(legacy_bits::HIDDEN, true).unwrap();

        for cover_fill in [false, true] {
            // Stable replay with game.mods = HD + CL and spec.mods = None.
            let mut spec = ShowcaseIntro::default();
            spec.static_poster = true;
            spec.cover_fill = cover_fill;
            let mut list_replay = DrawList::new();
            draw_intro(&spec, &game, &assets, &mapper, &mut list_replay, 2.1, false, false);
            assert!(
                list_has_region(&list_replay, &atlas, Region::ModIcon(2)),
                "cover_fill={cover_fill}: HD icon should render"
            );
            assert!(
                !list_has_region(&list_replay, &atlas, Region::ModIcon(11)),
                "cover_fill={cover_fill}: CL icon must be hidden for stable replay"
            );

            // Explicit spec.mods containing HD + CL.
            spec.mods = Some(vec!["HD".into(), "CL".into()]);
            let mut list_hd_cl = DrawList::new();
            draw_intro(&spec, &game, &assets, &mapper, &mut list_hd_cl, 2.1, false, false);
            assert!(
                list_has_region(&list_hd_cl, &atlas, Region::ModIcon(2)),
                "cover_fill={cover_fill}: explicit HD icon should render"
            );
            assert!(
                !list_has_region(&list_hd_cl, &atlas, Region::ModIcon(11)),
                "cover_fill={cover_fill}: explicit CL icon must be hidden"
            );

            // Explicit spec.mods containing only CL falls back to NO MOD (no ModIconBg).
            spec.mods = Some(vec!["CL".into()]);
            let mut list_cl_only = DrawList::new();
            draw_intro(&spec, &game, &assets, &mapper, &mut list_cl_only, 2.1, false, false);
            assert!(
                !list_has_region(&list_cl_only, &atlas, Region::ModIcon(11)),
                "cover_fill={cover_fill}: CL-only icon must be hidden"
            );
            assert!(
                !list_has_region(&list_cl_only, &atlas, Region::ModIconBg),
                "cover_fill={cover_fill}: CL-only must emit no ModIconBg"
            );
        }
    }
}
