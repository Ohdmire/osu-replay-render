//! Draw primitives, colours, easings, fonts and the texture atlas.
//! Everything is CPU-side scene description; `render.rs` turns a `DrawList`
//! into an offscreen wgpu frame.

use std::collections::HashMap;

use ab_glyph::{Font as _, ScaleFont as _};

// ---------------------------------------------------------------------------
// Colour
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[allow(dead_code)]
impl Colour {
    pub const fn rgb(r: f32, g: f32, b: f32) -> Colour {
        Colour { r, g, b, a: 1.0 }
    }
    pub const WHITE: Colour = Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Colour = Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub fn from_hex(hex: u32) -> Colour {
        Colour {
            r: ((hex >> 16) & 0xff) as f32 / 255.0,
            g: ((hex >> 8) & 0xff) as f32 / 255.0,
            b: (hex & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn from_bytes(rgb: [u8; 3]) -> Colour {
        Colour {
            r: rgb[0] as f32 / 255.0,
            g: rgb[1] as f32 / 255.0,
            b: rgb[2] as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn rgba_bytes(r: u8, g: u8, b: u8, a: u8) -> Colour {
        Colour {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// osu-framework `Color4Extensions.Darken(amount)`:
    /// `Multiply(colour, 1 / (1 + amount))` - a multiplicative darkening
    /// that KEEPS the hue (Darken(4) = 20% of the colour, a dark tint -
    /// NOT the old osuTK `1 - amount` semantics which clamp to black).
    pub fn darken(self, amount: f32) -> Colour {
        let f = 1.0 / (1.0 + amount);
        Colour { r: self.r * f, g: self.g * f, b: self.b * f, a: self.a }
    }

    /// `LegacyDrawableSliderPath.lighten`: "lightens in a way more
    /// friendly to dark or strong colours" - `amount *= 0.5`, then each
    /// channel is `min(1, c * (1 + 0.5 * amount) + amount)` in sRGB
    /// (additive lift, keeps alpha).
    pub fn lighten(self, amount: f32) -> Colour {
        let amount = amount * 0.5;
        Colour {
            r: (self.r * (1.0 + 0.5 * amount) + amount).min(1.0),
            g: (self.g * (1.0 + 0.5 * amount) + amount).min(1.0),
            b: (self.b * (1.0 + 0.5 * amount) + amount).min(1.0),
            a: self.a,
        }
    }

    pub fn opacity(self, a: f32) -> Colour {
        Colour { a: self.a * a, ..self }
    }

    pub fn lerp(a: Colour, b: Colour, t: f32) -> Colour {
        Colour {
            r: a.r + (b.r - a.r) * t,
            g: a.g + (b.g - a.g) * t,
            b: a.b + (b.b - a.b) * t,
            a: a.a + (b.a - a.a) * t,
        }
    }

    /// Gamma-correct interpolation in linear RGB space (framework
    /// `Interpolation.ValueAt(Color4, Color4)`: sRGB -> linear -> lerp ->
    /// sRGB). The alpha channel lerps linearly.
    pub fn lerp_linear(a: Colour, b: Colour, t: f32) -> Colour {
        fn to_lin(c: f32) -> f32 {
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        }
        fn to_srgb(c: f32) -> f32 {
            if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
        }
        Colour {
            r: to_srgb(to_lin(a.r) + (to_lin(b.r) - to_lin(a.r)) * t),
            g: to_srgb(to_lin(a.g) + (to_lin(b.g) - to_lin(a.g)) * t),
            b: to_srgb(to_lin(a.b) + (to_lin(b.b) - to_lin(a.b)) * t),
            a: a.a + (b.a - a.a) * t,
        }
    }

    /// osu-framework `SRGBColour.operator *` (`ColourInfo.ApplyChild`):
    /// converts both operands sRGB -> linear, multiplies channel-wise, then
    /// converts RGB back to sRGB (alpha multiplies linearly).
    pub fn mul_linear(self, other: Colour) -> Colour {
        fn to_lin(c: f32) -> f32 {
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        }
        fn to_srgb(c: f32) -> f32 {
            if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
        }
        Colour {
            r: to_srgb(to_lin(self.r) * to_lin(other.r)),
            g: to_srgb(to_lin(self.g) * to_lin(other.g)),
            b: to_srgb(to_lin(self.b) * to_lin(other.b)),
            a: self.a * other.a,
        }
    }

    pub fn with_alpha(self, a: f32) -> Colour {
        Colour { a, ..self }
    }

    pub fn scale_rgb(self, factor: f32) -> Colour {
        Colour {
            r: (self.r * factor).clamp(0.0, 1.0),
            g: (self.g * factor).clamp(0.0, 1.0),
            b: (self.b * factor).clamp(0.0, 1.0),
            a: self.a,
        }
    }
}

// ---------------------------------------------------------------------------
// Easings (osu-framework DefaultEasingFunction ports)
// ---------------------------------------------------------------------------

const ELASTIC_CONST: f64 = 2.0 * std::f64::consts::PI / 0.3;
const ELASTIC_CONST2: f64 = 0.3 / 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    In,
    Out,
    InQuad,
    OutQuad,
    InCubic,
    OutCubic,
    InQuart,
    OutQuart,
    InQuint,
    OutQuint,
    InSine,
    OutSine,
    InOutSine,
    InExpo,
    OutExpo,
    OutElasticHalf,
    OutElasticQuarter,
    OutBack,
    OutPow10,
    OutBounce,
}

impl Easing {
    pub fn apply(self, time: f64) -> f64 {
        let time = time.clamp(0.0, 1.0);
        match self {
            Easing::Linear => time,
            Easing::In | Easing::InQuad => time * time,
            Easing::Out | Easing::OutQuad => time * (2.0 - time),
            Easing::InCubic => time * time * time,
            Easing::OutCubic => {
                let t = time - 1.0;
                t * t * t + 1.0
            }
            Easing::InQuart => time * time * time * time,
            Easing::OutQuart => {
                let t = time - 1.0;
                1.0 - t * t * t * t
            }
            Easing::InQuint => time * time * time * time * time,
            Easing::OutQuint => {
                let t = time - 1.0;
                t * t * t * t * t + 1.0
            }
            Easing::InSine => 1.0 - (time * std::f64::consts::PI * 0.5).cos(),
            Easing::OutSine => (time * std::f64::consts::PI * 0.5).sin(),
            Easing::InOutSine => 0.5 * (1.0 - (time * std::f64::consts::PI).cos()),
            Easing::InExpo => 2.0f64.powf(10.0 * (time - 1.0)),
            Easing::OutExpo => 1.0 - 2.0f64.powf(-10.0 * time),
            Easing::OutElasticHalf => {
                let offset = 2.0f64.powf(-10.0) * ((0.5 - ELASTIC_CONST2) * ELASTIC_CONST).sin();
                2.0f64.powf(-10.0 * time)
                    * ((0.5 * time - ELASTIC_CONST2) * ELASTIC_CONST).sin()
                    + 1.0
                    - offset * time
            }
            Easing::OutElasticQuarter => {
                let offset = 2.0f64.powf(-10.0) * ((0.25 - ELASTIC_CONST2) * ELASTIC_CONST).sin();
                2.0f64.powf(-10.0 * time)
                    * ((0.25 * time - ELASTIC_CONST2) * ELASTIC_CONST).sin()
                    + 1.0
                    - offset * time
            }
            Easing::OutBack => {
                const BACK: f64 = 1.70158;
                let t = time - 1.0;
                t * t * ((BACK + 1.0) * t + BACK) + 1.0
            }
            Easing::OutPow10 => {
                let t = time - 1.0;
                t * t.powf(10.0) + 1.0
            }
            Easing::OutBounce => {
                if time < 1.0 / 2.75 {
                    7.5625 * time * time
                } else if time < 2.0 / 2.75 {
                    let t = time - 1.5 / 2.75;
                    7.5625 * t * t + 0.75
                } else if time < 2.5 / 2.75 {
                    let t = time - 2.25 / 2.75;
                    7.5625 * t * t + 0.9375
                } else {
                    let t = time - 2.625 / 2.75;
                    7.5625 * t * t + 0.984375
                }
            }
        }
    }
}

/// Value of a transform over time: `from` at `start`, `to` at `end`.
pub fn value_at(t: f64, start: f64, end: f64, from: f64, to: f64, easing: Easing) -> f64 {
    if end <= start {
        return if t >= end { to } else { from };
    }
    let p = ((t - start) / (end - start)).clamp(0.0, 1.0);
    from + (to - from) * easing.apply(p)
}

/// Linear interpolation helper for f32.
pub fn lerp(a: f32, b: f32, t: f64) -> f32 {
    (a + (b - a) * t as f32) as f32
}

/// osu-framework `Interpolation.Damp` (exponential smoothing toward target).
pub fn damp(current: f64, target: f64, smoothing: f64, dt: f64) -> f64 {
    // Damp(value, target, smoothing, elapsedTime) with smoothing per second.
    target + (current - target) * (-smoothing * dt / 1000.0).exp()
}

// ---------------------------------------------------------------------------
// Vertices / draw list
// ---------------------------------------------------------------------------

pub const MODE_TEXTURED: f32 = 0.0;
pub const MODE_RING: f32 = 1.0;
pub const MODE_DISC: f32 = 2.0;
pub const MODE_GLOW: f32 = 3.0;
pub const MODE_STROKE: f32 = 4.0;
pub const MODE_CAPSULE: f32 = 5.0;
pub const MODE_FLAT: f32 = 6.0;
pub const MODE_ARC: f32 = 7.0;
pub const MODE_CAPDISC: f32 = 8.0;
pub const MODE_GLOWRING: f32 = 9.0;
/// Rounded rectangle: aux.y = corner radius, colour2.xy = half extents
/// (local space is centred). Corner colours give the vertical gradient.
pub const MODE_ROUNDED: f32 = 11.0;
pub const MODE_GLOWFILL: f32 = 10.0;
/// Clipped edge-effect shadow: aux.y = circle radius, aux.z = blur.
/// Alpha is `pow(clamp(1 - (d - radius) / blur, 0, 1), 2)`, and the
/// result is cut off at the circle.
pub const MODE_SHADOW: f32 = 14.0;
/// Additive edge-effect glow clipped to a round-capped arc.
/// aux.y = band radius, aux.z = band thickness, aux.w = start angle.
/// color2 = (end angle, glow radius). The glow inflates the arc and
/// fades with `pow(coverage, 2)`; the arc's own alpha masks it, so the
/// glow fills the band and softens over `glow radius` past its edge.
pub const MODE_ARC_GLOW: f32 = 15.0;
/// Storyboard atlas slot. RGB is already premultiplied; alpha is the
/// coverage of normal-blended sprites only (additive sprites add RGB
/// and leave alpha untouched).
pub const MODE_PREMULT: f32 = 12.0;
/// CircularProgress arc with round caps (`RoundedCaps`). Same band as
/// `MODE_ARC`, plus a disc of the band's thickness at each end so a
/// zero-progress arc is one circle and two mirrored arcs meet at the seam.
pub const MODE_ARC_ROUND: f32 = 13.0;
/// Exact `sh_CircularProgress.fs`: aux = (size, innerRadius, progress),
/// color2 = (start angle, span) in radians. Screen-space `local`.
pub const MODE_CIRC_PROGRESS: f32 = 16.0;
/// Exact `sh_SpinnerGlow.fs` (Argon spinner side-bar halo). Same geometry
/// as [`MODE_CIRC_PROGRESS`]; color2.z = glow size / drawable size, and
/// the atlas ramp comes in through `uv = (u, v_top, _, v_bottom)`.
pub const MODE_SPINNER_GLOW: f32 = 17.0;
/// `EdgeEffectType.Shadow`, `Hollow = false`, of a rounded rectangle:
/// aux = (halfWidth, halfHeight, cornerRadius), color2.x = blur. Alpha is
/// `pow(clamp(1 - sdf / blur, 0, 1), 2)`; `sdf` is negative inside, so the
/// interior is solid and the effect fades over `blur` outside the shape.
pub const MODE_RRECT_SHADOW: f32 = 18.0;
/// Rounded-rectangle border only (`BorderThickness`), colour2.x = width.
pub const MODE_RRECT_BORDER: f32 = 19.0;
/// `ArgonHealthDisplayBar` (`sh_ArgonBarPath.fs` + `sh_ArgonBarPathUtils.h`).
pub const MODE_ARGON_BAR: f32 = 20.0;
/// `ArgonHealthDisplayBackground` (`sh_ArgonBarPathBackground.fs`).
pub const MODE_ARGON_BAR_BG: f32 = 21.0;
/// `OsuModFlashlight` (`sh_Flashlight.h` + `sh_CircularFlashlight.fs`).
/// Fullscreen blackout quad with a cursor-centred smoothstep cutout:
/// `local` = screen offset from flashlight centre, `aux` = `(22, radius_px, smoothness, dim)`.
pub const MODE_FLASHLIGHT: f32 = 22.0;
/// Single-quad FontAwesome `ChevronRight` SDF (union of two 45-degree
/// rounded-rect arms folded across local Y = 0) with vertical sRGB
/// gradient across `[-grad_half_h, +grad_half_h]`. Zero self-overlap at
/// the tip under `Blend::Additive` and semi-transparent `Blend::Alpha`.
/// `aux` = `(23, hl, hw, rc)`, `uv.x` = `grad_half_h`, `color` = top,
/// `color2` = bottom.
pub const MODE_CHEVRON: f32 = 23.0;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub local: [f32; 2],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub uv: [f32; 4],
    pub aux: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Blend {
    #[default]
    Alpha,
    Additive,
}

/// A slider body to render via the distance-field prepass: the union of
/// capsule segments, coloured in a single composite sample (lazer's
/// `PathDrawNode` approach - no joins, no seams, no alpha compositing).
pub struct BodyDraw {
    /// Segment endpoints in screen pixels.
    pub segments: Vec<([f32; 2], [f32; 2])>,
    pub radius: f32,
    pub border: f32,
    pub body: Colour,
    pub border_colour: Colour,
    /// Legacy skin gradient (`LegacyDrawableSliderPath.ColourAt`): the
    /// inner end of the radial body gradient (`lighten(accent, 0.5)`),
    /// with `body` as the outer end (`accent.Darken(0.1)`). None renders
    /// the flat two-band body.
    pub inner_colour: Option<Colour>,
    /// Legacy outer shadow alpha scale (`fade * global_alpha`); `0.0` when
    /// `inner_colour` is `None`. Decoupled from `border_colour.a` so the
    /// shadow ramp follows the drawable fade rather than border alpha.
    pub shadow_alpha: f32,
}

#[allow(dead_code)]
#[derive(Default)]
pub struct DrawList {
    /// Global alpha multiplier applied to every pushed vertex (scene
    /// transitions: the results screen cross-fades over the final
    /// gameplay frame).
    pub global_alpha: f32,
    pub bodies: Vec<BodyDraw>,
    /// Draw-order anchors for bodies: (index-stream position, body index).
    /// Recorded where the body is pushed during scene construction so the
    /// renderer can interleave each body's composite pass between the scene
    /// runs (lazer layers whole sliders by start time: an earlier slider's
    /// body covers later objects).
    pub body_marks: Vec<(u32, usize)>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Runs of indices with the same blend mode, in draw order.
    pub runs: Vec<(Blend, u32, u32)>, // (blend, index offset, count)
    cur_blend: Blend,
    run_start: u32,
    run_len: u32,
}

impl DrawList {
    pub fn new() -> DrawList {
        DrawList {
            global_alpha: 1.0,
            bodies: Vec::new(),
            body_marks: Vec::new(),
            vertices: Vec::with_capacity(1 << 16),
            indices: Vec::with_capacity(1 << 17),
            runs: Vec::new(),
            cur_blend: Blend::Alpha,
            run_start: 0,
            run_len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.bodies.clear();
        self.body_marks.clear();
        self.vertices.clear();
        self.indices.clear();
        self.runs.clear();
        self.run_start = 0;
        self.run_len = 0;
    }

    /// Marks the just-pushed body (`bodies.len() - 1`) at the current point
    /// of the index stream.
    pub fn mark_body(&mut self) {
        let pos = self.run_start + self.run_len;
        self.body_marks.push((pos, self.bodies.len() - 1));
    }

    /// Pushes a slider body with `global_alpha` applied (matching `quad`/`tri`)
    /// and records its draw-order anchor in `body_marks`.
    pub fn push_body(&mut self, mut body: BodyDraw) {
        let a = self.global_alpha;
        if a < 1.0 {
            body.body.a *= a;
            body.border_colour.a *= a;
            body.shadow_alpha *= a;
        }
        self.bodies.push(body);
        self.mark_body();
    }

    pub fn set_blend(&mut self, blend: Blend) {
        if blend != self.cur_blend {
            self.flush_run();
            self.cur_blend = blend;
        }
    }

    fn flush_run(&mut self) {
        if self.run_len > 0 {
            self.runs.push((self.cur_blend, self.run_start, self.run_len));
            self.run_start += self.run_len;
            self.run_len = 0;
        }
    }

    pub fn finish(&mut self) {
        self.flush_run();
    }

    fn quad(&mut self, mut v: [Vertex; 4]) {
        let a = self.global_alpha;
        if a < 1.0 {
            for vtx in &mut v {
                vtx.color[3] *= a;
                vtx.color2[3] *= a;
            }
        }
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&v);
        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        self.run_len += 6;
    }

    fn tri(&mut self, mut v: [Vertex; 3]) {
        let a = self.global_alpha;
        if a < 1.0 {
            for vtx in &mut v {
                vtx.color[3] *= a;
                vtx.color2[3] *= a;
            }
        }
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&v);
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
        self.run_len += 3;
    }

    // -- textured quad (atlas region) ------------------------------------

    pub fn image(
        &mut self,
        atlas: &Atlas,
        region: Region,
        center: [f32; 2],
        size: [f32; 2],
        rotation_deg: f32,
        colour: Colour,
        blend: Blend,
    ) {
        self.image_region(atlas, region, center, size, rotation_deg, colour, blend, MODE_TEXTURED, 0.0, 0.0, 1.0, 1.0);
    }

    /// [`image`] for a premultiplied atlas region (storyboard composite
    /// slots). Straight-alpha sampling would multiply RGB by alpha again
    /// and drop additive glow whose alpha was left at 0.
    pub fn image_premultiplied(
        &mut self,
        atlas: &Atlas,
        region: Region,
        center: [f32; 2],
        size: [f32; 2],
        rotation_deg: f32,
        colour: Colour,
        blend: Blend,
    ) {
        self.image_region(
            atlas,
            region,
            center,
            size,
            rotation_deg,
            colour,
            blend,
            MODE_PREMULT,
            0.0,
            0.0,
            1.0,
            1.0,
        );
    }

    /// Textured quad restricted to a sub-rectangle of the region (u/v in
    /// 0..1 of the region, v0 top). Used for masked legacy sprites (the
    /// spinner metre reveals top-down).
    pub fn image_sub(
        &mut self,
        atlas: &Atlas,
        region: Region,
        center: [f32; 2],
        size: [f32; 2],
        rotation_deg: f32,
        colour: Colour,
        blend: Blend,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
    ) {
        self.image_region(
            atlas,
            region,
            center,
            size,
            rotation_deg,
            colour,
            blend,
            MODE_TEXTURED,
            u0,
            v0,
            u1,
            v1,
        );
    }

    fn image_region(
        &mut self,
        atlas: &Atlas,
        region: Region,
        center: [f32; 2],
        size: [f32; 2],
        rotation_deg: f32,
        colour: Colour,
        blend: Blend,
        mode: f32,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
    ) {
        let rect = atlas.region_rect(region);
        let aw = atlas.width as f32;
        let ah = atlas.height as f32;
        let rw = rect.x1 - rect.x0;
        let rh = rect.y1 - rect.y0;
        let rect = Rect {
            x0: (rect.x0 + rw * u0) / aw,
            y0: (rect.y0 + rh * v0) / ah,
            x1: (rect.x0 + rw * u1) / aw,
            y1: (rect.y0 + rh * v1) / ah,
        };
        let (s, c) = rotation_deg.to_radians().sin_cos();
        let rot = |p: [f32; 2]| -> [f32; 2] {
            [center[0] + p[0] * c - p[1] * s, center[1] + p[0] * s + p[1] * c]
        };
        let hx = size[0] * 0.5;
        let hy = size[1] * 0.5;
        let corners = [
            ([-hx, -hy], [rect.x0, rect.y0]),
            ([hx, -hy], [rect.x1, rect.y0]),
            ([hx, hy], [rect.x1, rect.y1]),
            ([-hx, hy], [rect.x0, rect.y1]),
        ];
        let mk = |(local, uv): ([f32; 2], [f32; 2])| Vertex {
            pos: rot(local),
            local: [0.0; 2],
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [uv[0], uv[1], 0.0, 0.0],
            aux: [mode, 0.0, 0.0, 0.0],
        };
        let v: [Vertex; 4] = std::array::from_fn(|i| mk(corners[i]));
        self.set_blend(blend);
        self.quad(v);
    }

    // -- SDF shapes -------------------------------------------------------

    /// Annulus (ring) with a vertical colour gradient.
    pub fn ring(
        &mut self,
        center: [f32; 2],
        outer_radius: f32,
        thickness: f32,
        top: Colour,
        bottom: Colour,
        blend: Blend,
    ) {
        let r = outer_radius + 1.5;
        let corner = |p: [f32; 2], col: Colour| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [col.r, col.g, col.b, col.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_RING, outer_radius, thickness, 0.0],
        };
        self.set_blend(blend);
        self.quad([
            corner([-r, -r], top),
            corner([r, -r], top),
            corner([r, r], bottom),
            corner([-r, r], bottom),
        ]);
    }

    /// Rounded rectangle centred at `center`, vertical colour gradient
    /// (framework `Container` + `CornerRadius` masking).
    pub fn rounded_rect(
        &mut self,
        center: [f32; 2],
        size: [f32; 2],
        radius: f32,
        top: Colour,
        bottom: Colour,
        blend: Blend,
    ) {
        let hw = size[0] * 0.5;
        let hh = size[1] * 0.5;
        // 1.5px AA margin past the box; MODE_ROUNDED SDF vanishes at d >= 0.375.
        let pad = 1.5;
        let corner = |p: [f32; 2], col: Colour| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [col.r, col.g, col.b, col.a],
            color2: [hw, hh, 0.0, 0.0],
            uv: [0.0; 4],
            aux: [MODE_ROUNDED, radius, 0.0, 0.0],
        };
        self.set_blend(blend);
        self.quad([
            corner([-hw - pad, -hh - pad], top),
            corner([hw + pad, -hh - pad], top),
            corner([hw + pad, hh + pad], bottom),
            corner([-hw - pad, hh + pad], bottom),
        ]);
    }

    /// Rounded rectangle with a vertical top-fade alpha mask across
    /// screen Y `[fade_top_y, fade_bottom_y]` (`0.0` at/above `fade_top_y`,
    /// linear ramp to `1.0` at/below `fade_bottom_y`).
    pub fn rounded_rect_top_fade(
        &mut self,
        center: [f32; 2],
        size: [f32; 2],
        radius: f32,
        colour: Colour,
        fade_top_y: f32,
        fade_bottom_y: f32,
        blend: Blend,
    ) {
        let hw = size[0] * 0.5;
        let hh = size[1] * 0.5;
        let pad = 1.5;
        let top_y = (center[1] - hh - pad).max(fade_top_y - 1.0);
        let bot_y = center[1] + hh + pad;
        if bot_y <= top_y {
            return;
        }
        let local_top = top_y - center[1];
        let local_bot = bot_y - center[1];
        let corner = |px: f32, py: f32| Vertex {
            pos: [center[0] + px, center[1] + py],
            local: [px, py],
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [hw, hh, 0.0, 0.0],
            uv: [0.0; 4],
            aux: [MODE_ROUNDED, radius, fade_top_y, fade_bottom_y],
        };
        self.set_blend(blend);
        self.quad([
            corner(-hw - pad, local_top),
            corner(hw + pad, local_top),
            corner(hw + pad, local_bot),
            corner(-hw - pad, local_bot),
        ]);
    }

    /// Sheared rounded rectangle with top-left origin (`ArgonWedgePiece`:
    /// `Shear = (shear_x, 0)`, `CornerRadius = radius`, vertical gradient).
    /// Matches osu-framework `DrawInfo.ApplyTransform` (`ShearFromLeft(-shear)`):
    /// local `(x, y)` maps to `(top_left.x + x - shear_x * y, top_left.y + y)`.
    pub fn sheared_rounded_rect(
        &mut self,
        top_left: [f32; 2],
        size: [f32; 2],
        shear_x: f32,
        radius: f32,
        top: Colour,
        bottom: Colour,
        blend: Blend,
    ) {
        let hw = size[0] * 0.5;
        let hh = size[1] * 0.5;
        let pad = 1.5;
        let corner = |lx: f32, ly: f32, col: Colour| {
            let x = lx + hw;
            let y = ly + hh;
            Vertex {
                pos: [top_left[0] + x - shear_x * y, top_left[1] + y],
                local: [lx, ly],
                color: [col.r, col.g, col.b, col.a],
                color2: [hw, hh, 0.0, 0.0],
                uv: [0.0; 4],
                aux: [MODE_ROUNDED, radius, 0.0, 0.0],
            }
        };
        self.set_blend(blend);
        self.quad([
            corner(-hw - pad, -hh - pad, top),
            corner(hw + pad, -hh - pad, top),
            corner(hw + pad, hh + pad, bottom),
            corner(-hw - pad, hh + pad, bottom),
        ]);
    }

    /// `ArgonHealthDisplayBackground` (`sh_ArgonBarPathBackground.fs`):
    /// curved track in local virtual coordinates `size_local`, mapped onto
    /// the screen quad `[top_left_screen, top_left_screen + size_screen]`.
    pub fn argon_health_bg(
        &mut self,
        top_left_screen: [f32; 2],
        size_screen: [f32; 2],
        size_local: [f32; 2],
        path_radius: f32,
    ) {
        let [x0, y0] = top_left_screen;
        let [sw, sh] = size_screen;
        let [lw, lh] = size_local;
        let corner = |px: f32, py: f32, lx: f32, ly: f32| Vertex {
            pos: [px, py],
            local: [lx, ly],
            color: [1.0, 1.0, 1.0, 1.0],
            color2: [0.0; 4],
            uv: [lw, lh, 0.0, 1.0],
            aux: [MODE_ARGON_BAR_BG, path_radius, 0.0, 0.0],
        };
        self.set_blend(Blend::Alpha);
        self.quad([
            corner(x0, y0, 0.0, 0.0),
            corner(x0 + sw, y0, lw, 0.0),
            corner(x0 + sw, y0 + sh, lw, lh),
            corner(x0, y0 + sh, 0.0, lh),
        ]);
    }

    /// `ArgonHealthDisplayBar` (`sh_ArgonBarPath.fs`): curved health/glow
    /// segment over `progress_range` in local virtual coordinates `size_local`,
    /// with horizontal vertex-alpha gradient `[alpha_left .. alpha_right]`.
    #[allow(clippy::too_many_arguments)]
    pub fn argon_health_bar(
        &mut self,
        top_left_screen: [f32; 2],
        size_screen: [f32; 2],
        size_local: [f32; 2],
        progress_range: [f32; 2],
        path_radius: f32,
        glow_portion: f32,
        bar_colour: Colour,
        glow_colour: Colour,
        alpha_left: f32,
        alpha_right: f32,
        blend: Blend,
    ) {
        let [x0, y0] = top_left_screen;
        let [sw, sh] = size_screen;
        let [lw, lh] = size_local;
        let corner = |px: f32, py: f32, lx: f32, ly: f32, va: f32| Vertex {
            pos: [px, py],
            local: [lx, ly],
            color: [bar_colour.r, bar_colour.g, bar_colour.b, bar_colour.a],
            color2: [glow_colour.r, glow_colour.g, glow_colour.b, glow_colour.a],
            uv: [lw, lh, progress_range[0], progress_range[1]],
            aux: [MODE_ARGON_BAR, path_radius, glow_portion, va],
        };
        self.set_blend(blend);
        self.quad([
            corner(x0, y0, 0.0, 0.0, alpha_left),
            corner(x0 + sw, y0, lw, 0.0, alpha_right),
            corner(x0 + sw, y0 + sh, lw, lh, alpha_right),
            corner(x0, y0 + sh, 0.0, lh, alpha_left),
        ]);
    }

    /// Circular Flashlight overlay (`sh_Flashlight.h` + `sh_CircularFlashlight.fs`).
    pub fn flashlight(
        &mut self,
        screen_w: f32,
        screen_h: f32,
        pos_px: [f32; 2],
        radius_px: f32,
        smoothness: f32,
        dim: f32,
    ) {
        let corner = |px: f32, py: f32| Vertex {
            pos: [px, py],
            local: [px - pos_px[0], py - pos_px[1]],
            color: [0.0, 0.0, 0.0, 1.0],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_FLASHLIGHT, radius_px, smoothness, dim],
        };
        self.set_blend(Blend::Alpha);
        self.quad([
            corner(0.0, 0.0),
            corner(screen_w, 0.0),
            corner(screen_w, screen_h),
            corner(0.0, screen_h),
        ]);
    }

    /// Filled disc with vertical gradient.
    pub fn disc(&mut self, center: [f32; 2], radius: f32, top: Colour, bottom: Colour, blend: Blend) {
        let r = radius + 1.5;
        let corner = |p: [f32; 2], col: Colour| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [col.r, col.g, col.b, col.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_DISC, radius, 0.0, 0.0],
        };
        self.set_blend(blend);
        self.quad([
            corner([-r, -r], top),
            corner([r, -r], top),
            corner([r, r], bottom),
            corner([-r, r], bottom),
        ]);
    }

    /// Additive radial glow (approximation of osu! edge-effect glow).
    pub fn glow(&mut self, center: [f32; 2], radius: f32, colour: Colour) {
        let corner = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_GLOW, radius, 0.0, 0.0],
        };
        self.set_blend(Blend::Additive);
        self.quad([
            corner([-radius, -radius]),
            corner([radius, -radius]),
            corner([radius, radius]),
            corner([-radius, radius]),
        ]);
    }

    /// Additive ring-shaped glow: brightness peaks at `ring_radius` and
    /// falls off over `extent` in both directions (like a framework
    /// EdgeEffect glow around a circle's edge - the centre stays dark).
    #[allow(dead_code)]
    pub fn glow_ring(&mut self, center: [f32; 2], ring_radius: f32, extent: f32, colour: Colour) {
        let r = ring_radius + extent + 1.5;
        let corner = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_GLOWRING, ring_radius, extent, 0.0],
        };
        self.set_blend(Blend::Additive);
        self.quad([
            corner([-r, -r]),
            corner([r, -r]),
            corner([r, r]),
            corner([-r, r]),
        ]);
    }

    /// Framework EdgeEffect with `Hollow = false` (e.g. lazer's
    /// `FlashPiece`): full brightness inside `inner_radius`, then a
    /// quadratic falloff `((inner + extent - d) / extent)^2` outward to
    /// `inner_radius + extent`. Drawn additively.
    ///
    /// This is the opposite of an edge-effect *shadow*. A shadow inflates
    /// the shape by `Radius` and fades from the original edge outward
    /// (`sh_Masking.h`: `min(fadeStart - dist, 1)` then `pow(_, 2)`), so
    /// the interior is the brightest and the rim is the glow.
    pub fn glow_fill(&mut self, center: [f32; 2], inner_radius: f32, extent: f32, colour: Colour) {
        let r = inner_radius + extent + 1.5;
        let corner = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_GLOWFILL, inner_radius, extent, 0.0],
        };
        self.set_blend(Blend::Additive);
        self.quad([
            corner([-r, -r]),
            corner([r, -r]),
            corner([r, r]),
            corner([-r, r]),
        ]);
    }

    /// `EdgeEffectType.Shadow`, `Hollow = false`, clipped by the container
    /// that owns it (`CompositeDrawable.DrawNode.drawEdgeEffect`).
    ///
    /// The shadow rect is the circle inflated by `blur`. Its masking alpha
    /// is `pow(min(1 - (d - radius) / blur, 1), 2)`: 1 at the original
    /// edge, falling to 0 one blur-radius further out. The container then
    /// masks that to the circle, so what remains is the inside of the disc
    /// -full colour through the middle, softening toward the rim, and
    /// nothing past it. The quad is clipped to the circle; the inflated
    /// part is discarded by the mask.
    pub fn clipped_shadow(&mut self, center: [f32; 2], radius: f32, blur: f32, colour: Colour) {
        let r = radius + 1.5;
        let corner = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_SHADOW, radius, blur.max(0.001), 0.0],
        };
        // Shadow blends with Mixture, not Additive (`EdgeEffectType.Shadow`).
        self.set_blend(Blend::Alpha);
        self.quad([
            corner([-r, -r]),
            corner([r, -r]),
            corner([r, r]),
            corner([-r, r]),
        ]);
    }

    /// Exact `sh_CircularProgress.fs` band (with `RoundedCaps`), in screen
    /// space. `size` is the drawable's screen size, `inner_radius` the
    /// CircularProgress `InnerRadius` fraction, `progress` 0..1, and the
    /// sector runs clockwise from `start_angle` (radians, 0 = +x) over
    /// `span`.
    pub fn circular_progress(
        &mut self,
        center: [f32; 2],
        size: f32,
        inner_radius: f32,
        progress: f32,
        start_angle: f32,
        span: f32,
        colour: Colour,
        blend: Blend,
    ) {
        let half = size * 0.5 + 2.0;
        self.quad_local(
            center,
            [half, half],
            0.0,
            colour,
            [MODE_CIRC_PROGRESS, size, inner_radius, progress],
            [start_angle, span, 0.0, 0.0],
            [0.0; 4],
            blend,
        );
    }

    /// `sh_SpinnerGlow.fs` around the same CircularProgress shape: samples
    /// the 1x107 `spinner-glow` ramp along the distance field and adds it
    /// with `BlendingParameters.Additive`. `glow_rel` is the framework's
    /// `Blur.KernelSize(50) / DrawSize.X`.
    #[allow(clippy::too_many_arguments)]
    pub fn spinner_glow(
        &mut self,
        atlas: &Atlas,
        center: [f32; 2],
        size: f32,
        inner_radius: f32,
        progress: f32,
        start_angle: f32,
        span: f32,
        glow_rel: f32,
        colour: Colour,
    ) {
        let rect = atlas.region_rect(Region::SpinnerGlow);
        let u = (rect.x0 + rect.x1) * 0.5 / atlas.width as f32;
        let v0 = rect.y0 / atlas.height as f32;
        let v1 = rect.y1 / atlas.height as f32;
        let half = size * 0.5 + glow_rel * size + 2.0;
        self.quad_local(
            center,
            [half, half],
            0.0,
            colour,
            [MODE_SPINNER_GLOW, size, inner_radius, progress],
            [start_angle, span, glow_rel, 0.0],
            [u, v0, 0.0, v1],
            Blend::Additive,
        );
    }

    /// `EdgeEffectType.Shadow` of a rounded rectangle (Mixture), drawn the
    /// way `CompositeDrawableDrawNode.drawEdgeEffect` does: the shadow is
    /// the masking shape inflated by `blur`, solid inside the original
    /// shape and fading `pow(1 - d / blur, 2)` outward. It is NOT clipped
    /// to the shape. `corner` = shape corner radius; for a circle pass the
    /// radius as both half extents and corner.
    pub fn edge_shadow_rrect(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        corner: f32,
        blur: f32,
        rotation_deg: f32,
        colour: Colour,
    ) {
        let blur = blur.max(0.001);
        let pad = 1.5;
        self.quad_local(
            center,
            [half[0] + blur + pad, half[1] + blur + pad],
            rotation_deg,
            colour,
            [MODE_RRECT_SHADOW, half[0], half[1], corner.max(0.0)],
            [blur, 0.0, 0.0, 0.0],
            [0.0; 4],
            Blend::Alpha,
        );
    }

    /// `BorderThickness` band inside a rounded rectangle (the SpinnerTick
    /// outline): the outer shape minus the same shape inset by `width`.
    pub fn rrect_border(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        corner: f32,
        width: f32,
        rotation_deg: f32,
        colour: Colour,
    ) {
        let pad = 1.5;
        self.quad_local(
            center,
            [half[0] + pad, half[1] + pad],
            rotation_deg,
            colour,
            [MODE_RRECT_BORDER, half[0], half[1], corner.max(0.0)],
            [width.max(0.001), 0.0, 0.0, 0.0],
            [0.0; 4],
            Blend::Alpha,
        );
    }

    /// Quad with per-vertex local coordinates (used by the SDF modes that
    /// need a rotation) - `local` is the unrotated offset from `center`.
    fn quad_local(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        rotation_deg: f32,
        colour: Colour,
        aux: [f32; 4],
        color2: [f32; 4],
        uv: [f32; 4],
        blend: Blend,
    ) {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        let pt = |lx: f32, ly: f32| {
            [center[0] + lx * c - ly * s, center[1] + lx * s + ly * c]
        };
        let mk = |lx: f32, ly: f32| Vertex {
            pos: pt(lx, ly),
            local: [lx, ly],
            color: [colour.r, colour.g, colour.b, colour.a],
            color2,
            uv,
            aux,
        };
        self.set_blend(blend);
        self.quad([
            mk(-half[0], -half[1]),
            mk(half[0], -half[1]),
            mk(half[0], half[1]),
            mk(-half[0], half[1]),
        ]);
    }

    /// Capsule (thick line with round caps) between two points.
    pub fn capsule(&mut self, p0: [f32; 2], p1: [f32; 2], radius: f32, colour: Colour, blend: Blend) {
        self.capsule_gradient(p0, p1, radius, colour, colour, blend);
    }
    /// Capsule with a colour gradient across its local y axis (perpendicular
    /// to the segment), like a GradientVertical fill on a rotated drawable
    /// (lazer's ArgonFollowPoint chevrons).
    /// Capsule from `p0` to `p1` with an axial colour gradient (`c0` at `p0`,
    /// `c1` at `p1`).
    pub fn capsule_gradient(
        &mut self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius: f32,
        c0: Colour,
        c1: Colour,
        blend: Blend,
    ) {
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            self.disc(p0, radius, c0, c1, blend);
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        let half = len * 0.5;
        let pad = radius + 1.5;
        // Local space: x along the segment, y across. The corner transform
        // maps local.x to (c, s) - that must be the SEGMENT direction
        // (ux, uy), with (-s, c) = (-uy, ux) as the perpendicular. Binding
        // s to -uy here would mirror the capsule about its own horizontal
        // midline (directions render flipped).
        let (s, c) = (uy, ux);
        let center = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
        let corner = |lx: f32, ly: f32, col: Colour| Vertex {
            pos: [center[0] + lx * c - ly * s, center[1] + lx * s + ly * c],
            local: [lx, ly],
            color: [col.r, col.g, col.b, col.a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_CAPSULE, half, radius, 0.0],
        };
        self.set_blend(blend);
        self.quad([
            corner(-half - pad, -pad, c0),
            corner(half + pad, -pad, c1),
            corner(half + pad, pad, c1),
            corner(-half - pad, pad, c0),
        ]);
    }

    /// Single-quad FontAwesome `ChevronRight` SDF centred at `center`,
    /// pointing along `rotation_deg` (degrees, screen space Y-down, 0 = +x).
    /// `hl` = 45-degree arm half-length, `hw` = stroke half-width,
    /// `rc` = corner rounding radius (`<= min(hw, hl)`), `grad_half_h` =
    /// half-span of the vertical sRGB gradient (`local.y = -grad_half_h`
    /// -> `top`, `+grad_half_h` -> `bottom`).
    #[allow(clippy::too_many_arguments)]
    pub fn chevron(
        &mut self,
        center: [f32; 2],
        rotation_deg: f32,
        hl: f32,
        hw: f32,
        rc: f32,
        grad_half_h: f32,
        top: Colour,
        bottom: Colour,
        blend: Blend,
    ) {
        self.chevron_scaled(
            center,
            rotation_deg,
            hl,
            hw,
            rc,
            grad_half_h,
            [1.0, 1.0],
            top,
            bottom,
            blend,
        );
    }

    /// Like [`Self::chevron`], with anisotropic local scale `scale_xy`
    /// (used by `ArgonSliderBall` `AngleRight` with `Scale = (0.6, 0.8)`).
    #[allow(clippy::too_many_arguments)]
    pub fn chevron_scaled(
        &mut self,
        center: [f32; 2],
        rotation_deg: f32,
        hl: f32,
        hw: f32,
        rc: f32,
        grad_half_h: f32,
        scale_xy: [f32; 2],
        top: Colour,
        bottom: Colour,
        blend: Blend,
    ) {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        let sx = scale_xy[0].max(1e-4);
        let sy = scale_xy[1].max(1e-4);
        let hx = (hl + hw) * std::f32::consts::FRAC_1_SQRT_2 * sx + 1.5;
        let hy = hl * std::f32::consts::SQRT_2 * sy + 1.5;
        let rc = rc.clamp(0.0, hw.min(hl));
        let gh = grad_half_h.max(0.001);
        let corner = |lx: f32, ly: f32| Vertex {
            pos: [center[0] + lx * c - ly * s, center[1] + lx * s + ly * c],
            local: [lx, ly],
            color: [top.r, top.g, top.b, top.a],
            color2: [bottom.r, bottom.g, bottom.b, bottom.a],
            uv: [gh, 1.0 / sx, 1.0 / sy, 0.0],
            aux: [MODE_CHEVRON, hl, hw, rc],
        };
        self.set_blend(blend);
        self.quad([
            corner(-hx, -hy),
            corner(hx, -hy),
            corner(hx, hy),
            corner(-hx, hy),
        ]);
    }

    /// Arc of a ring between two angles (degrees, screen space, 0 = +x, y down).
    /// `thickness` is a band CENTRED on `radius` (the fragment test is
    /// `|d - radius| <= thickness / 2`), so the quad must extend to
    /// `radius + thickness / 2` - not just the radius - or the outer half
    /// of the band gets clipped away. Square caps.
    pub fn arc(
        &mut self,
        center: [f32; 2],
        radius: f32,
        thickness: f32,
        a0: f32,
        a1: f32,
        colour: Colour,
        blend: Blend,
    ) {
        let r_out = radius + thickness * 0.5 + 1.5;
        let mk = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [a1.to_radians(), 0.0, 0.0, 0.0],
            uv: [0.0; 4],
            aux: [MODE_ARC, radius, thickness, a0.to_radians()],
        };
        self.set_blend(blend);
        self.quad([
            mk([-r_out, -r_out]),
            mk([r_out, -r_out]),
            mk([r_out, r_out]),
            mk([-r_out, r_out]),
        ]);
    }

    /// `CircularProgress` with `RoundedCaps`: the ring band of [`Self::arc`]
    /// plus a disc cap (radius `thickness / 2`) centred on the band at each
    /// end angle. A zero span draws exactly one disc, which is how the two
    /// mirrored side bars meet at 12 o'clock and 6 o'clock.
    pub fn arc_round(
        &mut self,
        center: [f32; 2],
        radius: f32,
        thickness: f32,
        a0: f32,
        a1: f32,
        colour: Colour,
        blend: Blend,
    ) {
        let r_out = radius + thickness * 0.5 + 1.5;
        let mk = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [a1.to_radians(), 0.0, 0.0, 0.0],
            uv: [0.0; 4],
            aux: [MODE_ARC_ROUND, radius, thickness, a0.to_radians()],
        };
        self.set_blend(blend);
        self.quad([
            mk([-r_out, -r_out]),
            mk([r_out, -r_out]),
            mk([r_out, r_out]),
            mk([-r_out, r_out]),
        ]);
    }

    /// `EdgeEffectType.Glow` drawn around a round-capped arc and clipped by
    /// that arc's alpha (`CompositeDrawable.DrawNode.drawEdgeEffect`).
    ///
    /// The effect rect is the arc inflated by `glow`. Its masking alpha is
    /// `pow(min(fadeStart - dist, 1), 2)` measured from the inflated edge,
    /// which is the arc's own coverage once the glow radius is subtracted.
    /// The arc then masks the result, so the glow is full inside the band
    /// and falls off over `glow` px past the band and past each round cap.
    pub fn arc_glow(
        &mut self,
        center: [f32; 2],
        radius: f32,
        thickness: f32,
        a0: f32,
        a1: f32,
        glow: f32,
        colour: Colour,
    ) {
        let r_out = radius + thickness * 0.5 + glow + 1.5;
        let mk = |p: [f32; 2]| Vertex {
            pos: [center[0] + p[0], center[1] + p[1]],
            local: p,
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [a1.to_radians(), glow.max(0.001), 0.0, 0.0],
            uv: [0.0; 4],
            aux: [MODE_ARC_GLOW, radius, thickness, a0.to_radians()],
        };
        self.set_blend(Blend::Additive);
        self.quad([
            mk([-r_out, -r_out]),
            mk([r_out, -r_out]),
            mk([r_out, r_out]),
            mk([-r_out, r_out]),
        ]);
    }

    /// Flat-colour triangle fan (screen-space points).
    pub fn polygon(&mut self, points: &[[f32; 2]], colour: Colour, blend: Blend) {
        self.set_blend(blend);
        for i in 1..points.len() - 1 {
            let mk = |p: [f32; 2]| Vertex {
                pos: p,
                local: [0.0; 2],
                color: [colour.r, colour.g, colour.b, colour.a],
                color2: [0.0; 4],
                uv: [0.0; 4],
                aux: [MODE_FLAT, 0.0, 0.0, 0.0],
            };
            self.tri([mk(points[0]), mk(points[i]), mk(points[i + 1])]);
        }
    }

    /// Radial cap disc: body colour inside, border band of `border` px at
    /// the rim (slider end caps).
    pub fn cap_disc(
        &mut self,
        centre: [f32; 2],
        radius: f32,
        border: f32,
        body: Colour,
        border_col: Colour,
        blend: Blend,
    ) {
        let r = radius + 1.5;
        let corner = |p: [f32; 2]| Vertex {
            pos: [centre[0] + p[0], centre[1] + p[1]],
            local: p,
            color: [body.r, body.g, body.b, body.a],
            color2: [border_col.r, border_col.g, border_col.b, border_col.a],
            uv: [0.0; 4],
            aux: [MODE_CAPDISC, radius, border, 0.0],
        };
        self.set_blend(blend);
        self.quad([
            corner([-r, -r]),
            corner([r, -r]),
            corner([r, r]),
            corner([-r, r]),
        ]);
    }

    /// Quad with per-vertex colours (flat coverage; edges come from the
    /// SDF primitives around it).
    pub fn quad_gradient(&mut self, pts: &[[f32; 2]; 4], cols: [Colour; 4], blend: Blend) {
        let mk = |i: usize| Vertex {
            pos: pts[i],
            local: [0.0; 2],
            color: [cols[i].r, cols[i].g, cols[i].b, cols[i].a],
            color2: [0.0; 4],
            uv: [0.0; 4],
            aux: [MODE_FLAT, 0.0, 0.0, 0.0],
        };
        self.set_blend(blend);
        self.quad(std::array::from_fn(mk));
    }

    /// Thick polyline with a border band (slider body), stroked as ONE
    /// continuous strip with proper miter joins (offset scaled by
    /// 1/cos(half-angle), clamped). Consecutive quads share their mitre
    /// edges exactly: no interior overlaps, so translucent fades never
    /// double-composite (no ghosting), and the width stays correct around
    /// corners.
    pub fn stroke_band(
        &mut self,
        points: &[[f32; 2]],
        half_width: f32,
        portion: f32,
        body: Colour,
        border: Colour,
        alpha: f32,
    ) {
        let n = points.len();
        if n < 2 {
            return;
        }
        self.set_blend(Blend::Alpha);

        let cbody = [body.r, body.g, body.b, body.a * alpha];
        let cborder = [border.r, border.g, border.b, border.a * alpha];

        // Per-vertex left/right offsets (mitre).
        let mut left: Vec<[f32; 2]> = Vec::with_capacity(n);
        let mut right: Vec<[f32; 2]> = Vec::with_capacity(n);
        for i in 0..n {
            let p = points[i];
            let (d1, d2) = if i == 0 {
                (None, seg_dir(points[0], points[1]))
            } else if i == n - 1 {
                (seg_dir(points[n - 2], points[n - 1]), None)
            } else {
                (seg_dir(points[i - 1], points[i]), seg_dir(points[i], points[i + 1]))
            };
            let (mx, my, scale) = match (d1, d2) {
                (Some(a), Some(b)) => {
                    let n1 = [-a.1, a.0];
                    let n2 = [-b.1, b.0];
                    let mut mx = n1[0] + n2[0];
                    let mut my = n1[1] + n2[1];
                    let l = (mx * mx + my * my).sqrt();
                    if l < 1e-5 {
                        // Near-reversal: fall back to the segment normal.
                        (n1[0], n1[1], 1.0)
                    } else {
                        mx /= l;
                        my /= l;
                        let cos_half = (mx * n1[0] + my * n1[1]).abs().max(0.35);
                        (mx, my, 1.0 / cos_half)
                    }
                }
                (Some(a), None) => (-a.1, a.0, 1.0),
                (None, Some(b)) => (-b.1, b.0, 1.0),
                (None, None) => (0.0, 0.0, 1.0),
            };
            let off = half_width * scale;
            left.push([p[0] + mx * off, p[1] + my * off]);
            right.push([p[0] - mx * off, p[1] - my * off]);
        }

        for i in 0..n - 1 {
            let base = self.vertices.len() as u32;
            let mut push = |pos: [f32; 2], t: f32| {
                self.vertices.push(Vertex {
                    pos,
                    local: [0.0; 2],
                    color: cbody,
                    color2: cborder,
                    uv: [0.0; 4],
                    aux: [MODE_STROKE, t, portion, 0.0],
                });
            };
            push(right[i], -1.0);
            push(left[i], 1.0);
            push(left[i + 1], 1.0);
            push(right[i + 1], -1.0);
            self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            self.run_len += 6;
        }

        // Round joins at sharp corners: the clamped miter leaves a wedge
        // gap on reversals, bridge it with a join disc (border rim + body).
        let border_w = half_width * portion;
        for i in 1..n - 1 {
            let (Some(d1), Some(d2)) = (seg_dir(points[i - 1], points[i]), seg_dir(points[i], points[i + 1])) else {
                continue;
            };
            let turn = d1.0 * d2.0 + d1.1 * d2.1; // cos(turn angle)
            if turn < 0.55 {
                let body_c = Colour { r: cbody[0], g: cbody[1], b: cbody[2], a: cbody[3] };
                let border_c = Colour { r: cborder[0], g: cborder[1], b: cborder[2], a: cborder[3] };
                self.cap_disc(points[i], half_width, border_w, body_c, border_c, Blend::Alpha);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// TTF/OTF fonts (Exo 2): rasterised into the atlas at startup
// ---------------------------------------------------------------------------

/// Em size classes rasterised per glyph; small text gets its own bitmaps so
/// thin strokes survive downsampling.
pub const TTF_CLASSES: [u32; 3] = [24, 48, 96];

const TTF_CHARS: &[char] = &[
    ' ', '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?',
    '@', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O',
    'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '[', '\\', ']', '^', '_',
    '`', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o',
    'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', '{', '|', '}', '~',
];

#[derive(Clone, Copy)]
pub struct TtfGlyph {
    pub rect: Rect,
    /// Ink box size in raster px.
    pub w: f32,
    pub h: f32,
    /// Offset from pen origin to ink top-left (raster px, y down from the
    /// glyph's baseline box).
    pub xoff: f32,
    pub yoff: f32,
    /// Horizontal advance (raster px at this em).
    pub advance: f32,
}

#[derive(Clone)]
pub struct TtfFont {
    /// (char, em) -> glyph.
    pub glyphs: HashMap<(char, u32), TtfGlyph>,
    /// Optional OpenType `ss01` / `TorusAlternate` overrides for (char, em).
    pub alt_glyphs: HashMap<(char, u32), TtfGlyph>,
    /// (ascent, descent) at em 100.
    pub metrics: (f32, f32),
}

fn read_be_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let b: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_be_bytes(b))
}

fn read_be_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let b: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(b))
}

