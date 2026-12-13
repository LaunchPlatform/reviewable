"""Regenerate the Reviewable demo video and one still per scene."""

from pathlib import Path
import argparse
import hashlib
import os
import shutil
import subprocess
import sys

from . import paths
from .drive import AppNotReady
from .drive import ensure_display
from .drive import launch
from .drive import require_app
from .drive import run_clock
from .drive import stop_app
from .edit import ffmpeg_command
from .edit import find_font
from .edit import grab_command
from .example_repo import prepare_example
from .script import ScriptError
from .script import load_script
from .timeline import build_timeline
from .timeline import dump_timeline
from .timeline import load_timeline
from .timeline import stills
from .timeline import timelines_match


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Regenerate the Reviewable demo.")
    parser.add_argument(
        "--check",
        action="store_true",
        help="Check the scene script, timeline, and music license, then exit.",
    )
    parser.add_argument(
        "--write-timeline",
        action="store_true",
        help="Rewrite demo/timeline.json from scenes.md.",
    )
    args = parser.parse_args(argv)
    try:
        script = load_script(paths.SCENES)
        timeline = build_timeline(script)
        if args.write_timeline:
            paths.TIMELINE.write_text(dump_timeline(timeline), encoding="utf-8")
            print(f"Wrote {paths.TIMELINE}")
            return 0
        _require_timeline_match(timeline)
        verify_license()
        if args.check:
            total = timeline["duration_s"]
            print(f"Scene script, timeline, and music license match ({total:.0f}s).")
            return 0
        binary = require_app()
        font = find_font(os.environ.get("REVIEWABLE_DEMO_FONT"))
        if shutil.which("ffmpeg") is None:
            raise AppNotReady(
                "ffmpeg is not on PATH. No screenshots or video were written."
            )
        produce(binary, font, timeline)
    except (ScriptError, AppNotReady, FileNotFoundError) as err:
        print(err, file=sys.stderr)
        return 2
    return 0


def produce(binary: Path, font: Path, timeline: dict):
    paths.WORK.mkdir(parents=True, exist_ok=True)
    paths.OUTPUT.mkdir(parents=True, exist_ok=True)
    for cached in (paths.WORK / "xdg", paths.WORK / "cache"):
        if cached.exists():
            shutil.rmtree(cached)
    repo = prepare_example(paths.WORK / "repo")
    display, xvfb = ensure_display(paths.WORK)
    app = None
    grab = None
    try:
        app, window = launch(binary, repo, display, timeline, paths.WORK)
        raw = paths.OUTPUT / "raw.mp4"
        grab = subprocess.Popen(grab_command(display, timeline, raw))
        run_clock(display, timeline, app, paths.WORK / "reviewable.log", window)
        grab_code = grab.wait()
        if grab_code != 0:
            raise AppNotReady(
                f"Screen grab failed with exit {grab_code}. "
                "No screenshots or video were written."
            )
        final = paths.OUTPUT / "reviewable-demo.mp4"
        _run(ffmpeg_command(raw, paths.MUSIC, timeline, font, final))
        _extract_stills(final, timeline)
        print(f"Wrote {final}")
        print(f"Wrote stills in {paths.SCREENSHOTS}")
    finally:
        if grab is not None and grab.poll() is None:
            grab.kill()
        if app is not None:
            stop_app(app)
        if xvfb is not None and xvfb.poll() is None:
            xvfb.terminate()


def verify_license():
    if not paths.LICENSE.is_file():
        raise ScriptError("demo/music/LICENSE is missing")
    if not paths.MUSIC.is_file():
        raise ScriptError("demo/music/funkymenuloop.mp3 is missing")
    text = paths.LICENSE.read_text(encoding="utf-8")
    if "CC0 1.0" not in text:
        raise ScriptError("demo/music/LICENSE does not include the CC0 1.0 text")
    if "https://opengameart.org/content/funky-menu-loop" not in text:
        raise ScriptError("demo/music/LICENSE is missing the source URL")
    if "Attribution is not required" not in text:
        raise ScriptError("demo/music/LICENSE must state whether attribution is required")
    digest = hashlib.sha256(paths.MUSIC.read_bytes()).hexdigest()
    recorded = paths.SHA256_FILE.read_text(encoding="utf-8").split()[0]
    if digest != recorded or digest not in text:
        raise ScriptError("The music file does not match the SHA256 recorded next to it")


def _require_timeline_match(timeline: dict):
    if not paths.TIMELINE.is_file():
        raise ScriptError(
            "demo/timeline.json is missing. Run: uv run python -m reviewable_demo --write-timeline"
        )
    committed = load_timeline(paths.TIMELINE)
    if not timelines_match(committed, timeline):
        raise ScriptError(
            "demo/timeline.json does not match scenes.md. "
            "Run: uv run python -m reviewable_demo --write-timeline"
        )


def _extract_stills(video: Path, timeline: dict):
    staging = paths.OUTPUT / "stills"
    if staging.exists():
        shutil.rmtree(staging)
    staging.mkdir(parents=True)
    frames = stills(timeline)
    fps = int(timeline["fps"])
    parts: list[str] = []
    command = ["ffmpeg", "-y", "-i", str(video), "-filter_complex"]
    for index, (name, at) in enumerate(frames):
        frame = int(round(at * fps))
        parts.append(f"[0:v]select='eq(n\\,{frame})',setpts=PTS-STARTPTS[s{index}]")
        command.extend(["-map", f"[s{index}]", str(staging / name)])
    command[5:5] = [";".join(parts)]
    _run(command)
    paths.SCREENSHOTS.mkdir(parents=True, exist_ok=True)
    for name, _at in frames:
        shutil.copyfile(staging / name, paths.SCREENSHOTS / name)


def _run(command: list[str]):
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        tail = (result.stderr or "")[-2000:]
        raise AppNotReady(f"{command[0]} failed. No screenshots were published. {tail}")
