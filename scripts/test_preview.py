"""Exercise the real preview switching path against a disposable Git remote on Windows."""
from contextlib import chdir
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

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
        return preview.main()


def capture_launch(launched):
    launch = preview.launch

    def capture(label, target, log_file):
        with patch.object(subprocess, "Popen") as cargo, patch.object(preview, "label_window"):
            launch(label, target, log_file)
            env = cargo.call_args.kwargs["env"]
            launched.append((env["REVIEWABLE_PREVIEW"], env.get("REVIEWABLE_PREVIEW_TARGET")))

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
        if sys.platform != "win32":
            # Exercise argument passing and Git operations without Windows file locking.
            self.enterContext(patch.dict(sys.modules, msvcrt=Mock()))
        self.addCleanup(setattr, preview, "launch", preview.launch)
        self.addCleanup(setattr, preview, "ROOT", preview.ROOT)

    def test_log_file_reaches_app_with_alias_and_fallback(self):
        (self.folder / ".git").mkdir()
        config = self.folder / ".cargo/config.toml"
        config.parent.mkdir()
        log = self.folder / "session log.jsonl"
        with patch.object(preview, "ROOT", self.folder), \
                patch.object(preview, "switch", return_value=("PR #123", "123")) as switch, \
                patch.object(preview, "label_window"), \
                patch.object(preview.subprocess, "Popen") as popen:
            for alias in (False, True):
                if alias:
                    config.write_text('[alias]\nfast = ["run", "--"]\n')
                for args in (["123", "--log-file", str(log)], []):
                    paths = [str(self.folder), str(self.folder / ".git")]
                    with patch.object(preview, "git", side_effect=paths):
                        run(*args)
                    self.assertEqual(popen.call_args.kwargs["env"]["REVIEWABLE_PREVIEW_TARGET"], "123")
                    cmd = popen.call_args.args[0]
                    app = cmd[2:] if alias else cmd[cmd.index("--") + 1:]
                    self.assertEqual(app, ["--log-file", str(log), "."] if args else ["."])
                    self.assertEqual(switch.call_args.args[0], "123" if args else None)

    def test_storybook_reviews_fetched_pr_and_refreshes_without_app_arguments(self):
        upstream = self.folder / "upstream"
        local = self.folder / "checkout with spaces"
        git(self.folder, "init", "-qb", "main", str(upstream))
        original = commit(upstream, "initial")
        git(self.folder, "clone", "-q", str(upstream), str(local))
        preview.ROOT = local
        run("--install")
        head = commit(upstream, "feature")
        git(upstream, "update-ref", "refs/pull/123/head", head)
        selection = ["--review", "--component", "PR stack", "--component", "Git view",
                     "--story", "Two commits compared", "--component", "PR stack",
                     "--story", "Open dependencies"]
        launched = []

        def capture(command, cwd, env):
            launched.append(git(cwd, "rev-parse", "HEAD"))
            return 7

        with patch.object(subprocess, "call", side_effect=capture) as cargo:
            self.assertEqual(run("--storybook", "123", *selection), 7)
            self.assertEqual(launched, [head])
            self.assertEqual(git(local, "rev-parse", "HEAD"), original)
            self.assertFalse(cargo.call_args.kwargs["cwd"].exists())
            command = cargo.call_args.args[0]
            self.assertEqual(command[:4], ["cargo", "run", "--profile", "fast"])
            self.assertEqual(command[command.index("--bin") + 1], "storybook")
            self.assertEqual(command[command.index("--features") + 1], "storybook")
            self.assertEqual(command[command.index("--") + 1:], selection)
            newer = commit(upstream, "update")
            git(upstream, "update-ref", "refs/pull/123/head", newer)
            run("--storybook", "--list", "--component", "PR stack")
            self.assertEqual(launched, [head, newer])
            self.assertEqual(cargo.call_args.args[0][-4:], ["--", "--list", "--component", "PR stack"])
            run("--storybook", "main")
            self.assertEqual(cargo.call_args.args[0][-1], "--")
            self.assertFalse(git(local, "status", "--porcelain"))

    def test_app_and_two_storybooks_keep_independent_checkouts(self):
        upstream = self.folder / "upstream"
        local = self.folder / "local"
        git(self.folder, "init", "-qb", "main", str(upstream))
        main = commit(upstream, "main")
        git(self.folder, "clone", "-q", str(upstream), str(local))
        preview.ROOT = local
        git(upstream, "switch", "-qc", "topic")
        topic = commit(upstream, "topic")
        git(upstream, "update-ref", "refs/pull/123/head", topic)
        started = []

        self.enterContext(patch.dict(os.environ, SCCACHE_DIR="shared"))
        os.environ.pop("RUSTC_WRAPPER", None)
        os.environ.pop("CARGO_BUILD_RUSTC_WRAPPER", None)
        self.enterContext(patch.object(preview, "installed_sccache", return_value="/bin/sccache"))
        self.enterContext(patch.object(preview, "compatible_sccache", return_value=True))

        def story(command, cwd, env):
            self.assertEqual(env["RUSTC_WRAPPER"], "/bin/sccache")
            self.assertEqual(env["SCCACHE_DIR"], "shared")
            self.assertEqual(env["SCCACHE_ALLOW_INCREMENTAL"], "cache")
            self.assertEqual(env["SCCACHE_BASEDIRS_GIT_ROOT"], "true")
            self.assertIn("CARGO_MANIFEST_DIR", env["SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"])
            cache = command[command.index("--target-dir") + 1]
            started.append((cwd, cache))
            if len(started) == 1:
                self.assertEqual(git(cwd, "rev-parse", "HEAD"), topic)
                run("--storybook", "main")
                self.assertEqual(git(cwd, "rev-parse", "HEAD"), topic)
            else:
                self.assertEqual(git(cwd, "rev-parse", "HEAD"), main)
                self.assertNotEqual(started[0][0], cwd)
                self.assertNotEqual(started[0][1], cache)
            return 0

        def app(*args, **kwargs):
            (local / "a").write_text("unsaved")
            with patch.object(subprocess, "call", side_effect=story):
                run("--storybook", "123")
            self.assertEqual(git(local, "rev-parse", "HEAD"), main)
            self.assertEqual((local / "a").read_text(), "unsaved")
            self.assertFalse(git(local, "stash", "list"))
            self.assertEqual(preview.read_preview(local / ".git/preview-target.json")["target"],
                             "refs/heads/main")

        with patch.object(preview, "launch", side_effect=app):
            run("main")
        self.assertEqual(len(started), 2)
        self.assertNotIn("RUSTC_WRAPPER", os.environ)
        with preview.storybook_checkout(local / ".git", topic) as (fresh, target):
            self.assertNotIn(fresh, [cwd for cwd, _ in started])
            self.assertEqual(str(target), started[0][1])
        self.assertTrue(all(not cwd.exists() for cwd, _ in started))
        self.assertEqual(git(local, "worktree", "list", "--porcelain").count("worktree "), 1)

    def test_storybook_finds_installed_sccache_outside_checkout(self):
        name = "sccache.exe" if os.name == "nt" else "sccache"
        installed = self.folder / "installed tools" / name
        installed.parent.mkdir()
        installed.touch(mode=0o755)
        (self.folder / name).touch(mode=0o755)
        search = os.pathsep.join([".", str(installed.parent)])
        with patch.dict(os.environ, {"PATH": search}, clear=True), \
                patch.object(preview, "compatible_sccache", return_value=True), \
                chdir(self.folder):
            env = preview.storybook_env(self.folder)
            self.assertEqual(env["RUSTC_WRAPPER"], str(installed))

    def test_storybook_respects_wrapper_and_falls_back_without_compatible_sccache(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(preview, "installed_sccache") as which:
            which.return_value = None
            self.assertNotIn("RUSTC_WRAPPER", preview.storybook_env(self.folder))
            which.return_value = "/bin/sccache"
            with patch.object(subprocess, "check_output", return_value="sccache 0.12.0"):
                self.assertNotIn("RUSTC_WRAPPER", preview.storybook_env(self.folder))
            os.environ["RUSTC_WRAPPER"] = "sccache"
            os.environ["SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"] = "MY_ROOT"
            with patch.object(subprocess, "check_output", return_value="sccache 0.23.0"):
                env = preview.storybook_env(self.folder)
                self.assertIn("MY_ROOT", env["SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"])
                self.assertEqual(env["SCCACHE_BASEDIRS_GIT_ROOT"], "true")
            os.environ["RUSTC_WRAPPER"] = "custom"
            self.assertEqual(preview.storybook_env(self.folder)["RUSTC_WRAPPER"], "custom")

    def test_storybook_ignores_app_cargo_config(self):
        upstream = self.folder / "upstream"
        local = self.folder / "local"
        git(self.folder, "init", "-qb", "main", str(upstream))
        commit(upstream, "main")
        git(self.folder, "clone", "-q", str(upstream), str(local))
        preview.ROOT = local
        (local / ".cargo").mkdir()
        (local / ".cargo/config.toml").write_text("invalid [")
        with patch.object(subprocess, "call", return_value=0) as cargo:
            run("--storybook", "main")
            self.assertNotIn(local.resolve(), cargo.call_args.kwargs["cwd"].resolve().parents)

    def test_locked_storybook_history_does_not_block_launch(self):
        upstream = self.folder / "upstream"
        local = self.folder / "local"
        git(self.folder, "init", "-qb", "main", str(upstream))
        commit(upstream, "main")
        git(self.folder, "clone", "-q", str(upstream), str(local))
        preview.ROOT = local
        with patch.object(subprocess, "call", return_value=7), \
                patch.object(Path, "replace", side_effect=PermissionError("file in use")):
            self.assertEqual(run("--storybook", "main"), 7)
        self.assertFalse(list((local / ".git").glob("storybook-target.*.tmp")))

    def test_bad_storybook_selection_never_switches(self):
        with patch.object(preview, "switch") as switch:
            for flags in (["--review"], ["--review", "--story", "Orphan"],
                          ["--review", "--component", "A", "--story", "B", "--story", "C"],
                          ["--log-file", "a"], ["--list", "--story", "A"]):
                with self.subTest(flags=flags), self.assertRaises(SystemExit) as error:
                    run("--storybook", "123", *flags)
                self.assertEqual(error.exception.code, 2)
            switch.assert_not_called()

    def test_storybook_launcher_collision_aborts_install(self):
        git(self.folder, "init", "-q")
        preview.ROOT = self.folder
        shim = self.folder / "preview-storybook.cmd"
        shim.write_text("mine")
        with self.assertRaisesRegex(SystemExit, "preview-storybook.cmd"):
            run("--install")
        self.assertEqual(shim.read_text(), "mine")
        self.assertFalse((self.folder / "preview.cmd").exists())
        self.assertFalse((self.folder / ".reviewable-preview.py").exists())

    def test_existing_log_is_rejected_before_switch(self):
        log = self.folder / "existing.jsonl"
        log.write_text("preserve")
        with patch.object(preview, "switch") as switch, self.assertRaises(SystemExit):
            run("123", "--log-file", str(log))
        switch.assert_not_called()
        self.assertEqual(log.read_text(), "preserve")

    def test_switch_and_recover(self):
        # Keep gh offline while exercising the real launcher and disposable Git remote.
        run_process = subprocess.run

        def offline(command, **kwargs):
            if command[0] == "gh":
                raise FileNotFoundError
            return run_process(command, **kwargs)

        with patch.object(preview, "github_repository", return_value="LaunchPlatform/reviewable"), \
                patch.object(subprocess, "run", offline):
            exercise(self.folder)

    def test_fork_preview_does_not_target_an_origin_pr(self):
        fork = self.folder / "fork"
        local = self.folder / "local"
        git(self.folder, "init", "-qb", "topic", "fork")
        head = commit(fork, "fork change")
        git(fork, "update-ref", "refs/pull/123/head", head)
        git(self.folder, "clone", "-q", "-o", "github.com", str(fork), "local")
        git(local, "remote", "add", "origin", "https://github.com/LaunchPlatform/reviewable.git")
        preview.ROOT = local
        launched = []
        preview.launch = capture_launch(launched)
        for target in ("topic", "123"):
            run(target)
            self.assertIsNone(launched[-1][1])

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
        shim = self.folder / "intended/preview-storybook.cmd"
        self.assertIn('python -I "%~dp0.reviewable-preview.py" --storybook %*', shim.read_text())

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
            with patch.object(preview, "github_repository", return_value="LaunchPlatform/reviewable"):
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
        self.assertEqual(preview.identity("123", "abc12345", ""), "PR #123 · abc12345")

    def test_preview_repository_uses_the_fetched_remote(self):
        for url in ("https://github.com/LaunchPlatform/reviewable.git",
                    "git@github.com:LaunchPlatform/reviewable",
                    "ssh://git@github.com:22/LaunchPlatform/reviewable.git",
                    "ssh://git@github.com/LaunchPlatform/reviewable.git"):
            with patch.object(preview, "git", return_value=url) as git_command:
                self.assertEqual(preview.github_repository("upstream"), "LaunchPlatform/reviewable")
                git_command.assert_called_once_with("remote", "get-url", "upstream")


if __name__ == "__main__":
    unittest.main()
