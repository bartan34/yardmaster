# Releasing

`.github/workflows/release.yml` does the work in two halves:

1. **Build.** Pushing a `vX.Y.Z` tag builds the CLI and MCP server for five targets and
   the tray app for three OSes, and puts everything on a **draft** GitHub Release:
   versioned files, stable-name copies of the app installers, `SHA256SUMS`, and the
   rendered Homebrew, Scoop, and winget files.
2. **Publish.** When you publish that draft, the same workflow runs again and publishes
   to npm, the Homebrew tap, and crates.io, each only if its secret exists.

Nothing reaches a registry or the tap before you have looked at the draft and published
it, and the tap only changes once the downloads it points at are public.

| Channel | Users run | Made by | Needs |
|---|---|---|---|
| Direct downloads | `https://github.com/bartan34/yardmaster/releases/latest/download/<name>` | `app`, `attach` | public repo |
| Homebrew | `brew install bartan34/tap/yardmaster`, `brew install --cask bartan34/tap/yardmaster-app` | `homebrew-tap` | `bartan34/homebrew-tap`, `TAP_GITHUB_TOKEN` |
| npm | `npm i -g yardmaster`, `npx -y yardmaster-mcp` | `npm` | `NPM_TOKEN`, public repo (provenance) |
| crates.io | `cargo install yardmaster-cli yardmaster-mcp` | `crates` | `CARGO_REGISTRY_TOKEN` (optional) |
| Scoop | `scoop install https://github.com/bartan34/yardmaster/releases/latest/download/yardmaster.json` | `attach` (manifest only) | nothing; a bucket is optional |
| winget | `winget install BarisTanriverdi.Yardmaster` | `attach` (manifests only) | a pull request to `microsoft/winget-pkgs` by hand |

Stable download names, on every release next to Tauri's versioned files:
`Yardmaster-macOS-universal.dmg`, `Yardmaster-Windows-x64-setup.exe`,
`Yardmaster-Linux-x86_64.AppImage`, `Yardmaster-Linux-amd64.deb`. `latest/download`
skips pre-releases.

## 1. One-time setup

- [ ] **Make the repository public** (Settings > General > Danger Zone > Change
      visibility). Homebrew, Scoop, winget, and the `latest/download` links fetch release
      files without credentials; npm refuses provenance for a private repository; and
      the `ubuntu-22.04-arm` runner (Linux arm64 CLI) is free only for public
      repositories. On a private repository the Linux arm64 job may wait for a runner that never comes.
- [ ] **Create the tap**, named exactly `homebrew-tap` so `bartan34/tap` resolves:
      `gh repo create bartan34/homebrew-tap --public --add-readme --description "Homebrew tap for Yardmaster"`.
      The first published release creates `Formula/` and `Casks/` in it.
- [ ] **`TAP_GITHUB_TOKEN`**: a fine-grained personal access token
      (github.com/settings/personal-access-tokens/new). Resource owner `bartan34`;
      Repository access "Only select repositories" with `bartan34/homebrew-tap` alone;
      Repository permissions: Contents "Read and write" (Metadata "Read" is added by
      itself), nothing else. Pick an expiry and note it. Then
      `gh secret set TAP_GITHUB_TOKEN --repo bartan34/yardmaster` and paste it.
- [ ] **`NPM_TOKEN`**: on npmjs.com (account with two-factor authentication), Access
      Tokens > Generate New Token > Granular Access Token. Packages and scopes: "Read
      and write", only the seven packages (`yardmaster`, `yardmaster-mcp`,
      `yardmaster-darwin-arm64`, `yardmaster-darwin-x64`, `yardmaster-linux-x64`,
      `yardmaster-linux-arm64`, `yardmaster-win32-x64`); no organization access. A
      package that is not on npm yet cannot be selected, so a release that adds one
      needs "All packages". If npm offers "Bypass two-factor authentication" for the
      token, turn it on: a token that asks for a one-time code cannot publish from CI.
      npm limits write tokens to 90 days, so renew it before each release that is
      further out. Then
      `gh secret set NPM_TOKEN --repo bartan34/yardmaster`.
