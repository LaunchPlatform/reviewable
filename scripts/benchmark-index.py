"""Compare Reviewable indexing runs. Requires Python 3.10+ and psutil."""
import argparse
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

import psutil


def build(debug):
    command = ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json-render-diagnostics"]
    if not debug:
        command.append("--release")
    output = subprocess.check_output(command, cwd=Path(__file__).resolve().parents[1], text=True)
    for line in output.splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "reviewable":
            return item["executable"]
    raise RuntimeError("missing Reviewable test executable")


def measure(binary, env, timeout=360):
    transfers = {}
    # Sample the whole process tree, including rust-analyzer and Cargo.
    cpu = {}
    peak = 0
    test = "ui::pulls::analysis::benchmark::measure_pr" if "REVIEWABLE_BENCH_OID" in env else "ui::app::benchmark::measure_open"
    command = [binary, "--ignored", "--nocapture", "--exact", test]
    with tempfile.TemporaryFile() as log, subprocess.Popen(command, env=env, stdout=log) as proc:
        root = psutil.Process(proc.pid)
        start = time.perf_counter()
        while proc.poll() is None:
            rss = 0
            try:
                processes = [root, *root.children(recursive=True)]
            except psutil.NoSuchProcess:
                break
            for child in processes:
                try:
                    times = child.cpu_times()
                    cpu[child.pid] = times.user + times.system
                    rss += child.memory_info().rss
                    if hasattr(child, "io_counters"):
                        io = child.io_counters()
                        transfers[child.pid] = io.read_bytes + io.write_bytes
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    continue
            peak = max(peak, rss)
            if time.perf_counter() - start > timeout:
                for child in reversed(processes):
                    try:
                        child.kill()
                    except psutil.NoSuchProcess:
                        pass
                raise TimeoutError((cpu, transfers, peak))
            time.sleep(0.02)
        status = proc.wait()
        wall = time.perf_counter() - start
        log.seek(0)
        output = log.read().decode(errors="replace")
        if status or "BENCH " not in output:
            raise RuntimeError(output)
        row = json.loads(output.split("BENCH ", 1)[1].splitlines()[0])
    row.update(io_bytes=sum(transfers.values()) if transfers else None, cpu_s=sum(cpu.values()), avg_cores=sum(cpu.values()) / wall,
               peak_rss_mib=peak / 2**20, process_s=wall)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="fixed checkout to measure")
    parser.add_argument("--threads", type=int, nargs="+", default=[1, 0], help="0 selects automatic")
    parser.add_argument("--ra-threads", type=int, help="override only the analyzer worker count")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--trust-rust", action="store_true", help="allow rust-analyzer and Cargo in this trusted checkout")
    parser.add_argument("--debug", action="store_true", help="use an unoptimized test build")
    parser.add_argument("--output", type=Path, help="save per-run JSON")
    parser.add_argument("--pr-head", help="full trusted commit ID to replay through the PR tree and snapshot")
    parser.add_argument("--timeout", type=int, default=360)
    parser.add_argument("--binary", type=Path, help="use a prebuilt lib test executable")
    args = parser.parse_args()
    if args.ra_threads is not None and not 0 <= args.ra_threads <= 64:
        parser.error("choose 0 to 64 analyzer workers")
    if args.timeout <= 0:
        parser.error("timeout must be positive")
    if not args.root.is_dir() or args.runs < 1 or not all(0 <= n <= 64 for n in args.threads):
        parser.error("choose a directory, positive run count and thread counts from 0 to 64")
    binary = str(args.binary.resolve()) if args.binary else build(args.debug)
    rows = []
    phases = ["cold", "warm"] + (["warm+rust"] if args.trust_rust else [])
    print("workers phase      elapsed   cpu_s   cores  peak_MiB  files symbols queries links")
    for run in range(args.runs):
        for n in args.threads:
            with tempfile.TemporaryDirectory() as cache:
                for phase in phases:
                    env = dict(os.environ, REVIEWABLE_BENCH_ROOT=str(args.root.resolve()),
                               REVIEWABLE_BENCH_CACHE=cache, REVIEWABLE_INDEX_THREADS=str(n),
                               REVIEWABLE_RA_THREADS=str(n if args.ra_threads is None else args.ra_threads),
                               REVIEWABLE_BENCH_TRUST_RUST=str(int(phase == "warm+rust")))
                    env.pop("REVIEWABLE_BENCH_OID", None)
                    # Reclaim the snapshot even when a deadline kills the test process.
                    if args.pr_head:
                        env["REVIEWABLE_BENCH_OID"] = args.pr_head
                        with tempfile.TemporaryDirectory() as scratch:
                            env.update(TMP=scratch, TEMP=scratch, TMPDIR=scratch)
                            row = measure(binary, env, args.timeout)
                    else:
                        row = measure(binary, env, args.timeout)
                    row["ra_threads"] = int(env["REVIEWABLE_RA_THREADS"])
                    row["revision"] = args.pr_head
                    row["window"] = env.get("REVIEWABLE_RA_WINDOW", "auto")
                    row["pr_toolchain"] = env.get("REVIEWABLE_PR_TOOLCHAIN", "auto")
                    row.update(run=run + 1, threads=n, phase=phase, debug=args.debug,
                               priming=env.get("REVIEWABLE_RA_PRIME", "auto"),
                               query_limit=env.get("REVIEWABLE_RA_QUERY_LIMIT", "0"))
                    rows.append(row)
                    print(f"{n or 'auto':>7} {phase:9} {row['elapsed_s']:7.3f} {row['cpu_s']:7.2f}"
                          f" {row['avg_cores']:7.2f} {row['peak_rss_mib']:9.1f} {row['files']:6}"
                          f" {row['symbols']:7} {row['queries']:7} {row.get('links','-'):>5}", flush=True)
    if args.output:
        args.output.write_text(json.dumps(rows, indent=2) + "\n", encoding="utf-8")
    coverage = ("files", "symbols", "queries", "skipped", "truncated")
    if len({tuple(r[k] for k in coverage) for r in rows}) != 1:
        raise SystemExit("Index coverage changed between samples. Inspect the results.")
    if rows[0]["truncated"] or rows[0]["skipped"]:
        print("Warning: index truncated or files skipped. See the JSON counts.")
    for phase in phases:
        group = [r for r in rows if r["phase"] == phase]
        keys = ("links", "applied")
        if len({tuple(r.get(k) for k in keys) for r in group}) != 1:
            raise SystemExit(f"{phase} coverage changed between runs. Inspect the samples.")
        for n in args.threads:
            samples = [r for r in group if r["threads"] == n]
            fields = ["elapsed_s", "cpu_s", "avg_cores", "peak_rss_mib", "syntax_s"]
            if phase == "warm+rust":
                fields.extend(["load_s", "queries_s", "apply_s"])
            if all("hover_s" in r for r in samples):
                fields.append("hover_s")
            summary = " ".join(f"{key}={median(r[key] for r in samples):.3f}" for key in fields)
            print(f"{phase} median ({n or 'auto'} workers) {summary}")


if __name__ == "__main__":
    main()
