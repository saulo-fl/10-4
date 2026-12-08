r"""
10-4 (Windows client) — hands-free STT daemon: push-to-talk + visual indicator.

Flow:
  1. The user clicks the mouse button (mapped to Pause or Ctrl+Shift+F12).
  2. The overlay pill (bottom-center) shows "listening" and the target tab.
  3. Daemon records the mic until the next click (max 60 s).
  4. Second click -> stop recording, overlay switches to "processing".
  5. faster-whisper transcribes (es).
  6. Text injected into the last-used terminal HWND via WM_CHAR + Enter.
  7. Indicator hides.

TTS mute coordination:
  Listening lock at %TEMP%\quiron-listening.lock prevents speak-claude.py
  from synth-ing while the user speaks. Any in-flight TTS gets killed at press.
"""
import ctypes
import ctypes.wintypes as wt
import json
import os
import queue
import re
import socket
import subprocess
import sys
import threading
import time
import tkinter as tk
from pathlib import Path

import numpy as np
import psutil
import sounddevice as sd
import win32api
import win32con
import win32gui
import win32process

HOME = Path(os.environ["USERPROFILE"])
TEMP = Path(os.environ["TEMP"])
LOG = HOME / ".claude" / "quiron-listen.log"
MUTE = HOME / ".claude" / "listen-off"
LISTEN_LOCK = TEMP / "quiron-listening.lock"

SAMPLE_RATE = 16000
CHANNELS = 1
DTYPE = "int16"
MAX_RECORD_SEC = 60.0

WHISPER_MODEL = "small"
WHISPER_LANG = "es"

VK_PAUSE = 0x13
VK_F12 = 0x7B
MOD_CONTROL = 0x2
MOD_SHIFT = 0x4
MOD_NOREPEAT = 0x4000
WM_HOTKEY = 0x0312
WM_CHAR = 0x0102
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
VK_RETURN = 0x0D
VK_SHIFT = 0x10

HOTKEYS = [
    (1, MOD_NOREPEAT, VK_PAUSE, "Pause", [VK_PAUSE]),
    (2, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F12, "Ctrl+Shift+F12",
     [win32con.VK_CONTROL, win32con.VK_SHIFT, VK_F12]),
]

user32 = ctypes.windll.user32


def log(msg: str) -> None:
    line = f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {msg}"
    print(line, flush=True)
    try:
        with LOG.open("a", encoding="utf-8") as f:
            f.write(line + "\n")
    except Exception:
        pass


