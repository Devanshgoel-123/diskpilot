---
title: DiskPilot code signing policy
h1: Code signing policy
description: How DiskPilot's Windows and Mac releases are signed, who can approve a release, and what the signature promises.
updated: 2026-11-30
---

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## What is signed

The Windows installers, `DiskPilot-Setup-x64.exe` and `DiskPilot-Setup-arm64.exe`, and the DiskPilot program inside them are signed with a certificate issued to SignPath Foundation. The Mac app and disk image are signed with the maker's own Apple Developer ID and notarized by Apple.

Every signed file is built by [GitHub Actions](https://github.com/Devanshgoel-123/diskpilot/actions/workflows/release.yml) from the source in the [public repository](https://github.com/Devanshgoel-123/diskpilot), using the build scripts in that repository. Nothing built on a personal computer is signed. Each release also carries a SHA-256 checksum and a GitHub build provenance record, which `gh attestation verify` checks.

Windows releases up to and including 0.6.8 were published before this policy and are not code-signed.

## Team roles

- Committers and reviewers: [Devanshgoel-123](https://github.com/Devanshgoel-123), the repository's maintainer. Changes proposed by anyone else, such as pull requests, are reviewed by the maintainer before they are merged.
- Approvers: [Devanshgoel-123](https://github.com/Devanshgoel-123). Every release is approved by hand in SignPath before it is signed.

Everyone in these roles uses multi-factor authentication for GitHub and SignPath.

## Privacy

What DiskPilot sends over the network, and why, is described in the [privacy policy](/privacy).

## Reporting a problem

If you find a signed DiskPilot file that you believe was not built from this repository, or anything else wrong with a release, [open an issue](https://github.com/Devanshgoel-123/diskpilot/issues/new) or write to [devanshgoel.dev@gmail.com](mailto:devanshgoel.dev@gmail.com).
