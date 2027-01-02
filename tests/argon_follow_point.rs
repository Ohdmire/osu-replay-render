//! GPU verification & visual capture for `ArgonFollowPoint` (Argon / Argon Pro).
//!
//! Renders three scenes through the real wgpu `Renderer`:
//! - `closeup`: 320x180 pure black with a single 64px `ArgonFollowPoint`
//! - `darkbg`:  320x180 `#181A22` with the same 64px `ArgonFollowPoint`
//! - `playfield`: 1920x1080 real `SceneState::build_frame` on a CS4 AR9
//!   2-circle connection at `t = 1150.0` (mid-fade-out, full alpha, mid-fade-in)
//!
//! Set `ARGON_FP_CAPTURE_DIR` to write `{closeup,darkbg,playfield}.png`.

use std::path::Path;

use osu_replay_render::draw::{Atlas, Blend, Colour, DrawList};
use osu_replay_render::render::Renderer;
use osu_replay_render::scene::{draw_chevron, Assets, SceneState};

fn write_bgra_as_rgba_png(path: &Path, buf: &[u8], w: u32, h: u32, stride: usize) {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let s = y * stride + x * 4;
            let d = (y * w as usize + x) * 4;
            rgba[d] = buf[s + 2];
            rgba[d + 1] = buf[s + 1];
            rgba[d + 2] = buf[s];
            rgba[d + 3] = 255;
        }
    }
    let file = std::fs::File::create(path).expect("create preview png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(&rgba).expect("png data");
}

fn render_follow_point_pair(
    renderer: &mut Renderer,
    size: f32,
    alpha: f32,
    thickness_factor: f32,
    bg: [f64; 4],
) -> Vec<u8> {
    let mut list = DrawList::new();
    let top = Colour::from_hex(0xFC618F).opacity(alpha);
    let bottom = Colour::from_hex(0xBB1A41).opacity(alpha);
    let gray20 = Colour::rgb(0.2, 0.2, 0.2);
    let shadow_top = top.mul_linear(gray20);
    let shadow_bottom = bottom.mul_linear(gray20);
    let thickness = size * thickness_factor;
    let off = size * 0.25;
    let p1 = [160.0 - off, 90.0];
    let p2 = [160.0 + off, 90.0];
    draw_chevron(&mut list, p1, 0.0, size, thickness, shadow_top, shadow_bottom, Blend::Additive);
    draw_chevron(&mut list, p2, 0.0, size, thickness, top, bottom, Blend::Additive);
    list.finish();
    renderer.render(&list, bg)
}

