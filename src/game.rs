//! Game state construction: turns the judge crate's outputs (processed
//! beatmap + engine run) into render-friendly views.

use crate::draw::Colour;
use osu_replay_judge::engine::Engine;

pub use osu_replay_judge::engine::FrameSnap;
use osu_replay_judge::mods::Mods;
use osu_replay_judge::process::{NestedKind, ProcKind, ProcObject};
use osu_replay_judge::score::HitResult;
use osu_replay_judge::{beatmap, process, replay};

/// Argon skin combo colours (`ArgonSkin.CustomComboColours`), used when the
/// beatmap defines none. Indexed by `ComboIndex % len` (1-based, so the
/// first combo is GREEN - lazer matches the standard green-blue-red-yellow
/// progression from slot 1).
pub const ARGON_COMBO_COLOURS: [u32; 6] = [0xF17400, 0x00F135, 0x0052F1, 0xF10000, 0xE8EB00, 0x5C00F1];

/// `SkinConfiguration.DefaultComboColours` - the classic default-skin
/// colours. Only used by skins WITHOUT custom combo colours (Argon has
/// them, so these never apply here); kept for parity with lazer.
#[allow(dead_code)]
pub const DEFAULT_COMBO_COLOURS: [u32; 4] = [0xFFC000, 0x00CA00, 0x127CFF, 0xF21839];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ObjKind {
    Circle,
    Slider,
    Spinner,
}

#[derive(Clone, Copy, Debug)]
pub struct NestedView {
    pub kind: NestedKind,
    pub time: f64,
    /// Playfield position (includes slider position + stack).
    pub position: [f32; 2],
    pub span_index: usize,
    pub path_progress: f64,
    /// Judgement from the timeline (time, result), if any.
    pub judged: Option<(f64, HitResult)>,
}

/// Pre-sorted `FollowCircle` animation event for one slider
/// (`FollowCircle.cs`: `Tracking` transitions + `ApplyCustomUpdateState`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FollowEventKind {
    /// `OnSliderPress()` at `max(t_track, slider.StartTime)`.
    Press,
    /// `OnSliderRelease()` at `max(t_track, slider.StartTime)`.
    Release,
    /// `OnSliderTick()` at nested tick/repeat hit `HitStateUpdateTime`.
    Tick,
    /// `OnSliderBreak()` at nested tick/repeat/tail miss `HitStateUpdateTime`.
    Break,
    /// `OnSliderEnd()` at `DrawableSlider.HitStateUpdateTime` on tail hit.
    End,
}

#[derive(Clone, Copy, Debug)]
pub struct FollowEvent {
    pub time: f64,
    /// Unclamped transition time (`Time.Current` when `OnSliderPress` fires before `StartTime`).
    pub raw_time: f64,
    pub kind: FollowEventKind,
}

#[derive(Clone)]
pub struct ObjView {
    pub index: usize,
    pub kind: ObjKind,
    pub start_time: f64,
    pub end_time: f64,
    /// Stacked start position (playfield coords).
    pub position: [f32; 2],
    /// Stacked end position (slider tail / circle).
    pub end_position: [f32; 2],
    pub radius: f32,
    pub scale: f32,
    pub preempt: f64,
    pub fade_in: f64,
    /// Whether this object starts a new combo (`IHasCombo.NewCombo`).
    pub new_combo: bool,
    pub colour: Colour,
    /// `IHasComboInformation.ComboIndex` - the index user skin and Argon
    /// combo colour lookups use (no beatmap `combo_offset`).
    pub combo_index: u32,
    /// `IHasComboInformation.ComboIndexWithOffsets` - the index beatmap
    /// `[Colours]` lookups use (`LegacyBeatmapSkin.GetComboColour`).
    pub combo_colour_index: u32,
    pub number: u32,
    /// Slider: full piecewise-linear path in playfield coords (relative to
    /// the slider position, i.e. ready to add to `position`).
    pub slider_points: Vec<[f32; 2]>,
    /// Cumulative arc length of `slider_points` (same length; `[0] == 0`).
    /// Lets `position_at_path` / `sub_path` binary-search instead of walking
    /// the whole path on every call.
    pub slider_cum: Vec<f32>,
    pub slider_len: f32,
    /// Slider body path, built once: `slider_points` with pathological
    /// "scribble" paths (length >> bounding box, e.g. seven thousand points
    /// zig-zagging inside 2 px) simplified away. Empty when the exact path is
    /// already small enough (the body then slices `slider_points` directly).
    pub body_points: Vec<[f32; 2]>,
    /// Cumulative arc length of `body_points` (empty together with it).
    pub body_cum: Vec<f32>,
    /// Arc length of the effective body path (`slider_len` when not
    /// simplified).
    pub body_len: f32,
    pub slider_distance: f64,
    pub span_count: usize,
    pub duration: f64,
    pub nested: Vec<NestedView>,
    pub spins_required: f64,
    /// `Spinner.MaximumBonusSpins`: extra spins that award bonus score
    /// after `SpinsRequired + 2`. Drives the Argon bonus counter.
    pub maximum_bonus_spins: i64,
    /// Timeline events: head judgement (slider), body/final judgement.
    pub head_judged: Option<(f64, HitResult)>,
    pub body_judged: Option<(f64, HitResult)>,
    /// Press times at which the note lock rejected a click on this object
    /// (`ClickAction.Shake`). Sorted; drives [`crate::shake`].
    pub shake_times: Vec<f64>,
    /// Pre-sorted `FollowCircle` events (`Tracking` press/release + nested
    /// tick/repeat/tail hits & misses), built once at load for O(log M)
    /// zero-allocation per-frame evaluation.
    pub follow_events: Vec<FollowEvent>,
    /// Exact sub-frame `SliderInputManager.Tracking` transitions
    /// `(time, tracking)` from `osu-replay-judge`, sorted by time.
    /// Drives exact FL slider-tracking dim even on short/dense DT sliders
    /// between 60fps snapshots.
    pub tracking_events: Vec<(f64, bool)>,
}

impl ObjView {
    /// Position of the slider ball at overall progress [0..1] (playfield
    /// coords, includes stack).
    pub fn slider_ball_at(&self, progress: f64) -> [f32; 2] {
        let sc = self.span_count as f64;
        let mut p = (progress * sc) % 1.0;
        let span = (progress * sc) as i32;
        if span % 2 == 1 {
            p = 1.0 - p;
        }
        self.position_at_path(p)
    }

