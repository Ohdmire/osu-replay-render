//! 独立预览窗口原型:Wayland/X11 原生 surface 直通 + 进度条 + 快捷键。
//!
//! ```bash
//! WINIT_UNIX_BACKEND=wayland cargo run --example player_window --offline -- \
//!   "testset/THE ORAL CIGARETTES - ReI (Nevo) [Rain].osu" /tmp/bench/rei_bench.osr
//! ```
//!
//! 快捷键:Space 播放/暂停,←/→ ∓5s,Shift+←/→ ∓1s,Home/End 首尾,
//! F 全屏,Esc 退出。鼠标:底部进度条点击/拖动跳转,左侧按钮播放/暂停。

use std::time::{Duration, Instant};

use osu_replay_render::draw::{Blend, Colour, DrawList, draw_ttf_text, ttf_measure};
use osu_replay_render::{build_atlas, game, scene, skin, surface::SurfaceRenderer};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Fullscreen, Window, WindowId};

const SCENE_W: u32 = 1280;
const SCENE_H: u32 = 720;
const BAR_H: f32 = 56.0;
const UI_HOLD: Duration = Duration::from_millis(1600);

struct Player {
    game: game::GameData,
    skin: skin::ResolvedSkin,
    atlas: osu_replay_render::draw::Atlas,
    fonts: osu_replay_render::Fonts,
    state: scene::SceneState,
    renderer: Option<SurfaceRenderer>,
    window: Option<Window>,
    start: f64,
    end: f64,
    t: f64,
    rate: f64,
    playing: bool,
    last_tick: Instant,
    ui_until: Instant,
    dragging: bool,
    cursor: [f32; 2],
    over_bar: bool,
    frames: u64,
    shift: bool,
    list: DrawList,
}

impl Player {
    fn new(map: &str, replay: &str, start_ms: Option<f64>) -> Result<Self, String> {
        let game = if replay.trim().is_empty() {
            game::load_autoplay(map, 0, false, false)?
        } else {
            game::load(map, replay)?
        };
        let mut skin = skin::load_skin(None)?;
        let (atlas, fonts) = build_atlas(None, None, None, &mut skin, 8192, None);
        let start = game.snapshots.first().map(|s| s.time).unwrap_or(0.0).max(0.0);
        let end = game.snapshots.last().map(|s| s.time).unwrap_or(0.0).max(start + 1.0);
        let state = scene::SceneState::new(&game, SCENE_W, SCENE_H);
        let t = start_ms.map(|v| v.clamp(start, end)).unwrap_or(start);
        Ok(Self {
            rate: game.rate,
            game,
            skin,
            atlas,
            fonts,
            state,
            renderer: None,
            window: None,
            start,
            end,
            t,
            playing: true,
            last_tick: Instant::now(),
            ui_until: Instant::now() + Duration::from_secs(6),
            dragging: false,
            cursor: [SCENE_W as f32 / 2.0, SCENE_H as f32 / 2.0],
            over_bar: false,
            frames: 0,
            shift: false,
            list: DrawList::new(),
        })
    }

    fn seek_to(&mut self, t: f64) {
        self.t = t.clamp(self.start, self.end);
        self.state = scene::SceneState::new(&self.game, SCENE_W, SCENE_H);
        self.last_tick = Instant::now();
        self.ui_until = Instant::now() + UI_HOLD;
    }

    fn toggle_play(&mut self) {
        if !self.playing && self.t >= self.end - 1.0 {
            self.seek_to(self.start);
        }
        self.playing = !self.playing;
        self.last_tick = Instant::now();
        self.ui_until = Instant::now() + UI_HOLD;
    }

    /// 窗口物理坐标 → 场景像素(处理等比 letterbox)。
    fn scene_pos(&self, p: winit::dpi::PhysicalPosition<f64>) -> [f32; 2] {
        let (ww, wh) = self
            .window
            .as_ref()
            .map(|w| {
                let s = w.inner_size();
                (s.width as f32, s.height as f32)
            })
            .unwrap_or((SCENE_W as f32, SCENE_H as f32));
        let scale = (ww / SCENE_W as f32).min(wh / SCENE_H as f32).max(0.0001);
        let ox = (ww - SCENE_W as f32 * scale) * 0.5;
        let oy = (wh - SCENE_H as f32 * scale) * 0.5;
        [((p.x as f32 - ox) / scale), ((p.y as f32 - oy) / scale)]
    }

