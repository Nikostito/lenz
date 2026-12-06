# Lenz 0.0.28 beta validation — 2026-12-06

Release source: `b902c0dbff5cd80e9f075f62335bc180688707c8`, annotated tag
`v0.0.28`, after PRs #77 and #92 (the Windows x64 package and release runner; function calls
drawn apart from declarations, with the Ruby and Go fixes).
[Lenz 0.0.28 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.28)
was published at 17:21:25 UTC on 2026-12-06.
Raw logs are retained in `perf-results/release-0.0.28/`.

## Local gates

The pre-push hook ran `scripts/ci-local.sh` on each of the three release pushes: the release
commit with its tag, validated ref and publisher branch; the `release.yml` fix with the updated
publisher; and the publisher's checksum fix. All builds use Rust 1.100.1. Every run reports
57 Cargo test-result groups with zero failures, 88 Python checks, strict Clippy, panic budgets,
standalone TUI release builds and the production size check (stripped GUI 82,307,824 bytes,
under the 85,000,000-byte budget); the supervisor returns 0 in 387, 205 and 139 seconds. All
builds use repository Cargo profiles and no compiler or profile overrides.

The Windows lint in `ci-local.sh` (`LENZ_CHECK_WINDOWS=1`) was not run: the Windows target's
standard library is not installed where the gates ran. The Windows build is covered by the
native runner below.

## Performance

`scripts/perf-check.sh` passed every budget on the release source; the release notes give its
figures. The syntax query compile is about 2 ms longer than before #92, once per language; it
was not compared alternately with 0.0.27. #77 changes no Linux or macOS code path that runs
outside Windows.

## Native packages and publication

The tag push's build, [47672778693](https://github.com/aantoniadis/lenz/actions/runs/47672778693),
packaged all four targets but failed in its attach job: the "No Windows zip" warning in
`release.yml` lacked its closing quote, so bash could not parse the step, and no draft was made.
Test builds skip that job, so the Windows test builds before the merge did not show it. The
quote was closed on main (`6a378cd`) and the tag left unchanged.

Native builds: [47675756910](https://github.com/aantoniadis/lenz/actions/runs/47675756910), one
`workflow_dispatch` of the fixed `release.yml` on main with `tag=v0.0.28`, which checks out and
builds the tag. Verification/publisher: [47678542976](https://github.com/aantoniadis/lenz/actions/runs/47678542976),
the 0.0.27 publisher with the version and source commit changed, and these changes:

- it requires all four native jobs, the Windows job and its package check included, since the
  Windows leg of `release.yml` may fail without failing the run;
- it expects eight downloads (the Windows zip and its sidecar added);
- it accepts only that single dispatch run on `6a378cd` and records the failed tag build as
  superseded; the packaged Linux binaries' `--version` must embed the release source;
- it accepts the Windows sidecar's `*` binary-mode marker (`<hash> *<name>`, as `sha256sum`
  writes it in Git Bash), which made its previous run,
  [47675747676](https://github.com/aantoniadis/lenz/actions/runs/47675747676), stop before
  publishing.

It verifies all eight downloads against release digests, checksum sidecars and build
artifacts, and runs packaged Linux GUI/TUI launch and editing checks before publishing the
beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `93a9b0a1ec488358614297bb159a2f59478ec64973aa7593a7900a4a3ff53d89` |
| Linux ARM64 | `1d3e604f3b6ee3992d005e74551e543c05c23e64ec1e93f5ed6488d5b40992bb` |
| Linux x86_64 | `baae108e421ef171493051bddf29176f8745eef222f72d3ac9cd1cd7011eb84e` |
| Windows x64 | `b40994826a3be3149d4be31cb2a147649d31cd4f184e7c09ff5ca9947b1b587c` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew
installation on every supported platform is not claimed.

## Windows

Before the merge, a Windows-only test build of #77
([47626446343](https://github.com/aantoniadis/lenz/actions/runs/47626446343)) on Windows Server
2022 passed the write-path tests and the package check and opened all four apps, each still
running and drawn after 20 seconds. The release build ran the write-path tests and the package
check again. The executables are not code-signed. Interactive use on a Windows desktop, the
full test suite on Windows (`ci.yml`'s manual Windows job) and SmartScreen behaviour on a
downloaded copy remain unverified; [issue #76](https://github.com/aantoniadis/lenz/issues/76)
asks for reports.

## Limits

No interactive walkthrough of this release was recorded. Native AppKit/macOS interaction,
physical-display timing, trackpads, fresh Homebrew installs on each platform and prolonged
live-provider sessions remain unverified. macOS packages are ad-hoc signed. AUR repository
metadata is updated separately; an AUR submission is not claimed.
