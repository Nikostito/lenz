# Lenz 0.0.30 beta validation — 2026-12-08

Release source: `242cfa6`, annotated tag `v0.0.30`, after PR #94 (Lenz SQL: panel on the right,
editable connections, chart side bar, Table | Chart toggle, CSV button, caret fields) and PR #95
(Lenz Code: a VS Code-style find widget).
[Lenz 0.0.30 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.30)
was published at 15:15:11 UTC on 2026-12-08.

## Local gates

`scripts/ci-local.sh` ran on each PR head before its squash merge and, through the pre-push hook,
on the release commit, with the repository Cargo profiles and no compiler or profile overrides.
All three runs passed. The PostgreSQL and DuckDB CLI tests were not repeated for this release. The
Windows lint (`LENZ_CHECK_WINDOWS=1`) was not run; the native Windows runner covers that build.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0). It was not compared
alternately with 0.0.29.

Lenz Code was compared with `main` before the find widget (`0ed2636`), three alternating runs of
`code-editor-gui-bench.py` and `code-tui-bench.py` on the same machine. Window: edit, undo, redo
and save latency within ±1% (medians 15.87, 2.23, 8.51, 13.31 ms), settled RSS 202.9 MiB (204.5
before). Terminal: first content 5.71 ms (5.59), settled RSS 27.3 MiB (26.8). One terminal run on
the branch failed its find step; the cause (closing find cancelled a search still running) was
fixed in the core before the merge, and the terminal bench then passed five of five runs. Lenz
SQL's panel, chart and field changes were not timed.

## Native packages and publication

Native builds: the tag push's `release.yml` run
([48083419346](https://github.com/aantoniadis/lenz/actions/runs/48083419346)); all four package
jobs and their package checks passed. Verification/publisher:
[48083426208](https://github.com/aantoniadis/lenz/actions/runs/48083426208), the 0.0.29 preparer
and publisher with the version and source commit changed. It verified all eight downloads against
release digests, checksum sidecars and build artifacts, and ran the packaged Linux launch and
editing checks before publishing the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `b54c1a63baaf0b7ef96ff68c144b919d5957f244e409addc0b62792ba4687224` |
| Linux ARM64 | `ddb22237d16fc1dadeb5cd333bc1d93a1748aba1c518320485998e8dc183575b` |
| Linux x86_64 | `3b9a422283ea48aeb745a3261402ffcf3aceeea3af9a67f673cfd717881f8b03` |
| Windows x64 | `42e7d6496c4238baadaec25b27d60adc597da2ce9309775f6ba12c6178eb27db` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Limits

No interactive walkthrough of the packaged release was recorded. The find widget and Lenz SQL's
new panel, charts and fields are unverified on native macOS and a Windows desktop. Native
AppKit/macOS interaction, physical-display timing, trackpads, fresh Homebrew installs on each
platform and live Redshift remain unverified. macOS packages are ad-hoc signed and Windows
executables are not code-signed. An AUR submission is not claimed.