fn parse_gsub_coverage(bytes: &[u8], cov_off: usize) -> Vec<u16> {
    let mut out = Vec::new();
    match read_be_u16(bytes, cov_off) {
        Some(1) => {
            let count = read_be_u16(bytes, cov_off + 2).unwrap_or(0) as usize;
            for i in 0..count {
                if let Some(gid) = read_be_u16(bytes, cov_off + 4 + i * 2) {
                    out.push(gid);
                }
            }
        }
        Some(2) => {
            let count = read_be_u16(bytes, cov_off + 2).unwrap_or(0) as usize;
            for i in 0..count {
                let rec = cov_off + 4 + i * 6;
                let (Some(start), Some(end)) = (read_be_u16(bytes, rec), read_be_u16(bytes, rec + 2)) else {
                    break;
                };
                if end >= start {
                    for gid in start..=end {
                        out.push(gid);
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Parses OpenType `GSUB` `ss01` (falling back to `salt`) single-glyph
/// substitutions from an OTF/TTF binary (`base_gid -> alt_gid`).
pub fn parse_gsub_ss01(bytes: &[u8]) -> HashMap<u16, u16> {
    let mut map = HashMap::new();
    let Some(sfnt) = read_be_u32(bytes, 0) else { return map };
    if sfnt != 0x0001_0000 && sfnt != u32::from_be_bytes(*b"OTTO") && sfnt != u32::from_be_bytes(*b"true") {
        return map;
    }
    let Some(num_tables) = read_be_u16(bytes, 4) else { return map };
    let mut gsub_off = None;
    for i in 0..num_tables as usize {
        let rec = 12 + i * 16;
        if bytes.get(rec..rec + 4) == Some(b"GSUB") {
            gsub_off = read_be_u32(bytes, rec + 8).map(|v| v as usize);
            break;
        }
    }
    let Some(gsub) = gsub_off else { return map };
    let (Some(fl_rel), Some(ll_rel)) = (read_be_u16(bytes, gsub + 6), read_be_u16(bytes, gsub + 8)) else {
        return map;
    };
    let fl = gsub + fl_rel as usize;
    let ll = gsub + ll_rel as usize;
    let Some(feat_count) = read_be_u16(bytes, fl) else { return map };

    let collect_tag = |tag: &[u8; 4]| -> Vec<u16> {
        let mut lookups = Vec::new();
        for i in 0..feat_count as usize {
            let rec = fl + 2 + i * 6;
            if bytes.get(rec..rec + 4) != Some(tag.as_slice()) {
                continue;
            }
            let Some(ft_rel) = read_be_u16(bytes, rec + 4) else { continue };
            let ft = fl + ft_rel as usize;
            let count = read_be_u16(bytes, ft + 2).unwrap_or(0) as usize;
            for j in 0..count {
                if let Some(idx) = read_be_u16(bytes, ft + 4 + j * 2) {
                    lookups.push(idx);
                }
            }
        }
        lookups
    };

    let mut lookup_indices = collect_tag(b"ss01");
    if lookup_indices.is_empty() {
        lookup_indices = collect_tag(b"salt");
    }
    if lookup_indices.is_empty() {
        return map;
    }

    let Some(lookup_count) = read_be_u16(bytes, ll) else { return map };
    for idx in lookup_indices {
        if idx >= lookup_count {
            continue;
        }
        let Some(lk_rel) = read_be_u16(bytes, ll + 2 + idx as usize * 2) else { continue };
        let lk = ll + lk_rel as usize;
        let Some(lk_type) = read_be_u16(bytes, lk) else { continue };
        let Some(sub_count) = read_be_u16(bytes, lk + 4) else { continue };
        for s in 0..sub_count as usize {
            let Some(st_rel) = read_be_u16(bytes, lk + 6 + s * 2) else { continue };
            let mut st = lk + st_rel as usize;
            let mut eff_type = lk_type;
            if eff_type == 7 && read_be_u16(bytes, st) == Some(1) {
                let (Some(ext_type), Some(ext_rel)) = (read_be_u16(bytes, st + 2), read_be_u32(bytes, st + 4)) else {
                    continue;
                };
                eff_type = ext_type;
                st += ext_rel as usize;
            }
            if eff_type != 1 {
                continue;
            }
            let (Some(fmt), Some(cov_rel)) = (read_be_u16(bytes, st), read_be_u16(bytes, st + 2)) else {
                continue;
            };
            let covered = parse_gsub_coverage(bytes, st + cov_rel as usize);
            match fmt {
                1 => {
                    let Some(delta_u) = read_be_u16(bytes, st + 4) else { continue };
                    let delta = delta_u as i16 as i32;
                    for gid in covered {
                        let alt = (gid as i32 + delta).clamp(0, u16::MAX as i32) as u16;
                        if alt != 0 && alt != gid {
                            map.insert(gid, alt);
                        }
                    }
                }
                2 => {
                    let count = read_be_u16(bytes, st + 4).unwrap_or(0) as usize;
                    for (i, &gid) in covered.iter().enumerate() {
                        if i >= count {
                            break;
                        }
                        if let Some(alt) = read_be_u16(bytes, st + 6 + i * 2) {
                            if alt != 0 && alt != gid {
                                map.insert(gid, alt);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    map
}

fn rasterize_glyph(
    font: &ab_glyph::FontArc,
    scale: ab_glyph::PxScale,
    scaled: ab_glyph::PxScaleFont<&ab_glyph::FontArc>,
    gid: ab_glyph::GlyphId,
) -> Option<(TtfGlyph, Option<Image>)> {
    let glyph = gid.with_scale_and_position(scale, ab_glyph::Point { x: 0.0, y: 0.0 });
    let advance = scaled.h_advance(gid);
    let Some(outlined) = font.outline_glyph(glyph) else {
        return Some((
            TtfGlyph {
                rect: Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 },
                w: 0.0,
                h: 0.0,
                xoff: 0.0,
                yoff: 0.0,
                advance,
            },
            None,
        ));
    };

    // NOTE: ab_glyph bounds are y-up around the baseline, so min.y is NEGATIVE
    // for glyphs above it. Casts to u32 happen only after positive extents.
    let bounds = outlined.px_bounds();
    let w = (bounds.max.x - bounds.min.x).ceil().max(1.0) as u32;
    let h = (bounds.max.y - bounds.min.y).ceil().max(1.0) as u32;
    if w > 512 || h > 512 {
        return None;
    }

    let mut coverage = vec![0f32; (w * h) as usize];
    outlined.draw(|x, y, v| {
        let idx = y as usize * w as usize + x as usize;
        if idx < coverage.len() {
            coverage[idx] = v;
        }
    });

    let mut rgba = Vec::with_capacity(coverage.len() * 4);
    for v in coverage {
        let a = v.clamp(0.0, 1.0);
        rgba.extend_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
    }

    Some((
        TtfGlyph {
            rect: Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 },
            w: w as f32,
            h: h as f32,
            xoff: bounds.min.x,
            yoff: bounds.min.y,
            advance,
        },
        Some(Image { width: w, height: h, rgba }),
    ))
}

impl TtfFont {
    pub fn rasterize(bytes: &[u8], weight: u8) -> (TtfFont, Vec<(Region, Image)>) {
        Self::rasterize_with_alt(bytes, None, weight)
    }

    /// Rasterizes base glyphs plus `OsuFont.TorusAlternate` overrides (either from
    /// explicit `alt_bytes` or `GSUB` `ss01` inside `bytes`).
    pub fn rasterize_with_alt(
        bytes: &[u8],
        alt_bytes: Option<&[u8]>,
        weight: u8,
    ) -> (TtfFont, Vec<(Region, Image)>) {
        let font = ab_glyph::FontArc::try_from_vec(bytes.to_vec()).expect("load ttf");
        let alt_font = alt_bytes.and_then(|ab| ab_glyph::FontArc::try_from_vec(ab.to_vec()).ok());
        let ss01 = if alt_font.is_none() { parse_gsub_ss01(bytes) } else { HashMap::new() };

        let mut glyphs = HashMap::new();
        let mut alt_glyphs = HashMap::new();
        let mut images = Vec::new();
        let m100 = font.as_scaled(100.0f32);
        let metrics = (m100.ascent(), m100.descent());
        let alt_weight = weight.saturating_add(10);

        for &em in &TTF_CLASSES {
            let scale = ab_glyph::PxScale::from(em as f32);
            let scaled = font.as_scaled(scale);
            let alt_scaled = alt_font.as_ref().map(|af| af.as_scaled(scale));
            for &c in TTF_CHARS {
                let gid = match font.glyph_id(c) {
                    g if g.0 != 0 => g,
                    _ => continue,
                };
                let Some((g, img)) = rasterize_glyph(&font, scale, scaled, gid) else {
                    continue;
                };
                glyphs.insert((c, em), g);
                if let Some(im) = img {
                    images.push((Region::Glyph { weight, c, em }, im));
                }

                if let (Some(af), Some(ascaled)) = (alt_font.as_ref(), alt_scaled) {
                    let agid = af.glyph_id(c);
                    if agid.0 != 0 {
                        if let Some((ag, aimg)) = rasterize_glyph(af, scale, ascaled, agid) {
                            alt_glyphs.insert((c, em), ag);
                            if let Some(aim) = aimg {
                                images.push((Region::Glyph { weight: alt_weight, c, em }, aim));
                            }
                        }
                    }
                } else if let Some(&alt_gid_u16) = ss01.get(&gid.0) {
                    if let Some((ag, aimg)) = rasterize_glyph(&font, scale, scaled, ab_glyph::GlyphId(alt_gid_u16)) {
                        alt_glyphs.insert((c, em), ag);
                        if let Some(aim) = aimg {
                            images.push((Region::Glyph { weight: alt_weight, c, em }, aim));
                        }
                    }
                }
            }
        }

        (TtfFont { glyphs, alt_glyphs, metrics }, images)
    }

    /// Patches glyph uv rects after the atlas is built.
    pub fn patch_rects(&mut self, atlas: &Atlas, weight: u8) {
        let alt_weight = weight.saturating_add(10);
        for ((c, em), g) in self.glyphs.iter_mut() {
            let region = Region::Glyph { weight, c: *c, em: *em };
            if let Some(r) = atlas.rects.get(&region) {
                g.rect = *r;
            }
        }
        for ((c, em), g) in self.alt_glyphs.iter_mut() {
            let region = Region::Glyph { weight: alt_weight, c: *c, em: *em };
            if let Some(r) = atlas.rects.get(&region) {
                g.rect = *r;
            }
        }
    }

    pub fn class_for(size_px: f32) -> u32 {
        // Pick the smallest class that is >= the requested size, else the
        // largest (downscale beats heavy upscale beyond 2x).
        if size_px <= 24.0 {
            24
        } else if size_px <= 48.0 {
            48
        } else {
            96
        }
    }

    /// Returns `true` when the font has wide extended display proportions like
    /// Venera (`S` advance > 1.15x cap ink height; Venera-500 is ~1.38, Exo 2 / Torus ~0.85).
    pub fn is_wide_numeric(&self) -> bool {
        let (w, top, bot) = ttf_measure(self, "S", 100.0, 0.0);
        let h = (bot - top).max(1.0);
        w > h * 1.15
    }
}

/// Expands a polyline with circular corner fillets of radius `corner_r`
/// into fine sub-segments for crisp rounded-segment SDF rendering.
fn expand_rounded_poly(pts: &[[f32; 2]], closed: bool, corner_r: f32) -> Vec<([f32; 2], [f32; 2])> {
    let mut segs = Vec::new();
    let n = pts.len();
    if n < 2 {
        return segs;
    }

    let corner_arc = |prev: [f32; 2], cur: [f32; 2], next: [f32; 2]| -> ([f32; 2], [f32; 2], Vec<[f32; 2]>) {
        let v1 = [prev[0] - cur[0], prev[1] - cur[1]];
        let v2 = [next[0] - cur[0], next[1] - cur[1]];
        let l1 = v1[0].hypot(v1[1]);
        let l2 = v2[0].hypot(v2[1]);
        if l1 < 1e-4 || l2 < 1e-4 || corner_r <= 0.5 {
            return (cur, cur, vec![cur]);
        }
        let u1 = [v1[0] / l1, v1[1] / l1];
        let u2 = [v2[0] / l2, v2[1] / l2];
        let dot = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
        let theta = dot.acos();
        if theta < 0.08 || (std::f32::consts::PI - theta).abs() < 0.08 {
            return (cur, cur, vec![cur]);
        }
        let tan_half = (theta * 0.5).tan().max(1e-4);
        let max_trim = (l1.min(l2) * 0.45).max(0.0);
        let trim = (corner_r / tan_half).min(max_trim);
        let r = trim * tan_half;
        let t1 = [cur[0] + u1[0] * trim, cur[1] + u1[1] * trim];
        let t2 = [cur[0] + u2[0] * trim, cur[1] + u2[1] * trim];

        let bis_x = u1[0] + u2[0];
        let bis_y = u1[1] + u2[1];
        let bis_l = bis_x.hypot(bis_y).max(1e-5);
        let dist_c = (r * r + trim * trim).sqrt();
        let center = [cur[0] + (bis_x / bis_l) * dist_c, cur[1] + (bis_y / bis_l) * dist_c];

        let a1 = (t1[1] - center[1]).atan2(t1[0] - center[0]);
        let mut a2 = (t2[1] - center[1]).atan2(t2[0] - center[0]);
        let mut da = a2 - a1;
        while da > std::f32::consts::PI {
            da -= 2.0 * std::f32::consts::PI;
        }
        while da < -std::f32::consts::PI {
            da += 2.0 * std::f32::consts::PI;
        }
        a2 = a1 + da;
        const STEPS: usize = 8;
        let mut arc = Vec::with_capacity(STEPS + 1);
        for s in 0..=STEPS {
            let a = a1 + (a2 - a1) * (s as f32 / STEPS as f32);
            arc.push([center[0] + r * a.cos(), center[1] + r * a.sin()]);
        }
        (t1, t2, arc)
    };

    let mut anchors: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(n);
    for i in 0..n {
        if !closed && (i == 0 || i + 1 == n) {
            anchors.push((pts[i], pts[i]));
        } else {
            let prev = pts[(i + n - 1) % n];
            let next = pts[(i + 1) % n];
            let (t1, t2, arc) = corner_arc(prev, pts[i], next);
            for w in arc.windows(2) {
                segs.push((w[0], w[1]));
            }
            anchors.push((t1, t2));
        }
    }

    let edge_count = if closed { n } else { n - 1 };
    for i in 0..edge_count {
        let a = anchors[i].1;
        let b = anchors[(i + 1) % n].0;
        if (b[0] - a[0]).hypot(b[1] - a[1]) > 1e-4 {
            segs.push((a, b));
        }
    }
    segs
}

fn sdf_segments_mask(w: u32, h: u32, segs: &[([f32; 2], [f32; 2])], radius: f32) -> Image {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let mut d = f32::MAX;
            for &(a, b) in segs {
                d = d.min(dist_seg(p, a, b));
            }
            let a = (0.5 - (d - radius)).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[255, 255, 255, (a * 255.0).round() as u8]);
        }
    }
    Image { width: w, height: h, rgba }
}

fn argon_wireframe_image() -> Image {
    const BOX: u32 = 240;
    let outer = expand_rounded_poly(
        &[[41.0, 41.0], [199.0, 41.0], [199.0, 199.0], [41.0, 199.0]],
        true,
        16.0,
    );
    let h_bar = ([44.0, 120.0], [196.0, 120.0]);
    let v_bar = ([120.0, 44.0], [120.0, 196.0]);
    let d1 = ([44.0, 70.0], [196.0, 170.0]);
    let d2 = ([44.0, 170.0], [196.0, 70.0]);

    let mut rgba = Vec::with_capacity((BOX * BOX * 4) as usize);
    for y in 0..BOX {
        for x in 0..BOX {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let mut d_frame = f32::MAX;
            for &(a, b) in &outer {
                d_frame = d_frame.min(dist_seg(p, a, b));
            }
            let frame_cov = (0.5 - (d_frame - 5.0)).clamp(0.0, 1.0) * 0.90;
            let frame_glow = ((-((d_frame - 5.0).max(0.0)) * 0.14).exp() * 0.18).clamp(0.0, 0.18);
            let mut alpha = frame_cov.max(frame_glow);

            // Inner 16-segment wireframe strokes clipped inside the outer frame.
            let inside = p[0] >= 42.0 && p[0] <= 198.0 && p[1] >= 42.0 && p[1] <= 198.0;
            if inside {
                let d_h = dist_seg(p, h_bar.0, h_bar.1);
                let d_v = dist_seg(p, v_bar.0, v_bar.1);
                let d_diag = dist_seg(p, d1.0, d1.1).min(dist_seg(p, d2.0, d2.1));
                let cov_h = (0.5 - (d_h - 5.0)).clamp(0.0, 1.0) * 0.68;
                let cov_v = (0.5 - (d_v - 5.0)).clamp(0.0, 1.0) * 0.25;
                let cov_d = (0.5 - (d_diag - 4.5)).clamp(0.0, 1.0) * 0.56;
                alpha = alpha.max(cov_h).max(cov_v).max(cov_d);
            }
            rgba.extend_from_slice(&[255, 255, 255, (alpha * 255.0).round() as u8]);
        }
    }
    Image { width: BOX, height: BOX, rgba }
}

/// Generates all 14 osu!lazer `argon-counter-*` segmented-display sprites
/// (`0..=9`, `52x240` `.`, `%`, `x`, and `wireframes`) cleanly via SDF paths.
/// Avoids distributing CC-BY-NC `osu-resources` bitmaps while preserving
/// exact 240x240 / 52x240 geometry and 178px digit ink metrics.
pub fn counter_digit_images(_font_bytes: &[u8]) -> Vec<Image> {
    const BOX: u32 = 240;
    const L: f32 = 41.0;
    const R: f32 = 199.0;
    const T: f32 = 41.0;
    const B: f32 = 199.0;
    const RAD: f32 = 10.0;

    let mut out = Vec::with_capacity(14);
    // 0
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(&[[L, T], [R, T], [R, B], [L, B]], true, 16.0),
        RAD,
    ));
    // 1
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(&[[97.0, T], [120.0, T], [120.0, B], [142.0, B]], false, 14.0),
        RAD,
    ));
    // 2
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(&[[L, T], [R, T], [R, 88.0], [L, B], [R, B]], false, 16.0),
        RAD,
    ));
    // 3
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(
            &[[L, T], [R, T], [R, 74.0], [136.0, 118.0], [R, 162.0], [R, B], [L, B], [L, 182.0]],
            false,
            14.0,
        ),
        RAD,
    ));
    // 4
    let mut s4 = expand_rounded_poly(&[[L, 50.0], [L, 125.0], [174.0, 125.0]], false, 14.0);
    s4.push(([R, 50.0], [R, 189.0]));
    out.push(sdf_segments_mask(BOX, BOX, &s4, RAD));
    // 5
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(
            &[[R, T], [L, T], [L, 112.0], [R, 112.0], [R, B], [L, B], [L, 182.0]],
            false,
            14.0,
        ),
        RAD,
    ));
    // 6
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(
            &[[R, T], [L, T], [L, B], [R, B], [R, 120.0], [74.0, 120.0]],
            false,
            14.0,
        ),
        RAD,
    ));
    // 7
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(&[[L, T], [R, T], [R, 72.0], [74.0, 160.0], [74.0, 189.0]], false, 14.0),
        RAD,
    ));
    // 8
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(
            &[
                [164.0, 94.0],
                [R, 70.0],
                [R, T],
                [L, T],
                [L, 70.0],
                [R, 170.0],
                [R, B],
                [L, B],
                [L, 170.0],
                [76.0, 146.0],
            ],
            false,
            14.0,
        ),
        RAD,
    ));
    // 9
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &expand_rounded_poly(
            &[[L, B], [R, B], [R, T], [L, T], [L, 120.0], [166.0, 120.0]],
            false,
            14.0,
        ),
        RAD,
    ));
    // . (52x240)
    out.push(sdf_segments_mask(52, BOX, &[([26.0, 172.0], [26.0, 188.0])], RAD));
    // % (240x240)
    out.push(sdf_segments_mask(
        BOX,
        BOX,
        &[
            ([L, 189.0], [R, 51.0]),
            ([L, 51.0], [L, 74.0]),
            ([R, 166.0], [R, 189.0]),
        ],
        RAD,
    ));
    // x (240x240)
    let mut sx = expand_rounded_poly(&[[46.0, 179.0], [46.0, 162.0], [194.0, 82.0], [194.0, 60.0]], false, 12.0);
    sx.push(([64.0, 76.0], [178.0, 160.0]));
    out.push(sdf_segments_mask(BOX, BOX, &sx, RAD));
    // # = argon-counter-wireframes (240x240)
    out.push(argon_wireframe_image());

    out
}

