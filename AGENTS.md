# Agent notes – Pano360

Pano360 is a standalone Windows desktop app (Rust, eframe/egui) for viewing and fixing 360° JPEG
panoramas, stitching Insta360 ONE X2 / X5 360° photos (INSP), and developing Insta360 ONE X2 / X5 RAW
(DNG) photos. Desktop app only: no website, web preview or download page.

## Where to look

Read only what the task needs. This file is the single place for working rules and conventions;
other documents hold their own topic.

| File | Content |
| --- | --- |
| [README.md](README.md) | User-facing behavior, features, keys, build steps and limits |
| [docs/STATUS.md](docs/STATUS.md) | Current state, verification snapshot, known limits, open questions |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Candidate and planned work, out of scope |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Source map, data flows, persistence, tests |
| [docs/DESIGN.md](docs/DESIGN.md) | Interface guideline: text, layout, controls, colors. Read before any UI change |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Significant architectural decisions and rationale |
| [docs/RESEARCH.md](docs/RESEARCH.md) | What past studies showed, including dead ends. Read before a new study |
| [docs/MECHANICS.md](docs/MECHANICS.md), [mechanics.json](mechanics.json) | Numbers behind viewer, editor, saving and stitching |
| [docs/GRADING.md](docs/GRADING.md), [docs/RAW.md](docs/RAW.md), [docs/INSP.md](docs/INSP.md) | Feature details |
| [CHANGELOG.md](CHANGELOG.md) | User-visible changes; `## Unreleased` holds the next release notes |

## Working rules

- Read only relevant source sections.
- Search before reading entire files.
- Filter build and test output to relevant summaries and errors.
- Use screenshots only when visual verification is necessary.
- Batch related edits before rebuilding.
- Update `docs/STATUS.md` after completing a task.
- Record significant architectural decisions in `docs/DECISIONS.md`.
- Keep permanent documentation concise.
- Never rely on previous conversation history being available.

## Project conventions

- **Desktop app only.** Keep the native egui UI with Phosphor icons and the Windows "Open With"
  integration (files arrive as command-line arguments). No website, web preview or download page.
