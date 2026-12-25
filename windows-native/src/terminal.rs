//! Terminal windows: remember the last one used, type into it, read its screen, tint its border.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

static LAST_TERMINAL: AtomicIsize = AtomicIsize::new(0);
static CLASSES: OnceLock<Vec<String>> = OnceLock::new();
/// Lower-case executable names of chat apps that count as a target (e.g. "hermes.exe").
static APPS: OnceLock<Vec<String>> = OnceLock::new();

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Title shown in the overlay: drop leading icons/symbols ("✳ My project" -> "My project").
pub fn clean_title(h: HWND) -> String {
    let t = title(h);
    let t = t.trim_start_matches(|c: char| !(c.is_alphanumeric() || c == '(' || c == '¿' || c == '¡'));
    if t.trim().is_empty() {
        "Terminal".into()
    } else {
        t.trim().into()
    }
}

fn is_terminal(h: HWND) -> bool {
    if h.is_invalid() || !unsafe { IsWindowVisible(h) }.as_bool() {
        return false;
    }
    let c = class_name(h);
    CLASSES.get().map(|v| v.iter().any(|x| *x == c)).unwrap_or(false)
}

/// File name of the process that owns `h`, lower case ("hermes.exe").
fn exe_name(h: HWND) -> String {
    use windows::Win32::System::Threading::*;
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }
}

/// Chromium content child of an Electron window (where keyboard input is delivered).
fn render_widget(top: HWND) -> Option<HWND> {
    let mut all: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(
            Some(top),
            Some(collect_child),
            LPARAM(&mut all as *mut Vec<isize> as isize),
        );
    }
    all.into_iter()
        .map(|v| HWND(v as *mut _))
        .find(|c| class_name(*c) == "Chrome_RenderWidgetHostHWND")
}

/// A main window of a listed chat app (Electron): visible, not a tool window (pet overlay,
/// quick entry), with Chromium content inside.
pub fn is_app(h: HWND) -> bool {
    let Some(apps) = APPS.get() else { return false };
    if apps.is_empty() || h.is_invalid() || !unsafe { IsWindowVisible(h) }.as_bool() {
        return false;
    }
    if class_name(h) != "Chrome_WidgetWin_1" {
        return false;
    }
    let ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }
    let exe = exe_name(h);
    apps.iter().any(|a| *a == exe) && render_widget(h).is_some()
}

fn is_target(h: HWND) -> bool {
    is_terminal(h) || is_app(h)
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    if is_target(h) && LAST_TERMINAL.swap(h.0 as isize, Ordering::SeqCst) != h.0 as isize {
        crate::log!(
            "track: terminal active -> hwnd={} '{}'",
            h.0 as isize,
            clean_title(h)
        );
    }
}

/// Install the foreground hook. Must run on a thread with a message loop.
pub fn start_tracking(classes: Vec<String>, apps: Vec<String>) {
    let _ = CLASSES.set(classes);
    let _ = APPS.set(apps.iter().map(|a| a.to_ascii_lowercase()).collect());
    unsafe {
        let fg = GetForegroundWindow();
        if is_target(fg) {
            LAST_TERMINAL.store(fg.0 as isize, Ordering::SeqCst);
        }
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_invalid() {
            crate::log!("SetWinEventHook failed");
        }
    }
}

unsafe extern "system" fn collect_terminal(h: HWND, out: LPARAM) -> BOOL {
    if is_target(h) {
        unsafe { *(out.0 as *mut isize) = h.0 as isize };
        return FALSE;
    }
    TRUE
}

/// The most recently focused terminal; falls back to the topmost visible one.
pub fn target() -> Option<HWND> {
    let h = HWND(LAST_TERMINAL.load(Ordering::SeqCst) as *mut _);
    if !h.is_invalid() && unsafe { IsWindow(Some(h)) }.as_bool() && is_target(h) {
        return Some(h);
    }
    let mut found: isize = 0;
    unsafe {
        let _ = EnumWindows(Some(collect_terminal), LPARAM(&mut found as *mut isize as isize));
    }
    (found != 0).then(|| HWND(found as *mut _))
}

unsafe extern "system" fn collect_child(h: HWND, out: LPARAM) -> BOOL {
    unsafe { (*(out.0 as *mut Vec<isize>)).push(h.0 as isize) };
    TRUE
}

/// Deepest child window (the input control of Windows Terminal), like the original client.
fn inner_input(top: HWND) -> HWND {
    let mut all: Vec<isize> = vec![top.0 as isize];
    unsafe {
        let _ = EnumChildWindows(
            Some(top),
            Some(collect_child),
            LPARAM(&mut all as *mut Vec<isize> as isize),
        );
    }
    HWND(*all.last().unwrap() as *mut _)
}

