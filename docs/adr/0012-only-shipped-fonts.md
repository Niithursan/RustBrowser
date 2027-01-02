---
status: accepted
---

# Real sites are shown with the shipped fonts only

In milestone 2 the own engine draws every site with the Liberation fonts it ships. It loads no web fonts and uses no installed fonts, and a character those fonts lack shows as an empty box. No site on the reading list needs a web font for its text or icons. The research is in `docs/research/engine-real-site-needs.md` on the branch `research/engine-real-site-needs`.

Amended on 2027-01-01 (#401): this also holds for milestones 3 and 4. The Go Playground, on the script list, does need a web font for its icons: without it the words "arrow_drop_down" stand in its menu. The owner accepted that exception. Web fonts are looked at again after the first practice draw, which will show how many sites draw their icons with a font.

## Considered Options

- **Load web fonts, as browsers do**: rejected for now. Only GOV.UK and the Rust blog deliver any, they change line breaks and letter shapes only, and font files from strangers would add a new kind of hostile input to the page process.
- **Use installed fonts for missing characters**: rejected for now. The page process opens no files (decision record 0005), so the browser would have to choose fonts and hand them over, and the same page would look different from one PC to the next.
- **Ship more fonts**: rejected for now. Boxes stop no English reading task on the list.

## Consequences

- Names in Japanese on Wikipedia's Japan page, and names of some languages on its main page, cannot be read. The research counted 173 missing characters of 108,670 on Japan, 79 of 7,476 on the main page, and at most 11 on any other page it looked at. This is an accepted exception to "no text is missing" on the reading list.
- Fonts, and so line breaks, differ from the system engine. The reading list allows that.
- A page draws the same on every PC, so saved copies can be compared exactly.
- A site whose text is mostly in a script the shipped fonts lack cannot be read in the own engine. "Open in system engine" is the way out.
- Before the own engine can be on par, this record has to be looked at again.
