"""Parse scenes.md. The timeline fences are the machine half of the script."""

from dataclasses import dataclass
import re

from .keys import KEY_TO_XDOTOOL

_FENCE = re.compile(r"```timeline\n(.*?)```", re.DOTALL)
_SCENE = re.compile(r"^## Scene ([a-z0-9-]+)\s*$", re.MULTILINE)

_HEADER_KEYS = (
    "fps",
    "width",
    "height",
    "key_hold_s",
)
_SCENE_KEYS = ("id", "duration_s", "feature", "screenshot", "still_at", "caption")


class ScriptError(Exception):
    """The scene script cannot be turned into a timeline."""


@dataclass(frozen=True)
class Header:
    fps: int
    width: int
    height: int
    key_hold_s: float


@dataclass(frozen=True)
class Action:
    at: float
    kind: str
    x: int | None = None
    y: int | None = None
    x2: int | None = None
    y2: int | None = None
    key: str | None = None
    direction: str | None = None


@dataclass(frozen=True)
class Still:
    filename: str
    at: float


@dataclass(frozen=True)
class Scene:
    id: str
    duration_s: float
    feature: str
    screenshot: str
    still_at: float
    caption: str
    name: str
    card: bool
    intro: bool
    actions: tuple[Action, ...]
    extras: tuple[Still, ...]


@dataclass(frozen=True)
class Script:
    header: Header
    scenes: tuple[Scene, ...]


def parse_script(text: str) -> Script:
    headings = list(_SCENE.finditer(text))
    if not headings:
        raise ScriptError("scenes.md has no '## Scene' headings")
    preamble = text[: headings[0].start()]
    header = _parse_header(_single_fence(preamble, "the timeline header"))
    scenes: list[Scene] = []
    seen: set[str] = set()
    for index, heading in enumerate(headings):
        end = headings[index + 1].start() if index + 1 < len(headings) else len(text)
        scene_id = heading.group(1)
        body = text[heading.end() : end]
        scene = _parse_scene(scene_id, _single_fence(body, f"scene {scene_id}"))
        if scene.id in seen:
            raise ScriptError(f"Duplicate scene id {scene.id}")
        seen.add(scene.id)
        scenes.append(scene)
    return Script(header=header, scenes=tuple(scenes))


def load_script(path) -> Script:
    return parse_script(path.read_text(encoding="utf-8"))


def _single_fence(text: str, label: str) -> str:
    found = _FENCE.findall(text)
    if len(found) != 1:
        raise ScriptError(f"Expected one timeline fence in {label}, found {len(found)}")
    return found[0]


def _parse_header(block: str) -> Header:
    fields = _fields(block, set(_HEADER_KEYS))
    return Header(
        fps=_positive_int(fields["fps"], "fps"),
        width=_positive_int(fields["width"], "width"),
        height=_positive_int(fields["height"], "height"),
        key_hold_s=_positive(fields["key_hold_s"], "key_hold_s"),
    )


def _parse_scene(heading_id: str, block: str) -> Scene:
    known = set(_SCENE_KEYS) | {
        "card",
        "intro",
        "name",
        "click",
        "move",
        "right_click",
        "key",
        "scroll",
        "drag",
        "extra",
    }
    values: dict[str, str] = {}
    actions: list[Action] = []
    extras: list[Still] = []
    for key, value in _raw_lines(block):
        if key not in known:
            raise ScriptError(f"Unknown timeline field {key!r} in scene {heading_id}")
        if key in _SCENE_KEYS or key in {"card", "intro", "name"}:
            if key in values:
                raise ScriptError(f"Repeated field {key} in scene {heading_id}")
            values[key] = value
            continue
        if key == "extra":
            extras.append(_parse_extra(value, heading_id))
            continue
        actions.append(_parse_action(key, value, heading_id))
    missing = [key for key in _SCENE_KEYS if key not in values]
    if missing:
        raise ScriptError(f"Scene {heading_id} is missing {', '.join(missing)}")
    scene_id = values["id"]
    if scene_id != heading_id:
        raise ScriptError(f"Heading {heading_id} does not match id {scene_id}")
    duration = _positive(values["duration_s"], "duration_s")
    still_at = _offset(values["still_at"], duration, scene_id, "still_at")
    card = _parse_bool(values.get("card", "false"), scene_id)
    intro = _parse_bool(values.get("intro", "false"), scene_id)
    if card and intro:
        raise ScriptError(f"Scene {scene_id} cannot be both a card and an intro")
    name = values.get("name", "").strip()
    caption = values["caption"].strip()
    if not caption:
        raise ScriptError(f"Scene {scene_id} has an empty caption")
    screenshot = _png_name(values["screenshot"])
    for action in actions:
        _offset(str(action.at), duration, scene_id, action.kind)
    for extra in extras:
        _offset(str(extra.at), duration, scene_id, extra.filename)
    _require_time_order(actions, scene_id)
    return Scene(
        id=scene_id,
        duration_s=duration,
        feature=values["feature"].strip(),
        screenshot=screenshot,
        still_at=still_at,
        caption=caption,
        name=name,
        card=card,
        intro=intro,
        actions=tuple(actions),
        extras=tuple(extras),
    )


