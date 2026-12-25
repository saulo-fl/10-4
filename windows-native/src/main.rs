#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! 10-4 for Windows: push-to-talk dictation into the terminal you were last using.
//!
//! `ten-four.exe`          supervisor: keeps one worker alive, restarts it if it dies.
//! `ten-four.exe --worker` the app: hotkeys, mic, overlay, whisper engine, injection.

mod audio;
mod config;
mod frame;
mod log;
mod overlay;
mod stt;
mod terminal;
mod text;

use config::Config;
use overlay::{Overlay, State};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

const WM_APP_DONE: u32 = WM_APP + 1;
const WM_APP_COLOR: u32 = WM_APP + 2;

fn main() {
    let cfg_dir = config::appdata_dir();
    log::init(cfg_dir.join("10-4.log"));
    std::panic::set_hook(Box::new(|info| crate::log!("PANIC: {info}")));
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--demo-overlay") {
        let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| ".".into()));
        let r = Overlay::demo(&dir, args.get(3).map(String::as_str).unwrap_or("Terminal"));
        println!("demo overlay -> {} {:?}", dir.display(), r);
        return;
    }
    if args.get(1).map(String::as_str) == Some("--inject-test") {
        // Test aid: type text into a window as a dictation would. `--inject-test <hwnd> <text> [submit]`
        let cfg = Config::load();
        terminal::start_tracking(cfg.terminal_classes.clone(), cfg.app_targets.clone());
        let h = terminal::hwnd_from(args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0));
        let text = args.get(3).cloned().unwrap_or_default();
        let submit = args.get(4).map(String::as_str) == Some("submit");
        println!("is_app={} ok={}", terminal::is_app(h), terminal::inject(h, &text, submit));
        return;
    }
    if args.get(1).map(String::as_str) == Some("--frame-test") {
        // Test aid: show overlay + frame on a window for N ms, as when recording.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
        }
        let h = terminal::hwnd_from(args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0));
        let ms: u64 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(3000);
        let Ok(mut ov) = Overlay::new(true) else { return };
        if let Some(c) = terminal::tab_color(h) {
            ov.set_rec_color(c);
        }
        ov.set_level(0.6);
        ov.show(State::Rec, Some(h));
        let t0 = Instant::now();
        let mut msg = MSG::default();
        while t0.elapsed() < Duration::from_millis(ms) {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_TIMER {
                        ov.tick();
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ov.hide();
        return;
    }
    if args.get(1).map(String::as_str) == Some("--tab-colors") {
        // Test aid: colour of the selected tab of each listed window handle.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for v in &args[2..] {
            if let Ok(n) = v.parse::<isize>() {
                let h = terminal::hwnd_from(n);
                let t0 = Instant::now();
                let c = terminal::tab_color(h);
                println!(
                    "{n} '{}': {:?} in {} ms",
                    terminal::clean_title(h),
                    c,
                    t0.elapsed().as_millis()
                );
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--screen-test") {
        // Test aid: what screen context would be used for the topmost terminal.
        let cfg = Config::load();
        terminal::start_tracking(cfg.terminal_classes.clone(), cfg.app_targets.clone());
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let forced = std::env::var("TEN_FOUR_HWND")
            .ok()
            .and_then(|v| v.parse::<isize>().ok())
            .map(terminal::hwnd_from);
        let Some(t) = forced.or_else(terminal::target) else {
            println!("no terminal");
            return;
        };
        let t0 = Instant::now();
        if std::env::var("TEN_FOUR_DEBUG_UIA").is_ok() {
            for l in terminal::debug_text_elements(t).unwrap_or_default() {
                println!("{l}");
            }
        }
        match terminal::visible_text(t) {
            Ok(text) => {
                let terms = terminal::context_terms(&text, cfg.screen_context_lines, 30);
                println!(
                    "'{}': {} chars visible, {} terms, {} ms\n{}",
                    terminal::clean_title(t),
                    text.len(),
                    terms.len(),
                    t0.elapsed().as_millis(),
                    if std::env::var("TEN_FOUR_SHOW_TERMS").is_ok() {
                        terms.join(", ")
                    } else {
                        String::new()
                    }
                );
            }
            Err(e) => println!("error: {e}"),
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--transcribe") {
        std::process::exit(transcribe_files(&args[2..]));
    }
    let worker = args.iter().any(|a| a == "--worker");
    let code = if worker { run_worker() } else { run_supervisor() };
    std::process::exit(code);
}

/// Single-instance guard via a named mutex. Returns None if another instance holds it.
fn single_instance(name: &str) -> Option<HANDLE> {
    unsafe {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let h = CreateMutexW(None, true, PCWSTR(wide.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(h)
    }
}

/// Test aid: run WAV files (16 kHz mono PCM16) through the same engine + glossary prompt
/// and print `name<TAB>seconds<TAB>text`. Used to check the Rust path against the benchmark.
fn transcribe_files(files: &[String]) -> i32 {
    let cfg = Config::load();
    let engine = stt::Engine::new(cfg.clone());
    let glossary = cfg.glossary();
    for f in files {
        let Ok(bytes) = std::fs::read(f) else {
            eprintln!("cannot read {f}");
            continue;
        };
        let pcm: Vec<f32> = bytes[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();
        let t0 = Instant::now();
        match engine.transcribe(&pcm, &glossary, Duration::from_secs(180)) {
            Ok(t) => println!("{f}\t{:.2}\t{t}", t0.elapsed().as_secs_f32()),
            Err(e) => println!("{f}\tERR\t{e}"),
        }
    }
    0
}

fn run_supervisor() -> i32 {
    let suffix = std::env::var("TEN_FOUR_INSTANCE").unwrap_or_default();
    let Some(_guard) = single_instance(&format!("Local\\TenFour-supervisor{suffix}")) else {
        crate::log!("supervisor: already running, exit");
        return 0;
    };
    let exe = std::env::current_exe().expect("current_exe");
    crate::log!("supervisor: start ({})", exe.display());
    // Job object: if the supervisor dies, the worker (and its engine) die with it.
    let job = unsafe {
        use windows::Win32::System::JobObjects::*;
        let job = CreateJobObjectW(None, None).unwrap_or_default();
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        );
        job
    };
    let mut backoff = 1u64;
    loop {
        let t0 = Instant::now();
        match std::process::Command::new(&exe).arg("--worker").spawn() {
            Ok(mut child) => {
                unsafe {
                    use std::os::windows::io::AsRawHandle;
                    let _ = windows::Win32::System::JobObjects::AssignProcessToJobObject(
                        job,
                        HANDLE(child.as_raw_handle()),
                    );
                }
                let status = child.wait();
                crate::log!(
                    "supervisor: worker exited {:?} after {:.0}s",
                    status,
                    t0.elapsed().as_secs_f32()
                );
                if let Ok(s) = status {
                    if s.code() == Some(0) {
                        return 0; // clean exit requested
                    }
                }
            }
            Err(e) => crate::log!("supervisor: spawn worker failed: {e}"),
        }
        if t0.elapsed() > Duration::from_secs(60) {
            backoff = 1;
        }
        std::thread::sleep(Duration::from_secs(backoff));
        backoff = (backoff * 2).min(30);
    }
}

fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = None;
    for part in s.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "win" => mods |= MOD_WIN,
            "pause" => vk = Some(0x13),
            "scrolllock" => vk = Some(0x91),
            "insert" => vk = Some(0x2D),
            "home" => vk = Some(0x24),
            "end" => vk = Some(0x23),
            "space" => vk = Some(0x20),
            p if p.starts_with('f') && p.len() > 1 && p[1..].parse::<u32>().is_ok() => {
                let n: u32 = p[1..].parse().unwrap();
                if (1..=24).contains(&n) {
                    vk = Some(0x70 + n - 1);
                }
            }
            p if p.len() == 1 && p.chars().next().unwrap().is_ascii_alphanumeric() => {
                vk = Some(p.to_ascii_uppercase().chars().next().unwrap() as u32)
            }
            _ => return None,
        }
    }
    vk.map(|v| (mods, v))
}

enum Phase {
    Idle,
    Recording {
        rec: audio::Recording,
        target: HWND,
        ctx: Arc<Mutex<Vec<String>>>,
        t0: Instant,
    },
    Processing {
        target: HWND,
    },
    Showing {
        until: Instant,
        target: HWND,
    },
}

struct Done {
    ok: bool,
    target: isize,
}

static DONE_SLOT: Mutex<Option<Done>> = Mutex::new(None);
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// Hotkey id for Esc (cancel); configured hotkeys use 1..n.
const ESC_ID: i32 = 100;
/// Set by the overlay's cancel button: discard the dictation instead of typing it.
static CANCELLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn run_worker() -> i32 {
    let suffix = std::env::var("TEN_FOUR_INSTANCE").unwrap_or_default();
    let Some(_guard) = single_instance(&format!("Local\\TenFour-worker{suffix}")) else {
        crate::log!("worker: already running, exit");
        return 0;
    };
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let cfg = Config::load();
    crate::log!(
        "worker: start (model={}, server={}, hotkeys={:?})",
        cfg.model,
        cfg.whisper_server,
        cfg.hotkeys
    );
    let engine = stt::Engine::new(cfg.clone());
    let mut ov = match Overlay::new(cfg.border_color) {
        Ok(o) => o,
        Err(e) => {
            crate::log!("overlay create failed: {e}");
            return 2;
        }
    };
    MAIN_HWND.store(ov.hwnd.0 as isize, Ordering::SeqCst);
    terminal::start_tracking(cfg.terminal_classes.clone(), cfg.app_targets.clone());

    let mut ids = Vec::new();
    for (i, hk) in cfg.hotkeys.iter().enumerate() {
        match parse_hotkey(hk) {
            Some((mods, vk)) => unsafe {
                if RegisterHotKey(None, i as i32 + 1, mods, vk).is_ok() {
                    crate::log!("RegisterHotKey OK '{hk}'");
                    ids.push(i as i32 + 1);
                } else {
                    crate::log!("RegisterHotKey FAILED '{hk}' (another app owns it?)");
                }
            },
            None => crate::log!("hotkey not understood: '{hk}'"),
        }
    }
    if ids.is_empty() {
        crate::log!("no hotkey registered; exiting");
        return 3;
    }

    let mut phase = Phase::Idle;
    let mut last_press = Instant::now() - Duration::from_secs(10);
    let mut msg = MSG::default();
    // Esc cancels, but only while a dictation is live: registered on demand so it never
    // steals Esc from other apps the rest of the time.
    let mut esc_on = false;
    loop {
        let want_esc = match &phase {
            Phase::Recording { .. } => true,
            Phase::Processing { .. } => !CANCELLED.load(Ordering::SeqCst),
            _ => false,
        };
        if want_esc != esc_on {
            unsafe {
                if want_esc {
                    esc_on = RegisterHotKey(None, ESC_ID, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32).is_ok();
                    if !esc_on {
                        crate::log!("RegisterHotKey FAILED 'Esc' (another app owns it?)");
                    }
                } else {
                    let _ = UnregisterHotKey(None, ESC_ID);
                    esc_on = false;
                }
            }
        }
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        match msg.message {
            WM_HOTKEY if msg.wParam.0 as i32 == ESC_ID => {
                phase = on_cancel(phase, &cfg, &mut ov);
            }
            WM_HOTKEY => {
                if last_press.elapsed() < Duration::from_millis(250) {
                    continue;
                }
                last_press = Instant::now();
                phase = on_press(phase, &cfg, &engine, &mut ov);
            }
            WM_TIMER if msg.wParam.0 == overlay::TIMER_ID => {
                phase = on_tick(phase, &cfg, &engine, &mut ov);
            }
            WM_APP_COLOR => {
                // lParam = target hwnd, wParam = 0x00RRGGBB
                if let Phase::Recording { target, .. } = &phase {
                    if target.0 as isize == msg.lParam.0 {
                        let v = msg.wParam.0 as u32;
                        let rgb = ((v >> 16) as u8, (v >> 8) as u8, v as u8);
                        ov.set_rec_color(rgb);
                        if cfg.border_color {
                            terminal::set_border(*target, Some(rgb));
                        }
                    }
                }
            }
            overlay::WM_APP_CANCEL => {
                phase = on_cancel(phase, &cfg, &mut ov);
            }
            WM_APP_DONE => {
                let done = DONE_SLOT.lock().unwrap().take();
                if let Some(d) = done {
                    if CANCELLED.swap(false, Ordering::SeqCst) {
                        // cancelled while transcribing: overlay is already gone
                        phase = Phase::Idle;
                        continue;
                    }
                    let target = HWND(d.target as *mut _);
                    let (state, ms) = if d.ok {
                        (State::Sent, 450)
                    } else {
                        (State::Error, 900)
                    };
                    ov.show(state, None);
                    if cfg.border_color {
                        terminal::set_border(target, Some(ov.color_for(state)));
                    }
                    phase = Phase::Showing {
                        until: Instant::now() + Duration::from_millis(ms),
                        target,
                    };
                }
            }
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    0
}

fn on_press(phase: Phase, cfg: &Config, engine: &Arc<stt::Engine>, ov: &mut Overlay) -> Phase {
    if !cfg.mute_file.is_empty() && std::path::Path::new(&cfg.mute_file).exists() {
        crate::log!("press ignored (mute file)");
        return phase;
    }
    match phase {
        Phase::Idle | Phase::Showing { .. } => {
            if let Phase::Showing { target, .. } = phase {
                if !target.is_invalid() {
                    terminal::set_border(target, None);
                }
            }
            let Some(target) = terminal::target() else {
                crate::log!("no terminal found");
                ov.show(State::Error, None);
                return Phase::Showing {
                    until: Instant::now() + Duration::from_millis(800),
                    target: HWND::default(),
                };
            };
            let _ = std::fs::write(&cfg.listening_lock, std::process::id().to_string());
            stop_speaking(cfg);
            CANCELLED.store(false, Ordering::SeqCst);
            let rec = audio::Recording::start(cfg.max_record_sec);
            ov.set_remaining(Some(cfg.max_record_sec));
            ov.set_rec_color(State::Rec.rgb());
            ov.show(State::Rec, Some(target));
            if cfg.border_color {
                terminal::set_border(target, Some(State::Rec.rgb()));
            }
            let is_app = terminal::is_app(target);
            if is_app {
                crate::log!("target is a chat app: glossary only, no tab colour or screen context");
            } else {
                let t = target.0 as isize;
                std::thread::spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    }
                    if let Some((r, g, b)) = terminal::tab_color(HWND(t as *mut _)) {
                        let v = ((r as usize) << 16) | ((g as usize) << 8) | b as usize;
                        unsafe {
                            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                            let _ = PostMessageW(Some(main), WM_APP_COLOR, WPARAM(v), LPARAM(t));
                        }
                    }
                });
            }
            let ctx = Arc::new(Mutex::new(Vec::new()));
            if cfg.screen_context && !is_app {
                let (c2, t, lines) = (ctx.clone(), target.0 as isize, cfg.screen_context_lines);
                std::thread::spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    }
                    let t0 = Instant::now();
                    match terminal::visible_text(HWND(t as *mut _)) {
                        Ok(text) => {
                            let terms = terminal::context_terms(&text, lines, 30);
                            // only counts, never the words
                            crate::log!(
                                "screen context: {} terms in {} ms",
                                terms.len(),
                                t0.elapsed().as_millis()
                            );
                            *c2.lock().unwrap() = terms;
                        }
                        Err(e) => crate::log!("screen context unavailable: {e}"),
                    }
                });
            }
            crate::log!("press: start recording");
            if !engine.is_ready() {
                crate::log!("note: engine still loading");
            }
            Phase::Recording {
                rec,
                target,
                ctx,
                t0: Instant::now(),
            }
        }
        Phase::Recording { rec, target, ctx, t0 } => {
            crate::log!("press: stop recording ({:.1}s)", t0.elapsed().as_secs_f32());
            start_processing(rec, target, ctx, cfg, engine, ov)
        }
        Phase::Processing { target } => {
            crate::log!("press ignored: still transcribing");
            Phase::Processing { target }
        }
    }
}

