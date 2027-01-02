# Release checklist

Ship the **debug build** to the preview channel on Tuesday. Keep the previous package available for 24 hours so the support team can reproduce issues.

## Preflight

- [x] Run unit tests
- [ ] Verify the package
- [ ] Check the [installation guide](README.md)
- [ ] Send a reminder to the pilot group

## Link destinations

1. **Verify saved connections.** Check that [chat_store.rs](src/ui/context/chat_store.rs) saves the connection settings outside the checkout and restores them after a restart.

| Check | Reference |
| --- | --- |
| Confirm the compiler version | [Rust release notes](https://doc.rust-lang.org/stable/releases.html) |

## UI smoke tests

### Component coverage

| Component | Shortcut | Owner | Stories |
| --- | --- | --- | --- |
| Sidebar | `Ctrl+B` | Sam | Empty repository, narrow sidebar |
| Search | `Ctrl+F` | Alex | No matches, wraparound |
| Command panel | `Ctrl+P` | Morgan | Files, Diffs, Commands, No workspace, No matches |
| Tab bar | `Ctrl+W` | Taylor | Many tabs, last tab |
| Preview | `Alt+3` | Riley | Tables, links, code blocks |

### Test machines

| Platform | Display | Theme |
| --- | --- | --- |
| Linux | 1920 × 1080 | Dark |
| macOS | 2560 × 1600 | Light |
| Windows | 1366 × 768 | Dark |
| Linux VM | 1024 × 768 | Light |

### Sign-off

| Check | Owner | Result |
| --- | --- | --- |
| Keyboard navigation | Alex | Pass |
| Window resizing | Taylor | Pass |
| Markdown preview | Riley | Pass |

## Rollout

### Release channels

| Channel | Owner | Wait | Region | Ticket |
| --- | --- | --- | --- | --- |
| Canary | Sam | 5 min | US | R1 |
| Beta | Alex | 20 min | EU | R2 |
| Pilot | Kim | 1 hour | EU | R3 |
| Stable | Riley | 1 day | Global | R4 |

### Batch settings

Start with a small group. Pause between batches and watch the error rate.

```rust
let batch_size = 10;
// Pause between batches.
let delay_seconds = 60;
```

| Channel | Audience | Wait |
| --- | --- | --- |
| Preview | 10% | 60 seconds |
| Stable | 100% | 1 day |

> Stop if the error rate exceeds **2%**.

## Release notes

Publish the announcement in English.

Archive the staging checklist.

## Verification

1. Install the signed package on a clean machine.
2. Confirm that existing settings survive an upgrade.
3. Open a repository and inspect a changed file.

The release manager signs off after verification.
