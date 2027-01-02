---
status: accepted
---

# SVG pictures are read into our own tree and drawn by our own code

The sites of the form list need SVG pictures: GOV.UK's search button shows nothing else (issue #400). We decided that the own engine (see `GLOSSARY.md`) reads every SVG, whether it stands inside a page or comes as a file, into its own node tree and draws it with its own style code and rasteriser. Only the XML of SVG files is read by an existing library. What is supported, and the limits, are listed in issue #401. Nothing of this is built yet.

## Considered Options

- **Use `usvg` and `resvg`, which also forbid `unsafe`**: rejected. They take a whole file and never see the page's own CSS, which colours the SVG inside the pages of GOV.UK, the Rust Book and crates.io. That kind would need our own code anyway, and there would be two ways to draw the same picture. By default `usvg` also reads files from the disk for pictures inside a picture.
- **Use them for files only, and our own code inside pages**: rejected for the same two ways, and for a second rasteriser in the page process.
- **Leave SVG out and accept the gaps**: rejected. Buttons on the way of a task would show as empty squares.

## Consequences

- The rasteriser of decision record 0006 has to learn strokes: lines of a given width along a path, with their ends, corners and dashes.
- Pictures are the same on Windows and Linux, as for the rest of a page.
- SVG shapes count toward the page's memory and drawing limits, and have limits of their own. The reader gets 12 processor-hours of fuzzing before it is merged.
- Scripts, animation and addresses of other files inside an SVG never do anything. A part that is not supported is skipped and the rest is drawn.
- Each further part of SVG is our own work. The sites measured use a small part, and other sites may need more.