fn dist_seg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 1e-6 {
        (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - (a[0] + abx * t)).hypot(p[1] - (a[1] + aby * t))
}

fn gaussian_blur_2d(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil() as usize;
    let mut kernel = vec![0.0f32; radius * 2 + 1];
    let denom = 2.0 * sigma * sigma;
    let mut sum = 0.0f32;
    for (i, slot) in kernel.iter_mut().enumerate() {
        let d = i as f32 - radius as f32;
        let v = (-d * d / denom).exp();
        *slot = v;
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }

    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = 0.0f32;
            for (k, &kw) in kernel.iter().enumerate() {
                let sx = x as isize + k as isize - radius as isize;
                if sx >= 0 && sx < w as isize {
                    acc += src[row + sx as usize] * kw;
                }
            }
            tmp[row + x] = acc;
        }
    }

    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0f32;
            for (k, &kw) in kernel.iter().enumerate() {
                let sy = y as isize + k as isize - radius as isize;
                if sy >= 0 && sy < h as isize {
                    acc += tmp[sy as usize * w + x] * kw;
                }
            }
            out[y * w + x] = acc.clamp(0.0, 1.0);
        }
    }
    out
}

/// Pre-rasterizes osu!lazer `BreakArrows` (`GlowIcon` + `BlurredIcon`) as crisp
/// FontAwesome chevron SDFs with true separable 2D Gaussian blur halos (#DDFFFF).
pub fn break_arrow_images() -> (Image, Image) {
    let chevron_sdf = |w: usize, h_px: usize, icon_size: f32| -> Vec<f32> {
        let cx = w as f32 * 0.5;
        let cy = h_px as f32 * 0.5;
        let h = icon_size * (429.4 / 512.0);
        let axial = h * 0.3025;
        let half_h = h * 0.5;
        let r_stroke = icon_size * (48.0 / 512.0);
        let tip = [cx + axial, cy];
        let top_end = [cx - axial, cy - half_h];
        let bot_end = [cx - axial, cy + half_h];
        let mut mask = vec![0.0f32; w * h_px];
        for y in 0..h_px {
            for x in 0..w {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let d = dist_seg(p, top_end, tip).min(dist_seg(p, tip, bot_end)) - r_stroke;
                mask[y * w + x] = (0.5 - d).clamp(0.0, 1.0);
            }
        }
        mask
    };

    // 1. `GlowIcon`: 120x120, icon 60px, sigma 10, crisp white over #DDFFFF blur.
    let gw = 120usize;
    let gh = 120usize;
    let sharp_glow = chevron_sdf(gw, gh, 60.0);
    let blur_glow = gaussian_blur_2d(&sharp_glow, gw, gh, 10.0);
    let mut glow_rgba = Vec::with_capacity(gw * gh * 4);
    for (&sharp, &blur) in sharp_glow.iter().zip(&blur_glow) {
        let out_a = (sharp + blur * (1.0 - sharp)).clamp(0.0, 1.0);
        let r = if out_a > 1e-5 {
            ((sharp + (221.0 / 255.0) * blur * (1.0 - sharp)) / out_a).clamp(0.0, 1.0)
        } else {
            1.0
        };
        glow_rgba.extend_from_slice(&[
            (r * 255.0).round() as u8,
            255,
            255,
            (out_a * 255.0).round() as u8,
        ]);
    }
    let glow_img = Image { width: gw as u32, height: gh as u32, rgba: glow_rgba };

    // 2. `BlurredIcon`: 128x128 at 0.5x scale (icon 65, sigma 10 => 130, sigma 20 at 256x256).
    let bw = 128usize;
    let bh = 128usize;
    let sharp_blur = chevron_sdf(bw, bh, 65.0);
    let blur_only = gaussian_blur_2d(&sharp_blur, bw, bh, 10.0);
    let mut blur_rgba = Vec::with_capacity(bw * bh * 4);
    for &blur in &blur_only {
        blur_rgba.extend_from_slice(&[221, 255, 255, (blur.clamp(0.0, 1.0) * 255.0).round() as u8]);
    }
    let blur_img = Image { width: bw as u32, height: bh as u32, rgba: blur_rgba };

    (glow_img, blur_img)
}

