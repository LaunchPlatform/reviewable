# Repeatable language benchmark

Run from the repository root with Python 3.10+ and the pinned Rust toolchain.
The CLI builds the library test executable with the lockfile and runs only its
ignored audit probe. It never installs a language server.

## Pinned syntax comparison

Choose a fresh directory outside the repository for the first run. The CLI
downloads seven pinned GitHub archives without running any project code. It
checks every file's relative path and contents against a SHA-256 digest, rejects
links and requires every file of the measured extension to be indexed.

```sh
python3 scripts/audit_languages.py --fetch /tmp/language-corpus --output /tmp/before.json
# After changing Reviewable, reuse the same inputs
python3 scripts/audit_languages.py --corpus /tmp/language-corpus --baseline /tmp/before.json --output /tmp/after.json
```

The comparison exits nonzero on any lost pass, even if other cases improve.
In a trusted comparison it also flags a changed or lost server location and
a previously available hover that disappears, even when syntax still passes.
Inspect changed locations manually because a change may correct an old mistake.
Use `--strict` to require every case to pass, or repeat `--project Go` and
`--project Java` to select a subset. Use identical inputs and selections for
both runs. Keep JSON output local. It includes relative paths and symbol names.

## Trusted local projects

Only use `--trusted-local` when you trust the directory, project tooling,
dependencies and [installed server](language-setup.md#optional-language-servers).
It can execute project tools. Never enable it for unreviewed downloads. Use
`--local` with the same arguments to run syntax only. The downloaded corpus
and local modes are mutually exclusive. Keep a local checkout unchanged across
runs and record its revision, platform, dependencies and tool versions.

This example uses the real Python preview scripts from a trusted Reviewable
checkout. The copy isolates those inputs from unrelated files. It needs
Pyright on PATH.

```sh
sample=$(mktemp -d)
mkdir "$sample/scripts"
cp scripts/preview.py scripts/test_preview.py "$sample/scripts/"
python3 scripts/audit_languages.py --trusted-local "$sample" --cases scripts/language-audit/Reviewable.json --output /tmp/preview.json --strict
```

The second pass uses the application's provider, checkout verification, index
and hover client. A missing provider fails the run. A pass scores the final
navigation result, which can still come from syntax. Inspect `server_location`
for a retained local definition and `hover` for availability. The probe distinguishes empty results,
a busy queue, disconnection and timeout. Definition-only sessions retain
navigation results and report hover as unsupported. The CLI does not store hover text,
check inferred type accuracy or exercise graphical controls.

## How to extend the benchmark

Each [case file](../scripts/language-audit/Go.json) contains rows of the form
`[name, use, declaration, access]`. Each position is a relative path, one-based
line and zero-based UTF-8 byte column. For example, these two cases distinguish
an external type from the local type with the same spelling on the same line.

```json
[
  ["Context", ["context.go", 25, 30], null, null],
  ["Context", ["context.go", 25, 40], ["context.go", 45, 5], "type"]
]
```

Use one provider per local case file. A null declaration expects no target.
A null access skips role checking. Otherwise choose read, write, type, import,
call or value. The scorer checks ambiguity, exact destination file and name
byte, then inverse reference span and role. Calls and callbacks also need a
located edge from the enclosing function. A direct edge may include both kinds
of use. The report records occurrence marks, highlight coverage and character
and UTF-16 columns separately. It compares symbols and probe results across
uncached, cold and warm indexes. Reference display caps and same-line nested
functions can affect observations.

To add pinned inputs use `--manifest` with a file like
[projects.json](../scripts/language-audit/projects.json). Put each alphanumeric
project key's JSON case file beside the manifest. Compute the digest on an
independently verified clean archive with `inventory(root)[1]` in the CLI.
It hashes sorted UTF-8 relative paths, each followed by a zero byte and the
binary SHA-256 digest of that file. Run the offline scoring tests with
`python3 -B scripts/test_audit_languages.py`.

## Reference run

Linux x86-64, Rust 1.99.1, default features, cache v15 and Reviewable
`d15214d` with the test probe. The labeled cases deliberately include known
failures from the [language audit](language-services.md). They measure the
selected cases only. The seven untrusted archives had 382 files in scope.

| Language | Project | Passed | Wrong target | Missing | Ambiguous | Reference mismatch |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Swift | SnapKit | 3/7 | 1 | 2 | 0 | 1 |
| Python | Click | 3/6 | 2 | 0 | 0 | 1 |
| Java | JavaPoet | 2/7 | 2 | 2 | 1 | 0 |
| Go | chi | 4/6 | 1 | 1 | 0 | 0 |
| TypeScript | mitt | 3/7 | 3 | 1 | 0 | 0 |
| TypeScript | Ky | 4/5 | 0 | 0 | 1 | 0 |
| JavaScript | Nano ID | 4/6 | 0 | 0 | 0 | 2 |
| Total | | 23/44 | 9 | 6 | 2 | 4 |

Separately, the trusted preview script example passed 4/4 before and after
Pyright 1.1.414. Each selected call returned the expected server target line
and a hover. The provider retained 460 local links across 944 queries.
