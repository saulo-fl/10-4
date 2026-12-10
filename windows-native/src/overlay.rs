//! Native "Glass" pill: a port of overlay_glass.html drawn with tiny-skia + GDI text into a
//! per-pixel-alpha layered window. Never takes focus, click-through, shows on the monitor
//! of the terminal being dictated to.
use std::time::Instant;
use tiny_skia::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

const W: f32 = 340.0;
const H: f32 = 92.0;
const MARGIN_BOTTOM: f32 = 70.0;
const NUM_BARS: usize = 40;
const MAX_H: f32 = 30.0;
pub const TIMER_ID: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Rec,
    Proc,
    Sent,
    Error,
}

impl State {
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            State::Rec => (0x3B, 0x82, 0xF6),
            State::Proc => (0x9a, 0xa3, 0xb2),
            State::Sent => (0x22, 0xc5, 0x5e),
            State::Error => (0xef, 0x44, 0x44),
        }
    }
}

pub struct Overlay {
    pub hwnd: HWND,
    visible: bool,
    state: State,
    accent: [f32; 3],
    dest: String,
    current: [f32; NUM_BARS],
    t: f32,
    level: f32,
    blink_at: Option<Instant>,
    started: Instant,
    scale: f32,
    pos: (i32, i32),
    png_out: std::cell::RefCell<Option<std::path::PathBuf>>,
}

fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [
        a[0] * k + b[0] * (1.0 - k),
        a[1] * k + b[1] * (1.0 - k),
        a[2] * k + b[2] * (1.0 - k),
    ]
}
fn col(c: [f32; 3], a: f32) -> Color {
    Color::from_rgba(c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, a.clamp(0.0, 1.0)).unwrap()
}
fn rgbf(c: (u8, u8, u8)) -> [f32; 3] {
    [c.0 as f32, c.1 as f32, c.2 as f32]
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

impl Overlay {
    pub fn new() -> Result<Overlay> {
        unsafe {
            let inst = GetModuleHandleW(None)?;
            let cls = w!("TenFourGlassOverlay");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst.into(),
                lpszClassName: cls,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW,
                cls,
                w!("10-4"),
                WS_POPUP,
                0,
                0,
                W as i32,
                H as i32,
                None,
                None,
                Some(inst.into()),
                None,
            )?;
            Ok(Overlay {
                hwnd,
                visible: false,
                state: State::Rec,
                accent: rgbf(State::Rec.rgb()),
                dest: "Terminal".into(),
                current: [0.0; NUM_BARS],
                t: 0.0,
                level: 0.0,
                blink_at: None,
                started: Instant::now(),
                scale: 1.0,
                pos: (-10000, -10000),
                png_out: Default::default(),
            })
        }
    }

    /// Test aid: render every state to PNG files (no window shown).
    pub fn demo(dir: &std::path::Path, dest: &str) -> Result<()> {
        let mut o = Overlay::new()?;
        o.dest = dest.into();
        for (name, st) in [
            ("rec", State::Rec),
            ("proc", State::Proc),
            ("sent", State::Sent),
            ("error", State::Error),
        ] {
            o.state = st;
            o.accent = rgbf(st.rgb());
            o.visible = true;
            o.blink_at = None;
            o.level = 0.8;
            for _ in 0..40 {
                o.tick();
            }
            *o.png_out.borrow_mut() = Some(dir.join(format!("overlay_{name}.png")));
            o.render();
        }
        o.visible = false;
        Ok(())
    }

    /// Show on the monitor that holds `target` (bottom centre of its work area).
    pub fn show(&mut self, state: State, target: Option<HWND>) {
        if let Some(t) = target {
            self.dest = crate::terminal::clean_title(t);
            let (wa, dpi) = crate::terminal::monitor_work_area(t);
            self.scale = dpi as f32 / 96.0;
            let w = (W * self.scale) as i32;
            let h = (H * self.scale) as i32;
            self.pos = (
                (wa.left + wa.right - w) / 2,
                wa.bottom - h - (MARGIN_BOTTOM * self.scale) as i32,
            );
        }
        if state == State::Rec && (self.state != State::Rec || !self.visible) {
            self.blink_at = Some(Instant::now());
        }
        if !self.visible {
            self.current = [0.0; NUM_BARS];
            self.accent = rgbf(state.rgb());
        }
        self.state = state;
        self.render();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            SetTimer(Some(self.hwnd), TIMER_ID, 16, None);
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ID);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
    }

    pub fn set_level(&mut self, v: f32) {
        self.level = v.clamp(0.0, 1.0);
    }

    /// One animation frame (called from WM_TIMER).
    pub fn tick(&mut self) {
        if !self.visible {
            return;
        }
        self.t += 0.05;
        // accent colour transition (~.35 s)
        self.accent = mix(rgbf(self.state.rgb()), self.accent, 0.12);
        let mid = (NUM_BARS - 1) as f32 / 2.0;
        for i in 0..NUM_BARS {
            let dist = (i as f32 - mid).abs() / mid;
            let env = (1.0 - dist).powf(0.55);
            let target = match self.state {
                State::Rec => self.level * env * (0.55 + 0.45 * (self.t * 2.1 + i as f32 * 0.4).sin().abs()),
                State::Proc => {
                    let phase = (self.t * 3.5) % (NUM_BARS as f32 + 8.0) - 4.0;
                    let d = i as f32 - phase;
                    (-(d * d) * 0.07).exp() * 0.55 + 0.04
                }
                State::Sent => ((self.t * 2.6 + i as f32 * 0.12).sin() * 0.25 + 0.35) * env,
                State::Error => 0.05,
            };
            self.current[i] += (target - self.current[i]) * 0.3;
        }
        self.render();
    }

    fn render(&self) {
        let s = self.scale;
        let (pw, ph) = ((W * s).round() as u32, (H * s).round() as u32);
        let Some(mut pm) = Pixmap::new(pw, ph) else { return };
        let acc = self.accent;
        let white = [255.0, 255.0, 255.0];
        let black = [0.0, 0.0, 0.0];
        let light = mix(acc, white, 0.7);
        let dark = mix(acc, black, 0.7);
        let r = H * 0.42;
        let ts = Transform::from_scale(s, s);

        // pill
        let pill = rounded_rect(0.0, 0.0, W, H, r);
        let mut p = Paint::default();
        p.anti_alias = true;
        p.shader = LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(0.0, H),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(28, 30, 40, 255)),
                GradientStop::new(1.0, Color::from_rgba8(12, 14, 20, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        pm.fill_path(&pill, &p, FillRule::Winding, ts, None);
        // glass sheen
        p.shader = LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(0.0, H),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, 26)),
                GradientStop::new(0.35, Color::from_rgba8(255, 255, 255, 5)),
                GradientStop::new(0.6, Color::from_rgba8(255, 255, 255, 0)),
                GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, 46)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        pm.fill_path(&pill, &p, FillRule::Winding, ts, None);
        // accent glow from below (radial ellipse at 50% 120%)
        p.shader = RadialGradient::new(
            Point::from_xy(W / 2.0, H * 1.2),
            Point::from_xy(W / 2.0, H * 1.2),
            W * 0.6,
            vec![
                GradientStop::new(0.0, col(acc, 0.18)),
                GradientStop::new(1.0, col(acc, 0.0)),
            ],
            SpreadMode::Pad,
            Transform::from_scale(1.0, 0.45).post_translate(0.0, H * 1.2 * 0.55),
        )
        .unwrap_or(Shader::SolidColor(Color::TRANSPARENT));
        pm.fill_path(&pill, &p, FillRule::Winding, ts, None);
        // inset top highlight: a hairline that fades out towards the middle
        let mut sp = Paint::default();
        sp.anti_alias = true;
        sp.shader = LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(0.0, H * 0.55),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, 46)),
                GradientStop::new(1.0, Color::from_rgba8(255, 255, 255, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        let mut st = Stroke::default();
        st.width = 1.0;
        let hl = rounded_rect(0.5, 0.5, W - 1.0, H - 1.0, r - 0.5);
        pm.stroke_path(&hl, &sp, &st, ts, None);

        // dot (7px) with soft glow; pulses in Rec, fades in Proc
        let (dot_cx, ban_cy) = (18.0 + 2.0 + 3.5, 25.0);
        let secs = self.started.elapsed().as_secs_f32();
        let (glow_r, dot_a) = match self.state {
            State::Rec => (
                8.0 + 7.0 * (0.5 - 0.5 * (secs * std::f32::consts::TAU / 1.6).cos()),
                1.0,
            ),
            State::Proc => (
                8.0,
                0.45 + 0.55 * (0.5 - 0.5 * (secs * std::f32::consts::TAU / 1.2).cos()),
            ),
            _ => (8.0, 1.0),
        };
        p.shader = RadialGradient::new(
            Point::from_xy(dot_cx, ban_cy),
            Point::from_xy(dot_cx, ban_cy),
            3.5 + glow_r * 0.6,
            vec![
                GradientStop::new(0.0, col(acc, 0.45 * dot_a)),
                GradientStop::new(1.0, col(acc, 0.0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        if let Some(c) = PathBuilder::from_circle(dot_cx, ban_cy, 3.5 + glow_r * 0.6) {
            pm.fill_path(&c, &p, FillRule::Winding, ts, None);
        }
        p.shader = RadialGradient::new(
            Point::from_xy(dot_cx - 1.0, ban_cy - 1.0),
            Point::from_xy(dot_cx - 1.0, ban_cy - 1.0),
            4.2,
            vec![
                GradientStop::new(0.0, col(light, dot_a)),
                GradientStop::new(0.6, col(acc, dot_a)),
                GradientStop::new(1.0, col(dark, dot_a)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        if let Some(c) = PathBuilder::from_circle(dot_cx, ban_cy, 3.5) {
            pm.fill_path(&c, &p, FillRule::Winding, ts, None);
        }

        // waveform: 40 bars, 2.5 px wide, 2.5 px gap, centred, up to 30 px
        let total = NUM_BARS as f32 * 2.5 + (NUM_BARS - 1) as f32 * 2.5;
        let x0 = (W - total) / 2.0;
        let wave_cy = 61.0;
        for (i, v) in self.current.iter().enumerate() {
            let h = (v * MAX_H).max(2.0);
            let x = x0 + i as f32 * 5.0;
            let y = wave_cy - h / 2.0;
            p.shader = LinearGradient::new(
                Point::from_xy(0.0, y),
                Point::from_xy(0.0, y + h),
                vec![
                    GradientStop::new(0.0, col(light, 1.0)),
                    GradientStop::new(0.55, col(acc, 1.0)),
                    GradientStop::new(1.0, col(dark, 1.0)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or(Shader::SolidColor(col(acc, 1.0)));
            pm.fill_path(&rounded_rect(x, y, 2.5, h, 1.25), &p, FillRule::Winding, ts, None);
        }

        // blink of the destination name when recording starts: 3 x .42 s, opacity 1 -> .3 -> 1
        let dest_alpha = match self.blink_at {
            Some(t0) if t0.elapsed().as_secs_f32() < 1.26 => {
                let ph = (t0.elapsed().as_secs_f32() / 0.42).fract();
                1.0 - 0.7 * (0.5 - 0.5 * (ph * std::f32::consts::TAU).cos())
            }
            _ => 1.0,
        };
        self.present(pm, s, ban_cy, acc, dest_alpha);
    }

    /// Copy to a DIB, draw text with GDI, push with UpdateLayeredWindow.
    fn present(&self, pm: Pixmap, s: f32, ban_cy: f32, acc: [f32; 3], dest_alpha: f32) {
        unsafe {
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return;
            };
            let old = SelectObject(mem, dib.into());
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            for (d, sp) in px.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
                d[0] = sp[2];
                d[1] = sp[1];
                d[2] = sp[0];
                d[3] = sp[3];
            }
            let alpha: Vec<u8> = px.iter().skip(3).step_by(4).copied().collect();

            // text
            SetBkMode(mem, TRANSPARENT);
            let font = |px_size: f32, weight: i32, face: PCWSTR| {
                CreateFontW(
                    -(px_size * s).round() as i32,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    face,
                )
            };
            let f_tag = font(11.0, 500, w!("Segoe UI"));
            let f_star = font(11.0, 700, w!("Segoe UI Symbol"));
            let f_dest = font(12.5, 600, w!("Segoe UI"));
            let cy = (ban_cy * s) as i32;
            let mut x = ((18.0 + 2.0 + 7.0 + 8.0) * s) as i32;
            let draw = |hfont: HFONT, txt: &str, x: i32, color: (u8, u8, u8), extra: i32, maxw: i32| -> i32 {
                SelectObject(mem, hfont.into());
                SetTextCharacterExtra(mem, extra);
                SetTextColor(
                    mem,
                    COLORREF(color.0 as u32 | (color.1 as u32) << 8 | (color.2 as u32) << 16),
                );
                let mut wide: Vec<u16> = txt.encode_utf16().collect();
                let mut sz = SIZE::default();
                let _ = GetTextExtentPoint32W(mem, &wide, &mut sz);
                let tw = sz.cx.min(maxw);
                let mut rc = RECT {
                    left: x,
                    top: cy - sz.cy,
                    right: x + tw,
                    bottom: cy + sz.cy,
                };
                DrawTextW(
                    mem,
                    &mut wide,
                    &mut rc,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                tw
            };
            x += draw(
                f_tag,
                "DICTANDO A",
                x,
                (0xa0, 0xa8, 0xb8),
                (s * 0.55).round() as i32,
                400,
            ) + (10.0 * s) as i32;
            let a = (acc[0] as u8, acc[1] as u8, acc[2] as u8);
            x += draw(f_star, "\u{2733}", x, a, 0, 100) + (5.0 * s) as i32;
            let dv = (255.0 * dest_alpha + 30.0 * (1.0 - dest_alpha)) as u8;
            draw(f_dest, &self.dest, x, (dv, dv, dv), 0, (230.0 * s) as i32);
            for f in [f_tag, f_star, f_dest] {
                let _ = DeleteObject(f.into());
            }
            // GDI zeroes alpha where it draws: restore the pill's alpha
            for (i, a) in alpha.iter().enumerate() {
                px[i * 4 + 3] = *a;
            }
            if let Some(path) = self.png_out.borrow_mut().take() {
                if let Some(mut out) = Pixmap::new(w as u32, h as u32) {
                    for (d, sp) in out.data_mut().chunks_exact_mut(4).zip(px.chunks_exact(4)) {
                        d.copy_from_slice(&[sp[2], sp[1], sp[0], sp[3]]);
                    }
                    let _ = out.save_png(path);
                }
            }

            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let dst = POINT {
                x: self.pos.0,
                y: self.pos.1,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&dst),
                Some(&size),
                Some(mem),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(mem, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
        }
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.5523 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}
