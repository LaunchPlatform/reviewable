"""Build the machine timeline from the scene script and compare it to the committed file."""

import json

from .script import Script
from .script import ScriptError

HARD_CAP_S = 60.0
TARGET_MIN_S = 18.0
TARGET_MAX_S = 60.0


def duration_s(script: Script) -> float:
    return sum(scene.duration_s for scene in script.scenes)


def check_duration(script: Script) -> float:
    total = duration_s(script)
    if total > HARD_CAP_S:
        raise ScriptError(f"Demo is {total:.1f}s. The hard cap is {HARD_CAP_S:.0f}s.")
    return total


def build_timeline(script: Script) -> dict:
    check_duration(script)
    cursor = 0.0
    scenes = []
    for scene in script.scenes:
        start = cursor
        scenes.append(
            {
                "actions": [_action(start, action) for action in scene.actions],
                "caption": scene.caption,
                "card": scene.card,
                "name": scene.name,
                "intro": scene.intro,
                "duration_s": scene.duration_s,
                "extras": [
                    {"at_s": start + extra.at, "filename": extra.filename}
                    for extra in scene.extras
                ],
                "feature": scene.feature,
                "id": scene.id,
                "screenshot": scene.screenshot,
                "start_s": start,
                "still_at_s": start + scene.still_at,
            }
        )
        cursor += scene.duration_s
    header = script.header
    return {
        "duration_s": cursor,
        "fps": header.fps,
        "height": header.height,
        "key_hold_s": header.key_hold_s,
        "scenes": scenes,
        "source": "scenes.md",
        "width": header.width,
    }


def dump_timeline(timeline: dict) -> str:
    return json.dumps(timeline, indent=2, sort_keys=True) + "\n"


def load_timeline(path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def timelines_match(left: dict, right: dict) -> bool:
    return dump_timeline(left) == dump_timeline(right)


def stills(timeline: dict) -> list[tuple[str, float]]:
    """Stable screenshot names and the absolute time of each frame."""
    frames: list[tuple[str, float]] = []
    for scene in timeline["scenes"]:
        frames.append((scene["screenshot"], scene["still_at_s"]))
        for extra in scene["extras"]:
            frames.append((extra["filename"], extra["at_s"]))
    names = [name for name, _time in frames]
    if len(names) != len(set(names)):
        raise ScriptError(f"Screenshot filenames collide: {names}")
    return frames


def _action(start: float, action) -> dict:
    row = {"at_s": start + action.at, "kind": action.kind}
    if action.kind == "key":
        row["key"] = action.key
    else:
        row["x"] = action.x
        row["y"] = action.y
    if action.kind == "scroll":
        row["direction"] = action.direction
    if action.kind == "drag":
        row["x2"] = action.x2
        row["y2"] = action.y2
    return row
