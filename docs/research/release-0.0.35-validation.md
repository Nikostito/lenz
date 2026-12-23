# Lenz 0.0.35 beta validation — 2026-12-23

Release source: `a5b30e2`, annotated tag `v0.0.35`, after PR #104 (GPUI 0.3, library updates, and Lenz SQL without
schema limits, with Connect, Disconnect and the reason a connection did not open).
[Lenz 0.0.35 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.35)
was published at 05:32:48 UTC on 2026-12-23.

## Local gates

The steps of `scripts/ci-local.sh` ran on the release commit, in parallel lanes, with the repository Cargo profiles
and no compiler or profile overrides, and passed: 4,838 tests, none failed. The PostgreSQL checks (11 tests) and the
keyring test are opt-in and passed on PR #104 before its merge; they were not repeated on the release commit. The
stripped `lenz` is 85,845,608 bytes, under the limit, which this release raises from 85,000,000 to 90,000,000 bytes.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0). The comparison with 0.0.34 is in the
[optimization notebook](../optimization-notebook.md).

## Native packages and publication

Before the merge, a test build of PR #104
([51163872651](https://github.com/aantoniadis/lenz/actions/runs/51163872651)) passed on all four platforms. The tag
push's build ([51175814446](https://github.com/aantoniadis/lenz/actions/runs/51175814446)) passed the four package
checks and the release job on its third attempt: GitHub had cancelled the macOS job twice for lack of a runner.

Verification/publisher: the 0.0.34 preparer and publisher with the version and source commit changed
([51257072733](https://github.com/aantoniadis/lenz/actions/runs/51257072733)). It verified all eight downloads against
the build's artifacts, checked the packaged Linux command lines, desktop and terminal launches, and published the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `7d45d54046828f02990fabe005f51df03a109501e9cfe380d158e52f79dd82cc` |
| Linux ARM64 | `9296bd1d165a18004eb97c07986f88fbc6e946e211eddebd2646d36c199391cb` |
| Linux x86_64 | `b78b40b9917d68dfc459b0c0151445234f21c710d32b682040cc1de371af6180` |
| Windows x64 | `bc08f9a5ac70ef1ebe108857754964e4c70f367daab4a02fc7176de0d6edf209` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew installation on every supported
platform is not claimed.

## Limits

No interactive walkthrough of the packaged release was recorded. The three macOS apps were built and signature-checked,
but GPUI 0.3's drawing on a macOS or Windows desktop is unverified, as are opening the apps from Finder and their icons
in the Dock. Native AppKit/macOS interaction, physical-display timing, trackpads, fresh Homebrew installs on each
platform and live Redshift remain unverified. macOS packages are ad-hoc signed and Windows executables are not
code-signed. An AUR submission is not claimed.
