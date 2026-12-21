# Retouch Quality Implementation Plan

> **For agentic workers:** Follow the tasks in order. The approved execution starts with the native workflow, then measures Moebius before choosing an AI default.

**Goal:** Add staged selection, explicit removal, and same-mask result comparison in the native 360° editor.

**Architecture:** Store ordered add and erase strokes as spherical caps. A comparison retains the source panorama and mask for the newest repair and replaces its top patch while preserving separate edits and their history. Evaluate alternate models through the manual photo fixture before shipping weights or changing the default.

**Tech Stack:** Rust, egui, the existing texture and ONNX engines, and a local ONNX Runtime benchmark.

**Spec:** [Retouch selection and repair quality](../specs/2026-12-21-retouch-quality-design.md).

## Global Constraints

- Keep the staged workflow in the existing native Retouch tool.
- Keep photos and processing on the PC.
- Keep the AI and Texture mask and source identical across variants.
- Keep optional model setup out of the paint controls.

## Review Focus

- Brush across the longitude seam and erase through the nadir.
- Erase and restore overlapping marks in chronological order.
- Preserve color and level edits when replacing the top repair.
- Reject stale worker results after a document or repair change.
- A missing AI model or failed run leaves the usable repair and pending mask intact.

### Task 1. Stage and edit the selection

- [x] In `src/retouch.rs`, add ordered add/erase semantics to the shared mask geometry and apply them to both `Grid::mask` and `MarkMap`. Test erase, repaint, seam, and nadir.
- [x] In `src/app/retouch_ui.rs` and `src/app.rs`, replace removal on release with Brush, Eraser, Size, and Remove. Move method, Clone, and the nadir shortcut to the action menu. Run the existing native self-test through the staged path.

### Task 2. Compare the newest repair

- [x] Preserve the source and exact strokes of the newest object repair. Run either method against that source. Cache the computed patch variants and rebuild only when the user switches. Show Before without changing the saved image.
- [x] Replace the top patch and update matching history snapshots in place, keeping later grades and geometry edits. Test the stack and history transitions and discard stale completions.
- [x] Verify Texture, Clone, Undo, and save. Update the Retouch docs and refresh the UI screenshot. Commit the working workflow.

### Task 3. Measure models on the three photo fixtures

- [x] Capture identical model inputs and masks from the patches. Compare quantized Moebius, current AI, Big LaMa, and Texture, then inspect the reprojected results at full inspection zoom.
- [x] Record model bytes, cold and warm execution, memory, and the platform used. Keep the existing default if the candidate is unverified or loses detail. Report the product choice and reasoning.

### Task 4. Correct cast shadows

- [ ] Use the shared mask for a separate shadow action. Apply a local gain with a soft transition to original pixels. Validate the field and pavement examples before choosing the automatic reference policy, and provide a strength or lit-reference control in context.

### Task 5. Re-evaluate LaMa and simplify the Retouch card

- [x] Re-measure the 208 MB Big LaMa export against the 30 MB model on the same tripod mask; adopt LaMa as the optional AI fill, keep Texture as the fresh-install default, and update docs, README, mechanics and screenshots.
- [x] Expose Move, Brush, Eraser, Clone, Look down, Mark the nadir, the nadir radius, the method choice, model state, Clear, and the result comparison directly in the card. Allow Space+drag and right/middle-drag while painting, return to Move after a repair or nadir mark, and cover the navigation in `--self-test`.