fn start_processing(
    rec: audio::Recording,
    target: HWND,
    ctx: Arc<Mutex<Vec<String>>>,
    cfg: &Config,
    engine: &Arc<stt::Engine>,
    ov: &mut Overlay,
) -> Phase {
    ov.show(State::Proc, None);
    if cfg.border_color {
        terminal::set_border(target, Some(ov.color_for(State::Proc)));
    }
    let (cfg2, eng, t) = (cfg.clone(), engine.clone(), target.0 as isize);
    std::thread::spawn(move || {
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(rec, t, ctx, &cfg2, &eng)))
            .unwrap_or_else(|_| {
                crate::log!("processing panicked");
                false
            });
        let _ = std::fs::remove_file(&cfg2.listening_lock);
        *DONE_SLOT.lock().unwrap() = Some(Done { ok, target: t });
        unsafe {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            let _ = PostMessageW(Some(main), WM_APP_DONE, WPARAM(0), LPARAM(0));
        }
    });
    Phase::Processing { target }
}

/// Runs off the UI thread: stop mic, transcribe, type. Returns success.
fn process(
    rec: audio::Recording,
    target: isize,
    ctx: Arc<Mutex<Vec<String>>>,
    cfg: &Config,
    eng: &stt::Engine,
) -> bool {
    let audio = match rec.finish() {
        Ok(a) => a,
        Err(e) => {
            crate::log!("audio error: {e}");
            return false;
        }
    };
    let secs = audio.len() as f32 / audio::TARGET_SR as f32;
    // voiced time: 20 ms frames above a quiet-room threshold
    let voiced = audio.chunks(320).filter(|f| audio::rms(f) > 0.01).count() as f32 * 0.02;
    if secs < 0.3 || voiced < 0.15 {
        crate::log!("no speech ({secs:.1}s, voiced {voiced:.2}s)");
        return false;
    }
    let mut prompt = cfg.glossary();
    let terms = ctx.lock().unwrap().clone();
    if !terms.is_empty() {
        if !prompt.is_empty() {
            prompt.push_str(". ");
        }
        prompt.push_str(&terms.join(", "));
    }
    let t0 = Instant::now();
    let text = match eng.transcribe(&audio, &prompt, Duration::from_secs(120)) {
        Ok(t) => t,
        Err(e) => {
            crate::log!("transcribe error: {e}");
            return false;
        }
    };
    // No text in the log: dictated words only live in the terminal.
    crate::log!(
        "transcribe {secs:.2}s (voiced {voiced:.1}s) -> {} chars ({:.2}s)",
        text.chars().count(),
        t0.elapsed().as_secs_f32()
    );
    if text.is_empty() || (stt::is_hallucination(&text) && voiced < 1.0) {
        crate::log!("empty or silence hallucination, nothing sent");
        return false;
    }
    if CANCELLED.load(Ordering::SeqCst) {
        crate::log!("cancelled by user, nothing sent");
        return false;
    }
    // Tell agent hooks this prompt was spoken (time + length only), before it lands.
    let marked = !cfg.dictated_file.is_empty()
        && std::fs::write(
            &cfg.dictated_file,
            format!(
                "{{\"t\": {:.3}, \"chars\": {}}}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0),
                text.trim().chars().count()
            ),
        )
        .is_ok();
    let ok = terminal::inject(HWND(target as *mut _), &text, cfg.submit);
    if !ok && marked {
        let _ = std::fs::remove_file(&cfg.dictated_file);
    }
    ok
}

