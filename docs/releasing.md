# Releasing OpenSecond

Releases are GitHub releases of this repository, made by `.github/workflows/release.yml` and
`cargo xtask release` ([ADR 0032](adr/0032-github-releases.md)). A release goes through five
steps, each of which checks the one before it:

1. **Tag**: a maintainer pushes `vX.Y.Z-alpha.N`, `-beta.N`, `-rc.N` or `vX.Y.Z` on a commit of
   `main`.
2. **CI builds and drafts**: the tag's workflow run builds the servers and the Windows installer
   and opens a draft release with them.
3. **The Mac signs**: on the Mac whose Keychain holds the Developer ID identity,
   `cargo xtask release mac --tag <tag>` builds, signs and notarizes the macOS disk image and
   server, uploads them to the draft and starts the publish stage.
4. **CI publishes**: the publish stage scans every asset, writes the updater's signed feeds and
   `SHA256SUMS`, writes the notes, publishes the draft, and dispatches `website.yml` on `main` to
   refresh the static channel feeds on `opensecond.ai/releases/v1/`.
5. **Live**: the release page lists everything, `opensecond.ai/releases/v1/` serves the new channel
   feeds within a few minutes (`max-age=300`), and the apps on its channel find it.

Phone builds for Google Play and TestFlight are made with `cargo xtask release android`,
`release ios` or `release mobile`. They can be cut from the same tag, so that every platform shares
one version and build number, or [on their own](#phones-on-their-own) from a mobile tag or a commit
of `main`, without a server and desktop release.

## Versions

OpenSecond is in **alpha**. A version goes through these stages, each a tag:

| Stage | Tag | GitHub | Title | Channel |
| --- | --- | --- | --- | --- |
| Alpha | `vX.Y.Z-alpha.N` | pre-release | OpenSecond 0.1.0 alpha 1 | `alpha` |
| Beta | `vX.Y.Z-beta.N` | pre-release | OpenSecond 0.1.0 beta 2 | `beta` |
| Release candidate (optional) | `vX.Y.Z-rc.N` | pre-release | OpenSecond 0.1.0 RC 1 | `rc` |
| Final | `vX.Y.Z` | release | OpenSecond 0.1.0 | `stable` |

- N runs from 1 to 32 in each stage, without leading zeros.
- `X.Y.Z` must equal `version` in the root `Cargo.toml`. Start a new version with a pull request
  that changes it; the tags themselves change no file.
- The build number is `X*1,000,000 + Y*10,000 + Z*100 + S`, where S is N for alpha, 32 + N for
  beta, 64 + N for an RC and 99 for the final. It rises through the lifecycle: `v0.1.0-alpha.1` is
  10001, `-beta.1` 10033, `-rc.1` 10065 and `v0.1.0` 10099. The Windows installer's version is
  `X.Y.(Z*100 + S)`, so `0.1.1` for `v0.1.0-alpha.1` and `0.1.99` for `v0.1.0`.
- The app's update channels: Alpha installs every release, Beta installs beta, RC and final
  releases, and Stable installs final releases only. The newest build wins, and moving to a later
  channel never goes back to an older build.
- `cargo xtask release version v0.1.0-alpha.1` checks a tag and prints every value.

## Cutting a release

The first release is `v0.1.0-alpha.1`:

```sh
git switch main && git pull --ff-only
cargo xtask release version v0.1.0-alpha.1   # checks the tag against the workspace version
git tag -a v0.1.0-alpha.1 -m "OpenSecond 0.1.0 alpha 1"
git push origin v0.1.0-alpha.1
```

Then wait for the tag's run of the **Release** workflow (`gh run watch`), and do the Mac's step
below. Later stages are the same with their tag (`v0.1.0-beta.1`, `v0.1.0-rc.1`, `v0.1.0`).

### Release notes

A release can have hand-written notes in `docs/releases/<tag>.md` (for example
`docs/releases/v0.1.0-alpha.1.md`), committed before the tag. When the tagged commit has them,
the publish stage puts them at the top of the release page, above GitHub's list of merged pull
requests, and uses them (as plain lines, at most 4,000 bytes) as the notes the app shows. Without
them, the app shows the list of merged pull requests. Keep them short and in plain words: what's
new, and the known rough edges.

## What the workflow checks

On the tag (the **plan** job), before building anything:

- the tag is `vX.Y.Z-alpha.N`, `-beta.N` or `-rc.N` (N 1 to 32) or `vX.Y.Z`, without leading
  zeros, and its `X.Y.Z` is the
  workspace's version;
- the tagged commit is on `main`;
- CI's `ci-ok` check passed on that commit (it waits up to an hour for a run in progress).

Before publishing (the **publish** job):

- the release is still a draft, marked pre-release exactly when the tag is an alpha, beta or RC;
- it holds every built asset below but the feeds and sums (the desktop apps, the servers, and the
  runner's and the command line's archives and installers); whatever else is on the draft is downloaded,
  scanned and listed in `SHA256SUMS` too (feeds and sums from an earlier attempt are made anew);
- every asset, unpacked (archives, the disk image, the installer), and every binary's strings
  pass gitleaks with the repository's `.gitleaks.toml` (through
  `.github/actions/release-scan/binaries.toml`, which allows only the few addresses that
  dependencies compile into the binaries) and with the private rules in `PRIVATE_WORDS_TOML`;
  so do the feeds, the sums and the notes it writes;
