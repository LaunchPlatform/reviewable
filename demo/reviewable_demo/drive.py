"""Launch Reviewable and replay the timeline on a fixed display."""

from pathlib import Path
import os
import shutil
import subprocess
import time

from .keys import xdotool_key
from .script import Action

KEY_DELAY_MS = "50"
WINDOW_WAIT_S = 90
SOCKET_WAIT_S = 5.0
# Sidebar, away from code tokens and toolbar tooltips. A tooltip is a popup,
# and an open popup swallows Zen and history keys.
POINTER_PARK = ("80", "500")


class AppNotReady(Exception):
    """The desktop app cannot be driven. No screenshots or video were written."""


def require_app() -> Path:
    raw = os.environ.get("REVIEWABLE_BIN") or os.environ.get("REVIEWABLE_APP")
    if not raw:
        raise AppNotReady(
            "REVIEWABLE_BIN is unset. Reviewable is a desktop app and has no URL. "
            "Set REVIEWABLE_BIN to the reviewable executable. "
            "No screenshots or video were written."
        )
    if raw.startswith("http://") or raw.startswith("https://"):
        raise AppNotReady(
            "REVIEWABLE_BIN is a URL. Reviewable has no web app. "
            "Set REVIEWABLE_BIN to the reviewable executable on disk. "
            "No screenshots or video were written."
        )
    path = Path(raw)
    if not path.is_file() or not os.access(path, os.X_OK):
        raise AppNotReady(
            f"REVIEWABLE_BIN is not an executable file: {path}. "
            "No screenshots or video were written."
        )
    return path


def action_commands(action: Action, window: str | None = None) -> list[list[str]]:
    if action.kind == "key":
        if action.key is None:
            raise AppNotReady("A key action is missing its key token")
        command = [
            "xdotool",
            "key",
            "--clearmodifiers",
            "--delay",
            KEY_DELAY_MS,
            xdotool_key(action.key),
        ]
        if window is None:
            return [command]
        return [
            ["xdotool", "mousemove", *POINTER_PARK],
            ["xdotool", "windowfocus", window],
            command,
        ]
    if action.x is None or action.y is None:
        raise AppNotReady(f"A {action.kind} action is missing coordinates")
    move = ["xdotool", "mousemove", str(action.x), str(action.y)]
    if action.kind == "move":
        return [move]
    if action.kind == "drag":
        if action.x2 is None or action.y2 is None:
            raise AppNotReady("A drag action is missing its end point")
        commands = [
            ["xdotool", "mousemove", "--sync", str(action.x), str(action.y)],
            ["sleep", "0.25"],
            ["xdotool", "mousedown", "1"],
            ["sleep", "0.05"],
        ]
        steps = 16
        for step in range(1, steps + 1):
            x = action.x + round((action.x2 - action.x) * step / steps)
            y = action.y + round((action.y2 - action.y) * step / steps)
            commands.append(["xdotool", "mousemove", "--sync", str(x), str(y)])
            commands.append(["sleep", "0.04"])
        commands.append(["xdotool", "mouseup", "1"])
        return commands
    if action.kind == "scroll":
        if action.direction == "down":
            button = "5"
        elif action.direction == "up":
            button = "4"
        else:
            raise AppNotReady(f"A scroll action has no direction: {action.direction}")
        return [move, ["xdotool", "click", "--clearmodifiers", button]]
    button = "3" if action.kind == "right_click" else "1"
    return [move, ["xdotool", "click", "--clearmodifiers", button]]


def ensure_display(work: Path) -> tuple[str, subprocess.Popen[bytes] | None]:
    current = os.environ.get("DISPLAY")
    if current:
        return current, None
    xvfb = shutil.which("Xvfb")
    if xvfb is None:
        raise AppNotReady(
            "DISPLAY is unset and Xvfb is not on PATH. "
            "Start a display or install Xvfb. No screenshots or video were written."
        )
    display = ":99"
    socket = Path("/tmp/.X11-unix") / "X99"
    if socket.exists():
        return display, None
    log = work / "xvfb.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    handle = log.open("wb")
    proc = subprocess.Popen(
        [xvfb, display, "-screen", "0", "1920x1080x24"],
        stdout=handle,
        stderr=subprocess.STDOUT,
    )
    proc._log_handle = handle  # type: ignore[attr-defined]
    deadline = time.monotonic() + SOCKET_WAIT_S
    while time.monotonic() < deadline:
        if socket.exists():
            return display, proc
        if proc.poll() is not None:
            raise AppNotReady(f"Xvfb exited before the display was ready. See {log}")
        time.sleep(0.05)
    proc.terminate()
    raise AppNotReady(f"Xvfb did not create {socket}. See {log}")


