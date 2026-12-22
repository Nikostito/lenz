# Lenz 0.0.34 beta validation — 2026-12-22

Release source: `42e2ad7`, annotated tag `v0.0.34`, after PR #102 (Lenz Diff, Code and SQL: a new look on the desktop
and in the terminal) and #103 (launchers and icons for Lenz Diff and Lenz SQL; programs found from Finder).
[Lenz 0.0.34 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.34)
was published at 19:25:32 UTC on 2026-12-22.

## Local gates

The steps of `scripts/ci-local.sh` ran on the release commit, in parallel lanes, with the repository Cargo profiles
and no compiler or profile overrides, and passed: 4,832 tests, none failed. The PostgreSQL checks, the old-git run and
the Windows lint (`LENZ_CHECK_WINDOWS=1`) are opt-in and were not run; the native Windows runner covers that build. The
stripped `lenz` is 83,043,824 bytes, under the 85,000,000-byte limit.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0). It was not compared alternately with
0.0.33.

## Native packages and publication

Before the tag, a test build of PR #103's merge
([51112601534](https://github.com/aantoniadis/lenz/actions/runs/51112601534)) passed on all four platforms, with
`codesign --verify --strict` on the three macOS bundles; GitHub had cancelled its macOS job twice for lack of a runner.
The tag push's build ([51137030157](https://github.com/aantoniadis/lenz/actions/runs/51137030157)) passed the four
package checks and the release job.

Verification/publisher: the 0.0.33 preparer and publisher with the version and source commit changed. Its first run
([51147626548](https://github.com/aantoniadis/lenz/actions/runs/51147626548)) verified all eight downloads and the
packaged command lines and desktop launches, then stopped: `scripts/tui-bench.py` waited for the terminal's `F2 details`
hint, which the new look no longer shows in every frame. The script now waits for `F10 commands`; the package was not
changed. The second run ([51148264622](https://github.com/aantoniadis/lenz/actions/runs/51148264622)) passed every
check and published the beta. Nothing was published before it.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `274efa4543dc8d99346eee815ab151322cfb49087359d13ff18524b2563c0542` |
| Linux ARM64 | `a3bd43679187ab13b357b219502da846f530027b62b5be8fbf460e1164ceec51` |
| Linux x86_64 | `9fcaf6232d2b3438253af4a65b22b10b904e67c43ad8ad2e5de4b5607c28d8b4` |
| Windows x64 | `8ca540a91377a57fb72047beef647401fe087d201912ed25cb04be476017d283` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew installation on every supported
platform is not claimed.

## Limits

No interactive walkthrough of the packaged release was recorded. The three macOS apps were built and signature-checked,
but opening them from Finder, their icons in the Dock and finding command-line programs from there are unverified, as
is the new look on macOS and on a Windows desktop. Native AppKit/macOS interaction, physical-display timing, trackpads,
fresh Homebrew installs on each platform and live Redshift remain unverified. macOS packages are ad-hoc signed and
Windows executables are not code-signed. An AUR submission is not claimed.
