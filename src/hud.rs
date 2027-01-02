//! Argon HUD: wedge pieces, score/accuracy/combo counters (runtime-
//! generated texture digits), health bar, and rolling counter logic.
//!
//! When a user legacy skin is active (`--skin <dir>`), the four main HUD
//! pieces switch to the skin's own textures, ported from lazer's
//! `LegacyScoreCounter` / `LegacyAccuracyCounter` /
//! `LegacyDefaultComboCounter` / `LegacyHealthDisplay` /
//! `LegacyKeyCounterDisplay` (see `LegacyHud` below). The UR bar has no
//! legacy equivalent and always uses the argon implementation. Active
//! mods draw as lazer `ModDisplay` chips under the accuracy column
//! (osu-resources icons, or the user skin's `selection-mod-*`).

use crate::draw::{draw_ttf_text, ttf_measure, value_at, Atlas, Blend, Colour, DrawList, Easing, Region};
use crate::game::{health_at, key_counts_at, GameData, KeyTransition, KEY_ACTIONS};
use crate::scene::{colour_for_result, draw_chevron, Assets, Mapper};
use crate::skin::{texture::LegacyFont, Skin, SkinTexture};

const WEDGE_COLOUR: u32 = 0x66CCFF;
/// `ArgonHealthDisplay`: `main_bar_colour = Colour4.White`,
/// `main_bar_glow_colour = FromHex("#7ED7FD").Opacity(0.5f)`.
const ARGON_MAIN_BAR_COLOUR: Colour = Colour::WHITE;
const ARGON_MAIN_BAR_GLOW_COLOUR: Colour = Colour {
    r: 126.0 / 255.0,
    g: 215.0 / 255.0,
    b: 253.0 / 255.0,
    a: 0.5,
};
const ARGON_MISS_BAR_MID: Colour = Colour { r: 1.0, g: 147.0 / 255.0, b: 147.0 / 255.0, a: 1.0 };
const ARGON_MISS_BAR_END: Colour = Colour { r: 1.0, g: 93.0 / 255.0, b: 93.0 / 255.0, a: 1.0 };
/// `new Colour4(253, 0, 0, 255).Lighten(0.2f)` (`Colour4.Lighten` multiplies
/// RGB by `1 + 0.2`, clamping R to 1.0).
const ARGON_MISS_GLOW_START: Colour = Colour { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
const ARGON_MISS_GLOW_END: Colour = Colour { r: 253.0 / 255.0, g: 0.0, b: 0.0, a: 1.0 };
/// `FailingLayer` uses `OsuColour.Red` (`#ED1121`).
const FAILING_LAYER_COLOUR: u32 = 0xED1121;

/// Formats `display_pct` (0..=100) into `(whole, ".xx")` using lazer's floor
/// semantics (`FormatUtils.FormatAccuracy`) so e.g. `99.996` displays `"99.99"`
/// rather than rounding `frac` up to `".100"` (`"99.100%"`).
pub(crate) fn format_argon_accuracy(display_pct: f64) -> (String, String) {
    let clamped = if display_pct.is_finite() { display_pct.clamp(0.0, 100.0) } else { 0.0 };
    let centi = (clamped * 100.0 + 1e-9).floor() as i64;
    let whole = centi / 100;
    let frac = centi % 100;
    (format!("{whole}"), format!(".{frac:02}"))
}

/// Two-stage colour transform chain in linear RGB space, matching
/// osu-framework `TransformTo(...).Then().TransformTo(...)` on `Colour4`.
#[derive(Clone, Copy)]
struct ColourSeg {
    start: f64,
    end: f64,
    from: Colour,
    to: Colour,
    easing: Easing,
}

#[derive(Clone, Copy)]
struct ColourAnim {
    base: Colour,
    seg0: Option<ColourSeg>,
    seg1: Option<ColourSeg>,
}

impl ColourAnim {
    fn new(c: Colour) -> Self {
        Self { base: c, seg0: None, seg1: None }
    }

    fn eval(&self, t: f64) -> Colour {
        if let Some(s1) = self.seg1
            && t >= s1.start
        {
            if t >= s1.end {
                return s1.to;
            }
            let f = value_at(t, s1.start, s1.end, 0.0, 1.0, s1.easing) as f32;
            return Colour::lerp_linear(s1.from, s1.to, f);
        }
        if let Some(s0) = self.seg0 {
            if t >= s0.end {
                return s0.to;
            }
            let f = value_at(t, s0.start, s0.end, 0.0, 1.0, s0.easing) as f32;
            return Colour::lerp_linear(s0.from, s0.to, f);
        }
        self.base
    }

    fn transform_to(&mut self, t: f64, to: Colour, dur: f64, easing: Easing) {
        let from = self.eval(t);
        self.base = to;
        self.seg0 = Some(ColourSeg { start: t, end: t + dur, from, to, easing });
        self.seg1 = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn transform_chain(
        &mut self,
        t: f64,
        mid: Colour,
        dur0: f64,
        e0: Easing,
        end: Colour,
        dur1: f64,
        e1: Easing,
    ) {
        let from = self.eval(t);
        self.base = end;
        self.seg0 = Some(ColourSeg { start: t, end: t + dur0, from, to: mid, easing: e0 });
        self.seg1 = Some(ColourSeg { start: t + dur0, end: t + dur0 + dur1, from: mid, to: end, easing: e1 });
    }

    fn snap_and_transform(&mut self, t: f64, snap: Colour, to: Colour, dur: f64, easing: Easing) {
        self.base = to;
        self.seg0 = Some(ColourSeg { start: t, end: t + dur, from: snap, to, easing });
        self.seg1 = None;
    }
}

/// Complete state machine for `HealthDisplay` + `ArgonHealthDisplay`.
struct ArgonHealthState {
    health_bar_value: f64,
    glow_bar_value: f64,
    main_alpha: f64,
    glow_alpha: f64,
    /// Active `TransformTo(healthBarValue, target, dur, OutQuint)`.
    health_bar_anim: Option<(f64, f64, f64, f64)>,
    /// Active `TransformTo(glowBarValue, target, dur, OutQuint)`.
    glow_bar_anim: Option<(f64, f64, f64, f64)>,
    /// Scheduled `resetMissBarDelegate` timestamp (`trigger_t + 500ms`).
    /// `Some(_)` equals `displayingMiss == true`.
    miss_reset_at: Option<f64>,
    pending_miss: bool,
    bar_colour: ColourAnim,
    glow_colour: ColourAnim,
    /// `HealthDisplay.lastValue` for the `Precision.AlmostEquals(..., 0.001)`
    /// `HealthChanged` check.
    last_value: f64,
    /// `HealthDisplay.initialHealthValue` (snapshotted on first update).
    initial_health: Option<f64>,
    init_done: bool,
    init_last_step: i32,
    miss_events_done: usize,
    hit_events_done: usize,
    last_t: f64,
}

impl ArgonHealthState {
    fn new() -> Self {
        Self {
            health_bar_value: 0.0,
            glow_bar_value: 0.0,
            main_alpha: 0.0,
            glow_alpha: 0.0,
            health_bar_anim: None,
            glow_bar_anim: None,
            miss_reset_at: None,
            pending_miss: false,
            bar_colour: ColourAnim::new(ARGON_MAIN_BAR_COLOUR),
            glow_colour: ColourAnim::new(ARGON_MAIN_BAR_GLOW_COLOUR),
            last_value: 0.0,
            initial_health: None,
            init_done: false,
            init_last_step: -1,
            miss_events_done: 0,
            hit_events_done: 0,
            last_t: f64::NEG_INFINITY,
        }
    }

    fn displaying_miss(&self) -> bool {
        self.miss_reset_at.is_some()
    }

    fn flash(&mut self, t: f64) {
        if !self.displaying_miss() {
            self.glow_colour.transform_chain(
                t,
                Colour::WHITE,
                30.0,
                Easing::OutQuint,
                ARGON_MAIN_BAR_GLOW_COLOUR,
                300.0,
                Easing::OutQuint,
            );
        }
    }

    fn trigger_miss_display(&mut self, t: f64) {
        self.miss_reset_at = Some(t + 500.0);
        self.bar_colour.transform_chain(
            t,
            ARGON_MISS_BAR_MID,
            100.0,
            Easing::OutQuint,
            ARGON_MISS_BAR_END,
            800.0,
            Easing::OutQuint,
        );
        self.glow_colour.snap_and_transform(
            t,
            ARGON_MISS_GLOW_START,
            ARGON_MISS_GLOW_END,
            800.0,
            Easing::OutQuint,
        );
    }

    fn finish_miss_display(&mut self, t: f64, current: f64) {
        if !self.displaying_miss() {
            return;
        }
        if current > 0.0 {
            self.bar_colour.transform_to(t, ARGON_MAIN_BAR_COLOUR, 300.0, Easing::In);
            self.glow_colour.transform_to(t, ARGON_MAIN_BAR_GLOW_COLOUR, 300.0, Easing::In);
        }
        self.miss_reset_at = None;
    }

    fn finish_initial_animation(&mut self, t: f64, value: f64) {
        if self.init_done {
            return;
        }
        self.init_done = true;
        self.health_bar_anim = Some((t, t + 500.0, self.health_bar_value, value));
        self.glow_bar_anim = Some((t, t + 250.0, self.glow_bar_value, value));
    }

    fn update(&mut self, miss_times: &[f64], hit_times: &[f64], health: f64, t: f64, rate: f64) {
        // `HUDOverlay` runs on the real-time UI clock (1.0x), while timeline
        // lookups (`miss_times`, `hit_times`) are in map-time `t`. Convert
        // animation clocks/timestamps to real time `rt = t / rate`.
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        let rt = t / rate;
        let cold_start = !self.last_t.is_finite();
        let seek_back = self.last_t.is_finite() && rt < self.last_t;
        if seek_back {
            *self = Self::new();
        }

        // Cold seek directly into mid-song: snap directly to current health
        // instead of replaying the 3s opening animation.
        if (cold_start || seek_back) && rt > 3000.0 {
            self.health_bar_value = health;
            self.glow_bar_value = health;
            self.main_alpha = if health > 0.0 { 1.0 } else { 0.0 };
            self.glow_alpha = if health > 0.0 { 1.0 } else { 0.0 };
            self.last_value = health;
            self.initial_health = Some(health);
            self.init_done = true;
            self.miss_events_done = miss_times.partition_point(|&mt| mt <= t);
            self.hit_events_done = hit_times.partition_point(|&ht| ht <= t);
            self.last_t = rt;
            return;
        }

        let dt = if self.last_t.is_finite() && rt > self.last_t {
            (rt - self.last_t).min(100.0)
        } else {
            0.0
        };
        let initial_health = *self.initial_health.get_or_insert(health);

        // 1. Consume new judgements since previous frame.
        let miss_n = miss_times.partition_point(|&mt| mt <= t);
        if self.miss_events_done > miss_n {
            self.miss_events_done = miss_n;
        }
        let had_new_miss = miss_n > self.miss_events_done;
        let last_miss_t = if had_new_miss { Some(miss_times[miss_n - 1] / rate) } else { None };
        self.miss_events_done = miss_n;
        if had_new_miss {
            self.pending_miss = true;
        }

        let hit_n = hit_times.partition_point(|&ht| ht <= t);
        if self.hit_events_done > hit_n {
            self.hit_events_done = hit_n;
        }
        let last_hit_t = if hit_n > self.hit_events_done {
            Some(hit_times[hit_n - 1] / rate)
        } else {
            None
        };
        self.hit_events_done = hit_n;

        // 2. Fire scheduled 500ms miss-bar reset if due before/at `rt`.
        if let Some(reset_t) = self.miss_reset_at
            && rt >= reset_t
        {
            self.glow_bar_anim = Some((reset_t, reset_t + 300.0, self.glow_bar_value, health));
            self.finish_miss_display(reset_t, health);
        }

        // 3. `HealthDisplay.Update`: opening 20 x 150ms (+0.05) fill, cancelled
        //    if real health leaves `initialHealthValue`.
        let current = if !self.init_done {
            if (health - initial_health).abs() > 1e-9 || initial_health <= 0.0 {
                self.finish_initial_animation(rt, health);
                health
            } else {
                let elapsed = rt.max(0.0);
                let step = (elapsed / 150.0).floor() as i32;
                let init_val = (elapsed / 3000.0 * initial_health).clamp(0.0, initial_health);
                if step > self.init_last_step && step > 0 {
                    self.init_last_step = step;
                    self.flash(rt);
                }
                if init_val >= initial_health - 1e-9 {
                    self.finish_initial_animation(rt, initial_health);
                    initial_health
                } else {
                    init_val
                }
            }
        } else {
            health
        };

        // 4. `HealthDisplay.onNewJudgement` -> `Scheduler.AddOnce(Flash)`.
        if let Some(ht) = last_hit_t {
            self.flash(ht);
        }

        // 5. `HealthDisplay.Update` -> `HealthChanged` when |Δ| > 0.001
        //    (also flush `pending_miss` if health dropped or hit 0 on miss).
        if (self.last_value - current).abs() > 0.001 || self.pending_miss {
            if current >= self.glow_bar_value {
                self.finish_miss_display(rt, current);
            }
            if self.pending_miss {
                self.trigger_miss_display(last_miss_t.unwrap_or(rt));
                self.pending_miss = false;
            }
            self.last_value = current;
        }

        // 6. Active `TransformTo` animations on `healthBarValue` / `glowBarValue`.
        if let Some((a, b, from, to)) = self.health_bar_anim {
            self.health_bar_value = value_at(rt, a, b, from, to, Easing::OutQuint);
            if rt >= b {
                self.health_bar_anim = None;
            }
        }
        if let Some((a, b, from, to)) = self.glow_bar_anim {
            self.glow_bar_value = value_at(rt, a, b, from, to, Easing::OutQuint);
            if rt >= b {
                self.glow_bar_anim = None;
            }
        }

        // 7. `ArgonHealthDisplay.Update`: continuous exponential damping.
        let damp = |prev: f64, target: f64, half_time: f64| -> f64 {
            if dt <= 0.0 {
                return prev;
            }
            prev + (target - prev) * (1.0 - 0.5f64.powf(dt / half_time))
        };
        if self.health_bar_anim.is_none() {
            self.health_bar_value = damp(self.health_bar_value, current, 50.0);
        }
        if !self.displaying_miss() && self.glow_bar_anim.is_none() {
            self.glow_bar_value = damp(self.glow_bar_value, current, 50.0);
        }

        self.main_alpha = damp(self.main_alpha, if current > 0.0 { 1.0 } else { 0.0 }, 40.0);
        self.glow_alpha = damp(self.glow_alpha, if self.glow_bar_value > 0.0 { 1.0 } else { 0.0 }, 40.0);
        self.last_t = rt;
    }
}

fn format_commas(n: u32) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Rolling counter (250ms OutQuad, matching `RollingCounter`).
pub struct Rolling {
    pub display: f64,
    from: f64,
    to: f64,
    start: f64,
}

impl Rolling {
    pub fn new() -> Rolling {
        Rolling { display: 0.0, from: 0.0, to: 0.0, start: f64::NEG_INFINITY }
    }

    /// Pre-seeded counter (`PercentageCounter`'s constructor sets
    /// `Current.Value = DisplayedCount = 1.0`, so the accuracy counter
    /// starts AT 100% instead of rolling 0→100 on the first frames).
    pub fn with_initial(initial: f64) -> Rolling {
        Rolling { display: initial, from: initial, to: initial, start: f64::NEG_INFINITY }
    }

    pub fn set(&mut self, value: f64, t: f64) {
        if value != self.to {
            self.from = self.display;
            self.to = value;
            self.start = t;
        }
    }

    pub fn update(&mut self, t: f64) {
        self.update_with_duration(t, 250.0);
    }

    pub fn update_with_duration(&mut self, t: f64, duration: f64) {
        self.display = value_at(t, self.start, self.start + duration, self.from, self.to, Easing::OutQuad);
    }
}

/// A number rendered with the argon-counter texture digits.
///
/// Lazer's `ArgonCounterSpriteText` advances each glyph by its FULL
/// TEXTURE width minus 2 (`Spacing = (-2, 0)`) - the textures carry their
/// own side padding (digits: a 240-unit box with ~31-unit margins around a
/// 178-unit ink), which is what produces the airy digit spacing. Digits
/// are monospaced to '5' (`FixedWidthReferenceCharacter`) and centred in
/// that slot; the dot's ink sits near the box bottom, so baseline
/// alignment falls out of the box layout. This port lays out the same
/// way: slots are texture-relative, NOT ink-relative.
struct CounterDraw<'a> {
    atlas: &'a crate::draw::Atlas,
    /// Digit INK height in px (the visual digit height).
    digit_h: f32,
}

/// Argon counter digit metrics, in texture pixels (all textures are
/// TEX_BOX tall).
const TEX_BOX: f32 = 240.0;
const DIGIT_INK: f32 = 178.0;
/// `ArgonCounterSpriteText.Spacing = (-2, 0)`.
const COUNTER_SPACING: f32 = -2.0;
///
/// Display size chain (lazer): `FontUsage(font, 1)` (size 1) x
/// `TexturedCharacterGlyph` scale 0.125 (`ArgonCounterTextComponent.GlyphStore`)
/// against the raw 240px texture (`TextureStore.ScaleAdjust` does not divide
/// `texture.Width`) -> each digit renders as a 240*0.125 = 30-unit BOX with a
/// 178/240 share of it as INK, advancing 30-2 = 28 units. Every argon counter
/// size below derives from that one number.
const COUNTER_BOX: f32 = 30.0;
const COUNTER_INK: f32 = COUNTER_BOX * (DIGIT_INK / TEX_BOX);

/// `ArgonCounterTextComponent.WireframeOpacity = 0.25f`.
const WIREFRAME_OPACITY: f32 = 0.25;

impl<'a> CounterDraw<'a> {
    fn region_for(c: char) -> Region {
        match c {
            '.' => Region::CounterDot,
            '%' => Region::CounterPercent,
            'x' | 'X' => Region::CounterX,
            '#' => Region::CounterWireframe,
            _ => Region::CounterDigit(c as u8),
        }
    }

    /// Scale from texture px to screen px.
    fn k(&self) -> f32 {
        self.digit_h / DIGIT_INK
    }

    /// Texture width (atlas px) of glyph `c`.
    fn tex_w(&self, c: char) -> f32 {
        let r = self.atlas.region_rect(Self::region_for(c));
        r.x1 - r.x0
    }

    /// Inter-glyph spacing in screen px (`ArgonCounterSpriteText.Spacing = (-2, 0)`
    /// in `COUNTER_BOX = 30` display units, equivalent to `-16` texture px).
    fn spacing_px(&self, scale: f32) -> f32 {
        COUNTER_SPACING * (TEX_BOX / COUNTER_BOX) * self.k() * scale
    }

    /// Individual glyph slot width without inter-glyph spacing: digits and
    /// wireframe boxes are monospaced to `'5'`'s texture width.
    fn glyph_w(&self, c: char, scale: f32) -> f32 {
        let base = if c == '#' || c.is_ascii_digit() { self.tex_w('5') } else { self.tex_w(c) };
        base * self.k() * scale
    }

    fn run_width(&self, text: &str, scale: f32) -> f32 {
        let mut count = 0usize;
        let mut w = 0.0f32;
        for c in text.chars() {
            w += self.glyph_w(c, scale);
            count += 1;
        }
        w + (count.saturating_sub(1) as f32) * self.spacing_px(scale)
    }

    /// Draws one glyph's full texture with its TOP-LEFT at (pen_x, top_y)
    /// (`scale` shrinks the glyph, e.g. accuracy decimals). Digits are
    /// centred in their monospaced slot. Returns the glyph width (caller adds
    /// inter-glyph spacing between characters).
    fn place_top(
        &self,
        list: &mut DrawList,
        region: Region,
        pen_x: f32,
        top_y: f32,
        scale: f32,
        colour: Colour,
        blend: Blend,
        centre_in_slot: bool,
    ) -> f32 {
        let rect = self.atlas.region_rect(region);
        let k = self.k() * scale;
        let tw = (rect.x1 - rect.x0) * k;
        let th = (rect.y1 - rect.y0) * k;
        let slot = if centre_in_slot {
            self.tex_w('5') * k
        } else {
            tw
        };
        let x = if centre_in_slot { pen_x + (slot - tw) * 0.5 } else { pen_x };
        let centre = [x + tw * 0.5, top_y + th * 0.5];
        crate::draw::DrawList::image(list, self.atlas, region, centre, [tw, th], 0.0, colour, blend);
        slot
    }

    /// Draw right-aligned with the run ending at `right_x`, texture TOP edges
    /// at `top_y` (FillFlow top-aligned components, like `ArgonAccuracyCounter`).
    /// Returns the total width.
    fn draw_top(
        &self,
        list: &mut DrawList,
        text: &str,
        right_x: f32,
        top_y: f32,
        scale: f32,
        colour: Colour,
        blend: Blend,
    ) -> f32 {
        let total = self.run_width(text, scale);
        let sp = self.spacing_px(scale);
        let mut pen = right_x - total;
        for c in text.chars() {
            let region = Self::region_for(c);
            let is_fixed = c == '#' || c.is_ascii_digit();
            pen += self.place_top(list, region, pen, top_y, scale, colour, blend, is_fixed) + sp;
        }
        total
    }

    /// Draws `wire` (`#` wireframe boxes) at `WIREFRAME_OPACITY` behind `text`,
    /// both right-aligned to `right_x` with top at `top_y`.
    fn draw_top_with_wireframe(
        &self,
        list: &mut DrawList,
        text: &str,
        wire: &str,
        right_x: f32,
        top_y: f32,
        scale: f32,
        colour: Colour,
        blend: Blend,
    ) -> f32 {
        if !wire.is_empty() {
            let wire_col = Colour {
                r: colour.r,
                g: colour.g,
                b: colour.b,
                a: colour.a * WIREFRAME_OPACITY,
            };
            self.draw_top(list, wire, right_x, top_y, scale, wire_col, blend);
        }
        self.draw_top(list, text, right_x, top_y, scale, colour, blend)
    }

    /// Draw right-aligned with `wire` at `WIREFRAME_OPACITY` behind `text`,
    /// vertically centred at `cy` (`ArgonScoreCounter`).
    fn draw_right_with_wireframe(
        &self,
        list: &mut DrawList,
        text: &str,
        wire: &str,
        right_x: f32,
        cy: f32,
        scale: f32,
        colour: Colour,
        blend: Blend,
    ) -> f32 {
        let top_y = cy - self.k() * scale * TEX_BOX * 0.5;
        self.draw_top_with_wireframe(list, text, wire, right_x, top_y, scale, colour, blend)
    }
}

/// Stateless exact `ArgonKeyCounter` evaluator (`ArgonKeyCounter.cs:114-138`):
/// returns `(indicator_alpha, indicator_y_off, name_white_mix)` at map time `t`
/// (with real-time UI clock `rt = t / rate`) from exact per-key replay transitions.
/// Zero allocations, `O(log F)` lookup + bounded backward scan to the last
/// settled gap (`>= 250ms` off / `>= 70ms` on real time).
pub(crate) fn argon_key_state_at(transitions: &[KeyTransition], t: f64, rate: f64) -> (f64, f64, f64) {
    const MAX_BACK: usize = 32;
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let end = transitions.partition_point(|e| e.time <= t);
    if end == 0 {
        return (0.5, 0.0, 0.0);
    }

    let floor = end.saturating_sub(MAX_BACK);
    let mut start = end - 1;
    let mut seed = (0.5, 0.0, 0.0);
    while start > floor {
        let prev = transitions[start - 1];
        let gap = (transitions[start].time - prev.time) / rate;
        if prev.pressed && gap >= 70.0 {
            seed = (1.0, 4.0, 1.0);
            break;
        } else if !prev.pressed && gap >= 250.0 {
            seed = (0.5, 0.0, 0.0);
            break;
        }
        start -= 1;
    }
    if start == floor && floor > 0 {
        seed = if transitions[floor - 1].pressed { (1.0, 4.0, 1.0) } else { (0.5, 0.0, 0.0) };
    }

    let rt = t / rate;
    let (mut alpha, mut y_off, mut name_mix) = seed;
    for i in start..end {
        let ev = transitions[i];
        let ev_t = ev.time / rate;
        let next_t = if i + 1 < end { transitions[i + 1].time / rate } else { rt };
        if ev.pressed {
            alpha = value_at(next_t, ev_t, ev_t + 10.0, alpha, 1.0, Easing::OutQuint);
            y_off = value_at(next_t, ev_t + 10.0, ev_t + 70.0, 0.0, 4.0, Easing::OutQuint);
            name_mix = value_at(next_t, ev_t, ev_t + 10.0, name_mix, 1.0, Easing::OutQuint);
        } else {
            alpha = value_at(next_t, ev_t, ev_t + 250.0, alpha, 0.5, Easing::OutQuart);
            y_off = value_at(next_t, ev_t, ev_t + 250.0, y_off, 0.0, Easing::OutQuart);
            name_mix = value_at(next_t, ev_t, ev_t + 200.0, name_mix, 0.0, Easing::OutQuart);
        }
    }
    (alpha, y_off, name_mix)
}

/// Single active/released bar state for [`flow_bars_at`] (`FlowKeyCounter.FlowBar`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlowBarState {
    /// Bottom Y offset relative to the flow container's bottom edge in `[-1.0, 0.0]`.
    pub rel_y: f32,
    /// Height relative to the flow container's height in `[0.0, 1.0]`.
    pub rel_h: f32,
    /// Opacity (`1.0` while held, easing to `0.8` over 250ms `OutQuart` on release).
    pub alpha: f32,
}