def launch(
    binary: Path,
    repo: Path,
    display: str,
    timeline: dict,
    work: Path,
) -> tuple[subprocess.Popen[bytes], str]:
    """Start Reviewable on `repo` and return once its window is on screen."""
    if shutil.which("xdotool") is None:
        raise AppNotReady(
            "xdotool is not on PATH. It presses the keys from the timeline. "
            "No screenshots or video were written."
        )
    log_path = work / "reviewable.log"
    env = os.environ.copy()
    env["DISPLAY"] = display
    env["REVIEWABLE_VIEWPORT"] = f"{timeline['width']}x{timeline['height']}"
    env["XDG_DATA_HOME"] = str(work / "xdg")
    env["XDG_CACHE_HOME"] = str(work / "cache")
    env.pop("WAYLAND_DISPLAY", None)
    log = log_path.open("wb")
    app = subprocess.Popen(
        [str(binary), str(repo)],
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
    )
    app._log_handle = log  # type: ignore[attr-defined]
    try:
        window = _wait_for_window(display, app, log_path)
    except Exception:
        stop_app(app)
        raise
    return app, window


def stop_app(app: subprocess.Popen[bytes]):
    if app.poll() is None:
        app.terminate()
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.kill()
    handle = getattr(app, "_log_handle", None)
    if handle is not None:
        handle.close()


def _wait_for_window(display: str, app: subprocess.Popen[bytes], log_path: Path) -> str:
    env = {**os.environ, "DISPLAY": display}
    try:
        found = subprocess.run(
            [
                "xdotool",
                "search",
                "--sync",
                "--onlyvisible",
                "--name",
                "Reviewable",
            ],
            env=env,
            check=True,
            timeout=WINDOW_WAIT_S,
            capture_output=True,
        )
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as err:
        tail = _tail(log_path)
        raise AppNotReady(
            "The Reviewable window did not appear. "
            f"No screenshots or video were written. Log tail: {tail}"
        ) from err
    if app.poll() is not None:
        raise AppNotReady(
            f"Reviewable exited before the timeline started. Log tail: {_tail(log_path)}"
        )
    ids = found.stdout.decode().split()
    if not ids:
        raise AppNotReady(
            "xdotool found no Reviewable window id. No screenshots or video were written."
        )
    window = ids[-1]
    subprocess.run(
        ["xdotool", "windowraise", window, "windowmove", window, "0", "0"],
        env=env,
        check=False,
        capture_output=True,
    )
    _dismiss_trust_banner(env)
    return window


def _dismiss_trust_banner(env: dict[str, str]):
    """Choose Syntax only before the recording starts.

    The trust banner is setup, not a scene. The intro should open on the diff.
    """
    subprocess.run(["xdotool", "mousemove", "1101", "55"], env=env, check=True)
    subprocess.run(["xdotool", "click", "--clearmodifiers", "1"], env=env, check=True)
    time.sleep(0.8)


def run_clock(
    display: str,
    timeline: dict,
    app: subprocess.Popen[bytes],
    log_path: Path,
    window: str,
):
    _run_clock(display, timeline, app, log_path, window)


def _run_clock(
    display: str,
    timeline: dict,
    app: subprocess.Popen[bytes],
    log_path: Path,
    window: str,
):
    env = {**os.environ, "DISPLAY": display}
    actions = [
        (float(action["at_s"]), action)
        for scene in timeline["scenes"]
        for action in scene["actions"]
    ]
    start = time.monotonic()
    for at, action in actions:
        _sleep_until(start, at)
        if app.poll() is not None:
            raise AppNotReady(
                f"Reviewable exited during the timeline. Log tail: {_tail(log_path)}"
            )
        for command in action_commands(_action_from_row(action), window):
            subprocess.run(command, env=env, check=True, capture_output=True)
    _sleep_until(start, float(timeline["duration_s"]))


def _action_from_row(row: dict) -> Action:
    if row["kind"] == "key":
        return Action(at=float(row["at_s"]), kind="key", key=row["key"])
    return Action(
        at=float(row["at_s"]),
        kind=row["kind"],
        x=int(row["x"]),
        y=int(row["y"]),
        x2=None if row.get("x2") is None else int(row["x2"]),
        y2=None if row.get("y2") is None else int(row["y2"]),
        direction=row.get("direction"),
    )


def _sleep_until(start: float, at: float):
    remain = at - (time.monotonic() - start)
    if remain > 0:
        time.sleep(remain)


def _tail(path: Path) -> str:
    if not path.is_file():
        return ""
    data = path.read_bytes()[-2000:]
    return data.decode("utf-8", errors="replace").strip()
