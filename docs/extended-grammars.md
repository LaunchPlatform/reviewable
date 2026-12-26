# Syntax coverage for C, C++, C#, Kotlin and Ruby

The built-in registry keeps `.c` and `.h` on the C grammar. C++ headers use
`.hpp`, `.hh`, `.hxx` or `.ipp`. Source extensions are `.cpp`, `.cc` and
`.cxx` for C++, `.cs` for C#, `.kt` and `.kts` for Kotlin, and `.rb`,
`.rake` and `.gemspec` for Ruby. The C++ highlight query supplements the C
query. Kotlin uses a local query because its grammar crate omits one.

## Syntax sample

The [manifest](../scripts/language-audit/extended.json) pins five public
archives and the digest of each extracted file set. On Linux x86-64 with Rust
1.99.1 and default features, a separate parser pass over every file with the
listed suffix counted the following. The projects were untrusted. No project
dependencies, build steps or language servers were used.

| Project | Suffix | Grammar version | Files | Files with parse errors | Functions |
| --- | --- | --- | ---: | ---: | ---: |
| cJSON | c | 0.24.2 | 76 | 33 | 726 |
| Snappy | cc | 0.23.4 | 11 | 3 | 194 |
| Command Line Parser | cs | 0.25.1 | 190 | 0 | 929 |
| Timber | kt | 1.1.0 | 7 | 0 | 217 |
| Sinatra | rb | 0.23.1 | 147 | 0 | 899 |

For each file, parse with the registered grammar and count the file once if
the root reports a syntax error. Run the grammar's highlight queries, then
`extract_tree` and `publish` and count symbols marked `KIND_FN`, including
declarations. All 431 files produced highlight captures. No extraction reached
its symbol or reference limit. Parser recovery retains usable subtrees, so
individual C and C++ files can still have gaps.

## Navigation checks

Run `cargo test --locked --lib extended_grammars` to check direct call edges,
parameter and local definitions, inverse references, highlighting and unknown
receiver rejection in small fixtures, including C# conditional calls such as
`other?.Ping()`. Run `cargo test --locked --lib ruby_occurrences` to check the
media wildcard, interpolated identifiers and literal text.

The model tests in `cargo test --locked -p reviewable-model` also check the
scope of C++ range loops, C# foreach variables, Kotlin for loops and Ruby
block parameters. C++ and Kotlin reads in the collection expression keep the
outer binding. Inside the body the loop binding wins. After the body the
outer binding is visible again. Ruby tests cover a `do` block shadowing a
method parameter. C# checks that the iteration variable has no target after
the loop. These tests compare both the lookup and the published reference
target for each read.

With the separate audit runner installed in the same checkout, run the
command with a fresh corpus directory. Replace `--fetch` with `--corpus`
for subsequent offline runs.

```sh
python3 scripts/audit_languages.py --manifest scripts/language-audit/extended.json --fetch /tmp/reviewable-extended --output /tmp/extended-report.json
```

The hand-selected examples next to the manifest use one-based lines and
zero-based UTF-8 byte columns. For example, Snappy's `len` at line 117
should lead to the parameter on line 116. Sinatra's `preferred_type` at line 48
should record a call to the method on line 51. The fixture counts measure these
specific outcomes. They cannot estimate whole-project accuracy.

All 24 sampled uses reached the expected definition and reference access,
including seven direct calls. Five cases passed for each of C, C++, C# and
Kotlin, and four passed for Ruby. All 24 locations had syntax color and
occurrence marks. Initially all four Sinatra checks lacked marks because the
Rust comment scanner read `/*` inside Ruby's `'*/*'` media wildcard as a
block comment opener. Precise Ruby lookups now use indexed definition and
reference spans, including expressions inside string interpolation.

In Snappy, preprocessor branches led the C++ parser to mark the outer
namespace in `snappy.cc` as an error. Skipping the entire subtree initially
lost all five cases, including a call that resolved to an unrelated function
in `snappy_unittest.cc`. The C++ extractor now visits intact function and
namespace definitions immediately inside that error. It skips the damaged
wrapper and its loose identifiers.

The syntax index does not infer arbitrary receiver types or expand macros.
C++ template specializations, C# generic invocations, Kotlin extension
receivers and Ruby's implicit argumentless sends may lack a call edge.