/// Stateless exact `FlowKeyCounter` evaluator (`osu!lazer` PR #38760):
/// returns all visible bars for a single key column at map time `t` (real-time
/// UI clock `rt = t / rate`) from exact per-key replay transitions.
pub(crate) fn flow_bars_at(
    transitions: &[KeyTransition],
    t: f64,
    rate: f64,
    duration_ms: f64,
) -> Vec<FlowBarState> {
    let d = duration_ms.clamp(250.0, 4000.0);
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let end = transitions.partition_point(|e| e.time <= t);
    if end == 0 {
        return Vec::new();
    }

    let cutoff = t - d * rate;
    let mut start = transitions.partition_point(|e| e.time <= cutoff);
    // Include an already-held press that started before `cutoff` and either
    // is still held or was released within the visible window.
    if start > 0 && transitions[start - 1].pressed {
        start -= 1;
    }

    let rt = t / rate;
    let mut out = Vec::new();
    for i in start..end {
        if !transitions[i].pressed {
            continue;
        }
        let rt_press = transitions[i].time / rate;
        let rt_rel = transitions
            .get(i + 1)
            .filter(|e| !e.pressed && e.time <= t)
            .map(|e| e.time / rate);

        let (rel_y, rel_h, alpha) = match rt_rel {
            None => (
                0.0f32,
                ((rt - rt_press) / d).clamp(0.0, 1.0) as f32,
                1.0f32,
            ),
            Some(rel_t) => {
                let age = rt - rel_t;
                if age >= d {
                    continue;
                }
                let h = ((rel_t - rt_press) / d).clamp(0.0, 1.0) as f32;
                let y = -(age / d) as f32;
                let a = value_at(rt, rel_t, rel_t + 250.0, 1.0, 0.8, Easing::OutQuart) as f32;
                (y, h, a)
            }
        };

        if rel_h > 0.0 {
            out.push(FlowBarState { rel_y, rel_h, alpha });
        }
    }
    out
}

/// Stateless exact `LegacyKeyCounter` evaluator (`LegacyKeyCounter.cs:102-131`):
/// returns `(pressed, scale, count, name_alpha, count_alpha)` at map time `t`
/// (with real-time UI clock `rt = t / rate`).
pub(crate) fn legacy_key_state_at(transitions: &[KeyTransition], t: f64, rate: f64) -> (bool, f32, u32, f32, f32) {
    const MAX_BACK: usize = 32;
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let end = transitions.partition_point(|e| e.time <= t);
    if end == 0 {
        return (false, 1.0, 0, 1.0, 0.0);
    }

    let rt = t / rate;
    let pressed = end % 2 == 1;
    let count = ((end + 1) / 2) as u32;
    let first_t = transitions[0].time / rate;
    let name_alpha = value_at(rt, first_t, first_t + 160.0, 1.0, 0.0, Easing::Out) as f32;
    let count_alpha = value_at(rt, first_t, first_t + 160.0, 0.0, 1.0, Easing::Out) as f32;

    let floor = end.saturating_sub(MAX_BACK);
    let mut start = end - 1;
    let mut scale = 1.0;
    while start > floor {
        let prev = transitions[start - 1];
        if (transitions[start].time - prev.time) / rate >= 160.0 {
            scale = if prev.pressed { 0.8 } else { 1.0 };
            break;
        }
        start -= 1;
    }
    if start == floor && floor > 0 {
        scale = if transitions[floor - 1].pressed { 0.8 } else { 1.0 };
    }

    for i in start..end {
        let ev = transitions[i];
        let ev_t = ev.time / rate;
        let next_t = if i + 1 < end { transitions[i + 1].time / rate } else { rt };
        let target = if ev.pressed { 0.8 } else { 1.0 };
        scale = value_at(next_t, ev_t, ev_t + 160.0, scale, target, Easing::Out);
    }

    (pressed, scale as f32, count, name_alpha, count_alpha)
}

const SONG_PROGRESS_BUCKETS: usize = 200;

pub(crate) struct SongProgressCache {
    objects_ptr: usize,
    objects_len: usize,
    pub(crate) first_hit: f64,
    pub(crate) last_hit: f64,
    pub(crate) classic_tiers: [u8; SONG_PROGRESS_BUCKETS],
}

const STRAIN_GRAPH_SECTIONS: usize = 32;
const STRAIN_GRAPH_SAMPLES: usize = 128;

pub(crate) struct StrainGraphCache {
    objects_ptr: usize,
    objects_len: usize,
    pub(crate) start_time: f64,
    pub(crate) end_time: f64,
    /// Smoothed normalized difficulty wave heights in `[0.06, 1.0]`.
    pub(crate) samples: Vec<f32>,
}

fn eval_monotone_cubic(xs: &[f32], ys: &[f32], x: f32) -> f32 {
    let n = xs.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 || x <= xs[0] {
        return ys[0];
    }
    if x >= xs[n - 1] {
        return ys[n - 1];
    }

    // Secant slopes + Fritsch-Carlson tangent clamps.
    let mut d = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let dx = (xs[i + 1] - xs[i]).max(1e-6);
        d.push((ys[i + 1] - ys[i]) / dx);
    }
    let mut m = vec![0.0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        if d[i - 1] * d[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            m[i] = (d[i - 1] + d[i]) * 0.5;
        }
    }
    for i in 0..n - 1 {
        if d[i].abs() < 1e-6 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
        } else {
            let a = m[i] / d[i];
            let b = m[i + 1] / d[i];
            let s = a * a + b * b;
            if s > 9.0 {
                let t = 3.0 / s.sqrt();
                m[i] = t * a * d[i];
                m[i + 1] = t * b * d[i];
            }
        }
    }

    let idx = xs.partition_point(|&xk| xk <= x).saturating_sub(1).min(n - 2);
    let h = (xs[idx + 1] - xs[idx]).max(1e-6);
    let t = ((x - xs[idx]) / h).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    (h00 * ys[idx] + h10 * h * m[idx] + h01 * ys[idx + 1] + h11 * h * m[idx + 1]).max(0.0)
}

pub(crate) fn build_strain_graph_cache(game: &GameData) -> StrainGraphCache {
    let first_hit = game.objects.first().map(|o| o.start_time).unwrap_or(0.0);
    let last_hit = game
        .objects
        .iter()
        .map(|o| o.end_time)
        .fold(first_hit, f64::max);
    let span = (last_hit - first_hit).max(1.0);

    let has_strains = !game.strain_aim_pts.is_empty()
        || !game.strain_speed_pts.is_empty()
        || !game.strain_reading_pts.is_empty();

    let mut bucket_peaks = [0.0f32; STRAIN_GRAPH_SECTIONS];
    if has_strains {
        let accumulate = |pts: &[(f64, f64)], weight: f32, out: &mut [f32], w_out: &mut [f32]| {
            let max_v = pts.iter().map(|p| p.1).fold(0.0f64, f64::max);
            if max_v <= 1e-9 {
                return;
            }
            let mut local = [0.0f32; STRAIN_GRAPH_SECTIONS];
            for &(t, v) in pts {
                let u = ((t - first_hit) / span).clamp(0.0, 1.0);
                let b = ((u * STRAIN_GRAPH_SECTIONS as f64) as usize).min(STRAIN_GRAPH_SECTIONS - 1);
                local[b] = local[b].max((v / max_v) as f32);
            }
            for i in 0..STRAIN_GRAPH_SECTIONS {
                if local[i] > 0.0 {
                    out[i] += local[i] * weight;
                    w_out[i] += weight;
                }
            }
        };
        let mut weighted = [0.0f32; STRAIN_GRAPH_SECTIONS];
        let mut weights = [0.0f32; STRAIN_GRAPH_SECTIONS];
        accumulate(&game.strain_aim_pts, 0.55, &mut weighted, &mut weights);
        accumulate(&game.strain_speed_pts, 0.45, &mut weighted, &mut weights);
        accumulate(&game.strain_reading_pts, 0.25, &mut weighted, &mut weights);
        for i in 0..STRAIN_GRAPH_SECTIONS {
            if weights[i] > 0.0 {
                bucket_peaks[i] = weighted[i] / weights[i];
            }
        }
    } else {
        for o in &game.objects {
            let s_b = (((o.start_time - first_hit) / span) * STRAIN_GRAPH_SECTIONS as f64)
                .clamp(0.0, (STRAIN_GRAPH_SECTIONS - 1) as f64) as usize;
            let e_b = (((o.end_time.max(o.start_time) - first_hit) / span) * STRAIN_GRAPH_SECTIONS as f64)
                .clamp(s_b as f64, (STRAIN_GRAPH_SECTIONS - 1) as f64) as usize;
            for b in &mut bucket_peaks[s_b..=e_b] {
                *b += 1.0;
            }
        }
    }

    let max_b = bucket_peaks.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    for b in &mut bucket_peaks {
        *b = (*b / max_b).clamp(0.0, 1.0);
    }

    let xs: Vec<f32> = (0..STRAIN_GRAPH_SECTIONS)
        .map(|i| i as f32 / (STRAIN_GRAPH_SECTIONS - 1) as f32)
        .collect();
    let mut raw_samples = Vec::with_capacity(STRAIN_GRAPH_SAMPLES);
    for i in 0..STRAIN_GRAPH_SAMPLES {
        let u = i as f32 / (STRAIN_GRAPH_SAMPLES - 1) as f32;
        raw_samples.push(eval_monotone_cubic(&xs, &bucket_peaks, u));
    }
    let peak = raw_samples.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let samples = raw_samples
        .into_iter()
        .map(|v| 0.06 + 0.94 * (v / peak).clamp(0.0, 1.0).powf(1.7))
        .collect();

    StrainGraphCache {
        objects_ptr: game.objects.as_ptr() as usize,
        objects_len: game.objects.len(),
        start_time: first_hit,
        end_time: last_hit,
        samples,
    }
}

pub(crate) fn build_song_progress_cache(game: &GameData) -> SongProgressCache {
    let first_hit = game.objects.first().map(|o| o.start_time).unwrap_or(0.0);
    let last_hit = game
        .objects
        .iter()
        .map(|o| o.end_time)
        .fold(first_hit, f64::max);

    // Classic density tiers (`ArgonSongProgressGraph.cs:30-55` + `SegmentedGraph.cs:96-119`).
    let mut raw_density = [0u32; SONG_PROGRESS_BUCKETS];
    let interval = (last_hit - first_hit + 1.0) / SONG_PROGRESS_BUCKETS as f64;
    for o in &game.objects {
        let start_i = (((o.start_time - first_hit) / interval) as isize)
            .clamp(0, (SONG_PROGRESS_BUCKETS - 1) as isize) as usize;
        let end_i = (((o.end_time.max(o.start_time) - first_hit) / interval) as isize)
            .clamp(start_i as isize, (SONG_PROGRESS_BUCKETS - 1) as isize) as usize;
        for slot in &mut raw_density[start_i..=end_i] {
            *slot += 1;
        }
    }
    let max_d = raw_density.iter().copied().max().unwrap_or(0).max(1) as f32;
    let mut classic_tiers = [0u8; SONG_PROGRESS_BUCKETS];
    for (i, &d) in raw_density.iter().enumerate() {
        classic_tiers[i] = ((d as f32 / max_d) * 5.0).floor().min(5.0) as u8;
    }

    SongProgressCache {
        objects_ptr: game.objects.as_ptr() as usize,
        objects_len: game.objects.len(),
        first_hit,
        last_hit,
        classic_tiers,
    }
}

