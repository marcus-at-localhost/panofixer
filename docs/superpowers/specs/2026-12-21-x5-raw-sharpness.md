# X5 RAW sharpness study

The X5 camera export looks sharper than the Pano360 Soft export around the statue's beard, fingers, and jacket. Determine how much of that difference survives local contrast normalization, where the difference occurs, and whether a conservative output sharpening pass improves the DNG result without adding visible artifacts.

## Reference images

Use the full-resolution DNG and camera JPEG named `IMG_20261030_210537_00_074` under `D:/Photos/@360/_X5`. Both report 11904 × 5952 and the same camera firmware. The EXIF capture timestamps differ by seven seconds. Confirm corresponding features visually before measuring each crop. The foreground shadow and objects at the bottom match the Soft JPEG `IMG_20261030_210537_00_074-Soft.jpg` under `D:/Photos/2026/2026-10-30`. The same folder holds the retouched `IMG_20261101_074711_053.jpg`. Use it for context and exclude it from measurements.

Repeat with the `083` and `140` DNG/JPEG pairs in the same archive. Keep photo sources and generated comparison images outside Git. Save crop coordinates, commands, results, and decisions in the study report so the results can be reproduced locally.

## Comparison and acceptance

- Run the existing CLI at native size, with Soft and Natural, Classic stitching, standard alignment, Balanced 0, and RawTherapee 5.13.
- Review aligned 100% crops from both lens interiors, one usable overlap area, and a smooth sky area on each frame. Record edge widths in output pixels using the 10–90% rise of each edge's own luminance levels. Inspect texture, halos, sky noise, color fringes, and double edges by eye. Count a seam edge only if both versions show a single corresponding edge.
- Keep the working diagnosis provisional. Global JPEG comparisons cannot assign differences to optics, demosaicing, stitching, or camera sharpening. Use position and repeatability to select the next stage to investigate.
- The experiment is CLI-only, X5 DNG only, and opt-in. The default CLI and desktop rendering, metadata-only JPEG saves, ONE X2 development, and INSP stitching retain their current behavior. No dependencies are added to the app.
- A candidate must visibly improve repeatable detail in both lens interiors on frame 074 and at least one of 083 or 140. Reject any setting that adds visible halos, noise, fringes, or seam artifacts on any of the three. Record timings and peak memory. Keep the report and drop the prototype if neither candidate passes. A desktop control or default change requires a separate decision.