- **Keep the two save modes distinct.** Metadata-only saves are lossless (image data byte for byte);
  pixel edits (Turn, Tilt, Roll or an active grade) re-encode with the JPEG quality controls ("Same
  as original" or custom). Do not blur the boundary or the labels.
- **Preserve unrelated metadata.** Only GPano tags (and Pano360's own Street View marker) are
  rewritten; EXIF, other XMP, ICC and image data stay untouched.
- **Follow [docs/DESIGN.md](docs/DESIGN.md) for every interface change**, and go through its checklist
  before committing. New features add no explanatory text to the screen: a panel note is only for a
  problem, a consequence or an empty state. Everything else goes in a tooltip or the README.
- **American English only** for code, comments, UI text, documentation and commit messages.
- **Prompts and written deliverables use English.** Write prompts, handoffs, documentation, and similar
  deliverables in English even if the request or surrounding conversation is in German. Replies that
  deliver this material may also be in English.
- **Never name other software products, apps or brands** in UI text, documentation, changelog,
  comments or replies (no editors, viewers, competitors' tools or websites). Describe them
  generically ("video and photo editors", "the camera maker's software", "a metadata viewer").
  Exceptions only where needed to work: the supported cameras (Insta360 ONE X2 / X5, to identify
  files), Google Street View (the publishing target) and RawTherapee (the optional engine Pano360
  downloads; its GPL attribution is required) and the LaMa and MI-GAN model credits (optional Retouch AI
  models; their Apache License 2.0 and MIT attributions are required), and insta360-stitch by Radosław Gryta (credited as the
  inspiration for camera-matched stitching).
- **README stays current.** Every new user-visible feature gets a short description in `README.md`.
  Whenever the interface changes, refresh `docs/pano360.png` with a new app screenshot
  (`target\debug\pano360.exe --screenshot docs\pano360.png`) and check it.
- **`mechanics.json` stays in the app root** (Craft Anything reads it from there after each build).
  When a number that shapes viewing, editing, saving or stitching changes, update the code,
  `docs/MECHANICS.md` and `mechanics.json` together.
- **Git: always commit.** `app/` is its own git repository on `main`. After every finished change
  (code, docs, assets), run the tests and commit with a short American English message describing
  the change. Never leave work uncommitted at the end of a turn. Do not commit build output
  (`target/`, `dist/`, `shots/` are ignored).
- **GitHub CLI (`gh`):** use the account that owns `origin` (`marcus-at-localhost`). Check
  `gh auth status` and switch with `gh auth switch --hostname github.com --user marcus-at-localhost`
  if needed.
- **Kept contracts:** `--screenshot <file.png>` and `--self-test <file.json>` (report shape
  `{"version": 1, "steps": [{"step", "passed", "detail"}]}`) must keep working; `--self-test` must
  pass all steps.

## Build and check

Run from `app/`:

```
cargo test
cargo build
target\debug\pano360.exe --self-test shots\selftest.json   (all steps must pass)
target\debug\pano360.exe --screenshot shots\now.png
```

- **Use debug builds for everyday checks**, including the self-test and screenshots. They are optimized too and
  rebuild in seconds; a release build takes minutes.
- **Always leave a current debug build for the person.** End every code change with `cargo build`, so that
  `target\debug\pano360.exe` has the change, and name that file in the reply. `publish.ps1` deletes the debug build:
  build again after a release. If the file is locked, ask the person to close the program.
- **Build release versions locally only for speed tests.** GitHub Actions builds the published executable.
- **`dist\` holds only the published GitHub build**, which the person uses for their own work. Never copy a local
  build there. After a release, when the GitHub build has finished, download `pano360.exe` and
  `pano360.exe.sha256` from the release into `dist\` and check the SHA-256. If the program is open, ask the
  person to close it; do not end it.
- Toolchain: `stable-x86_64-pc-windows-gnu`; MinGW-w64 binutils (`dlltool.exe` and `as.exe`) are
  needed. `.cargo/config.toml` is an optional, ignored local override for the `dlltool` path.
- **Keep `target/` small.** It holds only `debug/` and `release/` from Cargo: put test images, reports and
  research data in `shots/` or `../research/`. Cargo never deletes old builds, and every version number adds a
  full set. `publish.ps1` removes the debug set after a release; between releases, run
  `cargo clean -p pano360 --profile dev` when `target/debug` is over about 3 GB.
- `build-release.cmd` runs the release build and copies the executable to `dist\`. It is for people who build from
  source; agents do not run it, because it replaces the GitHub build.
- `cargo test` runs unit tests only (no network; never contacts Google). `grade_8k_benchmark` is
  ignored by default: `cargo test --release grade_8k -- --ignored --nocapture`.
- `--screenshot` and `--self-test` open the window without focus and, on Windows, behind other
  windows. With no file argument they use a generated demo panorama in `%TEMP%\pano360-auto`;
  `--self-test` writes its output copies to `%TEMP%\pano360-auto-out`.
- `--develop` and `--stitch` are headless CLI modes (see README); they write JSON reports next to
  the output and refuse existing output paths.

## App icon

The icon is the header glyph (Phosphor `GLOBE_HEMISPHERE_WEST`, accent blue `#4F8CFF`).
`cargo run --example make_icon --features icon-tool` regenerates `assets/icon-256.png` (window icon)
and `assets/pano360.ico`; `build.rs` embeds the ICO into the exe as a COFF `.rsrc` object (no windres
needed; GNU toolchain only). Regenerate the icon if the header icon or accent color changes.

## Releases

- After every bug fix or new feature, describe the user-visible change under `## Unreleased` in
  `CHANGELOG.md` and explicitly offer the person a new release. Wait for authorization before
  tagging or publishing unless the person already requested a release.
- Keep changes on `main`. Use standard headings under Unreleased: `### Added`, `### Changed`,
  `### Fixed`, and `### Breaking changes` only for incompatible changes.
- After authorization, finish the checks above, commit changes, then run exactly
  `powershell.exe -NoProfile -File .\publish.ps1 -Publish -NonInteractive` from the app root.
  Omit `-Version` unless the person specifies one. Do not manually bump versions, merge, tag, push,
  switch gh accounts or create a release. If it fails, inspect the reported problem before retrying.
- `publish.ps1` suggests the next version from the changelog headings, runs the tests, updates
  `Cargo.toml`, `Cargo.lock` and the dated changelog section, commits, and atomically pushes `main`
  with an annotated tag. GitHub Actions then builds and publishes the unsigned Windows x64
  executable with checksum and changelog. A manual workflow run only builds a test artifact.
