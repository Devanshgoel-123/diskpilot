# Releasing DiskPilot

Releases are normally built on GitHub Actions from a tag. `scripts/release-local.sh` builds, notarizes and uploads the same files from a Mac; a release built that way has no GitHub build attestation, and its notes must say so.

## Where work happens

Features are developed in a private repository, `Devanshgoel-123/diskpilot-dev`, and reach this public repository when they are released. In a local clone, `origin` is the public repository and `private` is the development one, with `remote.pushDefault` set to `private`, so a plain `git push` never publishes anything.

- Day to day: branch, commit and `git push` (to `private`). Open pull requests in `diskpilot-dev`.
- The Rust checks in CI and the Release workflow run only in the public repository. In the private one, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` in `src-tauri` before merging.
- Contributions to the public repository: merge them there, then bring them into the private one with `git pull origin main` and `git push`.
- The full history becomes public with each release, so never commit anything to the private repository that should stay private, such as keys or customer data.

## Steps

1. Make sure `main` is green in CI.
2. Bump the version in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, and refresh `src-tauri/Cargo.lock` (`cargo check` in `src-tauri`).
3. Write the release notes in `docs/releases/vX.Y.Z.md`. Describe what changed for the person using the app, not the code.
4. Commit as `release: X.Y.Z` and tag `vX.Y.Z`. Push to `private` first, then publish: `git push origin main vX.Y.Z`. This is the step that makes the release's code public.
5. The Release workflow first checks that the tag matches the version in all four files and that the tag holds its release notes (`scripts/check_release_versions.py`); it stops before building otherwise. It then builds the universal app, lays out the disk image window with `dmgbuild` (`scripts/dmg/`: the app on the left, Applications on the right, a background with an arrow), checks that the update archive was signed with the key in `tauri.conf.json` (`scripts/check_update_key.py`), checks the app's signature and architectures, records a signed build provenance attestation, and creates a **draft** release with `DiskPilot.dmg`, its SHA-256 checksum and the notes. Only maintainers can see a draft.
6. Download the draft's DMG (`gh release download vX.Y.Z -R Devanshgoel-123/diskpilot`), check the checksum and run `gh attestation verify DiskPilot.dmg -R Devanshgoel-123/diskpilot`, then open it on a Mac to confirm it launches without a warning.
7. Publish the draft (`gh release edit vX.Y.Z --draft=false -R Devanshgoel-123/diskpilot`), then re-run the workflow's "Update the Homebrew tap" job so the cask points at the new version.

A published DMG is never replaced: the workflow fails if the release already has one. To rebuild a release, delete it on GitHub first, on purpose.

### Repository settings that protect releases

These are set on GitHub, not in the code:

- Settings > General > Releases: turn on **immutable releases**, so a published release's files cannot be changed.
- Settings > Rules > Rulesets: add a tag ruleset for `v*` that blocks updates and deletions.
- Settings > Actions > General: require actions to be pinned to a full-length commit SHA.

The landing page links to `releases/latest/download/DiskPilot.dmg`, so it picks up the new release without changes.

## Updates

DiskPilot updates itself from 0.6 on. The app reads `latest.json` from the latest published release, downloads `DiskPilot.app.tar.gz`, verifies it against the public key in `tauri.conf.json` and installs it. Drafts are invisible to the app, so nobody is offered an update before the release is published.

Create the key pair once, on your own Mac, and keep the private key safe: losing it means existing installs can no longer update.

```sh
pnpm tauri signer generate -w ~/.tauri/diskpilot-updater.key
```

Put the contents of `~/.tauri/diskpilot-updater.key.pub` in `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`, and add two repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the contents of the private key file) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Without the secret, releases are built without an update archive; with it, the workflow refuses to build while the public key is still the placeholder.

## Signing and notarization

Without an Apple Developer ID the app is signed ad hoc, and macOS asks people to confirm in **System Settings > Privacy & Security** the first time they open it. To remove that step, join the Apple Developer Program, then add these repository secrets. The Release workflow uses them automatically when they are present.

| Secret                       | Value                                                                                                             |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `APPLE_CERTIFICATE`          | Your **Developer ID Application** certificate exported as `.p12`, base64-encoded (`base64 -i cert.p12 \| pbcopy`) |
| `APPLE_CERTIFICATE_PASSWORD` | The password you set when exporting the `.p12`                                                                    |
| `APPLE_SIGNING_IDENTITY`     | The certificate name, for example `Developer ID Application: Your Name (TEAMID)`                                  |
| `APPLE_API_ISSUER`           | Issuer ID of an App Store Connect API key (Users and Access > Integrations)                                       |
| `APPLE_API_KEY`              | The key ID of that API key                                                                                        |
| `APPLE_API_KEY_P8`           | The contents of the downloaded `AuthKey_<id>.p8` file                                                             |

With these secrets present the build is signed, notarized and stapled, and the workflow verifies that Gatekeeper accepts it. Set all six or none: if only some are set, or one is empty, the release fails instead of quietly shipping an ad hoc build. Never commit any of these values.

## Windows

The Release workflow also builds the Windows installers, `DiskPilot-Setup-x64.exe` and `DiskPilot-Setup-arm64.exe` (NSIS, installed for the current user, so no administrator rights are needed; the WebView2 bootstrapper is embedded for PCs without WebView2). Each comes with a SHA-256 checksum, a build provenance attestation and, with the updater key, a `.sig` file. The publish job adds `windows-x86_64` and `windows-aarch64` entries to the same `latest.json`, signed with the same updater key, so installed copies update themselves like the Mac app.

### Code signing with SignPath Foundation

The installers are signed through [SignPath Foundation](https://signpath.org), which gives open-source projects a free certificate; Windows names "SignPath Foundation" as the publisher. Until it is set up, the installers are unsigned, so Windows SmartScreen warns on first run and Smart App Control may block them, and the workflow says so in a notice.

The Windows job signs in two rounds, because the program goes inside the installer: it builds `diskpilot.exe` (`tauri build --no-bundle`), uploads it as an artifact and has SignPath sign it, builds the installer around the signed program (`tauri bundle`), then has SignPath sign the installer. Signing changes the installer, so the updater signature (`.sig`) is made again afterwards with `tauri signer sign`. Each round checks the signature with `Get-AuthenticodeSignature`. Each signing request waits up to two hours for approval: approve it in SignPath, so a release asks for four approvals (the app and the installer, for x64 and arm64).

To set it up:

1. Apply at [signpath.org/apply](https://signpath.org/apply). The conditions are on [signpath.org/terms](https://signpath.org/terms); the code signing policy they ask for is [diskpilot.live/code-signing](https://diskpilot.live/code-signing) (`site/content/code-signing.md`), linked from the home page footer and every release's notes.
2. Turn on multi-factor authentication for GitHub and SignPath.
3. In SignPath, connect the project to this repository with GitHub as a trusted build system, and create an artifact configuration (slug `exe-files`) that signs every `.exe` in the uploaded zip, restricted to the product name DiskPilot:

   ```xml
   <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
     <zip-file>
       <pe-file path="*.exe" product-name="DiskPilot" max-matches="unbounded">
         <authenticode-sign />
       </pe-file>
     </zip-file>
   </artifact-configuration>
   ```

4. Add the repository variable `SIGNPATH_ORGANIZATION_ID` and the secret `SIGNPATH_API_TOKEN` (an API token of a CI user that may submit to the release-signing policy). If SignPath names things differently, set `SIGNPATH_PROJECT_SLUG` (default `diskpilot`), `SIGNPATH_POLICY_SLUG` (default `release-signing`) and `SIGNPATH_ARTIFACT_CONFIGURATION_SLUG` (default `exe-files`) as repository variables.

Keep the same certificate for every release, so SmartScreen reputation carries over.

Pushes to `feat/windows*` branches also build both installers in CI (`installer-windows` in `ci.yml`) and attach them to the run as artifacts, to try on a PC before a release.

Toast notifications need DiskPilot's AppUserModelID, which the installer registers on its Start menu shortcut. A copy run with `pnpm tauri dev` or straight from `target` may show no notifications.

### Microsoft Store

The Store version is the same `diskpilot.exe` in an MSIX package
(`src-tauri/windows/msix/AppxManifest.xml`, built by
`scripts/windows/make-msix.ps1`). The Store re-signs it after certification,
so it needs no certificate of ours, and Windows shows no SmartScreen warning
for it. DiskPilot sees at run time that it runs from the package: its own
update checks are off (the Store updates it) and Open at sign-in is not
offered.

One-time setup:

1. Create a free individual developer account at
   <https://storedeveloper.microsoft.com> with a personal Microsoft account,
   and verify your identity.
2. In Partner Center (<https://aka.ms/submitwindowsapp>), choose **New
   product** > **MSIX or PWA app** and reserve the name **DiskPilot**.
3. Open **Product management** > **Product identity** and set three
   repository variables (Settings > Secrets and variables > Actions >
   Variables) from it:
   - `MSIX_IDENTITY_NAME`: Package/Identity/Name
   - `MSIX_PUBLISHER`: Package/Identity/Publisher (`CN=...`)
   - `MSIX_PUBLISHER_DISPLAY_NAME`: Package/Properties/PublisherDisplayName

Each release, the Windows jobs upload `microsoft-store-x64` and
`microsoft-store-arm64` artifacts on the release run. Download both and
upload the two `.msix` files under **Packages** in a new Store submission.
Without the variables the packages use a placeholder identity: they build,
but the Store rejects them.

The package declares one restricted capability, which certification asks
about:

- `runFullTrust`: DiskPilot is a desktop app that reads the whole disk to
  measure it, like the installed version.

Do not add `allowElevation`: certification denied it (policy 10.6.3,
December 2026). The Store build hides **Faster whole-drive scan**, which
restarts DiskPilot as administrator; the installer download keeps it.

To try the package on a PC before submitting, use the
`DiskPilot-windows-*-store-test` artifact from CI on a `feat/microsoft-store`
branch: import `DiskPilot-test.cer` into **Local Machine > Trusted People**,
then open the `.msix`.
