---
title: DiskPilot code signing policy
h1: Code signing policy
description: How DiskPilot's Mac and Windows releases are signed, who can approve a release, and what each download promises.
updated: 2026-12-23
---

## What is signed

- **Mac:** the app and the disk image are signed with the maker's own Apple Developer ID and notarized by Apple, which macOS checks when you open them.
- **Microsoft Store:** the [Microsoft Store version](https://apps.microsoft.com/detail/9NC72N4SRNK0) is signed by Microsoft when it is published, and Windows checks that signature when it installs.
- **Windows installers:** the direct downloads, `DiskPilot-Setup-x64.exe` and `DiskPilot-Setup-arm64.exe`, are not code-signed yet, so Windows SmartScreen asks you to confirm the first time. Updates DiskPilot installs itself are signed with DiskPilot's own update key, and the app checks that signature before installing.

Releases are built by [GitHub Actions](https://github.com/Devanshgoel-123/diskpilot/actions/workflows/release.yml) from the source in the [public repository](https://github.com/Devanshgoel-123/diskpilot), using the build scripts in that repository. Each release also carries a SHA-256 checksum and a GitHub build provenance record, which `gh attestation verify` checks.

## Team roles

- Committers and reviewers: [Devanshgoel-123](https://github.com/Devanshgoel-123), the repository's maintainer. Changes proposed by anyone else, such as pull requests, are reviewed by the maintainer before they are merged.
- Approvers: [Devanshgoel-123](https://github.com/Devanshgoel-123). Every release is approved by hand before it is published.

Everyone in these roles uses multi-factor authentication for GitHub.

## Privacy

What DiskPilot sends over the network, and why, is described in the [privacy policy](/privacy).

## Reporting a problem

If you find a signed DiskPilot file that you believe was not built from this repository, or anything else wrong with a release, [open an issue](https://github.com/Devanshgoel-123/diskpilot/issues/new) or write to [devanshgoel.dev@gmail.com](mailto:devanshgoel.dev@gmail.com).
