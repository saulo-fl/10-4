# 10-4

**Push to talk voice dictation direct to your agent.**

*10-4* is radio code for "message received". Click a button, talk, click again: your words are
transcribed locally and delivered straight to the AI agent you were last working with, already
submitted. No cloud, no subscription, no typing.

Today it runs on Windows, from a mouse button to the terminal or to the
[Hermes Agent](https://github.com/NousResearch/hermes-agent) desktop app. The goal is to reach the agent
from anywhere: a phone, a smart device, any button you already carry.

## Clients

| Client | Status | Trigger → destination |
|---|---|---|
| [`windows-native/`](windows-native) | ✅ Main client since Dec 2026 (Rust) | Mouse side button → last-used Windows Terminal window or Hermes desktop app |
| [`windows/`](windows) | 🗄️ Previous client (Python), kept for reference | Same |
| Phone | 💡 Idea | — |
| Smart devices | 💡 Idea | — |

## Windows client (Rust, `windows-native/`)

One 2 MB executable, no Python, no browser engine.

```
ten-four.exe              supervisor: keeps the worker alive, restarts it if it dies
 └─ ten-four.exe --worker hotkeys, mic, overlay, injection
     └─ whisper-server    whisper.cpp engine (CPU or CUDA build), restarted if it crashes
```

- **Where the words go:** to the window you used last, either a Windows Terminal window or the main
  window of a desktop chat app (see [Desktop chat apps](#desktop-chat-apps-hermes-agent-desktop)).
  Switching between them is just clicking on the one you want before you talk.
- **Engine:** [whisper.cpp](https://github.com/ggml-org/whisper.cpp) `large-v3`, run as a supervised child
  process over localhost HTTP. If the engine crashes, dictation recovers in ~5 s. The same code runs on CPU
  or GPU: the folder you point `whisper_server` at decides (CPU release zip or CUDA release zip).
- **Context:** Whisper gets a prompt made of an optional global word list (`glossary.txt`) plus the names,
  models and acronyms currently visible in the target terminal (read through UI Automation, in memory
  only). No per-user training.
- **Overlay:** native layered window (tiny-skia shapes, DirectWrite text), the same "Glass" pill as
  before, shown on the monitor of the terminal you are dictating to. A thick glowing frame is drawn
  around that terminal while recording, in the colour of its selected tab (Windows Terminal tab colour,
  read through UI Automation + `PrintWindow`, so it works even if the window is covered; default blue if
  the tab has no colour). Gray while transcribing, green when sent, red on failure.
- **Cancel and countdown:** while recording, the pill shows the seconds left before the automatic cut
  (`max_record_sec`, red in the last 10 s) and a round × button. Clicking × while recording drops the
  audio; clicking it while transcribing drops the text. Nothing is typed either way.
  Esc does the same; it is only captured while a dictation is live, so other apps keep it otherwise.
- **Privacy:** audio and text live only in memory. The log records durations and character counts, never
  words.
- Child processes live in Job objects, so nothing is left running if 10-4 is killed.

Measured on 27 Spanish phrases with English terms and anime/product names (RTX 3090): word error rate
27.8 % with the old `small` model vs 9–12 % with `large-v3` + context; 0.5 s per phrase on GPU, ~15 s on
a 16-thread CPU.

### Install

1. `cargo build --release` in `windows-native/` (or use a release binary).
2. Put `ten-four.exe` in a folder, e.g. `%LOCALAPPDATA%\Programs\10-4\`, with:
   - `whisper\` — the contents of a whisper.cpp Windows release zip (`whisper-bin-x64.zip` for CPU or
     `whisper-bin-win-cuda-12.4.0-x64.zip` for NVIDIA GPUs);
   - `models\ggml-large-v3.bin` — from `huggingface.co/ggerganov/whisper.cpp`.
3. Run it once: it writes `%APPDATA%\10-4\config.json` (hotkeys, language, model, GPU, context options).
4. Start it at logon with a Scheduled Task pointing to `ten-four.exe`.

Logs: `%APPDATA%\10-4\10-4.log`. Mute: create the file named in `mute_file`.
Test aids: `--demo-overlay <dir>` (PNG of each overlay state), `--transcribe <wav...>`, `--screen-test`,
`--tab-colors <hwnd...>`, `--frame-test <hwnd> <ms>`, `--inject-test <hwnd> <text> [submit]` (types the
text into a window exactly as a dictation would, without recording).

### Desktop chat apps (Hermes Agent desktop)

Besides terminals, 10-4 can dictate into the chat box of an Electron chat app. Out of the box it knows
the Hermes Agent desktop app (`Hermes.exe`); the list lives in `app_targets` in `config.json`:

```json
"terminal_classes": ["CASCADIA_HOSTING_WINDOW_CLASS"],
"app_targets": ["Hermes.exe"]
```

How it works:

1. **Which window.** Electron windows share their class (`Chrome_WidgetWin_1`) with Chrome, VS Code and
   others, so a window only counts if its process is one of `app_targets`. Tool windows (small
   overlays, quick-entry boxes) are ignored.
2. **Which box.** Through UI Automation, 10-4 finds the chat box (the edit element whose class contains
   `composer`, so it works in any UI language). If the box lost focus (you clicked elsewhere in the app),
   10-4 gives focus back and moves the caret to the end, so a draft you already typed is kept and the
   dictation is added after it.
3. **Typing.** Characters are posted to the app's Chromium content window. This works with the window
   in the background and keeps accents and non-Latin letters intact.
4. **Sending.** A full Enter key press (key down, character, key up): the chat box submits on key down,
   not on the character alone, so the plain terminal trick does not work here.

Differences from a terminal target in this version: no screen context (Whisper still gets the
glossary) and no tab colour (the frame uses the default colour). Spoken replies work the same way,
because they come from the agent's hooks, not from the window.

### Spoken replies (`voice-reply/`)

When you *spoke* to the agent, it answers out loud with a one or two sentence summary; the full
reply stays on screen. Typed prompts are never spoken. Works with Claude Code and Hermes Agent, both in
the terminal and in the Hermes desktop app (the desktop app runs the same hooks).

1. Right before typing a dictation, 10-4 writes `%TEMP%\10-4-dictated.json` (time + character count).
2. A prompt hook (Claude Code `UserPromptSubmit`, Hermes `pre_llm_call`) matches the incoming prompt
   against it and asks the agent to end with a short `Voz:` / `Voice:` line.
3. A reply hook (Claude Code `Stop`, Hermes `post_llm_call`) hands that line to a detached speaker
   (played through Windows MCI), so the agent is never kept waiting. The audio comes from a TTS
   server with one cloned voice per agent profile (`tts_server` + `voices` in `voice.json`; the server
   answers `POST /hablar {"voz", "texto"}` with a WAV), or from edge-tts when no server voice is set.
   The profile is the third argument of the hook command (`... reply hermes <profile>`) or the
   `HERMES_HOME` profile folder.
4. Pressing the talk button cuts the voice off at once (PID in `%TEMP%\10-4-speaking.pid`).

Install: copy `speak_reply.py` to `%LOCALAPPDATA%\Programs\10-4\voice\`, create a venv there with
`edge-tts`, then add the hooks (`<venv python> speak_reply.py prompt claude` / `reply claude` in
`~/.claude/settings.json`; `speak_reply.py prompt hermes` / `reply hermes` under `hooks:` in Hermes'
`config.yaml`, approved once with `hermes --accept-hooks`). Voice, rate and pitch:
`%APPDATA%\10-4\voice.json`. Mute: create `%APPDATA%\10-4\voice-off`. Log (decisions and counts only):
`%APPDATA%\10-4\voice.log`.

## How the Python client works (`windows/`, previous)

```
Mouse "Forward" button ──(mouse software)──▶ Ctrl+Shift+F12   (or the Pause key)
        │
        ▼
windows/quiron_listen.py   (hidden pythonw daemon)
  1. RegisterHotKey catches the combo: click = start, click again = stop (max 60 s)
  2. Records the mic (16 kHz mono) with sounddevice
  3. faster-whisper, model "small", Spanish, CPU int8 → text (~2.5 s for 15 s of speech)
  4. Types the text into the terminal with WM_CHAR, then CR (Enter) → it's sent
        │
        └──UDP 127.0.0.1:51888──▶ windows/overlay.py + overlay_glass.html
                                   glass pill at bottom-center: live mic waveform,
                                   "Dictando a: <tab>", states rec / proc / sent / error
```

- **Which terminal:** a thread polls the foreground window every 0.2 s and remembers the last
  Windows Terminal window (`CASCADIA_HOSTING_WINDOW_CLASS`). It works over SSH sessions too.
- **Talking over the agent's voice:** if the text-to-speech reply (`windows/extras/speak-claude.py`)
  is playing, the first click silences it instead of recording. While you record,
  `%TEMP%\quiron-listening.lock` keeps the TTS from speaking over you.
- **Mute dictation:** create `~/.claude/listen-off` (if the file exists, clicks are ignored).

## Files (`windows/`)

| File | What it is |
|---|---|
| `quiron_listen.py` | The daemon: hotkey + recording + Whisper + injection. |
| `overlay.py`, `overlay_glass.html` | On-screen indicator (WebView2 clipped to a pill; never steals focus, click-through). |
| `quiron_listen_watchdog.ps1` | Runs every 3 min: restarts the daemon if it died, is duplicated, or runs stale code. |
| `run-watchdog-hidden.vbs` | Starts the watchdog without flashing a window. |
| `install.ps1` | Registers or re-points the Scheduled Tasks to this folder. |
| `requirements.txt` | Python packages, with the versions in daily use. |
| `extras/` | Reference copies of the TTS reply hook (Claude Code `Stop` hook) and its temp cleanup. The live ones sit in `~/.claude/scripts/`. |
| `tools/` | Experiments and diagnostics (Enter variants, window enumeration, overlay tests). Not needed to run. |
| `design/` | Overlay design history (Siri-bar mockup; Glass / Glow / Minimal variants). Original prompts are in Spanish. |

## Install (Windows)

Requires Python 3.14 at `C:\Python314` and Windows Terminal.

```powershell
cd windows
C:\Python314\python.exe -m pip install -r requirements.txt
powershell -ExecutionPolicy Bypass -File install.ps1
schtasks /run /tn "Quiron-Listen-Daemon"
```

Then map a mouse button to `Ctrl+Shift+F12` in your mouse software (the reference setup uses
OpenLogi on a Logitech MX Master 3S, `Forward = Ctrl+Shift+F12`). On first run faster-whisper
downloads the `small` model (~460 MB) to the Hugging Face cache.

## Operating it

```powershell
Get-Content ~\.claude\quiron-listen.log -Tail 20        # transcriptions and injections
Get-Content ~\.claude\quiron-watchdog-status.txt        # last watchdog run
schtasks /run /tn "QuironListenWatchdog"                # force a check now
```

**Golden rule:** the daemon does not hot-reload. After editing `quiron_listen.py` the watchdog
restarts it within 3 minutes.

## History

- **2026-05-25. Enter did not submit.** Enter was sent as `WM_KEYDOWN VK_RETURN` with `lParam=0`,
  and the TUI read it as a newline. Fix: send `0x0D` through `WM_CHAR` after a 0.2 s pause. The
  running process was also still on old code, which is why the watchdog exists.
- **2026-05-27. Glass overlay.** The tkinter indicator was replaced by a WebView2 pill in its own
  process (pywebview needs the main thread). WebView2 cannot punch through to the desktop, so the
  window is clipped with `SetWindowRgn`.
- **2026-12-08. Own repository: 10-4.** It used to live in an unversioned folder named "Quirón".
  Script and task names keep `quiron` so existing installs keep working.
- **2026-12-10. Rust client.** The WebView2 overlay died silently and nothing restarted it (the watchdog
  only watched the daemon). Rewritten as one supervised Rust executable with whisper.cpp `large-v3`,
  screen context, per-monitor overlay and border tint.
- **2026-12-25. Hermes desktop app as a target.** Dictation goes to the last-used window, terminal or
  Hermes desktop app. Spoken replies, including per-profile voices, work there with no extra setup.

## Known issues

- The watchdog's restart notification needs an external notifier script (`$notify`). If it is
  missing, the restart still happens without a notice.
- Language (`es`) and model (`small`) are hard-coded in `quiron_listen.py`.

## License

[MIT](LICENSE)
