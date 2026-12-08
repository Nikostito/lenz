# Lenz 0.0.29 beta validation — 2026-12-08

Release source: `e78bc04191221949d39661ea1886b67a9bdd8199`, annotated tag
`v0.0.29`, after PR #93 (Lenz SQL: a database console for SQLite, DuckDB, PostgreSQL and
Redshift, with its desktop and terminal apps).
[Lenz 0.0.29 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.29)
was published at 11:32:36 UTC on 2026-12-08.

## Local gates

`scripts/ci-local.sh` ran on the PR head before the squash merge and, through the pre-push
hook, on the release commit. Both use Rust 1.100.1 and the repository Cargo profiles with no
compiler or profile overrides. The release-commit run reports 75 Cargo test-result groups with
zero failures, 88 Python checks, strict Clippy, panic budgets, standalone TUI release builds and
the production size check (stripped GUI 82,311,536 bytes, under the 85,000,000-byte budget); the
supervisor returns 0 in 481 seconds. The PostgreSQL tests (`LENZ_PG_TESTS=1`, disposable
`postgres:18-alpine` containers) and the DuckDB tests against the v2.0.0 CLI passed on the
branch after the bug-search fixes; they were not repeated on the release commit.

The Windows lint in `ci-local.sh` (`LENZ_CHECK_WINDOWS=1`) was not run: the Windows target's
standard library is not installed where the gates ran. The Windows build is covered by the
native runners below.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0); among its figures, a
million synthetic commits lay out in 365 ms. It was not compared alternately with 0.0.28.

The Lenz SQL measurements in the release notes (first page, Stop, memory, idle CPU, executable
sizes) were taken on the branch before the bug-search fixes and are not repeated here. Those
fixes change Stop, Reload, fetch and export paths in Lenz SQL and the grid's scrolling in its
window; they do not touch Lenz Diff, and in Lenz Code they change only what a host hides
(test and hierarchy gutter controls) and copy in the terminal editor's host interface.

## Native packages and publication

Before the merge, a test build of `release.yml` on the PR branch
([48036352819](https://github.com/aantoniadis/lenz/actions/runs/48036352819)) packaged all four
targets: the first builds of Lenz SQL on Ubuntu 22.04 (glibc 2.35), macOS 26 and Windows
Server 2022.

Native builds: [48044161790](https://github.com/aantoniadis/lenz/actions/runs/48044161790), the
tag push's run; all four package jobs and their package checks passed, the Windows write-path
tests included, and it attached the draft. Verification/publisher:
[48044215039](https://github.com/aantoniadis/lenz/actions/runs/48044215039), the 0.0.27 preparer
(a tag-push build) and the 0.0.28 publisher (eight downloads, the Windows job required, the
sidecar's `*` marker accepted) with the version and source commit changed; the packaged Linux
`lenz-sql` and `lenz-sql-tui` also have to print the release source in `--version`. It verifies
all eight downloads against release digests, checksum sidecars and build artifacts, and runs
packaged Linux GUI/TUI launch and editing checks for Lenz Diff and Lenz Code before publishing
the beta. It does not launch Lenz SQL's window or terminal app beyond `--version` and the
package check's launcher routing.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `afe05e1a07c1470268f180ff25c47466f77b32b7587e5e216cdf8317860bb53c` |
| Linux ARM64 | `adc346dbdee9a372a23b9bb6fbb09ad2c645492c93339eff00f6c0d8962dddd2` |
| Linux x86_64 | `04c624c8f24443905e9df2ba49aa3a84a12d2fe39188847ee76376f447f2cd51` |
| Windows x64 | `17a8033567cbdc03d3b35260fd7073837655ab6b478522d4a7ba14e986f787f1` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Limits

No interactive walkthrough of the packaged release was recorded. Lenz SQL is unverified on
native macOS (the Keychain included), on a Windows desktop and against a live Redshift cluster.
Native AppKit/macOS interaction, physical-display timing, trackpads, fresh Homebrew installs on
each platform and prolonged live-provider sessions remain unverified. macOS packages are ad-hoc
signed and Windows executables are not code-signed. AUR repository metadata is updated
separately; an AUR submission is not claimed.