    pub fn position_at_path(&self, progress: f64) -> [f32; 2] {
        let pts = &self.slider_points;
        if pts.len() < 2 || self.slider_len <= 1e-6 {
            return self.position;
        }
        let target = progress.clamp(0.0, 1.0) as f32 * self.slider_len;
        let i = self
            .slider_cum
            .partition_point(|&c| c <= target)
            .saturating_sub(1)
            .min(pts.len() - 2);
        let seg_start = self.slider_cum[i];
        let seg_end = self.slider_cum[i + 1];
        let t = if seg_end > seg_start {
            ((target - seg_start) / (seg_end - seg_start)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (a, b) = (pts[i], pts[i + 1]);
        [
            self.position[0] + a[0] + (b[0] - a[0]) * t,
            self.position[1] + a[1] + (b[1] - a[1]) * t,
        ]
    }

    /// Sub-path (playfield coords, absolute) between path progress p0..p1.
    /// Binary search on the cached arc lengths; only the points inside the
    /// range are copied.
    pub fn sub_path(&self, p0: f64, p1: f64) -> Vec<[f32; 2]> {
        let (mut p0, mut p1) = (p0.clamp(0.0, 1.0), p1.clamp(0.0, 1.0));
        if p0 > p1 {
            std::mem::swap(&mut p0, &mut p1);
        }
        let pts = &self.slider_points;
        if pts.len() < 2 || self.slider_len <= 1e-6 {
            return Vec::new();
        }
        let d0 = p0 as f32 * self.slider_len;
        let d1 = p1 as f32 * self.slider_len;

        let last = pts.len() - 2;
        let i0 = self.slider_cum.partition_point(|&c| c <= d0).saturating_sub(1).min(last);
        // `d0 == d1` exactly on a vertex leaves `i1` one segment *before*
        // `i0`: `cum[k]` belongs to segment k for `i0` (`c <= d0`), but the
        // strict `c < d1` scan stops at k-1. Clamp so the capacity/loop below
        // can never underflow.
        let i1 = self
            .slider_cum
            .partition_point(|&c| c < d1)
            .saturating_sub(1)
            .min(last)
            .max(i0);

        let lerp_at = |i: usize, d: f32| -> [f32; 2] {
            let seg_start = self.slider_cum[i];
            let seg_end = self.slider_cum[i + 1];
            let t = if seg_end > seg_start {
                ((d - seg_start) / (seg_end - seg_start)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let a = pts[i];
            let b = pts[i + 1];
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };

        let mut out: Vec<[f32; 2]> = Vec::with_capacity(i1 - i0 + 2);
        out.push(lerp_at(i0, d0));
        for i in i0..=i1 {
            let seg_end = self.slider_cum[i + 1];
            if seg_end < d1 {
                out.push(pts[i + 1]);
            }
        }
        out.push(lerp_at(i1, d1));

        // Drop consecutive duplicates: zero-length segments degenerate the
        // stroke strip (path_to_progress can emit the boundary vertex twice).
        let mut dedup: Vec<[f32; 2]> = Vec::with_capacity(out.len());
        for p in out {
            if let Some(last) = dedup.last() {
                if (last[0] - p[0]).abs() < 0.05 && (last[1] - p[1]).abs() < 0.05 {
                    continue;
                }
            }
            dedup.push(p);
        }
        if dedup.len() == 1 {
            dedup.push(dedup[0]);
        }
        dedup.into_iter().map(|p| [self.position[0] + p[0], self.position[1] + p[1]]).collect()
    }

    /// Slider body capsules for path progress `p0..p1` (absolute playfield
    /// coords). Slices the body path cached at build time instead of walking
    /// the exact path (`sub_path`) every frame: two binary searches plus a
    /// handful of lerps, so degenerate paths cost nothing per frame.
    pub fn body_segments(&self, p0: f64, p1: f64) -> Vec<([f32; 2], [f32; 2])> {
        let (pts, cum, total) = self.body_path();
        if pts.len() < 2 || total <= 1e-6 {
            return Vec::new();
        }

        let (mut p0, mut p1) = (p0.clamp(0.0, 1.0), p1.clamp(0.0, 1.0));
        if p0 > p1 {
            std::mem::swap(&mut p0, &mut p1);
        }

        let d0 = p0 as f32 * total;
        let d1 = p1 as f32 * total;

        let last = pts.len() - 2;
        let i0 = cum.partition_point(|&c| c <= d0).saturating_sub(1).min(last);
        // Same vertex-boundary guard as `sub_path`.
        let i1 = cum
            .partition_point(|&c| c < d1)
            .saturating_sub(1)
            .min(last)
            .max(i0);

        let mut out = Vec::with_capacity(i1 - i0 + 1);
        for i in i0..=i1 {
            let seg_start = cum[i];
            let seg_end = cum[i + 1];
            if seg_end <= seg_start {
                continue;
            }
            let a = lerp_segment(pts, cum, i, d0.max(seg_start));
            let b = lerp_segment(pts, cum, i, d1.min(seg_end));
            out.push((
                [self.position[0] + a[0], self.position[1] + a[1]],
                [self.position[0] + b[0], self.position[1] + b[1]],
            ));
        }

        if out.is_empty() {
            // Zero-length slice (snake just started): emit a point capsule so
            // the body still shows a dot at the head.
            let a = lerp_segment(pts, cum, i0, d0);
            let p = [self.position[0] + a[0], self.position[1] + a[1]];
            out.push((p, p));
        }

        out
    }

    /// Effective body path: the simplified one when it exists, otherwise the
    /// exact slider path with its cached arc lengths.
    fn body_path(&self) -> (&[[f32; 2]], &[f32], f32) {
        if self.body_points.is_empty() {
            (&self.slider_points, &self.slider_cum, self.slider_len)
        } else {
            (&self.body_points, &self.body_cum, self.body_len)
        }
    }
}

/// Linear interpolation on segment `i` of a cached polyline at arc length
/// `distance`.
fn lerp_segment(pts: &[[f32; 2]], cum: &[f32], i: usize, distance: f32) -> [f32; 2] {
    let seg_start = cum[i];
    let seg_end = cum[i + 1];
    let t = if seg_end > seg_start {
        ((distance - seg_start) / (seg_end - seg_start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let a = pts[i];
    let b = pts[i + 1];
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Upper bound for the cached body path. Normal sliders are far below this;
/// only pathological (Aspire) paths exceed it. It also bounds the per-frame
/// capsule count and the RDP work, so loading can never degrade into a
/// quadratic simplification.
const MAX_BODY_POINTS: usize = 4096;
/// Paths that stay inside this box while walking many times their extent are
/// "scribbles" (the classic Aspire pattern). At screen resolution their shape
/// carries no information, so a handful of chords is enough.
const SCRIBBLE_EXTENT: f32 = 8.0;
const SCRIBBLE_POINTS: usize = 96;

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    dx * dx + dy * dy
}

/// Builds the cached body path: drop consecutive duplicates, then simplify
/// paths that are either huge or "scribbles".
///
/// `body_cum` keeps the **exact** arc length of every kept vertex (measured
/// on the unsimplified path). Simplifying shortens the polyline, and mapping
/// snake progress by the shortened length made the body trail/lead the ball
/// on complex sliders, so the body's distance axis stays the exact one.
///
/// The RDP input is capped by a uniform arc-length pre-pass: without it a
/// 160k-point path made `simplify_rdp` quadratic (Flashbacklog's 1:07 slider
/// hung the loader for minutes).
fn build_body_path(points: &[[f32; 2]]) -> (Vec<[f32; 2]>, Vec<f32>) {
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for &p in points {
        if let Some(l) = pts.last() {
            if dist2(*l, p) < 1e-6 {
                continue;
            }
        }
        pts.push(p);
    }
    if pts.len() < 8 {
        return (Vec::new(), Vec::new());
    }

    let cum = cumulative(&pts);
    let total = *cum.last().unwrap();

    // Bounding box plus the indices of its extreme points: a scribble's
    // silhouette is defined by those, and the uniform pre-pass alone can skip
    // them (e.g. every sample landing on the "high" leg of a 2 px zig-zag).
    let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
    let mut ext = [0usize; 4];
    for (i, p) in pts.iter().enumerate() {
        if p[0] < min[0] {
            min[0] = p[0];
            ext[0] = i;
        }
        if p[0] > max[0] {
            max[0] = p[0];
            ext[1] = i;
        }
        if p[1] < min[1] {
            min[1] = p[1];
            ext[2] = i;
        }
        if p[1] > max[1] {
            max[1] = p[1];
            ext[3] = i;
        }
    }
    let extent = (max[0] - min[0]).max(max[1] - min[1]);

    let scribble = extent <= SCRIBBLE_EXTENT && total > 16.0 * extent.max(1.0);
    if !scribble && pts.len() <= MAX_BODY_POINTS {
        return (Vec::new(), Vec::new());
    }

    let limit = if scribble { SCRIBBLE_POINTS } else { MAX_BODY_POINTS };
    let mut sub: Vec<usize> = if pts.len() > limit {
        uniform_indices(&cum, limit)
    } else {
        (0..pts.len()).collect()
    };
    if scribble {
        sub.extend_from_slice(&ext);
        sub.sort_unstable();
        sub.dedup();
    }
    let sub_pts: Vec<[f32; 2]> = sub.iter().map(|&i| pts[i]).collect();

    let eps = if scribble { (extent * 0.4).clamp(0.4, 2.0) } else { 0.25 };
    let kept = simplify_rdp_indices(&sub_pts, eps);

    let idx: Vec<usize> = if kept.len() < sub.len() {
        kept.iter().map(|&j| sub[j]).collect()
    } else {
        sub
    };
    if idx.len() >= pts.len() {
        return (Vec::new(), Vec::new());
    }

    let body_points = idx.iter().map(|&i| pts[i]).collect();
    let body_cum = idx.iter().map(|&i| cum[i]).collect();
    (body_points, body_cum)
}

/// Prefix sums of segment lengths (`cum[0] == 0`, `cum[i]` is the arc length
/// up to point `i`).
fn cumulative(points: &[[f32; 2]]) -> Vec<f32> {
    let mut cum = Vec::with_capacity(points.len());
    let mut len = 0.0f32;
    if !points.is_empty() {
        cum.push(0.0);
    }
    for i in 1..points.len() {
        len += dist2(points[i - 1], points[i]).sqrt();
        cum.push(len);
    }
    cum
}

/// Evenly spaced (by arc length) vertex indices, endpoints included. Caps the
/// RDP input so its worst case stays linear-ish instead of quadratic.
fn uniform_indices(cum: &[f32], limit: usize) -> Vec<usize> {
    let n = cum.len();
    if n <= 2 || limit < 3 {
        return vec![0, n.saturating_sub(1)];
    }
    let total = cum[n - 1];
    let step = (total / (limit - 1) as f32).max(1e-6);
    let mut out = Vec::with_capacity(limit);
    out.push(0);
    let mut next = step;
    for i in 1..n - 1 {
        if cum[i] >= next {
            out.push(i);
            next = cum[i] + step;
        }
    }
    out.push(n - 1);
    out
}

/// Iterative Ramer-Douglas-Peucker (a recursive implementation would blow the
/// stack on long paths). Returns the indices of the kept vertices.
fn simplify_rdp_indices(points: &[[f32; 2]], eps: f32) -> Vec<usize> {
    if points.len() < 3 {
        return (0..points.len()).collect();
    }

    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;

    let mut stack = vec![(0usize, points.len() - 1)];
    let eps2 = eps * eps;

    while let Some((first, last)) = stack.pop() {
        if last <= first + 1 {
            continue;
        }
        let a = points[first];
        let b = points[last];
        let ab = dist2(a, b);

        let mut best = -1.0f32;
        let mut best_index = first;
        for (i, p) in points.iter().enumerate().take(last).skip(first + 1) {
            let d2 = if ab <= 1e-12 {
                dist2(a, *p)
            } else {
                let t = (((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / ab)
                    .clamp(0.0, 1.0);
                let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                dist2(q, *p)
            };
            if d2 > best {
                best = d2;
                best_index = i;
            }
        }

        if best > eps2 {
            keep[best_index] = true;
            stack.push((first, best_index));
            stack.push((best_index, last));
        }
    }

    (0..points.len()).filter(|&i| keep[i]).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JudgementDisplay {
    /// Judgement text ("GREAT", "MISS", ...) at the event position.
    Text,
    /// Small additive dot (slider tick miss).
    TickMiss,
    /// Legacy v1.x slider tick / tail hit (`sliderpoint30` / `sliderpoint10`).
    TickHit,
    /// No display.
    None,
}

#[derive(Clone)]
pub struct EventView {
    pub time: f64,
    /// Playfield position.
    pub position: [f32; 2],
    pub result: HitResult,
    pub display: JudgementDisplay,
    /// Object scale (judgements are scaled by CS).
    pub scale: f32,
    pub combo: i32,
    pub score: i64,
    pub classic_score: i64,
    pub accuracy: f64,
}

/// Full timeline score state (every judgement, not just displayed ones).
#[derive(Clone, Copy)]
pub struct ScoreEvent {
    pub time: f64,
    pub combo: i32,
    pub score: i64,
    pub classic_score: i64,
    pub accuracy: f64,
    /// Cumulative basic judgement counts `[great(300), ok(100), meh(50), miss]`
    /// after applying this judgement event.
    pub counts: [u32; 4],
    /// Cumulative classic/stable sliderbreak (`SB`) count after this event
    /// (always `0` in non-classic lazer mode).
    pub slider_breaks: u32,
}

/// One timed hit for the unstable-rate bar: the same event set the engine
/// counts toward UR (`has_windows && is_hit`), with the cumulative UR and
/// mean offset after including it.
#[derive(Clone, Copy)]
pub struct UrEvent {
    /// Judgement time (raw, ms).
    pub time: f64,
    /// Hit error in real ms (`time_offset / gameplay_rate`).
    pub offset: f64,
    pub result: HitResult,
    /// Cumulative UR (Welford, `10 * stddev`) after this hit.
    pub ur: f64,
    /// Cumulative mean offset (ms) after this hit.
    pub mean: f64,
}

/// Cumulative key-tap counts after each press edge, for the key overlay
/// (lazer `InputCountController`: one count per `Activate`, i.e. per rising
/// edge). Index order matches `KEY_ACTIONS`: Z (K1), X (K2), C (smoke).
#[derive(Clone, Copy)]
pub struct KeyCountEvent {
    pub time: f64,
    /// Cumulative counts [z, x, c] after the edge at `time`.
    pub counts: [u32; 3],
}

/// Keys shown in the key overlay, in display order. osu! default bindings:
/// Z = K1 (left), X = K2 (right), C = smoke.
pub const KEY_ACTIONS: [&str; 3] = ["Z", "X", "C"];

/// One circle-judgement hit with the spatial data the results screen's
/// `AccuracyHeatmap` needs (lazer `HitEvent` for `HitCircle`s, with
/// `LastHitObject` and `CursorPositionAtHit`).
#[derive(Clone, Copy, Debug)]
pub struct ResultsHitEvent {
    /// Judgement time (gameplay clock ms).
    pub time: f64,
    /// Raw hit offset (gameplay clock ms, `HitEvent.TimeOffset`).
    pub offset: f64,
    pub result: HitResult,
    /// Stacked playfield position of the circle that was hit.
    pub pos: [f32; 2],
    /// Stacked position of the previous circle (None on the first).
    pub last_pos: Option<[f32; 2]>,
    /// Cursor position (playfield coords) at the hit — lazer
    /// `ClosestPressPosition`: the press closest to the object centre
    /// between spawn and judgement, at the replay frame's exact cursor.
    pub cursor: [f32; 2],
    /// Circle radius in playfield units (CS-scaled `OBJECT_RADIUS`).
    pub radius: f32,
}

/// Beatmap `[Metadata]` (results-screen header): lazer prefers the
/// romanised `Title`/`Artist` with the unicode variants as fallback.
#[derive(Clone, Debug, Default)]
pub struct MapMeta {
    pub title: String,
    pub artist: String,
    /// Difficulty name (`Version`).
    pub version: String,
    pub creator: String,
}

impl MapMeta {
    /// From the parsed `[Metadata]`: lazer prefers the romanised
    /// `Title`/`Artist` with the unicode variants as fallback.
    pub fn from_metadata(m: &osu_parse::beatmap::BeatmapMetadata) -> MapMeta {
        let pick = |romanised: &str, unicode: &str| {
            if romanised.is_empty() { unicode.to_string() } else { romanised.to_string() }
        };
        MapMeta {
            title: pick(&m.title, &m.title_unicode),
            artist: pick(&m.artist, &m.artist_unicode),
            version: m.version.clone(),
            creator: m.creator.clone(),
        }
    }
}

/// Exact per-key press/release transition from raw replay frames
/// (`KeyCounterActionTrigger<OsuAction>` + `CursorRippleVisualiser`).
/// For each action (`0 = Left/Z`, `1 = Right/X`, `2 = Smoke/C`), entries are
/// time-sorted and strictly alternate `pressed = true, false, true, ...`.
#[derive(Clone, Copy, Debug)]
pub struct KeyTransition {
    pub time: f64,
    pub pressed: bool,
    /// Replay cursor position in osu! playfield coordinates (for `CursorRipple`).
    pub position: [f32; 2],
}

/// Exact replay-frame cursor press/release transition (`OsuCursorContainer`
/// `downCount`), in gameplay-clock ms (`LeftButton` / `RightButton` only).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorActionKind {
    /// Rising edge of `LeftButton` and/or `RightButton` (`ActiveCursor.Expand()`).
    Expand,
    /// Release that drops `downCount` to 0 (`ActiveCursor.Contract()`).
    Contract,
}

#[derive(Clone, Copy, Debug)]
pub struct CursorActionEvent {
    pub time: f64,
    pub kind: CursorActionKind,
}

/// One continuous Smoke hold (`OsuAction.Smoke` press -> release) in raw
/// playfield coordinates (`512x384`). Point subdivision runs per active skin
/// in `Scene`, since `SmokeSegment.pointInterval` depends on the active
/// `cursor-smoke` texture's `DisplayWidth`.
#[derive(Clone, Debug)]
pub struct SmokeStroke {
    pub start_time: f64,
    /// `None` if smoke remains held past the last replay frame (`double.MaxValue`).
    pub end_time: Option<f64>,
    /// Time-ordered playfield cursor samples `(time, x, y)` from press through release/end.
    pub samples: Vec<(f64, f32, f32)>,
}

/// Lazer-only Ranked osu!standard mods (parsed from the trailing
/// `LegacyReplaySoloScoreInfo` JSON block in `.osr` files with
/// `version >= 30_000_001`).
#[derive(Clone, Debug, PartialEq)]
pub struct LazerMods {
    pub traceable: bool,
    pub blinds: bool,
    pub daycore: bool,
    pub accuracy_challenge: bool,
    pub alternate: bool,
    pub single_tap: bool,
    pub muted: bool,
    pub muted_inverse: bool,
    pub muted_combo_count: i32,
    pub muted_affects_hit_sounds: bool,
    pub no_scope: bool,
    pub no_scope_hidden_combo: i32,
}

impl Default for LazerMods {
    fn default() -> Self {
        Self {
            traceable: false,
            blinds: false,
            daycore: false,
            accuracy_challenge: false,
            alternate: false,
            single_tap: false,
            muted: false,
            muted_inverse: false,
            muted_combo_count: 100,
            muted_affects_hit_sounds: true,
            no_scope: false,
            no_scope_hidden_combo: 10,
        }
    }
}

pub struct GameData {
    pub score_events: Vec<ScoreEvent>,
    /// Timed hits for the unstable-rate bar (UR-relevant events only).
    pub ur_events: Vec<UrEvent>,
    /// OD hit windows (great, ok, meh) in ms.
    pub hit_windows: (f64, f64, f64),
    pub objects: Vec<ObjView>,
    pub events: Vec<EventView>,
    pub snapshots: Vec<FrameSnap>,
    /// Base combo palette from `build()`: the beatmap's `[Colours]` when
    /// present, else the argon fallback. `apply_skin_combo_colours`
    /// re-maps object colours from this, so it must stay pristine.
    pub combo_colours: Vec<Colour>,
    /// Whether the beatmap shipped its own `[Colours]` (lazer: the
    /// `LegacyBeatmapSkin` lookup hits, so the user skin's combo colours
    /// are never reached).
    pub has_beatmap_colours: bool,
    /// `[Colours]` entries that are not `Combo1..8` (`SliderBorder`,
    /// `SliderTrackOverride`, `SliderBall`, `SpinnerBackground`, ...) from
    /// `osu_parse::beatmap::Beatmap::custom_colours`. The legacy skin cache
    /// gives them priority over the user skin (lazer
    /// `BeatmapSkinProvidingContainer`); `--skin-colours` clears them.
    pub custom_colours: Vec<(String, [u8; 3])>,
    /// Pristine copy of the beatmap's `[Colours]` custom entries so toggling
    /// `force` off in [`apply_skin_combo_colours`] restores them cleanly.
    beatmap_custom_colours: Vec<(String, [u8; 3])>,
    /// `[Events]` break periods `(start, end)` in gameplay-clock ms —
    /// the break-time source for the scene's break background
    /// lightening (lazer `BreakTracker`).
    pub breaks: Vec<(f64, f64)>,
    pub rate: f64,
    /// Nightcore mod (rate 1.5 like DT, but the export keeps the game's
    /// pitch-up on the BGM — nightcore without the pitch isn't nightcore).
    /// Hitsounds stay at their natural rate regardless.
    pub nightcore: bool,
    pub classic: bool,
    /// Health processor output from the judge crate
    /// (`HealthProcessor` + `DrainingHealthProcessor` +
    /// `OsuHealthProcessor`): drain rate/window, no-drain break periods
    /// and the per-judgement HP curve. Query via [`health_at`].
    pub health: osu_replay_judge::health::HealthInfo,
    /// Spinner bonus ticks: (object index, time, large_bonus).
    pub spinner_ticks: Vec<(usize, f64, bool)>,
    /// Spins past the tick limit (lazer `maxBonusSample`: sound, no
    /// score): (object index, time).
    pub spinner_max_ticks: Vec<(usize, f64)>,
    /// Key-tap count timeline for the key overlay (exact replay rising edges).
    pub key_events: Vec<KeyCountEvent>,
    /// Exact per-key press/release transition timeline `[Left/Z, Right/X, Smoke/C]`
    /// from raw replay frames (drives HUD key counters & cursor ripples).
    pub key_transitions: [Vec<KeyTransition>; 3],
    /// Exact replay-frame cursor expand/contract timeline (`OsuCursorContainer`
    /// `OnPressed`/`OnReleased` at replay timestamps, matching lazer's
    /// `FrameStabilityContainer` sub-step dispatch).
    pub cursor_actions: Vec<CursorActionEvent>,
    /// Gameplay button presses blocked by `AL` (`OsuModAlternate`) / `SG`
    /// (`OsuModSingleTap`), in time order. Drives cursor red flash
    /// (`FlashColour(Red, 1000ms, OutQuint)`) and suppresses blocked cursor
    /// ripples/expand while leaving `key_transitions` / `key_events` raw.
    pub blocked_presses: Vec<(f64, osu_replay_judge::engine::Action)>,
    /// Exact raw replay cursor trajectory `(time, x, y)` sorted by time
    /// (playfield coordinates, `OsuFramedReplayInputHandler` source).
    /// Avoids 16.67ms (25ms under DT) snapshot downsampling on fast jumps,
    /// curved sliders, and spinners at any output FPS or display refresh rate.
    pub cursor_frames: Vec<(f64, f32, f32)>,
    /// Continuous `OsuAction.Smoke` strokes extracted from raw replay frames.
    pub smoke_strokes: Vec<SmokeStroke>,
    pub player: String,
    /// When the score was set: raw Windows FILETIME ticks from the .osr
    /// header (None for autoplay previews).
    pub played_at_ticks: Option<u64>,
    pub final_score: i64,
    pub final_classic_score: i64,
    pub final_max_combo: i32,
    pub final_accuracy: f64,
    /// Final judgement counts (`ScoreProcessor.Statistics`) and the
    /// autoplay-simulated maximums (`MaximumStatistics`) - the results
    /// screen's `HitResultStatistic` feed.
    pub final_statistics: Vec<(HitResult, i32)>,
    pub final_maximum_statistics: Vec<(HitResult, i32)>,
    /// Maximum achievable combo (`ScoreInfo.GetMaximumAchievableCombo`).
    pub max_combo_achievable: i32,
    /// The replay's mods (acronyms / rates for the results ModDisplay).
    pub mods: Mods,
    /// Beatmap metadata (`[Metadata]`) for the results screen header.
    pub map_meta: MapMeta,
    /// Unmodified base beatmap difficulty (`[Difficulty]`, before HR/EZ/DT/HT).
    pub map_base_difficulty: beatmap::Difficulty,
    /// Mod-adjusted beatmap difficulty (`[Difficulty]`, HR/EZ applied).
    pub map_difficulty: beatmap::Difficulty,
    /// `[General] AudioFilename` (beatmap's own BGM, relative to the map).
    pub map_audio: Option<String>,
    /// `[Events]` background image filename (relative to the map).
    pub map_background: Option<String>,
    /// `[General] LetterboxInBreaks`.
    pub letterbox_in_breaks: bool,
    /// `.osu` sample-side data (banks/volumes/hit samples) parsed with the
    /// beatmap; consumed by the hitsound synthesis.
    pub sample_data: osu_parse::samples::SampleData,
    /// Star rating of the map+mods (rosu-pp); NaN when unavailable.
    pub stars: f64,
    /// Performance points of the judged replay (`rosu-pp`,
    /// pp-rework-202607 port of lazer's calculator) and the FC max PP of
    /// the map+mods. `NaN` when rosu-pp could not parse the map.
    pub pp: f64,
    pub pp_max: f64,
    /// PP component breakdowns (achieved, FC) for the results screen's
    /// `PerformanceBreakdownChart`. `None` when PP is unavailable.
    pub pp_breakdown: Option<(crate::pp::PpBreakdown, crate::pp::PpBreakdown)>,
    /// 结算页 Difficulty Graph 三条曲线,均为逐物件时间序列
    /// `(物件 start_time, strain)`:aim(依赖本地 rosu-pp patch)、
    /// speed、reading。PP 不可用时为空;aim 在未 patch 环境下为空。
    pub strain_aim_pts: Vec<(f64, f64)>,
    pub strain_speed_pts: Vec<(f64, f64)>,
    pub strain_reading_pts: Vec<(f64, f64)>,
    /// Circle hit events for the results statistics (`AccuracyHeatmap`:
    /// hits + misses; the `Timing Distribution` graph / `UnstableRate` /
    /// `AverageHitError` use the hits only).
    pub results_hit_events: Vec<ResultsHitEvent>,
    /// Live PP timeline (`OsuGradualPerformance`, advanced once per fully
    /// judged object): `(time, pp)` pairs - the in-game PP counter feed
    /// (`pp::pp_at` queries it). Empty when PP is unavailable.
    pub pp_events: Vec<(f64, f64)>,
    /// Judgement times of every negative-increase miss (`Miss`,
    /// `LargeTickMiss`, `SmallTickMiss` - `ArgonHealthDisplay`'s
    /// `onNewJudgement` miss condition; `IgnoreMiss` carries no health
    /// delta and is excluded). Feeds the health bar's red miss display.
    pub miss_times: Vec<f64>,
    /// Judgement times of full object misses (`HitResult::Miss`: circle,
    /// slider, spinner). Feeds difficulty/progress overlay miss markers.
    pub full_miss_times: Vec<f64>,
    /// Judgement times of slider breaks (`LargeTickMiss` on a slider whose
    /// body did not end in full `Miss`, at most once per slider). Feeds
    /// difficulty/progress overlay SB markers.
    pub slider_break_times: Vec<f64>,
    /// Judgement times of every successful non-`IgnoreHit` judgement
    /// (`HealthDisplay.onNewJudgement`: `judgement.IsHit && judgement.Type !=
    /// HitResult.IgnoreHit`). Feeds `ArgonHealthDisplay.Flash()` and
    /// `LegacyHealthDisplay.Flash()`.
    pub hit_times: Vec<f64>,
    /// Hidden mod (`OsuModHidden`, visual only — HD changes no judgement).
    /// Objects fade out before their hit time; approach circles are hidden
    /// except on the first object.
    pub hidden: bool,
    /// Beatmap index of the first non-spinner object
    /// (`IsFirstAdjustableObject`): under HD it keeps its approach circle
    /// (`IncreaseFirstObjectVisibility`, default on).
    pub hd_first_object: usize,
    /// Traceable mod (`OsuModTraceable`, lazer-only Ranked mod): hides
    /// hitcircle pieces, slider head/tail/repeat circle pieces, and slider
    /// body fills (leaving hollow combo-coloured borders, approach circles,
    /// reverse arrows, ticks, ball, follow circle, and judgements).
    pub traceable: bool,
    /// All lazer-only Ranked mods and their parsed JSON settings.
    pub lazer_mods: LazerMods,
    /// Flashlight mod (`OsuModFlashlight`): visual blackout overlay with a
    /// cursor-following circular cutout, combo-shrinking radius, break
    /// expansion, and slider-tracking extra dim.
    pub flashlight: bool,
    /// Uninherited BPM timing points from `.osu` `[TimingPoints]`
    /// (sorted by time) for optional legacy Kiai beat-synced flashing.
    pub timing_points: Vec<beatmap::TimingPoint>,
    /// Kiai effect state transitions `(time, kiai_active)` extracted from
    /// `.osu` `[TimingPoints]` (sorted by time).
    pub kiai_points: Vec<(f64, bool)>,
    /// Merged Kiai time intervals `(start_ms, end_ms)` from `[TimingPoints]`
    /// (`effects & 1 != 0`), trailing open Kiai sections closed at `duration`.
    pub kiai_ranges: Vec<(f64, f64)>,
    /// Beatmap `[General] PreviewTime` in ms (`None` when unset / `< 0`).
    pub preview_time: Option<f64>,
}

impl GameData {
    /// Returns merged Kiai time intervals `(start_ms, end_ms)` closing any
    /// trailing active Kiai section at `end_time_ms` (e.g. full audio track duration).
    pub fn kiai_ranges_until(&self, end_time_ms: f64) -> Vec<(f64, f64)> {
        osu_parse::beatmap::extract_kiai_ranges(&self.kiai_points, end_time_ms)
    }

    /// osu!lazer `WorkingBeatmap.PrepareTrackForPreview` start/restart point in ms:
    /// uses `[General] PreviewTime` when `0 <= t <= track_length_ms`, otherwise falls
    /// back to `0.4 * track_length_ms`, then subtracts `MusicController.DELAY_BEFORE_FADE`
    /// (`30ms`) clamped to `[0, track_length_ms]`.
    pub fn preview_start_ms(&self, track_length_ms: f64) -> f64 {
        let len = if track_length_ms.is_finite() && track_length_ms > 0.0 {
            track_length_ms
        } else {
            0.0
        };
        let base = match self.preview_time {
            Some(t) if t.is_finite() && t >= 0.0 && t <= len => t,
            _ => 0.4 * len,
        };
        (base - 30.0).clamp(0.0, len)
    }

    /// Uninherited beatmap BPM at beatmap time `t` (`ControlPointInfo.TimingPointAt`).
    /// Falls back to the first timing point before its start time; `0.0` if none exist.
    pub fn base_bpm_at(&self, t: f64) -> f64 {
        let Some(first) = self.timing_points.first() else {
            return 0.0;
        };
        let idx = self.timing_points.partition_point(|p| p.time <= t);
        let tp = if idx == 0 { first } else { &self.timing_points[idx - 1] };
        if tp.beat_length.is_finite() && tp.beat_length > 0.0 {
            60_000.0 / tp.beat_length
        } else {
            0.0
        }
    }

    /// Effective gameplay BPM at beatmap time `t` (`base_bpm_at(t) * rate`),
    /// matching osu!lazer `BPMCounter` (`TimingPointAt(t).BPM * GetTrueGameplayRate()`).
    pub fn bpm_at(&self, t: f64) -> f64 {
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { 1.0 };
        self.base_bpm_at(t) * rate
    }

    /// Dominant (modal longest-total-duration) unmodified base BPM across the beatmap.
    pub fn base_dominant_bpm(&self) -> Option<f64> {
        if self.timing_points.is_empty() {
            return None;
        }
        let first_start = self.objects.first().map(|o| o.start_time).unwrap_or(0.0);
        let last_end = self.objects.iter().map(|o| o.end_time).fold(first_start, f64::max);
        let mut buckets: Vec<(f64, f64)> = Vec::new(); // (beat_length, total_dur)
        for (i, tp) in self.timing_points.iter().enumerate() {
            if !tp.beat_length.is_finite() || tp.beat_length <= 0.0 {
                continue;
            }
            let next_t = self
                .timing_points
                .get(i + 1)
                .map(|n| n.time)
                .unwrap_or_else(|| last_end.max(tp.time));
            let seg_start = tp.time.max(first_start);
            let seg_end = next_t.min(last_end.max(seg_start));
            let dur = (seg_end - seg_start).max(0.0);
            if let Some(entry) = buckets.iter_mut().find(|(bl, _)| (*bl - tp.beat_length).abs() < 0.05) {
                entry.1 += dur;
            } else {
                buckets.push((tp.beat_length, dur));
            }
        }
        buckets
            .into_iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(bl, _)| 60_000.0 / bl)
    }

    /// Dominant (longest-duration) effective BPM across the beatmap, scaled by gameplay rate.
    pub fn dominant_bpm(&self) -> Option<f64> {
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { 1.0 };
        self.base_dominant_bpm().map(|b| b * rate)
    }

    /// Effective AR after HR/EZ and gameplay rate (DT/HT).
    pub fn effective_ar(&self) -> f64 {
        let ar = self.map_difficulty.ar as f64;
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { 1.0 };
        let preempt = if ar < 5.0 {
            1800.0 - 120.0 * ar
        } else {
            1200.0 - 150.0 * (ar - 5.0)
        };
        let eff = preempt / rate;
        if eff > 1200.0 {
            (1800.0 - eff) / 120.0
        } else {
            5.0 + (1200.0 - eff) / 150.0
        }
    }

    /// Effective OD after HR/EZ and gameplay rate (DT/HT).
    pub fn effective_od(&self) -> f64 {
        let od = self.map_difficulty.od as f64;
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { 1.0 };
        let hw300 = (80.0 - 6.0 * od) / rate;
        (80.0 - hw300) / 6.0
    }

    /// Unmodified beatmap total length in seconds (rate = 1.0), matching osu!
    /// API `total_length` (`last_object.end_time / 1000`, from 0ms including
    /// leading intro).
    pub fn base_length_sec(&self) -> Option<u32> {
        if self.objects.is_empty() {
            return None;
        }
        let last_end = self.objects.iter().map(|o| o.end_time).fold(0.0_f64, f64::max);
        Some((last_end.max(0.0) / 1000.0).round() as u32)
    }

    /// Beatmap total length in seconds, adjusted for gameplay rate.
    pub fn effective_length_sec(&self) -> Option<u32> {
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { 1.0 };
        self.base_length_sec()
            .map(|l| ((l as f64) / rate).round().max(0.0) as u32)
    }

    /// Cumulative basic judgement counts `[great(300), ok(100), meh(50), miss]`
    /// at beatmap time `t` (ms). Stateless and seek-safe.
    pub fn judgement_counts_at(&self, t: f64) -> [u32; 4] {
        let idx = self.score_events.partition_point(|ev| ev.time <= t);
        if idx == 0 { [0; 4] } else { self.score_events[idx - 1].counts }
    }

    /// Cumulative classic/stable sliderbreak (`SB`) count at beatmap time `t` (ms).
    /// Always `0` for non-classic (lazer) replays.
    pub fn slider_breaks_at(&self, t: f64) -> u32 {
        if !self.classic {
            return 0;
        }
        let idx = self.score_events.partition_point(|ev| ev.time <= t);
        if idx == 0 { 0 } else { self.score_events[idx - 1].slider_breaks }
    }
}

/// 完整渲染:判定引擎的快照从「首物件时间 − 抢先量」才开始,谱面前奏
/// 无 note 的空段没有快照。这里按 60fps 游戏帧节奏补齐 [0, 首个快照)
/// 的 idle 快照(光标静止取首快照位置、无按键),使时间轴从 0 开始,
/// 音频与视频都覆盖完整前奏。首个快照时间 <= 0 时无需补齐。补齐间隔
/// 与引擎的快照节奏一致(1000/60 × rate 游戏时钟毫秒/帧),否则速率
/// 模组下前奏段与正片的回放速度会不一致(60fps 导出走快照 1:1)。
fn with_lead_in(mut snapshots: Vec<FrameSnap>, rate: f64) -> Vec<FrameSnap> {
    if snapshots.first().is_some_and(|s| s.time > 0.0) {
        let first = snapshots[0].clone();
        let mut lead: Vec<FrameSnap> = Vec::new();
        let mut t = 0.0;
        while t < first.time {
            lead.push(FrameSnap {
                time: t,
                cursor: first.cursor,
                left: false,
                right: false,
                smoke: false,
                sliders: Vec::new(),
                spinners: Vec::new(),
            });
            t += 1000.0 / 60.0 * rate;
        }
        lead.extend(snapshots);
        snapshots = lead;
    }
    snapshots
}

/// [`load`] with the rosu-pp pass skippable (`with_pp: false` — hosts that
/// won't consume PP/stars data skip the calculation for load time; the
/// results screen then carries no PP/graph data). Decide by whether PP data
/// is wanted at all (the host's PP-display option, a results screen, a
/// later backfill), NOT by HUD visibility — HUD is a pure display toggle
/// over precomputed data.
pub fn load_with_pp(map_path: &str, replay_path: &str, with_pp: bool) -> Result<GameData, String> {    let content = std::fs::read_to_string(map_path).map_err(|e| format!("cannot read beatmap {map_path}: {e}"))?;
    let mut map = beatmap::decode(&content)?;
    let rep = replay::decode_file(replay_path, map.version)?;

    let is_legacy_score = (rep.header.version as i64) < 30_000_000;
    let classic = is_legacy_score;
    let lazer_mods = if !classic {
        read_lazer_replay_mods(replay_path)
    } else {
        LazerMods::default()
    };
    let traceable = lazer_mods.traceable;
    // Daycore runs at 0.75x with HalfTime's 0.55x multiplier.
    let effective_bits = if lazer_mods.daycore {
        rep.header.mods | osu_replay_judge::mods::legacy_bits::HALFTIME
    } else {
        rep.header.mods
    };
    let mods = Mods::from_legacy(effective_bits, classic)?;
    let difficulty = process::apply_difficulty_mods(map.difficulty, mods.hard_rock, mods.easy);
    let processed = process::process(&map, difficulty, classic, mods.hard_rock);
    let breaks = processed.breaks.clone();

    let mut engine = Engine::new(processed, &mods);
    if !classic {
        // `OsuScoreMultiplierCalculatorV2.cs:34-52`: apply TC/BL inside the
        // engine before simulation so both `total_score` and `classic_score`
        // use a single `round_to_even` pass without post-hoc re-rounding:
        // - Combination<HD, BL> = 1.24 (replaces HD's 1.04)
        // - Combination<TC, BL> = 1.24 (does not stack with TC's 1.02)
        // - Single<BL> = 1.24
        // - Single<TC> = 1.02
        let total_mult = if lazer_mods.blinds {
            let mut without_hd = mods.clone();
            without_hd.hidden = false;
            without_hd.score_multiplier_v2() * 1.24
        } else if lazer_mods.traceable {
            mods.score_multiplier_v2() * 1.02
        } else {
            mods.score_multiplier_v2()
        };
        engine.set_score_multiplier(total_mult);
    }
    if !classic && !mods.relax && !mods.autoplay {
        if lazer_mods.alternate && !lazer_mods.single_tap {
            engine.set_input_block_mode(osu_replay_judge::engine::InputBlockMode::Alternate);
        } else if lazer_mods.single_tap && !lazer_mods.alternate {
            engine.set_input_block_mode(osu_replay_judge::engine::InputBlockMode::SingleTap);
        }
    }
    engine.set_base_difficulty(map.difficulty.hp, map.difficulty.od, map.difficulty.cs);
    engine.set_legacy_replay_version(rep.header.version);
    engine.run(&rep.frames);

    let is_rx = mods.relax;
    let is_ap = mods.autopilot;
    let mut data = build(mods, classic, map.combo_colours, map.custom_colours.clone(), MapMeta::from_metadata(&map.metadata), &engine)?;
    // Legacy RX / AP replays synthesize gameplay presses / cursor trajectories in
    // `Engine::run`; overwriting Left/Right from raw `&rep.frames` would wipe RX out,
    // while `OsuAction.Smoke` (`OsuInputManager.cs:30`) always comes from `&rep.frames`.
    let (raw_key_transitions, _) = build_key_transitions(&rep.frames);
    if !is_rx {
        data.key_transitions = raw_key_transitions;
        data.cursor_actions = build_cursor_actions_with_blocked(&rep.frames, &data.blocked_presses);
    } else {
        data.key_transitions[2] = raw_key_transitions.into_iter().nth(2).unwrap_or_default();
    }
    if !is_ap {
        data.cursor_frames = build_cursor_frames(&rep.frames);
    }
    data.smoke_strokes = if is_ap {
        build_smoke_strokes(&rep.frames, Some(&data.cursor_frames))
    } else {
        build_smoke_strokes(&rep.frames, None)
    };
    data.breaks = breaks;
    recompute_key_events(&mut data);
    data.timing_points = map.timing_points;
    data.kiai_points = map
        .difficulty_points
        .iter()
        .map(|dp| (dp.time, (dp.effects & 1) != 0))
        .collect();
    let kiai_end = data.objects.iter().map(|o| o.end_time).fold(0.0, f64::max);
    data.kiai_ranges = data.kiai_ranges_until(kiai_end);
    data.player = rep.header.player_name.clone();
    data.played_at_ticks = Some(rep.header.timestamp);
    // Beatmap extras for the assembly stage (audio/background/hitsounds):
    // parsed once here instead of re-reading the .osu downstream.
    data.map_audio = map.general.audio_filename.clone();
    data.map_background = map.background.clone();
    data.map_base_difficulty = map.difficulty;
    data.map_difficulty = difficulty;
    data.letterbox_in_breaks = map.general.letterbox_in_breaks.unwrap_or(false);
    data.preview_time = map.general.preview_time;
    data.sample_data = std::mem::take(&mut map.sample_data);
    align_sample_data(&mut data.sample_data, engine.objects());
    data.traceable = traceable;
    data.lazer_mods = lazer_mods;
    if with_pp {
        let legacy_total_score = if classic && rep.header.total_score > 0 {
            Some(rep.header.total_score as u32)
        } else {
            None
        };
        if let Some(pp) = crate::pp::calculate_with_lazer_mods_and_legacy_score(
            content.as_bytes(),
            effective_bits,
            classic,
            &data.lazer_mods,
            legacy_total_score,
            &engine,
        ) {
            data.pp = pp.pp;
            data.pp_max = pp.pp_max;
            data.pp_events = pp.events;
            data.stars = pp.stars;
            data.pp_breakdown = Some((pp.breakdown, pp.breakdown_max));
            data.strain_aim_pts = pp.strain_aim_pts;
            data.strain_speed_pts = pp.strain_speed_pts;
            data.strain_reading_pts = pp.strain_reading_pts;
        }
    }
    Ok(data)
}

/// Read lazer-only Ranked mods (and settings) from the trailing
/// LZMA-compressed `LegacyReplaySoloScoreInfo` JSON block in a lazer `.osr`
/// file (`version >= 30_000_001`).
fn read_lazer_replay_mods(path: &str) -> LazerMods {
    let Ok(bytes) = std::fs::read(path) else {
        return LazerMods::default();
    };
    parse_lazer_replay_mods(&bytes)
}

fn read_lazer_score_info_json(data: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    let take_bytes = |pos: &mut usize, n: usize| -> Option<&[u8]> {
        let end = pos.checked_add(n)?;
        let slice = data.get(*pos..end)?;
        *pos = end;
        Some(slice)
    };
    let read_u8 = |pos: &mut usize| -> Option<u8> { Some(take_bytes(pos, 1)?[0]) };
    let read_i32 = |pos: &mut usize| -> Option<i32> {
        Some(i32::from_le_bytes(take_bytes(pos, 4)?.try_into().ok()?))
    };
    let skip_string = |pos: &mut usize| -> Option<()> {
        let marker = read_u8(pos)?;
        if marker == 0 {
            return Some(());
        }
        if marker != 0x0b {
            return None;
        }
        let mut len = 0usize;
        let mut shift = 0u32;
        loop {
            let b = read_u8(pos)?;
            len |= ((b & 0x7f) as usize).checked_shl(shift)?;
            if b & 0x80 == 0 {
                break;
            }
            shift = shift.checked_add(7)?;
            if shift > 28 {
                return None;
            }
        }
        take_bytes(pos, len)?;
        Some(())
    };
    let read_byte_array = |pos: &mut usize| -> Option<&[u8]> {
        let len = read_i32(pos)?;
        if len <= 0 {
            return Some(&[]);
        }
        take_bytes(pos, len as usize)
    };

    let _mode = read_u8(&mut pos)?;
    let version = read_i32(&mut pos)?;
    if version < 30_000_001 {
        return None;
    }
    skip_string(&mut pos)?;
    skip_string(&mut pos)?;
    skip_string(&mut pos)?;
    // 6 u16 counts (12) + i32 total_score (4) + u16 max_combo (2) + u8 perfect (1) + u32 mods (4) = 23
    take_bytes(&mut pos, 23)?;
    skip_string(&mut pos)?;
    // timestamp (8)
    take_bytes(&mut pos, 8)?;
    // compressed replay frames
    read_byte_array(&mut pos)?;
    // online_id (u64 for version >= 20140721)
    take_bytes(&mut pos, 8)?;
    let compressed_score_info = read_byte_array(&mut pos)?;
    if compressed_score_info.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    lzma_rs::lzma_decompress(&mut std::io::Cursor::new(compressed_score_info), &mut out).ok()?;
    Some(out)
}

pub(crate) fn parse_lazer_replay_mods(data: &[u8]) -> LazerMods {
    let mut lm = LazerMods::default();
    let Some(json) = read_lazer_score_info_json(data) else {
        return lm;
    };
    #[derive(serde::Deserialize)]
    struct ApiMod {
        acronym: String,
        #[serde(default)]
        settings: serde_json::Map<String, serde_json::Value>,
    }
    #[derive(serde::Deserialize)]
    struct SoloScoreMods {
        #[serde(default)]
        mods: Vec<ApiMod>,
    }
    let Ok(parsed) = serde_json::from_slice::<SoloScoreMods>(&json) else {
        return lm;
    };
    for m in parsed.mods {
        match m.acronym.to_ascii_uppercase().as_str() {
            "TC" => lm.traceable = true,
            "BL" => lm.blinds = true,
            "DC" => lm.daycore = true,
            "AC" => lm.accuracy_challenge = true,
            "AL" => lm.alternate = true,
            "SG" => lm.single_tap = true,
            "MU" => {
                lm.muted = true;
                if let Some(v) = m.settings.get("inverse_muting").and_then(|v| v.as_bool()) {
                    lm.muted_inverse = v;
                }
                if let Some(v) = m.settings.get("mute_combo_count").and_then(|v| v.as_i64()) {
                    lm.muted_combo_count = (v as i32).clamp(0, 500);
                }
                if let Some(v) = m.settings.get("affects_hit_sounds").and_then(|v| v.as_bool()) {
                    lm.muted_affects_hit_sounds = v;
                }
            }
            "NS" => {
                lm.no_scope = true;
                if let Some(v) = m.settings.get("hidden_combo_count").and_then(|v| v.as_i64()) {
                    lm.no_scope_hidden_combo = (v as i32).clamp(0, 50);
                }
            }
            _ => {}
        }
    }
    lm
}

#[cfg(test)]
pub(crate) fn parse_lazer_replay_mod_acronyms(data: &[u8]) -> Vec<String> {
    let Some(json) = read_lazer_score_info_json(data) else {
        return Vec::new();
    };
    #[derive(serde::Deserialize)]
    struct ApiMod {
        acronym: String,
    }
    #[derive(serde::Deserialize)]
    struct SoloScoreMods {
        #[serde(default)]
        mods: Vec<ApiMod>,
    }
    serde_json::from_slice::<SoloScoreMods>(&json)
        .map(|s| s.mods.into_iter().map(|m| m.acronym.to_ascii_uppercase()).collect())
        .unwrap_or_default()
}

/// [`load_with_pp`] with the rosu-pp pass always on (previous behaviour).
pub fn load(map_path: &str, replay_path: &str) -> Result<GameData, String> {
    load_with_pp(map_path, replay_path, true)
}

/// Beatmap preview with the Autoplay mod: frames come from the local port
/// of lazer's `OsuAutoGenerator` instead of a recorded .osr, so no replay
/// file is needed. The engine then judges the generated frames like any
/// other replay — every judgement/HP/combo/UR readout is real.
/// `mods_bits`: legacy mod bits selected by the host (only HD/HR/EZ/DT/HT/
/// NC are honoured — the rest is masked away). HR/EZ re-tune CS/AR/OD/HP
/// and HR mirrors objects; DT/NC/HT set the gameplay rate (snapshot
/// cadence, hit windows, HUD mod display, PP/stars all follow); HD adds
/// its visuals on top of the host's own `hidden` flag.
/// `hidden`: host-side HD visual switch (same effect as the HD bit).
/// `with_pp`: skip the rosu-pp pass (stars/PP timeline) when the host won't
/// consume PP data — decide by the host's PP-display option (or a later
/// backfill re-run), NOT by HUD visibility; HUD is a pure display toggle.
pub fn load_autoplay(map_path: &str, mods_bits: u32, hidden: bool, with_pp: bool) -> Result<GameData, String> {
    let content = std::fs::read_to_string(map_path).map_err(|e| format!("cannot read beatmap {map_path}: {e}"))?;
    load_autoplay_content(&content, mods_bits, hidden, with_pp)
}

/// Bits kept from `mods_bits` — everything the wallpaper host can select.
/// AUTO/RX/AP/SO are rejected by `Mods::from_legacy` and must not arrive.
const AUTOPLAY_MODS_MASK: u32 = osu_replay_judge::mods::legacy_bits::HIDDEN
    | osu_replay_judge::mods::legacy_bits::HARDROCK
    | osu_replay_judge::mods::legacy_bits::EASY
    | osu_replay_judge::mods::legacy_bits::DOUBLETIME
    | osu_replay_judge::mods::legacy_bits::HALFTIME
    | osu_replay_judge::mods::legacy_bits::NIGHTCORE
    | osu_replay_judge::mods::legacy_bits::FLASHLIGHT;

/// [`load_autoplay`] for zero-copy hosts (osu!lazer content-addressed
/// storage): the beatmap text is supplied by the host, which reads it
/// straight from its blob store — no real beatmap directory required.
pub fn load_autoplay_content(osu_text: &str, mods_bits: u32, hidden: bool, with_pp: bool) -> Result<GameData, String> {
    let mut map = beatmap::decode(osu_text)?;

    // Lazer autoplay scores: standardised scoring. Difficulty mods and rate
    // come from the host's selection; everything downstream (generator AR,
    // engine windows, snapshot cadence, mod display, PP) follows `mods`
    // exactly as it does for a recorded replay.
    let mods = Mods::from_legacy(mods_bits & AUTOPLAY_MODS_MASK, false)?;
    let classic = false;
    let difficulty = process::apply_difficulty_mods(map.difficulty, mods.hard_rock, mods.easy);
    let processed = process::process(&map, difficulty, classic, mods.hard_rock);

    // `OsuAutoGenerator` scales `GetFrameDelay`, `getReactionTime`, alternating
    // separation, and spinner spin angle deltas by the rate-affecting mods.
    let frames = crate::autoplay::AutoGenerator::with_rate(&processed.objects, difficulty.ar as f64, mods.rate).generate();
    let breaks = processed.breaks.clone();

    let mut engine = Engine::new(processed, &mods);
    engine.set_base_difficulty(map.difficulty.hp, map.difficulty.od, map.difficulty.cs);
    engine.run(&frames);

    let mut data = build(mods.clone(), classic, map.combo_colours, map.custom_colours.clone(), MapMeta::from_metadata(&map.metadata), &engine)?;
    let (key_transitions, _) = build_key_transitions(&frames);
    data.key_transitions = key_transitions;
    data.cursor_actions = build_cursor_actions(&frames);
    data.cursor_frames = build_cursor_frames(&frames);
    data.smoke_strokes = build_smoke_strokes(&frames, None);
    data.breaks = breaks;
    recompute_key_events(&mut data);
    data.timing_points = map.timing_points;
    data.kiai_points = map
        .difficulty_points
        .iter()
        .map(|dp| (dp.time, (dp.effects & 1) != 0))
        .collect();
    let kiai_end = data.objects.iter().map(|o| o.end_time).fold(0.0, f64::max);
    data.kiai_ranges = data.kiai_ranges_until(kiai_end);
    // lazer's autoplay attribution.
    data.player = "osu!".to_string();
    data.map_audio = map.general.audio_filename.clone();
    data.map_background = map.background.clone();
    data.map_base_difficulty = map.difficulty;
    data.map_difficulty = difficulty;
    data.letterbox_in_breaks = map.general.letterbox_in_breaks.unwrap_or(false);
    data.preview_time = map.general.preview_time;
    data.sample_data = std::mem::take(&mut map.sample_data);
    align_sample_data(&mut data.sample_data, engine.objects());
    // HD 视觉(纯装饰:不改判定/PP;mod 位与宿主开关取或)
    data.hidden = hidden || mods.hidden;
    if with_pp {
        if let Some(pp) = crate::pp::calculate(osu_text.as_bytes(), mods_bits & AUTOPLAY_MODS_MASK, classic, &engine) {
            data.pp = pp.pp;
            data.pp_max = pp.pp_max;
            data.pp_events = pp.events;
            data.stars = pp.stars;
            data.pp_breakdown = Some((pp.breakdown, pp.breakdown_max));
            data.strain_aim_pts = pp.strain_aim_pts;
            data.strain_speed_pts = pp.strain_speed_pts;
            data.strain_reading_pts = pp.strain_reading_pts;
        }
    }
    Ok(data)
}

pub fn build(
    mods: Mods,
    classic: bool,
    map_colours: Vec<[u8; 3]>,
    map_custom_colours: Vec<(String, [u8; 3])>,
    map_meta: MapMeta,
    engine: &Engine,
) -> Result<GameData, String> {
    let engine_objects: &[ProcObject] = engine.objects();

    let combo_colours: Vec<Colour> = if !map_colours.is_empty() {
        map_colours.iter().map(|&c| Colour::from_bytes(c)).collect()
    } else {
        ARGON_COMBO_COLOURS.iter().map(|&c| Colour::from_hex(c)).collect()
    };

    let mut objects: Vec<ObjView> = Vec::with_capacity(engine_objects.len());
    for (i, obj) in engine_objects.iter().enumerate() {
        let stack = obj.stack_offset();
        let pos = [obj.position.x + stack.x, obj.position.y + stack.y];
        let end_pos = [obj.end_position.x + stack.x, obj.end_position.y + stack.y];

        let (kind, slider_points, span_count, duration, nested_raw, spins_required, maximum_bonus_spins) = match &obj.kind {
            ProcKind::Circle => (ObjKind::Circle, Vec::new(), 0, 0.0, None, 0.0, 0),
            ProcKind::Spinner { spins_required, maximum_bonus_spins, .. } => {
                (ObjKind::Spinner, Vec::new(), 0, obj.end_time - obj.start_time, None, *spins_required as f64, *maximum_bonus_spins as i64)
            }
            ProcKind::Slider { path, nested, span_count, duration, .. } => {
                let pts: Vec<[f32; 2]> = path
                    .calculated_path()
                    .iter()
                    .map(|p| [p.x, p.y])
                    .collect();
                (ObjKind::Slider, pts, *span_count, *duration, Some(nested), 0.0, 0)
            }
        };

        let slider_cum = cumulative(&slider_points);
        let slider_len = slider_cum.last().copied().unwrap_or(0.0);
        let (body_points, body_cum) = build_body_path(&slider_points);
        let body_len = if body_points.is_empty() {
            slider_len
        } else {
            body_cum.last().copied().unwrap_or(0.0)
        };

        let mut nested: Vec<NestedView> = Vec::new();
        if let Some(nl) = nested_raw {
            for n in nl {
                let position = match &obj.kind {
                    ProcKind::Slider { path, .. } => {
                        let p = path.position_at(n.path_progress.clamp(0.0, 1.0));
                        [pos[0] + p.x, pos[1] + p.y]
                    }
                    _ => pos,
                };
                nested.push(NestedView {
                    kind: n.kind,
                    time: n.time,
                    position,
                    span_index: n.span_index,
                    path_progress: n.path_progress,
                    judged: None,
                });
            }
        }

        objects.push(ObjView {
            index: i,
            kind,
            start_time: obj.start_time,
            end_time: obj.end_time,
            position: pos,
            end_position: end_pos,
            radius: obj.radius,
            scale: obj.scale,
            preempt: obj.time_preempt,
            fade_in: 400.0 * (obj.time_preempt / 450.0).min(1.0),
            new_combo: obj.new_combo,
            colour: if !map_colours.is_empty() {
                // Beatmap [Colours] (LegacyBeatmapSkin.GetComboColour):
                // indexed by ComboIndexWithOffsets % len - no "-1".
                Colour::from_bytes(
                    map_colours[(obj.combo_index_with_offsets as usize) % map_colours.len()],
                )
            } else {
                // Argon skin custom colours (ArgonSkin.getComboColour):
                // indexed by ComboIndex % len (without beatmap combo offsets).
                Colour::from_hex(
                    ARGON_COMBO_COLOURS[(obj.combo_index as usize) % ARGON_COMBO_COLOURS.len()],
                )
            },
            number: obj.index_in_current_combo + 1,
            combo_index: obj.combo_index,
            combo_colour_index: obj.combo_index_with_offsets,
            slider_points,
            slider_cum,
            slider_len,
            body_points,
            body_cum,
            body_len,
            slider_distance: match &obj.kind {
                ProcKind::Slider { path, .. } => path.distance(),
                _ => 0.0,
            },
            span_count,
            duration,
            nested,
            spins_required,
            maximum_bonus_spins,
            head_judged: None,
            body_judged: None,
            shake_times: Vec::new(),
            follow_events: Vec::new(),
            tracking_events: Vec::new(),
        });
    }

    // Note-lock shakes: rejected presses shake their target hit object.
    // A slider-head press shakes two containers (`DrawableSliderHead.Shake`
    // calls both its own and `DrawableSlider.Shake`), but both start at the
    // same time, so one list drives both offsets.
    for shake in &engine.shakes {
        if let Some(obj) = objects.get_mut(shake.object_index) {
            obj.shake_times.push(shake.time);
        }
    }
    for obj in &mut objects {
        obj.shake_times.sort_by(|a, b| a.total_cmp(b));
    }

    // Full score state timeline.
    // Match `osu_replay_judge::engine::Engine::stable_slider_breaks`: on a
    // non-missed slider (`result != Miss`), each contiguous run of
    // `LargeTickMiss` events counts once (`slider_break_times` records both
    // classic & lazer break runs for progress overlay markers; `running_sb`
    // stays classic-only for `SbCounterMode::Auto`). Re-catching any nested
    // hit closes the run so a later `LargeTickMiss` on the same slider counts
    // as a separate SB.
    let slider_missed_body: std::collections::HashSet<usize> = engine
        .timeline
        .iter()
        .filter(|e| e.label == "slider" && e.result == HitResult::Miss)
        .map(|e| e.object_index)
        .collect();
    let mut sb_in_run: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut full_miss_times: Vec<f64> = Vec::new();
    let mut slider_break_times: Vec<f64> = Vec::new();
    let mut running_sb = 0u32;
    let mut running_counts = [0u32; 4];
    let score_events: Vec<ScoreEvent> = engine
        .timeline
        .iter()
        .map(|e| {
            match e.result {
                HitResult::Great | HitResult::Perfect => running_counts[0] += 1,
                HitResult::Ok => running_counts[1] += 1,
                HitResult::Meh => running_counts[2] += 1,
                HitResult::Miss => {
                    running_counts[3] += 1;
                    full_miss_times.push(e.time);
                }
                HitResult::LargeTickMiss if !slider_missed_body.contains(&e.object_index) => {
                    if sb_in_run.insert(e.object_index) {
                        slider_break_times.push(e.time);
                        if classic {
                            running_sb += 1;
                        }
                    }
                }
                HitResult::LargeTickHit | HitResult::SmallTickHit | HitResult::SliderTailHit
                    if !slider_missed_body.contains(&e.object_index) =>
                {
                    sb_in_run.remove(&e.object_index);
                }
                _ => {}
            }
            ScoreEvent {
                time: e.time,
                combo: e.combo,
                score: e.score,
                classic_score: e.classic_score,
                accuracy: e.accuracy,
                counts: running_counts,
                slider_breaks: running_sb,
            }
        })
        .collect();
    full_miss_times.sort_by(|a, b| a.total_cmp(b));
    slider_break_times.sort_by(|a, b| a.total_cmp(b));

    // The timeline is in judgement APPLICATION order, and a hit applied
    // late (a slow slider tail judged after the next object's miss) keeps
    // its earlier object time - HUD timelines scan these with break /
    // partition_point, which assume monotonic time. Clamp each event to
    // run at or after its predecessor so causal order and time order
    // agree.
    let mut last = f64::NEG_INFINITY;
    let mut score_events = score_events;
    for e in &mut score_events {
        e.time = e.time.max(last);
        last = e.time;
    }

    // UR-relevant hits with cumulative Welford statistics - exactly the
    // event set `ScoreProcessor.unstable_rate` counts (has_windows && hit).
    let mut ur_events: Vec<UrEvent> = Vec::new();
    {
        let mut count = 0u64;
        let mut mean = 0.0f64;
        let mut sum_of_squares = 0.0f64;
        for e in &engine.score.hit_events {
            if !e.has_windows || !osu_replay_judge::score::hit_result_ext::is_hit(e.result) {
                continue;
            }
            count += 1;
            let v = e.time_offset / e.gameplay_rate;
            let next_mean = mean + (v - mean) / count as f64;
            sum_of_squares += (v - mean) * (v - next_mean);
            mean = next_mean;
            ur_events.push(UrEvent {
                time: e.raw_time,
                offset: v,
                result: e.result,
                ur: 10.0 * (sum_of_squares / count as f64).sqrt(),
                mean,
            });
        }
    }
    let w = engine.windows();
    let hit_windows = (w.great, w.ok, w.meh);

    // Same monotonic-time clamp for the UR bar's binary search.
    let mut last_ur = f64::NEG_INFINITY;
    for e in &mut ur_events {
        e.time = e.time.max(last_ur);
        last_ur = e.time;
    }

    // Timeline -> per-object judgement states + display events.
    let mut events: Vec<EventView> = Vec::new();
    let mut miss_times: Vec<f64> = Vec::new();
    let mut hit_times: Vec<f64> = Vec::new();
    let mut spinner_ticks: Vec<(usize, f64, bool)> = Vec::new();
    let mut spinner_max_ticks: Vec<(usize, f64)> = Vec::new();
    for entry in &engine.timeline {
        if matches!(entry.result, HitResult::Miss | HitResult::LargeTickMiss | HitResult::SmallTickMiss) {
            miss_times.push(entry.time);
        }
        if osu_replay_judge::score::hit_result_ext::is_hit(entry.result) && entry.result != HitResult::IgnoreHit {
            hit_times.push(entry.time);
        }
        let obj = &mut objects[entry.object_index];
        let label = entry.label.as_str();

        let nested_idx: Option<usize> = if let Some(rest) = label.strip_prefix("tick") {
            rest.parse::<usize>().ok()
        } else if let Some(rest) = label.strip_prefix("repeat") {
            rest.parse::<usize>().ok()
        } else {
            None
        };

        match label {
            "circle" => obj.body_judged = Some((entry.time, entry.result)),
            "head" => obj.head_judged = Some((entry.time, entry.result)),
            "slider" | "spinner" => obj.body_judged = Some((entry.time, entry.result)),
            "tail" => {
                if let Some(n) = obj.nested.iter_mut().find(|n| n.kind == NestedKind::Tail) {
                    n.judged = Some((entry.time, entry.result));
                }
            }
            "stick" => {
                if osu_replay_judge::score::hit_result_ext::is_hit(entry.result) {
                    spinner_ticks.push((entry.object_index, entry.time, entry.result == HitResult::LargeBonus));
                }
            }
            "smax" => {
                spinner_max_ticks.push((entry.object_index, entry.time));
            }
            _ => {}
        }

        if let Some(ni) = nested_idx {
            if let Some(n) = obj.nested.get_mut(ni) {
                n.judged = Some((entry.time, entry.result));
            }
        }

        // Decide display. Note nested labels from `osu-replay-judge` are
        // `"tick{i}"` / `"repeat{i}"` (not bare `"tick"` / `"repeat"`), and
        // non-classic slider tails emit `"tail"` with `IgnoreMiss` on miss.
        let is_nested_tick_or_repeat = nested_idx.is_some();
        let position = if is_nested_tick_or_repeat {
            obj.nested
                .get(nested_idx.unwrap())
                .map(|n| n.position)
                .unwrap_or(obj.position)
        } else {
            match label {
                "circle" | "head" | "spinner" => obj.position,
                "slider" | "tail" => obj.end_position,
                _ => obj.position,
            }
        };

        let (display, scale) = if is_nested_tick_or_repeat {
            if entry.result == HitResult::LargeTickMiss {
                (JudgementDisplay::TickMiss, obj.scale)
            } else if entry.result == HitResult::LargeTickHit {
                (JudgementDisplay::TickHit, obj.scale)
            } else {
                (JudgementDisplay::None, obj.scale)
            }
        } else {
            match label {
                "circle" | "spinner" => (JudgementDisplay::Text, obj.scale),
                "head" => {
                    if classic {
                        // Classic slider heads are LargeTickHit/Miss.
                        if entry.result == HitResult::LargeTickMiss {
                            (JudgementDisplay::TickMiss, obj.scale)
                        } else if entry.result == HitResult::LargeTickHit {
                            (JudgementDisplay::TickHit, obj.scale)
                        } else {
                            (JudgementDisplay::None, obj.scale)
                        }
                    } else {
                        (JudgementDisplay::Text, obj.scale)
                    }
                }
                "slider" => {
                    // `DrawableSlider.DisplayResult => HitObject.ClassicSliderBehaviour`
                    // (`DrawableSlider.cs:58`, `OsuPlayfield.cs:194`): in lazer mode the
                    // slider container never displays a judgement; tail misses are already
                    // displayed by the nested `"tail"` (`DrawableSliderTail`) entry.
                    if classic {
                        (JudgementDisplay::Text, obj.scale)
                    } else {
                        (JudgementDisplay::None, obj.scale)
                    }
                }
                "tail" => {
                    if !classic && entry.result == HitResult::IgnoreMiss {
                        (JudgementDisplay::TickMiss, obj.scale)
                    } else if !classic && entry.result == HitResult::SliderTailHit {
                        (JudgementDisplay::TickHit, obj.scale)
                    } else {
                        (JudgementDisplay::None, obj.scale)
                    }
                }
                _ => (JudgementDisplay::None, obj.scale),
            }
        };

        if display != JudgementDisplay::None {
            events.push(EventView {
                time: entry.time,
                position,
                result: entry.result,
                display,
                scale,
                combo: entry.combo,
                score: entry.score,
                classic_score: entry.classic_score,
                accuracy: entry.accuracy,
            });
        }
    }
    miss_times.sort_by(|a, b| a.total_cmp(b));
    hit_times.sort_by(|a, b| a.total_cmp(b));

    // Pre-build each slider's sorted `FollowCircle` event timeline once at load
    // (`FollowCircle.cs`: `Tracking` transitions clamped to `StartTime` +
    // nested `Tick`/`Repeat`/`Tail` judgements).
    for obj in &mut objects {
        if obj.kind != ObjKind::Slider {
            continue;
        }
        let tr = engine.slider_tracking_events(obj.index);
        obj.tracking_events = tr.to_vec();
        let mut tagged: Vec<(f64, f64, u8, usize, FollowEventKind)> =
            Vec::with_capacity(tr.len() + obj.nested.len());
        let mut seq = 0usize;
        for &(tr_t, tracking) in tr {
            let kind = if tracking { FollowEventKind::Press } else { FollowEventKind::Release };
            tagged.push((tr_t.max(obj.start_time), tr_t, 0, seq, kind));
            seq += 1;
        }
        for n in &obj.nested {
            let Some((jt, r)) = n.judged else { continue };
            let is_hit = osu_replay_judge::score::hit_result_ext::is_hit(r);
            // Nested `SliderTick` / `SliderRepeat` / `SliderTailCircle` all use
            // `HitWindows.Empty`, so `HitStateUpdateTime == min(rawTime, n.time)`.
            let hit_t = n.time.min(jt);
            match n.kind {
                NestedKind::Tick | NestedKind::Repeat => {
                    if is_hit {
                        tagged.push((hit_t, hit_t, 1, seq, FollowEventKind::Tick));
                    } else {
                        tagged.push((hit_t, hit_t, 2, seq, FollowEventKind::Break));
                    }
                    seq += 1;
                }
                NestedKind::Tail => {
                    if is_hit {
                        // `DrawableSlider.HitStateUpdateTime` is `obj.end_time` (`HitWindows.Empty`).
                        tagged.push((obj.end_time, obj.end_time, 3, seq, FollowEventKind::End));
                    } else {
                        tagged.push((hit_t, hit_t, 2, seq, FollowEventKind::Break));
                    }
                    seq += 1;
                }
                NestedKind::Head => {}
            }
        }
        tagged.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)));
        obj.follow_events = tagged
            .into_iter()
            .map(|(time, raw_time, _, _, kind)| FollowEvent { time, raw_time, kind })
            .collect();
    }

    // Health: the judge engine's `HealthProcessor` pass (drain rate solved
    // off the perfect-play simulation, per-judgement HP curve with the
    // combo-end bonus and break no-drain periods).
    let health = engine.health.clone();

    // Key overlay timeline fallback from visual snapshots when `build` is
    // invoked directly; `load_with_pp` / `load_autoplay_content` overwrite
    // from raw replay frames via `build_key_transitions`.
    let (key_transitions, _snapshot_key_events) = build_key_transitions_from_snapshots(&engine.snapshots);

    let hd_first_object = objects
        .iter()
        .find(|o| o.kind != ObjKind::Spinner)
        .map(|o| o.index)
        .unwrap_or(0);

    // Circle hit events for the results statistics (lazer `HitEvent` for
    // `HitCircle`s incl. slider heads — `HitObject is HitCircle &&
    // !(SliderTailCircle)` — hits AND misses). The hit position is lazer's
    // `HitReceptor.ClosestPressPosition`: the press closest to the object
    // centre among all presses from spawn to judgement, recorded with the
    // replay frame's exact cursor; entries without a press are skipped
    // (lazer `Position == null`). Misses feed only the heatmap (their
    // `MissPoint` x-marks); the timing graph / UR keep hits only.
    let presses = &engine.presses;
    let mut results_hit_events: Vec<ResultsHitEvent> = Vec::new();
    {
        // `ScoreProcessor`'s `LastHitObject` chain: the previously judged
        // object of ANY kind, advanced on every judgement (misses and
        // nested slider results included). Its `StackedEndPosition` is the
        // heatmap's movement start: circles/heads/spinners at their
        // centre, the slider body and tail at the slider end, ticks and
        // repeats at their path position (labels carry the nested index).
        let judged_end = |obj: &ObjView, label: &str| -> [f32; 2] {
            match label {
                "tail" | "slider" => obj.end_position,
                l if l.starts_with("tick") || l.starts_with("repeat") => {
                    let digits = l.find(|c: char| c.is_ascii_digit()).unwrap_or(l.len());
                    let idx = l[digits..].parse::<usize>().unwrap_or(0);
                    obj.nested.get(idx).map(|n| n.position).unwrap_or(obj.position)
                }
                _ => obj.position,
            }
        };
        let mut last_end: Option<[f32; 2]> = None;
        for entry in &engine.timeline {
            let obj = &objects[entry.object_index];
            let this_end = judged_end(obj, &entry.label);
            let is_circle = matches!(entry.label.as_str(), "circle" | "head");
            if is_circle {
                // Press window = the receptor's lifetime (spawn ..=
                // judgement, +2ms slop), any button. Classic-mode heads
                // judge as `LargeTickHit`/`LargeTickMiss`; the heatmap has
                // no result filter in lazer, so any result with a press
                // lands a point (in-circle green / outside red x).
                let t0 = obj.start_time - obj.preempt;
                let cursor = presses
                    .iter()
                    .filter(|(t, _)| *t >= t0 && *t <= entry.time + 2.0)
                    .map(|(_, p)| ((p.x - obj.position[0]).hypot(p.y - obj.position[1]), [p.x, p.y]))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, p)| p);
                if let Some(cursor) = cursor {
                    results_hit_events.push(ResultsHitEvent {
                        time: entry.time,
                        offset: entry.time_offset,
                        result: entry.result,
                        pos: obj.position,
                        last_pos: last_end,
                        cursor,
                        radius: obj.radius,
                    });
                }
            }
            last_end = Some(this_end);
        }
    }

    let mut data = GameData {
        score_events,
        ur_events,
        hit_windows,
        objects,
        events,
        snapshots: with_lead_in(engine.snapshots.clone(), mods.rate),
        combo_colours,
        has_beatmap_colours: !map_colours.is_empty(),
        custom_colours: map_custom_colours.clone(),
        beatmap_custom_colours: map_custom_colours,
        breaks: Vec::new(),
        rate: mods.rate,
        nightcore: mods.nightcore,
        classic,
        health,
        spinner_ticks,
        spinner_max_ticks,
        key_events: Vec::new(),
        key_transitions,
        cursor_actions: build_cursor_actions_from_snapshots(&engine.snapshots),
        blocked_presses: engine.blocked_presses.clone(),
        cursor_frames: engine
            .snapshots
            .iter()
            .map(|s| (s.time, s.cursor.x, s.cursor.y))
            .collect(),
        smoke_strokes: Vec::new(),
        player: String::new(),
        played_at_ticks: None,
        final_score: engine.score.total_score(),
        final_classic_score: engine.score.classic_display_score(),
        final_max_combo: engine.score.highest_combo,
        final_accuracy: engine.display_accuracy(),
        final_statistics: engine.score.statistics.clone(),
        final_maximum_statistics: engine.score.maximum_statistics.clone(),
        // `ScoreInfo.GetMaximumAchievableCombo`: the sum of the maximum
        // statistics over the combo-affecting results. Clamped to the
        // achieved combo (the invariant lazer maintains by construction —
        // the judge's autoplay simulation can disagree with its own
        // playthrough by a few nested judgements).
        max_combo_achievable: (engine
            .score
            .maximum_statistics
            .iter()
            .filter(|(r, _)| {
                matches!(
                    r,
                    HitResult::Miss
                        | HitResult::Meh
                        | HitResult::Ok
                        | HitResult::Good
                        | HitResult::Great
                        | HitResult::Perfect
                        | HitResult::LargeTickHit
                        | HitResult::LargeTickMiss
                        | HitResult::SliderTailHit
                )
            })
            .map(|&(_, c)| c)
            .sum::<i32>())
        .max(engine.score.highest_combo),
        mods: mods.clone(),
        map_meta,
        map_base_difficulty: beatmap::Difficulty::default(),
        map_difficulty: beatmap::Difficulty::default(),
        map_audio: None,
        map_background: None,
        letterbox_in_breaks: false,
        sample_data: Default::default(),
        stars: f64::NAN,
        pp: f64::NAN,
        pp_max: f64::NAN,
        pp_breakdown: None,
        strain_aim_pts: Vec::new(),
        strain_speed_pts: Vec::new(),
        strain_reading_pts: Vec::new(),
        results_hit_events,
        pp_events: Vec::new(),
        miss_times,
        full_miss_times,
        slider_break_times,
        hit_times,
        hidden: mods.hidden,
        hd_first_object,
        traceable: false,
        lazer_mods: LazerMods::default(),
        flashlight: mods.flashlight,
        timing_points: Vec::new(),
        kiai_points: Vec::new(),
        kiai_ranges: engine.kiai_ranges().to_vec(),
        preview_time: None,
    };
    recompute_key_events(&mut data);
    Ok(data)
}

/// Build the exact per-key press/release timeline (`[Left/Z, Right/X, Smoke/C]`)
/// and cumulative `key_events` from raw replay frames (`FramedReplayInputHandler`
/// stable time ordering + `ReplayState` diff).
pub fn build_key_transitions(
    frames: &[replay::ReplayFrame],
) -> ([Vec<KeyTransition>; 3], Vec<KeyCountEvent>) {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| frames[a].time.total_cmp(&frames[b].time));

    let mut transitions: [Vec<KeyTransition>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut key_events: Vec<KeyCountEvent> = Vec::new();
    let mut counts = [0u32; 3];
    let mut prev = [false; 3];

    for idx in order {
        let f = &frames[idx];
        let cur = [f.left, f.right, f.smoke];
        let pos = [f.position.0, f.position.1];
        let mut changed = false;
        for k in 0..3 {
            if cur[k] != prev[k] {
                changed = true;
                transitions[k].push(KeyTransition {
                    time: f.time,
                    pressed: cur[k],
                    position: pos,
                });
                if cur[k] {
                    counts[k] += 1;
                }
            }
        }
        if changed {
            key_events.push(KeyCountEvent { time: f.time, counts });
            prev = cur;
        }
    }
    (transitions, key_events)
}

fn sample_cursor_from_override(frames: &[(f64, f32, f32)], t: f64) -> Option<(f32, f32)> {
    let first = *frames.first()?;
    if t <= first.0 {
        return Some((first.1, first.2));
    }
    let last = *frames.last()?;
    if t >= last.0 {
        return Some((last.1, last.2));
    }
    let hi = frames.partition_point(|&(ft, _, _)| ft <= t);
    if hi == 0 {
        return Some((first.1, first.2));
    }
    if hi >= frames.len() {
        return Some((last.1, last.2));
    }
    let a = frames[hi - 1];
    let b = frames[hi];
    let span = b.0 - a.0;
    if span <= 0.0 || t <= a.0 {
        return Some((a.1, a.2));
    }
    let f = ((t - a.0) / span).clamp(0.0, 1.0) as f32;
    Some((a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f))
}

/// Extract continuous `OsuAction.Smoke` holds (`press -> release`) from raw
/// replay frames in playfield coordinates (`512x384`).
///
/// When `cursor_override` is `Some` (Autopilot replays where the cursor path is
/// synthesized while Smoke still comes from raw replay frames), positions are
/// sampled from `cursor_override` and intermediate override samples while Smoke
/// is held are included so the smoke trail follows the cursor trajectory.
pub fn build_smoke_strokes(
    frames: &[replay::ReplayFrame],
    cursor_override: Option<&[(f64, f32, f32)]>,
) -> Vec<SmokeStroke> {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| frames[a].time.total_cmp(&frames[b].time));

    let mut out: Vec<SmokeStroke> = Vec::new();
    let mut active: Option<SmokeStroke> = None;
    let mut prev_smoke = false;
    let mut prev_time = f64::NEG_INFINITY;
    let mut override_idx = 0usize;

    let advance_override_past = |idx: &mut usize, min_t: f64| {
        if let Some(cf) = cursor_override {
            while *idx < cf.len() && cf[*idx].0 <= min_t {
                *idx += 1;
            }
        }
    };

    for idx in order {
        let f = &frames[idx];
        let pos = cursor_override
            .and_then(|cf| sample_cursor_from_override(cf, f.time))
            .unwrap_or(f.position);

        if !prev_smoke && f.smoke {
            advance_override_past(&mut override_idx, f.time);
            active = Some(SmokeStroke {
                start_time: f.time,
                end_time: None,
                samples: vec![(f.time, pos.0, pos.1)],
            });
        } else if prev_smoke && f.smoke {
            if let Some(s) = active.as_mut() {
                if let Some(cf) = cursor_override {
                    advance_override_past(&mut override_idx, prev_time);
                    while override_idx < cf.len() && cf[override_idx].0 < f.time {
                        s.samples.push(cf[override_idx]);
                        override_idx += 1;
                    }
                }
                s.samples.push((f.time, pos.0, pos.1));
            }
        } else if prev_smoke && !f.smoke {
            if let Some(mut s) = active.take() {
                if let Some(cf) = cursor_override {
                    advance_override_past(&mut override_idx, prev_time);
                    while override_idx < cf.len() && cf[override_idx].0 < f.time {
                        s.samples.push(cf[override_idx]);
                        override_idx += 1;
                    }
                }
                s.samples.push((f.time, pos.0, pos.1));
                s.end_time = Some(f.time);
                out.push(s);
            }
        }
        prev_smoke = f.smoke;
        prev_time = f.time;
    }

    if let Some(mut s) = active {
        if let Some(cf) = cursor_override {
            advance_override_past(&mut override_idx, prev_time);
            while override_idx < cf.len() {
                s.samples.push(cf[override_idx]);
                override_idx += 1;
            }
        }
        out.push(s);
    }

    out
}

/// osu!lazer `InputCountController.IsCounting` (`Player.cs:547` +
/// `BreakTracker.cs` + `PeriodTracker.cs:54` + `DrawableOsuRuleset.cs:87`).
///
/// Key presses before gameplay starts, during effective breaks
/// (`duration >= 650ms`, `[start, end - 325.0]`), or after map completion
/// (`t > completed_at`) still animate the key counter and cursor ripples, but do
/// NOT increment `ActivationCount`.
pub fn is_key_counting_at(
    breaks: &[(f64, f64)],
    gameplay_start: f64,
    completed_at: Option<f64>,
    t: f64,
) -> bool {
    const MIN_BREAK: f64 = 650.0;
    const BREAK_FADE: f64 = 325.0;
    if t < gameplay_start {
        return false;
    }
    if completed_at.is_some_and(|c| t > c) {
        return false;
    }
    for &(start, end) in breaks {
        if end - start >= MIN_BREAK && t >= start && t <= end - BREAK_FADE {
            return false;
        }
    }
    true
}

/// Build cumulative `key_events` from `key_transitions` respecting osu!lazer's
/// `InputCountController.IsCounting` (`Player.cs:547`).
pub fn build_key_events_with_breaks(
    transitions: &[Vec<KeyTransition>; 3],
    breaks: &[(f64, f64)],
    gameplay_start: f64,
    completed_at: Option<f64>,
) -> Vec<KeyCountEvent> {
    let mut presses: Vec<(f64, usize)> = Vec::new();
    for (k, tr) in transitions.iter().enumerate() {
        for ev in tr {
            if ev.pressed && is_key_counting_at(breaks, gameplay_start, completed_at, ev.time) {
                presses.push((ev.time, k));
            }
        }
    }
    presses.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut key_events: Vec<KeyCountEvent> = Vec::with_capacity(presses.len());
    let mut counts = [0u32; 3];
    for (time, k) in presses {
        counts[k] += 1;
        if let Some(last) = key_events.last_mut()
            && last.time == time
        {
            last.counts = counts;
        } else {
            key_events.push(KeyCountEvent { time, counts });
        }
    }
    key_events
}

fn recompute_key_events(data: &mut GameData) {
    let gameplay_start = data
        .objects
        .first()
        .map(|o| o.start_time - o.preempt.max(2000.0))
        .unwrap_or(0.0);
    let completed_at = (!data.objects.is_empty()
        && data.objects.iter().all(|o| o.body_judged.is_some()))
    .then(|| {
        data.objects
            .iter()
            .filter_map(|o| o.body_judged.map(|(bt, _)| bt))
            .reduce(f64::max)
    })
    .flatten();
    data.key_events =
        build_key_events_with_breaks(&data.key_transitions, &data.breaks, gameplay_start, completed_at);
}

/// Snapshot-derived fallback for [`build`] when raw replay frames are absent.
fn build_key_transitions_from_snapshots(
    snaps: &[FrameSnap],
) -> ([Vec<KeyTransition>; 3], Vec<KeyCountEvent>) {
    let mut transitions: [Vec<KeyTransition>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut key_events: Vec<KeyCountEvent> = Vec::new();
    let mut counts = [0u32; 3];
    let mut prev = [false; 3];

    for s in snaps {
        let cur = [s.left, s.right, s.smoke];
        let pos = [s.cursor.x, s.cursor.y];
        let mut changed = false;
        for k in 0..3 {
            if cur[k] != prev[k] {
                changed = true;
                transitions[k].push(KeyTransition {
                    time: s.time,
                    pressed: cur[k],
                    position: pos,
                });
                if cur[k] {
                    counts[k] += 1;
                }
            }
        }
        if changed {
            key_events.push(KeyCountEvent { time: s.time, counts });
            prev = cur;
        }
    }
    (transitions, key_events)
}

/// Build the exact `OsuCursorContainer` press/release timeline from raw replay
/// frames (`FramedReplayInputHandler` time order, `ReplayState` diff,
/// `RulesetInputManager` release-before-press, `OsuCursorContainer` `downCount`).
pub fn build_cursor_actions(frames: &[replay::ReplayFrame]) -> Vec<CursorActionEvent> {
    build_cursor_actions_with_blocked(frames, &[])
}

/// Like [`build_cursor_actions`], but excludes `InputBlockingMod` (`AL`/`SG`)
/// blocked presses so `OsuCursorContainer.OnPressed` does not expand on them
/// (while keeping `Contract` suppressed when `downCount` was already 0).
pub fn build_cursor_actions_with_blocked(
    frames: &[replay::ReplayFrame],
    blocked: &[(f64, osu_replay_judge::engine::Action)],
) -> Vec<CursorActionEvent> {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| frames[a].time.total_cmp(&frames[b].time));

    let mut consumed = if blocked.is_empty() {
        Vec::new()
    } else {
        vec![false; blocked.len()]
    };
    let mut bi = 0usize;
    let mut take_blocked = |time: f64, action: osu_replay_judge::engine::Action| -> bool {
        while bi < blocked.len() && (blocked[bi].0 < time || consumed[bi]) {
            bi += 1;
        }
        let mut j = bi;
        while j < blocked.len() && blocked[j].0 == time {
            if !consumed[j] && blocked[j].1 == action {
                consumed[j] = true;
                return true;
            }
            j += 1;
        }
        false
    };

    let mut out = Vec::new();
    let mut prev_left = false;
    let mut prev_right = false;
    let mut down_count: i32 = 0;

    for idx in order {
        let f = &frames[idx];
        let rel_left = prev_left && !f.left;
        let rel_right = prev_right && !f.right;
        let prs_left = f.left && !prev_left;
        let prs_right = f.right && !prev_right;
        prev_left = f.left;
        prev_right = f.right;

        let acc_left = prs_left && !take_blocked(f.time, osu_replay_judge::engine::Action::Left);
        let acc_right = prs_right && !take_blocked(f.time, osu_replay_judge::engine::Action::Right);

        let rel_n = (rel_left as i32) + (rel_right as i32);
        let acc_prs_n = (acc_left as i32) + (acc_right as i32);
        let prev_down = down_count;

        if rel_n > 0 {
            down_count = (down_count - rel_n).max(0);
            if prev_down > 0 && down_count == 0 && acc_prs_n == 0 {
                out.push(CursorActionEvent {
                    time: f.time,
                    kind: CursorActionKind::Contract,
                });
            }
        }
        if acc_prs_n > 0 {
            down_count += acc_prs_n;
            out.push(CursorActionEvent {
                time: f.time,
                kind: CursorActionKind::Expand,
            });
        }
    }
    out
}

/// Snapshot-derived fallback used only when callers invoke [`build`] directly
/// without raw replay frames; [`load_with_pp`] and [`load_autoplay_content`]
/// overwrite `cursor_actions` via [`build_cursor_actions`].
fn build_cursor_actions_from_snapshots(snaps: &[FrameSnap]) -> Vec<CursorActionEvent> {
    let mut out = Vec::new();
    let mut prev_left = false;
    let mut prev_right = false;
    let mut down_count: i32 = 0;

    for s in snaps {
        let rel_left = prev_left && !s.left;
        let rel_right = prev_right && !s.right;
        let prs_left = s.left && !prev_left;
        let prs_right = s.right && !prev_right;
        prev_left = s.left;
        prev_right = s.right;

        let rel_n = (rel_left as i32) + (rel_right as i32);
        let prs_n = (prs_left as i32) + (prs_right as i32);

        if rel_n > 0 {
            down_count = (down_count - rel_n).max(0);
            if down_count == 0 && prs_n == 0 {
                out.push(CursorActionEvent {
                    time: s.time,
                    kind: CursorActionKind::Contract,
                });
            }
        }
        if prs_n > 0 {
            down_count += prs_n;
            out.push(CursorActionEvent {
                time: s.time,
                kind: CursorActionKind::Expand,
            });
        }
    }
    out
}

/// Exact time-ordered cursor trajectory `(time, x, y)` from raw replay frames
/// (`OsuFramedReplayInputHandler` source). Consecutive frames sharing the exact
/// same timestamp collapse to the latest position so exact-time lookups match
/// replay playback.
pub fn build_cursor_frames(frames: &[replay::ReplayFrame]) -> Vec<(f64, f32, f32)> {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| frames[a].time.total_cmp(&frames[b].time));
    let mut out: Vec<(f64, f32, f32)> = Vec::with_capacity(order.len());
    for idx in order {
        let f = &frames[idx];
        if let Some(last) = out.last_mut()
            && last.0 == f.time
        {
            last.1 = f.position.0;
            last.2 = f.position.1;
        } else {
            out.push((f.time, f.position.0, f.position.1));
        }
    }
    out
}

/// Interpolate raw replay cursor position at arbitrary beatmap time `t`
/// (`OsuFramedReplayInputHandler.CollectReplayInputs`).
pub fn cursor_at(game: &GameData, t: f64) -> osu_parse::vec2::Vec2 {
    let frames = &game.cursor_frames;
    let Some(&first) = frames.first() else {
        return osu_parse::vec2::Vec2::new(256.0, 192.0);
    };
    if t <= first.0 {
        return osu_parse::vec2::Vec2::new(first.1, first.2);
    }
    let last = frames[frames.len() - 1];
    if t >= last.0 {
        return osu_parse::vec2::Vec2::new(last.1, last.2);
    }
    let hi = frames.partition_point(|&(ft, _, _)| ft <= t);
    if hi == 0 {
        return osu_parse::vec2::Vec2::new(first.1, first.2);
    }
    if hi >= frames.len() {
        return osu_parse::vec2::Vec2::new(last.1, last.2);
    }
    let a = frames[hi - 1];
    let b = frames[hi];
    let span = b.0 - a.0;
    if span <= 0.0 || t <= a.0 {
        return osu_parse::vec2::Vec2::new(a.1, a.2);
    }
    let f = ((t - a.0) / span).clamp(0.0, 1.0) as f32;
    osu_parse::vec2::Vec2::new(a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f)
}

/// Synthesizes a snapshot at an arbitrary time: cursor linearly interpolated
/// from raw replay frames (`cursor_frames`, falling back to `snapshots` when
/// empty), spinner rotation/SPM linearly interpolated across surrounding
/// snapshots, and remaining per-frame flags from the last snapshot at or
/// before `t`.
pub fn snapshot_at(game: &GameData, t: f64) -> FrameSnap {
    let snaps = &game.snapshots;
    assert!(!snaps.is_empty(), "no snapshots");

    // Rightmost snapshot with time <= t.
    let mut lo = 0usize;
    let mut hi = snaps.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if snaps[mid].time <= t {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let idx = lo.saturating_sub(1);

    let mut snap = snaps[idx].clone();
    let has_raw_cursor = !game.cursor_frames.is_empty();
    if let Some(next) = snaps.get(idx + 1) {
        let span = next.time - snap.time;
        if span > 0.0 && t > snap.time {
            let f = ((t - snap.time) / span).clamp(0.0, 1.0) as f32;
            if !has_raw_cursor {
                snap.cursor.x += (next.cursor.x - snap.cursor.x) * f;
                snap.cursor.y += (next.cursor.y - snap.cursor.y) * f;
            }
            for sp in &mut snap.spinners {
                if let Some(nsp) = next.spinners.iter().find(|n| n.object_index == sp.object_index) {
                    sp.visual_rotation += (nsp.visual_rotation - sp.visual_rotation) * f;
                    sp.display_rotation += (nsp.display_rotation - sp.display_rotation) * f;
                    sp.total_rotation += (nsp.total_rotation - sp.total_rotation) * f;
                    sp.spm += (nsp.spm - sp.spm) * f;
                }
            }
        }
    }
    if has_raw_cursor {
        snap.cursor = cursor_at(game, t);
    }
    snap.time = t;
    snap
}

/// Key overlay states at time `t`: `[z, x, c]`, from the exact replay-frame
/// transition timeline (strictly alternating `true, false, ...` per key).
pub fn key_state_at(game: &GameData, t: f64) -> [bool; 3] {
    std::array::from_fn(|k| {
        let n = game.key_transitions[k].partition_point(|e| e.time <= t);
        n % 2 == 1
    })
}

/// Cumulative key-tap counts at time `t` (lazer `ActivationCount`), from
/// `key_events` (respecting `InputCountController.IsCounting`).
pub fn key_counts_at(game: &GameData, t: f64) -> [u32; 3] {
    let n = game.key_events.partition_point(|e| e.time <= t);
    if n == 0 {
        [0; 3]
    } else {
        game.key_events[n - 1].counts
    }
}

/// Current combo at beatmap time `t` (latest `score_events` entry at/before `t`).
pub fn combo_at(game: &GameData, t: f64) -> i32 {
    let n = game.score_events.partition_point(|e| e.time <= t);
    if n == 0 { 0 } else { game.score_events[n - 1].combo }
}

/// Precomputed piecewise 500ms `OutQuint` volume envelope for `OsuModMuted`
/// (`ModMuted.cs:79-91`). Each entry is `(start_ms, from_vol, to_vol)`.
pub fn muted_volume_timeline(game: &GameData) -> Vec<(f64, f64, f64)> {
    let lm = &game.lazer_mods;
    if !lm.muted {
        return Vec::new();
    }
    let target_for = |combo: i32| -> f64 {
        let mut dim = if lm.muted_combo_count <= 0 {
            1.0
        } else {
            (combo as f64 / lm.muted_combo_count as f64).clamp(0.0, 1.0)
        };
        if lm.muted_inverse {
            dim = 1.0 - dim;
        }
        (1.0 - dim).clamp(0.0, 1.0)
    };
    let mut cur_combo = 0i32;
    let mut cur_target = target_for(0);
    let mut segs: Vec<(f64, f64, f64)> = vec![(f64::NEG_INFINITY, cur_target, cur_target)];
    for ev in &game.score_events {
        if ev.combo == cur_combo {
            continue;
        }
        let next_target = target_for(ev.combo);
        cur_combo = ev.combo;
        if (next_target - cur_target).abs() < 1e-6 {
            continue;
        }
        let &(t0, from, to) = segs.last().unwrap();
        let cur_val = if t0.is_finite() {
            crate::draw::value_at(ev.time, t0, t0 + 500.0, from, to, crate::draw::Easing::OutQuint)
        } else {
            to
        };
        segs.push((ev.time, cur_val, next_target));
        cur_target = next_target;
    }
    segs
}

/// Evaluate a precomputed [`muted_volume_timeline`] at beatmap time `t`.
pub fn eval_muted_volume(timeline: &[(f64, f64, f64)], t: f64) -> f64 {
    if timeline.is_empty() {
        return 1.0;
    }
    let idx = timeline.partition_point(|e| e.0 <= t).saturating_sub(1);
    let (t0, from, to) = timeline[idx];
    if !t0.is_finite() {
        return to;
    }
    crate::draw::value_at(t, t0, t0 + 500.0, from, to, crate::draw::Easing::OutQuint)
}

/// `OsuModMuted` volume multiplier at beatmap time `t` (`1.0` when MU is off).
pub fn muted_volume_at(game: &GameData, t: f64) -> f64 {
    if !game.lazer_mods.muted {
        return 1.0;
    }
    let tl = muted_volume_timeline(game);
    eval_muted_volume(&tl, t)
}

/// Health at time `t` (judge `HealthProcessor` reconstruction: latest
/// judgement's clamped HP minus the linear drain, skipping break periods).
pub fn health_at(game: &GameData, t: f64) -> f64 {
    osu_replay_judge::health::health_at(&game.health, t)
}

/// Effective gameplay BPM at beatmap time `t` (with DT/HT rate applied).
pub fn bpm_at(game: &GameData, t: f64) -> f64 {
    game.bpm_at(t)
}

/// Cumulative basic judgement counts `[great(300), ok(100), meh(50), miss]`
/// at beatmap time `t` (ms).
pub fn judgement_counts_at(game: &GameData, t: f64) -> [u32; 4] {
    game.judgement_counts_at(t)
}

/// Cumulative classic/stable sliderbreak (`SB`) count at beatmap time `t` (ms).
/// Always `0` for non-classic (lazer) replays.
pub fn slider_breaks_at(game: &GameData, t: f64) -> u32 {
    game.slider_breaks_at(t)
}

/// Re-map object colours through a loaded skin's combo colours
/// (`SkinComboColourLookup`). Default (`force == false`, lazer's
/// "Beatmap skins" player setting on): the beatmap's `[Colours]` win —
/// `LegacyBeatmapSkin` answers the lookup first — and the skin's
/// colours only apply when the beatmap ships none (its
/// `AllowDefaultComboColoursFallback` is false, so the lookup falls
/// through to the user skin). `force == true` is the stable behaviour:
/// the current skin's colours - user legacy custom (or the default
/// stable fallback) or the builtin argon six - always override the
/// beatmap's, like lazer with "Beatmap colours" off (the beatmap skin's
/// colour lookup is skipped, and `ArgonSkin.GetConfig` answers combo
/// colour lookups with no legacy gate).
///
/// Re-entrant: every call re-maps the whole palette from the base one
/// `build()` stored (`combo_colours`: beatmap `[Colours]` or the argon
/// fallback), so hosts can call it again after a skin swap or a flag
/// toggle without the previous mapping sticking.
pub fn apply_skin_combo_colours(game: &mut GameData, skin: &crate::skin::ResolvedSkin, force: bool) {
    use crate::skin::Skin as _;
    // `--skin-colours` is the renderer's "Beatmap colours: off": combo AND
    // custom `[Colours]` (SliderBorder etc.) both fall back to the user skin.
    if force {
        game.custom_colours.clear();
    } else {
        game.custom_colours = game.beatmap_custom_colours.clone();
    }
    let skin_colours = skin
        .get_config(crate::skin::SkinLookup::GlobalColour(
            crate::skin::GlobalSkinColours::ComboColours,
        ))
        .and_then(|v| match v {
            crate::skin::SkinValue::ComboColours(c) => Some(c),
            _ => None,
        })
        .filter(|c| !c.is_empty());
    let (palette, use_offsets) = match skin_colours {
        Some(c) if force || !game.has_beatmap_colours => (c, false),
        _ => (game.combo_colours.clone(), game.has_beatmap_colours),
    };
    if palette.is_empty() {
        return;
    }
    for obj in &mut game.objects {
        let idx = if use_offsets { obj.combo_colour_index } else { obj.combo_index };
        obj.colour = palette[(idx as usize) % palette.len()];
    }
}


#[cfg(test)]
mod ur_check_tests {
    use super::*;

    /// autoplay 会话的 UR 事件表必须非空( HUD 的 UR 条依赖它);
    /// 偏移全 0(SS 自动)但事件本身存在。
    #[test]
    fn ur_events_autoplay() {
        let map = "osu file format v14
                   
[General]
Mode: 0
                   
[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:8
ApproachRate:8
SliderMultiplier:1.8
SliderTickRate:1
                   
[TimingPoints]
500,400,4,2,0,45,1,0
                   
[HitObjects]
                   100,100,1000,1,0,0:0:0:0:0
                   200,100,1200,1,0,0:0:0:0:0
                   256,192,2000,12,0,3500,0:0:0:0:0
";
        let dir = std::env::temp_dir().join(format!("orr_ur_check_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ur.osu");
        std::fs::write(&path, map).unwrap();
        let game = load_autoplay(path.to_str().unwrap(), 0, false, false).unwrap();
        eprintln!("[ur-check] ur_events = {}", game.ur_events.len());
        assert!(!game.ur_events.is_empty(), "autoplay UR 事件表为空 —— HUD UR 条不会绘制");
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod combo_colour_tests {
    use super::*;
    use crate::skin::{load_skin, GlobalSkinColours, Skin, SkinLookup, SkinValue};

    /// 内置 Argon(无用户皮肤)时 force(`--skin-colours` / osu-player
    /// "强制皮肤色")也必须生效:lazer 的 `ArgonSkin.GetConfig` 对 combo
    /// 色无条件应答(自定义六色),"Beatmap colours" 关掉后谱面
    /// `[Colours]` 被跳过、皮肤色赢。回归:`apply_skin_combo_colours`
    /// 曾用 `is_legacy()` 把 Argon 挡掉,且 `ArgonSkin` 漏设
    /// `CustomComboColours`(会答出经典默认四色)。
    #[test]
    fn argon_forced_skin_colours_override_beatmap_colours() {
        let map = "osu file format v14

[General]
Mode: 0

[Colours]
Combo1 : 255,255,255
Combo2 : 1,2,3

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:8
ApproachRate:8
SliderMultiplier:1.8
SliderTickRate:1

[TimingPoints]
500,400,4,2,0,45,1,0

[HitObjects]
100,100,1000,1,0,0:0:0:0:0
200,100,1200,1,0,0:0:0:0:0
";
        let mut game = load_autoplay_content(map, 0, false, false).unwrap();
        assert!(game.has_beatmap_colours, "[Colours] 未被解析,测试前提不成立");

        let skin = load_skin(None).unwrap();
        // 皮肤层:Argon 答出自定义六色,而不是经典默认四色。
        let value = skin
            .get_config(SkinLookup::GlobalColour(GlobalSkinColours::ComboColours))
            .expect("argon skin must answer ComboColours");
        let colours = match value {
            SkinValue::ComboColours(c) => c,
            _ => panic!("expected SkinValue::ComboColours"),
        };
        assert_eq!(colours.len(), 6, "ArgonSkin 须答出六色,得到 {colours:?}");

        // force=false:谱面色赢(lazer "Beatmap colours" 开)。
        let beatmap_colour = game.objects[0].colour;
        apply_skin_combo_colours(&mut game, &skin, false);
        assert_eq!(game.objects[0].colour, beatmap_colour);

        // force=true:Argon 六色覆盖谱面色,且使用不含偏移的 combo_index。
        apply_skin_combo_colours(&mut game, &skin, true);
        let expected = Colour::from_hex(
            ARGON_COMBO_COLOURS[(game.objects[0].combo_index as usize) % ARGON_COMBO_COLOURS.len()],
        );
        assert_eq!(game.objects[0].colour, expected);
        assert_ne!(game.objects[0].colour, beatmap_colour);

        // Toggle back to force=false: beatmap combo & custom colours restore.
        apply_skin_combo_colours(&mut game, &skin, false);
        assert_eq!(game.objects[0].colour, beatmap_colour);
    }

    #[test]
    fn combo_offset_applies_only_to_beatmap_colours_not_skin_or_argon() {
        let make_map = |with_colours: bool| {
            let colours = if with_colours {
                "[Colours]\nCombo1 : 255,0,0\nCombo2 : 0,255,0\nCombo3 : 0,0,255\nCombo4 : 255,255,0\n\n"
            } else {
                ""
            };
            format!(
                "osu file format v14\n\n[General]\nMode: 0\n\n{colours}[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:8\n\n[TimingPoints]\n0,500,4,1,0,100,1,0\n\n[HitObjects]\n100,100,1000,5,0,0:0:0:0:\n200,100,2000,21,0,0:0:0:0:\n"
            )
        };
        let skin = load_skin(None).unwrap();

        // Object 1 has NC + offset=1 (type 21 = 1 | 4 | 16):
        // combo_index = 2 (no offset), combo_colour_index = 3 (with offset).
        let mut with_bm = load_autoplay_content(&make_map(true), 0, false, false).unwrap();
        assert_eq!(with_bm.objects[1].combo_index, 2);
        assert_eq!(with_bm.objects[1].combo_colour_index, 3);
        assert_eq!(with_bm.objects[1].colour, Colour::rgba_bytes(255, 255, 0, 255)); // Combo4 (index 3 % 4)

        // Forced skin colours ignore offset and use combo_index = 2.
        apply_skin_combo_colours(&mut with_bm, &skin, true);
        assert_eq!(with_bm.objects[1].colour, Colour::from_hex(ARGON_COMBO_COLOURS[2]));

        // Toggling back restores beatmap colour using combo_colour_index = 3.
        apply_skin_combo_colours(&mut with_bm, &skin, false);
        assert_eq!(with_bm.objects[1].colour, Colour::rgba_bytes(255, 255, 0, 255));

        // Beatmap without [Colours] uses Argon with combo_index = 2 (no offset).
        let mut without_bm = load_autoplay_content(&make_map(false), 0, false, false).unwrap();
        assert_eq!(without_bm.objects[1].colour, Colour::from_hex(ARGON_COMBO_COLOURS[2]));
        apply_skin_combo_colours(&mut without_bm, &skin, false);
        assert_eq!(without_bm.objects[1].colour, Colour::from_hex(ARGON_COMBO_COLOURS[2]));
    }

    #[test]
    fn scribble_body_path_collapses_to_its_silhouette() {
        // 3000 points oscillating inside 2 px - the XNOR intro slider shape.
        // The body must keep the 2 px silhouette (3 points: 430, 428, 430)
        // instead of tessellating thousands of overlapping capsules.
        let mut pts = Vec::new();
        for i in 0..=3000 {
            pts.push([0.0, if i % 2 == 0 { 430.0 } else { 428.0 }]);
        }

        let (body, cum) = build_body_path(&pts);
        let len = cum.last().copied().unwrap_or(0.0);

        assert!(body.len() <= 4, "body points = {}", body.len());
        assert_eq!(body.len(), cum.len());
        // `cum` holds the *exact* arc length (2 px * 3000 legs) so the body's
        // snake maps onto the same distance axis as the ball; the simplified
        // silhouette itself is only 4 px long, checked through the points.
        assert!((len - 6000.0).abs() < 1.0, "exact len = {len}");
        assert_eq!(cum[0], 0.0);
        assert!(cum.windows(2).all(|w| w[1] >= w[0]));
        let (mut min_y, mut max_y) = (f32::MAX, f32::MIN);
        for p in &body {
            min_y = min_y.min(p[1]);
            max_y = max_y.max(p[1]);
        }
        assert!((max_y - min_y - 2.0).abs() < 0.01);
    }

    #[test]
    fn long_normal_body_path_keeps_subpixel_shape() {
        // A 20k-point sine must simplify, keep both endpoints and stay within
        // 0.3 px of the original polyline.
        let pts: Vec<[f32; 2]> = (0..20_000)
            .map(|i| {
                let x = i as f32 * 0.01;
                [x, (x * 0.05).sin() * 40.0]
            })
            .collect();

        let (body, cum) = build_body_path(&pts);

        assert!(body.len() < pts.len(), "not simplified: {}", body.len());
        assert!(body.len() > 2);
        assert_eq!(body.len(), cum.len());
        assert_eq!(body[0], pts[0]);
        assert_eq!(*body.last().unwrap(), *pts.last().unwrap());

        let mut worst = 0.0f32;
        let mut j = 0usize;
        for p in &pts {
            while j + 2 < body.len() && body[j + 1][0] < p[0] {
                j += 1;
            }
            let a = body[j];
            let b = body[j + 1];
            let ab = [b[0] - a[0], b[1] - a[1]];
            let len2 = ab[0] * ab[0] + ab[1] * ab[1];
            let t = if len2 > 1e-9 {
                (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let q = [a[0] + ab[0] * t, a[1] + ab[1] * t];
            worst = worst.max(dist2(q, *p).sqrt());
        }
        assert!(worst < 0.3, "worst deviation = {worst}");
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    fn slider_view(points: Vec<[f32; 2]>) -> ObjView {
        let slider_cum = cumulative(&points);
        let slider_len = slider_cum.last().copied().unwrap_or(0.0);
        let (body_points, body_cum) = build_body_path(&points);
        let body_len = if body_points.is_empty() {
            slider_len
        } else {
            body_cum.last().copied().unwrap_or(0.0)
        };
        ObjView {
            index: 0,
            kind: ObjKind::Slider,
            start_time: 0.0,
            end_time: 1000.0,
            position: [0.0, 0.0],
            end_position: [0.0, 0.0],
            radius: 36.0,
            scale: 1.0,
            preempt: 450.0,
            fade_in: 400.0,
            new_combo: true,
            colour: Colour::WHITE,
            combo_index: 0,
            combo_colour_index: 0,
            number: 1,
            slider_points: points,
            slider_cum,
            slider_len,
            body_points,
            body_cum,
            body_len,
            slider_distance: slider_len as f64,
            span_count: 1,
            duration: 1000.0,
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

    /// Straight linear walk over the polyline: the reference the cached
    /// prefix-sum + binary-search implementation must match.
    fn linear_reference(points: &[[f32; 2]], progress: f32) -> [f32; 2] {
        let mut lengths = Vec::with_capacity(points.len().saturating_sub(1));
        let mut total = 0.0f32;
        for w in points.windows(2) {
            let l = dist2(w[0], w[1]).sqrt();
            lengths.push(l);
            total += l;
        }
        let target = progress.clamp(0.0, 1.0) * total;
        let mut acc = 0.0f32;
        for (i, l) in lengths.iter().enumerate() {
            if acc + l >= target {
                let t = if *l > 1e-6 { (target - acc) / l } else { 0.0 };
                return [
                    points[i][0] + (points[i + 1][0] - points[i][0]) * t,
                    points[i][1] + (points[i + 1][1] - points[i][1]) * t,
                ];
            }
            acc += l;
        }
        *points.last().unwrap()
    }

    fn wavy_path(n: usize) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let x = i as f32 * 2.0;
                [x, (x * 0.05).sin() * 40.0 + (x * 0.013).cos() * 15.0]
            })
            .collect()
    }

    #[test]
    fn position_at_path_matches_linear_reference() {
        let points = wavy_path(400);
        let view = slider_view(points.clone());

        for k in 0..=400 {
            let progress = k as f32 / 400.0;
            let got = view.position_at_path(progress as f64);
            let want = linear_reference(&points, progress);
            assert!(
                (got[0] - want[0]).abs() < 1e-2 && (got[1] - want[1]).abs() < 1e-2,
                "p={progress}: got {got:?} want {want:?}"
            );
        }
    }

    #[test]
    fn sub_path_hits_both_ends_and_clips() {
        let points = wavy_path(200);
        let view = slider_view(points.clone());

        let full = view.sub_path(0.0, 1.0);
        assert!(full.len() >= 2);
        let first = full[0];
        let last = *full.last().unwrap();
        assert!((first[0] - points[0][0]).abs() < 1e-2 && (first[1] - points[0][1]).abs() < 1e-2);
        assert!(
            (last[0] - points.last().unwrap()[0]).abs() < 1e-2
                && (last[1] - points.last().unwrap()[1]).abs() < 1e-2
        );

        // A narrow slice stays inside the full path's bounding range.
        let mid = view.sub_path(0.4, 0.6);
        assert!(mid.len() >= 2);
        let d0 = view.position_at_path(0.4);
        let d1 = view.position_at_path(0.6);
        assert!((mid[0][0] - d0[0]).abs() < 1e-2 && (mid[0][1] - d0[1]).abs() < 1e-2);
        let m_last = *mid.last().unwrap();
        assert!((m_last[0] - d1[0]).abs() < 1e-2 && (m_last[1] - d1[1]).abs() < 1e-2);

        // Reversed range swaps instead of returning empty.
        let rev = view.sub_path(0.6, 0.4);
        assert_eq!(rev.len(), mid.len());
    }

    #[test]
    fn zero_length_sub_path_on_a_vertex_does_not_underflow() {
        // cum = [0, 100, 200]: p = 0.5 lands exactly on the middle vertex, so
        // the `c <= d0` and `c < d1` scans disagree by one segment.
        let view = slider_view(vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]]);

        let p = view.sub_path(0.5, 0.5);
        assert_eq!(p.len(), 2);
        assert!((p[0][0] - 100.0).abs() < 1e-3 && (p[0][1] - 0.0).abs() < 1e-3);

        let caps = view.body_segments(0.5, 0.5);
        assert_eq!(caps.len(), 1);
        assert!((caps[0].0[0] - 100.0).abs() < 1e-3);

        // Degenerate ends (snake start / full body) stay safe too.
        assert!(!view.sub_path(0.0, 0.0).is_empty());
        assert!(!view.sub_path(1.0, 1.0).is_empty());
        assert!(!view.body_segments(0.0, 0.0).is_empty());
        assert!(!view.body_segments(1.0, 1.0).is_empty());
    }

    #[test]
    fn body_segments_cover_the_full_path() {
        let points = wavy_path(64);
        let view = slider_view(points.clone());

        let capsules = view.body_segments(0.0, 1.0);
        assert_eq!(capsules.len(), points.len() - 1);
        assert!((capsules[0].0[0] - points[0][0]).abs() < 1e-2);
        let tail = capsules.last().unwrap().1;
        assert!((tail[0] - points.last().unwrap()[0]).abs() < 1e-2);

        // Snaking slice: every capsule stays inside [i0, i1].
        let partial = view.body_segments(0.25, 0.75);
        assert!(partial.len() < capsules.len());
        assert!(!partial.is_empty());
    }

    #[test]
    fn body_tip_follows_the_ball_on_a_simplified_path() {
        // Simplification shortens the polyline; mapping snake progress over
        // the shortened length put the body behind the ball (the Flashbacklog
        // 1:07 lag). The body must stay on the ball's exact-distance axis.
        let points: Vec<[f32; 2]> = (0..20_000)
            .map(|i| {
                let x = i as f32 * 0.01;
                [x, (x * 0.05).sin() * 40.0]
            })
            .collect();
        let view = slider_view(points.clone());
        assert!(!view.body_points.is_empty(), "test premise: path must be simplified");

        let mut worst = 0.0f32;
        for k in 0..=200 {
            let p = k as f32 / 200.0;
            let ball = view.position_at_path(p as f64);
            let caps = view.body_segments(p as f64, p as f64);
            assert!(!caps.is_empty());
            let tip = caps[0].0;
            worst = worst.max((tip[0] - ball[0]).abs().max((tip[1] - ball[1]).abs()));
        }
        assert!(worst < 0.5, "body tip vs ball = {worst}");
    }

    #[test]
    fn scribble_body_segments_are_few() {
        let mut points = Vec::new();
        for i in 0..=5000 {
            points.push([0.0, if i % 2 == 0 { 430.0 } else { 428.0 }]);
        }
        let view = slider_view(points);

        let capsules = view.body_segments(0.0, 1.0);
        assert!(capsules.len() <= 4, "capsules = {}", capsules.len());
    }

    #[test]
    fn cursor_at_and_snapshot_at_preserve_subframe_cursor_and_interpolate_spinners() {
        use osu_replay_judge::engine::SpinnerSnap;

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
        let mut game = load_autoplay_content(map, 0, false, false).unwrap();
        // Raw replay has a sub-frame peak at t=1012.5 between snapshots at 1000 and 1025,
        // plus duplicate timestamps that collapse to the later sample.
        let frames = vec![
            osu_replay_judge::replay::ReplayFrame {
                time: 1000.0,
                position: (100.0, 100.0),
                left: false,
                right: false,
                smoke: false,
            },
            osu_replay_judge::replay::ReplayFrame {
                time: 1012.5,
                position: (300.0, 150.0),
                left: false,
                right: false,
                smoke: false,
            },
            osu_replay_judge::replay::ReplayFrame {
                time: 1012.5,
                position: (400.0, 220.0),
                left: false,
                right: false,
                smoke: false,
            },
            osu_replay_judge::replay::ReplayFrame {
                time: 1025.0,
                position: (100.0, 100.0),
                left: false,
                right: false,
                smoke: false,
            },
        ];
        game.cursor_frames = build_cursor_frames(&frames);
        assert_eq!(game.cursor_frames.len(), 3);
        let c_peak = cursor_at(&game, 1012.5);
        assert!((c_peak.x - 400.0).abs() < 1e-4 && (c_peak.y - 220.0).abs() < 1e-4);

        game.snapshots = vec![
            FrameSnap {
                time: 1000.0,
                cursor: osu_parse::vec2::Vec2::new(100.0, 100.0),
                left: false,
                right: false,
                smoke: false,
                sliders: vec![],
                spinners: vec![SpinnerSnap {
                    object_index: 0,
                    visual_rotation: 100.0,
                    display_rotation: 90.0,
                    total_rotation: 200.0,
                    spm: 240.0,
                    tracking: true,
                }],
            },
            FrameSnap {
                time: 1025.0,
                cursor: osu_parse::vec2::Vec2::new(100.0, 100.0),
                left: false,
                right: false,
                smoke: false,
                sliders: vec![],
                spinners: vec![SpinnerSnap {
                    object_index: 0,
                    visual_rotation: 300.0,
                    display_rotation: 290.0,
                    total_rotation: 400.0,
                    spm: 340.0,
                    tracking: true,
                }],
            },
        ];
        // t = 1008.75 = 1000 + 0.35 * 25 -> spinner interpolated at 0.35, cursor comes from raw peak/edge.
        let s = snapshot_at(&game, 1008.75);
        // Raw cursor from 1000 (100,100) to 1012.5 (400,220) at f = 8.75 / 12.5 = 0.7 -> (310, 184).
        assert!((s.cursor.x - 310.0).abs() < 1e-3 && (s.cursor.y - 184.0).abs() < 1e-3);
        let sp = &s.spinners[0];
        assert!((sp.visual_rotation - 170.0).abs() < 1e-3);
        assert!((sp.display_rotation - 160.0).abs() < 1e-3);
        assert!((sp.total_rotation - 270.0).abs() < 1e-3);
        assert!((sp.spm - 275.0).abs() < 1e-3);
    }

    #[test]
    fn preview_start_ms_matches_lazer_prepare_track_for_preview() {
        let base_map = "\
osu file format v14

[General]
Mode: 0
PreviewTime: 45000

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
        let mut game = load_autoplay_content(base_map, 0, false, false).unwrap();
        assert_eq!(game.preview_time, Some(45_000.0));
        // Explicit valid PreviewTime within track length -> PreviewTime - 30ms.
        assert!((game.preview_start_ms(180_000.0) - 44_970.0).abs() < 1e-6);
        // Out-of-range PreviewTime (> track length) -> fallback 0.4 * len - 30ms.
        assert!((game.preview_start_ms(30_000.0) - 11_970.0).abs() < 1e-6);
        // Explicit PreviewTime near 0 -> clamped to 0.0.
        game.preview_time = Some(10.0);
        assert_eq!(game.preview_start_ms(100_000.0), 0.0);
        // Unset PreviewTime -> 0.4 * len - 30ms.
        game.preview_time = None;
        assert!((game.preview_start_ms(100_000.0) - 39_970.0).abs() < 1e-6);
        // Zero/negative track length -> 0.0.
        assert_eq!(game.preview_start_ms(0.0), 0.0);
        assert_eq!(game.preview_start_ms(-50.0), 0.0);
    }

    fn lzma1_encode_literals(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        // LZMA1 header: lc=3, lp=0, pb=2 -> 0x5d; dict_size = 64KB; unpacked len = u64 LE.
        out.push(0x5d);
        out.extend_from_slice(&0x0001_0000u32.to_le_bytes());
        out.extend_from_slice(&(input.len() as u64).to_le_bytes());

        let mut low: u64 = 0;
        let mut range: u32 = 0xFFFF_FFFF;
        let mut cache: u8 = 0;
        let mut cache_size: u64 = 1;

        let shift_low = |out: &mut Vec<u8>, low: &mut u64, cache: &mut u8, cache_size: &mut u64| {
            if (*low as u32) < 0xFF00_0000 || (*low >> 32) != 0 {
                let mut temp = *cache;
                loop {
                    out.push(temp.wrapping_add((*low >> 32) as u8));
                    temp = 0xFF;
                    *cache_size -= 1;
                    if *cache_size == 0 {
                        break;
                    }
                }
                *cache = ((*low >> 24) & 0xFF) as u8;
                *cache_size = 1;
            } else {
                *cache_size += 1;
            }
            *low = ((*low as u32) << 8) as u64;
        };

        let mut encode_bit = |prob: &mut u16, bit: u8| {
            let bound = (range >> 11) * (*prob as u32);
            if bit == 0 {
                range = bound;
                *prob += (2048 - *prob) >> 5;
            } else {
                low += bound as u64;
                range -= bound;
                *prob -= *prob >> 5;
            }
            while range < (1 << 24) {
                range <<= 8;
                shift_low(&mut out, &mut low, &mut cache, &mut cache_size);
            }
        };

        // state stays 0 for literal-only stream; pos_state = pos & 3.
        let mut is_match = [1024u16; 4];
        let mut lit_probs = vec![[1024u16; 256]; 8];
        let mut prev_byte = 0u8;
        for (pos, &b) in input.iter().enumerate() {
            encode_bit(&mut is_match[pos & 3], 0);
            let ctx = (prev_byte >> 5) as usize;
            let mut symbol = 1usize;
            for bit_idx in (0..8).rev() {
                let bit = (b >> bit_idx) & 1;
                encode_bit(&mut lit_probs[ctx][symbol], bit);
                symbol = (symbol << 1) | (bit as usize);
            }
            prev_byte = b;
        }
        for _ in 0..5 {
            shift_low(&mut out, &mut low, &mut cache, &mut cache_size);
        }
        out
    }

    fn build_synthetic_osr(mods: u32, frames_blob: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        let write_str = |b: &mut Vec<u8>, s: &str| {
            b.push(0x0b);
            let mut len = s.len();
            loop {
                let mut byte = (len & 0x7f) as u8;
                len >>= 7;
                if len != 0 {
                    byte |= 0x80;
                }
                b.push(byte);
                if len == 0 {
                    break;
                }
            }
            b.extend_from_slice(s.as_bytes());
        };
        buf.push(0u8); // osu!standard
        buf.extend_from_slice(&20240101i32.to_le_bytes());
        write_str(&mut buf, "deadbeef");
        write_str(&mut buf, "SmokeTester");
        write_str(&mut buf, "cafebabe");
        for _ in 0..6 {
            buf.extend_from_slice(&0u16.to_le_bytes()); // counts + misses
        }
        buf.extend_from_slice(&0i32.to_le_bytes()); // total_score
        buf.extend_from_slice(&0u16.to_le_bytes()); // max_combo
        buf.push(0u8); // perfect
        buf.extend_from_slice(&mods.to_le_bytes());
        buf.push(0x00); // empty hp_graph string
        buf.extend_from_slice(&0u64.to_le_bytes()); // timestamp
        let compressed = lzma1_encode_literals(frames_blob.as_bytes());
        buf.extend_from_slice(&(compressed.len() as i32).to_le_bytes());
        buf.extend_from_slice(&compressed);
        buf.extend_from_slice(&0u64.to_le_bytes()); // online_id
        buf
    }

    #[test]
    fn osr_smoke_parsing_and_rx_smoke_preservation() {
        // Frames:
        // -4000ms (pre-lead-in smoke tap at 100,100), then released -3990ms (10ms tap < 16ms)
        // +5000ms -> t=1010: smoke press at (200, 150) [bit 16]
        // +10ms   -> t=1020: left + smoke held at (240, 150) [bit 17]
        // +5ms    -> t=1025: right + smoke held at (260, 150) [bit 18]
        // +5ms    -> t=1030: release all at (260, 150) [0]
        let blob = "-4000|100|100|16,10|100|100|0,5000|200|150|16,10|240|150|17,5|260|150|18,5|260|150|0,";
        let osr_nm = build_synthetic_osr(0, blob);
        let rep = osu_parse::replay::decode(&osr_nm, 14).expect("decode synthetic osr");
        assert_eq!(rep.frames.len(), 6);
        assert!(rep.frames[0].smoke && !rep.frames[0].left && !rep.frames[0].right);
        assert!(!rep.frames[1].smoke);
        assert!(rep.frames[2].smoke);
        assert!(rep.frames[3].left && rep.frames[3].smoke && !rep.frames[3].right);
        assert!(!rep.frames[4].left && rep.frames[4].right && rep.frames[4].smoke);
        assert!(!rep.frames[5].left && !rep.frames[5].right && !rep.frames[5].smoke);

        // Relax mod (bit 7 = 128): Smoke must come from raw replay frames,
        // preserving pre-lead-in and sub-16ms Smoke taps + SmokeStroke timeline.
        let dir = std::env::temp_dir().join(format!("orr_rx_smoke_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let map_path = dir.join("map.osu");
        let osr_path = dir.join("rep.osr");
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
        std::fs::write(&map_path, map).unwrap();
        std::fs::write(&osr_path, build_synthetic_osr(128, blob)).unwrap();

        let game = load_with_pp(
            map_path.to_str().unwrap(),
            osr_path.to_str().unwrap(),
            false,
        )
        .expect("load_with_pp RX");
        // key_transitions[2] keeps BOTH raw smoke strokes (-4000..-3990 and 1010..1030).
        assert_eq!(game.key_transitions[2].len(), 4);
        assert_eq!(game.key_transitions[2][0].time, -4000.0);
        assert!(game.key_transitions[2][0].pressed);
        assert_eq!(game.key_transitions[2][1].time, -3990.0);
        assert!(!game.key_transitions[2][1].pressed);
        // -4000ms is before gameplay_start (2000 - 2000 = 0), so count stays 0 until t=1010!
        assert_eq!(key_counts_at(&game, -3995.0)[2], 0);
        assert_eq!(key_counts_at(&game, 1009.0)[2], 0);
        assert_eq!(key_counts_at(&game, 1010.0)[2], 1);
        assert_eq!(game.smoke_strokes.len(), 2);
        assert_eq!(game.smoke_strokes[1].start_time, 1010.0);
        assert_eq!(game.smoke_strokes[1].end_time, Some(1030.0));
        assert_eq!(game.smoke_strokes[1].samples.len(), 4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_counter_respects_is_counting_windows() {
        let breaks = [(5000.0, 8000.0), (12000.0, 12500.0)]; // 3000ms effective break, 500ms non-effect break
        let gameplay_start = 1000.0;
        let completed_at = Some(20000.0);

        // Before gameplay_start: not counting.
        assert!(!is_key_counting_at(&breaks, gameplay_start, completed_at, 999.0));
        assert!(is_key_counting_at(&breaks, gameplay_start, completed_at, 1000.0));
        // Effective break [5000, 8000 - 325 = 7675]: not counting inside, resumes at 7676.
        assert!(is_key_counting_at(&breaks, gameplay_start, completed_at, 4999.0));
        assert!(!is_key_counting_at(&breaks, gameplay_start, completed_at, 5000.0));
        assert!(!is_key_counting_at(&breaks, gameplay_start, completed_at, 7675.0));
        assert!(is_key_counting_at(&breaks, gameplay_start, completed_at, 7676.0));
        // Short break (< 650ms): still counting.
        assert!(is_key_counting_at(&breaks, gameplay_start, completed_at, 12200.0));
        // Completion boundary: inclusive at completed_at, false afterwards.
        assert!(is_key_counting_at(&breaks, gameplay_start, completed_at, 20000.0));
        assert!(!is_key_counting_at(&breaks, gameplay_start, completed_at, 20001.0));

        let kt = |t: f64, pressed: bool| KeyTransition {
            time: t,
            pressed,
            position: [256.0, 192.0],
        };
        let transitions = [
            vec![kt(500.0, true), kt(550.0, false), kt(1500.0, true), kt(1600.0, false)],
            vec![kt(6000.0, true), kt(6100.0, false), kt(12200.0, true), kt(12300.0, false)],
            vec![
                kt(1500.0, true),
                kt(1550.0, false),
                kt(7000.0, true),
                kt(7100.0, false),
                kt(20000.0, true),
                kt(20010.0, false),
                kt(21000.0, true),
                kt(21010.0, false),
            ],
        ];
        let events = build_key_events_with_breaks(&transitions, &breaks, gameplay_start, completed_at);
        // Simultaneous press at 1500ms (Left + Smoke) coalesces into one KeyCountEvent!
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].time, 1500.0);
        assert_eq!(events[0].counts, [1, 0, 1]);
        assert_eq!(events[1].time, 12200.0);
        assert_eq!(events[1].counts, [1, 1, 1]);
        assert_eq!(events[2].time, 20000.0);
        assert_eq!(events[2].counts, [1, 1, 2]);
    }

    #[test]
    fn bpm_at_handles_redlines_pre_first_point_and_rate_mods() {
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
1000,500,4,1,0,100,1,0
5000,250,4,1,0,100,1,0

[HitObjects]
256,192,2000,1,0,0:0:0:0:
";
        let mut nm = load_autoplay_content(map, 0, false, false).unwrap();
        // Before first timing point: falls back to first (120 BPM).
        assert!((nm.base_bpm_at(0.0) - 120.0).abs() < 1e-6);
        assert!((nm.bpm_at(0.0) - 120.0).abs() < 1e-6);
        assert!((bpm_at(&nm, 1000.0) - 120.0).abs() < 1e-6);
        assert!((nm.bpm_at(4999.0) - 120.0).abs() < 1e-6);
        // After second redline (250 ms/beat = 240 BPM).
        assert!((nm.base_bpm_at(5000.0) - 240.0).abs() < 1e-6);
        assert!((bpm_at(&nm, 8000.0) - 240.0).abs() < 1e-6);

        // DT (rate 1.5) and HT (rate 0.75) scale effective BPM.
        let dt = load_autoplay_content(map, legacy_bits::DOUBLETIME, false, false).unwrap();
        assert!((dt.base_bpm_at(1000.0) - 120.0).abs() < 1e-6);
        assert!((dt.bpm_at(1000.0) - 180.0).abs() < 1e-6);
        assert!((bpm_at(&dt, 5000.0) - 360.0).abs() < 1e-6);

        let ht = load_autoplay_content(map, legacy_bits::HALFTIME, false, false).unwrap();
        assert!((ht.bpm_at(1000.0) - 90.0).abs() < 1e-6);
        assert!((ht.bpm_at(5000.0) - 180.0).abs() < 1e-6);

        // Empty timing_points returns 0.0 cleanly.
        nm.timing_points.clear();
        assert_eq!(nm.base_bpm_at(2000.0), 0.0);
        assert_eq!(nm.bpm_at(2000.0), 0.0);
    }

    #[test]
    fn classic_replay_tracks_slider_breaks_and_ignores_full_miss_or_tail_drop() {
        let dir = std::env::temp_dir().join(format!("orr_classic_sb_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let map_path = dir.join("sb.osu");
        let osr_path = dir.join("sb.osr");

        // Three sliders (speed 1.4, 500ms/beat => ~500ms duration each):
        // 1) t=2000..~2500 at (100,200)->(296,200): miss head, catch tick+tail -> 1 SB
        // 2) t=3500..~4000 at (100,200)->(296,200): never press -> full Miss -> 0 SB
        // 3) t=5000..~5500 at (100,200)->(296,200): hit head, drop tail only -> 0 SB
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
100,200,2000,2,0,L|296:200,1,196
100,200,3500,2,0,L|198:200,1,98
100,200,5000,2,0,L|198:200,1,98
";
        // Press timeline:
        // t=0: at (0,0) released
        // Slider 1 (2000..2700): t=2250 click & hold at slider ball, hold through tail (2750) -> missed head at 2000 -> 1 SB
        // Slider 2 (3500..3850): stay released -> full Miss -> 0 SB
        // Slider 3 (5000..5350, no tick): t=5000 click head (100,200), release at t=5030 -> tail drop only -> 0 SB
        let blob = "0|0|0|0,2250|200|200|1,250|250|200|1,250|290|200|1,50|290|200|0,2200|100|200|1,30|100|200|0,";
        std::fs::write(&map_path, map).unwrap();
        std::fs::write(&osr_path, build_synthetic_osr(0, blob)).unwrap();

        let game = load_with_pp(
            map_path.to_str().unwrap(),
            osr_path.to_str().unwrap(),
            false,
        )
        .expect("load_with_pp classic SB");
        assert!(game.classic);
        assert_eq!(game.slider_breaks_at(1999.0), 0);
        // After slider 1 finishes (t=2800), SB == 1.
        assert_eq!(slider_breaks_at(&game, 2800.0), 1);
        // After slider 2 (full miss) and slider 3 (tail drop only), SB stays 1.
        assert_eq!(slider_breaks_at(&game, 6000.0), 1);

        // Clean up temp dir.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classic_replay_counts_per_break_run_on_multi_tick_slider() {
        let dir = std::env::temp_dir().join(format!(
            "osu_replay_render_sb_runs_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let map_path = dir.join("map.osu");
        let osr_consecutive = dir.join("consec.osr");
        let osr_two_runs = dir.join("two.osr");

        // beat_length=500, SV=1.4 -> 0.28 px/ms; length 420 -> 1500ms (1000..2500)
        // ticks at 1500 (240,100) and 2000 (380,100); tail at 2500 (520,100).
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
100,100,1000,2,0,L|520:100,1,420
";
        std::fs::write(&map_path, map).unwrap();

        // Consecutive misses (head + tick0), then catch tick1 (t=1950..2050) & tail (t=2450..2550) -> 1 SB run.
        let blob_consec = "500|380|100|0,1450|380|100|1,100|380|100|1,400|520|100|1,100|520|100|1,";
        std::fs::write(&osr_consecutive, build_synthetic_osr(0, blob_consec)).unwrap();
        let g_consec = load_with_pp(map_path.to_str().unwrap(), osr_consecutive.to_str().unwrap(), false).unwrap();
        assert_eq!(g_consec.slider_breaks_at(3000.0), 1);
        assert_eq!(g_consec.slider_break_times.len(), 1);

        // Miss head (delayed at >1120), catch tick0 at 1450..1550, release & miss tick1 at 2000, catch tail at 2450..2550 -> 2 SB runs.
        let blob_two = "500|240|100|0,950|240|100|1,100|240|100|1,50|240|100|0,850|520|100|1,100|520|100|1,";
        std::fs::write(&osr_two_runs, build_synthetic_osr(0, blob_two)).unwrap();
        let g_two = load_with_pp(map_path.to_str().unwrap(), osr_two_runs.to_str().unwrap(), false).unwrap();
        assert_eq!(g_two.slider_breaks_at(1000.0), 0);
        assert_eq!(g_two.slider_breaks_at(1600.0), 1);
        assert_eq!(g_two.slider_breaks_at(3000.0), 2);
        assert_eq!(g_two.slider_break_times.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_missed_slider_emits_no_duplicate_tick_miss_in_lazer_and_matches_classic() {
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
100,200,2000,2,0,L|296:200,1,196
";
        let run_case = |classic: bool| -> GameData {
            let decoded = beatmap::decode(map).unwrap();
            let mods = Mods::from_legacy(0, classic).unwrap();
            let diff = process::apply_difficulty_mods(decoded.difficulty, mods.hard_rock, mods.easy);
            let proc_map = process::process(&decoded, diff, classic, mods.hard_rock);
            let mut engine = Engine::new(proc_map, &mods);
            engine.run(&[]);
            build(
                mods,
                classic,
                decoded.combo_colours,
                decoded.custom_colours.clone(),
                MapMeta::from_metadata(&decoded.metadata),
                &engine,
            )
            .unwrap()
        };

        // Lazer (non-classic): head emits Text Miss at start, tail emits exactly ONE TickMiss IgnoreMiss at end.
        let lazer = run_case(false);
        let lobj = &lazer.objects[0];
        let lazer_head_miss: Vec<_> = lazer
            .events
            .iter()
            .filter(|e| e.display == JudgementDisplay::Text && e.result == HitResult::Miss)
            .collect();
        assert_eq!(lazer_head_miss.len(), 1);
        assert_eq!(lazer_head_miss[0].position, lobj.position);
        let lazer_ignore_misses: Vec<_> = lazer
            .events
            .iter()
            .filter(|e| e.display == JudgementDisplay::TickMiss && e.result == HitResult::IgnoreMiss)
            .collect();
        assert_eq!(lazer_ignore_misses.len(), 1, "slider container must not emit duplicate TickMiss in lazer mode");
        assert_eq!(lazer_ignore_misses[0].position, lobj.end_position);

        // Classic: slider emits Text Miss at end, head emits TickMiss LargeTickMiss at start, no IgnoreMiss.
        let classic = run_case(true);
        let cobj = &classic.objects[0];
        let classic_slider_miss: Vec<_> = classic
            .events
            .iter()
            .filter(|e| e.display == JudgementDisplay::Text && e.result == HitResult::Miss)
            .collect();
        assert_eq!(classic_slider_miss.len(), 1);
        assert_eq!(classic_slider_miss[0].position, cobj.end_position);
        let classic_head_tick_miss: Vec<_> = classic
            .events
            .iter()
            .filter(|e| e.display == JudgementDisplay::TickMiss && e.result == HitResult::LargeTickMiss && e.position == cobj.position)
            .collect();
        assert_eq!(classic_head_tick_miss.len(), 1);
        assert!(
            classic.events.iter().all(|e| e.result != HitResult::IgnoreMiss),
            "classic mode must not emit IgnoreMiss"
        );
    }

    #[test]
    fn parse_lazer_replay_mod_acronyms_reads_tc_and_ignores_stable() {
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            if s.is_empty() {
                buf.push(0);
            } else {
                buf.push(0x0b);
                let mut n = s.len();
                loop {
                    let mut b = (n & 0x7f) as u8;
                    n >>= 7;
                    if n != 0 {
                        b |= 0x80;
                    }
                    buf.push(b);
                    if n == 0 {
                        break;
                    }
                }
                buf.extend_from_slice(s.as_bytes());
            }
        };
        let build_osr = |version: i32, score_info_json: Option<&str>| -> Vec<u8> {
            let mut b = Vec::new();
            b.push(0);
            b.extend_from_slice(&version.to_le_bytes());
            push_str(&mut b, "md5");
            push_str(&mut b, "player");
            push_str(&mut b, "rmd5");
            b.extend_from_slice(&[0u8; 23]);
            push_str(&mut b, "");
            b.extend_from_slice(&0u64.to_le_bytes());
            b.extend_from_slice(&0i32.to_le_bytes()); // empty replay frames
            b.extend_from_slice(&0u64.to_le_bytes()); // online_id
            if let Some(json) = score_info_json {
                let mut comp = Vec::new();
                lzma_rs::lzma_compress(&mut std::io::Cursor::new(json.as_bytes()), &mut comp).unwrap();
                b.extend_from_slice(&(comp.len() as i32).to_le_bytes());
                b.extend_from_slice(&comp);
            }
            b
        };

        let lazer = build_osr(30_000_014, Some(r#"{"mods":[{"acronym":"tc"},{"acronym":"DT"}]}"#));
        assert_eq!(parse_lazer_replay_mod_acronyms(&lazer), vec!["TC", "DT"]);

        let stable = build_osr(20_240_101, Some(r#"{"mods":[{"acronym":"TC"}]}"#));
        assert!(parse_lazer_replay_mod_acronyms(&stable).is_empty());

        let all_json = r#"{"mods":[
            {"acronym":"TC"},
            {"acronym":"BL"},
            {"acronym":"DC"},
            {"acronym":"AC"},
            {"acronym":"AL"},
            {"acronym":"SG"},
            {"acronym":"MU","settings":{"inverse_muting":true,"mute_combo_count":50,"affects_hit_sounds":false}},
            {"acronym":"NS","settings":{"hidden_combo_count":20}}
        ]}"#;
        let all_osr = build_osr(30_000_014, Some(all_json));
        let lm = parse_lazer_replay_mods(&all_osr);
        assert!(lm.traceable && lm.blinds && lm.daycore && lm.accuracy_challenge && lm.alternate && lm.single_tap);
        assert!(lm.muted && lm.muted_inverse && lm.muted_combo_count == 50 && !lm.muted_affects_hit_sounds);
        assert!(lm.no_scope && lm.no_scope_hidden_combo == 20);
    }

    #[test]
    fn muted_volume_envelope_supports_normal_and_inverse_muting() {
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
        let mut game = load_autoplay_content(map, 0, false, false).unwrap();
        game.score_events = vec![
            ScoreEvent { time: 1000.0, combo: 5, score: 0, classic_score: 0, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
            ScoreEvent { time: 2000.0, combo: 10, score: 0, classic_score: 0, accuracy: 1.0, counts: [0; 4], slider_breaks: 0 },
        ];
        // Normal MU: starts at 1.0, fades to 0.5 at combo 5, 0.0 at combo 10.
        game.lazer_mods.muted = true;
        game.lazer_mods.muted_inverse = false;
        game.lazer_mods.muted_combo_count = 10;
        assert!((muted_volume_at(&game, 0.0) - 1.0).abs() < 1e-6);
        assert!((muted_volume_at(&game, 1500.0) - 0.5).abs() < 1e-6);
        assert!(muted_volume_at(&game, 1100.0) < 1.0 && muted_volume_at(&game, 1100.0) > 0.5);
        assert!((muted_volume_at(&game, 2500.0) - 0.0).abs() < 1e-6);

        // Inverse MU: starts at 0.0, rises to 1.0 at combo 10.
        game.lazer_mods.muted_inverse = true;
        assert!((muted_volume_at(&game, 0.0) - 0.0).abs() < 1e-6);
        assert!((muted_volume_at(&game, 1500.0) - 0.5).abs() < 1e-6);
        assert!((muted_volume_at(&game, 2500.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn oversized_slider_drop_keeps_sample_data_aligned_with_game_objects() {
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
100,100,1000,1,2,0:0:0:0:
150,100,1500,2,8,L|250:100,1,200000,0|0,0:0|0:0,0:0:0:0:
200,100,2000,1,4,0:0:0:0:
300,100,2500,1,8,0:0:0:0:
";
        let game = load_autoplay_content(map, 0, false, false).unwrap();
        assert_eq!(game.objects.len(), 3);
        assert_eq!(game.sample_data.objects.len(), 3);
        let sounds: Vec<u8> = game.sample_data.objects.iter().map(|s| s.sound_type).collect();
        assert_eq!(sounds, vec![2, 4, 8]);
        let events = crate::hitsound::collect_events(&game, &game.sample_data);
        assert!(!events.is_empty());
    }

    #[test]
    fn cursor_actions_filter_blocked_presses() {
        use osu_replay_judge::engine::Action;
        let f = |time, left, right| replay::ReplayFrame {
            time,
            position: (100.0, 100.0),
            left,
            right,
            smoke: false,
        };
        let frames = vec![
            // Left press blocked while down_count == 0 -> no Expand, and release emits no Contract.
            f(1000.0, true, false),
            f(1050.0, false, false),
            // Right press accepted -> Expand.
            f(1100.0, false, true),
            // Left press blocked while Right is held -> no extra Expand.
            f(1120.0, true, true),
            // Release Right -> down_count drops 1 -> 0 -> Contract.
            f(1150.0, true, false),
            // Release blocked Left when down_count is already 0 -> no extra Contract.
            f(1180.0, false, false),
        ];
        let blocked = vec![(1000.0, Action::Left), (1120.0, Action::Left)];
        let actions: Vec<(f64, CursorActionKind)> =
            build_cursor_actions_with_blocked(&frames, &blocked)
                .into_iter()
                .map(|e| (e.time, e.kind))
                .collect();
        assert_eq!(
            actions,
            vec![
                (1100.0, CursorActionKind::Expand),
                (1150.0, CursorActionKind::Contract),
            ]
        );
    }

    #[test]
    fn load_with_pp_applies_al_and_sg_input_blocking() {
        use osu_replay_judge::engine::Action;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            if s.is_empty() {
                buf.push(0);
            } else {
                buf.push(0x0b);
                let mut n = s.len();
                loop {
                    let mut b = (n & 0x7f) as u8;
                    n >>= 7;
                    if n != 0 {
                        b |= 0x80;
                    }
                    buf.push(b);
                    if n == 0 {
                        break;
                    }
                }
                buf.extend_from_slice(s.as_bytes());
            }
        };
        let build_osr = |frames_csv: &str, score_info_json: &str| -> Vec<u8> {
            let mut b = Vec::new();
            b.push(0);
            b.extend_from_slice(&30_000_001i32.to_le_bytes());
            push_str(&mut b, "md5");
            push_str(&mut b, "player");
            push_str(&mut b, "rmd5");
            b.extend_from_slice(&[0u8; 23]);
            push_str(&mut b, "");
            b.extend_from_slice(&0u64.to_le_bytes());
            let mut comp_frames = Vec::new();
            lzma_rs::lzma_compress(
                &mut std::io::Cursor::new(frames_csv.as_bytes()),
                &mut comp_frames,
            )
            .unwrap();
            b.extend_from_slice(&(comp_frames.len() as i32).to_le_bytes());
            b.extend_from_slice(&comp_frames);
            b.extend_from_slice(&0u64.to_le_bytes());
            let mut comp_info = Vec::new();
            lzma_rs::lzma_compress(
                &mut std::io::Cursor::new(score_info_json.as_bytes()),
                &mut comp_info,
            )
            .unwrap();
            b.extend_from_slice(&(comp_info.len() as i32).to_le_bytes());
            b.extend_from_slice(&comp_info);
            b
        };

        let osu = "\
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
100,100,500,1,0,0:0:0:0:
200,100,1000,1,0,0:0:0:0:
";
        let dir = std::env::temp_dir().join(format!(
            "osu_replay_render_alsg_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let map_path = dir.join("map.osu");
        std::fs::write(&map_path, osu).unwrap();

        // AL: L at 500, release at 501, L at 1000 (blocked), release at 1001.
        let al_osr = dir.join("al.osr");
        std::fs::write(
            &al_osr,
            build_osr(
                "500|100|100|4,1|100|100|0,499|200|100|4,1|200|100|0,-12345|0|0|0,",
                r#"{"mods":[{"acronym":"AL"}]}"#,
            ),
        )
        .unwrap();
        let al_game =
            load_with_pp(map_path.to_str().unwrap(), al_osr.to_str().unwrap(), false).unwrap();
        assert_eq!(al_game.final_max_combo, 1);
        assert_eq!(al_game.blocked_presses, vec![(1000.0, Action::Left)]);
        assert!(al_game.key_transitions[0].iter().any(|e| e.pressed && e.time == 1000.0));
        assert!(!al_game
            .cursor_actions
            .iter()
            .any(|e| e.kind == CursorActionKind::Expand && e.time == 1000.0));

        // SG: L at 500, release at 501, R at 1000 (blocked), release at 1001.
        let sg_osr = dir.join("sg.osr");
        std::fs::write(
            &sg_osr,
            build_osr(
                "500|100|100|4,1|100|100|0,499|200|100|8,1|200|100|0,-12345|0|0|0,",
                r#"{"mods":[{"acronym":"SG"}]}"#,
            ),
        )
        .unwrap();
        let sg_game =
            load_with_pp(map_path.to_str().unwrap(), sg_osr.to_str().unwrap(), false).unwrap();
        assert_eq!(sg_game.final_max_combo, 1);
        assert_eq!(sg_game.blocked_presses, vec![(1000.0, Action::Right)]);
        assert!(sg_game.key_transitions[1].iter().any(|e| e.pressed && e.time == 1000.0));
        assert!(!sg_game
            .cursor_actions
            .iter()
            .any(|e| e.kind == CursorActionKind::Expand && e.time == 1000.0));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Filters `sample_data.objects` using `ProcObject::source_index` when
/// `process()` drops oversized sliders (`expected_distance > 131_072.0`),
/// keeping `game.objects.iter().zip(&sample_data.objects)` strictly 1:1.
fn align_sample_data(
    sample_data: &mut osu_parse::samples::SampleData,
    engine_objects: &[ProcObject],
) {
    if sample_data.objects.len() == engine_objects.len() {
        return;
    }
    let keep: std::collections::HashSet<usize> =
        engine_objects.iter().map(|o| o.source_index).collect();
    let mut idx = 0usize;
    sample_data.objects.retain(|_| {
        let kept = keep.contains(&idx);
        idx += 1;
        kept
    });
}