/// Cut off a reply being read out loud (voice-reply/speak_reply.py) when the user starts talking.
fn stop_speaking(cfg: &Config) {
    if cfg.speaking_pid_file.is_empty() {
        return;
    }
    let Some(pid) = std::fs::read_to_string(&cfg.speaking_pid_file)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(&cfg.speaking_pid_file);
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return;
        };
        // Only a Python speaker: never kill whatever process reused the PID.
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let is_python = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && String::from_utf16_lossy(&buf[..len as usize])
                .to_ascii_lowercase()
                .contains("python");
        if is_python && TerminateProcess(h, 0).is_ok() {
            crate::log!("voice reply stopped (pid {pid})");
        }
        let _ = CloseHandle(h);
    }
}

/// Cancel button: drop the recording (or the pending transcription) without typing anything.
fn on_cancel(phase: Phase, cfg: &Config, ov: &mut Overlay) -> Phase {
    match phase {
        Phase::Recording { rec, target, t0, .. } => {
            crate::log!("cancel: recording discarded ({:.1}s)", t0.elapsed().as_secs_f32());
            // stop the mic off the UI thread; the audio is dropped unread
            std::thread::spawn(move || drop(rec.finish()));
            let _ = std::fs::remove_file(&cfg.listening_lock);
            ov.set_remaining(None);
            ov.hide();
            terminal::set_border(target, None);
            Phase::Idle
        }
        Phase::Processing { target } => {
            crate::log!("cancel: transcription will be discarded");
            CANCELLED.store(true, Ordering::SeqCst);
            ov.hide();
            terminal::set_border(target, None);
            Phase::Processing { target }
        }
        p => p,
    }
}

fn on_tick(phase: Phase, cfg: &Config, engine: &Arc<stt::Engine>, ov: &mut Overlay) -> Phase {
    let phase = match phase {
        Phase::Recording { rec, target, ctx, t0 } => {
            ov.set_level(audio::level_of(&rec.level));
            ov.set_remaining(Some(cfg.max_record_sec - t0.elapsed().as_secs_f32()));
            if rec.is_finished() {
                // max length reached or mic failure
                start_processing(rec, target, ctx, cfg, engine, ov)
            } else {
                Phase::Recording { rec, target, ctx, t0 }
            }
        }
        Phase::Showing { until, target } if Instant::now() >= until => {
            ov.hide();
            if !target.is_invalid() {
                terminal::set_border(target, None);
            }
            Phase::Idle
        }
        p => p,
    };
    ov.tick();
    phase
}