class Indicator:
    """Siri-style horizontal waveform bar. Bottom-center of screen, ~340x70,
    dark pill background, 40 thin blue bars that react in real time to mic RMS.

    States:
        rec  -> blue bars, animate with audio level
        proc -> bars freeze and slowly fade to gray
        sent -> brief green pulse, then hide
    """

    NUM_BARS = 40
    BAR_W = 5
    BAR_GAP = 3
    BAR_MAX_H = 26
    WIDTH = NUM_BARS * (BAR_W + BAR_GAP) + 24
    HEIGHT = 70

    GLOW_THICKNESS = 5

    def __init__(self) -> None:
        self.cmd_q: queue.Queue[tuple[str, str, int]] = queue.Queue()
        self._level = 0.0
        self._level_lock = threading.Lock()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def set_level(self, lvl: float) -> None:
        lvl = 0.0 if lvl < 0 else (1.0 if lvl > 1.0 else lvl)
        with self._level_lock:
            self._level = lvl

    def _read_level(self) -> float:
        with self._level_lock:
            return self._level

    def show(self, state: str, target_hwnd: int = 0) -> None:
        self.cmd_q.put(("show", state, target_hwnd))

    def hide(self) -> None:
        self.cmd_q.put(("hide", "", 0))

    def _run(self) -> None:
        TRANS = "#010203"  # transparent magic color
        root = tk.Tk()
        root.withdraw()
        root.overrideredirect(True)
        root.attributes("-topmost", True)
        root.attributes("-transparentcolor", TRANS)
        root.config(bg=TRANS)

        screen_w = root.winfo_screenwidth()
        screen_h = root.winfo_screenheight()
        x = (screen_w - self.WIDTH) // 2
        y = screen_h - self.HEIGHT - 80
        root.geometry(f"{self.WIDTH}x{self.HEIGHT}+{x}+{y}")

        canvas = tk.Canvas(root, width=self.WIDTH, height=self.HEIGHT,
                           bg=TRANS, highlightthickness=0)
        canvas.pack()

        cy = self.HEIGHT // 2
        bar_ids: list[int] = []
        for i in range(self.NUM_BARS):
            bx = 12 + i * (self.BAR_W + self.BAR_GAP)
            bar = canvas.create_rectangle(bx, cy - 1, bx + self.BAR_W, cy + 1,
                                          fill="#3B82F6", outline="")
            bar_ids.append(bar)

        glow_color = "#3B82F6"
        glows: list[tk.Toplevel] = []
        for _ in range(4):
            g = tk.Toplevel(root)
            g.overrideredirect(True)
            g.attributes("-topmost", True)
            g.attributes("-alpha", 0.65)
            g.config(bg=glow_color)
            g.withdraw()
            glows.append(g)

        def position_glow(hwnd: int) -> bool:
            try:
                l, t, r, b = win32gui.GetWindowRect(hwnd)
            except Exception:
                return False
            w = max(1, r - l)
            h = max(1, b - t)
            T = self.GLOW_THICKNESS
            glows[0].geometry(f"{w}x{T}+{l}+{t}")
            glows[1].geometry(f"{w}x{T}+{l}+{b - T}")
            glows[2].geometry(f"{T}x{h}+{l}+{t}")
            glows[3].geometry(f"{T}x{h}+{r - T}+{t}")
            for g in glows:
                g.deiconify()
            return True

        def hide_glow() -> None:
            for g in glows:
                g.withdraw()

        def set_glow_color(c: str) -> None:
            nonlocal glow_color
            glow_color = c
            for g in glows:
                g.config(bg=c)

        state = {"active": False, "mode": "rec", "color": "#3B82F6", "target": 0}
        history: list[float] = [0.0] * self.NUM_BARS

        def tick() -> None:
            try:
                while True:
                    cmd, val, target = self.cmd_q.get_nowait()
                    if cmd == "show":
                        state["active"] = True
                        state["mode"] = val
                        if val == "rec":
                            state["color"] = "#3B82F6"
                        elif val == "proc":
                            state["color"] = "#6b7280"
                        elif val == "sent":
                            state["color"] = "#22c55e"
                        elif val == "error":
                            state["color"] = "#ef4444"
                        set_glow_color(state["color"])
                        if target:
                            state["target"] = target
                            position_glow(target)
                        elif state["target"]:
                            position_glow(state["target"])
                        root.deiconify()
                    elif cmd == "hide":
                        state["active"] = False
                        state["target"] = 0
                        for j in range(self.NUM_BARS):
                            history[j] = 0.0
                        hide_glow()
                        root.withdraw()
            except queue.Empty:
                pass

            if state["active"]:
                lvl = self._read_level() if state["mode"] == "rec" else 0.0
                history.pop(0)
                history.append(lvl)
                for j in range(self.NUM_BARS):
                    h = int(self.BAR_MAX_H * history[j])
                    if h < 1:
                        h = 1
                    bx = 12 + j * (self.BAR_W + self.BAR_GAP)
                    canvas.coords(bar_ids[j], bx, cy - h, bx + self.BAR_W, cy + h)
                    canvas.itemconfig(bar_ids[j], fill=state["color"])
                if state["target"]:
                    position_glow(state["target"])

            root.after(33, tick)

        tick()
        root.mainloop()


OVERLAY_SCRIPT = Path(__file__).with_name("overlay.py")
OVERLAY_ADDR = ("127.0.0.1", 51888)


def _clean_title(hwnd: int) -> str:
    try:
        t = win32gui.GetWindowText(hwnd) or "Terminal"
    except Exception:
        return "Terminal"
    return re.sub(r"^[^\w(¿¡]+", "", t).strip() or "Terminal"


