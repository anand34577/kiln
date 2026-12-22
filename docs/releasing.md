# Releasing and updates

## Making the files

```powershell
cargo build --release --locked -p kiln-app
python tools/starter.py      # once per platform; refuses to overwrite target/starter
./tools/package.ps1
```

`target/dist` then holds a Windows installer (needs Inno Setup 6), a portable ZIP,
`SHA256SUMS-windows.txt` and, with `-BaseUrl`, the `latest.json` feed. On Linux and macOS,
`sh tools/package.sh` makes an archive and its checksum. Use `-NoInstaller` for the ZIP alone.

The installer works without administrator rights. A desktop icon and an entry in `PATH` are
offered, not preselected. Uninstalling leaves settings, projects and the private Arduino data
folder alone.

Keep older artifacts out of `target/dist`: the packaging tests and the release job compare a
ZIP against the version in `Cargo.toml`, and a second version in the same folder makes a
wildcard pick the wrong file. Move finished artifacts somewhere else (for example
`target/dist-archive/<version>/`) before building the next version.

## The starter kit

A packaged build ships `starter/` beside the executable: Arduino CLI 1.5.1, the Arduino AVR
core 1.8.8 with its compiler and avrdude, and six libraries. On first launch Kiln copies it into
the user's data folder and points the Arduino CLI path at the copy, so no system toolchain and
no network are needed.

Python is used to prepare and test releases. Running a packaged Arduino build uses the
executables inside the kit. The Windows starter test removes Python and system Arduino tools
from the child process's PATH. Git integration and the optional PlatformIO backend use their
respective system tools.

- `tools/starter.py` downloads the Arduino CLI for the host, verifies its SHA-256, installs the
  core and libraries, compiles a sketch that includes every bundled library, then writes
  `manifest.json`. It also removes the runner's `inventory.yaml` and its download caches.
- To move to a newer kit, change the pins at the top of `tools/starter.py`, rebuild the kit, and
  raise the workspace version. An existing installation sees a different `manifest.json` and
  copies the new bundled files over the old ones while keeping anything the user installed.
- A copy that was interrupted is made again from the kit; the app says so and offers a retry.
- `python tools/check-starter.py <path-to-kiln>` builds a sketch with three bundled libraries
  through the packaged executable, with `KILN_STARTER_HOME` pointed at a temporary folder, so it
  proves the private copy works without touching a real installation.
- The file inventory, upstream links and the notice work still open are in
  [the third-party inventory](THIRD-PARTY.md).

## Verify locally before tagging

```powershell
python -B -m unittest discover -s tools -p test_release.py -v
./tools/test-package.ps1                 # hashes, extraction, version, contents
./tools/test-package.ps1 -TestInstaller  # also install and uninstall, in a clean account
python tools/check-starter.py target/package-test-*/kiln-*-windows-x86_64/kiln.exe
target/actionlint.exe .github/workflows/*.yml
```

`test-package.ps1` refuses to replace a registered installation and fails if the bundle
contains `.kiln`, `.pio`, `.git` or `kiln_secrets.h`.

## Automated publishing

For a hardware-free release check, run the [developer checks](DEVELOPING.md)
and `python tools/check-esp32.py target/release/kiln.exe` with the pinned
ESP32 core installed. The full sweep builds eleven targets and checks for
nonempty ELF and application images. Use `target/release/kiln` on Unix.
Record physical upload, boot and recovery results separately.

On the pushed branch run `gh workflow run release.yml --ref BRANCH`.
Identify runs with `gh run list --branch BRANCH` and follow each with
`gh run watch RUN_ID --exit-status`. Check both push and pull request
events. After merging, verify the default branch checks and documentation
deployment, then tag the tested merge commit.

Commit and push the workspace, including `Cargo.lock`, examples, packaging scripts, `docs` and
the workflow files. Branch pushes and pull requests run CI. A `v*` tag runs the release
workflow and must match the `kiln-app` version exactly.

```sh
git tag -a v0.7.0 -m "Kiln 0.7.0"
git push origin v0.7.0
```

**Pushing the tag publishes automatically after verification.** There is no manual publish step.
Versions with a suffix like `v0.7.0-rc.1` publish as prereleases without replacing the latest
stable download. Keep published tags immutable: for a fix, raise the version and tag again.

The packages go onto a draft release rather than into the workflow's artifact storage. Release
assets are not artifact storage, so a bundle carrying the toolchain, near 300 MB per platform,
cannot use up the account's Actions storage and stop a release from being made. The draft is
invisible until the last job publishes it, so a run that fails half way leaves nothing for
anyone to download.

### The rehearsal

`release.yml` also runs on `workflow_dispatch`. A manual run builds, tests and packages on
Windows, Linux and macOS, and checks the exact archive each host produced, then stops before
`verify` and `publish`, which only run for a tag. It opens no release and stores no artifacts,
so a rehearsal costs no storage. `tools/release.py` uses the workspace version instead of a tag
when it is asked, so the checks work without a tag to publish. Run it before tagging.

Jobs and permissions:

| Job | Runs on | Writes? |
| --- | --- | --- |
| `validate` | Ubuntu | Checks the tag against `Cargo.toml`, runs the release-script tests and, for a tag, opens the draft release (`contents: write`) |
| `package` | Windows, Ubuntu, macOS | Builds, tests, prepares the kit, packages and checks the exact archive it just made. For a tag it adds its packages to the draft (`contents: write`) |
| `verify` | Ubuntu, tags only | Downloads the packages from the draft, re-hashes every file, assembles `latest.json` and `SHA256SUMS`, and puts the feed back (`contents: write`) |
| `publish` | Ubuntu, tags only | `contents: write`. Writes the notes and flips the draft to published |

