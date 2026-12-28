# Measuring Rust enrichment

Freeze a trusted revision before changing either the index or the server.
Keep the export, inventory and diagnostic output private, outside the checkout.
Use the pinned Rust toolchain with rust-src and rust-analyzer installed. Fetch
the locked dependencies first. The independent pass needs Python with
tree-sitter 0.27.0 and tree-sitter-rust 0.24.2.

```bash
set -eo pipefail
cargo fetch --locked
run=$(mktemp -d)
export REVIEWABLE_AUDIT_ROOT="$run/source" REVIEWABLE_ORACLE="$run/uses.jsonl"
mkdir "$REVIEWABLE_AUDIT_ROOT"
git archive 0f51a9281890982083294ef4d9d28e3309487f01 | tar xf - -C "$REVIEWABLE_AUDIT_ROOT"
export CARGO_NET_OFFLINE=true REVIEWABLE_CACHE_DIAGNOSTICS=1
timeout 600 python3 scripts/rust-oracle.py --trusted-root "$REVIEWABLE_AUDIT_ROOT" > "$REVIEWABLE_ORACLE"
unset REVIEWABLE_AUDIT_TRUSTED_ROOT REVIEWABLE_RA_QUERY_LIMIT
probe() {
    cargo test --locked symbols::audit::rust_coverage -- --ignored --nocapture
}
probe
export REVIEWABLE_AUDIT_TRUSTED_ROOT="$REVIEWABLE_AUDIT_ROOT"
probe
REVIEWABLE_RA_QUERY_LIMIT=0 probe
```

Reuse the **same** archive and JSONL on both builds. The last two runs
exercise the same scheduling policy on master. A positive limit is a
diagnostic override. The syntax pass does not start a server. Trust applies
only to the specified local source tree. The server uses offline Cargo,
all features, no build scripts, no procedural macros and no check on save.

The Python pass walks function declarations and identifier leaves in the
three workspace crates, including tests and stories. It excludes the demo and
separate experiment. It inverts LSP references from declarations, independent
of Reviewable's query selection and definition responses. A comparable use
must have one same-spelling declaration at an indexed function name byte.
The probe compares unique definition identity and reference list membership
(including character columns). Caller counts additionally require an indexed
enclosing function and a direct call or simple argument. A different destination
at the site counts as a disagreement even if the expected edge also exists.

This is a function-use sample, not a census of all language features.
References and definitions share rust-analyzer's model. Inactive code,
macro tokens, renamed uses, unresolved dependencies and dynamic dispatch can
fall outside the denominator. Inspect disagreements against Rust rules before
inferring that either implementation is incorrect. Counts for no local link
include external, empty, ambiguous and unsupported responses. The difference
between local and applied includes targets without a unique indexed path,
name and line. Timing diagnostics contain aggregate counts only.

## Resource sampling

Build once with `cargo test --lib --locked --no-run --message-format=json`.
Use the executable field of the reviewable library test artifact, setting
`binary` to that path. To sample the whole process tree with psutil, run
the following in place of each probe invocation. One occupied core is 100%.
The peak covers the entire test, including scoring. The printed publication
time excludes scoring. A sum of resident sets can count shared pages twice.

```bash
python3 - "$binary" <<'PY'
import psutil, sys, time
process = psutil.Popen([sys.argv[1], "symbols::audit::rust_coverage", "--ignored", "--nocapture"])
seen = {}
peak = cpu = 0
while process.poll() is None:
    rss = usage = 0
    for child in [process, *process.children(recursive=True)]:
        try:
            rss += child.memory_info().rss
            usage += seen.setdefault(child.pid, child).cpu_percent()
        except psutil.NoSuchProcess:
            pass
    peak = max(peak, rss)
    cpu = max(cpu, usage)
    time.sleep(0.25)
print(peak // 2**20, "MiB", cpu, "%")
sys.exit(process.returncode)
PY
```