/// `SongProgressInfo.formatTime` (`-?M:SS`).
pub(crate) fn format_song_time(ms: f64) -> String {
    let neg = ms < 0.0;
    let total_secs = (ms.abs() / 1000.0).floor() as u64;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if neg {
        format!("-{mins}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Sliderbreak (`SB`) counter row override in `ArgonJudgementCounterDisplay`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SbCounterMode {
    /// Show the `SB` row automatically for stable/classic replays (`game.classic == true`),
    /// and hide it for lazer/autoplay replays (default).
    #[default]
    Auto,
    /// Force the `SB` row on regardless of replay type.
    On,
    /// Force the `SB` row off even for stable/classic replays.
    Off,
}

pub struct HudState {
    /// Whether the whole gameplay HUD (score/acc/combo/health/UR bar/key
    /// overlay/PP counter) renders. Default on; `--no-hud` turns it off.
    pub visible: bool,
    score: Rolling,
    acc: Rolling,
    /// Live BPM counter (`TimingPointAt(t).BPM * rate`): int, 250ms roll,
    /// rendered directly below Accuracy. Default on.
    pub bpm_display: bool,
    bpm: Rolling,
    bpm_seeded: bool,
    /// Live Argon Pro judgement counters (`ArgonJudgementCounterDisplay`:
    /// GREAT / OK / MEH / MISS vertically stacked on the centre-left). Default on.
    pub judgement_counter: bool,
    /// Optional 5th `SB` (sliderbreak) row inside `ArgonJudgementCounterDisplay`.
    /// Default [`SbCounterMode::Auto`]: auto-enabled for stable/classic replays
    /// (`game.classic == true`) and hidden for lazer/autoplay replays.
    pub slider_break_counter: SbCounterMode,
    /// Live PP counter (`ArgonPerformancePointsCounter`: int, 250ms roll).
    pp: Rolling,
    /// Whether the live PP counter renders (directly below BPM / Accuracy;
    /// lazer's legacy-skin HUD ships no PP counter, the renderer shows it
    /// for every skin by default).
    pub pp_display: bool,
    /// Argon Pro bottom song progress bar (`ArgonSongProgress`). Default on
    /// when not using the legacy top-right song progress pie.
    pub song_progress: bool,
    /// Argon Pro wavy difficulty/strain-graph progress overlay with Miss/SB markers.
    /// Default on.
    pub strain_graph: bool,
    /// Vertical-stacked osu!lazer style player avatar + single-line username on
    /// the upper-left margin (enabled by `--showcase` or `--hud-avatar on`).
    /// Auto-positions below `DIFFICULTY` (`strain_graph`) when active so there
    /// is never an overlap with either `DIFFICULTY` or `ArgonJudgementCounterDisplay`.
    pub show_player_avatar: bool,
    /// Optional player name override for the HUD avatar badge (defaults to `game.player`).
    pub player_name_override: Option<String>,
    song_progress_display: f64,
    song_progress_last_rt: f64,
    song_progress_cache: Option<SongProgressCache>,
    strain_graph_cache: Option<StrainGraphCache>,
    ur_bar_y: f32,
    /// Displayed combo digits (`RollingCounter<int>`: 250ms OutQuad roll).
    combo_roll: Rolling,
    combo_scale_anim: Option<(f64, f64, f64, f64, Easing)>,
    /// Live combo scale, advanced every frame.
    combo_scale_now: f64,
    last_combo: i32,
    last_combo_time: f64,
    /// Miss colour flash (`FlashColour(Color4.Red, 2000, OutQuint)`): a
    /// one-shot transform that runs its full 2000ms even as the combo
    /// climbs again, so it is tracked independently of the live combo.
    combo_flash: Option<f64>,
    /// `game.score_events` consumed so far by the combo state machines
    /// (`l_combo` / argon scale + flash): lazer's `BindValueChanged`
    /// callbacks fire for EVERY intermediate value, and a miss's
    /// `combo == 0` tick shares its timestamp with the following +1, so
    /// consuming only the per-frame final value would skip it entirely.
    combo_events_done: usize,
    /// Argon health bar (`HealthDisplay` + `ArgonHealthDisplay` state machine).
    argon_hp: ArgonHealthState,
    /// Low-health red edge overlay (`FailingLayer`).
    failing_alpha: f64,
    failing_last_t: f64,
    classic_score: bool,
    /// UR bar (`BarHitErrorMeter` port): time of the first timed hit (starts
    /// the axis growth / marker / arrow appear animations).
    ur_first_t: Option<f64>,
    /// Exponential moving average of hit offsets (`floatingAverage`, 0.9/0.1).
    ur_ema: f64,
    /// Arrow slide animation (start, from ms, to ms), 800ms OutQuint.
    ur_arrow_anim: Option<(f64, f64, f64)>,
    /// Number of ur_events consumed so far.
    ur_processed: usize,
    /// Whether the whole UR bar (ticks/marker/arrow/number) renders.
    pub ur_bar: bool,
    /// Live hit-offset heatmap overlay (the results screen's
    /// `AccuracyHeatmap` as a gameplay HUD element): accumulates every
    /// circle judgement up to the current time — green dots inside the
    /// inner circle (position offset relative to the approach
    /// direction), red x-marks outside (misses). Default off. lazer has
    /// no gameplay position for it (it only exists as a results-screen
    /// `StatisticItem`), so it hangs BELOW THE PP COUNTER in the
    /// top-right column.
    pub offset_heatmap: bool,
    /// Whether the UR bar's window guide lines (colour axis) render
    /// (only visible when `ur_bar` is on).
    pub ur_guides: bool,
    /// Key overlay (Z/X/C tap display, lazer `ArgonKeyCounterDisplay`).
    pub key_overlay: bool,
    /// Flowing key press waterfall bars above the key counter
    /// (`FlowKeyCounterDisplay`, lazer PR #38760). Default off.
    pub key_flow: bool,
    /// Flow traversal / growth duration in real-time milliseconds (`250..=4000`, default 500).
    pub key_flow_duration_ms: f64,
    /// Force the Argon HUD even with a user legacy skin
    /// (`--argon-hud`; the legacy HUD is the default when a skin
    /// provides its pieces).
    pub argon_hud: bool,
    /// Resolved legacy-skin HUD pieces (built on first use while a
    /// legacy skin is active).
    legacy: Option<LegacyHud>,
    /// Legacy counters (proportional rolls) + combo/health anim state.
    l_score: PropRoll,
    l_acc: PropRoll,
    l_combo: LegacyCombo,
    l_health: LegacyHealth,
    /// Digit run height (HUD units) of the last legacy score draw - the
    /// accuracy counter sits below it (`LegacySkin`'s MainHUD container
    /// aligns the two).
    l_score_h: f32,
    /// Digit run height of the last legacy accuracy draw - the PP counter
    /// hangs below it.
    l_acc_h: f32,
    /// Scaled quad width of the last legacy accuracy draw (framework
    /// `TextBuilder.Bounds` semantics) - the song-progress circle anchors
    /// to it (`LegacySkin`'s MainHUD callback).
    l_acc_w: f32,
}

impl HudState {
    pub fn new() -> HudState {
        HudState {
            visible: true,
            score: Rolling::new(),
            acc: Rolling::with_initial(100.0),
            pp: Rolling::new(),
            pp_display: true,
            bpm_display: true,
            bpm: Rolling::new(),
            bpm_seeded: false,
            judgement_counter: true,
            slider_break_counter: SbCounterMode::Auto,
            song_progress: true,
            strain_graph: true,
            show_player_avatar: false,
            player_name_override: None,
            song_progress_display: 0.0,
            song_progress_last_rt: f64::NEG_INFINITY,
            song_progress_cache: None,
            strain_graph_cache: None,
            ur_bar_y: 736.0,
            combo_roll: Rolling::new(),
            combo_scale_anim: None,
            combo_scale_now: 1.0,
            last_combo: 0,
            last_combo_time: f64::NEG_INFINITY,
            combo_flash: None,
            combo_events_done: 0,
            argon_hp: ArgonHealthState::new(),
            failing_alpha: 0.0,
            failing_last_t: f64::NEG_INFINITY,
            classic_score: false,
            ur_first_t: None,
            ur_ema: 0.0,
            ur_arrow_anim: None,
            ur_processed: 0,
            ur_bar: true,
            offset_heatmap: false,
            ur_guides: true,
            key_overlay: true,
            key_flow: false,
            key_flow_duration_ms: 500.0,
            argon_hud: false,
            legacy: None,
            l_score: PropRoll::new(0.0),
            l_acc: PropRoll::new(1.0),
            l_combo: LegacyCombo::new(),
            l_health: LegacyHealth::new(),
            l_score_h: 0.0,
            l_acc_h: 0.0,
            l_acc_w: 0.0,
        }
    }

    /// Hot-swap hook (see `SceneState::invalidate_skin_cache`): drop the
    /// resolved legacy HUD pieces; they re-resolve against the new
    /// skin/atlas on the next frame.
    pub fn invalidate_skin_cache(&mut self) {
        self.legacy = None;
    }

    pub fn use_classic_score(&mut self) {
        self.classic_score = true;
    }

    /// 实时预览用:双向切换经典分/standardised 计分显示。
    pub fn set_classic_score(&mut self, enabled: bool) {
        self.classic_score = enabled;
    }

    /// Whether the score displays use the classic (stable) total.
    pub fn is_classic_score(&self) -> bool {
        self.classic_score
    }

    pub fn draw(
        &mut self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        m: &Mapper,
        t: f64,
    ) {
        // `--no-hud`: the whole gameplay HUD is skipped; the playfield
        // (objects, cursor, judgement bursts) still renders.
        if !self.visible {
            return;
        }

        // `HUDOverlay` lives under `GameplayClockContainer` without overriding
        // `Clock`, so every HUD animation/transform runs on the real-time UI
        // clock (`rt = t / rate`) while timeline lookups stay in map time `t`.
        let rate = if game.rate.is_finite() && game.rate > 0.0 { game.rate } else { 1.0 };
        let rt = t / rate;

        // `FailingLayer` (first child of `HUDOverlay`, behind HUD counters
        // and health bar): additive red screen-edge glow below 20% HP.
        let health = health_at(game, t);
        self.draw_failing_layer(list, m, health, rt);

        // Latest score state at/before t (full judgement timeline).
        let mut score = 0i64;
        let mut combo = 0i32;
        let mut accuracy = 1.0f64;
        for ev in &game.score_events {
            if ev.time > t {
                break;
            }
            score = if self.classic_score { ev.classic_score } else { ev.score };
            combo = ev.combo;
            accuracy = ev.accuracy;
        }

        // Legacy-skin HUD pieces, built once per render (missing pieces
        // keep their argon fallbacks per element).
        let use_legacy = !self.argon_hud && assets.skin.is_legacy();
        if use_legacy && self.legacy.is_none() {
            self.legacy = Some(LegacyHud::resolve(assets.skin));
        }
        let legacy_score = use_legacy && self.legacy.as_ref().is_some_and(|l| l.score.is_some());
        let legacy_acc = use_legacy && self.legacy.as_ref().is_some_and(|l| l.score.is_some());
        let legacy_combo = use_legacy && self.legacy.as_ref().is_some_and(|l| l.combo.is_some());
        let legacy_health = use_legacy && self.legacy.as_ref().is_some_and(|l| l.health_bg.is_some() && l.health_fill.is_some());
        let legacy_keys = use_legacy && self.legacy.as_ref().is_some_and(|l| l.input_bg.is_some() || l.input_key.is_some());

        // --- Score counter --------------------------------------------------
        self.score.set(score as f64, rt);
        self.score.update(rt);

        if legacy_score {
            self.draw_legacy_score(assets, list, m, score, rt);
        } else {
            // Wedge pieces (380x72, shear 0.8, #66CCFF 0->0.25 gradient, two
            // pieces offset by (4,5), positioned at (-50,15) virtual).
            draw_wedge(list, m, [-50.0, 15.0]);
            draw_wedge(list, m, [-50.0 + 4.0, 15.0 + 5.0]);

            let cd = CounterDraw { atlas: assets.atlas, digit_h: COUNTER_INK * m.virt };
            // `score.Position = (components_x_offset + 200, wedge.Y + 30)` with
            // Origin TopRight: the glyph BOX top-left sits at (250, 50), box
            // 30 units tall -> centre 65. The digit ink carries a 31/240 side
            // margin, so the assembly is nudged right by it to land the INK
            // right edge on 250.
            let right = m.virt([250.0, 0.0])[0] + 32.0 * cd.k();
            let cy = m.virt([0.0, 50.0 + COUNTER_BOX * 0.5])[1];
            // `ArgonScoreCounter` (`ArgonScoreCounter.cs:20-73`): NO leading zero digits;
            // minimum 6 slots (standardised) or 8 slots (classic) filled by
            // `argon-counter-wireframes` at 0.25 opacity behind active digits.
            // Scale down proportionally if 9+ classic digits would overflow the left edge.
            let digits = if self.classic_score { 8 } else { 6 };
            let score_text = format!("{}", self.score.display.round().max(0.0) as i64);
            let wire = "#".repeat(score_text.len().max(digits));
            let wire_w = cd.run_width(&wire, 1.0);
            let max_w = (250.0 - 12.0) * m.virt;
            let score_scale = if wire_w > max_w && wire_w > 0.0 {
                max_w / wire_w
            } else {
                1.0
            };
            cd.draw_right_with_wireframe(
                list,
                &score_text,
                &wire,
                right,
                cy,
                score_scale,
                Colour::WHITE,
                Blend::Alpha,
            );
        }

        // --- Accuracy counter --------------------------------------------------
        // Exact `ArgonAccuracyCounter` layout (`ArgonSkin.cs:222`,
        // `ArgonAccuracyCounter.cs:67-108`, `ShowLabel = true`):
        // - TopRight at `(-20, 20)`.
        // - Horizontal FillFlow: `[whole (with "ACCURACY" label, Y=12)]`,
        //   `[".##" scale 0.5, margin-top 12*2+4 = 28 -> +2 below digits top]`,
        //   `["%" scale 1.0, margin-top 12]`.
        self.acc.set(accuracy * 100.0, rt);
        self.acc.update(rt);
        if legacy_acc {
            self.draw_legacy_accuracy(assets, list, m, accuracy, rt);
        } else {
            let acc_cd = CounterDraw { atlas: assets.atlas, digit_h: COUNTER_INK * m.virt };
            let acc_right = m.screen_w - 20.0 * m.virt;
            let acc_top = m.virt([0.0, 20.0])[1];
            let digits_top = acc_top + 12.0 * m.virt;

            let (whole_s, frac_s) = format_argon_accuracy(self.acc.display);

            let w_pct = acc_cd.run_width("%", 1.0);
            let w_frac = acc_cd.run_width(".##", 0.5).max(acc_cd.run_width(&frac_s, 0.5));
            let w_whole = acc_cd.run_width("###", 1.0).max(acc_cd.run_width(&whole_s, 1.0));

            let label_size = 12.0 * m.virt;
            let (lw, ltop, lbot) = ttf_measure(assets.bold, "ACCURACY", label_size, 0.0);
            let whole_box_w = w_whole.max(lw + 2.5 * m.virt);

            let pct_right = acc_right;
            let frac_right = pct_right - w_pct;
            let whole_right = frac_right - w_frac;
            let whole_left = whole_right - whole_box_w;

            // `"ACCURACY"` label (`OsuFont.Torus.With(size: 12, Bold)`, `Blue0`,
            // `Margin.Left = 2.5`) aligned to the TopLeft of `wholePart`.
            let label_baseline = acc_top + (assets.bold.metrics.0 / 100.0) * label_size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                "ACCURACY",
                [whole_left + 2.5 * m.virt + lw * 0.5, label_baseline + (ltop + lbot) * 0.5],
                label_size,
                Colour::from_hex(0x99DDFF),
                0.0,
                Blend::Alpha,
            );

            acc_cd.draw_top_with_wireframe(list, "%", "#", pct_right, digits_top, 1.0, Colour::WHITE, Blend::Alpha);
            acc_cd.draw_top_with_wireframe(
                list,
                &frac_s,
                ".##",
                frac_right,
                digits_top + 2.0 * m.virt,
                0.5,
                Colour::WHITE,
                Blend::Alpha,
            );
            acc_cd.draw_top_with_wireframe(
                list,
                &whole_s,
                "###",
                whole_right,
                digits_top,
                1.0,
                Colour::WHITE,
                Blend::Alpha,
            );
        }

        // --- BPM counter (osu!lazer `BPMCounter`, right below Accuracy) --------
        // Right-aligned flow `[digits (Venera 16 fixedWidth)] + 2px + ["BPM" (Venera 8)]`
        // in `OsuColour.BlueLighter (#DDFFFF)`, 375ms OutQuad rolling.
        if self.bpm_display && !game.timing_points.is_empty() {
            let v = m.virt;
            let live_bpm = game.bpm_at(t).round();
            if !self.bpm_seeded
                || (self.song_progress_last_rt.is_finite()
                    && (rt < self.song_progress_last_rt - 100.0
                        || rt - self.song_progress_last_rt > 500.0))
            {
                self.bpm = Rolling::with_initial(live_bpm);
                self.bpm_seeded = true;
            } else {
                self.bpm.set(live_bpm, rt);
                self.bpm.update_with_duration(rt, 375.0);
            }

            let (right, top) = if legacy_acc {
                (
                    m.screen_w - 17.0 * v,
                    m.virt([0.0, self.l_score_h + 9.0 + self.l_acc_h + 10.0])[1],
                )
            } else {
                (
                    m.screen_w - 20.0 * v,
                    m.virt([0.0, 20.0 + 12.0 + COUNTER_BOX + 10.0])[1],
                )
            };
            let text = format!("{}", self.bpm.display.round().max(0.0) as i64);
            draw_venera_suffixed_count(
                list,
                assets,
                &text,
                "BPM",
                right,
                top,
                v,
                Colour::from_hex(0xDDFFFF),
            );
        }

        // --- PP counter (`ArgonPerformancePointsCounter`, below BPM / Accuracy) -
        // Live PP off the gradual timeline, rounded to int (`Math.Round`
        // AwayFromZero) with the same 250ms roll as the other counters.
        // Shown for EVERY skin (deliberate deviation: lazer's legacy-skin
        // MainHUD container ships no PP counter) - under legacy skins it
        // hangs below the legacy accuracy / BPM run instead of the argon one.
        if self.pp_display && !game.pp_events.is_empty() {
            let v = m.virt;
            let pp = crate::pp::pp_at(&game.pp_events, t);
            self.pp.set(pp.round(), rt);
            self.pp.update(rt);

            // `new ArgonPerformancePointsCounter { Scale = new Vector2(0.8f) }`:
            // the whole counter renders at 0.8x the base counter size, with
            // `ShowLabel = true` ("PP" at `Y = 0`, digits at `Y = 12 * 0.8`).
            let cd = CounterDraw { atlas: assets.atlas, digit_h: COUNTER_INK * 0.8 * m.virt };
            let bpm_offset = if self.bpm_display && !game.timing_points.is_empty() {
                10.0 + 16.0
            } else {
                0.0
            };
            let (right, top) = if legacy_acc {
                (
                    m.screen_w - 17.0 * v,
                    m.virt([0.0, self.l_score_h + 9.0 + self.l_acc_h + 10.0 + bpm_offset])[1],
                )
            } else {
                (
                    m.screen_w - 20.0 * v,
                    m.virt([0.0, 20.0 + 12.0 + COUNTER_BOX + 10.0 + bpm_offset])[1],
                )
            };
            let text = format!("{}", self.pp.display.round() as i64);
            let digits_w = cd.run_width(&text, 1.0);
            let min_w = cd.run_width("000", 1.0);
            let label_size = 12.0 * 0.8 * m.virt;
            let (lw, ltop, lbot) = ttf_measure(assets.bold, "PP", label_size, 0.0);
            let box_w = digits_w.max(min_w).max(lw + 2.5 * 0.8 * m.virt);
            let label_baseline = top + (assets.bold.metrics.0 / 100.0) * label_size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                "PP",
                [right - box_w + 2.5 * 0.8 * m.virt + lw * 0.5, label_baseline + (ltop + lbot) * 0.5],
                label_size,
                Colour::from_hex(0x99DDFF),
                0.0,
                Blend::Alpha,
            );
            let pp_wire = "#".repeat(text.len().max(3));
            cd.draw_top_with_wireframe(list, &text, &pp_wire, right, top + 12.0 * 0.8 * m.virt, 1.0, Colour::WHITE, Blend::Alpha);
        }

        // --- Combo counter (bottom-left, scale 1.3) --------------------------------
        // ArgonComboCounter: newScale = clamp(current * (increase ? 1.1 :
        // 0.8), 0.6, 1.4), then ScaleTo(1, 500/2000, OutQuint). `current` is
        // the LIVE scale at the moment of the change (`ev.time`). The state
        // machine consumes the combo timeline EVENT BY EVENT (stamped at each
        // judgement time) - per-frame final values would skip the `combo == 0`
        // tick when the next +1 shares its timestamp.
        let ev_n = game.score_events.partition_point(|ev| ev.time <= t);
        if self.combo_events_done > ev_n {
            // Rewind / backward seek: replay cleanly from the start so scale,
            // flash, roll, and legacy pop states match forward playback.
            self.combo_events_done = 0;
            self.last_combo = 0;
            self.last_combo_time = f64::NEG_INFINITY;
            self.combo_scale_anim = None;
            self.combo_scale_now = 1.0;
            self.combo_flash = None;
            self.combo_roll = Rolling::new();
            self.l_combo = LegacyCombo::new();
        }
        for ev in &game.score_events[self.combo_events_done..ev_n] {
            let ev_rt = ev.time / rate;
            if legacy_combo {
                self.l_combo.tick(ev_rt);
                self.l_combo.update(ev.combo, ev_rt);
            } else if ev.combo != self.last_combo {
                let scale_at_ev = match self.combo_scale_anim {
                    Some((a, b, from, to, e)) => value_at(ev_rt, a, b, from, to, e),
                    None => 1.0,
                };
                let increase = ev.combo > self.last_combo;
                let is_miss = self.last_combo > 1 && ev.combo == 0;
                let new_scale = (scale_at_ev * if increase { 1.1 } else { 0.8 }).clamp(0.6, 1.4);
                let dur = if is_miss { 2000.0 } else { 500.0 };
                self.combo_scale_anim = Some((ev_rt, ev_rt + dur, new_scale, 1.0, Easing::OutQuint));
                self.combo_scale_now = new_scale;
                if is_miss {
                    self.combo_flash = Some(ev_rt);
                }
                self.combo_roll.update(ev_rt);
                self.combo_roll.set(ev.combo as f64, ev_rt);
                self.last_combo = ev.combo;
                self.last_combo_time = ev_rt;
            }
        }
        self.combo_events_done = ev_n;
        if legacy_combo {
            self.draw_legacy_combo(assets, list, m, rt);
        } else {
            let combo_scale = match self.combo_scale_anim {
                Some((a, b, from, to, e)) => value_at(rt, a, b, from, to, e),
                None => 1.0,
            };
            self.combo_scale_now = combo_scale;
            // Displayed-count roll (`RollingCounter<int>`:
            // `TransformTo(DisplayedCount, value, 250, OutQuad)`).
            self.combo_roll.set(combo as f64, rt);
            self.combo_roll.update(rt);

            // Visible from the start (`0x`). Component `Scale = 1.3` (`ArgonSkin`),
            // `BottomLeft` anchor + `Origin = BottomLeft` at `(36, -66)`:
            // `NumberContainer` sits below the 12-unit `"COMBO"` label (`Y = 12`) and
            // scales from its `TopLeft`, causing `ArgonCounterTextComponent`'s auto-sized
            // height (`12 + 30 * combo_scale`) to expand/contract upward from `bottom_y`.
            let combo_cd = CounterDraw { atlas: assets.atlas, digit_h: COUNTER_INK * 1.3 * m.virt };
            let base_x = 36.0 * m.virt;
            let bottom_y = m.screen_h - 66.0 * m.virt;
            let num_top_y = bottom_y - COUNTER_BOX * 1.3 * combo_scale as f32 * m.virt;
            let text = format!("{}x", self.combo_roll.display.round() as i64);
            // `Text.FlashColour(Color4.Red, duration, OutQuint)` on a miss:
            // instant red, easing back to white over the SAME duration as
            // the scale ease (2000ms). Affects both the "COMBO" label and the
            // digits; survives later combo increases.
            let col = match self.combo_flash {
                Some(ft) if rt < ft + 2000.0 => {
                    let f = value_at(rt, ft, ft + 2000.0, 1.0, 0.0, Easing::OutQuint) as f32;
                    Colour::lerp_linear(Colour::WHITE, Colour::from_hex(0xFF0000), f)
                }
                _ => Colour::WHITE,
            };
            // `"COMBO"` label (`OsuFont.Torus.With(size: 12, Bold)`, `Blue0`
            // `#99DDFF`, `Margin.Left = 2.5`), multiplied by `Text.Colour`.
            // Rides upward/downward in lockstep with `num_top_y` (`SpriteText`
            // ascent baseline aligned to `num_top_y - 12 * 1.3 * v`).
            let label_size = 12.0 * 1.3 * m.virt;
            let (lw, ltop, lbot) = ttf_measure(assets.bold, "COMBO", label_size, 0.0);
            let blue0 = Colour::from_hex(0x99DDFF);
            let label_col = blue0.mul_linear(col);
            let label_box_top = num_top_y - 12.0 * 1.3 * m.virt;
            let label_baseline = label_box_top + (assets.bold.metrics.0 / 100.0) * label_size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                "COMBO",
                [base_x + 2.5 * 1.3 * m.virt + lw * 0.5, label_baseline + (ltop + lbot) * 0.5],
                label_size,
                label_col,
                0.0,
                Blend::Alpha,
            );
            // Left- and top-anchored (`NumberContainer` Anchor/Origin = TopLeft).
            let combo_wire = "#".repeat(text.chars().count());
            let width = combo_cd.run_width(&text, combo_scale as f32);
            combo_cd.draw_top_with_wireframe(
                list,
                &text,
                &combo_wire,
                base_x + width,
                num_top_y,
                combo_scale as f32,
                col,
                Blend::Alpha,
            );
        }

        // --- Song progress circle (`LegacySongProgress`) ------------------------
        // Drawn BEFORE the health bar below: lazer's MainHUD container lists
        // score/accuracy/songProgress first and LegacyHealthDisplay last "to
        // match stable, health bars are in front of everything else for the
        // sake of hacky full screen area health bars" - on fullscreen-art
        // scorebars the opaque art consequently covers this circle.
        //
        // Position per lazer's `DefaultSkinComponentsContainer`:
        // CentreRight-anchored TopRight at X = -(acc scaled quad width) -
        // 18 (the acc's own 17 margin is NOT part of that chain), Y = acc
        // quad top + acc scaled height/2. The acc width uses framework
        // `TextBuilder.Bounds` semantics - the last glyph keeps its FULL
        // advance (spacing only applies between glyphs). The anchor
        // legitimately wanders as the accuracy text width changes; skins
        // with an oversized blank glyph push it far off (FGSky's blank
        // 1022-unit `score-percent` moves it towards mid-screen, matching
        // lazer). A 33-unit circle: white 2-unit border INSIDE the box
        // (framework masking border), a white 60%-alpha FILLED PIE
        // (innerRadius 1) from a 0.92 container sweeping clockwise from
        // the top, and a 4-unit centre dot. Intro (before the first
        // object): green (199,255,47), mirrored, counting DOWN from clock
        // start; gameplay: progress through [first object start, last
        // object end], time clamped to the last hit (`SongProgress.Update`).
        if legacy_acc {
            let first = game.objects.first().map(|o| o.start_time).unwrap_or(0.0);
            let last = game.objects.last().map(|o| o.end_time).unwrap_or(0.0);
            let (progress, is_intro) = if t < first {
                // `SongProgress.Update` 的 intro 段是 [GameplayClock.StartTime,
                // first]:StartTime = min(0, first - 2000)(`DrawableRuleset.
                // GameplayStartTime` 的 2s lead-in 再被 `findEarliestStartTime`
                // 钳到 0)——倒计时弧从播放起点整段渐落,而不是最后 2s 才转完。
                let intro_start = (first - 2000.0).min(0.0);
                (((t - intro_start) / (first - intro_start)).clamp(0.0, 1.0), true)
            } else if last > first {
                (((t.min(last) - first) / (last - first)).clamp(0.0, 1.0), false)
            } else {
                (0.0, false)
            };

            let v = m.virt;
            let cy = m.virt([0.0, self.l_score_h + 9.0 + self.l_acc_h * 0.5])[1];
            let cx = m.screen_w - (self.l_acc_w + 18.0 + 16.5) * v;
            let r_dot = 2.0 * v;    // 4-unit centre dot
            let r_arc = 16.5 * 0.92 * v; // CircularProgress in the 0.92 child

            // Static white ring (border): 2-unit band just inside the 33
            // box edge (band centre radius 15.5).
            let steps = 48;
            for i in 0..steps {
                let a0 = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let a1 = ((i + 1) as f32 / steps as f32) * std::f32::consts::TAU;
                let (p0, p1) = (
                    [cx + 15.5 * v * a0.cos(), cy + 15.5 * v * a0.sin()],
                    [cx + 15.5 * v * a1.cos(), cy + 15.5 * v * a1.sin()],
                );
                list.capsule(p0, p1, 1.0 * v, Colour::WHITE, Blend::Alpha);
            }
            list.disc([cx, cy], r_dot, Colour::WHITE, Colour::WHITE, Blend::Alpha);

            // Progress arc: gameplay white 60% sweeping clockwise from the
            // top; intro green 60% mirrored, showing the countdown (1 - p).
            let (arc_frac, colour, dir) = if is_intro {
                (1.0 - progress, Colour::from_hex(0xC7FF2F).opacity(0.6), -1.0f32)
            } else {
                (progress, Colour::WHITE.opacity(0.6), 1.0f32)
            };
            if arc_frac > 0.003 {
                // `CircularProgress` (sh_CircularProgressUtils.h): the arc is
                // a FILLED PIE (innerRadius defaults to 1) sweeping from the
                // top COUNTER-CLOCKWISE (`pixelAngle = atan(0.5 - y, 0.5 - x) - HALF_PI`,
                // sector = pixelAngle < 2*pi*progress). dir=-1 mirrors it for
                // the intro countdown.
                let steps = ((arc_frac * 72.0).ceil() as usize).max(2);
                for i in 0..steps {
                    let f0 = i as f32 / steps as f32;
                    let f1 = (i + 1) as f32 / steps as f32;
                    let a0 = (-std::f32::consts::FRAC_PI_2) + dir * f0 * std::f32::consts::TAU * arc_frac as f32;
                    let a1 = (-std::f32::consts::FRAC_PI_2) + dir * f1 * std::f32::consts::TAU * arc_frac as f32;
                    let pts = [
                        [cx, cy],
                        [cx + r_arc * a0.cos(), cy + r_arc * a0.sin()],
                        [cx + r_arc * a1.cos(), cy + r_arc * a1.sin()],
                        [cx, cy],
                    ];
                    list.quad_gradient(&pts, [colour; 4], Blend::Alpha);
                }
            }
        } else if self.song_progress && !game.objects.is_empty() {
            self.draw_argon_song_progress(game, assets, list, m, t, rt);
        }
        // --- Mods (`HUDOverlay.ModDisplay`, top-right, under the counters) --
        // Replay playback keeps the row up (`replayLoaded` fades it in and
        // leaves it). Expanded spacing: a video cannot hover to un-stack
        // the contracted (-25) rest pose. User `selection-mod-*` replaces
        // the osu-resources hex per mod.
        self.draw_mods(game, assets, list, m);

        // --- Health bar ------------------------------------------------------------
        if legacy_health {
            self.draw_legacy_health(game, assets, list, m, health, t, rate);
        } else {
            self.draw_argon_health(game, list, m, health, t, rate);
        }


        // --- Unstable rate bar (skin style, bottom centre) ------------------------
        if self.ur_bar {
            self.ur_bar_y = if !legacy_acc && self.song_progress && !game.objects.is_empty() {
                716.0
            } else {
                736.0
            };
            self.draw_ur_bar(game, assets, list, m, t, rate);
        }

        // --- Live hit-offset heatmap (`AccuracyHeatmap` overlay) ------------------
        if self.offset_heatmap {
            self.draw_offset_heatmap(game, assets, list, m, t);
        }

        // --- Argon Pro judgement counter (`ArgonJudgementCounterDisplay`) -------
        if self.judgement_counter {
            self.draw_argon_judgement_counter(game, assets, list, m, t);
        }

        // --- Argon Pro difficulty wave progress overlay (`StrainGraph`) --------
        if self.strain_graph && !game.objects.is_empty() {
            self.draw_strain_graph(game, assets, list, m, t, rt, rate);
        }

        // --- Lazer vertical-stacked player avatar + single-line username -------
        if self.show_player_avatar {
            self.draw_player_avatar(game, assets, list, m);
        }

        // --- Key overlay (Z/X/C tap display) ---------------------------------------
        if self.key_overlay && std::env::var("NO_KEYS").is_err() {
            if legacy_keys {
                self.draw_legacy_keys(game, assets, list, m, t, rate);
            } else {
                self.draw_key_overlay(game, assets, list, m, t, rate);
            }
            if self.key_flow {
                self.draw_key_flow(game, list, m, t, rate, legacy_keys);
            }
        }
        self.song_progress_last_rt = rt;
    }

    fn draw_argon_song_progress(
        &mut self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        m: &Mapper,
        t: f64,
        rt: f64,
    ) {
        let obj_ptr = game.objects.as_ptr() as usize;
        let obj_len = game.objects.len();
        let needs_rebuild = match self.song_progress_cache.as_ref() {
            Some(c) => c.objects_ptr != obj_ptr || c.objects_len != obj_len,
            None => true,
        };
        if needs_rebuild {
            self.song_progress_cache = Some(build_song_progress_cache(game));
        }

        let (first_hit, last_hit, classic_tiers) = {
            let c = self.song_progress_cache.as_ref().unwrap();
            (c.first_hit, c.last_hit, c.classic_tiers)
        };

        let raw_progress = if t < first_hit || last_hit <= first_hit {
            0.0
        } else {
            ((t - first_hit) / (last_hit - first_hit)).clamp(0.0, 1.0)
        };
        let dt_rt = if self.song_progress_last_rt.is_finite() {
            rt - self.song_progress_last_rt
        } else {
            f64::INFINITY
        };
        if dt_rt < 0.0 || dt_rt > 250.0 {
            self.song_progress_display = raw_progress;
        } else {
            let alpha = (dt_rt / 40.0).clamp(0.0, 1.0);
            self.song_progress_display += (raw_progress - self.song_progress_display) * alpha;
        }

        let v = m.virt;
        let bar_w = m.screen_w * 0.9;
        let x0 = (m.screen_w - bar_w) * 0.5;
        let x1 = x0 + bar_w;
        let y_bottom = m.screen_h - 10.0 * v;
        let p = (self.song_progress_display as f32).clamp(0.0, 1.0);

        let song_len = (last_hit - first_hit).max(0.0);
        let elapsed_ms = (t - first_hit).min(song_len);
        let remaining_ms = (last_hit - t).clamp(0.0, song_len);
        let elapsed_str = format_song_time(elapsed_ms);
        let remaining_str = format_song_time(remaining_ms);

        // 1:1 osu!lazer `ArgonSongProgress` (`ArgonSongProgressBar` + `ArgonSongProgressGraph`).
        let bar_h = 10.0 * v;
        let y_bar_top = y_bottom - bar_h;
        let y_bar_mid = y_bottom - bar_h * 0.5;
        let r = 5.0 * v;
        list.capsule(
            [x0 + r, y_bar_mid],
            [x1 - r, y_bar_mid],
            r,
            Colour::rgb(0.2, 0.2, 0.2).opacity(0.3),
            Blend::Alpha,
        );
        let fill_w = bar_w * p;
        let fill_col = Colour::rgb(0.9, 0.9, 0.9);
        if fill_w > 0.5 {
            if fill_w <= bar_h {
                list.disc(
                    [x0 + fill_w * 0.5, y_bar_mid],
                    fill_w * 0.5,
                    fill_col,
                    fill_col,
                    Blend::Alpha,
                );
            } else {
                list.capsule(
                    [x0 + r, y_bar_mid],
                    [x0 + fill_w - r, y_bar_mid],
                    r,
                    fill_col,
                    Blend::Alpha,
                );
            }
        }
        let seg_w = bar_w / SONG_PROGRESS_BUCKETS as f32;
        let graph_col = Colour::rgb(0.2, 0.2, 0.2).opacity(0.1);
        for (i, &tier) in classic_tiers.iter().enumerate() {
            if tier == 0 {
                continue;
            }
            let sx0 = x0 + i as f32 * seg_w;
            let sx1 = sx0 + seg_w;
            let h = (tier as f32 / 5.0) * bar_h;
            list.quad_gradient(
                &[
                    [sx0, y_bottom - h],
                    [sx1, y_bottom - h],
                    [sx1, y_bottom],
                    [sx0, y_bottom],
                ],
                [graph_col; 4],
                Blend::Additive,
            );
        }
        let label_bottom_y = y_bar_top - 4.0 * v;

        // `ArgonSongProgress.cs:94`: `info.Font = OsuFont.Torus.With(size: 18, weight: FontWeight.Bold)`.
        let time_size = 18.0 * v;
        let time_col = Colour::WHITE.opacity(0.92);
        let (lw, ltop, lbot) = ttf_measure(assets.bold, &elapsed_str, time_size, 0.0);
        let label_cy = label_bottom_y - (lbot - ltop).max(time_size * 0.7) * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            &elapsed_str,
            [x0 + lw * 0.5, label_cy],
            time_size,
            time_col,
            0.0,
            Blend::Alpha,
        );
        let (rw, _, _) = ttf_measure(assets.bold, &remaining_str, time_size, 0.0);
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            &remaining_str,
            [x1 - rw * 0.5, label_cy],
            time_size,
            time_col,
            0.0,
            Blend::Alpha,
        );
    }

    /// Argon Pro wavy strain-graph progress overlay with live playhead and
    /// Miss (`#ED1121` x) / SliderBreak (`#FFAA33` diamond) markers.
    #[allow(clippy::too_many_arguments)]
    fn draw_strain_graph(
        &mut self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        m: &Mapper,
        t: f64,
        _rt: f64,
        _rate: f64,
    ) {
        let obj_ptr = game.objects.as_ptr() as usize;
        let obj_len = game.objects.len();
        let needs_rebuild = match self.strain_graph_cache.as_ref() {
            Some(c) => c.objects_ptr != obj_ptr || c.objects_len != obj_len,
            None => true,
        };
        if needs_rebuild {
            self.strain_graph_cache = Some(build_strain_graph_cache(game));
        }

        let cache = self.strain_graph_cache.as_ref().unwrap();
        let start_t = cache.start_time;
        let end_t = cache.end_time;
        let span = (end_t - start_t).max(1.0);
        let raw_p = if t < start_t || end_t <= start_t {
            0.0
        } else {
            ((t - start_t) / span).clamp(0.0, 1.0)
        };
        let p = if self.song_progress && !game.objects.is_empty() {
            self.song_progress_display.clamp(0.0, 1.0) as f32
        } else {
            raw_p as f32
        };

        let v = m.virt;
        let card_x = 36.0 * v;
        let card_y = 104.0 * v;
        let card_w = 230.0 * v;
        let hdr_h = 12.0 * v;
        let plot_y0 = card_y + hdr_h + 3.0 * v;
        let plot_h = 48.0 * v;

        // 1. Header: "DIFFICULTY" (Argon Blue0 Bold) + star rating.
        let label_sz = 10.0 * v;
        let blue0 = Colour::from_hex(0x99DDFF);
        let (lw, ltop, lbot) = ttf_measure(assets.bold, "DIFFICULTY", label_sz, 0.0);
        let hdr_baseline = card_y + (assets.bold.metrics.0 / 100.0) * label_sz;
        let hdr_cy = hdr_baseline + (ltop + lbot) * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            "DIFFICULTY",
            [card_x + 2.5 * v + lw * 0.5, hdr_cy],
            label_sz,
            blue0,
            0.0,
            Blend::Alpha,
        );
        if game.stars.is_finite() {
            let star_s = format!("{:.2}*", game.stars);
            let sw = ttf_measure(assets.semibold, &star_s, label_sz, 0.0).0;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.semibold,
                false,
                &star_s,
                [card_x + card_w - 2.5 * v - sw * 0.5, hdr_cy],
                label_sz,
                Colour::WHITE.opacity(0.78),
                0.0,
                Blend::Alpha,
            );
        }

        // 2. Frosted Argon Pro card container.
        list.rounded_rect(
            [card_x + card_w * 0.5, plot_y0 + plot_h * 0.5],
            [card_w, plot_h],
            6.0 * v,
            Colour::from_hex(0x0D1117).opacity(0.46),
            Colour::from_hex(0x0D1117).opacity(0.58),
            Blend::Alpha,
        );

        let pad_x = 5.0 * v;
        let plot_x0 = card_x + pad_x;
        let plot_w = (card_w - 2.0 * pad_x).max(1.0);
        let y_base = plot_y0 + plot_h - 4.0 * v;
        let wave_h = (plot_h - 9.0 * v).max(4.0);
        let samples = &cache.samples;
        let n = samples.len();
        let sample_at = |u: f32| -> f32 {
            if n == 0 {
                return 0.06;
            }
            if n == 1 {
                return samples[0];
            }
            let pos = (u.clamp(0.0, 1.0) * (n - 1) as f32).clamp(0.0, (n - 1) as f32);
            let idx = (pos.floor() as usize).min(n - 2);
            let f = pos - idx as f32;
            samples[idx] + (samples[idx + 1] - samples[idx]) * f
        };
        let y_at = |u: f32| -> f32 { y_base - sample_at(u) * wave_h };

        // 3. Wave fill strips split cleanly at exact live playhead `p`.
        let steps = (n - 1).max(1);
        let mut us: Vec<f32> = Vec::with_capacity(steps + 2);
        let mut split_added = p <= 1e-4 || p >= 1.0 - 1e-4;
        for i in 0..=steps {
            let u = i as f32 / steps as f32;
            if !split_added && u > p {
                us.push(p);
                split_added = true;
            }
            us.push(u);
            if (u - p).abs() < 1e-4 {
                split_added = true;
            }
        }
        let cyan = Colour::from_hex(0x66CCFF);
        let played_top = cyan.opacity(0.55);
        let played_bot = cyan.opacity(0.10);
        let unplayed_top = Colour::from_hex(0xD0E8FF).opacity(0.16);
        let unplayed_bot = Colour::from_hex(0xD0E8FF).opacity(0.03);

        let mut played_pts: Vec<[f32; 2]> = Vec::new();
        let mut unplayed_pts: Vec<[f32; 2]> = Vec::new();
        for w in us.windows(2) {
            let (u0, u1) = (w[0], w[1]);
            let x0 = plot_x0 + u0 * plot_w;
            let x1 = plot_x0 + u1 * plot_w;
            let y0 = y_at(u0);
            let y1 = y_at(u1);
            let mid = (u0 + u1) * 0.5;
            let is_played = mid <= p;
            let (top_col, bot_col) = if is_played {
                (played_top, played_bot)
            } else {
                (unplayed_top, unplayed_bot)
            };
            list.quad_gradient(
                &[[x0, y0], [x1, y1], [x1, y_base], [x0, y_base]],
                [top_col, top_col, bot_col, bot_col],
                Blend::Alpha,
            );
            if is_played {
                if played_pts.is_empty() {
                    played_pts.push([x0, y0]);
                }
                played_pts.push([x1, y1]);
            } else {
                if unplayed_pts.is_empty() {
                    unplayed_pts.push([x0, y0]);
                }
                unplayed_pts.push([x1, y1]);
            }
        }

        // Top wave contours.
        if unplayed_pts.len() >= 2 {
            let col = Colour::WHITE.opacity(0.28);
            list.stroke_band(&unplayed_pts, 1.2 * v, 0.0, col, col, 1.0);
        }
        if played_pts.len() >= 2 {
            let col = Colour::from_hex(0xCCEEFF).opacity(0.95);
            list.stroke_band(&played_pts, 1.8 * v, 0.0, col, col, 1.0);
        }

        // Baseline rail: subtle cyan highlight along played progress.
        let play_x = plot_x0 + p * plot_w;
        list.capsule(
            [plot_x0, y_base],
            [plot_x0 + plot_w, y_base],
            0.55 * v,
            cyan.opacity(0.20),
            Blend::Alpha,
        );
        if play_x > plot_x0 + 0.5 {
            list.capsule(
                [plot_x0, y_base],
                [play_x, y_base],
                0.7 * v,
                cyan.opacity(0.75),
                Blend::Alpha,
            );
        }

        // 4. Miss (opaque muted red #C42432) & SB (opaque muted amber #CC8A2E) crest
        //    dots across the entire timeline so colors stay consistent over both
        //    dark unplayed and bright played contours.
        let draw_marker_dots = |list: &mut DrawList, times: &[f64], col: Colour| {
            if end_t <= start_t {
                return;
            }
            for &ev_t in times {
                let u = ((ev_t - start_t) / span).clamp(0.0, 1.0) as f32;
                let mx = plot_x0 + u * plot_w;
                let cy = y_at(u);
                list.disc([mx, cy], 2.0 * v, col, col, Blend::Alpha);
            }
        };
        draw_marker_dots(list, &game.slider_break_times, Colour::from_hex(0xCC8A2E));
        draw_marker_dots(list, &game.full_miss_times, Colour::from_hex(0xC42432));

        // 5. Live playhead needle & glowing crest dot.
        let y_crest = y_at(p);
        list.capsule([play_x, y_crest], [play_x, y_base], 0.65 * v, Colour::WHITE.opacity(0.82), Blend::Alpha);
        list.disc([play_x, y_crest], 4.0 * v, cyan.opacity(0.35), cyan.opacity(0.35), Blend::Additive);
        list.disc([play_x, y_crest], 2.3 * v, Colour::WHITE, Colour::WHITE, Blend::Alpha);
    }

    /// `ArgonKeyCounterDisplay` port: a horizontal row of key counters at
    /// the bottom-right of the screen, laid out per `ArgonSkin.cs` (Argon-Pro
    /// inherits it): BottomRight anchor, Position (-36, -66) — right margin
    /// 36 (hit_error_offset_width 26 + padding 10), bottom edge 66 above the
    /// screen bottom (padding*2 + song progress height), i.e. the SAME
    /// horizontal line as the combo counter (also -66).
    /// Each `ArgonKeyCounter` box is 52.5 x 45 (35/30 Figma units * the 1.5 eyeballed scale factor) showing
    /// the key letter (Exo 2 Bold 15, `OsuColour.Blue0`), the cumulative
    /// press count (Exo 2 Bold 21) and a top indicator line (4.5 tall, alpha
    /// 0.5 idle) that brightens over 10ms and slides down 4 units over 60ms
    /// OutQuint while held, easing back over 250ms OutQuart on release.
    fn draw_key_overlay(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper, t: f64, rate: f64) {
        const COUNTER_W: f32 = 52.5;
        const COUNTER_H: f32 = 45.0;
        const SPACING: f32 = 2.0;
        // `ArgonKeyCounter.LINE_HEIGHT = 6f`, `indicator_press_offset = 4`.
        const LINE_H: f32 = 6.0;
        const PRESS_OFFSET: f32 = 4.0;
        const NAME_SIZE: f32 = 15.0;
        const COUNT_SIZE: f32 = 21.0;

        let counts = key_counts_at(game, t);
        let blue0 = Colour::from_hex(0x99DDFF);

        let total_w = 3.0 * COUNTER_W + 2.0 * SPACING;
        // ArgonSkin.cs 布局: BottomRight + Position(-(hit_error_offset_width
        // + padding), -(padding*2 + song_progress_offset_height)) = (-36, -66)
        // —— 右边距 36,底边与 combo 同一水平线(combo 也是 -66)。
        let x1 = m.screen_w - 36.0 * m.virt;
        let y1 = m.virt([0.0, 768.0 - 66.0])[1];
        let x0 = x1 - total_w * m.virt;
        let y0 = y1 - COUNTER_H * m.virt;

        for k in 0..3 {
            let cx0 = x0 + (k as f32 * (COUNTER_W + SPACING)) * m.virt;

            // Indicator line + key name colour (`ArgonKeyCounter.Activate` / `Deactivate`),
            // evaluated statelessly from the exact replay-frame transition timeline.
            let (alpha, y_off, f) = argon_key_state_at(&game.key_transitions[k], t, rate);
            let r = LINE_H * 0.5 * m.virt;
            let cy = y0 + r + y_off as f32 * m.virt;
            list.capsule(
                [cx0 + r, cy],
                [cx0 + COUNTER_W * m.virt - r, cy],
                r,
                Colour::WHITE.opacity(alpha as f32),
                Blend::Alpha,
            );

            // Key name: Blue0 -> white over 10ms on press, back over 200ms.
            // `ArgonKeyCounter.cs`: TopLeft inside `Padding { Top = LINE_HEIGHT + indicator_press_offset }`;
            // osu-framework `SpriteText` (`UseFullGlyphHeight = true`) aligns the line-box top
            // (baseline - ascent) to `box_top`, leaving typographic top bearing below the pressed capsule.
            let col = Colour::lerp_linear(blue0, Colour::WHITE, f as f32);
            let size = NAME_SIZE * m.virt;
            let (w, top, bottom) = ttf_measure(assets.bold, KEY_ACTIONS[k], size, 0.0);
            let box_top = y0 + (LINE_H + PRESS_OFFSET) * m.virt;
            let name_baseline = box_top + (assets.bold.metrics.0 / 100.0) * size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                KEY_ACTIONS[k],
                [cx0 + w * 0.5, name_baseline + (top + bottom) * 0.5],
                size,
                col,
                0.0,
                Blend::Alpha,
            );

            // Cumulative press count, bottom-left of the box (`ToString("#,0")`):
            // `SpriteText` line-box bottom aligns to `y1 = y0 + COUNTER_H`.
            let text = format_commas(counts[k]);
            let size = COUNT_SIZE * m.virt;
            let (w, top, bottom) = ttf_measure(assets.bold, &text, size, 0.0);
            let count_baseline = y1 + (assets.bold.metrics.1 / 100.0) * size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                &text,
                [cx0 + w * 0.5, count_baseline + (top + bottom) * 0.5],
                size,
                Colour::WHITE,
                0.0,
                Blend::Alpha,
            );
        }
    }

    /// `FlowKeyCounterDisplay` port (`osu!lazer` PR #38760): vertical key-press
    /// waterfall bars aligned directly above `ArgonKeyCounterDisplay`'s Z/X/C
    /// columns, with top-60px gradient fade.
    fn draw_key_flow(
        &self,
        game: &GameData,
        list: &mut DrawList,
        m: &Mapper,
        t: f64,
        rate: f64,
        legacy_keys: bool,
    ) {
        const COUNTER_W: f32 = 52.5;
        const COUNTER_H: f32 = 45.0;
        const SPACING: f32 = 2.0;
        const CORNER_R: f32 = 3.0; // ArgonKeyCounter.LINE_HEIGHT / 2
        const GAP: f32 = 4.0;
        const FLOW_H: f32 = 200.0;
        const FADE_H: f32 = 60.0;

        let total_w = 3.0 * COUNTER_W + 2.0 * SPACING;
        let x1 = m.screen_w - 36.0 * m.virt;
        let x0 = x1 - total_w * m.virt;
        let y1 = m.virt([0.0, 768.0 - 66.0])[1];
        let flow_bottom = if legacy_keys {
            y1
        } else {
            y1 - (COUNTER_H + GAP) * m.virt
        };
        let flow_h = FLOW_H * m.virt;
        let flow_top = flow_bottom - flow_h;
        let fade_bottom = flow_top + FADE_H * m.virt;
        let col_w = COUNTER_W * m.virt;
        let r = CORNER_R * m.virt;

        for k in 0..3 {
            let col_cx = x0 + (k as f32 * (COUNTER_W + SPACING) + COUNTER_W * 0.5) * m.virt;
            for bar in flow_bars_at(&game.key_transitions[k], t, rate, self.key_flow_duration_ms) {
                let bar_bottom = flow_bottom + bar.rel_y * flow_h;
                let bar_h = (bar.rel_h * flow_h).max(1.0);
                let bar_top = bar_bottom - bar_h;
                if bar_bottom <= flow_top {
                    continue;
                }
                list.rounded_rect_top_fade(
                    [col_cx, (bar_top + bar_bottom) * 0.5],
                    [col_w, bar_h],
                    r,
                    Colour::WHITE.opacity(bar.alpha),
                    flow_top,
                    fade_bottom,
                    Blend::Alpha,
                );
            }
        }
    }

    /// Skin-style unstable-rate bar, horizontal at the bottom centre of the
    /// screen, drawn per lazer's `BarHitErrorMeter` (rotated 90 degrees):
    /// a judgement-coloured window axis with the outermost (meh) band fading
    /// out, additive judgement line ticks (0.6 alpha, 100ms pop-in, 5s fade
    /// while shrinking), a Great-coloured centre circle marker and the
    /// moving-average chevron arrow (EMA 0.9/0.1, 800ms OutQuint slides).
    /// Live `AccuracyHeatmap` overlay: the results-screen port drawn as a
    /// gameplay HUD element, fed incrementally (events judged at or before
    /// `t`). Position: below the PP counter in the top-right column (right
    /// edge on the counters' 20-unit margin) — lazer defines no gameplay
    /// position (results `StatisticItem` only). Autoplay feeds
    /// perfect-centre hits so the dots cluster in the middle — the overlay
    /// earns its keep on real replays.
    fn draw_offset_heatmap(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper, t: f64) {
        let events: Vec<crate::game::ResultsHitEvent> = game
            .results_hit_events
            .iter()
            .filter(|e| e.time <= t)
            .copied()
            .collect();
        if events.is_empty() {
            return;
        }
        // The top-right column's current bottom: the accuracy counter
        // (legacy: below the score run; argon: 20+30), plus the PP
        // counter's 10-unit gap and 0.8-scale digit boxes (24) when shown,
        // plus the mod row when the play has mods.
        let bottom = self.top_right_column_bottom(game, assets) + self.mod_row_span(game);
        let side = 150.0;
        let cx = m.screen_w / m.virt - 20.0 - side * 0.5;
        let cy = bottom + 12.0 + side * 0.5;
        crate::results::draw_accuracy_heatmap(list, m, assets, [cx, cy], side, &events, false);
    }

    fn draw_ur_bar(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper, t: f64, rate: f64) {
        let rt = t / rate;
        let n = game.ur_events.partition_point(|e| e.time <= t);
        if n < self.ur_processed {
            // Backward seek: reset incremental UR bar state cleanly.
            self.ur_processed = 0;
            self.ur_ema = 0.0;
            self.ur_arrow_anim = None;
            self.ur_first_t = None;
        }
        if n == 0 {
            return; // no timed hits yet
        }
        let last = game.ur_events[n - 1];
        // `UrEvent.offset` is `time_offset / rate` (real-time ms). Divide the
        // map-time hit windows by `rate` as well so ticks and EMA land in the
        // exact judgement band (`offset / (meh / rate) == time_offset / meh`,
        // matching lazer `BarHitErrorMeter.cs:424, 435`).
        let great = game.hit_windows.0 / rate;
        let ok = game.hit_windows.1 / rate;
        let meh = (game.hit_windows.2 / rate).max(1.0);

        // Consume new judgements: update the floating average and retarget
        // the arrow (`OnNewJudgement`: arrow.MoveToY(..., 800, OutQuint)).
        if n > self.ur_processed {
            for e in &game.ur_events[self.ur_processed..n] {
                self.ur_ema = self.ur_ema * 0.9 + e.offset * 0.1;
            }
            let newest = game.ur_events[n - 1].time / rate;
            let from = self.ur_arrow_ms_at(newest);
            self.ur_arrow_anim = Some((newest, from, self.ur_ema));
            self.ur_processed = n;
            if self.ur_first_t.is_none() {
                self.ur_first_t = Some(game.ur_events[0].time / rate);
            }
        }
        let ft = self.ur_first_t.unwrap_or(rt);

        // Virtual-space layout (lazer HUD units: strip 14, spine 2, chevron
        // 8, centre marker 8, tick thickness 4, half width spans the meh
        // window). `BarHitErrorMeter` anchors BottomCentre: x tracks the
        // canvas centre (ratio-independent), y is `self.ur_bar_y` local units
        // (736 default, shifted to 716 when Argon bottom song progress is on).
        let centre = [m.screen_w * 0.5, self.ur_bar_y * m.virt];
        let cy = centre[1];
        let half_w = 230.0 * m.virt;
        let px = |ms: f64, scale: f32| -> f32 { (ms / meh).clamp(-1.0, 1.0) as f32 * half_w * scale };

        // Axis growth (ResizeHeightTo(1, 800, OutQuint) from the first hit)
        // and fade-in (FadeTo(1, 500, OutQuint)) on real-time UI clock `rt`.
        let grow = value_at(rt, ft, ft + 800.0, 0.0, 1.0, Easing::OutQuint) as f32;
        let axis_a = value_at(rt, ft, ft + 500.0, 0.0, 1.0, Easing::OutQuint) as f32;
        let spine_r = 1.0 * m.virt; // bar_width 2
        fn band(list: &mut DrawList, cx: f32, cy: f32, x0: f32, x1: f32, r: f32, col: Colour) {
            let w = (x1 - x0).abs();
            if w < 1e-4 {
                return;
            }
            list.rounded_rect([cx + (x0 + x1) * 0.5, cy], [w, 2.0 * r], 0.0, col, col, Blend::Alpha);
        }

        // Colour axis per side: Great band at the centre, then Ok, then Meh
        // (solid 80% + gradient to transparent for the outer fifth -
        // `createColourBar` requireGradient).
        let col_great = colour_for_result(osu_replay_judge::score::HitResult::Great);
        let col_ok = colour_for_result(osu_replay_judge::score::HitResult::Ok);
        let col_meh = colour_for_result(osu_replay_judge::score::HitResult::Meh);

        // Colour axis per side: Great band at the centre, then Ok, then Meh
        // (solid 80% + gradient to transparent for the outer fifth -
        // `createColourBar` requireGradient). Skipped entirely with
        // `--no-guides`.
        if self.ur_guides {
            for side in [-1.0f32, 1.0] {
                let (g, o, mm) = (
                    side * px(great, grow),
                    side * px(ok, grow),
                    side * px(meh, grow),
                );
                band(list, centre[0], cy, 0.0, g, spine_r, col_great.opacity(axis_a));
                band(list, centre[0], cy, g, o, spine_r, col_ok.opacity(axis_a));
                // meh band: solid part then fading tail.
                let split = o + (mm - o) * 0.8;
                band(list, centre[0], cy, o, split, spine_r, col_meh.opacity(axis_a));
                let fade_a = col_meh.opacity(axis_a);
                let fade_b = col_meh.opacity(0.0);
                let y0 = cy - spine_r;
                let y1 = cy + spine_r;
                // `quad_gradient` vertex order is [top-left, top-right, bottom-right, bottom-left]:
                // horizontal fade from `split` (inner, `fade_a`) to `mm` (outer, `fade_b`).
                let (pts, cols) = if side < 0.0 {
                    (
                        [[centre[0] + mm, y0], [centre[0] + split, y0], [centre[0] + split, y1], [centre[0] + mm, y1]],
                        [fade_b, fade_a, fade_a, fade_b],
                    )
                } else {
                    (
                        [[centre[0] + split, y0], [centre[0] + mm, y0], [centre[0] + mm, y1], [centre[0] + split, y1]],
                        [fade_a, fade_b, fade_b, fade_a],
                    )
                };
                list.quad_gradient(&pts, cols, Blend::Alpha);
            }
        }

        // Centre marker (Circle style): Great-coloured disc behind the ticks,
        // darkened half-size disc in front; pops in with an elastic scale.
        let marker_a = value_at(rt, ft, ft + 500.0, 0.0, 1.0, Easing::OutQuint) as f32;
        let marker_s = value_at(rt, ft, ft + 1000.0, 0.0, 1.0, Easing::OutElasticHalf) as f32;
        let outer_r = 4.0 * m.virt * marker_s; // centre_marker_size 8
        if marker_a > 0.003 && outer_r > 0.1 {
            list.disc(centre, outer_r, col_great.opacity(marker_a), col_great.opacity(marker_a), Blend::Alpha);
        }

        // Judgement line ticks (`JudgementLine`): additive, judgement colour,
        // fade to 0.6 over 100ms then out over 5000ms while shrinking across.
        let start = n.saturating_sub(50); // max_concurrent_judgements
        for e in &game.ur_events[start..n] {
            let x = rt - e.time / rate;
            if x < 0.0 || x > 5100.0 {
                continue;
            }
            let (a, wf) = if x < 100.0 {
                (0.6 * value_at(x, 0.0, 100.0, 0.0, 1.0, Easing::OutQuint) as f32,
                 value_at(x, 0.0, 100.0, 0.0, 1.0, Easing::OutQuint) as f32)
            } else {
                (0.6 * value_at(x, 100.0, 5100.0, 1.0, 0.0, Easing::Linear) as f32,
                 value_at(x, 100.0, 5100.0, 1.0, 0.0, Easing::InQuint) as f32)
            };
            if a <= 0.004 {
                continue;
            }
            let tx = centre[0] + px(e.offset, 1.0);
            let tick_w = 4.0 * m.virt; // JudgementLineThickness 4
            let tick_h = 14.0 * m.virt * wf.max(0.0); // judgement_line_width 14
            if tick_h > 0.05 {
                let col = colour_for_result(e.result).opacity(a);
                list.rounded_rect(
                    [tx, cy],
                    [tick_w, tick_h],
                    (tick_w * 0.5).min(tick_h * 0.5),
                    col,
                    col,
                    Blend::Additive,
                );
            }
        }

        // Centre marker front disc (Depth.MinValue - over the ticks).
        if marker_a > 0.003 && outer_r > 0.1 {
            list.disc(centre, outer_r * 0.5, col_great.darken(0.3).opacity(marker_a), col_great.darken(0.3).opacity(marker_a), Blend::Alpha);
        }

        // Moving-average chevron arrow (`arrowContainer`: delayed 450ms,
        // fades in 250ms; slides 800ms OutQuint to each new EMA).
        let arrow_a = value_at(rt, ft + 450.0, ft + 700.0, 0.0, 1.0, Easing::OutQuint) as f32;
        if arrow_a > 0.003 {
            let ms = self.ur_arrow_ms_at(rt);
            let ax = centre[0] + px(ms, 1.0);
            let ay = cy + 13.0 * m.virt; // below the strip, pointing up at it
            draw_chevron(
                list,
                [ax, ay],
                -90.0,
                8.0 * m.virt,
                8.0 * 0.092 * m.virt, // `FontAwesome-Solid` `0xf054` fitted stroke half-width
                Colour::WHITE.opacity(arrow_a),
                Colour::WHITE.opacity(arrow_a),
                Blend::Alpha,
            );
        }

        // Early/late labels at the ends (`BarHitErrorMeter.cs:321,328`: `OsuFont.Default.With(size: 10)` -> Regular).
        let label_a = value_at(rt, ft, ft + 500.0, 0.0, 1.0, Easing::Linear) as f32 * 0.5;
        if label_a > 0.004 {
            let ey = cy;
            draw_ttf_text(list, assets.atlas, assets.regular, false, "EARLY", [centre[0] - half_w - 30.0 * m.virt, ey], 10.0 * m.virt, Colour::WHITE.opacity(label_a), 1.0 * m.virt, Blend::Alpha);
            draw_ttf_text(list, assets.atlas, assets.regular, false, "LATE", [centre[0] + half_w + 24.0 * m.virt, ey], 10.0 * m.virt, Colour::WHITE.opacity(label_a), 1.0 * m.virt, Blend::Alpha);
        }

        // Live UR value above the bar (`TrianglesUnstableRateCounter`:
        // numeric fixedWidth digits + 2px + suffix "UR", `#DDFFFF`).
        let v = m.virt;
        let ur_text = format!("{}", last.ur.round() as i64);
        let (_, suffix_size, slot_w) = suffixed_count_metrics(assets.venera, v);
        let (uw, _, _) = ttf_measure(assets.venera, "UR", suffix_size, 0.0);
        let total_w = slot_w * ur_text.len() as f32 + 2.0 * v + uw;
        draw_venera_suffixed_count(
            list,
            assets,
            &ur_text,
            "UR",
            centre[0] + total_w * 0.5,
            cy - 34.0 * v,
            v,
            Colour::from_hex(0xDDFFFF),
        );
    }

    /// Displayed arrow position (ms offset) at time `t`.
    fn ur_arrow_ms_at(&self, t: f64) -> f64 {
        match self.ur_arrow_anim {
            Some((a, from, to)) => value_at(t, a, a + 800.0, from, to, Easing::OutQuint),
            None => 0.0,
        }
    }
}

