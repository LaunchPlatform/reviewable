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


def test_price_order_calls_tax_cents_twice():
    source = (EXAMPLE_REVIEW / "src" / "main.rs").read_text(encoding="utf-8")
    body = source.split("fn price_order", 1)[1].split("fn apply_discount", 1)[0]
    assert body.count("tax_cents(") == 2
    signature = source.split("fn tax_cents", 1)[1].split("fn place_order", 1)[0]
    assert "let taxable = amount" in signature
    other = source.split("fn apply_discount", 1)[1].split("fn charge_card", 1)[0]
    assert "amount" in other
