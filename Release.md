# Release checklist

Ship the **release build** to the preview channel on Thursday. Keep the previous package available for 48 hours so the support team can reproduce issues.

## Preflight

- [x] Run unit tests
- [x] Verify the package
- [ ] Check the [installation guide](README.md)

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
| Command panel | `Ctrl+P` | Morgan | Files, Diffs, Commands, Zen mode HUD, No workspace, No matches |
| Tab bar | `Ctrl+W` | Taylor | Many tabs, last tab |
| Preview | `Alt+3` | Riley | Tables, links, code blocks |

### Test machines

| Platform | Display | Theme |
| --- | --- | --- |
| Linux | 1920 × 1080 | Dark |
| Steam Deck | 1280 × 800 | Dark |
| macOS | 2560 × 1600 | Light |
| Windows | 1366 × 768 | Dark |

### Sign-off

| Check | Owner | Build | Result |
| --- | --- | --- | --- |
| Keyboard navigation | Alex | `rc.2` | Pass |
| Window resizing | Taylor | `rc.2` | Pass |
| Markdown preview | Riley | `rc.2` | Pass |

## Rollout

### Release channels

| Channel | Build | Lead | Wait | Region |
| --- | --- | --- | --- | --- |
| Canary | rc.3 | Sam | 10 min | US |
| Preview | rc.2 | Jo | 15 min | UK |
| Beta | rc.2 | Alex | 20 min | APAC |
| Stable | rc.1 | Morgan | 1 day | Global |

### Batch settings

Start with a small group. Pause between batches and watch the error rate.

```rust
let batch_size = 25;
// Pause between batches.
let delay_seconds = 30;
```

| Channel | Audience | Wait |
| --- | --- | --- |
| Preview | 25% | 30 seconds |
| Stable | 100% | 1 day |

> Stop if the error rate exceeds **1%**.

## Release notes

Publish the announcement in English, 日本語 and Français.

## Verification

1. Install the signed package on a clean machine.
2. Confirm that existing settings survive an upgrade.
3. Open a repository and inspect a changed file.

- [ ] Attach a screenshot of the startup screen.

The release manager signs off after verification.
