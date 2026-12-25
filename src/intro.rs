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
    /// When true, scales the info card cluster up to fill the frame (~94% width /
    /// ~92% height, vertically centered) for standalone cover/thumbnail export
    /// while keeping the video intro (`cover_fill = false`) untouched.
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

    // Beatmap metadata overrides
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

/// Computes `(v, head_h_units, row2_h_units, exp_h_units, top_y)` for
/// full-bleed standalone cover export so the info card cluster fills ~95%
/// width x ~93% height cleanly on both `16:9` (`1920x1080`) and `4:3`
/// (`1440x1080`). When `expanded` is true, Stage 3 takes ~14.5% (clamped
/// 60..=86u), keeping Stage 2 compact and natural.
pub fn cover_fill_layout(screen_w: f32, screen_h: f32, expanded: bool) -> (f32, f32, f32, f32, f32) {
    let gap_units = 10.0f32;
    let gaps_total = if expanded { gap_units * 2.0 } else { gap_units };
    let min_exp = if expanded { 60.0 } else { 0.0 };
    let min_total = 148.0 + 186.0 + min_exp + gaps_total;
    let v = ((screen_w * 0.95) / 820.0).min((screen_h * 0.93) / min_total);
    let target_total_units = (screen_h * 0.93) / v.max(1e-4);
    let avail = (target_total_units - gaps_total).max(148.0 + 186.0 + min_exp);
    let (head_h_units, row2_h_units, exp_h_units) = if expanded {
        let exp_h = (avail * 0.145).clamp(60.0, 86.0);
        let rem = (avail - exp_h).max(148.0 + 186.0);
        let head_h = (rem * 0.45).max(148.0);
        let row2_h = (rem - head_h).max(186.0);
        (head_h, row2_h, exp_h)
    } else {
        let head_h = (avail * 0.39).max(148.0);
        let row2_h = (avail - head_h).max(186.0);
        (head_h, row2_h, 0.0)
    };
    let total_h_px = (head_h_units + row2_h_units + exp_h_units + gaps_total) * v;
    let top_y = (screen_h - total_h_px) * 0.5;
    (v, head_h_units, row2_h_units, exp_h_units, top_y)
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
    let (v, head_h_units, row2_h_units, exp_h_units, cover_top_y) = if spec.cover_fill {
        cover_fill_layout(m.screen_w, m.screen_h, spec.expanded)
    } else {
        (m.virt, 148.0, 186.0, 60.0, 160.0 * m.virt)
    };
    let ry = row2_h_units / 186.0;
    let fs = ry.powf(0.42).min(1.28);
    let fs_sub = ry.powf(0.32).min(1.18);
    let fs_av = ry.powf(0.22).min(1.14);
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
    let rank = spec
        .rank
        .unwrap_or_else(|| Rank::from_score((acc_pct / 100.0).clamp(0.0, 1.0), misses as i64, silver));
    let client_label = spec
        .client_mode
        .as_deref()
        .unwrap_or(if game.classic { "STABLE" } else { "LAZER" });
    let is_stable = client_label.eq_ignore_ascii_case("STABLE");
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
    let top_y = cover_top_y;

    let prev_alpha = list.global_alpha;

    // =========================================================================
    // STAGE 1: FULL-BLEED HORIZONTAL COVER STRIP + FLOATING CENTERED TITLE
    // =========================================================================
    let head_h = head_h_units * v;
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
    let row2_h = row2_h_units * v;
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
        let av_s = (if no_mods { 82.0 } else { 76.0 }) * fs_av * v;
        let av_x0 = lx0 + l_dx + if no_mods { 16.0 * v } else { 14.0 * v };
        let av_y0 = row2_y0 + (if no_mods { 26.0 } else { 18.0 }) * ry * v;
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
        let (p_name_s, p_name_sz) = fit_text_ellipsis(assets.bold, player_name, 23.0 * fs_sub * v, 14.0 * v, max_name_w);
        let p_lbl_sz = 9.5 * fs_sub * v;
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
            let (dt_s, dt_sz) = fit_text_ellipsis(assets.semibold, played_str, 11.5 * fs_sub * v, 9.0 * v, max_name_w);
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
            let nm_y = row2_y0 + 145.0 * ry * v;
            let nm_w = left_w - 32.0 * v;
            let nm_h = 30.0 * fs_sub * v;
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
                11.5 * fs_sub * v,
                Colour::from_hex(0xB8D0EC).opacity(0.88),
                None,
            );
        } else {
            let tray_y = row2_y0 + 143.0 * ry * v;
            let tray_w = left_w - 26.0 * v;
            let tray_h = 60.0 * ry.powf(0.65).min(1.50) * v;
            list.rounded_rect(
                [lcx, tray_y],
                [tray_w, tray_h],
                12.0 * v,
                Colour::from_hex(0x080D18).opacity(0.68),
                Colour::from_hex(0x080D18).opacity(0.68),
                Blend::Alpha,
            );
            let n = mod_chips.len().min(4);
            let base_side = if n <= 2 { 45.0 } else if n == 3 { 40.0 } else { 35.0 };
            let chip_gap = if n <= 2 { 6.0 } else { 4.0 };
            let max_side = ((tray_w / v - 20.0 - (n.saturating_sub(1)) as f32 * chip_gap) / n.max(1) as f32).max(20.0);
            let chip_side = (base_side * ry.powf(0.30).min(1.22)).min(max_side);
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
        let pill_w = 104.0 * fs * v;
        let pair_h = 28.0 * fs * v;
        let pill_cy = cy0 + 11.0 * ry * v + pair_h * 0.5;
        let sr_cx = ccx;
        list.rounded_rect([sr_cx, pill_cy], [pill_w, pair_h], pair_h * 0.5, sr_pill_col, sr_pill_col, Blend::Alpha);
        let sr_str = if stars.is_finite() { format!("{stars:.2}") } else { "-".into() };
        let sr_sz = 18.0 * fs * v;
        let sr_w = ttf_measure(assets.bold, &sr_str, sr_sz, 0.0).0;
        let star_r = 7.6 * fs * v;
        let sr_gap = 5.5 * fs * v;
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
        let (diff_s, diff_sz) = fit_text_ellipsis(assets.bold, &diff_raw, 19.5 * fs * v, 13.0 * v, center_w - 28.0 * v);
        draw_ink_centered(
            list,
            assets,
            assets.bold,
            true,
            &diff_s,
            [ccx, cy0 + 52.0 * ry * v],
            diff_sz,
            Colour::WHITE,
            Some((sr_pill_col.opacity(0.85), [0.0, 1.5 * v])),
        );

        // Subtle divider
        list.rounded_rect(
            [ccx, cy0 + 67.0 * ry * v],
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
        let pp_sz = 54.0 * fs * v;
        let unit_sz = 22.0 * fs * v;
        let pp_w = ttf_measure(assets.bold, &pp_str, pp_sz, 0.0).0;
        let u_w = ttf_measure(assets.bold, "PP", unit_sz, 0.0).0;
        let pp_start = ccx - (pp_w + 6.0 * v + u_w) * 0.5;
        let pp_cy = cy0 + 96.0 * ry * v;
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
            [pp_start + pp_w + 6.0 * v + u_w * 0.5, pp_cy + 10.0 * fs * v],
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
                [ccx, cy0 + 126.0 * ry * v],
                11.2 * fs * v,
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
                [ccx, cy0 + 126.0 * ry * v],
                11.2 * fs * v,
                Colour::from_hex(0xB0DEFF).opacity(0.92),
                None,
            );
        }

        // Secondary-important sub-box: ACCURACY | COMBO
        let sub_y0 = cy0 + 138.0 * ry * v;
        let sub_h = (row2_h - 148.0 * ry * v).max(34.0 * v);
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
        draw_ink_centered(list, assets, assets.bold, true, "ACCURACY", [acc_cx, sub_y0 + sub_h * 0.29], 8.5 * fs * v, Colour::from_hex(0x8ACCF8).opacity(0.88), None);
        let acc_s = format!("{acc_pct:.2}%");
        draw_ink_centered(list, assets, assets.bold, true, &acc_s, [acc_cx, sub_y0 + sub_h * 0.72], 19.0 * fs * v, Colour::WHITE, None);

        draw_ink_centered(list, assets, assets.bold, true, "COMBO", [cmb_cx, sub_y0 + sub_h * 0.29], 8.5 * fs * v, Colour::from_hex(0x8ACCF8).opacity(0.88), None);
        let cmb_s = if map_max_combo > 0 {
            format!("{} / {}x", fmt_thousands(max_combo), fmt_thousands(map_max_combo))
        } else {
            format!("{}x", fmt_thousands(max_combo))
        };
        let (cmb_fit, cmb_sz) = fit_text_ellipsis(assets.bold, &cmb_s, 17.5 * fs * v, 12.5 * v, sub_w * 0.46);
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
            draw_ink_centered(list, assets, assets.bold, true, "RANK", [rkcx, row2_y0 + 23.0 * ry * v], 12.5 * fs * v, rank_text_col.opacity(0.9), None);
            draw_ink_centered(
                list,
                assets,
                assets.venera,
                true,
                rank_letter,
                [rkcx, row2_y0 + 106.0 * ry * v],
                (if rank_letter.len() > 1 { 66.0 } else { 82.0 }) * fs * v,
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
                draw_ink_centered(list, assets, assets.bold, true, "MISS", [mcx, row2_y0 + 21.0 * ry * v], 10.5 * fs_sub * v, Colour::from_hex(0xFFA8AE), None);
                draw_ink_centered(
                    list,
                    assets,
                    assets.bold,
                    true,
                    &misses.to_string(),
                    [mcx, row2_y0 + 92.0 * ry * v],
                    68.0 * fs_sub * v,
                    Colour::from_hex(0xFF6670),
                    Some((Colour::from_hex(0xFF142D).opacity(0.65), [0.0, 3.0 * v])),
                );
                if slider_breaks > 0 {
                    let py = row2_y0 + 158.0 * ry * v;
                    let sb_s = format!("{slider_breaks}SB");
                    let (sb_fit, sb_sz) = fit_text_ellipsis(assets.bold, &sb_s, 14.5 * fs_sub * v, 10.5 * v, miss_w - 16.0 * v);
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
                draw_ink_centered(list, assets, assets.bold, true, "SLIDER BREAK", [mcx, row2_y0 + 21.0 * ry * v], 10.0 * fs_sub * v, Colour::from_hex(0xFFD68C), None);
                draw_ink_centered(
                    list,
                    assets,
                    assets.bold,
                    true,
                    &slider_breaks.to_string(),
                    [mcx, row2_y0 + 92.0 * ry * v],
                    68.0 * fs_sub * v,
                    Colour::from_hex(0xFFBC48),
                    Some((Colour::from_hex(0xD26E0A).opacity(0.65), [0.0, 3.0 * v])),
                );
                draw_ink_centered(list, assets, assets.bold, true, "0 MISS", [mcx, row2_y0 + 158.0 * ry * v], 10.0 * fs_sub * v, Colour::from_hex(0x92EEB0), None);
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
            draw_ink_centered(list, assets, assets.bold, true, "RANK", [rkcx, row2_y0 + 21.0 * ry * v], 11.0 * fs_sub * v, rank_text_col.opacity(0.9), None);
            draw_ink_centered(
                list,
                assets,
                assets.venera,
                true,
                rank_letter,
                [rkcx, row2_y0 + 106.0 * ry * v],
                (if rank_letter.len() > 1 { 48.0 } else { 64.0 }) * fs_sub * v,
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
        let exp_hu = exp_h_units.max(60.0);
        let ey = exp_hu / 60.0;
        let efs = ey.powf(0.40).min(1.18);
        let chip_fs = ey.powf(0.20).min(1.06);
        let exp_h = exp_hu * v;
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
        list.disc([cx0 + 20.5 * v, top_row_y], 3.5 * efs * v, status_dot_col, status_dot_col, Blend::Alpha);
        let st_line = format!("{status_str}{map_id_str}");
        let st_sz = 11.5 * efs * v;
        let st_w = ttf_measure(assets.bold, &st_line, st_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.bold, true, &st_line, [cx0 + 30.0 * v + st_w * 0.5, top_row_y], st_sz, Colour::from_hex(0xEBF5FF), None);
        let map_by = format!("mapped by {creator}");
        let (mb_fit, mb_sz) = fit_text_ellipsis(assets.semibold, &map_by, 11.5 * efs * v, 9.5 * v, 175.0 * v);
        let mb_w = ttf_measure(assets.semibold, &mb_fit, mb_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.semibold, false, &mb_fit, [cx0 + 17.0 * v + mb_w * 0.5, bot_row_y], mb_sz, Colour::from_hex(0xA6C0E0).opacity(0.9), None);

        // Middle: CS / AR / OD / HP / BPM / LEN chips
        let mut specs: Vec<(&str, String)> = Vec::new();
        if let Some(cs) = spec.cs { specs.push(("CS", format!("{cs:.1}"))); }
        if let Some(ar) = spec.ar { specs.push(("AR", format!("{ar:.1}"))); }
        if let Some(od) = spec.od { specs.push(("OD", format!("{od:.1}"))); }
        if let Some(hp) = spec.hp { specs.push(("HP", format!("{hp:.1}"))); }
        if let Some(bpm) = spec.bpm { specs.push(("BPM", format!("{}", bpm.round() as i64))); }
        if let Some(len) = spec.length_sec { specs.push(("LEN", format!("{:02}:{:02}", len / 60, len % 60))); }

        let mut sx = cx0 + 206.0 * v;
        let chip_cy = exp_y0 + exp_h * 0.50;
        let chip_h = 27.0 * efs * v;
        let k_sz = 10.0 * chip_fs * v;
        let v_sz = 12.8 * chip_fs * v;
        for (k, val) in &specs {
            let kw = ttf_measure(assets.bold, k, k_sz, 0.0).0;
            let vw = ttf_measure(assets.bold, val, v_sz, 0.0).0;
            let cw_chip = 11.0 * v + kw + 5.0 * v + vw + 11.0 * v;
            list.rounded_rect(
                [sx + cw_chip * 0.5, chip_cy],
                [cw_chip + 1.5 * v, chip_h + 1.5 * v],
                7.5 * v,
                Colour::WHITE.opacity(0.14),
                Colour::WHITE.opacity(0.14),
                Blend::Alpha,
            );
            list.rounded_rect(
                [sx + cw_chip * 0.5, chip_cy],
                [cw_chip, chip_h],
                7.0 * v,
                Colour::from_hex(0x161E2E).opacity(0.85),
                Colour::from_hex(0x161E2E).opacity(0.85),
                Blend::Alpha,
            );
            draw_ink_centered(list, assets, assets.bold, true, k, [sx + 11.0 * v + kw * 0.5, chip_cy], k_sz, Colour::from_hex(0x7ABAF0), None);
            draw_ink_centered(list, assets, assets.bold, true, val, [sx + 11.0 * v + kw + 5.0 * v + vw * 0.5, chip_cy], v_sz, Colour::from_hex(0xF6FAFF), None);
            sx += cw_chip + 7.0 * v;
        }

        // Right: 300 / 100 / 50 hits
        let hits_s = format!("300: {count_300}   100: {count_100}   50: {count_50}");
        let hits_sz = 11.5 * efs * v;
        let hw = ttf_measure(assets.semibold, &hits_s, hits_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.semibold, false, &hits_s, [cx1 - 17.0 * v - hw * 0.5, top_row_y], hits_sz, Colour::from_hex(0xD6E4F6), None);
        let bs_sz = 9.5 * efs * v;
        let bs_w = ttf_measure(assets.bold, "BEATMAP SPECS", bs_sz, 0.0).0;
        draw_ink_centered(list, assets, assets.bold, true, "BEATMAP SPECS", [cx1 - 17.0 * v - bs_w * 0.5, bot_row_y], bs_sz, Colour::from_hex(0x66CCFF).opacity(0.82), None);

        // Bottom lead-in progress bar (hidden on static cover-fill thumbnails)
        if !spec.cover_fill {
            let bar_y = exp_y0 + exp_h - 3.5 * v;
            let bar_w = cluster_w - 26.0 * v;
            list.rounded_rect([mid_x, bar_y], [bar_w, 2.5 * v], 1.2 * v, Colour::WHITE.opacity(0.12), Colour::WHITE.opacity(0.12), Blend::Alpha);
            let prog = if spec.static_poster { 0.65 } else { (t / (dur - 0.5).max(0.5)).clamp(0.0, 1.0) as f32 };
            if prog > 0.005 {
                let pw = bar_w * prog;
                list.rounded_rect([cx0 + 13.0 * v + pw * 0.5, bar_y], [pw, 2.5 * v], 1.2 * v, Colour::from_hex(0x66CCFF).opacity(0.88), Colour::from_hex(0x66CCFF).opacity(0.88), Blend::Alpha);
            }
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
    fn cover_fill_scales_and_centers_card_cluster() {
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
            for expanded in [false, true] {
                let mut spec = ShowcaseIntro::default();
                spec.static_poster = true;
                spec.expanded = expanded;
                spec.cover_fill = true;

                let mut list = DrawList::new();
                draw_intro(&spec, &game, &assets, &mapper, &mut list, 2.1, false, false);

                let (v, head_h_units, row2_h_units, exp_h_units, top_y) = super::cover_fill_layout(mapper.screen_w, mapper.screen_h, expanded);
                let expected_w = 820.0 * v;
                let expected_h = head_h_units * v;
                let expected_cy = top_y + expected_h * 0.5;
                let gaps_total = if expanded { 20.0 } else { 10.0 };
                let total_h_px = (head_h_units + row2_h_units + exp_h_units + gaps_total) * v;
                assert!(row2_h_units > head_h_units, "{w_px}x{h_px}: lower row should exceed top banner");
                assert!((total_h_px / mapper.screen_h - 0.93).abs() < 0.01);
                assert!((expected_w / mapper.screen_w - 0.95).abs() < 0.01);

                let has_scaled_header = list.vertices.chunks_exact(4).any(|q| {
                    let w = q[0].color2[0] * 2.0;
                    let h = q[0].color2[1] * 2.0;
                    let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
                    (q[0].aux[0] - crate::draw::MODE_ROUNDED).abs() < 1e-4
                        && (w - expected_w).abs() < 2.0
                        && (h - expected_h).abs() < 2.0
                        && (cy - expected_cy).abs() < 2.0
                });
                assert!(
                    has_scaled_header,
                    "{w_px}x{h_px} expanded={expanded}: expected cover header {expected_w:.1}x{expected_h:.1} at y={expected_cy:.1}"
                );
            }
        }
    }
}
