"""Regenerate the Reviewable demo video and one still per scene."""

from pathlib import Path
import argparse
import os
import shutil
import subprocess
import sys
import time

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
        help="Check the scene script and timeline, then exit.",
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
        assert_no_music()
        if args.check:
            total = timeline["duration_s"]
            print(f"Scene script and timeline match ({total:.1f}s). The video is silent.")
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
        progress = paths.WORK / "grab.progress"
        progress.unlink(missing_ok=True)
        grab = _open_grab(display, timeline, raw, progress)
        trim_s = _lead_in_s(progress, int(timeline["fps"]), grab)
        run_clock(display, timeline, app, paths.WORK / "reviewable.log", window)
        _capture_readme_hero(display, window)
        grab_code = grab.wait()
        if grab_code != 0:
            raise AppNotReady(
                f"Screen grab failed with exit {grab_code}. "
                "No screenshots or video were written."
            )
        final = paths.OUTPUT / "reviewable-demo.mp4"
        _run(ffmpeg_command(raw, timeline, font, final, trim_s))
        _extract_stills(final, timeline)
        print(f"Wrote {final}")
        print(f"Wrote stills in {paths.SCREENSHOTS}")
    finally:
        if grab is not None and grab.poll() is None:
            grab.kill()
        if grab is not None:
            handle = getattr(grab, "_log_handle", None)
            if handle is not None:
                handle.close()
        if app is not None:
            stop_app(app)
        if xvfb is not None and xvfb.poll() is None:
            xvfb.terminate()


_AUDIO_SUFFIXES = {".mp3", ".wav", ".ogg", ".flac", ".m4a", ".aac"}
_SKIP_DIRS = {"work", "output", ".venv", "__pycache__", ".pytest_cache"}


def assert_no_music():
    """The kit ships no soundtrack. Music is added later, outside this repo."""
    found = [
        str(path.relative_to(paths.ROOT))
        for path in paths.ROOT.rglob("*")
        if path.is_file()
        and path.suffix.lower() in _AUDIO_SUFFIXES
        and _SKIP_DIRS.isdisjoint(path.relative_to(paths.ROOT).parts)
    ]
    if found:
        raise ScriptError(f"Demo music files must not be shipped: {', '.join(found)}")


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


GRAB_SLACK_S = 3.0
LEAD_IN_TIMEOUT_S = 8.0


def _open_grab(display: str, timeline: dict, raw: Path, progress: Path) -> subprocess.Popen[bytes]:
    command = grab_command(display, timeline, raw)
    index = command.index("-t")
    command[index + 1] = f"{float(command[index + 1]) + GRAB_SLACK_S:.3f}"
    command[2:2] = [
        "-stats_period",
        "0.05",
        "-progress",
        str(progress),
        "-nostats",
        "-probesize",
        "32",
        "-analyzeduration",
        "0",
    ]
    log = (paths.WORK / "grab.log").open("wb")
    grab = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=log)
    grab._log_handle = log  # type: ignore[attr-defined]
    return grab


def _lead_in_s(progress: Path, fps: int, grab: subprocess.Popen[bytes]) -> float:
    """Seconds of grab that happened before the action clock starts."""
    deadline = time.monotonic() + LEAD_IN_TIMEOUT_S
    while time.monotonic() < deadline:
        if grab.poll() is not None:
            raise AppNotReady(
                "Screen grab exited before the first frame. "
                "No screenshots or video were written."
            )
        frame = _latest_frame(progress)
        if frame >= 1:
            if frame / fps > GRAB_SLACK_S - 0.5:
                raise AppNotReady(
                    "The screen grab took too long to start. "
                    "No screenshots or video were written."
                )
            return frame / fps
        time.sleep(0.02)
    raise AppNotReady(
        "Screen grab produced no frames. No screenshots or video were written."
    )


def _latest_frame(progress: Path) -> int:
    if not progress.is_file():
        return 0
    latest = 0
    for line in progress.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.startswith("frame="):
            continue
        value = line.split("=", 1)[1].strip()
        if value.isdigit():
            latest = max(latest, int(value))
    return latest


def _capture_readme_hero(display: str, window: str):
    """Grab the README frame after the timeline.

    The nav map fades before the colors are pinned, so no timestamp in the
    video holds the diagram, the pinned colors, and the nav map together.
    The zen scene leaves fullscreen before it ends, so the window is already
    back. Home, while Zen is still on, returns to the top of the file and
    opens the map again. Explain stays where call path left it.
    """
    env = {**os.environ, "DISPLAY": display}
    subprocess.run(["xdotool", "mousemove", "80", "500"], env=env, check=True)
    subprocess.run(["xdotool", "windowfocus", window], env=env, check=True)
    time.sleep(0.25)
    subprocess.run(
        ["xdotool", "key", "--clearmodifiers", "--delay", "50", "Home"],
        env=env,
        check=True,
    )
    time.sleep(0.8)
    dest = paths.ROOT.parent / "docs" / "readme-hero.png"
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-f",
            "x11grab",
            "-video_size",
            "1920x1080",
            "-i",
            display,
            "-frames:v",
            "1",
            str(dest),
        ],
        check=True,
    )
    print(f"Wrote {dest}")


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