pub fn inject(top: HWND, text: &str, submit: bool) -> bool {
    if is_app(top) {
        return inject_app(top, text, submit);
    }
    let inner = inner_input(top);
    crate::log!(
        "injecting {} chars into hwnd={} (top={})",
        text.chars().count(),
        inner.0 as isize,
        top.0 as isize
    );
    unsafe {
        // Windows Terminal drops the first WM_CHAR right after it gains focus
        // ("Muy bien" -> "uy bien"). A posted Shift press types nothing and absorbs that drop.
        let lp_down = LPARAM(1 | (0x2A << 16));
        let lp_up = LPARAM((1 | (0x2A << 16) | (1 << 30) | (1u32 << 31)) as i32 as isize);
        let _ = PostMessageW(Some(inner), WM_KEYDOWN, WPARAM(0x10), lp_down);
        let _ = PostMessageW(Some(inner), WM_KEYUP, WPARAM(0x10), lp_up);
        std::thread::sleep(std::time::Duration::from_millis(50));
        for u in text.encode_utf16() {
            if PostMessageW(Some(inner), WM_CHAR, WPARAM(u as usize), LPARAM(0)).is_err() {
                crate::log!("inject: PostMessage failed");
                return false;
            }
        }
        if submit {
            // CR through the character channel submits in TUIs; a bare VK_RETURN keydown is a newline.
            std::thread::sleep(std::time::Duration::from_millis(200));
            let _ = PostMessageW(Some(inner), WM_CHAR, WPARAM(0x0D), LPARAM(0));
        }
    }
    true
}

/// Give keyboard focus to the chat box of an Electron chat app (UI Automation). The box is the
/// edit element whose class mentions "composer" (Hermes desktop), so it works in any UI language.
unsafe fn focus_chat_box(top: HWND) -> Result<bool> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let uia: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )?;
        let root = uia.ElementFromHandle(top)?;
        let edit = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_EditControlTypeId.0),
        )?;
        let all = root.FindAll(TreeScope_Descendants, &edit)?;
        for i in 0..all.Length()? {
            let el = all.GetElement(i)?;
            let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
            if !cls.contains("composer") || el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                continue;
            }
            let had = el.CurrentHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false);
            if !had {
                el.SetFocus()?;
                // SetFocus puts the caret at the start; dictation goes after any draft.
                std::thread::sleep(std::time::Duration::from_millis(80));
                if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                    if let Ok(r) = tp.DocumentRange() {
                        let _ = r.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &r, TextPatternRangeEndpoint_End);
                        let _ = r.Select();
                    }
                }
            }
            crate::log!("app: chat box found (had focus: {had})");
            return Ok(true);
        }
        Ok(false)
    }
}

/// Type into an Electron chat app: focus its chat box, post the characters to the Chromium
/// content window, then a full Enter key press (the chat box submits on keydown, not on WM_CHAR).
fn inject_app(top: HWND, text: &str, submit: bool) -> bool {
    let Some(rw) = render_widget(top) else {
        crate::log!("app: no Chromium content window");
        return false;
    };
    match unsafe { focus_chat_box(top) } {
        Ok(true) => {}
        Ok(false) => {
            crate::log!("app: chat box not found");
            return false;
        }
        Err(e) => {
            crate::log!("app: UI Automation failed: {e}");
            return false;
        }
    }
    crate::log!(
        "injecting {} chars into app hwnd={} (top={})",
        text.chars().count(),
        rw.0 as isize,
        top.0 as isize
    );
    unsafe {
        std::thread::sleep(std::time::Duration::from_millis(80));
        // End key: caret after any draft (backs up the UIA selection, which not every box honours).
        let end_sc = (0x4F << 16) | (1 << 24);
        let _ = PostMessageW(Some(rw), WM_KEYDOWN, WPARAM(0x23), LPARAM(1 | end_sc));
        let _ = PostMessageW(Some(rw), WM_KEYUP, WPARAM(0x23), LPARAM((1 | end_sc | (1 << 30) | (1u32 << 31) as isize) as isize));
        std::thread::sleep(std::time::Duration::from_millis(30));
        for u in text.encode_utf16() {
            if PostMessageW(Some(rw), WM_CHAR, WPARAM(u as usize), LPARAM(0)).is_err() {
                crate::log!("inject: PostMessage failed");
                return false;
            }
        }
        if submit {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let sc = 0x1C << 16; // Enter scan code
            let _ = PostMessageW(Some(rw), WM_KEYDOWN, WPARAM(0x0D), LPARAM(1 | sc));
            let _ = PostMessageW(Some(rw), WM_CHAR, WPARAM(0x0D), LPARAM(1 | sc));
            let up = (1 | sc | (1 << 30) | (1u32 << 31) as isize) as isize;
            let _ = PostMessageW(Some(rw), WM_KEYUP, WPARAM(0x0D), LPARAM(up));
        }
    }
    true
}

