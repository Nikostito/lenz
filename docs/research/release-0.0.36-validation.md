# Lenz 0.0.36 beta validation — 2026-12-23

Release source: `e56f197`, annotated tag `v0.0.36`, after PR #105 (macOS: icons without a border, one watch per
project, terminals past 1024 open files).
[Lenz 0.0.36 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.36)
was published at 07:01:07 UTC on 2026-12-23.

## Local gates

The steps of `scripts/ci-local.sh` ran on the release commit, in parallel lanes, with the repository Cargo profiles
and no compiler or profile overrides, and passed: 4,843 tests, none failed. The PostgreSQL checks, the keyring test and
the Windows lint are opt-in and were not run. The stripped `lenz` is 85,845,608 bytes, under the 90,000,000-byte limit.

A manual CI run of the PR's commit
([51259936813](https://github.com/aantoniadis/lenz/actions/runs/51259936813)) got no macOS runner and was cancelled. Its
Linux job passed the new tests, then failed 26 Ruby tests for want of `bundle` on the runner; its Windows job stopped at
lint errors in test code that this release does not change.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0). It was not compared alternately with
0.0.35, and the change to folder watching on macOS was not measured there.

## Native packages and publication

The tag push's build ([51263894436](https://github.com/aantoniadis/lenz/actions/runs/51263894436)) passed the four
package checks and the release job on its first attempt.

Verification/publisher: the 0.0.35 preparer and publisher with the version and source commit changed
([51271265203](https://github.com/aantoniadis/lenz/actions/runs/51271265203)). It verified all eight downloads against
the build's artifacts, checked the packaged Linux command lines, desktop and terminal launches, and published the beta.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `1201ed655403f0f82c430dda7045be3fd28e4606a399d88dcd3748e0fc5854f2` |
| Linux ARM64 | `34c007a8d99ddc0e1930ad28741cc04adf19886c4fb55f36c7cd32616b9ea137` |
| Linux x86_64 | `c28178a5160688951b4732e78bfd48442d56905dd4ea990c1688f7faaecf66bb` |
| Windows x64 | `d2db5ae175c1ff35a6b6f7d1b023c1f750e08c15d5518d4f5fe6074ab73be3e9` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew installation on every supported
platform is not claimed.

## Limits

The terminal and folder-watching fixes were built on macOS but not run there. The new Lenz Code icon was seen without a
border on a Mac, in a copy of the 0.0.35 app; those of Lenz Diff and Lenz SQL were not. No interactive walkthrough of the
packaged release was recorded. Physical-display timing, trackpads, a Windows desktop, fresh Homebrew installs on each
platform and live Redshift remain unverified. macOS packages are ad-hoc signed and Windows executables are not
code-signed. An AUR submission is not claimed.
