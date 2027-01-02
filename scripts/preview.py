"""Preview a trusted GitHub PR head or branch in the local Reviewable checkout."""
import argparse
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
from itertools import count
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import tomllib
import uuid
import psutil

SCRIPT = Path(__file__).resolve()
ROOT = SCRIPT.parent if SCRIPT.name == ".reviewable-preview.py" else SCRIPT.parents[1]
GIT = "git"
CARGO = "cargo"


def install():
    """Keep the launchers in this checkout even when switching to an older PR."""
    script = ROOT / ".reviewable-preview.py"
    shims = {
        ROOT / "preview.cmd": '@echo off\npython -I "%~dp0.reviewable-preview.py" %*\n',
        ROOT / "preview-storybook.cmd": '@echo off\npython -I "%~dp0.reviewable-preview.py" --storybook %*\n',
    }
    for path in (script, *shims):
        if path.is_symlink():
            sys.exit(f"Refusing to replace a symbolic link at {path.name}")
    for shim, command in shims.items():
        if shim.exists() and shim.read_text() != command:
            sys.exit(f"Refusing to replace an existing {shim.name}")
    if script.exists() and not script.read_bytes().startswith(b'"""Preview a trusted GitHub'):
        sys.exit("Refusing to replace an existing .reviewable-preview.py")
    names = [script.name, *(shim.name for shim in shims)]
    if git("ls-files", "--", *names):
        sys.exit("Cannot install over tracked files.")
    exclude = Path(git("rev-parse", "--path-format=absolute", "--git-path", "info/exclude"))
    exclude.parent.mkdir(parents=True, exist_ok=True)
    with exclude.open("a+b") as file:
        file.seek(0)
        lines = file.read().splitlines()
        for filename in names:
            name = ("/" + filename).encode("ascii")
            if name not in lines:
                file.write(b"\n" + name + b"\n")
    script.write_bytes(Path(__file__).read_bytes())
    for shim, command in shims.items():
        shim.write_text(command)
        print("Installed", shim)


def git(*args, capture=True):
    result = subprocess.run([GIT, *args], cwd=ROOT, check=True,
                            stdout=subprocess.PIPE if capture else None)
    if capture:
        return result.stdout.decode("utf-8", errors="replace").strip()


def check_state(gitdir):
    for state in ("rebase-apply", "rebase-merge", "sequencer", "MERGE_HEAD",
                  "CHERRY_PICK_HEAD", "REVERT_HEAD", "BISECT_START", "index.lock"):
        if (gitdir / state).exists():
            sys.exit(f"Finish the Git operation first ({state}).")
    if git("ls-files", "--unmerged"):
        sys.exit("Resolve the unmerged files first.")


def dirty():
    return bool(git("status", "--porcelain=v1", "--untracked-files=all",
                    "--ignore-submodules=none"))


def github_repository(remote):
    url = git("remote", "get-url", remote)
    match = re.fullmatch(
        r"(?:(?:https://|ssh://git@)github[.]com(?::[0-9]+)?/|git@github[.]com:)"
        r"([\w.-]+/[\w.-]+)/?",
        url, re.IGNORECASE,
    )
    return match[1].removesuffix(".git") if match else ""


def identity(target, commit, repo):
    # A commit can be on multiple branches, or only on master after a merge.
    # For PRs only use a branch confirmed by GitHub for the fetched head.
    if target.startswith("refs/heads/"):
        branch = target.removeprefix("refs/heads/")
        parts = []
    else:
        parts = [f"PR #{target}"]
        branch = ""
        if repo:
            try:
                result = subprocess.run(
                    ["gh", "pr", "view", target, "--repo", repo,
                     "--json", "headRefName,headRefOid"],
                    cwd=ROOT, stdin=subprocess.DEVNULL, capture_output=True, timeout=4,
                    check=True, env={**os.environ, "GH_PROMPT_DISABLED": "1"},
                )
                pr = json.loads(result.stdout)
                if pr.get("headRefOid") == commit:
                    branch = pr.get("headRefName") or ""
            except (OSError, subprocess.SubprocessError, ValueError):
                pass
    if branch:
        parts.append(branch if len(branch) <= 26 else branch[:9] + "…" + branch[-16:])
    parts.append(commit[:8])
    return " · ".join(parts)


