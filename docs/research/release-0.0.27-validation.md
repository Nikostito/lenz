# Lenz 0.0.27 beta validation — 2026-12-05

Release source: `6218da8336f2984d654da108ff6a39c3fe414071`, annotated tag
`v0.0.27`, after PRs #88–#91 (the Strata and Slate themes; test runs on the project's
Ruby; Run Tests in Directory; explorer Enter/Escape and status colours; no comparison for
untracked or ignored files; the Markdown preview's scrolling outline; the Select Opened
File icon; namespace-aware Go to Super; the release notes and their validation results).
[Lenz 0.0.27 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.27)
was published at 20:05:18 UTC on 2026-12-05.
Raw logs are retained in `perf-results/release-0.0.27/`.

## Local gates

The pre-push hook ran `scripts/ci-local.sh` on pushing the tag and on pushing the
`automation/validated-v0.0.27` ref with the publisher branch, built with Rust 1.100.1.
Both green runs report 57 Cargo test-result groups with zero failures, 87 Python checks,
strict Clippy, panic budgets, standalone TUI release builds and the production size check
(stripped GUI 82,306,544 bytes, under the 85,000,000-byte budget); the supervisor returns
0 in 410 and 138 seconds. All builds use repository Cargo profiles and no compiler or
profile overrides.

The first gate run on the tag push failed in `code-tui`
`app::tests::declaration_search_follows_a_coarse_checkout_through_keys` with "background
work timed out", the kind of timeout recorded in
[the editor follow-ups](../editor-follow-ups.md#tests-that-time-out-under-load-2026-10-24).
The test then passed five times on its own, and both later gate runs passed. No cause or
fix is claimed.

`gui_markdown_final_navigation_reveals_hunks_and_markup`, which the release notes report
as timing out on the earlier validation machine, passed in both green gate runs here.

## Performance

The release notes record `scripts/perf-check.sh` run alternately on 0.0.26 and 0.0.27 on a
machine slower than the one behind the budgets: both versions stop at the Diff view
model's 1.2 ms build budget, and the other timings match within run-to-run noise, with
Merge View open the unconfirmed exception (300–329 ms against 294–302 ms). The script was
not rerun to completion for this release on a machine that meets the budgets.

Not measured: the cost of reading ignored paths in `git status`, the namespace lookup for
supertypes, and the themes' paint cost.

## Native packages and publication

Native builds: [47552006032](https://github.com/aantoniadis/lenz/actions/runs/47552006032).
Verification/publisher: [47563221984](https://github.com/aantoniadis/lenz/actions/runs/47563221984),
the 0.0.26 publisher with the version and source commit changed. The publisher waits for
the `automation/validated-v0.0.27` ref at the release source, requires all three native
jobs and their package smoke steps, verifies all six downloads against release digests,
checksum sidecars and build artifacts, checks embedded source IDs, and runs packaged Linux
GUI/TUI launch and editing checks before publishing the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `55e3f1fffe3e2a09102cca08d53708e55841c06feb327113cb9ad740259f9320` |
| Linux ARM64 | `820fb22aa20301a92ac79896ac2c82e30b00c4b16e5ecae9d31bc7f92db491b2` |
| Linux x86_64 | `03ef509c067f8a18ebe6c73d2d47bf01ad9f0ee8222845cfa22af0467cc87537` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Limits

No interactive walkthrough of this release was recorded: the new features were exercised
by the automated suites of both adapters only. Native AppKit/macOS interaction,
physical-display timing, trackpads, fresh Homebrew installs on each platform and prolonged
live-provider sessions remain unverified. Native CLI/signature checks do not establish
interactive macOS acceptance. macOS packages are ad-hoc signed. AUR repository metadata is
updated separately; an AUR submission is not claimed.