/// Work area of the monitor that holds `h`.
pub fn monitor_work_area(h: HWND) -> (RECT, u32) {
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(
            mon,
            windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
            &mut dx,
            &mut dy,
        );
        (mi.rcWork, dx)
    }
}

/// Tint the window border (Windows 11). `None` restores the system colour.
pub fn set_border(h: HWND, rgb: Option<(u8, u8, u8)>) {
    let v: u32 = match rgb {
        Some((r, g, b)) => (r as u32) | ((g as u32) << 8) | ((b as u32) << 16),
        None => 0xFFFF_FFFF, // DWMWA_COLOR_DEFAULT
    };
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &v as *const u32 as *const _, 4);
    }
}

/// Colour of the selected tab (Windows Terminal lets you colour tabs). `None` if the tab has no
/// colour of its own (grey/neutral) or it cannot be read. Works even if the window is covered.
pub fn tab_color(top: HWND) -> Option<(u8, u8, u8)> {
    let tab = unsafe { selected_tab_rect(top) }.ok()?;
    let mut wr = RECT::default();
    unsafe { GetWindowRect(top, &mut wr) }.ok()?;
    let (w, h) = (wr.right - wr.left, wr.bottom - wr.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let px = unsafe { capture_window(top, w, h) }?;
    // sample a column inside the tab, clear of its rounded corner, icon and text
    let x = (tab.left - wr.left + 6).clamp(0, w - 1);
    let th = tab.bottom - tab.top;
    let mut samples: Vec<(u8, u8, u8)> = Vec::new();
    for dy in (th * 35 / 100)..(th * 90 / 100) {
        let y = (tab.top - wr.top + dy).clamp(0, h - 1);
        let i = ((y * w + x) * 4) as usize;
        samples.push((px[i + 2], px[i + 1], px[i]));
    }
    if samples.is_empty() {
        return None;
    }
    samples.sort_by_key(|c| c.0 as u32 + c.1 as u32 + c.2 as u32);
    let c = samples[samples.len() / 2];
    let (mx, mn) = (c.0.max(c.1).max(c.2), c.0.min(c.1).min(c.2));
    // neutral grey = default tab, not a colour the user chose
    (mx as i32 - mn as i32 >= 40).then_some(c)
}

unsafe fn selected_tab_rect(top: HWND) -> Result<RECT> {
    unsafe {
        let uia: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )?;
        let root = uia.ElementFromHandle(top)?;
        let is_tab = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_TabItemControlTypeId.0),
        )?;
        let selected =
            uia.CreatePropertyCondition(UIA_SelectionItemIsSelectedPropertyId, &VARIANT::from(true))?;
        let cond = uia.CreateAndCondition(&is_tab, &selected)?;
        let el = root.FindFirst(TreeScope_Descendants, &cond)?;
        el.CurrentBoundingRectangle()
    }
}

/// Window pixels (BGRA, top-down) via PrintWindow, so covered windows can be read too.
unsafe fn capture_window(h: HWND, w: i32, hh: i32) -> Option<Vec<u8>> {
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -hh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut out = None;
        if let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, dib.into());
            // PW_RENDERFULLCONTENT (2): needed for DirectComposition apps like Windows Terminal
            let ok = windows::Win32::Storage::Xps::PrintWindow(
                h,
                mem,
                windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(2),
            );
            if ok.as_bool() {
                out = Some(std::slice::from_raw_parts(bits as *const u8, (w * hh * 4) as usize).to_vec());
            }
            SelectObject(mem, old);
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

/// Test aid: list every element with a text pattern (class name and text length only).
pub fn debug_text_elements(top: HWND) -> Result<Vec<String>> {
    unsafe {
        let uia: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )?;
        let root = uia.ElementFromHandle(top)?;
        let cond = uia.CreatePropertyCondition(UIA_IsTextPatternAvailablePropertyId, &VARIANT::from(true))?;
        let all = root.FindAll(TreeScope_Descendants, &cond)?;
        let mut v = Vec::new();
        for i in 0..all.Length()? {
            let el = all.GetElement(i)?;
            let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
            let name_len = el.CurrentName().map(|b| b.len()).unwrap_or(0);
            let off = el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
            let tp: IUIAutomationTextPattern = el.GetCurrentPatternAs(UIA_TextPatternId)?;
            let doc = tp.DocumentRange()?.GetText(-1)?.len();
            let vis = tp.GetVisibleRanges()?.Length()?;
            v.push(format!(
                "class={cls} offscreen={off} name_len={name_len} doc_len={doc} visible_ranges={vis}"
            ));
        }
        Ok(v)
    }
}

