# Open in another app and come back – design

Status: approved and built on 2026-12-26.
Plan: [Open in another app](../plans/2026-12-26-open-in-other-app.md)

Items marked **(call)** are proposals by the author of this document. The person has not decided them
separately and can change them.

## Intent

The person edits panoramas in other programs too. Today that means saving, finding the file in File
Explorer, opening it elsewhere and opening it again in Pano360, and nobody notices when the other
program drops the 360° tags or the location.

They want to register their programs once, pick one from a list while a panorama is open, edit it there
as the finished flat 2:1 picture, save, and carry on in Pano360.

## Goals

- Hand over the open panorama to a registered program with two clicks or one shortcut.
- Works for JPEG, DNG and INSP, with or without unsaved changes.
- Pano360 shows the edited picture by itself after the other program saves.
- Pano360 says which metadata was lost and can put it back without encoding the picture again.

## Non-goals

- Exporting the current view or frame to another program. Export already writes that file.
- Following a file that the other program saves under a new name or in another format. Pano360 opens
  JPEG only; the person opens such a file as usual.
- Command-line options per program, program icons, and a list of all installed programs.
- Keeping Turn, Tilt, Roll, Color and Retouch adjustable across the round trip.

## Anti-goals

- No temporary or hidden picture files, and no 16-bit TIFF of about 400 MB. Pano360 keeps 8 bits per
  color after stitching, so such a file would hold nothing extra.
- Never lose an original, or an edit made on either side, without asking.
- Never write into a DNG or INSP file.

## Approaches

| | What the other program gets | Trade-off |
| --- | --- | --- |
| **A. Save first (chosen)** | The real JPEG, after a normal, visible save | Pano360 edits are baked in and undo starts over |
| B. Always a copy | `<name>-edit.jpg` beside the photo | One more file every time, even for an unedited JPEG |
| C. Hidden temporary file | The picture without Pano360's color and leveling; the result is merged into the open photo | Edits stay adjustable, but the other program shows the wrong look, a RAW profile change discards the outside edit, and it is by far the most work |

The person chose A: a normal, visible save and no temporary files. It also matches how Pano360 already
continues with the JPEG after a DNG is saved.

## Handing over

A new icon in the top bar, beside Export, opens a menu **(call)**:

```
 undo redo │ export  open-in  keys  settings │ Save ▾
                        │
                 ┌──────┴────────────────┐
                 │ Photo editor          │
                 │ Panorama retoucher    │
                 │ ───────────────────── │
                 │ Add app…              │
                 └───────────────────────┘
```

- Tooltip: `Open in another app (Ctrl+Shift+E)`. The shortcut uses the program used last; with no
  registered program it does the same as `Add app…` **(call)**.
- The icon is disabled without a photo and while `can_write` is false, with the usual reasons.

What happens after a program is picked:

| Open photo | Step before the program starts |
| --- | --- |
| JPEG without changes | None. The file itself is opened |
| JPEG with unsaved changes, metadata included | Dialog `Save changes first?` with `Save`, `Save as copy…`, `Cancel` |
| DNG or INSP | The normal Save as window with the suggested name |

- Saving uses the existing save path, quality settings and backup rule. A new DNG or INSP panorama is a
  JPEG with quality 95 and full color detail (about 36 MB for an X5 photo with the current Natural profile).
- After `Save as copy…`, Pano360 switches to the copy, so the open photo is always the one handed over.
- Canceling any save cancels the handover.
- **Backup (call):** with "Keep .bak backup" on, a JPEG that existed before this handover gets its
  `.bak` before the program starts, because the other program will overwrite it. An existing `.bak` is
  never replaced. A file that the handover just created gets none, as with a normal save.
- The program is started with the full file path as its only argument. If it cannot be started, an
  error says why and nothing else changes.

## Registering programs

- `Add app…` opens a file window for an `.exe`. The name comes from the file name. The program is added
  and stays in the list; adding does not open the photo **(call)**.
- Settings gets a section `Other apps`: one row per program with an editable name and a remove icon,
  the path as tooltip, and `Add app…` below **(call)**.
