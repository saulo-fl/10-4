r"""
10-4 Glass overlay process. Runs SEPARATELY from the daemon (pywebview needs the main
thread; the daemon uses its own for hotkeys). Controlled over localhost UDP.

JSON messages to 127.0.0.1:51888:
  show / hide / quit
  {"cmd":"state","v":"rec|proc|sent|error"}
  {"cmd":"dest","v":"Quiron 1"}
  {"cmd":"level","v":0.0..1.0}
  {"cmd":"blink"}

Frameless, always-on-top window that never steals focus, clipped to a rounded pill,
bottom-center. Starts hidden. Shape/position are applied after the first 'show'
(once the window has real dimensions).
"""
import ctypes
import ctypes.wintypes as wt
import json
import socket
import threading
import time
from pathlib import Path

import webview
import win32api

HTML = Path(__file__).with_name("overlay_glass.html")
LOG = Path(__file__).with_name("quiron-overlay.log")
HOST, PORT = "127.0.0.1", 51888
W, H = 340, 92
MARGIN_BOTTOM = 70

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32
GWL_EXSTYLE = -20
WS_EX_NOACTIVATE = 0x08000000
WS_EX_LAYERED = 0x00080000
WS_EX_TRANSPARENT = 0x00000020
LWA_ALPHA = 0x2

state = {"hwnd": 0, "shaped": False}


def log(msg):
    line = f"[{time.strftime('%H:%M:%S')}] {msg}"
    try:
        with LOG.open("a", encoding="utf-8") as f:
            f.write(line + "\n")
    except Exception:
        pass


def get_hwnd(window):
    for _ in range(80):
        try:
            h = int(window.native.Handle.ToInt32())
            if h:
                return h
        except Exception:
            pass
        time.sleep(0.05)
    return 0


def shape_and_place(hwnd):
    rect = wt.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    w, h = rect.right - rect.left, rect.bottom - rect.top
    log(f"shape: window rect {w}x{h}")
    if w <= 0 or h <= 0:
        log("shape: invalid dimensions, abort")
        return
    sw = win32api.GetSystemMetrics(0)
    sh = win32api.GetSystemMetrics(1)
    x, y = (sw - w) // 2, sh - h - MARGIN_BOTTOM
    user32.MoveWindow(hwnd, x, y, w, h, True)
    cr = wt.RECT()
    user32.GetClientRect(hwnd, ctypes.byref(cr))
    cw, ch = cr.right, cr.bottom
    r = max(12, int(ch * 0.42))
    rgn = gdi32.CreateRoundRectRgn(0, 0, cw + 1, ch + 1, r, r)
    user32.SetWindowRgn(hwnd, rgn, True)
    ex = user32.GetWindowLongW(hwnd, GWL_EXSTYLE)
    user32.SetWindowLongW(hwnd, GWL_EXSTYLE,
                          ex | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT)
    # opaque (alpha 255) but click-through: clicks pass to whatever is behind
    user32.SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA)
    log(f"shape OK: moved @({x},{y}) client {cw}x{ch} r={r} click-through")


def js(window, code):
    try:
        window.evaluate_js(code)
    except Exception as e:
        log(f"js err: {e}")


def udp_loop(window):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind((HOST, PORT))
    log(f"UDP bind {HOST}:{PORT} OK")
    while True:
        try:
            data, _ = sock.recvfrom(2048)
            msg = json.loads(data.decode("utf-8"))
        except Exception as e:
            log(f"recv err: {e}")
            continue
        cmd = msg.get("cmd")
        if cmd == "show":
            try:
                window.show()
                if not state["shaped"]:
                    time.sleep(0.18)
                    if not state["hwnd"]:
                        state["hwnd"] = get_hwnd(window)
                    if state["hwnd"]:
                        shape_and_place(state["hwnd"])
                        state["shaped"] = True
                log("show done")
            except Exception as e:
                log(f"show err: {e}")
        elif cmd == "hide":
            try:
                window.hide()
            except Exception as e:
                log(f"hide err: {e}")
        elif cmd == "state":
            js(window, f"qSetState({json.dumps(msg.get('v','rec'))})")
        elif cmd == "dest":
            js(window, f"qSetDest({json.dumps(msg.get('v','Terminal'))})")
        elif cmd == "level":
            js(window, f"qLevel({float(msg.get('v',0)):.3f})")
        elif cmd == "blink":
            js(window, "qBlink()")
        elif cmd == "quit":
            try:
                window.destroy()
            except Exception:
                pass
            return


def on_start(window):
    log("on_start: GUI up, starting UDP")
    threading.Thread(target=udp_loop, args=(window,), daemon=True).start()


def main():
    LOG.write_text("", encoding="utf-8")  # reset log
    log("overlay starting")
    url = "file:///" + str(HTML).replace("\\", "/")
    window = webview.create_window(
        "Quiron Overlay", url=url,
        width=W, height=H,
        frameless=True, on_top=True, focus=False,
        hidden=True, background_color="#0c0e14",
    )
    webview.start(on_start, window, gui="edgechromium")


if __name__ == "__main__":
    main()
