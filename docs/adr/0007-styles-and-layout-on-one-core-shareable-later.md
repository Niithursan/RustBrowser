---
status: accepted
---

# Styles and layout run on one core, with page data that threads could share later

The own engine works out styles and layout in the page process (see `GLOSSARY.md`). We decided that milestone 1 does this on one core, in the page process's main thread, and starts no threads. The test pages are small, and a resize already redoes the whole layout. This is the same rule as for drawing: use one core until a target is missed. The engine still keeps the page's data in a shape that several cores could share, because changing that shape later would mean rewriting most of the engine.

Amended on 2026-12-21, for real sites: milestone 2 also stays on one core, and the target now covers every saved page (see `GLOSSARY.md`) instead of only the largest test page. Measured that day on nine real pages, before tables, flexbox and grid exist, the slowest page resized in 25 ms in 95 of 100 steps, where the main thread of the system engine alone took 59 ms. Nothing yet shows a need for more cores.

Amended on 2026-12-27, for #255: the engine may use one second core for shaping a page's text and for decoding its first picture, which the owner approved. The illustrated *Pride and Prejudice* of the saved pages needed it: with everything else made faster it was complete after 204 ms, where the system engine takes 127, and most of that was shaping 700 KB of text and decoding the cover, one after the other. Styles and layout stay on the page process's main thread. Only one second thread works at a time in a page process, and a page makes the same work alone if it is busy. The main thread waits at fixed places for what the other makes, so the page never depends on which was done first. `engine/tests/two_cores.rs` compares both ways exactly. On Windows a page process prefers one processor of each core, because two threads on the same core took up to half as long again.

## Considered Options

- **Styles on several cores from the start**: rejected. It adds a thread library and work that cannot be measured yet. It would also have to be checked against the rule that results never depend on the processor.
- **Layout on several cores from the start**: rejected. Floats and positioned boxes depend on their neighbours, so splitting layout is hard. Redoing only what changed is likely to save more.
- **One core with no rules for later**: rejected. Single-thread-only types such as `Rc` and `RefCell` spread through code quickly and are expensive to remove.
- **Only reporting style and layout times**: rejected. Without a target, nothing would ever show that more cores are needed.

## Consequences

- The target: on the owner's PC, resizing the largest test page (styles, layout and drawing together) takes under 16.7 ms in 95 of 100 steps at 1920x1080. The owner checks it before releases that contain the own engine's switch (decision record 0014). CI only reports the time.
- For milestone 2 the same holds for every saved page, zoom steps included, except that a page on which the system engine needs longer than 16.7 ms may take as long as the system engine. The other speed goals and how they are measured are in issue #195. Pull requests only report times; a miss on the owner's PC blocks the end of the milestone and a release that contains the own engine's switch, except an urgent security release (decision record 0014).
- If the target is missed, the fixes come in this order: redo only what changed, then styles on several cores, then layout on several cores, the last only if real pages show the need.
- From milestone 1 on, the page's data (the node table, shared styles, the layout tree and the drawing list) uses no single-thread-only types: no `Rc`, `RefCell`, `Cell` or thread-locals. A test checks at build time that these types are `Send + Sync`.
- Style results go into their own table, written only by the style step and never stored inside nodes. Choosing which rules match an element reads only the structure, the style sheets and the parent's result. Nothing in the engine assumes it runs on a particular thread.
- Any work split across cores later must give exactly the same styles, layout and pixels as one core, whatever order the threads finish in. Tests will then run the same pages on one core and on several and compare. No thread library, such as `rayon`, is added until that step is taken.
