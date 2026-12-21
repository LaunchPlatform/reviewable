import pytest

from reviewable_demo import paths
from reviewable_demo.paths import EXAMPLE_REVIEW
from reviewable_demo.produce import assert_no_music
from reviewable_demo.script import ScriptError


def test_the_demo_ships_no_music_file():
    assert_no_music()


def test_music_check_distinguishes_shipped_files_from_generated_audio(tmp_path, monkeypatch):
    monkeypatch.setattr(paths, "ROOT", tmp_path)
    for folder in ("work", "output"):
        (tmp_path / folder).mkdir()
        (tmp_path / folder / "cue.MP3").touch()
    assert_no_music()

    (tmp_path / "assets").mkdir()
    (tmp_path / "assets" / "cue.MP3").touch()
    with pytest.raises(ScriptError, match=r"cue\.MP3"):
        assert_no_music()


def test_body_calls_row_twice_and_show_reaches_it():
    source = (EXAMPLE_REVIEW / "src" / "main.rs").read_text(encoding="utf-8")
    body = source.split("fn body", 1)[1].split("fn row", 1)[0]
    assert body.count("row(") == 2
    show = source.split("fn show", 1)[1].split("fn header", 1)[0]
    assert "header(ui)" in show
    assert "body(ui)" in show
    header = source.split("fn header", 1)[1].split("fn body", 1)[0]
    assert "row(" in header
    row = source.split("fn row", 1)[1].split("struct DemoApp", 1)[0]
    assert row.count("title") >= 4
    assert "ui.horizontal(|ui|" in row
    assert "let title = hint" in row
    assert row.count("rect") >= 3
    assert row.count("response") >= 3
    assert "let title = \"Demo\"" in header
    assert "ui.heading" in source
    assert "ui.button" in source
    assert "CentralPanel" in source
