# 10-4

**Push to talk voice dictation direct to your agent.**

*10-4* is radio code for "message received". Click a button, talk, click again: your words are
transcribed locally and delivered straight to the AI agent you were last working with, already
submitted. No cloud, no subscription, no typing.

Today it runs on Windows, from a mouse button to the terminal. The goal is to reach the agent
from anywhere: a phone, a smart device, any button you already carry.

## Clients

| Client | Status | Trigger → destination |
|---|---|---|
| [`windows/`](windows) | ✅ In daily use since May 2026 | Mouse side button → last-used Windows Terminal tab |
| Phone | 💡 Idea | — |
| Smart devices | 💡 Idea | — |

## How the Windows client works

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

## Known issues

- The watchdog's restart notification needs an external notifier script (`$notify`). If it is
  missing, the restart still happens without a notice.
- Language (`es`) and model (`small`) are hard-coded in `quiron_listen.py`.

## License

[MIT](LICENSE)
