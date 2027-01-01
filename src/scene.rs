//! Per-frame scene construction: the Argon skin visuals.
//!
//! Layer order (matching `OsuPlayfield`): spinners, follow points, judgement
//! explosions, hit objects (reverse start-time order: earlier on top),
//! judgement text, approach circles, cursor + trail, HUD.

use crate::draw::{draw_ttf_text, draw_ttf_text_rotated, lerp, value_at, Atlas, Blend, Colour, DrawList, Easing, TtfFont};
use crate::game::{EventView, GameData, JudgementDisplay, ObjKind, ObjView};
use crate::hud;
use crate::skin::{self, Skin, SkinAnimation, SkinTexture, SIXTY_FRAME_TIME};
use osu_replay_judge::process::NestedKind;
use osu_replay_judge::score::hit_result_ext;
use osu_replay_judge::score::HitResult;

// ---------------------------------------------------------------------------
// Argon metrics (128-space units, i.e. relative to a diameter-128 circle).
// ---------------------------------------------------------------------------

pub const BORDER_THICKNESS: f32 = 128.0 * (2.0 / 58.0); // 4.4138
pub const GRADIENT_THICKNESS: f32 = BORDER_THICKNESS * 2.5; // 11.034
pub const OUTER_GRADIENT_SIZE: f32 = 128.0 - BORDER_THICKNESS * 4.0; // 110.345
pub const INNER_GRADIENT_SIZE: f32 = OUTER_GRADIENT_SIZE - GRADIENT_THICKNESS * 2.0; // 88.276
pub const INNER_FILL_SIZE: f32 = INNER_GRADIENT_SIZE - GRADIENT_THICKNESS * 2.0; // 66.207

// ---------------------------------------------------------------------------
// Legacy skin metrics (osu.Game.Rulesets.Osu Skinning/Legacy).
// ---------------------------------------------------------------------------

/// `OsuLegacySkinTransformer.LEGACY_CIRCLE_RADIUS` = `OsuHitObject.OBJECT_RADIUS` (64) - 5.
pub const LEGACY_CIRCLE_RADIUS: f32 = 59.0;
/// `LegacySpinner.SPRITE_SCALE`.
pub const LEGACY_SPINNER_SCALE: f32 = 0.625;
/// `LegacySpinner.SPINNER_TOP_OFFSET` (window space 640x480).
pub const LEGACY_SPINNER_TOP_OFFSET: f32 = 45.0 - 16.0;
/// `LegacySpinner.SPINNER_Y_CENTRE`.
pub const LEGACY_SPINNER_Y_CENTRE: f32 = LEGACY_SPINNER_TOP_OFFSET + 219.0;
/// `LegacyCursor.REVOLUTION_DURATION`.
pub const LEGACY_CURSOR_REVOLUTION: f64 = 10_000.0;
/// `LegacyDrawableSliderPath` gradient stops (position 0 = path EDGE,
/// 1 = centre, per `DefaultDrawableSliderPath`): a faint transparent-black
/// rim over `[0, shadow]`, the border colour over `(shadow, border]`,
/// then the darkened->lightened body gradient. `shadow = 1 -
/// LEGACY_CIRCLE_RADIUS / OBJECT_RADIUS`.
pub const LEGACY_SLIDER_SHADOW_PORTION: f32 = 1.0 - LEGACY_CIRCLE_RADIUS / 64.0; // 0.078
pub const LEGACY_SLIDER_BORDER_PORTION: f32 = 0.1875;

const FOLLOW_AREA: f32 = 2.4;
const PLAYFIELD_SHIFT: f32 = 12.8; // 8 virtual px * 1.6
const PLAYFIELD_SCALE: f32 = 1.6;

const CURSOR_SIZE: f32 = 28.0;
/// Argon trail sprite (`Cursor/cursortrail`, 10px). The game texture store
/// loads it at `ScaleAdjust = 2`, so `DisplayWidth` is 5, and
/// `ArgonCursorTrail` then scales the container by `0.8 / ScaleAdjust`.
/// Drawn size in playfield units is `5 * 0.8 / 2 = 2`.
const ARGON_TRAIL_UNITS: f32 = 2.0;
/// `DisplayWidth * CursorScale / 2.5 * IntervalMultiplier(0.4)`:
/// `5 / 2.5 * 0.4 = 0.8` playfield units.
const ARGON_TRAIL_SPACING_UNITS: f32 = 0.8;
const TRAIL_DURATION: f64 = 300.0;
const TRAIL_ALPHA: f32 = 0.8;
const TRAIL_FADE_EXPONENT: f32 = 4.0;

const SPINNER_DISC: f32 = 384.0; // playfield units
const FOLLOW_POINT_SPACING: f32 = 32.0;
const FOLLOW_POINT_PREEMPT: f64 = 800.0;
/// `FollowPointConnection`: fade-in, fade-out, move and scale all run a
/// fixed 400ms (`const float duration = 400`), NOT the hit object's
/// `TimeFadeIn` (the comment there says so explicitly).
const FOLLOW_POINT_FADE: f64 = 400.0;

// ---------------------------------------------------------------------------
// Hidden mod (`OsuModHidden`). HD changes no judgement; it only rewrites the
// visibility timelines: non-slider objects (including slider nested head/
// ticks) fade in over `preempt * 0.4` instead of the default formula
// ("Sliders retain their default TimeFadeIn to match Stable"), then fade out
// over the windows below. Approach circles are hidden (except the first
// object). Follow points / judgements / HUD are untouched.
// ---------------------------------------------------------------------------

const HD_FADE_IN_MULTIPLIER: f64 = 0.4;
const HD_FADE_OUT_DURATION_MULTIPLIER: f64 = 0.3;
/// `DrawableSliderTick.ANIM_DURATION`.
const HD_TICK_ANIM_DURATION: f64 = 150.0;

/// HD fade-in span for non-slider objects (`preempt * 0.4`). Sliders keep
/// `obj.fade_in` (the default formula).
fn hd_fade_in(obj: &ObjView) -> f64 {
    if obj.kind == ObjKind::Slider {
        obj.fade_in
    } else {
        obj.preempt * HD_FADE_IN_MULTIPLIER
    }
}

/// The break-time background lightening at `t` (0..=0.3), lazer
/// `UserDimContainer` port: `BREAK_LIGHTEN_AMOUNT = 0.3`, the dim change
/// easing over `BACKGROUND_FADE_DURATION = 800ms` OutQuint. Break times
/// per `BreakTracker`: the beatmap's effective breaks (duration >=
/// `MIN_BREAK_DURATION` 650ms) clipped to `[start, end - BREAK_FADE_DURATION
/// 325ms)`, plus the lead-in before `first - 2000` and everything after
/// the last object's end (`HasCompleted`). The value eases between edges;
/// the newest edge at or before `t` wins (edges alternate lighten/normal,
/// so the ease always runs from the opposite value).
/// Brightness (`1 - DimLevel`) after `UserDimContainer` break lightening.
pub fn effective_brightness(base: f32, lighten: bool, game: &GameData, t: f64) -> f32 {
    if !lighten {
        return base.clamp(0.0, 1.0);
    }
    let first = game.objects.first().map(|o| o.start_time);
    let last = game.objects.last().map(|o| o.end_time);
    (base + break_lighten_at_rate(&game.breaks, first, last, t, game.rate)).min(1.0)
}

/// `LetterboxOverlay` alpha at `t` for breaks with `HasEffect` (duration >= 650ms).
fn letterbox_alpha(breaks: &[(f64, f64)], t: f64) -> f32 {
    const FADE: f64 = 325.0;
    const MIN_BREAK: f64 = 650.0;
    let mut alpha = 0.0f32;
    for &(start, end) in breaks {
        if end - start < MIN_BREAK || t < start || t > end {
            continue;
        }
        let fade_in = ((t - start) / FADE).clamp(0.0, 1.0) as f32;
        let fade_out = if t >= end - FADE {
            (1.0 - ((t - (end - FADE)) / FADE).clamp(0.0, 1.0)) as f32
        } else {
            1.0
        };
        alpha = alpha.max(fade_in.min(fade_out));
    }
    alpha
}

pub fn break_lighten_at(breaks: &[(f64, f64)], first_start: Option<f64>, last_end: Option<f64>, t: f64) -> f32 {
    break_lighten_at_rate(breaks, first_start, last_end, t, 1.0)
}

/// Rate-aware [`break_lighten_at`]: `BreakTracker` triggers edges on
/// `FrameStableClock` (map time `t`), while `UserDimContainer`'s 800ms fade
/// runs on the real-time UI clock (`800 * rate` map ms).
pub fn break_lighten_at_rate(
    breaks: &[(f64, f64)],
    first_start: Option<f64>,
    last_end: Option<f64>,
    t: f64,
    rate: f64,
) -> f32 {
    const BREAK_FADE: f64 = 325.0;
    const MIN_BREAK: f64 = 650.0;
    const FADE: f64 = 800.0;
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let fade_map = FADE * rate;
    // (edge time, lightened target); the lead-in starts lightened
    // (`isBreakTime` initial value is true). Single pass matching the
    // original stable sort's tie-breaking (`>= cur.0`).
    let mut cur = (f64::NEG_INFINITY, true);
    if let Some(f) = first_start {
        let edge_t = f - 2000.0; // gameplay start
        if edge_t <= t && edge_t >= cur.0 {
            cur = (edge_t, false);
        }
    }
    for &(start, end) in breaks {
        if end - start < MIN_BREAK {
            continue;
        }
        if start <= t && start >= cur.0 {
            cur = (start, true);
        }
        let edge_end = end - BREAK_FADE;
        if edge_end <= t && edge_end >= cur.0 {
            cur = (edge_end, false);
        }
    }
    if let Some(l) = last_end {
        if l <= t && l >= cur.0 {
            cur = (l, true); // HasCompleted
        }
    }
    let x = ((t - cur.0) / fade_map).clamp(0.0, 1.0);
    let eased = Easing::OutQuint.apply(x) as f32;
    0.3 * if cur.1 { eased } else { 1.0 - eased }
}

// ---------------------------------------------------------------------------
// Break overlay (`BreakOverlay` + `RemainingTimeCounter` + `BreakInfo` +
// `BreakArrows`).
// ---------------------------------------------------------------------------

const BREAK_MIN_DURATION: f64 = 650.0;
const BREAK_FADE_DURATION: f64 = 325.0;
const BREAK_BAR_MAX_WIDTH_FRAC: f32 = 0.3;
const BREAK_VERTICAL_MARGIN: f32 = 15.0;
const BREAK_GLOW_ICON_SIZE: f32 = 60.0;
const BREAK_GLOW_FINAL_X: f32 = 0.22;
const BREAK_GLOW_OFFSCREEN_X: f32 = 0.6;
const BREAK_BLUR_ICON_SIZE: f32 = 130.0;
const BREAK_BLUR_FINAL_X: f32 = 0.38;
const BREAK_BLUR_OFFSCREEN_X: f32 = 0.7;

#[derive(Clone, Copy, Debug)]
pub(crate) struct BreakOverlayState {
    pub fade_alpha: f32,
    pub countdown_secs: i32,
    pub counter_x: f32,
    pub info_x: f32,
    pub adjust_box_frac: f32,
    pub bar_target: f64,
    pub glow_arrow_x: f32,
    pub blur_arrow_x: f32,
}

/// Evaluate `BreakOverlay` transforms & counter at beatmap clock `t`
/// (`BreakOverlay.cs:130-174`, `RemainingTimeCounter.cs:27`, `BreakArrows.cs:90-106`).
pub(crate) fn break_overlay_state_at(breaks: &[(f64, f64)], t: f64) -> Option<BreakOverlayState> {
    let &(start, end) = breaks
        .iter()
        .find(|&&(s, e)| e - s >= BREAK_MIN_DURATION && t >= s && t <= e)?;
    let period_end = end - BREAK_FADE_DURATION;
    let period_dur = period_end - start;

    let fade_alpha = if t < period_end {
        value_at(t, start, start + BREAK_FADE_DURATION, 0.0, 1.0, Easing::Linear) as f32
    } else {
        value_at(t, period_end, end, 1.0, 0.0, Easing::Linear) as f32
    };
    let counter_x =
        value_at(t, start, start + BREAK_FADE_DURATION, -50.0, 0.0, Easing::OutQuint) as f32;
    let info_x =
        value_at(t, start, start + BREAK_FADE_DURATION, 50.0, 0.0, Easing::OutQuint) as f32;
    let adjust_box_frac = if t >= period_end {
        0.0
    } else {
        value_at(
            t,
            start,
            start + BREAK_FADE_DURATION,
            0.0,
            BREAK_BAR_MAX_WIDTH_FRAC as f64,
            Easing::OutQuint,
        ) as f32
    };
    let bar_target = if t <= period_end && period_dur > 0.0 {
        ((period_end - t - BREAK_FADE_DURATION) / period_dur).max(0.0)
    } else {
        0.0
    };
    let countdown_secs = ((end - t).clamp(0.0, end - start) / 1000.0).ceil() as i32;
    let glow_arrow_x = if t < period_end {
        value_at(
            t,
            start,
            start + BREAK_FADE_DURATION,
            BREAK_GLOW_OFFSCREEN_X as f64,
            BREAK_GLOW_FINAL_X as f64,
            Easing::OutQuint,
        ) as f32
    } else {
        value_at(
            t,
            period_end,
            end,
            BREAK_GLOW_FINAL_X as f64,
            BREAK_GLOW_OFFSCREEN_X as f64,
            Easing::OutQuint,
        ) as f32
    };
    let blur_arrow_x = if t < period_end {
        value_at(
            t,
            start,
            start + BREAK_FADE_DURATION,
            BREAK_BLUR_OFFSCREEN_X as f64,
            BREAK_BLUR_FINAL_X as f64,
            Easing::OutQuint,
        ) as f32
    } else {
        value_at(
            t,
            period_end,
            end,
            BREAK_BLUR_FINAL_X as f64,
            BREAK_BLUR_OFFSCREEN_X as f64,
            Easing::OutQuint,
        ) as f32
    };

    Some(BreakOverlayState {
        fade_alpha,
        countdown_secs,
        counter_x,
        info_x,
        adjust_box_frac,
        bar_target,
        glow_arrow_x,
        blur_arrow_x,
    })
}

/// `FormatUtils.FormatAccuracy` (`Accuracy.FloorToDecimalDigits(4)` -> `0.00%`).
pub(crate) fn format_break_accuracy(accuracy: f64) -> String {
    let pct = (accuracy.clamp(0.0, 1.0) * 10000.0).floor() / 100.0;
    format!("{pct:.2}%")
}

/// `getFadeOutParameters` default (circle) case: linear fade to zero over
/// `preempt * 0.3`, starting `fade_in` after the lifetime start — the object
/// is fully invisible for the last 30% of its preempt. `fade_in` is the
/// HD-adjusted fade-in of the anchor object (circles: 0.4 × preempt; the
/// slider head/tail/repeat ride the HEAD's sequence, whose fade-in is also
/// 0.4 × preempt since it is a nested non-slider).
fn hd_fade_out(preempt: f64, start_time: f64, fade_in: f64, t: f64) -> f64 {
    let fs = start_time - preempt + fade_in;
    value_at(
        t,
        fs,
        fs + preempt * HD_FADE_OUT_DURATION_MULTIPLIER,
        1.0,
        0.0,
        Easing::Linear,
    )
}

/// Horizontal shake offset of a hit circle (or a slider head) at `t`, in
/// playfield units.
///
/// `DrawableHitCircle.shakeContainer` sits inside `scaleContainer`, and
/// `scaleContainer.Scale` is `OsuHitObject.Scale`. The framework's 8px
/// magnitude is therefore multiplied by the object's scale before the
/// playfield mapper turns it into screen pixels. `DrawableSliderHead`
/// inherits this container.
fn shake_dx(obj: &ObjView, t: f64) -> f32 {
    (crate::shake::offset_at(&obj.shake_times, t) * obj.scale as f64) as f32
}

/// Horizontal shake offset of a slider's body at `t`, in playfield units.
///
/// `DrawableSlider.shakeContainer` is a direct child of the slider: the
/// slider itself is never CS-scaled (`ScaleBindable` only scales the ball,
/// and ticks/repeats/tail scale their own inner containers, which sit
/// inside the shaken container). The 8px magnitude is already one playfield
/// unit, so it is not multiplied by `ObjView::scale`.
fn slider_body_shake_dx(obj: &ObjView, t: f64) -> f32 {
    crate::shake::offset_at(&obj.shake_times, t) as f32
}

pub fn colour_for_result(result: HitResult) -> Colour {
    // `OsuColour.ForHitResult` (`osu.Game/Graphics/OsuColour.cs`).
    match result {
        HitResult::Miss | HitResult::LargeTickMiss => Colour::from_hex(0xED1121),
        HitResult::IgnoreMiss => Colour::from_hex(0x808080),
        HitResult::Meh => Colour::from_hex(0xFFCC22),
        HitResult::Ok => Colour::from_hex(0x88B300),
        HitResult::Good => Colour::from_hex(0xB3D944),
        HitResult::Great | HitResult::SmallTickHit | HitResult::LargeTickHit | HitResult::SliderTailHit => {
            Colour::from_hex(0x66CCFF)
        }
        HitResult::Perfect => Colour::from_hex(0x99EEFF),
        _ => Colour::from_hex(0x99EEFF),
    }
}

pub fn judgement_word(result: HitResult) -> &'static str {
    match result {
        HitResult::Miss => "MISS",
        HitResult::Meh => "MEH",
        HitResult::Ok => "OK",
        HitResult::Good => "GOOD",
        HitResult::Great => "GREAT",
        HitResult::Perfect => "PERFECT",
        HitResult::SmallTickHit => "S TICK",
        HitResult::LargeTickHit => "L TICK",
        HitResult::SmallBonus => "S BONUS",
        HitResult::LargeBonus => "L BONUS",
        HitResult::IgnoreMiss | HitResult::LargeTickMiss => "SLIDER BREAK",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// Screen mapping
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Mapper {
    pub screen_w: f32,
    pub screen_h: f32,
    /// Playfield unit -> screen px.
    pub pf: f32,
    pub centre: [f32; 2],
    /// Virtual 1024x768 unit -> screen px (`OsuGameBase`'s root
    /// `DrawSizePreservingFillContainer`: TargetDrawSize 1024x768, strategy
    /// Minimum -> uniform scale `min(W/1024, H/768)`; the whole UI - HUD
    /// included - lives in a local canvas of (W/s, H/s) units, i.e.
    /// 1365.33x768 at 16:9).
    pub virt: f32,
}

impl Mapper {
    pub fn new(width: u32, height: u32) -> Mapper {
        let virt = (width as f32 / 1024.0).min(height as f32 / 768.0);
        let pf = virt * PLAYFIELD_SCALE;
        let cx = width as f32 / 2.0;
        let cy = height as f32 / 2.0 + PLAYFIELD_SHIFT * virt;
        Mapper { screen_w: width as f32, screen_h: height as f32, pf, centre: [cx, cy], virt }
    }

    pub fn pf(&self, p: [f32; 2]) -> [f32; 2] {
        [
            self.centre[0] + (p[0] - 256.0) * self.pf,
            self.centre[1] + (p[1] - 192.0) * self.pf,
        ]
    }

    /// HUD coordinates: the uniform local units of the root
    /// `DrawSizePreservingFillContainer` (1024x768 fitted by the Minimum
    /// strategy - wider windows grow the canvas to the right, they do not
    /// stretch it). Right-anchored positions must go through
    /// `screen_w - offset * virt` instead: the canvas width in units is
    /// `screen_w / virt` (1365.33 at 16:9), not 1024.
    pub fn virt(&self, v: [f32; 2]) -> [f32; 2] {
        [v[0] * self.virt, v[1] * self.virt]
    }

    /// Legacy spinner coordinates: stable's 640x480 window space. Lazer
    /// keeps this box SQUARE: `DrawableSpinner` hosts the skin component
    /// inside an `AspectContainer` (`RelativeSizeAxes = Y`, 384x384
    /// gamefield units) and the virtual screen itself scales uniformly
    /// (`DrawSizePreservingFillContainer`, `Minimum` strategy), so the box
    /// lands at full screen HEIGHT with a 4:3 aspect, centred on screen —
    /// never stretched to the window edges. The spinner's own
    /// `Position = (0, -8)` exactly cancels the playfield's +8*1.6 shift,
    /// putting the box centre at the screen centre.
    pub fn win(&self, v: [f32; 2]) -> [f32; 2] {
        let u = self.win_unit();
        [
            self.screen_w * 0.5 + (v[0] - 320.0) * u,
            self.screen_h * 0.5 + (v[1] - 240.0) * u,
        ]
    }

    /// Window-space scale (screen px per 640x480 unit). Uniform on both
    /// axes: the box is width-constrained below 4:3 and height-constrained
    /// at 4:3 and wider (`Minimum` strategy semantics).
    pub fn win_unit(&self) -> f32 {
        (self.screen_w / 640.0).min(self.screen_h / 480.0)
    }
}

// ---------------------------------------------------------------------------
// Cross-frame animation state
// ---------------------------------------------------------------------------

struct SliderAnim {
    /// Per-repeat arrow rotation, indexed by repeat index:
    /// (has rotation been set yet, smoothed Arrow.Rotation in degrees).
    /// `DrawableSliderRepeat.UpdateSnakingPosition` keeps a live rotation
    /// that eases toward the aim each frame while snaking.
    repeat_rots: Vec<(bool, f32)>,
}

impl SliderAnim {
    fn new() -> SliderAnim {
        SliderAnim { repeat_rots: Vec::new() }
    }
}

/// `OsuModBlinds.DrawableOsuBlinds.LoadComplete` break-opening multiplier:
/// starts at 0, closes 0 -> 1 over 2500ms OutBounce at `first_appear + 250`,
/// opens -> 0 over 1000ms OutSine at `break_start - 500`, and closes -> 1
/// over 2500ms OutBounce at `break_end + 250`.
pub(crate) fn blinds_break_multiplier(game: &GameData, t: f64) -> f64 {
    const BREAK_OPEN_EARLY: f64 = 500.0;
    const BREAK_CLOSE_LATE: f64 = 250.0;
    let Some(first) = game.objects.first() else {
        return 1.0;
    };
    let mut val = 0.0f64;
    let mut anim: Option<(f64, f64, f64, f64, Easing)> = None;
    let mut events: Vec<(f64, f64, f64, Easing)> = Vec::new();
    events.push((first.start_time - first.preempt + BREAK_CLOSE_LATE, 1.0, 2500.0, Easing::OutBounce));
    for &(b_start, b_end) in &game.breaks {
        if b_end - b_start >= 650.0 {
            events.push((b_start - BREAK_OPEN_EARLY, 0.0, 1000.0, Easing::OutSine));
            events.push((b_end + BREAK_CLOSE_LATE, 1.0, 2500.0, Easing::OutBounce));
        }
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (et, target, dur, easing) in events {
        if t < et {
            break;
        }
        if let Some((t0, d, from, to, e)) = anim {
            val = value_at(et, t0, t0 + d, from, to, e);
        }
        anim = Some((et, dur, val, target, easing));
    }
    if let Some((t0, d, from, to, e)) = anim {
        value_at(t, t0, t0 + d, from, to, e)
    } else {
        val
    }
}

/// Stateless exact `ArgonFollowCircle` evaluator (`FollowCircle.cs` +
/// `ArgonFollowCircle.cs`): returns `(scale, alpha)` at time `t` from the
/// slider's pre-sorted `follow_events`. Zero heap allocations, `O(log M)`
/// binary search + bounded backward scan (`<= 32` events).
pub(crate) fn argon_follow_circle_at(obj: &ObjView, t: f64) -> (f64, f64) {
    use crate::game::FollowEventKind;

    #[derive(Clone, Copy)]
    enum ScaleAnim {
        Single(f64, f64, f64, f64, Easing),
        TickPulse { start: f64, from: f64 },
    }
    let eval_scale = |anim: Option<ScaleAnim>, cur: f64, at: f64| -> f64 {
        match anim {
            None => cur,
            Some(ScaleAnim::Single(a, b, fr, to, e)) => value_at(at, a, b, fr, to, e),
            Some(ScaleAnim::TickPulse { start, from }) => {
                if at < start + 40.0 {
                    value_at(at, start, start + 40.0, from, FOLLOW_AREA as f64 * 1.08, Easing::OutQuint)
                } else {
                    value_at(
                        at,
                        start + 40.0,
                        start + 240.0,
                        FOLLOW_AREA as f64 * 1.08,
                        FOLLOW_AREA as f64,
                        Easing::OutQuint,
                    )
                }
            }
        }
    };

    const MAX_BACK: usize = 32;
    let events = &obj.follow_events;
    let end = events.partition_point(|e| e.time <= t);
    if end == 0 {
        return (1.0, 0.0);
    }

    // `FollowCircle.updateStateTransforms(DrawableSliderTail, Hit)` schedules
    // `OnSliderEnd()` at `end_time` when the tail is hit (often ~36ms early due
    // to tail leniency). Per `TargetGroupingTransformTracker.AddTransform`, any
    // subsequent `OnSliderPress`/`OnSliderRelease` in `(tail_jt, end_time)` adds
    // `Scale` + `Alpha` transforms before `end_time` and removes the scheduled
    // `OnSliderEnd` transforms.
    let tail_hit_time = obj
        .nested
        .iter()
        .find(|n| n.kind == NestedKind::Tail)
        .and_then(|n| n.judged)
        .and_then(|(jt, r)| hit_result_ext::is_hit(r).then_some(jt));
    let end_cancelled = |end_time: f64| -> bool {
        let Some(tail_jt) = tail_hit_time else {
            return false;
        };
        if tail_jt >= end_time {
            return false;
        }
        let lo = events.partition_point(|e| e.time <= tail_jt);
        events[lo..end].iter().any(|e| {
            e.time > tail_jt
                && e.time <= end_time
                && matches!(e.kind, FollowEventKind::Press | FollowEventKind::Release)
        })
    };

    let floor = end.saturating_sub(MAX_BACK);
    let mut start = end - 1;
    let mut seed = (1.0f64, 0.0f64);
    while start > floor {
        let mut p = start;
        let mut prev_eff = None;
        while p > 0 {
            p -= 1;
            if events[p].kind == FollowEventKind::Break
                || (events[p].kind == FollowEventKind::End && end_cancelled(events[p].time))
            {
                continue;
            }
            prev_eff = Some(events[p]);
            break;
        }
        let Some(prev) = prev_eff else {
            start = 0;
            break;
        };
        let gap = events[start].time - prev.time;
        // Only events that write BOTH `Scale` and `Alpha` can act as a full
        // settlement seed (`OnSliderTick` never touches `Alpha`).
        let settled = match prev.kind {
            FollowEventKind::Press if gap >= 300.0 => Some((FOLLOW_AREA as f64, 1.0)),
            FollowEventKind::Release if gap >= 150.0 => Some((FOLLOW_AREA as f64 * 1.2, 0.0)),
            FollowEventKind::End if gap >= 300.0 => Some((1.0, 0.0)),
            _ => None,
        };
        if let Some(s) = settled {
            seed = s;
            break;
        }
        start -= 1;
    }
    if start == floor && floor > 0 {
        // Pathological dense event burst (>32 events within 300ms): seed from
        // the latest structural state (`Press`/`Release`/`End`) before `floor`.
        let mut p = floor;
        while p > 0 {
            p -= 1;
            match events[p].kind {
                FollowEventKind::Press => {
                    seed = (FOLLOW_AREA as f64, 1.0);
                    break;
                }
                FollowEventKind::Release => {
                    seed = (FOLLOW_AREA as f64 * 1.2, 0.0);
                    break;
                }
                FollowEventKind::End if !end_cancelled(events[p].time) => {
                    seed = (1.0, 0.0);
                    break;
                }
                _ => {}
            }
        }
    }

    let (mut scale, mut alpha) = seed;
    let mut scale_anim: Option<ScaleAnim> = None;
    let mut alpha_anim: Option<(f64, f64, f64, f64, Easing)> = None;

    for ev in &events[start..end] {
        if ev.kind == FollowEventKind::End && end_cancelled(ev.time) {
            continue;
        }
        scale = eval_scale(scale_anim, scale, ev.time);
        if let Some((a, b, fr, to, e)) = alpha_anim {
            alpha = value_at(ev.time, a, b, fr, to, e);
        }
        match ev.kind {
            FollowEventKind::Press => {
                if alpha.abs() < 1e-3 {
                    scale = 1.0;
                }
                scale_anim = Some(ScaleAnim::Single(
                    ev.time,
                    ev.time + 300.0,
                    scale,
                    FOLLOW_AREA as f64,
                    Easing::OutQuint,
                ));
                alpha_anim = Some((ev.time, ev.time + 300.0, alpha, 1.0, Easing::OutQuint));
            }
            FollowEventKind::Release => {
                scale_anim = Some(ScaleAnim::Single(
                    ev.time,
                    ev.time + 150.0,
                    scale,
                    FOLLOW_AREA as f64 * 1.2,
                    Easing::OutQuint,
                ));
                alpha_anim = Some((ev.time, ev.time + 150.0, alpha, 0.0, Easing::OutQuint));
            }
            FollowEventKind::End => {
                scale_anim = Some(ScaleAnim::Single(
                    ev.time,
                    ev.time + 300.0,
                    scale,
                    1.0,
                    Easing::OutQuint,
                ));
                alpha_anim = Some((ev.time, ev.time + 150.0, alpha, 0.0, Easing::OutQuint));
            }
            FollowEventKind::Tick => {
                if scale >= FOLLOW_AREA as f64 * 0.98 {
                    scale_anim = Some(ScaleAnim::TickPulse { start: ev.time, from: scale });
                }
            }
            FollowEventKind::Break => {}
        }
    }

    let final_scale = eval_scale(scale_anim, scale, t);
    let final_alpha = match alpha_anim {
        Some((a, b, fr, to, e)) => value_at(t, a, b, fr, to, e),
        None => alpha,
    };
    (final_scale, final_alpha)
}

/// Stateless exact `LegacyFollowCircle` evaluator (`FollowCircle.cs` +
/// `LegacyFollowCircle.cs`): returns `(scale, alpha)` at time `t`.
/// `OnSliderPress` always resets `(1 -> 2, 0 -> 1)`, so every `Press` is a
/// complete renewal point. Zero heap allocations, `O(log M)` + `<= 32` steps.
pub(crate) fn legacy_follow_circle_at(obj: &ObjView, t: f64) -> (f64, f64) {
    use crate::game::FollowEventKind;

    const MAX_BACK: usize = 32;
    let events = &obj.follow_events;
    let end = events.partition_point(|e| e.time <= t);
    if end == 0 {
        return (1.0, 0.0);
    }

    // In `LegacyFollowCircle`, `OnSliderRelease()` is empty so only a re-`Press`
    // in `(tail_jt, end_time)` removes the scheduled `OnSliderEnd()` transforms.
    let tail_hit_time = obj
        .nested
        .iter()
        .find(|n| n.kind == NestedKind::Tail)
        .and_then(|n| n.judged)
        .and_then(|(jt, r)| hit_result_ext::is_hit(r).then_some(jt));
    let end_cancelled = |end_time: f64| -> bool {
        let Some(tail_jt) = tail_hit_time else {
            return false;
        };
        if tail_jt >= end_time {
            return false;
        }
        let lo = events.partition_point(|e| e.time <= tail_jt);
        events[lo..end]
            .iter()
            .any(|e| e.time > tail_jt && e.time <= end_time && e.kind == FollowEventKind::Press)
    };

    let floor = end.saturating_sub(MAX_BACK);
    let mut start = end - 1;
    let mut seed = (1.0f64, 0.0f64);
    while start > floor {
        if events[start].kind == FollowEventKind::Press {
            break;
        }
        let mut p = start;
        let mut prev_eff = None;
        while p > 0 {
            p -= 1;
            if events[p].kind == FollowEventKind::Release
                || (events[p].kind == FollowEventKind::End && end_cancelled(events[p].time))
            {
                continue;
            }
            prev_eff = Some(events[p]);
            break;
        }
        let Some(prev) = prev_eff else {
            start = 0;
            break;
        };
        let gap = events[start].time - prev.time;
        // Only events that write BOTH `Scale` and `Alpha` can act as a full
        // settlement seed (`OnSliderTick` never touches `Alpha`).
        let settled = match prev.kind {
            FollowEventKind::Press if gap >= 180.0 => Some((2.0, 1.0)),
            FollowEventKind::Break if gap >= 100.0 => Some((4.0, 0.0)),
            FollowEventKind::End if gap >= 200.0 => Some((1.6, 0.0)),
            _ => None,
        };
        if let Some(s) = settled {
            seed = s;
            break;
        }
        start -= 1;
    }
    if start == floor && floor > 0 && events[start].kind != FollowEventKind::Press {
        let mut p = floor;
        while p > 0 {
            p -= 1;
            match events[p].kind {
                FollowEventKind::Press => {
                    seed = (2.0, 1.0);
                    break;
                }
                FollowEventKind::Break => {
                    seed = (4.0, 0.0);
                    break;
                }
                FollowEventKind::End if !end_cancelled(events[p].time) => {
                    seed = (1.6, 0.0);
                    break;
                }
                _ => {}
            }
        }
    }

    let (mut scale, mut alpha) = seed;
    let mut scale_anim: Option<(f64, f64, f64, f64, Easing)> = None;
    let mut alpha_anim: Option<(f64, f64, f64, f64, Easing)> = None;

    for ev in &events[start..end] {
        if ev.kind == FollowEventKind::End && end_cancelled(ev.time) {
            continue;
        }
        if let Some((a, b, fr, to, e)) = scale_anim {
            scale = value_at(ev.time, a, b, fr, to, e);
        }
        if let Some((a, b, fr, to, e)) = alpha_anim {
            alpha = value_at(ev.time, a, b, fr, to, e);
        }
        match ev.kind {
            FollowEventKind::Press => {
                // `LegacyFollowCircle.OnSliderPress()` computes `remainingTime`
                // against `Time.Current` (`raw_time`), not the clamped transform start.
                let remaining = (obj.end_time - ev.raw_time).max(0.0);
                scale_anim = Some((ev.time, ev.time + remaining.min(180.0), 1.0, 2.0, Easing::Out));
                alpha_anim = Some((ev.time, ev.time + remaining.min(60.0), 0.0, 1.0, Easing::Linear));
            }
            FollowEventKind::Release => {}
            FollowEventKind::Tick => {
                if scale >= 2.0 - 1e-6 {
                    scale_anim = Some((ev.time, ev.time + 200.0, 2.2, 2.0, Easing::Linear));
                }
            }
            FollowEventKind::Break => {
                scale_anim = Some((ev.time, ev.time + 100.0, scale, 4.0, Easing::Linear));
                alpha_anim = Some((ev.time, ev.time + 100.0, alpha, 0.0, Easing::Linear));
            }
            FollowEventKind::End => {
                scale_anim = Some((ev.time, ev.time + 200.0, scale, 1.6, Easing::Out));
                alpha_anim = Some((ev.time, ev.time + 200.0, alpha, 0.0, Easing::In));
            }
        }
    }

    let final_scale = match scale_anim {
        Some((a, b, fr, to, e)) => value_at(t, a, b, fr, to, e),
        None => scale,
    };
    let final_alpha = match alpha_anim {
        Some((a, b, fr, to, e)) => value_at(t, a, b, fr, to, e),
        None => alpha,
    };
    (final_scale, final_alpha)
}

struct SpinnerAnim {
    /// First draw after creation/seek: seed the cached counters and the
    /// damped/lerped states from the snapshot without firing pops, so a
    /// seek neither replays a stale MAX nor suppresses the next one.
    initialized: bool,
    /// Tracking element interpolation (0.985 per elapsed ms), frozen once
    /// the spinner completes.
    tracking_lerp: f64,
    fill_scale: f32,
    ring_progress: f64,
    ring_inner: f64,
    side_alpha: f64,
    side_progress: f64,
    bonus_score: i64,
    bonus_flash: Option<(f64, bool)>,
    /// Highest `CompletedFullSpins` seen. The bonus pop restarts on every
    /// new whole spin, including the ones past the MAX clamp.
    whole_bonus_spins: i64,
    /// `Result.TimeCompleted`: latched the moment the required spins are met.
    complete_at: Option<f64>,
    /// Whole rotations seen so far (drives the complete fill pulse).
    whole_rotations: i64,
    /// Fill pulse start and the alpha it started from
    /// (`ArgonSpinnerDisc.fill`: 0.6 over 60ms OutExpo from the current
    /// value, then 0.4 over 250ms OutQuint).
    fill_pulse: Option<(f64, f32)>,
    /// First moment tracking started (`Result.TimeStarted`, gates the SPM).
    spm_started: Option<f64>,
}

impl SpinnerAnim {
    fn new() -> SpinnerAnim {
        SpinnerAnim {
            initialized: false,
            tracking_lerp: 0.0,
            fill_scale: 0.1,
            ring_progress: 0.31,
            ring_inner: 0.02,
            side_alpha: 0.0,
            side_progress: 0.0,
            bonus_score: 0,
            bonus_flash: None,
            whole_bonus_spins: 0,
            complete_at: None,
            whole_rotations: 0,
            fill_pulse: None,
            spm_started: None,
        }
    }
}

#[derive(Clone, Copy)]
struct TrailPart {
    pos: [f32; 2],
    time: f64,
    scale: f32,
    rotation: f32,
}

// ---------------------------------------------------------------------------
// Smoke (`OsuPlayfield.SmokeContainer` + `SmokeSegment`).
// ---------------------------------------------------------------------------

const SMOKE_INITIAL_FADE_OUT_DURATION: f64 = 4000.0;
const SMOKE_RE_FADE_IN_SPEED: f64 = 3.0;
const SMOKE_RE_FADE_IN_DURATION: f64 = 50.0;
const SMOKE_FINAL_FADE_OUT_SPEED: f64 = 2.0;
const SMOKE_FINAL_FADE_OUT_DURATION: f64 = 8000.0;
const SMOKE_INITIAL_ALPHA: f32 = 0.6;
const SMOKE_RE_FADE_IN_ALPHA: f32 = 1.0;

const SMOKE_SCALE_DURATION: f64 = 1200.0;
const SMOKE_INITIAL_SCALE: f32 = 0.65;
const SMOKE_FINAL_SCALE: f32 = 1.0;

const SMOKE_ROTATION_DURATION: f64 = 500.0;
const SMOKE_MAX_ROTATION: f32 = 0.25;

const SMOKE_SIZE_FACTOR: f32 = 0.165;
/// `assets/cursor/cursor-smoke.png` is 64x64 loaded through `TextureStore` with `ScaleAdjust = 2`.
const DEFAULT_SMOKE_DISPLAY_SIZE: f32 = 32.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SmokePoint {
    pub pos: [f32; 2],
    pub time: f64,
    pub angle: f32,
    pub rotation_delta: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct BuiltSmokeSegment {
    pub start_time: f64,
    pub end_time: f64,
    pub lifetime_end: f64,
    pub points: Vec<SmokePoint>,
}

struct SmokeCache {
    source_ptr: usize,
    source_len: usize,
    region: crate::draw::Region,
    width: f32,
    height: f32,
    segments: Vec<BuiltSmokeSegment>,
}

fn smoke_hash_f32(seg_idx: usize, point_idx: usize, salt: u64) -> f32 {
    let mut x = (seg_idx as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((point_idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add(salt);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
}

/// Exact `SmokeSegment.FinishDrawing` `LifetimeEnd` formula (`SmokeSegment.cs:134-135`).
pub(crate) fn smoke_lifetime_end(start_time: f64, end_time: f64) -> f64 {
    if !end_time.is_finite() {
        return f64::INFINITY;
    }
    let trunc = SMOKE_INITIAL_FADE_OUT_DURATION.min((end_time - start_time).max(0.0));
    end_time
        + SMOKE_FINAL_FADE_OUT_DURATION
        + trunc / SMOKE_RE_FADE_IN_SPEED
        + trunc / SMOKE_FINAL_FADE_OUT_SPEED
}

/// Exact `SmokeSegment.SmokeDrawNode.PointColour` alpha (`SmokeSegment.cs:223-228, 276-312`).
/// Causal: before release (`t < seg_end`), `FinishDrawing` has not run yet so
/// `SmokeEndTime` in lazer is `double.MaxValue`.
pub(crate) fn smoke_point_alpha(seg_start: f64, seg_end: f64, point_time: f64, t: f64) -> f32 {
    let effective_end = if seg_end.is_finite() && t >= seg_end {
        seg_end
    } else {
        f64::INFINITY
    };
    let (first_after, initial_fade_out_time, re_fade_in_time, final_fade_out_time) =
        if effective_end.is_finite() {
            let trunc = SMOKE_INITIAL_FADE_OUT_DURATION.min((effective_end - seg_start).max(0.0));
            let first_after = effective_end - trunc;
            (
                first_after,
                t.min(effective_end),
                t - trunc - first_after * (1.0 - 1.0 / SMOKE_RE_FADE_IN_SPEED),
                t - trunc - first_after * (1.0 - 1.0 / SMOKE_FINAL_FADE_OUT_SPEED),
            )
        } else {
            (f64::INFINITY, t, f64::NEG_INFINITY, f64::NEG_INFINITY)
        };

    let time_final = final_fade_out_time - point_time / SMOKE_FINAL_FADE_OUT_SPEED;
    if time_final > 0.0 && point_time >= first_after {
        let f = (time_final / SMOKE_FINAL_FADE_OUT_DURATION).clamp(0.0, 1.0) as f32;
        return (1.0 - f.powi(5)) * SMOKE_RE_FADE_IN_ALPHA;
    }

    let mut alpha = 1.0_f32;
    let time_init = initial_fade_out_time - point_time;
    if time_init > 0.0 {
        let f = (time_init / SMOKE_INITIAL_FADE_OUT_DURATION).clamp(0.0, 1.0) as f32;
        alpha = (1.0 - f) * SMOKE_INITIAL_ALPHA;
    }

    if point_time > first_after {
        let time_re = re_fade_in_time - point_time / SMOKE_RE_FADE_IN_SPEED;
        if time_re > 0.0 {
            let f = (time_re / SMOKE_RE_FADE_IN_DURATION).clamp(0.0, 1.0) as f32;
            let f = 1.0 - (1.0 - f).powi(5);
            alpha = f * (SMOKE_RE_FADE_IN_ALPHA - alpha) + alpha;
        }
    }

    alpha
}

/// Exact `SmokeSegment.SmokeDrawNode.PointScale` (`SmokeSegment.cs:314-320`).
pub(crate) fn smoke_point_scale(point_time: f64, t: f64) -> f32 {
    let f = ((t - point_time) / SMOKE_SCALE_DURATION).clamp(0.0, 1.0) as f32;
    let f = 1.0 - (1.0 - f).powi(5);
    f * (SMOKE_FINAL_SCALE - SMOKE_INITIAL_SCALE) + SMOKE_INITIAL_SCALE
}

/// Exact `SmokeSegment.SmokeDrawNode.PointDirection` angle (`SmokeSegment.cs:322-332`).
pub(crate) fn smoke_point_angle(base_angle: f32, rotation_delta: f32, point_time: f64, t: f64) -> f32 {
    let f = ((t - point_time) / SMOKE_ROTATION_DURATION).clamp(0.0, 1.0) as f32;
    let f = 1.0 - (1.0 - f).powi(5);
    f * rotation_delta + base_angle
}

/// Subdivide `SmokeStroke` trajectories into skin-spaced `SmokeSegment`s
/// (`SmokeSegment.cs:82-136`).
pub(crate) fn build_smoke_segments(
    strokes: &[crate::game::SmokeStroke],
    width: f32,
) -> Vec<BuiltSmokeSegment> {
    let point_interval = (width * 7.0 / 8.0).max(1e-3);
    let mut out = Vec::with_capacity(strokes.len());

    for (seg_idx, stroke) in strokes.iter().enumerate() {
        let end_time = stroke.end_time.unwrap_or(f64::INFINITY);
        let lifetime_end = smoke_lifetime_end(stroke.start_time, end_time);
        let mut points: Vec<SmokePoint> = Vec::new();
        let mut total_distance = point_interval;
        let mut last_pos: Option<[f32; 2]> = None;
        let mut last_time = stroke.start_time;

        for &(time, x, y) in &stroke.samples {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            let prev = last_pos.unwrap_or([x, y]);
            let dx = x - prev[0];
            let dy = y - prev[1];
            let delta = (dx * dx + dy * dy).sqrt();
            total_distance += delta;
            let count = (total_distance / point_interval).floor() as usize;

            if count > 0 {
                if delta > 1e-6 {
                    let nx = dx / delta;
                    let ny = dy / delta;
                    let start_offset = point_interval - (total_distance - delta);
                    total_distance %= point_interval;

                    for i in 0..count {
                        let d = start_offset + i as f32 * point_interval;
                        let px = prev[0] + nx * d;
                        let py = prev[1] + ny * d;
                        let frac = (d / delta).clamp(0.0, 1.0) as f64;
                        let raw_t = last_time + frac * (time - last_time);
                        let pt_time = points
                            .last()
                            .map(|p| raw_t.max(p.time))
                            .unwrap_or(raw_t);
                        let pt_idx = points.len();
                        let angle =
                            smoke_hash_f32(seg_idx, pt_idx, 0x517C_C1B7_2722_0A95) * std::f32::consts::TAU;
                        let rotation_delta = SMOKE_MAX_ROTATION
                            * (smoke_hash_f32(seg_idx, pt_idx, 0x9E37_79B9_7F4A_7C15) * 2.0 - 1.0);
                        points.push(SmokePoint {
                            pos: [px, py],
                            time: pt_time,
                            angle,
                            rotation_delta,
                        });
                    }
                } else {
                    total_distance %= point_interval;
                    if points.last().is_none_or(|p| p.time <= time) {
                        let pt_idx = points.len();
                        let angle =
                            smoke_hash_f32(seg_idx, pt_idx, 0x517C_C1B7_2722_0A95) * std::f32::consts::TAU;
                        let rotation_delta = SMOKE_MAX_ROTATION
                            * (smoke_hash_f32(seg_idx, pt_idx, 0x9E37_79B9_7F4A_7C15) * 2.0 - 1.0);
                        points.push(SmokePoint {
                            pos: [x, y],
                            time,
                            angle,
                            rotation_delta,
                        });
                    }
                }
            }
            last_pos = Some([x, y]);
            last_time = time;
        }

        out.push(BuiltSmokeSegment {
            start_time: stroke.start_time,
            end_time,
            lifetime_end,
            points,
        });
    }

    out
}

/// Exact `OsuCursorContainer` + `OsuCursor` + `SkinnableCursor`/`LegacyCursor`
/// scale at beatmap time `t`.
///
/// Both `SkinnableCursor.Expand()` (`ScaleTo(1f).ScaleTo(1.2f, 400, OutElasticHalf)`)
/// and `LegacyCursor.Expand()` (`ScaleTo(1f).ScaleTo(1.3f, 100, Out)`) live under
/// `FrameStabilityContainer` (beatmap clock, NOT real wall-clock) and snap to
/// `1.0` at the exact press time before expanding, making every `Expand`
/// event a memoryless renewal point: the scale at `t` depends on at most the
/// last event `<= t` (and, if that event is a `Contract`, the immediately
/// preceding `Expand`).
pub(crate) fn cursor_expand_at(
    actions: &[crate::game::CursorActionEvent],
    t: f64,
    _rate: f64,
    has_legacy_cursor: bool,
    expand_enabled: bool,
) -> f64 {
    if !expand_enabled || actions.is_empty() {
        return 1.0;
    }
    let idx = actions.partition_point(|e| e.time <= t);
    if idx == 0 {
        return 1.0;
    }
    let (pressed_scale, expand_dur, expand_ease, contract_dur, contract_ease) = if has_legacy_cursor {
        (1.3, 100.0, Easing::Out, 100.0, Easing::Out)
    } else {
        (1.2, 400.0, Easing::OutElasticHalf, 400.0, Easing::OutQuad)
    };
    let last = actions[idx - 1];
    match last.kind {
        crate::game::CursorActionKind::Expand => {
            value_at(t, last.time, last.time + expand_dur, 1.0, pressed_scale, expand_ease)
        }
        crate::game::CursorActionKind::Contract => {
            let start_scale = if idx >= 2
                && actions[idx - 2].kind == crate::game::CursorActionKind::Expand
            {
                let prev = actions[idx - 2];
                value_at(
                    last.time,
                    prev.time,
                    prev.time + expand_dur,
                    1.0,
                    pressed_scale,
                    expand_ease,
                )
            } else {
                1.0
            };
            value_at(t, last.time, last.time + contract_dur, start_scale, 1.0, contract_ease)
        }
    }
}

const CURSOR_FLASH_DURATION: f64 = 1000.0;

/// `InputBlockingMod`: `ruleset.Cursor.FlashColour(Colour4.Red, 1000, Easing.OutQuint)`
/// on `OsuCursorContainer` (beatmap clock). A newer blocked press restarts the
/// flash from pure red back to white.
pub(crate) fn cursor_flash_tint_at(
    blocked_presses: &[(f64, osu_replay_judge::engine::Action)],
    t: f64,
) -> Colour {
    let idx = blocked_presses.partition_point(|&(bt, _)| bt <= t);
    if idx == 0 {
        return Colour::WHITE;
    }
    let dt = t - blocked_presses[idx - 1].0;
    if !(0.0..CURSOR_FLASH_DURATION).contains(&dt) {
        return Colour::WHITE;
    }
    let frac = Easing::OutQuint.apply(dt / CURSOR_FLASH_DURATION) as f32;
    if frac <= 0.0 {
        return Colour::rgb(1.0, 0.0, 0.0);
    }
    Colour::lerp_linear(Colour::rgb(1.0, 0.0, 0.0), Colour::WHITE, frac)
}

fn is_ripple_blocked(
    transitions: &[crate::game::KeyTransition],
    ev_idx: usize,
    blocked: &[(f64, osu_replay_judge::engine::Action)],
    action: osu_replay_judge::engine::Action,
) -> bool {
    if blocked.is_empty() {
        return false;
    }
    let t = transitions[ev_idx].time;
    let start = blocked.partition_point(|&(bt, _)| bt < t);
    let blocked_n = blocked[start..]
        .iter()
        .take_while(|&&(bt, _)| bt == t)
        .filter(|&&(_, ba)| ba == action)
        .count();
    if blocked_n == 0 {
        return false;
    }
    // Handle rare dt==0 double-press on the same key (e.g. 1->0->1): the
    // blocked presses are the later ones at timestamp `t`.
    let mut total_at_t = 0usize;
    let mut rank = 0usize;
    let mut j = ev_idx;
    while j > 0 && transitions[j - 1].time == t {
        j -= 1;
    }
    while j < transitions.len() && transitions[j].time == t {
        if transitions[j].pressed {
            if j < ev_idx {
                rank += 1;
            }
            total_at_t += 1;
        }
        j += 1;
    }
    let accepted_n = total_at_t.saturating_sub(blocked_n);
    rank >= accepted_n
}

fn timing_beat_at(
    timing_points: &[osu_parse::beatmap::TimingPoint],
    t: f64,
) -> Option<(usize, f64, f64, f64)> {
    if timing_points.is_empty() {
        return None;
    }
    let tp_idx = timing_points.partition_point(|p| p.time <= t);
    let active_idx = tp_idx.saturating_sub(1);
    let tp = timing_points[active_idx];
    let mut beat_length = tp.beat_length;
    if !beat_length.is_finite() || beat_length <= 0.0 {
        return None;
    }
    // `BeatSyncedContainer.MinimumBeatLength` = 50ms: double until >= 50ms.
    while beat_length < 50.0 {
        beat_length *= 2.0;
    }
    let mut until_next = (tp.time - t) % beat_length;
    if until_next <= 0.0 {
        until_next += beat_length;
    }
    let next_beat = t + until_next;
    let last_beat = next_beat - beat_length;
    Some((active_idx, beat_length, last_beat, next_beat))
}

fn is_kiai_at(kiai_points: &[(f64, bool)], bt: f64) -> bool {
    let kp_idx = kiai_points.partition_point(|&(kt, _)| kt <= bt);
    kp_idx > 0 && kiai_points[kp_idx - 1].1
}

/// Decaying `OutSine` tail of the active (or immediately preceding, across a
/// non-Kiai timing-point transition) Kiai beat at time `t`.
fn kiai_fade_tail(
    timing_points: &[osu_parse::beatmap::TimingPoint],
    kiai_points: &[(f64, bool)],
    t: f64,
    peak: f64,
) -> f64 {
    let Some((active_idx, beat_length, last_beat, _)) = timing_beat_at(timing_points, t) else {
        return 0.0;
    };
    if is_kiai_at(kiai_points, last_beat) {
        let dur = (beat_length - 80.0).max(80.0);
        return value_at(t - last_beat, 0.0, dur, peak, 0.0, Easing::OutSine);
    }
    // If the active timing point has no Kiai beat here (e.g. Kiai just ended
    // right before a new red timing point), preserve the previous beat's
    // in-flight `FadeOut` instead of cutting abruptly to 0.
    if active_idx > 0 {
        let cur_start = timing_points[active_idx].time;
        if let Some((_, prev_bl, prev_last, _)) =
            timing_beat_at(&timing_points[..active_idx], cur_start - 1e-6)
            && is_kiai_at(kiai_points, prev_last)
        {
            let dur = (prev_bl - 80.0).max(80.0);
            if t >= prev_last && t - prev_last < dur {
                return value_at(t - prev_last, 0.0, dur, peak, 0.0, Easing::OutSine);
            }
        }
    }
    0.0
}

/// Intentional Legacy Kiai beat-synced flashing opacity (`LegacyKiaiFlashingDrawable`):
/// triggers at each BPM beat whose effect point has `KiaiMode == true`, flashing
/// additive white/tinted glow from 0.3 down to 0 over `max(80, beatLength - 80)`ms `OutSine`.
pub(crate) fn kiai_flash_alpha(
    timing_points: &[osu_parse::beatmap::TimingPoint],
    kiai_points: &[(f64, bool)],
    t: f64,
) -> f32 {
    if kiai_points.is_empty() {
        return 0.0;
    }
    kiai_fade_tail(timing_points, kiai_points, t, 0.3) as f32
}

/// `LegacyMainCirclePiece`: Kiai glow colour lifts RGB by `max(25, 300 - r - g - b)`
/// clamped to 255.
fn legacy_kiai_tint(accent: Colour) -> Colour {
    let r = (accent.r * 255.0).clamp(0.0, 255.0) as i32;
    let g = (accent.g * 255.0).clamp(0.0, 255.0) as i32;
    let b = (accent.b * 255.0).clamp(0.0, 255.0) as i32;
    let add = (300 - r - g - b).max(25);
    Colour::rgba_bytes(
        (r + add).min(255) as u8,
        (g + add).min(255) as u8,
        (b + add).min(255) as u8,
        255,
    )
}

/// Argon / Argon Pro Kiai beat-synced flashing opacity (`KiaiFlash`):
/// `EarlyActivationMilliseconds = 80`, `flash_opacity = 0.25`.
/// Lookups run at `t + 80` (`BeatSyncedContainer`) so new red timing points also
/// ramp early over `[beat - 80, beat]`; high BPM (> 375 BPM, `beatLength < 160ms`)
/// eases from the previous beat's remaining alpha instead of snapping down to `0`.
pub(crate) fn argon_kiai_flash_alpha(
    timing_points: &[osu_parse::beatmap::TimingPoint],
    kiai_points: &[(f64, bool)],
    t: f64,
) -> f32 {
    const EARLY_ACTIVATION: f64 = 80.0;
    const FLASH_OPACITY: f64 = 0.25;

    if timing_points.is_empty() || kiai_points.is_empty() {
        return 0.0;
    }
    if let Some((_, _, early_last_beat, _)) = timing_beat_at(timing_points, t + EARLY_ACTIVATION)
        && early_last_beat > t
        && early_last_beat - t <= EARLY_ACTIVATION
        && is_kiai_at(kiai_points, early_last_beat)
    {
        let rise_start = early_last_beat - EARLY_ACTIVATION;
        let start_a = kiai_fade_tail(timing_points, kiai_points, rise_start, FLASH_OPACITY);
        return value_at(
            t,
            rise_start,
            early_last_beat,
            start_a,
            FLASH_OPACITY,
            Easing::OutQuint,
        ) as f32;
    }
    kiai_fade_tail(timing_points, kiai_points, t, FLASH_OPACITY) as f32
}

/// Break-time expansion predicate for `ModFlashlight`: mirrors `BreakTracker`
/// (`t < gameplay_start`, `[start, end - 325)`, `HasCompleted`) + `ModFlashlight`'s
/// `BREAK_FADE_DURATION` (325ms) delay on exiting break (on `FrameStabilityContainer`
/// beatmap clock).
pub(crate) fn fl_is_break_at(
    breaks: &[(f64, f64)],
    gameplay_start: Option<f64>,
    completed_at: Option<f64>,
    t: f64,
) -> bool {
    const MIN_BREAK: f64 = 650.0;
    const BREAK_FADE: f64 = 325.0;
    if gameplay_start.is_some_and(|g| t < g + BREAK_FADE) {
        return true;
    }
    if completed_at.is_some_and(|c| t >= c) {
        return true;
    }
    breaks
        .iter()
        .any(|&(start, end)| end - start >= MIN_BREAK && t >= start && t < end)
}

/// Sub-frame exact slider tracking dim predicate (`OsuModFlashlight.OnSliderUpdate`):
/// any slider with `t >= start_time` and actively tracking (`t <= active_end`) dims
/// the visible cutout by `0.8`, even for short DT sliders or mid-slider release+re-catch
/// between 60fps snapshots. Falls back to `snap.sliders` only when `tracking_events`
/// is empty (synthetic unit tests without engine events).
pub(crate) fn fl_slider_dimming(game: &GameData, snap: &crate::game::FrameSnap, t: f64) -> bool {
    let cutoff = game.objects.partition_point(|o| o.start_time <= t);
    for obj in &game.objects[..cutoff] {
        if obj.kind != ObjKind::Slider {
            continue;
        }
        let active_end = obj
            .body_judged
            .map(|(bt, _)| bt.max(obj.end_time))
            .unwrap_or(obj.end_time);
        if t > active_end {
            continue;
        }
        if !obj.tracking_events.is_empty() {
            let k = obj.tracking_events.partition_point(|&(et, _)| et <= t);
            if k > 0 && obj.tracking_events[k - 1].1 {
                return true;
            }
        }
    }
    snap.sliders.iter().any(|&(idx, tr)| {
        tr && game.objects.get(idx).is_some_and(|o| {
            let active_end = o
                .body_judged
                .map(|(bt, _)| bt.max(o.end_time))
                .unwrap_or(o.end_time);
            o.tracking_events.is_empty() && t >= o.start_time && t <= active_end
        })
    })
}

/// `DrawableOsuHitObject.applyDim`: dims `DimmablePieces` to
/// `RGB(195, 195, 195)` until `StartTime - MISS_WINDOW (400ms)`, then fades
/// linearly (in linear RGB space, matching osu-framework `FadeColour`) to
/// `Color4.White` over 100ms (`StartTime - 300ms`).
pub(crate) fn hit_object_dim(start_time: f64, t: f64) -> f32 {
    const MISS_WINDOW: f64 = 400.0;
    const UNDIM_DURATION: f64 = 100.0;
    let dim_start = start_time - MISS_WINDOW;
    if t >= dim_start + UNDIM_DURATION {
        return 1.0;
    }
    let p = ((t - dim_start) / UNDIM_DURATION).clamp(0.0, 1.0) as f32;
    Colour::lerp_linear(Colour::rgba_bytes(195, 195, 195, 255), Colour::WHITE, p).r
}

/// Applies `DrawableOsuHitObject.applyDim` (`SRGBColour.operator *` via
/// `ColourInfo.ApplyChild`: linear RGB multiply, alpha unchanged).
#[inline]
pub(crate) fn apply_dim(c: Colour, dim: f32) -> Colour {
    if dim >= 1.0 - 1e-6 {
        c
    } else {
        c.mul_linear(Colour::rgb(dim, dim, dim))
    }
}

/// `SliderEndCircle.ApplyDefaultsToSelf` + `OsuModHidden.ApplyToBeatmap` +
/// `DrawableOsuHitObject.ApplyRepeatFadeIn`: exact fade-in duration for a
/// slider tail or repeat `CirclePiece`.
///
/// - Normal (`!hidden`):
///   - `repeat_index == 0`: `slider.TimeFadeIn` (`obj.fade_in`).
///   - `repeat_index > 0`: `0.0` (appears instantaneously behind the still-visible circle).
/// - Hidden (`hidden`): `OsuModHidden.ApplyToBeatmap` overwrites every non-Slider
///   object's `TimeFadeIn = TimePreempt * 0.4`:
///   - `repeat_index == 0`: `TimePreempt = obj.preempt + span_duration` -> `(obj.preempt + span_duration) * 0.4`.
///   - `repeat_index > 0`: `TimePreempt = 2 * span_duration` -> `(2 * span_duration * 0.4).min(span_duration) = 0.8 * span_duration`.
pub(crate) fn slider_end_circle_fade_in(
    obj: &ObjView,
    repeat_index: usize,
    span_duration: f64,
    hidden: bool,
) -> f64 {
    if hidden {
        let end_preempt = if repeat_index == 0 {
            obj.preempt + span_duration
        } else {
            2.0 * span_duration
        };
        let raw = end_preempt * HD_FADE_IN_MULTIPLIER;
        if repeat_index > 0 {
            raw.min(span_duration)
        } else {
            raw
        }
    } else if repeat_index == 0 {
        obj.fade_in
    } else {
        0.0
    }
}

/// Which layers of `LegacyMainCirclePiece` to draw.
/// `LegacySliderHeadHitCircle` proxies its `OverlayLayer` (overlay + digits)
/// into `DrawableSlider.OverlayElementContainer` with `Depth = float.MinValue`
/// so `LegacyReverseArrow` proxies sit between the head's circle sprite and
/// its overlay/digits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacyCircleLayers {
    All,
    BaseOnly,
    OverlayOnly,
}

/// `SnakingSliderBody.UpdateProgress`. Snake-in covers `preempt/3` from
/// the appear time. On the last span, snake-out tracks the ball; the
/// forward span keeps the snake-in end (already 1 once the object has
/// started) instead of forcing the body fully open.
fn snaked_range(obj: &ObjView, t: f64, head_hit: bool, snaking_in: bool, snaking_out: bool) -> (f64, f64) {
    let appear = obj.start_time - obj.preempt;
    let completion = ((t - obj.start_time) / obj.duration.max(1e-9)).clamp(0.0, 1.0);
    let body_completion = if head_hit { completion } else { 0.0 };
    let raw = body_completion * obj.span_count as f64;
    let span = (raw as usize).min(obj.span_count.saturating_sub(1));
    let frac = (raw - span as f64).clamp(0.0, 1.0);
    let path_progress = if span % 2 == 1 { 1.0 - frac } else { frac };

    let mut p0 = 0.0;
    let mut p1 = if snaking_in {
        ((t - appear) / (obj.preempt / 3.0)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if span >= obj.span_count.saturating_sub(1) {
        if span % 2 == 1 {
            p0 = 0.0;
            p1 = if snaking_out { path_progress } else { 1.0 };
        } else if snaking_out {
            p0 = path_progress;
        }
    }
    (p0, p1)
}

pub struct Assets<'a> {
    pub atlas: &'a Atlas,
    pub bold: &'a TtfFont,
    pub semibold: &'a TtfFont,
    /// Exo 2 Light (score counter) / Venera (rank letter).
    pub light: &'a TtfFont,
    pub venera: &'a TtfFont,
    /// Exo 2 Regular (judgement/statistic counter values).
    pub regular: &'a TtfFont,
    /// The resolved skin (user legacy skin with argon fallback).
    pub skin: &'a skin::ResolvedSkin,
}

// ---------------------------------------------------------------------------
// Legacy skin sprite cache (resolved once per render)
// ---------------------------------------------------------------------------

/// Number sprite font: `{prefix}-{digit}` textures + the overlap setting.
struct LegacyDigits {
    prefix: String,
    digits: [Option<SkinTexture>; 10],
    overlap: f32,
}

/// Beatmap `[Colours]` lookup for the legacy skin cache (`SliderBorder`,
/// `SliderTrackOverride`, `SliderBall`, `SpinnerBackground`, ...). Later
/// duplicates win, matching `Beatmap::custom_colour`, and the beatmap beats
/// the user skin (lazer's `BeatmapSkinProvidingContainer` with beatmap
/// colours enabled). Opaque: beatmap colours have no alpha component.
fn beatmap_colour(custom_colours: &[(String, [u8; 3])], key: &str) -> Option<Colour> {
    custom_colours
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, c)| Colour::rgba_bytes(c[0], c[1], c[2], 255))
}

/// Everything the legacy rendering paths need, resolved from the skin on
/// first use. Elements the skin does not provide stay `None` and the
/// argon vector visuals take over for that element (lazer's
/// `SkinnableDrawable` fallback semantics).
struct LegacyCache {
    /// `[General] Version` (`LegacySetting::Version`).
    version: f64,
    /// (circle, overlay) for hit circles; `sliderstartcircle` variants
    /// preferred for slider heads when the skin ships them
    /// (`LegacySliderHeadHitCircle`'s priority lookup).
    hitcircle: Option<(SkinTexture, Option<SkinTexture>)>,
    sliderstartcircle: Option<(SkinTexture, Option<SkinTexture>)>,
    sliderendcircle: Option<(SkinTexture, Option<SkinTexture>)>,
    approachcircle: Option<SkinTexture>,
    reversearrow: Option<SkinTexture>,
    /// `sliderb` frame sequence (`LegacySliderBall`: animatable, no
    /// separator) + the nd/spec layers and tint config.
    sliderball: Option<SkinAnimation>,
    sliderball_nd: Option<SkinTexture>,
    sliderball_spec: Option<SkinTexture>,
    sliderball_tint: bool,
    sliderball_colour: Colour,
    /// `LegacySliderBody.GetBorderColour`: `SliderBorder` ?? white.
    slider_border_colour: Colour,
    /// `SliderTrackOverride` (body accent), None = hit object accent.
    slider_track_colour: Option<Colour>,
    followcircle: Option<SkinAnimation>,
    scorepoint: Option<SkinTexture>,
    cursor: Option<SkinTexture>,
    cursormiddle: Option<SkinTexture>,
    /// `CursorExpand` (default true): skins may disable the press pop.
    cursor_expand: bool,
    /// `CursorCentre` (default true): anchor the sprite's centre vs its
    /// top-left corner at the cursor position.
    cursor_centre: bool,
    cursortrail: Option<SkinTexture>,
    /// `cursor-ripple` (`OsuSkinComponents.CursorRipple`). None = the
    /// default 128-unit ring (`DefaultCursorRipple`).
    cursor_ripple: Option<SkinTexture>,
    /// Stable picks the trail style from the cursor texture's provider:
    /// disjoint (no `cursormiddle`) vs continuous additive.
    disjoint_trail: bool,
    /// `followpoint` frame sequence (`OsuLegacySkinTransformer`:
    /// `GetAnimation("followpoint", animatable, looping,
    /// applyConfigFrameRate)`; skins without a bare sprite ship only
    /// `followpoint-0..N` frames).
    followpoint: Option<SkinAnimation>,
    /// Judgement bursts (`LegacySkin.getJudgementAnimation`).
    judgement: [Option<SkinAnimation>; 4], // hit0, hit50, hit100, hit300
    /// Optional particle sprites for `LegacyJudgementPieceNew` (`particle50`, `particle100`, `particle300`).
    judgement_particles: [Option<SkinTexture>; 4],
    judgement_tick_miss: Option<SkinAnimation>,
    judgement_end_miss: Option<SkinAnimation>,
    /// Legacy v1.x slider tick/tail hit sprites (`sliderpoint30` / `sliderpoint10`).
    sliderpoint30: Option<SkinTexture>,
    sliderpoint10: Option<SkinTexture>,
    /// Spinner sprites. `OsuLegacySkinTransformer.SpinnerBody`: a skin
    /// with `spinner-background` always uses the OLD style
    /// (`LegacyOldStyleSpinner`); `spinner-top` WITHOUT a background
    /// selects the NEW style (`LegacyNewStyleSpinner`). The old style
    /// never draws `spinner-glow` — that sprite belongs to the new style
    /// only.
    spinner_new_style: bool,
    spinner_glow: Option<SkinTexture>,
    spinner_background: Option<SkinTexture>,
    spinner_circle: Option<SkinTexture>,
    spinner_metre: Option<SkinTexture>,
    spinner_approachcircle: Option<SkinTexture>,
    spinner_top: Option<SkinTexture>,
    spinner_bottom: Option<SkinTexture>,
    spinner_middle: Option<SkinTexture>,
    spinner_middle2: Option<SkinTexture>,
    spinner_rpm: Option<SkinTexture>,
    spinner_spin: Option<SkinTexture>,
    spinner_clear: Option<SkinTexture>,
    spinner_background_colour: Colour,
    spinner_blink: bool,
    /// `HitCircleOverlayAboveNumber` (and stable's `HitCircleOverlayAboveNumer` typo; default true).
    overlay_above_number: bool,
    cursor_rotate: bool,
    cursor_trail_rotate: bool,
    cursor_smoke: Option<SkinTexture>,
    hitcircle_digits: Option<LegacyDigits>,
    score_digits: Option<LegacyDigits>,
}

fn judgement_index(result: HitResult) -> Option<usize> {
    Some(match result {
        HitResult::Miss => 0,
        HitResult::Meh => 1,
        HitResult::Ok | HitResult::Good => 2,
        HitResult::Great | HitResult::Perfect => 3,
        _ => return None,
    })
}

impl LegacyCache {
    fn new(skin: &skin::ResolvedSkin, custom_colours: &[(String, [u8; 3])]) -> LegacyCache {
        let generic_bool = |key: &str, default: bool| {
            skin.get_config(skin_lookup_generic(key))
                .and_then(|v| v.as_bool())
                .unwrap_or(default)
        };
        // Beatmap `[Colours]` first (lazer's beatmap skin has priority while
        // "Beatmap colours" is on), user skin as the fallback.
        let custom_colour = |key: &str| -> Option<Colour> {
            beatmap_colour(custom_colours, key).or_else(|| {
                skin.get_config(skin::SkinLookup::CustomColour(skin::SkinCustomColourLookup(
                    key.to_string(),
                )))
                .and_then(|v| v.as_colour())
            })
        };

        let version = skin
            .get_config(skin::SkinLookup::LegacySetting(skin::configuration::LegacySetting::Version))
            .and_then(|v| v.as_f64())
            .unwrap_or(skin::configuration::LATEST_VERSION);

        // Element presence is decided on the USER skin alone (lazer's
        // OsuLegacySkinTransformer wraps only the legacy skin; a missing
        // element falls to the default skin's own components with their own
        // sizing, e.g. DefaultApproachCircle fills the 128-unit object box
        // instead of drawing a texture at its authored size).
        let ltex = |name: &str| skin.legacy_texture(name);
        let lanim = |name: &str, looping: bool, apply_rate: bool, sep: &str| {
            skin.legacy_skin()
                .and_then(|l| skin::get_animation(l, name, true, looping, apply_rate, sep))
        };

        let circle_pair = |name: &str| -> Option<(SkinTexture, Option<SkinTexture>)> {
            let circle = ltex(name)?;
            let overlay = ltex(&format!("{}overlay", name));
            Some((circle, overlay))
        };
        let hitcircle = circle_pair("hitcircle");
        let sliderstartcircle = circle_pair("sliderstartcircle");
        let sliderendcircle = circle_pair("sliderendcircle");

        // LegacySliderBall: `GetTextures("sliderb", animatable: true,
        // separator: "")`; frame rate follows the slider velocity per
        // frame at draw time, so the cached 60fps base is re-scaled there.
        let sliderball = lanim("sliderb", true, false, "");
        let followcircle = lanim("sliderfollowcircle", true, true, "-");

        let judgement_names = ["hit0", "hit50", "hit100", "hit300"];
        let judgement = judgement_names.map(|name| lanim(name, false, false, "-"));
        let judgement_tick_miss = lanim("slidertickmiss", false, false, "-");
        let judgement_end_miss = lanim("sliderendmiss", false, false, "-");

        // Stable picks the disjoint trail style based on the provider of
        // the cursor texture: no cursormiddle there => disjoint.
        let cursor = ltex("cursor");
        let cursormiddle = ltex("cursormiddle");
        let disjoint_trail = match (&cursor, &cursormiddle) {
            // A skin without any cursor sprite keeps the argon cursor;
            // its trail style is irrelevant then.
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(_)) => false,
        };

        let digits = |font: skin::texture::LegacyFont| -> Option<LegacyDigits> {
            let prefix = skin::get_font_prefix(skin, font);
            let mut out: [Option<SkinTexture>; 10] = Default::default();
            let mut any = false;
            for (d, slot) in out.iter_mut().enumerate() {
                *slot = ltex(&format!("{}-{}", prefix, d));
                any |= slot.is_some();
            }
            any.then(|| LegacyDigits { prefix, digits: out, overlap: skin::get_font_overlap(skin, font) })
        };

        LegacyCache {
            version,
            hitcircle,
            sliderstartcircle,
            sliderendcircle,
            approachcircle: ltex("approachcircle"),
            reversearrow: ltex("reversearrow"),
            sliderball,
            sliderball_nd: ltex("sliderb-nd"),
            sliderball_spec: ltex("sliderb-spec"),
            sliderball_tint: skin
                .get_config(skin::SkinLookup::LegacySetting(
                    skin::configuration::LegacySetting::AllowSliderBallTint,
                ))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            sliderball_colour: custom_colour("SliderBall").unwrap_or(Colour::WHITE),
            slider_border_colour: custom_colour("SliderBorder").unwrap_or(Colour::WHITE),
            slider_track_colour: custom_colour("SliderTrackOverride"),
            followcircle,
            scorepoint: ltex("sliderscorepoint"),
            cursor,
            cursormiddle,
            cursor_expand: generic_bool("CursorExpand", true),
            cursor_centre: generic_bool("CursorCentre", true),
            cursortrail: ltex("cursortrail"),
            cursor_ripple: ltex("cursor-ripple"),
            cursor_smoke: ltex("cursor-smoke"),
            disjoint_trail,
            followpoint: lanim("followpoint", true, true, "-"),
            judgement,
            judgement_particles: [None, ltex("particle50"), ltex("particle100"), ltex("particle300")],
            judgement_tick_miss,
            judgement_end_miss,
            sliderpoint30: ltex("sliderpoint30"),
            sliderpoint10: ltex("sliderpoint10"),
            spinner_new_style: ltex("spinner-top").is_some() && ltex("spinner-background").is_none(),
            spinner_glow: ltex("spinner-glow"),
            spinner_background: ltex("spinner-background"),
            spinner_circle: ltex("spinner-circle"),
            spinner_metre: ltex("spinner-metre"),
            spinner_approachcircle: ltex("spinner-approachcircle"),
            spinner_top: ltex("spinner-top"),
            spinner_bottom: ltex("spinner-bottom"),
            spinner_middle: ltex("spinner-middle"),
            spinner_middle2: ltex("spinner-middle2"),
            spinner_rpm: ltex("spinner-rpm"),
            spinner_spin: ltex("spinner-spin"),
            spinner_clear: ltex("spinner-clear"),
            spinner_background_colour: custom_colour("SpinnerBackground")
                .unwrap_or(Colour::rgba_bytes(100, 100, 100, 255)),
            spinner_blink: !generic_bool("SpinnerNoBlink", false),
            overlay_above_number: skin
                .get_config(skin_lookup_generic("HitCircleOverlayAboveNumber"))
                .or_else(|| skin.get_config(skin_lookup_generic("HitCircleOverlayAboveNumer")))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            cursor_rotate: generic_bool("CursorRotate", true),
            cursor_trail_rotate: generic_bool("CursorTrailRotate", true),
            hitcircle_digits: digits(skin::texture::LegacyFont::HitCircle),
            score_digits: digits(skin::texture::LegacyFont::Score),
        }
    }
}

fn skin_lookup_generic(key: &str) -> skin::SkinLookup {
    skin::SkinLookup::Generic(key.to_string())
}

/// Horizontal anchor for [`draw_legacy_number`] (`LegacySpriteText`
/// Origin semantics).
#[derive(Clone, Copy, PartialEq)]
enum NumAlign {
    Centre,
    Right,
}

/// Draws a number with legacy digit sprites (`LegacySpriteText` layout:
/// advance = glyph width - overlap, positive overlap pulls closer).
#[allow(clippy::too_many_arguments)]
fn draw_legacy_number(
    list: &mut DrawList,
    atlas: &Atlas,
    digits: &LegacyDigits,
    text: &str,
    pos: [f32; 2],
    scale: f32,
    colour: Colour,
    blend: Blend,
    align: NumAlign,
) {
    let glyph = |c: char| digits.digits.get(c.to_digit(10).unwrap_or(0) as usize).copied().flatten();
    let widths: Vec<(f32, SkinTexture)> = text
        .chars()
        .filter_map(|c| {
            glyph(c).map(|t| (t.display_width() * scale, t))
        })
        .collect();
    if widths.is_empty() {
        return;
    }
    let total: f32 = widths
        .iter()
        .map(|&(w, _)| w - digits.overlap * scale)
        .sum::<f32>()
        + digits.overlap * scale;
    let mut pen = match align {
        NumAlign::Centre => pos[0] - total * 0.5,
        NumAlign::Right => pos[0] - total,
    };
    for (w, tex) in widths {
        let h = tex.display_height() * scale;
        list.image(
            atlas,
            tex.region,
            [pen + w * 0.5, pos[1]],
            [w, h],
            0.0,
            colour,
            blend,
        );
        pen += w - digits.overlap * scale;
    }
}

/// Per-scene rendering state for gameplay & playfield elements.
///
/// Deliberate implementation choice: the built-in Argon skin is exclusively
/// **Argon Pro** (`ArgonProSkin`) — plain `ArgonSkin` is deliberately omitted
/// (no `Great`/`Perfect` burst text or ring explosions, and slider body alpha `0.92`).
/// Legacy user skins still draw their own `hit300` sprites and configured body styling
/// when loaded via `SceneState::set_skin`, falling back to Argon Pro per missing element.
pub struct SceneState {
    pub mapper: Mapper,
    /// Beatmap background opacity (`--bg`); None draws no background.
    pub bg_opacity: Option<f32>,
    /// A beatmap background exists in the atlas (drives the results
    /// screen's blurred background, which shows regardless of `--bg`).
    pub has_bg: bool,
    /// Storyboard below-layer (Background/Fail/Pass composite) draw
    /// opacity (`--storyboard`); None draws no storyboard. The atlas must
    /// carry `Region::Storyboard` (build-time slots) and the host must
    /// refresh it every frame via [`crate::storyboard`].
    pub storyboard: Option<f32>,
    /// The storyboard's Foreground/Overlay composite exists in the atlas
    /// (`Region::StoryboardForeground`); drawn above the playfield,
    /// under the HUD.
    pub storyboard_fg: bool,
    /// lazer `Storyboard.ReplacesBackground`: the beatmap background
    /// image is hidden ONLY when the storyboard's Background layer
    /// re-declares the background file itself. Storyboards that merely
    /// add effects (e.g. Crack Traxxxx's foreground-only glow) keep the
    /// background visible behind them.
    pub sb_replaces_bg: bool,
    /// A custom avatar image exists in the atlas (`--avatar` / config
    /// `avatar`); the results screen draws it instead of the initial.
    pub has_avatar: bool,
    /// 物件之间的引导线(follow points);默认开,实时预览可关。
    pub follow_points: bool,
    /// 光标尺寸倍率(lazer `OsuSetting.GameplayCursorSize`:默认 1.0,
    /// 范围 0.1..=2)。lazer 把它乘在光标容器的整体 Scale 上——argon 与
    /// legacy 皮肤光标、拖尾部件尺寸全部生�?legacy 拖尾的部件间�?
    /// 同时按 `1/max(size,1)` 稀疏化(`LegacyCursorTrail.IntervalMultiplier`,
    /// 部件变大时间距不再继续变�?。皮肤层面没有尺寸配�?skin.ini 只有
    /// CursorExpand/CursorRotate/CursorCentre 三个布尔),故默认值内置于此。
    pub cursor_size: f32,
    /// Cursor rendering toggle (default on). Off = no cursor AND no
    /// trail - including trail point accumulation, so re-enabling
    /// mid-session doesn't dump the accumulated trail. Hosts (e.g. the
    /// wallpaper) use this for a clean, cursor-less look.
    pub show_cursor: bool,
    /// `OsuRulesetSetting.SnakingInSliders`, default on.
    pub snaking_in: bool,
    /// `OsuRulesetSetting.SnakingOutSliders`, default on.
    pub snaking_out: bool,
    /// `OsuRulesetSetting.ShowCursorTrail`, default on. Independent of
    /// [`Self::show_cursor`]: the cursor can stay while the trail is off.
    pub show_cursor_trail: bool,
    /// `OsuRulesetSetting.ShowCursorRipples`, default off.
    pub show_cursor_ripples: bool,
    cursor_expand: f64,
    trail: Vec<TrailPart>,
    slider_anims: Vec<SliderAnim>,
    spinner_anims: Vec<SpinnerAnim>,
    pub hud: hud::HudState,
    /// Hidden mod active (from `GameData::hidden`); pub so a host can
    /// force HD visuals live on top of the replay's own mods.
    pub hidden: bool,
    /// Traceable mod active (from `GameData::traceable`); pub so a host
    /// can force TC visuals live on top of the replay's own mods.
    pub traceable: bool,
    /// First non-spinner object index (`game.hd_first_object`), kept
    /// normally visible under TC (`IncreaseFirstObjectVisibility`).
    first_adjustable: usize,
    /// Flashlight mod visual toggle (`OsuModFlashlight`): initialized from
    /// `game.flashlight`, overrideable via `--fl [auto|on|off]`.
    pub flashlight: bool,
    /// Blinds mod visual toggle (`OsuModBlinds`): HP-driven left/right
    /// blind shutters (`blinds-panel`).
    pub blinds: bool,
    blinds_easing: f64,
    blinds_easing_init: bool,
    blinds_last_hp: f64,
    blinds_anim: Option<(f64, f64, f64)>,
    /// No Scope mod visual toggle (`OsuModNoScope`): combo-driven cursor
    /// and smoke fade-out (restored on breaks and spinners).
    pub no_scope: bool,
    pub no_scope_hidden_combo: i32,
    ns_alpha: f32,
    ns_init: bool,
    /// `OsuModFlashlight.FollowDelay` (ms, default 120.0).
    pub fl_follow_delay: f64,
    /// `ModFlashlight.SizeMultiplier` (default 1.0).
    pub fl_size_multiplier: f32,
    /// `ModFlashlight.ComboBasedSize` (default true).
    pub fl_combo_based_size: bool,
    /// Legacy Kiai beat-synced flashing (`LegacyKiaiFlashingDrawable`).
    /// **Deliberate implementation (默认关闭)**: intentionally disabled by
    /// default (`false`) so legacy skins keep clean readability unless
    /// explicitly enabled via `--kiai-flash` / `kiai_flash: true`.
    pub kiai_flash: bool,
    fl_initialized: bool,
    fl_pos_pf: [f32; 2],
    fl_size_pf: f32,
    /// osu! "hit animations" setting (lazer `OsuRulesetSetting.
    /// HitAnimations`, default on). Off = the reduced-animation mode
    /// (#38371): a judged-hit circle fades out as a whole over 60ms Out
    /// instead of the pop piece animations (legacy: 240ms sprite fade +
    /// 1.4x pop; argon: 640ms piece fade), and the legacy number's quick
    /// fade hack is bypassed so it rides the whole-piece fade.
    pub hit_animations: bool,
    /// Break-time background lightening (lazer `LightenDuringBreaks` +
    /// `UserDimContainer`): during breaks the effective DimLevel drops by
    /// 0.3 (`BREAK_LIGHTEN_AMOUNT`) — in `bg_opacity`'s brightness terms
    /// (1 - DimLevel) the tint INCREASES by 0.3 — easing the entry/exit
    /// edges over 800ms OutQuint. Break detection per
    /// `BreakTracker`: the beatmap's effective breaks (>= 650ms) as
    /// [start, end - 325ms), plus the lead-in (t < first - 2000) and
    /// post-completion periods. Default ON (lazer parity:
    /// `SetDefault(OsuSetting.LightenDuringBreaks, true)`). NOTE: only
    /// the background
    /// IMAGE and the storyboard share it. The host multiplies the same
    /// brightness into storyboard sprites each frame (`StoryboardLayer::set_dim`).
    pub break_lighten: bool,
    /// `[General] LetterboxInBreaks`。休息段在故事板之上、物件之下盖
    /// 上下各 12.5% 的黑边（`LetterboxOverlay`）。
    pub letterbox_in_breaks: bool,
    /// `BreakOverlay`（休息段倒计时、进度条、Current Progress 与双侧箭头）。
    pub break_overlay: bool,
    break_bar_width: f64,
    break_bar_initialized: bool,
    /// 只渲染背景 + storyboard(音频/判定照常):跳过 note/滑条/转盘/
    /// 跟随�?判定动画/光标等全�?gameplay 元素(壁纸"纯画�?模式)�?
    pub gameplay_hidden: bool,
    /// Results-screen cutoff: at times >= this the frame draws the results
    /// screen instead of gameplay. `None` = never.
    pub results_at: Option<f64>,
    /// `lazer` expanded panel or the osu!stable ranking screen.
    pub results_style: crate::results::ResultsStyle,
    /// Gameplay FADE-OUT length in frames at the results handover.
    pub results_fade_frames: u32,
    /// Results screen FADE-IN length in frames (starts once the fade-out
    /// finished). 0 = appear instantly.
    pub results_fadein_frames: u32,
    /// Results frames drawn so far (drives the cross-fade).
    results_frame: u32,
    /// Resolved legacy skin sprites (lazily built on the first frame a
    /// legacy skin is active).
    legacy: Option<LegacyCache>,
    /// Pre-subdivided Smoke segments for the active `(GameData, cursor-smoke)` texture.
    smoke_cache: Option<SmokeCache>,
    last_t: f64,
}

/// `(gameplay alpha, results alpha)` on results frame `n` (0-based).
/// Gameplay fades out over `fade_out` frames, then stays hidden while the
/// results screen fades in over `fade_in` frames. Either length of 0 skips
/// that stage (a 0 fade-in appears at full opacity the frame fade-out ends).
fn results_handover_alpha(n: u32, fade_out: u32, fade_in: u32) -> (f32, f32) {
    if n < fade_out {
        (1.0 - n as f32 / fade_out as f32, 0.0)
    } else if fade_in == 0 {
        (0.0, 1.0)
    } else {
        (0.0, ((n - fade_out) as f32 / fade_in as f32).min(1.0))
    }
}

impl SceneState {
    pub fn new(game: &GameData, width: u32, height: u32) -> SceneState {
        SceneState {
            mapper: Mapper::new(width, height),
            bg_opacity: None,
            has_bg: false,
            storyboard: None,
            storyboard_fg: false,
            sb_replaces_bg: false,
            has_avatar: false,
            follow_points: true,
            cursor_size: 1.0,
            show_cursor: true,
            snaking_in: true,
            snaking_out: true,
            show_cursor_trail: true,
            show_cursor_ripples: false,
            cursor_expand: 1.0,
            trail: Vec::new(),
            slider_anims: (0..game.objects.len()).map(|_| SliderAnim::new()).collect(),
            spinner_anims: (0..game.objects.len()).map(|_| SpinnerAnim::new()).collect(),
            hud: hud::HudState::new(),
            gameplay_hidden: false,
            hidden: game.hidden,
            traceable: game.traceable,
            first_adjustable: game.hd_first_object,
            flashlight: game.flashlight,
            blinds: game.lazer_mods.blinds,
            blinds_easing: 1.0,
            blinds_easing_init: false,
            blinds_last_hp: 1.0,
            blinds_anim: None,
            no_scope: game.lazer_mods.no_scope,
            no_scope_hidden_combo: game.lazer_mods.no_scope_hidden_combo,
            ns_alpha: 1.0,
            ns_init: false,
            fl_follow_delay: 120.0,
            fl_size_multiplier: 1.0,
            fl_combo_based_size: true,
            kiai_flash: false,
            fl_initialized: false,
            fl_pos_pf: [256.0, 192.0],
            fl_size_pf: 125.0,
            hit_animations: true,
            break_lighten: true,
            letterbox_in_breaks: game.letterbox_in_breaks,
            break_overlay: true,
            break_bar_width: 0.0,
            break_bar_initialized: false,
            results_at: None,
            results_style: crate::results::ResultsStyle::Lazer,
            results_fade_frames: 0,
            results_fadein_frames: 0,
            results_frame: 0,
            legacy: None,
            smoke_cache: None,
            last_t: f64::NEG_INFINITY,
        }
    }

    /// Hot-swap hook for hosts that replace the skin WITHOUT rebuilding
    /// the render session (new atlas uploaded via `Renderer::set_atlas`,
    /// new `Assets` built around it): drops the lazily-built legacy
    /// sprite/HUD caches so the next frame re-resolves every skin piece
    /// against the new atlas. Judgement/animation state is untouched.
    pub fn invalidate_skin_cache(&mut self) {
        self.legacy = None;
        self.smoke_cache = None;
        self.hud.invalidate_skin_cache();
    }

    /// 把故事板槽位按预乘 over 贴到全屏。加色精灵在槽里只贡献 RGB
    /// (alpha 仍是普通精灵写下的覆盖),直乘 alpha 会把这层光抹掉。
    fn blit_storyboard(&self, atlas: &Atlas, list: &mut DrawList, region: crate::draw::Region) {
        let m = &self.mapper;
        list.image_premultiplied(
            atlas,
            region,
            [m.screen_w * 0.5, m.screen_h * 0.5],
            [m.screen_w, m.screen_h],
            0.0,
            Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            Blend::Alpha,
        );
    }

    /// Drop per-object animation caches after a hard time jump (seek /
    /// loop). Stateful pops such as the spinner's MAX bounce are driven by
    /// *changes* of the completed-spin counter; without this a backward
    /// seek leaves the cached counter at its future value, so the next
    /// MAX revolution no longer re-triggers (and a forward seek could fire
    /// a spurious pop). The first draw after this seeds from the snapshot.
    pub fn reset_animations(&mut self) {
        for anim in &mut self.slider_anims {
            *anim = SliderAnim::new();
        }
        for anim in &mut self.spinner_anims {
            *anim = SpinnerAnim::new();
        }
        self.trail.clear();
        self.cursor_expand = 1.0;
        self.fl_initialized = false;
        self.blinds_easing_init = false;
        self.blinds_anim = None;
        self.ns_init = false;
        self.break_bar_width = 0.0;
        self.break_bar_initialized = false;
    }

    pub fn build_frame(
        &mut self,
        game: &GameData,
        assets: &Assets,
        snap: &crate::game::FrameSnap,
        list: &mut DrawList,
    ) {
        let t = snap.time;

        // Sequential handover: the gameplay FADES OUT first, then the
        // results screen FADES IN over the beatmap background. Once the
        // fade-out finishes, gameplay stays at 0 so the last playfield
        // frame (cursor included) is not the results backdrop.
        let is_results = self.results_at.is_some_and(|ra| t >= ra);
        let (gameplay_alpha, results_alpha) = if is_results {
            let n = self.results_frame;
            self.results_frame += 1;
            results_handover_alpha(n, self.results_fade_frames, self.results_fadein_frames)
        } else {
            self.results_frame = 0;
            (1.0, 0.0)
        };
        let prev_alpha = list.global_alpha;
        list.global_alpha = gameplay_alpha;

        let rate = if game.rate.is_finite() && game.rate > 0.0 { game.rate } else { 1.0 };
        let dt = if self.last_t > f64::NEG_INFINITY / 2.0 && t > self.last_t {
            (t - self.last_t).max(0.001)
        } else {
            1000.0 / 60.0 * rate
        };

        // Hard time jump: a seek landing / a long stall, or a host that
        // restarts the clock. Aria anchors the audio clock by up to 80ms
        // per frame, so small backward corrections must NOT reset.
        let jumped = self.last_t.is_finite()
            && (t < self.last_t - 100.0 * rate || t - self.last_t > 500.0 * rate);
        if jumped {
            self.reset_animations();
        }

        // Resolve the legacy sprite set on the first frame a legacy skin
        // is active (missing elements keep their argon fallbacks).
        if self.legacy.is_none() && assets.skin.is_legacy() {
            self.legacy = Some(LegacyCache::new(assets.skin, &game.custom_colours));
        }

        // Cursor expand animation (`OsuCursorContainer` + `OsuCursor` +
        // `SkinnableCursor` / `LegacyCursor`), evaluated from the exact
        // replay-frame press/release timeline (`game.cursor_actions`).
        // Anchoring at exact replay timestamps matches lazer's
        // `FrameStabilityContainer` sub-step dispatch (where `OnPressed`
        // runs at `t_press` and catches up to `t_draw` before rendering),
        // preserves sub-frame release+press pairs, and honours
        // `CursorExpand: 0` even when a skin falls back to the Argon cursor.
        let cursor_screen = self.mapper.pf([snap.cursor.x, snap.cursor.y]);
        let has_legacy_cursor = self.legacy.as_ref().is_some_and(|l| l.cursor.is_some());
        let expand_enabled = self.legacy.as_ref().map(|l| l.cursor_expand).unwrap_or(true);
        self.cursor_expand = cursor_expand_at(&game.cursor_actions, t, rate, has_legacy_cursor, expand_enabled);

        // Cursor trail. Off (`ShowCursorTrail`) drops accumulation so
        // turning it back on doesn't dump a stale streak.
        if self.show_cursor && self.show_cursor_trail {
            self.update_trail(cursor_screen, t, rate);
        } else {
            self.trail.clear();
        }

        // Playfield only while it is still visible. After the fade-out the
        // results screen owns the frame; drawing this would put the cursor
        // back under the beatmap background.
        if gameplay_alpha > 0.001 {
        // 0. Beatmap background (`--bg`): full-screen behind everything at
        // the configured opacity (lazer's BackgroundScreen sprite fills the
        // screen cover-cropped — the atlas texture is pre-cropped to the
        // render aspect at build; alpha = 1 - DimLevel). When the storyboard
        // replaces it, lazer keeps the sprite but tints it Gray(0) — a pure
        // black backdrop — rather than removing it (DimmableBackground
        // forces DimLevel 1), so we draw the region tinted black.
        if let Some(op) = self.bg_opacity {
            let m = &self.mapper;
            let colour = if self.sb_replaces_bg {
                // lazer:替换背景时背景图染 Gray(0) = 纯黑垫底
                Colour::BLACK.opacity(1.0)
            } else {
                // lazer DimLevel:图像灰度染色 rgb×(1-dim),不是 alpha
                // 淡出(淡出会透出清屏�?。注�?`bg_opacity` 存的是染色�?
                // 本身 = 1 - DimLevel(亮度),不是暗度 —— 休息段减淡是
                // DimLevel - 0.3,换算到亮度即 min(op + 0.3, 1):�?�?
                // 是减(减就变暗�?。见 [`break_lighten_at`]�?
                let op = if self.break_lighten {
                    let first = game.objects.first().map(|o| o.start_time);
                    let last = game.objects.last().map(|o| o.end_time);
                    (op + break_lighten_at_rate(&game.breaks, first, last, t, rate)).min(1.0)
                } else {
                    op
                };
                Colour { r: op, g: op, b: op, a: 1.0 }
            };
            list.image(
                assets.atlas,
                crate::draw::Region::Background,
                [m.screen_w * 0.5, m.screen_h * 0.5],
                [m.screen_w, m.screen_h],
                0.0,
                colour,
                Blend::Alpha,
            );
        }

        // 0.5 Storyboard below-layers (Background/Fail/Pass composite,
        // `--storyboard`): over the background image, under everything
        // else. lazer `DimmableStoryboard` dims the storyboard with the
        // SAME DimLevel as the background — as a gray colour tint
        // (rgb × (1-dim), alpha unchanged), not an alpha fade.
        if self.storyboard.is_some() {
            // 暗度已在精灵绘制时逐实例预乘进槽位(见 StoryboardLayer::set_dim)。
            // 槽位是预乘结�?加色精灵只加 RGB、不�?alpha,必须按预�?over
            // 贴回,光才会叠在背景上并跟着背景亮度走。
            self.blit_storyboard(assets.atlas, list, crate::draw::Region::Storyboard);
        }

        // LetterboxOverlay: underlay, above the storyboard, below hit objects.
        // Top and bottom bars are each 12.5% of the screen. FadeInFromZero /
        // FadeOut are linear over BREAK_FADE_DURATION (325ms); the fade-out
        // starts at breakEnd - 325. Breaks shorter than 650ms have no effect.
        if self.letterbox_in_breaks {
            let alpha = letterbox_alpha(&game.breaks, t);
            if alpha > 0.001 {
                let m = &self.mapper;
                let bar_h = m.screen_h * 0.125;
                let col = Colour::BLACK.opacity(alpha);
                list.quad_gradient(
                    &[[0.0, 0.0], [m.screen_w, 0.0], [m.screen_w, bar_h], [0.0, bar_h]],
                    [col; 4],
                    Blend::Alpha,
                );
                let y0 = m.screen_h - bar_h;
                list.quad_gradient(
                    &[[0.0, y0], [m.screen_w, y0], [m.screen_w, m.screen_h], [0.0, m.screen_h]],
                    [col; 4],
                    Blend::Alpha,
                );
            }
        }

        // 0.9 纯画面模�?只画背景 + storyboard(�?Overlay �?,跳过 gameplay�?
        if self.gameplay_hidden {
            if self.storyboard_fg {
                self.blit_storyboard(assets.atlas, list, crate::draw::Region::StoryboardForeground);
            }
            return;
        }

        // 0.94 No Scope cursor & smoke opacity (`OsuModNoScope.cs` + `ModNoScope.cs`).
        if self.no_scope {
            let combo = crate::game::combo_at(game, t);
            let combo_alpha = if self.no_scope_hidden_combo <= 0 {
                0.0
            } else {
                (1.0 - combo as f32 / self.no_scope_hidden_combo as f32).max(0.0002)
            };
            let in_break = game.breaks.iter().any(|&(s, e)| (e - s) >= 650.0 && t >= s && t <= e);
            let in_spinner = game
                .objects
                .iter()
                .any(|o| o.kind == ObjKind::Spinner && t >= o.start_time - 100.0 && t <= o.end_time);
            let target = if in_break || in_spinner { 1.0 } else { combo_alpha };
            if !self.ns_init {
                self.ns_alpha = target;
                self.ns_init = true;
            } else {
                let wall_dt = (dt / rate.max(1e-6)).max(0.0);
                let frac = (wall_dt / 100.0).clamp(0.0, 1.0) as f32;
                self.ns_alpha += (target - self.ns_alpha) * frac;
            }
        } else {
            self.ns_alpha = 1.0;
            self.ns_init = false;
        }

        // 0.95 Smoke (`OsuPlayfield.cs:67` -> `SmokeContainer`, behind spinners/objects).
        if self.ns_alpha > 0.001 {
            let saved = list.global_alpha;
            list.global_alpha *= self.ns_alpha;
            self.draw_smoke(game, assets, list, t);
            list.global_alpha = saved;
        }

        // 1. Spinners.
        for i in 0..game.objects.len() {
            if game.objects[i].kind == ObjKind::Spinner {
                self.draw_spinner(game, assets, list, i, t, dt, snap);
            }
        }

        // 2. Follow points.
        if self.follow_points {
            draw_follow_points(self.legacy.as_ref(), game, &self.mapper, list, assets.atlas, t);
        }

        // 3. Judgement explosions & below-object legacy judgements (`OsuPlayfield.judgementLayer`).
        if self.legacy.is_none() {
            for ev in &game.events {
                if matches!(ev.result, osu_replay_judge::score::HitResult::Great | osu_replay_judge::score::HitResult::Perfect) {
                    continue;
                }
                draw_judgement_explosion(list, &self.mapper, ev, t);
            }
        } else {
            // `LegacyJudgementPieceNew`: particle explosion + main sprite sit BELOW hit objects;
            // only `temporaryOldStyle` proxies above hit objects in Step 5.
            for ev in &game.events {
                draw_judgement_text(self.legacy.as_ref(), assets, list, &self.mapper, ev, t, JudgementPass::BelowObjects);
            }
        }

        // 4. Hit objects, reverse start-time order (earlier on top).
        let kiai_alpha = if !self.kiai_flash {
            0.0
        } else if self.legacy.as_ref().is_some_and(|l| l.hitcircle.is_some()) {
            kiai_flash_alpha(&game.timing_points, &game.kiai_points, t)
        } else {
            argon_kiai_flash_alpha(&game.timing_points, &game.kiai_points, t)
        };
        for idx in (0..game.objects.len()).rev() {
            match game.objects[idx].kind {
                ObjKind::Circle => self.draw_circle(assets, list, &game.objects[idx], t, kiai_alpha),
                ObjKind::Slider => {
                    self.draw_slider(assets, list, &game.objects[idx], t, dt, kiai_alpha);
                }
                ObjKind::Spinner => {}
            }
        }

        // 5. Judgement text & above-object temporary flash (`OsuPlayfield.judgementAboveHitObjectLayer`).
        for ev in &game.events {
            draw_judgement_text(self.legacy.as_ref(), assets, list, &self.mapper, ev, t, JudgementPass::AboveObjects);
        }

        // 6. Approach circles, reverse start-time order (earlier on top, matching hit circles).
        static NO_APPROACH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*NO_APPROACH.get_or_init(|| std::env::var("NO_APPROACH").is_ok()) {
            for idx in (0..game.objects.len()).rev() {
                let obj = &game.objects[idx];
                // Spinners have no approach circle in lazer: neither
                // `DrawableSpinner` nor any Argon spinner component defines
                // one (only legacy skins draw `spinner-approachcircle`).
                if obj.kind == ObjKind::Spinner {
                    continue;
                }
                // HD hides approach circles everywhere except the first
                // adjustable object (`IncreaseFirstObjectVisibility`,
                // default on; spinners never qualify as the first object).
                if self.hidden && obj.index != game.hd_first_object {
                    continue;
                }
                draw_approach_circle(self.legacy.as_ref(), assets, list, &self.mapper, obj, t, self.hidden, shake_dx(obj, t));
            }
        }

        // 6.5 Flashlight overlay (`OsuModFlashlight`: covers playfield +
        //     underlays while staying beneath HUD and cursor proxies).
        //     Runs on `FrameStabilityContainer` (beatmap clock `fl_dt`, NOT wall clock),
        //     so DT/HT scales follow-delay and size-transition rate naturally,
        //     and paused/duplicate frames (`t <= last_t`) do not advance FL state.
        if self.flashlight {
            let fl_dt = if self.last_t.is_finite() {
                (t - self.last_t).max(0.0)
            } else {
                0.0
            };
            self.update_and_draw_flashlight(game, snap, list, t, fl_dt);
        } else {
            self.fl_initialized = false;
        }

        // 6.6 Blinds overlay (`OsuModBlinds`: HP-driven left/right shutters
        //     underneath HUD and cursor, mutually exclusive with FL).
        if self.blinds && !self.flashlight {
            self.update_and_draw_blinds(game, assets, list, t);
        } else {
            self.blinds_easing_init = false;
            self.blinds_anim = None;
        }

        // 7. Overlay storyboard, then HUD, then the cursor.
        // `Player.createOverlayComponents`: Overlay proxy, HUDOverlay,
        // cursor proxy. Foreground stays in the underlay slot.
        if self.storyboard_fg {
            self.blit_storyboard(assets.atlas, list, crate::draw::Region::StoryboardForeground);
        }

        // 8. HUD.结算阶段隐藏(不随 gameplay 淡出):分数/血条等留在
        // 屏幕上会和结算页互相打架,进结算即消失。
        if !is_results {
            self.hud.draw(game, assets, list, &self.mapper, t);
            let break_dt = if self.last_t.is_finite() {
                (t - self.last_t).abs()
            } else {
                0.0
            };
            self.draw_break_overlay(game, assets, list, t, break_dt);
        }

        if self.show_cursor && self.ns_alpha > 0.001 {
            let saved = list.global_alpha;
            list.global_alpha *= self.ns_alpha;
            let cursor_tint = cursor_flash_tint_at(&game.blocked_presses, t);
            if self.show_cursor_trail {
                self.draw_trail(list, assets, t, rate, cursor_tint);
            }
            if self.show_cursor_ripples {
                self.draw_ripples(game, list, assets, t, cursor_tint);
            }
            draw_cursor(self.legacy.as_ref(), assets, list, cursor_screen, self.cursor_expand as f32, self.cursor_size, self.mapper.virt, t, rate, cursor_tint);
            list.global_alpha = saved;
        }
        }

        // 9. Results screen: fades in once the gameplay has fully faded
        // out (sequential, not a cross-fade). The backdrop is the beatmap
        // image at full opacity; only the panel fades over it.
        list.global_alpha = prev_alpha;
        let results_view = crate::results::ResultsView {
            game,
            classic_score: self.hud.is_classic_score(),
            has_bg: self.has_bg,
            has_avatar: self.has_avatar,
        };
        if is_results && gameplay_alpha <= 0.001 {
            crate::results::draw_backdrop(self.results_style, &results_view, assets, &self.mapper, list);
        }
        if results_alpha > 0.0 {
            list.global_alpha = results_alpha;
            if self.results_style == crate::results::ResultsStyle::Stable {
                crate::results::draw_stable(&results_view, assets, &self.mapper, list);
            } else {
                crate::results::draw(&results_view, assets, &self.mapper, list);
            }
            list.global_alpha = prev_alpha;
        }

        self.last_t = t;
    }

    /// Fade length and part spacing for the active trail.
    /// Legacy: `FadeDuration` 500 (continuous) / 150 (disjoint), interval
    /// `DisplayWidth * CursorScale / 2.5 * IntervalMultiplier`.
    /// Argon glow: 300ms, exponent 4 (the constants below).
    fn trail_metrics(&self) -> (f64, f32, bool) {
        if let Some(lg) = &self.legacy
            && let Some(tex) = lg.cursortrail
        {
            let mult = 1.0 / self.cursor_size.max(1.0);
            let spacing = tex.display_width() * self.mapper.virt * self.cursor_size / 2.5 * mult;
            let fade = if lg.disjoint_trail { 150.0 } else { 500.0 };
            return (fade, spacing.max(1.0), lg.disjoint_trail);
        }
        (
            TRAIL_DURATION,
            (ARGON_TRAIL_SPACING_UNITS * self.mapper.pf * self.cursor_size).max(1.0),
            false,
        )
    }

    fn update_trail(&mut self, cursor: [f32; 2], t: f64, rate: f64) {
        // 时间不连�?实时预览�?seek 跳变,含回退):拖尾是光标运动的
        // 时间连续性产�?跳变时旧轨迹整体作废且不做插值。否则回退�?
        // 旧点年龄为负、永�?retire �?draw �?clamp 成全�?前进大跳
        // 会在相距很远的两位置间插出一条贯穿屏幕的长尾,越拖越多。
        // `CursorTrail.cs:87`: `Clock = new FramedClock()` (real wall-clock
        // time, 1.0x), so scale real-ms durations by `rate` against map time `t`.
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        let (fade_real, spacing, disjoint) = self.trail_metrics();
        let fade = fade_real * rate;
        let part_scale = self.cursor_expand as f32;
        let part_rot = |time: f64| -> f32 {
            if let Some(lg) = &self.legacy
                && lg.cursor_trail_rotate
                && lg.cursor_rotate
            {
                let rt = time.rem_euclid(LEGACY_CURSOR_REVOLUTION);
                (rt / LEGACY_CURSOR_REVOLUTION * 360.0) as f32
            } else {
                0.0
            }
        };
        let jumped = self
            .trail
            .last()
            .map_or(true, |p| (t - p.time).abs() > fade);
        if jumped {
            self.trail.clear();
        }
        if disjoint {
            // `LegacyCursorTrail`: no path interpolation. A new part every
            // 1000/60 real ms (`1000/60 * rate` map ms) at the current cursor.
            let step = (1000.0 / 60.0) * rate;
            let due = self.trail.last().map_or(true, |p| t - p.time >= step);
            if due {
                self.trail.push(TrailPart {
                    pos: cursor,
                    time: t,
                    scale: part_scale,
                    rotation: part_rot(t),
                });
            }
        } else if let Some(last) = self.trail.last().copied() {
            let dx = cursor[0] - last.pos[0];
            let dy = cursor[1] - last.pos[1];
            let dist = (dx * dx + dy * dy).sqrt();
            // Emit parts spaced by `spacing` along the segment, stopping short
            // of stacking directly onto the cursor (`f < 1.0`).
            if dist > spacing {
                let steps = ((dist / spacing).floor() as usize).min(600);
                let dt = (t - last.time).max(0.0);
                for s in 1..=steps {
                    let f = (s as f32 * spacing) / dist;
                    if f >= 1.0 {
                        break;
                    }
                    let pt = last.time + dt * f as f64;
                    self.trail.push(TrailPart {
                        pos: [last.pos[0] + dx * f, last.pos[1] + dy * f],
                        // Time is spread along the segment. Stamping every
                        // point with `t` makes the whole streak one age,
                        // so the fade looks flat.
                        time: pt,
                        scale: part_scale,
                        rotation: part_rot(pt),
                    });
                }
            }
        } else {
            self.trail.push(TrailPart {
                pos: cursor,
                time: t,
                scale: part_scale,
                rotation: part_rot(t),
            });
        }
        self.trail.retain(|p| (t - p.time).abs() < fade);
    }

    fn draw_trail(&mut self, list: &mut DrawList, assets: &Assets, t: f64, rate: f64, tint: Colour) {
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        // Legacy trail (`LegacyCursorTrail`): sprite trail; disjoint skins
        // (no cursormiddle) drop one part every 1000/60 real ms with a 150ms
        // real-time linear fade, continuous skins interpolate along the
        // movement with an additive 500ms real-time fade.
        if let Some(lg) = &self.legacy
            && let Some(tex) = lg.cursortrail
        {
            // `sh_CursorTrail.vs`: alpha *= pow(clamp(partTime - clock, 0, 1), exponent).
            // Legacy exponent is 1 (linear). The clock is age / FadeDuration.
            let fade_duration = (if lg.disjoint_trail { 150.0 } else { 500.0 }) * rate;
            for p in &self.trail {
                let age = (t - p.time).clamp(0.0, fade_duration) / fade_duration;
                let alpha = 1.0 - age as f32;
                if alpha <= 0.004 {
                    continue;
                }
                // `Texture.ScaleAdjust *= STABLE_MAGIC_SCALE_FACTOR` on
                // load: like the cursor, the 1.6 cancels against the
                // playfield scale, so the sprite shows at its display
                // size in WINDOW units. `LegacyCursorTrail` only applies
                // `CursorCentre: 0` top-left origin when `DisjointTrail` is true;
                // each part keeps its birth `NewPartScale` (`p.scale`) and
                // optional `CursorTrailRotate` (`p.rotation`).
                let w = tex.display_width() * self.mapper.virt * self.cursor_size * p.scale;
                let h = tex.display_height() * self.mapper.virt * self.cursor_size * p.scale;
                let at = if !lg.disjoint_trail || lg.cursor_centre {
                    p.pos
                } else {
                    [p.pos[0] + w * 0.5, p.pos[1] + h * 0.5]
                };
                // `sh_CursorTrail.vs` fades only the vertex alpha
                // (`pow(1 - age, FadeExponent)`; legacy exponent is 1).
                // The texture shader then does `v_Colour * texel`, and
                // Additive's SrcAlpha multiplies RGB by that alpha once.
                // Disjoint trails use Mixture instead of Additive.
                list.image(
                    assets.atlas,
                    tex.region,
                    at,
                    [w, h],
                    p.rotation,
                    tint.opacity(alpha),
                    if lg.disjoint_trail { Blend::Alpha } else { Blend::Additive },
                );
            }
            return;
        }

        let fade_duration = TRAIL_DURATION * rate;
        for p in &self.trail {
            let age = (t - p.time).clamp(0.0, fade_duration) / fade_duration;
            let alpha = (1.0 - age as f32).powf(TRAIL_FADE_EXPONENT) * TRAIL_ALPHA;
            if alpha > 0.004 {
                // `CursorTrail.cs`: each part stores its birth `NewPartScale`
                // (`p.scale`) rather than resizing with the live cursor scale.
                let radius = ARGON_TRAIL_UNITS * 0.5 * self.mapper.pf * p.scale * self.cursor_size;
                list.glow(p.pos, radius, tint.opacity(alpha));
            }
        }
    }

    /// `CursorRipple` + `DefaultCursorRipple`: 700ms scale 0.1→1 Out and
    /// fade 1→0. A skin `cursor-ripple` sprite replaces the 128-unit ring
    /// (`OsuLegacySkinTransformer`); the stable 50% scale / 20% opacity
    /// hack stays commented out upstream, so it is not applied here.
    fn draw_ripples(&self, game: &GameData, list: &mut DrawList, assets: &Assets, t: f64, tint: Colour) {
        // `CursorRippleVisualiser.OnPressed`: fires on every `OsuAction` press
        // (`LeftButton`, `RightButton`, `Smoke`) at the exact replay timestamp,
        // except `LeftButton`/`RightButton` presses blocked by `InputBlockingMod`.
        for (k, transitions) in game.key_transitions.iter().enumerate() {
            let action = match k {
                0 => Some(osu_replay_judge::engine::Action::Left),
                1 => Some(osu_replay_judge::engine::Action::Right),
                _ => None,
            };
            let end = transitions.partition_point(|e| e.time <= t);
            let start = transitions[..end].partition_point(|e| e.time <= t - 700.0);
            for ev_idx in start..end {
                let ev = &transitions[ev_idx];
                if !ev.pressed {
                    continue;
                }
                if action.is_some_and(|a| is_ripple_blocked(transitions, ev_idx, &game.blocked_presses, a)) {
                    continue;
                }
                let age = t - ev.time;
                if age < 0.0 || age >= 700.0 {
                    continue;
                }
                let grow = value_at(t, ev.time, ev.time + 700.0, 0.1, 1.0, Easing::Out) as f32;
                let fade = value_at(t, ev.time, ev.time + 700.0, 1.0, 0.0, Easing::Linear) as f32;
                if fade <= 0.004 {
                    continue;
                }
                let pos = self.mapper.pf(ev.position);
                if let Some(tex) = self.legacy.as_ref().and_then(|l| l.cursor_ripple) {
                    let w = tex.display_width() * self.mapper.virt * self.cursor_size * grow;
                    let h = tex.display_height() * self.mapper.virt * self.cursor_size * grow;
                    list.image(
                        assets.atlas,
                        tex.region,
                        pos,
                        [w, h],
                        0.0,
                        tint.opacity(fade),
                        Blend::Additive,
                    );
                } else {
                    // RingPiece(3) inside a 128 box, alpha 0.1, additive.
                    let radius = 64.0 * self.cursor_size * grow * self.mapper.pf;
                    let thickness = 3.0 * self.cursor_size * grow * self.mapper.pf;
                    let col = tint.opacity(0.1 * fade);
                    list.ring(pos, radius, thickness, col, col, Blend::Additive);
                }
            }
        }
    }

    fn draw_break_overlay(
        &mut self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        t: f64,
        dt: f64,
    ) {
        let state = break_overlay_state_at(&game.breaks, t);
        let bar_target = state.map(|s| s.bar_target).unwrap_or(0.0);
        if !self.break_bar_initialized {
            self.break_bar_width = bar_target;
            self.break_bar_initialized = true;
        } else {
            self.break_bar_width = damp_half(self.break_bar_width, bar_target, 40.0, dt.abs());
        }

        if !self.break_overlay || !self.hud.visible {
            return;
        }
        let Some(st) = state else { return };
        if st.fade_alpha <= 0.001 {
            return;
        }

        let m = &self.mapper;
        let v = m.virt;
        let cx = m.screen_w * 0.5;
        let cy = m.screen_h * 0.5;
        let alpha = st.fade_alpha;

        // 1. Center shadow backdrop (`BreakOverlay.cs:58-71`).
        list.edge_shadow_rrect(
            [cx, cy],
            [40.0 * v, 2.0 * v],
            2.0 * v,
            260.0 * v,
            0.0,
            Colour::rgb(0.2, 0.2, 0.2).opacity(0.8 * alpha),
        );

        // 2. Center remaining time pill (`BreakOverlay.cs:82-97, 137-138`).
        let bar_w = st.adjust_box_frac * m.screen_w * (self.break_bar_width as f32).clamp(0.0, 1.0);
        let bar_h = (8.0 * v).min(bar_w);
        if bar_w > 0.5 {
            let col = Colour::WHITE.opacity(alpha);
            if bar_w <= bar_h {
                list.disc([cx, cy], bar_w * 0.5, col, col, Blend::Alpha);
            } else {
                let r = bar_h * 0.5;
                list.capsule([cx - bar_w * 0.5 + r, cy], [cx + bar_w * 0.5 - r, cy], r, col, Blend::Alpha);
            }
        }

        // 3. Countdown seconds (`RemainingTimeCounter`: `OsuFont.Numeric` size 33).
        let count_text = st.countdown_secs.to_string();
        let count_size = 33.0 * v;
        let (_cw, ctop, cbot) = crate::draw::ttf_measure(assets.venera, &count_text, count_size, 0.0);
        let count_cy = cy - BREAK_VERTICAL_MARGIN * v - (cbot - ctop) * 0.5;
        draw_ttf_text(
            list,
            assets.atlas,
            assets.venera,
            false,
            &count_text,
            [cx + st.counter_x * v, count_cy],
            count_size,
            Colour::WHITE.opacity(alpha),
            0.0,
            Blend::Alpha,
        );

        // 4. `BreakInfo` (`CURRENT PROGRESS`, `Accuracy`, `Grade`).
        let mut accuracy = 1.0f64;
        let mut counts = [0u32; 4];
        for ev in &game.score_events {
            if ev.time > t {
                break;
            }
            accuracy = ev.accuracy;
            counts = ev.counts;
        }
        let silver = game.hidden || game.flashlight;
        let rank = if game.classic {
            crate::results::Rank::from_stable_score(
                counts[0] as i64,
                counts[1] as i64,
                counts[2] as i64,
                counts[3] as i64,
                silver,
            )
        } else {
            crate::results::Rank::from_score(accuracy, counts[3] as i64, silver)
        };

        let info_cx = cx + st.info_x * v;
        let mut cur_y = cy + BREAK_VERTICAL_MARGIN * v;

        let title_size = 15.0 * v;
        let (_tw, ttop, tbot) =
            crate::draw::ttf_measure(assets.bold, "CURRENT PROGRESS", title_size, 0.0);
        let title_h = (tbot - ttop).max(title_size * 0.75);
        draw_ttf_text(
            list,
            assets.atlas,
            assets.bold,
            true,
            "CURRENT PROGRESS",
            [info_cx, cur_y + title_h * 0.5],
            title_size,
            Colour::WHITE.opacity(alpha),
            0.0,
            Blend::Alpha,
        );
        cur_y += title_h + 5.0 * v;

        let row_size = 17.0 * v;
        let row_margin = 2.0 * v;
        let yellow = Colour::from_hex(0xFFCC22).opacity(alpha);
        let yellow_light = Colour::from_hex(0xFFDD55).opacity(alpha);
        let rows = [
            ("Accuracy", format_break_accuracy(accuracy)),
            ("Grade", rank.description().to_string()),
        ];
        for (label, val) in &rows {
            let (lw, ltop, lbot) = crate::draw::ttf_measure(assets.regular, label, row_size, 0.0);
            let (vw, vtop, vbot) = crate::draw::ttf_measure(assets.bold, val, row_size, 0.0);
            let row_h = (lbot - ltop).max(vbot - vtop).max(row_size);
            let row_cy = cur_y + row_h * 0.5;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.regular,
                false,
                label,
                [info_cx - row_margin - lw * 0.5, row_cy],
                row_size,
                yellow,
                0.0,
                Blend::Alpha,
            );
            draw_ttf_text(
                list,
                assets.atlas,
                assets.bold,
                true,
                val,
                [info_cx + row_margin + vw * 0.5, row_cy],
                row_size,
                yellow_light,
                0.0,
                Blend::Alpha,
            );
            cur_y += row_h + 2.0 * v;
        }

        // 5. `BreakArrows` (`GlowIcon` inner + `BlurredIcon` outer, `BlueLighter = #DDFFFF`).
        let g_size = BREAK_GLOW_ICON_SIZE * v;
        let g_left_x = cx - st.glow_arrow_x * m.screen_w - g_size * 0.5;
        let g_right_x = cx + st.glow_arrow_x * m.screen_w + g_size * 0.5;
        for (px, rot) in [(g_left_x, 0.0f32), (g_right_x, 180.0f32)] {
            list.image(
                assets.atlas,
                crate::draw::Region::BreakArrowGlow,
                [px, cy],
                [120.0 * v, 120.0 * v],
                rot,
                Colour::WHITE.opacity(alpha),
                Blend::Alpha,
            );
        }

        let b_size = BREAK_BLUR_ICON_SIZE * v;
        let b_left_x = cx - st.blur_arrow_x * m.screen_w - b_size * 0.5;
        let b_right_x = cx + st.blur_arrow_x * m.screen_w + b_size * 0.5;
        for (px, rot) in [(b_left_x, 0.0f32), (b_right_x, 180.0f32)] {
            list.image(
                assets.atlas,
                crate::draw::Region::BreakArrowBlur,
                [px, cy],
                [256.0 * v, 256.0 * v],
                rot,
                Colour::WHITE.opacity(0.7 * alpha),
                Blend::Additive,
            );
        }
    }

    fn draw_smoke(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, t: f64) {
        if game.smoke_strokes.is_empty() {
            return;
        }

        let (region, display_w, display_h) = match self.legacy.as_ref().and_then(|l| l.cursor_smoke) {
            Some(tex) => (tex.region, tex.display_width(), tex.display_height()),
            None => (
                crate::draw::Region::CursorSmoke,
                DEFAULT_SMOKE_DISPLAY_SIZE,
                DEFAULT_SMOKE_DISPLAY_SIZE,
            ),
        };
        let width = (display_w * SMOKE_SIZE_FACTOR).max(0.5);
        let height = (display_h * SMOKE_SIZE_FACTOR).max(0.5);
        let source_ptr = game.smoke_strokes.as_ptr() as usize;
        let source_len = game.smoke_strokes.len();

        let needs_rebuild = match self.smoke_cache.as_ref() {
            Some(c) => {
                c.source_ptr != source_ptr
                    || c.source_len != source_len
                    || c.region != region
                    || (c.width - width).abs() > 1e-6
                    || (c.height - height).abs() > 1e-6
            }
            None => true,
        };
        if needs_rebuild {
            self.smoke_cache = Some(SmokeCache {
                source_ptr,
                source_len,
                region,
                width,
                height,
                segments: build_smoke_segments(&game.smoke_strokes, width),
            });
        }

        let Some(cache) = self.smoke_cache.as_ref() else {
            return;
        };
        for seg in &cache.segments {
            if t < seg.start_time || t >= seg.lifetime_end || seg.points.is_empty() {
                continue;
            }
            let first_visible_point_time = if seg.end_time.is_finite() && t >= seg.end_time {
                let trunc = SMOKE_INITIAL_FADE_OUT_DURATION
                    .min((seg.end_time - seg.start_time).max(0.0));
                seg.end_time - trunc
            } else {
                t - SMOKE_INITIAL_FADE_OUT_DURATION
            };
            let first_idx = seg.points.partition_point(|p| p.time < first_visible_point_time);
            let end_idx = seg.points.partition_point(|p| p.time <= t);

            for pt in &seg.points[first_idx..end_idx] {
                let alpha = smoke_point_alpha(seg.start_time, seg.end_time, pt.time, t);
                if alpha <= 0.001 {
                    continue;
                }
                let scale = smoke_point_scale(pt.time, t);
                if scale <= 0.0 {
                    continue;
                }
                let angle = smoke_point_angle(pt.angle, pt.rotation_delta, pt.time, t);
                let center = self.mapper.pf(pt.pos);
                let w_px = 2.0 * cache.width * scale * self.mapper.pf;
                let h_px = 2.0 * cache.height * scale * self.mapper.pf;
                let rot_deg = (angle - std::f32::consts::FRAC_PI_2).to_degrees();
                list.image(
                    assets.atlas,
                    cache.region,
                    center,
                    [w_px, h_px],
                    rot_deg,
                    Colour::WHITE.opacity(alpha),
                    Blend::Additive,
                );
            }
        }
    }

    fn update_and_draw_blinds(&mut self, game: &GameData, assets: &Assets, list: &mut DrawList, t: f64) {
        let hp = crate::game::health_at(game, t).clamp(0.0, 1.0);
        if !self.blinds_easing_init {
            self.blinds_easing = hp;
            self.blinds_last_hp = hp;
            self.blinds_anim = None;
            self.blinds_easing_init = true;
        } else {
            if let Some((t0, from, to)) = self.blinds_anim {
                self.blinds_easing = value_at(t, t0, t0 + 200.0, from, to, Easing::OutQuint);
                if t >= t0 + 200.0 {
                    self.blinds_anim = None;
                }
            }
            if (hp - self.blinds_last_hp).abs() > 1e-4 {
                self.blinds_anim = Some((t, self.blinds_easing, hp));
                self.blinds_last_hp = hp;
            }
        }
        let m = &self.mapper;
        let start_pf = m.pf([0.0, 0.0])[0];
        let end_pf = m.pf([512.0, 0.0])[0];
        let raw_w = end_pf - start_pf;
        let start = start_pf - raw_w * 0.05; // leniency = 0.1
        let end = end_pf + raw_w * 0.05;
        let gap = (self.blinds_easing.clamp(0.0, 1.0) * blinds_break_multiplier(game, t)) as f32;
        let adj = 0.6 * gap * gap + 0.4 * gap;
        let width = (end - start) * 0.5 * adj;

        let lw = (start + width).max(0.0);
        let rw = (m.screen_w - (end - width)).max(0.0);
        if lw > 0.0 {
            list.rounded_rect([lw * 0.5, m.screen_h * 0.5], [lw, m.screen_h], 0.0, Colour::BLACK, Colour::BLACK, Blend::Alpha);
        }
        if rw > 0.0 {
            list.rounded_rect([m.screen_w - rw * 0.5, m.screen_h * 0.5], [rw, m.screen_h], 0.0, Colour::BLACK, Colour::BLACK, Blend::Alpha);
        }

        // `OsuModBlinds.cs:121-128, 165-168`: 1310x2048 virtual-space panel sprites
        // (stored downscaled 4x in atlas, drawn at full 1310x2048 * virt).
        let pw = 1310.0 * m.virt;
        let ph = 2048.0 * m.virt;
        let py = ph * 0.5;
        let gray = Colour::from_hex(0x808080);
        list.image(assets.atlas, crate::draw::Region::BlindsPanel, [start - pw * 0.5, py], [pw, ph], 0.0, gray, Blend::Alpha);
        list.image(assets.atlas, crate::draw::Region::BlindsPanel, [start + width - pw * 0.5, py], [pw, ph], 0.0, Colour::WHITE, Blend::Alpha);
        list.image(assets.atlas, crate::draw::Region::BlindsPanel, [end + pw * 0.5, py], [pw, ph], 0.0, gray, Blend::Alpha);
        list.image(assets.atlas, crate::draw::Region::BlindsPanel, [end - width + pw * 0.5, py], [pw, ph], 0.0, Colour::WHITE, Blend::Alpha);
    }

    fn update_and_draw_flashlight(
        &mut self,
        game: &GameData,
        snap: &crate::game::FrameSnap,
        list: &mut DrawList,
        t: f64,
        fl_dt: f64,
    ) {
        const FL_DEFAULT_SIZE: f32 = 125.0;
        const FL_SMOOTHNESS: f32 = 1.4;
        const FL_BREAK_SCALE: f32 = 2.5;
        const FL_SLIDER_DIM: f32 = 0.8;
        const FL_SCALE_SPEED_PER_MS: f32 = 1.875 / 1000.0;

        let gameplay_start = game
            .objects
            .first()
            .map(|o| o.start_time - o.preempt.max(2000.0));
        let completed_at = if !game.objects.is_empty()
            && game.objects.iter().all(|o| o.body_judged.is_some())
        {
            game.objects
                .iter()
                .filter_map(|o| o.body_judged.map(|(bt, _)| bt))
                .reduce(f64::max)
        } else {
            None
        };
        let is_break = fl_is_break_at(&game.breaks, gameplay_start, completed_at, t);
        let ev_n = game.score_events.partition_point(|e| e.time <= t);
        let combo = if ev_n > 0 { game.score_events[ev_n - 1].combo } else { 0 };
        let combo_scale = if combo >= 200 {
            0.625
        } else if combo >= 100 {
            0.8125
        } else {
            1.0
        };
        let target_size = FL_DEFAULT_SIZE
            * self.fl_size_multiplier
            * if is_break {
                FL_BREAK_SCALE
            } else if self.fl_combo_based_size {
                combo_scale
            } else {
                1.0
            };

        let dest = [snap.cursor.x, snap.cursor.y];
        if !self.fl_initialized {
            self.fl_pos_pf = dest;
            self.fl_size_pf = target_size;
            self.fl_initialized = true;
        } else if fl_dt > 0.0 {
            if self.fl_follow_delay <= 0.0 {
                self.fl_pos_pf = dest;
            } else {
                const MAX_FL_STEP_MS: f64 = 1000.0 / 60.0;
                let raw_matches_snap = !game.cursor_frames.is_empty() && {
                    let rc = crate::game::cursor_at(game, t);
                    (rc.x - dest[0]).abs() <= 1e-2 && (rc.y - dest[1]).abs() <= 1e-2
                };
                if fl_dt > MAX_FL_STEP_MS && raw_matches_snap {
                    // Sub-step curved raw replay paths on `FrameStabilityContainer`'s
                    // `<= 16.67ms` beatmap-clock bound so DT/low-FPS renders match lazer.
                    let steps = (fl_dt / MAX_FL_STEP_MS).ceil().min(64.0) as usize;
                    let sub_dt = fl_dt / steps as f64;
                    let f = Easing::Out
                        .apply((sub_dt.min(self.fl_follow_delay) / self.fl_follow_delay).clamp(0.0, 1.0))
                        as f32;
                    let t_start = t - fl_dt;
                    for s in 1..=steps {
                        let sub_t = if s == steps { t } else { t_start + sub_dt * s as f64 };
                        let p = crate::game::cursor_at(game, sub_t);
                        self.fl_pos_pf[0] += (p.x - self.fl_pos_pf[0]) * f;
                        self.fl_pos_pf[1] += (p.y - self.fl_pos_pf[1]) * f;
                    }
                } else {
                    let f = Easing::Out
                        .apply((fl_dt.min(self.fl_follow_delay) / self.fl_follow_delay).clamp(0.0, 1.0))
                        as f32;
                    self.fl_pos_pf[0] += (dest[0] - self.fl_pos_pf[0]) * f;
                    self.fl_pos_pf[1] += (dest[1] - self.fl_pos_pf[1]) * f;
                }
            }
            let max_step = FL_DEFAULT_SIZE * FL_SCALE_SPEED_PER_MS * fl_dt as f32;
            let delta = target_size - self.fl_size_pf;
            if delta.abs() <= max_step {
                self.fl_size_pf = target_size;
            } else {
                self.fl_size_pf += delta.signum() * max_step;
            }
        }

        let slider_tracking = fl_slider_dimming(game, snap, t);
        let dim = if slider_tracking { FL_SLIDER_DIM } else { 0.0 };
        let m = &self.mapper;
        list.flashlight(
            m.screen_w,
            m.screen_h,
            m.pf(self.fl_pos_pf),
            self.fl_size_pf * m.pf,
            FL_SMOOTHNESS,
            dim,
        );
    }

    // -------------------------------------------------------------------
    // Circles
    // -------------------------------------------------------------------

    fn is_traceable_hidden(&self, obj_index: usize) -> bool {
        self.traceable && obj_index != self.first_adjustable
    }

    fn draw_circle(&mut self, assets: &Assets, list: &mut DrawList, obj: &ObjView, t: f64, kiai_alpha: f32) {
        if self.is_traceable_hidden(obj.index) {
            return;
        }
        let appear = obj.start_time - obj.preempt;
        if t < appear {
            return;
        }

        let (judged, hit, ht) = match obj.body_judged {
            Some((time, result)) => (true, hit_result_ext::is_hit(result), time),
            None => (false, false, 0.0),
        };
        if judged && t > ht + 800.0 {
            // `DrawableHitCircle.UpdateHitStateTransforms`: Delay(800).FadeOut()
            // - the circle disappears instantly 800ms after its hit time.
            return;
        }

        // HD overrides the fade-in to 0.4 * preempt and fades the circle
        // out over the last stretch of the preempt (fully invisible 30% of
        // the preempt before the hit time); hit-state animations stack on
        // top as usual.
        let base_alpha = if self.hidden {
            value_at(t, appear, appear + hd_fade_in(obj), 0.0, 1.0, Easing::Linear)
        } else {
            value_at(t, appear, appear + obj.fade_in, 0.0, 1.0, Easing::Linear)
        };
        // Parent hit/miss transforms (`DrawableHitCircle.UpdateHitStateTransforms`):
        // - Hit with `HitAnimations == false`: parent runs `this.FadeOut(60, Out)`
        //   while the child piece (`ArgonMainCirclePiece` 640ms OutQuad or
        //   `LegacyMainCirclePiece` 240ms Linear + 1.4x scale) STILL runs inside it
        //   (except v2.0+ legacy numbers skip their 60ms fade and ride the parent).
        // - Hit with `HitAnimations == true`: parent stays at 1.0 until Delay(800),
        //   so only the child piece fade runs (Argon 640ms OutQuad, Legacy 240ms Linear).
        // - Miss: parent runs `this.FadeOut(100)` (Linear).
        let has_legacy_circle = self.legacy.as_ref().is_some_and(|l| l.hitcircle.is_some());
        let mut parent_alpha = base_alpha;
        if judged {
            if hit {
                if !self.hit_animations {
                    parent_alpha *= value_at(t, ht, ht + 60.0, 1.0, 0.0, Easing::Out);
                } else if has_legacy_circle && t >= ht + 240.0 {
                    return;
                } else if !has_legacy_circle && t >= ht + 640.0 {
                    return;
                }
            } else {
                parent_alpha *= value_at(t, ht, ht + 100.0, 1.0, 0.0, Easing::Linear);
            }
        }
        if self.hidden {
            parent_alpha *= hd_fade_out(obj.preempt, obj.start_time, hd_fade_in(obj), t);
        }
        if parent_alpha <= 0.003 {
            return;
        }

        let dim = hit_object_dim(obj.start_time, t);
        draw_circle_piece(
            self.legacy.as_ref(),
            assets,
            list,
            &self.mapper,
            obj,
            obj.colour,
            parent_alpha as f32,
            dim,
            obj.number,
            true,
            judged,
            hit,
            ht,
            t,
            self.hit_animations,
            shake_dx(obj, t),
            LegacyCircleLayers::All,
            kiai_alpha,
        );
    }

    // -------------------------------------------------------------------
    // Sliders
    // -------------------------------------------------------------------

    fn draw_slider(
        &mut self,
        assets: &Assets,
        list: &mut DrawList,
        obj: &ObjView,
        t: f64,
        dt: f64,
        kiai_alpha: f32,
    ) {
        let appear = obj.start_time - obj.preempt;
        if t < appear {
            return;
        }
        let (body_judged, body_hit, bt) = match obj.body_judged {
            Some((time, result)) => (true, hit_result_ext::is_hit(result), time),
            None => (false, false, 0.0),
        };
        if body_judged && t > bt + 400.0 {
            return;
        }

        let head = obj.head_judged.map(|(time, r)| (time, hit_result_ext::is_hit(r)));
        let head_hit = head.map(|(ht, hit)| hit && t >= ht).unwrap_or(false);

        // Parent end fade (`DrawableSlider.UpdateHitStateTransforms`: 240ms
        // fade-out at `HitStateUpdateTime` applies to all slider children:
        // body, ticks, repeats, tail, head, ball, follow circle). `Slider`
        // uses `HitWindows.Empty`, so `HitStateUpdateTime == obj.end_time`
        // even when `bt` (`RawTime`) is later on a DT frame or late head hit,
        // and the 240ms fade runs in all states (Idle / Hit / Miss).
        // `DrawableSlider` itself snaps to alpha 1 at `appear`, while `Body`
        // fades in over `obj.fade_in`.
        let slider_hit_time = if body_judged { obj.end_time.min(bt) } else { obj.end_time };
        let slider_end_fade = value_at(t, slider_hit_time, slider_hit_time + 240.0, 1.0, 0.0, Easing::Linear);
        if slider_end_fade <= 0.003 {
            return;
        }
        let alpha = value_at(t, appear, appear + obj.fade_in, 0.0, 1.0, Easing::Linear) * slider_end_fade;
        let dim = hit_object_dim(obj.start_time, t);

        let m = &self.mapper;
        let s = obj.scale * m.pf;
        // Note-lock shake. A rejected head press calls
        // `DrawableSliderHead.Shake`, which shakes two containers:
        // the head's own (`DrawableHitCircle.shakeContainer`, inside the
        // CS-scaled container) and the parent slider's
        // (`DrawableSlider.shakeContainer`, unscaled, holding the body,
        // ticks, repeats and tail). The ball and follow circle sit outside
        // both, so they do not move.
        let body_dx = slider_body_shake_dx(obj, t);
        let head_dx = shake_dx(obj, t);
        let tc = self.is_traceable_hidden(obj.index);

        // --- Follow circle animation state (stateless O(log M), zero alloc) --
        let has_legacy_fc = self.legacy.as_ref().is_some_and(|l| l.followcircle.is_some());
        let (follow_scale_now, follow_alpha_now, fc_scale_now, fc_alpha_now) = if has_legacy_fc {
            let (s, a) = legacy_follow_circle_at(obj, t);
            (1.0, 0.0, s, a)
        } else {
            let (s, a) = argon_follow_circle_at(obj, t);
            (s, a, 1.0, 0.0)
        };

        // --- Snaking range ---------------------------------------------------
        // `Slider.ProgressAt` = the ball's PATH progress (mirrored on odd
        // spans), which is what SnakingSliderBody uses - NOT the time
        // fraction.
        let completion = ((t - obj.start_time) / obj.duration.max(1e-9)).clamp(0.0, 1.0);
        let (p0, p1) = snaked_range(obj, t, head_hit, self.snaking_in, self.snaking_out);

        // --- Body -------------------------------------------------------------
        // `PlaySliderBody`: `PathRadius = OsuHitObject.OBJECT_RADIUS * scale`
        // for every skin (the `SliderPathRadius` legacy lookup only feeds
        // the vector slider ball). Argon narrows the visual body to its
        // OUTER_GRADIENT_SIZE design; legacy bodies are the full radius.
        let legacy = self.legacy.as_ref();
        let has_legacy_body = legacy.is_some_and(|l| l.hitcircle.is_some());
        let path_radius = if has_legacy_body {
            64.0 // OsuHitObject.OBJECT_RADIUS
        } else {
            OUTER_GRADIENT_SIZE / 2.0
        } * obj.scale;
        // Cached body path (built once in `GameData`): no per-frame
        // `sub_path` walk, no re-tessellation of the exact path. The slice is
        // two binary searches over the cached arc lengths.
        let body_capsules = obj.body_segments(p0, p1);
        if !body_capsules.is_empty() {
            // ArgonSliderBody: the whole path fades with the slider; the
            // BORDER colour is the plain accent while only the body accent
            // gets BodyAlpha (0.92 pro / 0.98 normal, applied to
            // AccentColour.Darken(4) = the accent at 20% - a dark TINT,
            // not black).
            // LegacySliderBody: border = `SliderBorder` ?? white, body =
            // `SliderTrackOverride` ?? accent with constant 0.7 track alpha
            // regardless of source colour (`Color4Extensions.Opacity` replaces
            // alpha), border band `(0.078125, 0.1875]` of the radius.
            let mut fade = alpha as f32;
            // HD slider body: a LONG fade spanning from the default fade-in
            // end to the slider end (`Easing.Out` = OutQuad) - the track
            // gradually vanishes while the ball/follow circle stay visible.
            if self.hidden {
                fade *= value_at(
                    t,
                    appear + obj.fade_in,
                    obj.end_time,
                    1.0,
                    0.0,
                    Easing::OutQuad,
                ) as f32;
            }
            if body_judged && body_hit && head_hit && self.snaking_out && t >= bt {
                fade *= value_at(t, slider_hit_time, slider_hit_time + 40.0, 1.0, 0.0, Easing::Linear) as f32;
            }
            if fade > 0.003 {
                let screen_segments: Vec<([f32; 2], [f32; 2])> = body_capsules
                    .iter()
                    .map(|(a, b)| {
                        (
                            m.pf([a[0] + body_dx, a[1]]),
                            m.pf([b[0] + body_dx, b[1]]),
                        )
                    })
                    .collect();
                let cap_r = path_radius * m.pf;
                let (cap_border, border_col, body_col, inner_col, shadow_alpha) =
                    match legacy.filter(|_| has_legacy_body) {
                        Some(lg) => {
                            if tc {
                                // `OsuModTraceable.cs:74-78`: transparent interior,
                                // combo-coloured border (preserving outer shadow rim).
                                (
                                    (LEGACY_SLIDER_BORDER_PORTION - LEGACY_SLIDER_SHADOW_PORTION) * cap_r,
                                    apply_dim(obj.colour, dim).opacity(fade),
                                    Colour::rgb(0.0, 0.0, 0.0).with_alpha(0.0),
                                    Some(Colour::rgb(0.0, 0.0, 0.0).with_alpha(0.0)),
                                    fade,
                                )
                            } else {
                                // `LegacyDrawableSliderPath.ColourAt`: from the edge
                                // inward - transparent-black rim over `[0, 0.078]`,
                                // the border colour over `(0.078, 0.1875]`, then the
                                // sRGB lerp `accent.Darken(0.1) -> lighten(accent,
                                // 0.5)` carrying the constant 0.7 track alpha.
                                let accent = lg
                                    .slider_track_colour
                                    .unwrap_or(obj.colour)
                                    .with_alpha(0.7 * fade);
                                (
                                    (LEGACY_SLIDER_BORDER_PORTION - LEGACY_SLIDER_SHADOW_PORTION) * cap_r,
                                    apply_dim(lg.slider_border_colour, dim).opacity(fade),
                                    apply_dim(accent.darken(0.1), dim),
                                    Some(apply_dim(accent.lighten(0.5), dim)),
                                    fade,
                                )
                            }
                        }
                        None => {
                            // Deliberate: built-in Argon is exclusively Argon Pro
                            // (`OsuArgonSkinTransformer.cs`: `BodyAlpha = 0.92f`;
                            // plain Argon's `0.98f` is deliberately omitted).
                            const ARGON_PRO_BODY_ALPHA: f32 = 0.92;
                            let body_alpha = if tc { 0.0 } else { fade * ARGON_PRO_BODY_ALPHA };
                            (
                                GRADIENT_THICKNESS * obj.scale * m.pf,
                                apply_dim(obj.colour, dim).with_alpha(fade),
                                apply_dim(obj.colour.darken(4.0), dim).with_alpha(body_alpha),
                                None,
                                0.0,
                            )
                        }
                    };
                // Layer anchor: in lazer the body is part of the DrawableSlider,
                // so an earlier slider's body covers later objects (and its own
                // head/ball draw over it). `push_body` also applies `global_alpha`.
                list.push_body(crate::draw::BodyDraw {
                    segments: screen_segments,
                    radius: cap_r,
                    border: cap_border,
                    body: body_col,
                    border_colour: border_col,
                    inner_colour: inner_col,
                    shadow_alpha,
                });
            }
        }

        // --- Legacy SliderTailHitCircle (sliderendcircle / hitcircle) --------
        // `DrawableSlider.cs:110-116`: `tailContainer.CreateProxy()` is placed
        // right after `Body` and UNDER ticks & repeats ("legacy skins rely on
        // this"). `DrawableSliderTail` anchors at the tail endpoint, fades in
        // via `ApplyRepeatFadeIn`, rides the head's HD fade-out, and runs
        // `LegacyMainCirclePiece`'s 240ms 1.0 -> 1.4 Out hit-expand on Hit
        // (60ms Out when `!hit_animations`) or 100ms Linear fade on Miss.
        if !tc
            && let Some(lg) = legacy.filter(|l| l.hitcircle.is_some())
            && let Some((end_circle, end_overlay)) = lg.sliderendcircle.or(lg.hitcircle)
        {
            let span_duration = obj.duration / obj.span_count.max(1) as f64;
            let repeat_index = obj.span_count.saturating_sub(1);
            let tail_fade_time = slider_end_circle_fade_in(obj, repeat_index, span_duration, self.hidden);
            let (tail_appear, tail_fade_start) = if repeat_index == 0 {
                let delay = if self.snaking_in { obj.preempt / 3.0 } else { 0.0 };
                (appear, appear + delay)
            } else {
                let start = obj.end_time - 2.0 * span_duration;
                (start, start)
            };
            if t >= tail_appear {
                let tail_node = obj
                    .nested
                    .iter()
                    .find(|n| n.kind == NestedKind::Tail);
                let mut tail_alpha =
                    value_at(t, tail_fade_start, tail_fade_start + tail_fade_time, 0.0, 1.0, Easing::Linear)
                        * slider_end_fade;
                if self.hidden {
                    let head_fade_in = obj.preempt * HD_FADE_IN_MULTIPLIER;
                    tail_alpha *= hd_fade_out(obj.preempt, obj.start_time, head_fade_in, t);
                }
                let mut tail_scale = 1.0f32;
                if let Some(tn) = tail_node
                    && let Some((jt, r)) = tn.judged
                {
                    let tail_hit_t = tn.time.min(jt);
                    if t >= tail_hit_t {
                        if hit_result_ext::is_hit(r) {
                            // `DrawableSliderTail` adds `FadeOut(60, Out)` when `!hit_animations`;
                            // `LegacyMainCirclePiece` ALWAYS runs 240ms Linear fade + 1.4x Out scale.
                            if !self.hit_animations {
                                tail_alpha *= value_at(t, tail_hit_t, tail_hit_t + 60.0, 1.0, 0.0, Easing::Out);
                            }
                            tail_alpha *= value_at(t, tail_hit_t, tail_hit_t + 240.0, 1.0, 0.0, Easing::Linear);
                            tail_scale = value_at(t, tail_hit_t, tail_hit_t + 240.0, 1.0, 1.4, Easing::Out) as f32;
                        } else {
                            tail_alpha *= value_at(t, tail_hit_t, tail_hit_t + 100.0, 1.0, 0.0, Easing::Linear);
                        }
                    }
                }
                if tail_alpha > 0.003 {
                    let tail_screen = m.pf([obj.end_position[0] + body_dx, obj.end_position[1]]);
                    let classic_overlay = lg.sliderendcircle.is_none();
                    draw_legacy_unnumbered_circle(
                        assets,
                        list,
                        tail_screen,
                        s * tail_scale,
                        obj.colour,
                        tail_alpha as f32,
                        dim,
                        end_circle,
                        end_overlay,
                        classic_overlay,
                        kiai_alpha,
                    );
                }
            }
        }

        // --- Ticks ---------------------------------------------------------------
        for n in &obj.nested {
            if n.kind != NestedKind::Tick {
                continue;
            }
            draw_slider_tick(
                self.legacy.as_ref(),
                assets,
                list,
                m,
                obj,
                n.position,
                n.time,
                n.span_index,
                n.judged,
                t,
                self.hidden,
                body_dx,
                slider_end_fade,
            );
        }

        // --- Repeat arrows ---------------------------------------------------------
        // `DrawableSliderRepeat.UpdateSnakingPosition`: the arrow rides the
        // snaked body tip (end repeats at SnakedEnd, head repeats at
        // SnakedStart) and aims along the current curve; hit repeats freeze
        // on the spot, missed ones keep following the retracting body.
        // In lazer (`OsuLegacySkinTransformer.cs:206-210`, `LegacyReverseArrow.cs:80`,
        // `LegacySliderHeadHitCircle.cs:41`), `LegacyReverseArrow` is only used when
        // the skin provides `hitcircle` (as well as `reversearrow`), and proxies into
        // `DrawableSlider.OverlayElementContainer` (above the head circle body, below
        // the head's proxied `OverlayLayer`).
        let has_legacy_reversearrow = self
            .legacy
            .as_ref()
            .is_some_and(|l| l.hitcircle.is_some() && l.reversearrow.is_some());
        let mut deferred_legacy_arrows: Vec<([f32; 2], f64, Option<(f64, HitResult)>, f32, usize)> = Vec::new();
        {
            let span_duration = obj.duration / obj.span_count.max(1) as f64;
            let anim = &mut self.slider_anims[obj.index];
            let mut ri = 0usize;
            for n in &obj.nested {
                if n.kind != NestedKind::Repeat {
                    continue;
                }
                let at_end = n.path_progress >= 0.999;
                let frozen = matches!(n.judged, Some((jt, r)) if jt <= t && hit_result_ext::is_hit(r));
                let (pos, aim) = repeat_anchor(obj, p0, p1, at_end, frozen);
                let pos = [pos[0] + body_dx, pos[1]];
                let anim_start = if ri == 0 {
                    obj.start_time - obj.preempt
                } else {
                    n.time - 2.0 * span_duration
                };
                if anim.repeat_rots.len() <= ri {
                    anim.repeat_rots.resize(ri + 1, (false, 0.0));
                }
                let st = &mut anim.repeat_rots[ri];
                // `DrawableSliderRepeat.UpdateSnakingPosition`: `if (curve.Count < 2) return;`
                // Only latch/ease `Arrow.Rotation` when a valid curve exists (`aim.is_some()`),
                // so frame 0 (`p1 == 0`) never poisons `hasRotation` with `0°`.
                if t >= anim_start && !frozen
                    && let Some(aim) = aim
                {
                    let mut a = aim as f64;
                    // Unwrap the aim towards the current rotation before easing.
                    while (a - st.1 as f64).abs() > 180.0 {
                        a += if a < st.1 as f64 { 360.0 } else { -360.0 };
                    }
                    st.1 = if st.0 {
                        value_at(
                            dt.clamp(0.0, 100.0),
                            0.0,
                            50.0,
                            st.1 as f64,
                            a,
                            Easing::OutQuint,
                        ) as f32
                    } else {
                        a as f32
                    };
                    st.0 = true;
                }
                draw_repeat_arrow(
                    self.legacy.as_ref(),
                    assets,
                    list,
                    m,
                    obj,
                    pos,
                    n.time,
                    n.judged,
                    t,
                    st.1,
                    ri,
                    self.snaking_in,
                    self.hidden,
                    tc,
                    self.hit_animations,
                    slider_end_fade,
                    dim,
                    !has_legacy_reversearrow,
                    kiai_alpha,
                );
                if has_legacy_reversearrow {
                    deferred_legacy_arrows.push((pos, n.time, n.judged, st.1, ri));
                }
                ri += 1;
            }
        }

        // --- Head circle + OverlayElementContainer -------------------------------------
        let (h_judged, h_hit, h_time) = match head {
            Some((time, hit)) => (true, hit, time),
            None => (false, false, 0.0),
        };
        let has_legacy_head = legacy.is_some_and(|l| l.sliderstartcircle.is_some() || l.hitcircle.is_some());
        let head_parent_fade = if h_judged {
            if h_hit {
                if !self.hit_animations {
                    // `DrawableSliderHead : DrawableHitCircle`: parent runs 60ms Out
                    // while the child piece fade still runs inside it.
                    value_at(t, h_time, h_time + 60.0, 1.0, 0.0, Easing::Out)
                } else if (has_legacy_head && t >= h_time + 240.0)
                    || (!has_legacy_head && t >= h_time + 640.0)
                {
                    0.0
                } else {
                    1.0
                }
            } else {
                value_at(t, h_time, h_time + 100.0, 1.0, 0.0, Easing::Linear)
            }
        } else {
            1.0
        };
        // HD: the head circle is a nested non-slider - its own fade-in is
        // 0.4 * preempt (faster than the body's default) and it rides the
        // circle fade-out window anchored at the head, plus the parent
        // slider's 240ms end fade.
        let head_base = if self.hidden {
            let head_fade_in = obj.preempt * HD_FADE_IN_MULTIPLIER;
            value_at(t, appear, appear + head_fade_in, 0.0, 1.0, Easing::Linear)
                * hd_fade_out(obj.preempt, obj.start_time, head_fade_in, t)
                * slider_end_fade
        } else {
            alpha
        };
        let combined = head_base * head_parent_fade;
        let split_legacy_head = has_legacy_head && !deferred_legacy_arrows.is_empty();
        if !tc && combined > 0.003 {
            draw_circle_piece(
                self.legacy.as_ref(),
                assets,
                list,
                m,
                obj,
                obj.colour,
                combined as f32,
                dim,
                obj.number,
                false,
                h_judged,
                h_hit,
                h_time,
                t,
                self.hit_animations,
                head_dx,
                if split_legacy_head {
                    LegacyCircleLayers::BaseOnly
                } else {
                    LegacyCircleLayers::All
                },
                kiai_alpha,
            );
        }
        // `DrawableSlider.OverlayElementContainer`: `LegacyReverseArrow` proxies
        // sit above the slider head's circle body, while `LegacySliderHeadHitCircle`'s
        // proxied `OverlayLayer` (`Depth = float.MinValue`) sits on top of them.
        if has_legacy_reversearrow
            && let Some(lg) = self.legacy.as_ref()
            && let Some(tex) = lg.reversearrow
        {
            for (pos, time, judged, rot, ri) in deferred_legacy_arrows {
                draw_legacy_reverse_arrow_sprite(
                    lg,
                    tex,
                    assets,
                    list,
                    m,
                    obj,
                    pos,
                    time,
                    judged,
                    t,
                    rot,
                    ri,
                    self.snaking_in,
                    self.hidden,
                    slider_end_fade,
                    dim,
                );
            }
        }
        if !tc && combined > 0.003 && split_legacy_head {
            draw_circle_piece(
                self.legacy.as_ref(),
                assets,
                list,
                m,
                obj,
                obj.colour,
                combined as f32,
                dim,
                obj.number,
                false,
                h_judged,
                h_hit,
                h_time,
                t,
                self.hit_animations,
                head_dx,
                LegacyCircleLayers::OverlayOnly,
                kiai_alpha,
            );
        }

        // --- Ball + follow circle --------------------------------------------------------
        if t >= obj.start_time && t <= slider_hit_time + 240.0 {
            // Ball fade-in at the slider start: ArgonSliderBall does
            // FadeInFromZero(200, OutQuint); LegacySliderBall (and
            // DefaultSliderBall) use a bare `FadeIn()` - no duration,
            // INSTANT full alpha. At the end ArgonSliderBall intentionally
            // piles an EXTRA FadeOut(duration / 4 = 50ms, OutQuint) on top
            // of the whole slider's 240ms fade - the ball vanishes much
            // faster than the body ("intentionally pile on an extra
            // FadeOut to make it happen much faster").
            let has_legacy_ball = legacy.is_some_and(|l| l.sliderball.is_some());
            let mut ball_alpha = (if has_legacy_ball {
                1.0
            } else {
                value_at(t, obj.start_time, obj.start_time + 200.0, 0.0, 1.0, Easing::OutQuint)
            }) * slider_end_fade;
            if t >= slider_hit_time {
                if has_legacy_ball {
                    ball_alpha = 0.0;
                } else {
                    ball_alpha *= value_at(t, slider_hit_time, slider_hit_time + 50.0, 1.0, 0.0, Easing::OutQuint);
                }
            }
            let ball_pos_screen = m.pf(obj.slider_ball_at(completion));
            let ball_r = OUTER_GRADIENT_SIZE * 0.5 * obj.scale * m.pf;

            if let Some(lg) = legacy
                && let Some(fc) = &lg.followcircle
                && let Some(frame) = fc.frames.first().copied()
            {
                // LegacyFollowCircle: the sprite renders at half its
                // authored size inside the ball area (ctor `Scale *= 0.5`),
                // clamped to `MAX_FOLLOW_CIRCLE_AREA_SIZE` (384x384), and
                // rides the parent slider's end fade.
                let fc_a = (fc_alpha_now * slider_end_fade) as f32;
                if fc_a > 0.003 {
                    let frame = if fc.frames.len() > 1 {
                        fc.frame_at(t - obj.start_time)
                    } else {
                        frame
                    };
                    draw_legacy_sprite_clamped(
                        list,
                        assets.atlas,
                        frame,
                        ball_pos_screen,
                        s * 0.5 * fc_scale_now as f32,
                        0.0,
                        Colour::WHITE.opacity(fc_a),
                        Blend::Alpha,
                        384.0,
                    );
                }
            } else if follow_alpha_now * slider_end_fade > 0.003 {
                // Follow circle (under the ball): `ArgonFollowCircle` border 4
                // scales with `this.Scale` (`follow_scale_now`), additive,
                // modulated by parent slider's end fade. In osu-framework
                // (`sh_Masking.h`), the border band REPLACES `circleFill`
                // rather than adding on top of it, so clip the inner `0.3 * fa`
                // disc to `fr - border` to avoid a `1.3 * fa` additive double-fill
                // on the border ring.
                let fa = (follow_alpha_now * slider_end_fade) as f32;
                let fr = 64.0 * obj.scale * follow_scale_now as f32 * m.pf;
                let border = 4.0 * s * follow_scale_now as f32;
                let fcol_top = obj.colour;
                let fcol_bot = fcol_top.darken(0.5);
                let inner_r = (fr - border).max(0.0);
                if inner_r > 0.1 {
                    let inset = (border / (2.0 * fr.max(1e-6))).clamp(0.0, 0.5);
                    let fill_top = Colour::lerp(fcol_top, fcol_bot, inset).opacity(0.3 * fa);
                    let fill_bot = Colour::lerp(fcol_top, fcol_bot, 1.0 - inset).opacity(0.3 * fa);
                    list.disc(ball_pos_screen, inner_r, fill_top, fill_bot, Blend::Additive);
                }
                list.ring(
                    ball_pos_screen,
                    fr,
                    border,
                    fcol_top.opacity(fa),
                    fcol_bot.opacity(fa),
                    Blend::Additive,
                );
            }

            if ball_alpha > 0.003 {
                let rot = ball_rotation(obj, completion);
                if let Some(lg) = legacy && let Some(ball) = &lg.sliderball {
                    // LegacySliderBall: `sliderb` frame sequence advanced
                    // by the slider velocity (`frameDelay = max(0.15 /
                    // velocity * 60fps, 60fps)`), tinted with the combo
                    // colour when `AllowSliderBallTint`; the `sliderb-nd`
                    // (darkened 5,5,5) and `sliderb-spec` (additive) layers
                    // counter-rotate to stay axis-aligned. All layers clamp
                    // to `MAX_FOLLOW_CIRCLE_AREA_SIZE` (384x384).
                    let span_duration = obj.duration / obj.span_count.max(1) as f64;
                    let velocity = if span_duration > 0.0 { obj.slider_distance / span_duration } else { 0.0 };
                    let frame_delay = if velocity > 0.0 {
                        (0.15 / velocity * SIXTY_FRAME_TIME).max(SIXTY_FRAME_TIME)
                    } else {
                        SIXTY_FRAME_TIME
                    };
                    let playhead = ((t - obj.start_time).max(0.0) / frame_delay) as usize;
                    let frame = ball.frames[playhead % ball.frames.len()];
                    let tint = if lg.sliderball_tint {
                        obj.colour
                    } else {
                        lg.sliderball_colour
                    };
                    let draw_layer = |list: &mut DrawList, tex: SkinTexture, colour: Colour, rotation: f32, blend: Blend| {
                        draw_legacy_sprite_clamped(
                            list,
                            assets.atlas,
                            tex,
                            ball_pos_screen,
                            s,
                            rotation,
                            colour.opacity(ball_alpha as f32),
                            blend,
                            384.0,
                        );
                    };
                    // In lazer `LegacySliderBall` counter-rotates `sliderb-nd`
                    // and `sliderb-spec` by `-appliedRotation` relative to the
                    // `+rot` parent ball so they stay axis-aligned (0° in screen space).
                    if let Some(nd) = lg.sliderball_nd {
                        draw_layer(list, nd, Colour::rgba_bytes(5, 5, 5, 255), 0.0, Blend::Alpha);
                    }
                    draw_layer(list, frame, tint, rot, Blend::Alpha);
                    if let Some(spec) = lg.sliderball_spec {
                        draw_layer(list, spec, Colour::WHITE, 0.0, Blend::Additive);
                    }
                } else {
                    // ArgonSliderBall: circular container OUTER_GRADIENT_SIZE,
                    // white border of GRADIENT_THICKNESS, gradient fill
                    // accent -> accent.darken(0.5), and a FontAwesome
                    // AngleRight icon (Size 48, Scale (0.6, 0.8)) in white,
                    // rotated with the ball container to point along the
                    // direction of travel (`ball.Rotation` in
                    // DrawableSliderBall.UpdateProgress - no extra 180).
                    // Per `sh_Masking.h`, the white border REPLACES the inner
                    // fill rather than compositing over it — clip the fill disc
                    // to `ball_r - ball_border` so fade-in/out never double-blends
                    // or tints the white border ring.
                    let (sr, cr) = rot.to_radians().sin_cos();
                    let ba = ball_alpha as f32;
                    let ball_border = GRADIENT_THICKNESS * obj.scale * m.pf;
                    let fill_top_base = obj.colour;
                    let fill_bot_base = obj.colour.darken(0.5);
                    let inner_r = (ball_r - ball_border).max(0.0);
                    if inner_r > 0.1 {
                        let inset = (ball_border / (2.0 * ball_r.max(1e-6))).clamp(0.0, 0.5);
                        let fill_top = Colour::lerp(fill_top_base, fill_bot_base, inset).opacity(ba);
                        let fill_bot = Colour::lerp(fill_top_base, fill_bot_base, 1.0 - inset).opacity(ba);
                        list.disc(ball_pos_screen, inner_r, fill_top, fill_bot, Blend::Alpha);
                    }
                    // White border ring.
                    list.ring(
                        ball_pos_screen,
                        ball_r,
                        ball_border,
                        Colour::WHITE.opacity(ba),
                        Colour::WHITE.opacity(ba),
                        Blend::Alpha,
                    );
                    // Icon: `ArgonSliderBall` pops in `0 -> 1` over 200ms
                    // OutElasticHalf at `StartTime`, and at `HitStateUpdateTime`
                    // (`slider_hit_time`) replaces that transform with
                    // `current -> 0.9` over 200ms OutQuint.
                    let icon_scale = if t >= slider_hit_time {
                        let at_hit = value_at(
                            slider_hit_time,
                            obj.start_time,
                            obj.start_time + 200.0,
                            0.0,
                            1.0,
                            Easing::OutElasticHalf,
                        );
                        value_at(t, slider_hit_time, slider_hit_time + 200.0, at_hit, 0.9, Easing::OutQuint) as f32
                    } else {
                        value_at(
                            t,
                            obj.start_time,
                            obj.start_time + 200.0,
                            0.0,
                            1.0,
                            Easing::OutElasticHalf,
                        ) as f32
                    };
                    let unit = obj.scale * m.pf * icon_scale;
                    let thickness = 2.65 * unit;
                    let tip = [ball_pos_screen[0] + cr * 5.5 * unit, ball_pos_screen[1] + sr * 5.5 * unit];
                    let back = -5.0 * unit;
                    let open = 11.5 * unit;
                    let top = [ball_pos_screen[0] + cr * back + sr * -open, ball_pos_screen[1] + sr * back + cr * open];
                    let bottom = [ball_pos_screen[0] + cr * back + sr * open, ball_pos_screen[1] + sr * back - cr * open];
                    list.capsule(top, tip, thickness, Colour::WHITE.opacity(ba), Blend::Alpha);
                    list.capsule(tip, bottom, thickness, Colour::WHITE.opacity(ba), Blend::Alpha);
                }
            }
        }
    }

    // -------------------------------------------------------------------
    // Spinner
    // -------------------------------------------------------------------

    fn draw_spinner(
        &mut self,
        game: &GameData,
        assets: &Assets,
        list: &mut DrawList,
        idx: usize,
        t: f64,
        dt: f64,
        snap: &crate::game::FrameSnap,
    ) {
        let obj = &game.objects[idx];
        let appear = obj.start_time - obj.preempt;
        if t < appear {
            return;
        }
        let (judged, hit, jt) = match obj.body_judged {
            Some((time, r)) => (true, hit_result_ext::is_hit(r), time),
            None => (false, false, 0.0),
        };
        // `Spinner` uses `HitWindows.Empty`, so `HitStateUpdateTime == obj.end_time`
        // regardless of `State` (Idle/Hit/Miss) or `RawTime` (`jt`).
        let spinner_hit_time = if judged { obj.end_time.min(jt) } else { obj.end_time };
        if t > spinner_hit_time + 400.0 {
            return;
        }

        // Find this spinner's frame data in the (possibly synthesized)
        // snapshot.
        let frame = snap
            .spinners
            .iter()
            .find(|sp| sp.object_index == idx)
            .copied();
        let frame = match frame {
            Some(f) => f,
            None => return,
        };

        let anim = &mut self.spinner_anims[idx];
        let m = &self.mapper;
        let centre = m.pf([256.0, 192.0]);
        let unit = SPINNER_DISC * m.pf;
        let s = m.pf;

        // --- Damped states (ArgonSpinnerDisc / RotationTracker Update) ---
        let progress = if obj.spins_required <= 0.0 {
            1.0
        } else {
            ((frame.total_rotation / 360.0) as f64 / obj.spins_required).clamp(0.0, 1.0)
        };

        // `Result.TimeCompleted` latches the moment progress reaches 1;
        // the fill pulse fires once per NEW whole rotation afterwards.
        if progress >= 1.0 && anim.complete_at.is_none() {
            anim.complete_at = Some(t);
        }
        let complete = anim.complete_at.is_some_and(|ct| t >= ct);

        let rotations = ((frame.total_rotation / 360.0) as f64).floor() as i64;
        let bonus = if game.classic {
            // Stable awards uncapped +1000 per completed bonus half-spin pair
            // (`HitResult::LargeBonus` emitted in `game.spinner_ticks`).
            let bonus_ticks = game
                .spinner_ticks
                .iter()
                .filter(|&&(oi, tt, large)| oi == obj.index && large && tt <= t)
                .count() as i64;
            1000 * bonus_ticks
        } else {
            50 * (rotations - obj.spins_required as i64 - 2)
                .clamp(0, obj.maximum_bonus_spins)
        };
        // First draw after creation / a seek: re-arm from the snapshot at
        // THIS time. A backward seek must put `whole_bonus_spins` (and the
        // displayed score) back to the values of the target time, otherwise
        // the next MAX revolution is not "new" and the bounce never
        // re-triggers; a forward seek must not fire a spurious pop.
        if !anim.initialized {
            anim.initialized = true;
            anim.tracking_lerp = if frame.tracking { 1.0 } else { 0.0 };
            anim.fill_scale = (0.1 + (0.98 - 0.1) * progress) as f32;
            anim.ring_progress = if complete { 0.50 } else { 0.31 };
            anim.ring_inner = if complete { 0.02 * 2.2 } else { 0.02 };
            anim.side_alpha = if progress > 0.0 && progress < 1.0 { 1.0 } else { 0.0 };
            anim.side_progress = if progress >= 1.0 { 0.0 } else { 0.15 * progress };
            anim.whole_rotations = rotations;
            anim.whole_bonus_spins = rotations;
            anim.bonus_score = bonus;
            anim.bonus_flash = None;
            anim.fill_pulse = None;
        }

        // Display rotation (and SPM) come straight from the engine
        // snapshot: `SpinnerRotationTracker.Rotation` and
        // `SpinnerSpmCalculator.Result` are simulated upstream per game
        // frame, so a clip starting mid-spinner (or a preview seek) shows
        // the source's angle/speed instead of re-damping from 0.
        //
        // The tracking interpolation (fill alpha + centre size) only
        // advances while incomplete; it freezes once complete.
        if !complete {
            let target_lerp = if frame.tracking { 1.0 } else { 0.0 };
            anim.tracking_lerp = damp_frame(anim.tracking_lerp, target_lerp, 0.985, dt);
        }

        if frame.tracking && anim.spm_started.is_none() {
            anim.spm_started = Some(t);
        }

        let target_fill = 0.1 + (0.98 - 0.1) * progress;
        anim.fill_scale = lerp(anim.fill_scale, target_fill as f32, (dt / 100.0).clamp(0.0, 1.0));

        // `ArgonSpinnerDisc.fill.Alpha`: the tracking interpolation owns it
        // while incomplete (0.2 idle .. 0.4 tracking); once complete, the
        // per-rotation pulse transforms own it and the interpolation
        // freezes. A pulse re-triggered mid-transform starts from the
        // current value (`FinishTransforms` semantics, approximated).
        let base_fill_alpha = (anim.tracking_lerp * (0.4 - 0.2) + 0.2) as f32;
        let fill_alpha = match anim.fill_pulse {
            Some((pt, from)) => {
                let x = t - pt;
                if x < 60.0 {
                    value_at(x, 0.0, 60.0, from as f64, 0.6, Easing::OutExpo) as f32
                } else {
                    value_at(x, 60.0, 310.0, 0.6, 0.4, Easing::OutQuint) as f32
                }
            }
            None => base_fill_alpha,
        };
        if complete {
            if rotations > anim.whole_rotations {
                anim.fill_pulse = Some((t, fill_alpha));
            }
            anim.whole_rotations = rotations.max(anim.whole_rotations);
        }

        // Ring/side values: DampContinuously, half-time 40ms.
        let ring_target = if complete { 0.50f64 } else { 0.31 };
        anim.ring_progress = damp_half(anim.ring_progress, ring_target, 40.0, dt);
        let ring_inner_target = if complete { 0.02 * 2.2 } else { 0.02 };
        anim.ring_inner = damp_half(anim.ring_inner, ring_inner_target, 40.0, dt);

        let side_alpha_target = if progress > 0.0 && progress < 1.0 { 1.0 } else { 0.0 };
        anim.side_alpha = damp_half(anim.side_alpha, side_alpha_target, 40.0, dt);
        let side_progress_target = if progress >= 1.0 { 0.0 } else { 0.15 * progress };
        anim.side_progress = damp_half(anim.side_progress, side_progress_target, 40.0, dt);

        // SPM (`SpinnerSpmCalculator.Result`) comes from the engine
        // snapshot: the calculator's 595ms record queue is maintained
        // upstream across the whole playthrough, so the value ramps from
        // 0 at the spinner's start even when rendering starts mid-spinner.

        // Bonus counter (`DrawableSpinner.CurrentBonusScore`):
        // `score_per_tick * clamp(completedFullSpins - SpinsRequiredForBonus,
        // 0, MaximumBonusSpins)`. `score_per_tick` is the base score of a
        // `SpinnerBonusTick`, which is always `LargeBonus` = 50. Counting
        // the awarded ticks instead over-counts: the first `SpinsRequired`
        // ticks are silent `SmallBonus` (10) and the next two are the
        // bonus gap, also 10, so the displayed total ran low.
        // The pop is bound to `CompletedFullSpins`, not to the clamped
        // score. Once the counter reads MAX the number stops changing,
        // but every further whole revolution still restarts the scale,
        // the pink flash and the fade (`BindValueChanged` fires again).
        let is_max = !game.classic
            && obj.maximum_bonus_spins > 0
            && bonus >= 50 * obj.maximum_bonus_spins;
        let replay = is_max && rotations > anim.whole_bonus_spins;
        if bonus != anim.bonus_score || replay {
            anim.bonus_score = bonus;
            anim.bonus_flash = Some((t, is_max));
        }
        anim.whole_bonus_spins = rotations.max(anim.whole_bonus_spins);

        // Overall fade (`DrawableSpinner.UpdateHitStateTransforms`:
        // FadeOut(240) - linear). HD multiplies an EXTRA fade that only
        // starts AT the spinner's end time (the `Spinner` case anchors the
        // fade-out at `fadeOutStartTime + longFadeDuration == EndTime`),
        // over preempt * 0.3.
        let mut alpha = value_at(t, spinner_hit_time, spinner_hit_time + 240.0, 1.0, 0.0, Easing::Linear);
        // Legacy spinner (`LegacySpinner` + `LegacyOldStyleSpinner` /
        // `LegacyNewStyleSpinner`): only active when the skin provides
        // `spinner-background` or `spinner-top` (`OsuLegacySkinTransformer.cs:276-284`);
        // partial skins fall back to the Argon spinner.
        let is_legacy_spinner = self
            .legacy
            .as_ref()
            .is_some_and(|lg| lg.spinner_background.is_some() || lg.spinner_top.is_some());

        // `OsuModHidden.ApplyToBeatmap` overrides `TimeFadeIn = TimePreempt * 0.4`
        // for every non-Slider object, including `Spinner`.
        let spinner_fade_in = if self.hidden { hd_fade_in(obj) } else { obj.fade_in };

        // Legacy spinners fade the whole sprite stack in over TimeFadeIn
        // (`LegacyOldStyleSpinner` / `LegacyNewStyleSpinner.UpdateStateTransforms`:
        // FadeOut at StartTime - preempt, then FadeInFromZero(TimeFadeIn) reaching
        // full alpha at StartTime). The argon spinner appears through its
        // disc/centre pop-in scale instead (partial legacy skins falling back
        // to Argon must NOT apply the legacy fade-in).
        if is_legacy_spinner {
            alpha *= value_at(t, obj.start_time - spinner_fade_in, obj.start_time, 0.0, 1.0, Easing::Linear);
        }
        if self.hidden {
            alpha *= value_at(
                t,
                obj.end_time,
                obj.end_time + obj.preempt * HD_FADE_OUT_DURATION_MULTIPLIER,
                1.0,
                0.0,
                Easing::Linear,
            );
        }
        if alpha <= 0.003 {
            return;
        }
        let a = alpha as f32;

        if is_legacy_spinner && let Some(lg) = &self.legacy {
            let hit_time = if judged && hit && t >= jt { Some(spinner_hit_time) } else { None };
            // `LegacySpinner.cs:206-213`: `spin` fades out 300ms on the first
            // hit `DrawableSpinnerTick` (never on mere tracking or miss ticks).
            let first_tick_time = game
                .spinner_ticks
                .iter()
                .find(|&&(oi, _, _)| oi == obj.index)
                .map(|&(_, tt, _)| tt);
            // `LegacyNewStyleSpinner.cs:127-130`: `glow.FlashColour(White, 200)`
            // fires ONLY on hit `DrawableSpinnerBonusTick` (`large == true`),
            // never on MAX revolutions past `MaximumBonusSpins`.
            let last_bonus_tick_time = game
                .spinner_ticks
                .iter()
                .rev()
                .find(|&&(oi, tt, large)| oi == obj.index && large && tt <= t)
                .map(|&(_, tt, _)| tt);
            draw_spinner_legacy(
                lg,
                assets,
                list,
                m,
                obj,
                a,
                t,
                progress,
                anim.complete_at,
                frame.display_rotation as f64,
                frame.spm as f64,
                anim.bonus_score,
                anim.bonus_flash,
                hit_time,
                self.hidden,
                first_tick_time,
                last_bonus_tick_time,
            );
            return;
        }

        // Pop-in scales (`ArgonSpinnerDisc.updateStateTransforms`): phase 1
        // over [0.5p, 0.75p] (centre -> 0.3, disc -> 0.2), a hold, then
        // phase 2 over [p, 1.5p] (nested `BeginDelayedSequence(preempt/2)`)
        // to centre 0.8 / disc 1.0 - finishing half a preempt AFTER the
        // spinner starts.
        let t0 = appear;
        let p = obj.preempt;
        let pre_judgement_scales = |time: f64| -> (f64, f64) {
            let mut cs = 0.0f64;
            let mut ds = 0.0f64;
            if time >= t0 + p * 0.5 {
                cs = value_at(time, t0 + p * 0.5, t0 + p * 0.75, 0.0, 0.3, Easing::OutQuint);
                ds = value_at(time, t0 + p * 0.5, t0 + p * 0.75, 0.0, 0.2, Easing::OutQuint);
            }
            if time >= t0 + p {
                cs = value_at(time, t0 + p, t0 + p * 1.5, 0.3, 0.8, Easing::OutQuint);
                ds = value_at(time, t0 + p, t0 + p * 1.5, 0.2, 1.0, Easing::OutQuint);
            }
            (cs, ds)
        };
        // Ambient rotation (`ticksContainer`): `RotateTo(25 * Duration / 2000,
        // TimePreempt + Duration)` started at `StartTime - TimePreempt/2`, so
        // it ends at `StartTime + TimePreempt/2 + Duration`.
        let ambient_at = |time: f64| -> f64 {
            value_at(
                time,
                t0 + p / 2.0,
                t0 + p * 1.5 + obj.duration,
                0.0,
                25.0 * obj.duration / 2000.0,
                Easing::Linear,
            )
        };

        let (centre_scale, mut disc_scale) = pre_judgement_scales(t);
        // Hit/miss end animations at `HitStateUpdateTime` (`spinner_hit_time`)
        // overwrite any in-flight `disc` scale and (on hit) `ticksContainer`
        // rotation, starting from their values AT `spinner_hit_time`
        // (`ArgonSpinnerDisc.cs:258-264`).
        let ticks_container_rot = if judged && t >= spinner_hit_time {
            let (_, disc_at_hit) = pre_judgement_scales(spinner_hit_time);
            if hit {
                disc_scale = value_at(t, spinner_hit_time, spinner_hit_time + 320.0, disc_at_hit, 1.2, Easing::Out);
                let amb_hit = ambient_at(spinner_hit_time);
                value_at(t, spinner_hit_time, spinner_hit_time + 320.0, amb_hit, amb_hit + 180.0, Easing::Linear)
            } else {
                disc_scale = value_at(t, spinner_hit_time, spinner_hit_time + 320.0, disc_at_hit, 0.8, Easing::In);
                ambient_at(t)
            }
        } else {
            ambient_at(t)
        };
        if disc_scale <= 0.001 {
            return;
        }

        // --- Draw: ArgonSpinnerDisc ------------------------------------------
        // `ArgonSpinnerDisc` is 384x384 gamefield units (`AspectContainer`,
        // RelativeSizeAxes.Y inside `DrawableSpinner`). Its `disc` child is a
        // `CircularContainer` (automatic corner radius, NOT masked); the
        // pop-in scale is `disc.Scale`.
        let disc = disc_scale as f32;

        // `fill` sits inside a Container padded by 8, is a
        // `CircularContainer` with `Masking` and an `EdgeEffectType.Shadow`
        // (Colour FC618F, Radius 40). Its Box is Alpha 0, so only the shadow
        // is visible. `drawEdgeEffect` runs BEFORE the mask is pushed, so
        // the halo is NOT clipped to the fill: solid through the scaled
        // circle, then `pow(1 - d/40, 2)` over 40 local px OUTSIDE it. The
        // fill's alpha is 0.2 idle / 0.4 tracking (+ per-rotation pulse).
        let fill_radius = (unit * 0.5 - 8.0 * s) * disc * anim.fill_scale;
        if fill_radius > 0.5 {
            let blur = 40.0 * s * disc * anim.fill_scale;
            list.edge_shadow_rrect(
                centre,
                [fill_radius, fill_radius],
                fill_radius,
                blur,
                0.0,
                Colour::from_hex(0xFC618F).opacity(fill_alpha * a),
            );
        }

        // `ArgonSpinnerTicks`: 25 stadium outlines (30x5, CornerRadius 5
        // clamped to 2.5, BorderThickness 2, white) each carrying a white
        // 0.2 `EdgeEffectType.Shadow` of radius 30. Positions are relative
        // to the padded (8) ticks container, at 0.75 of its radius, rotated
        // by the ambient container + the rotation tracker (and +180 on hit).
        let tick_ring_rot = (ticks_container_rot + frame.display_rotation as f64) as f32;
        let ticks_size = (unit - 16.0 * s) * disc;
        let tick_radius = 0.375 * ticks_size;
        let tick_half = [15.0 * s * disc, 2.5 * s * disc];
        let tick_corner = 2.5 * s * disc;
        if ticks_size > 1.0 {
            for i in 0..25u32 {
                let ang = (i as f32 / 25.0) * std::f32::consts::TAU;
                let rot = ang - tick_ring_rot.to_radians();
                let (sin_a, cos_a) = rot.sin_cos();
                let pos = [centre[0] + sin_a * tick_radius, centre[1] + cos_a * tick_radius];
                let mark_rot = -(i as f32 / 25.0) * 360.0 - 120.0 + tick_ring_rot;
                list.edge_shadow_rrect(
                    pos,
                    tick_half,
                    tick_corner,
                    30.0 * s * disc,
                    mark_rot,
                    Colour::WHITE.opacity(0.2 * a),
                );
                list.rrect_border(
                    pos,
                    tick_half,
                    tick_corner,
                    2.0 * s * disc,
                    mark_rot,
                    Colour::WHITE.opacity(a),
                );
            }
        }

        // `ArgonSpinnerRingArc` pair inside the masked `Ring` container
        // (padded 8): `CircularProgress`, `InnerRadius` 0.02 (damped to
        // 0.02 * 2.2 on completion), `Progress` 0.31 -> 0.5, rotated
        // `-Progress * 180`, the second one mirrored vertically.
        let ring_size = (unit - 16.0 * s) * disc;
        let ring_progress = anim.ring_progress;
        let ring_span = (ring_progress * std::f64::consts::TAU) as f32;
        let ring_inner = anim.ring_inner as f32;
        list.circular_progress(
            centre,
            ring_size,
            ring_inner,
            ring_progress as f32,
            -std::f32::consts::FRAC_PI_2 - ring_span * 0.5,
            ring_span,
            Colour::WHITE.opacity(a),
            Blend::Alpha,
        );
        list.circular_progress(
            centre,
            ring_size,
            ring_inner,
            ring_progress as f32,
            std::f32::consts::FRAC_PI_2 - ring_span * 0.5,
            ring_span,
            Colour::WHITE.opacity(a),
            Blend::Alpha,
        );

        // `ArgonSpinnerProgressArc` pair in the unmasked `Sides` container:
        // `CircularProgress`, `InnerRadius` 0.12, `RoundedCaps`. The
        // background (Progress 0.15) hides INSTANTLY at completion. The
        // fill damps both alpha (1 while 0 < progress < 1) and progress
        // (0.15 * progress), and is wrapped by `ProgressFill`, whose
        // `SpinnerGlow` shader adds the 1x107 gaussian halo.
        let side_size = unit * disc;
        let bg_span = 0.15 * std::f32::consts::TAU;
        if progress < 1.0 {
            for start in [
                -bg_span * 0.5,
                std::f32::consts::PI - bg_span * 0.5,
            ] {
                list.circular_progress(
                    centre,
                    side_size,
                    0.12,
                    0.15,
                    start,
                    bg_span,
                    Colour::WHITE.opacity(0.25 * a),
                    Blend::Alpha,
                );
            }
        }
        let side_p = anim.side_progress as f32;
        let side_span = side_p * std::f32::consts::TAU;
        if side_p > 0.0005 && anim.side_alpha > 0.001 {
            let band_alpha = (anim.side_alpha as f32) * a;
            // `SpinnerGlow`'s GlowColour is (171,255,255,180). The halo's
            // colour is correct (r/g = 0.67), but the renderer's SDR target
            // has no HDR tone curve, so adding the full 180/255 alpha makes
            // the halo exactly 2x the luminance of the same glow in lazer
            // (the white bar clips in both, but the mid-tone glow does not).
            // 90/255 reproduces the source's on-screen halo at the bar edge
            // ((58,86,86) vs the game's (58,86,86)).
            let glow_col = Colour::rgba_bytes(171, 255, 255, 255)
                .opacity(anim.side_alpha as f32 * (90.0 / 255.0) * a);
            for start in [
                -side_span * 0.5,
                std::f32::consts::PI - side_span * 0.5,
            ] {
                list.circular_progress(
                    centre,
                    side_size,
                    0.12,
                    side_p,
                    start,
                    side_span,
                    Colour::WHITE.opacity(band_alpha),
                    Blend::Alpha,
                );
                list.spinner_glow(
                    assets.atlas,
                    centre,
                    side_size,
                    0.12,
                    side_p,
                    start,
                    side_span,
                    107.0 / SPINNER_DISC,
                    glow_col,
                );
            }
        }

        // Centre rings (`RingPiece(10)` at 0.8 and `RingPiece(3)` at 1.0),
        // size damped 80 -> 40 by the tracking interpolation.
        let centre_size = (anim.tracking_lerp * (40.0 - 80.0) + 80.0) as f32;
        let cs = centre_size * s * centre_scale as f32;
        if cs > 1.0 {
            list.ring(centre, cs * 0.4, 10.0 * s * centre_scale as f32, Colour::WHITE.opacity(a), Colour::WHITE.opacity(a), Blend::Alpha);
            list.ring(centre, cs * 0.5, 3.0 * s * centre_scale as f32, Colour::WHITE.opacity(a), Colour::WHITE.opacity(a), Blend::Alpha);
        }

        // Bonus counter (`ArgonSpinner.cs:43-50, 87-106`, sibling of `spmContainer`):
        // normal pops 1.5 -> 1.0 and fades over 1500ms; at MAX it pops to 2.8
        // and flashes pink, fading over 500ms.
        if let Some((bt, is_max)) = anim.bonus_flash {
            if anim.bonus_score > 0 && t < bt + 1500.0 {
                let x = t - bt;
                let (pop, ba) = if is_max {
                    (
                        value_at(x, 0.0, 1000.0, 1.5, 2.8, Easing::OutQuint) as f32,
                        value_at(x, 0.0, 500.0, 1.0, 0.0, Easing::Linear) as f32 * a,
                    )
                } else {
                    (
                        value_at(x, 0.0, 1000.0, 1.5, 1.0, Easing::OutQuint) as f32,
                        value_at(x, 0.0, 1500.0, 1.0, 0.0, Easing::Linear) as f32 * a,
                    )
                };
                let text = if is_max { "MAX".to_string() } else { anim.bonus_score.to_string() };
                let pos = [centre[0], centre[1] - 100.0 * s];
                // Default text is white. Only the MAX branch calls
                // `FlashColour(FC618F, 400)`, which paints the text pink
                // and eases it back to white.
                let col = if is_max {
                    let back = value_at(x, 0.0, 400.0, 0.0, 1.0, Easing::Linear) as f32;
                    Colour::lerp_linear(Colour::from_hex(0xFC618F), Colour::WHITE, back)
                } else {
                    Colour::WHITE
                };
                draw_ttf_text(list, assets.atlas, assets.bold, true, &text, pos, 28.0 * s * pop, col.opacity(ba), 0.0, Blend::Alpha);
            }
        }

        // SPM counter (`ArgonSpinner.cs:51-75, 122-128`): fades in from the
        // FIRST tracking moment (`Result.TimeStarted`), not the spinner start.
        if let Some(started) = anim.spm_started {
            let spm_a = ((t - started) / spinner_fade_in).clamp(0.0, 1.0) as f32 * a;
            let spm_pos = [centre[0], centre[1] + 60.0 * s];
            draw_ttf_text(list, assets.atlas, assets.semibold, false, &(frame.spm.trunc() as i64).to_string(), spm_pos, 28.0 * s, Colour::WHITE.opacity(spm_a), 0.0, Blend::Alpha);
            let label_pos = [spm_pos[0], spm_pos[1] + 30.0 * s];
            draw_ttf_text(list, assets.atlas, assets.semibold, false, "SPINS PER MINUTE", label_pos, 16.0 * s, Colour::WHITE.opacity(spm_a), 0.0, Blend::Alpha);
        }
    }
}

/// Legacy skinned spinner (`LegacySpinner` base + `LegacyOldStyleSpinner`
/// / `LegacyNewStyleSpinner`): the skin's sprites laid out in stable's
/// 640x480 window space via [`Mapper::win`] (UNIFORM scale — the window
/// box stays 4:3 on screen, sprites never stretch). Draw order mirrors
/// the framework's depth sort: the style sprites first, then the
/// base-class overlay (rpm background, spm counter, spin, clear, bonus
/// counter — added inside a `Depth = float.MinValue` container) in front.
#[allow(clippy::too_many_arguments)]
fn draw_spinner_legacy(
    lg: &LegacyCache,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    alpha: f32,
    t: f64,
    progress: f64,
    complete_at: Option<f64>,
    display_rotation: f64,
    spm: f64,
    bonus_score: i64,
    bonus_flash: Option<(f64, bool)>,
    hit_time: Option<f64>,
    hidden: bool,
    first_tick_time: Option<f64>,
    last_bonus_tick_time: Option<f64>,
) {
    let unit = m.win_unit();
    let centre = m.win([320.0, LEGACY_SPINNER_Y_CENTRE]);
    let scale = LEGACY_SPINNER_SCALE;

    // A `Sprite` with `Scale = new Vector2(SPRITE_SCALE)`: both axes take
    // the same window unit (the legacy spinner window is aspect-locked).
    let draw_sprite = |list: &mut DrawList, tex: SkinTexture, pos: [f32; 2], s: f32, rotation: f32, colour: Colour, blend: Blend| {
        let w = tex.display_width() * scale * unit * s;
        let h = tex.display_height() * scale * unit * s;
        list.image(assets.atlas, tex.region, pos, [w, h], rotation, colour, blend);
    };

    if lg.spinner_new_style {
        // --- LegacyNewStyleSpinner -----------------------------------------
        // scaleContainer wraps glow/bottom/top/middle2/middle:
        // `SPRITE_SCALE * (0.8 + ApplyEasing(Out, progress) * 0.2)`.
        let eased = 1.0 - (1.0 - progress as f32).powi(2);
        let stack_s = 0.8 + eased * 0.2;

        if let Some(glow) = lg.spinner_glow {
            // Additive, tinted (3, 151, 255); alpha tracks the raw
            // progress, flashes white per `DrawableSpinnerBonusTick` hit
            // (linear RGB `FlashColour`), and fades out over 300ms on hit.
            let mut glow_a = (progress as f32).clamp(0.0, 1.0);
            if let Some(ht) = hit_time {
                glow_a *= 1.0 - ((t - ht) / 300.0).clamp(0.0, 1.0) as f32;
            }
            let mut col = Colour::rgba_bytes(3, 151, 255, 255);
            if let Some(bt) = last_bonus_tick_time {
                // `FlashColour(White, 200)`: snaps to white, eases back in linear RGB.
                let k = 1.0 - ((t - bt) / 200.0).clamp(0.0, 1.0) as f32;
                col = Colour::lerp_linear(col, Colour::WHITE, k);
            }
            draw_sprite(list, glow, centre, stack_s, 0.0, col.opacity(glow_a * alpha), Blend::Additive);
        }

        // Rotations: `discTop = Rotation * turnRatio` (half speed when
        // `spinner-middle2` exists), `discBottom = discTop / 3`,
        // `spinningMiddle` full speed; glow/middle stay static.
        let rot = display_rotation as f32;
        let turn_ratio = if lg.spinner_middle2.is_some() { 0.5 } else { 1.0 };
        if let Some(bottom) = lg.spinner_bottom {
            draw_sprite(list, bottom, centre, stack_s, rot * turn_ratio / 3.0, Colour::WHITE.opacity(alpha), Blend::Alpha);
        }
        if let Some(top) = lg.spinner_top {
            draw_sprite(list, top, centre, stack_s, rot * turn_ratio, Colour::WHITE.opacity(alpha), Blend::Alpha);
        }
        if let Some(middle2) = lg.spinner_middle2 {
            draw_sprite(list, middle2, centre, stack_s, rot, Colour::WHITE.opacity(alpha), Blend::Alpha);
        }
        if let Some(middle) = lg.spinner_middle {
            // `fixedMiddle.FadeColour(Red, Duration)` from StartTime (linear RGB).
            let red = value_at(t, obj.start_time, obj.start_time + obj.duration, 0.0, 1.0, Easing::Linear) as f32;
            let col = Colour::lerp_linear(Colour::WHITE, Colour::rgba_bytes(255, 0, 0, 255), red);
            draw_sprite(list, middle, centre, stack_s, 0.0, col.opacity(alpha), Blend::Alpha);
        }
    } else {
        // --- LegacyOldStyleSpinner ----------------------------------------
        // (No glow: that sprite belongs to the new-style layout only.)
        if let Some(background) = lg.spinner_background {
            draw_sprite(list, background, centre, 1.0, 0.0, lg.spinner_background_colour.opacity(alpha), Blend::Alpha);
        }

        // Metre (`getMetreHeight` + the masking hack): 10 bars; the partial
        // bar blinks (progress capped at 99 so it keeps blinking at full).
        // The mask reveals texture rows [692 - h .. tex_h] — the metre
        // fills UPWARD from the bottom of the 692-unit bars region, and
        // any texture content below 692 units stays permanently visible.
        if let Some(metre) = lg.spinner_metre {
            const TOTAL_BARS: f64 = 10.0;
            const BARS_HEIGHT: f64 = 692.0; // texture units, `final_metre_height / SPRITE_SCALE`
            let mut p = progress * 100.0;
            if lg.spinner_blink {
                p = p.min(99.0);
            }
            let mut bars = (p as i64) / 10;
            if lg.spinner_blink && p > 0.0 {
                let fraction = (p as i64 % 10) as f64 / 10.0;
                // RNG.NextBool(fraction): deterministic per (time, bar).
                let hash = (t as i64 as u64).wrapping_mul(2654435761).wrapping_add(p as u64);
                if (hash % 1000) as f64 / 1000.0 < fraction {
                    bars += 1;
                }
            }
            let revealed = bars as f64 / TOTAL_BARS * BARS_HEIGHT; // texture units
            let tex_h = metre.display_height() as f64;
            let v0 = ((BARS_HEIGHT - revealed) / tex_h).clamp(0.0, 1.0) as f32;
            let vis_px = (tex_h - (BARS_HEIGHT - revealed).max(0.0)) as f32 * scale * unit;
            if vis_px > 0.5 {
                let w = metre.display_width() * scale * unit;
                // Sprite top pinned at SPINNER_TOP_OFFSET; the revealed
                // slice starts (692 - h) units down and runs to the
                // texture bottom.
                let top = m.win([0.0, LEGACY_SPINNER_TOP_OFFSET]);
                let slice_top = top[1] + (BARS_HEIGHT - revealed).max(0.0) as f32 * scale * unit;
                list.image_sub(
                    assets.atlas,
                    metre.region,
                    [top[0] + w * 0.5, slice_top + vis_px * 0.5],
                    [w, vis_px],
                    0.0,
                    Colour::WHITE.opacity(alpha),
                    Blend::Alpha,
                    0.0,
                    v0,
                    1.0,
                    1.0,
                );
            }
        }

        // The ONLY rotating element: `disc.Rotation = RotationTracker.Rotation`.
        // Drawn AFTER the metre (deviation from lazer's AddRangeInternal
        // order, which puts the disc under the metre): full-artwork metres
        // (BTMC & friends) would otherwise bury the spinning ring, which
        // stable always shows on top.
        if let Some(disc) = lg.spinner_circle {
            draw_sprite(list, disc, centre, 1.0, display_rotation as f32, Colour::WHITE.opacity(alpha), Blend::Alpha);
        }
    }

    // Approach circle (both styles): hidden under HD (`OsuModHidden.cs:80-85`),
    // otherwise starts at 1.86x and ScaleTo's to 0.1x linearly over duration.
    if !hidden && let Some(approach) = lg.spinner_approachcircle {
        let s = value_at(t, obj.start_time, obj.start_time + obj.duration, 1.86, 0.1, Easing::Linear) as f32;
        if std::env::var("SPINNER_DEBUG").is_ok() {
            eprintln!(
                "SPINNER obj={} t={} start={} end={} dur={} s={:.3} alpha={:.2} tex={}x{} adjust={}",
                obj.index, t, obj.start_time, obj.end_time, obj.duration, s, alpha,
                approach.width, approach.height, approach.scale_adjust
            );
        }
        draw_sprite(list, approach, centre, s, 0.0, Colour::WHITE.opacity(alpha), Blend::Alpha);
    }

    // --- LegacySpinner base overlay (rendered in front) -------------------
    // `OsuModHidden.ApplyToBeatmap` adjusts `Spinner.TimeFadeIn = preempt * 0.4`.
    let spinner_fade_in = if hidden { hd_fade_in(obj) } else { obj.fade_in };

    // spinner-rpm background + spm counter: hidden 50 units below their
    // resting spot, sliding up over the fade-in (`spm_hide_offset`).
    let spm_slide = value_at(t, obj.start_time - spinner_fade_in, obj.start_time, 0.0, 1.0, Easing::Out) as f32;
    if let Some(rpm) = lg.spinner_rpm {
        let pos = m.win([320.0 - 87.0, 445.0 + 50.0 * (1.0 - spm_slide)]);
        let w = rpm.display_width() * scale * unit;
        let h = rpm.display_height() * scale * unit;
        list.image(assets.atlas, rpm.region, [pos[0] + w * 0.5, pos[1] + h * 0.5], [w, h], 0.0, Colour::WHITE.opacity(alpha), Blend::Alpha);
    }
    if let Some(digits) = &lg.score_digits {
        let spm_scale = scale * 0.9;
        let glyph_h = digits.digits.iter().flatten().next().map(|d| d.display_height()).unwrap_or(0.0);
        let pos = m.win([320.0 + 80.0, 448.0 + 50.0 * (1.0 - spm_slide)]);
        let centre_y = pos[1] + glyph_h * spm_scale * unit * 0.5;
        let text = (spm.trunc() as i64).to_string();
        draw_legacy_number(list, assets.atlas, digits, &text, [pos[0], centre_y], unit * spm_scale, Colour::WHITE.opacity(alpha), Blend::Alpha, NumAlign::Right);
    }

    // "spin" sprite (`LegacySpinner.cs:206-213`): fades in over the second half
    // of the fade-in, fades out over 300ms upon hitting the first spinner tick
    // (and also over min(400, duration) before judgement time if never spun).
    if let Some(spin) = lg.spinner_spin {
        let jt = obj.end_time;
        let spin_fade_out = 400.0f64.min(obj.duration);
        let mut spin_alpha = value_at(t, obj.start_time - spinner_fade_in / 2.0, obj.start_time, 0.0, 1.0, Easing::Linear)
            * value_at(t, jt - spin_fade_out, jt, 1.0, 0.0, Easing::Linear);
        if let Some(ft) = first_tick_time {
            spin_alpha *= value_at(t, ft, ft + 300.0, 1.0, 0.0, Easing::Linear);
        }
        if spin_alpha > 0.003 && t < jt {
            let pos = m.win([320.0, LEGACY_SPINNER_TOP_OFFSET + 335.0]);
            draw_sprite(list, spin, pos, 1.0, 0.0, Colour::WHITE.opacity(spin_alpha as f32 * alpha), Blend::Alpha);
        }
    }

    // "clear" sprite on completion (`LegacySpinner.onCompletedChanged`):
    // `startTime = Math.Min(Time.Current, HitStateUpdateTime - 400)` so late
    // completions still finish fading in before disappearing 50ms before `jt`.
    if let (Some(clear), Some(ct)) = (lg.spinner_clear, complete_at) {
        let jt = hit_time.unwrap_or(obj.end_time).max(ct);
        let start_t = ct.min(jt - 400.0);
        let x = t - start_t;
        let clear_alpha = value_at(x, 0.0, 400.0, 0.0, 1.0, Easing::Out)
            * value_at(t, jt - 50.0, jt, 1.0, 0.0, Easing::Linear);
        if clear_alpha > 0.003 && t < jt {
            let s = if x < 240.0 {
                value_at(x, 0.0, 240.0, 2.0, 0.8, Easing::Out)
            } else {
                value_at(x, 240.0, 400.0, 0.8, 1.0, Easing::Linear)
            };
            let pos = m.win([320.0, LEGACY_SPINNER_TOP_OFFSET + 115.0]);
            draw_sprite(list, clear, pos, s as f32, 0.0, Colour::WHITE.opacity(clear_alpha as f32 * alpha), Blend::Alpha);
        }
    }

    // Bonus counter in score digits (`bonusCounter`): at max scale jumps
    // to 1.4 then eases to 1.8 (1000 Out) fading over 500ms; otherwise
    // SPRITE_SCALE*2 -> SPRITE_SCALE*1.28 over the 800ms fade (absolute
    // `ScaleTo`s — the max case has no 0.625 factor in lazer).
    if let (Some(digits), Some((bt, is_max))) = (&lg.score_digits, bonus_flash) {
        if bonus_score > 0 {
            let x = t - bt;
            let (s, ba) = if is_max {
                (
                    value_at(x, 0.0, 1000.0, 1.4, 1.8, Easing::Out) as f32,
                    value_at(x, 0.0, 500.0, 1.0, 0.0, Easing::Out) as f32,
                )
            } else {
                (
                    value_at(x, 0.0, 800.0, 2.0 * scale as f64, 1.28 * scale as f64, Easing::Out) as f32,
                    value_at(x, 0.0, 800.0, 1.0, 0.0, Easing::Out) as f32,
                )
            };
            if ba > 0.003 {
                let pos = m.win([320.0, LEGACY_SPINNER_TOP_OFFSET + 299.0]);
                let text = bonus_score.to_string();
                draw_legacy_number(list, assets.atlas, digits, &text, pos, unit * s, Colour::WHITE.opacity(ba * alpha), Blend::Alpha, NumAlign::Centre);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared element drawing (free functions)
// ---------------------------------------------------------------------------

/// `LegacySkinExtensions.WithMaximumSize`: draws a legacy skin texture at its
/// authored display size scaled by `scale`, centre-cropping UVs per axis
/// whenever display width/height exceeds `(max_w, max_h)` (never inflating).
#[allow(clippy::too_many_arguments)]
fn draw_legacy_sprite_clamped_xy(
    list: &mut DrawList,
    atlas: &Atlas,
    tex: SkinTexture,
    centre: [f32; 2],
    scale: f32,
    rotation_deg: f32,
    colour: Colour,
    blend: Blend,
    max_w: f32,
    max_h: f32,
) {
    let dw = tex.display_width();
    let dh = tex.display_height();
    if dw <= max_w && dh <= max_h {
        list.image(atlas, tex.region, centre, [dw * scale, dh * scale], rotation_deg, colour, blend);
        return;
    }
    let cw = dw.min(max_w);
    let ch = dh.min(max_h);
    let u_margin = ((dw - cw) * 0.5 / dw.max(1e-6)).clamp(0.0, 0.5);
    let v_margin = ((dh - ch) * 0.5 / dh.max(1e-6)).clamp(0.0, 0.5);
    list.image_sub(
        atlas,
        tex.region,
        centre,
        [cw * scale, ch * scale],
        rotation_deg,
        colour,
        blend,
        u_margin,
        v_margin,
        1.0 - u_margin,
        1.0 - v_margin,
    );
}

/// Square `WithMaximumSize(Vector2(max_display))` convenience wrapper.
#[allow(clippy::too_many_arguments)]
fn draw_legacy_sprite_clamped(
    list: &mut DrawList,
    atlas: &Atlas,
    tex: SkinTexture,
    centre: [f32; 2],
    scale: f32,
    rotation_deg: f32,
    colour: Colour,
    blend: Blend,
    max_display: f32,
) {
    draw_legacy_sprite_clamped_xy(
        list,
        atlas,
        tex,
        centre,
        scale,
        rotation_deg,
        colour,
        blend,
        max_display,
        max_display,
    );
}

/// Unnumbered `LegacyMainCirclePiece` (`SliderTailHitCircle`: `sliderendcircle`
/// or `hitcircle` fallback) used by `DrawableSliderTail` and
/// `DrawableSliderRepeat.CirclePiece`.
#[allow(clippy::too_many_arguments)]
fn draw_legacy_unnumbered_circle(
    assets: &Assets,
    list: &mut DrawList,
    centre: [f32; 2],
    scale: f32,
    accent: Colour,
    alpha: f32,
    dim: f32,
    circle: SkinTexture,
    overlay: Option<SkinTexture>,
    classic_overlay: bool,
    kiai_alpha: f32,
) {
    const MAX_CIRCLE_SIZE: f32 = 256.0; // OsuHitObject.OBJECT_DIMENSIONS * 2
    draw_legacy_sprite_clamped(
        list,
        assets.atlas,
        circle,
        centre,
        scale,
        0.0,
        apply_dim(accent, dim).opacity(alpha),
        Blend::Alpha,
        MAX_CIRCLE_SIZE,
    );
    if let Some(ov) = overlay {
        draw_legacy_sprite_clamped(
            list,
            assets.atlas,
            ov,
            centre,
            scale,
            0.0,
            apply_dim(Colour::WHITE, dim).opacity(alpha),
            Blend::Alpha,
            MAX_CIRCLE_SIZE,
        );
    } else if classic_overlay {
        let d = circle.display_width().min(MAX_CIRCLE_SIZE) * scale;
        let outer = d * (118.0 / 128.0) * 0.5;
        let thickness = d * (9.0 / 128.0);
        let col = apply_dim(Colour::WHITE, dim).opacity(alpha);
        list.ring(centre, outer, thickness, col, col, Blend::Alpha);
    }
    if kiai_alpha > 0.003 && alpha > 0.003 {
        let kiai_col = apply_dim(accent.mul_linear(legacy_kiai_tint(accent)), dim).opacity(alpha * kiai_alpha);
        draw_legacy_sprite_clamped(
            list,
            assets.atlas,
            circle,
            centre,
            scale,
            0.0,
            kiai_col,
            Blend::Additive,
            MAX_CIRCLE_SIZE,
        );
    }
}

/// The Argon main circle piece (hit circles and slider heads).
#[allow(clippy::too_many_arguments)]
fn draw_circle_piece(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    accent: Colour,
    alpha: f32,
    dim: f32,
    number: u32,
    with_outer_fill: bool,
    judged: bool,
    hit: bool,
    ht: f64,
    t: f64,
    hit_animations: bool,
    dx: f32,
    legacy_layers: LegacyCircleLayers,
    kiai_alpha: f32,
) {
    if let Some(lg) = legacy {
        // SkinnableDrawable fallback semantics: a legacy skin serves the
        // sprites OR the argon vector piece draws (`with_outer_fill` ==
        // false means this is a slider head, which prefers
        // `sliderstartcircle`).
        // 滑条头有自己�?`sliderstartcircle` �?缺外圈就不要去�?
        // `hitcircleoverlay`(lazer LegacyMainCirclePiece 的前缀规则)。
        // 普通圆圈缺 `hitcircleoverlay` �?查找会落到经典默认皮的白环�?
        let (pair, classic_overlay) = if with_outer_fill {
            (lg.hitcircle, true)
        } else if lg.sliderstartcircle.is_some() {
            (lg.sliderstartcircle, false)
        } else {
            (lg.hitcircle, true)
        };
        if let Some((circle, overlay)) = pair {
            draw_circle_piece_legacy(
                lg,
                assets,
                list,
                m,
                obj,
                accent,
                alpha,
                dim,
                number,
                judged,
                hit,
                ht,
                t,
                hit_animations,
                circle,
                overlay,
                classic_overlay,
                dx,
                legacy_layers,
                kiai_alpha,
            );
            return;
        }
    }
    let _ = hit_animations; // only the legacy piece branches on it
    if legacy_layers == LegacyCircleLayers::OverlayOnly {
        return;
    }
    draw_circle_piece_argon(assets, list, m, obj, accent, alpha, dim, number, with_outer_fill, judged, hit, ht, t, dx, kiai_alpha)
}

/// `LegacyMainCirclePiece`: tinted `hitcircle` sprite, `hitcircleoverlay`,
/// digit-sprite number (under the overlay when
/// `HitCircleOverlayAboveNumber`), and the hit transforms
/// (`updateStateTransforms`: 240ms Out fade + 1.4x scale; skins v2.0+
/// fade the number over 240/4, older skins pop it like the sprites).
#[allow(clippy::too_many_arguments)]
fn draw_circle_piece_legacy(
    lg: &LegacyCache,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    accent: Colour,
    alpha: f32,
    dim: f32,
    number: u32,
    judged: bool,
    hit: bool,
    ht: f64,
    t: f64,
    hit_animations: bool,
    circle: SkinTexture,
    overlay: Option<SkinTexture>,
    classic_overlay: bool,
    dx: f32,
    layers: LegacyCircleLayers,
    kiai_alpha: f32,
) {
    let centre = m.pf([obj.position[0] + dx, obj.position[1]]);
    let s = obj.scale * m.pf;
    let x = t - ht;

    // Sprite transforms (`LegacyMainCirclePiece.updateStateTransforms`):
    // `alpha` is the parent (`DrawableHitCircle` / `DrawableSliderHead`) alpha.
    // On Hit, `CircleSprite` & `OverlaySprite` ALWAYS run 240ms Linear fade +
    // 1.4x Out scale (even when `!hit_animations`, where the parent adds a
    // 60ms Out fade on top). For v2.0+ skins the number stays at 1.0x and fades
    // over 60ms (240/4) Linear when `hit_animations == true`, or skips its own
    // fade when `hit_animations == false` (riding the parent's 60ms Out fade).
    // For v1.0 skins the number scales 1 -> 1.4 and fades over 240ms along with
    // the sprites.
    let is_hit_now = judged && hit && t >= ht;
    let sprite_scale = if is_hit_now {
        value_at(x, 0.0, 240.0, 1.0, 1.4, Easing::Out) as f32
    } else {
        1.0
    };
    let sprite_alpha = if is_hit_now {
        alpha * value_at(x, 0.0, 240.0, 1.0, 0.0, Easing::Linear) as f32
    } else {
        alpha
    };

    // `LegacyColourCompatibility.DisallowZeroAlpha` only guards alpha == 0,
    // never lifts dark/saturated RGB channels.
    let tint = apply_dim(accent, dim);
    let white = apply_dim(Colour::WHITE, dim);

    let draw_sprite = |list: &mut DrawList, tex: SkinTexture, colour: Colour| {
        if sprite_alpha <= 0.003 {
            return;
        }
        draw_legacy_sprite_clamped(
            list,
            assets.atlas,
            tex,
            centre,
            s * sprite_scale,
            0.0,
            colour.opacity(sprite_alpha),
            Blend::Alpha,
            256.0, // LegacyMainCirclePiece: OsuHitObject.OBJECT_DIMENSIONS * 2
        );
    };

    let draw_kiai_flash = |list: &mut DrawList| {
        if kiai_alpha > 0.003 && sprite_alpha > 0.003 {
            let kiai_col =
                apply_dim(accent.mul_linear(legacy_kiai_tint(accent)), dim).opacity(sprite_alpha * kiai_alpha);
            draw_legacy_sprite_clamped(
                list,
                assets.atlas,
                circle,
                centre,
                s * sprite_scale,
                0.0,
                kiai_col,
                Blend::Additive,
                256.0,
            );
        }
    };

    if layers != LegacyCircleLayers::OverlayOnly {
        draw_sprite(list, circle, tint);
    }
    if layers == LegacyCircleLayers::BaseOnly {
        // `LegacySliderHeadHitCircle`: `FlashingDrawable` proxy stays inside
        // `headContainer` (below `LegacyReverseArrow` and `OverlayLayer`).
        draw_kiai_flash(list);
        return;
    }

    // `HitCircleOverlayAboveNumber`: 1 = overlay covers the digits
    // (default). 0 = digits are painted last and stay visible.
    let draw_number = |list: &mut DrawList| {
        if number == 0 {
            return;
        }
        let number_scale = if is_hit_now && lg.version <= 1.0 {
            sprite_scale
        } else {
            1.0
        };
        let num_alpha = if is_hit_now {
            if lg.version > 1.0 {
                if hit_animations {
                    alpha * value_at(x, 0.0, 240.0 / 4.0, 1.0, 0.0, Easing::Linear) as f32
                } else {
                    alpha
                }
            } else {
                sprite_alpha
            }
        } else {
            alpha
        };
        if num_alpha <= 0.003 {
            return;
        }
        if let Some(digits) = &lg.hitcircle_digits {
            // `OsuLegacySkinTransformer.cs:268`: stable applies a blanket 0.8x
            // scale to hitcircle combo number fonts.
            const HITCIRCLE_TEXT_SCALE: f32 = 0.8;
            draw_legacy_number(
                list,
                assets.atlas,
                digits,
                &number.to_string(),
                centre,
                s * HITCIRCLE_TEXT_SCALE * number_scale,
                white.opacity(num_alpha),
                Blend::Alpha,
                NumAlign::Centre,
            );
        } else {
            // Fallback when the legacy skin ships no `default-0..9` font (`LegacyMainCirclePiece`: `OsuFont.Numeric` size 40).
            let num_text = number.to_string();
            let font_px = 40.0 * s * number_scale;
            draw_ttf_text(
                list,
                assets.atlas,
                assets.venera,
                true,
                &num_text,
                centre,
                font_px,
                white.opacity(num_alpha),
                0.0,
                Blend::Alpha,
            );
        }
    };
    let draw_overlay = |list: &mut DrawList| {
        if let Some(overlay) = overlay {
            draw_sprite(list, overlay, white);
        } else if classic_overlay {
            // `DefaultLegacySkin` 的 hitcircleoverlay:128 画布上外沿约 118、
            // 环宽�?9 的白�?不吃 combo 色。皮肤没给这张图�?osu 用它�?
            let d = circle.display_width().min(256.0) * s * sprite_scale;
            let outer = d * (118.0 / 128.0) * 0.5;
            let thickness = d * (9.0 / 128.0);
            if sprite_alpha > 0.003 {
                let col = white.opacity(sprite_alpha);
                list.ring(centre, outer, thickness, col, col, Blend::Alpha);
            }
        }
    };
    if lg.overlay_above_number {
        draw_number(list);
        draw_overlay(list);
    } else {
        draw_overlay(list);
        draw_number(list);
    }
    if layers == LegacyCircleLayers::All {
        draw_kiai_flash(list);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_circle_piece_argon(
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    accent: Colour,
    alpha: f32,
    dim: f32,
    number: u32,
    with_outer_fill: bool,
    judged: bool,
    hit: bool,
    ht: f64,
    t: f64,
    dx: f32,
    kiai_alpha: f32,
) {
    let centre = m.pf([obj.position[0] + dx, obj.position[1]]);
    let s = obj.scale * m.pf; // 128-space -> screen px
    let x = t - ht;

    let is_hit_now = judged && hit && t >= ht;
    // `ArgonMainCirclePiece.updateStateTransforms` (Hit): whole piece fades
    // over `fade_out_time * 0.8 = 640ms` OutQuad on top of the parent's alpha
    // (including the parent's 60ms Out fade when `!hit_animations`).
    let alpha = if is_hit_now {
        alpha * value_at(x, 0.0, 640.0, 1.0, 0.0, Easing::OutQuad) as f32
    } else {
        alpha
    };
    if alpha <= 0.003 {
        return;
    }

    let mut outer_fill_a = alpha;
    let mut inner_fill_a = alpha;
    let mut inner_grad_a = alpha;
    let mut outer_grad_a = alpha;
    let mut number_a = alpha;
    let mut outer_grad_size = OUTER_GRADIENT_SIZE;
    let mut border_size = 128.0f64;
    let mut flash_a = 0.0f64;
    // `outerGradient.FadeColour(Color4.White, 80)` mix factor (linear).
    let mut outer_grad_white = 0.0f32;

    if is_hit_now {
        // Port of `ArgonMainCirclePiece.updateStateTransforms` (Hit).
        // Fill layers hide over 150ms OutQuint; the number over 75ms.
        outer_fill_a *= value_at(x, 0.0, 150.0, 1.0, 0.0, Easing::OutQuint) as f32;
        inner_fill_a = outer_fill_a;
        inner_grad_a = outer_fill_a;
        number_a *= value_at(x, 0.0, 75.0, 1.0, 0.0, Easing::Linear) as f32;
        let delayed = x - 150.0 / 12.0;
        // The outer gradient resizes on the delayed sequence (bomb-like
        // effect triggered by the border's shrink).
        outer_grad_size =
            OUTER_GRADIENT_SIZE * value_at(delayed, 0.0, 400.0, 1.0, 0.8, Easing::OutElasticHalf) as f32;
        // FadeColour(White, 80) then FadeOut(150): both LINEAR (the source
        // passes no easing), starting on the delayed sequence.
        outer_grad_white = value_at(delayed, 0.0, 80.0, 0.0, 1.0, Easing::Linear) as f32;
        outer_grad_a *= value_at(delayed, 80.0, 230.0, 1.0, 0.0, Easing::Linear) as f32;
        // `border.ResizeTo(128 * 0.8 + BORDER_THICKNESS, 400, OutElasticHalf)`
        // from its initial size of 128 (NOT `128 + BORDER_THICKNESS` before hit!).
        border_size = value_at(
            x,
            0.0,
            400.0,
            128.0,
            128.0 * 0.8 + BORDER_THICKNESS as f64,
            Easing::OutElasticHalf,
        );
        // Flash: pops in over 150ms OutQuint then straight back out over
        // 150ms (`flash.FadeTo(1, 150, OutQuint).Then().FadeOut(150,
        // OutQuint)`) - the colour block is gone by 300ms, well before the
        // ring's 640ms fade.
        flash_a = value_at(x, 0.0, 150.0, 0.0, 1.0, Easing::OutQuint)
            * value_at(x, 150.0, 300.0, 1.0, 0.0, Easing::OutQuint);
    }

    // `ArgonMainCirclePiece.cs:140`: `outerFill.Colour = innerFill.Colour = colour.Darken(4)`.
    let dark_fill = apply_dim(accent.darken(4.0), dim);
    let white = apply_dim(Colour::WHITE, dim);
    if with_outer_fill && outer_fill_a > 0.003 {
        let r = (128.0 - 1.0) * 0.5;
        list.disc(centre, r * s, dark_fill.opacity(outer_fill_a), dark_fill.opacity(outer_fill_a), Blend::Alpha);
    }
    if outer_grad_a > 0.003 {
        // GradientVertical(accent, accent.Darken(0.1)) blended to pure white
        // over the first 80ms (FadeColour), gamma-correct like the framework.
        let top = apply_dim(Colour::lerp_linear(accent, Colour::WHITE, outer_grad_white), dim);
        let bottom = apply_dim(Colour::lerp_linear(accent.darken(0.1), Colour::WHITE, outer_grad_white), dim);
        list.disc(centre, outer_grad_size * 0.5 * s, top.opacity(outer_grad_a), bottom.opacity(outer_grad_a), Blend::Alpha);
    }
    if inner_grad_a > 0.003 {
        list.disc(
            centre,
            INNER_GRADIENT_SIZE * 0.5 * s,
            apply_dim(accent.darken(0.5), dim).opacity(inner_grad_a),
            apply_dim(accent.darken(0.6), dim).opacity(inner_grad_a),
            Blend::Alpha,
        );
    }
    if inner_fill_a > 0.003 {
        list.disc(centre, INNER_FILL_SIZE * 0.5 * s, dark_fill.opacity(inner_fill_a), dark_fill.opacity(inner_fill_a), Blend::Alpha);
    }

    // `ArgonMainCirclePiece.kiaiContainer`: Additive white KiaiFlash tinted by
    // `accent`, sitting above fills and under `number`. On hit, resizes `128 -> 128*0.8`
    // over 400ms OutElasticHalf and fades out over 150ms OutQuint.
    if kiai_alpha > 0.003 {
        let (kiai_size, kiai_fade) = if is_hit_now {
            (
                value_at(x, 0.0, 400.0, 128.0, 128.0 * 0.8, Easing::OutElasticHalf) as f32,
                value_at(x, 0.0, 150.0, 1.0, 0.0, Easing::OutQuint) as f32,
            )
        } else {
            (128.0, 1.0)
        };
        let ka = kiai_alpha * kiai_fade * alpha;
        if ka > 0.003 {
            let kcol = apply_dim(accent, dim).opacity(ka);
            list.disc(centre, kiai_size * 0.5 * s, kcol, kcol, Blend::Additive);
        }
    }

    // Number (lazer child order: under the flash, over the fills).
    if number_a > 0.003 && number > 0 {
        let text = number.to_string();
        let pos = [centre[0], centre[1] - 2.0 * obj.scale * m.pf];
        draw_ttf_text(list, assets.atlas, assets.bold, true, &text, pos, 52.0 * obj.scale * m.pf, white.opacity(number_a), 0.0, Blend::Alpha);
    }

    // Flash: the FlashPiece renders ONLY its EdgeEffect glow (Child.Alpha =
    // 0). With Hollow = false the glow FILLS the shape interior at full
    // brightness (masking shader: alpha 1 inside the r = 32 circle, then
    // ((32 + R - d) / R)^2 outward). The glow radius R is
    // OBJECT_RADIUS * 0.6 = 38.4. Additive, raw accent colour; only the
    // piece fade scales it. Gone by 300ms - faster than the ring.
    if flash_a > 0.003 {
        list.glow_fill(centre, 32.0 * s, 38.4 * s, apply_dim(accent, dim).opacity(flash_a as f32 * alpha));
    }

    // Border ring (topmost layer, per lazer child order).
    let br = (border_size as f32) * 0.5;
    if is_hit_now {
        // `border.TransformTo(BorderColour, GradientVertical(accent.Opacity(0.5),
        // accent.Opacity(0)), 800)`: per-corner linear-space colour
        // interpolation. The whole ring is then uniformly multiplied by the
        // piece fade (`this.FadeOut(640, OutQuad)`, non-hit-lighting branch).
        let f = value_at(x, 0.0, 800.0, 0.0, 1.0, Easing::Linear) as f32;
        let top = apply_dim(Colour::lerp_linear(Colour::WHITE, accent.opacity(0.5), f), dim).opacity(alpha);
        let bottom = apply_dim(Colour::lerp_linear(Colour::WHITE, accent.opacity(0.0), f), dim).opacity(alpha);
        list.ring(centre, br * s, BORDER_THICKNESS * s, top, bottom, Blend::Alpha);
    } else {
        list.ring(centre, br * s, BORDER_THICKNESS * s, white.opacity(alpha), white.opacity(alpha), Blend::Alpha);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_slider_tick(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    position: [f32; 2],
    time: f64,
    span_index: usize,
    judged: Option<(f64, HitResult)>,
    t: f64,
    hidden: bool,
    dx: f32,
    parent_alpha: f64,
) {
    // `SliderTick.ApplyDefaultsToSelf`: `TimePreempt = (StartTime - SpanStartTime) / 2 + offset`.
    let span_duration = obj.duration / obj.span_count.max(1) as f64;
    let span_start = obj.start_time + span_index as f64 * span_duration;
    let offset = if span_index > 0 { 200.0 } else { obj.preempt * 0.66 };
    let tick_preempt = ((time - span_start) / 2.0 + offset).max(0.0);
    let appear = time - tick_preempt;
    if t < appear {
        return;
    }

    let mut alpha = value_at(t, appear, appear + 150.0, 0.0, 1.0, Easing::Linear) * parent_alpha;
    let mut scale = value_at(t, appear, appear + 600.0, 0.5, 1.0, Easing::OutElasticHalf);
    // `SliderTick` uses `HitWindows.Empty`, so `HitStateUpdateTime == min(RawTime, time) == time`.
    if let Some((jt, r)) = judged
        && t >= jt
    {
        let hit_time = time.min(jt);
        alpha *= value_at(t, hit_time, hit_time + 150.0, 1.0, 0.0, Easing::OutQuint);
        if hit_result_ext::is_hit(r) {
            // `DrawableSliderTick.cs:96`: `this.ScaleTo(Scale * 1.5f, ANIM_DURATION, Easing.Out)`.
            let scale_at_hit = value_at(hit_time, appear, appear + 600.0, 0.5, 1.0, Easing::OutElasticHalf);
            let scale_at_jt = value_at(jt, appear, appear + 600.0, 0.5, 1.0, Easing::OutElasticHalf);
            scale = value_at(t, hit_time, hit_time + 150.0, scale_at_hit, scale_at_jt * 1.5, Easing::Out);
        }
    } else if t >= time + tick_preempt {
        // `DrawableSliderTick.UpdateHitStateTransforms(Idle)`: `this.Delay(TimePreempt).FadeOut()`.
        return;
    }
    // HD tick window (`OsuModHidden.cs`: `Math.Min(tick.TimePreempt - 150, 1000)`).
    if hidden {
        let dur = (tick_preempt - HD_TICK_ANIM_DURATION).min(1000.0).max(0.0);
        alpha *= value_at(t, time - dur, time, 1.0, 0.0, Easing::Linear);
    }
    if alpha <= 0.003 {
        return;
    }

    let pos = m.pf([position[0] + dx, position[1]]);
    // Legacy: `sliderscorepoint` sprite at its authored size (maxSize = OBJECT_DIMENSIONS = 128).
    if let Some(lg) = legacy
        && let Some(tex) = lg.scorepoint
    {
        draw_legacy_sprite_clamped(
            list,
            assets.atlas,
            tex,
            pos,
            obj.scale * m.pf * scale as f32,
            0.0,
            Colour::WHITE.opacity(alpha as f32),
            Blend::Alpha,
            128.0,
        );
        return;
    }

    let size = 6.0 * obj.scale * m.pf * scale as f32;
    let border = 3.0 * obj.scale * m.pf * scale as f32;
    list.ring(pos, size, border, obj.colour.opacity(alpha as f32), obj.colour.opacity(alpha as f32), Blend::Alpha);
}

/// Repeat-arrow fade: `ApplyRepeatFadeIn` in, then the state transform of
/// `DrawableSliderRepeat.UpdateHitStateTransforms` / `OsuModHidden`:
/// - `SliderEndCircle` uses `HitWindows.Empty`, so `HitStateUpdateTime` is
///   `min(RawTime, time) == time` (`repeat.StartTime`), NOT `jt` (`RawTime`,
///   which can be up to +25ms later on 60Hz DT or much later on a late head hit).
/// - Under HD (`OsuModHidden.cs:103-104`), `sliderRepeat.FadeOut()` runs at
///   `HitStateUpdateTime == time` in all states (Idle / Hit / Miss).
/// - Under NM, `Idle` hides at `time + repeat_preempt`, while `Hit`/`Miss`
///   fade out over `[hit_time, hit_time + anim_duration]` once `t >= jt`.
#[allow(clippy::too_many_arguments)]
fn repeat_fade(
    t: f64,
    time: f64,
    repeat_preempt: f64,
    fade_start: f64,
    fade_time: f64,
    judged: Option<(f64, HitResult)>,
    anim_duration: f64,
    hidden: bool,
) -> f64 {
    if hidden && t >= time {
        return 0.0;
    }
    let mut alpha = value_at(t, fade_start, fade_start + fade_time, 0.0, 1.0, Easing::Linear);
    if let Some((jt, r)) = judged
        && t >= jt
    {
        let hit_time = time.min(jt);
        let e = if hit_result_ext::is_hit(r) { Easing::Out } else { Easing::Linear };
        alpha *= value_at(t, hit_time, hit_time + anim_duration, 1.0, 0.0, e);
    } else if t >= time + repeat_preempt {
        return 0.0;
    }
    alpha
}

#[allow(clippy::too_many_arguments)]
fn draw_repeat_arrow(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    position: [f32; 2],
    time: f64,
    judged: Option<(f64, HitResult)>,
    t: f64,
    rot: f32,
    repeat_index: usize,
    snaking_in: bool,
    hidden: bool,
    hide_circle_piece: bool,
    hit_animations: bool,
    parent_alpha: f64,
    dim: f32,
    draw_arrow: bool,
    kiai_alpha: f32,
) {
    let (j_time, j_hit) = match judged {
        Some((jt, r)) => (Some(jt), hit_result_ext::is_hit(r)),
        None => (None, false),
    };
    let span_duration = obj.duration / obj.span_count.max(1) as f64;
    let anim_duration = 300.0f64.min(span_duration);
    let repeat_preempt = if repeat_index == 0 {
        obj.preempt + span_duration
    } else {
        2.0 * span_duration
    };
    // `OsuModHidden.cs:103-104`: `sliderRepeat.FadeOut()` runs at
    // `HitStateUpdateTime == time` regardless of `State` or `RawTime` (`jt`).
    if hidden && t >= time {
        return;
    }
    let is_judged_now = j_time.is_some_and(|jt| t >= jt);
    let hit_time = j_time.map(|jt| time.min(jt)).unwrap_or(time);
    if is_judged_now {
        if t > hit_time + anim_duration {
            return;
        }
    } else if t >= time + repeat_preempt {
        return;
    }

    // `SliderEndCircle.ApplyDefaultsToSelf`:
    // - first repeat: TimePreempt = slider preempt + spanDuration; delayed
    //   preempt/3 ONLY when `SnakingIn == true`.
    // - later repeats: TimePreempt = 2 * spanDuration.
    let (fade_start, fade_time) = if repeat_index == 0 {
        let delay = if snaking_in { obj.preempt / 3.0 } else { 0.0 };
        (obj.start_time - obj.preempt + delay, 150.0f64)
    } else {
        (time - 2.0 * span_duration, 150.0f64.min(span_duration))
    };
    // `AnimationStartTime` = StartTime - TimePreempt (the repeat's lifetime
    // start): first repeat appears with the slider, later ones exactly two
    // spans before their own time. The pulse loop phases from this.
    let anim_start = if repeat_index == 0 {
        obj.start_time - obj.preempt
    } else {
        time - 2.0 * span_duration
    };
    if t < anim_start {
        return;
    }

    let pos = m.pf(position);
    let s = obj.scale * m.pf;

    // `DrawableSliderRepeat.CirclePiece`: legacy skins render an unnumbered
    // `LegacyMainCirclePiece("sliderendcircle")` (fallback `hitcircle`) under
    // the reverse arrow, fading in via `ApplyRepeatFadeIn(CirclePiece, TimeFadeIn)`,
    // fading out under HD via the slider head's HD window (`OsuModHidden.cs:98-101`,
    // which targets `CirclePiece.Alpha` directly and replaces any in-flight
    // `ApplyRepeatFadeIn` fade-in at `hd_fs`), and expanding 1.0 -> 1.4 over
    // 240ms Out on hit (unaffected by `HitAnimations`).
    let _ = hit_animations;
    if !hide_circle_piece
        && let Some(lg) = legacy.filter(|l| l.hitcircle.is_some())
        && let Some((end_circle, end_overlay)) = lg.sliderendcircle.or(lg.hitcircle)
    {
        let circle_fade_time = slider_end_circle_fade_in(obj, repeat_index, span_duration, hidden);
        let circle_piece_alpha = if hidden {
            let head_fade_in = obj.preempt * HD_FADE_IN_MULTIPLIER;
            let hd_fs = obj.start_time - obj.preempt + head_fade_in;
            let hd_dur = obj.preempt * HD_FADE_OUT_DURATION_MULTIPLIER;
            if fade_start >= hd_fs {
                // `OsuModHidden` schedules `CirclePiece.FadeOut` at `hd_fs`, clearing
                // any `ApplyRepeatFadeIn` transform starting at or after `hd_fs`.
                0.0
            } else if t < hd_fs {
                value_at(t, fade_start, fade_start + circle_fade_time, 0.0, 1.0, Easing::Linear)
            } else {
                let at_hd_fs =
                    value_at(hd_fs, fade_start, fade_start + circle_fade_time, 0.0, 1.0, Easing::Linear);
                value_at(t, hd_fs, hd_fs + hd_dur, at_hd_fs, 0.0, Easing::Linear)
            }
        } else {
            value_at(t, fade_start, fade_start + circle_fade_time, 0.0, 1.0, Easing::Linear)
        };
        let parent_hit_fade = if is_judged_now {
            let e = if j_hit { Easing::Out } else { Easing::Linear };
            value_at(t, hit_time, hit_time + anim_duration, 1.0, 0.0, e)
        } else {
            1.0
        };
        let mut circle_alpha = circle_piece_alpha * parent_hit_fade * parent_alpha;
        let mut circle_scale = 1.0f32;
        if is_judged_now && j_hit {
            circle_alpha *= value_at(t, hit_time, hit_time + 240.0, 1.0, 0.0, Easing::Linear);
            circle_scale = value_at(t, hit_time, hit_time + 240.0, 1.0, 1.4, Easing::Out) as f32;
        }
        if circle_alpha > 0.003 {
            draw_legacy_unnumbered_circle(
                assets,
                list,
                pos,
                s * circle_scale,
                obj.colour,
                circle_alpha as f32,
                dim,
                end_circle,
                end_overlay,
                lg.sliderendcircle.is_none(),
                kiai_alpha,
            );
        }
    }

    if !draw_arrow {
        return;
    }

    let alpha = repeat_fade(t, time, repeat_preempt, fade_start, fade_time, judged, anim_duration, hidden) * parent_alpha;
    if alpha <= 0.003 {
        return;
    }

    // `LegacyReverseArrow`: the skin's `reversearrow` sprite replaces the
    // whole argon assembly ONLY when `hasHitCircle` (`OsuLegacySkinTransformer.cs:206-210`).
    if let Some(lg) = legacy.filter(|l| l.hitcircle.is_some())
        && let Some(tex) = lg.reversearrow
    {
        draw_legacy_reverse_arrow_sprite(
            lg,
            tex,
            assets,
            list,
            m,
            obj,
            position,
            time,
            judged,
            t,
            rot,
            repeat_index,
            snaking_in,
            hidden,
            parent_alpha,
            dim,
        );
        return;
    }

    let mut scale = 1.0f64;
    if is_judged_now && j_hit {
        scale = value_at(t, hit_time, hit_time + anim_duration, 1.0, 1.5, Easing::Out);
    }
    // The 300ms loop pulses the whole `main` container (pill + chevrons)
    // and slides the edge piece, phased from the repeat's lifetime start.
    // On hit, `ArgonReverseArrow.Update` returns early: `main.Scale` and
    // `side.X` freeze at the values they had at the hit instant (only the
    // outer 1 -> 1.5 scale keeps going); a miss keeps pulsing while fading.
    let anim_time = if j_hit {
        j_time.map(|jt| jt.min(t) - anim_start).unwrap_or(t - anim_start)
    } else {
        t - anim_start
    };
    let pulse = pulse_at(anim_time);
    let white = apply_dim(Colour::WHITE, dim);

    // `ArgonReverseArrow.cs:42-74`: `main` (white pill + chevrons) is added
    // FIRST, and `side` (`RepeatEdge`) is added SECOND (on top).
    // White pill (40x20), rotated to the arrow direction, scaled by pulse.
    let (sr, cr) = rot.to_radians().sin_cos();
    let pill_w = 40.0 * s * pulse as f32 * scale as f32;
    let pill_h = 20.0 * s * pulse as f32 * scale as f32;
    let half_l = pill_w * 0.5 - pill_h * 0.5;
    list.capsule(
        [pos[0] - cr * half_l, pos[1] - sr * half_l],
        [pos[0] + cr * half_l, pos[1] + sr * half_l],
        pill_h * 0.5,
        white.opacity(alpha as f32),
        Blend::Alpha,
    );

    // Dark double chevron (`FontAwesome.Solid.AngleDoubleRight`, Size 16).
    let unit = s * pulse as f32 * scale as f32;
    let chev_size = 11.85 * unit;
    let chev_thickness = 11.85 * 0.094 * unit;
    let chev_col = apply_dim(obj.colour.darken(4.0), dim).opacity(alpha as f32);
    let off = 3.1 * unit;
    let p1 = [pos[0] - cr * off, pos[1] - sr * off];
    let p2 = [pos[0] + cr * off, pos[1] + sr * off];
    draw_chevron(list, p1, rot, chev_size, chev_thickness, chev_col, chev_col, Blend::Alpha);
    draw_chevron(list, p2, rot, chev_size, chev_thickness, chev_col, chev_col, Blend::Alpha);

    // Edge piece (`side`, drawn over `main`): size OUTER_GRADIENT_SIZE.
    {
        let size = OUTER_GRADIENT_SIZE * obj.scale * m.pf * scale as f32;
        let rot_deg = rot;
        let (srr, crr) = rot_deg.to_radians().sin_cos();
        let side_x = side_slide_at(anim_time);
        let shift = side_x as f32 * obj.scale * m.pf * scale as f32;
        list.image(
            assets.atlas,
            crate::draw::Region::RepeatEdge,
            [pos[0] + crr * shift, pos[1] + srr * shift],
            [size, size],
            rot_deg,
            white.opacity(alpha as f32),
            Blend::Alpha,
        );
    }
}

/// `LegacyReverseArrow` sprite draw (proxied into `DrawableSlider.OverlayElementContainer`
/// so it sits above the slider head's `CircleSprite` and below its `OverlayLayer`).
#[allow(clippy::too_many_arguments)]
fn draw_legacy_reverse_arrow_sprite(
    lg: &LegacyCache,
    tex: SkinTexture,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    position: [f32; 2],
    time: f64,
    judged: Option<(f64, HitResult)>,
    t: f64,
    rot: f32,
    repeat_index: usize,
    snaking_in: bool,
    hidden: bool,
    parent_alpha: f64,
    dim: f32,
) {
    let (j_time, j_hit) = match judged {
        Some((jt, r)) => (Some(jt), hit_result_ext::is_hit(r)),
        None => (None, false),
    };
    let span_duration = obj.duration / obj.span_count.max(1) as f64;
    let anim_duration = 300.0f64.min(span_duration);
    let repeat_preempt = if repeat_index == 0 {
        obj.preempt + span_duration
    } else {
        2.0 * span_duration
    };
    if hidden && t >= time {
        return;
    }
    let is_judged_now = j_time.is_some_and(|jt| t >= jt);
    let hit_time = j_time.map(|jt| time.min(jt)).unwrap_or(time);
    if is_judged_now {
        if t > hit_time + anim_duration {
            return;
        }
    } else if t >= time + repeat_preempt {
        return;
    }
    let (fade_start, fade_time) = if repeat_index == 0 {
        let delay = if snaking_in { obj.preempt / 3.0 } else { 0.0 };
        (obj.start_time - obj.preempt + delay, 150.0f64)
    } else {
        (time - 2.0 * span_duration, 150.0f64.min(span_duration))
    };
    let anim_start = if repeat_index == 0 {
        obj.start_time - obj.preempt
    } else {
        time - 2.0 * span_duration
    };
    if t < anim_start {
        return;
    }
    let alpha = repeat_fade(t, time, repeat_preempt, fade_start, fade_time, judged, anim_duration, hidden) * parent_alpha;
    if alpha <= 0.003 {
        return;
    }
    let pos = m.pf(position);
    let s = obj.scale * m.pf;
    // `LegacyReverseArrow.cs:87-109`: on hit, `Update` enters the hit branch
    // and only updates `arrow.Scale`, freezing `arrow.Rotation` (v1.0 wobble)
    // at its value at `jt`, while scaling from `HitStateUpdateTime == hit_time`.
    let anim_time = if j_hit {
        j_time.map(|jt| jt.min(t) - anim_start).unwrap_or(t - anim_start)
    } else {
        t - anim_start
    };
    let loop_t = anim_time.max(0.0) % 300.0;
    let old_skin = lg.version <= 1.0;
    let (mut scale, wobble) = if old_skin {
        (
            value_at(loop_t, 0.0, 300.0, 1.3, 1.0, Easing::Linear),
            value_at(loop_t, 0.0, 300.0, 5.625, -5.625, Easing::Linear) as f32,
        )
    } else {
        (value_at(loop_t, 0.0, 300.0, 1.3, 1.0, Easing::Out), 0.0)
    };
    if is_judged_now && j_hit {
        scale = value_at(t, hit_time, hit_time + anim_duration, 1.0, 1.4, Easing::Out);
    }
    draw_legacy_sprite_clamped(
        list,
        assets.atlas,
        tex,
        pos,
        s * scale as f32,
        rot + wobble,
        apply_dim(Colour::WHITE, dim).opacity(alpha as f32),
        Blend::Alpha,
        256.0, // LegacyReverseArrow: OsuHitObject.OBJECT_DIMENSIONS * 2
    );
}

/// Screen-space body geometry for a slider at time `t`: (sub-path points,
/// outer radius, border thickness). None when fully retracted.
pub fn slider_body_geometry(
    m: &Mapper,
    obj: &ObjView,
    t: f64,
    head_hit: bool,
) -> Option<(Vec<[f32; 2]>, f32, f32, f32)> {
    let appear = obj.start_time - obj.preempt;
    if t < appear {
        return None;
    }
    let alpha = ((t - appear) / obj.fade_in).clamp(0.0, 1.0) as f32;
    let (p0, p1) = snaked_range(obj, t, head_hit, true, true);
    let sub = obj.sub_path(p0, p1);
    if sub.len() < 2 {
        return None;
    }
    let len_px: f32 = sub
        .windows(2)
        .map(|w| {
            let dx = w[1][0] - w[0][0];
            let dy = w[1][1] - w[0][1];
            (dx * dx + dy * dy).sqrt()
        })
        .sum();
    if len_px < 4.0 {
        return None;
    }
    let screen_pts: Vec<[f32; 2]> = sub.iter().map(|&p| m.pf(p)).collect();
    let cap_r = (OUTER_GRADIENT_SIZE / 2.0) * obj.scale * m.pf;
    let cap_border = GRADIENT_THICKNESS * obj.scale * m.pf;
    Some((screen_pts, cap_r, cap_border, alpha))
}

fn pulse_at(loop_time: f64) -> f64 {
    let total = 300.0;
    let cur = if loop_time < 0.0 { 0.0 } else { loop_time % total };
    if cur < 35.0 {
        value_at(cur, 0.0, 35.0, 1.0, 1.3, Easing::Out)
    } else {
        value_at(cur, 35.0, 285.0, 1.3, 1.0, Easing::Out)
    }
}

/// `side.X` slide in `ArgonReverseArrow.Update`: local X (the aim direction)
/// slides 0 -> -12 over 35ms (Out), back over 250ms (Out), cycling every
/// 300ms - i.e. OUT of the body, opposite the aim.
fn side_slide_at(loop_time: f64) -> f64 {
    let total = 300.0;
    let cur = if loop_time < 0.0 { 0.0 } else { loop_time % total };
    if cur < 35.0 {
        value_at(cur, 0.0, 35.0, 0.0, -12.0, Easing::Out)
    } else {
        value_at(cur, 35.0, 285.0, -12.0, 0.0, Easing::Out)
    }
}

/// Repeat-arrow anchor for one frame, porting
/// `DrawableSliderRepeat.UpdateSnakingPosition`: the arrow rides the snaked
/// body tip (end repeats at the snake end, head repeats at its start) and
/// aims at the nearest curve point distinct from that tip (framework
/// `Precision.AlmostEquals`, 1e-3 per axis). Hit repeats freeze in place -
/// and since every repeat is judged while the body is at full extent, the
/// frozen anchor is the fully-extended path end. Returns `(position, aim
/// rotation in degrees)` where `aim` is `None` when `curve.Count < 2` so
/// callers do not poison `hasRotation` on frame 0 (`p1 == 0`).
fn repeat_anchor(obj: &ObjView, p0: f64, p1: f64, at_end: bool, frozen: bool) -> ([f32; 2], Option<f32>) {
    if !frozen {
        let sub = obj.sub_path(p0, p1);
        if !sub.is_empty() {
            let tip = if at_end { sub[sub.len() - 1] } else { sub[0] };
            if sub.len() < 2 {
                return (tip, None);
            }
            // Walk inward from the tip along the current curve.
            let len = sub.len() as isize;
            let mut i = if at_end { len - 2 } else { 1 };
            while i >= 0 && i < len {
                let p = sub[i as usize];
                if (p[0] - tip[0]).abs() > 1e-3 || (p[1] - tip[1]).abs() > 1e-3 {
                    let rot = (p[1] - tip[1]).atan2(p[0] - tip[0]).to_degrees();
                    return (tip, Some(rot));
                }
                i += if at_end { -1 } else { 1 };
            }
            // Degenerate / collapsed slice (e.g. frame 0 `p0 == p1 == 0` or
            // fully retracted `p0 == p1 == 1`): return `None` so callers keep
            // the previous rotation and never poison `repeat_rots` with `0°`.
            return (tip, None);
        }
    }
    // Frozen (hit) repeat, or no drawable body: the full-path end.
    let n = obj.slider_points.len();
    if n < 2 {
        return (obj.position, None);
    }
    let (a, b) = if at_end {
        (obj.slider_points[n - 1], obj.slider_points[n - 2])
    } else {
        (obj.slider_points[0], obj.slider_points[1])
    };
    (
        [obj.position[0] + a[0], obj.position[1] + a[1]],
        Some((b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beatmap_custom_colour_last_wins_and_beats_skin() {
        let customs = vec![
            ("SliderBorder".to_string(), [1, 2, 3]),
            ("SliderBorder".to_string(), [4, 5, 6]),
            ("SliderTrackOverride".to_string(), [7, 8, 9]),
        ];
        assert_eq!(
            beatmap_colour(&customs, "SliderBorder"),
            Some(Colour::rgba_bytes(4, 5, 6, 255))
        );
        assert_eq!(
            beatmap_colour(&customs, "SliderTrackOverride"),
            Some(Colour::rgba_bytes(7, 8, 9, 255))
        );
        // Not in `[Colours]` -> the caller falls back to the user skin.
        assert_eq!(beatmap_colour(&customs, "SpinnerBackground"), None);
    }

    #[test]
    fn results_fade_in_starts_only_after_gameplay_is_gone() {
        let (fo, fi) = (21, 27);
        assert_eq!(results_handover_alpha(0, fo, fi), (1.0, 0.0));
        let (g, r) = results_handover_alpha(fo - 1, fo, fi);
        assert!(g > 0.0 && g < 0.1 && r == 0.0);
        assert_eq!(results_handover_alpha(fo, fo, fi), (0.0, 0.0));
        let (g, r) = results_handover_alpha(fo + fi, fo, fi);
        assert_eq!(g, 0.0);
        assert!((r - 1.0).abs() < 1e-5);
        assert_eq!(results_handover_alpha(0, 0, 0), (0.0, 1.0));
    }

    /// break_lighten_at:前奏常亮 → gameplay 起点淡回 → break 淡入 →
    /// break �?end-325)淡出 �?曲末再淡�?边沿 800ms OutQuint�?
    #[test]
    fn break_lighten_edges() {
        // 晚开的谱�?两物�?10000..10100 / 15000..15100,
        // break [11000, 13000)(�?50 生效)�?
        let breaks = [(11000.0, 13000.0)];
        let (first, last) = (Some(10000.0), Some(15100.0));
        let at = |t: f64| break_lighten_at(&breaks, first, last, t);
        // 前奏(< first-2000 = 8000)全亮。
        assert_eq!(at(0.0), 0.3);
        // gameplay 起点 8000 开始 800ms 淡回;10000 早已完成 → 0。
        assert_eq!(at(10000.0), 0.0);
        // break 内部(11000 + 800 缓动结束)全亮。
        assert!((at(12000.0) - 0.3).abs() < 1e-6);
        // 尾沿 12675(= 13000-325)后 800ms 渐落;14000 已落回 0。
        assert!((at(14000.0)).abs() < 1e-6);
        // 曲末 15100 之后重新淡入到 0.3。
        assert!((at(17000.0) - 0.3).abs() < 1e-6);
        // 短于 650ms 的 break 无效,不产生任何边沿。
        let short = [(11000.0, 11500.0)];
        assert_eq!(break_lighten_at(&short, first, last, 11200.0), 0.0);
    }

    /// 应用方向:bg_opacity 是亮�?1 - DimLevel),休息段减�?= 暗度�?
    /// 0.3 = 亮度**�?* 0.3 封顶 —�?曾经写反成减,画面反而变暗�?
    #[test]
    fn break_lighten_brightens() {
        let full = break_lighten_at(&[(11000.0, 13000.0)], Some(10000.0), Some(15100.0), 12000.0);
        assert!((full - 0.3).abs() < 1e-6);
        // 亮度 0.3(暗度 0.7,lazer 默认)+ 0.3 → 0.6,变亮。
        assert!((0.3 + full - 0.6).abs() < 1e-6);
        // 高亮度封顶 1.0,不越界。
        assert!((0.8 + full).min(1.0) == 1.0);
    }

    /// L-shaped path: head (0,0) -> corner (100,0) -> end (100,100), slider
    /// positioned at (100,100) in playfield coords.
    fn test_slider(spans: usize) -> ObjView {
        ObjView {
            index: 0,
            kind: ObjKind::Slider,
            start_time: 1000.0,
            end_time: 1000.0 + spans as f64 * 250.0,
            position: [100.0, 100.0],
            end_position: [200.0, 200.0],
            radius: 36.0,
            scale: 1.0,
            preempt: 450.0,
            fade_in: 400.0,
            new_combo: true,
            colour: Colour::WHITE,
            combo_index: 0,
            combo_colour_index: 0,
            number: 1,
            slider_points: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]],
            slider_cum: vec![0.0, 100.0, 200.0],
            slider_len: 200.0,
            body_points: Vec::new(),
            body_cum: Vec::new(),
            body_len: 200.0,
            slider_distance: 200.0,
            span_count: spans,
            duration: spans as f64 * 250.0,
            nested: Vec::new(),
            spins_required: 0.0,
            maximum_bonus_spins: 0,
            head_judged: None,
            body_judged: None,
            shake_times: Vec::new(),
            follow_events: Vec::new(),
            tracking_events: Vec::new(),
        }
    }

    /// `DrawableHitCircle.shakeContainer` sits inside the CS-scaled
    /// container, so the 8px waveform is multiplied by the object's
    /// `Scale`. `DrawableSlider.shakeContainer` does not: the body, ticks,
    /// repeats and tail move the raw 8 playfield units.
    #[test]
    fn note_lock_shake_scales_head_not_body() {
        let mut obj = test_slider(1);
        obj.shake_times = vec![1000.0];
        obj.scale = 0.5;
        assert!((shake_dx(&obj, 1000.0) - 0.0).abs() < 1e-6);
        assert!((shake_dx(&obj, 1015.0) - 4.0).abs() < 1e-6);
        assert!((shake_dx(&obj, 1045.0) + 4.0).abs() < 1e-6);
        assert!((shake_dx(&obj, 1120.0) - 0.0).abs() < 1e-6);
        assert!((slider_body_shake_dx(&obj, 1015.0) - 8.0).abs() < 1e-6);
        assert!((slider_body_shake_dx(&obj, 1045.0) + 8.0).abs() < 1e-6);
    }

    /// Hidden mod windows, locked against `OsuModHidden`:
    /// fade-in 0.4 * preempt (non-sliders; sliders keep the default),
    /// fade-out linear over the last `0.3 * preempt` starting
    /// `fade_in` after the lifetime start.
    #[test]
    fn hd_windows_match_osu_mod_hidden() {
        // Circle, preempt 1000, HD fade-in 400.
        let mut circle = test_slider(1);
        circle.kind = ObjKind::Circle;
        circle.preempt = 1000.0;
        assert!((hd_fade_in(&circle) - 400.0).abs() < 1e-9);

        // Slider keeps the default fade-in.
        let slider = test_slider(1);
        assert!((hd_fade_in(&slider) - 400.0).abs() < 1e-9);
        let mut short_preempt_slider = test_slider(1);
        short_preempt_slider.preempt = 450.0;
        short_preempt_slider.fade_in = 311.0;
        assert!((hd_fade_in(&short_preempt_slider) - 311.0).abs() < 1e-9);

        // Circle fade-out window [start - 1000 + 400, + 300] = [9400, 9700].
        let fo = |t| hd_fade_out(1000.0, 10000.0, 400.0, t);
        assert!((fo(9200.0) - 1.0).abs() < 1e-9);
        assert!((fo(9400.0) - 1.0).abs() < 1e-9);
        assert!((fo(9550.0) - 0.5).abs() < 1e-9);
        assert!((fo(9700.0) - 0.0).abs() < 1e-9);
        assert!((fo(9900.0) - 0.0).abs() < 1e-9);
    }

    /// While snaking in, the end arrow rides the tip and aims back along the
    /// snaked body (`UpdateSnakingPosition` searches inward from the tip).
    #[test]
    fn end_arrow_rides_snake_tip() {
        let obj = test_slider(2);
        // Half-snaked: tip at the corner (100,0)+offset; the body behind it
        // runs toward the head (-x), so the arrow aims 180 degrees.
        let (pos, rot) = repeat_anchor(&obj, 0.0, 0.5, true, false);
        assert!((pos[0] - 200.0).abs() < 0.6 && (pos[1] - 100.0).abs() < 0.6, "pos {:?}", pos);
        assert!((rot.unwrap() - 180.0).abs() < 0.1, "rot {:?}", rot);
        // Fully snaked: tip at the end, aiming back up along -y.
        let (pos, rot) = repeat_anchor(&obj, 0.0, 1.0, true, false);
        assert!((pos[0] - 200.0).abs() < 0.6 && (pos[1] - 200.0).abs() < 0.6, "pos {:?}", pos);
        assert!((rot.unwrap() + 90.0).abs() < 0.1, "rot {:?}", rot);
    }

    /// A head repeat aims into the path from wherever the snaked body starts;
    /// during snaking-out that start retracts away from the head.
    #[test]
    fn head_arrow_follows_snaked_start() {
        let obj = test_slider(3);
        // Fully snaked: arrow at the head aiming +x along the body.
        let (pos, rot) = repeat_anchor(&obj, 0.0, 1.0, false, false);
        assert!((pos[0] - 100.0).abs() < 0.6 && (pos[1] - 100.0).abs() < 0.6, "pos {:?}", pos);
        assert!(rot.unwrap().abs() < 0.1, "rot {:?}", rot);
        // Snaking out from the head: start retracted to the corner (100,0),
        // body continues toward (100,100) -> aims +90.
        let (pos, rot) = repeat_anchor(&obj, 0.5, 1.0, false, false);
        assert!((pos[0] - 200.0).abs() < 0.6 && (pos[1] - 100.0).abs() < 0.6, "pos {:?}", pos);
        assert!((rot.unwrap() - 90.0).abs() < 0.1, "rot {:?}", rot);
    }

    /// Hit repeats freeze on the fully-extended path end regardless of the
    /// current snaked range.
    #[test]
    fn hit_arrow_freezes_at_full_end() {
        let obj = test_slider(2);
        // Frozen head repeat: stays at the head aiming into the path.
        let (pos, rot) = repeat_anchor(&obj, 0.5, 1.0, false, true);
        assert!((pos[0] - 100.0).abs() < 0.6 && (pos[1] - 100.0).abs() < 0.6, "pos {:?}", pos);
        assert!(rot.unwrap().abs() < 0.1, "rot {:?}", rot);
        // Frozen end repeat: stays at the full end.
        let (pos, _) = repeat_anchor(&obj, 0.0, 0.5, true, true);
        assert!((pos[0] - 200.0).abs() < 0.6 && (pos[1] - 200.0).abs() < 0.6, "pos {:?}", pos);
    }

    /// Degenerate fully-retracted body (p0 == p1): `sub_path` collapses to 1
    /// point (`curve.Count < 2`), so `repeat_anchor` returns `(tip, None)`
    /// without poisoning `repeat_rots`.
    #[test]
    fn degenerate_body_collapses_to_tip() {
        let obj = test_slider(2);
        let (pos, rot) = repeat_anchor(&obj, 1.0, 1.0, true, false);
        assert!((pos[0] - 200.0).abs() < 0.6 && (pos[1] - 200.0).abs() < 0.6, "pos {:?}", pos);
        assert_eq!(rot, None);
    }

    /// `OsuCursorContainer` + `SkinnableCursor` / `LegacyCursor` expand timing:
    /// exact replay timestamps (matching `FrameStabilityContainer` sub-step
    /// dispatch), `downCount` overlap semantics, `CursorExpand: 0` on both
    /// legacy and Argon fallback cursors, and stateless determinism under
    /// repeated or backward timestamps.
    #[test]
    fn cursor_expand_matches_lazer_exact_timestamps() {
        use osu_replay_judge::replay::ReplayFrame;

        let frames = vec![
            ReplayFrame { time: 33900.0, position: (160.0, 136.0), left: false, right: true, smoke: false },
            // Second key pressed at 33986ms while right is still held (downCount 1 -> 2).
            ReplayFrame { time: 33986.0, position: (162.9, 136.3), left: true, right: true, smoke: false },
            // Right released while left is still held (downCount 2 -> 1: MUST NOT contract).
            ReplayFrame { time: 34189.0, position: (252.0, 84.7), left: true, right: false, smoke: false },
            // Left released (downCount 1 -> 0: Contract starts from exact scale at 34219).
            ReplayFrame { time: 34219.0, position: (267.0, 66.0), left: false, right: false, smoke: false },
        ];
        let actions = crate::game::build_cursor_actions(&frames);
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0].kind, crate::game::CursorActionKind::Expand);
        assert_eq!(actions[0].time, 33900.0);
        assert_eq!(actions[1].kind, crate::game::CursorActionKind::Expand);
        assert_eq!(actions[1].time, 33986.0);
        assert_eq!(actions[2].kind, crate::game::CursorActionKind::Contract);
        assert_eq!(actions[2].time, 34219.0);

        // At 60fps draw time 34000.0 (14ms after the 33986.0 press), Argon
        // expand has already progressed to ~1.054 rather than collapsing to 1.000.
        let expected_34000 = value_at(34000.0, 33986.0, 34386.0, 1.0, 1.2, Easing::OutElasticHalf);
        let got_34000 = cursor_expand_at(&actions, 34000.0, 1.0, false, true);
        assert!((got_34000 - expected_34000).abs() < 1e-12);
        assert!(got_34000 > 1.05 && got_34000 < 1.06, "got {got_34000}");

        // Releasing right at 34189 while left is held does not contract.
        let expected_34200 = value_at(34200.0, 33986.0, 34386.0, 1.0, 1.2, Easing::OutElasticHalf);
        assert!((cursor_expand_at(&actions, 34200.0, 1.0, false, true) - expected_34200).abs() < 1e-12);

        // After releasing left at 34219, contract eases from exact scale at 34219 -> 1.0 over 400ms OutQuad.
        let scale_at_rel = value_at(34219.0, 33986.0, 34386.0, 1.0, 1.2, Easing::OutElasticHalf);
        let expected_34319 = value_at(34319.0, 34219.0, 34619.0, scale_at_rel, 1.0, Easing::OutQuad);
        assert!((cursor_expand_at(&actions, 34319.0, 1.0, false, true) - expected_34319).abs() < 1e-12);

        // Legacy cursor: 1.0 -> 1.3 over 100ms Out, Contract over 100ms Out.
        let expected_leg = value_at(34000.0, 33986.0, 34086.0, 1.0, 1.3, Easing::Out);
        assert!((cursor_expand_at(&actions, 34000.0, 1.0, true, true) - expected_leg).abs() < 1e-12);

        // `CursorExpand: 0` disables expand for BOTH legacy and Argon fallback cursors.
        assert_eq!(cursor_expand_at(&actions, 34000.0, 1.0, true, false), 1.0);
        assert_eq!(cursor_expand_at(&actions, 34000.0, 1.0, false, false), 1.0);

        // Repeated / backward timestamps evaluate identically (no double-trigger).
        assert_eq!(cursor_expand_at(&actions, 34000.0, 1.0, false, true), got_34000);
        assert_eq!(cursor_expand_at(&actions, 33800.0, 1.0, false, true), 1.0);
        assert_eq!(cursor_expand_at(&actions, 34000.0, 1.0, false, true), got_34000);
    }

    /// Sub-frame release+repress and same-frame `Left -> Right` alternation
    /// (as emitted by `OsuAutoGenerator` on fast patterns) are both preserved
    /// in exact `RulesetInputManager` release-before-press order.
    #[test]
    fn cursor_actions_preserve_subframe_repress_and_same_frame_alt() {
        use osu_replay_judge::replay::ReplayFrame;

        let frames = vec![
            ReplayFrame { time: 1000.0, position: (100.0, 100.0), left: true, right: false, smoke: false },
            // Sub-frame release + repress of Left within 8ms (< 16.67ms 60fps frame).
            ReplayFrame { time: 1004.0, position: (100.0, 100.0), left: false, right: false, smoke: false },
            ReplayFrame { time: 1008.0, position: (120.0, 100.0), left: true, right: false, smoke: false },
            // Same-frame release Left + press Right: Expand supersedes Contract.
            ReplayFrame { time: 1050.0, position: (140.0, 100.0), left: false, right: true, smoke: false },
            // Both released at 1200.
            ReplayFrame { time: 1200.0, position: (160.0, 100.0), left: false, right: false, smoke: false },
        ];
        let actions = crate::game::build_cursor_actions(&frames);
        let summary: Vec<(f64, crate::game::CursorActionKind)> =
            actions.iter().map(|e| (e.time, e.kind)).collect();
        assert_eq!(
            summary,
            vec![
                (1000.0, crate::game::CursorActionKind::Expand),
                (1004.0, crate::game::CursorActionKind::Contract),
                (1008.0, crate::game::CursorActionKind::Expand),
                (1050.0, crate::game::CursorActionKind::Expand),
                (1200.0, crate::game::CursorActionKind::Contract),
            ]
        );
    }

    #[test]
    fn cursor_flash_tint_curve_and_retrigger() {
        use osu_replay_judge::engine::Action;
        let blocked = vec![(1000.0, Action::Left), (1300.0, Action::Left)];
        let red = Colour::rgb(1.0, 0.0, 0.0);

        assert_eq!(cursor_flash_tint_at(&blocked, 999.0), Colour::WHITE);
        assert_eq!(cursor_flash_tint_at(&blocked, 1000.0), red);

        let expected_mid =
            Colour::lerp_linear(red, Colour::WHITE, Easing::OutQuint.apply(0.5) as f32);
        let at_200 = cursor_flash_tint_at(&blocked, 1200.0);
        let expected_200 =
            Colour::lerp_linear(red, Colour::WHITE, Easing::OutQuint.apply(0.2) as f32);
        assert!((at_200.g - expected_200.g).abs() < 1e-5);
        assert!((at_200.b - expected_200.b).abs() < 1e-5);

        // Retrigger at 1300 resets back to pure red.
        assert_eq!(cursor_flash_tint_at(&blocked, 1300.0), red);
        let at_1800 = cursor_flash_tint_at(&blocked, 1800.0);
        assert!((at_1800.g - expected_mid.g).abs() < 1e-5);
        assert!((at_1800.b - expected_mid.b).abs() < 1e-5);

        assert_eq!(cursor_flash_tint_at(&blocked, 2300.0), Colour::WHITE);
        assert_eq!(cursor_flash_tint_at(&blocked, 2500.0), Colour::WHITE);
    }

    #[test]
    fn ripples_skip_blocked_presses_and_keep_smoke() {
        use crate::game::KeyTransition;
        use osu_replay_judge::engine::Action;

        let transitions = vec![
            // dt==0 double press on Left: first accepted, second blocked.
            KeyTransition { time: 1000.0, pressed: true, position: [100.0, 100.0] },
            KeyTransition { time: 1000.0, pressed: false, position: [100.0, 100.0] },
            KeyTransition { time: 1000.0, pressed: true, position: [100.0, 100.0] },
            // Later single blocked press.
            KeyTransition { time: 1500.0, pressed: true, position: [200.0, 100.0] },
        ];
        let blocked = vec![(1000.0, Action::Left), (1500.0, Action::Left)];

        assert!(!is_ripple_blocked(&transitions, 0, &blocked, Action::Left));
        assert!(is_ripple_blocked(&transitions, 2, &blocked, Action::Left));
        assert!(is_ripple_blocked(&transitions, 3, &blocked, Action::Left));
        // Smoke uses `action = None` in `draw_ripples`, so it is never filtered.
        assert!(!is_ripple_blocked(&transitions, 3, &blocked, Action::Right));
    }

    /// Argon trail parts must keep their birth `p.scale` instead of resizing
    /// with live `cursor_expand`, and `draw_ripples` must render on the exact
    /// press frame `t == ev.time` (not skipped for 1 frame by stale `last_t`).
    #[test]
    fn argon_trail_keeps_birth_scale_and_ripples_render_on_press_frame() {
        let map = "osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate: 5
CircleSize: 4
OverallDifficulty: 8
ApproachRate: 9
SliderMultiplier: 1.4
SliderTickRate: 1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,100,1000,1,0,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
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

        let mut scene = SceneState::new(&game, 1280, 720);
        // Push an older Argon trail part born while expanded (scale 1.2), then
        // shrink live `cursor_expand` to 1.0 and verify the glow quad still
        // reflects the birth scale 1.2 (not 1.0).
        scene.trail.push(TrailPart {
            pos: [640.0, 360.0],
            time: 990.0,
            scale: 1.2,
            rotation: 0.0,
        });
        scene.cursor_expand = 1.0;
        let mut list = DrawList::new();
        scene.draw_trail(&mut list, &assets, 1000.0, 1.0, Colour::WHITE);
        assert_eq!(list.vertices.len(), 4, "expected 1 Argon trail glow quad");
        let half_w = (list.vertices[1].pos[0] - list.vertices[0].pos[0]) * 0.5;
        let expected_r = ARGON_TRAIL_UNITS * 0.5 * scene.mapper.pf * 1.2 * scene.cursor_size;
        assert!(
            (half_w - expected_r).abs() < 0.01,
            "Argon trail radius {half_w} should match birth scale radius {expected_r} (not live cursor_expand 1.0)"
        );

        // `draw_ripples` at exact press timestamp `t == 1000.0` (while
        // `scene.last_t` is still NEG_INFINITY) must emit the ripple ring
        // immediately on that frame.
        let mut rlist = DrawList::new();
        scene.draw_ripples(&game, &mut rlist, &assets, 1000.0, Colour::WHITE);
        assert_eq!(rlist.vertices.len(), 4, "ripple must render on exact press frame t == 1000.0");
    }

    /// Stateless `FollowCircle` evaluators (`ArgonFollowCircle` &
    /// `LegacyFollowCircle`): exact press/release/tick/break/end transitions
    /// plus `O(log M)` bounded evaluation on a 5,000-tick Aspire-style slider.
    #[test]
    fn follow_circle_exact_and_bounded_on_dense_aspire_slider() {
        use crate::game::{FollowEvent, FollowEventKind};

        let mut obj = test_slider(1);
        obj.start_time = 1000.0;
        obj.end_time = 2000.0;
        obj.follow_events = vec![
            FollowEvent { time: 1000.0, raw_time: 1000.0, kind: FollowEventKind::Press },
            FollowEvent { time: 1400.0, raw_time: 1400.0, kind: FollowEventKind::Tick },
            FollowEvent { time: 1700.0, raw_time: 1700.0, kind: FollowEventKind::Release },
            FollowEvent { time: 1800.0, raw_time: 1800.0, kind: FollowEventKind::Break },
            FollowEvent { time: 2000.0, raw_time: 2000.0, kind: FollowEventKind::End },
        ];

        // Before press: idle (1.0, 0.0).
        assert_eq!(argon_follow_circle_at(&obj, 999.0), (1.0, 0.0));
        assert_eq!(legacy_follow_circle_at(&obj, 999.0), (1.0, 0.0));

        // 150ms into Press: Argon eases 1 -> FOLLOW_AREA over 300ms OutQuint.
        let (as_150, aa_150) = argon_follow_circle_at(&obj, 1150.0);
        assert!((as_150 - value_at(1150.0, 1000.0, 1300.0, 1.0, FOLLOW_AREA as f64, Easing::OutQuint)).abs() < 1e-12);
        assert!((aa_150 - value_at(1150.0, 1000.0, 1300.0, 0.0, 1.0, Easing::OutQuint)).abs() < 1e-12);

        // At 1440ms (40ms after Tick at 1400): Argon peaks at FOLLOW_AREA * 1.08.
        let (as_tick, aa_tick) = argon_follow_circle_at(&obj, 1440.0);
        assert!((as_tick - FOLLOW_AREA as f64 * 1.08).abs() < 1e-9);
        assert!((aa_tick - 1.0).abs() < 1e-9);

        // Legacy: Tick at 1400 snaps 2.2 -> 2.0 over 200ms Linear; Release at 1700 is a no-op;
        // Break at 1800 flashes 2.0 -> 4.0 and fades 1.0 -> 0.0 over 100ms Linear.
        let (ls_1450, la_1450) = legacy_follow_circle_at(&obj, 1450.0);
        assert!((ls_1450 - 2.15).abs() < 1e-9);
        assert!((la_1450 - 1.0).abs() < 1e-9);
        let (ls_1750, la_1750) = legacy_follow_circle_at(&obj, 1750.0);
        assert!((ls_1750 - 2.0).abs() < 1e-9, "LegacyFollowCircle.OnSliderRelease is a no-op");
        assert!((la_1750 - 1.0).abs() < 1e-9);
        let (ls_1850, la_1850) = legacy_follow_circle_at(&obj, 1850.0);
        assert!((ls_1850 - 3.0).abs() < 1e-9);
        assert!((la_1850 - 0.5).abs() < 1e-9);

        // Dense Aspire stress check: 5,000 ticks spaced 10ms apart.
        let mut aspire = test_slider(1);
        aspire.start_time = 0.0;
        aspire.end_time = 60_000.0;
        aspire.follow_events.push(FollowEvent { time: 0.0, raw_time: 0.0, kind: FollowEventKind::Press });
        for k in 1..=5000 {
            aspire.follow_events.push(FollowEvent { time: k as f64 * 10.0, raw_time: k as f64 * 10.0, kind: FollowEventKind::Tick });
        }
        let t0 = std::time::Instant::now();
        for f in 0..1000 {
            let t = 5000.0 + f as f64 * 16.666;
            let (s, a) = argon_follow_circle_at(&aspire, t);
            assert!(s >= FOLLOW_AREA as f64 * 0.99 && (a - 1.0).abs() < 1e-6);
            let (ls, la) = legacy_follow_circle_at(&aspire, t);
            assert!(ls >= 2.0 && ls <= 2.21 && (la - 1.0).abs() < 1e-6);
        }
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(50),
            "1000 frames on 5000-tick slider took {:?}",
            t0.elapsed()
        );
    }

    /// `ArgonFollowCircle` (`sh_Masking.h`): the 4-unit additive border band
    /// replaces `circleFill` rather than stacking on top of it, so the inner
    /// `0.3 * fa` disc must stop at `fr - border` (never `1.3 * fa` on the rim).
    #[test]
    fn argon_follow_circle_disc_does_not_overlap_additive_border() {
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
100,200,1000,2,0,L|300:200,1,200
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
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

        let mut scene = SceneState::new(&game, 1280, 720);
        let obj = &game.objects[0];
        let mut list = DrawList::new();
        // Mid-slider (t = 1400ms): follow circle is fully expanded (scale = FOLLOW_AREA, alpha = 1.0).
        scene.draw_slider(&assets, &mut list, obj, 1400.0, 16.0, 0.0);

        let expected_fr = 64.0 * obj.scale * FOLLOW_AREA * scene.mapper.pf;
        let expected_border = 4.0 * obj.scale * scene.mapper.pf * FOLLOW_AREA;
        let expected_inner = expected_fr - expected_border;

        // Locate the follow-circle additive ring (MODE_RING = 1.0, outer radius = expected_fr)
        // and the immediately preceding inner disc (MODE_DISC = 2.0).
        let ring_quad = list
            .vertices
            .chunks_exact(4)
            .position(|q| (q[0].aux[0] - 1.0).abs() < 1e-4 && (q[0].aux[1] - expected_fr).abs() < 0.05)
            .expect("expected ArgonFollowCircle ring quad");
        assert!(ring_quad > 0, "expected inner disc quad immediately before follow-circle ring");
        let disc = &list.vertices[(ring_quad - 1) * 4..ring_quad * 4];
        let ring = &list.vertices[ring_quad * 4..(ring_quad + 1) * 4];

        assert!((disc[0].aux[0] - 2.0).abs() < 1e-4, "expected MODE_DISC before ring");
        assert!(
            (disc[0].aux[1] - expected_inner).abs() < 0.05,
            "inner disc radius {} must equal fr - border ({})",
            disc[0].aux[1],
            expected_inner
        );
        assert!((ring[0].aux[2] - expected_border).abs() < 0.05);
        assert!((disc[0].color[3] - 0.3).abs() < 1e-3, "inner disc alpha should be 0.3");
        assert!((ring[0].color[3] - 1.0).abs() < 1e-3, "border ring alpha should be 1.0");
    }

    /// `ArgonSliderBall` (`sh_Masking.h`): the `GRADIENT_THICKNESS` white border
    /// replaces the inner gradient fill rather than compositing on top of it, so
    /// during fade-in (`ball_alpha < 1`) the inner disc must stop at
    /// `ball_r - ball_border` to avoid double-blending or tinting the white ring.
    #[test]
    fn argon_slider_ball_fill_does_not_overlap_border_ring() {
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
100,200,1000,2,0,L|300:200,1,200
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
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

        let mut scene = SceneState::new(&game, 1280, 720);
        let obj = &game.objects[0];
        let mut list = DrawList::new();
        // Early in the slider (t = 1040ms): ArgonSliderBall is mid fade-in (200ms OutQuint).
        scene.draw_slider(&assets, &mut list, obj, 1040.0, 16.0, 0.0);

        let expected_ball_r = OUTER_GRADIENT_SIZE * 0.5 * obj.scale * scene.mapper.pf;
        let expected_border = GRADIENT_THICKNESS * obj.scale * scene.mapper.pf;
        let expected_inner = expected_ball_r - expected_border;
        let expected_alpha = value_at(1040.0, 1000.0, 1200.0, 0.0, 1.0, Easing::OutQuint) as f32;

        let ring_quad = list
            .vertices
            .chunks_exact(4)
            .position(|q| {
                (q[0].aux[0] - 1.0).abs() < 1e-4
                    && (q[0].aux[1] - expected_ball_r).abs() < 0.05
                    && (q[0].aux[2] - expected_border).abs() < 0.05
            })
            .expect("expected ArgonSliderBall border ring quad");
        assert!(ring_quad > 0, "expected inner fill disc immediately before ball border ring");
        let disc = &list.vertices[(ring_quad - 1) * 4..ring_quad * 4];
        let ring = &list.vertices[ring_quad * 4..(ring_quad + 1) * 4];

        assert!((disc[0].aux[0] - 2.0).abs() < 1e-4, "expected MODE_DISC before ball border ring");
        assert!(
            (disc[0].aux[1] - expected_inner).abs() < 0.05,
            "ball inner disc radius {} must equal ball_r - border ({})",
            disc[0].aux[1],
            expected_inner
        );
        assert!((disc[0].color[3] - expected_alpha).abs() < 1e-3);
        assert!((ring[0].color[3] - expected_alpha).abs() < 1e-3);
    }

    /// `FollowCircle.cs` + `TargetGroupingTransformTracker.AddTransform`:
    /// when a slider tail hits early (~36ms tail leniency), `OnSliderEnd` is
    /// scheduled at `end_time`. A subsequent `Release` before `end_time` cancels
    /// `OnSliderEnd` in Argon (which adds Scale+Alpha transforms on release),
    /// but leaves `OnSliderEnd` intact in Legacy (whose `OnSliderRelease` is empty).
    #[test]
    fn follow_circle_tail_leniency_release_matches_transform_overwrite_rules() {
        use crate::game::{FollowEvent, FollowEventKind, NestedView};

        let mut obj = test_slider(1);
        obj.start_time = 1000.0;
        obj.end_time = 2000.0;
        obj.nested.push(NestedView {
            kind: NestedKind::Tail,
            time: 2000.0,
            position: [300.0, 200.0],
            span_index: 0,
            path_progress: 1.0,
            judged: Some((1964.0, HitResult::SliderTailHit)),
        });
        obj.follow_events = vec![
            FollowEvent { time: 1000.0, raw_time: 1000.0, kind: FollowEventKind::Press },
            FollowEvent { time: 1980.0, raw_time: 1980.0, kind: FollowEventKind::Release },
            FollowEvent { time: 2000.0, raw_time: 2000.0, kind: FollowEventKind::End },
        ];

        // Argon: Release at 1980ms overwrites Scale+Alpha and cancels End@2000ms,
        // so at t = 2050ms it keeps expanding toward 2.4 * 1.2 instead of shrinking to 1.0.
        let (as_2050, aa_2050) = argon_follow_circle_at(&obj, 2050.0);
        let expected_as = value_at(2050.0, 1980.0, 2130.0, FOLLOW_AREA as f64, FOLLOW_AREA as f64 * 1.2, Easing::OutQuint);
        let expected_aa = value_at(2050.0, 1980.0, 2130.0, 1.0, 0.0, Easing::OutQuint);
        assert!((as_2050 - expected_as).abs() < 1e-6, "argon scale {as_2050} != {expected_as}");
        assert!((aa_2050 - expected_aa).abs() < 1e-6, "argon alpha {aa_2050} != {expected_aa}");

        // Legacy: OnSliderRelease is empty, so End@2000ms still runs (2.0 -> 1.6 Out, 1 -> 0 In).
        let (ls_2100, la_2100) = legacy_follow_circle_at(&obj, 2100.0);
        let expected_ls = value_at(2100.0, 2000.0, 2200.0, 2.0, 1.6, Easing::Out);
        let expected_la = value_at(2100.0, 2000.0, 2200.0, 1.0, 0.0, Easing::In);
        assert!((ls_2100 - expected_ls).abs() < 1e-6, "legacy scale {ls_2100} != {expected_ls}");
        assert!((la_2100 - expected_la).abs() < 1e-6, "legacy alpha {la_2100} != {expected_la}");
    }

    /// `OnSliderTick` never modifies `Alpha`: after a `Break` (legacy) or
    /// `Release` (argon), a later `Tick` must NOT make the backward scan seed
    /// `alpha = 1.0`.
    #[test]
    fn follow_circle_tick_does_not_fabricate_alpha_after_break_or_release() {
        use crate::game::{FollowEvent, FollowEventKind};

        let mut obj = test_slider(1);
        obj.start_time = 0.0;
        obj.end_time = 2000.0;
        obj.follow_events = vec![
            FollowEvent { time: 0.0, raw_time: 0.0, kind: FollowEventKind::Press },
            FollowEvent { time: 400.0, raw_time: 400.0, kind: FollowEventKind::Release },
            FollowEvent { time: 420.0, raw_time: 420.0, kind: FollowEventKind::Break },
            FollowEvent { time: 450.0, raw_time: 450.0, kind: FollowEventKind::Tick },
            FollowEvent { time: 900.0, raw_time: 900.0, kind: FollowEventKind::Tick },
        ];

        let (_, aa) = argon_follow_circle_at(&obj, 950.0);
        assert!(aa.abs() < 1e-6, "argon alpha after release+tick must remain 0, got {aa}");

        let (_, la) = legacy_follow_circle_at(&obj, 950.0);
        assert!(la.abs() < 1e-6, "legacy alpha after break+tick must remain 0, got {la}");
    }

    /// `DrawableOsuHitObject.applyDim`: `RGB(195, 195, 195)` until
    /// `StartTime - 400ms`, then linear-space fade to `White` over 100ms.
    #[test]
    fn hit_object_dim_matches_lazer_apply_dim() {
        let dim_195 = 195.0 / 255.0;
        assert!((hit_object_dim(1000.0, 400.0) - dim_195).abs() < 1e-5);
        assert!((hit_object_dim(1000.0, 600.0) - dim_195).abs() < 1e-5);
        let mid = Colour::lerp_linear(Colour::rgba_bytes(195, 195, 195, 255), Colour::WHITE, 0.5).r;
        assert!((hit_object_dim(1000.0, 650.0) - mid).abs() < 1e-5);
        assert!((hit_object_dim(1000.0, 700.0) - 1.0).abs() < 1e-6);
        assert!((hit_object_dim(1000.0, 1000.0) - 1.0).abs() < 1e-6);
    }

    /// `DrawList::push_body` must multiply `body.a`, `border_colour.a`, and
    /// `shadow_alpha` by `global_alpha` (matching `quad`/`tri`) and record a
    /// draw-order mark so results transitions fade slider bodies together with
    /// circles/heads/balls.
    #[test]
    fn slider_body_push_applies_global_alpha_and_shadow_is_decoupled() {
        let mut list = DrawList::new();
        list.global_alpha = 0.5;
        list.push_body(crate::draw::BodyDraw {
            segments: vec![([0.0, 0.0], [100.0, 0.0])],
            radius: 40.0,
            border: 5.0,
            body: Colour::rgb(1.0, 0.0, 0.0).with_alpha(0.7),
            border_colour: Colour::WHITE.with_alpha(0.4),
            inner_colour: Some(Colour::rgb(1.0, 0.5, 0.5).with_alpha(0.7)),
            shadow_alpha: 1.0,
        });
        assert_eq!(list.bodies.len(), 1);
        assert_eq!(list.body_marks, vec![(0, 0)]);
        let b = &list.bodies[0];
        assert!((b.body.a - 0.35).abs() < 1e-6);
        assert!((b.border_colour.a - 0.20).abs() < 1e-6);
        assert!((b.shadow_alpha - 0.50).abs() < 1e-6);
    }

    /// `DrawableSlider.OverlayElementContainer` + `LegacyReverseArrow` +
    /// `LegacySliderHeadHitCircle`: in legacy skins, `reversearrow` is proxied
    /// ABOVE the head's `CircleSprite` (`hitcircle` / `sliderstartcircle`) and
    /// BELOW the head's `OverlayLayer` (`hitcircleoverlay` + digits, `Depth = MinValue`).
    #[test]
    fn legacy_slider_overlay_element_container_order() {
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
100,200,1000,2,0,L|300:200,2,200
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();

        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_legacy_overlay_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let write_png = |name: &str, rgba: [u8; 4]| {
            let file = std::fs::File::create(tmp.join(name)).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let data: Vec<u8> = rgba.into_iter().cycle().take(16 * 16 * 4).collect();
            enc.write_header().unwrap().write_image_data(&data).unwrap();
        };
        write_png("hitcircle.png", [255, 0, 0, 255]);
        write_png("hitcircleoverlay.png", [0, 255, 0, 255]);
        write_png("reversearrow.png", [0, 0, 255, 255]);

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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

        let mut scene = SceneState::new(&game, 1280, 720);
        scene.legacy = Some(LegacyCache::new(assets.skin, &game.custom_colours));
        let lg = scene.legacy.as_ref().unwrap();
        let uv_tl = |r: crate::draw::Region| -> [f32; 2] {
            let rect = atlas.region_rect(r);
            [rect.x0 / atlas.width as f32, rect.y0 / atlas.height as f32]
        };
        let hc_uv = uv_tl(lg.hitcircle.unwrap().0.region);
        let ov_uv = uv_tl(lg.hitcircle.unwrap().1.unwrap().region);
        let ra_uv = uv_tl(lg.reversearrow.unwrap().region);

        let obj = &game.objects[0];
        let mut list = DrawList::new();
        // t = 900ms: slider is fully faded in & undimmed; head, tail, repeat circle,
        // and reverse arrow are all visible before the start time (1000ms).
        scene.draw_slider(&assets, &mut list, obj, 900.0, 16.0, 0.0);

        let head_screen = scene.mapper.pf(obj.position);
        let near_head = |q: &[crate::draw::Vertex]| {
            let cx = (q[0].pos[0] + q[2].pos[0]) * 0.5;
            let cy = (q[0].pos[1] + q[2].pos[1]) * 0.5;
            (cx - head_screen[0]).abs() < 1.0 && (cy - head_screen[1]).abs() < 1.0
        };
        let uv_eq = |q: &[crate::draw::Vertex], uv: [f32; 2]| {
            (q[0].uv[0] - uv[0]).abs() < 1e-4 && (q[0].uv[1] - uv[1]).abs() < 1e-4
        };

        let head_circle_idx = list
            .vertices
            .chunks_exact(4)
            .position(|q| uv_eq(q, hc_uv) && near_head(q))
            .expect("expected legacy head hitcircle quad");
        let reverse_arrow_idx = list
            .vertices
            .chunks_exact(4)
            .position(|q| uv_eq(q, ra_uv))
            .expect("expected legacy reversearrow quad");
        let head_overlay_idx = list
            .vertices
            .chunks_exact(4)
            .position(|q| uv_eq(q, ov_uv) && near_head(q))
            .expect("expected legacy head hitcircleoverlay quad");

        assert!(
            head_circle_idx < reverse_arrow_idx && reverse_arrow_idx < head_overlay_idx,
            "expected head circle ({head_circle_idx}) < reversearrow ({reverse_arrow_idx}) < head overlay ({head_overlay_idx})"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Partial legacy skin (no `spinner-background` and no `spinner-top`) falls
    /// back to `ArgonSpinner`, which appears via pop-in scale during
    /// `[start - 0.5*preempt, start]` and must NOT be hidden by the legacy
    /// `[start - fade_in, start]` fade-in.
    #[test]
    fn partial_legacy_skin_argon_spinner_fallback_does_not_apply_legacy_fade_in() {
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:5
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
256,192,2000,12,0,4000,0:0:0:0:
";
        // AR 5 -> preempt = 1200ms, fade_in = 400ms.
        // At t = 1500ms: inside Argon pop-in [1400, 1700], BEFORE legacy fade_in [1600, 2000]!
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_partial_spinner_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let file = std::fs::File::create(tmp.join("hitcircle.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.legacy = Some(LegacyCache::new(assets.skin, &game.custom_colours));
        let snap = crate::game::FrameSnap {
            time: 1500.0,
            cursor: osu_replay_judge::vec2::Vec2::new(256.0, 192.0),
            left: false,
            right: false,
            smoke: false,
            sliders: Vec::new(),
            spinners: vec![osu_replay_judge::engine::SpinnerSnap {
                object_index: 0,
                visual_rotation: 0.0,
                display_rotation: 0.0,
                total_rotation: 0.0,
                spm: 0.0,
                tracking: false,
            }],
        };
        let mut list = DrawList::new();
        scene.draw_spinner(&game, &assets, &mut list, 0, 1500.0, 16.0, &snap);
        assert!(
            !list.vertices.is_empty(),
            "Argon fallback spinner must render during [start - 0.5*preempt, start - fade_in]"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `CursorTrail` (`Clock = new FramedClock()`) and `UserDimContainer`
    /// (`break_lighten_at_rate`) run on real wall-clock time (1.0x), so under
    /// DT (1.5x) their map-time durations scale by `rate`.
    #[test]
    fn cursor_trail_and_break_lighten_use_real_time_under_dt() {
        // 1. break_lighten_at_rate: break starts at 11000ms.
        //    800ms real time = 1200ms map time under DT (1.5).
        //    At t = 11400ms (+400ms map = +266.7ms real), DT is less faded in than NM (+400ms real).
        let breaks = [(11000.0, 15000.0)];
        let nm_400 = break_lighten_at_rate(&breaks, Some(10000.0), Some(20000.0), 11400.0, 1.0);
        let dt_400 = break_lighten_at_rate(&breaks, Some(10000.0), Some(20000.0), 11400.0, 1.5);
        let dt_600 = break_lighten_at_rate(&breaks, Some(10000.0), Some(20000.0), 11600.0, 1.5);
        assert!(dt_400 < nm_400, "at +400ms map-time under DT, fade progress should lag NM");
        assert!(
            (dt_600 - nm_400).abs() < 1e-5,
            "+600ms map-time under DT (400ms real) must match +400ms NM"
        );

        // 2. CursorTrail: Argon trail fades over 300ms real time (= 450ms map time under DT).
        //    At +360ms map time after emission: expired under NM (360 > 300), still visible under DT (360 < 450).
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
        let game = crate::game::load_autoplay_content(map, 64, false, false).unwrap();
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
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.trail.push(TrailPart {
            pos: [640.0, 360.0],
            time: 1000.0,
            scale: 1.0,
            rotation: 0.0,
        });
        let mut list_nm = DrawList::new();
        scene.draw_trail(&mut list_nm, &assets, 1320.0, 1.0, Colour::WHITE);
        assert!(list_nm.vertices.is_empty(), "NM trail part must expire after 300ms");

        let mut list_dt = DrawList::new();
        scene.draw_trail(&mut list_dt, &assets, 1320.0, 1.5, Colour::WHITE);
        assert_eq!(list_dt.vertices.len(), 4, "DT trail part at +320ms map (=213ms real) must remain visible");
    }

    /// `ArgonFollowPoint` (`GradientVertical(FC618F, BB1A41)` + back chevron
    /// `Gray(0.2f)` linear multiply) and Legacy `followpoint` (`WithMaximumSize(128, 64)`).
    #[test]
    fn follow_points_argon_gradient_and_legacy_max_size() {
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
300,200,1500,1,0,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();

        // 1. Argon: check axial top->mid->bottom gradient on front chevron
        //    and linear Gray(0.2) tint on back chevron.
        let mut argon_skin = crate::skin::load_skin(None).unwrap();
        let (atlas, _) = crate::build_atlas(None, None, None, &mut argon_skin, 4096, None);
        let mapper = Mapper::new(1280, 720);
        let mut list = DrawList::new();
        // t = 1000ms: first follow point (d=48, distance=200, fraction=0.24)
        // has fade_out = 1120, fade_in = 320 -> fully opaque (alpha = 1.0).
        draw_follow_points(None, &game, &mapper, &mut list, &atlas, 1000.0);
        // Each follow point draws 2 chevrons x 2 arms = 4 quads (16 vertices).
        assert!(list.vertices.len() >= 16);
        let back_arm0 = &list.vertices[0..4];
        let front_arm0 = &list.vertices[8..12];
        let front_arm1 = &list.vertices[12..16];

        let top = Colour::from_hex(0xFC618F);
        let bottom = Colour::from_hex(0xBB1A41);
        let mid = Colour::lerp_linear(top, bottom, 0.5);
        // Front arm0 (top_end -> tip): v0/v3 at p0 = top, v1/v2 at p1 = mid.
        assert!((front_arm0[0].color[0] - top.r).abs() < 1e-4 && (front_arm0[0].color[1] - top.g).abs() < 1e-4);
        assert!((front_arm0[1].color[0] - mid.r).abs() < 1e-4 && (front_arm0[1].color[1] - mid.g).abs() < 1e-4);
        // Front arm1 (tip -> bottom_end): v0/v3 at p0 = mid, v1/v2 at p1 = bottom.
        assert!((front_arm1[0].color[0] - mid.r).abs() < 1e-4 && (front_arm1[0].color[1] - mid.g).abs() < 1e-4);
        assert!((front_arm1[1].color[0] - bottom.r).abs() < 1e-4 && (front_arm1[1].color[1] - bottom.g).abs() < 1e-4);
        // Back arm0 starts at linear `top * Gray(0.2)`.
        let expected_back_top = top.mul_linear(Colour::rgb(0.2, 0.2, 0.2));
        assert!((back_arm0[0].color[0] - expected_back_top.r).abs() < 1e-4);
        assert!((back_arm0[0].color[1] - expected_back_top.g).abs() < 1e-4);

        // 2. Legacy: oversized 200x100 `followpoint.png` must be centre-cropped
        //    to `maxSize = (128, 64)` (`OsuLegacySkinTransformer.cs:169-170`).
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_legacy_fp_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let file = std::fs::File::create(tmp.join("followpoint.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 200, 100);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![255u8; 200 * 100 * 4]).unwrap();

        let mut lg_skin = crate::skin::load_skin(Some(&tmp)).unwrap();
        let (lg_atlas, _) = crate::build_atlas(None, None, None, &mut lg_skin, 4096, None);
        let lg_cache = LegacyCache::new(&lg_skin, &game.custom_colours);
        let mut lg_list = DrawList::new();
        draw_follow_points(Some(&lg_cache), &game, &mapper, &mut lg_list, &lg_atlas, 1000.0);
        assert!(!lg_list.vertices.is_empty());
        let q = &lg_list.vertices[0..4];
        let drawn_w = (q[1].pos[0] - q[0].pos[0]).hypot(q[1].pos[1] - q[0].pos[1]);
        let drawn_h = (q[3].pos[0] - q[0].pos[0]).hypot(q[3].pos[1] - q[0].pos[1]);
        let end_scale = game.objects[1].scale;
        let expected_w = 128.0 * mapper.pf * end_scale;
        let expected_h = 64.0 * mapper.pf * end_scale;
        assert!((drawn_w - expected_w).abs() < 0.1, "clamped width {drawn_w} != {expected_w}");
        assert!((drawn_h - expected_h).abs() < 0.1, "clamped height {drawn_h} != {expected_h}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `SliderEndCircle.ApplyDefaultsToSelf` + `OsuModHidden.ApplyToBeatmap` +
    /// `DrawableOsuHitObject.ApplyRepeatFadeIn`:
    /// - Normal `repeat_index == 0`: `obj.fade_in`.
    /// - Normal `repeat_index > 0`: `0.0` (appears instantly behind still-visible circle).
    /// - HD `repeat_index == 0`: `(obj.preempt + span_duration) * 0.4`.
    /// - HD `repeat_index > 0`: `(2 * span_duration * 0.4).min(span_duration) = 0.8 * span_duration`.
    #[test]
    fn slider_end_circle_fade_in_matches_normal_and_hd() {
        let mut s = test_slider(3);
        s.preempt = 600.0;
        s.fade_in = 400.0;
        let span = 500.0;
        assert!((slider_end_circle_fade_in(&s, 0, span, false) - 400.0).abs() < 1e-9);
        assert!((slider_end_circle_fade_in(&s, 1, span, false) - 0.0).abs() < 1e-9);
        assert!((slider_end_circle_fade_in(&s, 2, span, false) - 0.0).abs() < 1e-9);
        assert!((slider_end_circle_fade_in(&s, 0, span, true) - (600.0 + 500.0) * 0.4).abs() < 1e-9);
        assert!((slider_end_circle_fade_in(&s, 1, span, true) - 0.8 * 500.0).abs() < 1e-9);
    }

    /// `OsuModHidden.ApplyToBeatmap` overrides `TimeFadeIn = TimePreempt * 0.4`
    /// for `Spinner` (every non-Slider object). Verify Legacy spinner fade-in
    /// uses `preempt * 0.4` under HD instead of default `obj.fade_in`.
    #[test]
    fn hd_spinner_fade_in_uses_preempt_x_0_4() {
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:10
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
256,192,2000,12,0,3000,0:0:0:0:
";
        // Mod bit 8 = Hidden; AR 10 -> preempt = 450, default fade_in = 400, HD fade_in = 180.
        let game = crate::game::load_autoplay_content(map, 8, false, false).unwrap();
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_hd_spinner_fade_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let file = std::fs::File::create(tmp.join("spinner-background.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.legacy = Some(LegacyCache::new(assets.skin, &game.custom_colours));
        assert!(scene.hidden);

        // At t = 1800ms (200ms before start=2000): under default fade_in=400ms
        // alpha would be 0.5, but under HD fade_in=180ms (`start - 180 = 1820`)
        // the spinner has NOT started fading in yet (alpha = 0).
        let snap_1800 = crate::game::snapshot_at(&game, 1800.0);
        let mut list_1800 = DrawList::new();
        scene.draw_spinner(&game, &assets, &mut list_1800, 0, 1800.0, 16.0, &snap_1800);
        assert!(
            list_1800.vertices.is_empty(),
            "HD legacy spinner must still be invisible at start-200ms (HD fade_in=180ms)"
        );

        // At t = 1910ms (halfway through [1820, 2000]): alpha must be 0.5.
        let snap_1910 = crate::game::snapshot_at(&game, 1910.0);
        let mut list_1910 = DrawList::new();
        scene.draw_spinner(&game, &assets, &mut list_1910, 0, 1910.0, 16.0, &snap_1910);
        assert!(!list_1910.vertices.is_empty());
        let a = list_1910.vertices[0].color[3];
        assert!((a - 0.5).abs() < 0.01, "HD legacy spinner alpha at midpoint should be 0.5, got {a}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// 1. Partial legacy skin (no `hitcircle.png`) falls back to Argon and MUST
    ///    keep Argon's 640ms OutQuad hit fade (still visible at ht + 300ms).
    /// 2. With `hit_animations == false`, parent `FadeOut(60, Out)` multiplies
    ///    with the child piece fade (`ArgonMainCirclePiece` 640ms OutQuad /
    ///    `LegacyMainCirclePiece` 240ms Linear + 1.4x Out scale).
    /// 3. `apply_dim` matches osu-framework `SRGBColour.operator *` (`mul_linear`).
    #[test]
    fn partial_legacy_circle_fallback_hit_animations_off_and_linear_dim() {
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
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let obj = &game.objects[0];
        let (ht, _) = obj.body_judged.expect("autoplay hits circle");

        // Partial legacy skin: ships only `cursor.png`, NO `hitcircle.png`.
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_partial_circle_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let file = std::fs::File::create(tmp.join("cursor.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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

        let mut scene = SceneState::new(&game, 1280, 720);
        scene.legacy = Some(LegacyCache::new(assets.skin, &game.custom_colours));
        // At ht + 300ms (> legacy 240ms, < argon 640ms), Argon fallback circle MUST still draw.
        let mut list = DrawList::new();
        scene.draw_circle(&assets, &mut list, obj, ht + 300.0, 0.0);
        assert!(
            !list.vertices.is_empty(),
            "partial legacy skin without hitcircle must use Argon 640ms fade, not Legacy 240ms"
        );

        // With hit_animations == false at ht + 30ms: border ring alpha must be
        // parent `FadeOut(60, Out)` * child `FadeOut(640, OutQuad)` * border-top alpha.
        scene.hit_animations = false;
        let mut list_off = DrawList::new();
        scene.draw_circle(&assets, &mut list_off, obj, ht + 30.0, 0.0);
        let ring = list_off
            .vertices
            .chunks_exact(4)
            .rev()
            .find(|q| (q[0].aux[0] - 1.0).abs() < 1e-4)
            .expect("expected Argon border ring");
        let parent_a = value_at(30.0, 0.0, 60.0, 1.0, 0.0, Easing::Out) as f32;
        let child_a = value_at(30.0, 0.0, 640.0, 1.0, 0.0, Easing::OutQuad) as f32;
        let border_top_a = Colour::lerp_linear(Colour::WHITE, obj.colour.opacity(0.5), 30.0 / 800.0).a;
        let expected_a = parent_a * child_a * border_top_a;
        assert!(
            (ring[0].color[3] - expected_a).abs() < 1e-3,
            "hit_animations=false border alpha {} != expected {}",
            ring[0].color[3],
            expected_a
        );

        // `apply_dim` matches linear RGB multiply.
        let c = Colour::rgb(0.2, 0.5, 0.8);
        let d = 195.0 / 255.0;
        assert_eq!(apply_dim(c, d), c.mul_linear(Colour::rgb(d, d, d)));
        assert_eq!(apply_dim(c, 1.0), c);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `LegacyJudgementPieceOld.cs:52-66`: multi-frame animated missed-tick
    /// sprites return early before `Delay(fade_out_delay / 2)`, so they keep the
    /// full 500ms fade-out delay (visible at x = 900ms, whereas single-frame
    /// missed-tick sprites finish fading at 250 + 600 = 850ms).
    #[test]
    fn legacy_multiframe_missed_tick_keeps_full_fade_out_delay() {
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_tickmiss_anim_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let write_png = |name: &str| {
            let file = std::fs::File::create(tmp.join(name)).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();
        };
        write_png("slidertickmiss-0.png");
        write_png("slidertickmiss-1.png");

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let lg = LegacyCache::new(assets.skin, &[]);
        let mapper = Mapper::new(1280, 720);
        let ev = EventView {
            time: 1000.0,
            position: [256.0, 192.0],
            scale: 1.0,
            result: HitResult::LargeTickMiss,
            display: JudgementDisplay::TickMiss,
            combo: 0,
            score: 0,
            classic_score: 0,
            accuracy: 1.0,
        };
        // At t = 1900ms (x = 900ms): single-frame would be gone (fade_end = 850ms),
        // multi-frame is at alpha = (1100 - 900) / 600 = 1/3.
        let mut list = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut list, &mapper, &ev, 1900.0, JudgementPass::AboveObjects);
        assert_eq!(list.vertices.len(), 4, "multi-frame slidertickmiss must still be visible at x=900ms");
        let a = list.vertices[0].color[3];
        assert!((a - 1.0 / 3.0).abs() < 1e-3, "expected alpha 1/3 at x=900ms, got {a}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Repeat-slider parity checks:
    /// 1. `OsuModHidden` on `DrawableSliderRepeat.CirclePiece`: replaces the
    ///    in-flight `ApplyRepeatFadeIn` at `hd_fs = appear + 0.4 * preempt`
    ///    rather than multiplying an ongoing fade-in with `hd_fade_out`.
    /// 2. `LegacyReverseArrow` v1.0 (`shouldRotate`): freezes wobble rotation
    ///    at `jt` on Hit instead of continuing to oscillate.
    /// 3. `OsuLegacySkinTransformer.ReverseArrow`: a partial legacy skin with
    ///    `reversearrow.png` but NO `hitcircle.png` falls back to Argon.
    /// 4. `ball_rotation`: does not flicker to `0°` when `(progress, progress+check)`
    ///    symmetrically straddle a repeat turnaround.
    #[test]
    fn repeat_slider_hd_circlepiece_v1_freeze_partial_fallback_and_ball_turnaround() {
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:10
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,200,1000,2,0,L|300:200,2,200
";
        // AR 10 -> preempt = 450, appear = 550, span ~ 714ms.
        let game_hd = crate::game::load_autoplay_content(map, 8, false, false).unwrap();
        let obj_hd = &game_hd.objects[0];
        let span = obj_hd.duration / obj_hd.span_count as f64;

        // 1. HD `CirclePiece` transform replacement at midpoint of HD fade-out:
        //    fade_start = 550 + 150 = 700, circle_fade_time = (450 + span) * 0.4,
        //    hd_fs = 550 + 180 = 730, hd_dur = 135 -> midpoint t = 797.5.
        let tmp = std::env::temp_dir().join(format!(
            "osu_replay_render_repeat_checks_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let write_png = |dir: &std::path::Path, name: &str| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();
        };
        std::fs::write(tmp.join("skin.ini"), "[General]\nVersion: 1.0\n").unwrap();
        write_png(&tmp, "hitcircle.png");
        write_png(&tmp, "reversearrow.png");

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let lg = LegacyCache::new(assets.skin, &game_hd.custom_colours);
        let mapper = Mapper::new(1280, 720);

        let repeat = obj_hd.nested.iter().find(|n| n.kind == NestedKind::Repeat).unwrap();
        let hd_fs = obj_hd.start_time - obj_hd.preempt + obj_hd.preempt * 0.4;
        let hd_mid = hd_fs + obj_hd.preempt * 0.15;
        let fade_start = obj_hd.start_time - obj_hd.preempt + obj_hd.preempt / 3.0;
        let circle_fade_time = slider_end_circle_fade_in(obj_hd, 0, span, true);
        let expected_at_fs = ((hd_fs - fade_start) / circle_fade_time).clamp(0.0, 1.0);
        let expected_mid = (expected_at_fs * 0.5) as f32;

        let mut list = DrawList::new();
        draw_repeat_arrow(
            Some(&lg),
            &assets,
            &mut list,
            &mapper,
            obj_hd,
            repeat.position,
            repeat.time,
            repeat.judged,
            hd_mid,
            180.0,
            0,
            true,
            true,
            false,
            true,
            1.0,
            1.0,
            false,
            0.0,
        );
        assert!(!list.vertices.is_empty(), "HD repeat CirclePiece should be visible at hd_mid");
        let got_a = list.vertices[0].color[3];
        assert!(
            (got_a - expected_mid).abs() < 1e-3,
            "HD CirclePiece alpha {got_a} != exact replacement {expected_mid}"
        );

        // 2. Legacy v1.0 `reversearrow` wobble freezes at `jt` on hit:
        //    compare quad orientation at jt + 10ms vs jt + 120ms (must match!).
        let game_nm = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let obj_nm = &game_nm.objects[0];
        let rep_nm = obj_nm.nested.iter().find(|n| n.kind == NestedKind::Repeat).unwrap();
        let (jt, _) = rep_nm.judged.expect("autoplay hits repeat");
        let arrow_angle = |time: f64| -> f32 {
            let mut l = DrawList::new();
            draw_legacy_reverse_arrow_sprite(
                &lg,
                lg.reversearrow.unwrap(),
                &assets,
                &mut l,
                &mapper,
                obj_nm,
                rep_nm.position,
                rep_nm.time,
                rep_nm.judged,
                time,
                180.0,
                0,
                true,
                false,
                1.0,
                1.0,
            );
            let q = &l.vertices[0..4];
            (q[1].pos[1] - q[0].pos[1]).atan2(q[1].pos[0] - q[0].pos[0]).to_degrees()
        };
        let ang_early = arrow_angle(jt + 10.0);
        let ang_late = arrow_angle(jt + 120.0);
        assert!(
            (ang_early - ang_late).abs() < 1e-3,
            "v1.0 reversearrow wobble must freeze on hit: {ang_early} vs {ang_late}"
        );

        // 3. Partial legacy skin with `reversearrow.png` but NO `hitcircle.png`
        //    must fall back to ArgonReverseArrow (emits capsule MODE_CAPSULE = 5.0).
        let tmp_partial = std::env::temp_dir().join(format!(
            "osu_replay_render_partial_rev_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_partial);
        std::fs::create_dir_all(&tmp_partial).unwrap();
        write_png(&tmp_partial, "reversearrow.png");
        let mut p_skin = crate::skin::load_skin(Some(&tmp_partial)).unwrap();
        let (p_atlas, p_fonts) = crate::build_atlas(None, None, None, &mut p_skin, 4096, None);
        let p_assets = Assets {
            atlas: &p_atlas,
            bold: &p_fonts.bold,
            semibold: &p_fonts.semibold,
            light: &p_fonts.light,
            venera: &p_fonts.venera,
            regular: &p_fonts.regular,
            skin: &p_skin,
        };
        let mut p_scene = SceneState::new(&game_nm, 1280, 720);
        p_scene.legacy = Some(LegacyCache::new(p_assets.skin, &game_nm.custom_colours));
        let mut p_list = DrawList::new();
        p_scene.draw_slider(&p_assets, &mut p_list, obj_nm, 950.0, 16.0, 0.0);
        let has_argon_pill = p_list
            .vertices
            .chunks_exact(4)
            .any(|q| (q[0].aux[0] - 5.0).abs() < 1e-4);
        assert!(
            has_argon_pill,
            "skin with reversearrow.png but no hitcircle.png must render ArgonReverseArrow"
        );

        // 4. `ball_rotation` symmetrically straddling the 2-span turnaround
        //    (`progress = 0.5 - check * 0.5` where `p0 == p1`) on a vertical
        //    downward slider must keep heading +90° (not flicker to 0°).
        let mut vert = test_slider(2);
        vert.slider_points = vec![[0.0, 0.0], [0.0, 200.0]];
        vert.slider_cum = vec![0.0, 200.0];
        vert.slider_len = 200.0;
        vert.slider_distance = 200.0;
        let check = 0.1 / vert.slider_distance;
        let straddle = 0.5 - check * 0.5;
        let rot = ball_rotation(&vert, straddle);
        let norm_rot = rot.rem_euclid(360.0);
        assert!(
            (norm_rot - 90.0).abs() < 0.5,
            "ball_rotation straddling repeat turnaround should keep +90° (-270°), got {rot}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&tmp_partial);
    }

    /// `SliderEndCircle`, `SliderTick`, and `Slider` all use `HitWindows.Empty`,
    /// so `HitStateUpdateTime == min(RawTime, HitObject.EndTime) == HitObject.EndTime`
    /// even when a DT frame or late head hit sets `jt > time`.
    /// - Under HD, `DrawableSliderRepeat` hides immediately at `t >= repeat.time`
    ///   even while `t < jt` or unjudged.
    /// - Under NM, `Idle` stays visible until `jt` (expiring at `time + repeat_preempt`),
    ///   and once `t >= jt` the fade runs from `time` (not `jt`).
    /// - Same for `DrawableSliderTick` (`HitStateUpdateTime == tick.time`).
    #[test]
    fn repeat_and_tick_use_clamped_hit_state_update_time_under_nm_hd_and_dt() {
        let time = 1500.0;
        let fade_start = 600.0;
        let fade_time = 150.0;
        let anim_dur = 300.0;
        let repeat_preempt = 1100.0;
        // Simulate a DT frame or late head hit where judgement lands 20ms after `time`.
        let late_hit = Some((time + 20.0, HitResult::LargeTickHit));

        // 1. HD: hides immediately at `t >= time`, BEFORE `jt` (and when `None`).
        assert!(repeat_fade(time - 1.0, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, true) > 0.99);
        assert_eq!(repeat_fade(time, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, true), 0.0);
        assert_eq!(repeat_fade(time + 10.0, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, true), 0.0);
        assert_eq!(repeat_fade(time + 10.0, time, repeat_preempt, fade_start, fade_time, None, anim_dur, true), 0.0);

        // 2. NM: stays Idle (alpha = 1) while `t < jt`, then fades from `time` (not `jt`).
        assert!((repeat_fade(time + 10.0, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, false) - 1.0).abs() < 1e-6);
        let at_jt = repeat_fade(time + 20.0, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, false);
        let expected_at_jt = value_at(time + 20.0, time, time + anim_dur, 1.0, 0.0, Easing::Out);
        assert!(
            (at_jt - expected_at_jt).abs() < 1e-6,
            "NM repeat fade at jt should be anchored at repeat.time: got {at_jt}, expected {expected_at_jt}"
        );
        // Must already be completely gone at `time + anim_dur` (not `jt + anim_dur`).
        assert_eq!(
            repeat_fade(time + anim_dur, time, repeat_preempt, fade_start, fade_time, late_hit, anim_dur, false),
            0.0
        );
        // Idle expiry at `time + repeat_preempt` when unjudged.
        assert!((repeat_fade(time + repeat_preempt - 1.0, time, repeat_preempt, fade_start, fade_time, None, anim_dur, false) - 1.0).abs() < 1e-6);
        assert_eq!(
            repeat_fade(time + repeat_preempt, time, repeat_preempt, fade_start, fade_time, None, anim_dur, false),
            0.0
        );

        // 3. `draw_slider_tick`: with `jt = tick.time + 20ms`, at `t = tick.time + 150ms`
        //    the tick must already be fully faded out (fade anchored at `tick.time`, not `jt`).
        let mut obj = test_slider(1);
        obj.start_time = 1000.0;
        obj.end_time = 2000.0;
        obj.duration = 1000.0;
        let tick_time = 1500.0;
        let tick_judged = Some((tick_time + 20.0, HitResult::LargeTickHit));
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
        let m = Mapper::new(1280, 720);

        let mut list_before = DrawList::new();
        draw_slider_tick(None, &assets, &mut list_before, &m, &obj, [200.0, 200.0], tick_time, 0, tick_judged, tick_time + 10.0, false, 0.0, 1.0);
        assert!(!list_before.vertices.is_empty(), "tick should still be visible while Idle (t < jt)");

        let mut list_after = DrawList::new();
        draw_slider_tick(None, &assets, &mut list_after, &m, &obj, [200.0, 200.0], tick_time, 0, tick_judged, tick_time + 150.0, false, 0.0, 1.0);
        assert!(list_after.vertices.is_empty(), "tick must be fully faded out at tick.time + 150ms even when jt = tick.time + 20ms");
    }

    #[test]
    fn cursor_dt_beatmap_clock_and_top_left_rotate_pivot() {
        use crate::game::{CursorActionEvent, CursorActionKind};

        let actions = vec![CursorActionEvent { time: 1000.0, kind: CursorActionKind::Expand }];
        // `OsuCursorContainer` lives inside `FrameStabilityContainer` (beatmap clock,
        // NOT real wall-clock): even at DT 1.5x, Legacy uses 100ms and Argon uses 400ms
        // in beatmap time.
        let exp_50_dt = value_at(1050.0, 1000.0, 1100.0, 1.0, 1.3, Easing::Out);
        assert!((cursor_expand_at(&actions, 1050.0, 1.5, true, true) - exp_50_dt).abs() < 1e-12);
        assert!((cursor_expand_at(&actions, 1100.0, 1.5, true, true) - 1.3).abs() < 1e-12);

        // Argon 400ms expand in beatmap time under DT.
        let exp_arg_dt = value_at(1200.0, 1000.0, 1400.0, 1.0, 1.2, Easing::OutElasticHalf);
        assert!((cursor_expand_at(&actions, 1200.0, 1.5, false, true) - exp_arg_dt).abs() < 1e-12);

        // CursorCentre: 0 + CursorRotate: 1 under DT (1.5x):
        // Runs on beatmap clock (`FrameStableClock`), so t = 2500ms -> 90 deg rotation around top-left `pos`.
        let tmp = std::env::temp_dir().join(format!("cursor_topleft_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("skin.ini"), "[General]\nCursorCentre: 0\nCursorRotate: 1\n").unwrap();
        let file = std::fs::File::create(tmp.join("cursor.png")).unwrap();
        let mut enc = png::Encoder::new(file, 40, 20);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&vec![255u8; 40 * 20 * 4]).unwrap();
        w.finish().unwrap();

        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let lg = LegacyCache::new(&skin, &[]);
        let mut list = DrawList::new();
        let pos = [500.0f32, 300.0f32];
        let virt = 1.0f32;
        draw_cursor(Some(&lg), &assets, &mut list, pos, 1.0, 1.0, virt, 2500.0, 1.5, Colour::WHITE);
        assert_eq!(list.vertices.len(), 4);
        // Top-left of sprite stays pinned at `pos` when rotated +90 deg!
        let cx = (list.vertices[0].pos[0] + list.vertices[2].pos[0]) * 0.5;
        let cy = (list.vertices[0].pos[1] + list.vertices[2].pos[1]) * 0.5;
        // Centre moved by rotate((20, 10), +90deg) = (-10, 20).
        assert!((cx - (pos[0] - 10.0)).abs() < 0.01, "cx={cx}");
        assert!((cy - (pos[1] + 20.0)).abs() < 0.01, "cy={cy}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn early_miss_approach_circle_fades_over_100ms_and_slider_spinner_anchor_end_time() {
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
256,192,2000,1,0,0:0:0:0:
100,200,3000,2,0,L|300:200,1,200
256,192,5000,12,0,7000,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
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
        let m = Mapper::new(1280, 720);

        // 1. ApproachCircle: early Miss fades over 100ms; early Hit hides immediately.
        let mut c_miss = game.objects[0].clone();
        c_miss.body_judged = Some((1800.0, HitResult::Miss));
        let mut list_miss = DrawList::new();
        draw_approach_circle(None, &assets, &mut list_miss, &m, &c_miss, 1850.0, false, 0.0);
        assert!(!list_miss.vertices.is_empty(), "early Miss ApproachCircle must fade over 100ms");
        let mut list_miss_done = DrawList::new();
        draw_approach_circle(None, &assets, &mut list_miss_done, &m, &c_miss, 1910.0, false, 0.0);
        assert!(list_miss_done.vertices.is_empty(), "early Miss ApproachCircle must be gone after 100ms");

        let mut c_hit = game.objects[0].clone();
        c_hit.body_judged = Some((1800.0, HitResult::Great));
        let mut list_hit = DrawList::new();
        draw_approach_circle(None, &assets, &mut list_hit, &m, &c_hit, 1810.0, false, 0.0);
        assert!(list_hit.vertices.is_empty(), "early Hit ApproachCircle must hide immediately");

        // 2. SliderBall fades from obj.end_time even when bt > end_time.
        let mut sl = game.objects[1].clone();
        sl.body_judged = Some((sl.end_time + 25.0, HitResult::Great));
        let mut scene = SceneState::new(&game, 1280, 720);
        let mut sl_list = DrawList::new();
        scene.draw_slider(&assets, &mut sl_list, &sl, sl.end_time + 20.0, 16.0, 0.0);
        let expected_ball_r = OUTER_GRADIENT_SIZE * 0.5 * sl.scale * scene.mapper.pf;
        let expected_border = GRADIENT_THICKNESS * sl.scale * scene.mapper.pf;
        let ball_ring = sl_list
            .vertices
            .chunks_exact(4)
            .find(|q| {
                (q[0].aux[0] - 1.0).abs() < 1e-4
                    && (q[0].aux[1] - expected_ball_r).abs() < 0.05
                    && (q[0].aux[2] - expected_border).abs() < 0.05
            })
            .expect("slider ball ring should still be fading at end_time + 20ms");
        let parent_end = value_at(20.0, 0.0, 240.0, 1.0, 0.0, Easing::Linear);
        let extra_end = value_at(20.0, 0.0, 50.0, 1.0, 0.0, Easing::OutQuint);
        let expected_a = (parent_end * extra_end) as f32;
        assert!(
            (ball_ring[0].color[3] - expected_a).abs() < 0.02,
            "SliderBall alpha {} should anchor at end_time ({expected_a}), not bt",
            ball_ring[0].color[3]
        );

        // 3. Spinner fades over [end_time, end_time + 240] even when unjudged (`Idle`).
        let mut sp_game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let sp_end = sp_game.objects[2].end_time;
        sp_game.objects[2].body_judged = None;
        let mut sp_scene = SceneState::new(&sp_game, 1280, 720);
        let snap = crate::game::FrameSnap {
            time: sp_end + 120.0,
            cursor: Default::default(),
            left: false,
            right: false,
            smoke: false,
            sliders: Vec::new(),
            spinners: vec![osu_replay_judge::engine::SpinnerSnap {
                object_index: 2,
                visual_rotation: 0.0,
                display_rotation: 0.0,
                total_rotation: 360.0,
                spm: 200.0,
                tracking: true,
            }],
        };
        let mut sp_list = DrawList::new();
        sp_scene.draw_spinner(&sp_game, &assets, &mut sp_list, 2, sp_end + 120.0, 16.0, &snap);
        let max_a = sp_list.vertices.iter().map(|v| v.color[3]).fold(0.0f32, f32::max);
        assert!(max_a <= 0.51 && max_a > 0.2, "Idle spinner at end_time + 120ms must fade at 0.5x, got max alpha {max_a}");
    }

    #[test]
    fn argon_miss_rotates_and_legacy_fallback_overlay_clamps_256() {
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
        let m = Mapper::new(1280, 720);
        let ev = EventView {
            time: 1000.0,
            position: [256.0, 192.0],
            result: HitResult::Miss,
            display: JudgementDisplay::Text,
            scale: 1.0,
            combo: 0,
            score: 0,
            classic_score: 0,
            accuracy: 1.0,
        };
        let mut list = DrawList::new();
        draw_judgement_text(None, &assets, &mut list, &m, &ev, 1400.0, JudgementPass::AboveObjects);
        assert!(!list.vertices.is_empty());
        let first_q = &list.vertices[0..4];
        // Rotated glyph quad corners no longer share identical Y on top edge.
        assert!((first_q[0].pos[1] - first_q[1].pos[1]).abs() > 0.05, "Argon MISS text must rotate");

        // Legacy oversized hitcircle (512x512) without overlay must clamp fallback ring to 256.0.
        let tmp = std::env::temp_dir().join(format!("oversized_hc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("skin.ini"), "[General]\nVersion: 2.5\n").unwrap();
        let file = std::fs::File::create(tmp.join("hitcircle.png")).unwrap();
        let mut enc = png::Encoder::new(file, 512, 512);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&vec![255u8; 512 * 512 * 4]).unwrap();
        w.finish().unwrap();
        let mut lskin = crate::skin::load_skin(Some(&tmp)).unwrap();
        let (latlas, lfonts) = crate::build_atlas(None, None, None, &mut lskin, 4096, None);
        let lassets = Assets {
            atlas: &latlas,
            bold: &lfonts.bold,
            semibold: &lfonts.semibold,
            light: &lfonts.light,
            venera: &lfonts.venera,
            regular: &lfonts.regular,
            skin: &lskin,
        };
        let lg = LegacyCache::new(&lskin, &[]);
        let mut obj = test_slider(1);
        obj.kind = ObjKind::Circle;
        obj.scale = 1.0;
        let mut clist = DrawList::new();
        draw_circle_piece(
            Some(&lg), &lassets, &mut clist, &m, &obj,
            Colour::WHITE, 1.0, 1.0, 1, true, false, false, 0.0, 1000.0, true, 0.0, LegacyCircleLayers::All, 0.0,
        );
        let ring_q = clist.vertices.chunks_exact(4).find(|q| (q[0].aux[0] - 1.0).abs() < 1e-4).expect("fallback ring");
        let max_expected_outer = 256.0 * m.pf * (118.0 / 128.0) * 0.5 + 0.1;
        assert!(ring_q[0].aux[1] <= max_expected_outer, "ring outer {} exceeded clamped 256 max {}", ring_q[0].aux[1], max_expected_outer);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn legacy_new_particles_and_v1_sliderpoints() {
        let tmp = std::env::temp_dir().join(format!("legacy_new_v1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("skin.ini"), "[General]\nVersion: 1\n").unwrap();
        for name in ["hit300.png", "particle300.png", "sliderpoint30.png", "sliderpoint10.png"] {
            let file = std::fs::File::create(tmp.join(name)).unwrap();
            let mut enc = png::Encoder::new(file, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();
            w.finish().unwrap();
        }
        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let mut lg = LegacyCache::new(&skin, &[]);
        let m = Mapper::new(1280, 720);

        let ev300 = EventView {
            time: 1000.0,
            position: [256.0, 192.0],
            result: HitResult::Great,
            display: JudgementDisplay::Text,
            scale: 1.0,
            combo: 1,
            score: 300,
            classic_score: 300,
            accuracy: 1.0,
        };
        let mut list_below = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut list_below, &m, &ev300, 1080.0, JudgementPass::BelowObjects);
        list_below.finish();
        // BelowObjects emits particle explosion (additive) + mainPiece (alpha).
        assert_eq!(list_below.runs.len(), 2, "expected additive + alpha runs below objects for LegacyJudgementPieceNew");
        assert_eq!(list_below.runs[0].0, Blend::Additive);
        assert_eq!(list_below.runs[1].0, Blend::Alpha);
        assert!(list_below.vertices.len() / 4 > 10, "expected particle quads + mainPiece");

        let mut list_above = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut list_above, &m, &ev300, 1080.0, JudgementPass::AboveObjects);
        list_above.finish();
        // AboveObjects emits ONLY the temporaryOldStyle additive quad.
        assert_eq!(list_above.vertices.len(), 4, "expected only temporaryOldStyle quad above objects");
        assert_eq!(list_above.runs.len(), 1);
        assert_eq!(list_above.runs[0].0, Blend::Additive);

        // v1.x sliderpoint30 on LargeTickHit
        let ev_tick = EventView {
            time: 2000.0,
            position: [200.0, 200.0],
            result: HitResult::LargeTickHit,
            display: JudgementDisplay::TickHit,
            scale: 1.0,
            combo: 2,
            score: 310,
            classic_score: 310,
            accuracy: 1.0,
        };
        let mut tlist = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut tlist, &m, &ev_tick, 2050.0, JudgementPass::AboveObjects);
        assert_eq!(tlist.vertices.len(), 4, "v1.x sliderpoint30 should draw");

        // v2.0+ does NOT draw sliderpoint30
        lg.version = 2.0;
        let mut tlist2 = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut tlist2, &m, &ev_tick, 2050.0, JudgementPass::AboveObjects);
        assert!(tlist2.vertices.is_empty(), "v2.0+ must not draw sliderpoint30");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn default_legacy_slider_miss_small_x_fallback_and_overrides() {
        let write_png = |path: &std::path::Path, w: u32, h: u32| {
            let file = std::fs::File::create(path).unwrap();
            let mut enc = png::Encoder::new(file, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&vec![255u8; (w * h * 4) as usize]).unwrap();
            wr.finish().unwrap();
        };
        let make_ev = |result: HitResult| EventView {
            time: 1000.0,
            position: [256.0, 192.0],
            result,
            display: JudgementDisplay::TickMiss,
            scale: 1.0,
            combo: 1,
            score: 0,
            classic_score: 0,
            accuracy: 1.0,
        };
        let m = Mapper::new(1280, 720);
        let base_tmp = std::env::temp_dir().join(format!("legacy_miss_fb_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base_tmp);

        // 1. Legacy v2.x skin without sliderendmiss / slidertickmiss -> DefaultLegacySkin small X.
        let v2_dir = base_tmp.join("v2_empty");
        std::fs::create_dir_all(&v2_dir).unwrap();
        std::fs::write(v2_dir.join("skin.ini"), "[General]\nVersion: 2.5\n").unwrap();
        let mut skin = crate::skin::load_skin(Some(&v2_dir)).unwrap();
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
        let lg = LegacyCache::new(&skin, &[]);

        let ev_end = make_ev(HitResult::IgnoreMiss);
        let mut below = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut below, &m, &ev_end, 1120.0, JudgementPass::BelowObjects);
        assert!(below.vertices.is_empty(), "fallback IgnoreMiss must not draw BelowObjects");

        let mut above = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut above, &m, &ev_end, 1120.0, JudgementPass::AboveObjects);
        above.finish();
        assert_eq!(above.vertices.len(), 4);
        assert_eq!(above.runs.len(), 1);
        assert_eq!(above.runs[0].0, Blend::Alpha, "DefaultLegacySkin fallback must use Blend::Alpha, not Argon additive disc");
        let end_rect = atlas.region_rect(crate::draw::Region::LegacySliderEndMiss);
        assert!((above.vertices[0].uv[0] - end_rect.x0 / atlas.width as f32).abs() < 1e-6);
        assert!((above.vertices[0].uv[1] - end_rect.y0 / atlas.height as f32).abs() < 1e-6);
        let w = above.vertices[1].pos[0] - above.vertices[0].pos[0];
        let h = above.vertices[2].pos[1] - above.vertices[0].pos[1];
        assert!((w - 16.0 * m.pf).abs() < 0.05, "expected display width 16.0 * pf, got {w}");
        assert!((h - 16.5 * m.pf).abs() < 0.05, "expected display height 16.5 * pf, got {h}");

        let ev_tick = make_ev(HitResult::LargeTickMiss);
        let mut tick_list = DrawList::new();
        draw_judgement_text(Some(&lg), &assets, &mut tick_list, &m, &ev_tick, 1120.0, JudgementPass::AboveObjects);
        tick_list.finish();
        assert_eq!(tick_list.vertices.len(), 4);
        assert_eq!(tick_list.runs[0].0, Blend::Alpha);
        let tick_rect = atlas.region_rect(crate::draw::Region::LegacySliderTickMiss);
        assert!((tick_list.vertices[0].uv[0] - tick_rect.x0 / atlas.width as f32).abs() < 1e-6);
        assert!((tick_list.vertices[0].uv[1] - tick_rect.y0 / atlas.height as f32).abs() < 1e-6);

        // 4. Argon Pro (legacy = None) still draws additive disc for IgnoreMiss.
        let mut argon_list = DrawList::new();
        draw_judgement_text(None, &assets, &mut argon_list, &m, &ev_end, 1120.0, JudgementPass::AboveObjects);
        argon_list.finish();
        assert_eq!(argon_list.vertices.len(), 4);
        assert_eq!(argon_list.runs[0].0, Blend::Additive, "Argon Pro must still draw additive disc");

        // 2. Legacy v2.x skin WITH custom sliderendmiss.png overrides the fallback.
        let custom_dir = base_tmp.join("v2_custom");
        std::fs::create_dir_all(&custom_dir).unwrap();
        std::fs::write(custom_dir.join("skin.ini"), "[General]\nVersion: 2.5\n").unwrap();
        write_png(&custom_dir.join("sliderendmiss.png"), 20, 20);
        let mut cskin = crate::skin::load_skin(Some(&custom_dir)).unwrap();
        let (catlas, cfonts) = crate::build_atlas(None, None, None, &mut cskin, 4096, None);
        let cassets = Assets {
            atlas: &catlas,
            bold: &cfonts.bold,
            semibold: &cfonts.semibold,
            light: &cfonts.light,
            venera: &cfonts.venera,
            regular: &cfonts.regular,
            skin: &cskin,
        };
        let clg = LegacyCache::new(&cskin, &[]);
        let mut custom_list = DrawList::new();
        draw_judgement_text(Some(&clg), &cassets, &mut custom_list, &m, &ev_end, 1120.0, JudgementPass::AboveObjects);
        custom_list.finish();
        assert_eq!(custom_list.vertices.len(), 4);
        let custom_tex = clg.judgement_end_miss.as_ref().unwrap().frames[0];
        let custom_rect = catlas.region_rect(custom_tex.region);
        let fb_rect = catlas.region_rect(crate::draw::Region::LegacySliderEndMiss);
        assert_ne!(custom_tex.region, crate::draw::Region::LegacySliderEndMiss);
        assert!((custom_list.vertices[0].uv[0] - custom_rect.x0 / catlas.width as f32).abs() < 1e-6);
        assert!((custom_list.vertices[0].uv[0] - fb_rect.x0 / catlas.width as f32).abs() > 1e-6 || (custom_list.vertices[0].uv[1] - fb_rect.y0 / catlas.height as f32).abs() > 1e-6);

        // 3. Legacy v1.x skin with sliderpoint10 / sliderpoint30 suppresses the fallback.
        let v1_dir = base_tmp.join("v1_sliderpoints");
        std::fs::create_dir_all(&v1_dir).unwrap();
        std::fs::write(v1_dir.join("skin.ini"), "[General]\nVersion: 1\n").unwrap();
        write_png(&v1_dir.join("sliderpoint10.png"), 16, 16);
        write_png(&v1_dir.join("sliderpoint30.png"), 16, 16);
        let mut v1skin = crate::skin::load_skin(Some(&v1_dir)).unwrap();
        let (v1atlas, v1fonts) = crate::build_atlas(None, None, None, &mut v1skin, 4096, None);
        let v1assets = Assets {
            atlas: &v1atlas,
            bold: &v1fonts.bold,
            semibold: &v1fonts.semibold,
            light: &v1fonts.light,
            venera: &v1fonts.venera,
            regular: &v1fonts.regular,
            skin: &v1skin,
        };
        let v1lg = LegacyCache::new(&v1skin, &[]);
        let mut v1_end = DrawList::new();
        draw_judgement_text(Some(&v1lg), &v1assets, &mut v1_end, &m, &ev_end, 1120.0, JudgementPass::AboveObjects);
        assert!(v1_end.vertices.is_empty(), "v1.x sliderpoint10 must suppress sliderendmiss fallback");
        let mut v1_tick = DrawList::new();
        draw_judgement_text(Some(&v1lg), &v1assets, &mut v1_tick, &m, &ev_tick, 1120.0, JudgementPass::AboveObjects);
        assert!(v1_tick.vertices.is_empty(), "v1.x sliderpoint30 must suppress slidertickmiss fallback");

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn traceable_hides_circle_and_slider_fill_preserving_first_object_and_guides() {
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
120,192,1000,1,0,0:0:0:0:
260,192,1500,1,0,0:0:0:0:
120,250,2000,2,0,L|360:250,2,240
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.traceable = true;

        // Argon Pro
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
        let mut scene = SceneState::new(&game, 1280, 720);
        assert!(scene.traceable);
        assert_eq!(scene.first_adjustable, 0);

        // Object 0 (first non-spinner): IncreaseFirstObjectVisibility keeps it visible.
        let mut l0 = DrawList::new();
        scene.draw_circle(&assets, &mut l0, &game.objects[0], 700.0, 0.0);
        assert!(!l0.vertices.is_empty(), "first object must stay visible under TC");

        // Object 1 (second circle): circle piece hidden, approach circle stays visible.
        let mut l1 = DrawList::new();
        scene.draw_circle(&assets, &mut l1, &game.objects[1], 1200.0, 0.0);
        assert!(l1.vertices.is_empty(), "circle piece must be hidden under TC");
        let mut ac1 = DrawList::new();
        draw_approach_circle(None, &assets, &mut ac1, &scene.mapper, &game.objects[1], 1200.0, scene.hidden, 0.0);
        assert!(!ac1.vertices.is_empty(), "approach circle must stay visible under TC");

        // Object 2 (slider, Argon Pro): hollow fill (body.a == 0) + combo border + repeat arrow + tick.
        let mut s_argon = DrawList::new();
        let sl = &game.objects[2];
        scene.draw_slider(&assets, &mut s_argon, sl, 1800.0, 16.0, 0.0);
        assert_eq!(s_argon.bodies.len(), 1);
        assert_eq!(s_argon.bodies[0].body.a, 0.0, "Argon TC slider interior must be transparent");
        assert!((s_argon.bodies[0].border_colour.r - sl.colour.r).abs() < 0.02);
        assert!((s_argon.bodies[0].border_colour.g - sl.colour.g).abs() < 0.02);
        assert!((s_argon.bodies[0].border_colour.b - sl.colour.b).abs() < 0.02);
        assert!(!s_argon.vertices.is_empty(), "TC slider ticks/repeat arrow must remain visible");

        // Legacy skin slider: hollow interior, combo border (not white SliderBorder),
        // head/tail/repeat CirclePiece hidden while reversearrow still draws.
        let tmp = std::env::temp_dir().join(format!("tc_legacy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("skin.ini"), "[General]\nVersion: 2.5\n[Colours]\nSliderBorder: 255,255,255\n").unwrap();
        for (name, w, h) in [
            ("hitcircle.png", 128u32, 128u32),
            ("hitcircleoverlay.png", 128, 128),
            ("sliderendcircle.png", 128, 128),
            ("reversearrow.png", 64, 64),
            ("sliderscorepoint.png", 16, 16),
        ] {
            let file = std::fs::File::create(tmp.join(name)).unwrap();
            let mut enc = png::Encoder::new(file, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&vec![255u8; (w * h * 4) as usize]).unwrap();
            wr.finish().unwrap();
        }
        let mut lskin = crate::skin::load_skin(Some(&tmp)).unwrap();
        let (latlas, lfonts) = crate::build_atlas(None, None, None, &mut lskin, 4096, None);
        let lassets = Assets {
            atlas: &latlas,
            bold: &lfonts.bold,
            semibold: &lfonts.semibold,
            light: &lfonts.light,
            venera: &lfonts.venera,
            regular: &lfonts.regular,
            skin: &lskin,
        };
        let mut lscene = SceneState::new(&game, 1280, 720);
        let lg = LegacyCache::new(&lskin, &[]);
        let arrow_rect = latlas.region_rect(lg.reversearrow.unwrap().region);
        let hc_rect = latlas.region_rect(lg.hitcircle.unwrap().0.region);
        let end_rect = latlas.region_rect(lg.sliderendcircle.unwrap().0.region);
        lscene.legacy = Some(lg);

        let mut s_leg = DrawList::new();
        lscene.draw_slider(&lassets, &mut s_leg, sl, 1800.0, 16.0, 0.0);
        assert_eq!(s_leg.bodies.len(), 1);
        assert_eq!(s_leg.bodies[0].body.a, 0.0, "Legacy TC slider interior must be transparent");
        assert!(s_leg.bodies[0].inner_colour.is_some_and(|c| c.a == 0.0));
        assert!((s_leg.bodies[0].border_colour.r - sl.colour.r).abs() < 0.02);
        assert!((s_leg.bodies[0].border_colour.g - sl.colour.g).abs() < 0.02);
        assert!((s_leg.bodies[0].border_colour.b - sl.colour.b).abs() < 0.02);

        let mut saw_arrow = false;
        let mut saw_circle = false;
        for q in s_leg.vertices.chunks_exact(4) {
            let u0 = q[0].uv[0];
            let v0 = q[0].uv[1];
            if (u0 - arrow_rect.x0 / latlas.width as f32).abs() < 1e-6
                && (v0 - arrow_rect.y0 / latlas.height as f32).abs() < 1e-6
            {
                saw_arrow = true;
            }
            if ((u0 - hc_rect.x0 / latlas.width as f32).abs() < 1e-6
                && (v0 - hc_rect.y0 / latlas.height as f32).abs() < 1e-6)
                || ((u0 - end_rect.x0 / latlas.width as f32).abs() < 1e-6
                    && (v0 - end_rect.y0 / latlas.height as f32).abs() < 1e-6)
            {
                saw_circle = true;
            }
        }
        assert!(saw_arrow, "Legacy reversearrow must still render under TC");
        assert!(!saw_circle, "Legacy head/tail/repeat CirclePiece must be hidden under TC");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn blinds_opens_on_breaks_and_closes_with_high_hp() {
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
120,192,2000,1,0,0:0:0:0:
380,192,8000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.lazer_mods.blinds = true;
        game.breaks = vec![(3000.0, 6000.0)];

        // Before first appear + 250 -> open (0.0); closed after 2500ms; opens during break.
        assert_eq!(blinds_break_multiplier(&game, 0.0), 0.0);
        assert!((blinds_break_multiplier(&game, 4500.0) - 0.0).abs() < 1e-6);
        let closed = blinds_break_multiplier(&game, 2400.0);
        assert!(closed > 0.5, "expected blinds closing after start, got {closed}");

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
        let mut scene = SceneState::new(&game, 1280, 720);
        assert!(scene.blinds);
        let mut list = DrawList::new();
        scene.update_and_draw_blinds(&game, &assets, &mut list, 2400.0);
        // 2 black boxes + 4 blinds-panel sprites = 6 quads (24 vertices).
        assert_eq!(list.vertices.len(), 24, "expected 2 black boxes + 4 blinds-panel quads");
    }

    #[test]
    fn no_scope_fades_cursor_and_smoke_by_combo_and_restores_on_spinner_and_break() {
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
120,192,1000,1,0,0:0:0:0:
256,192,5000,12,0,7000
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        game.lazer_mods.no_scope = true;
        game.lazer_mods.no_scope_hidden_combo = 10;
        game.breaks = vec![(2000.0, 4000.0)];
        game.score_events = vec![
            crate::game::ScoreEvent { time: 1000.0, combo: 5, score: 0, classic_score: 0, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
            crate::game::ScoreEvent { time: 1500.0, combo: 10, score: 0, classic_score: 0, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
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
        let mut scene = SceneState::new(&game, 1280, 720);
        let mut list = DrawList::new();
        // Combo 0 -> alpha 1.0 (snap on first frame).
        let snap = crate::game::snapshot_at(&game, 500.0);
        scene.build_frame(&game, &assets, &snap, &mut list);
        assert!((scene.ns_alpha - 1.0).abs() < 1e-4);

        // Seek to combo 10 -> reset snaps to hidden (MIN_ALPHA = 0.0002).
        scene.reset_animations();
        let mut list2 = DrawList::new();
        let snap2 = crate::game::snapshot_at(&game, 1600.0);
        scene.build_frame(&game, &assets, &snap2, &mut list2);
        assert!(scene.ns_alpha < 0.01, "expected NS cursor hidden at combo 10, got {}", scene.ns_alpha);

        // During break -> restored to 1.0.
        scene.reset_animations();
        let mut list3 = DrawList::new();
        let snap3 = crate::game::snapshot_at(&game, 2500.0);
        scene.build_frame(&game, &assets, &snap3, &mut list3);
        assert!((scene.ns_alpha - 1.0).abs() < 1e-4, "expected NS cursor restored during break");

        // During spinner -> restored to 1.0.
        scene.reset_animations();
        let mut list4 = DrawList::new();
        let snap4 = crate::game::snapshot_at(&game, 5500.0);
        scene.build_frame(&game, &assets, &snap4, &mut list4);
        assert!((scene.ns_alpha - 1.0).abs() < 1e-4, "expected NS cursor restored during spinner");
    }

    #[test]
    fn kiai_flash_defaults_off_and_tracks_beats() {
        use osu_parse::beatmap::TimingPoint;
        let tps = vec![TimingPoint { time: 1000.0, beat_length: 500.0 }];
        let kiai = vec![(0.0, false), (2000.0, true), (4000.0, false)];

        assert_eq!(kiai_flash_alpha(&tps, &kiai, 1500.0), 0.0, "outside kiai must be 0");
        let at_beat = kiai_flash_alpha(&tps, &kiai, 2000.0);
        assert!((at_beat - 0.3).abs() < 1e-5, "beat inside kiai must flash 0.3, got {at_beat}");
        let mid_beat = kiai_flash_alpha(&tps, &kiai, 2210.0);
        let expected_mid = value_at(210.0, 0.0, 420.0, 0.3, 0.0, Easing::OutSine) as f32;
        assert!((mid_beat - expected_mid).abs() < 1e-5);
        assert_eq!(kiai_flash_alpha(&tps, &kiai, 4000.0), 0.0, "after kiai ends must be 0");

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
0,500,4,1,0,100,1,1

[HitObjects]
256,192,1000,1,0,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let scene = SceneState::new(&game, 1280, 720);
        assert!(!scene.kiai_flash, "kiai_flash must be OFF by default");

        // Argon Pro KiaiFlash: 80ms OutQuint early rise to 0.25 at beat, then OutSine fade-out.
        let pre = argon_kiai_flash_alpha(&tps, &kiai, 1960.0);
        let exp_pre = value_at(1960.0, 1920.0, 2000.0, 0.0, 0.25, Easing::OutQuint) as f32;
        assert!((pre - exp_pre).abs() < 1e-5, "argon pre-beat flash mismatch: {pre} vs {exp_pre}");
        let peak = argon_kiai_flash_alpha(&tps, &kiai, 2000.0);
        assert!((peak - 0.25).abs() < 1e-5, "argon beat peak must be 0.25, got {peak}");
        let mid_argon = argon_kiai_flash_alpha(&tps, &kiai, 2210.0);
        let exp_mid_argon = value_at(210.0, 0.0, 420.0, 0.25, 0.0, Easing::OutSine) as f32;
        assert!((mid_argon - exp_mid_argon).abs() < 1e-5);
        assert_eq!(argon_kiai_flash_alpha(&tps, &kiai, 4100.0), 0.0, "after kiai ends must be 0");
        assert_eq!(game.kiai_ranges_until(5000.0), vec![(0.0, 5000.0)]);
    }

    #[test]
    fn kiai_flash_redline_early_activation_and_high_bpm_continuity() {
        use osu_parse::beatmap::TimingPoint;

        // 1. Kiai + new red timing point starting at 10000ms (preceded by 500ms BPM at 0ms):
        //    `BeatSyncedContainer` looks up control points at `t + 80`, so Argon ramps over [9920, 10000].
        let tps_red = vec![
            TimingPoint { time: 0.0, beat_length: 500.0 },
            TimingPoint { time: 10000.0, beat_length: 300.0 },
        ];
        let kiai_red = vec![(0.0, false), (10000.0, true)];
        let early = argon_kiai_flash_alpha(&tps_red, &kiai_red, 9960.0);
        let exp_early = value_at(9960.0, 9920.0, 10000.0, 0.0, 0.25, Easing::OutQuint) as f32;
        assert!((early - exp_early).abs() < 1e-5, "redline early activation: {early} vs {exp_early}");
        assert!((argon_kiai_flash_alpha(&tps_red, &kiai_red, 10000.0) - 0.25).abs() < 1e-5);

        // 2. High-BPM Argon Kiai (beat_length = 120ms = 500 BPM):
        //    FadeOut runs 80ms; at next beat's rise_start = 2040ms (40ms after beat 2000),
        //    alpha starts from remaining fade (~0.0732 OutSine), NEVER dipping to 0.
        let tps_fast = vec![TimingPoint { time: 2000.0, beat_length: 120.0 }];
        let kiai_fast = vec![(2000.0, true)];
        let start_a = value_at(40.0, 0.0, 80.0, 0.25, 0.0, Easing::OutSine);
        assert!(start_a > 0.05);
        let at_rise = argon_kiai_flash_alpha(&tps_fast, &kiai_fast, 2040.0);
        assert!((at_rise - start_a as f32).abs() < 1e-5, "high-BPM discontinuity: {at_rise} vs {start_a}");
        let mid_rise = argon_kiai_flash_alpha(&tps_fast, &kiai_fast, 2080.0);
        let exp_mid_rise = value_at(2080.0, 2040.0, 2120.0, start_a, 0.25, Easing::OutQuint) as f32;
        assert!((mid_rise - exp_mid_rise).abs() < 1e-5, "high-BPM ramp: {mid_rise} vs {exp_mid_rise}");

        // 3. Non-Kiai red timing point dropped mid-fade preserves previous beat's decaying tail.
        let tps_exit = vec![
            TimingPoint { time: 0.0, beat_length: 500.0 },
            TimingPoint { time: 4100.0, beat_length: 500.0 },
        ];
        let kiai_exit = vec![(0.0, true), (4001.0, false)];
        let leg_tail = kiai_flash_alpha(&tps_exit, &kiai_exit, 4210.0);
        let exp_leg_tail = value_at(210.0, 0.0, 420.0, 0.3, 0.0, Easing::OutSine) as f32;
        assert!((leg_tail - exp_leg_tail).abs() < 1e-5, "legacy tail cut off: {leg_tail} vs {exp_leg_tail}");
        let arg_tail = argon_kiai_flash_alpha(&tps_exit, &kiai_exit, 4210.0);
        let exp_arg_tail = value_at(210.0, 0.0, 420.0, 0.25, 0.0, Easing::OutSine) as f32;
        assert!((arg_tail - exp_arg_tail).abs() < 1e-5, "argon tail cut off: {arg_tail} vs {exp_arg_tail}");
    }

    #[test]
    fn flashlight_mod_combo_size_breaks_follow_delay_and_slider_dim() {
        use osu_replay_judge::mods::legacy_bits;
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

[Events]
2,15000,18000

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,200,10000,1,0,0:0:0:0:
100,200,11000,2,0,L|300:200,1,200
100,200,20000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, legacy_bits::FLASHLIGHT, false, false).unwrap();
        assert!(game.flashlight);
        // Inject synthetic combo timeline covering 0 -> 100 -> 200 to test combo-based shrink.
        game.score_events = vec![
            crate::game::ScoreEvent { time: 10000.0, combo: 100, score: 1000, classic_score: 1000, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
            crate::game::ScoreEvent { time: 10500.0, combo: 200, score: 2000, classic_score: 2000, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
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
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.hud.visible = false;

        let mk_snap = |t: f64, x: f32, y: f32, tracking: bool| crate::game::FrameSnap {
            time: t,
            cursor: osu_parse::vec2::Vec2::new(x, y),
            left: false,
            right: false,
            smoke: false,
            sliders: if tracking { vec![(1, true)] } else { vec![] },
            spinners: vec![],
        };
        let find_fl = |list: &DrawList| {
            list.vertices
                .chunks_exact(4)
                .find(|q| (q[0].aux[0] - crate::draw::MODE_FLASHLIGHT).abs() < 1e-4)
                .expect("expected MODE_FLASHLIGHT quad")
                .to_vec()
        };

        // Frame 1 at t = 9500 (combo 0, non-break): radius = 125 * pf, pos = cursor (100, 200).
        let mut l1 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(9500.0, 100.0, 200.0, false), &mut l1);
        let fl1 = find_fl(&l1);
        assert!((fl1[0].aux[1] - 125.0 * scene.mapper.pf).abs() < 0.05);
        assert!((fl1[0].aux[3] - 0.0).abs() < 1e-5);

        // Frame 2 at t = 9560 (+60ms), cursor jumps to (300, 200): FL follows with 120ms Out lag (< 300).
        let mut l2 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(9560.0, 300.0, 200.0, false), &mut l2);
        let fl2 = find_fl(&l2);
        let cur_fl_x = -fl2[0].local[0];
        let expected_lag = (100.0 + 200.0 * Easing::Out.apply(60.0 / 120.0) as f32) * scene.mapper.pf + scene.mapper.pf([0.0, 0.0])[0];
        assert!((cur_fl_x - expected_lag).abs() < 0.2, "FL lag x={cur_fl_x} != {expected_lag}");

        // Combo = 100 at t = 10100 (+540ms, ample time to shrink to 125 * 0.8125).
        let mut l3 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10100.0, 300.0, 200.0, false), &mut l3);
        let fl3 = find_fl(&l3);
        assert!((fl3[0].aux[1] - 125.0 * 0.8125 * scene.mapper.pf).abs() < 0.1);

        // Combo = 200 after 500ms at t = 11000 + tracking slider -> radius 125 * 0.625, dim = 0.8!
        let mut l4 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(11020.0, 300.0, 200.0, true), &mut l4);
        let fl4 = find_fl(&l4);
        assert!((fl4[0].aux[1] - 125.0 * 0.625 * scene.mapper.pf).abs() < 0.1);
        assert!((fl4[0].aux[3] - 0.8).abs() < 1e-5, "slider tracking dim must be 0.8");

        // Break at [15000, 18000): FL expands toward 125 * 2.5 = 312.5; after 1000ms reaches full 312.5.
        let mut l5 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(16200.0, 300.0, 200.0, false), &mut l5);
        let fl5 = find_fl(&l5);
        assert!((fl5[0].aux[1] - 125.0 * 2.5 * scene.mapper.pf).abs() < 0.1);
    }

    #[test]
    fn flashlight_dt_hd_ez_pause_toggle_and_dense_sliders() {
        use osu_replay_judge::mods::legacy_bits;
        let map = "\
osu file format v14

[General]
Mode: 0

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:5
ApproachRate:0
SliderMultiplier:1.4
SliderTickRate:1

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,200,10000,1,0,0:0:0:0:
100,200,10500,1,0,0:0:0:0:
";
        let mods_bits = legacy_bits::FLASHLIGHT | legacy_bits::HIDDEN | legacy_bits::DOUBLETIME;
        let mut game = crate::game::load_autoplay_content(map, mods_bits, false, false).unwrap();
        assert!(game.flashlight);
        assert!(game.hidden);
        assert!((game.rate - 1.5).abs() < 1e-6);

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
        let mk_snap = |t: f64, x: f32, y: f32| crate::game::FrameSnap {
            time: t,
            cursor: osu_parse::vec2::Vec2::new(x, y),
            left: false,
            right: false,
            smoke: false,
            sliders: vec![],
            spinners: vec![],
        };
        let find_fl = |list: &DrawList| {
            list.vertices
                .chunks_exact(4)
                .find(|q| (q[0].aux[0] - crate::draw::MODE_FLASHLIGHT).abs() < 1e-4)
                .expect("expected MODE_FLASHLIGHT quad")
                .to_vec()
        };

        // EZ / low-AR lead-in (`preempt` > 2000ms -> AR0 preempt 1800 here vs AR0 EZ preempt;
        // verify GameplayStartTime = first_start - preempt.max(2000) directly with preempt 2400).
        assert!(fl_is_break_at(&[], Some(10000.0 - 2400.0), None, 7924.0));
        assert!(!fl_is_break_at(&[], Some(10000.0 - 2400.0), None, 7926.0));
        // Incomplete beatmap: must NOT expand after last object end_time when body_judged == None.
        assert!(!fl_is_break_at(&[], Some(8000.0), None, 25000.0));
        // Completed beatmap (`HasCompleted`): expands from actual completion time (`completed_at`).
        assert!(!fl_is_break_at(&[], Some(8000.0), Some(10550.0), 10540.0));
        assert!(fl_is_break_at(&[], Some(8000.0), Some(10550.0), 10550.0));

        // Inject combo=100 at t=10000 to verify DT beatmap clock (not real wall clock!) drives
        // both follow delay and size shrink, and verify pause (t == last_t) freezes FL state.
        game.score_events = vec![crate::game::ScoreEvent {
            time: 10000.0,
            combo: 100,
            score: 1000,
            classic_score: 1000,
            accuracy: 1.0,
            counts: [0; 4],
            slider_breaks: 0,
        }];
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.hud.visible = false;

        let mut l1 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(9940.0, 100.0, 200.0), &mut l1);
        let fl1 = find_fl(&l1);
        assert!((fl1[0].aux[1] - 125.0 * scene.mapper.pf).abs() < 0.05);

        // +60ms beatmap time under DT (1.5x) to t=10000 where combo hits 100:
        // beatmap fl_dt = 60ms -> Easing::Out(60/120) = 0.75 (NOT wall dt_real = 40ms),
        // and size shrinks on beatmap fl_dt = 60ms: delta = 125 * (1.875/1000) * 60 = 14.0625.
        let mut l2 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10000.0, 300.0, 200.0), &mut l2);
        let fl2 = find_fl(&l2);
        let fl2_x = -fl2[0].local[0];
        let expected_dt_lag_x =
            (100.0 + 200.0 * Easing::Out.apply(60.0 / 120.0) as f32) * scene.mapper.pf + scene.mapper.pf([0.0, 0.0])[0];
        assert!(
            (fl2_x - expected_dt_lag_x).abs() < 0.2,
            "DT FL must step on beatmap fl_dt: got {fl2_x}, expected {expected_dt_lag_x}"
        );
        let expected_r2 = (125.0 - 125.0 * (1.875 / 1000.0) * 60.0) * scene.mapper.pf;
        assert!(
            (fl2[0].aux[1] - expected_r2).abs() < 0.15,
            "DT FL shrink radius mismatch: got {}, expected {expected_r2}",
            fl2[0].aux[1]
        );

        // Paused / duplicate timestamp (`t == last_t`): cursor moves, FL position and radius must stay frozen!
        let mut l_pause = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10000.0, 450.0, 200.0), &mut l_pause);
        let fl_pause = find_fl(&l_pause);
        assert!(
            ((-fl_pause[0].local[0]) - fl2_x).abs() < 1e-4,
            "Paused frame must not advance FL follow position"
        );
        assert!(
            (fl_pause[0].aux[1] - fl2[0].aux[1]).abs() < 1e-4,
            "Paused frame must not advance FL size"
        );

        // Toggle FL off -> on resets `fl_initialized`: next enabled frame snaps cleanly to cursor.
        scene.flashlight = false;
        let mut l_off = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10040.0, 450.0, 200.0), &mut l_off);
        scene.flashlight = true;
        let mut l_on = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10080.0, 420.0, 220.0), &mut l_on);
        let fl_on = find_fl(&l_on);
        let expected_snap_x = scene.mapper.pf([420.0, 220.0])[0];
        assert!(
            ((-fl_on[0].local[0]) - expected_snap_x).abs() < 0.1,
            "Re-enabling FL must snap cleanly to current cursor"
        );

        // HD + FL: second object (`t = 10100`) must have NO approach circle, while first circle retains it when active.
        assert_eq!(game.hd_first_object, 0);

        // Dense / short / early-hit / mid-release / consecutive slider dimming (`fl_slider_dimming`):
        let mk_dense_slider = |idx: usize, start: f64, end: f64, bt: f64, tracking_events: Vec<(f64, bool)>| crate::game::ObjView {
            index: idx,
            kind: crate::game::ObjKind::Slider,
            start_time: start,
            end_time: end,
            position: [100.0, 200.0],
            end_position: [200.0, 200.0],
            radius: 36.0,
            scale: 1.0,
            preempt: 450.0,
            fade_in: 400.0,
            new_combo: false,
            colour: Colour::WHITE,
            combo_index: 0,
            combo_colour_index: 0,
            number: 1,
            slider_points: vec![[0.0, 0.0], [100.0, 0.0]],
            slider_cum: vec![0.0, 100.0],
            slider_len: 100.0,
            body_points: Vec::new(),
            body_cum: Vec::new(),
            body_len: 100.0,
            slider_distance: 100.0,
            span_count: 1,
            duration: end - start,
            nested: Vec::new(),
            spins_required: 0.0,
            maximum_bonus_spins: 0,
            head_judged: None,
            body_judged: Some((bt, osu_replay_judge::score::HitResult::Great)),
            shake_times: Vec::new(),
            follow_events: Vec::new(),
            tracking_events,
        };
        game.objects = vec![
            // Short 20ms DT slider (between 60fps snaps!), early hit at 990: dims only on [1000, 1020].
            mk_dense_slider(0, 1000.0, 1020.0, 1020.0, vec![(990.0, true)]),
            // Slider with mid-stream release at 1250 and re-catch at 1350.
            mk_dense_slider(1, 1100.0, 1500.0, 1500.0, vec![(1100.0, true), (1250.0, false), (1350.0, true)]),
            // Unhit slider followed immediately by a tracked slider starting at 2000.
            mk_dense_slider(2, 1600.0, 2000.0, 2000.0, vec![]),
            mk_dense_slider(3, 2000.0, 2200.0, 2200.0, vec![(2000.0, true)]),
        ];
        // Even with empty `snap.sliders`, sub-frame `tracking_events` governs dimming accurately!
        assert!(!fl_slider_dimming(&game, &mk_snap(995.0, 100.0, 200.0), 995.0), "must not dim before slider start_time");
        assert!(fl_slider_dimming(&game, &mk_snap(1005.0, 100.0, 200.0), 1005.0), "short 20ms DT slider must dim mid-slider even without snap.sliders");
        assert!(!fl_slider_dimming(&game, &mk_snap(1021.0, 100.0, 200.0), 1021.0), "short slider must undim after active_end");
        assert!(!fl_slider_dimming(&game, &mk_snap(1300.0, 100.0, 200.0), 1300.0), "released mid-slider must undim immediately");
        assert!(fl_slider_dimming(&game, &mk_snap(1360.0, 100.0, 200.0), 1360.0), "re-caught slider must re-dim");
        assert!(fl_slider_dimming(&game, &mk_snap(2005.0, 100.0, 200.0), 2005.0), "second tracked slider must dim even if prior slider was unhit");
    }

    #[test]
    fn flashlight_substeps_curved_dt_cursor_frames() {
        use osu_replay_judge::mods::legacy_bits;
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
100,200,10000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(
            map,
            legacy_bits::FLASHLIGHT | legacy_bits::DOUBLETIME,
            false,
            false,
        )
        .unwrap();
        game.cursor_frames = vec![
            (10000.0, 100.0, 100.0),
            (10012.5, 200.0, 300.0), // 90-deg corner mid-25ms DT frame!
            (10025.0, 300.0, 100.0),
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
        let mut scene = SceneState::new(&game, 1280, 720);
        scene.hud.visible = false;

        let mk_snap = |t: f64| {
            let c = crate::game::cursor_at(&game, t);
            crate::game::FrameSnap {
                time: t,
                cursor: c,
                left: false,
                right: false,
                smoke: false,
                sliders: vec![],
                spinners: vec![],
            }
        };
        let find_fl = |list: &DrawList| {
            list.vertices
                .chunks_exact(4)
                .find(|q| (q[0].aux[0] - crate::draw::MODE_FLASHLIGHT).abs() < 1e-4)
                .expect("expected MODE_FLASHLIGHT quad")
                .to_vec()
        };

        let mut l1 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10000.0), &mut l1);
        let mut l2 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(10025.0), &mut l2);
        let fl2 = find_fl(&l2);
        let fl_y = -fl2[0].local[1];
        let y_100 = scene.mapper.pf([100.0, 100.0])[1];
        assert!(
            fl_y > y_100 + 20.0 * scene.mapper.pf,
            "FL sub-stepping must pull Y toward intermediate 10012.5 corner: fl_y={fl_y}, y100={y_100}"
        );
    }

    #[test]
    fn cursor_expand_interruption_recontinuation_and_overlap() {
        use crate::game::{CursorActionEvent, CursorActionKind};

        // Sequence:
        // 1000: Expand
        // 1050: Contract (interrupts Expand halfway through Legacy 100ms / early in Argon 400ms)
        // 1090: Expand (interrupts Contract mid-fade-down, snaps to 1.0 -> full duration)
        // 1130: Expand (overlapping K2 press while K1 held -> re-expands from 1.0)
        // 1300: Contract (all keys released after holding)
        let actions = vec![
            CursorActionEvent { time: 1000.0, kind: CursorActionKind::Expand },
            CursorActionEvent { time: 1050.0, kind: CursorActionKind::Contract },
            CursorActionEvent { time: 1090.0, kind: CursorActionKind::Expand },
            CursorActionEvent { time: 1130.0, kind: CursorActionKind::Expand },
            CursorActionEvent { time: 1300.0, kind: CursorActionKind::Contract },
        ];

        for rate in [1.0, 1.5, 0.75] {
            // --- Legacy cursor (`1.3`, `100ms Out` / `100ms Out`) ---
            // Mid-expand interruption by Contract@1050: starts from value_at(1050, 1000, 1100, 1.0, 1.3, Out)
            let s_at_1050 = value_at(1050.0, 1000.0, 1100.0, 1.0, 1.3, Easing::Out);
            let exp_1075 = value_at(1075.0, 1050.0, 1150.0, s_at_1050, 1.0, Easing::Out);
            assert!((cursor_expand_at(&actions, 1075.0, rate, true, true) - exp_1075).abs() < 1e-12);
            // Mid-contract re-continuation by Expand@1090: snaps to 1.0 and eases to 1.3 over 100ms
            assert!((cursor_expand_at(&actions, 1090.0, rate, true, true) - 1.0).abs() < 1e-12);
            let exp_1110 = value_at(1110.0, 1090.0, 1190.0, 1.0, 1.3, Easing::Out);
            assert!((cursor_expand_at(&actions, 1110.0, rate, true, true) - exp_1110).abs() < 1e-12);
            // Overlapping K2 press@1130: resets cleanly to 1.0 -> 1.3 over [1130, 1230]
            assert!((cursor_expand_at(&actions, 1130.0, rate, true, true) - 1.0).abs() < 1e-12);
            assert!((cursor_expand_at(&actions, 1230.0, rate, true, true) - 1.3).abs() < 1e-12);
            // Release after hold@1300 -> contracts 1.3 -> 1.0 over [1300, 1400]
            let exp_1350 = value_at(1350.0, 1300.0, 1400.0, 1.3, 1.0, Easing::Out);
            assert!((cursor_expand_at(&actions, 1350.0, rate, true, true) - exp_1350).abs() < 1e-12);
            assert!((cursor_expand_at(&actions, 1400.0, rate, true, true) - 1.0).abs() < 1e-12);

            // --- Argon/Default cursor (`1.2`, `400ms OutElasticHalf` / `400ms OutQuad`) ---
            let a_at_1050 = value_at(1050.0, 1000.0, 1400.0, 1.0, 1.2, Easing::OutElasticHalf);
            let a_exp_1075 = value_at(1075.0, 1050.0, 1450.0, a_at_1050, 1.0, Easing::OutQuad);
            assert!((cursor_expand_at(&actions, 1075.0, rate, false, true) - a_exp_1075).abs() < 1e-12);
            assert!((cursor_expand_at(&actions, 1130.0, rate, false, true) - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn follow_circle_timestamps_and_end_time_release_parity() {
        use crate::game::{FollowEvent, FollowEventKind, NestedView};

        // 1. Legacy early slider-head press: `remainingTime = end_time - raw_time`
        // (start=1000, end=1120 -> duration=120ms, raw_time=960 -> remaining=160ms,
        // NOT 120ms; alpha completes in min(60, 160)=60ms and scale runs min(180, 160)=160ms).
        let mut short_obj = test_slider(1);
        short_obj.start_time = 1000.0;
        short_obj.end_time = 1120.0;
        short_obj.follow_events = vec![
            FollowEvent { time: 1000.0, raw_time: 960.0, kind: FollowEventKind::Press },
        ];
        let (ls_mid, la_mid) = legacy_follow_circle_at(&short_obj, 1080.0);
        let expected_ls = value_at(1080.0, 1000.0, 1160.0, 1.0, 2.0, Easing::Out);
        assert!((ls_mid - expected_ls).abs() < 1e-9, "got {ls_mid} expected {expected_ls}");
        assert!((la_mid - 1.0).abs() < 1e-9);

        // 2. Release at EXACT `end_time` after early tail hit (`1964 < 2000`) cancels `End` in Argon.
        let mut edge_obj = test_slider(1);
        edge_obj.start_time = 1000.0;
        edge_obj.end_time = 2000.0;
        edge_obj.nested.push(NestedView {
            kind: NestedKind::Tail,
            time: 1964.0,
            position: [200.0, 192.0],
            span_index: 0,
            path_progress: 1.0,
            judged: Some((1964.0, HitResult::SliderTailHit)),
        });
        edge_obj.follow_events = vec![
            FollowEvent { time: 1000.0, raw_time: 1000.0, kind: FollowEventKind::Press },
            FollowEvent { time: 2000.0, raw_time: 2000.0, kind: FollowEventKind::Release },
            FollowEvent { time: 2000.0, raw_time: 2000.0, kind: FollowEventKind::End },
        ];
        let (as_2050, aa_2050) = argon_follow_circle_at(&edge_obj, 2050.0);
        let expected_as = value_at(2050.0, 2000.0, 2150.0, FOLLOW_AREA as f64, FOLLOW_AREA as f64 * 1.2, Easing::OutQuint);
        let expected_aa = value_at(2050.0, 2000.0, 2150.0, 1.0, 0.0, Easing::OutQuint);
        assert!((as_2050 - expected_as).abs() < 1e-6);
        assert!((aa_2050 - expected_aa).abs() < 1e-6);
    }

    #[test]
    fn legacy_overlap_judgement_layering_and_kiai_tint_parity() {
        let tmp = std::env::temp_dir().join(format!("legacy_kiai_tint_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("skin.ini"), "[General]\nVersion: 2.5\n").unwrap();
        for name in ["hitcircle.png", "hitcircleoverlay.png"] {
            let file = std::fs::File::create(tmp.join(name)).unwrap();
            let mut enc = png::Encoder::new(file, 32, 32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![255u8; 32 * 32 * 4]).unwrap();
            w.finish().unwrap();
        }
        let mut skin = crate::skin::load_skin(Some(&tmp)).unwrap();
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
        let lg = LegacyCache::new(&skin, &[]);
        let m = Mapper::new(1280, 720);
        let mut obj = test_slider(1);
        obj.kind = ObjKind::Circle;
        obj.scale = 1.0;

        let accent = Colour::rgb(0.2, 0.6, 0.9);
        let expected_tint = accent.mul_linear(legacy_kiai_tint(accent));
        let mut list = DrawList::new();
        draw_circle_piece(
            Some(&lg),
            &assets,
            &mut list,
            &m,
            &obj,
            accent,
            1.0,
            1.0,
            1,
            true,
            false,
            false,
            0.0,
            1000.0,
            true,
            0.0,
            LegacyCircleLayers::BaseOnly,
            0.3,
        );
        list.finish();
        // Repeat-slider BaseOnly must include BOTH the base circle (Alpha) AND
        // the kiai flash (Additive, tinted by accent * legacy_kiai_tint(accent))
        // so that OverlayOnly stays above ReverseArrow and OverlayLayer.
        assert_eq!(list.runs.len(), 2);
        assert_eq!(list.runs[1].0, Blend::Additive);
        let c = list.vertices[4].color;
        assert!((c[0] - expected_tint.r).abs() < 1e-4, "r={} expected {}", c[0], expected_tint.r);
        assert!((c[1] - expected_tint.g).abs() < 1e-4, "g={} expected {}", c[1], expected_tint.g);
        assert!((c[2] - expected_tint.b).abs() < 1e-4, "b={} expected {}", c[2], expected_tint.b);

        // OverlayOnly must NOT emit a duplicate kiai flash above overlay/reverse arrow.
        let mut ov_list = DrawList::new();
        draw_circle_piece(
            Some(&lg),
            &assets,
            &mut ov_list,
            &m,
            &obj,
            accent,
            1.0,
            1.0,
            1,
            true,
            false,
            false,
            0.0,
            1000.0,
            true,
            0.0,
            LegacyCircleLayers::OverlayOnly,
            0.3,
        );
        ov_list.finish();
        assert!(
            ov_list.runs.iter().all(|r| r.0 == Blend::Alpha),
            "OverlayOnly must not emit Additive kiai flash"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn smoke_lifetime_and_animation_curves_match_lazer() {
        // 1. LifetimeEnd formula (`SmokeSegment.FinishDrawing`).
        assert_eq!(smoke_lifetime_end(1000.0, 1000.0), 9000.0); // 0ms hold -> end + 8000
        let l_2s = smoke_lifetime_end(1000.0, 3000.0);
        assert!((l_2s - (3000.0 + 8000.0 + 2000.0 / 3.0 + 1000.0)).abs() < 1e-6);
        let l_6s = smoke_lifetime_end(1000.0, 7000.0); // trunc clamped to 4000
        assert!((l_6s - (7000.0 + 8000.0 + 4000.0 / 3.0 + 2000.0)).abs() < 1e-6);
        assert!(smoke_lifetime_end(1000.0, f64::INFINITY).is_infinite());

        // 2. Causal PointColour while held (`t < seg_end`): FinishDrawing hasn't run yet!
        //    Even when release happens at seg_end=1500, at t=1490 point_time=1050 must still
        //    use initial fade-out (NOT premature re-fade-in or final fade-out).
        let held_a = smoke_point_alpha(1000.0, 1500.0, 1050.0, 1490.0);
        let expected_held_a = (1.0 - (440.0 / 4000.0)) as f32 * 0.6;
        assert!(
            (held_a - expected_held_a).abs() < 1e-5,
            "held alpha {held_a} != {expected_held_a}"
        );
        // At exact birth time t == point_time, initial fade hasn't ticked (> 0), alpha == 1.0.
        assert_eq!(smoke_point_alpha(1000.0, 3000.0, 1200.0, 1200.0), 1.0);
        // After 4000ms held, a point reaches alpha 0 during initial fade-out.
        assert_eq!(smoke_point_alpha(1000.0, 10000.0, 1000.0, 5000.0), 0.0);

        // 3. Re-fade-in wave + final fade-out after release (short hold [1000, 3000], trunc=2000).
        //    Point at t=2500 (x = 1500 after first_after=1000):
        //    - Re-fade-in starts when dt = x/3 = 500 -> t = 3500; by t = 3550 (dt=550) it finishes (~1.0),
        //      Wait: final fade-out starts when dt = x/2 = 750 -> t = 3750!
        //    At t = 3525 (25ms into 50ms OutQuint re-fade-in, before final fade-out at 3750):
        let re_a = smoke_point_alpha(1000.0, 3000.0, 2500.0, 3525.0);
        let base_a = (1.0 - ((3000.0 - 2500.0) / 4000.0)) as f32 * 0.6;
        let f_re = 1.0 - (1.0 - 0.5_f32).powi(5);
        let exp_re = f_re * (1.0 - base_a) + base_a;
        assert!((re_a - exp_re).abs() < 1e-5, "re-fade alpha {re_a} != {exp_re}");
        // At t = 3750 + 4000 = 7750 (halfway through 8000ms InQuint final fade-out):
        let fin_a = smoke_point_alpha(1000.0, 3000.0, 2500.0, 7750.0);
        let exp_fin = 1.0 - 0.5_f32.powi(5);
        assert!((fin_a - exp_fin).abs() < 1e-5, "final alpha {fin_a} != {exp_fin}");
        // At t = 3750 + 8000 = 11750: faded to 0.
        assert_eq!(smoke_point_alpha(1000.0, 3000.0, 2500.0, 11750.0), 0.0);

        // 4. Scale (0.65 -> 1.0 over 1200ms OutQuint) & rotation (500ms OutQuint, |delta| <= 0.25).
        assert!((smoke_point_scale(1000.0, 1000.0) - 0.65).abs() < 1e-6);
        let s_mid = smoke_point_scale(1000.0, 1600.0);
        let exp_s_mid = (1.0 - 0.5_f32.powi(5)) * 0.35 + 0.65;
        assert!((s_mid - exp_s_mid).abs() < 1e-5);
        assert!((smoke_point_scale(1000.0, 2200.0) - 1.0).abs() < 1e-6);
        assert!((smoke_point_angle(1.0, 0.25, 1000.0, 1000.0) - 1.0).abs() < 1e-6);
        assert!((smoke_point_angle(1.0, 0.25, 1000.0, 1500.0) - 1.25).abs() < 1e-6);

        // 5. Point spacing (`point_interval = width * 7 / 8`): stationary press = 1 pt;
        //    straight drag past 10 intervals at width=5.28 (interval=4.62) = 1 + 10 = 11 pts.
        let width = DEFAULT_SMOKE_DISPLAY_SIZE * SMOKE_SIZE_FACTOR; // 32 * 0.165 = 5.28
        let stroke = crate::game::SmokeStroke {
            start_time: 1000.0,
            end_time: Some(1500.0),
            samples: vec![
                (1000.0, 100.0, 100.0),
                (1000.0, 100.0, 100.0),
                (1500.0, 146.25, 100.0),
            ],
        };
        let segs_a = build_smoke_segments(&[stroke.clone()], width);
        let segs_b = build_smoke_segments(&[stroke], width);
        assert_eq!(segs_a[0].points.len(), 11);
        assert_eq!(segs_a[0].points[0].pos, [100.0, 100.0]);
        assert!((segs_a[0].points[10].pos[0] - 146.2).abs() < 1e-3);
        assert_eq!(segs_a[0].points[3].angle, segs_b[0].points[3].angle);
    }

    #[test]
    fn smoke_renders_additive_behind_objects_and_lingers_after_release() {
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
256,192,2000,1,0,0:0:0:0:
";
        let mut game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        // Smoke held 1000..=3000 -> LifetimeEnd = 3000 + 8000 + 2000/3 + 1000 = 12666.667ms.
        game.smoke_strokes = vec![crate::game::SmokeStroke {
            start_time: 1000.0,
            end_time: Some(3000.0),
            samples: vec![(1000.0, 200.0, 192.0), (3000.0, 300.0, 192.0)],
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
        let rect = atlas.region_rect(crate::draw::Region::CursorSmoke);
        let u0 = rect.x0 / atlas.width as f32;
        let v0 = rect.y0 / atlas.height as f32;
        let count_smoke_quads = |list: &DrawList| -> usize {
            list.vertices
                .chunks_exact(4)
                .filter(|q| {
                    (q[0].aux[0] - crate::draw::MODE_TEXTURED).abs() < 1e-4
                        && (q[0].uv[0] - u0).abs() < 1e-5
                        && (q[0].uv[1] - v0).abs() < 1e-5
                })
                .count()
        };

        let mut scene = SceneState::new(&game, 1280, 720);
        scene.hud.visible = false;
        let mk_snap = |t: f64| crate::game::FrameSnap {
            time: t,
            cursor: osu_parse::vec2::Vec2::new(256.0, 192.0),
            left: false,
            right: false,
            smoke: false,
            sliders: vec![],
            spinners: vec![],
        };

        // Before press: 0 smoke quads.
        let mut l_pre = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(900.0), &mut l_pre);
        assert_eq!(count_smoke_quads(&l_pre), 0);

        // During hold (t=2000, hit circle is also visible at start_time=2000):
        // Smoke draws BEFORE hit objects (`OsuPlayfield.SmokeContainer` Z-order) and uses Additive blend!
        let mut l_hold = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(2000.0), &mut l_hold);
        assert!(count_smoke_quads(&l_hold) >= 10);
        assert_eq!(l_hold.runs[0].0, Blend::Additive, "first gameplay run must be Additive Smoke behind objects");

        // During linger window after release (t = 7000, 4s after release): still visible.
        let mut l_linger = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(7000.0), &mut l_linger);
        assert!(count_smoke_quads(&l_linger) >= 15);

        // Past LifetimeEnd (t = 12700 > 12666.67): 0 smoke quads.
        let mut l_done = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(12700.0), &mut l_done);
        assert_eq!(count_smoke_quads(&l_done), 0);
    }

    #[test]
    fn break_overlay_timing_curves_and_countdown() {
        // Short break (< 650ms): no overlay.
        assert!(break_overlay_state_at(&[(1000.0, 1649.0)], 1300.0).is_none());

        // Boundary break (exact 650ms): fades in [1000..1325), fades out [1325..1650].
        let b650 = break_overlay_state_at(&[(1000.0, 1650.0)], 1162.5).expect("650ms break has effect");
        assert!((b650.fade_alpha - 0.5).abs() < 1e-5);
        assert_eq!(b650.bar_target, 0.0);

        // 3500ms break [10000, 13500]: period = [10000, 13175], period_dur = 3175.
        let breaks = [(10000.0, 13500.0)];
        let s0 = break_overlay_state_at(&breaks, 10000.0).unwrap();
        assert_eq!(s0.fade_alpha, 0.0);
        assert_eq!(s0.countdown_secs, 4); // ceil(3.5) = 4
        assert!((s0.counter_x - (-50.0)).abs() < 1e-4);
        assert!((s0.info_x - 50.0).abs() < 1e-4);
        assert_eq!(s0.adjust_box_frac, 0.0);
        assert!((s0.bar_target - (3175.0 - 325.0) / 3175.0).abs() < 1e-6);
        assert!((s0.glow_arrow_x - 0.6).abs() < 1e-5);
        assert!((s0.blur_arrow_x - 0.7).abs() < 1e-5);

        // Fade-in midpoint (t = 10162.5): alpha 0.5, OutQuint ease.
        let s_in = break_overlay_state_at(&breaks, 10162.5).unwrap();
        assert!((s_in.fade_alpha - 0.5).abs() < 1e-5);
        let q5 = Easing::OutQuint.apply(0.5) as f32;
        assert!((s_in.counter_x - (-50.0 * (1.0 - q5))).abs() < 1e-3);
        assert!((s_in.info_x - (50.0 * (1.0 - q5))).abs() < 1e-3);
        assert!((s_in.adjust_box_frac - 0.3 * q5).abs() < 1e-5);
        assert!((s_in.glow_arrow_x - (0.6 + (0.22 - 0.6) * q5)).abs() < 1e-5);
        assert!((s_in.blur_arrow_x - (0.7 + (0.38 - 0.7) * q5)).abs() < 1e-5);

        // Full fade-in reached at t = 10325; countdown transitions 4 -> 3 -> 2 -> 1 -> 0.
        let s_full = break_overlay_state_at(&breaks, 10325.0).unwrap();
        assert!((s_full.fade_alpha - 1.0).abs() < 1e-5);
        assert!((s_full.counter_x).abs() < 1e-5);
        assert!((s_full.info_x).abs() < 1e-5);
        assert!((s_full.adjust_box_frac - 0.3).abs() < 1e-5);
        assert!((s_full.glow_arrow_x - 0.22).abs() < 1e-5);
        assert!((s_full.blur_arrow_x - 0.38).abs() < 1e-5);

        assert_eq!(break_overlay_state_at(&breaks, 10500.0).unwrap().countdown_secs, 3);
        assert_eq!(break_overlay_state_at(&breaks, 11500.0).unwrap().countdown_secs, 2);
        assert_eq!(break_overlay_state_at(&breaks, 12500.0).unwrap().countdown_secs, 1);
        assert_eq!(break_overlay_state_at(&breaks, 13500.0).unwrap().countdown_secs, 0);

        // Bar reaches 0 target at period_end - 325 = 12850, and adjust_box_frac snaps to 0 at period_end = 13175.
        assert_eq!(break_overlay_state_at(&breaks, 12850.0).unwrap().bar_target, 0.0);
        let s_out = break_overlay_state_at(&breaks, 13337.5).unwrap();
        assert!((s_out.fade_alpha - 0.5).abs() < 1e-5);
        assert_eq!(s_out.adjust_box_frac, 0.0);
        assert!((s_out.glow_arrow_x - (0.22 + (0.6 - 0.22) * q5)).abs() < 1e-5);
        assert!((s_out.blur_arrow_x - (0.38 + (0.7 - 0.38) * q5)).abs() < 1e-5);

        assert_eq!(format_break_accuracy(0.899999), "89.99%");
        assert_eq!(format_break_accuracy(1.0), "100.00%");
    }

    #[test]
    fn break_overlay_renders_above_hud_and_below_cursor_with_damped_bar() {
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

[Events]
2,5000,9000

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
100,200,4000,1,0,0:0:0:0:
300,200,10000,1,0,0:0:0:0:
";
        let game = crate::game::load_autoplay_content(map, 0, false, false).unwrap();
        let mut skin = crate::skin::load_skin(None).unwrap();
        let (atlas, fonts) = crate::build_atlas(None, None, None, &mut skin, 4096, None);
        // Verify numeric/venera font carries countdown digits '0'..='9'.
        for d in ["0", "1", "2", "3", "4", "9"] {
            assert!(
                crate::draw::ttf_measure(&fonts.venera, d, 33.0, 0.0).0 > 0.0,
                "venera must have glyph width for {d}"
            );
        }
        // Verify BreakArrowGlow & BreakArrowBlur SDF + Gaussian textures.
        let (glow_img, blur_img) = crate::draw::break_arrow_images();
        assert_eq!((glow_img.width, glow_img.height), (120, 120));
        assert_eq!((blur_img.width, blur_img.height), (128, 128));
        assert_eq!(glow_img.rgba[3], 0, "outer corner of GlowIcon should be transparent");
        assert_eq!(blur_img.rgba[3], 0, "outer corner of BlurredIcon should be transparent");
        let max_glow_a = glow_img.rgba.iter().skip(3).step_by(4).copied().max().unwrap_or(0);
        let max_blur_a = blur_img.rgba.iter().skip(3).step_by(4).copied().max().unwrap_or(0);
        assert_eq!(max_glow_a, 255, "GlowIcon must have crisp opaque center stroke");
        assert!(max_blur_a > 40 && max_blur_a < 230, "BlurredIcon must have soft blurred halo peak (got {max_blur_a})");
        let assets = Assets {
            atlas: &atlas,
            bold: &fonts.bold,
            semibold: &fonts.semibold,
            light: &fonts.light,
            venera: &fonts.venera,
            regular: &fonts.regular,
            skin: &skin,
        };
        let mut scene = SceneState::new(&game, 1280, 720);
        let mk_snap = |t: f64| crate::game::FrameSnap {
            time: t,
            cursor: osu_parse::vec2::Vec2::new(256.0, 192.0),
            left: false,
            right: false,
            smoke: false,
            sliders: vec![],
            spinners: vec![],
        };
        let shadow_idx = |list: &DrawList| -> Option<usize> {
            list.vertices
                .chunks_exact(4)
                .position(|q| (q[0].aux[0] - crate::draw::MODE_RRECT_SHADOW).abs() < 1e-4)
        };

        // Outside break (t = 4000): no break shadow backdrop.
        let mut l_pre = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(4000.0), &mut l_pre);
        assert!(shadow_idx(&l_pre).is_none());

        // Enter break [5000, 9000] step-by-step: verify damped bar & layering (above HUD, below cursor).
        let mut l_b0 = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(5000.0), &mut l_b0);
        assert!(shadow_idx(&l_b0).is_none(), "t=5000 has fade_alpha=0 so shadow not emitted");

        let mut l_mid = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(5325.0), &mut l_mid);
        let sh_pos = shadow_idx(&l_mid).expect("break shadow backdrop must emit during break");
        assert!(scene.break_bar_width > 0.5 && scene.break_bar_width < 1.0);
        // Cursor is the very last group in DrawList (`list.vertices.len() / 4`), so break shadow is strictly before cursor.
        assert!(sh_pos < l_mid.vertices.len() / 4 - 4);

        let w_early = scene.break_bar_width;
        let mut l_late = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(8000.0), &mut l_late);
        assert!(
            scene.break_bar_width < w_early,
            "bar must shrink over break: {} < {}",
            scene.break_bar_width,
            w_early
        );

        // HUD hidden disables BreakOverlay cleanly.
        scene.hud.visible = false;
        let mut l_no_hud = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(7000.0), &mut l_no_hud);
        assert!(shadow_idx(&l_no_hud).is_none());

        // After break (t = 9050): BreakOverlay gone.
        scene.hud.visible = true;
        let mut l_post = DrawList::new();
        scene.build_frame(&game, &assets, &mk_snap(9050.0), &mut l_post);
        assert!(shadow_idx(&l_post).is_none());
    }
}

/// Slider ball rotation: `DrawableSliderBall.UpdateProgress` -
/// `-90 - atan2(diff.x, diff.y)` where diff is the position BEHIND the ball
/// minus the position AHEAD (both clamped so they never coincide at the
/// path ends: behind at `min(1 - check, progress)`, ahead at `min(1, p+check)`).
/// When `progress` and `progress + check` straddle a repeat turnaround
/// symmetrically (`diff.len < 0.01`), fall back to `(progress - check, progress)`
/// so the ball keeps its pre-turnaround heading (matching `DrawableSliderBall.cs:75-76`'s
/// early return) instead of flickering to `0°` for one frame.
pub fn ball_rotation(obj: &ObjView, progress: f64) -> f32 {
    let check = 0.1 / obj.slider_distance.max(1.0);
    let p0 = obj.slider_ball_at(progress.min(1.0 - check).clamp(0.0, 1.0));
    let p1 = obj.slider_ball_at((progress + check).min(1.0));
    let mut diff = [p0[0] - p1[0], p0[1] - p1[1]];
    if (diff[0] * diff[0] + diff[1] * diff[1]).sqrt() < 0.01 && progress > check {
        let q0 = obj.slider_ball_at((progress - check).clamp(0.0, 1.0));
        let q1 = obj.slider_ball_at(progress.clamp(0.0, 1.0));
        diff = [q0[0] - q1[0], q0[1] - q1[1]];
    }
    if (diff[0] * diff[0] + diff[1] * diff[1]).sqrt() < 0.01 {
        return 0.0;
    }
    (-90.0 - diff[0].atan2(diff[1]).to_degrees()) as f32
}

impl SceneState {
    /// Dumps the scene geometry at time `t` as JSON for the verification
    /// harness (slider body polylines, approach rings, slider balls).
    pub fn probe_dump(&self, game: &GameData, t: f64, path: &str) {
        let m = &self.mapper;
        let mut out = String::from("{");

        out.push_str("\"sliders\":[");
        let mut first = true;
        for obj in &game.objects {
            if obj.kind != ObjKind::Slider {
                continue;
            }
            let head_hit = obj.head_judged.map(|(jt, r)| jt <= t && hit_result_ext::is_hit(r)).unwrap_or(false);
            if let Some((pts, cap_r, cap_border, alpha)) = slider_body_geometry(m, obj, t, head_hit) {
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&format!("{{\"obj\":{},\"r\":{:.1},\"border\":{:.1},\"alpha\":{:.2},\"points\":[",
                    obj.index, cap_r, cap_border, alpha
                ));
                for (i, p) in pts.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    out.push_str(&format!("[{:.1},{:.1}]", p[0], p[1]));
                }
                out.push_str("]}");
            }
        }
        out.push_str("],");

        out.push_str("\"repeats\":[");
        first = true;
        for obj in &game.objects {
            if obj.kind != ObjKind::Slider {
                continue;
            }
            let head_hit = obj
                .head_judged
                .map(|(jt, r)| jt <= t && hit_result_ext::is_hit(r))
                .unwrap_or(false);
            let (p0, p1) = snaked_range(obj, t, head_hit, self.snaking_in, self.snaking_out);
            let span_duration = obj.duration / obj.span_count.max(1) as f64;
            let mut ri = 0usize;
            for n in &obj.nested {
                if n.kind != NestedKind::Repeat {
                    continue;
                }
                let at_end = n.path_progress >= 0.999;
                let frozen = matches!(n.judged, Some((jt, r)) if jt <= t && hit_result_ext::is_hit(r));
                let (pos, aim) = repeat_anchor(obj, p0, p1, at_end, frozen);
                let rot = self
                    .slider_anims
                    .get(obj.index)
                    .and_then(|a| a.repeat_rots.get(ri))
                    .filter(|&&(init, _)| init)
                    .map(|&(_, r)| r)
                    .unwrap_or_else(|| aim.unwrap_or(0.0));
                // Same fade as draw_repeat_arrow (0 while pre-lifetime).
                let anim_start = if ri == 0 {
                    obj.start_time - obj.preempt
                } else {
                    n.time - 2.0 * span_duration
                };
                let repeat_preempt = if ri == 0 {
                    obj.preempt + span_duration
                } else {
                    2.0 * span_duration
                };
                let (fade_start, fade_time) = if ri == 0 {
                    let delay = if self.snaking_in { obj.preempt / 3.0 } else { 0.0 };
                    (obj.start_time - obj.preempt + delay, 150.0f64)
                } else {
                    (n.time - 2.0 * span_duration, 150.0f64.min(span_duration))
                };
                let a = if t < anim_start {
                    0.0
                } else {
                    repeat_fade(
                        t,
                        n.time,
                        repeat_preempt,
                        fade_start,
                        fade_time,
                        n.judged,
                        300.0f64.min(span_duration),
                        self.hidden,
                    )
                };
                let sp = m.pf(pos);
                let rad = rot.to_radians();
                let tip = [sp[0] + rad.cos() * 10.0, sp[1] + rad.sin() * 10.0];
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&format!(
                    "{{\"obj\":{},\"pos\":[{:.1},{:.1}],\"rot\":{:.1},\"a\":{:.2},\"tip\":[{:.1},{:.1}]}}",
                    obj.index, sp[0], sp[1], rot, a, tip[0], tip[1]
                ));
                ri += 1;
            }
        }
        out.push_str("],");

        out.push_str("\"balls\":[");
        first = true;
        for obj in &game.objects {
            if obj.kind != ObjKind::Slider || t < obj.start_time || t > obj.end_time {
                continue;
            }
            let completion = ((t - obj.start_time) / obj.duration.max(1e-9)).clamp(0.0, 1.0);
            let bp = obj.slider_ball_at(completion);
            let sp = m.pf(bp);
            if !first { out.push(','); }
            first = false;
            out.push_str("{\"obj\":");
            out.push_str(&obj.index.to_string());
            out.push_str(",\"pos\":[");
            out.push_str(&format!("{:.1},{:.1}", sp[0], sp[1]));
            out.push_str("],\"rot\":");
            out.push_str(&format!("{:.1}", ball_rotation(obj, completion)));
            out.push_str("}");
        }
        out.push_str("],");

        out.push_str("\"approach\":[");
        first = true;
        for obj in &game.objects {
            let appear = obj.start_time - obj.preempt;
            if t < appear || t > obj.start_time {
                continue;
            }
            let judged = match obj.kind {
                ObjKind::Circle => obj.body_judged.map(|(jt, _)| jt <= t).unwrap_or(false),
                ObjKind::Slider => obj.head_judged.map(|(jt, _)| jt <= t).unwrap_or(false),
                ObjKind::Spinner => continue,
            };
            if judged {
                continue;
            }
            let scale = value_at(t, appear, obj.start_time, 4.0, 1.0, Easing::Linear) as f32;
            let centre = m.pf(obj.position);
            let size = 128.0 * (128.0 / 118.0) * obj.scale * scale * m.pf;
            if !first { out.push(','); }
            first = false;
            out.push_str("{\"obj\":");
            out.push_str(&obj.index.to_string());
            out.push_str(",\"centre\":[");
            out.push_str(&format!("{:.1},{:.1}", centre[0], centre[1]));
            out.push_str("],\"ring_r\":");
            out.push_str(&format!("{:.1}", size * 0.5 * (122.0 / 128.0)));
            out.push_str("}");
        }
        out.push_str("]}
");
        std::fs::write(path, out).expect("write probe json");
    }
}

/// A single ">" chevron centred at `pos`, pointing along `rotation_deg`.
/// Opening ~60 degrees (FontAwesome-style), thin strokes, round caps.
/// `top`/`bottom` colour the two sides across the chevron's local y axis
/// (GradientVertical on the rotated drawable).
pub fn draw_chevron(
    list: &mut DrawList,
    pos: [f32; 2],
    rotation_deg: f32,
    size: f32,
    thickness: f32,
    top: Colour,
    bottom: Colour,
    blend: Blend,
) {
    // FontAwesome `ChevronRight` metrics (viewBox 320x512, path-derived):
    // glyph height 429.4/512 of the sprite box, axial depth 0.605 of the
    // height (arms at atan(0.5/0.605) = 39.6 deg from the axis - the outer
    // edges are exactly 45 deg), stroke 48/512 of the box, rounded tip.
    let (sr, cr) = rotation_deg.to_radians().sin_cos();
    let h = size * (429.4 / 512.0);
    let axial = h * 0.3025; // half of the 0.605H depth
    let half_h = h * 0.5;
    // Screen space is Y-down: rotating local (x, y) by `rotation_deg` maps
    // `(x, y) -> (x*cr - y*sr, x*sr + y*cr)`. Local top is `(-axial, -half_h)`,
    // tip is `(+axial, 0)`, local bottom is `(-axial, +half_h)`.
    let tip = [pos[0] + cr * axial, pos[1] + sr * axial];
    let top_end = [pos[0] - cr * axial + sr * half_h, pos[1] - sr * axial - cr * half_h];
    let bottom_end = [pos[0] - cr * axial - sr * half_h, pos[1] - sr * axial + cr * half_h];
    let mid = Colour::lerp_linear(top, bottom, 0.5);
    list.capsule_gradient(top_end, tip, thickness, top, mid, blend);
    list.capsule_gradient(tip, bottom_end, thickness, mid, bottom, blend);
}

/// osu-framework `Interpolation.Damp(current, target, base, exponent)` as
/// used by the spinner (`Damp(a, b, 0.99, |Time.Elapsed|)`): the exponent
/// is the elapsed MILLISECONDS, so each 60Hz frame closes ~15% of the gap
/// (0.99^16.67 = 0.846) - NOT per-frame.
fn damp_frame(current: f64, target: f64, smoothing: f64, dt_ms: f64) -> f64 {
    target + (current - target) * smoothing.powf(dt_ms)
}

/// osu-framework `Interpolation.DampContinuously`: exponential approach
/// with `half_time_ms` being the time to close half the remaining gap
/// (the ring/side values use a 40ms half-time).
fn damp_half(current: f64, target: f64, half_time_ms: f64, dt_ms: f64) -> f64 {
    target + (current - target) * 0.5f64.powf(dt_ms / half_time_ms)
}

// ---------------------------------------------------------------------------
// Follow points
// ---------------------------------------------------------------------------

fn draw_follow_points(
    legacy: Option<&LegacyCache>,
    game: &GameData,
    m: &Mapper,
    list: &mut DrawList,
    atlas: &Atlas,
    t: f64,
) {
    let objs = &game.objects;
    for w in objs.windows(2) {
        let (start, end) = (&w[0], &w[1]);
        // FollowPointLifetimeEntry.refreshLifetimes: the connection is dead
        // when either object is a spinner OR the end object starts a new
        // combo - no follow points lead into a new combo.
        if start.kind == ObjKind::Spinner
            || end.kind == ObjKind::Spinner
            || end.new_combo
        {
            continue;
        }

        let start_pos = start.end_position;
        let end_pos = end.position;
        let dv = [end_pos[0] - start_pos[0], end_pos[1] - start_pos[1]];
        // `FollowPointConnection.cs:64`: `int distance = (int)distanceVector.Length;`
        let distance_i = (dv[0] * dv[0] + dv[1] * dv[1]).sqrt() as i32;
        let spacing_i = FOLLOW_POINT_SPACING as i32;
        if distance_i <= spacing_i * 5 / 2 {
            continue;
        }
        let distance = distance_i as f32;
        let rotation = dv[1].atan2(dv[0]).to_degrees();
        let start_time = start.end_time;
        let duration = end.start_time - start_time;
        let preempt = FOLLOW_POINT_PREEMPT * (start.preempt / 450.0).min(1.0);

        let mut d_i = (FOLLOW_POINT_SPACING * 1.5) as i32;
        while d_i < distance_i - spacing_i {
            let fraction = d_i as f32 / distance;
            let fade_out = start_time + fraction as f64 * duration;
            let fade_in = fade_out - preempt;

            if t >= fade_in && t <= fade_out + FOLLOW_POINT_FADE {
                // `fp.FadeIn(400); fp.Delay(fadeOut - fadeIn).FadeOut(400);`
                // Piecewise evaluation matches osu-framework transform override
                // even if `fadeOut - fadeIn < 400` (extreme AR > 11.5).
                let alpha = if t < fade_out {
                    value_at(t, fade_in, fade_in + FOLLOW_POINT_FADE, 0.0, 1.0, Easing::Linear)
                } else {
                    let peak = ((fade_out - fade_in) / FOLLOW_POINT_FADE).clamp(0.0, 1.0);
                    value_at(t, fade_out, fade_out + FOLLOW_POINT_FADE, peak, 0.0, Easing::Linear)
                };
                if alpha > 0.003 {
                    let move_t = value_at(t, fade_in, fade_in + FOLLOW_POINT_FADE, 0.0, 1.0, Easing::Out);
                    let f = fraction as f64 - 0.1 + 0.1 * move_t;
                    let pos = [start_pos[0] + dv[0] * f as f32, start_pos[1] + dv[1] * f as f32];
                    let scale = value_at(t, fade_in, fade_in + FOLLOW_POINT_FADE, 1.5, 1.0, Easing::Out);
                    let sp = m.pf(pos);

                    // Legacy (`OsuLegacySkinTransformer.cs:168-170`): the skin's
                    // `followpoint` animation, phased from the follow point's
                    // own fade-in (`FollowPoint.AnimationStartTime = fadeInTime`),
                    // centre-cropped to `maxSize = (OBJECT_RADIUS*2, OBJECT_RADIUS)`
                    // = `(128, 64)`, untinted, rotated along the connection.
                    if let Some(lg) = legacy
                        && let Some(anim) = &lg.followpoint
                    {
                        let frame = anim.frame_at(t - fade_in);
                        draw_legacy_sprite_clamped_xy(
                            list,
                            atlas,
                            frame,
                            sp,
                            m.pf * end.scale * scale as f32,
                            rotation,
                            Colour::WHITE.opacity(alpha as f32),
                            Blend::Alpha,
                            128.0,
                            64.0,
                        );
                        d_i += spacing_i;
                        continue;
                    }

                    let size = 8.0 * m.pf * end.scale * scale as f32;
                    // fa-chevron-right stroke ~47.7/512 of the glyph height.
                    let thickness = size * 0.094;
                    // `ArgonFollowPoint`: `GradientVertical(FC618F, BB1A41)` on
                    // the rotated drawable; the back chevron's `OsuColour.Gray(0.2f)`
                    // multiplies into the inherited gradient via `SRGBColour.operator *`
                    // (linear RGB space, `ColourInfo.ApplyChild`). Additive blending.
                    let top = Colour::from_hex(0xFC618F).opacity(alpha as f32);
                    let bottom = Colour::from_hex(0xBB1A41).opacity(alpha as f32);
                    let gray20 = Colour::rgb(0.2, 0.2, 0.2);
                    let shadow_top = top.mul_linear(gray20);
                    let shadow_bottom = bottom.mul_linear(gray20);
                    // `ArgonFollowPoint` is 12 wide (two 8-wide icons, the
                    // second at X=4) and `SkinnableDrawable` centres it, so
                    // the chevron centres sit at -2/+2 from the follow
                    // point, not 0/+4. `size` is the 8-unit icon in screen
                    // px, so 2 units = `size * 0.25`.
                    let (sr, cr) = rotation.to_radians().sin_cos();
                    let off = size * 0.25;
                    let p1 = [sp[0] - cr * off, sp[1] - sr * off];
                    let p2 = [sp[0] + cr * off, sp[1] + sr * off];
                    // Dim pink back chevron + bright front chevron.
                    draw_chevron(list, p1, rotation, size, thickness, shadow_top, shadow_bottom, Blend::Additive);
                    draw_chevron(list, p2, rotation, size, thickness, top, bottom, Blend::Additive);
                }
            }

            d_i += spacing_i;
        }
    }
}

// ---------------------------------------------------------------------------
// Judgements
// ---------------------------------------------------------------------------

fn draw_judgement_explosion(list: &mut DrawList, m: &Mapper, ev: &EventView, t: f64) {
    if ev.display != JudgementDisplay::Text || !hit_result_ext::is_hit(ev.result) {
        return;
    }
    let x = t - ev.time;
    // `ArgonJudgementPiece` fades the whole container out over 800ms linear;
    // `RingExplosion` is its child, so its alpha is `linear(0..800) * OutQuint(0..1000)`.
    if x < 0.0 || x > 800.0 {
        return;
    }

    let (count_small, count_large, travel) = match ev.result {
        HitResult::Meh => (3usize, 0usize, 52.0f32 * 0.3),
        HitResult::Ok | HitResult::Good => (4, 0, 52.0 * 0.6),
        HitResult::Great | HitResult::Perfect => (4, 4, 52.0),
        _ => return,
    };

    // Deterministic pseudo-random directions per event.
    let mut rng = (ev.time * 1000.0) as u64
        ^ ((ev.position[0] as i64 as u64) << 16)
        ^ ((ev.position[1] as i64 as u64) << 32)
        | 1;
    let next_unit = |rng: &mut u64| -> f32 {
        *rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*rng >> 33) as f64 / u64::from(u32::MAX >> 1) as f64) as f32
    };

    let colour = colour_for_result(ev.result);
    let fade = (value_at(x, 0.0, 800.0, 1.0, 0.0, Easing::Linear)
        * value_at(x, 0.0, 1000.0, 1.0, 0.0, Easing::OutQuint)) as f32;
    if fade <= 0.003 {
        return;
    }
    let centre = m.pf(ev.position);
    let unit = m.pf * ev.scale;
    let move_t = value_at(x, 0.0, 600.0, 0.3, 1.0, Easing::OutQuint) as f32;

    for i in 0..count_small + count_large {
        let large = i >= count_small;
        let dir = next_unit(&mut rng) * 360.0f32;
        let dist = (0.5 + next_unit(&mut rng) * 0.5) * travel;
        let d = dist * move_t;
        let rad = dir.to_radians();
        let pos = [centre[0] + rad.cos() * d * unit, centre[1] + rad.sin() * d * unit];
        let r = if large { 7.0 } else { 4.5 };
        list.ring(pos, r * unit, 4.0 * unit, colour.opacity(fade), colour.opacity(fade), Blend::Additive);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JudgementPass {
    BelowObjects,
    AboveObjects,
}

fn draw_judgement_text(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    ev: &EventView,
    t: f64,
    pass: JudgementPass,
) {
    let x = t - ev.time;
    if x < 0.0 {
        return;
    }

    // Legacy v1.x slider tick/tail sprites (`OsuLegacySkinTransformer.cs:132-163`):
    // when `Version < 2.0` and `sliderpoint30` / `sliderpoint10` exist, render the
    // rising sprite for hits and suppress `DefaultLegacySkin`'s `slidertickmiss` /
    // `sliderendmiss` fallback when no override was provided.
    if ev.display == JudgementDisplay::TickHit {
        if pass == JudgementPass::AboveObjects
            && let Some(lg) = legacy
            && lg.version < 2.0
        {
            let tex = match ev.result {
                HitResult::LargeTickHit => lg.sliderpoint30,
                HitResult::SliderTailHit => lg.sliderpoint10,
                _ => None,
            };
            if let Some(tex) = tex
                && x <= 360.0
            {
                let offset_y = value_at(x, 0.0, 300.0, 0.0, -10.0, Easing::Out) as f32;
                let alpha = value_at(x, 300.0, 360.0, 1.0, 0.0, Easing::Linear) as f32;
                if alpha > 0.003 {
                    let centre = m.pf(ev.position);
                    let unit = m.pf * ev.scale;
                    let pos = [centre[0], centre[1] + offset_y * unit];
                    let w = tex.display_width() * unit;
                    let h = tex.display_height() * unit;
                    list.image(assets.atlas, tex.region, pos, [w, h], 0.0, Colour::WHITE.opacity(alpha), Blend::Alpha);
                }
            }
        }
        return;
    }
    if let Some(lg) = legacy
        && lg.version < 2.0
    {
        match ev.result {
            HitResult::LargeTickMiss if lg.judgement_tick_miss.is_none() && lg.sliderpoint30.is_some() => return,
            HitResult::IgnoreMiss if lg.judgement_end_miss.is_none() && lg.sliderpoint10.is_some() => return,
            _ => {}
        }
    }

    // Legacy judgement bursts (`LegacyJudgementPieceNew` / `LegacyJudgementPieceOld`):
    // when the skin supplies `particle50`/`100`/`300` for that hit result, switch to
    // `LegacyJudgementPieceNew`: particle explosion + 0.9->1.05 main piece stay
    // BELOW hit objects (`OsuPlayfield.judgementLayer`), while only `temporaryOldStyle`
    // proxies ABOVE hit objects (`judgementAboveHitObjectLayer`).
    // When a legacy skin omits `slidertickmiss` / `sliderendmiss`, fall back to
    // `DefaultLegacySkin`'s `@2x` small X sprites (`SkinManager.cs:341`,
    // `LegacySkin.cs:639-644`).
    let default_legacy_tex = |region: crate::draw::Region| {
        let r = assets.atlas.region_rect(region);
        SkinTexture {
            region,
            width: (r.x1 - r.x0).round() as u32,
            height: (r.y1 - r.y0).round() as u32,
            scale_adjust: 2.0,
        }
    };
    let legacy_piece = legacy.and_then(|lg| match ev.result {
        HitResult::LargeTickMiss => match lg.judgement_tick_miss.as_ref() {
            Some(a) => Some((lg, a.frame_at(x.max(0.0)), a.frames.len() > 1, None)),
            None => Some((lg, default_legacy_tex(crate::draw::Region::LegacySliderTickMiss), false, None)),
        },
        HitResult::IgnoreMiss => match lg.judgement_end_miss.as_ref() {
            Some(a) => Some((lg, a.frame_at(x.max(0.0)), a.frames.len() > 1, None)),
            None => Some((lg, default_legacy_tex(crate::draw::Region::LegacySliderEndMiss), false, None)),
        },
        r => judgement_index(r).and_then(|idx| {
            lg.judgement[idx]
                .as_ref()
                .map(|a| (lg, a.frame_at(x.max(0.0)), a.frames.len() > 1, lg.judgement_particles[idx]))
        }),
    });
    if let Some((lg, frame, multi_frame, particle_tex)) = legacy_piece {
        let fade_in_length = 120.0f64;
        let fade_out_delay = 500.0f64;
        let fade_out_length = 600.0f64;

        let is_miss = !hit_result_ext::is_hit(ev.result);
        let is_missed_tick = is_miss && ev.result != HitResult::Miss;
        // `LegacyJudgementPieceOld.cs:52-66`: multi-frame animations return early
        // before the `isMissedTick()` branch, so they keep the full 500ms
        // `fade_out_delay` (and play no scale/rotation transforms).

        // `LegacyJudgementPieceNew`: used whenever `particle50`/`100`/`300` exists on hits.
        if !is_miss
            && let Some(particle) = particle_tex
        {
            let fade_end = fade_out_delay + fade_out_length;
            let comp_a = value_at(x, 0.0, fade_in_length, 0.0, 1.0, Easing::Linear)
                * value_at(x, fade_out_delay, fade_end, 1.0, 0.0, Easing::Linear);
            if x > fade_end || comp_a <= 0.003 {
                return;
            }
            let centre = m.pf(ev.position);
            let unit = m.pf * ev.scale;

            if pass == JudgementPass::BelowObjects {
                // Layer 1: `ParticleExplosion(particleTexture, 150, 1600)` started at -100ms.
                let pt = x + 100.0;
                let expl_a = value_at(pt, 0.0, 1600.0, 1.0, 0.0, Easing::Linear) * comp_a;
                if expl_a > 0.003 {
                    let mut rng = ev.time.to_bits()
                        ^ ((ev.position[0].to_bits() as u64) << 32)
                        ^ (ev.position[1].to_bits() as u64)
                        | 1;
                    let next_unit = |rng: &mut u64| -> f64 {
                        *rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        ((*rng >> 33) as f64) / (u64::from(u32::MAX >> 1) as f64)
                    };
                    let pw = particle.display_width() * unit;
                    let ph = particle.display_height() * unit;
                    for _ in 0..150 {
                        let distance = next_unit(&mut rng) as f32 * 0.5;
                        let duration = 1600.0 / 3.0 + next_unit(&mut rng) * (1600.0 * 2.0 / 3.0);
                        let direction = next_unit(&mut rng) as f32 * std::f32::consts::TAU;
                        let prog = (pt / duration).clamp(0.0, 1.0) as f32;
                        let pa = (1.0 - prog) * expl_a as f32;
                        if pa > 0.003 {
                            let d = distance * prog * 140.0 * unit;
                            let pos = [centre[0] + direction.sin() * d, centre[1] + direction.cos() * d];
                            list.image(assets.atlas, particle.region, pos, [pw, ph], 0.0, Colour::WHITE.opacity(pa), Blend::Additive);
                        }
                    }
                }

                // Layer 2: `mainPiece` (0.9 -> 1.05 linear if single-frame).
                let main_scale = if multi_frame {
                    1.0
                } else {
                    value_at(x, 0.0, fade_end, 0.9, 1.05, Easing::Linear)
                };
                let mw = frame.display_width() * unit * main_scale as f32;
                let mh = frame.display_height() * unit * main_scale as f32;
                list.image(assets.atlas, frame.region, centre, [mw, mh], 0.0, Colour::WHITE.opacity(comp_a as f32), Blend::Alpha);
                return;
            }

            // Layer 3 (`AboveObjects` pass): `temporaryOldStyle` (additive, forceTransforms: true, finalScale = 1.05).
            if x <= 340.0 {
                let temp_env = if x < 40.0 {
                    value_at(x, -16.0, 40.0, 0.0, 0.5, Easing::Out)
                } else {
                    value_at(x, 40.0, 340.0, 0.5, 0.0, Easing::Linear)
                };
                let temp_a = temp_env * comp_a;
                if temp_a > 0.003 {
                    let temp_scale = if x < 96.0 {
                        value_at(x, 0.0, 96.0, 0.6, 1.1, Easing::Linear)
                    } else if x < 120.0 {
                        1.1
                    } else if x < 144.0 {
                        value_at(x, 120.0, 144.0, 1.1, 0.9, Easing::Linear)
                    } else if x < 168.0 {
                        value_at(x, 144.0, 168.0, 0.95, 1.05, Easing::Linear)
                    } else {
                        1.05
                    };
                    let tw = frame.display_width() * unit * temp_scale as f32;
                    let th = frame.display_height() * unit * temp_scale as f32;
                    list.image(assets.atlas, frame.region, centre, [tw, th], 0.0, Colour::WHITE.opacity(temp_a as f32), Blend::Additive);
                }
            }
            return;
        }

        if pass == JudgementPass::BelowObjects {
            return;
        }

        let (alpha, fade_end) = if is_missed_tick && !multi_frame {
            (value_at(x, 0.0, fade_in_length, 0.0, 1.0, Easing::Linear)
                * value_at(x, fade_out_delay / 2.0, fade_out_delay / 2.0 + fade_out_length, 1.0, 0.0, Easing::Linear),
             fade_out_delay / 2.0 + fade_out_length)
        } else {
            (value_at(x, 0.0, fade_in_length, 0.0, 1.0, Easing::Linear)
                * value_at(x, fade_out_delay, fade_out_delay + fade_out_length, 1.0, 0.0, Easing::Linear),
             fade_out_delay + fade_out_length)
        };
        if alpha <= 0.003 {
            return;
        }
        if x > fade_end {
            return;
        }

        let centre = m.pf(ev.position);
        let unit = m.pf * ev.scale;

        // Single-frame sprites take the scale/rotation transforms;
        // animations only fade.
        let (mut scale, mut offset_y, mut rotation) = (1.0f64, 0.0f64, 0.0f32);
        if !multi_frame {
            if is_miss {
                if is_missed_tick {
                    scale = value_at(x, 0.0, 100.0, 1.2, 1.0, Easing::In);
                } else {
                    scale = value_at(x, 0.0, 100.0, 1.6, 1.0, Easing::In);
                    if lg.version > 1.0 {
                        // Rise from -5 by +80 over the fade-out tail.
                        offset_y = -5.0
                            + value_at(x, 0.0, fade_out_delay + fade_out_length, 0.0, 80.0, Easing::In);
                    }
                    // Deterministic per-event tilt (RNG.NextSingle(-8.6, 8.6)).
                    let mut rng = (ev.time as u64).wrapping_mul(0x9E3779B97F4A7C15) | 1;
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let tilt = ((rng >> 33) as f64 / u64::from(u32::MAX >> 1) as f64) as f32 * 17.2 - 8.6;
                    rotation = tilt * value_at(x, 0.0, fade_in_length, 0.0, 1.0, Easing::Linear) as f32
                        + tilt * value_at(x, fade_in_length, fade_out_delay + fade_out_length, 0.0, 1.0, Easing::In) as f32;
                }
            } else {
                // `LegacyJudgementPieceOld.cs:87-96`: 0.6 -> 1.1 over 96ms,
                // HOLD 1.1 over 96..120ms, 1.1 -> 0.9 over 120..144ms,
                // jump to 0.95 then 1.0 over 144..168ms.
                scale = if x < 96.0 {
                    value_at(x, 0.0, 96.0, 0.6, 1.1, Easing::Linear)
                } else if x < 120.0 {
                    1.1
                } else if x < 144.0 {
                    value_at(x, 120.0, 144.0, 1.1, 0.9, Easing::Linear)
                } else if x < 168.0 {
                    value_at(x, 144.0, 168.0, 0.95, 1.0, Easing::Linear)
                } else {
                    1.0
                };
            }
        }

        let pos = [centre[0], centre[1] + offset_y as f32 * unit];
        let w = frame.display_width() * unit * scale as f32;
        let h = frame.display_height() * unit * scale as f32;
        list.image(assets.atlas, frame.region, pos, [w, h], rotation, Colour::WHITE.opacity(alpha as f32), Blend::Alpha);
        return;
    }

    // Argon Pro fallback / misses only render in `AboveObjects` pass.
    if pass == JudgementPass::BelowObjects {
        return;
    }

    // Built-in Argon fallback: exclusively Argon Pro (`OsuArgonSkinTransformer.cs`:
    // `Drawable.Empty()` for `Great`/`Perfect`; plain Argon is deliberately omitted).
    // Legacy skins with `hit300` already returned above.
    if matches!(ev.result, osu_replay_judge::score::HitResult::Great | osu_replay_judge::score::HitResult::Perfect) {
        return;
    }

    match ev.display {
        JudgementDisplay::Text => {
            if x > 1800.0 {
                return;
            }
            let colour = colour_for_result(ev.result);
            let centre = m.pf(ev.position);
            let unit = m.pf * ev.scale;

            let is_miss = !hit_result_ext::is_hit(ev.result);
            let (alpha, scale, offset_y, rotation) = if is_miss {
                (
                    value_at(x, 0.0, 800.0, 1.0, 0.0, Easing::Linear),
                    value_at(x, 0.0, 100.0, 1.6, 1.0, Easing::In),
                    value_at(x, 0.0, 800.0, 0.0, 100.0, Easing::InQuint),
                    value_at(x, 0.0, 800.0, 0.0, 40.0, Easing::InQuint) as f32,
                )
            } else {
                // `ArgonJudgementPiece.cs:88-93`: parent `FadeOutFromOne(800)`
                // combined with `JudgementText.FadeInFromZero(300, OutQuint)`.
                (
                    value_at(x, 0.0, 800.0, 1.0, 0.0, Easing::Linear)
                        * value_at(x, 0.0, 300.0, 0.0, 1.0, Easing::OutQuint),
                    value_at(x, 0.0, 1800.0, 1.0, 1.2, Easing::OutQuint),
                    0.0,
                    0.0,
                )
            };
            if alpha <= 0.003 {
                return;
            }

            let pos = [centre[0], centre[1] + offset_y as f32 * unit];
            let text = judgement_word(ev.result);
            draw_ttf_text_rotated(
                list,
                assets.atlas,
                assets.bold,
                true,
                text,
                pos,
                20.0 * unit * scale as f32,
                colour.opacity(alpha as f32),
                5.0 * unit * scale as f32,
                Blend::Additive,
                rotation,
            );
        }
        JudgementDisplay::TickMiss => {
            if x > 600.0 {
                return;
            }
            let colour = colour_for_result(ev.result);
            let centre = m.pf(ev.position);
            let unit = m.pf * ev.scale;
            let alpha = value_at(x, 0.0, 600.0, 1.0, 0.0, Easing::Linear);
            let scale = value_at(x, 0.0, 150.0, 1.4, 1.0, Easing::Out);
            if alpha <= 0.003 {
                return;
            }
            list.disc(centre, 6.0 * unit * scale as f32, colour.opacity(alpha as f32), colour.opacity(alpha as f32), Blend::Additive);
        }
        JudgementDisplay::TickHit | JudgementDisplay::None => {}
    }
}

// ---------------------------------------------------------------------------
// Approach circles
// ---------------------------------------------------------------------------

/// `hd`: HD is active and this is the first adjustable object - the only
/// approach circle kept. Its fade window uses the HD-adjusted TimeFadeIn.
fn draw_approach_circle(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    m: &Mapper,
    obj: &ObjView,
    t: f64,
    hd: bool,
    dx: f32,
) {
    let appear = obj.start_time - obj.preempt;
    // `DrawableHitCircle.UpdateStartTimeStateTransforms`: fades out over
    // `[StartTime, StartTime + 50]` at scale 1.0. `UpdateHitStateTransforms`
    // calls `ApproachCircle.FadeOut()` ONLY on Hit; on Miss the parent runs
    // `this.FadeOut(100)`, so an early miss fades out smoothly over 100ms.
    if t < appear || t > obj.start_time + 50.0 {
        return;
    }
    let judgement = match obj.kind {
        ObjKind::Circle => obj.body_judged,
        ObjKind::Slider => obj.head_judged,
        ObjKind::Spinner => None,
    };
    let mut miss_fade = 1.0;
    if let Some((jt, r)) = judgement
        && jt <= t
    {
        if hit_result_ext::is_hit(r) {
            return;
        }
        if t >= jt + 100.0 {
            return;
        }
        miss_fade = value_at(t, jt, jt + 100.0, 1.0, 0.0, Easing::Linear);
    }

    let fade_in_dur = if hd {
        // `Math.Min(TimeFadeIn * 2, TimePreempt)` with the HD-adjusted
        // TimeFadeIn (preempt * 0.4) = 0.8 * preempt.
        (obj.preempt * HD_FADE_IN_MULTIPLIER * 2.0).min(obj.preempt)
    } else {
        (obj.fade_in * 2.0).min(obj.preempt)
    };
    let slider_end_fade = if obj.kind == ObjKind::Slider {
        // `DrawableSliderHead` is a child of `DrawableSlider`, so its proxied
        // approach circle inherits `DrawableSlider.Alpha` (`FadeOut(240)` at `end_time`).
        let slider_hit_time = obj
            .body_judged
            .map_or(obj.end_time, |(bt, _)| obj.end_time.min(bt));
        if t >= slider_hit_time {
            value_at(t, slider_hit_time, slider_hit_time + 240.0, 1.0, 0.0, Easing::Linear)
        } else {
            1.0
        }
    } else {
        1.0
    };
    let alpha = value_at(t, appear, appear + fade_in_dur, 0.0, 0.9, Easing::Linear)
        * value_at(t, obj.start_time, obj.start_time + 50.0, 1.0, 0.0, Easing::Linear)
        * miss_fade
        * slider_end_fade;
    if alpha <= 0.003 {
        return;
    }

    // Official approachcircle texture: 128 box * (128/118), scaled 4 -> 1
    // over the preempt, tinted with the combo colour (DisallowZeroAlpha).
    let scale = value_at(t, appear, obj.start_time, 4.0, 1.0, Easing::Linear) as f32;
    let centre = m.pf([obj.position[0] + dx, obj.position[1]]);
    let col = obj.colour.opacity(alpha as f32);

    // Legacy: the skin's `approachcircle` sprite at its authored size
    // (`LegacyApproachCircle`, same tint and 4x -> 1x scaling, clamped to
    // `OBJECT_DIMENSIONS * 2` = 256x256).
    if let Some(lg) = legacy
        && let Some(tex) = lg.approachcircle
    {
        let w = tex.display_width().min(256.0) * obj.scale * m.pf * scale;
        if std::env::var("APPROACH_DEBUG").is_ok() {
            eprintln!(
                "APPROACH obj={} t={} tex={}x{} adjust={} display={:.0} objscale={:.2} pf={:.2} scale={:.2} -> w={:.0} alpha={:.2}",
                obj.index, t, tex.width, tex.height, tex.scale_adjust, tex.display_width(), obj.scale, m.pf, scale, w, alpha
            );
        }
        draw_legacy_sprite_clamped(
            list,
            assets.atlas,
            tex,
            centre,
            obj.scale * m.pf * scale,
            0.0,
            col,
            Blend::Alpha,
            256.0,
        );
        return;
    }

    // Fallback ring (skin does not provide `approachcircle`). Size it
    // INK-aware: lazer's `DefaultApproachCircle` expands the classic ring
    // (ink 118 of a 128 canvas) by 128/118 so its ink lands on the full
    // 128 clickable circle - but the embedded ring's ink runs to its
    // canvas edge, so applying that expansion blindly overshoots. Target
    // the ink directly instead: stable's default ring sinks onto the
    // circle (ink 118 over the 128 box - a 119px skin circle matches it
    // exactly), lazer's lands on the full 128 for argon's full-size
    // circles.
    let rect = assets.atlas.region_rect(crate::draw::Region::ApproachCircle);
    let ink = assets.atlas.ink(crate::draw::Region::ApproachCircle);
    let ink_ratio = ((ink[2] - ink[0]) / (rect.x1 - rect.x0)).clamp(0.01, 1.0);
    let target_ink = if legacy.is_some() { 118.0 } else { 128.0 };
    let size = target_ink / ink_ratio * obj.scale * scale * m.pf;
    if std::env::var("APPROACH_DEBUG").is_ok() {
        eprintln!(
            "APPROACH-fallback obj={} t={} appear={} start={} preempt={} fade_in={} ink_ratio={:.3} target={} scale={:.2} size={:.0} alpha={:.2} pos={:?}",
            obj.index, t, appear, obj.start_time, obj.preempt, obj.fade_in, ink_ratio, target_ink, scale, size, alpha, obj.position
        );
    }
    list.image(
        assets.atlas,
        crate::draw::Region::ApproachCircle,
        centre,
        [size, size],
        0.0,
        col,
        Blend::Alpha,
    );
}

// ---------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------

fn draw_cursor(
    legacy: Option<&LegacyCache>,
    assets: &Assets,
    list: &mut DrawList,
    pos: [f32; 2],
    scale: f32,
    user_size: f32,
    virt: f32,
    t: f64,
    rate: f64,
    tint: Colour,
) {
    // `LegacyCursor`: the `cursor` sprite (the only expanding layer) with
    // `cursormiddle` on top; press pops to 1.3x (100ms Out in beatmap time),
    // `CursorRotate` spins the sprite a revolution per 10s (beatmap clock).
    // Sizing per `NonPlayfieldSprite`: the texture's `ScaleAdjust` gains the 1.6
    // stable factor, which CANCELS the playfield's own 1.6 scale - the
    // net on-screen size is the texture's display size in WINDOW units
    // (`display * virt`), not a 50-unit box stretch (the 50 box is just
    // the receptor container; sprites auto-size). `user_size` is the
    // `cursorScaleContainer` Scale (`GameplayCursorSize`), multiplying
    // the whole cursor either skin path.
    if let Some(lg) = legacy
        && let Some(cursor) = lg.cursor
    {
        let _ = rate;
        let rotation = if lg.cursor_rotate {
            let rt = t.rem_euclid(LEGACY_CURSOR_REVOLUTION);
            (rt / LEGACY_CURSOR_REVOLUTION * 360.0) as f32
        } else {
            0.0
        };
        let draw = |list: &mut DrawList, tex: SkinTexture, expand: f32, rotation: f32| {
            let w = tex.display_width() * virt * expand * user_size;
            let h = tex.display_height() * virt * expand * user_size;
            // `CursorCentre: 0` anchors the sprite's top-left at `pos`, so
            // any `CursorRotate` spins the sprite centre `(w/2, h/2)` around `pos`.
            let at = if lg.cursor_centre {
                pos
            } else {
                let (s, c) = rotation.to_radians().sin_cos();
                let hx = w * 0.5;
                let hy = h * 0.5;
                [pos[0] + hx * c - hy * s, pos[1] + hx * s + hy * c]
            };
            list.image(assets.atlas, tex.region, at, [w, h], rotation, tint, Blend::Alpha);
        };
        draw(list, cursor, scale, rotation);
        if let Some(middle) = lg.cursormiddle {
            draw(list, middle, 1.0, 0.0);
        }
        return;
    }

    // The argon cursor lives INSIDE the playfield (`ArgonCursor.cs`):
    // - `ExpandTarget` (scales with click `scale`): pink 6-unit border ring,
    //   inner dark-pink 0.4 fill (clipped INSIDE the 6-unit border), and
    //   white 2-unit outer rim (alpha 0.8).
    // - Centre white dot + cyan EdgeEffect glow are SIBLINGS of `ExpandTarget`
    //   so they do NOT expand on click (`Scale = 0.2f`, radius `14 * 0.2 = 2.8`,
    //   EdgeEffect `Glow` blur `20 * 0.2 = 4.0`, colour `(171, 255, 255, 100)`).
    let pf = virt * PLAYFIELD_SCALE;
    let r_base = CURSOR_SIZE * 0.5 * pf * user_size;
    let r = r_base * scale;
    let pink_border = 6.0 * pf * scale * user_size;

    let apply = |c: Colour| if tint == Colour::WHITE { c } else { c.mul_linear(tint) };
    let top = apply(Colour::from_hex(0xFC618F));
    let bottom = apply(Colour::from_hex(0xBB1A41));
    let fill = apply(Colour::from_hex(0xFC618F).darken(0.6).opacity(0.4));
    let rim = apply(Colour::WHITE.opacity(0.8));
    let inner_r = (r - pink_border).max(0.0);
    if inner_r > 0.1 {
        list.disc(pos, inner_r, fill, fill, Blend::Alpha);
    }
    list.ring(pos, r, pink_border, top, bottom, Blend::Alpha);
    list.ring(pos, r, 2.0 * pf * scale * user_size, rim, rim, Blend::Alpha);

    let dot_r = r_base * 0.2;
    let glow_ext = 20.0 * 0.2 * pf * user_size;
    list.glow_fill(pos, dot_r, glow_ext, apply(Colour::rgba_bytes(171, 255, 255, 100)));
    let dot = apply(Colour::WHITE);
    list.disc(pos, dot_r, dot, dot, Blend::Alpha);
}
