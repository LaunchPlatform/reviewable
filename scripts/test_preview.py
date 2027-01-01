"""Exercise the real preview switching path against a disposable Git remote on Windows."""
import importlib.util
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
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


def capture_launch(launched):
    launch = preview.launch

    def capture(label, target):
        with patch.object(subprocess, "Popen") as cargo, patch.object(preview, "label_window"):
            launch(label, target)
            env = cargo.call_args.kwargs["env"]
            launched.append((env["REVIEWABLE_PREVIEW"], env["REVIEWABLE_PREVIEW_TARGET"]))

    return capture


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
    preview.launch = capture_launch(launched)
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
    # Corrupt preview metadata must neither select a target nor block explicit recovery.
    (local / ".git/preview-target.json").write_text('{"commit":')
    with unittest.TestCase().assertRaisesRegex(SystemExit, "Specify a PR or branch"):
        run()
    run("123")
    assert git(local, "rev-parse", "HEAD") == head and not git(local, "status", "--porcelain")
    assert launched[-1] == ("PR #123 · " + head[:8], "123")
    newer = commit(upstream, "updated PR")
    git(upstream, "update-ref", "refs/pull/123/head", newer)
    run()
    assert git(local, "rev-parse", "HEAD") == newer
    assert launched[-1] == ("PR #123 · " + newer[:8], "123")
    run("topic/test")
    newest = commit(upstream, "branch only")
    run()
    assert git(local, "rev-parse", "HEAD") == newest
    assert launched[-1] == ("topic/test · " + newest[:8], "refs/heads/topic/test")
    assert (local / "cache").read_text() == "preserve"
    assert (local / "preview.cmd").is_file() and (local / ".reviewable-preview.py").is_file()
    assert len(git(local, "stash", "list").splitlines()) == 1
    git(local, "switch", "-q", "main")
    git(local, "stash", "apply", "--index")
    assert git(local, "show", ":a") == "staged" and (local / "a").read_text() == "working"
    assert (local / "extra").read_text() == "untracked"


class PreviewTests(unittest.TestCase):
    def setUp(self):
        self.addCleanup(setattr, preview, "launch", preview.launch)
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)

    def test_switch_and_recover(self):
        exercise(self.folder)

    def test_install_uses_script_checkout(self):
        for repo in ("intended", "other"):
            git(self.folder, "init", "-q", repo)
        scripts = self.folder / "intended/scripts"
        scripts.mkdir()
        script = scripts / "preview.py"
        shutil.copyfile(preview.__file__, script)
        subprocess.run([sys.executable, "-I", script, "--install"],
                       cwd=self.folder / "other", check=True)
        self.assertFalse((self.folder / "other/preview.cmd").exists())
        self.assertTrue((self.folder / "intended/preview.cmd").is_file())

    def check_refresh(self, name, remote_name):
        upstream = self.folder / "upstream"
        local = self.folder / "local"
        git(self.folder, "init", "-qb", remote_name, "upstream")
        first = commit(upstream, "earlier")
        git(self.folder, "clone", "-q", "-o", "github.com", str(upstream), "local")
        if name != remote_name:
            git(local, "branch", "-m", name)
            git(upstream, "branch", name, first)
        git(upstream, "update-ref", "refs/pull/123/head", first)
        preview.ROOT = local
        launched = []
        preview.launch = capture_launch(launched)
        for change in ("next", "latest"):
            expected = commit(upstream, change)
            run()
            self.assertEqual(git(local, "rev-parse", "HEAD"), expected)
            label, target = launched[-1]
            self.assertTrue(label.endswith(" · " + expected[:8]))
            self.assertEqual(target, "refs/heads/" + remote_name)

    def test_numeric_branch_is_not_a_pr(self):
        self.check_refresh("123", "123")

    def test_local_alias_follows_upstream(self):
        self.check_refresh("review", "team/feature-longer-than-the-preview-badge")

    def test_deleted_pr_branch_is_not_inferred_from_master(self):
        with patch.object(preview, "git", return_value="abc12345\trefs/heads/master"):
            self.assertEqual(preview.identity("123", "abc12345", "github.com"),
                             "PR #123 · abc12345")


if __name__ == "__main__":
    unittest.main()