fn ttf_lookup(font: &TtfFont, alternate: bool, c: char, em: u32) -> Option<&TtfGlyph> {
    if alternate {
        font.alt_glyphs.get(&(c, em)).or_else(|| font.glyphs.get(&(c, em)))
    } else {
        font.glyphs.get(&(c, em))
    }
}

fn ttf_measure_internal(font: &TtfFont, alternate: bool, text: &str, size_px: f32, spacing: f32) -> (f32, f32, f32) {
    let em = TtfFont::class_for(size_px);
    let scale = size_px / em as f32;
    let mut width = 0.0f32;
    let mut top = f32::MAX;
    let mut bottom = f32::MIN;
    let mut n = 0;
    for c in text.chars() {
        if let Some(g) = ttf_lookup(font, alternate, c, em) {
            width += g.advance * scale + spacing;
            top = top.min(g.yoff);
            bottom = bottom.max(g.yoff + g.h);
            n += 1;
        }
    }
    if n > 0 {
        width -= spacing;
    }
    if top == f32::MAX {
        let (_, descent100) = font.metrics;
        (width, 0.0, descent100 * em as f32 / 100.0 * scale)
    } else {
        (width, top * scale, bottom * scale)
    }
}

/// Draws a string with a TTF font, centred at `center`.
/// Measures a string with the same glyph classes `draw_ttf_text` rasterises
/// at: `(advance width, ink top, ink bottom)` in scaled pixels. The ink
/// extents are relative to the baseline, top negative.
pub fn ttf_measure(font: &TtfFont, text: &str, size_px: f32, spacing: f32) -> (f32, f32, f32) {
    ttf_measure_internal(font, false, text, size_px, spacing)
}

