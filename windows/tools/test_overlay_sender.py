r"""
Emisor de prueba: simula lo que hará el daemon, mandando comandos UDP al overlay.
Secuencia: show -> dest(título real de la terminal) -> blink -> ~6s de niveles
tipo voz -> procesando -> enviado -> hide. Demuestra que el overlay REACCIONA.
"""
import json
import math
import socket
import time

import win32gui

ADDR = ("127.0.0.1", 51888)
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)


def send(**msg):
    sock.sendto(json.dumps(msg).encode("utf-8"), ADDR)


def cascadia_title():
    found = []
    def cb(h, _):
        try:
            if win32gui.IsWindowVisible(h) and win32gui.GetClassName(h) == "CASCADIA_HOSTING_WINDOW_CLASS":
                found.append(h)
        except Exception:
            pass
        return True
    win32gui.EnumWindows(cb, None)
    if not found:
        return "Terminal"
    import re
    t = win32gui.GetWindowText(found[0]) or "Terminal"
    return re.sub(r"^[^\w(¿¡]+", "", t).strip() or "Terminal"


def main():
    dest = cascadia_title()
    print(f"dest='{dest}'")
    send(cmd="dest", v=dest)
    send(cmd="state", v="rec")
    send(cmd="show")
    send(cmd="blink")

    # ~6s de "voz": ráfagas con silencios, como hablar
    t0 = time.time()
    while time.time() - t0 < 6.0:
        t = time.time() - t0
        speech = abs(math.sin(t * 3.0)) * (0.5 + 0.5 * math.sin(t * 0.7))
        burst = 1.0 if (int(t * 1.5) % 3) else 0.25  # pausas
        level = max(0.05, min(1.0, speech * burst))
        send(cmd="level", v=round(level, 3))
        time.sleep(1 / 30)

    send(cmd="state", v="proc")
    time.sleep(1.2)
    send(cmd="state", v="sent")
    time.sleep(0.9)
    send(cmd="hide")
    print("secuencia completa")


if __name__ == "__main__":
    main()
