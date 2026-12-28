# Releasing

Releases are built by GitHub Actions (`.github/workflows/release.yml`) when a
version tag is pushed. Nothing needs to be installed on a user's Mac beyond the
app: updates arrive ready to install.

## The feed must be public

Installed apps fetch three things without signing in to anything: `appcast.xml`,
`services.json` (with its signature) and the release download itself. By default
those live in this repository (the `appcast` branch and GitHub Releases), so
**updates only reach users while this repository is public**. A private
repository still builds, signs and publishes releases, but apps cannot see them.

To keep the source private and still ship updates, publish the feed and the
downloads somewhere public and set the repository variable `FEED_URL` to the
address of `appcast.xml` there. The app reads service configurations from the
same folder.

## One-time setup

1. **Update key.** Download [Sparkle](https://github.com/sparkle-project/Sparkle/releases)
   and run `bin/generate_keys`. It stores a private key in your Keychain and
   prints the public key. Export the private key with
   `bin/generate_keys -x private-key.txt`.
   - Repository **variable** `SPARKLE_PUBLIC_KEY`: the public key.
   - Repository **secret** `SPARKLE_PRIVATE_KEY`: the contents of `private-key.txt`.

   This one key signs app updates and service-configuration updates. Keep the
   private key safe: anyone holding it can ship updates to every install.
2. **Developer ID** (so the app opens without Gatekeeper warnings):
   - variable `CODESIGN_IDENTITY`: e.g. `Developer ID Application: Your Name (TEAMID)`;
   - secrets `MACOS_CERTIFICATE` (the `.p12`, base64-encoded) and `MACOS_CERTIFICATE_PASSWORD`;
   - secrets `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` (an app-specific password) for notarization.

Each part is optional. Without the Developer ID the build is ad-hoc signed;
without the update key the build has updates switched off.

## Cutting a release

1. Set `version` in the root `Cargo.toml` and run `cargo build` to refresh `Cargo.lock`.
2. Commit, then tag and push: `git tag v1.2.0 && git push origin main v1.2.0`.

The workflow tests, builds a universal (Apple Silicon + Intel) app, signs,
notarizes, creates the GitHub release with the DMG, and adds the release to
`appcast.xml` on the `appcast` branch, which is the feed installed apps read.

**Beta channel:** a version with a pre-release part, such as `1.3.0-beta.1`,
becomes a GitHub pre-release and is published on the `beta` channel. Only users
who chose Beta in Settings → Updates receive it.

## Service configurations

Edit `crates/webpod-core/assets/services.json`, increase its `version`, and
merge to `main`. `.github/workflows/services.yml` signs the file and publishes
`services.json` and `services.json.sig` to the `appcast` branch. Installed apps
verify the signature and install it on their next check; no app release needed.

## Recovery

- A bad release: publish a higher version. Sparkle replaces the app atomically
  and only after the download's signature verifies, so a failed or tampered
  download leaves the installed app untouched.
- A bad service configuration: publish a corrected one with a higher version.
  The app also falls back to its built-in catalog if a downloaded one cannot be
  read.

## Dependencies

Dependabot (`.github/dependabot.yml`) opens one grouped pull request a month for
Cargo dependencies and one for GitHub Actions; CI runs the full test suite on each.
Sparkle's version and checksum are pinned in `scripts/package.sh`.
