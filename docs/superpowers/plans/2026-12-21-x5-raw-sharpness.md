# X5 RAW Sharpness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Quantify the X5 RAW sharpness gap and validate a conservative post-stitch sharpening candidate on real photos.

**Architecture:** Establish a native-resolution baseline with existing RAW development and a repeatable crop protocol. If the softness is visible away from the stitch overlap, test a small luminance sharpening pass between final grading and JPEG encoding, explicitly enabled through the maintenance CLI.

**Tech Stack:** Rust, RawTherapee 5.13, PowerShell, Python with Pillow for local crop analysis.

**Spec:** [X5 RAW sharpness study](../specs/2026-12-21-x5-raw-sharpness.md)

## Global Constraints

- Run the existing CLI at native size, with Soft and Natural, Classic stitching, standard alignment, Balanced 0, and RawTherapee 5.13.
- Keep photo sources and generated comparison images outside Git.
- The experiment is CLI-only, X5 DNG only, and opt-in.
- No dependencies are added to the app.
- A desktop control or default change requires a separate decision.

## Review Focus

- A reference with a different pose, retouching, or a doubled edge must be excluded from width measurements. Task 1.
- With no option or amount zero, the baseline image and EXIF Software must match. Task 2.
- A small panorama crossing the longitude wrap must receive the same treatment on either side. Task 2.
- An unsupported camera or malformed amount must be refused before engine startup and output reservation. Task 2.
- Cancellation during sharpening must stop the job before the JPEG is published. Task 2.

---

### Task 1 — Establish the baseline

**Files**
- Create `app/docs/superpowers/specs/2026-12-21-x5-raw-sharpness-results.md` during execution.

**Interfaces**
- Consumes the existing `--develop` CLI and its JSON sidecar.
- Produces a report with frozen crop coordinates, frame IDs, profile, source identities, edge widths, visual ratings, and the decision to proceed or stop.

- [ ] Use `cargo build --release` in `app/`. Run the following for each of 074, 083, and 140, once with `soft` and once with `natural`. Use a fresh output pathname for each run. Record the source name, complete command, and JSON timings in the report.

  ```powershell
  target/release/pano360.exe --develop $dng $out --engine $rt513 --profile soft --stitch classic --alignment standard --balanced 0
  ```

  Use the engine under `research/.rt513/RawTherapee_5.13_win64_x86_64_release/` when available. Expected result is exit 0, an `ok: true` sidecar, and a 11904 × 5952 JPEG for each run.

- [ ] In frame 074, start at the statue near 45% of width and 37% of height. Use the same anatomical edges and nearby texture in both exports. Select and record at least two isolated edges in each lens interior and one in the blend band. Classify them with `Geometry::weight0(pixel_ray(x, y, out_w))` from the capture's Classic geometry in `app/src/x5.rs`. A weight between 0 and 1 is in the blend band. Record a sky patch on each frame. Use integer translations for display crops at native size and sample each edge in its own local coordinates. Interpolate the 10% and 90% crossings of its own dark and bright plateaus for measurement. Report all retained edges, including edges that do not show softness.

- [ ] Check the exclusion rule on the retouched JPEG and on a doubled seam edge if one is present. The retouched file stays out of the measured set and doubled edges are recorded as alignment defects with no width. If a blend band has no measurable single edge, record the reason and inspect it visually. Use `075` as a replacement only if one of the secondary frames has no usable lens-interior targets.

- [ ] Record the decision. Proceed to Task 2 if the wider edges or weaker texture recur in a lens interior on frame 074 and another frame. If the loss concentrates at the overlap, compare standard with existing `--alignment flow` and record alignment behavior. If the difference disappears after normalizing the edge contrast, record that result and conclude the sharpening study.

- [ ] Run `cargo test` from `app/` and commit the baseline report and updated `docs/STATUS.md` as `Record X5 RAW sharpness baseline`.

### Task 2 — Test opt-in output sharpening

