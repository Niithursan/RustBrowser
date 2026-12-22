---
status: accepted
---

# The own engine draws on the CPU, from a drawing list

The own engine draws pages inside the page process (see `GLOSSARY.md`), where Direct3D 11 does not work. We decided that it draws on the CPU. Layout first produces a drawing list, which is a list of simple steps such as "fill this box" or "draw these letters here", and a separate part turns the list into pixels. A GPU could later replace only that part. In the prototype, redrawing a whole made-up page on one core took 2.5 ms from wheel turn to painted window at 1920x940, and about 12 ms at 4K (partly estimated). The measurements are in `experiments/own-engine/cpu-page-prototype/README.md` on the branch `prototype/cpu-page-locked-process`.

## Considered Options

- **Draw on the GPU from the start**: rejected. It needs a second process with weaker protection and graphics code with `unsafe`, and pictures can differ between graphics cards.
- **Draw on the CPU with no room for the GPU**: rejected. The drawing list costs little, and it also helps tests and partial redrawing.
- **Let the browser scroll a picture larger than the window**: put off. Scrolling would stay smooth while a page is busy, but it needs about three times the picture memory. The JavaScript map looks at this again.
- **Fill letters with `ab_glyph_rasterizer`**: rejected for the product. We need to fill curved shapes ourselves anyway. Tests may compare against it.
- **ClearType text**: put off. Milestone 1 smooths text in grey. The owner compares both by eye on real pages later, and only the code that draws letters knows which kind is used.

## Consequences

- The page process scrolls and redraws everything visible, on one core. A hung page does not scroll. Drawing lists use page positions and the scroll position is kept apart, so another part could scroll later.
- The target is that 95 of 100 scroll steps take under 7 ms at 1920x1080 and under 16.7 ms at 4K, on the owner's PC with our test pages. From milestone 2 on, the 7 ms also hold for every saved page (issue #195). If it is missed, redrawing only what changed comes first and using more cores second. The GPU is considered only if real pages still miss it.
- The same page, fonts, size and display scale give identical pixels on Windows and Linux. Drawing code therefore never uses a shortcut whose result depends on the processor or the system. If a GPU version is ever added, the CPU version stays as the reference for tests.
- Pages are drawn at the real display scale, not stretched. Letters sit on quarter pixels sideways and whole pixels up and down.
- Drawing has limits, as first estimates: 8 MiB of stored letter shapes per page, and 1 million steps per picture. Past the second limit the rest is not drawn and the tab shows a notice. Shapes are cut to the visible area before they are filled.
