//! GPU verification for the Argon / Argon Pro HP bar (`ArgonHealthDisplay`),
//! verifying that `sh_ArgonBarPathBackground` + `sh_ArgonBarPath` render the
//! curved Z-shaped track, main white bar, cyan tip glow, and red miss segment.

use osu_replay_render::draw::{Atlas, Blend, Colour, DrawList};
use osu_replay_render::render::Renderer;
use osu_replay_render::scene::draw_chevron;

#[test]
fn argon_health_bar_curved_path_and_miss_glow() {
    // 1:1 virtual HUD coordinates (1px = 1 virtual unit).
    let w = 480u32;
    let h = 240u32;
    let atlas = Atlas::build(&[]);
    let mut renderer = Renderer::new(w, h, &atlas);

    let mut list = DrawList::new();

    // Top-left sheared wedges (ArgonWedgePiece: -50,15 & -46,20).
    let wedge_top = Colour::from_hex(0x66CCFF).opacity(0.0);
    let wedge_bot = Colour::from_hex(0x66CCFF).opacity(0.25);
    list.sheared_rounded_rect([-50.0, 15.0], [380.0, 72.0], 0.8, 10.0, wedge_top, wedge_bot, Blend::Alpha);
    list.sheared_rounded_rect([-46.0, 20.0], [380.0, 72.0], 0.8, 10.0, wedge_top, wedge_bot, Blend::Alpha);

    // Row 1 (y=20): normal 100% HP bar (healthLine + bg + tip glow + mainBar).
    list.capsule([1.5, 30.0], [43.5, 30.0], 1.5, Colour::WHITE, Blend::Alpha);
    list.argon_health_bg([50.0, 20.0], [300.0, 50.0], [300.0, 50.0], 10.0);
    let cyan_glow = Colour::rgba_bytes(126, 215, 253, 128);
    list.argon_health_bar(
        [20.0, -10.0],
        [360.0, 110.0],
        [360.0, 110.0],
        [1.0, 1.0],
        40.0,
        0.9,
        Colour::WHITE,
        cyan_glow,
        0.8,
        1.0,
        Blend::Additive,
    );
    list.argon_health_bar(
        [50.0, 20.0],
        [300.0, 50.0],
        [300.0, 50.0],
        [0.0, 1.0],
        10.0,
        0.6,
        Colour::WHITE,
        cyan_glow,
        1.0,
        1.0,
        Blend::Additive,
    );

    // Row 2 (y=120): mid-miss HP bar (health=0.55, frozen glow=0.95, red damage).
    list.capsule([1.5, 130.0], [43.5, 130.0], 1.5, Colour::WHITE, Blend::Alpha);
    list.argon_health_bg([50.0, 120.0], [300.0, 50.0], [300.0, 50.0], 10.0);
    list.argon_health_bar(
        [20.0, 90.0],
        [360.0, 110.0],
        [360.0, 110.0],
        [0.55, 0.95],
        40.0,
        0.9,
        Colour::rgba_bytes(255, 110, 110, 255),
        Colour::rgba_bytes(253, 0, 0, 255),
        0.8,
        1.0,
        Blend::Additive,
    );
    list.argon_health_bar(
        [50.0, 120.0],
        [300.0, 50.0],
        [300.0, 50.0],
        [0.0, 0.55],
        10.0,
        0.6,
        Colour::WHITE,
        cyan_glow,
        1.0,
        1.0,
        Blend::Additive,
    );

    // Follow-point chevron sample at (410, 150), pointing right (0 deg),
    // top = bright pink #FC618F, bottom = deep red #BB1A41.
    let fp_top = Colour::from_hex(0xFC618F);
    let fp_bot = Colour::from_hex(0xBB1A41);
    draw_chevron(&mut list, [410.0, 150.0], 0.0, 64.0, 6.0, fp_top, fp_bot, Blend::Alpha);

    list.finish();
    let buf = renderer.render(&list, [0.04, 0.04, 0.06, 1.0]);
    let stride = renderer.padded_row as usize;

    if let Ok(path) = std::env::var("ARGON_HP_PREVIEW_PNG") {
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
        let file = std::fs::File::create(&path).expect("create preview");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        writer.write_image_data(&rgba).expect("png data");
    }

    let px = |x: u32, y: u32| -> (f32, f32, f32) {
        let i = y as usize * stride + (x * 4) as usize;
        (buf[i + 2] as f32 / 255.0, buf[i + 1] as f32 / 255.0, buf[i] as f32 / 255.0)
    };

    // Row 1 (100% HP):
    // Top horizontal leg centre (x=120, y=30) must be bright white.
    let (r, g, b) = px(120, 30);
    assert!(r > 0.95 && g > 0.95 && b > 0.95, "top leg should be white, got ({r:.2},{g:.2},{b:.2})");
    // Bottom horizontal leg centre (x=325, y=60) must be bright white (proving the Z-bend!).
    let (r, g, b) = px(325, 60);
    assert!(r > 0.95 && g > 0.95 && b > 0.95, "bottom leg should be white, got ({r:.2},{g:.2},{b:.2})");
    // Straight extension of top leg (x=325, y=30) must NOT be white (the bar dropped down!).
    let (r, g, _b) = px(325, 30);
    assert!(r < 0.3 && g < 0.3, "above bottom leg should be dark, got ({r:.2},{g:.2})");

    // Row 2 (miss display: 0.55..0.95 is red across the diagonal + bottom leg):
    // At x=320, y=160 (bottom leg inside [0.55, 0.95]), red must dominate.
    let (r, g, b) = px(320, 160);
    assert!(r > 0.85 && r > g + 0.35 && r > b + 0.35, "miss segment should be red, got ({r:.2},{g:.2},{b:.2})");
    // Soft red aura 10px below the bottom leg (x=320, y=170) from glowBar (radius 40).
    let (r, g, b) = px(320, 170);
    assert!(r > g + 0.12 && r > b + 0.12, "miss glow aura should tint red below bar, got ({r:.2},{g:.2},{b:.2})");

    // Chevron at (410, 150): upper arm (y < 150) must be brighter/pinker than lower arm (y > 150).
    let (ur, ug, ub) = px(400, 132);
    let (lr, lg, lb) = px(400, 168);
    assert!(ur > lr && ug > lg && ub > lb, "chevron upper arm ({ur:.2},{ug:.2},{ub:.2}) should be brighter than lower ({lr:.2},{lg:.2},{lb:.2})");
}