/// Text currently visible in the terminal (UI Automation). Memory only; never logged.
pub fn visible_text(top: HWND) -> Result<String> {
    unsafe {
        let uia: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )?;
        let root = uia.ElementFromHandle(top)?;
        let has_text =
            uia.CreatePropertyCondition(UIA_IsTextPatternAvailablePropertyId, &VARIANT::from(true))?;
        // Windows Terminal: the buffer is the "TermControl"; other text elements are tab titles.
        let term =
            uia.CreatePropertyCondition(UIA_ClassNamePropertyId, &VARIANT::from(BSTR::from("TermControl")))?;
        let cond = uia.CreateAndCondition(&has_text, &term)?;
        let el = match root.FindFirst(TreeScope_Descendants, &cond) {
            Ok(e) => e,
            Err(_) => root.FindFirst(TreeScope_Descendants, &has_text)?,
        };
        let tp: IUIAutomationTextPattern = el.GetCurrentPatternAs(UIA_TextPatternId)?;
        let ranges = tp.GetVisibleRanges()?;
        let mut out = String::new();
        for i in 0..ranges.Length()? {
            let r = ranges.GetElement(i)?;
            out.push_str(&r.GetText(-1)?.to_string());
            out.push('\n');
        }
        if out.trim().len() < 200 {
            // Some hosts report only the cursor line as "visible": take the tail of the buffer.
            let all = tp.DocumentRange()?.GetText(-1)?.to_string();
            let tail: String = all
                .trim_end()
                .chars()
                .rev()
                .take(12_000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            out = tail;
        }
        Ok(out)
    }
}

/// From screen text, keep the words a speech model is likely to miss: names, CamelCase,
/// acronyms, words with digits. Most recent first, deduplicated.
pub fn context_terms(screen: &str, last_lines: usize, max_terms: usize) -> Vec<String> {
    let lines: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(last_lines);
    let mut terms: Vec<String> = Vec::new();
    for line in lines[start..].iter().rev() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        for (i, raw) in toks.iter().enumerate().rev() {
            let w = raw.trim_matches(|c: char| {
                !(c.is_alphanumeric() || c == '-' || c == '.' || c == '_') || c == '.'
            });
            if w.chars().count() < 3
                || w.chars().count() > 40
                || w.contains("://")
                || w.contains('\\')
                || w.contains('/')
            {
                continue;
            }
            if !w.chars().any(|c| c.is_alphabetic()) {
                continue;
            }
            // code and UI noise: calls, paths, contractions, measurements like 4.8s / 61.2k / 16m
            if w.contains(|c: char| "():_=<>[]{}\"'`;|".contains(c)) {
                continue;
            }
            if let Some((_, after)) = w.split_once('.') {
                if after.chars().any(|c| c.is_uppercase() || c.is_ascii_digit()) {
                    continue;
                }
            }
            let digit = w.chars().any(|c| c.is_ascii_digit());
            if digit {
                let starts_letter = w.chars().next().map(|c| c.is_alphabetic()).unwrap_or(false);
                let tail_letters = w.chars().rev().take_while(|c| c.is_alphabetic()).count();
                if !(starts_letter || tail_letters >= 2) {
                    continue;
                }
            }
            let upper_inside = w.chars().skip(1).any(|c| c.is_uppercase());
            let capital = w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
            let sentence_start = i == 0 || toks[i - 1].ends_with(['.', '!', '?', ':', '»', '"']);
            if upper_inside || digit || (capital && !sentence_start) {
                if !terms.iter().any(|t| t.eq_ignore_ascii_case(w)) {
                    terms.push(w.to_string());
                    if terms.len() >= max_terms {
                        return terms;
                    }
                }
            }
        }
    }
    terms
}

#[allow(dead_code)]
pub fn hwnd_from(v: isize) -> HWND {
    HWND(v as *mut _)
}

#[cfg(test)]
mod tests {
    use super::context_terms;

    #[test]
    fn picks_names_and_models_not_noise() {
        let screen = "Portafolio: fanart de Kimetsu no Yaiba (Tanjiro Kamado, Nezuko, Zenitsu Agatsuma)\n\
                      Coloca la Barrett M82 junto a la Beretta 92FS y la MP5.\n\
                      tardó 4.8s, 61.2k tokens, 16m; root.FindFirst(x) y Some(t)\n\
                      Revisa el repo y haz commit.";
        let t = context_terms(screen, 40, 30);
        for want in [
            "Kimetsu", "Yaiba", "Tanjiro", "Kamado", "Nezuko", "Zenitsu", "Agatsuma", "Barrett", "M82",
            "Beretta", "92FS", "MP5",
        ] {
            assert!(t.iter().any(|x| x == want), "missing {want}: {t:?}");
        }
        for bad in ["4.8s", "61.2k", "16m", "root.FindFirst(x", "Some(t", "Revisa"] {
            assert!(!t.iter().any(|x| x == bad), "noise {bad}: {t:?}");
        }
    }
}
