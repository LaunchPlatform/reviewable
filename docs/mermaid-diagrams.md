# Mermaid diagram reference cases

These [33 original examples](mermaid/) exercise a second flowchart and one representative of each additional diagram family. [Sequence diagrams](mermaid-sequences.md) have a separate corpus. For simple flowcharts, see [Reviewable #179](https://github.com/LaunchPlatform/reviewable/pull/179). The `info` fence reports the version of the renderer running it.

Drag across a label or double-click a word. Right-click and choose **Copy**, or press Ctrl+C or Cmd+C. On a vertical axis, drag along the text to select part of the title or click once to select it all. Use **Copy Mermaid source** on the toolbar or in the diagram’s context menu to copy the entire block with its original formatting.

## GitHub and upstream versions

[GitHub's documentation](https://docs.github.com/en/get-started/writing-on-github/working-with-advanced-formatting/creating-diagrams) recommends rendering a fenced `mermaid` block containing just `info` on the target site. [One public probe](https://github.com/iamkanguk97/mikro-orm-markdown/pull/211) and a [second report](https://github.com/stefanb/goriva-data/pull/9) identified 12.3.0 on GitHub.com in December 2026. We could not load GitHub's renderer in the verification environment. Its current deployment, options and enabled plugins remain unverified.

**The version columns report local upstream browser results.** A “Yes” means the standard Mermaid package rendered this exact fixture to SVG in both default and dark themes. A “No” means that build did not recognize the header. A successful render alone establishes neither website support nor native fidelity. Compare the text, relationships and geometry using the last column.

The [12.3.0 registry](https://github.com/mermaid-js/mermaid/blob/mermaid@12.3.0/packages/mermaid/src/diagram-api/diagram-orchestration.ts) distinguishes built-in families from optional large features such as architecture and mind maps. Some headers changed with the [13.0.0 rewrite](https://github.com/mermaid-js/mermaid/releases/tag/mermaid%4013.0.0). In 12.3.0, removing `-beta` from the agent flow, Cynefin, railroad, swimlane, tree view, use case, Venn and Wardley examples caused detection to fail. Both forms rendered in 13.0.0. JSON and YAML share the v13 structured data renderer. The ZenUML sample worked in the full v13 browser bundle without registering a separate plugin.

## Native and upstream results

The native column records whether Reviewable’s Markdown worker prepared both light and dark versions of each fixture individually. It uses the local Rust renderer for these additional diagram types. It preserves source for unsupported syntax, active content, unresolved glyphs and oversized drawings. A “Drawn” result applies to the linked example only. For instance, the ZenUML example works locally even though the 12.3.0 browser bundle rejects it.

| Fixture | Native | 11.17.2 | 12.3.0 | 12.4.1 | 13.0.0 | Visual check and syntax reference |
| --- | --- | --- | --- | --- | --- | --- |
| [`agentflow-beta`](mermaid/agentflow.mmd) | Drawn | No | Yes | Yes | Yes | Keep the input, tool and task distinct inside one flow. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/agentflow.md) |
| [`architecture-beta`](mermaid/architecture.mmd) | Drawn | Yes | Yes | Yes | Yes | Show the two remote services inside the group and the cache outside. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/architecture.md) |
| [`block-beta`](mermaid/block.mmd) | Drawn | Yes | Yes | Yes | Yes | Span the cache across three columns. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/block.md) |
| [`C4Context`](mermaid/c4.mmd) | Drawn | Yes | Yes | Yes | Yes | Distinguish the external system and the person. Keep both relationship labels. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/c4.md) |
| [`classDiagram`](mermaid/class.mmd) | Drawn | Yes | Yes | Yes | Yes | Place the diamond at Review and preserve both multiplicities and methods. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/classDiagram.md) |
| [`cynefin-beta`](mermaid/cynefin.mmd) | Drawn | Yes | Yes | Yes | Yes | Place all five decisions in their named domains. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/cynefin.md) |
| [`erDiagram`](mermaid/er.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep primary and foreign keys plus both cardinalities. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/entityRelationshipDiagram.md) |
| [`eventmodeling`](mermaid/eventmodeling.mmd) | Drawn | Yes | Yes | Yes | Yes | Retain the UI, command and event in time order. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/eventmodeling.md) |
| [`flowchart`](mermaid/flowchart-subgraph.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep both group boundaries and the two edges that cross them. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/flowchart.md) |
| [`gantt`](mermaid/gantt.mmd) | Drawn | Yes | Yes | Yes | Yes | Preserve the two sections, task statuses and relative start dates. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/gantt.md) |
| [`gitGraph`](mermaid/gitgraph.mmd) | Drawn | Yes | Yes | Yes | Yes | Join the review branch back into main after the documentation commit. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/gitgraph.md) |
| [`ishikawa`](mermaid/ishikawa.mmd) | Drawn | Yes | Yes | Yes | Yes | Attach each of six causes to its category. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/ishikawa.md) |
| [`journey`](mermaid/journey.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep section boundaries, scores and the shared step. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/userJourney.md) |
| [`json`](mermaid/json.mmd) | Source | No | No | No | Yes | Show both array elements and the nested boolean. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/json.md) |
| [`kanban`](mermaid/kanban.mmd) | Drawn | Yes | Yes | Yes | Yes | Place both middle cards in the review column. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/kanban.md) |
| [`mindmap`](mermaid/mindmap.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep four leaves under the right parent branches. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/mindmap.md) |
| [`packet-beta`](mermaid/packet.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep consecutive bit numbers and start the review ID at bit 32. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/packet.md) |
| [`pie`](mermaid/pie.mmd) | Drawn | Yes | Yes | Yes | Yes | Show three categories and counts, including the smallest slice. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/pie.md) |
| [`quadrantChart`](mermaid/quadrant.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep both axis directions and one labeled point per region. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/quadrantChart.md) |
| [`radar-beta`](mermaid/radar.mmd) | Drawn | Yes | Yes | Yes | Yes | Join each series across the same four axes on a 0–100 scale. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/radar.md) |
| [`railroad-ebnf-beta`](mermaid/railroad.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep the choice between two actions and the reference from the command. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/railroad.md) |
| [`requirementDiagram`](mermaid/requirement.mmd) | Drawn | Yes | Yes | Yes | Yes | Connect the component to the requirement with a satisfies relationship. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/requirementDiagram.md) |
| [`sankey-beta`](mermaid/sankey.mmd) | Drawn | Yes | Yes | Yes | Yes | Conserve the revised flow of 10 across outputs of 7 and 3. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/sankey.md) |
| [`stateDiagram-v2`](mermaid/state.mmd) | Drawn | Yes | Yes | Yes | Yes | Distinguish initial and final states. Keep both directions of the draft loop. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/stateDiagram.md) |
| [`swimlane-beta`](mermaid/swimlanes.mmd) | Drawn | Yes | Yes | Yes | Yes | Show the handoff from the author to the reviewer. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/swimlanes.md) |
| [`timeline`](mermaid/timeline.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep both April events and the boundary between release phases. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/timeline.md) |
| [`treeView-beta`](mermaid/tree-view.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep two source files and a separate test directory. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/treeView.md) |
| [`treemap-beta`](mermaid/treemap.mmd) | Drawn | Yes | Yes | Yes | Yes | Preserve two groups, four weights and the smallest rectangle. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/treemap.md) |
| [`usecase-beta`](mermaid/usecase.mmd) | Drawn | No | Yes | Yes | Yes | Keep both actions inside the system boundary and the reviewer outside. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/usecase.md) |
| [`venn-beta`](mermaid/venn.mmd) | Drawn | Yes | Yes | Yes | Yes | Put regressions in the intersection. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/venn.md) |
| [`wardley-beta`](mermaid/wardley.mmd) | Drawn | Yes | Yes | Yes | Yes | Show the dependency chain and the evolution arrow on Diff. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/wardley.md) |
| [`xychart-beta`](mermaid/xychart.mmd) | Drawn | Yes | Yes | Yes | Yes | Keep both series aligned to the same five days and y-axis range. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/xyChart.md) |
| [`zenuml`](mermaid/zenuml.mmd) | Drawn | No | No | No | Yes | Keep the return from Host to App after submission. [Syntax](https://github.com/mermaid-js/mermaid/blob/mermaid@13.0.0/packages/docs/syntax/zenuml.md) |
| **Rendered in both themes** | **32/33** | **29/33** | **31/33** | **31/33** | **33/33** | |

## Rendering and limits

The existing simple flowchart and sequence renderers run first. For additional families the Markdown worker parses and lays out with [oxmaid 0.6.2](https://docs.rs/oxmaid/0.6.2/oxmaid/), then uses [resvg](https://docs.rs/resvg/0.51.0/resvg/) to paint light and dark images. External image resolution is disabled. A visible chart uploads once per theme. Switching to source or copying uses the original fence contents.

- The worker tries up to eight diagrams per document. The additional renderer accepts up to 8 KiB of source and sets a 48-edge parser limit. Some layouts have stricter limits on nesting, expansion, custom ticks and date calculations. Cancellation is checked between stages. A single library call can run to completion.
- Each texture fits within 2048 pixels per side and two million pixels. Both themes count toward cumulative work limits of eight million pixels per document and sixteen million per PR load, including any rendered images later discarded by Markdown fallback. A separately posted reply starts a new load.
- HTML labels become plain text. Fonts, icon availability, line wrapping and edge routing can differ from the website. Swimlane connectors can overlap. The classic flowchart path preserves source for unsupported shapes, empty clusters, subgraph self-loops and link styles outside swimlanes. These can otherwise change or hide relationships. Configuration is limited to selected settings, including Git graph branch names. Gantt schedules with exclusions stay as source when they also use a custom date format or an `until` dependency.

## Reproducing a comparison

1. Use the same file contents in a Mermaid fence and the native Markdown viewer. Check the PR description and a narrow inline comment. Compare horizontal scrolling and source copying separately for neighboring diagrams.
2. For the website reference, record the date and the result of `info` on the same host. Capture the actual diagram after its embedded frame finishes rendering.
3. For an independent upstream check, load `dist/mermaid.min.js` from the exact npm package version into an empty Chromium page. Use a 1600 × 1440 CSS pixel viewport at scale 1. Block network requests, set `securityLevel` to `strict` and `startOnLoad` to `false`, and initialize once per theme in a fresh page. Pass each file verbatim to `mermaid.render` with a unique ID. Insert the returned SVG and wait for fonts to load before capture. These steps are only for collecting reference images. Reviewable has no runtime dependency on this setup.

## Sources and failure cases

The examples use review tasks and invented counts. The following public diagrams informed the cases, without copying their source.

- [Kubernetes job completion policy](https://github.com/kubernetes/enhancements/blob/c8f520d6740301c38bc10bd590eebdaded25a627/keps/sig-apps/3998-job-success-completion-policy/README.md) has multiple labeled transitions between the same states. [A game state review](https://github.com/gt-csse/VisualizeChangesSkill/pull/10) combines a self-loop with ordinary transitions.
- [An Entity Framework model](https://github.com/AbdullahHakima/cqrslens/pull/81) combines entity aliases, key annotations and relationships. Check that optional cardinality markers remain attached to their edges on wide diagrams ([Mermaid #4342](https://github.com/mermaid-js/mermaid/issues/4342)).
- [A Git graph review](https://github.com/mermaid-js/mermaid/pull/7292) uses named commits, parallel branches and tags. A cherry-pick can look like a merge ([#5540](https://github.com/mermaid-js/mermaid/issues/5540)). Keep source for operations whose meaning cannot be shown.
- Additional regression risks include [swapped subgraph directions](https://github.com/mermaid-js/mermaid/issues/7477), [overlapping Gantt event labels](https://github.com/mermaid-js/mermaid/issues/8026) and [double-escaped title text](https://github.com/mermaid-js/mermaid/issues/8558). These reports describe useful stress cases beyond the small fixtures.
