"""
10-4 voice reply: the agent answers out loud, in one or two sentences, when you spoke to it.

Flow (same for Claude Code and Hermes Agent):
  1. 10-4 types your dictation into the terminal and writes %TEMP%\\10-4-dictated.json
     (time + character count, never the words).
  2. `prompt` hook (Claude Code UserPromptSubmit / Hermes pre_llm_call): if the prompt that just
     arrived matches that dictation, it asks the agent to end its reply with a short spoken line
     ("Voz: ..." / "Voice: ...") and remembers that this turn was spoken.
  3. `reply` hook (Claude Code Stop / Hermes post_llm_call): only for a spoken turn, takes that
     line and hands it to a detached `say` process, so the agent is never kept waiting.
  4. `say`: the line goes to a TTS server (`tts_server`, a cloned voice per agent profile, WAV
     back) or, if none is set, to edge-tts; then it is played in-process through Windows MCI. Its
     PID is kept in %TEMP%\\10-4-speaking.pid so 10-4 can cut it off the moment you press the talk button.

Voice per agent: `voices` maps a Hermes profile (the folder name under profiles/, or the optional
third argument of the hook command) to a voice name on the server; "default" is the main profile
and Claude Code.

Typed prompts are never spoken. Mute: create the file `voice_mute_file` (default %APPDATA%\\10-4\\voice-off).
Settings (optional): %APPDATA%\\10-4\\voice.json, keys as in DEFAULTS.

Usage:
  speak_reply.py prompt claude|hermes [profile]   (hook, JSON on stdin)
  speak_reply.py reply  claude|hermes [profile]   (hook, JSON on stdin)
  speak_reply.py say [--voz NAME] "text"          (speaks now; for tests)
"""
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

TEMP = Path(os.environ.get("TEMP", "."))
APPDATA = Path(os.environ.get("APPDATA", ".")) / "10-4"
HERE = Path(__file__).resolve().parent

DEFAULTS = {
    "voice": "es-ES-AlvaroNeural",
    "rate": "+10%",
    "pitch": "-35Hz",
    "dictated_file": str(TEMP / "10-4-dictated.json"),
    "speaking_pid_file": str(TEMP / "10-4-speaking.pid"),
    "listening_lock": str(TEMP / "quiron-listening.lock"),
    "voice_mute_file": str(APPDATA / "voice-off"),
    # a dictation counts for the prompt that arrives within this many seconds
    "match_window_sec": 30,
    "max_chars": 400,
    # TTS server (POST /hablar {"voz", "texto"} -> WAV). Empty = edge-tts.
    "tts_server": "",
    "tts_timeout_sec": 60,
    # profile -> server voice; profiles not listed use edge-tts
    "voices": {},
}

INSTRUCTION = {
    "es": (
        "[10-4] Este mensaje se dictó por voz y el usuario va a escuchar tu respuesta. Responde normal "
        "en la terminal y termina con una última línea aparte que empiece exactamente con «Voz:» y "
        "resuma en una o dos frases cortas, como se diría en voz alta, lo esencial: qué hiciste, qué "
        "encontraste o qué necesitas de él. Sin rutas, código, comandos, símbolos ni listas en esa línea."
    ),
    "en": (
        "[10-4] This message was dictated by voice and the user will hear your reply. Answer normally "
        "in the terminal and end with a separate last line starting exactly with \"Voice:\" that sums "
        "up, in one or two short sentences as you would say them out loud, what matters: what you did, "
        "what you found or what you need from the user. No paths, code, commands, symbols or lists in it."
    ),
}

SPOKEN_LINE = re.compile(r"^[\s>*_`#-]*(?:Voz|Voice)\s*[:：][*_`\s]*(.+?)\s*$", re.IGNORECASE | re.MULTILINE)


def settings() -> dict:
    s = dict(DEFAULTS)
    try:
        s.update(json.loads((APPDATA / "voice.json").read_text(encoding="utf-8")))
    except Exception:
        pass
    try:
        lang = json.loads((APPDATA / "config.json").read_text(encoding="utf-8")).get("language", "es")
    except Exception:
        lang = "es"
    s["lang"] = "es" if str(lang).startswith("es") else "en"
    return s


