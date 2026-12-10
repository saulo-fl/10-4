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

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    if is_terminal(h) && LAST_TERMINAL.swap(h.0 as isize, Ordering::SeqCst) != h.0 as isize {
        crate::log!(
            "track: terminal active -> hwnd={} '{}'",
            h.0 as isize,
            clean_title(h)
        );
    }
}

/// Install the foreground hook. Must run on a thread with a message loop.
pub fn start_tracking(classes: Vec<String>) {
    let _ = CLASSES.set(classes);
    unsafe {
        let fg = GetForegroundWindow();
        if is_terminal(fg) {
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
    if is_terminal(h) {
        unsafe { *(out.0 as *mut isize) = h.0 as isize };
        return FALSE;
    }
    TRUE
}

/// The most recently focused terminal; falls back to the topmost visible one.
pub fn target() -> Option<HWND> {
    let h = HWND(LAST_TERMINAL.load(Ordering::SeqCst) as *mut _);
    if !h.is_invalid() && unsafe { IsWindow(Some(h)) }.as_bool() && is_terminal(h) {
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
