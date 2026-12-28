# Releasing Sigmund

All workspace crates inherit `workspace.package.version` from Cargo.toml. The tag must match it exactly, including any pre-release suffix. Tagged releases publish automatically after the platform checks pass.

| Trigger | Allowed source | GitHub output | GHCR tags |
|---|---|---|---|
| Manual run | Any branch | Downloadable workflow artifacts | Optional `dev-<8-digit SHA>` |
| `v0.3.0-alpha.1`, `v0.3.0-beta.1`, `v0.3.0-rc.1` | Any branch | Pre-release | Exact version without the v |
| `v0.3.0` | Current tip of main | Stable release and GitHub Pages viewer | `0.3.0`, `0.3`, `latest` |

## GitHub Pages

Set **Settings → Pages → Build and deployment → Source** to **GitHub Actions** once. If the `github-pages` environment restricts deployments, allow release tags matching `v*`.

CI tests the web build both with the embedded server and under `/sigmund/` with server libraries disabled. After a stable release is published, the `pages` job deploys that standalone copy to [the web viewer](https://volgy.github.io/sigmund/). If deployment fails, rerun the failed job on the latest stable release while its Pages artifact is available.

## Homebrew

After a stable release is published, the [Homebrew workflow](.github/workflows/homebrew.yml) updates only `Casks/sigmund.rb` in [volgy/homebrew-tap](https://github.com/volgy/homebrew-tap). It reads the latest stable release and the DMG's SHA-256 from GitHub, installs the candidate cask on macOS and verifies the app signature and server version before pushing. Pre-releases and development builds skip this step.

The cask marks the installed app with the extended attribute `com.volgy.sigmund.installer=homebrew`. CI verifies the marker after installation. A missing or unreadable marker leaves the viewer's normal download links in place.

The manual preflight (`gh workflow run ci.yml --ref main` with image publication off) exercises the same Homebrew job against the latest published stable DMG, including SSH authentication, with a dry-run push. It leaves the tap unchanged. To publish or retry independently, run `gh workflow run homebrew.yml --ref main`. It checks the latest stable release even on a rerun and refuses downgrades or a new checksum for the same version. A Homebrew failure does not block Pages or undo the GitHub release.

The `homebrew` environment allows branch `main` and tags matching `v*`. Its `TAP_DEPLOY_KEY` secret is the private half of a write-enabled deploy key on `volgy/homebrew-tap`. The key can write to the entire tap. Keep it separate from the Apple signing credentials and review workflow changes before merging or tagging.

## Development builds

In **Actions → Build and test → Run workflow**, select the branch. Leave the image checkbox clear for packages only. Alternatively, run one of these commands with GitHub CLI.

```sh
gh workflow run ci.yml --ref feature/example
gh workflow run ci.yml --ref main -f publish_image=true
```

Download the packages under **Artifacts** on the run page. Manual runs leave the version and Git tags unchanged. The workflow must be present on the default branch for manual dispatch.

Click the Sigmund logo or run `sigmund-server --version` to identify a build. A local checkout shows the version with a development suffix and commit ID. Tracked edits add `.dirty`. Archives without Git metadata fall back to the Cargo version.

## Build the macOS disk image locally

On an Apple Silicon Mac with the [build prerequisites](README.md#start-on-desktop) and Python 3.11 or newer, run `trunk build --release` followed by `./macos/dmg.sh`. The script builds the app with the embedded viewer, installs the pinned packaging tools in `target/dmg-venv` and verifies `target/release/Sigmund.dmg`. Open the image in Finder to check the layout. Local builds and manual workflow runs use ad hoc signing and require no Apple credentials.

## macOS release signing

For a stable or pre-release tag, the native job passes the tested app to `sign-macos` as the `macos-bundle` artifact. A fresh macOS runner signs the server and app with Hardened Runtime and secure timestamps, builds and signs the DMG, then submits the DMG to Apple. CI checks the accepted submission against the DMG checksum, staples the ticket and verifies the image and app with Gatekeeper. Only then does it upload `sigmund-<version>-macos-arm64.dmg` for publication. A failure blocks GitHub Releases, GHCR and Pages.

In **Settings → Environments → macos-signing**, allow only **Tag** matching `v*`. Anyone who can push those tags can run workflow code with these credentials. Restrict tag creation to trusted maintainers and review the tagged commit, including pre-releases from other branches.

| Environment secret | Value |
|---|---|
| `BUILD_CERTIFICATE_BASE64` | Base64 of the password-protected Developer ID Application `.p12` containing the private key |
| `P12_PASSWORD` | Password used to export the `.p12` |
| `APP_STORE_CONNECT_KEY_BASE64` | Base64 of the App Store Connect team API key `.p8` with Developer access |
| `APP_STORE_CONNECT_KEY_ID` | Key ID for that team key |
| `APP_STORE_CONNECT_ISSUER_ID` | Issuer ID from App Store Connect |

Keep the files outside the checkout. To rotate a file secret on macOS, pipe `base64 -i /path/to/file` into `gh secret set SECRET_NAME --repo volgy/sigmund --env macos-signing`. Update the corresponding password or IDs as well. Each signing step removes its temporary keychain before the next step. Only the notarization step receives the API credentials.

For a rejection, inspect the Apple submission ID and issues in the signing job log. After a timeout, Apple may still be processing that submission. A rerun of the failed signing job submits a new image. Rerun within two days while the internal bundle is available, or rerun all jobs for the same tag. Never substitute a development DMG.

## Review the release notes

Before tagging a stable release or pre-release, review the changes since the previous release and commit `release-notes/v<VERSION>.md` on the release branch. Include the full suffix for pre-releases. See [v0.5.0](release-notes/v0.5.0.md) for an example.

Use one to six top-level Markdown bullets starting with `- ` or `* `. Keep the whole file within 200 words. Lead with what users can do or what changed for them. Mention any action needed to upgrade. Group related commits, skip internal churn, and link the full comparison on GitHub. Check the summary against the diff.

The local release hook displays the committed notes for review during the preview. Both the hook and tagged CI reject missing notes, invalid bullet counts, excessive length and common placeholders. Review accuracy and wording before confirming the release. GitHub publishes the file from the tagged commit, including when resuming a draft. Development builds do not need notes.

## Publish a version

Install Node.js 22 or newer and `cargo install cargo-release --version 1.1.7 --locked`. Use a clean, up-to-date branch with push access to origin. Preview first. The command with `--execute` updates Cargo.toml and Cargo.lock, commits, tags and pushes after confirmation. Publishing to crates.io is disabled.

For a release candidate on any branch, run the following from the workspace root.

```sh
cargo release --workspace 0.3.0-rc.1
cargo release --workspace 0.3.0-rc.1 --execute
```

For a stable release, check out main and synchronize it with origin first. Choose a new version higher than the previous stable release.

```sh
cargo release --workspace 0.3.0
cargo release --workspace 0.3.0 --execute
```

The local hook checks the branch name. CI checks the tag against the fetched main tip because Git tags do not carry a source branch. If main requires a pull request, merge the version and lockfile bump through review, then tag that exact main commit with `git tag -a v0.3.0 -m "Sigmund v0.3.0"` and `git push origin v0.3.0`. Run the workflow manually before tagging to check native rendering on each target.

## Publication and recovery

Both Linux runners test a local container. The publication job combines the tested Linux server binaries into one multi-platform image. The Dockerfile expects a build context containing `LICENSE`, `amd64/sigmund-server` and `arm64/sigmund-server`. A local native build needs `LICENSE` and the directory for its architecture.

After GHCR accepts the image, GitHub Actions uploads the four packages and SHA256SUMS to a draft and publishes it automatically. A failure between these operations can leave an image live before the GitHub release. Re-run failed jobs on the same run to finish an incomplete draft. Published release assets are left intact. Avoid rerunning older stable image jobs because they update the moving tags.

On first publication, check GHCR visibility and package write access. Verify both platforms with `docker buildx imagetools inspect ghcr.io/volgy/sigmund:0.3.0`. To verify downloads, place the four packages and SHA256SUMS in one directory and run `sha256sum -c SHA256SUMS` or `shasum -a 256 -c SHA256SUMS` on macOS.
