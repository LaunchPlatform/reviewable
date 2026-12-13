"""Build the pinned example repository with two fixed commits."""

from pathlib import Path
import os
import shutil
import subprocess

from .paths import EXAMPLE_BASE
from .paths import EXAMPLE_REVIEW

AUTHOR = "Reviewable Demo"
EMAIL = "demo@reviewable.local"
DATE_BASE = "2026-12-01T12:00:00-08:00"
DATE_REVIEW = "2026-12-02T12:00:00-08:00"


def prepare_example(dest: Path) -> Path:
    """Replace `dest` with a git repo on branch `review`, parent `main`."""
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    _copy_tree(EXAMPLE_BASE, dest)
    _git(dest, ["init", "-b", "main"])
    _git(dest, ["config", "user.name", AUTHOR])
    _git(dest, ["config", "user.email", EMAIL])
    _git(dest, ["add", "."])
    _commit(dest, "Base lane total", DATE_BASE)
    _git(dest, ["switch", "-c", "review"])
    _copy_tree(EXAMPLE_REVIEW, dest)
    _git(dest, ["add", "-A"])
    _commit(dest, "Discount and a second tax call", DATE_REVIEW)
    return dest


def _copy_tree(src: Path, dest: Path):
    for path in src.rglob("*"):
        if not path.is_file():
            continue
        target = dest / path.relative_to(src)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, target)


def _git(repo: Path, args: list[str]):
    subprocess.run(
        ["git", *args],
        cwd=repo,
        check=True,
        capture_output=True,
        text=True,
    )


def _commit(repo: Path, message: str, when: str):
    subprocess.run(
        ["git", "commit", "-m", message],
        cwd=repo,
        check=True,
        capture_output=True,
        text=True,
        env={
            **os.environ,
            "GIT_AUTHOR_NAME": AUTHOR,
            "GIT_AUTHOR_EMAIL": EMAIL,
            "GIT_AUTHOR_DATE": when,
            "GIT_COMMITTER_NAME": AUTHOR,
            "GIT_COMMITTER_EMAIL": EMAIL,
            "GIT_COMMITTER_DATE": when,
        },
    )