**Files**
- Create `app/src/raw_sharpen.rs` with unit tests in the module.
- Modify `app/src/main.rs`, `app/src/rawjob.rs`, and any explicit `Options` literals found through compiler diagnostics.
- Update the study report and `app/docs/STATUS.md`. If keeping the flag, document it in `app/docs/RAW.md`, `app/docs/MECHANICS.md`, `app/mechanics.json`, `app/README.md`, and `app/CHANGELOG.md` under Unreleased.

**Interfaces**
- Consumes the post-stitch `Vec<u8>` of interleaved RGB at final output size, after any CLI Balanced grade.
- Adds `pub sharpening: u8` to `rawjob::Options`, default 0.
- Produces `pub(crate) fn apply(rgb: &mut [u8], w: usize, h: usize, amount: u8, cancel: &AtomicBool) -> Result<(), String>` in `raw_sharpen.rs` and `fn parse_sharpen(args: &[OsString]) -> Result<u8, String>` in `main.rs`.

- [ ] Add failing Rust tests with these assertions. Use `use std::sync::atomic::AtomicBool` in `raw_sharpen.rs`.

  | Test | Assertions |
  | --- | --- |
  | `flat_and_disabled_are_identity` | A 5 × 3 RGB patch of 128 at amount 40 remains byte-identical. An RGB step with amount 0 remains byte-identical. |
  | `soft_edge_gains_contrast` | Three RGB rows with gray levels `[32, 32, 64, 128, 192, 224, 224]` at amount 40 have center-row values below 64 at x=2 and above 192 at x=4. Channels remain equal. |
  | `longitude_wrap_is_shift_invariant` | Rotating a 5 × 3 nonuniform input one column before sharpening yields the same bytes as rotating the sharpened result one column. |
  | `canceled_before_processing` | A true cancel flag with amount 40 returns `Err("Canceled.")` and leaves the input bytes intact. |
  | `sharpen_option_is_strict` | Absent option → `Ok(0)`. `0`, `20`, `40`, and `100` parse. Missing value, duplicate flag, `101`, `-1`, `2.5`, and `NaN` return errors. |

- [ ] Run `cargo test` from `app/`. Expect compilation to fail on the missing functions before implementation.

- [ ] Implement `apply` with gamma-encoded luminance weights `0.2126, 0.7152, 0.0722` and an immutable three-row luminance window. Blur with the separable kernel `[1, 2, 1]/4` in both axes. Wrap x and clamp y. Add the same signed delta to all channels, using `(amount / 100) * (luma - blur)`. Suppress residuals with magnitude below 2 and bound the delta to ±8 code values and to the available range of all channels. Round once and check cancellation per row. Use O(width) scratch space.

- [ ] Wire `--sharpen 0..100` into `develop_cli` before engine lookup or output reservation. Validate X5 layout for positive values after inspection. Apply after Balanced and before `output_jpeg`, only for positive amounts. Record `sharpen_amount` in the CLI JSON and append ` · output sharpening 20%` to EXIF Software for amount 20, substituting the actual amount for other positive values. Keep the quick preview and default EXIF Software untouched.

- [ ] Run `cargo test` and `cargo build --release`. Compare JPEG image bytes and EXIF Software for omitted flag versus `--sharpen 0` with identical inputs. Expect equality. Try `--sharpen 101` and a supported ONE X2 DNG with `--sharpen 20`, both with fresh output paths. Expect a nonzero exit and neither a JPEG nor a sidecar. Run the existing `--self-test` and verify all steps pass.

- [ ] Repeat the six baseline renders with `--sharpen 20` and `--sharpen 40` using fresh output paths. Compare with the frozen crops and record edge widths, visual findings, stage timings, and peak working set. Retain the lower setting if both satisfy the spec. Record a positive result only if the same setting passes on frame 074 and at least one of 083 or 140, with no visible regressions on any frame. If neither passes, remove the prototype edits and retain the results. If a setting passes, keep the flag experimental and document the verified amount. Update `docs/STATUS.md` in either case.

- [ ] Run `cargo test` on the retained tree and commit with `Validate X5 output sharpening` or `Record X5 sharpening study results`, as applicable.