def _fields(block: str, expected: set[str]) -> dict[str, str]:
    found: dict[str, str] = {}
    for key, value in _raw_lines(block):
        if key in found:
            raise ScriptError(f"Repeated header field {key}")
        found[key] = value
    missing = sorted(expected - found.keys())
    extra = sorted(set(found) - expected)
    if missing or extra:
        raise ScriptError(
            f"Timeline header fields mismatch. Missing {missing}. Extra {extra}."
        )
    return found


def _raw_lines(block: str) -> list[tuple[str, str]]:
    rows: list[tuple[str, str]] = []
    for line in block.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        if ":" not in stripped:
            raise ScriptError(f"Timeline line has no colon: {stripped}")
        key, value = stripped.split(":", 1)
        rows.append((key.strip(), value.strip()))
    return rows


def _parse_action(kind: str, value: str, scene_id: str) -> Action:
    parts = value.split()
    if kind == "key":
        if len(parts) != 2:
            raise ScriptError(f"Scene {scene_id} key line needs a time and a key")
        token = parts[1]
        if token not in KEY_TO_XDOTOOL:
            raise ScriptError(f"Scene {scene_id} uses unknown key {token}")
        return Action(at=float(parts[0]), kind="key", key=token)
    if kind == "scroll":
        if len(parts) != 4 or parts[1] not in {"down", "up"}:
            raise ScriptError(
                f"Scene {scene_id} scroll line needs a time, down or up, x, and y"
            )
        return Action(
            at=float(parts[0]),
            kind="scroll",
            direction=parts[1],
            x=int(parts[2]),
            y=int(parts[3]),
        )
    if kind == "drag":
        if len(parts) != 5:
            raise ScriptError(
                f"Scene {scene_id} drag line needs a time, x, y, x2, and y2"
            )
        return Action(
            at=float(parts[0]),
            kind="drag",
            x=int(parts[1]),
            y=int(parts[2]),
            x2=int(parts[3]),
            y2=int(parts[4]),
        )
    if len(parts) != 3:
        raise ScriptError(f"Scene {scene_id} {kind} line needs a time, x, and y")
    return Action(at=float(parts[0]), kind=kind, x=int(parts[1]), y=int(parts[2]))


def _parse_extra(value: str, scene_id: str) -> Still:
    parts = value.split()
    if len(parts) != 2:
        raise ScriptError(f"Scene {scene_id} extra line needs a filename and a time")
    return Still(filename=_png_name(parts[0]), at=float(parts[1]))


def _png_name(value: str) -> str:
    if "/" in value or "\\" in value or not value.endswith(".png") or value == ".png":
        raise ScriptError(f"Screenshot name must be a single .png file, got {value!r}")
    return value


def _parse_bool(value: str, scene_id: str) -> bool:
    if value == "true":
        return True
    if value == "false":
        return False
    raise ScriptError(f"Scene {scene_id} card must be true or false")


def _positive_int(value: str, label: str) -> int:
    number = int(value)
    if number <= 0:
        raise ScriptError(f"{label} must be positive")
    return number


def _positive(value: str, label: str) -> float:
    number = float(value)
    if number <= 0:
        raise ScriptError(f"{label} must be positive")
    return number


def _offset(value: str, duration: float, scene_id: str, label: str) -> float:
    number = float(value)
    if number < 0 or number >= duration:
        raise ScriptError(
            f"Scene {scene_id} {label} at {number} is outside 0..{duration}"
        )
    return number


def _require_time_order(actions: list[Action], scene_id: str):
    previous = -1.0
    for action in actions:
        if action.at < previous:
            raise ScriptError(f"Scene {scene_id} actions go backwards at {action.at}")
        previous = action.at
