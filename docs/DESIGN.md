# Interface design guideline

Read this before you add or change anything the person sees. It covers layout, text, controls and
colors. The words "must" and "never" are rules; if a case needs an exception, say so and give the
reason in the commit message.

**The idea:** the picture is the interface. Controls stay gray and quiet, one tool shows at a time,
and a control that needs a paragraph gets a better label instead.

**Status:** this is the target. The current code still uses stacked cards. See
[Until the new layout exists](#until-the-new-layout-exists) for what applies today.

## 1. Text

Text is the main cause of clutter, so it has the strictest rules.

### Where an explanation goes

Take the first line that works, and use only that one:

1. **Nowhere.** A clear label, icon or value already says it. Rename the control if it does not.
2. **Tooltip.** What the control does, plus its shortcut.
3. **Panel note.** Only for the three cases below.
4. **README.** How it works, why, how long it takes, which method is better.

### Panel notes

A note is allowed only for:

| Case | Example |
| --- | --- |
| A problem the person must solve | `No GPS position in the photo` |
| A consequence they must know before acting | `Unsaved: re-encodes JPEG` |
| An empty state that has no obvious first step | `Paint over what you want to remove.` |

- At most **one** note at a time per panel, not counting problems.
- One sentence, at most 60 characters. A problem may add one more line that says how to fix it.
- The note disappears as soon as its reason is gone.
- A new feature starts with **no** note. Add one only if it fits a case above.

### Never on screen

- The same information twice, such as in the panel, the tooltip and the status bar.
- Instructions for a control that is visible: "Click Before again to see the result."
- How it works inside: resampling, tiles, tables, model internals.
- Keyboard shortcuts in panels or the status bar. They belong in tooltips and the shortcuts list.
- Features that do not exist yet.
- Reassurance that nothing asked for: "Your other edits stay."

### Wording

- **Labels:** one to three words, sentence case, no period: `Field of view`.
- **Buttons:** a verb first, one to three words: `Mark tripod`, `Use current view`. Add `…` only if a
  dialog follows. Include the size when the button starts a download: `Download (208 MB)`.
- **Tooltips:** one sentence or phrase, at most 60 characters, shortcut last in parentheses:
  `Show horizon guides (G)`. An icon button always has one, and it starts with the button's name.
- **Disabled controls:** the tooltip says what is missing: `Mark an area first`. In egui this needs
  `on_disabled_hover_text`; `on_hover_text` stays silent on a disabled control.
- **Toasts:** the result, at most 40 characters: `Saved, picture unchanged`.
- **Errors:** what went wrong, then what to do. Errors stay until they are solved or dismissed.
- Use the same word for the same thing everywhere: *mark*, *remove*, *nadir* or *tripod*, *save*.

### Examples from this app

| Now | Instead |
| --- | --- |
| Hint: "Paint over the object you want to remove.", repeated in the tooltip and the status bar | One empty-state note, gone after the first mark |
| Hint: "Hold Space and drag, or right-drag, to move the view at any time." | Tooltip on Move: `Look around (hold Space)` |
| Hint: "Built in and instant. Best for grass, sand, water and other fine texture." | Tooltip on Texture: `Instant. Best for grass, sand and water` |
| Hint: "Ctrl+Z: undo the last mark · Delete or trash: clear all marks" | Tooltip on the trash icon: `Clear marks (Delete)` |
| Hint: "Definition and Clarity (local contrast, haze) are not available yet." | Nothing. It is in the roadmap |
| Hint: "Where 360° viewers start looking. Only metadata changes." | Nothing. The title and the save state say it |
| Button: "Hold to compare with the original" | Eye icon in the panel header, tooltip `Hold to compare` |

## 2. Layout

```
┌ top bar 44 ─ open, browse, name │ 360° / Flat │ undo, redo │ export, settings │ Save ▾ ┐
│                                                          ┌ panel 280 ────┬ strip 48 ┐
│                       picture                            │ Title   icons │  tools   │
│                                                          │ controls      │          │
├ footer 36 ─ heading, tilt, view │ save state │ view tools┤               │ file info│
└──────────────────────────────────────────────────────────┴───────────────┴──────────┘
```

- The **icon strip** picks the tool. One panel is open at a time; clicking the active icon closes it.
- **Undo, redo, Save and Export** live in the top bar only. The arrow beside Save opens its options:
  JPEG quality, the backup, Save as copy and Discard changes.
- The **footer** shows state, never instructions: heading, tilt, field of view and the save state.
- **The two save modes stay distinct.** While there are unsaved changes, the footer says
  `Unsaved: metadata only, lossless` or `Unsaved: re-encodes JPEG`. A photo developed from RAW or
  stitched from INSP says `Unsaved: writes a new JPEG`.
- Nothing floats over the picture except marks, guides, the frame, progress and toasts.

### Where features go

| Panel | Holds |
| --- | --- |
| View | Lens, field of view, distortion, direction, frame |
| Color | RAW profile and Balanced (RAW only, first), preset, Enhance, Adjust, Look |
| Recenter & level | Turn, Tilt, Roll, Center on current view |
| Retouch | Tools, brush size, tripod, removal method, result comparison |
| 360° metadata | Tag state, add or repair, starting view, all tags |
| Street View | Problems, location, account, publish |
| File info | Name, size, shape, quality, camera, how it was stitched |

A new feature goes into an existing panel. Add a strip icon only for a separate task with its own
controls. Something set once goes into Settings, and so do credits and required attributions.

### Inside a panel

1. **Header:** the title on the left. On the right, icon buttons for the whole panel, such as Reset.
2. **Sections** in the order of the work, divided by a thin line. No boxes, no cards.
3. **Main action** last, after the choices that affect it.

- The first section has no heading. Other sections have one only if the content needs a name.
- Sections used less often fold and start closed, and the app remembers the state.
- A panel should fit a 900-point-high window without scrolling. If it does not, fold a section.
- Hide a control that can never apply to this photo. Disable one that would work after another step.

## 3. Controls

Use the shared widget for each job. Never style a button, slider or label inside a panel; if a widget
is missing, add it to `src/widgets.rs` (`src/theme.rs` until that file exists).

| Job | Control |
| --- | --- |
| A number | **Slider row**: label left, value right, full-width track below |
| 2 to 4 modes with short names | **Segmented control** |
| 2 to 4 tools or looks that an icon explains | **Tiles**: icon over label |
| 5 or more choices, or long names | **Drop-down** |
| On or off | **Checkbox**; an icon toggle in a toolbar |
| A fact | **Value row**: label left, value right |

### Sliders

- All slider rows look the same. No icon, no unit in the label, no separate reset button.
- Double-click resets. Click the value to type one. One drag is one undo step.
- Show `+` or `−` when the range goes both ways, and put the unit after the value: `+3°`, `44 px`.
- A colored track is only for controls that shift color: Temperature, Tint, Saturation.

### Buttons

| Kind | Look | Use |
| --- | --- | --- |
| Primary | Blue fill | The step to take. **At most one per panel or dialog**; Save in the top bar is separate |
| Secondary | Gray fill | Other actions |
| Quiet | No fill until hovered | Icon buttons and actions beside what they act on: reset, clear, remove |

- Text buttons have no icon, and icon buttons have no text. Tiles are the only mix.
- Actions that Undo can take back need no confirmation. Publishing and discarding unsaved changes do.

### Status

- **Dot on a strip icon:** red when something is missing, blue when the tool changed something. Its
  accessible name says the same in words: `360° metadata, missing`.
- **Status line in a panel:** a colored icon and plain text. List only what needs attention, not every
  check that passed.
- No badges. "Lossless" and "Changes pixels" are covered by the save state in the footer.

### Progress and dialogs

- Show progress where the action started, with a Cancel button if it takes more than two seconds.
- The rest of the app stays usable while work runs.
- A dialog is for a decision or for setup, never for information. It has a title, the choices, and
  Cancel beside one primary button named after the action: `Publish`, not `OK`.
- The publish dialog must say that the photo becomes public.

## 4. Look

All values live in `src/theme.rs` as named constants. **Never write a color, font size or corner radius
in a panel.**

### Colors

| Role | Value | Use |
| --- | --- | --- |
| `CANVAS` | `#121213` | Around the picture |
| `CHROME` | `#1E1E1F` | Bars, panels, strip |
| `FIELD` | `#161617` | Inputs, segmented control, tiles |
| `BUTTON` | `#303032` | Gray buttons |
| `HOVER` | `#3B3B3E` | Hovered, and the selected tool or segment |
| `LINE` | `#2D2D2F` | Section lines |
| `EDGE` | `#4A4A4D` | Outline of drop-downs and popups |
| `TRACK` | `#707074` | Slider track |
| `TEXT` | `#E4E4E5` | Titles, values, button text |
| `LABEL` | `#BDBDC0` | Control labels, icons |
| `DIM` | `#A0A0A4` | Notes, footer; not on `HOVER` |
| `OFF` | `#636367` | Disabled |
| `ACCENT` | `#2F6FE4` | Primary button, with white text |
| `ACCENT_HOVER` | `#2A66D6` | Primary button, hovered |
| `FOCUS` | `#6EA3FF` | Focus ring, selected tile outline, "changed" dot |
| `OK` / `WARN` / `BAD` | `#5FBF8A` / `#E3A83C` / `#F0706A` | Status icons and dots only |

- The surfaces are neutral gray so that they do not affect how the person judges the photo's colors.
- Blue means "do this", "selected" or "changed". It never decorates; icons are `LABEL`.
- Color is never the only signal. Text needs a contrast of 4.5:1, controls and icons 3:1.
- The app icon keeps its own blue, `#4F8CFF`.

### Type

Inter Regular and SemiBold (SIL Open Font License), embedded in the executable. Four roles, no others:

| Role | Size | Use |
| --- | --- | --- |
| Title | 15 SemiBold | Panel and dialog titles |
| Heading | 13 SemiBold | Section headings |
| Body | 13 Regular | Everything else; button text is SemiBold |
| Small | 12 Regular | Notes, footer, tile labels, tooltips |

`.strong()` in egui only changes the color, not the weight. Use the SemiBold font for real emphasis.
The empty start screen may use larger type.

### Size and spacing

- Spacing steps: 2, 4, 6, 8, 12, 16, 20. Panel side margin 20, between sections 14 above and below
  the line.
- Heights: buttons 28, primary and full-width buttons 32, icon buttons 32, strip icons 36, tiles 54.
- Corner radius: 6 for controls, 8 for popups and dialogs.
- Icons are Phosphor Regular: 19 in bars, 21 in the strip, 16 inside a panel.

## 5. Keyboard and accessibility

- Every action works from the keyboard, except painting. The focus ring is always visible.
- Esc closes the topmost thing: menu, dialog, then the active paint tool.
- Every control has an accessible name that starts with its visible label.
- Click targets are at least 24 × 24 points.
- The view can always be moved while a paint tool is active (D23 in [DECISIONS.md](DECISIONS.md)). This
  is why Retouch keeps its visible Move tool.

## 6. Until the new layout exists

The move to the icon strip follows the
[implementation plan](superpowers/plans/2026-12-21-interface-redesign.md). Until then:

- New features go into the matching card and follow **section 1 (Text) in full**.
- Use the existing widgets and constants in `src/theme.rs`. Do not add new font sizes or colors.
- Do not add badges, `theme::hint` calls outside the three cases, or a second blue button in a card.
- When you change a card, remove its hints that break section 1. Leave the other cards alone.
- Required attributions stay visible where they are until Settings shows them.

## 7. Checklist

Before you commit an interface change, look at a screenshot and answer these:

- [ ] Can any text be removed? Try it, then check whether something is unclear.
- [ ] Is every remaining note a problem, a consequence or an empty state?
- [ ] Is anything said twice on screen, including in the footer?
- [ ] Is there at most one blue button in the panel?
- [ ] Are all controls shared widgets, with no color or size written in the panel?
- [ ] Does every icon button have a tooltip, and every disabled button a reason?
- [ ] Does it work by keyboard, and as one undo step?
- [ ] Is the README updated with what no longer needs to be on screen?
