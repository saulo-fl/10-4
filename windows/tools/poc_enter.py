r"""
POC — probar variantes de inyección de Enter en Windows Terminal (Cascadia).

Por qué: el texto se inyecta bien (WM_CHAR) pero el Enter (WM_KEYDOWN VK_RETURN
con lParam=0) NO hace "submit" en el TUI de Claude Code — actúa como salto de
línea (efecto Shift+Enter). Este POC prueba 5 formas distintas de mandar el
Enter para ver CUÁL hace submit de verdad. Regla: teclado/terminal real, no mocks.

USO:
    python poc_enter.py <variante 1-5>

Flujo:
    1. Corre el comando con la variante a probar.
    2. Tienes 4 segundos: haz clic en el terminal destino para enfocarlo
       (un PowerShell normal para la prueba de canal, o el chat de Claude
       para la prueba real del TUI).
    3. El POC inyecta el texto marcador + Enter con esa variante.
    4. OBSERVA: ¿se envió (submit) o quedó como salto de línea?

Recomendado: prueba primero en un PowerShell normal con `echo`:
    - Si la variante hace submit, verás impreso el texto del echo.
    - Si solo salta de línea, no se ejecuta nada.
Luego repite enfocando el chat de Claude para validar el TUI (H2/paste-burst).

Variantes:
    1  baseline (igual que el daemon hoy):  WM_KEYDOWN/UP VK_RETURN, lParam=0
    2  canal carácter:                      WM_CHAR 0x0D  (la hipótesis H1)
    3  VK con scancode real (lParam 0x1C):  WM_KEYDOWN/UP con lParam correcto
    4  pausa + carácter:                    texto, sleep 250ms, WM_CHAR 0x0D (H2)
    5  síntesis completa:                   WM_KEYDOWN + WM_CHAR 0x0D + WM_KEYUP
"""
import ctypes
import sys
import time

import win32gui

user32 = ctypes.windll.user32

WM_CHAR = 0x0102
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
VK_RETURN = 0x0D
CR = 0x0D  # carriage return — lo que un terminal manda al presionar Enter

# lParam realista para la tecla Enter (scancode 0x1C):
#   keydown: repeat=1 | scancode<<16            = 0x001C0001
#   keyup:   repeat=1 | scancode<<16 | up-flags = 0xC01C0001
LP_DOWN = 0x001C0001
LP_UP = 0xC01C0001

# Texto marcador. En PowerShell, 'echo' hace que sea visible si hubo submit.
MARKER = "echo POC_ENTER_OK"


def find_inner(top: int) -> int:
    result = [top]

    def walk(parent: int) -> None:
        def cb(child: int, _: None) -> bool:
            result.append(child)
            walk(child)
            return True
        try:
            win32gui.EnumChildWindows(parent, cb, None)
        except Exception:
            pass

    walk(top)
    return result[-1] if result else top


def inject_text(inner: int, text: str) -> None:
    for ch in text:
        user32.PostMessageW(inner, WM_CHAR, ord(ch), 0)


def send_enter(inner: int, variant: int) -> None:
    if variant == 1:  # baseline (bug actual)
        user32.PostMessageW(inner, WM_KEYDOWN, VK_RETURN, 0)
        user32.PostMessageW(inner, WM_KEYUP, VK_RETURN, 0)
    elif variant == 2:  # canal carácter (H1)
        user32.PostMessageW(inner, WM_CHAR, CR, 0)
    elif variant == 3:  # VK con scancode real
        user32.PostMessageW(inner, WM_KEYDOWN, VK_RETURN, LP_DOWN)
        user32.PostMessageW(inner, WM_KEYUP, VK_RETURN, LP_UP)
    elif variant == 4:  # pausa + carácter (H2)
        time.sleep(0.25)
        user32.PostMessageW(inner, WM_CHAR, CR, 0)
    elif variant == 5:  # síntesis completa
        user32.PostMessageW(inner, WM_KEYDOWN, VK_RETURN, LP_DOWN)
        user32.PostMessageW(inner, WM_CHAR, CR, 0)
        user32.PostMessageW(inner, WM_KEYUP, VK_RETURN, LP_UP)
    else:
        raise SystemExit(f"variante inválida: {variant}")


def main() -> int:
    if len(sys.argv) < 2:
        raise SystemExit("uso: python poc_enter.py <1-5>")
    variant = int(sys.argv[1])

    print(f"Variante {variant}. Tienes 4s: haz CLIC en el terminal destino...")
    for i in range(4, 0, -1):
        print(f"  {i}...", flush=True)
        time.sleep(1)

    top = win32gui.GetForegroundWindow()
    cls = win32gui.GetClassName(top)
    title = win32gui.GetWindowText(top)
    inner = find_inner(top)
    print(f"destino: top={top} class='{cls}' title='{title}' inner={inner}")

    inject_text(inner, MARKER + " ")
    time.sleep(0.05)
    send_enter(inner, variant)
    print("inyectado. OBSERVA: ¿submit o salto de línea?")
    return 0


if __name__ == "__main__":
    sys.exit(main())
