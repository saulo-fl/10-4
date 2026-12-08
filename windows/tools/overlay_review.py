r"""
Overlay de revisión v2 — variante Glass.
Arregla el "rectángulo blanco": en vez de pelear con la transparencia per-pixel
de WebView2 (que no perfora al escritorio), RECORTAMOS la ventana a la forma de
la píldora con una región redondeada (SetWindowRgn). Resultado: solo flota la
píldora, sin rectángulo, sin blanco.

  - píldora llena la ventana; ventana recortada con esquinas redondeadas
  - controles de preview ocultos
  - segundo texto = TÍTULO REAL de la pestaña de terminal (auto-detectado)
  - "Dictando a" igual
Cierre: por proceso.
"""
import ctypes
import ctypes.wintypes as wt
import html
import re
import tempfile
import time
from pathlib import Path

import webview
import win32api
import win32gui

GLASS = Path(r"C:\Users\USER\Documents\Claude\Projects\Quiron\listen\design\quiron-bar\voz-de-quiron-ui\project\Quiron Bar - Glass.html")

W, H = 340, 96  # tamaño lógico de la píldora


def cascadia_title() -> str:
    def is_cascadia(h):
        try:
            return win32gui.GetClassName(h) == "CASCADIA_HOSTING_WINDOW_CLASS"
        except Exception:
            return False
    fg = win32gui.GetForegroundWindow()
    cand = fg if is_cascadia(fg) else None
    if cand is None:
        found = []
        def cb(h, _):
            if win32gui.IsWindowVisible(h) and is_cascadia(h):
                found.append(h)
            return True
        win32gui.EnumWindows(cb, None)
        cand = found[0] if found else None
    if cand is None:
        return "Terminal"
    title = win32gui.GetWindowText(cand) or "Terminal"
    title = re.sub(r"^[^\w(¿¡]+", "", title).strip()
    return title or "Terminal"


def build_html(dest: str) -> str:
    src = GLASS.read_text(encoding="utf-8")
    src = src.replace(">Spanish greeting test<", f">{html.escape(dest)}<")
    src = src.replace("'Spanish greeting test'", repr(dest))
    override = """
<style>
  html,body{width:100%;height:100%;background:transparent!important}
  body{padding:0!important;align-items:stretch!important;justify-content:stretch!important;overflow:hidden!important}
  .controls{display:none!important}
  .indicator{width:100%!important;height:100%!important;min-width:0!important;border-radius:0!important;
             margin:0!important;justify-content:center!important;padding:10px 18px!important;
             animation:none!important;opacity:1!important;transform:none!important}
</style></head>"""
    src = src.replace("</head>", override)
    tmp = Path(tempfile.gettempdir()) / "quiron_overlay_review.html"
    tmp.write_text(src, encoding="utf-8")
    return str(tmp)


def round_window(window):
    """Recorta la ventana a una región redondeada (esquinas tipo píldora)."""
    hwnd = 0
    for _ in range(60):
        try:
            hwnd = int(window.native.Handle.ToInt32())
            if hwnd:
                break
        except Exception:
            pass
        time.sleep(0.05)
    if not hwnd:
        hwnd = ctypes.windll.user32.FindWindowW(None, "Quiron Overlay")
    if not hwnd:
        print("no hwnd; sin región")
        return
    rect = wt.RECT()
    ctypes.windll.user32.GetClientRect(hwnd, ctypes.byref(rect))
    w, h = rect.right, rect.bottom
    r = max(10, int(h * 0.34))  # radio proporcional → indep. de DPI
    rgn = ctypes.windll.gdi32.CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r)
    ctypes.windll.user32.SetWindowRgn(hwnd, rgn, True)
    print(f"región aplicada hwnd={hwnd} {w}x{h} r={r}")


def main():
    dest = cascadia_title()
    page = build_html(dest)
    print(f"destino='{dest}'  page={page}")
    sw = win32api.GetSystemMetrics(0)
    sh = win32api.GetSystemMetrics(1)
    x = (sw - W) // 2
    y = sh - H - 48
    url = "file:///" + page.replace("\\", "/")
    window = webview.create_window(
        "Quiron Overlay", url=url,
        width=W, height=H, x=x, y=y,
        frameless=True, on_top=True, focus=False, easy_drag=True,
        background_color="#0e1016",
    )
    webview.start(round_window, window, gui="edgechromium")


if __name__ == "__main__":
    main()