- [ ] **`CARGO_REGISTRY_TOKEN`** (optional; without it the crates job is skipped): on
      crates.io (signed in with GitHub, e-mail verified), Account Settings > API Tokens >
      New Token, scopes `publish-new` and `publish-update`, crate pattern `yardmaster-*`,
      an expiry. Then `gh secret set CARGO_REGISTRY_TOKEN --repo bartan34/yardmaster`.
      The crates are `yardmaster-core`, `yardmaster-space`, `yardmaster-agents`,
      `yardmaster-mcp`, `yardmaster-cli` (the app crate is `publish = false`; the name
      `yardmaster` on crates.io belongs to someone else).
- [ ] **Updater key** (required for a release, section 11): `TAURI_SIGNING_PRIVATE_KEY` and
      `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Without them the release run stops, because
      the app would offer its users no next version.
- [ ] **Apple signing secrets** (optional, section 7). Without them the app is signed
      ad hoc and the cask's caveat gives the one-time first-launch command.
- [ ] **Windows signing** is not wired up. The NSIS installer is unsigned, so
      SmartScreen shows "Windows protected your PC" (More info > Run anyway) until it is.
- [ ] Rulesets for `main` and `v*` tags, as in "Who can deploy and release" below.

`GITHUB_TOKEN` is provided by Actions; the workflow asks for `contents: write` only in
the jobs that create or upload to the draft, and `id-token: write` only in `npm`.

## 2. Dry run

Run it before the first release and after any change to the workflow, `npm/`, or
`packaging/`: Actions > Release > Run workflow, branch `main`, "Dry run" checked (the
default). It builds everything and keeps it as workflow artifacts for 14 days:

| Artifact | Contents |
|---|---|
| `cli-<target>` (5) | `yardmaster-v0.0.0-dev-<target>.tar.gz` / `.zip` and `.sha256` |
| `app-macOS`, `app-Linux`, `app-Windows` | the four installers under their stable names |
| `release-files` | everything `attach` would upload: CLI archives, `SHA256SUMS`, `yardmaster.rb`, `yardmaster-app.rb`, `yardmaster.json`, `winget-manifests.zip`, rendered with real checksums |
| `npm-packages` | the seven `.tgz` files, after the launcher tests, a run of the packed launcher with the real Linux binary, and an MCP `initialize` handshake |

A dry run creates no release and no tag and publishes nothing. Artifacts carry
`0.0.0-dev`, never a branch name. A manual run with "Dry run" unchecked is refused
unless it was started from a `vX.Y.Z` tag, where it redoes that tag's draft.

Locally:

```bash
node --test npm/test/launcher.test.mjs      # launcher + package builder
# render the Homebrew, Scoop, and winget files with fake checksums
fake=$(printf '%064d' 0)
SHA_MAC_ARM=$fake SHA_MAC_INTEL=$fake SHA_LINUX_ARM=$fake SHA_LINUX_INTEL=$fake \
SHA_WIN_X64=$fake SHA_DMG=$fake SHA_SETUP_EXE=$fake packaging/render.sh 0.0.0 "$TMPDIR/render"
cargo package -p yardmaster-core -p yardmaster-space -p yardmaster-agents -p yardmaster-mcp -p yardmaster-cli
cargo publish --dry-run -p yardmaster-core
```

## 3. Cut the release

```bash
scripts/bump-version.sh 0.2.0     # Cargo.toml (+ the crates' exact pins), app crate, tauri.conf.json, app/package.json, Cargo.lock
# CHANGELOG.md: move Unreleased into a 0.2.0 section with today's date
git commit -am "chore: release v0.2.0"
git push
git tag v0.2.0
git push origin v0.2.0
```

The npm packages keep `0.0.0` in git; `npm/scripts/build-packages.mjs` stamps the tag's
version into all seven when it builds them, so they cannot drift. The `plan` job stops
the run if the tag does not match `Cargo.toml`, the app crate, and `tauri.conf.json`.

What runs on the tag:

| Job | Does |
|---|---|
| `plan` | release or dry run, version from the tag, version check |
| `draft` | creates the draft release `vX.Y.Z` (reuses its own draft on a rerun; refuses if the release is already published) |
| `cli` × 5 | `yardmaster-vX.Y.Z-<target>.tar.gz` (`.zip` on Windows) with `yardmaster`, `yardmaster-mcp`, LICENSE, README, plus `.sha256`. macOS arm64/x64, Linux x64/arm64 (built on Ubuntu 22.04: glibc 2.35+), Windows x64 |
| `app` × 3 | tauri-action uploads the versioned bundles (macOS universal `.dmg` + `.app.tar.gz`, Windows NSIS `.exe` (per-user; WiX rejects pre-release versions), Linux `.deb`, `.rpm`, `.AppImage`); then the stable-name copies |
| `attach` | verifies the CLI checksums, downloads the stable installers back from the draft, writes `SHA256SUMS`, renders `yardmaster.rb`, `yardmaster-app.rb` (DMG checksum filled in), `yardmaster.json` (Scoop), `winget-manifests.zip`, and uploads them all |
| `npm-pack` | builds and checks the npm packages as in the dry run (artifact only; publishing comes later) |

A tag with `-` (`v0.2.0-rc.1`) makes a pre-release.

## 4. Review and publish the draft

1. Open the draft under Releases. Check the asset list (five CLI archives and their
   `.sha256`, the versioned and the stable-name installers, `SHA256SUMS`, the two `.rb`
   files, `yardmaster.json`, `winget-manifests.zip`, and for in-app updates
   `Yardmaster-macOS-universal.app.tar.gz`, three `.sig` files, and `latest.json`). Install the DMG or the installer
   for your OS once.
2. Paste the CHANGELOG section into the body.
3. Publish it yourself, in the web UI or with `gh release edit vX.Y.Z --draft=false`.
   (A release published by the workflow's own token would not start the publish half.)

Publishing starts these jobs:

| Job | Does | Skipped when |
|---|---|---|
| `publish-plan` | reads the tag, notes which secrets exist (as true/false only) | never |
| `npm` | downloads the CLI archives from the release, verifies their checksums, builds the seven packages, publishes the five platform packages, then `yardmaster`, then `yardmaster-mcp`, with `--provenance`; dist-tag `latest`, or `next` for a pre-release | no `NPM_TOKEN` |
| `homebrew-tap` | downloads `yardmaster.rb` and `yardmaster-app.rb` from the release, checks every URL in them downloads, commits them to `Formula/` and `Casks/` in `bartan34/homebrew-tap`, pushes | no `TAP_GITHUB_TOKEN`, or a pre-release |
| `crates` | `cargo publish` for core, space, agents, mcp, cli, in that order | no `CARGO_REGISTRY_TOKEN` |

Every job can be rerun ("Re-run failed jobs"): versions already on npm or crates.io are
skipped, and the tap commit is skipped when nothing changed. A secret added later can be
used by rerunning the whole publish run.

## 5. Verify each channel

```bash
# Direct downloads (expect HTTP 200 after the redirect)
for f in Yardmaster-macOS-universal.dmg Yardmaster-Windows-x64-setup.exe \
         Yardmaster-Linux-x86_64.AppImage Yardmaster-Linux-amd64.deb; do
  curl -fsSLI -o /dev/null -w "%{http_code} $f\n" \
    "https://github.com/bartan34/yardmaster/releases/latest/download/$f"