- the feeds and sums it signed verify against the public update key the app trusts.

A pull request that changes the release machinery (the workflow, `xtask/`, the installer's
sources, `crates/opensecond-api/src/releases.rs`) runs a **dry run**: the same builds plus an
unsigned universal macOS build, the same scan, and a feed signed with a key made for the run. It
has no secrets and no environment, publishes nothing, and keeps its outputs as the run's
artifacts.

## The Mac's step

Once, on the Mac:

- the Developer ID Application identity in the login Keychain
  (`security find-identity -v -p codesigning` lists it);
- notary credentials: either a keychain profile made from the App Store Connect API key,
  `xcrun notarytool store-credentials opensecond-notary --key <AuthKey_ID.p8> --key-id <ID> --issuer <issuer UUID>`,
  or the key file in place, given to each run with `--notary-key`, `--notary-key-id` and
  `--notary-issuer` (it is read where it is, never copied);
- both Rust targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`;
- `gh auth login` with access to the repository's releases and workflows.

Each release, from a clean checkout of the tag:

```sh
git fetch --tags origin
git switch --detach v0.1.0-alpha.1
export OPENSECOND_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)"
cargo xtask release mac --tag v0.1.0-alpha.1 --keychain-profile opensecond-notary
```

It checks the checkout (clean, exactly at the tag, the same commit as the tag on `origin`), that
the tag's build-stage run ("Release v0.1.0-alpha.1 (build)") succeeded and that the draft exists; then builds under `nice` (`-j 4`
unless given), signs, notarizes, runs Gatekeeper's checks on each disk image, uploads
`OpenSecond-V-macos-arm64.dmg`, `OpenSecond-V-macos-x64.dmg`, and `opensecond-server-V-macos-universal.tar.gz` to the draft, and
starts the publish stage. Before starting it, it signs the runner: CI puts
`opensecond-runner-V-macos-arm64.tar.gz` and `…-macos-x64.tar.gz` on the draft unsigned (an
unsigned binary hangs behind the macOS firewall), and `release mac` downloads each into a
private folder, signs `opensecond-runner` (hardened runtime, timestamp, identifier
`ai.opensecond.runner`), notarizes it as a zip, repacks it with the same folder, names and modes
(checking that `tar -tzf` lists the same entries) and uploads it again with `--clobber`. It does
the same for the command line's `opensecond-V-macos-arm64.tar.gz` and `…-macos-x64.tar.gz`
(binary `opensecond`, identifier `ai.opensecond.cli`). For a tool with no archives on the draft it
says so and skips it. `--no-publish` stops before starting the publish stage.

## Mobile builds (Android and iOS)

`apps/mobile/app.config.ts` (`apps/mobile/src/config/release.ts`) reads `OPENSECOND_BUILD` and
`OPENSECOND_VERSION` directly from the environment:

- `OPENSECOND_BUILD` sets both Android `versionCode` and iOS `CFBundleVersion`: the version's ADR 0032
  build number (e.g. `10006` for `0.1.0-alpha.6`) or the one given with `--build`, with no per-release
  edit to `app.config.ts`.
- `OPENSECOND_VERSION` provides the plain `X.Y.Z` store marketing version (`CFBundleShortVersionString`,
  Android `versionName`, since App Store Connect rejects pre-release suffixes there) and sets
  `OpenSecondVersion` in iOS `Info.plist`.
- Leaving `OPENSECOND_BUILD` unset keeps safe local development fallbacks; invalid values fail config
  evaluation immediately.

Mobile store artifacts are built locally from a clean checkout (never uploaded to GitHub Releases).

### Phones on their own

What to build is one of:

| Options | Builds | Version and build number |
| --- | --- | --- |
| `--tag v0.1.0-alpha.20` | the shared release tag | the tag's, as on every platform |
| `--tag mobile-v0.1.0-alpha.21` | a tag for the phones only | the tag's; `X.Y.Z` need not be the workspace's |
| `--version 0.1.0-alpha.21` | the checked-out commit of `main`, untagged | the version's |

`--build N` with any of them sets the build number (iOS `CFBundleVersion`, Android `versionCode`)
apart from the version, for example to upload a version again.

```sh
git switch main && git pull --ff-only
git tag -a mobile-v0.1.0-alpha.21 -m "OpenSecond for phones 0.1.0 alpha 21"
git push origin mobile-v0.1.0-alpha.21
git switch --detach mobile-v0.1.0-alpha.21
cargo xtask release mobile --tag mobile-v0.1.0-alpha.21 --notes
```

- The release workflow runs on `v*` tags only, so a mobile tag starts no server or desktop release.
- The commit must be on `main`, which the command fetches to check. It doesn't wait for CI: check
  that `ci-ok` passed on the commit first.
- The stores only take a rising build number, so it must be above that of every `v*` and `mobile-v*`
  tag the commit contains. The command can't see a number that was only given with `--build`: raise
  it past the last upload yourself, or the store refuses it.
- Shared and mobile tags draw on the same numbers. Once a mobile release is ahead, a shared tag with
  a lower number still releases the server and desktop, but its phone build needs a mobile tag or
  `--build` (the command warns).
- Notes come from `docs/releases/<tag>.md` (`docs/releases/mobile-v0.1.0-alpha.21.md`; the same name
  for `--version 0.1.0-alpha.21`). An artifact whose build number isn't its version's own has the
  number in its name (`OpenSecond-0.1.0-alpha.21-build.10025-ios.ipa`).

Phones and servers of different ages work together through the API's versions and features
([api.md](api.md#versions-and-features)), not through equal release numbers.

### Android (Google Play AAB)

Prerequisites: Node 22, pnpm, JDK 17+ (`jarsigner`), Android SDK (`ANDROID_HOME`), the upload
keystore properties file (`OPENSECOND_ANDROID_KEYSTORE_PROPERTIES`), and optionally
`GOOGLE_SERVICES_FILE` for FCM push.

```sh
git fetch --tags origin
git switch --detach v0.1.0-alpha.6
export OPENSECOND_ANDROID_KEYSTORE_PROPERTIES=/path/to/opensecond-android-keystore.properties
cargo xtask release android --tag v0.1.0-alpha.6 --notes
```

`release android` checks the clean tag checkout against `origin`, runs `expo prebuild --platform android --clean`
and Gradle `bundleRelease` (`--abis` defaults to `armeabi-v7a,arm64-v8a,x86_64`), verifies
`jarsigner` (refusing debug-signed bundles), inspects the `.aab` proto manifest (`ai.opensecond.mobile`,
`versionCode`, `versionName`) and packaged ABIs, writes `target/bundle/OpenSecond-<version>-android.aab`
plus `.sha256`, and with `--notes` writes/prints 500-character Play release notes from
`docs/releases/<tag>.md`.

### iOS (TestFlight IPA, macOS only)

Prerequisites: macOS with Xcode, CocoaPods, your Apple Team ID (`APPLE_TEAM_ID`), and—when passing
`--upload`—either an App Store Connect API key (`OPENSECOND_ASC_KEY`, `OPENSECOND_ASC_KEY_ID`,
`OPENSECOND_ASC_ISSUER`) or a login keychain item (`OPENSECOND_APPLE_ID`, `OPENSECOND_ASC_KEYCHAIN_ITEM`).

```sh
git fetch --tags origin
git switch --detach v0.1.0-alpha.6
export APPLE_TEAM_ID=ABCDE12345
cargo xtask release ios --tag v0.1.0-alpha.6 --notes --upload
```

`release ios` checks the clean tag checkout against `origin`, runs `expo prebuild --platform ios --clean --no-install`
and `pod install`, archives (`xcodebuild archive`) and exports (default `--export-method app-store-connect`,
automatic signing or `--provisioning-profile` for manual), verifies `Info.plist` inside the exported
`.ipa` (`CFBundleIdentifier`, `CFBundleShortVersionString`, `CFBundleVersion == OPENSECOND_BUILD`,
`OpenSecondVersion`), writes `target/bundle/OpenSecond-<version>-ios.ipa` plus `.sha256`, writes/prints
TestFlight notes (up to 4,000 characters) with `--notes`, and optionally uploads via `xcrun altool`
without logging credentials.

### Building both together

```sh
cargo xtask release mobile --tag v0.1.0-alpha.6 --notes
```

`release mobile` validates enabled targets up front and runs `android` then `ios` from the same clean
checkout (pass `--skip-ios` off macOS or `--skip-android` when building iOS only).

## The assets

V is the full version (`0.1.0-alpha.1`).

| Asset | What it is | Made by |
| --- | --- | --- |
| `OpenSecond-V-macos-arm64.dmg`, `…-macos-x64.dmg` | The desktop app for macOS 13+, Apple silicon and Intel, with the server inside (ADR 0030); signed, notarized and stapled | the Mac |
| `OpenSecond-V-windows-x64.exe` | The desktop installer for Windows 10 2004+ x64, per-user install, with the server (Authenticode-signed when Azure Trusted Signing is configured in `release`, else unsigned preview) | CI |
| `opensecond-server-V-linux-x64.tar.gz`, `…-linux-arm64.tar.gz` | The server alone, for Linux | CI |
| `opensecond-server-V-macos-universal.tar.gz` | The server alone, for macOS; signed and notarized | the Mac |
| `opensecond-server-V-windows-x64.zip` | The server alone, for Windows | CI |
| `opensecond-runner-V-linux-x64.tar.gz`, `…-linux-arm64.tar.gz`, `opensecond-runner-V-windows-x64.zip` | The runner for Linux and Windows | CI (runner-release.yml) |
| `opensecond-runner-V-macos-arm64.tar.gz`, `…-macos-x64.tar.gz` | The runner for macOS; signed and notarized | CI builds, the Mac signs |
| `install-runner.sh`, `install-runner.ps1` | The runner's installers, with V written in | CI (runner-release.yml) |
| `opensecond-V-linux-x64.tar.gz`, `…-linux-arm64.tar.gz`, `opensecond-V-windows-x64.zip` | The `opensecond` command line ([cli.md](cli.md)) for Linux and Windows | CI (cli-release.yml) |
| `opensecond-V-macos-arm64.tar.gz`, `…-macos-x64.tar.gz` | The command line for macOS; signed and notarized | CI builds, the Mac signs |
| `install-cli.sh`, `install-cli.ps1` | The command line's installers, with V written in: they fetch this release's archive and check it against `SHA256SUMS` | CI (cli-release.yml) |
| `opensecond-desktop-macos.json`, `opensecond-desktop-windows.json` | The updater's feeds: the release, its notes, and each installer's URL, size, SHA-256 and minisign signature | the publish stage |
| `SHA256SUMS`, `SHA256SUMS.minisig` | The SHA-256 of every other asset, and its signature by the update key | the publish stage |

Each server archive holds the binary, `LICENSE-MIT`, `LICENSE-APACHE` and `README.md`. Each command line
archive holds `opensecond` (`opensecond.exe` on Windows), `LICENSE-MIT` and `LICENSE-APACHE` in one
folder named like the archive.

## When a step fails

Nothing is public until the publish stage's last command, so a failed release is a draft to fix
or throw away.

- **The plan job fails** (a malformed tag, a commit not on `main`, CI not green): delete the tag
  (`git push origin :refs/tags/<tag>` and `git tag -d <tag>`), fix, and tag again.
  For a CI run that was still going, rerun the plan once it's green: `gh run rerun <run id>`.
- **A build fails in CI**: if it was a flake, `gh run rerun <run id> --failed`, or redo the whole
  stage with `gh workflow run release.yml --ref <tag> -f tag=<tag> -f stage=build`. If the code needs
  a fix, delete the draft (`gh release delete <tag> --yes`) and the tag, merge the fix, and
  tag again; for a pre-release, the next number (`-alpha.N+1`) avoids reusing a tag anyone may
  have fetched.
- **`release mac` fails**: it changes nothing on GitHub before its upload, so fix the cause (a
  notarization rejection is in `target/bundle/notary-log.txt`) and run it again. After a failure
  between the upload and the publish stage, run it again (uploads replace the assets) or start
  the stage by hand: `gh workflow run release.yml --ref <tag> -f tag=<tag> -f stage=publish`.
- **The publish stage fails**: read why (a scan finding names the file; a missing asset is
  listed). Fix the asset (rerun the build or `release mac`) and start the stage again with the
  command above; it replaces the feeds and sums it wrote before. A scan finding in a binary
  means a source change: delete the draft and the tag, fix, and tag again.
- **The static feeds on `opensecond.ai` are stale**: `publish` triggers `.github/workflows/website.yml`
  on `main`, and manual edits or deletions of releases in GitHub also trigger it via `on: release`.
  To refresh them by hand: `gh workflow run website.yml --ref main`.

## Secrets and keys

The GitHub environment **`release`** holds the workflow's secrets, and its deployment rule admits
`v*` tags only. Tagged Windows builds (`server` on `windows-x64`, `windows`) and `publish` bind to
it (`pull_request` dry runs bind to no environment and run unsigned). No Apple credential is in GitHub.

- **`UPDATE_SIGNING_KEY`**: the update key's secret half, an unencrypted minisign secret key
  file. Its public half is in `apps/desktop/electron/updater.ts` (`TRUSTED_UPDATE_KEYS`) and in
  `release.yml` (`UPDATE_PUBLIC_KEY`). To rotate it:
  1. `cargo xtask release keygen --out-dir <a private folder>` writes `opensecond-update.key`
     (mode 0600) and `opensecond-update.pub`, and prints the key id and public key;
  2. ship a release whose app trusts both the old and the new key (add the new one to `TRUSTED_UPDATE_KEYS`);
     it is still signed with the old key;
  3. once installed apps have that release, put the new key in the secret
     (`gh secret set UPDATE_SIGNING_KEY --env release < opensecond-update.key`), change
     `UPDATE_PUBLIC_KEY` in `release.yml`, and drop the old key from `TRUSTED_UPDATE_KEYS` in a later
     release;
  4. keep an offline backup of the secret file, then delete the working copy.

  A key that leaked is rotated the same way, faster: the old key stops being trusted in the very
  next release.
- **`PRIVATE_WORDS_TOML`**: the gitleaks rules for words that must not appear in a release. To
  change them: `gh secret set PRIVATE_WORDS_TOML --env release < private-words.toml`.
- **`AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`, `AZURE_SIGNING_PROFILE`** (optional, in the `release` environment): Microsoft Artifact Signing (formerly Azure Trusted Signing) credentials and account metadata for Windows Authenticode signing. Store the tenant/client/secret values as environment secrets (`gh secret set <NAME> --env release`) and the endpoint/account/profile as environment variables or secrets. When all six are set on a tagged build, `release.yml` signs `opensecond-server.exe` and the Electron NSIS installer; when absent, builds fail open to unsigned preview binaries.
- **On the Mac, not in GitHub**: the Developer ID Application certificate (renewed in Apple's
  developer account and imported into the Keychain; set the new name in `OPENSECOND_SIGN_IDENTITY`)
  and the App Store Connect API key used for notarization (revoked and made anew in App Store
  Connect, then stored again with `xcrun notarytool store-credentials opensecond-notary …`).
- **Mobile signing credentials (local only, never in GitHub)**:
  - Android: the upload keystore and `.properties` file (`OPENSECOND_ANDROID_KEYSTORE_PROPERTIES`)
    and optional Firebase `google-services.json` (`GOOGLE_SERVICES_FILE`).
  - iOS: `APPLE_TEAM_ID`, distribution certificates/profiles in Xcode, and TestFlight upload
    credentials (`OPENSECOND_ASC_KEY` / `OPENSECOND_ASC_KEY_ID` / `OPENSECOND_ASC_ISSUER` or
    `OPENSECOND_APPLE_ID` / `OPENSECOND_ASC_KEYCHAIN_ITEM`).

## Signing the Windows installer

`.github/workflows/release.yml` and `apps/desktop/scripts/sign-windows.cjs` wire fail-open
Authenticode signing using Microsoft Artifact Signing (formerly Azure Trusted Signing) via
`signtool.exe` and `Azure.CodeSigning.Dlib.dll` (`.github/actions/setup-azure-signing`):

1. When all six `AZURE_*` settings are configured in the `release` environment on a tagged build,
   the `server` (`windows-x64`) and `windows` jobs sign `opensecond-server.exe`, `OpenSecond.exe`, the
   NSIS uninstaller, and `OpenSecond-<version>-windows-x64.exe` with SHA-256 and Microsoft's RFC 3161
   timestamp server (`http://timestamp.acs.microsoft.com`), then verify with `signtool verify /pa /v`.
2. When those settings are absent (dry runs, forks, or before Azure Identity Validation completes),
   signing is skipped cleanly and `publish` keeps the SmartScreen preview note on the release page;
   once a signed installer is present, `publish` omits the SmartScreen warning automatically.
3. Follow-up: in `apps/desktop/electron/updater.ts`, verify the downloaded Windows installer's
   Authenticode signature and publisher as well as its minisign signature before launching it.