#[test]
fn argon_follow_point_no_hotspot_and_exact_gradient() {
    let capture_dir = std::env::var("ARGON_FP_CAPTURE_DIR").ok();
    let thickness_factor = 0.092;

    // Scene A: 320x180 pure black closeup.
    let w = 320u32;
    let h = 180u32;
    let empty_atlas = Atlas::build(&[]);
    let mut renderer = Renderer::new(w, h, &empty_atlas);
    let stride = renderer.padded_row as usize;

    let closeup_buf = render_follow_point_pair(&mut renderer, 64.0, 1.0, thickness_factor, [0.0, 0.0, 0.0, 1.0]);
    if let Some(dir) = &capture_dir {
        std::fs::create_dir_all(dir).expect("create capture dir");
        write_bgra_as_rgba_png(&Path::new(dir).join("closeup.png"), &closeup_buf, w, h, stride);
    }

    // Scene B: 320x180 dark gameplay background (#181A22).
    let dark_bg = [24.0 / 255.0, 26.0 / 255.0, 34.0 / 255.0, 1.0];
    let darkbg_buf = render_follow_point_pair(&mut renderer, 64.0, 1.0, thickness_factor, dark_bg);
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("darkbg.png"), &darkbg_buf, w, h, stride);
    }

    // Scene C: 1920x1080 real playfield frame with 8 follow points at varied fade states.
    if let Some(dir) = &capture_dir {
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
100,192,1000,5,0,0:0:0:0:
412,192,1700,1,0,0:0:0:0:
";
        let game = osu_replay_render::game::load_autoplay_content(map, 0, false, false).unwrap();
        let mut skin = osu_replay_render::skin::load_skin(None).unwrap();
        let (atlas, fonts) = osu_replay_render::build_atlas(None, None, None, &mut skin, 4096, None);
        let assets = Assets {
            atlas: &atlas,
            bold: &fonts.bold,
            semibold: &fonts.semibold,
            light: &fonts.light,
            venera: &fonts.venera,
            regular: &fonts.regular,
            skin: &skin,
        };
        let pw = 1920u32;
        let ph = 1080u32;
        let mut pf_renderer = Renderer::new(pw, ph, &atlas);
        let mut scene = SceneState::new(&game, pw, ph);
        scene.show_cursor = false;
        let snap = osu_replay_render::game::snapshot_at(&game, 1150.0);
        let mut list = DrawList::new();
        scene.build_frame(&game, &assets, &snap, &mut list);
        list.finish();
        let pf_buf = pf_renderer.render(&list, [0.06, 0.065, 0.085, 1.0]);
        write_bgra_as_rgba_png(
            &Path::new(dir).join("playfield.png"),
            &pf_buf,
            pw,
            ph,
            pf_renderer.padded_row as usize,
        );
    }

    let px = |buf: &[u8], x: u32, y: u32| -> (f32, f32, f32) {
        let i = y as usize * stride + x as usize * 4;
        (buf[i + 2] as f32 / 255.0, buf[i + 1] as f32 / 255.0, buf[i] as f32 / 255.0)
    };
    let assert_rgb_near = |label: &str, got: (f32, f32, f32), exp: (f32, f32, f32), tol: f32| {
        assert!(
            (got.0 - exp.0).abs() <= tol
                && (got.1 - exp.1).abs() <= tol
                && (got.2 - exp.2).abs() <= tol,
            "{label}: got ({:.4},{:.4},{:.4}), expected ({:.4},{:.4},{:.4}) ±{tol}",
            got.0, got.1, got.2, exp.0, exp.1, exp.2
        );
    };

    // Dead-centre of tip on local.y = 0 for size=64, hl=23.424, hw=5.888:
    // x_offset = (hl - hw) * 0.5 * sqrt(2) ≈ 12.40px.
    let exp_front_mid = (219.5 / 255.0, 61.5 / 255.0, 104.0 / 255.0);
    let exp_back_mid = (42.42 / 255.0, 6.97 / 255.0, 14.85 / 255.0);
    assert_rgb_near("front tip (alpha=1)", px(&closeup_buf, 188, 90), exp_front_mid, 0.025);
    assert_rgb_near("back tip (alpha=1)", px(&closeup_buf, 156, 90), exp_back_mid, 0.02);

    // Gap between back tip (ends ~163.2) and front inner notch (starts ~180.1) must stay pure black.
    assert_rgb_near("gap between chevrons", px(&closeup_buf, 171, 90), (0.0, 0.0, 0.0), 0.005);

    // Upper vs lower arms: front chevron (p2 = 176, 90) and back chevron (p1 = 144, 90).
    let fu = px(&closeup_buf, 168, 70);
    let fl = px(&closeup_buf, 168, 110);
    assert!(
        fu.0 > fl.0 && fu.1 > fl.1 && fu.2 > fl.2,
        "front upper arm {fu:?} must be brighter than lower arm {fl:?}"
    );
    let bu = px(&closeup_buf, 136, 70);
    let bl = px(&closeup_buf, 136, 110);
    assert!(
        bu.0 > bl.0 && bu.1 > bl.1 && bu.2 > bl.2,
        "back upper arm {bu:?} must be brighter than lower arm {bl:?}"
    );

    // Half-alpha additive check: front tip must be 0.5 * sRGB midpoint.
    let half_buf = render_follow_point_pair(&mut renderer, 64.0, 0.5, thickness_factor, [0.0, 0.0, 0.0, 1.0]);
    assert_rgb_near(
        "front tip (alpha=0.5)",
        px(&half_buf, 188, 90),
        (exp_front_mid.0 * 0.5, exp_front_mid.1 * 0.5, exp_front_mid.2 * 0.5),
        0.02,
    );
}
