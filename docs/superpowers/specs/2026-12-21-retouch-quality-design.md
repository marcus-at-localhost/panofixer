# Retouch selection and repair quality

## Goal

Remove tripods, people, and small objects in the native 360° view. Correct a selected camera or person shadow while keeping the detail of the surface underneath. Let the user refine the selection and compare results from the same source pixels before saving.

## Evidence

The bridge panorama (IMG_0956) exposes the plank joint and the fine wood grain. With the same 512-pixel model input and keep mask, Big LaMa continued the main joint through the tripod hub better than MI-GAN. Some softening and discoloration remained. On the X5 field panorama (101), both models hid most of the thin pole shadow at model-input scale. That view does not establish that either preserves full-resolution grass. On the X5 pavement panorama (074), the first mask left a visible remnant at the head. Expanding it to cover the full silhouette and shadow tip let both models remove the person and most of the shadow. The repaired pavement still shows traces of the fill.

The tested 208 MB fixed-size Big LaMa export ran on CPU in both the research inference harness and the existing Rust inference engine. On the bridge crop, ONNX Runtime took 2.4 s for model inference after load, and the Rust harness took 8.5 s after a 4.6 s load. These are exploratory runs at 512 pixels, with no panorama reprojection, blend, or save included. The compared model images were composited at model-input resolution. Acceptance requires checking the final repair at native inspection zoom.

Big LaMa is a measured baseline from 2021–2022. The current mobile-oriented model is from 2023. Moebius (ECCV 2026) is the priority modern candidate. Its 226M-parameter denoiser is small relative to full diffusion models. Public ONNX ports establish that local execution is feasible. One documented unquantized port needs about 1.27 GB across three graphs and a roughly 20-step sampler. These figures do not establish end-to-end Windows speed or quality on the user's photos. Check each graph's source, license, sizes, and target-runtime support before selecting or delivering it.

## Approaches

1. Replace MI-GAN with fixed-size Big LaMa and keep the rest of Retouch. This improves the bridge joint and reuses the inference engine. A long selection still shrinks to 512 pixels, and shadows still get painted over.
2. Use one editable sphere mask with local AI and Texture for object removal and a relighting method for shadows. Moebius, Texture, the earlier 30 MB model, and Big LaMa were compared on identical selections. Big LaMa is adopted as the optional AI fill: it continued the bridge joint and the reference stone wall better than the 30 MB model, runs in the existing pure-Rust engine (about 12–15 s per 512 px crop), and stays an on-demand 208 MB download. Texture remains the fast built-in default. A higher-resolution rectangular export stays a later option for long selections.
3. Use effect-aware one-step diffusion for the person and associated shadow in one pass. OSOR has published checkpoints and can infer effects outside the object mask, but its reported speed uses a data-center GPU and the desktop runtime and model terms differ by checkpoint. Keep it as a research comparison if compact local models consistently miss the person or associated effects.

The 2025 RETHINED paper is a useful reference for recovering structure and restoring high-resolution texture separately. A usable pretrained release was not found in the authors' public project. The late-2026 SERO project also lists its code as forthcoming. Neither is required to complete the feature.

## Selection and comparison

- Use a single native Retouch card. Show Move, Brush, Eraser, Clone, Size, the selection overlay, Look down, Mark the nadir, the nadir radius, the method choice (Texture / LaMa AI), model state, Clear, and one primary Remove action directly in the card. The view is never locked: Move, Space+drag, or right/middle-drag navigates while a paint tool is active, and the tool returns to Move after a repair or nadir mark.
- Start in a staged workflow. Brush adds to the sphere mask, Eraser subtracts from it, and Undo reverses the most recent mask stroke while a selection is pending. The same mask is visible when rotating or zooming. Keep the existing nadir shortcut and Clone tool.
- Remove takes a snapshot of the selection. The explicit AI or Texture choice and any needed model download sit beside the action, not in a menu. Use Texture on a fresh install and remember the last successful choice. When AI needs its model download, show the download beside the action and retain the selection. A download, repair failure, or canceled operation leaves the current image and selection usable.
- After removal, show Before and Try LaMa AI or Try Texture for the active repair. Run the alternate method against the same selection and source pixels. Swap the patch after a successful result. Once both are available, allow instant switching between AI and Texture. With the original repair as the newest retouch patch, later color or leveling changes survive the swap and the two results share one repair undo step. Once a newer retouch patch exists, compare the newest repair only.
- Lighten shadow is a separate action in the same menu and reuses the same Brush, Eraser, and Size controls. Show shadow strength when there is a shadow result to adjust. Only offer a lit-reference control when it can help the current correction.
- Persist selection in spherical coordinates through the repair request. Use the same rasterized geometry for the editing overlay and the full-resolution work mask. Preserve documented edge blending and account for the seam and poles. A worker completion must refer to the document and repair it started from.