    fn bar_rect(&self) -> (f32, f32, f32) {
        let w = SCENE_W as f32;
        let h = SCENE_H as f32;
        (56.0, w - 132.0, h - 28.0)
    }

    fn hit_bar(&self, p: [f32; 2]) -> bool {
        let (x0, x1, y) = self.bar_rect();
        p[0] >= x0 - 12.0 && p[0] <= x1 + 12.0 && p[1] >= y - 20.0 && p[1] <= y + 20.0
    }

    fn hit_play(&self, p: [f32; 2]) -> bool {
        let y = SCENE_H as f32 - 28.0;
        (p[0] - 28.0).powi(2) + (p[1] - y).powi(2) <= 18.0 * 18.0
    }

    fn ui_alpha(&self) -> f32 {
        if self.dragging || !self.playing || Instant::now() < self.ui_until {
            1.0
        } else {
            0.0
        }
    }

    fn draw_osd(&mut self, list: &mut DrawList) {
        let a = self.ui_alpha();
        if a <= 0.0 {
            return;
        }
        let w = SCENE_W as f32;
        let h = SCENE_H as f32;
        let y = h - 28.0;
        let (x0, x1, _) = self.bar_rect();
        let frac = ((self.t - self.start) / (self.end - self.start).max(1.0)).clamp(0.0, 1.0) as f32;

        // 底部渐变遮罩
        list.rounded_rect(
            [w * 0.5, h],
            [w, BAR_H * 2.0],
            0.0,
            Colour::BLACK.opacity(0.0),
            Colour::BLACK.opacity(0.72 * a),
            Blend::Alpha,
        );
        // 进度轨道
        list.rounded_rect(
            [(x0 + x1) * 0.5, y],
            [x1 - x0, 5.0],
            2.5,
            Colour::WHITE.opacity(0.22 * a),
            Colour::WHITE.opacity(0.22 * a),
            Blend::Alpha,
        );
        // 已播放
        let fw = (x1 - x0) * frac;
        if fw > 1.0 {
            list.rounded_rect(
                [x0 + fw * 0.5, y],
                [fw, 5.0],
                2.5,
                Colour::from_hex(0x66d9ff).opacity(a),
                Colour::from_hex(0x3aa0ff).opacity(a),
                Blend::Alpha,
            );
        }
        // 拖拽圆点
        let knob = x0 + fw;
        list.disc(
            [knob, y],
            if self.over_bar || self.dragging { 7.0 } else { 5.0 },
            Colour::WHITE.opacity(a),
            Colour::WHITE.opacity(a),
            Blend::Alpha,
        );

        // 播放/暂停按钮
        list.disc(
            [28.0, y],
            16.0,
            Colour::WHITE.opacity(0.12 * a),
            Colour::WHITE.opacity(0.12 * a),
            Blend::Alpha,
        );
        if self.playing {
            for dx in [-4.0f32, 3.0] {
                list.rounded_rect(
                    [28.0 + dx, y],
                    [3.0, 13.0],
                    1.0,
                    Colour::WHITE.opacity(a),
                    Colour::WHITE.opacity(a),
                    Blend::Alpha,
                );
            }
        } else {
            list.polygon(
                &[[22.0, y - 8.0], [22.0, y + 8.0], [35.0, y]],
                Colour::WHITE.opacity(a),
                Blend::Alpha,
            );
        }

        // 时间
        let fmt = |ms: f64| {
            let total = (ms.max(0.0) / 1000.0).round() as u64;
            format!("{}:{:02}", total / 60, total % 60)
        };
        let text = format!("{} / {}", fmt(self.t - self.start), fmt(self.end - self.start));
        let (tw, _, _) = ttf_measure(&self.fonts.semibold, &text, 15.0, 0.0);
        draw_ttf_text(
            list,
            &self.atlas,
            &self.fonts.semibold,
            false,
            &text,
            [w - 24.0 - tw * 0.5, y],
            15.0,
            Colour::WHITE.opacity(0.85 * a),
            0.0,
            Blend::Alpha,
        );
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f64().min(0.1);
        self.last_tick = now;
        if self.playing {
            self.t += dt * 1000.0 * self.rate;
            if self.t >= self.end {
                self.t = self.end;
                self.playing = false;
                self.ui_until = Instant::now() + UI_HOLD;
            }
        }

        let snap = game::snapshot_at(&self.game, self.t);
        let assets = scene::Assets {
            atlas: &self.atlas,
            bold: &self.fonts.bold,
            semibold: &self.fonts.semibold,
            light: &self.fonts.light,
            venera: &self.fonts.venera,
            regular: &self.fonts.regular,
            skin: &self.skin,
        };
        let mut list = std::mem::replace(&mut self.list, DrawList::new());
        list.clear();
        self.state.build_frame(&self.game, &assets, &snap, &mut list);
        self.draw_osd(&mut list);
        list.finish();
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.render(&list, [0.015, 0.02, 0.035, 1.0]);
        }
        self.list = list;
        self.frames += 1;
    }

    fn handle_key(&mut self, code: KeyCode, shift: bool, event_loop: &ActiveEventLoop) {
        match code {
            KeyCode::Space => self.toggle_play(),
            KeyCode::ArrowLeft => self.seek_to(self.t - if shift { 1000.0 } else { 5000.0 }),
            KeyCode::ArrowRight => self.seek_to(self.t + if shift { 1000.0 } else { 5000.0 }),
            KeyCode::Home => self.seek_to(self.start),
            KeyCode::End => self.seek_to(self.end),
            KeyCode::Escape => event_loop.exit(),
            KeyCode::KeyF => {
                if let Some(window) = &self.window {
                    let fullscreen = window.fullscreen().is_some();
                    window.set_fullscreen(if fullscreen {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    });
                }
            }
            _ => {}
        }
        self.ui_until = Instant::now() + UI_HOLD;
    }
}

