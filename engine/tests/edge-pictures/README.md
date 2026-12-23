# Picture files as Edge shows them

Small JPEG, GIF and PNG files made for the own engine's tests, and in `edge.json` the
size and the pixels (red, green, blue and opacity of each, in hexadecimal) that Microsoft
Edge 159 gave for them on Windows on 2026-12-23: each file was loaded as an `<img>`, drawn
on a canvas with an sRGB display profile, and read back. `engine/tests/picture_files.rs`
shows the same files with the own engine and compares every pixel. The few that differ are
listed there with the reason.

- `420`, `422`, `444`, `grey` and the like: how the colours are stored, and whether the
  file is progressive. `restarts` has restart markers, `cmyk` and `ycck` four colours,
  `rgbkept` colours that were not changed for storing.
- `o1` to `o8`: the eight orientations in Exif data. The other names with `o6` and
  `badthen6` are for which one counts when there are several or it is written in another way.
- `cut` and `flip`: files that end early or have a wrong byte.
- `g-`: GIF files, written byte by byte: transparent and interlaced ones, ones whose first
  picture is larger than their area or beside it, and ones that are not whole.

The files were made with Pillow 12 (libjpeg-turbo) from drawings of our own.