def log(msg: str) -> None:
    # counts and decisions only, never the words
    try:
        with (APPDATA / "voice.log").open("a", encoding="utf-8") as f:
            f.write(f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {msg}\n")
    except Exception:
        pass


def profile_name() -> str:
    """Hermes profile running this hook: explicit argument, else the HERMES_HOME folder."""
    if len(sys.argv) > 3 and sys.argv[1] in ("prompt", "reply"):
        return sys.argv[3]
    home = Path(os.environ.get("HERMES_HOME", ""))
    if home.parent.name == "profiles":
        return home.name
    return "default"


def turn_flag(agent: str, session: str) -> Path:
    safe = re.sub(r"[^A-Za-z0-9_-]", "_", session or "nosession")[:80]
    return TEMP / f"10-4-voice-turn-{agent}-{safe}"


def read_payload() -> dict:
    try:
        raw = sys.stdin.buffer.read().decode("utf-8", errors="replace")
        return json.loads(raw) if raw.strip() else {}
    except Exception as e:
        log(f"bad payload: {e}")
        return {}


def text_of(value) -> str:
    """User/assistant content can be a string or a list of content blocks."""
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "\n".join(
            c.get("text", "") for c in value if isinstance(c, dict) and c.get("type") in (None, "text")
        )
    return ""


# ---------------------------------------------------------------- prompt hook

def cmd_prompt(agent: str) -> int:
    s, p = settings(), read_payload()
    if agent == "claude":
        prompt, session = p.get("prompt", ""), p.get("session_id", "")
    else:
        extra = p.get("extra") or {}
        prompt, session = text_of(extra.get("user_message")), p.get("session_id", "")
    flag = turn_flag(agent, session)
    flag.unlink(missing_ok=True)

    marker = Path(s["dictated_file"])
    try:
        d = json.loads(marker.read_text(encoding="utf-8"))
    except Exception:
        return 0  # nothing dictated recently: typed prompt, stay quiet
    age = time.time() - float(d.get("t", 0))
    n = len(prompt.strip())
    if age > s["match_window_sec"] or abs(n - int(d.get("chars", -99))) > 3:
        log(f"{agent}: prompt not from dictation (age {age:.0f}s, {n} vs {d.get('chars')} chars)")
        return 0
    marker.unlink(missing_ok=True)  # one dictation, one spoken turn
    flag.write_text(str(time.time()), encoding="utf-8")
    log(f"{agent}: spoken turn ({n} chars)")

    ctx = INSTRUCTION[s["lang"]]
    if agent == "claude":
        out = {"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": ctx}}
    else:
        out = {"context": ctx}
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


# ----------------------------------------------------------------- reply hook

def last_assistant_claude(transcript_path: str) -> str:
    last = ""
    try:
        with open(transcript_path, encoding="utf-8", errors="ignore") as f:
            for line in f:
                try:
                    msg = json.loads(line).get("message", {})
                except Exception:
                    continue
                if msg.get("role") == "assistant":
                    t = text_of(msg.get("content"))
                    if t.strip():
                        last = t
    except FileNotFoundError:
        log("claude: transcript not found")
    return last


def clean(text: str) -> str:
    text = re.sub(r"`([^`]*)`", r"\1", text)
    text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
    text = re.sub(r"https?://\S+", " ", text)
    text = re.sub(r"[*_#>|]", "", text)
    text = re.sub(r"[\U0001F300-\U0001FAFF\u2600-\u27BF]", "", text)
    text = text.replace("—", ", ").replace("–", ", ").replace("…", ", ")
    return re.sub(r"\s+", " ", text).strip()