done

# Homebrew
brew update
brew install bartan34/tap/yardmaster && yardmaster --version && brew test yardmaster
brew install --cask bartan34/tap/yardmaster-app

# npm (a fresh npx cache picks up the new version)
npx -y yardmaster@X.Y.Z --version
npx -y yardmaster-mcp --version
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"0"}}}' \
  | npx -y yardmaster-mcp          # expect a reply with "serverInfo"

# crates.io
cargo install yardmaster-cli@X.Y.Z yardmaster-mcp@X.Y.Z

# Scoop (Windows)
scoop install https://github.com/bartan34/yardmaster/releases/download/vX.Y.Z/yardmaster.json
yardmaster --version
```

npm takes a few minutes to process a new version after the `npm` job is green. Until then
`npm view <package> version` shows the previous version, or a placeholder such as
`0.0.0-stage` for a package's first release.

On a Mac, the first launch of the app from the cask or the DMG needs one `xattr` command (or
System Settings > Privacy & Security > "Open Anyway") until the app is notarized. The cask
prints it in its caveat and does not remove the quarantine flag itself; the draft release's
notes carry it too, so keep it when you edit them. The DMG window shows it as well
(`app/src-tauri/dmg/background.png`, drawn from `packaging/dmg/background.html`), with
`getyardmaster.app/mac` to copy it from (`site/public/_redirects`). Tauri skips the DMG
layout on CI unless `TAURI_BUNDLER_DMG_IGNORE_CI` is `true`, which the release workflow
sets: open the DMG from the draft and look at its window before publishing.

## 6. Scoop and winget (by hand)

Nothing is published to Scoop or winget automatically.

- **Scoop**: every release carries `yardmaster.json`, a manifest for the Windows CLI zip
  (`yardmaster.exe`, `yardmaster-mcp.exe`), so `scoop install <its URL>` works without a
  bucket. For `scoop bucket add`, create a repository such as `bartan34/scoop-bucket`
  with the file at `bucket/yardmaster.json`; its `checkver` and `autoupdate` let Scoop's
  tooling update it from later releases.
- **winget**: download `winget-manifests.zip` from a stable release and unzip it to a
  folder. On Windows, `winget validate --manifest <folder>` and
  `winget install --manifest <folder>` (needs `winget settings --enable LocalManifestFiles`
  as administrator). Then fork `microsoft/winget-pkgs`, put the three files in
  `manifests/b/BarisTanriverdi/Yardmaster/X.Y.Z/`, and open a pull request; or run
  `wingetcreate submit <folder>` with a GitHub token. The first submission is reviewed
  by the winget moderators; later versions can use
  `wingetcreate update BarisTanriverdi.Yardmaster --version X.Y.Z --urls https://github.com/bartan34/yardmaster/releases/download/vX.Y.Z/Yardmaster-Windows-x64-setup.exe --submit`.
  Submit stable versions only.

