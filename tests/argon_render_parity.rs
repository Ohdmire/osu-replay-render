//! GPU verification & PNG capture for the 4 audited Argon rendering parity fixes:
//! 1. `ArgonSliderBall` white arrow (`AngleRight` `0xf105`, single-quad SDF, no fade tip knot)
//! 2. `DrawList::rounded_rect` padding (`pad = 1.5`, no vertical gradient compression)
//! 3. `BarHitErrorMeter` flat colour bands + exact `Circle` `JudgementLine` (`4 x 14*wf`)
//! 4. `ArgonReverseArrow` double chevron (`AngleDoubleRight` `0xf101`, `12.973`, `±3.788`)
//!
//! Set `ARGON_PARITY_CAPTURE_DIR` to write `{slider_ball,rounded_rect,ur_bar_fade,ur_bar_ticks,reverse_arrow}.png`.

use std::path::Path;

use osu_replay_judge::score::HitResult;
use osu_replay_render::draw::{Atlas, Blend, Colour, DrawList, MODE_CAPSULE, MODE_DISC, MODE_RING};
use osu_replay_render::game::UrEvent;
use osu_replay_render::hud::HudState;
use osu_replay_render::render::Renderer;
use osu_replay_render::scene::{Assets, Mapper, SceneState, GRADIENT_THICKNESS, OUTER_GRADIENT_SIZE};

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

fn px_rgb(buf: &[u8], stride: usize, x: u32, y: u32) -> (f32, f32, f32) {
    let i = y as usize * stride + x as usize * 4;
    (buf[i + 2] as f32 / 255.0, buf[i + 1] as f32 / 255.0, buf[i] as f32 / 255.0)
}