Each platform job extracts its own archive into a folder named for the version and runs
`check-starter.py` against that exact path, so an older extraction cannot be picked up. The
Windows job additionally installs and uninstalls the installer under a throwaway GUID.

The built-in `GITHUB_TOKEN` is sufficient when repository and organization policies permit
release creation. Restrict creation of `v*` tags with a repository ruleset. No personal token or
separate upload server is needed.

After publication, compare the tag commit with the tested merge and check
`gh release view v0.7.0 --json isDraft,isPrerelease,url,assets`. Verify that
the public `latest.json` names the same version, that every download URL
resolves to a published asset and that each digest agrees with
`SHA256SUMS`. Check the published guide and Wiki for the new version.

## Build an offline ESP32 package

Prepare a portable package with the complete Espressif Arduino 4.0.0 core and its host tools:

```powershell
cargo build --release --locked -p kiln-app
python tools/starter.py --with-esp32
./tools/package.ps1 -WithESP32
```

On Linux and macOS, use `python3 tools/starter.py --with-esp32` and
`sh tools/package.sh --with-esp32` after building. Extract the resulting `-esp32` archive
and use the executable inside. It prepares the bundled tools in Kiln's local data directory
on first launch, so ESP32 Verify works without a Boards Manager download. Use
`python tools/check-starter.py <path-to-extracted-kiln>` to check the packaged Uno, ESP32
and ESP32-C3 builds.

Windows uses the executables in the Espressif core. The Linux and macOS starter kits include
a checksummed Python Build Standalone runtime so Espressif's build and upload scripts work
with either a bundled core or a core installed through Boards Manager.
Kiln uses it only for the bundled Arduino CLI. Its version, source archive and checksum
are recorded in the kit manifest.

Allow room for the multi-gigabyte SDK, its download cache, the extracted package and its
private copy. The standard GitHub release includes the lightweight AVR starter kit.

## The update check

Kiln checks the official GitHub release feed at startup by default. Open the **Update available**
notification for details, or open **Preferences → Updates** to change startup checks or select
**Check now**. To use a custom public repository, enter a feed URL in this format:

```text
https://github.com/OWNER/REPO/releases/latest/download/latest.json
```

The feed selects the Windows installer for windows-x86_64, the Linux archive for linux-x86_64
and the macOS archive for the built architecture. The Windows ZIP is a separate release asset.
Private repositories require authenticated access which the current updater does not provide.
An empty custom feed field uses the official Kiln feed.

Everything goes over HTTPS, redirects included. The download is saved to the Downloads folder
only if size and SHA-256 match, never over an existing file, and Kiln never starts it.

## Upgrading an installation

- Settings live in the platform config folder and are read by every version; an unreadable file
  is copied to `settings.invalid.toml` and defaults are used.
- The private toolchain in the data folder is keyed by the kit's `manifest.json`, so a new
  version refreshes it in place and keeps user-installed libraries and cores.
- A portable folder that is moved keeps working: a tool path that points at the old
  `starter/kiln…` location is resolved again on the next launch.
- An installation made before the kit existed (0.2 and earlier) keeps its system Arduino CLI
  until the bundled one is ready, then switches to it. No project files are touched.

## Rolling back

- Pull the release from GitHub (`gh release delete <tag>`) and, if a later build was already
  uploaded, point users at the previous download. Never reuse or force-push a published tag:
  publish a new patch version instead, so an installation that updated can move forward.
- Marking a build as a prerelease keeps `releases/latest` on the previous stable download, which
  is the fastest way to pause a rollout.
- The private toolchain is only replaced by a newer kit; reinstalling the previous version keeps
  working because the seeded folder is not version-keyed.

## Not done

- **Signing.** The files are unsigned, so Windows SmartScreen and macOS Gatekeeper warn. This
  needs certificates that belong to whoever publishes.
- The checksum comes from the same place as the address of the file. It catches damaged
  downloads, not a release server that was taken over. A signature with a key built into Kiln
  would.
- Local validation covered Windows only. The Linux and macOS archives are built and checked by
  the workflow. Manual desktop and physical device testing are separate checks.

## Publishing the documentation

The `Documentation` workflow builds the site and the Wiki pages on changes to the guides, assets,
version or generator. Edit the sources under `docs/wiki` for user guides and `docs` for reference pages.
The workflow replaces generated pages, the sidebar and the footer on each deployment. Publishing is opt-in, because a repository whose
Pages site is not configured should not show a red run on every push:

| Repository variable | Effect when set to `true` |
| --- | --- |
| `KILN_PUBLISH_DOCS` | Uploads the Pages artifact, deploys the site and pushes the generated pages to the Wiki |
| `KILN_UPLOAD_DOCS_ARTIFACT` | Keeps the generated site as a downloadable artifact of the run |

Set them under **Settings > Secrets and variables > Actions > Variables**. Before setting
`KILN_PUBLISH_DOCS`, enable Pages with **GitHub Actions** as the source, and create one page in
the Wiki by hand: a Wiki with no pages has no git repository to push to, and the workflow says
so and stops.

The artifact upload is off by default for a second reason: a free account has a small artifact
storage quota, and a run that fills it makes every later workflow in the repository fail at its
own upload step.