/// `ArgonWedgePiece`: `Size = (380, 72)`, `Shear = (0.8, 0)`,
/// `CornerRadius = 10`, vertical gradient `#66CCFF` opacity `0 -> 0.25`.
fn draw_wedge(list: &mut DrawList, m: &Mapper, top_left_virtual: [f32; 2]) {
    let v = m.virt;
    let tl = m.virt(top_left_virtual);
    let top = Colour::from_hex(WEDGE_COLOUR).opacity(0.0);
    let bottom = Colour::from_hex(WEDGE_COLOUR).opacity(0.25);
    list.sheared_rounded_rect(tl, [380.0 * v, 72.0 * v], 0.8, 10.0 * v, top, bottom, Blend::Alpha);
}

/// `FailingLayer` (`osu.Game/Screens/Play/HUD/FailingLayer.cs`) &
/// `ArgonHealthDisplay` (`osu.Game/Screens/Play/HUD/ArgonHealthDisplay.cs`).
///
/// `ArgonHealthDisplay` layout (`ArgonSkin.cs`):
/// - `healthLine` (`BoxElement`, 45x3, `CornerRadius = 0.5`, Origin CentreLeft,
///   `Y = health.Y + MAIN_PATH_RADIUS = 30`).
/// - `ArgonHealthDisplay`: `(50, 20)`, width `300`, `BarHeight = 30` + `20`
///   padding -> `content.Size = (300, 50)`:
///   1. `ArgonHealthDisplayBackground` (`sh_ArgonBarPathBackground.fs`, Alpha,
///      full `[0, 1]` curved track, `pathRadius = 10`).
///   2. `glowBar` (`sh_ArgonBarPath.fs`, Additive, padded outward by `-30` ->
///      `(20, -10)` size `(360, 110)`, `PathRadius = 40`, `GlowPortion = 0.9`,
///      horizontal alpha gradient `0.8 -> 1.0`, `ProgressRange = [hb, max(gb, hb)]`).
///   3. `mainBar` (`sh_ArgonBarPath.fs`, Additive, `(50, 20)` size `(300, 50)`,
///      `PathRadius = 10`, `GlowPortion = 0.6`, `ProgressRange = [0, hb]`).
impl HudState {
    fn draw_failing_layer(&mut self, list: &mut DrawList, m: &Mapper, health: f64, t: f64) {
        const LOW_HEALTH_THRESHOLD: f64 = 0.20;
        const MAX_ALPHA: f64 = 0.4;
        const GRADIENT_SIZE: f32 = 0.2;

        if self.failing_last_t.is_finite() && t < self.failing_last_t {
            self.failing_alpha = 0.0;
        }
        let target = (MAX_ALPHA * (1.0 - health / LOW_HEALTH_THRESHOLD)).clamp(0.0, MAX_ALPHA);
        if !self.failing_last_t.is_finite() {
            self.failing_alpha = target;
        } else {
            let dt = (t - self.failing_last_t).clamp(0.0, 100.0);
            // `Interpolation.Lerp(boxes.Alpha, target, Clock.ElapsedFrameTime * 0.01f)`
            let k = (dt * 0.01).clamp(0.0, 1.0);
            self.failing_alpha += (target - self.failing_alpha) * k;
        }
        self.failing_last_t = t;

        let alpha = self.failing_alpha as f32;
        if alpha <= 0.002 {
            return;
        }
        let edge_w = m.screen_w * GRADIENT_SIZE;
        let h = m.screen_h;
        let c_on = Colour::from_hex(FAILING_LAYER_COLOUR).opacity(alpha);
        let c_off = Colour::from_hex(FAILING_LAYER_COLOUR).opacity(0.0);
        // Left edge box: GradientHorizontal(Red, Red.Opacity(0))
        list.quad_gradient(
            &[[0.0, 0.0], [edge_w, 0.0], [edge_w, h], [0.0, h]],
            [c_on, c_off, c_off, c_on],
            Blend::Additive,
        );
        // Right edge box: GradientHorizontal(Red.Opacity(0), Red)
        let rx = m.screen_w - edge_w;
        list.quad_gradient(
            &[[rx, 0.0], [m.screen_w, 0.0], [m.screen_w, h], [rx, h]],
            [c_off, c_on, c_on, c_off],
            Blend::Additive,
        );
    }