## Object and shadow repair

- Texture remains the built-in default on patterned or stochastic surfaces. The optional AI fill uses Big LaMa (208 MB fixed-size fp32 ONNX export, Apache-2.0, pinned SHA-256, run on the CPU with the pure-Rust tract engine; about 7 s first load and about 12–15 s per 512 px crop on the development PC). Moebius was evaluated and not adopted: its 440 MB INT8 export took 48–49 s per crop on GPU after 113 s setup with severe color artifacts, and about 499 s per crop on ONNX Runtime CPU. Test a bounded, higher-resolution rectangular crop for long selections. Keep visible context around the mask and preserve full repair detail through the spherical composite. Verify mask coverage during resampling, including small selections.
- The shadow action uses the same brush and eraser but estimates a local light and color adjustment from comparable lit and shaded areas. Apply a soft transition to the original pixels to retain surface detail. Allow the user to adjust the strength and choose a lit reference on the same surface when automatic estimation is unreliable. For mixed cases, remove the person or equipment and correct the cast shadow as successive edits. Keep the Texture and AI actions available for areas whose detail is missing.
- Model inference and photos stay on the PC. Ship weights as a versioned optional download with verified size, digest, and license attribution. Keep the existing working path available while testing candidate exports and migrate the AI choice when a better graph is verified. Record CPU inference time and first-load time for the chosen graph before enabling it (done for Big LaMa; see STATUS.md).

## Verification

- Bridge IMG_0956 with one refined three-leg mask: the object disappears, the main plank joint continues, and the repaired grain looks plausible at the same inspection zoom as the surrounding floor. Compare both methods on the identical selection.
- X5 101: remove the pole and tripod footprint, correct the narrow camera shadow and wider shadow at the base, and inspect grass texture. Check the tip and shaft independently.
- X5 074: remove the person and the full cast shadow, preserve concrete joints and aggregate, and keep the unrelated large shadow at the left. Inspect the mask before removing to confirm it covers the silhouette and the shadow tip.
- Verify brush and eraser across the panorama seam and at the nadir, repeated AI and Texture comparison, later grade and leveling changes, failed inference, undo, and JPEG save. Check unchanged pixels outside the feathered repair before JPEG encoding. Keep normal tests independent of model download and add a local-model validation path.

## References

- [LaMa paper](https://openaccess.thecvf.com/content/WACV2022/html/Suvorov_Resolution-Robust_Large_Mask_Inpainting_With_Fourier_Convolutions_WACV_2022_paper.html) and [tested fixed-size ONNX model](https://huggingface.co/Carve/LaMa-ONNX/blob/main/lama_fp32.onnx).
- [Candidate dynamic Big LaMa export](https://huggingface.co/luc-melaye/rawmakase-lama-dynamic).
- [Moebius paper](https://arxiv.org/abs/2606.19195), [ONNX implementation](https://github.com/simonw/moebius-web), and [upstream weight license](https://github.com/hustvl/Moebius/blob/main/LICENSE).
- [RETHINED authors' release](https://github.com/CrisalixSA/rethined) and [SERO project](https://dfki-av.github.io/SERO/).
- [Desktop retouch selection refinement and post-removal variations](https://helpx.adobe.com/lightroom-classic/desktop/process-and-develop-photos/remove-tool.html).
- [Natural shadow matting and relighting](https://www.cse.yorku.ca/~mbrown/pdf/tog07_shadowremoval.pdf) and [regional lighting restoration](https://arxiv.org/abs/2402.00341).
- [Effect-aware diffusion inpainting](https://github.com/Zhouqm-Git/osor).
