from pathlib import Path
import re

import pytest

from reviewable_demo.edit import build_filter
from reviewable_demo.paths import SCENES
from reviewable_demo.script import ScriptError
from reviewable_demo.script import load_script
from reviewable_demo.script import parse_script
from reviewable_demo.timeline import HARD_CAP_S
from reviewable_demo.timeline import TARGET_MAX_S
from reviewable_demo.timeline import TARGET_MIN_S
from reviewable_demo.timeline import build_timeline
from reviewable_demo.timeline import duration_s
from reviewable_demo.timeline import stills

ROOT = Path(__file__).resolve().parents[1]


def test_committed_script_stays_inside_the_target_and_under_the_cap():
    script = load_script(SCENES)
    total = duration_s(script)
    assert TARGET_MIN_S <= total <= TARGET_MAX_S
    assert total <= HARD_CAP_S
    assert total == 59.6


def test_timeline_file_matches_the_scene_script():
    script = load_script(SCENES)
    timeline = build_timeline(script)
    committed = (ROOT / "timeline.json").read_text(encoding="utf-8")
    from reviewable_demo.timeline import dump_timeline

    assert dump_timeline(timeline) == committed


def test_every_scene_has_a_still_and_the_coming_soon_card_is_included():
    timeline = build_timeline(load_script(SCENES))
    frames = dict(stills(timeline))
    assert set(frames) >= {
        "00-intro.png",
        "02-call-path.png",
        "03-call-sites.png",
        "04-zen-nav.png",
        "04-zen-fullscreen.png",
        "05-jump-history.png",
        "05-history-menu.png",
        "06-variable-hover.png",
        "06-references.png",
        "06-references-list.png",
        "07-color-labels.png",
        "07-keep-highlight-menu.png",
        "08-coming-soon.png",
        "09-minimap.png",
    }
    coming = next(scene for scene in timeline["scenes"] if scene["id"] == "coming-soon")
    assert coming["card"] is True
    assert frames["08-coming-soon.png"] == coming["still_at_s"]


def test_overlay_preserves_caption_breaks_and_emphasizes_titles(tmp_path):
    timeline = build_timeline(load_script(SCENES))
    coming = next(scene for scene in timeline["scenes"] if scene["id"] == "coming-soon")
    coming["caption"] = r"First line\nSecond line"
    graph = build_filter(timeline, Path("font.ttf"), tmp_path)
    caption = (tmp_path / "coming-soon-caption.txt").read_text(encoding="utf-8")
    assert caption == "First line\nSecond line"

    sizes = {
        Path(filename).name: int(size)
        for filename, size in re.findall(r"textfile='([^']+)':fontsize=(\d+)", graph)
    }
    assert sizes["intro-headline.txt"] > sizes["intro-sub.txt"]
    assert sizes["zen-nav-name.txt"] > sizes["zen-nav-caption.txt"]


def test_zen_keys_are_the_overlay_inputs(tmp_path):
    timeline = build_timeline(load_script(SCENES))
    zen = next(scene for scene in timeline["scenes"] if scene["id"] == "zen-nav")
    keys = [action["key"] for action in zen["actions"]]
    assert keys == ["Alt+Z", "J", "K", "L"]
    full = next(scene for scene in timeline["scenes"] if scene["id"] == "zen-fullscreen")
    full_keys = [action["key"] for action in full["actions"]]
    assert full_keys == ["F", "Tab", "Shift+Tab", "F"]
    font = Path("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf")
    graph = build_filter(timeline, font, tmp_path)
    for scene_id, scene_keys in (("zen-nav", keys), ("zen-fullscreen", full_keys)):
        for index, key in enumerate(scene_keys):
            assert (tmp_path / f"{scene_id}-key-{index}.txt").read_text(encoding="utf-8") == key
            assert f"{scene_id}-key-{index}.txt" in graph
    coming = next(scene for scene in timeline["scenes"] if scene["id"] == "coming-soon")
    assert (tmp_path / "coming-soon-caption.txt").read_text(encoding="utf-8") == coming["caption"]
    intro = next(scene for scene in timeline["scenes"] if scene["id"] == "intro")
    assert intro["intro"] is True
    assert "Reviewable" in (tmp_path / "intro-headline.txt").read_text(encoding="utf-8")
    assert "fade=t=out" in graph
    assert r"between(t\," in graph
    assert "atrim=" not in graph
    assert "[a]" not in graph
    clicks = [
        action
        for scene in timeline["scenes"]
        for action in scene["actions"]
        if action["kind"] in {"click", "right_click"}
    ]
    assert clicks
    assert graph.count("overlay=") == len(clicks) + 1
    assert "geq=" in graph


def test_unknown_key_and_escaped_screenshot_name_are_rejected():
    text = (ROOT / "scenes.md").read_text(encoding="utf-8")
    with pytest.raises(ScriptError):
        parse_script(text.replace("key: 0.3 Alt+Z", "key: 0.3 Alt+Q"))
    with pytest.raises(ScriptError):
        parse_script(text.replace("02-call-path.png", "../02-call-path.png", 1))