/// Same as [`ttf_measure`], resolving `OsuFont.TorusAlternate` (`ss01`) glyphs first.
pub fn ttf_measure_alt(font: &TtfFont, text: &str, size_px: f32, spacing: f32) -> (f32, f32, f32) {
    ttf_measure_internal(font, true, text, size_px, spacing)
}

pub fn draw_ttf_text(
    list: &mut DrawList,
    atlas: &Atlas,
    font: &TtfFont,
    bold: bool,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    colour: Colour,
    spacing: f32,
    blend: Blend,
) {
    draw_ttf_text_internal(list, atlas, font, bold, text, center, size_px, colour, spacing, blend, 0.0, false);
}

/// Same as [`draw_ttf_text`], using `OsuFont.TorusAlternate` (`ss01`) glyphs where available.
pub fn draw_ttf_text_alt(
    list: &mut DrawList,
    atlas: &Atlas,
    font: &TtfFont,
    bold: bool,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    colour: Colour,
    spacing: f32,
    blend: Blend,
) {
    draw_ttf_text_internal(list, atlas, font, bold, text, center, size_px, colour, spacing, blend, 0.0, true);
}

pub fn draw_ttf_text_rotated(
    list: &mut DrawList,
    atlas: &Atlas,
    font: &TtfFont,
    bold: bool,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    colour: Colour,
    spacing: f32,
    blend: Blend,
    rotation_deg: f32,
) {
    draw_ttf_text_internal(list, atlas, font, bold, text, center, size_px, colour, spacing, blend, rotation_deg, false);
}