impl ApplicationHandler for Player {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("OPP Detached Preview · Wayland direct present")
                    .with_inner_size(LogicalSize::new(SCENE_W, SCENE_H))
                    .with_min_inner_size(LogicalSize::new(640, 360)),
            )
            .expect("create window");
        let raw_window = window.window_handle().expect("window handle").as_raw();
        let raw_display = window.display_handle().expect("display handle").as_raw();
        let renderer = SurfaceRenderer::new(
            SCENE_W,
            SCENE_H,
            &self.atlas,
            raw_display,
            raw_window,
        )
        .expect("wgpu surface");
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.last_tick = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Resized(size) => {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(size.width.max(1), size.height.max(1));
                }
            }
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.shift = modifiers.state().shift_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && let PhysicalKey::Code(code) = event.physical_key
                {
                    self.handle_key(code, self.shift, event_loop);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = self.scene_pos(position);
                self.cursor = p;
                self.over_bar = self.hit_bar(p) || self.hit_play(p);
                self.ui_until = Instant::now() + UI_HOLD;
                if self.dragging {
                    let (x0, x1, _) = self.bar_rect();
                    let frac = ((p[0] - x0) / (x1 - x0)).clamp(0.0, 1.0) as f64;
                    self.seek_to(self.start + (self.end - self.start) * frac);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let p = self.cursor;
                if self.hit_play(p) {
                    self.toggle_play();
                } else if self.hit_bar(p) {
                    self.dragging = true;
                    let (x0, x1, _) = self.bar_rect();
                    let frac = ((p[0] - x0) / (x1 - x0)).clamp(0.0, 1.0) as f64;
                    self.seek_to(self.start + (self.end - self.start) * frac);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => self.dragging = false,
            WindowEvent::RedrawRequested => {
                self.frame();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let map = args.next().unwrap_or_else(|| {
        "testset/THE ORAL CIGARETTES - ReI (Nevo) [Rain].osu".to_string()
    });
    let replay = args.next().unwrap_or_else(|| "/tmp/bench/rei_bench.osr".to_string());
    let start_ms = args.next().and_then(|v| v.parse::<f64>().ok());
    let player = Player::new(&map, &replay, start_ms).unwrap_or_else(|e| panic!("load: {e}"));
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut player = player;
    event_loop.run_app(&mut player).expect("run app");
}
