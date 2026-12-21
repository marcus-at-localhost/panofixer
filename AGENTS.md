# Agent notes – Pano360

Native Windows desktop app (Rust, eframe/egui) for viewing and fixing 360° JPEG panoramas, and for developing
Insta360 ONE X2 / X5 RAW (DNG) photos into panoramas (docs/RAW.md).
Read `README.md` first; `docs/MECHANICS.md` / `mechanics.json` list the numbers behind viewer, editor and saving.
`mechanics.json` must stay in the app root: Craft Anything reads it from there after each build.

## Rules

- For GitHub CLI (`gh`) operations, use the account that owns this repository's `origin`
  (currently `marcus-at-localhost`). Check `gh auth status` and switch with
  `gh auth switch --hostname github.com --user marcus-at-localhost` if needed.
- **Git: always commit.** This folder is a git repository. After every finished change (code, docs, assets),
  run the tests and commit with a short American English message describing the change. Never leave work uncommitted
  at the end of a turn. Don't commit build output (`target/`, `dist/`, `shots/` are ignored).
- Desktop app only: no website, web preview or download page.
- Keep the native egui UI with Phosphor icons and the Windows "Open With" integration (files as arguments).
- Keep the two save modes distinct: metadata-only saves are lossless (image data byte for byte); pixel edits
  (turn/tilt/roll) re-encode with the JPEG quality controls ("Same as original" or custom).
- Use American English only for code, comments, UI text, documentation, and commit messages.
- Never name other software products, apps or brands in UI text, documentation, changelog, comments or replies
  (no editors, viewers, competitors' tools or websites). Describe them generically ("video and photo editors", "the
  camera maker's software", "a metadata viewer"). Exceptions, only where they are needed to work: the supported
  cameras (Insta360 ONE X2 / X5, to identify files), Google Street View (the publishing target) and RawTherapee
  (the optional engine Pano360 downloads; its GPL attribution is required).
- **README stays current:** every new user-visible feature gets a short description in README.md, and whenever the
  interface changes, take a new app screenshot for the README (`docs/pano360.png`, see Releases).

## Build and check

```
cargo test
cargo build --release
copy target\release\pano360.exe dist\pano360.exe
dist\pano360.exe --self-test shots\selftest.json   (all steps must pass)
dist\pano360.exe --screenshot shots\now.png
```

Toolchain: `stable-x86_64-pc-windows-gnu`; `.cargo/config.toml` is an optional local override for WinLibs dlltool.

## App icon

The icon is the header glyph (Phosphor `GLOBE_HEMISPHERE_WEST`, accent blue `#4F8CFF`).
`cargo run --example make_icon --features icon-tool` regenerates `assets/icon-256.png` (window icon) and
`assets/pano360.ico`; `build.rs` embeds the ICO into the exe as a COFF `.rsrc` object (no windres needed).
If the header icon or accent color changes, regenerate the icon too.

## Releases

- After every bug fix or new feature, describe the user-visible change under Unreleased in CHANGELOG.md and explicitly offer the user a new release. Wait for authorization before tagging or publishing unless the user already requested a release.
- Keep changes on main. Use standard headings under Unreleased. Use "### Added" for features, "### Fixed" for fixes, and "### Breaking changes" only for incompatible changes.
- After user authorization, finish the checks above, commit changes, then run exactly `powershell.exe -NoProfile -File .\publish.ps1 -Publish -NonInteractive` from the app root. Omit -Version unless the user specifies one. Do not manually bump versions, merge, tag, push, switch gh accounts or create a release. The script handles the local release and GitHub Actions builds and publishes. If it fails, inspect the reported problem before retrying.
- Ship CHANGELOG.md with the executable and use the matching section as GitHub release notes. See README.md for the tag workflow.
- Refresh docs/pano360.png with a new app screenshot (`pano360.exe --screenshot docs\pano360.png`, check it) whenever
  the interface changes, and before every release that changed the UI.