fn draw_ttf_text_internal(
    list: &mut DrawList,
    atlas: &Atlas,
    font: &TtfFont,
    _bold: bool,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    colour: Colour,
    spacing: f32,
    blend: Blend,
    rotation_deg: f32,
    alternate: bool,
) {
    let em = TtfFont::class_for(size_px);
    let scale = size_px / em as f32;
    let (ascent100, descent100) = font.metrics;
    let ascent = ascent100 * em as f32 / 100.0;
    let descent = descent100 * em as f32 / 100.0;

    let mut width = 0.0f32;
    let mut chars: Vec<char> = Vec::new();
    for c in text.chars() {
        chars.push(c);
        if let Some(g) = ttf_lookup(font, alternate, c, em) {
            width += g.advance * scale + spacing;
        }
    }
    if !chars.is_empty() {
        width -= spacing;
    }

    // Centre the string's ink band (union of glyph ink boxes) on center.y.
    let mut top = f32::MAX;
    let mut bottom = f32::MIN;
    for c in &chars {
        if let Some(g) = ttf_lookup(font, alternate, *c, em) {
            top = top.min(g.yoff);
            bottom = bottom.max(g.yoff + g.h);
        }
    }
    let baseline = if top == f32::MAX {
        center[1] + (ascent - descent) * 0.5 * scale
    } else {
        center[1] - (top + bottom) * 0.5 * scale
    };
    let mut pen_x = center[0] - width * 0.5;
    let rotated = rotation_deg.abs() > 1e-4;
    let (rot_s, rot_c) = if rotated {
        rotation_deg.to_radians().sin_cos()
    } else {
        (0.0, 1.0)
    };
    let rotate_pt = |px: f32, py: f32| -> [f32; 2] {
        if !rotated {
            return [px, py];
        }
        let dx = px - center[0];
        let dy = py - center[1];
        [center[0] + dx * rot_c - dy * rot_s, center[1] + dx * rot_s + dy * rot_c]
    };

    for c in chars {
        let g = match ttf_lookup(font, alternate, c, em) {
            Some(g) => g,
            None => continue,
        };
        if g.w <= 0.0 || g.h <= 0.0 {
            // Whitespace: advance only, nothing to draw.
            pen_x += g.advance * scale + spacing;
            continue;
        }
        let aw = atlas.width as f32;
        let ah = atlas.height as f32;
        let gx0 = g.rect.x0 / aw;
        let gy0 = g.rect.y0 / ah;
        let gx1 = g.rect.x1 / aw;
        let gy1 = g.rect.y1 / ah;
        let x = pen_x + g.xoff * scale;
        let y = baseline + g.yoff * scale;
        let w = g.w * scale;
        let h = g.h * scale;

        let corner = |px: f32, py: f32, u: f32, v: f32| Vertex {
            pos: rotate_pt(px, py),
            local: [0.0; 2],
            color: [colour.r, colour.g, colour.b, colour.a],
            color2: [0.0; 4],
            uv: [u, v, 0.0, 0.0],
            aux: [MODE_TEXTURED, 0.0, 0.0, 0.0],
        };
        list.set_blend(blend);
        list.quad([
            corner(x, y, gx0, gy0),
            corner(x + w, y, gx1, gy0),
            corner(x + w, y + h, gx1, gy1),
            corner(x, y + h, gx0, gy1),
        ]);

        pen_x += g.advance * scale + spacing;
    }
}

