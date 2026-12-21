"""Exercise the real preview switching path against a disposable Git remote on Windows."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("preview", Path(__file__).with_name("preview.py"))
preview = importlib.util.module_from_spec(spec)
spec.loader.exec_module(preview)


def git(root, *args):
    return subprocess.check_output([
        "git", "-c", "user.name=Test", "-c", "user.email=test@example.org",
        "-c", "commit.gpgsign=false", *args
    ], cwd=root, text=True).strip()


def commit(root, content):
    (root / "a").write_text(content)
    git(root, "add", "a")
    git(root, "commit", "-qm", content)
    return git(root, "rev-parse", "HEAD")


def run(*args):
    with patch.object(sys, "argv", ["preview", *args]):
        preview.main()


def exercise(folder):
    local = folder / "local"
    upstream = folder / "upstream"
    upstream.mkdir()
    git(upstream, "init", "-qb", "main")
    original = commit(upstream, "initial")
    git(folder, "clone", "-q", "-o", "github.com", str(upstream), str(local))
    git(local, "config", "user.name", "Test")
    git(local, "config", "user.email", "test@example.org")
    preview.ROOT = local
    launched = []
    preview.launch = launched.append
    run("--install")
    assert not git(local, "status", "--porcelain")
    latest = commit(upstream, "new main")
    git(upstream, "switch", "-qc", "topic/test")
    head = commit(upstream, "feature")
    git(upstream, "update-ref", "refs/pull/123/head", head)
    (local / "a").write_text("staged")
    git(local, "add", "a")
    (local / "a").write_text("working")
    (local / "extra").write_text("untracked")
    with (local / ".git/info/exclude").open("a") as exclude:
        exclude.write("cache\n")
    (local / "cache").write_text("preserve")
    try:
        run("missing")
    except subprocess.CalledProcessError:
        pass
    else:
        raise AssertionError("missing target accepted")
    assert not git(local, "stash", "list") and (local / "extra").exists() and not launched
    run()
    assert git(local, "rev-parse", "HEAD") == latest
    assert git(local, "rev-parse", "main") == original
    run("123")
    assert git(local, "rev-parse", "HEAD") == head and not git(local, "status", "--porcelain")
    assert launched[-1] == "PR #123 · topic/test · " + head[:8]
    newer = commit(upstream, "updated PR")
    git(upstream, "update-ref", "refs/pull/123/head", newer)
    run()
    assert git(local, "rev-parse", "HEAD") == newer
    assert launched[-1].startswith("PR #123")
    run("topic/test")
    newest = commit(upstream, "branch only")
    run()
    assert git(local, "rev-parse", "HEAD") == newest
    assert launched[-1] == "topic/test · " + newest[:8]
    assert (local / "cache").read_text() == "preserve"
    assert (local / "preview.cmd").is_file() and (local / ".reviewable-preview.py").is_file()
    assert len(git(local, "stash", "list").splitlines()) == 1
    git(local, "switch", "-q", "main")
    git(local, "stash", "apply", "--index")
    assert git(local, "show", ":a") == "staged" and (local / "a").read_text() == "working"
    assert (local / "extra").read_text() == "untracked"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        exercise(Path(directory))
    print("Preview checks passed")
