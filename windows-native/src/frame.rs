//! Thick glowing frame around the terminal being dictated to. A click-through, per-pixel-alpha
//! window laid exactly over the terminal's visible bounds; only the edge is painted. It is
//! re-rendered only when the colour or the terminal's position/size changes.
use tiny_skia::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

pub struct Frame {
    hwnd: HWND,
    target: Option<HWND>,
    rect: RECT,
    rgb: (u8, u8, u8),
    visible: bool,
    scale: f32,
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// Visible bounds of a window (without the invisible resize borders).
pub fn visible_bounds(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

impl Frame {
    pub fn new() -> Result<Frame> {
        unsafe {
            let inst = GetModuleHandleW(None)?;
            let cls = w!("TenFourTargetFrame");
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
                w!("10-4 frame"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(inst.into()),
                None,
            )?;
            Ok(Frame {
                hwnd,
                target: None,
                rect: RECT::default(),
                rgb: (0, 0, 0),
                visible: false,
                scale: 1.0,
            })
        }
    }

    pub fn show(&mut self, target: HWND, rgb: (u8, u8, u8)) {
        self.target = Some(target);
        self.rgb = rgb;
        self.scale = crate::terminal::monitor_work_area(target).1 as f32 / 96.0;
        self.rect = RECT::default(); // force a render
        self.visible = true;
        self.tick();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn set_color(&mut self, rgb: (u8, u8, u8)) {
        if self.visible && rgb != self.rgb {
            self.rgb = rgb;
            self.render();
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = false;
        self.target = None;
    }

    /// Follow the terminal if it moved or resized; hide while it is minimised.
    pub fn tick(&mut self) {
        let Some(t) = self.target else { return };
        if !self.visible {
            return;
        }
        if unsafe { IsIconic(t) }.as_bool() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.rect = RECT::default();
            return;
        }
        let Some(r) = visible_bounds(t) else { return };
        if r != self.rect {
            self.rect = r;
            self.render();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn render(&self) {
        let r = self.rect;
        let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let Some(mut pm) = Pixmap::new(w, h) else { return };
        let s = self.scale;
        let (cr, cg, cb) = self.rgb;
        let radius = 8.0 * s;
        let mut paint = Paint::default();
        paint.anti_alias = true;
        // soft inner glow: 12 px fading inwards
        let glow = 12.0 * s;
        let steps = 12;
        for i in 0..steps {
            let inset = 3.0 * s + glow * i as f32 / steps as f32;
            let a = 0.30 * (1.0 - i as f32 / steps as f32).powf(1.6);
            paint.set_color(Color::from_rgba8(cr, cg, cb, (a * 255.0) as u8));
            let mut st = Stroke::default();
            st.width = glow / steps as f32 + 0.5;
            if let Some(p) = rounded(
                inset,
                inset,
                w as f32 - 2.0 * inset,
                h as f32 - 2.0 * inset,
                (radius - inset).max(2.0),
            ) {
                pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
            }
        }
        // solid edge: 3 px
        paint.set_color(Color::from_rgba8(cr, cg, cb, 245));
        let mut st = Stroke::default();
        st.width = 3.0 * s;
        let e = 1.5 * s;
        if let Some(p) = rounded(e, e, w as f32 - 2.0 * e, h as f32 - 2.0 * e, radius) {
            pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
        }
        unsafe { push_layered(self.hwnd, &pm, r.left, r.top) };
    }
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 2.0 * r || h <= 2.0 * r {
        return None;
    }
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
    pb.finish()
}

/// Copy an RGBA premultiplied pixmap into a DIB and push it to a layered window at (x, y).
pub unsafe fn push_layered(hwnd: HWND, pm: &Pixmap, x: i32, y: i32) {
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
        if let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, dib.into());
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            for (d, s) in px.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let dst = POINT { x, y };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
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
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}