def cmd_reply(agent: str) -> int:
    s, p = settings(), read_payload()
    session = p.get("session_id", "")
    flag = turn_flag(agent, session)
    if not flag.exists():
        return 0  # typed turn
    if agent == "claude":
        if p.get("stop_hook_active"):
            return 0
        reply = last_assistant_claude(p.get("transcript_path", ""))
    else:
        reply = text_of((p.get("extra") or {}).get("assistant_response"))
    flag.unlink(missing_ok=True)

    found = SPOKEN_LINE.findall(reply or "")
    if not found:
        log(f"{agent}: spoken turn but no Voz/Voice line")
        return 0
    text = clean(found[-1])[: s["max_chars"]]
    if not text:
        return 0
    if Path(s["voice_mute_file"]).exists() or Path(s["listening_lock"]).exists():
        log(f"{agent}: muted or user talking, skip")
        return 0

    # Detached speaker: the hook returns at once and the agent is not held up.
    # Prefer the venv next to this script (current edge-tts); the hook itself may run under the
    # agent's own Python (Hermes runs .py hooks with its interpreter).
    venv_w = HERE / ".venv" / "Scripts" / "pythonw.exe"
    exe = Path(sys.executable)
    w = exe.with_name("pythonw.exe")
    py = str(venv_w if venv_w.exists() else (w if w.exists() else exe))
    flags = 0x00000008 | 0x00000200 | 0x08000000  # DETACHED_PROCESS | NEW_PROCESS_GROUP | NO_WINDOW
    voz = s["voices"].get(profile_name(), "") if s["tts_server"] else ""
    args = [py, str(Path(__file__).resolve()), "say"] + (["--voz", voz] if voz else []) + [text]
    try:
        subprocess.Popen(args, creationflags=flags | 0x01000000, close_fds=True)  # + BREAKAWAY_FROM_JOB
    except OSError:
        subprocess.Popen(args, creationflags=flags, close_fds=True)
    log(f"{agent}: speaking {len(text)} chars ({voz or 'edge'})")
    return 0


# ------------------------------------------------------------------------ say

def stop_previous(pid_file: Path) -> None:
    try:
        pid = int(pid_file.read_text().strip())
    except Exception:
        return
    if pid == os.getpid():
        return
    subprocess.run(["taskkill", "/PID", str(pid), "/F"], capture_output=True,
                   creationflags=0x08000000)


def mci(cmd: str) -> int:
    import ctypes
    return ctypes.windll.winmm.mciSendStringW(cmd, None, 0, None)


def synth_server(s: dict, voz: str, text: str, out: Path) -> None:
    import urllib.request
    url = s["tts_server"].rstrip("/") + "/hablar"
    body = json.dumps({"voz": voz, "texto": text}, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json"})
    t0 = time.time()
    with urllib.request.urlopen(req, timeout=s["tts_timeout_sec"]) as r:
        out.write_bytes(r.read())
        log(f"server voice {voz}: {r.headers.get('X-Audio-Seg')}s audio in {time.time() - t0:.1f}s")


def cmd_say(text: str, voz: str = "") -> int:
    s = settings()
    pid_file = Path(s["speaking_pid_file"])
    stop_previous(pid_file)  # newest reply wins
    pid_file.write_text(str(os.getpid()))
    mp3 = TEMP / (f"10-4-voice-{os.getpid()}" + (".wav" if voz else ".mp3"))
    try:
        if voz:
            synth_server(s, voz, text, mp3)
            kind = "waveaudio"
        else:
            import asyncio
            import edge_tts
            asyncio.run(edge_tts.Communicate(text, s["voice"], rate=s["rate"], pitch=s["pitch"]).save(str(mp3)))
            kind = "mpegvideo"
        if Path(s["listening_lock"]).exists():
            log("user started talking during synthesis, skip")
            return 0
        alias = f"v{os.getpid()}"
        if mci(f'open "{mp3}" type {kind} alias {alias}') != 0:
            log("mci open failed")
            return 1
        mci(f"play {alias} wait")
        mci(f"close {alias}")
        return 0
    except Exception as e:
        log(f"say failed: {type(e).__name__}: {str(e)[:160]}")
        return 1
    finally:
        try:
            if pid_file.read_text().strip() == str(os.getpid()):
                pid_file.unlink()
        except Exception:
            pass
        mp3.unlink(missing_ok=True)


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    cmd, arg = sys.argv[1], sys.argv[2]
    try:
        if cmd == "prompt":
            return cmd_prompt(arg)
        if cmd == "reply":
            return cmd_reply(arg)
        if cmd == "say":
            rest = sys.argv[2:]
            voz = ""
            if len(rest) > 2 and rest[0] == "--voz":
                voz, rest = rest[1], rest[2:]
            return cmd_say(" ".join(rest), voz)
    except Exception as e:  # a hook must never break the agent
        log(f"{cmd} failed: {type(e).__name__}: {str(e)[:160]}")
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