    fn draw_argon_health(&mut self, game: &GameData, list: &mut DrawList, m: &Mapper, health: f64, t: f64, rate: f64) {
        self.argon_hp.update(&game.miss_times, &game.hit_times, health, t, rate);
        let rt = t / rate;

        let v = m.virt;

        // 1. `healthLine` (`BoxElement`: 45x3, CornerRadius = 0.5 -> r = 1.5,
        //    Origin CentreLeft, X = 0, Y = health.Y + MAIN_PATH_RADIUS = 30).
        //    Always visible (controlled by `showHealthBar`, not `mainBar.Alpha`).
        let hl = m.virt([0.0, 30.0]);
        list.capsule(
            [hl[0] + 1.5 * v, hl[1]],
            [hl[0] + 45.0 * v - 1.5 * v, hl[1]],
            1.5 * v,
            Colour::WHITE,
            Blend::Alpha,
        );

        // 2. `ArgonHealthDisplayBackground` (`content.Size = (300, 50)` at (50, 20)).
        let bar_tl = m.virt([50.0, 20.0]);
        list.argon_health_bg(bar_tl, [300.0 * v, 50.0 * v], [300.0, 50.0], 10.0);

        let hb = self.argon_hp.health_bar_value.clamp(0.0, 1.0) as f32;
        let gb = self.argon_hp.glow_bar_value.clamp(0.0, 1.0) as f32;

        // 3. `glowBar` (expanded by MAIN_PATH_RADIUS - glow_path_radius = -30
        //    on all sides -> top-left (20, -10), size (360, 110), PathRadius = 40,
        //    GlowPortion = (40 - 10*(1 - 0.6)) / 40 = 0.9, Additive,
        //    Colour = GradientHorizontal(White.Opacity(0.8), White)).
        let glow_a = self.argon_hp.glow_alpha.clamp(0.0, 1.0) as f32;
        if glow_a > 0.003 {
            let glow_tl = m.virt([20.0, -10.0]);
            let bar_col = self.argon_hp.bar_colour.eval(rt);
            let glow_col = self.argon_hp.glow_colour.eval(rt);
            list.argon_health_bar(
                glow_tl,
                [360.0 * v, 110.0 * v],
                [360.0, 110.0],
                [hb, gb.max(hb)],
                40.0,
                0.9,
                bar_col,
                glow_col,
                0.8 * glow_a,
                glow_a,
                Blend::Additive,
            );
        }

        // 4. `mainBar` ((50, 20), size (300, 50), PathRadius = 10,
        //    GlowPortion = 0.6, Additive, BarColour = White, GlowColour = #7ED7FD @ 0.5).
        let main_a = self.argon_hp.main_alpha.clamp(0.0, 1.0) as f32;
        if main_a > 0.003 {
            list.argon_health_bar(
                bar_tl,
                [300.0 * v, 50.0 * v],
                [300.0, 50.0],
                [0.0, hb],
                10.0,
                0.6,
                ARGON_MAIN_BAR_COLOUR,
                ARGON_MAIN_BAR_GLOW_COLOUR,
                main_a,
                main_a,
                Blend::Additive,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Legacy-skin HUD (`--skin <dir>`): ports of the lazer components the
// gameplay HUD is made of when a user skin provides them.
//
// | lazer source | port |
// |---|---|
// | `Skinning/LegacyScoreCounter.cs` (TopRight, 0.96, margin 10, Score font, FixedWidth, "000000"/"00000000") | [`LegacyHud::score`] + [`HudState::draw_legacy_score`] |
// | `Skinning/LegacyAccuracyCounter.cs` (TopRight, 0.576, margins 9/17, below the score, FormatAccuracy) | [`HudState::draw_legacy_accuracy`] |
// | `Skinning/LegacyDefaultComboCounter.cs` (BottomLeft, 1.28, margin 10, "{n}x", pop-out bursts + proportional break roll) | [`LegacyCombo`] + [`HudState::draw_legacy_combo`] |
// | `Skinning/LegacyHealthDisplay.cs` (scorebar-bg/colour/marker/ki*, old vs new style) | [`LegacyHealth`] + [`HudState::draw_legacy_health`] |
// | `Skinning/LegacyKeyCounter(Display).cs` (`inputoverlay-*`, right-centre column) | [`HudState::draw_legacy_keys`] |
// | `Skinning/LegacySpriteText.cs` (`{prefix}-{glyph}` textures, -overlap spacing, FixedWidth '5') | [`DigitFont`] |
//
// All coordinates are lazer's 1024x768 HUD units (the same stretched
// virtual space `Mapper::virt` maps); `LegacySkin.STABLE_MAGIC_SCALE_FACTOR`
// (1.6) constants from the source are pre-multiplied into the literals.
// ---------------------------------------------------------------------------

/// Fixed-duration rolling counter (`RollingCounter` with the default
/// `IsRollingProportional = false`: `LegacyScoreCounter` rolls 1000 ms
/// Out, `PercentageCounter` 375 ms Out — `GetProportionalDuration` is
/// dead code for both). The FIRST value seen is snapped in without a
/// roll - lazer's `RollingCounter` sets `DisplayedCount` directly on the
/// initial bind, and a cold seek into a finished score must not spend
/// time rolling up from zero.
struct PropRoll {
    display: f64,
    from: f64,
    to: f64,
    start: f64,
    dur: f64,
    init: bool,
}

impl PropRoll {
    fn new(initial: f64) -> PropRoll {
        PropRoll { display: initial, from: initial, to: initial, start: f64::NEG_INFINITY, dur: 0.0, init: false }
    }

    fn set(&mut self, value: f64, t: f64, dur: f64) {
        if value != self.to {
            if !self.init {
                // Initial bind: snap without a roll (from == to ⇒ dur 0).
                self.from = value;
                self.display = value;
                self.init = true;
            } else {
                self.from = self.display;
            }
            self.to = value;
            self.start = t;
            self.dur = dur;
        }
    }

    fn update(&mut self, t: f64) {
        self.display = value_at(t, self.start, self.start + self.dur, self.from, self.to, Easing::Out);
    }
}

/// A legacy sprite font (`LegacySpriteText` + `LegacyGlyphStore`):
/// `{prefix}-0..9` digits plus the punctuation lookups (`comma`, `dot`,
/// `percent`, plain `x`). `FixedWidth` digits all advance by the '5'
/// texture's width (`FixedWidthReferenceCharacter`), everything else by
/// its own width; every advance loses `overlap` (`Spacing = -overlap`).
struct DigitFont {
    digits: [Option<SkinTexture>; 10],
    overlap: f32,
    dot: Option<SkinTexture>,
    percent: Option<SkinTexture>,
    comma: Option<SkinTexture>,
    x: Option<SkinTexture>,
}

impl DigitFont {
    /// Full font or nothing (`LegacySkinExtensions.HasFont` requires all ten
    /// `0..=9` digits; missing `scoreentry` digits fall back cleanly to TTF).
    fn resolve(skin: &crate::skin::ResolvedSkin, font: LegacyFont) -> Option<DigitFont> {
        let prefix = crate::skin::get_font_prefix(skin, font);
        let mut digits: [Option<SkinTexture>; 10] = Default::default();
        let mut any = false;
        for (i, slot) in digits.iter_mut().enumerate() {
            *slot = skin.legacy_texture(&format!("{}-{}", prefix, i));
            any |= slot.is_some();
        }
        if !any || digits.iter().any(|d| d.is_none()) {
            return None;
        }
        let punct = |name: &str| skin.legacy_texture(&format!("{}-{}", prefix, name));
        Some(DigitFont {
            digits,
            overlap: crate::skin::get_font_overlap(skin, font),
            dot: punct("dot"),
            percent: punct("percent"),
            comma: punct("comma"),
            x: punct("x"),
        })
    }

    fn glyph(&self, c: char) -> Option<&SkinTexture> {
        match c {
            '0'..='9' => self.digits[c as usize - '0' as usize].as_ref(),
            '.' => self.dot.as_ref(),
            '%' => self.percent.as_ref(),
            ',' => self.comma.as_ref(),
            'x' | 'X' => self.x.as_ref(),
            _ => None,
        }
    }

    fn tex_w(&self, c: char) -> f32 {
        self.glyph(c).map(|t| t.display_width()).unwrap_or(0.0)
    }

    /// Slot width of a single glyph before inter-glyph overlap.
    fn slot_w(&self, c: char, fixed_width: bool) -> f32 {
        if fixed_width && c.is_ascii_digit() { self.tex_w('5') } else { self.tex_w(c) }
    }

    /// Glyph advance in font units (texture px ÷ @2x); `Spacing = (-overlap, 0)`
    /// applies between glyphs (`LegacySpriteText`).
    fn advance(&self, c: char, fixed_width: bool) -> f32 {
        self.slot_w(c, fixed_width) - self.overlap
    }

    /// Total bounds width (`TextBuilder.Bounds` semantics: spacing applies only
    /// BETWEEN glyphs, so the final glyph retains its full slot width).
    fn run_width(&self, text: &str, fixed_width: bool) -> f32 {
        let mut total = 0.0f32;
        let mut count = 0usize;
        for c in text.chars() {
            total += self.slot_w(c, fixed_width);
            count += 1;
        }
        if count > 1 {
            total -= self.overlap * (count - 1) as f32;
        }
        total.max(0.0)
    }

    /// Draws the run with its LAST glyph's slot ending at `right_x` (Origin
    /// TopRight), fixed-width digits centred inside their `'5'`-wide slot, and
    /// glyph boxes bottom-aligned on `baseline_y`.
    /// `k` converts font units to screen px (component scale included).
    /// Returns the run's total bounds width in font units.
    #[allow(clippy::too_many_arguments)]
    fn draw_right(
        &self,
        list: &mut DrawList,
        atlas: &Atlas,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        k: f32,
        colour: Colour,
        blend: Blend,
    ) -> f32 {
        let total = self.run_width(text, true);
        let mut pen = right_x - total * k;
        for c in text.chars() {
            let slot = self.slot_w(c, true) * k;
            if let Some(tex) = self.glyph(c) {
                let w = tex.display_width() * k;
                let h = tex.display_height() * k;
                list.image(atlas, tex.region, [pen + slot * 0.5, baseline_y - h * 0.5], [w, h], 0.0, colour, blend);
            }
            pen += self.advance(c, true) * k;
        }
        total
    }

    /// Same run left-aligned at `left_x`.
    #[allow(clippy::too_many_arguments)]
    fn draw_left(
        &self,
        list: &mut DrawList,
        atlas: &Atlas,
        text: &str,
        left_x: f32,
        baseline_y: f32,
        k: f32,
        colour: Colour,
        blend: Blend,
        fixed_width: bool,
    ) -> f32 {
        let mut pen = left_x;
        for c in text.chars() {
            let slot = self.slot_w(c, fixed_width) * k;
            if let Some(tex) = self.glyph(c) {
                let w = tex.display_width() * k;
                let h = tex.display_height() * k;
                list.image(atlas, tex.region, [pen + slot * 0.5, baseline_y - h * 0.5], [w, h], 0.0, colour, blend);
            }
            pen += self.advance(c, fixed_width) * k;
        }
        self.run_width(text, fixed_width)
    }

    fn max_digit_h(&self) -> f32 {
        self.digits.iter().filter_map(|d| d.as_ref()).map(|d| d.display_height()).fold(0.0, f32::max)
    }
}

/// All resolved legacy HUD pieces; element slots stay `None` when the
/// skin doesn't provide them (the argon fallback takes over that piece).
struct LegacyHud {
    score: Option<DigitFont>,
    combo: Option<DigitFont>,
    entry: Option<DigitFont>,
    health_bg: Option<SkinTexture>,
    health_fill: Option<crate::skin::SkinAnimation>,
    health_marker: Option<SkinTexture>,
    health_ki: Option<SkinTexture>,
    health_kidanger: Option<SkinTexture>,
    health_kidanger2: Option<SkinTexture>,
    input_bg: Option<SkinTexture>,
    input_key: Option<SkinTexture>,
    /// `[Colours] InputOverlayText` (?? black, `LegacyKeyCounterDisplay`).
    input_text_colour: Colour,
    /// `LegacyHealthDisplay.isNewStyle`: a `scorebar-marker` provider
    /// switches the bar to the new-style fill position + HP tint.
    health_new_style: bool,
}

impl LegacyHud {
    fn resolve(skin: &crate::skin::ResolvedSkin) -> LegacyHud {
        let tex = |name: &str| skin.legacy_texture(name);
        let anim = |name: &str| {
            skin.legacy_skin()
                .and_then(|l| crate::skin::get_animation(l, name, true, true, true, "-"))
        };
        let input_text_colour = skin
            .get_config(crate::skin::SkinLookup::CustomColour(crate::skin::SkinCustomColourLookup(
                "InputOverlayText".to_string(),
            )))
            .and_then(|v| v.as_colour())
            .unwrap_or_else(|| Colour::from_hex(0x000000));
        let health_bg = tex("scorebar-bg");
        LegacyHud {
            score: DigitFont::resolve(skin, LegacyFont::Score),
            combo: DigitFont::resolve(skin, LegacyFont::Combo),
            entry: DigitFont::resolve(skin, LegacyFont::ScoreEntry),
            health_bg,
            health_fill: if health_bg.is_some() { anim("scorebar-colour") } else { None },
            health_marker: tex("scorebar-marker"),
            health_ki: tex("scorebar-ki"),
            health_kidanger: tex("scorebar-kidanger"),
            health_kidanger2: tex("scorebar-kidanger2"),
            input_bg: tex("inputoverlay-background"),
            input_key: tex("inputoverlay-key"),
            input_text_colour,
            health_new_style: health_bg.is_some() && tex("scorebar-marker").is_some(),
        }
    }
}

/// `LegacyDefaultComboCounter` state: the stepped `DisplayedCount` with
/// its delayed +1 queue, the additive pop-out burst, the small pulse on
/// the displayed text, and the break roll + fade.
///
/// Alpha follows lazer exactly: the sprite is shown INSTANTLY
/// (`displayedCountSpriteText.Show()`) on any nonzero display and hidden
/// instantly on a change to 0 — the only gradual fade (100ms) happens
/// when a break roll-down REACHES 0 (`onDisplayedCountRolling` →
/// `FadeOut(fade_out_duration)`).
struct LegacyCombo {
    prev: i32,
    displayed: f64,
    /// The single `Scheduler.AddDelayed` +1 (`big_pop_out_duration - 140`
    /// = 160ms). Each new increment bumps `scheduledPopOutCurrentId`,
    /// invalidating the previous task — newest wins, never a queue.
    pending_step: Option<f64>,
    roll: Option<(f64, f64, f64, f64)>, // (start, from, to, dur) linear
    big_pop: Option<(f64, i32)>,        // (burst time, burst text value)
    small_pop: Option<f64>,
    alpha: f64,
    /// 100ms fade-to-0 fired when the break roll-down lands on 0.
    zero_fade: Option<f64>,
}

impl LegacyCombo {
    fn new() -> LegacyCombo {
        LegacyCombo {
            prev: 0,
            displayed: 0.0,
            pending_step: None,
            roll: None,
            big_pop: None,
            small_pop: None,
            alpha: 0.0,
            zero_fade: None,
        }
    }

    /// Score-event edge (lazer `updateCount`): transition logic only —
    /// the time-based transforms advance in [`LegacyCombo::tick`], which
    /// must run every frame.
    fn update(&mut self, current: i32, t: f64) {
        if current == self.prev {
            return;
        }
        if current == 0 && self.prev > 0 {
            // `onCountRolling`: cancel any pending delayed +1 without killing
            // in-flight `popOutCount` / `small_pop` transforms. When `displayed`
            // is still 0 (0 -> 1 -> 0 within 160ms), lazer fades out directly
            // over 100ms (`LegacyDefaultComboCounter.cs:229-230`).
            self.pending_step = None;
            if self.displayed <= 0.0 {
                self.roll = None;
                self.zero_fade = Some(t);
            } else {
                self.roll = Some((t, self.displayed, 0.0, (self.displayed * 20.0).max(1.0)));
                self.alpha = 1.0;
                self.zero_fade = None;
            }
        } else if current == self.prev + 1 {
            // updateCount's non-rolling path first completes any running
            // roll and snaps `DisplayedCount = prev` (FinishTransforms).
            // That assignment goes through the setter: when the displayed
            // value is exactly one behind it lands on the INCREMENT path —
            // text becomes `prev` with a small pop. Dense streams (<160ms
            // gaps) never let the scheduled +1 land (each new increment
            // invalidates it); lazer catches up HERE.
            if self.displayed + 1.0 == self.prev as f64 {
                self.small_pop = Some(t);
            }
            self.displayed = self.prev as f64;
            // The re-scheduled +1 (`big_pop_out_duration - 140` = 160ms):
            // fires in `tick` 160ms later, newest-wins.
            self.pending_step = Some(t + 160.0);
            self.big_pop = Some((t, current));
            self.roll = None;
            self.alpha = 1.0;
            self.zero_fade = None;
        } else {
            // onCountChange: jump (slider tails); instant show/hide.
            self.displayed = current as f64;
            self.pending_step = None;
            self.roll = None;
            self.big_pop = None;
            self.small_pop = None;
            self.alpha = if current > 0 { 1.0 } else { 0.0 };
            self.zero_fade = None;
        }
        self.prev = current;
    }

    /// Per-frame time advancement. lazer's Scheduler task and transforms
    /// run on the frame clock, NOT on value changes — without this the
    /// delayed +1 never lands inside dense streams (each new event
    /// overwrites it) and the break roll-down / fade only step at hit
    /// cadence.
    fn tick(&mut self, t: f64) {
        // `scheduledPopOutSmall`: the delayed +1 (fires the small pulse
        // via `onDisplayedCountIncrement`).
        if let Some(s) = self.pending_step {
            if t >= s {
                self.pending_step = None;
                self.displayed += 1.0;
                self.small_pop = Some(s);
            }
        }

        if let Some((start, from, to, dur)) = self.roll {
            self.displayed = value_at(t, start, start + dur, from, to, Easing::Linear);
            if self.displayed <= 0.0 && self.zero_fade.is_none() {
                self.zero_fade = Some(t);
            }
        }
        if let Some(start) = self.zero_fade {
            self.alpha = value_at(t, start, start + 100.0, 1.0, 0.0, Easing::Linear);
        }
    }

    /// Displayed-text scale (`transformPopOutSmall`: 1 → 1.1 → 1 over
    /// 50+50ms In/Out).
    fn small_scale(&self, t: f64) -> f64 {
        match self.small_pop {
            Some(s) => {
                let x = t - s;
                if x < 0.0 || x > 100.0 {
                    1.0
                } else if x < 50.0 {
                    value_at(x, 0.0, 50.0, 1.0, 1.1, Easing::In)
                } else {
                    value_at(x, 50.0, 100.0, 1.1, 1.0, Easing::Out)
                }
            }
            None => 1.0,
        }
    }
}

/// `LegacyHealthDisplay` state: smoothed fill width + marker flash/bulge.
struct LegacyHealth {
    fill_w: f64,
    prev_hp: f64,
    bulge: Option<f64>,
    flash: Option<(f64, bool)>,
    hits_done: usize,
    last_t: f64,
}

impl LegacyHealth {
    fn new() -> LegacyHealth {
        LegacyHealth {
            fill_w: 0.0,
            prev_hp: 1.0,
            bulge: None,
            flash: None,
            hits_done: 0,
            last_t: f64::NEG_INFINITY,
        }
    }
}

/// `LegacyUtils.InterpolateNonLinear` / `LegacyHealthDisplay.getFillColour`:
/// white above half, darkening toward black at low HP, then into red in
/// the danger zone.
fn legacy_fill_colour(hp: f64) -> Colour {
    if hp < 0.2 {
        let f = ((0.2 - hp) / 0.2) as f32;
        Colour::lerp(Colour::from_hex(0x000000), Colour::from_hex(0xFF0000), f)
    } else if hp < 0.5 {
        let f = ((0.5 - hp) / 0.5) as f32;
        Colour::lerp(Colour::WHITE, Colour::from_hex(0x000000), f)
    } else {
        Colour::WHITE
    }
}

/// Font sizing & fixed-width digit slot for `BPMCounter` /
/// `TrianglesUnstableRateCounter`: exact lazer Venera metrics when using a wide
/// display font, scaled up to matching cap height when falling back to Exo 2 / Torus.
fn suffixed_count_metrics(font: &crate::draw::TtfFont, v: f32) -> (f32, f32, f32) {
    if font.is_wide_numeric() {
        let num_size = 16.0 * v;
        let suffix_size = 8.0 * v;
        let (slot_w, _, _) = ttf_measure(font, "5", num_size, 0.0);
        (num_size, suffix_size, slot_w)
    } else {
        let num_size = 18.5 * v;
        let suffix_size = 9.5 * v;
        let (slot_w, _, _) = ttf_measure(font, "0", num_size, 0.0);
        (num_size, suffix_size, slot_w)
    }
}

/// Draws osu!lazer `Triangles*Counter` (`BPMCounter` / `TrianglesUnstableRateCounter`):
/// fixed-width digits + 2px + suffix, baseline-aligned in `#DDFFFF`.
#[allow(clippy::too_many_arguments)]
fn draw_venera_suffixed_count(
    list: &mut DrawList,
    assets: &Assets,
    digits: &str,
    suffix: &str,
    right_x: f32,
    top_y: f32,
    v: f32,
    colour: Colour,
) {
    let ink_bottom = top_y + 16.0 * v;
    let (num_size, suffix_size, slot_w) = suffixed_count_metrics(assets.venera, v);

    let (sw, stop, sbot) = ttf_measure(assets.venera, suffix, suffix_size, 0.0);
    draw_ttf_text(
        list,
        assets.atlas,
        assets.venera,
        true,
        suffix,
        [right_x - sw * 0.5, ink_bottom - (sbot - stop) * 0.5],
        suffix_size,
        colour,
        0.0,
        Blend::Alpha,
    );

    let (_, ntop, nbot) = ttf_measure(assets.venera, "5", num_size, 0.0);
    let num_h = nbot - ntop;
    let num_right = right_x - sw - 2.0 * v;
    let num_left = num_right - slot_w * digits.len() as f32;
    let mut buf = [0u8; 4];
    for (idx, ch) in digits.chars().enumerate() {
        let s = ch.encode_utf8(&mut buf);
        draw_ttf_text(
            list,
            assets.atlas,
            assets.venera,
            true,
            s,
            [num_left + (idx as f32 + 0.5) * slot_w, ink_bottom - num_h * 0.5],
            num_size,
            colour,
            0.0,
            Blend::Alpha,
        );
    }
}

impl HudState {
    /// Draws osu!lazer's vertical-stacked avatar + single-line username on the
    /// upper-left margin (`x = 36 * v`, aligned with `DIFFICULTY`,
    /// `ArgonJudgementCounterDisplay`, and `COMBO`).
    ///
    /// Conflict avoidance:
    /// - When `self.strain_graph` ("DIFFICULTY" wave graph, `y = 104..167`) is
    ///   active, places a compact `58x58` avatar at `y = 178..236` with the
    ///   username at `y = 250`, clearing both `DIFFICULTY` (`167`) and 5-row
    ///   `ArgonJudgementCounterDisplay` (`274.4`).
    /// - When `self.strain_graph` is off, uses the full `82x82` lazer avatar at
    ///   `y = 106..188` with a `21`-unit username at `y = 207`.
    fn draw_player_avatar(
        &self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        m: &Mapper,
    ) {
        let v = m.virt;
        let has_strain = self.strain_graph && !game.objects.is_empty();
        let (av_s, av_y0, name_sz, name_gap) = if has_strain {
            (58.0 * v, 178.0 * v, 15.5 * v, 14.0 * v)
        } else {
            (82.0 * v, 106.0 * v, 21.0 * v, 19.0 * v)
        };
        let av_x0 = 36.0 * v;
        let cx = av_x0 + av_s * 0.5;
        let av_c = [cx, av_y0 + av_s * 0.5];

        // Soft drop shadow + subtle lazer frame
        list.rounded_rect(
            [cx, av_c[1] + 3.0 * v],
            [av_s + 4.0 * v, av_s + 6.0 * v],
            av_s * 0.27,
            Colour::from_hex(0x000000).opacity(0.42),
            Colour::from_hex(0x000000).opacity(0.42),
            Blend::Alpha,
        );
        list.rounded_rect(
            av_c,
            [av_s + 3.6 * v, av_s + 3.6 * v],
            av_s * 0.27,
            Colour::WHITE.opacity(0.40),
            Colour::WHITE.opacity(0.40),
            Blend::Alpha,
        );

        let user = self
            .player_name_override
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(if game.player.is_empty() { "Player" } else { game.player.as_str() });

        if assets.atlas.has(Region::Avatar) {
            list.image(assets.atlas, Region::Avatar, av_c, [av_s, av_s], 0.0, Colour::WHITE, Blend::Alpha);
        } else {
            list.rounded_rect(
                av_c,
                [av_s, av_s],
                av_s * 0.25,
                Colour::from_hex(0x6B6B7A),
                Colour::from_hex(0x3A3A44),
                Blend::Alpha,
            );
            let ch = user
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".into());
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                &ch,
                av_c,
                av_s * 0.45,
                Colour::WHITE.opacity(0.88),
                0.0,
                Blend::Alpha,
            );
        }

        // Separated single-line username centered directly below the avatar
        let name_cy = av_y0 + av_s + name_gap;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            user,
            [cx, name_cy + 1.8 * v],
            name_sz,
            Colour::from_hex(0x000000).opacity(0.82),
            0.0,
            Blend::Alpha,
        );
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            user,
            [cx, name_cy],
            name_sz,
            Colour::WHITE.opacity(0.98),
            0.0,
            Blend::Alpha,
        );
    }

    /// Draws osu!lazer's `ArgonJudgementCounterDisplay` (`Simple` mode:
    /// GREAT / OK / MEH / MISS) vertically on the centre-left margin.
    fn draw_argon_judgement_counter(
        &self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        m: &Mapper,
        t: f64,
    ) {
        const SCALE: f32 = 0.8;
        const LABEL_H: f32 = 12.0 * SCALE;
        const ITEM_H: f32 = (12.0 + COUNTER_BOX) * SCALE;
        const SPACING: f32 = 16.0 * SCALE;

        let counts = game.judgement_counts_at(t);
        let show_sb = match self.slider_break_counter {
            SbCounterMode::Auto => game.classic,
            SbCounterMode::On => true,
            SbCounterMode::Off => false,
        };
        let mut rows = vec![
            ("GREAT", counts[0], Colour::from_hex(0x66CCFF)),
            ("OK", counts[1], Colour::from_hex(0x88B300)),
            ("MEH", counts[2], Colour::from_hex(0xFFCC22)),
            ("MISS", counts[3], Colour::from_hex(0xED1121)),
        ];
        if show_sb {
            rows.push(("SB", game.slider_breaks_at(t), Colour::from_hex(0xED7787)));
        }

        let v = m.virt;
        let base_x = 36.0 * v;
        let total_h = rows.len() as f32 * ITEM_H + (rows.len() - 1) as f32 * SPACING;
        let start_y = (768.0 - total_h) * 0.5;
        let cd = CounterDraw { atlas: assets.atlas, digit_h: COUNTER_INK * SCALE * v };
        let label_size = 12.0 * SCALE * v;

        for (i, &(label, count, label_col)) in rows.iter().enumerate() {
            let y_top = m.virt([0.0, start_y + i as f32 * (ITEM_H + SPACING)])[1];
            let num_top_y = y_top + LABEL_H * v;

            let (lw, ltop, lbot) = ttf_measure(assets.bold, label, label_size, 0.0);
            let label_baseline = y_top + (assets.bold.metrics.0 / 100.0) * label_size;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                label,
                [base_x + 2.5 * SCALE * v + lw * 0.5, label_baseline + (ltop + lbot) * 0.5],
                label_size,
                label_col,
                0.0,
                Blend::Alpha,
            );

            let text = count.to_string();
            let active_w = cd.run_width(&text, 1.0);
            let wire = "#".repeat(text.len().max(1));
            cd.draw_top_with_wireframe(list, &text, &wire, base_x + active_w, num_top_y, 1.0, Colour::WHITE, Blend::Alpha);
        }
    }