def legacy_badge(hwnd, label, cargo):
    """Attach a click-through badge to an older build's client area."""
    import tkinter as tk

    user = ctypes.windll.user32
    user.SetProcessDPIAware()
    badge = tk.Tk()
    badge.withdraw()
    badge.overrideredirect(True)
    tk.Label(badge, text="PREVIEW  " + label, font=("Segoe UI", 10, "bold"),
             bg="#ffbf2f", fg="black", padx=7, pady=2).pack()
    badge.update_idletasks()
    window = user.GetParent(badge.winfo_id())
    # GWLP_HWNDPARENT sets the owner. The badge follows the app in the Z order.
    user.SetWindowLongPtrW(window, -8, hwnd)
    # WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT
    user.SetWindowLongW(window, -20, user.GetWindowLongW(window, -20) | 0x08080020)
    user.SetLayeredWindowAttributes(window, 0, 255, 2)
    badge.deiconify()
    width, height = badge.winfo_reqwidth(), badge.winfo_reqheight()
    rect = wintypes.RECT()
    point = wintypes.POINT()
    try:
        while cargo.poll() is None and user.GetClientRect(hwnd, ctypes.byref(rect)):
            if user.IsIconic(hwnd) or not user.IsWindowVisible(hwnd):
                user.ShowWindow(window, 0)
            else:
                point.x, point.y = rect.right - width - 5, rect.bottom - height - 3
                user.ClientToScreen(hwnd, ctypes.byref(point))
                user.SetWindowPos(window, 0, point.x, point.y, width, height, 0x0054)
            badge.update()
            time.sleep(0.08)
    finally:
        badge.destroy()


def label_window(cargo, label):
    """Older commits have no preview badge. Label only this Cargo child's window."""
    user = ctypes.windll.user32
    callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user.SendMessageTimeoutW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM,
        wintypes.LPCWSTR, wintypes.UINT, wintypes.UINT, ctypes.c_void_p]
    title = "PREVIEW  " + label + "  —  Reviewable"
    root = psutil.Process(cargo.pid)
    found = []
    while cargo.poll() is None:
        children = set()
        for child in root.children(recursive=True):
            try:
                if child.name().lower() == "reviewable.exe":
                    children.add(child.pid)
            except psutil.NoSuchProcess:
                continue
        if children:
            @callback
            def visit(hwnd, _):
                pid = wintypes.DWORD()
                user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
                if pid.value in children and user.IsWindowVisible(hwnd):
                    text = ctypes.create_unicode_buffer(256)
                    user.GetWindowTextW(hwnd, text, 256)
                    if text.value == "Reviewable":
                        if user.SendMessageTimeoutW(hwnd, 12, 0, title, 2, 1000, None):
                            found.append(hwnd)
                            return False
                return True
            user.EnumWindows(visit, 0)
            if found:
                native = ROOT / "src/ui/app/mod.rs"
                if not native.exists() or b'REVIEWABLE_PREVIEW' not in native.read_bytes():
                    legacy_badge(found[0], label, cargo)
                return
        time.sleep(0.25)


def fast_command(binary):
    # Older commits can reuse the fast target directory even without a profile.
    return [CARGO, "run", "--profile", "fast", "--bin", binary,
            "--config", "profile.fast.inherits='dev'", "--config", "profile.fast.debug=false",
            "--config", "target.x86_64-pc-windows-msvc.linker='rust-lld.exe'"]


@contextmanager
def storybook_checkout(gitdir, commit):
    """Reserve a private checkout and reusable Cargo output for this window."""
    for index in count():
        slot = gitdir / "storybook" / str(index)
        busy = slot / "active"
        try:
            busy.mkdir(parents=True)
        except FileExistsError:
            continue
        break
    try:
        # Cargo searches all ancestors for configuration. Keep the source outside
        # the app checkout, even though the reusable build cache lives in Git.
        checkout = Path(tempfile.mkdtemp(prefix="reviewable-story-"))
        try:
            git("worktree", "add", "--detach", str(checkout), commit, capture=False)
        except BaseException:
            if checkout.is_dir() and not any(checkout.iterdir()):
                checkout.rmdir()
            raise
        try:
            yield checkout, slot / "target"
        finally:
            # Never force removal if the preview created files or was interrupted.
            try:
                git("worktree", "remove", str(checkout), capture=False)
            except subprocess.CalledProcessError:
                print(f"Kept Storybook checkout at {checkout}. Check git status there.",
                      file=sys.stderr)
    finally:
        busy.rmdir()


