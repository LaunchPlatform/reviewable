import subprocess

from reviewable_demo.drive import action_commands
from reviewable_demo.edit import grab_command
from reviewable_demo.example_repo import prepare_example
from reviewable_demo.produce import main
from reviewable_demo.script import Action


def test_alt_z_and_clicks_become_fixed_xdotool_commands():
    commands = action_commands(Action(at=1.0, kind="key", key="Alt+Z"))
    assert commands == [["xdotool", "key", "--clearmodifiers", "--delay", "50", "alt+z"]]
    history = action_commands(Action(at=2.0, kind="key", key="Alt+Left"), window="42")
    assert history == [
        ["xdotool", "mousemove", "80", "500"],
        ["xdotool", "windowfocus", "42"],
        ["xdotool", "key", "--clearmodifiers", "--delay", "50", "alt+Left"],
    ]
    click = action_commands(Action(at=3.0, kind="click", x=1680, y=70))
    assert click == [
        ["xdotool", "mousemove", "1680", "70"],
        ["xdotool", "click", "--clearmodifiers", "1"],
    ]
    right = action_commands(Action(at=1.2, kind="right_click", x=466, y=129))
    assert right[-1] == ["xdotool", "click", "--clearmodifiers", "3"]
    down = action_commands(Action(at=4.6, kind="scroll", direction="down", x=700, y=420))
    assert down == [
        ["xdotool", "mousemove", "700", "420"],
        ["xdotool", "click", "--clearmodifiers", "5"],
    ]
    up = action_commands(Action(at=5.7, kind="scroll", direction="up", x=700, y=420))
    assert up[-1] == ["xdotool", "click", "--clearmodifiers", "4"]


def test_screen_grab_stays_on_the_action_clock(tmp_path):
    timeline = {"width": 1920, "height": 1080, "fps": 30, "duration_s": 35}
    command = grab_command(":99", timeline, tmp_path / "raw.mp4")
    preset = command.index("-preset")
    assert command[preset + 1] == "ultrafast"
    assert command[command.index("-t") + 1] == "35.000"
    assert "yuv420p" in command


def test_missing_binary_stops_before_a_recording(monkeypatch, capsys):
    monkeypatch.delenv("REVIEWABLE_BIN", raising=False)
    monkeypatch.delenv("REVIEWABLE_APP", raising=False)
    code = main([])
    err = capsys.readouterr().err
    assert code == 2
    assert "REVIEWABLE_BIN is unset" in err
    assert "no URL" in err
    assert "No screenshots or video were written." in err


def test_a_url_is_not_a_reviewable_binary(monkeypatch, capsys):
    monkeypatch.setenv("REVIEWABLE_BIN", "https://example.test/reviewable")
    code = main([])
    err = capsys.readouterr().err
    assert code == 2
    assert "no web app" in err


def test_example_repo_checks_out_review_with_the_second_row(tmp_path):
    repo = prepare_example(tmp_path / "repo")
    branch = subprocess.check_output(
        ["git", "branch", "--show-current"],
        cwd=repo,
        text=True,
    ).strip()
    assert branch == "review"
    names = subprocess.check_output(
        ["git", "diff", "--name-only", "main...review"],
        cwd=repo,
        text=True,
    )
    assert "src/main.rs" in names
    assert "src/summary.rs" in names
    assert "src/theme.rs" not in names
    diff = subprocess.check_output(
        ["git", "diff", "main...review", "--", "src/main.rs"],
        cwd=repo,
        text=True,
    )
    assert "ui.button" in diff
    assert diff.count("row(") >= 2