    /// Bottom of the top-right score / accuracy / BPM / PP stack, in virtual
    /// units. The mod row and the hit-offset heatmap hang under this.
    fn top_right_column_bottom(&self, game: &GameData, assets: &Assets) -> f32 {
        let legacy_acc = !self.argon_hud
            && assets.skin.is_legacy()
            && self.legacy.as_ref().is_some_and(|l| l.score.is_some());
        let mut bottom = if legacy_acc {
            self.l_score_h + 9.0 + self.l_acc_h
        } else {
            20.0 + 12.0 + COUNTER_BOX
        };
        if self.bpm_display && !game.timing_points.is_empty() {
            bottom += 10.0 + 16.0;
        }
        if self.pp_display && !game.pp_events.is_empty() {
            bottom += 10.0 + (12.0 + COUNTER_BOX) * 0.8;
        }
        bottom
    }

    /// Vertical space the mod row occupies under the counters (gap + chip).
    fn mod_row_span(&self, game: &GameData) -> f32 {
        if crate::results::active_mods_full(&game.mods, &game.lazer_mods).is_empty() {
            0.0
        } else {
            10.0 + crate::results::GAMEPLAY_MOD_BOX
        }
    }

    /// `HUDOverlay` top-right `ModDisplay`. Right edge inset 10, sitting
    /// one margin below the accuracy/PP column. Chips are
    /// `MOD_ICON_SIZE * MOD_ICON_SCALE` (48) with expanded spacing 5.
    fn draw_mods(&self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper) {
        let mods = crate::results::active_mods_full(&game.mods, &game.lazer_mods);
        if mods.is_empty() {
            return;
        }
        let box_v = crate::results::GAMEPLAY_MOD_BOX;
        let gap = crate::results::GAMEPLAY_MOD_GAP;
        let n = mods.len() as f32;
        let row_w = n * box_v + (n - 1.0) * gap;
        let right = m.screen_w / m.virt - 10.0;
        let mut x = right - row_w + box_v * 0.5;
        let cy = self.top_right_column_bottom(game, assets) + 10.0 + box_v * 0.5;
        for chip in &mods {
            crate::results::draw_mod_icon(
                list,
                assets,
                [x, cy],
                crate::results::ModIconFit::Box { side: box_v, scale: m.virt },
                chip,
            );
            x += box_v + gap;
        }
    }

    /// `LegacyScoreCounter`: TopRight origin TopRight, Scale 0.96, margin
    /// horizontal 10; score digits, FixedWidth, zero-padded to 6
    /// (standardised) / 8 (classic) digits (`GameplayScoreCounter`).
    fn draw_legacy_score(&mut self, assets: &Assets, list: &mut DrawList, m: &Mapper, score: i64, t: f64) {
        self.l_score.set(score as f64, t, 1000.0);
        self.l_score.update(t);
        let value = self.l_score.display.round() as i64;
        let classic = self.classic_score;

        let Some(font) = self.legacy.as_ref().and_then(|l| l.score.as_ref()) else { return };
        let v = m.virt;

        let k = 0.96 * m.virt;
        let digits = if classic { 8 } else { 6 };
        let text = format!("{:0width$}", value, width = digits);

        // Legacy HUD counters anchor to the REAL screen edge with margins
        // in lazer's window units (scale H/768 = v), NOT the 1024 space -
        // skin frame art (scorebar-bg) is authored on the same 1366x768
        // canvas, so both must share the unit scale for text to land in
        // the art's frames.
        let right = m.screen_w - 10.0 * v;
        // Glyph boxes bottom-aligned on the run's baseline; the run top is
        // flush with the screen top edge (margin vertical 0).
        let baseline = font.max_digit_h() * k;
        font.draw_right(list, assets.atlas, &text, right, baseline, k, Colour::WHITE, Blend::Alpha);
        self.l_score_h = font.max_digit_h() * 0.96;
    }

    /// `LegacyAccuracyCounter`: TopRight, Scale 0.6·0.96, margins
    /// vertical 9 / horizontal 17; its Y is pinned below the score run by
    /// the MainHUD container callback. Text = `FormatAccuracy` ("0.00%",
    /// floored to 4 decimals so a 89.9999% never rounds up to 90%).
    fn draw_legacy_accuracy(&mut self, assets: &Assets, list: &mut DrawList, m: &Mapper, accuracy: f64, t: f64) {
        // PercentageCounter rolls the FRACTION with |Δ|·375ms·100 duration.
        self.l_acc.set(accuracy, t, 375.0);
        self.l_acc.update(t);
        let floored = (self.l_acc.display * 10_000.0).floor() / 10_000.0;
        let text = format!("{:.2}%", floored * 100.0);
        let top_units = self.l_score_h + 9.0;

        let Some(font) = self.legacy.as_ref().and_then(|l| l.score.as_ref()) else { return };
        let v = m.virt;

        let k = 0.6 * 0.96 * m.virt;
        // Remember the run height so the PP counter can hang below it.
        self.l_acc_h = font.max_digit_h() * 0.6 * 0.96;
        let right = m.screen_w - 17.0 * v;
        let baseline = m.virt([0.0, top_units])[1] + font.max_digit_h() * k;
        // The scaled quad width the song-progress circle anchors to:
        // `run_width` already uses framework `TextBuilder.Bounds` semantics
        // (overlap only between glyphs).
        self.l_acc_w = font.run_width(&text, true) * 0.6 * 0.96;
        font.draw_right(list, assets.atlas, &text, right, baseline, k, Colour::WHITE, Blend::Alpha);
    }

    /// `LegacyDefaultComboCounter`: BottomLeft + margin 10, Scale 1.28,
    /// Combo font, "{n}x". The additive pop-out burst (`transformPopOut`)
    /// fires behind every increment; the displayed value pulses
    /// (`transformPopOutSmall`) and steps up 160ms later.
    fn draw_legacy_combo(&mut self, assets: &Assets, list: &mut DrawList, m: &Mapper, t: f64) {
        // Time-based state (delayed +1 / roll-down / fade) advances on the
        // frame clock — see `LegacyCombo::tick`.
        self.l_combo.tick(t);
        let combo = &self.l_combo;
        let (big_pop, small_scale, alpha, displayed, roll_active) =
            (combo.big_pop, combo.small_scale(t) as f32, combo.alpha as f32, combo.displayed.round() as i64, combo.roll.is_some());

        let Some(font) = self.legacy.as_ref().and_then(|l| l.combo.as_ref()) else { return };

        let v = m.virt;
        let k = 1.28 * v;
        let left = 10.0 * v;
        let baseline = m.screen_h - 10.0 * v;
        let h_unit = font.max_digit_h();
        // `LegacyDefaultComboCounter.updateLayout`:
        // `OriginPosition = (0 | 3, 0.625 * H + 9)`, `Position = (0, -0.375 * H + 9)`.
        // Distance from the scale origin down to the text box bottom is
        // `0.375 * H - 9`, so scaling by `s` shifts the box bottom by
        // `(s - 1) * (0.375 * H - 9)` in counter-local units (`* k` on screen).
        let origin_to_bottom = 0.375 * h_unit - 9.0;
        let text = |value: i32| format!("{}x", value);

        // Additive pop-out behind (`popOutCount`): text of the burst value,
        // scale 1.56 → 1 and alpha .6 → 0 over 300ms, linear. `OriginPosition.X = 3`
        // shifts its left edge by `-3 * s` in counter-local units (`* k`).
        if let Some((start, value)) = big_pop {
            let x = t - start;
            if x >= 0.0 && x < 300.0 {
                let s = value_at(x, 0.0, 300.0, 1.56, 1.0, Easing::Linear) as f32;
                let a = value_at(x, 0.0, 300.0, 0.6, 0.0, Easing::Linear) as f32;
                if a > 0.004 {
                    font.draw_left(
                        list,
                        assets.atlas,
                        &text(value),
                        left - 3.0 * s * k,
                        baseline + (s - 1.0) * origin_to_bottom * k,
                        k * s,
                        Colour::WHITE.opacity(a),
                        Blend::Additive,
                        false,
                    );
                }
            }
        }

        if alpha > 0.004 && (displayed > 0 || roll_active || combo.zero_fade.is_some()) {
            font.draw_left(
                list,
                assets.atlas,
                &text(displayed as i32),
                left,
                baseline + (small_scale - 1.0) * origin_to_bottom * k,
                k * small_scale,
                Colour::WHITE.opacity(alpha),
                Blend::Alpha,
                false,
            );
        }
    }

    /// `LegacyHealthDisplay`: scorebar-bg at the screen top-left corner,
    /// the fill (masked by HP, smoothed 200ms OutQuint) inset (3,10)·1.6
    /// old-style / (7.5,7.8)·1.6 new-style, and the marker riding the
    /// fill's leading edge. New style tints fill+marker by HP and blends
    /// the marker additively above half; old style swaps
    /// ki/kidanger/kidanger2 at 0.5/0.2. Successful hits flash the marker
    /// (scale → 2.0 epic / 1.6 normal, 120ms Out) and bulge it; health
    /// gains also bulge it (`1.2 → 0.8`, 150ms linear).
    fn draw_legacy_health(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper, hp: f64, t: f64, rate: f64) {
        let rt = t / rate;
        // Snapshot the skin pieces (cheap: textures are Copy handles, the
        // animation a small frame vec) so the health state can be mutated
        // below without aliasing `self.legacy`.
        let (bg, fill_anim, new_style, marker_new, ki, kidanger, kidanger2) = {
            let Some(hud) = self.legacy.as_ref() else { return };
            match (hud.health_bg, hud.health_fill.clone()) {
                (Some(bg), Some(fill)) => (
                    bg,
                    fill,
                    hud.health_new_style,
                    hud.health_marker,
                    hud.health_ki,
                    hud.health_kidanger,
                    hud.health_kidanger2,
                ),
                _ => return,
            }
        };

        let v = m.virt;
        let state = &mut self.l_health;
        if state.last_t.is_finite() && rt < state.last_t {
            state.bulge = None;
            state.flash = None;
            state.hits_done = game.hit_times.partition_point(|&ht| ht <= t);
        }

        // `HealthDisplay.onNewJudgement` -> `LegacyHealthDisplay.Flash()` on
        // successful hits (which also calls `Bulge()`).
        let hit_n = game.hit_times.partition_point(|&ht| ht <= t);
        if state.hits_done > hit_n {
            state.hits_done = hit_n;
        }
        if hit_n > state.hits_done {
            let ht = game.hit_times[hit_n - 1] / rate;
            state.flash = Some((ht, hp >= 0.5));
            state.bulge = Some(ht);
            state.hits_done = hit_n;
        }
        // `HealthChanged(increase)`: gains also bulge the marker.
        if hp > state.prev_hp + 0.001 {
            state.bulge = Some(rt);
        }
        state.prev_hp = hp;

        // Background sprite, top-left of the screen.
        let bg_w = bg.display_width() * v;
        let bg_h = bg.display_height() * v;
        list.image(assets.atlas, bg.region, [bg_w * 0.5, bg_h * 0.5], [bg_w, bg_h], 0.0, Colour::WHITE, Blend::Alpha);

        // Fill: animated frame (`LegacyFill`'s scorebar-colour animation),
        // masked to the smoothed HP width. The per-frame width tween is
        // `Interpolation.ValueAt(ElapsedFrameTime clamped 200, width,
        // hp·max, 0, 200, OutQuint)` on the real-time UI clock `rt`.
        let (off_x, off_y) = if new_style { (7.5 * 1.6, 7.8 * 1.6) } else { (3.0 * 1.6, 10.0 * 1.6) };
        let frame = fill_anim.frame_at(rt);
        let max_w = frame.display_width() as f64;
        let fill_h = frame.display_height() * v;
        let dt = if state.last_t.is_finite() && rt > state.last_t { (rt - state.last_t).clamp(0.0, 200.0) } else { 200.0 };
        state.fill_w = value_at(dt, 0.0, 200.0, state.fill_w, hp * max_w, Easing::OutQuint);
        state.last_t = rt;
        let frac = if max_w > 0.0 { (state.fill_w / max_w).clamp(0.0, 1.0) } else { 0.0 };

        let fill_x = off_x * v;
        let fill_y = off_y * v;
        let fill_w = max_w as f32 * v * frac as f32;
        if fill_w > 0.5 {
            let tint = if new_style { legacy_fill_colour(hp) } else { Colour::WHITE };
            list.image_sub(
                assets.atlas,
                frame.region,
                [fill_x + fill_w * 0.5, fill_y + fill_h * 0.5],
                [fill_w, fill_h],
                0.0,
                tint,
                Blend::Alpha,
                0.0,
                0.0,
                frac as f32,
                1.0,
            );
        }

        // Marker: rides the fill's leading edge (right-middle for the new
        // style, right-top line for the old one).
        let marker_x = fill_x + fill_w;
        let marker_y = if new_style { fill_y + fill_h * 0.5 } else { fill_y };

        // Bulge animation factor (`Main.ScaleTo(1.2f).Then().ScaleTo(0.8f, 150)`):
        // once bulged, settles at 0.8 (does not snap back to 1.0).
        let bulge_s = match state.bulge {
            Some(b) if rt >= b => value_at(rt - b, 0.0, 150.0, 1.2, 0.8, Easing::Linear) as f32,
            _ => 1.0,
        };

        // Pick the marker texture + tint + blend mode for this style/HP.
        let (marker, tint, blend) = if new_style {
            let tint = legacy_fill_colour(hp);
            let blend = if hp >= 0.5 { Blend::Additive } else { Blend::Alpha };
            (marker_new, tint, blend)
        } else {
            let tex = if hp < 0.2 {
                kidanger2.or(kidanger).or(ki)
            } else if hp < 0.5 {
                kidanger.or(ki)
            } else {
                ki.or(kidanger)
            };
            (tex, Colour::WHITE, Blend::Alpha)
        };

        if let Some(marker) = marker {
            let mw = marker.display_width() * v * bulge_s;
            let mh = marker.display_height() * v * bulge_s;
            list.image(assets.atlas, marker.region, [marker_x, marker_y], [mw, mh], 0.0, tint, blend);

            // Flash: copy of the current marker texture bursting out
            // (`LegacyHealthDisplay.cs:155,223-240`: `explode` stays White —
            // only `Main` is tinted by `getFillColour`, so low-HP flashes don't
            // turn black; scale 1 → 2 epic / 1.6 normal, FadeOutFromOne, 120ms Out).
            if let Some((start, epic)) = state.flash {
                let x = rt - start;
                if x >= 0.0 && x < 120.0 {
                    let a = value_at(x, 0.0, 120.0, 1.0, 0.0, Easing::Out) as f32;
                    let s = value_at(x, 0.0, 120.0, 1.0, if epic { 2.0 } else { 1.6 }, Easing::Out) as f32;
                    let ew = marker.display_width() * v * s;
                    let eh = marker.display_height() * v * s;
                    list.image(
                        assets.atlas,
                        marker.region,
                        [marker_x, marker_y],
                        [ew, eh],
                        0.0,
                        Colour::WHITE.opacity(a),
                        if epic { Blend::Additive } else { Blend::Alpha },
                    );
                }
            }
        }
    }