#[test]
fn argon_render_parity_four_items() {
    let capture_dir = std::env::var("ARGON_PARITY_CAPTURE_DIR").ok();
    if let Some(dir) = &capture_dir {
        std::fs::create_dir_all(dir).expect("create capture dir");
    }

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

    // -----------------------------------------------------------------------
    // Scene 1: ArgonSliderBall mid 50ms OutQuint fade-out (1920x1080)
    // -----------------------------------------------------------------------
    let slider_map = "\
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
120,192,1000,2,0,L|380:192,1,260
";
    let slider_game = osu_replay_render::game::load_autoplay_content(slider_map, 0, false, false).unwrap();
    let s_obj = &slider_game.objects[0];
    let slider_hit_time = s_obj.body_judged.map_or(s_obj.end_time, |(bt, _)| s_obj.end_time.min(bt));
    let t_ball = slider_hit_time + 10.0;

    let pw = 1920u32;
    let ph = 1080u32;
    let mut pf_renderer = Renderer::new(pw, ph, &atlas);
    let mut scene1 = SceneState::new(&slider_game, pw, ph);
    scene1.show_cursor = false;
    let snap1 = osu_replay_render::game::snapshot_at(&slider_game, t_ball);
    let mut list1 = DrawList::new();
    scene1.build_frame(&slider_game, &assets, &snap1, &mut list1);
    list1.finish();

    let mapper1 = Mapper::new(pw, ph);
    let expected_ball_r = OUTER_GRADIENT_SIZE * 0.5 * s_obj.scale * mapper1.pf;
    let expected_ball_border = GRADIENT_THICKNESS * s_obj.scale * mapper1.pf;
    let ball_ring = list1
        .vertices
        .chunks_exact(4)
        .find(|q| {
            (q[0].aux[0] - MODE_RING).abs() < 1e-4
                && (q[0].aux[1] - expected_ball_r).abs() < 0.1
                && (q[0].aux[2] - expected_ball_border).abs() < 0.1
        })
        .expect("expected ArgonSliderBall border ring");
    let bx = (ball_ring[0].pos[0] + ball_ring[2].pos[0]) * 0.5;
    let by = (ball_ring[0].pos[1] + ball_ring[2].pos[1]) * 0.5;
    let ball_alpha = ball_ring[0].color[3];
    let ball_unit = s_obj.scale * mapper1.pf;
    let ball_fill_disc = list1
        .vertices
        .chunks_exact(4)
        .find(|q| (q[0].aux[0] - MODE_DISC).abs() < 1e-4 && (q[0].pos[0] + q[2].pos[0]) * 0.5 == bx && q[0].aux[1] > 10.0)
        .unwrap();
    let ball_fill_top = ball_fill_disc[0].color;
    let ball_fill_bot = ball_fill_disc[2].color;
    println!(
        "SLIDER_BALL: bx={bx:.3} by={by:.3} ball_r={expected_ball_r:.3} border={expected_ball_border:.3} unit={ball_unit:.5} alpha={ball_alpha:.5} obj_col=({:.4},{:.4},{:.4}) end_time={:.3} hit_time={:.3} t={t_ball:.3} fill_top=({:.4},{:.4},{:.4}) fill_bot=({:.4},{:.4},{:.4})",
        s_obj.colour.r, s_obj.colour.g, s_obj.colour.b,
        s_obj.end_time, slider_hit_time,
        ball_fill_top[0], ball_fill_top[1], ball_fill_top[2],
        ball_fill_bot[0], ball_fill_bot[1], ball_fill_bot[2]
    );

    let bg_pf = [0.06, 0.065, 0.085, 1.0];
    let ball_buf = pf_renderer.render(&list1, bg_pf);
    let pf_stride = pf_renderer.padded_row as usize;
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("slider_ball.png"), &ball_buf, pw, ph, pf_stride);
    }

    // -----------------------------------------------------------------------
    // Scene 2: DrawList::rounded_rect capsule vertical gradient (320x140)
    // -----------------------------------------------------------------------
    let rw = 320u32;
    let rh = 140u32;
    let empty_atlas = Atlas::build(&[]);
    let mut r_renderer = Renderer::new(rw, rh, &empty_atlas);
    let mut list2 = DrawList::new();
    list2.rounded_rect(
        [160.0, 70.0],
        [180.0, 64.0],
        32.0,
        Colour::from_hex(0xFC618F),
        Colour::from_hex(0x3A66FF),
        Blend::Alpha,
    );
    list2.finish();
    let rr_buf = r_renderer.render(&list2, [0.0, 0.0, 0.0, 1.0]);
    let rr_stride = r_renderer.padded_row as usize;
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("rounded_rect.png"), &rr_buf, rw, rh, rr_stride);
    }

    // -----------------------------------------------------------------------
    // Scene 3: BarHitErrorMeter (1280x720) — fade-in bands & shrinking ticks
    // -----------------------------------------------------------------------
    let hw = 1280u32;
    let hh = 720u32;
    let mut h_renderer = Renderer::new(hw, hh, &atlas);
    let h_stride = h_renderer.padded_row as usize;
    let h_mapper = Mapper::new(hw, hh);

    let mut ur_game_fade = osu_replay_render::game::load_autoplay_content(slider_map, 0, false, false).unwrap();
    ur_game_fade.hit_windows = (30.0, 90.0, 150.0);
    ur_game_fade.ur_events = vec![UrEvent {
        time: 1000.0,
        offset: 0.0,
        result: HitResult::Great,
        ur: 0.0,
        mean: 0.0,
    }];
    let mut hud_fade = HudState::new();
    hud_fade.song_progress = false;
    hud_fade.ur_bar = true;
    hud_fade.ur_guides = true;
    let mut list3a = DrawList::new();
    hud_fade.draw(&ur_game_fade, &assets, &mut list3a, &h_mapper, 1080.0);
    list3a.finish();
    let ur_fade_buf = h_renderer.render(&list3a, [0.0, 0.0, 0.0, 1.0]);
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("ur_bar_fade.png"), &ur_fade_buf, hw, hh, h_stride);
    }

    let mut ur_game_ticks = osu_replay_render::game::load_autoplay_content(slider_map, 0, false, false).unwrap();
    ur_game_ticks.hit_windows = (30.0, 90.0, 150.0);
    ur_game_ticks.ur_events = vec![
        UrEvent { time: 1000.0, offset: -95.0, result: HitResult::Meh, ur: 0.0, mean: 0.0 },
        UrEvent { time: 1600.0, offset: -45.0, result: HitResult::Ok, ur: 0.0, mean: 0.0 },
        UrEvent { time: 5700.0, offset: 18.0, result: HitResult::Great, ur: 0.0, mean: 0.0 },
        UrEvent { time: 5700.0, offset: 65.0, result: HitResult::Ok, ur: 0.0, mean: 0.0 },
    ];
    let mut hud_ticks = HudState::new();
    hud_ticks.song_progress = false;
    hud_ticks.ur_bar = true;
    hud_ticks.ur_guides = true;
    let mut list3b = DrawList::new();
    hud_ticks.draw(&ur_game_ticks, &assets, &mut list3b, &h_mapper, 5800.0);
    list3b.finish();
    let ur_ticks_buf = h_renderer.render(&list3b, [0.0, 0.0, 0.0, 1.0]);
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("ur_bar_ticks.png"), &ur_ticks_buf, hw, hh, h_stride);
    }
    println!(
        "UR_BAR: virt={:.5} cx={:.2} cy={:.2} half_w={:.2}",
        h_mapper.virt, h_mapper.screen_w * 0.5, 736.0 * h_mapper.virt, 230.0 * h_mapper.virt
    );

    // -----------------------------------------------------------------------
    // Scene 4: ArgonReverseArrow on a 2-span horizontal CS4 slider (1920x1080)
    // -----------------------------------------------------------------------
    let rev_map = "\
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
120,192,1000,2,0,L|380:192,2,260
";
    let rev_game = osu_replay_render::game::load_autoplay_content(rev_map, 0, false, false).unwrap();
    let r_obj = &rev_game.objects[0];
    let mut scene4 = SceneState::new(&rev_game, pw, ph);
    scene4.show_cursor = false;
    let snap4 = osu_replay_render::game::snapshot_at(&rev_game, 900.0);
    let mut list4 = DrawList::new();
    scene4.build_frame(&rev_game, &assets, &snap4, &mut list4);
    list4.finish();
    let pill = list4
        .vertices
        .chunks_exact(4)
        .find(|q| (q[0].aux[0] - MODE_CAPSULE).abs() < 1e-4 && q[0].color[0] > 0.9 && q[0].color[1] > 0.9 && q[0].color[2] > 0.9)
        .expect("expected ArgonReverseArrow white pill");
    let rx = (pill[0].pos[0] + pill[2].pos[0]) * 0.5;
    let ry = (pill[0].pos[1] + pill[2].pos[1]) * 0.5;
    let rev_unit = pill[0].aux[2] / 10.0; // pill_h = 20 * unit -> capsule radius = 10 * unit
    let rev_rot = (pill[1].pos[1] - pill[0].pos[1]).atan2(pill[1].pos[0] - pill[0].pos[0]).to_degrees();
    println!(
        "REVERSE_ARROW: rx={rx:.3} ry={ry:.3} unit={rev_unit:.5} rot={rev_rot:.2} obj_col=({:.4},{:.4},{:.4}) s={:.5}",
        r_obj.colour.r, r_obj.colour.g, r_obj.colour.b, r_obj.scale * mapper1.pf
    );
    let rev_buf = pf_renderer.render(&list4, bg_pf);
    if let Some(dir) = &capture_dir {
        write_bgra_as_rgba_png(&Path::new(dir).join("reverse_arrow.png"), &rev_buf, pw, ph, pf_stride);
    }

    // -----------------------------------------------------------------------
    // Assertions (post-fix)
    // -----------------------------------------------------------------------
    // 1. SliderBall white icon: tip must NOT be brighter than upper arm (no 2a - a^2 knot).
    let bx_i = bx.round() as u32;
    let by_i = by.round() as u32;
    let mut tip_lum = 0.0f32;
    for x in (bx_i + 1)..=(bx_i + 8) {
        let p = px_rgb(&ball_buf, pf_stride, x, by_i);
        let l = p.0 + p.1 + p.2;
        if l > tip_lum {
            tip_lum = l;
        }
    }
    let mut arm_lum = 0.0f32;
    let arm_y = (by - 12.0 * ball_unit).round() as u32;
    for x in (bx_i - 10)..=(bx_i + 4) {
        let p = px_rgb(&ball_buf, pf_stride, x, arm_y);
        let l = p.0 + p.1 + p.2;
        if l > arm_lum {
            arm_lum = l;
        }
    }
    assert!(
        (tip_lum - arm_lum).abs() <= 0.12,
        "slider ball icon tip ({tip_lum:.3}) should match arm ({arm_lum:.3}) with no double-blend knot"
    );

    // 2. rounded_rect gradient: endpoints reach near-exact #FC618F and #3A66FF.
    let rr_top = px_rgb(&rr_buf, rr_stride, 160, 39);
    let rr_bot = px_rgb(&rr_buf, rr_stride, 160, 101);
    assert!(
        rr_top.0 > 0.90 && rr_top.2 < 0.62,
        "rounded_rect top compressed: {rr_top:?}"
    );
    assert!(
        rr_bot.0 < 0.30 && rr_bot.2 > 0.94,
        "rounded_rect bottom compressed: {rr_bot:?}"
    );

    // 3A. UR bar fade-in: no brightness spike at Great/Ok seam.
    let cx = h_mapper.screen_w * 0.5;
    let cy_i = (736.0 * h_mapper.virt).round() as u32;
    let g_off = (30.0 / 150.0) * 230.0 * h_mapper.virt * (1.0 - (1.0 - 80.0 / 800.0f32).powi(5));
    let seam_x = (cx + g_off).round() as u32;
    let lum = |p: (f32, f32, f32)| p.0 * 0.2126 + p.1 * 0.7152 + p.2 * 0.0722;
    let seam_l = lum(px_rgb(&ur_fade_buf, h_stride, seam_x, cy_i));
    let left_l = lum(px_rgb(&ur_fade_buf, h_stride, seam_x - 3, cy_i));
    let right_l = lum(px_rgb(&ur_fade_buf, h_stride, seam_x + 3, cy_i));
    assert!(
        seam_l <= left_l.max(right_l) + 0.03,
        "UR bar Great/Ok seam spiked: seam={seam_l:.3} vs left={left_l:.3}, right={right_l:.3}"
    );

    // 3B. UR bar ticks: full height ~14*virt, shrunk Event 0 height < 6*virt.
    let tick_span = |offset_ms: f64| -> u32 {
        let tx = (cx + (offset_ms / 150.0) as f32 * 230.0 * h_mapper.virt).round() as u32;
        let mut lo = None;
        let mut hi = 0u32;
        for y in (cy_i - 15)..=(cy_i + 15) {
            let p = px_rgb(&ur_ticks_buf, h_stride, tx, y);
            if p.0.max(p.1).max(p.2) > 0.015 {
                if lo.is_none() {
                    lo = Some(y);
                }
                hi = y;
            }
        }
        lo.map_or(0, |l| hi - l + 1)
    };
    let span_full = tick_span(65.0);
    let span_shrunk = tick_span(-95.0);
    assert!(
        (span_full as f32 - 14.0 * h_mapper.virt).abs() <= 2.0,
        "full UR tick span {span_full}px should be ~{:.1}px",
        14.0 * h_mapper.virt
    );
    assert!(
        (span_shrunk as f32) < 6.0 * h_mapper.virt,
        "shrunk UR tick span {span_shrunk}px should be < {:.1}px",
        6.0 * h_mapper.virt
    );

    // 4. ReverseArrow (rot=180° pointing left): two dark chevron clusters separated by a pure white pill gap.
    let rx_i = rx.round() as u32;
    let ry_i = ry.round() as u32;
    let is_dark = |x: u32| px_rgb(&rev_buf, pf_stride, x, ry_i).0 < 0.3;
    let is_white = |x: u32| {
        let p = px_rgb(&rev_buf, pf_stride, x, ry_i);
        p.0 > 0.9 && p.1 > 0.9 && p.2 > 0.9
    };
    let left_dark = ((rx_i - 14)..(rx_i - 4)).any(is_dark);
    let mid_gap = ((rx_i - 5)..(rx_i)).any(is_white);
    let right_dark = ((rx_i - 1)..(rx_i + 8)).any(is_dark);
    assert!(
        left_dark && mid_gap && right_dark,
        "reverse arrow double chevron pattern missing: left_dark={left_dark} mid_gap={mid_gap} right_dark={right_dark}"
    );
}