class OverlayClient:
    """Replaces the tkinter Indicator: drives the Glass overlay (separate process)
    over UDP. Same interface (show/hide/set_level) the daemon already used, so
    the rest of the code is unchanged. If the overlay fails, sends are ignored and
    dictation keeps working."""

    def __init__(self) -> None:
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self._kill_existing()
        self._launch()

    def _kill_existing(self) -> None:
        for proc in psutil.process_iter(["name", "cmdline"]):
            try:
                if proc.info["name"] not in ("python.exe", "pythonw.exe"):
                    continue
                if "overlay.py" in " ".join(proc.info.get("cmdline") or []):
                    proc.kill()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue

    def _launch(self) -> None:
        pyw = sys.executable.replace("python.exe", "pythonw.exe")
        try:
            subprocess.Popen([pyw, str(OVERLAY_SCRIPT)], cwd=str(OVERLAY_SCRIPT.parent))
            log("Glass overlay launched")
        except Exception as e:
            log(f"overlay launch fail: {e}")

    def _send(self, **msg) -> None:
        try:
            self.sock.sendto(json.dumps(msg).encode("utf-8"), OVERLAY_ADDR)
        except Exception:
            pass

    def show(self, state: str, target_hwnd: int = 0) -> None:
        if target_hwnd:
            self._send(cmd="dest", v=_clean_title(target_hwnd))
        self._send(cmd="state", v=state)
        self._send(cmd="show")

    def hide(self) -> None:
        self._send(cmd="hide")

    def set_level(self, lvl: float) -> None:
        self._send(cmd="level", v=float(lvl))


indicator = OverlayClient()


def hwnd_for_pid(pid: int) -> int | None:
    result: list[int] = []

    def cb(hwnd: int, _: None) -> bool:
        if not win32gui.IsWindowVisible(hwnd):
            return True
        _, owner_pid = win32process.GetWindowThreadProcessId(hwnd)
        if owner_pid == pid:
            cls = win32gui.GetClassName(hwnd)
            if cls == "CASCADIA_HOSTING_WINDOW_CLASS":
                result.append(hwnd)
        return True

    win32gui.EnumWindows(cb, None)
    return result[0] if result else None


_last_terminal_hwnd: int | None = None
_last_terminal_lock = threading.Lock()


def _is_cascadia(hwnd: int) -> bool:
    try:
        return win32gui.GetClassName(hwnd) == "CASCADIA_HOSTING_WINDOW_CLASS"
    except Exception:
        return False


def _foreground_tracker() -> None:
    """Poll GetForegroundWindow; remember the most recent CASCADIA terminal.
    Skips this daemon's own foreground (none — daemon has no top window).
    Excludes the *current* foreground if it's a CASCADIA — we want the
    last-used terminal, not the one the user is in RIGHT NOW (which might be
    the agent chat itself)."""
    global _last_terminal_hwnd
    history: list[int] = []
    while True:
        try:
            hwnd = win32gui.GetForegroundWindow()
            if hwnd and _is_cascadia(hwnd) and win32gui.IsWindowVisible(hwnd):
                if not history or history[-1] != hwnd:
                    history.append(hwnd)
                    if len(history) > 8:
                        history.pop(0)
                    with _last_terminal_lock:
                        _last_terminal_hwnd = hwnd
                    try:
                        title = win32gui.GetWindowText(hwnd)
                        log(f"track: terminal active -> hwnd={hwnd} '{title}'")
                    except Exception:
                        pass
        except Exception:
            pass
        time.sleep(0.2)


def find_claude_terminal() -> int | None:
    """Return the most-recently-focused CASCADIA terminal, falling back to the
    topmost one if the tracker hasn't seen any yet. We don't restrict by
    process tree because SSH sessions to another machine have ssh.exe (not
    claude.exe) as the child even though the user *is* talking to an agent there."""
    with _last_terminal_lock:
        hwnd = _last_terminal_hwnd
    if hwnd:
        try:
            if win32gui.IsWindow(hwnd) and win32gui.IsWindowVisible(hwnd):
                return hwnd
        except Exception:
            pass

    matches: list[int] = []

    def cb(h: int, _: None) -> bool:
        if not win32gui.IsWindowVisible(h):
            return True
        if not _is_cascadia(h):
            return True
        matches.append(h)
        return True

    try:
        win32gui.EnumWindows(cb, None)
    except Exception as e:
        log(f"EnumWindows raised: {e}")
    return matches[0] if matches else None


