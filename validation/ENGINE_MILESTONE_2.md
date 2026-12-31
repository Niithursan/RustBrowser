# Judging the own engine on the live sites (milestone 2)

Issue #257. The owner does every reading task of issue #182 once on the eight live sites,
in the own engine beside the system engine with scripts off. Automated checks on saved
pages guard against steps backwards, but only this says that a site works. It takes about
an hour (a guess, nobody has done it yet) and need not be done in one go.

An agent prepared this list and fills in the results; it judges nothing.

## Getting ready

The three programs are built from `main` at `d6c8b84` and lie in `target/judging`, with a
profile of their own, so your daily profile is not touched. That folder is only on the owner's
PC; for another commit, build in release mode (`rust-browser`, `rust-browser-page` and
`rust-browser-network`) and copy the three programs there. Open a new PowerShell window in the
repository's folder, use it for nothing else, and start the browser:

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

To see that scripts are off, open this address in that Edge. It has to say "Scripts are off":

```text
data:text/html,<p>Scripts are off</p><script>document.body.textContent="Scripts are on"</script>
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
- Pictures in formats we do not have yet (SVG, WebP), such as the logos of LWN and the Rust
  blog, are an empty space. Only where the page does not say how large the picture is may the
  space be missing too.

A site works only if every task on it succeeds, as the site is on that day.

- **A page is gone:** take a similar one on the same site.
- **The site was redesigned** and needs something that is not in this milestone: you decide whether
  to add that, take another site or drop this one.
- **The site turns the own engine away:** it counts as not working, and you take another site or
  drop it.

## The tasks

A program compared six of the sites with their saved copies on 2026-12-31. Project Gutenberg
and lite.cnn.com are for people only, so please say also whether either looks redesigned since
2026-12-26, when their pages were saved.

Write **pass** or **fail** for each, and one sentence for a fail.

### Wikipedia

| | Task | Result |
| --- | --- | --- |
| W1 | From <https://en.wikipedia.org/wiki/Main_Page>, open an article | pass |
| W2 | In <https://en.wikipedia.org/wiki/Web_browser>, jump to a section from the contents list | pass |
| W3 | There, read the infobox | pass |
| W4 | There, follow a link to another article and go back: you are where you left | pass |
| W5 | Read <https://en.wikipedia.org/wiki/Japan> to the end, with its pictures | pass |

### Hacker News

| | Task | Result |
| --- | --- | --- |
| H1 | Read the front page, <https://news.ycombinator.com/> | pass |
| H2 | Open a story's comments and see who replies to whom | pass |
| H3 | Go to the next page of stories (**More** at the end) | pass |

### LWN

| | Task | Result |
| --- | --- | --- |
| L1 | From <https://lwn.net/>, open an article that is open to everyone (no **[$]** before its title) | pass |
| L2 | Read <https://lwn.net/Articles/925371/> | pass |
| L3 | Read its comments | pass |

### Project Gutenberg

| | Task | Result |
| --- | --- | --- |
| G1 | From <https://www.gutenberg.org/>, open a book's details page, then the book | pass |
| G2 | From <https://www.gutenberg.org/ebooks/84>, open Frankenstein to read online, and read in it | pass |
| G3 | There, jump to a chapter from its contents | pass |
| G4 | Memory test: <https://www.gutenberg.org/cache/epub/1342/pg1342-images.html> opens and scrolls from start to end without being stopped, and its text can be read | pass |

### GOV.UK

| | Task | Result |
| --- | --- | --- |
| U1 | Read the table in <https://www.gov.uk/vat-rates> | pass |
| U2 | Read <https://www.gov.uk/income-tax-rates> | pass |
| U3 | Follow a link to a related page | pass |

### Rust blog

| | Task | Result |
| --- | --- | --- |
| R1 | From <https://blog.rust-lang.org/>, open a post | pass |
| R2 | Read it, with its code blocks | pass |

### lite.cnn.com

| | Task | Result |
| --- | --- | --- |
| C1 | From <https://lite.cnn.com/>, open an article | pass |
| C2 | Read it and go back | pass |

### danluu.com

| | Task | Result |
| --- | --- | --- |
| D1 | From <https://danluu.com/>, open a post | pass |
| D2 | In <https://danluu.com/slow-device/>, read the big table | pass |
| D3 | There, follow a footnote and go back | pass |

### On every site

Do these on any page of the site. For the last column, open the page named there and make both
windows half a screen wide, about 960 pixels (Windows key and Left): the layout has to be
the same as Edge's at that width.

| Site | Find a word (Ctrl+F) | Copy a paragraph and paste it elsewhere | Read at 150% zoom | Half a screen wide |
| --- | --- | --- | --- | --- |
| Wikipedia | pass | pass | pass | Web_browser: pass |
| Hacker News | pass | pass | pass | a story's comments: pass |
| LWN | pass | pass | pass | Articles/925371: pass |
| Project Gutenberg | pass | pass | pass | ebooks/84: pass |
| GOV.UK | pass | pass | pass | vat-rates: pass |
| Rust blog | pass | pass | pass | front page: pass |
| lite.cnn.com | pass | pass | pass | front page: pass |
| danluu.com | pass | pass | pass | front page: pass |

## Known before the judging

- **Copying a whole page of GOV.UK** (Ctrl+A, then Ctrl+C) loses one space beside a small drawing (issue #338). Copying a
  paragraph is not affected.
- A hostile or very unusual JPEG can keep its tab busy for seconds: over 6 in builds
  before the fix of issue #298, under 4 after it. After 5 seconds the browser asks whether to
  wait or close the page. If that happens on one of these sites, it is a fail.

## Afterwards

Report the fails, or that there were none, with your window size and display scale. Each
fail gets an issue, written without text or pictures of the site, is fixed and is judged
again. Then the results go into `docs/engine-milestones.md`, and #257 can be closed.

| | |
| --- | --- |
| Commit judged | `d6c8b84` |
| Day | 2026-12-31 |
| Window and display scale | maximized, 1920x1080, 100% |
| Result | all eight sites pass, as the owner reported (what that rests on: `docs/engine-milestones.md`) |
