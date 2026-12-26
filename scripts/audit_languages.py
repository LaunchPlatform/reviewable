"""Score Reviewable navigation against hand-checked language fixtures. Python 3.10+."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tarfile
from urllib.request import urlopen


BASE = Path(__file__).resolve().parents[1]
FIXTURES = BASE / "scripts/language-audit"
TRUST = "REVIEWABLE_AUDIT_TRUSTED_ROOT"


def build():
    command = ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json-render-diagnostics"]
    for line in subprocess.check_output(command, cwd=BASE, text=True).splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "reviewable":
            return item["executable"]
    raise RuntimeError("missing Reviewable test executable")


def inventory(root):
    digest = hashlib.sha256()
    files = []
    for path in root.rglob("*"):
        if path.is_symlink():
            raise ValueError("symlink in archive")
        if path.is_file():
            files.append(path.relative_to(root).as_posix())
    for name in sorted(files):
        digest.update(name.encode() + b"\0" + hashlib.sha256((root / name).read_bytes()).digest())
    return set(files), digest.hexdigest()


def fetch(root, project):
    """Only accept regular files in a fresh directory. Never unpack archive metadata."""
    url = f"https://codeload.github.com/{project['repo']}/tar.gz/{project['commit']}"
    root.mkdir(parents=True, exist_ok=False)
    remaining = 64 * 1024 * 1024
    with urlopen(url, timeout=60) as response, tarfile.open(fileobj=response, mode="r|gz") as archive:
        for entry in archive:
            if entry.isdir():
                continue
            parts = PurePosixPath(entry.name).parts
            remaining -= entry.size
            if (len(parts) < 2 or ".." in parts or "\\" in entry.name or ":" in entry.name
                    or entry.name.startswith("/") or not entry.isfile() or remaining < 0):
                raise ValueError("unsupported archive member")
            path = root.joinpath(*parts[1:])
            path.parent.mkdir(parents=True, exist_ok=True)
            with archive.extractfile(entry) as source, path.open("xb") as out:
                shutil.copyfileobj(source, out)


def coordinate(root, name, location):
    path, line, column = location
    source = (root / path).resolve()
    if not source.is_relative_to(root) or line < 1 or column < 0 or not name:
        raise ValueError(f"bad coordinate {location}")
    lines = source.read_bytes().split(b"\n")
    if line > len(lines) or not lines[line - 1][column:].startswith(name.encode()):
        raise ValueError(f"expected {name} at {location}")
    return [path, sum(len(row) + 1 for row in lines[:line - 1]) + column]


def run(binary, root, cases, trust):
    probes = []
    for name, site, _, _ in cases:
        coordinate(root, name, site)
        path, line, column = site
        probes.append(dict(name=name, path=path, line=line, column=column))
    if not probes or len({tuple(case[1]) for case in cases}) != len(probes):
        raise ValueError("empty or duplicate probes")
    env = dict(os.environ, REVIEWABLE_AUDIT_ROOT=str(root))
    env.pop(TRUST, None)
    if trust:
        env[TRUST] = str(root)
    command = [binary, "--ignored", "--nocapture", "--exact", "symbols::audit::measure"]
    output = subprocess.check_output(command, env=env, cwd=BASE, input=json.dumps(probes), text=True)
    return json.loads(next(line[6:] for line in output.splitlines() if line.startswith("AUDIT ")))


def score(row, target, access):
    if row["ambiguous"]:
        return "ambiguous"
    if row["target"] != target:
        return "missing" if row["target"] is None else "wrong"
    if access and row["access"] != access:
        return "reference"
    # A caller can both call and pass a function, yielding one Direct edge.
    # In that case the access at this specific span distinguishes the pass.
    if (access == "call" and row["edge"] != "Direct") or (access == "value" and not row["edge"]):
        return "edge"
    return "pass"


def measure(binary, root, label, fixtures, project=None, trust=False):
    if project:
        files, digest = inventory(root)
        if digest != project["digest"]:
            raise ValueError(f"{label} archive differs from {project['commit']}")
    cases = json.loads(fixtures.read_text(encoding="utf-8"))
    targets = [coordinate(root, name, to) if to else None for name, _, to, _ in cases]
    report = run(binary, root, cases, trust)
    paths = set(report.pop("paths"))
    if project:
        expected = {p for p in files if p.endswith("." + project["extension"])}
        if not expected or not expected <= paths:
            raise ValueError(f"{label} incomplete index, missing {len(expected - paths)} files")
        report.update(project=project, files=len(expected))
    for phase in (["syntax", "lsp"] if trust else ["syntax"]):
        result = report[phase]
        for row, case, target in zip(result["rows"], cases, targets, strict=True):
            row.update(case=case, expected=target, outcome=score(row, target, case[3]))
        counts = Counter(row["outcome"] for row in result["rows"])
        result["outcomes"] = counts
        print(f"{label:13} {phase:7} {counts['pass']:>2}/{len(cases):<2}",
              " ".join(f"{k}={v}" for k, v in sorted(counts.items()) if k != "pass"))
        if phase == "lsp":
            linked = sum(bool(row["server_location"]) for row in result["rows"])
            hovered = sum(row["hover"] == "available" for row in result["rows"])
            print(f"  {result['server']} returned {linked} local links and {hovered} hovers on these cases")
    return report


def regressions(before, after):
    """Require an identical corpus and fail on a lost pass even if the total improved."""
    if before.keys() != after.keys():
        raise ValueError("different projects")
    lost = 0
    for label, old in before.items():
        new = after[label]
        if old.get("project") != new.get("project") or ("lsp" in old) != ("lsp" in new):
            raise ValueError(f"{label} project or trust mode changed")
        for phase in ("syntax", "lsp"):
            if phase not in old:
                continue
            for a, b in zip(old[phase]["rows"], new[phase]["rows"], strict=True):
                if a["case"] != b["case"] or a["expected"] != b["expected"] or a["byte"] != b["byte"]:
                    raise ValueError(f"{label} probes changed")
                if a["outcome"] != b["outcome"]:
                    print(label, phase, b["case"][1], a["outcome"], "->", b["outcome"])
                regression = a["outcome"] == "pass" and b["outcome"] != "pass"
                if phase == "lsp":
                    for field in ("server_location", "hover"):
                        if a[field] == b[field]:
                            continue
                        print(label, phase, b["case"][1], field, a[field], "->", b[field])
                        if field == "server_location" and a[field] is not None:
                            regression = True
                        if field == "hover" and a[field] == "available":
                            regression = True
                lost += regression
    return lost


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--fetch", type=Path, help="download pinned archives here and measure syntax")
    mode.add_argument("--corpus", type=Path, help="reuse pinned archives offline")
    mode.add_argument("--local", type=Path, help="syntax only for a custom set of cases")
    mode.add_argument("--trusted-local", type=Path, help="allow project tools and the matching server in this local directory")
    parser.add_argument("--cases", type=Path, help="required for either local mode")
    parser.add_argument("--manifest", type=Path, help="use another set of pinned projects")
    parser.add_argument("--project", action="append", help="restrict pinned projects")
    parser.add_argument("--baseline", type=Path, help="compare an earlier JSON report and fail on lost passes")
    parser.add_argument("--binary", type=Path, help="use an existing lib test executable")
    parser.add_argument("--output", type=Path, help="save detailed JSON locally")
    parser.add_argument("--strict", action="store_true", help="fail if any case misses its expectations")
    args = parser.parse_args()
    local = args.trusted_local or args.local
    if bool(local) != bool(args.cases) or (local and (args.project or args.manifest)):
        parser.error("use --cases only with a local directory and --project only with pinned inputs")
    baseline = json.loads(args.baseline.read_text(encoding="utf-8")) if args.baseline else None
    binary = str(args.binary.resolve()) if args.binary else build()
    if local:
        reports = {"local": measure(binary, local.resolve(), args.cases.stem, args.cases,
                                    trust=args.trusted_local is not None)}
    else:
        reports = {}
        manifest = args.manifest or FIXTURES / "projects.json"
        projects = json.loads(manifest.read_text(encoding="utf-8"))
        if not projects:
            parser.error("empty manifest")
        for label in args.project or projects:
            if label not in projects or not label.isalnum():
                parser.error(f"invalid project {label}")
            project = projects[label]
            root = (args.fetch or args.corpus).resolve() / label
            if args.fetch:
                fetch(root, project)
            reports[label] = measure(binary, root, label, manifest.parent / f"{label}.json", project)
        for extension in sorted({report["project"]["extension"] for report in reports.values()}):
            totals = Counter()
            for report in reports.values():
                if report["project"]["extension"] == extension:
                    totals.update(report["syntax"]["outcomes"])
            print(f".{extension:<8} {totals['pass']}/{totals.total()} passed")
    lost = regressions(baseline, reports) if baseline is not None else 0
    if args.output:
        args.output.write_text(json.dumps(reports, indent=2) + "\n", encoding="utf-8")
    if lost or args.strict and any(set(report[phase]["outcomes"]) != {"pass"} for report in reports.values()
                           for phase in ("syntax", "lsp") if phase in report):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