def find_inner_input_hwnd(top_hwnd: int) -> int:
    result = [top_hwnd]

    def walk(parent: int) -> None:
        def cb(child: int, _: None) -> bool:
            result.append(child)
            walk(child)
            return True

        try:
            win32gui.EnumChildWindows(parent, cb, None)
        except Exception:
            pass

    walk(top_hwnd)
    return result[-1] if result else top_hwnd


def kill_tts() -> int:
    killed = 0
    for proc in psutil.process_iter(["pid", "name", "cmdline"]):
        try:
            if proc.info["name"] not in ("powershell.exe", "pwsh.exe"):
                continue
            cmd = " ".join(proc.info.get("cmdline") or [])
            if "MediaPlayer" in cmd and "quiron" in cmd.lower():
                proc.kill()
                log(f"killed playing TTS pid={proc.info['pid']}")
                killed += 1
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            continue
    return killed


def inject_text(text: str, term_hwnd: int) -> bool:
    inner = find_inner_input_hwnd(term_hwnd)
    log(f"injecting into hwnd={inner} (top={term_hwnd})")
    try:
        # Windows Terminal drops the first WM_CHAR that arrives right after it gets focus
        # (measured: "Muy bien" -> "uy bien"). A Shift press sent by message before the
        # text types nothing and absorbs that drop.
        user32.PostMessageW(inner, WM_KEYDOWN, VK_SHIFT, 1 | (0x2A << 16))
        user32.PostMessageW(inner, WM_KEYUP, VK_SHIFT, 1 | (0x2A << 16) | (1 << 30) | (1 << 31))
        time.sleep(0.05)
        for ch in text:
            user32.PostMessageW(inner, WM_CHAR, ord(ch), 0)
        # Submit fix: a bare WM_KEYDOWN VK_RETURN (lParam=0) is treated by the TUI
        # as a newline (\n), not as submit. Sending CR (0x0D) through the
        # character channel (WM_CHAR), after a short pause so the text burst
        # settles, really submits.
        time.sleep(0.2)
        user32.PostMessageW(inner, WM_CHAR, VK_RETURN, 0)  # 0x0D = CR -> submit
        return True
    except Exception as e:
        log(f"inject failed: {e}")
        return False


_whisper_model = None
_whisper_lock = threading.Lock()


def get_whisper():
    global _whisper_model
    with _whisper_lock:
        if _whisper_model is None:
            from faster_whisper import WhisperModel
            log(f"loading whisper model '{WHISPER_MODEL}'...")
            _whisper_model = WhisperModel(WHISPER_MODEL, device="cpu", compute_type="int8")
            log("whisper model loaded")
        return _whisper_model


def transcribe(audio_int16: np.ndarray) -> str:
    audio_f32 = audio_int16.astype(np.float32).flatten() / 32768.0
    model = get_whisper()
    t0 = time.time()
    segments, _ = model.transcribe(audio_f32, language=WHISPER_LANG, beam_size=1)
    text = " ".join(s.text.strip() for s in segments).strip()
    # No text in the log: dictated words only live in the terminal (privacy, 2026-12-08).
    log(f"transcribe {len(audio_f32)/SAMPLE_RATE:.2f}s -> {len(text)} chars ({time.time()-t0:.2f}s)")
    return text


RMS_NORM_DIVISOR = 6000.0  # int16 RMS that maps to bar max height


def tts_active() -> bool:
    for proc in psutil.process_iter(["name", "cmdline"]):
        try:
            if proc.info["name"] not in ("powershell.exe", "pwsh.exe"):
                continue
            cmd = " ".join(proc.info.get("cmdline") or [])
            if "MediaPlayer" in cmd and "quiron" in cmd.lower():
                return True
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            continue
    return False


