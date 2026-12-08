#!/usr/bin/env python
"""
Quiron TTS - Claude Code Stop hook handler (reads replies aloud).

Reads JSON from stdin (Claude Code Stop hook payload), extracts the last
assistant message from the transcript JSONL, cleans markdown/code/emoji
noise, synthesizes via edge-tts, plays via .NET MediaPlayer.

Voice: es-ES-AlvaroNeural rate +10% pitch -12Hz (validated sweet spot 2026-05-22).

Mute switch: touchfile ~/.claude/tts-off (existence = silenced).
Concurrency: lockfile in %TEMP%, stale at 180s.
Truncation: 2000 chars (long replies saturate playback).
"""
import asyncio
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

HOME = Path(os.environ["USERPROFILE"])
TEMP = Path(os.environ["TEMP"])
LOG = HOME / ".claude" / "quiron-hefesto.log"
MUTE = HOME / ".claude" / "tts-off"
OUT_MP3 = TEMP / "quiron-hefesto.mp3"
LOCK = TEMP / "quiron-hefesto.lock"
LISTENING_LOCK = TEMP / "quiron-listening.lock"

VOICE = "es-ES-AlvaroNeural"
RATE = "+10%"
PITCH = "-35Hz"
MAX_CHARS = 2000
LOCK_STALE_SEC = 180


def log(msg: str) -> None:
    try:
        with LOG.open("a", encoding="utf-8") as f:
            f.write(f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {msg}\n")
    except Exception:
        pass


def acquire_lock() -> bool:
    if LOCK.exists():
        age = time.time() - LOCK.stat().st_mtime
        if age < LOCK_STALE_SEC:
            log(f"lock held (age {age:.0f}s), skip")
            return False
        log(f"stale lock ({age:.0f}s), reclaiming")
    try:
        LOCK.write_text(str(os.getpid()))
        return True
    except Exception as e:
        log(f"lock write failed: {e}")
        return False


def release_lock() -> None:
    try:
        LOCK.unlink(missing_ok=True)
    except Exception:
        pass


def extract_last_assistant(transcript_path: str) -> str:
    last = ""
    try:
        with open(transcript_path, encoding="utf-8", errors="ignore") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    rec = json.loads(line)
                except json.JSONDecodeError:
                    continue
                msg = rec.get("message", {})
                if msg.get("role") != "assistant":
                    continue
                content = msg.get("content", "")
                if isinstance(content, list):
                    parts = [
                        c.get("text", "")
                        for c in content
                        if isinstance(c, dict) and c.get("type") == "text"
                    ]
                    text = "\n".join(p for p in parts if p)
                elif isinstance(content, str):
                    text = content
                else:
                    text = ""
                if text.strip():
                    last = text
    except FileNotFoundError:
        log(f"transcript not found: {transcript_path}")
    return last


def clean(text: str) -> str:
    text = re.sub(r"```.*?```", " ", text, flags=re.DOTALL)
    text = re.sub(r"`[^`]+`", " ", text)
    text = re.sub(r"\|.*?\|", " ", text)
    text = re.sub(r"^[-*+]\s+", "", text, flags=re.MULTILINE)
    text = re.sub(r"#{1,6}\s+", "", text)
    text = re.sub(r"\*\*([^*]+)\*\*", r"\1", text)
    text = re.sub(r"\*([^*]+)\*", r"\1", text)
    text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
    text = re.sub(r"https?://\S+", " ", text)
    text = re.sub(r"[\U0001F300-\U0001FAFF\U00002600-\U000027BF]", "", text)
    text = text.replace("—", ", ").replace("–", ", ").replace("…", ", ")
    text = re.sub(r"\s+", " ", text).strip()
    return text


async def synth(text: str) -> None:
    import edge_tts
    comm = edge_tts.Communicate(text, VOICE, rate=RATE, pitch=PITCH)
    await comm.save(str(OUT_MP3))


def play(mp3_path: Path) -> None:
    ps_script = f"""
Add-Type -AssemblyName PresentationCore
$p = New-Object System.Windows.Media.MediaPlayer
$p.Open([uri]'{mp3_path}')
Start-Sleep -Milliseconds 300
$p.Play()
while (-not $p.NaturalDuration.HasTimeSpan) {{ Start-Sleep -Milliseconds 100 }}
$dur = $p.NaturalDuration.TimeSpan.TotalSeconds
Start-Sleep -Seconds ([math]::Ceiling($dur) + 1)
$p.Close()
"""
    subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", ps_script],
        capture_output=True,
        timeout=120,
    )


def main() -> int:
    if MUTE.exists():
        return 0
    if LISTENING_LOCK.exists():
        log("user is recording, skip TTS")
        return 0

    try:
        payload = json.load(sys.stdin)
    except Exception as e:
        log(f"stdin parse failed: {e}")
        return 0

    transcript_path = payload.get("transcript_path", "")
    if not transcript_path:
        log("no transcript_path in payload")
        return 0

    text = extract_last_assistant(transcript_path)
    if not text:
        log("no assistant text found")
        return 0

    text = clean(text)
    if not text:
        return 0

    if len(text) > MAX_CHARS:
        text = text[:MAX_CHARS]

    if not acquire_lock():
        return 0

    try:
        asyncio.run(synth(text))
        play(OUT_MP3)
        log(f"spoke {len(text)} chars")
    except Exception as e:
        log(f"synth/play failed: {e}")
        return 0
    finally:
        release_lock()

    return 0


if __name__ == "__main__":
    sys.exit(main())
