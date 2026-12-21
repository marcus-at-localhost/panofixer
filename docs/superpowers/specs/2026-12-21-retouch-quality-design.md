# Retouch selection and repair quality

## Goal

Remove tripods, people, and small objects in the native 360° view. Correct a selected camera or person shadow while keeping the detail of the surface underneath. Let the user refine the selection and compare results from the same source pixels before saving.

## Evidence

The bridge panorama (IMG_0956) exposes the plank joint and the fine wood grain. With the same 512-pixel model input and keep mask, Big LaMa continued the main joint through the tripod hub better than MI-GAN. Some softening and discoloration remained. On the X5 field panorama (101), both models hid most of the thin pole shadow at model-input scale. That view does not establish that either preserves full-resolution grass. On the X5 pavement panorama (074), the first mask left a visible remnant at the head. Expanding it to cover the full silhouette and shadow tip let both models remove the person and most of the shadow. The repaired pavement still shows traces of the fill.

The tested 208 MB fixed-size Big LaMa export ran on CPU in both the research inference harness and the existing Rust inference engine. On the bridge crop, ONNX Runtime took 2.4 s for model inference after load, and the Rust harness took 8.5 s after a 4.6 s load. These are exploratory runs at 512 pixels, with no panorama reprojection, blend, or save included. The compared model images were composited at model-input resolution. Acceptance requires checking the final repair at native inspection zoom.

## Approaches

1. Replace MI-GAN with fixed-size Big LaMa and keep the rest of Retouch. This improves the bridge joint and reuses the inference engine. A long selection still shrinks to 512 pixels, and shadows still get painted over.
2. Use one editable sphere mask with local AI and Texture for object removal and a relighting method for shadows. Start with the proven Big LaMa checkpoint and evaluate a rectangular, higher-resolution export on the same fixtures before choosing the shipped graph. This keeps edits local and avoids a GPU requirement. This is the recommended approach.
3. Use a larger effect-aware diffusion pipeline for the person and associated shadow in one pass. This can infer effects beyond the selection. It adds a heavier inference stack and has not been tested on the user's photos. Revisit it only if the local object repair leaves a repeatable, visible failure on the complete masks.

## Selection and comparison

- Start in a staged workflow. Brush adds to the sphere mask, Eraser subtracts from it, and Undo reverses the most recent mask stroke while a selection is pending. The same mask is visible when rotating or zooming. Keep the existing nadir shortcut and Clone tool.
- Remove takes a snapshot of the selection. When AI needs its model download, retain the selection and keep the chosen method explicit. A download, repair failure, or canceled operation leaves the current image and selection usable.
- Try the alternate object method against the same selection and the same pre-repair pixels. Swap the patch after a successful result. With the original repair as the newest retouch patch, later color or leveling changes survive the swap and the two results share one repair undo step. Once a newer retouch patch exists, compare the newest repair only. Keep the two computed variants while that repair is current so switching between them does not rerun inference.
- Persist selection in spherical coordinates through the repair request. Use the same rasterized geometry for the editing overlay and the full-resolution work mask. Preserve documented edge blending and account for the seam and poles. A worker completion must refer to the document and repair it started from.

## Object and shadow repair

- Texture remains the built-in option on patterned or stochastic surfaces. Use Big LaMa for the local AI option when the approved graph improves the bridge and person results at native inspection zoom. Compare a compact fixed-size crop with a bounded, higher-resolution rectangular crop; use rectangles for long selections if they keep detail within the supported CPU memory and latency envelope. Keep visible context around the mask and preserve full repair detail through the spherical composite. Verify mask coverage during resampling, including small selections.
- The shadow action uses the same brush and eraser but estimates a local light and color adjustment from comparable lit and shaded areas. Apply a soft transition to the original pixels to retain surface detail. Allow the user to adjust the strength and choose a lit reference on the same surface when automatic estimation is unreliable. For mixed cases, remove the person or equipment and correct the cast shadow as successive edits. Keep the Texture and AI actions available for areas whose detail is missing.
- Model inference and photos stay on the PC. Ship weights as a versioned optional download with verified size, digest, and license attribution. Keep the existing working path available while testing candidate exports and migrate the AI choice when a better graph is verified. Record CPU inference time, first-load time, and peak memory for the chosen graph before enabling it.

## Verification

- Bridge IMG_0956 with one refined three-leg mask: the object disappears, the main plank joint continues, and the repaired grain looks plausible at the same inspection zoom as the surrounding floor. Compare both methods on the identical selection.
- X5 101: remove the pole and tripod footprint, correct the narrow camera shadow and wider shadow at the base, and inspect grass texture. Check the tip and shaft independently.
- X5 074: remove the person and the full cast shadow, preserve concrete joints and aggregate, and keep the unrelated large shadow at the left. Inspect the mask before removing to confirm it covers the silhouette and the shadow tip.
- Verify brush and eraser across the panorama seam and at the nadir, repeated AI and Texture comparison, later grade and leveling changes, failed inference, undo, and JPEG save. Check unchanged pixels outside the feathered repair before JPEG encoding. Keep normal tests independent of model download and add a local-model validation path.

## References

- [LaMa paper](https://openaccess.thecvf.com/content/WACV2022/html/Suvorov_Resolution-Robust_Large_Mask_Inpainting_With_Fourier_Convolutions_WACV_2022_paper.html) and [tested fixed-size ONNX model](https://huggingface.co/Carve/LaMa-ONNX/blob/main/lama_fp32.onnx).
- [Candidate dynamic Big LaMa export](https://huggingface.co/luc-melaye/rawmakase-lama-dynamic).
- [Natural shadow matting and relighting](https://www.cse.yorku.ca/~mbrown/pdf/tog07_shadowremoval.pdf) and [regional lighting restoration](https://arxiv.org/abs/2402.00341).
- [Effect-aware diffusion inpainting](https://github.com/Zhouqm-Git/osor).