The templates live in `packaging/` and are rendered by `packaging/render.sh`.

## 7. macOS signing and notarization (optional, recommended before launch)

Unsigned builds work but Gatekeeper blocks the first launch until the user clicks "Open
Anyway" in System Settings > Privacy & Security. To sign and notarize, add these
repository secrets: all six, or none. The release workflow's "Apple signing environment"
step hands them to the build only when `APPLE_CERTIFICATE` is set and fails when only
some are.

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the `Developer ID Application` `.p12`, on one line (`openssl base64 -A -in cert.p12 \| pbcopy`) |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` password |
| `APPLE_SIGNING_IDENTITY` | `Developer ID Application: Name (TEAMID)` |
| `APPLE_ID` | Apple ID email used for notarization |
| `APPLE_PASSWORD` | an app-specific password for that Apple ID |
| `APPLE_TEAM_ID` | ten-character team id |

Without these secrets `tauri.conf.json` signs the bundle ad-hoc (`signingIdentity:
"-"`, hardened runtime, `Entitlements.plist`), which is what `scripts/install-local.sh`
installs. An ad-hoc signature is identified by its code hash, so every build is a new
app to macOS privacy controls: the Desktop / Documents / Downloads prompts come back
after each install, and grants for an older build stay listed in System Settings →
Privacy & Security → Files and Folders. A Developer ID signature keeps the grants
across updates. To retest the prompts from scratch, reset only Yardmaster's grants:
`tccutil reset All dev.yardmaster.app` (the bundle id is `identifier` in
`tauri.conf.json`). Check a bundle with `codesign --verify --strict --verbose=2
Yardmaster.app` and `codesign -dv Yardmaster.app` (expect `Identifier=dev.yardmaster.app`,
`Info.plist entries=…`, `Sealed Resources version=2`; an unsigned release shows
`Signature=adhoc` and `flags=0x10002(adhoc,runtime)`). GitHub passes an absent secret as
an empty string, and Tauri treats an empty `APPLE_CERTIFICATE` or
`APPLE_SIGNING_IDENTITY` as set, which is why the workflow does not pass them straight
to the build step.

Requirements: an Apple Developer Program membership and a Developer ID Application
certificate created in Xcode or the developer portal. Tauri handles hardened runtime,
the notarization upload, and stapling. Once the app is notarized, drop the
first-launch command everywhere it is shown: the cask's caveat
(`packaging/homebrew/yardmaster-app.rb.tmpl`), the draft release body
(`.github/workflows/release.yml`), the DMG background, README, and the site (`FIRST_LAUNCH` in
`site/src/content.ts`, `install.mdx`, `troubleshooting.md`, `public/llms.txt`).

## 8. Other install paths

- `cargo install --git https://github.com/bartan34/yardmaster yardmaster-cli yardmaster-mcp`
  builds from the repository without crates.io.