    /// `LegacyKeyCounterDisplay`: a vertical column of `inputoverlay-key`
    /// boxes hanging off the right edge, centred vertically
    /// (`CentreRight` anchor, origin TopRight, Position (0, -40)·1.6),
    /// with the `inputoverlay-background` strip rotated 90° behind them.
    /// Each 46-unit box shows the key NAME until its first press, then
    /// the cumulative press count (`ScoreEntry` font), tinted
    /// `InputOverlayText`; the box squashes to 0.75 while pressed and the
    /// first two keys light up #ffde00, the third #f8009e.
    fn draw_legacy_keys(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, m: &Mapper, t: f64, rate: f64) {
        let v = m.virt;

        const BOX: f32 = 46.0;
        const SPACING: f32 = 1.2;

        // Stateless exact evaluation per key (`LegacyKeyCounter.cs:102-131`).
        let counts = key_counts_at(game, t);
        let rows: [(bool, f32, u32, f32, f32); 3] =
            std::array::from_fn(|k| legacy_key_state_at(&game.key_transitions[k], t, rate));

        // Draw with the skin borrow.
        let Some(hud) = self.legacy.as_ref() else { return };
        let text_colour = hud.input_text_colour;

        // Display container: CentreRight anchor, TopRight origin, (0, -64).
        let tr = [m.screen_w, m.screen_h * 0.5 - 64.0 * v];

        if let Some(bg) = hud.input_bg.as_ref() {
            let w = bg.display_width() * 1.05 * v; // u: vertical length
            let h = bg.display_height() * v;       // v: horizontal thickness
            let centre = [tr[0] + 1.0 * v - h * 0.5, tr[1] + w * 0.5];
            list.image(assets.atlas, bg.region, centre, [w, h], 90.0, Colour::WHITE, Blend::Alpha);
        }

        // Key flow (`LegacyKeyCounterDisplay.cs`): X = 0, Y = 7.35, spacing = 1.2.
        let flow_tr = [tr[0], tr[1] + 7.35 * v];

        let rate_safe = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        let rt = t / rate_safe;

        for k in 0..3 {
            let (pressed, press_s, _raw_count, row_name_a, row_count_a) = rows[k];
            let count = counts[k];
            // Trigger the 160ms Out name->count crossfade on the first COUNTED
            // press (`key_events`, ignoring lead-in/break presses where count==0).
            let (name_alpha, count_alpha) = if count == 0 {
                (1.0f32, 0.0f32)
            } else if let Some(first_ev) = game.key_events.iter().find(|e| e.counts[k] > 0) {
                let ft = first_ev.time / rate_safe;
                let na = value_at(rt, ft, ft + 160.0, 1.0, 0.0, Easing::Out) as f32;
                (na, 1.0 - na)
            } else {
                (row_name_a, row_count_a)
            };
            let row_top = flow_tr[1] + (k as f32) * (BOX + SPACING) * v;
            let centre = [flow_tr[0] - BOX * 0.5 * v, row_top + BOX * 0.5 * v];

            // Key sprite (native display size, centred in the 46-box),
            // tinted with the active colour while pressed.
            if let Some(key) = hud.input_key.as_ref() {
                let kw = key.display_width() * v * press_s;
                let kh = key.display_height() * v * press_s;
                let active = if k < 2 { Colour::from_hex(0xFFDE00) } else { Colour::from_hex(0xF8009E) };
                let tint = if pressed { active } else { Colour::WHITE };
                list.image(assets.atlas, key.region, centre, [kw, kh], 0.0, tint, Blend::Alpha);
            }

            // Overlay text (`LegacyKeyCounter.cs:111-116`): key name cross-fades
            // out over 160ms Out into the cumulative count starting at the first
            // counted press; uses `ScoreEntry` digits when complete, else TTF
            // fitted cleanly inside the 46-unit key box. Both ride `press_s`.
            if name_alpha > 0.004 {
                let size = 20.0 * v * press_s;
                draw_ttf_text(
                    list,
                    assets.atlas,
                    assets.semibold,
                    false,
                    KEY_ACTIONS[k],
                    [centre[0], centre[1]],
                    size,
                    text_colour.opacity(name_alpha),
                    0.0,
                    Blend::Alpha,
                );
            }
            if count_alpha > 0.004 {
                let text = format!("{}", count);
                if let Some(font) = hud.entry.as_ref() {
                    let tk = v * press_s;
                    let run_w = font.run_width(&text, false) * tk;
                    let baseline = centre[1] + font.max_digit_h() * 0.5 * tk;
                    font.draw_left(
                        list,
                        assets.atlas,
                        &text,
                        centre[0] - run_w * 0.5,
                        baseline,
                        tk,
                        text_colour.opacity(count_alpha),
                        Blend::Alpha,
                        false,
                    );
                } else {
                    let base_sz = 17.5 * v * press_s;
                    let max_w = 36.0 * v * press_s;
                    let raw_w = ttf_measure(assets.semibold, &text, base_sz, 0.0).0;
                    let size = if raw_w > max_w && raw_w > 1e-4 {
                        base_sz * (max_w / raw_w)
                    } else {
                        base_sz
                    };
                    draw_ttf_text(
                        list,
                        assets.atlas,
                        assets.semibold,
                        false,
                        &text,
                        [centre[0], centre[1]],
                        size,
                        text_colour.opacity(count_alpha),
                        0.0,
                        Blend::Alpha,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ArgonHealthState, LegacyCombo, SbCounterMode, ARGON_MAIN_BAR_COLOUR,
        ARGON_MAIN_BAR_GLOW_COLOUR, ARGON_MISS_BAR_END, ARGON_MISS_GLOW_END,
        ARGON_MISS_GLOW_START,
    };

    #[test]
    fn argon_health_miss_hold_release_and_recovery() {
        let mut hp = ArgonHealthState::new();
        // Start mid-song at 0.8 HP (snaps past initial fill).
        hp.update(&[], &[], 0.8, 5000.0, 1.0);
        assert!((hp.health_bar_value - 0.8).abs() < 1e-6);
        assert!((hp.glow_bar_value - 0.8).abs() < 1e-6);
        assert!(!hp.displaying_miss());

        // Miss at t = 5100 drops HP to 0.5: glowBarValue freezes at ~0.8,
        // barColour & glowColour switch to red.
        let misses = [5100.0];
        let hits = [5200.0];
        hp.update(&misses, &[], 0.5, 5100.0, 1.0);
        assert!(hp.displaying_miss());
        assert!((hp.glow_bar_value - 0.8).abs() < 1e-6);
        let gc0 = hp.glow_colour.eval(5100.0);
        assert!((gc0.r - ARGON_MISS_GLOW_START.r).abs() < 1e-4);
        assert!(gc0.g < 0.01 && gc0.b < 0.01 && (gc0.a - 1.0).abs() < 1e-4);

        // During the 500ms hold, a hit at 5200 must NOT override the red glow
        // (`if (!displayingMiss)`), and glowBarValue stays frozen while
        // healthBarValue damps down toward 0.5.
        for ms in (5116..=5580).step_by(16) {
            hp.update(&misses, &hits, 0.5, ms as f64, 1.0);
        }
        assert!(hp.displaying_miss());
        assert!((hp.glow_bar_value - 0.8).abs() < 1e-6);
        assert!(hp.health_bar_value < 0.52);
        let bc_mid = hp.bar_colour.eval(5580.0);
        assert!(bc_mid.r > 0.99 && bc_mid.g < 0.55 && bc_mid.g >= ARGON_MISS_BAR_END.g - 0.05);
        let gc_mid = hp.glow_colour.eval(5580.0);
        assert!(gc_mid.r >= ARGON_MISS_GLOW_END.r - 0.01 && gc_mid.g < 0.01);

        // At t = 5600 (+500ms), miss display finishes: glowBarValue eases to
        // 0.5 over 300ms OutQuint, and bar/glow colours ease back over 300ms In.
        hp.update(&misses, &hits, 0.5, 5600.0, 1.0);
        assert!(!hp.displaying_miss());
        hp.update(&misses, &hits, 0.5, 5950.0, 1.0);
        assert!((hp.glow_bar_value - 0.5).abs() < 0.02);
        let bc_done = hp.bar_colour.eval(5950.0);
        let gc_done = hp.glow_colour.eval(5950.0);
        assert!((bc_done.g - ARGON_MAIN_BAR_COLOUR.g).abs() < 1e-4);
        assert!((gc_done.b - ARGON_MAIN_BAR_GLOW_COLOUR.b).abs() < 1e-4);
        assert!((gc_done.a - ARGON_MAIN_BAR_GLOW_COLOUR.a).abs() < 1e-4);
    }

    #[test]
    fn argon_health_zero_hp_keeps_red_miss_colour() {
        let mut hp = ArgonHealthState::new();
        hp.update(&[], &[], 0.3, 5000.0, 1.0);
        let misses = [5100.0];
        hp.update(&misses, &[], 0.0, 5100.0, 1.0);
        assert!(hp.displaying_miss());
        // After 500ms at 0 HP, `finishMissDisplay` sees `Current == 0` so it
        // does NOT restore bar/glow colour back to white/cyan.
        hp.update(&misses, &[], 0.0, 5650.0, 1.0);
        assert!(!hp.displaying_miss());
        let gc = hp.glow_colour.eval(6000.0);
        assert!(gc.r > 0.95 && gc.g < 0.01 && gc.b < 0.01);
    }

    #[test]
    fn argon_health_hit_flash_pulses_white_and_recovers() {
        let mut hp = ArgonHealthState::new();
        hp.update(&[], &[], 0.9, 5000.0, 1.0);
        let hits = [5100.0];
        hp.update(&[], &hits, 0.9, 5100.0, 1.0);
        let peak = hp.glow_colour.eval(5130.0);
        assert!(peak.r > 0.99 && peak.g > 0.99 && peak.b > 0.99 && peak.a > 0.99);
        let settled = hp.glow_colour.eval(5450.0);
        assert!((settled.r - ARGON_MAIN_BAR_GLOW_COLOUR.r).abs() < 1e-4);
        assert!((settled.a - ARGON_MAIN_BAR_GLOW_COLOUR.a).abs() < 1e-4);
    }

    /// 密集流(<160ms 间隔)里 scheduled +1 永远被下一次增量作废;lazer 在
    /// `DisplayedCount = prev` 的 setter 增量路径追平 —— 每次命中后文字
    /// (经 tick)必须显示上一命中值并以 small pop 脉冲,而不是卡死不动。
    #[test]
    fn legacy_combo_dense_stream_catches_up() {
        let mut c = LegacyCombo::new();
        // 0 → 1(首击):displayed 仍 0,等 160ms 后的 +1。
        c.update(1, 100.0);
        c.tick(150.0);
        assert_eq!(c.displayed, 0.0, "160ms 内 displayed 不动");
        c.tick(261.0);
        assert_eq!(c.displayed, 1.0, "160ms 后 scheduled +1 落地");
        assert_eq!(c.small_pop, Some(260.0), "+1 落地同时打 small pop");

        // 稀疏流(间隔 > 160ms):scheduled +1 在事件 160ms 后落地。
        c.update(2, 300.0);
        assert_eq!(c.displayed, 1.0, "事件时刻 displayed=prev");
        c.tick(350.0);
        assert_eq!(c.displayed, 1.0, "160ms 内 displayed 不动");
        c.tick(461.0);
        assert_eq!(c.displayed, 2.0, "160ms 后 scheduled +1 落地");
        assert_eq!(c.small_pop, Some(460.0), "+1 落地同时打 small pop");

        // 密集流:间隔 100ms < 160ms,scheduled +1 被作废,靠 setter 追平。
        c.update(3, 500.0);
        assert_eq!(c.displayed, 2.0);
        assert_eq!(c.small_pop, Some(460.0), "displayed 未落后时无追平 pop");
        c.update(4, 600.0);
        assert_eq!(c.displayed, 3.0);
        assert_eq!(c.small_pop, Some(600.0), "密集流在事件时刻追平 small pop");
        c.tick(650.0);
        assert_eq!(c.displayed, 3.0, "作废的 scheduled +1 不得迟到的双跳");
        c.update(5, 700.0);
        c.tick(720.0);
        assert_eq!(c.displayed, 4.0);

        // break:滚回 0 按帧推进(20ms/单位线性),落地后 100ms 淡出。
        c.update(0, 1000.0);
        for t in (1000..1180).step_by(4) {
            c.tick(t as f64);
        }
        assert_eq!(c.displayed, 0.0, "滚回落地为 0");
        assert!(c.alpha > 0.0 && c.alpha < 1.0, "落地后 100ms 淡出进行中");
        c.tick(1600.0);
        assert_eq!(c.alpha, 0.0, "淡出完成");
    }

    #[test]
    fn legacy_combo_break_preserves_pop_and_zero_to_one_fades_cleanly() {
        let mut c = LegacyCombo::new();
        // 0 -> 1 then miss 50ms later (before 160ms delayed +1 fires):
        // big_pop must survive and zero_fade starts directly without bogus roll.
        c.update(1, 100.0);
        assert_eq!(c.big_pop, Some((100.0, 1)));
        c.tick(150.0);
        c.update(0, 150.0);
        assert_eq!(c.big_pop, Some((100.0, 1)), "break must not kill in-flight big_pop");
        assert!(c.roll.is_none(), "displayed == 0 should not create a bogus roll");
        assert_eq!(c.zero_fade, Some(150.0), "0 -> 1 -> 0 fades out directly over 100ms");
        c.tick(200.0);
        assert!((c.alpha - 0.5).abs() < 1e-6);
        c.tick(250.0);
        assert_eq!(c.alpha, 0.0);
    }

    /// Exact replay-frame key transitions: sub-frame press/release pairs stay
    /// intact (never swallowed by 60fps snapshots), Argon indicator delays 10ms
    /// before sliding and eases continuously on early release, and Legacy key
    /// counter eases scale continuously without jumping from 0.8 + cross-fades
    /// name->count over 160ms Out from the first press.
    #[test]
    fn key_counters_are_exact_and_continuous_on_early_release() {
        use super::{argon_key_state_at, legacy_key_state_at, value_at, Easing};
        use osu_replay_judge::replay::ReplayFrame;

        let frames = vec![
            ReplayFrame { time: 1000.0, position: (100.0, 100.0), left: true, right: false, smoke: false },
            // Very brief 5ms tap (< 10ms indicator delay, < 16.67ms 60fps frame).
            ReplayFrame { time: 1005.0, position: (100.0, 100.0), left: false, right: false, smoke: false },
            // Re-press 5ms later (still within 16.67ms frame!) and hold 40ms.
            ReplayFrame { time: 1010.0, position: (100.0, 100.0), left: true, right: false, smoke: false },
            ReplayFrame { time: 1050.0, position: (100.0, 100.0), left: false, right: false, smoke: false },
        ];
        let (tr, _events) = crate::game::build_key_transitions(&frames);
        assert_eq!(tr[0].len(), 4, "all 4 sub-frame transitions preserved");

        // Argon: at 1005ms (5ms into first tap), y_off is still 0.0 (10ms delay),
        // so releasing at 1005ms must NOT jump y_off to 4.0!
        let (a_1005, y_1005, _) = argon_key_state_at(&tr[0], 1005.0, 1.0);
        assert_eq!(y_1005, 0.0);
        assert!(a_1005 > 0.5 && a_1005 < 1.0);
        let (_, y_1008, _) = argon_key_state_at(&tr[0], 1008.0, 1.0);
        assert_eq!(y_1008, 0.0, "releasing during 10ms delay stays at y_off=0");

        // Second press at 1010ms, released at 1050ms (30ms into the 60ms slide):
        let (_, y_at_rel, _) = argon_key_state_at(&tr[0], 1050.0, 1.0);
        let expected_y_at_rel = value_at(1050.0, 1020.0, 1080.0, 0.0, 4.0, Easing::OutQuint);
        assert!((y_at_rel - expected_y_at_rel).abs() < 1e-12);
        // 50ms after release, y_off eases from actual y_at_rel -> 0 (not 4.0 -> 0).
        let (_, y_after, _) = argon_key_state_at(&tr[0], 1100.0, 1.0);
        let expected_y_after = value_at(1100.0, 1050.0, 1300.0, expected_y_at_rel, 0.0, Easing::OutQuart);
        assert!((y_after - expected_y_after).abs() < 1e-12);

        // Legacy: count = 2 at 1050ms, continuous scale (no snap to 0.8 on release),
        // and 160ms Out cross-fade from first press (1000ms).
        let (pressed, scale_rel, count, name_a, count_a) = legacy_key_state_at(&tr[0], 1050.0, 1.0);
        assert!(!pressed);
        assert_eq!(count, 2);
        assert!(scale_rel > 0.85 && scale_rel < 1.0, "early release scale {scale_rel} must not snap to 0.8");
        let expected_name_a = value_at(1050.0, 1000.0, 1160.0, 1.0, 0.0, Easing::Out) as f32;
        assert!((name_a - expected_name_a).abs() < 1e-6);
        assert!((count_a - (1.0 - expected_name_a)).abs() < 1e-6);
    }

    /// Under DT (rate 1.5), `HUDOverlay` runs on the real-time UI clock (`rt = t / rate`)
    /// and `BarHitErrorMeter` scales hit windows by `1 / rate` so `UrEvent.offset`
    /// (`time_offset / rate`) lands in the exact judgement band.
    #[test]
    fn hud_dt_uses_real_time_clock_and_scaled_ur_windows() {
        use super::{argon_key_state_at, ArgonHealthState, HudState};
        use crate::draw::DrawList;
        use crate::game::{KeyTransition, UrEvent};
        use crate::scene::{colour_for_result, Assets, Mapper};
        use osu_replay_judge::score::HitResult;

        // 1. ArgonHealthState miss hold: 500ms REAL time = 750ms map time under DT (1.5).
        let mut hp = ArgonHealthState::new();
        hp.update(&[], &[], 0.8, 9000.0, 1.5);
        let misses = [9150.0];
        hp.update(&misses, &[], 0.5, 9150.0, 1.5);
        assert!(hp.displaying_miss());
        // +600ms map time = +400ms real time (< 500ms real): still holding miss!
        hp.update(&misses, &[], 0.5, 9750.0, 1.5);
        assert!(hp.displaying_miss(), "600ms map-time under DT is 400ms real-time (< 500ms hold)");
        // +750ms map time = +500ms real time: miss hold finishes.
        hp.update(&misses, &[], 0.5, 9900.0, 1.5);
        assert!(!hp.displaying_miss(), "750ms map-time under DT is 500ms real-time");

        // 2. ArgonKeyCounter: 10ms real-time indicator delay = 15ms map time under DT (1.5).
        let tr = [KeyTransition { time: 1000.0, pressed: true, position: [0.0, 0.0] }];
        let (_, y_1012, _) = argon_key_state_at(&tr, 1012.0, 1.5);
        assert_eq!(y_1012, 0.0, "12ms map-time under DT is 8ms real-time (< 10ms delay)");
        let (_, y_1030, _) = argon_key_state_at(&tr, 1030.0, 1.5);
        assert!(y_1030 > 0.0, "30ms map-time under DT is 20ms real-time (> 10ms delay)");

        // 3. BarHitErrorMeter: under DT (1.5), a 100 (Ok) hit with raw time_offset = 65ms
        //    (great = 49.5ms, ok = 99.5ms, meh = 149.5ms) has UrEvent.offset = 65 / 1.5 = 43.33ms.
        //    Its tick X must sit OUTSIDE the Great band (`65 / 149.5 * half_w`), NOT inside it!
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
256,192,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 64, false, false).unwrap();
        assert!((game.rate - 1.5).abs() < 1e-6);
        let raw_offset = 65.0; // > great (49.5), < ok (99.5) -> Ok (100)
        game.ur_events = vec![UrEvent {
            time: 1000.0,
            offset: raw_offset / game.rate,
            result: HitResult::Ok,
            ur: 0.0,
            mean: raw_offset / game.rate,
        }];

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
        let mapper = Mapper::new(1280, 720);
        let mut hud = HudState::new();
        let mut list = DrawList::new();
        // 150ms map-time after hit = 100ms real-time (tick at full 0.6 alpha).
        hud.draw_ur_bar(&game, &assets, &mut list, &mapper, 1150.0, game.rate);

        let ok_col = colour_for_result(HitResult::Ok);
        let half_w = 230.0 * mapper.virt;
        let expected_x = mapper.screen_w * 0.5 + (raw_offset / game.hit_windows.2) as f32 * half_w;
        let great_edge_x = mapper.screen_w * 0.5 + (game.hit_windows.0 / game.hit_windows.2) as f32 * half_w;
        // Find the Ok-coloured vertical tick (MODE_ROUNDED = 11.0, exact height 14*virt, Additive).
        let tick = list
            .vertices
            .chunks_exact(4)
            .find(|q| {
                (q[0].aux[0] - crate::draw::MODE_ROUNDED).abs() < 1e-4
                    && (q[0].color[0] - ok_col.r).abs() < 1e-3
                    && (q[0].color[1] - ok_col.g).abs() < 1e-3
                    && (q[0].color[2] - ok_col.b).abs() < 1e-3
                    && (q[0].color[3] - 0.6).abs() < 0.05
            })
            .expect("expected Ok judgement tick on UR bar");
        let tick_cx = (tick[0].pos[0] + tick[2].pos[0]) * 0.5;
        let tick_h = tick[0].color2[1] * 2.0;
        assert!(
            (tick_cx - expected_x).abs() < 0.5,
            "DT Ok tick x={tick_cx} should be at {expected_x} (outside Great edge {great_edge_x})"
        );
        assert!(
            (tick_h - 14.0 * mapper.virt).abs() < 0.1,
            "UR tick height {tick_h} should match judgement_line_width 14*virt ({})",
            14.0 * mapper.virt
        );
        assert!(tick_cx > great_edge_x, "DT Ok tick must land outside Great zone");

        // 4. BarHitErrorMeter Meh outer tail gradient (`MODE_FLAT = 6.0`):
        //    must fade HORIZONTALLY from inner edge (`axis_a`) to outer edge (`0.0`),
        //    never vertically top-to-bottom.
        let meh_col = colour_for_result(HitResult::Meh);
        let tails: Vec<&[crate::draw::Vertex]> = list
            .vertices
            .chunks_exact(4)
            .filter(|q| {
                (q[0].aux[0] - 6.0).abs() < 1e-4
                    && (q[0].color[0] - meh_col.r).abs() < 1e-3
                    && (q[0].color[1] - meh_col.g).abs() < 1e-3
                    && (q[0].color[2] - meh_col.b).abs() < 1e-3
            })
            .collect();
        assert_eq!(tails.len(), 2, "expected left and right Meh fade tails");
        let cx = mapper.screen_w * 0.5;
        for q in tails {
            let left_is_outer = (q[0].pos[0] - cx).abs() > (q[1].pos[0] - cx).abs();
            // Top-left & bottom-left must share alpha; top-right & bottom-right must share alpha.
            assert!((q[0].color[3] - q[3].color[3]).abs() < 1e-5, "left edge must be uniform vertically");
            assert!((q[1].color[3] - q[2].color[3]).abs() < 1e-5, "right edge must be uniform vertically");
            if left_is_outer {
                assert!(q[0].color[3] < 1e-4 && q[1].color[3] > 0.1, "left tail must fade to 0 on outer left");
            } else {
                assert!(q[0].color[3] > 0.1 && q[1].color[3] < 1e-4, "right tail must fade to 0 on outer right");
            }
        }
    }

    #[test]
    fn argon_accuracy_floors_without_99_100_overflow() {
        assert_eq!(super::format_argon_accuracy(99.996), ("99".into(), ".99".into()));
        assert_eq!(super::format_argon_accuracy(98.996), ("98".into(), ".99".into()));
        assert_eq!(super::format_argon_accuracy(89.9999), ("89".into(), ".99".into()));
        assert_eq!(super::format_argon_accuracy(99.1), ("99".into(), ".10".into()));
        assert_eq!(super::format_argon_accuracy(100.0), ("100".into(), ".00".into()));
    }

    #[test]
    fn argon_song_progress_cache_density_tiers_and_time_format() {
        use super::{build_song_progress_cache, format_song_time};

        assert_eq!(format_song_time(-2500.0), "-0:02");
        assert_eq!(format_song_time(0.0), "0:00");
        assert_eq!(format_song_time(65_900.0), "1:05");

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
100,200,1000,1,0,0:0:0:0:
200,200,8000,1,0,0:0:0:0:
250,200,8030,1,0,0:0:0:0:
300,200,8060,1,0,0:0:0:0:
350,200,8090,1,0,0:0:0:0:
400,200,10000,1,0,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let cache = build_song_progress_cache(&game);
        let peak_tier = cache.classic_tiers.iter().copied().max().unwrap_or(0);
        assert_eq!(peak_tier, 5);
        assert!(cache.classic_tiers[150..180].iter().copied().max().unwrap_or(0) >= 4);
    }

    #[test]
    fn hud_draws_bpm_counter_and_lazer_argon_song_progress() {
        use super::HudState;
        use crate::draw::DrawList;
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
0,333.3333333333,4,1,0,100,1,0

[HitObjects]
100,200,1000,1,0,0:0:0:0:
200,200,3000,1,0,0:0:0:0:
300,200,5000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.kiai_ranges = vec![(2500.0, 4000.0)];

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
        let mapper = Mapper::new(1280, 720);

        let mut hud = HudState::new();
        assert!(hud.bpm_display);
        assert!(hud.song_progress);

        let mut list_on = DrawList::new();
        hud.draw(&game, &assets, &mut list_on, &mapper, 3000.0);
        assert_eq!(hud.ur_bar_y, 716.0, "UR bar must shift up above Argon song progress");
        let bottom_with_bpm = hud.top_right_column_bottom(&game, &assets);
        assert!(list_on.runs.iter().any(|r| r.0 == crate::draw::Blend::Additive));
        for q in list_on.vertices.chunks_exact(4) {
            if q[0].pos[1] > 728.0 * mapper.virt {
                let c = q[0].color;
                assert!(
                    (c[0] - c[1]).abs() < 0.05 && (c[1] - c[2]).abs() < 0.05,
                    "ArgonSongProgress must stay neutral grey/white (got {c:?})"
                );
            }
        }

        // Toggling BPM off reduces top_right_column_bottom cleanly; disabling song progress restores UR bar y=736.
        hud.bpm_display = false;
        hud.song_progress = false;
        let mut list_off = DrawList::new();
        hud.draw(&game, &assets, &mut list_off, &mapper, 3100.0);
        assert_eq!(hud.ur_bar_y, 736.0);
        let bottom_no_bpm = hud.top_right_column_bottom(&game, &assets);
        assert!(bottom_with_bpm > bottom_no_bpm);
    }

    #[test]
    fn argon_strain_graph_wave_split_and_miss_sb_markers() {
        use super::{build_strain_graph_cache, HudState};
        use crate::draw::{Colour, DrawList};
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
100,200,1000,1,0,0:0:0:0:
200,200,2000,1,0,0:0:0:0:
300,200,3000,1,0,0:0:0:0:
400,200,5000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.strain_aim_pts = vec![(1000.0, 1.0), (2000.0, 3.0), (3000.0, 0.5), (5000.0, 4.0)];
        game.full_miss_times = vec![2000.0];
        game.slider_break_times = vec![3000.0];

        let cache = build_strain_graph_cache(&game);
        assert_eq!(cache.samples.len(), 128);
        assert!(cache.samples.iter().all(|&v| (0.059..=1.001).contains(&v)));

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

        let in_card = |q: &[crate::draw::Vertex]| -> bool {
            let cx = (q[0].pos[0] + q[2].pos[0]) * 0.5;
            let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
            cx >= 34.0 * v && cx <= 270.0 * v && cy >= 102.0 * v && cy <= 172.0 * v
        };
        let max_alpha_for = |list: &DrawList, hex: u32| -> f32 {
            let target = Colour::from_hex(hex);
            list.vertices
                .chunks_exact(4)
                .filter(|q| in_card(q))
                .filter(|q| {
                    let c = q[0].color;
                    (c[0] - target.r).abs() < 0.03
                        && (c[1] - target.g).abs() < 0.03
                        && (c[2] - target.b).abs() < 0.03
                })
                .map(|q| q[0].color[3])
                .fold(0.0f32, f32::max)
        };

        // Both before (t=1500) and after (t=3500) Miss/SB timestamps, markers render
        // uniformly as opaque muted dots (no transparency washout or glow).
        let mut hud = HudState::new();
        assert!(hud.strain_graph);
        let mut list_early = DrawList::new();
        hud.draw(&game, &assets, &mut list_early, &mapper, 1500.0);
        let early_miss_a = max_alpha_for(&list_early, 0xC42432);
        let early_sb_a = max_alpha_for(&list_early, 0xCC8A2E);
        assert!((early_miss_a - 1.0).abs() < 0.03, "early Miss marker alpha={early_miss_a}");
        assert!((early_sb_a - 1.0).abs() < 0.03, "early SB marker alpha={early_sb_a}");

        let mut list_mid = DrawList::new();
        hud.draw(&game, &assets, &mut list_mid, &mapper, 3500.0);
        let mid_miss_a = max_alpha_for(&list_mid, 0xC42432);
        let mid_sb_a = max_alpha_for(&list_mid, 0xCC8A2E);
        assert!((mid_miss_a - 1.0).abs() < 0.03, "reached Miss marker alpha={mid_miss_a}");
        assert!((mid_sb_a - 1.0).abs() < 0.03, "reached SB marker alpha={mid_sb_a}");

        // Disabling strain_graph clears the entire card region.
        hud.strain_graph = false;
        let mut list_off = DrawList::new();
        hud.draw(&game, &assets, &mut list_off, &mapper, 3600.0);
        assert_eq!(list_off.vertices.chunks_exact(4).filter(|q| in_card(q)).count(), 0);
    }

    #[test]
    fn bpm_renders_above_pp_in_top_right_column() {
        use super::HudState;
        use crate::draw::DrawList;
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
0,333.3333333333,4,1,0,100,1,0

[HitObjects]
100,200,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.pp_events = vec![(1000.0, 123.0)];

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
        let mapper = Mapper::new(1280, 720);

        let top_right_ys = |list: &DrawList| -> Vec<f32> {
            list.vertices
                .chunks_exact(4)
                .filter(|q| q[0].pos[0] > 1000.0 * mapper.virt && q[0].pos[1] < 200.0 * mapper.virt)
                .map(|q| q[0].pos[1].min(q[2].pos[1]))
                .collect()
        };

        let mut base = HudState::new();
        base.bpm_display = false;
        base.pp_display = false;
        base.song_progress = false;
        base.judgement_counter = false;
        let mut l_base = DrawList::new();
        base.draw(&game, &assets, &mut l_base, &mapper, 1000.0);
        // `ArgonAccuracyCounter` renders `[digits/symbols]` + `"ACCURACY"` label (`Y = 20..62`).
        let acc_max_y = top_right_ys(&l_base)
            .into_iter()
            .fold(f32::NEG_INFINITY, f32::max)
            .max((20.0 + 12.0 + super::COUNTER_BOX) * mapper.virt);

        let mut only_bpm = HudState::new();
        only_bpm.pp_display = false;
        only_bpm.song_progress = false;
        only_bpm.judgement_counter = false;
        let mut l_bpm = DrawList::new();
        only_bpm.draw(&game, &assets, &mut l_bpm, &mapper, 1000.0);
        let bpm_quads: Vec<&[crate::draw::Vertex]> = l_bpm
            .vertices
            .chunks_exact(4)
            .filter(|q| {
                q[0].pos[0] > 1000.0 * mapper.virt
                    && q[0].pos[1] < 200.0 * mapper.virt
                    && q[0].pos[1].min(q[2].pos[1]) > acc_max_y + 1.0
            })
            .collect();
        assert!(!bpm_quads.is_empty(), "BPM counter quads missing below accuracy");
        let blue_lighter = crate::draw::Colour::from_hex(0xDDFFFF);
        assert!(
            bpm_quads.iter().all(|q| {
                let c = q[0].color;
                (c[0] - blue_lighter.r).abs() < 0.02
                    && (c[1] - blue_lighter.g).abs() < 0.02
                    && (c[2] - blue_lighter.b).abs() < 0.02
            }),
            "BPM counter must use BlueLighter #DDFFFF"
        );
        // Rightmost quads belong to the smaller 8px "BPM" suffix, to the right of the 16px digits.
        let max_x_quad = bpm_quads
            .iter()
            .max_by(|a, b| a[0].pos[0].total_cmp(&b[0].pos[0]))
            .unwrap();
        let min_x_quad = bpm_quads
            .iter()
            .min_by(|a, b| a[0].pos[0].total_cmp(&b[0].pos[0]))
            .unwrap();
        let suffix_h = (max_x_quad[2].pos[1] - max_x_quad[0].pos[1]).abs();
        let digit_h = (min_x_quad[2].pos[1] - min_x_quad[0].pos[1]).abs();
        assert!(
            suffix_h <= 9.0 * mapper.virt && digit_h > suffix_h,
            "expected 'BPM' suffix ({suffix_h}) to sit right of larger digits ({digit_h})"
        );
        let bpm_min_y = bpm_quads
            .iter()
            .map(|q| q[0].pos[1].min(q[2].pos[1]))
            .fold(f32::INFINITY, f32::min);
        let bpm_max_y = bpm_quads
            .iter()
            .map(|q| q[0].pos[1].min(q[2].pos[1]))
            .fold(f32::NEG_INFINITY, f32::max);

        let mut both = HudState::new();
        both.song_progress = false;
        both.judgement_counter = false;
        let mut l_both = DrawList::new();
        both.draw(&game, &assets, &mut l_both, &mapper, 1000.0);
        let pp_below_bpm_ys: Vec<f32> = top_right_ys(&l_both)
            .into_iter()
            .filter(|&y| y > bpm_max_y + 1.0)
            .collect();
        assert!(!pp_below_bpm_ys.is_empty(), "PP counter quads missing below BPM");
        let pp_below_bpm_min_y = pp_below_bpm_ys.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(
            pp_below_bpm_min_y > bpm_min_y + 14.0 * mapper.virt,
            "PP ({pp_below_bpm_min_y}) must sit cleanly below BPM ({bpm_min_y})"
        );

        // When BPM is hidden, PP shifts up to take the upper slot under Accuracy.
        let mut only_pp = HudState::new();
        only_pp.bpm_display = false;
        only_pp.song_progress = false;
        only_pp.judgement_counter = false;
        let mut l_pp = DrawList::new();
        only_pp.draw(&game, &assets, &mut l_pp, &mapper, 1000.0);
        let pp_alone_ys: Vec<f32> = top_right_ys(&l_pp)
            .into_iter()
            .filter(|&y| y > acc_max_y + 1.0)
            .collect();
        assert!(!pp_alone_ys.is_empty());
        let pp_alone_min_y = pp_alone_ys.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(pp_alone_min_y < pp_below_bpm_min_y);
    }

    #[test]
    fn judgement_counts_at_and_argon_judgement_counter_draw() {
        use super::HudState;
        use crate::draw::DrawList;
        use crate::game::ScoreEvent;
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
100,200,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.score_events = vec![
            ScoreEvent { time: 1000.0, combo: 1, score: 300, classic_score: 300, accuracy: 1.0, counts: [1, 0, 0, 0], slider_breaks: 0 },
            ScoreEvent { time: 1500.0, combo: 2, score: 400, classic_score: 400, accuracy: 0.75, counts: [1, 1, 0, 0], slider_breaks: 1 },
            ScoreEvent { time: 2000.0, combo: 3, score: 450, classic_score: 450, accuracy: 0.6, counts: [1, 1, 1, 0], slider_breaks: 2 },
            ScoreEvent { time: 2500.0, combo: 0, score: 450, classic_score: 450, accuracy: 0.5, counts: [1, 1, 1, 1], slider_breaks: 2 },
        ];
        assert_eq!(game.judgement_counts_at(500.0), [0, 0, 0, 0]);
        assert_eq!(crate::judgement_counts_at(&game, 1000.0), [1, 0, 0, 0]);
        assert_eq!(crate::judgement_counts_at(&game, 2200.0), [1, 1, 1, 0]);
        assert_eq!(crate::judgement_counts_at(&game, 3000.0), [1, 1, 1, 1]);
        // Non-classic mode (`classic == false`) forces slider_breaks_at to 0.
        assert!(!game.classic);
        assert_eq!(game.slider_breaks_at(3000.0), 0);
        assert_eq!(crate::slider_breaks_at(&game, 3000.0), 0);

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
        let mapper = Mapper::new(1280, 720);

        let mut hud_on = HudState::new();
        assert!(hud_on.judgement_counter);
        let mut list_on = DrawList::new();
        hud_on.draw(&game, &assets, &mut list_on, &mapper, 2600.0);

        let mut hud_off = HudState::new();
        hud_off.judgement_counter = false;
        let mut list_off = DrawList::new();
        hud_off.draw(&game, &assets, &mut list_off, &mapper, 2600.0);

        let in_centre_left = |q: &[crate::draw::Vertex]| -> bool {
            let x = q[0].pos[0];
            let y = q[0].pos[1];
            x >= 20.0 * mapper.virt
                && x <= 250.0 * mapper.virt
                && y >= 200.0 * mapper.virt
                && y <= 550.0 * mapper.virt
        };
        let off_count = list_off.vertices.chunks_exact(4).filter(|q| in_centre_left(q)).count();
        assert_eq!(off_count, 0, "centre-left judgement region should be empty when disabled");

        let extra: Vec<&[crate::draw::Vertex]> = list_on
            .vertices
            .chunks_exact(4)
            .filter(|q| in_centre_left(q))
            .collect();
        assert!(extra.len() >= 12, "expected labels + digits for 4 rows");

        let has_colour = |hex: u32, quads: &[&[crate::draw::Vertex]]| -> bool {
            let target = crate::draw::Colour::from_hex(hex);
            quads.iter().any(|q| {
                let c = q[0].color;
                (c[0] - target.r).abs() < 0.01
                    && (c[1] - target.g).abs() < 0.01
                    && (c[2] - target.b).abs() < 0.01
            })
        };
        assert!(has_colour(0x66CCFF, &extra), "GREAT label colour missing");
        assert!(has_colour(0x88B300, &extra), "OK label colour missing");
        assert!(has_colour(0xFFCC22, &extra), "MEH label colour missing");
        assert!(has_colour(0xED1121, &extra), "MISS label colour missing");

        let wire_quads = extra.iter().filter(|q| (q[0].color[3] - 0.25).abs() < 0.02).count();
        assert_eq!(wire_quads, 4, "expected 1 wireframe behind each of the 4 single-digit counts");
        assert!(!has_colour(0xED7787, &extra), "SB row should stay hidden by default on non-classic replays");

        // `SbCounterMode::On` forces SB visible even on non-classic replays.
        hud_on.slider_break_counter = SbCounterMode::On;
        let mut list_lazer_on = DrawList::new();
        hud_on.draw(&game, &assets, &mut list_lazer_on, &mapper, 2600.0);
        let extra_lazer_on: Vec<&[crate::draw::Vertex]> = list_lazer_on
            .vertices
            .chunks_exact(4)
            .filter(|q| in_centre_left(q))
            .collect();
        assert!(
            has_colour(0xED7787, &extra_lazer_on),
            "SB row (#ED7787) should render when forced On"
        );

        // `SbCounterMode::Auto` on classic/stable replay draws the 5th SB row (#ED7787).
        game.classic = true;
        hud_on.slider_break_counter = SbCounterMode::Auto;
        assert_eq!(game.slider_breaks_at(2600.0), 2);
        let mut list_classic_auto = DrawList::new();
        hud_on.draw(&game, &assets, &mut list_classic_auto, &mapper, 2600.0);
        let extra_classic_auto: Vec<&[crate::draw::Vertex]> = list_classic_auto
            .vertices
            .chunks_exact(4)
            .filter(|q| in_centre_left(q))
            .collect();
        assert!(
            has_colour(0xED7787, &extra_classic_auto),
            "SB row (#ED7787) missing when classic && SbCounterMode::Auto"
        );

        // `SbCounterMode::Off` hides SB even on classic/stable replays.
        hud_on.slider_break_counter = SbCounterMode::Off;
        let mut list_classic_off = DrawList::new();
        hud_on.draw(&game, &assets, &mut list_classic_off, &mapper, 2600.0);
        let extra_classic_off: Vec<&[crate::draw::Vertex]> = list_classic_off
            .vertices
            .chunks_exact(4)
            .filter(|q| in_centre_left(q))
            .collect();
        assert!(
            !has_colour(0xED7787, &extra_classic_off),
            "SB row should stay hidden when SbCounterMode::Off even on classic replays"
        );
    }

    #[test]
    fn flow_key_counter_matches_lazer_timing_and_aligns_above_key_counters() {
        use super::{flow_bars_at, value_at, Easing, HudState};
        use crate::draw::{DrawList, MODE_ROUNDED};
        use crate::game::KeyTransition;
        use crate::scene::{Assets, Mapper};

        // Press for 100ms (1000..1100), then hold long (1500..2200) -> caps at height 1.0,
        // and slides past cutoff after release.
        let tr = [
            KeyTransition { time: 1000.0, pressed: true, position: [0.0, 0.0] },
            KeyTransition { time: 1100.0, pressed: false, position: [0.0, 0.0] },
            KeyTransition { time: 1500.0, pressed: true, position: [0.0, 0.0] },
            KeyTransition { time: 2200.0, pressed: false, position: [0.0, 0.0] },
        ];

        // While held at 1050ms: 50 / 500 = 0.1 height, anchored at bottom (rel_y = 0).
        let b = flow_bars_at(&tr, 1050.0, 1.0, 500.0);
        assert_eq!(b.len(), 1);
        assert!((b[0].rel_h - 0.1).abs() < 1e-6);
        assert_eq!(b[0].rel_y, 0.0);
        assert_eq!(b[0].alpha, 1.0);

        // 150ms after release (t=1250): frozen rel_h = 0.2, rel_y = -0.3, OutQuart alpha -> 0.8.
        let b = flow_bars_at(&tr, 1250.0, 1.0, 500.0);
        assert_eq!(b.len(), 1);
        assert!((b[0].rel_h - 0.2).abs() < 1e-6);
        assert!((b[0].rel_y - (-0.3)).abs() < 1e-6);
        let expected_a = value_at(1250.0, 1100.0, 1350.0, 1.0, 0.8, Easing::OutQuart) as f32;
        assert!((b[0].alpha - expected_a).abs() < 1e-6);

        // Long hold (1500..2200) checked at t=2100 (> 500ms after press, before cutoff=1600!):
        // must STILL be emitted and capped at rel_h = 1.0.
        let b = flow_bars_at(&tr, 2100.0, 1.0, 500.0);
        assert_eq!(b.len(), 1);
        assert!((b[0].rel_h - 1.0).abs() < 1e-6);
        assert_eq!(b[0].rel_y, 0.0);

        // Under DT (rate = 1.5): held 100ms map = 66.67ms real -> rel_h = 0.1333;
        // elapsed 50ms map after release = 33.33ms real -> rel_y = -0.0667.
        let b_dt = flow_bars_at(&tr, 1150.0, 1.5, 500.0);
        assert_eq!(b_dt.len(), 1);
        assert!((b_dt[0].rel_h - (100.0 / 1.5 / 500.0) as f32).abs() < 1e-4);
        assert!((b_dt[0].rel_y - (-(50.0 / 1.5 / 500.0) as f32)).abs() < 1e-4);

        // Layout check: aligned to the exact Z/X/C centres and strictly above ArgonKeyCounter.
        let map = "\
osu file format v14

[General]
Mode: 0
AudioLeadIn: 0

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
256,192,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).expect("load map");
        game.key_transitions[0] = vec![KeyTransition { time: 1000.0, pressed: true, position: [0.0, 0.0] }];
        game.key_transitions[1] = vec![KeyTransition { time: 1050.0, pressed: true, position: [0.0, 0.0] }];
        game.key_transitions[2] = vec![KeyTransition { time: 1100.0, pressed: true, position: [0.0, 0.0] }];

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

        let mut hud = HudState::new();
        assert!(!hud.key_flow, "key_flow must default off");
        hud.key_flow = true;
        let mut list = DrawList::new();
        hud.draw(&game, &assets, &mut list, &mapper, 1200.0);

        let flow_quads: Vec<&[crate::draw::Vertex]> = list
            .vertices
            .chunks_exact(4)
            .filter(|q| (q[0].aux[0] - MODE_ROUNDED).abs() < 1e-3 && q[0].aux[3] > q[0].aux[2])
            .collect();
        assert_eq!(flow_quads.len(), 3, "expected one active flow bar per Z/X/C column");

        let v = mapper.virt;
        let total_w = (3.0 * 52.5 + 2.0 * 2.0) * v;
        let x0 = mapper.screen_w - 36.0 * v - total_w;
        let y0 = mapper.virt([0.0, 768.0 - 66.0])[1] - 45.0 * v;
        let expected_bottom = y0 - 4.0 * v;
        let expected_top = expected_bottom - 200.0 * v;

        for (k, q) in flow_quads.iter().enumerate() {
            let expected_cx = x0 + (k as f32 * (52.5 + 2.0) + 52.5 * 0.5) * v;
            let bar_cx = (q[0].pos[0] + q[1].pos[0]) * 0.5;
            let geo_bottom = (q[2].pos[1] - q[2].local[1]) + q[2].color2[1];
            assert!((bar_cx - expected_cx).abs() < 1e-2, "col {k} cx mismatch: {bar_cx} vs {expected_cx}");
            assert!(geo_bottom <= expected_bottom + 1e-2 && geo_bottom < y0, "flow bar geometric bottom {geo_bottom} must stay above key counters {y0}");
            assert!((q[0].aux[2] - expected_top).abs() < 1e-2);
            assert!((q[0].aux[3] - (expected_top + 60.0 * v)).abs() < 1e-2);
        }

        // Pressed `ArgonKeyCounter` capsule (at t=1200ms, held for 200ms -> bottom y0 + 10*v)
        // must sit strictly above column 0's `Z` glyph ink without covering it.
        let pressed_cap_bottom = y0 + 10.0 * v;
        let col0_text_tops: Vec<f32> = list
            .vertices
            .chunks_exact(4)
            .filter(|q| {
                (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-3
                    && q[0].pos[0] >= x0 - 1.0
                    && q[1].pos[0] <= x0 + 52.5 * v + 1.0
                    && q[0].pos[1] >= y0 - 1.0
            })
            .map(|q| q[0].pos[1])
            .collect();
        assert!(col0_text_tops.len() >= 2, "expected Z label + count glyph quads in col 0");
        for top_y in col0_text_tops {
            assert!(
                top_y >= pressed_cap_bottom + 2.0 * v,
                "glyph top {top_y} overlapped/touched pressed indicator capsule bottom {pressed_cap_bottom}"
            );
        }
    }

    #[test]
    fn counter_dot_dimensions_combo_bounce_and_font_overrides() {
        use super::HudState;
        use crate::draw::{counter_digit_images, DrawList, Atlas, Region};
        use crate::game::{ScoreEvent};
        use crate::scene::{Assets, Mapper};

        // 1. `argon-counter-*` exact dimensions: 240x240 for digits/%/x/wireframe, 52x240 for '.'.
        let imgs = counter_digit_images(crate::EXO2_SEMIBOLD_FONT);
        assert_eq!(imgs.len(), 14);
        for (i, img) in imgs.iter().enumerate() {
            if i == 10 {
                assert_eq!((img.width, img.height), (52, 240), "dot sprite must be 52x240");
            } else {
                assert_eq!((img.width, img.height), (240, 240));
            }
        }

        // 2. ArgonComboCounter bounce: bottom stays pinned at `screen_h - 66 * v`,
        //    and `"COMBO"` label shifts upward together with `combo_scale`.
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
256,192,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).expect("load");
        game.score_events = vec![
            ScoreEvent { time: 1000.0, score: 300, classic_score: 300, combo: 1, accuracy: 1.0, counts: [1, 0, 0, 0], slider_breaks: 0 },
        ];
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

        let mut hud_rest = HudState::new();
        let mut l_rest = DrawList::new();
        hud_rest.draw(&game, &assets, &mut l_rest, &mapper, 900.0);

        let mut hud_pop = HudState::new();
        let mut l_pop = DrawList::new();
        hud_pop.draw(&game, &assets, &mut l_pop, &mapper, 1000.0);

        let combo_digits = |list: &DrawList| -> (f32, f32) {
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for q in list.vertices.chunks_exact(4) {
                if (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-3
                    && q[0].pos[0] < 300.0 * v
                    && q[0].pos[1] > mapper.screen_h - 150.0 * v
                    && q[2].pos[1] - q[0].pos[1] > 25.0 * v
                {
                    min_y = min_y.min(q[0].pos[1]);
                    max_y = max_y.max(q[2].pos[1]);
                }
            }
            (min_y, max_y)
        };
        let (top_rest, bot_rest) = combo_digits(&l_rest);
        let (top_pop, bot_pop) = combo_digits(&l_pop);
        assert!((bot_rest - (mapper.screen_h - 66.0 * v)).abs() < 0.5);
        assert!((bot_pop - (mapper.screen_h - 66.0 * v)).abs() < 0.5, "combo bottom must stay pinned at -66 on pop");
        assert!(top_pop < top_rest - 2.0 * v, "combo top must expand upward when scale = 1.1");

        // `"COMBO"` label in l_pop (small TTF quads above top_pop) must also sit above l_rest's label!
        let min_label_y = |list: &DrawList| -> f32 {
            list.vertices
                .chunks_exact(4)
                .filter(|q| {
                    (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-3
                        && q[0].pos[0] < 300.0 * v
                        && q[0].pos[1] > mapper.screen_h - 160.0 * v
                        && q[2].pos[1] - q[0].pos[1] < 20.0 * v
                })
                .map(|q| q[0].pos[1])
                .fold(f32::INFINITY, f32::min)
        };
        assert!(min_label_y(&l_pop) < min_label_y(&l_rest) - 2.0 * v, "COMBO label must bounce upward with digits");

        // 3. Score counter renders 6 wireframe slots (at 0.25 opacity) when score is 0,
        //    with NO padded `'000000'` digits (only active `'0'` over rightmost slot).
        let score_wires = l_rest
            .vertices
            .chunks_exact(4)
            .filter(|q| {
                (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-3
                    && q[0].pos[0] < 320.0 * v
                    && q[0].pos[1] < 120.0 * v
                    && (q[0].color[3] - 0.25).abs() < 0.02
            })
            .count();
        assert_eq!(score_wires, 6, "ArgonScoreCounter should draw 6 wireframe slots");

        // 3b. Classic mode uses 8 wireframe slots for <=8 digits, expands to 9+
        //     slots for longer ScoreV1 totals, and scales down to stay inside x >= 0.
        let count_score_wires = |list: &DrawList| -> (usize, f32) {
            let mut n = 0usize;
            let mut min_x = f32::INFINITY;
            for q in list.vertices.chunks_exact(4) {
                if (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-3
                    && q[0].pos[0] < 320.0 * v
                    && q[0].pos[1] < 120.0 * v
                    && (q[0].color[3] - 0.25).abs() < 0.02
                {
                    n += 1;
                    min_x = min_x.min(q[0].pos[0]);
                }
            }
            (n, min_x)
        };
        let mut classic_hud = HudState::new();
        classic_hud.set_classic_score(true);
        let mut l_classic_0 = DrawList::new();
        classic_hud.draw(&game, &assets, &mut l_classic_0, &mapper, 900.0);
        let (c_wires_0, _) = count_score_wires(&l_classic_0);
        assert_eq!(c_wires_0, 8, "classic ArgonScoreCounter should draw 8 wireframe slots");

        game.score_events = vec![ScoreEvent {
            time: 1000.0,
            score: 1_000_000,
            classic_score: 1_234_567_890,
            combo: 100,
            accuracy: 1.0,
            counts: [100, 0, 0, 0],
            slider_breaks: 0,
        }];
        let mut l_classic_big = DrawList::new();
        // Settle the 250ms rolling animation before sampling.
        classic_hud.draw(&game, &assets, &mut l_classic_big, &mapper, 1000.0);
        l_classic_big.clear();
        classic_hud.draw(&game, &assets, &mut l_classic_big, &mapper, 1500.0);
        let (c_wires_big, min_x_big) = count_score_wires(&l_classic_big);
        assert_eq!(c_wires_big, 10, "10-digit classic score should expand to 10 wireframe slots");
        assert!(min_x_big >= 0.0, "10-digit classic score must not clip left edge, got min_x={min_x_big}");

        // 4. FontOverrides::from_dir validation (missing dir returns Err).
        assert!(crate::FontOverrides::from_dir(std::path::Path::new("/nonexistent_torus_dir_xyz")).is_err());
        let _ = (Atlas::region_rect, Region::CounterDot, Region::CounterWireframe);
    }

    #[test]
    fn legacy_key_counter_counts_without_scoreentry_and_ignores_leadin_fade() {
        use super::HudState;
        use crate::draw::{DrawList, MODE_TEXTURED};
        use crate::game::{KeyCountEvent, KeyTransition};
        use crate::scene::{Assets, Mapper};

        let dir = std::env::temp_dir().join(format!("orr_legacy_kc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("skin.ini"),
            "[General]\nName: test_kc\nVersion: 2.7\n[Colours]\nInputOverlayText: 255, 255, 255\n",
        )
        .unwrap();
        let file = std::fs::File::create(dir.join("inputoverlay-key.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 46, 46);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![255u8; 46 * 46 * 4]).unwrap();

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
256,192,1000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).expect("load");
        // Lead-in press at t = -500 (uncounted), then real counted presses at t = 1000..=1500.
        game.key_transitions[0] = vec![
            KeyTransition { time: -500.0, pressed: true, position: [0.0, 0.0] },
            KeyTransition { time: -450.0, pressed: false, position: [0.0, 0.0] },
            KeyTransition { time: 1000.0, pressed: true, position: [0.0, 0.0] },
            KeyTransition { time: 1050.0, pressed: false, position: [0.0, 0.0] },
        ];
        game.key_transitions[1] = vec![
            KeyTransition { time: 1100.0, pressed: true, position: [0.0, 0.0] },
            KeyTransition { time: 1150.0, pressed: false, position: [0.0, 0.0] },
        ];
        game.key_transitions[2].clear();
        game.key_events = vec![
            KeyCountEvent { time: 1000.0, counts: [12, 0, 0] },
            KeyCountEvent { time: 1100.0, counts: [12, 1234, 0] },
        ];

        let mut skin = crate::skin::load_skin(Some(&dir)).unwrap();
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

        let row_y = |k: usize| {
            let top = mapper.screen_h * 0.5 - 64.0 * v + 7.35 * v + k as f32 * (46.0 + 1.2) * v;
            (top, top + 46.0 * v)
        };
        let row_text_quads = |list: &DrawList, k: usize| -> Vec<[crate::draw::Vertex; 4]> {
            let (y0, y1) = row_y(k);
            list.vertices
                .chunks_exact(4)
                .filter(|q| {
                    let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
                    let w = q[2].pos[0] - q[0].pos[0];
                    (q[0].aux[0] - MODE_TEXTURED).abs() < 1e-3
                        && q[0].pos[0] > mapper.screen_w - 60.0 * v
                        && cy >= y0
                        && cy <= y1
                        && w < 40.0 * v
                })
                .map(|q| [q[0], q[1], q[2], q[3]])
                .collect()
        };

        // At t = 200 (after lead-in tap at -500, before counted press at 1000):
        // key 0 must stay on single-glyph name ("Z") at full alpha (count == 0).
        let mut hud_leadin = HudState::new();
        let mut list_leadin = DrawList::new();
        hud_leadin.draw(&game, &assets, &mut list_leadin, &mapper, 200.0);
        let lead_k0 = row_text_quads(&list_leadin, 0);
        assert_eq!(lead_k0.len(), 1, "lead-in press must keep key name Z until count > 0");
        assert!((lead_k0[0][0].color[3] - 1.0).abs() < 1e-3);

        // At t = 2000 (well past 160ms crossfade): key 0 shows "12" (2 glyphs),
        // key 1 shows "1234" (4 glyphs, all fitting inside the 46px key box),
        // key 2 remains "C" (1 glyph).
        let mut hud_late = HudState::new();
        let mut list_late = DrawList::new();
        hud_late.draw(&game, &assets, &mut list_late, &mapper, 2000.0);
        let q0 = row_text_quads(&list_late, 0);
        let q1 = row_text_quads(&list_late, 1);
        let q2 = row_text_quads(&list_late, 2);
        assert_eq!(q0.len(), 2, "key 0 must render 2 digits for count 12 without scoreentry");
        assert_eq!(q1.len(), 4, "key 1 must render 4 digits for count 1234 without scoreentry");
        assert_eq!(q2.len(), 1, "unpressed key 2 must remain on single-char name C");

        let min_x1 = q1.iter().map(|q| q[0].pos[0]).fold(f32::INFINITY, f32::min);
        let max_x1 = q1.iter().map(|q| q[2].pos[0]).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_x1 - min_x1 <= 40.0 * v,
            "4-digit count width {} must fit comfortably inside 46px box",
            (max_x1 - min_x1) / v
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hud_hides_classic_mod_icon_and_row_span() {
        use super::HudState;
        use crate::draw::{DrawList, Region};
        use crate::results::list_has_region;
        use crate::scene::{Assets, Mapper};
        use osu_replay_judge::mods::{legacy_bits, Mods};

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
100,200,1000,1,0,0:0:0:0:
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
        let mapper = Mapper::new(1280, 720);

        // Stable NoMod: mod_row_span must be 0 and neither CL nor ModIconBg is drawn.
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.classic = true;
        game.mods = Mods::from_legacy(0, true).unwrap();

        let mut hud = HudState::new();
        assert_eq!(hud.mod_row_span(&game), 0.0);
        let mut list_nm = DrawList::new();
        hud.draw(&game, &assets, &mut list_nm, &mapper, 1000.0);
        assert!(!list_has_region(&list_nm, &atlas, Region::ModIcon(11)));
        assert!(!list_has_region(&list_nm, &atlas, Region::ModIconBg));

        // Stable HD: mod_row_span is nonzero, HD is drawn, CL is not.
        game.mods = Mods::from_legacy(legacy_bits::HIDDEN, true).unwrap();
        assert!(hud.mod_row_span(&game) > 0.0);
        let mut list_hd = DrawList::new();
        hud.draw(&game, &assets, &mut list_hd, &mapper, 1000.0);
        assert!(list_has_region(&list_hd, &atlas, Region::ModIcon(2)));
        assert!(!list_has_region(&list_hd, &atlas, Region::ModIcon(11)));
    }
}
