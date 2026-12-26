# Loop variables in six languages

Reviewable baseline [23d50e6](https://github.com/LaunchPlatform/reviewable/commit/23d50e65f9ea4c5369c33960b51e020455b53480), Linux x86-64, Rust 1.99.1, locked default features. Each link pins the complete Git archive used for both passes. Tests and examples are included. These projects were untrusted. No project dependencies were installed, builds run or language servers started for them. Type hover was unavailable. The results describe syntax navigation.

| Project | Grammar | Files | Identifier occurrences | Unique | Ambiguous | No target |
|---|---|---:|---:|---:|---:|---:|
| [SnapKit](https://github.com/SnapKit/SnapKit/tree/250529bec615066185ff328984855101820fcbee) | Swift 0.7.4 | 43 | 5,896 | 2,458 | 696 | 2,742 |
| [Click](https://github.com/pallets/click/tree/5e7fe86fc6bc30ede57c446953a49ed45e5140aa) | Python 0.25.0 | 91 | 42,189 | 20,565 | 2,169 | 19,455 |
| [JavaPoet](https://github.com/square/javapoet/tree/b9017a9503b76e11b4ad4c1a9f050e2d29112cb0) | Java 0.23.5 | 39 | 21,587 | 8,535 | 4,633 | 8,419 |
| [chi](https://github.com/go-chi/chi/tree/7a71d40988a63728d8a700c0667325ed29fd3933) | Go 0.25.0 | 91 | 26,476 | 14,210 | 650 | 11,616 |
| [mitt](https://github.com/developit/mitt/tree/6b41670516ed8e8b738612f60491995470aa63b3) | TypeScript 0.23.2 | 3 | 696 | 305 | 43 | 348 |
| [Ky](https://github.com/sindresorhus/ky/tree/1feef4d0774c3704a5bf1e36f3c9f4e10367b72a) | TypeScript 0.23.2 | 99 | 55,659 | 31,087 | 9,306 | 15,266 |
| [Nano ID](https://github.com/ai/nanoid/tree/194748e3074ecf4252bde95afabf28141b83aade) | JavaScript 0.25.0 | 16 | 1,692 | 1,041 | 38 | 613 |

The table counts baseline outcomes, including declarations. A unique answer can be wrong. External names, dynamic dispatch and unsupported syntax can all produce no target. Counts use the named language extension only, even when the index also sees other languages.

## How to repeat the comparison

Follow [symbol-audit](../.agents/skills/symbol-audit/SKILL.md) in a disposable worktree. Compare the tracked file list with the indexed paths. For each snapshot, compare the symbols from an uncached index with two passes using an empty then populated cache. Reparse with the registered grammar. Walk named leaves whose kinds contain `identifier` plus `self`, `this` and `super`. Join by revision, path and half-open byte range. Use one-based lines and zero-based byte columns for resolution, character columns for reference spans.

Record role, unique address or alternatives, hover address, function toolbar eligibility, reference lookup, occurrence marks and highlight span. Invert reference lists by address. For each function inspect caller paths with and without tests, truncation and located sites for outgoing edges. Compare sampled destinations against the declaration byte. Keep raw rows local.

All 382 tracked files in scope appeared in the index, with zero grammar error or missing nodes and highlight output for every file. No file reached the 2,000-symbol ceiling. The baseline checked 4,367 function addresses and 1,370 outgoing edges. Every edge had a located site. The caller walk flagged 52 truncated results. In Ky, 129 additional references to `ky` exceeded the 500-row display cap. At `test/browser.ts` line 86, `hookErrorName` starts at byte column 68, character column 65 and UTF-16 column 66.

The temporary runner memoized the existing string and comment scan for Click and Ky. All 36,554 overlapping Ky rows matched the unmodified scanner. The audit did not verify every color, edge or individual target by hand. It did not exercise server readiness, live GUI gestures, dependency tabs, revision switching, generated-file detection or conditional compilation on these archives.

## What the loop checks found

Extract the iteration variables from the grammar separately. For each simple binding, locate unqualified body uses of the same name, excluding member keys, argument labels and nested declarations that shadow the iteration variable. Check both the path and name byte of the expected declaration. These are syntax samples. The counts exclude the declarations.

| Project | Correct before | Wrong | Ambiguous | Missing | Correct after | Exact reference spans after |
|---|---:|---:|---:|---:|---:|---:|
| SnapKit | 0 | 10 | 16 | 18 | 44/44 | 44/44 |
| JavaPoet | 0 | 65 | 35 | 38 | 138/138 | 138/138 |
| chi | 154 | 20 | 352 | 0 | 526/526 | 526/526 |
| Ky | 0 | 120 | 156 | 145 | 421/421 | 415/421 |
| Nano ID | 0 | 2 | 0 | 40 | 42/42 | 42/42 |

- In SnapKit, `Sources/Constraint.swift` line 318 sent `layoutConstraint` to an initializer in another function. It now selects line 317. A Swift `where` filter also sees the binding.
- In JavaPoet, `AnnotationSpec.java` line 103 selected a different method’s `codeBlock`. It now selects line 101. Qualified fields and method invocations have roles independent of the local.
- In chi, `context.go` line 126 now selects `k` on line 125. In `middleware/content_type_test.go` line 60 the right side of `var tt = tt` now reads the range variable on line 59. In `tree.go` line 443 assignment to `xn` is a write.
- In Ky, `source/core/Ky.ts` line 314 selected a parameter in another function. It now selects `key` on line 313. Nano ID’s `test/index.test.js` line 42 now selects `char` on line 41.
- Python reuses an existing local or binds one in the enclosing function. In Click, `src/click/types.py` line 555 correctly selects `format` on line 554 both times. No Python or mitt definition outcome changed. Mitt has no matching loops.

## Changes outside the sampled uses

The wider comparison matters because additional bindings can change unrelated destinations. In chi, 48 formerly unique answers became missing. For example, `tree_test.go` line 211 no longer selects an unrelated function’s loop variable. In JavaPoet, 753 unique answers became missing and 20 became ambiguous. These totals include declarations and uses and do not imply that every change was correct.

Java method calls now follow the receiver policy. In `AnnotationSpec.java` line 189, `out.toString()` no longer points back to the enclosing method. This also costs some useful jumps. At line 265, the receiver in `builder.addMemberForValue` has no inferred type, so the previous correct guess is gone. The syntax index still resolves unique bare functions such as `checkArgument` on line 247 and matching class-qualified calls. This is textual matching without import validation. The method change also corrects a previous test expectation. A Java local named `show` does not hide the method call `show()`.

## Shared rules and remaining gaps

1. Keep declaration ranges separate from visibility ranges. The shared helper emits the existing pattern model. Each grammar chooses when uses can see the name. Go and Swift evaluate the collection outside the new binding. JavaScript and TypeScript lexical declarations shadow the outer name during collection evaluation. Python needs its existing function scope. Cache v16 forces re-extraction. Destructured script loops, `var` hoisting, complex Swift patterns and Python comprehensions need independent fixtures.
2. Check navigation, references and marks separately. In Ky, `hook` on line 382 of `source/core/Ky.ts` used to select a function in a test. It now resolves to the loop binding, but the call is absent from its reference list. Occurrence marks matched 399/421 Ky, 43/44 SnapKit and 41/42 Nano ID uses, and every JavaPoet and chi use. Compare callable locals and interpolated strings across grammars next.
3. Give non-value tokens an explicit grammar role. For same-name label/value pairs, both tokens were listed as uses of one target in 39/39 SnapKit pairs and 262/264 Click pairs. See `Sources/ConstraintMaker.swift` line 181 and `src/click/types.py` line 222. Only the value reads the caller’s variable. A future fix should exclude labels from both reference extraction and fallback jumps.
4. Keep type parameters distinct from global types. Mitt’s `src/index.ts` line 71 still selects `Events` from `test/index_test.ts` instead of the enclosing generic parameter. Add same-spelling negatives for each namespace before extending the shared resolver.