// ---------------------------------------------------------------------------
// Texture atlas
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Region {
    /// TTF glyph rasterised at a specific em size class.
    Glyph { weight: u8, c: char, em: u32 },
    CounterDigit(u8), // b'0'..=b'9'
    CounterDot,
    CounterPercent,
    CounterX,
    CounterWireframe,
    CursorTrail,
    CursorSmoke,
    BreakArrowGlow,
    BreakArrowBlur,
    RepeatEdge,
    /// 1x107 white gaussian ramp: Gameplay/osu/spinner-glow, sampled by
    /// the Argon side-arc glow shader (sh_SpinnerGlow.fs).
    SpinnerGlow,
    ApproachCircle,
    /// `DefaultLegacySkin` fallback sprites (`Skins/Legacy/slidertickmiss@2x.png`
    /// & `sliderendmiss@2x.png`) for legacy skins that do not provide them.
    LegacySliderTickMiss,
    LegacySliderEndMiss,
    /// `osu-resources` `Textures/Gameplay/osu/blinds-panel.png` (downscaled
    /// 328x512 RGBA) used by `OsuModBlinds`.
    BlindsPanel,
    /// Full-screen beatmap background (`--bg`).
    Background,
    /// The beatmap background pre-blurred for the results screen
    /// (lazer `ResultsScreen` blurs the background with
    /// `BACKGROUND_BLUR` sigma and fades it to gray).
    BackgroundBlurred,
    /// Storyboard below-layer composite (Background/Fail/Pass sprites,
    /// `--storyboard`): refreshed GPU-side every frame, never read back.
    Storyboard,
    /// Storyboard above-layer composite (Foreground/Overlay sprites),
    /// drawn over the playfield like osu!; packed only when the map's
    /// storyboard uses those layers.
    StoryboardForeground,
    /// The results-screen / HUD avatar (`--avatar <image>` / config `avatar`):
    /// cover-cropped to a square with pre-masked rounded corners.
    Avatar,
    /// The showcase intro horizontal cover strip (`--intro-cover <image>` /
    /// config `intro.cover`, or auto-cropped from the beatmap background).
    IntroCover,
    /// A user-skin texture (`--skin <dir>`): index into the skin's
    /// texture table, assigned when the atlas is built.
    Skin(u32),
    /// A built-in lazer mod icon (`assets/modicons/mod-*.png`): index
    /// into the MOD_ICON_NAMES table.
    ModIcon(u16),
    /// The hexagonal ModIcon background (`mod-icon.png`).
    ModIconBg,
}

pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    rects: HashMap<Region, Rect>,
    /// Ink bounding boxes (in region-local pixels) for texture-based glyph
    /// runs (argon counter digits): (x0, y0, x1, y1).
    inks: HashMap<Region, [f32; 4]>,
}

impl Atlas {
    /// Drop the CPU-side RGBA copy (a 4096² atlas is 64 MB). Safe once the
    /// pixels are on the GPU (Renderer's initial upload) and the host won't
    /// call `set_atlas` -region rect / ink queries are unaffected.
    pub fn release_cpu_copy(&mut self) {
        self.rgba = Vec::new();
    }
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

struct ShelfPacker {
    width: u32,
    y: u32,
    shelf_height: u32,
    x: u32,
}

impl ShelfPacker {
    fn new(width: u32) -> ShelfPacker {
        ShelfPacker { width, y: 0, shelf_height: 0, x: 0 }
    }
    fn alloc(&mut self, w: u32, h: u32) -> (u32, u32) {
        let pad = 2;
        if self.x + w + pad > self.width {
            self.y += self.shelf_height + pad;
            self.x = 0;
            self.shelf_height = 0;
        }
        let (px, py) = (self.x, self.y);
        self.x += w + pad;
        self.shelf_height = self.shelf_height.max(h);
        (px, py)
    }
}


#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Alpha-coverage bounding box of an image in local pixels.
fn seg_dir(a: [f32; 2], b: [f32; 2]) -> Option<(f32, f32)> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let l = (dx * dx + dy * dy).sqrt();
    if l < 1e-5 { None } else { Some((dx / l, dy / l)) }
}

fn ink_bbox(img: &Image) -> (f32, f32, f32, f32) {
    let (mut x0, mut y0) = (f32::MAX, f32::MAX);
    let (mut x1, mut y1) = (f32::MIN, f32::MIN);
    for y in 0..img.height {
        for x in 0..img.width {
            let a = img.rgba[((y * img.width + x) * 4 + 3) as usize];
            if a > 16 {
                x0 = x0.min(x as f32);
                y0 = y0.min(y as f32);
                x1 = x1.max(x as f32 + 1.0);
                y1 = y1.max(y as f32 + 1.0);
            }
        }
    }
    if x0 == f32::MAX {
        (0.0, 0.0, img.width as f32, img.height as f32)
    } else {
        (x0, y0, x1, y1)
    }
}

impl Atlas {
    /// Pack into at most `max_dim` on both axes: try widths 4096 �?up to
    /// `max_dim` (doubling), taking the first whose packed height fits.
    /// Returns `None` when even the widest allowed layout overflows -the
    /// caller decides whether to downscale and retry (see `build_atlas`).
    pub fn try_build(images: &[(Region, Image)], max_dim: u32) -> Option<Atlas> {
        let mut width = 4096u32.min(max_dim);
        loop {
            let atlas = pack(images, width);
            if atlas.height <= max_dim {
                return Some(atlas);
            }
            if width >= max_dim {
                return None;
            }
            width = (width * 2).min(max_dim);
        }
    }

    pub fn build(images: &[(Region, Image)]) -> Atlas {
        pack(images, 4096)
    }
}

fn pack(images: &[(Region, Image)], width: u32) -> Atlas {
    {
        let mut packer = ShelfPacker::new(width);
        let mut rects = HashMap::new();

        let mut height = 0u32;
        let mut placed: Vec<(Region, u32, u32)> = Vec::new();
        for (region, img) in images {
            let (x, y) = packer.alloc(img.width, img.height);
            placed.push((*region, x, y));
            rects.insert(
                *region,
                Rect {
                    x0: x as f32,
                    y0: y as f32,
                    x1: (x + img.width) as f32,
                    y1: (y + img.height) as f32,
                },
            );
            height = height.max(y + img.height);
        }
        let height = height.next_power_of_two().max(16);

        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for ((_, img), (_, px, py)) in images.iter().zip(placed.iter()) {
            for row in 0..img.height {
                let src = ((row * img.width * 4) as usize, ((row * img.width + img.width) * 4) as usize);
                let dst = (((py + row) * width + px) as usize * 4)
                    ..(((py + row) * width + px + img.width) as usize * 4);
                rgba[dst.clone()].copy_from_slice(&img.rgba[src.0..src.1]);
                // Straight RGBA -> premultiplied RGB. Alpha stays, so a
                // later sample can still recover coverage. Transparent
                // texels become black and cannot tint a linear filter.
                for px in rgba[dst].chunks_exact_mut(4) {
                    let a = px[3] as f32 / 255.0;
                    px[0] = (px[0] as f32 * a).round() as u8;
                    px[1] = (px[1] as f32 * a).round() as u8;
                    px[2] = (px[2] as f32 * a).round() as u8;
                }
            }
        }

        // Compute ink bboxes from alpha coverage.
        let mut inks = HashMap::new();
        for (region, img) in images {
            let (x0, y0, x1, y1) = ink_bbox(img);
            inks.insert(*region, [x0, y0, x1, y1]);
        }

        Atlas { width, height, rgba, rects, inks }
    }
}

impl Atlas {
    pub fn has(&self, region: Region) -> bool {
        self.rects.contains_key(&region)
    }

    pub fn region_rect(&self, region: Region) -> Rect {
        // 带上具体 Region:槽位�?build_atlas 构建期预留的,这里�?
        // panic 几乎总是"重建图集时漏带槽�?(如皮�?背景热切换漏�?
        // 故事板合成槽�?,缺失项的名字直接指向出错分支�?
        *self.rects.get(&region).unwrap_or_else(|| {
            panic!("atlas region missing: {region:?} (slot not reserved at build time)")
        })
    }

    pub fn ink(&self, region: Region) -> [f32; 4] {
        self.inks.get(&region).copied().unwrap_or([0.0, 0.0, 0.0, 0.0])
    }
}



#[cfg(test)]
mod atlas_tests {
    use super::*;

    fn solid(region: Region, w: u32, h: u32) -> (Region, Image) {
        (region, Image { width: w, height: h, rgba: vec![255; (w * h * 4) as usize] })
    }

    /// The width ladder: content that overflows 8192 in height at 4096
    /// wide must re-pack wider instead of failing.
    #[test]
    fn ladder_widens_instead_of_overflowing() {
        // Three 4000x4000 slabs: at 4096 wide they stack 12000 tall
        // (> 8192); at 8192 wide two fit per shelf -> <= 8192 tall.
        let images = vec![
            solid(Region::Skin(0), 4000, 4000),
            solid(Region::Skin(1), 4000, 4000),
            solid(Region::Skin(2), 4000, 4000),
        ];
        let atlas = Atlas::try_build(&images, 8192).expect("fits when widened");
        assert_eq!(atlas.width, 8192);
        assert!(atlas.height <= 8192, "height {}", atlas.height);
    }

    /// Content that cannot fit even at max width reports None (the
    /// caller downscale loop's trigger).
    #[test]
    fn reports_overflow_at_max_width() {
        let images = vec![solid(Region::Skin(0), 9000, 9000)];
        assert!(Atlas::try_build(&images, 8192).is_none());
    }

    #[test]
    fn parses_gsub_ss01_single_subst_and_argon_wireframes() {
        // Minimal SFNT ("OTTO") with one "GSUB" table containing an `ss01`
        // SingleSubst Format 1 (+200) lookup.
        let mut gsub = Vec::new();
        // GSUB header: version 1.0 (4), scriptList=10, featureList=12, lookupList=26
        gsub.extend_from_slice(&[0, 1, 0, 0, 0, 10, 0, 12, 0, 26]);
        // scriptList (at +10): count=0
        gsub.extend_from_slice(&[0, 0]);
        // featureList (at +12, 14 bytes -> ends +26): count=1, tag="ss01", offset=8 (+20),
        // FeatureTable at +20: featureParams=0, lookupCount=1, lookup[0]=0.
        gsub.extend_from_slice(&[0, 1]);
        gsub.extend_from_slice(b"ss01");
        gsub.extend_from_slice(&[0, 8, 0, 0, 0, 1, 0, 0]);
        // lookupList (at +26): count=1, lookup[0]=4 (+30)
        gsub.extend_from_slice(&[0, 1, 0, 4]);
        // LookupTable at +30: type=1, flag=0, subCount=1, sub[0]=8 (+38)
        gsub.extend_from_slice(&[0, 1, 0, 0, 0, 1, 0, 8]);
        // SingleSubstFmt1 at +38: fmt=1, covOff=6 (+44), delta=200
        gsub.extend_from_slice(&[0, 1, 0, 6]);
        gsub.extend_from_slice(&200i16.to_be_bytes());
        // CoverageFmt1 at +44: fmt=1, count=2, gids=[5, 9]
        gsub.extend_from_slice(&[0, 1, 0, 2, 0, 5, 0, 9]);

        let mut sfnt = Vec::new();
        sfnt.extend_from_slice(b"OTTO");
        sfnt.extend_from_slice(&1u16.to_be_bytes());
        sfnt.extend_from_slice(&[0; 6]); // searchRange/entrySelector/rangeShift
        let gsub_off = 12u32 + 16;
        sfnt.extend_from_slice(b"GSUB");
        sfnt.extend_from_slice(&0u32.to_be_bytes());
        sfnt.extend_from_slice(&gsub_off.to_be_bytes());
        sfnt.extend_from_slice(&(gsub.len() as u32).to_be_bytes());
        sfnt.extend_from_slice(&gsub);

        let map = parse_gsub_ss01(&sfnt);
        assert_eq!(map.get(&5), Some(&205));
        assert_eq!(map.get(&9), Some(&209));
        assert_eq!(map.len(), 2);

        // Wireframe sprite (index 13) must be 240x240 with non-zero centre & border alpha.
        let sprites = counter_digit_images(b"unused");
        assert_eq!(sprites.len(), 14);
        assert_eq!((sprites[10].width, sprites[10].height), (52, 240));
        assert_eq!((sprites[13].width, sprites[13].height), (240, 240));
        let wf = &sprites[13].rgba;
        let top_border_a = wf[(41 * 240 + 120) * 4 + 3];
        let mid_bar_a = wf[(120 * 240 + 80) * 4 + 3];
        assert!(top_border_a > 200, "top wireframe border alpha={top_border_a}");
        assert!(mid_bar_a > 120, "wireframe horizontal bar alpha={mid_bar_a}");
    }
}
