# Lenz 0.0.26 beta validation — 2026-12-05

Release source: `292c64a5edd925f489eae10847d56ed7b8f45d17`, annotated tag
`v0.0.26`, after PRs #79–#87 (Ruby test runs in Lenz Code; Go to Super and hierarchy
markers; branch comparisons in both apps; the saved declaration index kept across a
mid-index close and across releases; two index workers; explorer keys and the results
divider; watching a recreated folder; building and testing with Rust 1.100).
[Lenz 0.0.26 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.26)
was published at 12:22:21 UTC on 2026-12-05.
Raw samples are retained in `perf-results/index-cache/` and `perf-results/release-next/`.

## Local gates

The pre-push hook ran `scripts/ci-local.sh` on pushing `main`, the tag and the publisher
branch. The last of these ran in a clean worktree at the release source, built from
nothing with Rust 1.100.1: 57 Cargo test-result groups with zero failures, 87 Python
checks, strict Clippy, panic budgets, standalone TUI release builds and the production
size check (stripped GUI 82,304,880 bytes, under the 85,000,000-byte budget); the
supervisor returns 0 in 714 seconds. `scripts/perf-check.sh` passes on the release code,
exit 0, with the diff engine's 100k-line medians at 34.0, 31.9 and 63.5 ms (34.2, 31.7 and
63.5 ms in the 0.0.24 record). All builds use repository Cargo profiles and no compiler or
profile overrides.

One gate run on the tag push failed in `code-gui`
`tests::outline_and_declaration_search_through_keys`, the timeout recorded in
[the editor follow-ups](../editor-follow-ups.md#tests-that-time-out-under-load-2026-10-24).
Eight consecutive runs of that suite then passed, as did the two later gate runs. No cause
or fix is claimed.

## Symbol indexing against 0.0.25

Release builds before and after each indexing change were compared on one Linux machine,
alternating builds, through the real session with a private cache. The full figures and
method are in [the Lenz Code performance report](../code/performance.md#saved-index-kept-and-two-index-workers-2026-12-05).

| Open to a settled index | Before | After |
| --- | --- | --- |
| First open, 5,123 Rust files, median of 5 | 7,865 ms | 4,441 ms |
| First open, 548 files, median of 5 | 2,558 ms | 1,524 ms |
| After closing 6 s into the first indexing, 5,123 files | 7,510–7,588 ms | 2,662–2,775 ms |
| Reopen with the saved index, 5,123 files | 250–291 ms | 182–366 ms |
| Peak RSS after the first open, 548 files | 58–59 MiB | 75–78 MiB |

Saved records are identical before and after. The 17–19 MiB rise on the 548-file folder is
a tradeoff the maintainer accepted. Recording supertypes for hierarchy navigation (#84)
made the indexing pass itself slower before these changes (Ruby +18%, Rust +26–33%), also
accepted.

Not measured: the apps' frames while indexing, the time to syntax colours for a file
opened while indexing, a slow disk, desktop interaction latency for the new gutter
controls, and the Ruby test runner beyond the records its own PR kept.

## Native packages and publication

Native builds: [47515513987](https://github.com/aantoniadis/lenz/actions/runs/47515513987),
the first with Rust 1.100 on all three runners.
Verification/publisher: [47519189350](https://github.com/aantoniadis/lenz/actions/runs/47519189350),
the 0.0.25 publisher with the version and source commit changed. The publisher waits for
the `automation/validated-v0.0.26` ref at the release source, requires all three native
jobs and their package smoke steps, verifies all six downloads against release digests,
checksum sidecars and build artifacts, checks embedded source IDs, and runs packaged Linux
GUI/TUI launch and editing checks before publishing the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `c86d5c7c9a0216c347e54786fcf9e668a708e6d6fc10c3616712b06a0a363994` |
| Linux ARM64 | `91155bb031a0a47d3095a8eeb9bbcef5167302512a0f2063da232b8e4ef299d5` |
| Linux x86_64 | `274be0f5c82cb094e4fa852c1dd3865101b4d982557f144d865331b160071bb6` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Limits

No interactive walkthrough of this release was recorded: the new features were exercised
by the automated suites of both adapters only. Native AppKit/macOS interaction,
physical-display timing, trackpads, fresh Homebrew installs on each platform and prolonged
live-provider sessions remain unverified. Native CLI/signature checks do not establish
interactive macOS acceptance. macOS packages are ad-hoc signed. AUR repository metadata is
updated separately; an AUR submission is not claimed.
