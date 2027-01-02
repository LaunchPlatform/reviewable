# Language services across six languages

## What the app uses

On a trusted checkout, Reviewable opens the indexed text on one background
connection per provider. JavaScript and TypeScript share a server. Each provider
samples up to 2,000 calls and 2,000 other uses across files. Definitions must
identify one in-project location and match a unique indexed declaration by
file, line and name. Aliases, unsupported locals and external targets can
therefore stay unresolved. Reference lists and caller paths use the index.
Reviewable does not substitute raw server references or call hierarchy results.

Hover reuses that session after indexing. Positions use UTF-16 units. Type links
require a supported typeDefinition request and a single local target with an
identifier range that appears once in the signature. Swift currently uses
signature hover only. The Before side of a diff remains syntax only.
A missing server, failed initialization or incompatible checkout leaves syntax
available. The checkout checks cover indexed files and known configuration
files. They cannot verify arbitrary transitive dependencies or toolchains.
Go uses the local toolchain with GOPROXY off. Java uses temporary workspace
data with Maven and Gradle imports and automatic builds disabled. These options
can limit dependency resolution. Project trust is still required.

For scored navigation results, see the [repeatable language benchmark](language-benchmark.md).

## Repeat the live integration check

Install the [servers](language-setup.md#optional-language-servers). Run from the
repository root on Linux with each tool on PATH.

```sh
for lang in swift python java go typescript javascript
do
    REVIEWABLE_TEST_LANGUAGE=$lang cargo test --locked --lib live_language_navigation -- --ignored --nocapture || exit 1
done
```

All six passed on Linux x86-64 with Rust 1.99.1 and default features. Each
test created a trusted fixture, queried a call after an emoji, checked the
server target and hover, applied semantic links and checked navigation and
the inverse reference. This exercises the worker and index. It does not
test a graphical session or establish accuracy on large workspaces.

## Syntax corpus and independent protocol checks

The syntax findings below use [the loop audit snapshot](https://github.com/LaunchPlatform/reviewable/commit/b8f6a234a5ee7bf1b5e5a9d4b12003114dde25e4)
and its [pinned inputs and extraction method](https://github.com/LaunchPlatform/reviewable/blob/b8f6a234a5ee7bf1b5e5a9d4b12003114dde25e4/docs/loop-audit.md).
The syntax samples are leads for further fixes. None of the seven downloaded
repositories ran under a language server. The individual protocol results
below come from separate trusted fixtures and include requests outside the app.

## Java and Go outside loops

I checked selected use sites against declarations by source path and name byte, then matched the inverse reference span and occurrence mark. A highlight means a syntax color was present. These samples test the syntax index after the loop patch, independently of live server probes. They are deliberately targeted, not estimates of overall accuracy.

- **JavaPoet** at `b9017a9503b76e11b4ad4c1a9f050e2d29112cb0`. In AnnotationSpec.java, 16 of 21 expected targets matched across static imports, types, fields, parameters, locals, varargs and calls. Of those 16, 13 had both a matching inverse reference and occurrence mark. All 21 received syntax colors. Four jumps were wrong. Lines 51 and 52 resolve builder fields to the outer class. Line 201 resolves the nested builder's field to line 47 instead of 196. Line 205 points to the enclosing overload at 204 and records a false recursive call. Its second argument is a CodeBlock, selecting line 208. Unqualified members at 209 lacked a target. The two calls to emitAnnotationValues at 64 and 81 form a correct two-site edge. Five calls from that method to CodeWriter.emit incorrectly produce an edge back to AnnotationSpec.emit.
- **Chi** at `7a71d40988a63728d8a700c0667325ed29fd3933`. In context.go, 18 of 19 local targets matched, each with a corresponding inverse reference span and mark. All 19 received syntax colors. The receiver call rctx.URLParam at 18 remained unresolved (method at 124). URLParam → URLParamFromCtx → RouteContext had one site per hop. Separately, all eight qualified context.Context types across the repository linked incorrectly to chi.Context at context.go line 45. At line 25, only the return type is local. The parameter belongs to Go's standard library.

The shared risk is a plausible same-name target outside the correct receiver or package. Preserve qualifier and receiver evidence for definitions, references and call edges. Test those three outputs against one another and require an unresolved result where the only available target is incompatible.

### Live protocol checks

I ran standalone stdio clients on trusted synthetic single-file projects on Linux x86-64. No downloaded project was built or opened in a server. These checks establish server behavior separately from Reviewable integration. Java used Eclipse JDT LS 1.49.0 on OpenJDK 21.0.13 with Gradle and Maven import and automatic builds disabled. Go used gopls 0.25.0 and Go 1.27.5 with module downloads disabled. Both used UTF-16 and the same parameter-use scenario after a non-BMP symbol and an accented character.

| Server | Use column in UTF-8 bytes / UTF-16 units | Definition | Type definition | References excluding declaration | Whitespace definition |
| --- | --- | --- | --- | --- | --- |
| JDT LS | 36 / 33 | parameter, line 3 | Item, line 2 | one use on line 4 | empty array |
| gopls | 23 / 20 | parameter, line 3 | Item, line 2 | one use on line 4 | null |

Both hovers identified the parameter and Item type. JDT LS returned a language-tagged MarkedString and gopls returned fenced Markdown. Both maintained these answers with an unrelated unknown type in the file. In each session the five feature requests and shutdown returned matching IDs. JDT LS emitted ServiceReady before the requests. gopls accepted the first request immediately after didOpen. No server cancellation, stale snapshot or UI interaction was exercised by this probe.

## SnapKit and Click

The syntax audit used SnapKit/SnapKit at `250529bec615066185ff328984855101820fcbee` (43 Swift files) and pallets/click at `5e7fe86fc6bc30ede57c446953a49ed45e5140aa` (91 Python files). All tracked language sources matched the exports. No project code was executed. These are observations from the loop-patch snapshot.

- **Argument labels produce false reads.** For calls passing a variable under its own name, I compared each label and value by file, line and byte column and checked reference rows by address and character span. All 39 hand-checked Swift pairs and 262 of 264 Python pairs identified via Python 3.12 AST resolved both occurrences to the same unique address and listed both in references. The label does not read the caller's variable. In `Sources/ConstraintMaker.swift:181`, columns 36 and 42 both link to the parameter on line 180. In `src/click/types.py:222`, columns 36 and 40 both link to the parameter on line 219. Only the second in each pair should be a read. The pairs are a targeted sample, not a count of all labels.
- **Scope and type checks.** In Click, 121/121 parameter uses in functions with one non-expression statement consisting of a return matched the expected parameter byte, excluding self, cls, lambdas, comprehensions and assignment expressions. The branch assignments to message in `src/click/core.py:91,96` shared a binding, with a write at 96 and a read at 101. The Context annotation at `src/click/types.py:219` found `core.py:239`. In SnapKit, LayoutConstraintItem at `Sources/ConstraintMaker.swift:180` found `Sources/LayoutConstraintItem.swift:31`.
- **Swift fields and guards.** In `Sources/ConstraintItem.swift:37–38`, field and parameter addresses correctly differ for target and attributes. Both field writes appear as reads. The guard bindings target1 and target2 on lines 54–55 have no jump from the condition on line 56. In `Sources/ConstraintDescription.swift`, the three guard bindings at lines 43–45 similarly have no target from their uses at lines 52–54.

### Live server probes

These were direct stdio LSP probes of synthetic standalone files on x86_64 Linux. Each file defines Box, a typed parameter box and two reads after an emoji. The client supplied a root URI, workspace folders, UTF-16 positions, initialized and didOpen, then queried the first read. No provider was enabled for the downloaded repositories. The probes do not establish application integration.

| Server | Definition and hover | Type definition | References with includeDeclaration false |
| --- | --- | --- | --- |
| Pyright 1.1.414 with `pyright-langserver --stdio` | Correct parameter and Box at UTF-16 (3,22) | Box declaration | Returned the parameter and the second read, omitted the queried read |
| SourceKit-LSP from Swift 6.1.2 | Correct parameter with zero-width range and Box at UTF-16 (2,18) | Not advertised, method not found (-32601) | Empty on the standalone file |

Check both boolean and object capabilities. Swift needs a writable module cache. A read-only home caused standard library loading to fail until HOME and XDG_CACHE_HOME pointed to writable directories. Keep syntax references available and validate server ranges against the indexed source, including declaration filtering.

## TypeScript and JavaScript

Independent LSP probes used typescript-language-server 6.1.0 over stdio, Node 24.22.3 and TypeScript 5.9.3 via initializationOptions.tsserver.path. The first initialize with TypeScript 7.1.2 failed with -32603 (missing tsserver.js). Separate synthetic JS and TS workspaces used ES2022, allowJs, checkJs, no ambient types and didOpen version 1. No server accessed downloaded projects. These are external checks, separate from Reviewable integration.

Both sessions negotiated default UTF-16. All 16 requests after initialization returned results, with IDs 2–5 and 6–9 respectively for definition, hover, typeDefinition and references. Zero-based positions follow. After the prefix `/* 🐝é */ ` (13 bytes, 9 scalars, 10 UTF-16 units), item at (2,10) jumped to (1,6), hovered as const item: Marker over columns 10–14, and opened Marker at (0,6) for typeDefinition. The loop use entry at (3,30) jumped to (3,11) with the same type. All four references results included the declaration despite includeDeclaration=false, returning three locations for item and two for entry. Filter by exact declaration range before comparing use counts. Both sessions shut down cleanly.

Hand checks of frozen syntax results (one-based lines) found the following.

- **mitt** — src/index.ts correctly separated callback parameters at 109→108 and 118→117. Parameter all at 47 has nine references, including a write and read at 52 and shorthand at 58. All 32 Events tokens (3 generic declarations at 18, 23 and 46 plus 29 uses) instead jump to test/index_test.ts:27 and pollute its references. All 12 Key uses and six T uses lack targets. Index generic parameters with declaration-specific scopes before repository fallback.
- **ky** — source/utils/merge.ts imports isObject and isNonArrayObject at 4, with calls at 21 and 65 resolving to source/utils/is.ts:2 and 5. Reference roles distinguish imports and calls. Rest argument sources at 70 resolves to 63 and deepMerge to 498. At 24 the local value resolves to 20 and the member .value to 11. Both Options annotations at 63 remain ambiguous with a test augmentation.
- **nanoid** — index.js correctly identifies three fillRandom calls at 22, 143 and 156 across two caller edges, and the two customRandom calls at 99 and 105 share one direct edge. At those same two sites random resolves to 15 but both callback passes appear as reads with no value edge. Arrow parameter str at 111 resolves to 110. The defaultSize uses at 43 and 60 resolve to 26, while the one at 130 resolves to 93.

## Shared work to prioritize

1. Give each grammar a small set of tests for bindings, labels, generic parameters,
   qualified names, overloads and callbacks. Verify the exact declaration and
   exclude a plausible wrong target in each fixture.
2. Record the source byte range, display columns and UTF-16 position together.
   Test navigation, the inverse reference, the occurrence mark and the caller
   edge against that same identity. Include a character outside the BMP.
3. Keep syntax and server observations separate. Log capability, query budget,
   request ID and final match decision in an audit harness. Normalize declaration
   ranges before comparing server references. The observations above show why
   a raw count or a unique result alone is insufficient.

## Additional server checks

See [syntax samples](extended-grammars.md) for the pinned archives. Use syntax
only for untrusted code. MSBuild, Kotlin project import and Ruby bundle setup
can run project tools, write files and access the network. Reviewable asks
MSBuild to place artifacts in a temporary directory. Projects can override
that setting. If tracked language inputs change, semantic results are discarded.

The ignored live_language_navigation test exercises the real provider on a
temporary, trusted project. Set REVIEWABLE_TEST_LANGUAGE to c, cpp, csharp,
kotlin or ruby and run
`cargo test --lib live_language_navigation -- --ignored --nocapture`.
All five passed on Linux with clangd 17, csharp-ls 0.27 and .NET 10,
kotlin-language-server 1.3.13, and Ruby LSP 0.26.11. The Ruby test passed with the gem's standard executable. Reviewable sets
BUNDLE_GEMFILE to the project's Gemfile or a temporary empty one for
standalone sources to skip automatic bundle composition. The fixture covers
an instance method. The initial top-level method probe had no usable hover.
The tests check definition and hover after an emoji, then the inverse site
in Reviewable. They do not establish full project import or type coverage.
Ruby can negotiate UTF-8, other servers use UTF-16. Servers that advertise
only definition or hover receive just the supported requests.