- The list and the program used last are stored in `Settings`. A program whose file is gone stays
  listed; its menu item is disabled with `Program not found`.

## Coming back

- After a handover, Pano360 watches that file while it is the open photo. A worker thread compares size
  and modification time once per second **(call)**. It does not wait for the program to exit, because
  many programs pass the file to a window that is already open and end at once.
- A change counts when two checks in a row are equal and the file is a complete, readable JPEG. A file
  that is missing for a moment is not an error, since many programs replace the file when saving.
- Pano360's own saves, restored metadata and Street View marker update the watched state and never count
  as an outside change.
- **No unsaved changes in Pano360:** the photo reloads by itself, keeps the view direction, and a toast
  says `Reloaded <name>`. Undo starts over.
- **Unsaved changes in Pano360:** dialog `Reload photo?` with the text `<name> was changed in another
  app. Reloading discards your changes here.` and `Reload`, `Save as copy…`, `Cancel`.
  After Cancel, Save opens the Save as window until the photo is reloaded, so the outside edit is never
  overwritten by accident. The dialog returns when the file changes again.
- If the reload fails, the photo stays as it is and an error says why.
- The watch ends when another photo is opened. For the rest of the session Pano360 remembers the
  metadata of handed-over files, so the check below also runs when such a file is opened again.

## Metadata check

Pano360 keeps the JPEG header segments of the handed-over file in memory and compares them with the
reloaded file. Only something that existed and is now gone counts as lost; changed or new values do not.

| Checked | Shown as | `Restore` |
| --- | --- | --- |
| GPano tags | `360° tags` | Written back, only if the picture size is the same |
| GPS position | `Location` | Original EXIF block |
| Capture time | `Date taken` | Original EXIF block |
| Make and model | `Camera` | Original EXIF block |
| Street View marker | `Street View link` | Written back |
| Whole XMP packet | `Other XMP data` | Original packet |
| ICC profile | `Color profile` | Reported only: the program may have converted the colors |

- The result is a section `Lost in the other app` in the 360° metadata panel: one status line per loss
  and the button `Restore`. The strip icon gets its red dot and the toast says
  `Reloaded, metadata missing`. With nothing lost, nothing is shown.
- `Restore` is a click, not automatic **(call)**: removing a location can be intended.
- `Dismiss` accepts the loss, so that the red dot goes away **(call, added while planning)**.
- It writes to the file at once. The image data stays byte for byte, and the backup rule applies. It is
  blocked while Pano360 has unsaved changes: `Save or discard your changes first`.
- When one EXIF value is lost, the whole original EXIF block goes back, with orientation 1. EXIF values
  the other program added are then gone. XMP that the other program added stays, except when it is
  replaced because the whole packet was missing.
- A picture with a new size keeps the existing 360° metadata checks, which already report tags that do
  not fit and offer the repair.

## Constraints

- [DESIGN.md](../../DESIGN.md) applies: shared widgets, short text, no notes for a new feature.
- D2, D3, D4 and D16 in [DECISIONS.md](../../DECISIONS.md) apply. The new decision gets its own entry.
- No other software is named in the interface, documentation or tests.
- The poll interval goes into `docs/MECHANICS.md` and `mechanics.json`.

## Checks

- Unit tests: metadata comparison for each row above; restoring keeps the image data byte for byte;
  added XMP survives; no GPano restore after a size change; half-written and briefly missing files are
  ignored; own saves do not count as outside changes; the backup rule; old settings still load.
- Self-test: hand over without starting a real program, rewrite the file without metadata, and check the
  reload, the report and Restore. Once more with unsaved changes to check the dialog.
- By hand: one round trip with a real program for a JPEG and for a DNG.

## Left to the builder

- Module split, thread and channel details, and the exact Phosphor icon.
- Starting the program and then reloading the saved JPEG, or the other way round.

## Known limits for the README

- The other program encodes the JPEG once more when it saves; use its highest quality.
- The other program must save to the same JPEG file.
- Pano360 edits made before the handover can no longer be changed afterwards. The DNG can be opened again.