_state_lock = threading.Lock()
_state = "idle"  # "idle" or "recording"
_stop_event: threading.Event | None = None
_last_click_t = 0.0
DEBOUNCE_SEC = 0.25


def _record_loop(term_hwnd: int, stop_evt: threading.Event) -> None:
    global _state
    chunks: list[np.ndarray] = []
    q: queue.Queue[np.ndarray] = queue.Queue()

    def cb(indata, frames, time_info, status):
        q.put(indata.copy())

    try:
        try:
            LISTEN_LOCK.write_text(str(os.getpid()))
        except Exception:
            pass
        start_t = time.time()
        with sd.InputStream(samplerate=SAMPLE_RATE, channels=CHANNELS,
                            dtype=DTYPE, callback=cb):
            while not stop_evt.is_set():
                try:
                    chunk = q.get(timeout=0.05)
                    chunks.append(chunk)
                    rms = float(np.sqrt(np.mean(chunk.astype(np.float32) ** 2)))
                    indicator.set_level(rms / RMS_NORM_DIVISOR)
                except queue.Empty:
                    pass
                if (time.time() - start_t) > MAX_RECORD_SEC:
                    log(f"max {MAX_RECORD_SEC}s -> auto-stop")
                    break
        indicator.set_level(0.0)
        if not chunks:
            log("no audio captured")
            indicator.hide()
            return
        audio = np.concatenate(chunks, axis=0)
        indicator.show("proc", term_hwnd)
        text = transcribe(audio)
        if not text:
            log("empty transcription")
            indicator.hide()
            return
        inject_text(text, term_hwnd)
        indicator.show("sent", term_hwnd)
        time.sleep(0.4)
        indicator.hide()
    finally:
        try:
            LISTEN_LOCK.unlink(missing_ok=True)
        except Exception:
            pass
        with _state_lock:
            _state = "idle"


def handle_hotkey(vks: list[int]) -> None:
    global _state, _stop_event, _last_click_t
    now = time.time()
    if MUTE.exists():
        log("click ignored (mute)")
        return
    with _state_lock:
        if (now - _last_click_t) < DEBOUNCE_SEC:
            return
        _last_click_t = now

        if _state == "idle" and tts_active():
            killed = kill_tts()
            log(f"click: silenced TTS (killed {killed})")
            return

        if _state == "recording":
            log("click: stop recording")
            if _stop_event is not None:
                _stop_event.set()
            return

        term_hwnd = find_claude_terminal()
        if term_hwnd is None:
            log("no Claude terminal found, abort")
            indicator.show("error")
            threading.Timer(0.8, indicator.hide).start()
            return
        kill_tts()
        _state = "recording"
        _stop_event = threading.Event()
        indicator.show("rec", term_hwnd)
        log("click: start recording")
        threading.Thread(target=_record_loop,
                         args=(term_hwnd, _stop_event), daemon=True).start()


def main() -> int:
    log("daemon start (click toggle + TTS interrupt + visual indicator)")
    threading.Thread(target=get_whisper, daemon=True).start()
    threading.Thread(target=_foreground_tracker, daemon=True).start()

    registered: dict[int, list[int]] = {}
    for hk_id, mods, vk, label, vks in HOTKEYS:
        if user32.RegisterHotKey(None, hk_id, mods, vk):
            log(f"RegisterHotKey OK id={hk_id} '{label}'")
            registered[hk_id] = vks
        else:
            log(f"RegisterHotKey FAILED id={hk_id} err={ctypes.get_last_error()}")
    if not registered:
        return 1

    msg = wt.MSG()
    try:
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) != 0:
            if msg.message == WM_HOTKEY and msg.wParam in registered:
                vks = registered[msg.wParam]
                threading.Thread(target=handle_hotkey, args=(vks,), daemon=True).start()
            user32.TranslateMessage(ctypes.byref(msg))
            user32.DispatchMessageW(ctypes.byref(msg))
    finally:
        for hk_id in registered:
            user32.UnregisterHotKey(None, hk_id)
        log("daemon stop")
    return 0


if __name__ == "__main__":
    sys.exit(main())
