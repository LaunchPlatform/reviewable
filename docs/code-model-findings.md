# Code model findings

19 October 2026. This measures a layout for the file model in [Addresses and the code model](design.md). The app still uses the in-memory textual index. Nothing here is the processor the product will ship.

The program is [`experiments/code-model`](../experiments/code-model). It is its own Cargo workspace, so `cargo test --workspace` at the repository root does not build it.

```bash
cargo run --release -- /tmp/reviewable-corpora
```

The argument is a directory of shallow clones. Those trees are not part of this repository. Each file under 256 KiB is parsed with [Tree-sitter](https://tree-sitter.github.io/tree-sitter/) and packed into the row layout below. The run writes one JSON summary. The numbers in this note are from that summary.

## Corpora

| Repository | Language | Commit | Files | Source | Symbols | Sites |
| --- | --- | --- | --- | --- | --- | --- |
| [ripgrep](https://github.com/BurntSushi/ripgrep/commit/3fce3b5bb0236da2df6d99672afb8a719642eca7) | Rust | `3fce3b5` | 110 | 1.9 MB | 10,630 | 64,439 |
| [serde](https://github.com/serde-rs/serde/commit/0db9b3b504bcb0a7fa9cf001429869519afd3e9a) | Rust | `0db9b3b` | 208 | 1.2 MB | 7,670 | 57,306 |
| [Django](https://github.com/django/django/commit/d430084791a61b31cecec132bce3dca19194f7f2) | Python | `d430084` | 2,930 | 18.8 MB | 131,941 | 692,158 |
| [Zod](https://github.com/colinhacks/zod/commit/680d19f7d1e042e55934209caeb79bc843b94f44) | TypeScript | `680d19f7` | 511 | 3.6 MB | 30,530 | 169,836 |
| [Express](https://github.com/expressjs/express/commit/0dee2c52c7c873498f8ed7d8ee4ddd0a04d3ada8) | JavaScript | `0dee2c52` | 141 | 0.5 MB | 8,693 | 22,723 |
| [Cobra](https://github.com/spf13/cobra/commit/adbc8813901bba65827259daa8e22ff94ec1f30e) | Go | `adbc881` | 36 | 0.5 MB | 4,040 | 19,406 |
| [Gson](https://github.com/google/gson/commit/e2292f9c9f2e07a4791827e8eea34aa7d80545d6) | Java | `e2292f9` | 264 | 2.0 MB | 12,438 | 77,533 |
| [jq](https://github.com/jqlang/jq/commit/633ae6058a05b0240c798f6b7b60d3b0a87cab8e) | C | `633ae60` | 49 | 0.8 MB | 4,052 | 26,862 |

The 256 KiB cap skipped two Django tests, `tests/admin_views/tests.py` (404,814 bytes) and `tests/migrations/test_operations.py` (302,029 bytes). Every other file in these clones was processed. Zod's longest line is 32,333 bytes, and that file stayed under the cap.

## The row

A symbol is 32 bytes: kind, role, name id, parent id, name byte, syntax span start, syntax span end, scope end, and signature end. A reference is 24 bytes. Ids are `u32`. Names live in one string pool per file. The pool for Django is 1.9 MB against 18.8 MB of source. The archive stores ranges into the Git blob. A signature shown in the UI is a slice of that blob.

Line and column stay out of the row. A newline table, four bytes per line, recovers them. Django's table is 2.1 MB for 515,002 lines. A click computes the column from the blob, including on Zod's 32 KB line.

The syntax span is the grammar node. A function's span runs from `fn` or `def` through the end of the body. A binding's syntax span is its name. The scope end is the byte where that name stops being visible, which for a binding is the end of the block. For a function, a type, or a field declaration, the scope end equals the syntax span end.

Those two ends answer different questions. Enclosure asks which syntax node contains the cursor. Name resolution asks which binding is visible there.

## Enclosure

Enclosure binary-searches symbols by syntax span start and walks parent links, at most 64 steps. The parent is the syntax node that contains the symbol. An enum variant is the parent of the fields in its body. A C prototype is the parent of its parameters. A keyword token is not a symbol. Tree-sitter uses the kind string `function` for the keyword as well as for a real node, and the walker accepts named nodes only.

On 170,640 random probes (48 per processed file), that walk matched the tightest syntax span on all but 11 probes: 9 in Zod and 2 in Cobra. The other six repositories matched on every probe.

The line index stores that tightest syntax span, one symbol per line. After bindings shrink to their names, almost every line lands on a function or a type. Ripgrep has 16 lines whose tightest symbol is a `var` and 45,016 whose tightest symbol is something else. Express has no `var` line in the index. A gutter click on a line after a `let` opens the enclosing function.

The same walk fails when the span end is the scope. Sibling bindings overlap, because each one runs to the end of the block, and the rightmost span start is often a binding that has already ended. Following its parent skips the earlier binding that still covers the byte. That happened on 10,742 of the same probes (6.3%), and on 1,265 of 6,624 probes in Express (19%). Django matched every syntax probe. The scope walk misses 4,297 of those probes.

Name resolution therefore uses the scope end and picks the tightest symbol of that name whose scope covers the use. A single other definition in the file is the target when no scope covers it. Several definitions stay unresolved in the file model and become a candidate list on the tree model.

## Addresses

The address is the chain `kind:name@bN` from the outermost definition. `@b` is the first byte of the name. The chain is the identity. A name byte can be shared. An unparenthesized JavaScript arrow starts on its parameter:

```text
#sym/fn:_@b99
#sym/fn:_@b99/var:val@b99
```

Zod has two pairs of that shape, both `fn` closure plus `var` parameter. The other seven repositories have no shared name byte. Parentheses or `async` move the parameter off the arrow's first byte. A named `const f = x => ...` is one function, and the parameter parents to `f`, so those bytes differ. No repository produced two symbols with the same full address.

Opening an address binary-searches the name-byte order and matches the chain. The search result is a short list.

The same parent, kind, and name still occurs. Gson has 163 such groups (453 symbols), which is overloading: the methods share a parent and differ by `@b`. Express has 521 groups (2,055 symbols), and 519 of those groups are the unnamed closure `_`. The byte stays in the address so those closures remain distinct while they exist. The archive suggestion below drops the bare closure and keeps the parameter, which is already distinct by `@b`.

Chains stay short. The median address is 34 characters in Zod and 81 in Gson. The longest address in these repositories is 216 characters, in serde. The deepest chain has 7 segments, inside the walk limit of 64.

## What to archive

One file is one [rkyv](https://rkyv.org/) archive, keyed by format version, grammar, and blob id, as the design describes. The tables are:

- the string pool
- the symbol rows, including locals and parameters, excluding bare closures
- reference rows for `call`, `type`, and `import`
- symbol ids sorted by name id
- symbol ids ordered by syntax span start
- the newline table

A bare closure is an arrow or a `function () {}` with no name. Express has 2,986 closures among 8,693 symbols. A named function value stays a function. Parameters of a dropped callback parent to the enclosing named function.

Read and write references stay out of the archive. A click resolves them from the token and the symbol table. They are 466,176 of Django's 692,158 references (67%), and 42,960 of ripgrep's 64,439 (67%). Gson is the low end, at 36%, because imports and types are a large share of that tree.

Function bodies stay in the blob. Copying each function's signature and body, capped the way the prototype caps them, costs 0.45 times the source in jq and 2.4 times the source in Express. The range model points at the blob instead.

Listing children is a scan of that file's symbols for the parent id. The 95th percentile file has a few hundred symbols (310 in ripgrep, 585 in Cobra, 195 in Django). A sibling index is 8 bytes per symbol if a frame needs the list on every paint. Inside a file, the name index is the sorted list. A probe here costs about 10 to 20 nanoseconds either as a binary search or as a hash map. The sorted list is what rkyv stores. The tree model, which maps one name across the repository, uses a hash map.

| Repository | Full rkyv / source | Calls, types, imports / source | That, plus no bare closures / source |
| --- | --- | --- | --- |
| ripgrep | 1.265 | 0.723 | 0.715 |
| serde | 1.642 | 0.930 | 0.925 |
| Django | 1.458 | 0.862 | 0.862 |
| Zod | 1.757 | 1.084 | 0.994 |
| Express | 1.925 | 1.434 | 1.194 |
| Cobra | 1.488 | 0.923 | 0.905 |
| Gson | 1.460 | 1.124 | 1.124 |
| jq | 1.301 | 0.749 | 0.749 |

JSON of the full tables is about 4 to 6 times the source. The third column is the archive to store: locals kept, bare closures omitted, read and write references omitted. Express and Gson sit a little above the source because the remaining rows are calls, types, and parameters. Dropping locals as well would shrink Express to 0.75 and Gson to 0.97, and it would drop the variables the addresses have to name.

The cache budget can stay unset. These archives are about the size of the source they describe, and eviction is disk pressure. Tree indexes go first, because they are a join over file archives.

Enclosure on the indexed span order was about 18 to 30 nanoseconds per probe. A linear scan of the same file was about two to four times that. Both are cheap next to drawing the line. The index is there so the cost stays flat as a file grows. One ripgrep file has 2,034 symbols, and one Django file has 11,332 references.

`extract_ms` in the summary is the whole pipeline for that corpus: the parse, four archive sizes, JSON, and the probes. Django's 2,930 files took 8.6 seconds on this machine. That cost is paid once per blob and then loaded.

## Cross-file calls

Same-file resolution is the smaller share of calls. Django resolves 18,917 calls inside the file, leaves 2,781 ambiguous, and leaves 159,056 unresolved. Of the unresolved, 30,347 hit one function of that name in the repository, 47,711 hit several, and 80,998 hit none. Express resolves 2,535 of 11,502 calls in the file, and 8,826 of the rest name a function the repository does not define.

The tree model stores a candidate list for a cross-file name. It stores one target when the repository has a single definition. An ambiguous name stays a list. This pass is textual. A later typechecker can fill the same slot.

## Languages

The kind list in the design is the whole set. Each grammar maps onto it as follows.

Rust uses `fn` for functions and closures, `struct`, `enum`, `union`, `trait`, `impl`, `type`, `mod`, `const`, `field`, `var`, and `macro`. An impl's name is the type, or `Trait for Type`. An enum variant is a `field` with the variant role, and it parents the fields in its body. A const item stays `const`. A const inside a function is `var`. A nested function parents to the enclosing function. The byte offsets in the design snippet match this walker.

Python uses `fn` and `class`. A method parents to the class. A nested `def` parents to the enclosing function. `self` and `cls` are not symbols. Assignments, parameters, and loop targets are `var`. Django's syntax walk matched every probe.

JavaScript and TypeScript use `fn` for a function declaration, a method, a class method, and a named function value such as `const f = () => ...`. A bare arrow or `function () {}` is a closure. A top-level `const` is `const`. A `let`, a parameter, and a const inside a function are `var`. Classes, interfaces, type aliases, enums, and namespaces use `class`, `iface`, `type`, `enum`, and `mod`. `.tsx` files use the TSX grammar. The two shared name bytes in Zod are the unparenthesized-arrow case above.

Go uses `fn` for functions and func literals, and a method parents to the receiver type when that type is declared in the file. Cobra has 8 methods whose receiver type is not in the file. Each of those gets one synthetic `type` at the receiver name's byte, with the receiver role. Fields, consts, and structs use the same kind list.

Swift uses `fn` for functions, initializers, and closures. `class` and `actor` are `class`. `struct`, `enum`, `protocol`, and `typealias` are `struct`, `enum`, `iface`, and `type`. An `extension` is `impl`. A method in that extension parents to the extended type when the type is declared in the same file. A property on a type is `field`. A property or parameter inside a function is `var`. An enum case is a `field` with the variant role. Two functions that share a name stay distinct addresses.

Java uses `class`, `iface`, `enum`, `fn`, `field`, and `var`. A constructor is an `fn` with the constructor role. Overloads share a parent and differ by `@b`. An enum constant is a `field` with the variant role, and it parents its body. Gson has no closures and no nested functions. Its 163 repeated-name groups are overloads and shadowed fields.

C uses `fn` for a definition with a body and for a prototype. The declarator walk treats a function pointer as a `var`. Parameters parent to the function, including on a prototype. A struct, union, or enum with a body is that kind. jq produced 887 functions. 63 `function_definition` nodes were left unaccepted, so a K&R definition or a definition wrapped by a macro can still be missing.

The walker's "unhandled" counter also records grammar nodes it saw and did not promote, including the `function` keyword (3,102 times in Express) and Java `method_invocation` (19,912 times in Gson). Those counts are the nodes the walker skipped. They are not a count of missed definitions.
