import hashlib

from reviewable_demo.paths import EXAMPLE_REVIEW
from reviewable_demo.paths import LICENSE
from reviewable_demo.paths import MUSIC
from reviewable_demo.paths import SHA256_FILE
from reviewable_demo.produce import verify_license


def test_music_license_matches_the_file_and_names_cc0():
    text = LICENSE.read_text(encoding="utf-8")
    digest = hashlib.sha256(MUSIC.read_bytes()).hexdigest()
    assert digest == SHA256_FILE.read_text(encoding="utf-8").split()[0]
    assert digest in text
    assert "https://opengameart.org/content/uptempo-atmospheric-electronic-tune" in text
    assert "CC0 1.0" in text
    assert "Attribution is not required" in text
    verify_license()


def test_price_order_calls_tax_for_twice():
    source = (EXAMPLE_REVIEW / "src" / "billing" / "checkout.py").read_text(encoding="utf-8")
    body = source.split("def price_order", 1)[1].split("def apply_discount", 1)[0]
    assert body.count("tax_for(") == 2
    assert "amount" in source.split("def tax_for", 1)[1].split("def place_order", 1)[0]
