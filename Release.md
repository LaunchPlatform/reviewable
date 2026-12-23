# Release checklist

Ship the **debug build** to the preview channel on Tuesday. Keep the previous package available for 24 hours so the support team can reproduce issues.

## Preflight

- [x] Run unit tests
- [ ] Verify the package
- [ ] Check the [installation guide](README.md)
- [ ] Send a reminder to the pilot group

## Rollout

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