- Linux: the `.deb` installs to `/usr/bin/yardmaster-app`; the AppImage is self-contained.
  A tray icon requires an AppIndicator-capable desktop (GNOME needs the AppIndicator
  extension). The Linux CLI binaries (archives, Homebrew, npm) need glibc 2.35 or newer;
  musl (Alpine) is not supported.
- Windows: the NSIS installer is per-user and needs no admin rights.

## 9. Recording the README GIF

`docs/images/demo.gif` is recorded from the real UI with fixture data, so it needs no screen
recording and shows no one's machine:

1. `pnpm --dir app dev` (the UI in a browser on :1420 with the mock backend).
2. In another terminal: `pnpm --dir site demo-gif`. It drives headless Chrome through
   ⌘1…⌘6 (Now, Reclaim, History, Usage, Config with its MCP list, Hygiene after a
   scan), 1120×720, dark, and writes `docs/images/demo.gif` (about 360 KB). `SCHEME=light`
   records the light theme; `CHROME=…` points at another Chrome binary.
3. Look at the frames before committing; re-record after a visible UI change.

The README embeds it as an `<img>` of `docs/images/demo.gif`. A screen recording of the
tray popover (QuickTime or `cmd+shift+5`, then `gifski --fps 15 --width 800`) is still
the way to show the popover itself.

The README screenshots (`docs/images/*-light.webp` and `*-dark.webp`) come from the same
mock UI: with `pnpm --dir app dev` running, `pnpm --dir site shots readme` writes both
themes of every screen the README shows.

## 10. Checklist before the first public release

- [ ] One-time setup (section 1) done; a dry run (section 2) is green.
- [ ] LICENSE holder name spelled as intended.
- [ ] `CHANGELOG.md` has a dated section.
- [ ] Apple secrets configured, or the Gatekeeper caveat accepted for v0.x.
- [ ] Updater key in the repository secrets and in a password manager (section 11).
- [ ] README GIF recorded.

## 11. In-app updates

The app checks `https://github.com/bartan34/yardmaster/releases/latest/download/latest.json`
(once a day while Settings → General → Updates → "Check automatically" is on, the
default, and on "Check now"), shows the new version in Settings and the popover, and
installs it on a click: in place on macOS, Windows (NSIS), and a Linux AppImage; a `.deb`
or a translocated app opens the release page instead (`app/src-tauri/src/updater.rs`).
GitHub serves `releases/latest` only from the newest published release that is not a
pre-release, so a draft or an `-rc` reaches no one.

**How a release gets there.** With the updater key, each app build signs an updater
bundle (`app/src-tauri/tauri.updater.conf.json` turns them on; local builds leave them
off): the macOS `.app.tar.gz`, the Windows `-setup.exe`, the AppImage, each with a
minisign `.sig` that also records the version it was built for. The app job copies them
under stable names; `attach` writes `latest.json` from the three signatures with
`packaging/updater-json.sh` (one writer, after all builds, so no entry is lost) and
attaches it to the draft. The app accepts a download only when its signature matches the
public key in `tauri.conf.json` (`plugins.updater.pubkey`) and names the announced
version (`requireSignedVersion`).

**The key.** Made once with `pnpm --dir app tauri signer generate -w <file>` (a
password is asked). The public half is in `tauri.conf.json`; the private half and its
password are the secrets `TAURI_SIGNING_PRIVATE_KEY` (the key file's one line) and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`:

```bash
gh secret set TAURI_SIGNING_PRIVATE_KEY --repo bartan34/yardmaster < <key file>
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo bartan34/yardmaster   # paste it
```

Keep both in a password manager. **Losing the private key strands every installed copy:**
none of them can accept an update signed by a new key, so their users would have to
download the next version by hand once. A leaked key lets anyone who can also serve
`latest.json` from this repository's releases ship an update; rotate it (new key pair,
new public key in `tauri.conf.json`, a release signed with the old key that carries the
new public key, then only the new key).

**Package managers.** The Homebrew cask says `auto_updates true`, so `brew upgrade`
leaves the app to update itself (`brew upgrade --greedy` still replaces it). winget runs
the same per-user NSIS installer, so an in-app update is what winget would install. Scoop
and npm carry only the CLI and the MCP server, which never update themselves.

