//! Settings: %APPDATA%\10-4\config.json (created with defaults on first run).
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// Hotkeys that toggle recording, e.g. "Pause", "Ctrl+Shift+F12".
    pub hotkeys: Vec<String>,
    /// whisper.cpp `whisper-server.exe` (CPU or CUDA build; the folder decides).
    pub whisper_server: String,
    /// GGML model file, e.g. ggml-large-v3.bin.
    pub model: String,
    /// Spoken language passed to Whisper ("es", "en", "auto"...).
    pub language: String,
    pub beam_size: u32,
    /// CPU threads for whisper-server.
    pub threads: u32,
    /// Optional CUDA_VISIBLE_DEVICES value (GPU index or UUID) for the server.
    pub cuda_visible_devices: String,
    pub server_port: u16,
    /// Optional global word list file (comma or newline separated).
    pub glossary_file: String,
    /// Read the last lines of the target terminal as context for Whisper (memory only).
    pub screen_context: bool,
    pub screen_context_lines: usize,
    /// Colour the border of the terminal being dictated to (Windows 11).
    pub border_color: bool,
    pub max_record_sec: f32,
    /// Send Enter after the text.
    pub submit: bool,
    /// If this file exists, hotkeys are ignored.
    pub mute_file: String,
    /// Written while recording, so TTS tools can stay quiet.
    pub listening_lock: String,
    /// Written right before a dictation is typed (time + character count, never the words), so an
    /// agent hook can tell a spoken prompt from a typed one and answer out loud.
    pub dictated_file: String,
    /// PID of the process reading a reply out loud; it is stopped as soon as recording starts.
    pub speaking_pid_file: String,
    /// Window classes that count as a terminal target.
    pub terminal_classes: Vec<String>,
    /// Executable names of desktop chat apps (Electron/Chromium) that also count as a target, e.g.
    /// "Hermes.exe". The text goes into the app's chat box, found through UI Automation.
    pub app_targets: Vec<String>,
}

pub fn appdata_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("10-4")
}

impl Default for Config {
    fn default() -> Self {
        let temp = std::env::var("TEMP").unwrap_or_else(|_| ".".into());
        Config {
            hotkeys: vec!["Pause".into(), "Ctrl+Shift+F12".into()],
            whisper_server: "whisper\\whisper-server.exe".into(),
            model: "models\\ggml-large-v3.bin".into(),
            language: "es".into(),
            beam_size: 5,
            threads: std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(4),
            cuda_visible_devices: String::new(),
            server_port: 51890,
            glossary_file: appdata_dir().join("glossary.txt").to_string_lossy().into(),
            screen_context: true,
            screen_context_lines: 40,
            border_color: true,
            max_record_sec: 60.0,
            submit: true,
            mute_file: appdata_dir().join("mute").to_string_lossy().into(),
            listening_lock: format!("{temp}\\quiron-listening.lock"),
            dictated_file: format!("{temp}\\10-4-dictated.json"),
            speaking_pid_file: format!("{temp}\\10-4-speaking.pid"),
            terminal_classes: vec!["CASCADIA_HOSTING_WINDOW_CLASS".into()],
            app_targets: vec!["Hermes.exe".into()],
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        if let Ok(p) = std::env::var("TEN_FOUR_CONFIG") {
            return PathBuf::from(p);
        }
        appdata_dir().join("config.json")
    }

    pub fn load() -> Config {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str::<Config>(&s) {
                Ok(c) => c,
                Err(e) => {
                    crate::log!("config: invalid {} ({e}); using defaults", path.display());
                    Config::default()
                }
            },
            Err(_) => {
                let c = Config::default();
                let _ = std::fs::create_dir_all(path.parent().unwrap());
                let _ = std::fs::write(&path, serde_json::to_string_pretty(&c).unwrap());
                crate::log!("config: created defaults at {}", path.display());
                c
            }
        }
    }

    /// Resolve a path relative to the executable's folder.
    pub fn resolve(&self, p: &str) -> PathBuf {
        let pb = PathBuf::from(p);
        if pb.is_absolute() {
            return pb;
        }
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join(&pb)))
            .unwrap_or(pb)
    }

    pub fn glossary(&self) -> String {
        if self.glossary_file.is_empty() {
            return String::new();
        }
        std::fs::read_to_string(self.resolve(&self.glossary_file))
            .map(|s| {
                s.split(|c| c == '\n' || c == ',')
                    .map(str::trim)
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    }
}