def remember_storybook(state, selection):
    """A concurrent Windows reader can briefly prevent replacing the file."""
    pending = state.with_suffix(f".{uuid.uuid4().hex}.tmp")
    try:
        pending.write_text(json.dumps(selection), encoding="utf-8")
        for attempt in range(3):
            try:
                pending.replace(state)
                return
            except PermissionError:
                if attempt == 2:
                    raise
                time.sleep(0.05)
    except OSError as error:
        print(f"Could not save Storybook refresh target: {error}", file=sys.stderr)
        pending.unlink(missing_ok=True)


def installed_sccache():
    # Windows executable lookup can implicitly search the current checkout.
    # Probe and run the same absolute executable even after changing worktrees.
    name = "sccache.exe" if os.name == "nt" else "sccache"
    for directory in os.get_exec_path():
        candidate = Path(directory) / name
        if candidate.is_absolute() and candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    return None


def compatible_sccache(wrapper):
    try:
        version = subprocess.check_output([wrapper, "--version"], text=True, timeout=5)
    except (OSError, subprocess.SubprocessError):
        return False
    match = re.match(r"sccache (\d+)\.(\d+)", version)
    return bool(match and tuple(map(int, match.groups())) >= (0, 23))


def storybook_env(checkout):
    """Share compiler results across temporary checkouts without changing the app build."""
    env = dict(os.environ, PWD=str(checkout))
    wrapper = env.get("RUSTC_WRAPPER", env.get("CARGO_BUILD_RUSTC_WRAPPER"))
    if wrapper is None:
        wrapper = installed_sccache()
    if not wrapper or Path(wrapper).name.lower() not in ("sccache", "sccache.exe"):
        return env
    if not compatible_sccache(wrapper):
        return env

    env["RUSTC_WRAPPER"] = wrapper
    env["SCCACHE_BASEDIRS_GIT_ROOT"] = "true"
    env["SCCACHE_ALLOW_INCREMENTAL"] = "cache"
    # A fetched revision may still embed its checkout path via env!().
    key = "SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"
    deps = set(env.get(key, "").split(","))
    deps.update(("CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH"))
    env[key] = ",".join(sorted(deps - {""}))
    return env


def launch_storybook(args, gitdir):
    head = git("rev-parse", "--verify", "HEAD")
    branch = git("branch", "--show-current")
    state = gitdir / "storybook-target.json"
    saved = read_preview(state)
    if saved.get("commit") == head and saved.get("branch") == branch:
        branch_hint = ""
    else:
        branch_hint = branch
        saved = read_preview(gitdir / "preview-target.json")
    remote, target, source = resolve_target(args.target, branch_hint, head, saved)
    with fetched(remote, source) as commit, storybook_checkout(gitdir, commit) as (checkout, cache):
        label = identity(target, commit, github_repository(remote))
        print("STORYBOOK  " + label, flush=True)
        # Associate refresh with the unchanged source checkout, not the temporary HEAD.
        remember_storybook(state, {"commit": head, "branch": branch, "remote": remote,
                                  "target": target})
        command = fast_command("storybook")
        command.extend(["--config", "env.REVIEWABLE_FAST='1'", "--features", "storybook",
                        "--target-dir", str(cache), "--"])
        return subprocess.call([*command, *args.arguments], cwd=checkout, env=storybook_env(checkout))


