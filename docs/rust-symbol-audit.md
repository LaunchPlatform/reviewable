# Rust symbol audit of Reviewable

The reported hover depends on standard library sources. On the reviewed revision,
rust-analyzer returned `let mut event: Option<HoverToolbarEvent>` at the declaration
and its uses with a working sysroot. Disabling the sysroot reproduced the unknown
type even with cached crates. This reproduces the symptom. It does not establish
the configuration on the reporting machine. See [Rust type hover](../README.md#rust-type-hover)
for setup and [the audit skill](../.agents/skills/symbol-audit/SKILL.md) for the procedure.

## Baseline and coverage

All line numbers refer to [ad7dcba](https://github.com/LaunchPlatform/reviewable/tree/ad7dcba),
the merge of #155. The corpus contains all 214 tracked Rust files under `src/`,
`reviewable-model/` and the root `build.rs`, including tests, stories and inactive
platform branches. The demo snapshots and separate code-model experiment are outside
the application workspace. Linux, Rust 1.99.1, matching rust-src, cached dependencies
and the application's all-feature, offline analyzer configuration were used.
Procedural macros and build scripts stayed disabled for analysis.

Tree-sitter Rust 0.24.2 supplied 327,194 name occurrences with 11,635 distinct
spellings. The walk included identifier leaves, shorthand and field identifiers,
type identifiers and `self`, `super`, `crate`. It excluded 40,694 enclosing scoped
nodes that repeated their children. Occurrences were joined by file and byte
position, converting to UTF-16 for the server and character columns for reference
rows. One interrupted hover on `icon_w` was rerun and returned `f32`.

The syntax pass built an uncached Reviewable index from a frozen copy. It queried
`resolve_at_byte` at every occurrence, enumerated 45,341 indexed symbols, collected
127,864 reference rows and walked all 5,248 indexed function addresses. The server
pass queried hover and definition separately for each occurrence. These are backend
measurements. A server reply does not guarantee a visible or correct toolbar action.
Type-definition links were sampled, including the screenshot's variables.

| Check | Observed before changes |
| --- | --- |
| Analyzer hover | 325,375 fenced replies without an explicit unknown marker, 1,810 empty replies, 9 explicit unknowns |
| Definitions at 150,843 uses with one in-project server destination matching an indexed name position | 121,278 unique matches, 16,548 ambiguous, 7,917 missing, 5,100 different unique destinations |
| Reference membership at the same uses | 116,791 listed under the expected address, 2,596 listed only elsewhere, 31,456 absent |
| Other definition replies | 45,418 pointed at the queried position, 27,876 internal targets outside the exact indexed positions, 95,673 external, 4,443 multiple, 2,941 empty |
| Call graph | 9,585 distinct caller-target edges, including 56 value-only edges. 3,573 functions had incoming paths |
| Direct calls and simple callback arguments with one server target at a project function | Of 14,997 sites, 12,072 matched, 2,860 lacked an edge and 65 selected another target |
| External call and argument sites | 295 of 38,666 had a local edge, including 286 scoped direct calls |

Disagreements are leads. The syntax model has no compiler, some identifiers have
two roles, macros can map to a different source position and the UI caps long
lists. For instance, 7,071 external server destinations also had a unique local
syntax result. These need inspection before treating them as false jumps.
Call checks joined source spans to enclosing and destination function name bytes.
The inventory included 55,614 direct calls and 19,300 potential callback arguments.
Only sites with comparable server answers entered the call counts above.

## Type display and project lifetime

| Evidence | Expected | Before | Result or limitation |
| --- | --- | --- | --- |
| `src/ui/hover_toolbar.rs` 69–79, 108, 142, 155 | `ctx` is `&Context`, `pointer` is `Option<Pos2>`, `type_action` and mutable `event` are `Option<HoverToolbarEvent>` | All resolved in the prepared project. With the sysroot disabled only `ctx` of these four resolved | The unannotated binding still needs standard library inference. The baseline reference list correctly contained writes on 108 and 142 and reads on 142 and 155 |
| Same file, 65–68, empty dependency cache | Preserve the explicit `ui` annotation and usable nominal type headers | Unknown dependency types hid the signature, including otherwise known declarations with unknown members | #184 recovers an exact annotation from a unique snapshot definition and labels it as declared. It also preserves known nominal headers. No invented links or guesses for destructured bindings |
| PR snapshot after initial project load | Cargo metadata stays readable for late analyzer reloads | On Unix the manifest disappeared. The analyzer reported a failed workspace reload even though cached hovers still worked | #185 keeps the filtered snapshot until server exit. This extends temporary disk use. Normal GUI shutdown allows 500 ms for cleanup. Crashes or slow shutdown can leave files behind |
| `reviewable-model/src/model.rs` 586–587 and `tree.rs` 279–280 | Concrete archived types | Four `archived` hovers returned `&{unknown}` | Generated types depend on derives. Macro execution stays disabled |
| `src/git/oxide.rs` 795, 799 and `src/git/tests.rs` 1737, 1739 | A receive error and a string | Two `err` and three `message` occurrences contained `{unknown}` | Open analyzer inference gaps. Neither has a written local annotation |
| `reviewable-model/src/cache.rs` 315–325 and `src/ui/app/jobs.rs` 1098 | Inactive branches may lack answers | No reply on Windows-only `pending` or the inactive `dir` | Configuration-dependent. Of all empty replies, 558 were in token trees, 532 in lifetimes and 310 in attributes |

## Navigation, references and caller paths

| Evidence | Expected | Before | Result |
| --- | --- | --- | --- |
| `src/ui/type_hover.rs` 94–95, `src/settings.rs` 244, `src/search.rs` 372 | Initializer reads use the previous binding | The new binding captured its own initializer | #182 restores the earlier declarations on lines 80, 79, 243 and 364 respectively |
| Tuple-struct patterns, let-else and loop iterables | Only bind introduced variables, after successful matching | Constructors such as `Some` became locals. Failure arms and iterables could see the new name | #182 narrows visibility and declaration spans and preserves explicit uppercase binders |
| `src/ui/pulls/document.rs` 120 and `src/ui/app/nav.rs` 1835, 1951 | Value edges to `parse_unified` and `selected_path` | Qualified callback arguments were dropped | #183 restored the three caller sites. Also tested repeated `super`, module aliases and turbofish calls |
| `src/ui/hover_toolbar.rs` 73 and 185 | Both `HoverToolbarEvent::Retry` arguments are reads | Missing from the variant's reference list | #183 restored both reads and guards qualified constants against callback classification |
| `reviewable-model/src/cache.rs` 292, 300 | No project edge for standard library `fs::read` or `SystemTime::now` | Edges led to `src/highlight/blob.rs` and `src/github/auth.rs` | #186 checks the owner and suppresses incompatible guesses |
| `src/analysis/hover/targets.rs` 99 and `src/ui/app/mod.rs` 523, 567, 573 | Bare calls inside methods reach free helpers | False recursion into the enclosing method | #186 separates bare helpers from methods and checks narrower imports |
| `src/ui/tabs.rs` 452, `navigate_with_span` | Report when callers of `navigate` are omitted | Only three of eleven were retained silently | #187 detects a fourth eligible caller. The baseline had 663 functions missing this warning |

The #182 check examined published model sites in all 213 Rust files under the two
source trees. Reads linked to a binding during its own initialization fell from
381 to zero. Of these, 347 now resolve to earlier scoped bindings. The remaining
34 include module qualifiers and fields that require project resolution. False
locals inside tuple-struct constructor paths fell from 747 to zero. These counts
measure two specific invalid patterns, not all resolution errors.

## Further work

- At `reviewable-model/src/address.rs` 201, the syntax lookup on `name` chose
  `Segment::name` in the same file. The receiver requires `PackedSym::name`.
  Same-file priority is insufficient evidence for a field owner.
- At `src/ui/hover_toolbar.rs` 45, the qualified type `type_hover::Phase` remained
  ambiguous with `timing::Phase`. At 53, `Self::Ready` lacked the expected variant
  jump. At 172 the imported `Definition` variant led to the model's unrelated enum.
- At 448 in that file, `top.info()` had no syntax caller edge to `Header::info`.
  Unknown receiver types should remain unresolved until there is enough evidence.
  Receiver calls accounted for 2,360 of the 2,860 missing baseline sites.
- Nested source annotations with comments are conservatively skipped by #184.
  Bare uppercase names in refutable patterns still use a heuristic. An explicit
  binder such as `mut X` is covered by the tests.

## Reproduction and review

Use [the audit procedure](../.agents/skills/symbol-audit/SKILL.md) with a clean
copy of the baseline. Keep the server and the syntax observer on that same
revision. For each syntax symbol record its name byte and address, collect
`references_for_address`, and retain the `call_graph.edge_spans` before display
limits. Build expected edges independently from Tree-sitter call expressions,
their enclosing functions and the server's single definition ranges. For the
hover setup matrix, repeat with an empty Cargo cache and separately with
`cargo.sysroot` set to null. A disabled sysroot is a controlled simulation.

The fixes are split by cause. Review #182 before #183 and #183 before #186.
The type fallback (#184), workspace lifetime (#185) and path display (#187)
can be reviewed independently. Adversarial review added regressions for uppercase
bindings, pattern spans, external aliases, qualified constants, annotated types
containing comments, pending cleanup at exit, block imports, same-line callers
and production callers omitted behind tests.
