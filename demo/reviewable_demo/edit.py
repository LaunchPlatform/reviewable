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


def build_filter(timeline: dict, font: Path, text_dir: Path) -> str:
    text_dir.mkdir(parents=True, exist_ok=True)
    font_path = _filter_path(font)
    parts = [f"scale={timeline['width']}:{timeline['height']}", f"fps={timeline['fps']}"]
    hold = float(timeline["key_hold_s"])
    for scene in timeline["scenes"]:
        start = float(scene["start_s"])
        end = start + float(scene["duration_s"])
        caption_file = _write_text(text_dir, f"{scene['id']}-caption.txt", scene["caption"])
        if scene["card"]:
            parts.append(
                "drawbox=x=0:y=0:w=iw:h=ih:color=0x12151c:t=fill:"
                f"enable='{_between(start, end)}'"
            )
            parts.append(
                "drawtext="
                f"fontfile='{font_path}':textfile='{caption_file}':"
                "fontsize=48:fontcolor=white:x=(w-text_w)/2:y=(h-text_h)/2:"
                f"enable='{_between(start, end)}'"
            )
            continue
        parts.append(
            "drawtext="
            f"fontfile='{font_path}':textfile='{caption_file}':"
            "fontsize=30:fontcolor=white:box=1:boxcolor=black@0.72:boxborderw=16:"
            f"x=36:y=24:enable='{_between(start, end)}'"
        )
        key_index = 0
        for action in scene["actions"]:
            if action["kind"] != "key":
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
                f"x=36:y=96:enable='{_between(key_at, key_end)}'"
            )
    video = "[0:v]" + ",".join(parts) + "[v]"
    offset = float(timeline["music_offset_s"])
    duration = float(timeline["duration_s"])
    volume = float(timeline["music_volume"])
    audio = (
        f"[1:a]atrim=start={offset:.3f}:end={offset + duration:.3f},"
        "asetpts=PTS-STARTPTS,"
        f"volume={volume:.3f},"
        "aformat=channel_layouts=stereo[a]"
    )
    return video + ";" + audio


def ffmpeg_command(
    raw: Path,
    music: Path,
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
        "-stream_loop",
        "-1",
        "-i",
        str(music),
        "-filter_complex",
        graph,
        "-map",
        "[v]",
        "-map",
        "[a]",
        "-r",
        str(timeline["fps"]),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "160k",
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


def _between(start: float, end: float) -> str:
    return f"between(t\\,{start:.3f}\\,{end:.3f})"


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
