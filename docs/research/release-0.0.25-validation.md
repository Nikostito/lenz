# Lenz 0.0.25 beta validation — 2026-11-29

Release source: `b5de66dffc2ffad6a118116ce649894cbad6fd38`, annotated tag
`v0.0.25`, after PR #78 (Markdown reading views of both apps: shared reading colours,
embedded IBM Plex Sans and Literata, wrapped table cells and a table width rule, Lenz
Code's title line, code headers with Copy, task progress, captions and outline rail;
binary files as a note in Lenz Code).
[Lenz 0.0.25 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.25)
was published at 22:19:48 UTC on 2026-11-29.
Raw samples are retained in `perf-results/md-preview/` and `perf-results/md-fonts/`.

## Local gates

The pre-push hook ran `scripts/ci-local.sh` on pushing the release branch and `main`: 57
Cargo test-result groups with zero failures, 87 Python checks, strict Clippy, panic budgets,
standalone TUI release builds and the production size check (stripped GUI 82,197,936
bytes, under the 85,000,000-byte budget); the supervisor returns 0 in 218 seconds.
`scripts/perf-check.sh` passes on the release commit, exit 0. All builds use repository
Cargo profiles and no compiler or profile overrides.

## Lenz Code against 0.0.24

Release `perf-probe` builds of the source before PR #78 and of the final reading-view
change were compared on one Linux machine, alternating builds, with the same copied
fixtures. The full figures and method are in the optimization notebook ("Reading views:
embedded fonts and the page layout").

| Workload | Before | After |
| --- | --- | --- |
| Desktop warm launch to readable, median of 20 | 127.9 ms | 127.8 ms |
| Desktop ten tabs, settled RSS | 179.9 MiB | 180.1 MiB |
| First preview layout of a 62 KB README, two runs of 12 | 71.3, 71.9 ms | 82.9, 83.8 ms |
| Key press to that layout's end, the same runs | 85.0, 86.9 ms | 109.4, 117.7 ms |
| A later layout in the same process | 41.9–51.2 ms | 40.6–45.0 ms |
| RSS with that preview open | 223.6 MiB | 220.0 MiB |

The first preview a process opens is 22–31 ms slower; the maintainer accepted it. Later
layouts, launch and ten-tab memory are unchanged. Each desktop app carries 2.1 MB of
embedded fonts.

Not measured: the terminal previews, Lenz Diff's rendered view and PR conversations, hover
and completion documentation (they need a language server), desktop interaction latency.

## Native packages and publication

Native builds: [46314370898](https://github.com/aantoniadis/lenz/actions/runs/46314370898).
Verification/publisher: [46314404001](https://github.com/aantoniadis/lenz/actions/runs/46314404001),
the 0.0.24 publisher with the version and source commit changed. The publisher waits for
the `automation/validated-v0.0.25` ref at the release source, requires all three native
jobs and their package smoke steps, verifies all six downloads against release digests,
checksum sidecars and build artifacts, checks embedded source IDs, and runs packaged Linux
GUI/TUI launch and editing checks before publishing the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `c7ecc44e7d48b6fd36fbea7ba4ef5769f066828d3e46a1b83727a6adff5c9969` |
| Linux ARM64 | `b2fb7aeaadeba113b5057bbd71a3ef0139acf115d60b8e08ee02b589355e1163` |
| Linux x86_64 | `e06507f8a8ca0d77bbaa6b1ab45cbe3d73358d45b7b004c1cbe098726053c55e` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Limits

Native AppKit/macOS interaction, including the embedded fonts' weights there,
physical-display timing, trackpads, fresh Homebrew installs on each platform and prolonged
live-provider sessions remain unverified. Native CLI/signature checks do not establish
interactive macOS acceptance. macOS packages are ad-hoc signed. AUR repository metadata is
updated separately; an AUR submission is not claimed.
