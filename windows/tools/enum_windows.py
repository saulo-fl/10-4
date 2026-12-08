"""
Enumerate all top-level windows + Win+H dictation panel discovery.
Snapshot windows every 0.5s for 15s. User: open Win+H during this window.
"""
import time
import win32gui
import win32process
import psutil


def proc_name(pid: int) -> str:
    try:
        return psutil.Process(pid).name()
    except Exception:
        return "?"


def snapshot() -> list[tuple[int, str, str, str]]:
    rows: list[tuple[int, str, str, str]] = []

    def cb(hwnd: int, _: None) -> bool:
        if not win32gui.IsWindowVisible(hwnd):
            return True
        title = win32gui.GetWindowText(hwnd)
        cls = win32gui.GetClassName(hwnd)
        _, pid = win32process.GetWindowThreadProcessId(hwnd)
        if not title and not cls.startswith("Windows."):
            return True
        rows.append((hwnd, cls, title, proc_name(pid)))
        return True

    win32gui.EnumWindows(cb, None)
    return rows


def main() -> int:
    print("=" * 80)
    print("Enumerating visible top-level windows every 0.5s for 15s.")
    print("User: open Win+H NOW. Talk briefly. Let dictation panel show.")
    print("=" * 80)
    seen: set[tuple[str, str, str]] = set()
    for i in range(30):
        rows = snapshot()
        for hwnd, cls, title, pname in rows:
            key = (cls, title, pname)
            if key not in seen:
                seen.add(key)
                print(f"[{i:02d}] hwnd={hwnd} class='{cls}' title='{title}' proc={pname}")
        time.sleep(0.5)
    print("=" * 80)
    print(f"DONE. {len(seen)} unique windows seen.")
    return 0


if __name__ == "__main__":
    main()
