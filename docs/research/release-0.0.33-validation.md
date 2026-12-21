# Lenz 0.0.33 beta validation — 2026-12-21

Release source: `09bd584`, annotated tag `v0.0.33`, after PR #98 (Lenz Code: Claude Code and pi in the terminal show
how code works, off by default; it includes #100), #99 (a terminal test waits for the parse) and #101 (the AI
features guide).
[Lenz 0.0.33 beta](https://github.com/aantoniadis/lenz/releases/tag/v0.0.33)
was published at 11:50:15 UTC on 2026-12-21.

## Local gates

The steps of `scripts/ci-local.sh` ran on the release commit, in parallel lanes, with the repository Cargo profiles
and no compiler or profile overrides, and passed; they also passed on PR #98's head with `main` merged in, the same
tree without the version change. The lanes add a test run of the build without the `ai` feature. The PostgreSQL
checks, the old-git run and the Windows lint (`LENZ_CHECK_WINDOWS=1`) are opt-in and were not run; the native
Windows runner covers that build. The stripped `lenz` is 82,332,528 bytes, under the 85,000,000-byte limit.

## Performance

`scripts/perf-check.sh` passed every budget on the release source (exit 0). It was not compared alternately with
0.0.32. The AI features' own frames, layout and memory were measured on the PR (see the optimization notebook);
program size, start and ten-tab memory were last compared with `main` before canvas files, the agent panel and pi.

## Native packages and publication

Native builds: the tag push's `release.yml` run
([50779342693](https://github.com/aantoniadis/lenz/actions/runs/50779342693)). In its first attempt GitHub cancelled
the macOS job after 15 minutes because no Apple Silicon runner took it ("not acquired by Runner … due to capacity
constraints"); the other three package jobs passed. The rerun of the failed jobs passed, with all four package checks
and the release job.

Verification/publisher: [50779379890](https://github.com/aantoniadis/lenz/actions/runs/50779379890), the 0.0.32
preparer and publisher with the version and source commit changed. Its first attempt stopped on the failed build; its
second found the new draft but `gh release download` answered "release not found" 13 seconds later; the third
verified all eight downloads against release digests, checksum sidecars and build artifacts, ran the packaged Linux
launch and editing checks, and published the beta. Nothing was published before the third attempt.

| Archive target | SHA-256 |
| --- | --- |
| Apple Silicon | `f3365b5418a8f4580e10b31461785b687c40d2081da5771f63bb3ba4e794c9e7` |
| Linux ARM64 | `e4f5daf7702017a7819e19e80330f96c0de2d111450c7983212f5ad20a10dfa4` |
| Linux x86_64 | `0174897fd3cf999890beb2fef227e1051443e60b68570e988a8b0e7c90a6f444` |
| Windows x64 | `75a5ffc9a695049ad052417875f6d630406429280459f6f29108c8287c926c8a` |

Homebrew and repository Arch metadata use the published sidecars. A fresh Homebrew installation on every supported
platform is not claimed.

## Limits

No interactive walkthrough of the packaged release was recorded. The AI features were tried with Claude Code 2.1.351
and pi 1.10.0 on Linux only, with scripted models in tests and Claude Code with a real model; pi with a real model,
native macOS and a Windows desktop are unverified. Native AppKit/macOS interaction, physical-display timing,
trackpads, fresh Homebrew installs on each platform and live Redshift remain unverified. macOS packages are ad-hoc
signed and Windows executables are not code-signed. An AUR submission is not claimed.
