r"""
POC — valida que una ventana TRANSPARENTE + frameless + always-on-top con
WebView2 (pywebview) renderiza la variante Glass del overlay de voz.
Es el riesgo #1 antes de integrar al daemon: si la transparencia no funciona
en WebView2 aquí, hay que cambiar de tecnología.

Qué observar:
  - Aparece una barra de cristal abajo-centro (NO un rectángulo negro/blanco).
  - Se ve el escritorio a través de las zonas vacías de la ventana.
  - El waveform se anima; arriba hay botones para probar estados.
Para cerrarlo: lo mato yo, o pulsa los botones y avísame.
"""
import webview
import win32api

GLASS = r"C:\Users\USER\Documents\Claude\Projects\Quiron\listen\design\quiron-bar\voz-de-quiron-ui\project\Quiron Bar - Glass.html"

sw = win32api.GetSystemMetrics(0)
sh = win32api.GetSystemMetrics(1)
W, H = 480, 240
x = (sw - W) // 2
y = sh - H - 60

url = "file:///" + GLASS.replace("\\", "/")
print(f"screen={sw}x{sh}  window={W}x{H} @ ({x},{y})")
print(f"url={url}")

window = webview.create_window(
    "Quiron Glass POC",
    url=url,
    width=W, height=H, x=x, y=y,
    frameless=True,
    transparent=True,
    on_top=True,
    easy_drag=True,
    background_color="#000000",
)
webview.start(gui="edgechromium")
