# Judging the own engine on the live sites (milestone 2)

Issue #257. The owner does every reading task of issue #182 once on the eight live sites,
in the own engine beside the system engine with scripts off. Automated checks on saved
pages guard against steps backwards, but only this says that a site works. It takes about
an hour (a guess, nobody has done it yet) and need not be done in one go.

An agent prepared this list and fills in the results; it judges nothing.

## Getting ready

The three programs are built from `main` at `d6c8b84` and lie in `target/judging`, with a
profile of their own, so your daily profile is not touched. Start the browser:

```powershell
$env:RUST_BROWSER_PROFILE = "$PWD\target\judging\profile"; .\target\judging\rust-browser.exe
```

1. Settings > System: turn on **Own engine (experimental)**. Choose the Light theme.
2. Menu > **New own engine tab**. Type each address there. The tab says **Own engine**
   beside the lock; if it does not, you are looking at the system engine.

Start Edge beside it, with scripts off and a profile of its own. Edge has the same engine
as the browser's ordinary tabs, which cannot turn scripts off:

```powershell
& "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe" --user-data-dir="$PWD\target\judging\edge" --blink-settings=scriptEnabled=false --no-first-run
```

Set Edge to light colours too (Settings > Appearance), and close this Edge when you are done.

Use your normal maximized window and display scale for everything but the last column.

## What counts as working

**Has to match Edge:** the same columns, tables and order. No text missing, overlapping, cut
off or hard to see. Pictures that belong to the contents are in place.

**May differ:** fonts, line breaks, round corners, shadows and icons. Also, as agreed before:

- GOV.UK's footer links may stand in one column.
- Letters that our fonts do not have are empty boxes, and Hebrew names can be in the wrong order.
- Sections that are closed in Edge (`<details>`) are open.
- Logos and pictures in formats we do not have yet (SVG, WebP) are missing, such as those of
  LWN and the Rust blog.

A site works only if every task on it succeeds. A site that turns the own engine away counts
as not working. If a page is gone, take a similar one on the same site.

## The tasks

Write **pass** or **fail** for each, and one sentence for a fail.

### Wikipedia

| | Task | Result |
| --- | --- | --- |
| W1 | From <https://en.wikipedia.org/wiki/Main_Page>, open an article | |
| W2 | In <https://en.wikipedia.org/wiki/Web_browser>, jump to a section from the contents list | |
| W3 | There, read the infobox | |
| W4 | There, follow a link to another article and go back: you are where you left | |
| W5 | Read <https://en.wikipedia.org/wiki/Japan> to the end, with its pictures | |

### Hacker News

| | Task | Result |
| --- | --- | --- |
| H1 | Read the front page, <https://news.ycombinator.com/> | |
| H2 | Open a story's comments and see who replies to whom | |
| H3 | Go to the next page of stories (**More** at the end) | |

### LWN

| | Task | Result |
| --- | --- | --- |
| L1 | From <https://lwn.net/>, open an article that is open to everyone (no **[$]** before its title) | |
| L2 | Read <https://lwn.net/Articles/925371/> | |
| L3 | Read its comments | |

### Project Gutenberg

| | Task | Result |
| --- | --- | --- |
| G1 | From <https://www.gutenberg.org/>, open a book's details page, then the book | |
| G2 | From <https://www.gutenberg.org/ebooks/84>, open Frankenstein to read online, and read in it | |
| G3 | There, jump to a chapter from its contents | |
| G4 | Memory test: <https://www.gutenberg.org/cache/epub/1342/pg1342-images.html> opens and scrolls from start to end without being stopped, and its text can be read | |

### GOV.UK

| | Task | Result |
| --- | --- | --- |
| U1 | Read the table in <https://www.gov.uk/vat-rates> | |
| U2 | Read <https://www.gov.uk/income-tax-rates> | |
| U3 | Follow a link to a related page | |

### Rust blog

| | Task | Result |
| --- | --- | --- |
| R1 | From <https://blog.rust-lang.org/>, open a post | |
| R2 | Read it, with its code blocks | |

### lite.cnn.com

| | Task | Result |
| --- | --- | --- |
| C1 | From <https://lite.cnn.com/>, open an article | |
| C2 | Read it and go back | |

### danluu.com

| | Task | Result |
| --- | --- | --- |
| D1 | From <https://danluu.com/>, open a post | |
| D2 | In <https://danluu.com/slow-device/>, read the big table | |
| D3 | There, follow a footnote and go back | |

### On every site

Do these on any page of the site. For the last column, open the page named there and make both
windows half a screen wide, about 960 pixels (Windows key and Left): the layout has to be
the same as Edge's at that width.

| Site | Find a word (Ctrl+F) | Copy a paragraph and paste it elsewhere | Read at 150% zoom | Half a screen wide |
| --- | --- | --- | --- | --- |
| Wikipedia | | | | Web_browser: |
| Hacker News | | | | a story's comments: |
| LWN | | | | Articles/925371: |
| Project Gutenberg | | | | ebooks/84: |
| GOV.UK | | | | vat-rates: |
| Rust blog | | | | front page: |
| lite.cnn.com | | | | front page: |
| danluu.com | | | | front page: |

## Known before the judging

- **Copy all (Ctrl+A) on GOV.UK** loses one space beside a small drawing (issue #338). Copying a
  paragraph is not affected.
- A hostile or very unusual JPEG can keep its tab busy for seconds (issue #298). The browser then
  asks whether to wait or close the page. If that happens on one of these sites, it is a fail.

## Afterwards

Report the fails, or that there were none, with your window size and display scale. Each
fail gets an issue, written without text or pictures of the site, is fixed and is judged
again. Then the results go into `docs/engine-milestones.md`, and #257 can be closed.

| | |
| --- | --- |
| Commit judged | `d6c8b84` |
| Day | |
| Window and display scale | |
