from reviewable_demo.paths import EXAMPLE_REVIEW
from reviewable_demo.paths import ROOT
from reviewable_demo.produce import assert_no_music

_AUDIO = {".mp3", ".wav", ".ogg", ".flac", ".m4a", ".aac"}
_SKIP = {"work", "output", ".venv", "__pycache__", ".pytest_cache"}


def test_the_demo_ships_no_music_file():
    found = [
        path
        for path in ROOT.rglob("*")
        if path.is_file()
        and path.suffix.lower() in _AUDIO
        and _SKIP.isdisjoint(path.relative_to(ROOT).parts)
    ]
    assert found == []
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
