# Releasing Spellcraft

Build on an Apple silicon Mac. GitHub Actions checks the code on macOS and
Windows. The release commands use the existing Mac packaging script and
the Windows signing PC. Signing credentials stay off GitHub runners.

**Already have a draft?** Keep its original `release/vX.Y.Z/` directory and
run `npm run release:verify` from the repository root. This compares the draft
with the staged commit, changelog notes and local files. Rebuilding the same
version overwrites those files and can produce different hashes.

## Prepare the version

1. Review merged changes since the last release against [Unreleased](../CHANGELOG.md). Move the relevant bullets below a new heading such as `## [0.3.0] - 2027-01-15`, using the real version and build date. Keep `## [Unreleased]` above it. Include installation requirements, signing status and known limitations for this build. The notes generator adds download names and checksum instructions.
2. For a new version, run `npm version 0.3.0 --no-git-tag-version` with the chosen version. Match it in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `core/Cargo.toml`. The eval harness has its own version. Run the following in the repository root to refresh local crate versions in all three lockfiles and preview the release notes.

   ```sh
   for crate in core evals src-tauri; do
     cargo metadata --manifest-path "$crate/Cargo.toml" --format-version 1 --offline > /dev/null
   done
   npm run release:check
   ```

   If dependencies aren't cached, omit `--offline`. Review the manifest and lockfile diffs. Submit the release changes for review, including the changelog. Wait for [CI](../.github/workflows/ci.yml) to succeed on the merged commit on `main`.
3. Use a clean checkout of that commit with the project as `origin`. Don't create a tag yet. Install [development prerequisites](../CONTRIBUTING.md), configure the [Windows signing PC](windows.md#rebuild-from-macos) and log in to the GitHub CLI with repository write access. Confirm the repository with `gh repo view`.

## Build and test

```sh
npm ci
rustup install
rustup target add x86_64-pc-windows-gnu
APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" npm run release:prepare
```

Use the same Mac certificate as the previous release so that users keep their
Accessibility access. `security find-identity -v -p codesigning` lists yours.
Without the variable the Mac app is ad hoc signed, and the script says so.

This rebuilds both installers, checks the Mac signature, Hardened Runtime
and DMG, and runs SignTool on Windows. No GitHub upload happens here.
In the ignored `release/vX.Y.Z/` directory, review `notes.md` and check that
`commit.txt` matches `git rev-parse HEAD`. Run `shasum -a 256 -c SHA256SUMS`
inside that directory. The three release assets are

| Asset | Purpose |
| --- | --- |
| `Spellcraft_X.Y.Z_arm64.dmg` | macOS 12+ on Apple silicon, Apple Development certificate, unnotarized |
| `Spellcraft_X.Y.Z_x64-setup.exe` | Windows 10/11 x64 NSIS setup, development certificate |
| `SHA256SUMS` | One SHA-256 per installer |

Checksums detect changed downloads. They don't establish publisher identity.
These builds can trigger OS warnings. For publicly trusted distribution,
use Apple Developer ID signing and notarization, and a trusted, timestamped
Windows code signature. Update the installation notes if signing changes.

Test the actual installers on each platform before publication. Check the
version, first launch, tray or menu bar, shortcut and settings after restart.
Use [the Mac checklist](verification.md) and [Windows checks](windows.md#verify-a-build)
for selection, Copy, Retry, Replace and unsafe targets. Record what was tested
and any limits. Live rewrites cost money.

## Draft and publish

From the repository root on the build commit, run

```sh
npm run release:draft
```

The command checks the staged files against the commit, notes and checksums,
requires successful push CI for the same SHA on `main`, and stops for an
existing tag or release. It creates a draft targeting that SHA and verifies
the uploaded files against GitHub's SHA-256 digests. It never publishes.
For an existing draft, use `npm run release:verify` to repeat the read-only
checks with the staged files. To independently check the downloaded bytes,
use a fresh directory on your Mac.

```sh
tag=v$(node -p "require('./package.json').version")
downloads=$(mktemp -d)
gh release download "$tag" --dir "$downloads"
cmp "release/$tag/SHA256SUMS" "$downloads/SHA256SUMS"
(cd "$downloads" && shasum -a 256 -c SHA256SUMS)
```

If an upload fails, inspect the draft before retrying. Upload only a missing
asset with `gh release upload "$tag" "release/$tag/FILENAME"` using its actual
filename, then repeat verification. If the target or bytes are wrong, discard
the faulty draft after review and rebuild. Keep published tags and assets
unchanged and issue fixes in a new patch version.

When ready, open the verified draft in [Releases](https://github.com/AwaleSagar/spell-craft/releases),
review the notes, target and assets, then choose **Publish release**. This
creates the version tag. Confirm the tag points to the staged commit with
`git ls-remote --tags origin "refs/tags/$tag"` and repeat the download check.
Downloads inherit the repository's visibility.
