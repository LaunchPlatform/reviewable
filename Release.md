# Release checklist

Ship the **release build** to the preview channel on Thursday. Keep the previous package available for 48 hours so the support team can reproduce issues.

## Preflight

- [x] Run unit tests
- [x] Verify the package
- [ ] Check the [installation guide](README.md)

## Rollout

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
