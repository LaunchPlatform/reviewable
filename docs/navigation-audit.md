# Navigation across six grammars

Use the [loop audit](loop-audit.md) for the source revisions and extraction
counts. The separate benchmark PR #312 pins the same seven archives. Run its
syntax sweep with a lib test binary built from the combined branches. Downloaded
repositories need no package installation, build or language server.

## What to check

| Sample | Expected behavior |
| --- | --- |
| SnapKit | The guard binding is visible after success. Failure follows the outer binding. Assignment through self writes a field. |
| Click | A keyword label has no variable target. The argument value has a read. A union annotation has an inverse type reference. |
| JavaPoet | The nested builder owns its fields. A forwarding call can choose a fixed overload by argument count. |
| chi | An imported context.Context cannot bind to a local Context. A simple same-file factory return can identify a method receiver. |
| mitt and Ky | Each generic belongs to its declaration. A qualified type must not capture a same-named parameter. |
| Nano ID | Passing random into a call records a value edge. Two argument sites remain individually navigable. |

## Rules that transfer

1. Define where each binding becomes visible and where it stops. Iteration
   inputs, initializers and guard failure branches can still see an outer
   binding. The walker can share the interval handling across languages.
2. Record how a token is used before resolving its spelling. Preserve a
   rejected name, an ambiguous call and an exact target separately. A later
   search by spelling must not turn a label or qualified type into a read.
3. Reuse the selected identity for jumps, occurrences, inverse references
   and graph edges. Test the reverse direction too. A correct jump alone
   missed the lost type reference in Click.
4. Allow a matching semantic snapshot to refine syntax. At the protocol
   boundary, negotiate positions and request only advertised features.
   Check live results separately from syntax so a fallback cannot mask loss.

## Limits

The Java rule counts arguments. A fixed overload may be incompatible by type
even when its arity matches. Use JDT LS for compiler-aware dispatch. The Go
receiver rule follows one short declaration with a single local result.
Imported factories and multi-result calls need gopls. A callback value edge
shows where the function was passed and says nothing about invocation timing.
The labeled examples target known failure modes and do not estimate accuracy
across entire repositories.
