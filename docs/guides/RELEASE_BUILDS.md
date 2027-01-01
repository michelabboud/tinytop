# Release Binary Builds

TinyTop has an on-demand GitHub Actions workflow for building release binaries on native hosted runners.

## Workflow

Open:

```text
Actions -> Build release binaries -> Run workflow
```

The workflow file is:

```text
.github/workflows/build-binaries.yml
```

## Inputs

| Input | Required | Values | Purpose |
| --- | --- | --- | --- |
| `platform` | Yes | `all`, `linux`, `windows`, `macos` | Selects which platform family to build (`linux` builds both `x86_64` and `aarch64`). |
| `release_tag` | No | Existing tag, for example `v0.30.0` | Release tag to attach assets to when release upload is enabled. |
| `upload_to_release` | Yes | `true` or `false` | When true, uploads built assets to `release_tag` with overwrite behavior. |
| `sync_manifests` | No | `true` (default) or `false` | When `upload_to_release=true` and `platform=all`, automatically updates and commits `Formula/tinytop.rb`, `packaging/homebrew/tinytop.rb`, and `packaging/scoop/tinytop.json` with the new SHA-256 hashes. |
| `publish_crates` | No | `false` (default) or `true` | Publishes all five workspace crates to crates.io in dependency order (requires `CARGO_REGISTRY_TOKEN` repository secret). |

For uploads or registry publication, dispatch from the exact version tag and set `release_tag` to that same tag. The release must already exist for uploads. Manifest sync requires the same source version on main.

## Assets

| Platform input | Runner | Feature | Asset |
| --- | --- | --- | --- |
| `linux` | `ubuntu-24.04` | `linux-collector` | `tinytop-linux-x86_64` |
| `linux` | `ubuntu-24.04-arm` | `linux-collector` | `tinytop-linux-aarch64` |
| `windows` | `windows-2025` | `windows-collector` | `tinytop-windows-x86_64.exe` |
| `macos` | `macos-15-intel` | `macos-collector` | `tinytop-macos-x86_64` |
| `macos` | `macos-15` | `macos-collector` | `tinytop-macos-aarch64` |

`platform=all` builds every row above.

Every asset has a sibling checksum file:

```text
<asset>.sha256
```

## Build behavior

Each matrix row:

1. Checks out the repository.
2. Selects stable Rust.
3. Builds the `tinytop` (`tinytop.exe`) binary in release mode (`-p tinytop`) with exactly one platform collector feature.
4. Runs native collector unit tests, binary `--help` / `--version` smoke checks, `scripts/ci-runtime-qa.py` (collect, serve HTTP, MCP `2026-07-28`, `--llm-guide`, `port check`, schema v8, WAL-safe `db backup`), and native OS service + `install.sh` QA.
5. Copies the binary into `dist/`.
6. Writes a SHA-256 checksum.
7. Uploads the binary and checksum as workflow artifacts (and attaches them to `release_tag` when `upload_to_release=true`).

## Attach assets to a release

To attach assets to an existing release:

1. Create or push the tag first.
2. Create the GitHub release for that tag.
3. Run `Build release binaries` from that tag.
4. Set `release_tag` to the tag, for example `v0.1.35`.
5. Set `upload_to_release` to `true`.

The workflow uses:

```bash
gh release upload "$release_tag" <asset> <asset>.sha256 --clobber
```

`--clobber` intentionally replaces an existing asset with the same name, which keeps reruns usable when a platform build needs to be regenerated for the same release tag.

## Notes

- The workflow is manual only; it does not run on every push.
- Windows and macOS binaries are built and verified on native GitHub-hosted runners rather than cross-compiled from Linux.
- Every runner executes both `scripts/ci-runtime-qa.py` and native OS lifecycle QA (Linux `systemd` + `install.sh`, macOS `plutil`/`launchd` + `install.sh`, Windows per-user Scheduled Task + `status` + `--llm-guide`).

## Check a candidate before publishing

Run `cargo publish --manifest-path agent/Cargo.toml --workspace --registry crates-io --locked --dry-run` on a clean candidate. The workspace invocation lets Cargo resolve unpublished siblings together. A run with `--no-verify` checks packaging only. The Linux pull request job runs the build-verifying form without publication credentials. The Windows job exercises native paths and permissions.

The source version advances at checkpoints. `packaging/RELEASE_VERSION` identifies the last release with verified binaries. Change it together with Homebrew, Scoop and winget when running the checksum sync. Do not point package managers at a source checkpoint. The separate link library keeps its own version.

## Verify provenance before qualifying an update

The tagged publication job downloads each build from this run, checks its
packaged checksum and requests GitHub provenance before upload. Build-only
jobs have no signing permission. See [ADR 0067](../adr/0067-update-provenance.md).
Record the immutable source commit independently during release review.
With the reviewed tag, commit and local binary set, run

```sh
gh attestation verify "$binary" --repo michelabboud/tinytop \
  --signer-workflow michelabboud/tinytop/.github/workflows/build-binaries.yml \
  --source-ref "refs/tags/$tag" --source-digest "$commit" \
  --deny-self-hosted-runners
```

Require the approved native asset name, size and digest too. Verify that
altering one byte of a disposable copy fails verification. Keep installation
disabled until the proof and rollback drills in ADR 0067 have real receipts.

For the local Linux qualification drill use Python 3.11 or newer with
the already downloaded reviewed asset. Supply the highest accepted version
as the floor. The script stages a private copy, checks the original proof,
changes one byte in the copy and reruns verification. Neither file executes.

```sh
python3 scripts/qualify-update-proof.py "$binary" --version "${tag#v}" \
  --installed "$installed" --floor "$floor" --commit "$commit" \
  --digest "$sha256" --size "$bytes"
```

Record both diagnostics. A missing tool, network failure or inconclusive
negative control cannot count toward installation approval.