**macOS without a Developer ID.** An update replaces the `.app` in place and is not
quarantined, so Gatekeeper does not ask again; but an ad-hoc signature changes with every
build, so macOS may ask again for the folder access the app was granted. Settings says
so next to "Install and restart". A Developer ID (section 7) ends that.

## Website

The site lives in `site/` (Astro with Starlight for `/docs`, the landing as a React
island, Tailwind; pnpm version from `packageManager`, Node from `site/.node-version`). It is published on Cloudflare Pages at
https://getyardmaster.app with root directory `site`, build command `pnpm build`, and
output directory `dist`.

### Checks on pull requests

`.github/workflows/site-check.yml` runs on pull requests and pushes to `main` that touch
`site/**`, `docs/**`, or the workflow itself. It installs with a frozen lockfile, runs
`pnpm typecheck` and `pnpm build`, then checks internal links offline with lychee
against `site/dist` (broken links fail the run). Once a week, and on manual dispatch, it
also checks external links. It uses no secrets and has read-only permissions, so it is
safe for fork pull requests. Ignored hosts (localhost, example domains) are listed in
`site/lychee.toml`. It does not deploy.

`.github/dependabot.yml` opens weekly grouped updates for GitHub Actions, `site/` and
`app/` npm dependencies, and Cargo.

### How the site deploys

Cloudflare Pages with Git integration: Cloudflare watches `bartan34/yardmaster`, builds
`site/` on every push to `main` that touches it, and publishes to getyardmaster.app.
Nothing about the deploy lives in GitHub: no workflow, no Cloudflare token in the
repository, so a pull request (from a fork or not) can never reach a deploy credential.
Pull requests get the secret-free `site-check.yml` above.

The old project was a Direct Upload project (no Git repository under Settings > Build),
which cannot be converted, so the site moves to a new project once:

1. Workers & Pages > Create > Pages > Connect to Git. Install the Cloudflare GitHub app
   for `bartan34/yardmaster` only (not "All repositories") and pick the repository.
2. Build settings: framework preset None, root directory `site`, build command
   `pnpm build`, output directory `dist`, production branch `main`.
3. Environment variables (Production and Preview): `PNPM_VERSION` = the version in
   `site/package.json` `packageManager` (11.10.0 today), `NODE_VERSION` = `site/.node-version`
   (22), and `ASTRO_TELEMETRY_DISABLED` = `1`.
4. Save and deploy, then open the `*.pages.dev` URL and check the landing and `/docs/`.
5. Settings > Build > Build watch paths: include `site/*`, so README or Rust changes do
   not trigger a build. Branch control: production `main`; preview branches "All
   non-production branches" (Pages builds branches of this repository only, never
   forks; choose "None" to turn previews off).
6. Move the domain: in the old project, Custom domains > remove getyardmaster.app; in the
   new one, Custom domains > add getyardmaster.app (when the domain's DNS is on Cloudflare the
   record is updated for you; otherwise point the CNAME at the new `*.pages.dev` name).
   Expect a few minutes while the certificate is issued.
7. Once the domain serves from the new project, delete the old Direct Upload project.

When `PNPM_VERSION` or `.node-version` changes, update the two variables in step 3.

### Who can deploy and release

- **The live site** changes only on a push to `main`, so only people who can write to
  `main` can deploy it. Fork pull requests are never built by Cloudflare and never see a
  credential; they get `site-check.yml` only.
- **Preview URLs** (`*.pages.dev`) are built for branches of this repository, so only
  people with write access create them. They never change getyardmaster.app.
- **App and CLI releases** start from a `v*` tag, so only people who can push tags
  release. npm, the Homebrew tap, and crates.io are published only when someone with
  write access publishes the draft, and their tokens are repository secrets that pull
  request runs never receive.
- **The Cloudflare account** can deploy and roll back from the dashboard: keep its
  members to the maintainer.

Before anyone else gets write access, add GitHub rulesets (Settings > Rules > Rulesets):

1. Branch `main`: require a pull request, block force pushes, restrict deletions, and keep
   the bypass list to the maintainer.
2. Tags `v*`: restrict creation, updates, and deletion to the maintainer (bypass list).

And keep Settings > Actions > General > "Require approval for all outside collaborators"
on, so a fork's workflow runs only after the maintainer approves it.
