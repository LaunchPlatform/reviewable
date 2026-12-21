# Mermaid sequence diagrams in reviews

Reviewable uses the same Mermaid toolbar for sequence diagrams and flowcharts in pull request descriptions, conversation comments and inline review comments. Drag across a message or participant name and press Ctrl+C or Cmd+C to copy the selected text. Switch to source to inspect the original text. **Copy Mermaid source** includes indentation and line breaks. A fence that cannot be prepared safely stays readable as code.

## How to compare renderings

Run `cargo run --features storybook --bin storybook` and open **Mermaid sequences**. The first four fixtures below exercise the PR Markdown path. For a website comparison, wrap the contents of one file in a `mermaid` fence on GitHub. In a separate fence, use the single word `info` to identify the renderer, as [GitHub recommends](https://docs.github.com/en/get-started/writing-on-github/working-with-advanced-formatting/creating-diagrams#checking-your-version-of-mermaid). Compare participant order, endpoints, label visibility, activation spans and frame nesting in both themes. Try widths of 360, 700, 960 and 1600 pixels, scrolling to both edges. Keep the font readable when the viewport is narrower than the diagram.

These examples are original reductions of patterns from the sources below. They can be run offline in Reviewable. The source links identify examples to study and do not supply runtime assets.

| Fixture | Features and visual checks | Source of the pattern |
| --- | --- | --- |
| [Sign in](sequences/login.mmd) | Actor, alias, self-call and dashed return. The loop must land on its own lifeline. | [Mermaid actors](https://mermaid.js.org/syntax/sequenceDiagram.html#actors) and [Reviewable #179](https://github.com/LaunchPlatform/reviewable/pull/179) |
| [Cache hit or miss](sequences/cache.mmd) | Numbering, activation shorthand, alternate paths, a spanning note and an explicit line break. The worker remains active across the branch. | [Kubernetes #134175](https://github.com/kubernetes/kubernetes/pull/134175) and [#140721](https://github.com/kubernetes/kubernetes/pull/140721) |
| [Replicate a review](sequences/replication.mmd) | Group headings, parallel sections inside a critical region, an option, a loop and an optional block. Check that branches belong to the right frame. | [Mermaid critical regions](https://mermaid.js.org/syntax/sequenceDiagram.html#critical-region) and [credential renewal](https://github.com/kubernetes/enhancements/blob/c8f520d6740301c38bc10bd590eebdaded25a627/keps/sig-auth/4317-pod-certificates/README.md) |
| [Boundaries](sequences/boundaries.mmd) | Outside notes, Unicode, multiline aliases, stacked activations, repeated self-calls, a tinted region and a nested break. Check the final literal `#42`. Glyph coverage depends on available fonts. | [Kubernetes image pull coordination](https://github.com/kubernetes/enhancements/blob/c8f520d6740301c38bc10bd590eebdaded25a627/keps/sig-node/2535-ensure-secret-pulled-images/README.md) and [Mermaid #9451](https://github.com/mermaid-js/mermaid/issues/9451) |
| [Worker](sequences/worker.mmd) | Multiword participant IDs, explicit deactivation, headless lines, asynchronous delivery and punctuation in labels. | [MCP subprocess transport](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/4f01812225e7f3862d9ebf19de6b8e173e253102/docs/specification/2024-11-05/basic/transports.mdx) and [OpenTelemetry status events](https://github.com/open-telemetry/opentelemetry-collector/blob/main/docs/component-status.md) |
| [Lifecycle](sequences/lifecycle.mmd) | A new worker starts at a message. A departing sender and a departing recipient each terminate at their last message. | [Creation and destruction, 10.3+](https://mermaid.js.org/syntax/sequenceDiagram.html#actor-creation-and-destruction-v10-3-0) |
| [Arrows](sequences/arrows.mmd) | Implicit participants and ten basic line types, including bidirectional arrows from 11.0. Self-calls retain their cross or open tip. | [Arrow types](https://mermaid.js.org/syntax/sequenceDiagram.html#supported-arrow-types) |
| [Connections](sequences/connections.mmd) | Sixteen half-arrow forms and three central connections from 11.12.3. Check which end carries the marker and which half is drawn. | [Mermaid grammar](https://github.com/mermaid-js/mermaid/blob/mermaid@12.3.0/packages/mermaid/src/diagrams/sequence/parser/sequenceDiagram.jison) |
| [Symbols](sequences/symbols.mmd) | Boundary, control, queue, entity, collections and database symbols, external and inline aliases, a frontmatter title, numbering and no mirrored footer. | [Participant types and configuration](https://mermaid.js.org/syntax/sequenceDiagram.html#participants) |

## Compatibility and limits

| Area | Native behavior |
| --- | --- |
| Grouping and control flow | `box`, `rect`, `loop`, `alt` / `else`, `opt`, `par` / `and`, `critical` / `option` and `break`. A participant group contains declarations. A background region takes a color. |
| Numbering | `autonumber`, `autonumber off` and start and step values with up to two decimal places. Custom values require [Mermaid 11.15+](https://mermaid.js.org/syntax/sequenceDiagram.html#sequencenumbers). |
| Labels and metadata | Titles, aliases, `<br>`, `<br/>`, decimal character codes and common named entities. Write `#59;` for a semicolon and `#35;` for a hash. Accessibility metadata remains available in source. |
| Settings | Frontmatter and `init` support selected sequence settings, including `mirrorActors` and `showSequenceNumbers`. Reviewable chooses typefaces, theme and scrolling. It does not execute embedded CSS. |
| Links | `link` and JSON `links` attach HTTP(S) destinations to a participant. Following a link requires a click. |
| Fallback | Unknown statements such as `par_over`, unsupported configuration, unsafe links, unmatched frames and deactivating an inactive participant keep the fence as code. |

Reviewable lays out long labels to fit readable columns by default. Use `wrap:` for narrower columns or `nowrap:` to preserve explicit breaks only. Font metrics, spacing, colors and line wrapping can differ from the website. Specific gaps include HTML formatting beyond line breaks, arbitrary YAML, CSS customization, remote actor details and overlapping parallel sections (`par_over`). Reviewable keeps accessibility descriptions in the source without generating an SVG accessibility tree.

A Markdown document has a shared budget of eight Mermaid attempts. A sequence can use up to 32 KiB of source, 64 participants, 512 events, 24 nested frames and 16 simultaneous activations per participant. Events include activation changes and frame boundaries, so a diagram with 512 messages can already exceed the limit. Each prepared dimension must fit within 32,768 logical points.

## Version and implementation notes

GitHub can change deployments independently of [Mermaid releases](https://github.com/mermaid-js/mermaid/releases). A [December 14, 2026 report](https://github.com/iamkanguk97/mikro-orm-markdown/pull/211) records `info` returning 12.3.0 on GitHub. A [second report](https://github.com/stefanb/goriva-data/pull/9) agrees. Use that version as a comparison baseline until a new probe is available. The [13.0.0 release](https://github.com/mermaid-js/mermaid/releases/tag/mermaid%4013.0.0) changed the rendering engine and made actor menus dependent on an interactions plugin and security settings.

All nine files rendered with the upstream browser builds of 11.17.2, 12.3.0, 12.4.1 and 13.0.0 in default and dark themes. These local browser renders check syntax and provide a visual reference. They cannot establish the current GitHub version, its embedding settings or website parity.

The [egui-mermaid 0.1.6 parser](https://github.com/ahcm/egui-mermaid/blob/6fb856a37c27b06df3151875232a70a45b4ae631/src/layout.rs#L2549) accepts a sequence while skipping unrecognized statements such as lifecycle directives. Its [painter](https://github.com/ahcm/egui-mermaid/blob/6fb856a37c27b06df3151875232a70a45b4ae631/src/lib.rs#L417) uses the same arrowhead for every self-call and paints each actor as a rounded box. Its MIT or Apache-2.0 terms allow reuse. The missing semantics require changes before painting, so Reviewable prepares a separate sequence model on the Markdown worker and shares the flowchart viewer and controls.

Watch for [early activation bars](https://github.com/mermaid-js/mermaid/issues/1959), [misaligned branch labels](https://github.com/mermaid-js/mermaid/issues/1960), [hash tokens](https://github.com/mermaid-js/mermaid/issues/5419) and [low contrast on explicit fills](https://github.com/mermaid-js/mermaid/issues/9451). A participant `box` contains declarations. Place messages after its `end` to avoid [renderer-dependent behavior](https://github.com/mermaid-js/mermaid/issues/7236).
