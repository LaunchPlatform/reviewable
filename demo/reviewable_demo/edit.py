"""ffmpeg filter graph generated only from the timeline."""

from pathlib import Path


def find_font(override: str | None) -> Path:
    if override:
        path = Path(override)
        if not path.is_file():
            raise FileNotFoundError(f"REVIEWABLE_DEMO_FONT is not a file: {path}")
        return path
    candidates = (
        Path("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
        Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise FileNotFoundError(
        "No overlay font found. Set REVIEWABLE_DEMO_FONT to a .ttf file."
    )


RIPPLE_S = 0.6
RIPPLE_SIZE = 160


def build_filter(timeline: dict, font: Path, text_dir: Path) -> str:
    text_dir.mkdir(parents=True, exist_ok=True)
    font_path = _filter_path(font)
    parts = [f"scale={timeline['width']}:{timeline['height']}", f"fps={timeline['fps']}"]
    hold = float(timeline["key_hold_s"])
    clicks: list[tuple[float, int, int]] = []
    for scene in timeline["scenes"]:
        start = float(scene["start_s"])
        end = start + float(scene["duration_s"])
        title_font = _filter_path(_bold_font(font))
        if scene.get("intro"):
            _write_intro_text(text_dir, scene)
            continue
        _append_scene_title(parts, text_dir, scene, title_font, start, end)
        key_index = 0
        for action in scene["actions"]:
            kind = action["kind"]
            if kind in {"click", "right_click"}:
                clicks.append((float(action["at_s"]), int(action["x"]), int(action["y"])))
            if kind != "key":
                continue
            key_file = _write_text(
                text_dir,
                f"{scene['id']}-key-{key_index}.txt",
                action["key"],
            )
            key_index += 1
            key_at = float(action["at_s"])
            key_end = min(key_at + hold, end)
            parts.append(
                "drawtext="
                f"fontfile='{font_path}':textfile='{key_file}':"
                "fontsize=36:fontcolor=white:box=1:boxcolor=black@0.8:boxborderw=18:"
                f"x=36:y=140:enable='{_between(key_at, key_end)}'"
            )
    graph = ["[0:v]" + ",".join(parts) + "[base]"]
    label = "base"
    intro = next((scene for scene in timeline["scenes"] if scene.get("intro")), None)
    if intro is not None:
        graph.append(_intro_source(intro, font, text_dir, timeline))
        graph.append(f"[{label}][intro]overlay=format=auto:eof_action=pass:shortest=0[titled]")
        label = "titled"
    half = RIPPLE_SIZE // 2
    duration = float(timeline["duration_s"])
    fps = int(timeline["fps"])
    for index, (at, x, y) in enumerate(clicks):
        ripple = f"rip{index}"
        out = "v" if index == len(clicks) - 1 else f"step{index}"
        graph.append(_ripple_source(ripple, at, fps, duration))
        graph.append(
            f"[{label}][{ripple}]overlay="
            f"x={x - half}:y={y - half}:format=auto:eof_action=pass:shortest=0[{out}]"
        )
        label = out
    if not clicks:
        if label == "base":
            graph[0] = graph[0].replace("[base]", "[v]")
        else:
            graph[-1] = graph[-1].replace(f"[{label}]", "[v]")
    return ";".join(graph)


def ffmpeg_command(
    raw: Path,
    timeline: dict,
    font: Path,
    out: Path,
    trim_s: float = 0.0,
) -> list[str]:
    graph = build_filter(timeline, font, out.parent / "overlay-text")
    command = ["ffmpeg", "-y"]
    if trim_s > 0:
        command.extend(["-ss", f"{trim_s:.3f}"])
    command.extend([
        "-i",
        str(raw),
        "-filter_complex",
        graph,
        "-map",
        "[v]",
        "-an",
        "-r",
        str(timeline["fps"]),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-t",
        f"{float(timeline['duration_s']):.3f}",
        "-movflags",
        "+faststart",
        str(out),
    ])
    return command


def grab_command(display: str, timeline: dict, raw: Path) -> list[str]:
    return [
        "ffmpeg",
        "-y",
        "-f",
        "x11grab",
        "-video_size",
        f"{timeline['width']}x{timeline['height']}",
        "-framerate",
        str(timeline["fps"]),
        "-draw_mouse",
        "1",
        "-i",
        display,
        "-t",
        f"{float(timeline['duration_s']):.3f}",
        "-an",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-tune",
        "zerolatency",
        str(raw),
    ]


def _ripple_source(label: str, at: float, fps: int, duration: float) -> str:
    """A ring that grows from the click for RIPPLE_S, then disappears."""
    half = RIPPLE_SIZE // 2
    end = at + RIPPLE_S
    distance = f"sqrt((X-{half})*(X-{half})+(Y-{half})*(Y-{half}))"
    radius = f"(8+(T-{at:.3f})*150)"
    alpha = (
        f"if(gt(T\\,{at:.3f})*lt(T\\,{end:.3f})*lt(abs({distance}-{radius})\\,5)\\,"
        f"230*(1-(T-{at:.3f})/{RIPPLE_S})\\,0)"
    )
    return (
        f"color=c=black:s={RIPPLE_SIZE}x{RIPPLE_SIZE}:r={fps}:d={duration:.3f},"
        f"format=rgba,geq=r=170:g=225:b=255:a='{alpha}'[{label}]"
    )


def _bold_font(font: Path) -> Path:
    bold = font.with_name("NotoSans-Bold.ttf")
    if bold.is_file():
        return bold
    return font


def _write_intro_text(text_dir: Path, scene: dict):
    lines = _caption_lines(scene["caption"])
    _write_text(text_dir, f"{scene['id']}-headline.txt", lines[0])
    if len(lines) > 1:
        _write_text(text_dir, f"{scene['id']}-sub.txt", "\n".join(lines[1:]))


def _intro_source(scene: dict, font: Path, text_dir: Path, timeline: dict) -> str:
    """Dim and title that are on from the first frame, then fade out."""
    start = float(scene["start_s"])
    end = start + float(scene["duration_s"])
    fade_out = 0.5
    title_font = _filter_path(_bold_font(font))
    lines = _caption_lines(scene["caption"])
    headline = _filter_path(text_dir / f"{scene['id']}-headline.txt")
    filters = [
        (
            f"color=c=black:s={timeline['width']}x{timeline['height']}:"
            f"r={int(timeline['fps'])}:d={float(timeline['duration_s']):.3f}"
        ),
        "format=rgba",
        "colorchannelmixer=aa=0.5",
        (
            "drawtext="
            f"fontfile='{title_font}':textfile='{headline}':"
            "fontsize=132:fontcolor=white:"
            "x=(w-text_w)/2:y=(h/2)-150"
        ),
    ]
    if len(lines) > 1:
        sub = _filter_path(text_dir / f"{scene['id']}-sub.txt")
        filters.append(
            "drawtext="
            f"fontfile='{title_font}':textfile='{sub}':"
            "fontsize=36:fontcolor=white:line_spacing=10:"
            "x=(w-text_w)/2:y=(h/2)+12"
        )
    # No fade-in. A player shows frame 0 before play, and a fade-in leaves
    # that frame without the title.
    filters.append(f"fade=t=out:st={max(start, end - fade_out):.3f}:d={fade_out}:alpha=1")
    return ",".join(filters) + "[intro]"


def _append_scene_title(
    parts: list[str],
    text_dir: Path,
    scene: dict,
    title_font: str,
    start: float,
    end: float,
):
    """Feature name is large. The marketing line under it is smaller."""
    caption_file = _write_text(
        text_dir,
        f"{scene['id']}-caption.txt",
        "\n".join(_caption_lines(scene["caption"])),
    )
    name = str(scene.get("name") or "").strip()
    if scene["card"]:
        parts.append(
            "drawbox=x=0:y=0:w=iw:h=ih:color=0x12151c:t=fill:"
            f"enable='{_between(start, end)}'"
        )
        if name:
            name_file = _write_text(text_dir, f"{scene['id']}-name.txt", name)
            parts.append(
                "drawtext="
                f"fontfile='{title_font}':textfile='{name_file}':"
                "fontsize=60:fontcolor=white:"
                "x=(w-text_w)/2:y=(h/2)-78:"
                f"enable='{_between(start, end)}'"
            )
            parts.append(
                "drawtext="
                f"fontfile='{title_font}':textfile='{caption_file}':"
                "fontsize=32:fontcolor=white:"
                "x=(w-text_w)/2:y=(h/2)+16:"
                f"enable='{_between(start, end)}'"
            )
            return
        parts.append(
            "drawtext="
            f"fontfile='{title_font}':textfile='{caption_file}':"
            "fontsize=48:fontcolor=white:line_spacing=16:"
            "x=(w-text_w)/2:y=(h-text_h)/2:"
            f"enable='{_between(start, end)}'"
        )
        return
    if name:
        name_file = _write_text(text_dir, f"{scene['id']}-name.txt", name)
        parts.append(
            "drawtext="
            f"fontfile='{title_font}':textfile='{name_file}':"
            "fontsize=44:fontcolor=white:box=1:boxcolor=0x12151c@0.94:boxborderw=12:"
            f"x=(w-text_w)/2:y=14:enable='{_between(start, end)}'"
        )
        parts.append(
            "drawtext="
            f"fontfile='{title_font}':textfile='{caption_file}':"
            "fontsize=26:fontcolor=white:box=1:boxcolor=0x12151c@0.94:boxborderw=10:"
            f"x=(w-text_w)/2:y=78:enable='{_between(start, end)}'"
        )
        return
    parts.append(
        "drawtext="
        f"fontfile='{title_font}':textfile='{caption_file}':"
        "fontsize=40:fontcolor=white:box=1:boxcolor=0x12151c@0.94:boxborderw=14:"
        f"x=(w-text_w)/2:y=16:enable='{_between(start, end)}'"
    )


def _caption_lines(caption: str) -> list[str]:
    return [line.strip() for line in caption.replace("\\n", "\n").split("\n") if line.strip()]


def _between(start: float, end: float) -> str:
    # End one millisecond early so the next scene's title does not share a frame.
    return f"between(t\\,{start:.3f}\\,{end - 0.001:.3f})"


def _write_text(directory: Path, name: str, text: str) -> str:
    path = directory / name
    path.write_text(text, encoding="utf-8")
    return _filter_path(path)


def _filter_path(path: Path) -> str:
    return (
        str(path)
        .replace("\\", "\\\\")
        .replace(":", "\\:")
        .replace("'", r"\'")
        .replace(",", r"\,")
    )
