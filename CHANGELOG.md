# Changelog

## Unreleased

## [0.2.0] - 2026-12-19

Publish geotagged panoramas to Google Street View. Download **pano360.exe** and run it directly; the executable is unsigned.
Publishing needs a one-time setup with your own free Google Cloud project, which the app walks you through.

### Added

- **Publish to Google Street View** from the new Street View section: it reads the photo's GPS position, compass heading and capture date, shows what is missing, and uploads after a confirmation. Sign-in happens in your browser with your own Google Cloud project; the one-time setup is explained step by step in the app.
- After publishing, the **Street View photo ID** and Google Maps link are saved into the photo's own metadata (XMP, image data untouched). Pano360 then shows "On Street View" with the link for that photo – even after renaming or moving it – and warns before publishing it a second time.

### Changed

- Updated the opening tips to explain drag and drop and the Windows **Open with** menu.

## [0.1.0] - 2026-12-19

First public release of Pano360 for Windows x64. Download **pano360.exe** and run it directly.
The executable is unsigned. Use **Save as copy** to keep your original JPEG.

### Added

- Explore 360° JPEGs in an interactive viewer or inspect the flat image with a horizon grid.
- Repair missing GPano tags and set the opening view without recompressing the photo.
- Recenter a panorama or straighten its horizon with Turn, Tilt and Roll. These edits re-encode the JPEG using the original compression settings or a custom quality.
- Export a flat JPEG with Dewarp, Wide, Fisheye or Tiny planet framing.
- Open multiple JPEGs together and step through it with Page Up and Page Down.

### Known limitations

- Tilt and Roll require a full 360° × 180° panorama. The embedded EXIF thumbnail can still show the previous framing after these edits.