def launch(label, target, log_file):
    env = {**os.environ, "REVIEWABLE_PREVIEW": label}
    env.pop("REVIEWABLE_PREVIEW_TARGET", None)
    if target:
        env["REVIEWABLE_PREVIEW_TARGET"] = target
    print("PREVIEW  " + label, flush=True)
    config = ROOT / ".cargo/config.toml"
    aliases = tomllib.loads(config.read_text(encoding="utf-8")).get("alias", {}) if config.exists() else {}
    command = [CARGO, "fast"]
    if "fast" not in aliases:
        command = [*fast_command("reviewable"), "--"]
    if log_file is not None:
        print(f"App diagnostics: {log_file}", flush=True)
        command.extend(["--log-file", str(log_file)])
    command.append(".")
    with subprocess.Popen(command, cwd=ROOT, env=env) as cargo:
        try:
            label_window(cargo, label)
        except (psutil.Error, OSError) as error:
            print(f"Window title unavailable: {error}", file=sys.stderr)
        return cargo.wait()


def read_preview(state):
    """Missing or damaged history cannot identify a detached preview."""
    try:
        saved = json.loads(state.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    if isinstance(saved, dict) and all(
        isinstance(saved.get(key), str) for key in ("commit", "remote", "target")
    ):
        return saved
    return {}


def resolve_target(target, branch, old, saved):
    remotes = git("remote").splitlines()
    remote = "github.com" if "github.com" in remotes else "origin"
    if target is None:
        if branch:
            upstream, _, ref = git(
                "for-each-ref", "--format=%(upstream:remotename)%00%(upstream:remoteref)",
                "refs/heads/" + branch,
            ).partition("\0")
            if upstream:
                remote = upstream
                target = ref
            else:
                target = "refs/heads/" + branch
        elif old == saved.get("commit"):
            remote, target = saved["remote"], saved["target"]
        if not target:
            sys.exit("Detached HEAD with no matching preview. Specify a PR or branch.")
    elif not re.fullmatch("[0-9]+", target):
        if target.startswith("-") or target == "HEAD" or not target:
            sys.exit("Expected a branch name or PR number.")
        target = "refs/heads/" + target
    if remote not in remotes or remote.startswith("-"):
        sys.exit("No matching Git remote. Specify a GitHub PR or branch.")
    if target.startswith("refs/heads/"):
        git("check-ref-format", target)
        source = target
    elif re.fullmatch("[1-9][0-9]*", target):
        source = f"refs/pull/{target}/head"
    else:
        sys.exit("Expected a remote branch or a positive PR number.")
    return remote, target, source


@contextmanager
def fetched(remote, source):
    temp = "refs/preview-fetch/" + uuid.uuid4().hex
    print(f"Fetching {remote} {source} …", flush=True)
    git("fetch", "--no-tags", "--no-recurse-submodules", "--no-write-fetch-head",
        "--refmap=", remote, f"{source}:{temp}", capture=False)
    try:
        yield git("rev-parse", "--verify", temp + "^{commit}")
    finally:
        git("update-ref", "-d", temp)


def switch(target, gitdir):
    check_state(gitdir)
    old = git("rev-parse", "--verify", "HEAD")
    branch = git("branch", "--show-current")
    state = gitdir / "preview-target.json"
    saved = read_preview(state)
    remote, target, source = resolve_target(target, branch, old, saved)
    previous = saved.get("commit")
    with fetched(remote, source) as commit:
        check_state(gitdir)
        if old != git("rev-parse", "HEAD") or branch != git("branch", "--show-current"):
            sys.exit("Checkout changed while fetching. Retry preview.")
        if dirty():
            message = f"preview {target} from {branch or old[:12]} at {old[:12]}"
            git("stash", "push", "--include-untracked", "--message", message, capture=False)
            stash = git("rev-parse", "refs/stash")
            print(f"Saved work. After returning to {branch or old}, run "
                  f"git stash apply --index {stash}", flush=True)
            if dirty():
                sys.exit("Changes remain after stashing. Stopping before checkout.")
        if not branch and old not in (commit, previous) and not git("for-each-ref", "--count=1",
                "--contains", old, "--format=%(refname)", "refs/heads", "refs/remotes"):
            if git("rev-list", "--max-count=1", old, "--not", commit):
                backup = "preview-saved/" + old
                if not git("branch", "--list", backup):
                    git("branch", backup, old)
                    print(f"Preserved detached commit on {backup}", flush=True)
        git("checkout", "--detach", "--no-overwrite-ignore", commit, capture=False)
        if git("rev-parse", "HEAD") != commit or dirty():
            sys.exit("Checkout changed. Stopping before launch.")
        saved = {"commit": commit, "remote": remote, "target": target}
        pending = state.with_suffix(".tmp")
        pending.write_text(json.dumps(saved), encoding="utf-8")
        pending.replace(state)
        print(f"Previewing {target} at {commit[:12]} in {ROOT}", flush=True)
        repo = github_repository(remote)
        label = identity(target, commit, repo)
        if git("rev-parse", "HEAD") != commit or dirty():
            sys.exit("Checkout changed while resolving preview details.")
        # The app may list a different remote (it prefers origin).
        return label, target if repo.lower() == "launchplatform/reviewable" else None


class Selection(argparse.Action):
    """Keep a story next to its component, including components without a story."""

    def __call__(self, parser, namespace, values, option_string=None):
        if not values.strip() or values.startswith("-"):
            parser.error(f"Expected a name after {option_string}")
        namespace.selections.append((option_string, values))


def storybook_options():
    parser = argparse.ArgumentParser(prog="preview-storybook", allow_abbrev=False,
        description="Run Storybook for a trusted PR or branch in a separate worktree.")
    parser.add_argument("target", nargs="?", metavar="PR_NUMBER_OR_BRANCH",
                        help="refresh the last Storybook target or follow the current checkout")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--review", action="store_true", help="step through components in order")
    mode.add_argument("--list", action="store_true", help="list stories without opening a window")
    parser.set_defaults(selections=[])
    parser.add_argument("--component", action=Selection, metavar="NAME", help="repeat in review order")
    parser.add_argument("--story", action=Selection, metavar="NAME", help="select a specific example")
    args = parser.parse_args(sys.argv[2:])
    flags = [flag for flag, _ in args.selections]
    if args.review:
        if not flags or flags[0] != "--component":
            parser.error("--review requires --component before any --story")
        for previous, current in zip(flags, flags[1:]):
            if previous == current == "--story":
                parser.error("Repeat --component before each --story")
    elif len(set(flags)) != len(flags):
        parser.error("Use --review with one --component per example")
    if args.list and "--story" in flags:
        parser.error("Use --component to filter --list")
    args.arguments = ["--review"] if args.review else ["--list"] if args.list else []
    for pair in args.selections:
        args.arguments.extend(pair)
    return args


def app_options():
    parser = argparse.ArgumentParser(prog="preview", description=__doc__,
        epilog="Stashes staged, unstaged and untracked work, checks out the exact "
               "commit detached, then runs cargo fast . Only preview trusted code.")
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--install", action="store_true", help="install in the current checkout")
    options.add_argument("--log-file", type=Path, metavar="FILE",
                         help="write app diagnostics to a new JSONL file for this run")
    parser.add_argument("target", nargs="?", metavar="PR_NUMBER_OR_BRANCH",
                        help="defaults to the current branch or last detached preview")
    args = parser.parse_args()
    if args.log_file is not None:
        # Resolve relative paths before Cargo starts in the preview checkout.
        args.log_file = args.log_file.expanduser().absolute()
        if os.path.lexists(args.log_file) or not args.log_file.parent.is_dir():
            parser.error("--log-file requires a new file in an existing folder")
    return args


def main():
    storybook = sys.argv[1:2] == ["--storybook"]
    args = storybook_options() if storybook else app_options()
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR",
                "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE"):
        os.environ.pop(key, None)
    if Path(git("rev-parse", "--show-toplevel")).resolve() != ROOT.resolve():
        sys.exit("Expected the Reviewable checkout.")
    if not storybook and args.install:
        return install()
    gitdir = Path(git("rev-parse", "--absolute-git-dir"))
    if storybook:
        return launch_storybook(args, gitdir)
    import msvcrt
    with (gitdir / "preview.lock").open("a+b") as lock:
        lock.seek(0)
        try:
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError:
            sys.exit("Another preview is active. Close it first.")
        label, app_target = switch(args.target, gitdir)
        return launch(label, app_target, log_file=args.log_file)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as error:
        sys.exit(f"Git failed ({error.cmd[1]}). Check git status and git stash list.")
    except (OSError, ValueError, KeyError) as error:
        sys.exit(str(error))
