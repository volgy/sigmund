# Releasing Sigmund

1. Update `workspace.package.version` in Cargo.toml, run `cargo check --workspace` and commit the updated Cargo.toml and Cargo.lock. The desktop, core and server share this version.
2. Run **Build and test** manually on the candidate branch to inspect the four packages. Check desktop startup and rendering on each platform. CI tests the browser, server and desktop analysis path, but does not exercise native GPU windows.
3. From the reviewed commit, push an annotated tag matching the workspace version. For example, for version 0.3.0 run `git tag -a v0.3.0 -m "Sigmund 0.3.0"` and `git push origin v0.3.0`. Only stable vMAJOR.MINOR.PATCH tags are supported.
4. Review the draft on GitHub. Check the generated notes, the two ZIPs, the two tarballs and SHA256SUMS. Download all five files into one directory and run `sha256sum -c SHA256SUMS` (macOS uses `shasum -a 256 -c SHA256SUMS`).
5. Publish the draft as a stable release. **Publish server image** verifies the Linux archives and pushes their server binaries to GHCR as one multi-platform image with version, major.minor and latest tags. Publish versions in ascending order because the moving tags are updated on each publication.
6. Verify the image with `docker buildx imagetools inspect ghcr.io/volgy/sigmund:latest`. On first publication, check package visibility and Actions write access in GitHub Packages. For public downloads the package must be public.

The Dockerfile takes a directory containing `amd64/sigmund-server` and `arm64/sigmund-server` as its build context. For a local single-architecture build, copy the corresponding Linux executable under the matching architecture directory in `target/image/`, then run `docker build -f Dockerfile -t sigmund:local target/image`.
