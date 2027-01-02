# HTML, CSS and picture formats the form and script lists need

Issue #400, for the decision in #401. Measured on 2027-01-01 with the engine of `main` at `c7e0591`, beside
Edge 159.
This note gives facts. What is a proposal is marked as one.

## Summary

- **Milestone 3 (scripts off) needs one big thing: SVG pictures.** They are missing on GOV.UK,
  Wikipedia, Hacker News and the Arch Linux forums. On GOV.UK they are all that the search button
  shows.
- **With SVG come a few CSS features:** `mask-image`, without which Wikipedia's icons are solid black
  squares, and `background-size`, which the same pictures use. Hacker News' vote arrows also need several
  backgrounds and a gradient in one declaration.
- Two smaller things show on GOV.UK: `clip-path` or `clip` (a hidden heading lies over the first
  tick box of the news filter) and turning with `transform` (arrows point the wrong way).
- Apart from those, the layout of the form list's pages that could be seen is right, at 100% and
  at 150% zoom.
- **Milestone 4 (scripts on) adds four small features with a large effect:** `@layer` (crates.io
  has almost no styles without it), `hsl()` colours, style sheets that a script switches off (code
  words in the Rust Book cannot be read without it), and `:where()` with `:is()`.
- **Web fonts are needed for icons on one site only:** the Go Playground. Without its icon font the
  words "arrow_drop_down" stand in its menu. On the other sites web fonts change only letter shapes
  and line breaks.
- **WebP is needed for one picture of the form list:** LWN's logo. Wikipedia sends WebP to
  Edge, but should send PNG to us, because our requests do not name WebP.
- No site uses SVG filters, patterns, animations, scripts or `<foreignObject>` in what it shows.
- Not seen at all: SourceHut, DuckDuckGo's results, every page behind a sign-in. See "Not checked".

## How it was measured

Each page was opened once in a headless Edge with a fresh profile, slowly and by each site's
`robots.txt`, and everything it loaded was kept. Hacker News' front and comment pages, all pages of
LWN, and some of Wikipedia's and GOV.UK's are the saved pages of milestone 2. From then on nothing
was asked of any site:

1. Each page was drawn from its files in Edge and in the own engine, side by side, at 1920 by 1080
   and for most of them again at 150% zoom (1280 CSS pixels wide), and compared by eye.
2. In Edge one feature at a time was made unknown, and the places and colours of all words and the
   picture of the first screen were compared with the page as it is.
3. For crates.io and the Rust Book the style sheets were rewritten so that the own engine
   understands them (the rules in `@layer` taken out of it, `hsl()` turned into `rgb()`), to see
   that these really are the causes.

The pages that need scripts were recorded after the scripts had run. So the own engine drew what
the scripts had made, not its own result of running them.

What happens without a feature is one of:

- **(a)** the task cannot be done, or only by someone who knows where to click,
- **(b)** the layout is wrong, or something is missing, cut off or misleading,
- **(c)** only decoration differs.

"Measured" means seen in the own engine's picture or in step 2. "Reasoned" means read from the
page's rules. The scripts are in `docs/research/page-formats/`. `capture.mjs`
also needs `run.mjs` from the branch `research/script-needs`. `own.rs` is a small program that needs
`own-engine` (feature `layout-tests`) and `request-rules`. What was recorded is not kept here.

## Milestone 3: the form list, scripts off

| Feature | Sites and pages | Without it | How known |
|---|---|---|---|
| Inline `<svg>` (#338) | GOV.UK, every page: logo and search link in the header. Front page and news filter: **search button**. News filter: envelope and feed icons | (b), and against the rule for icon-only buttons: the button is an empty blue square, the search link cannot be seen at all. The search still works with Enter or by clicking the square. The page is 70 pixels shorter | Measured |
| SVG files in `<img>` | Wikipedia: name and motto of the logo. Hacker News: the Y of the logo | (b) Wikipedia shows two broken pictures with cut-off words. Hacker News shows an empty square | Measured |
| SVG files as `background` | Arch Linux forums: logo. Hacker News: vote arrows. Wikipedia: marks at outside links, locks | (b) the logo and the arrows are missing. Voting is no task of the list | Measured; Wikipedia's marks reasoned |
| `mask-image`, `mask-size`, `mask-position`, `mask-repeat` (all with SVG) | Wikipedia, every page: menu, tools, languages, search field. GOV.UK: crest in the footer | (b) the icon is a solid black or blue square, because its background colour is drawn without the mask. Two of them are all a button shows | Measured |
| `background-size`, and its place in `background` | Arch Linux forums, DuckDuckGo, Hacker News, Wikipedia, GOV.UK | (b) together with SVG: the Arch Linux logo and the vote arrows name a size in `background`, and the whole declaration is dropped without it | Measured |
| Several backgrounds, and gradients, in one `background` | DuckDuckGo: logo. Hacker News: vote arrows | (b) for the arrows, which need the SVG, the size and the empty gradient understood together. DuckDuckGo names a PNG first, which should show instead | Arrows measured, DuckDuckGo's PNG reasoned |
| `clip-path: inset()` or `clip: rect()` | GOV.UK news filter | (b) the hidden heading "Person" lies over the first tick box and its words. It is a table, which grows past the one pixel it was given, so only the clipping hides it | Measured, both ways |
| `transform` with `rotate()` and `scale()` | GOV.UK: arrows between breadcrumbs and beside links of the front page, tick in a tick box | (b) the arrows are corners that point elsewhere. A chosen tick box shows a small corner in place of a tick, so one can still tell. Chosen radio buttons are right | Measured |
| WebP | LWN, every page: the penguin of the logo | (b) a broken picture with words over the logo's text | Measured on saved pages |
| `:hover` | LWN: submenus of the menu at the left. Debian Packages: list of languages | (b) they never open. No task needs them | Reasoned |
| `box-shadow` | GOV.UK: lower edge of green buttons. Wikipedia: thin lines | (c) | Measured |
| Underline thickness and distance | GOV.UK | (c) links stay underlined | Measured |
| `text-wrap: balance` and `pretty` | GOV.UK: headings, footer | (c) other line breaks | Measured |
| Web fonts (WOFF2) | GOV.UK | (c) other letter shapes and line breaks | Measured |
| `text-overflow: ellipsis` | DuckDuckGo results, Wikipedia, GOV.UK | (c) text ends without dots | DuckDuckGo reasoned, others measured |
| `position: sticky`, `:visited`, `font-variant`, `resize`, `::marker`, `direction` | Wikipedia, Hacker News, GOV.UK and others | (c) on the screens compared | Measured, `:visited` reasoned |
| Characters the shipped fonts lack | Debian Packages: names of some languages | Empty boxes. Settled in decision record 0012 | Measured |

Nothing visible was lost on these sites for lack of `@layer`, nested rules, `hsl()`, `:is()` or
`:has()`. `:where()` changes only the colour of three texts on a Wikipedia article.

By site, what is left once SVG, masks, `background-size`, several backgrounds and gradients are there: **Arch Linux forums** and
**Hacker News** nothing but fonts, **Debian Packages** nothing seen, **Wikipedia** the video box,
**GOV.UK** the clipping, the turned arrows and decoration, **LWN** the WebP logo.

**Already settled, listed once:** the look of form controls was decided in #368 and #369
(`:focus`, `:focus-visible`, `outline`, `appearance`, `::placeholder`, `caret-color`,
`accent-color`, `:checked`, `:disabled`, `:required` and the like). These sites use them often.

## Milestone 4: the script list, scripts on, what it adds

| Feature | Sites and pages | Without it | How known |
|---|---|---|---|
| `@layer` | crates.io, every page | (b), badly: no colours, no columns, the search field is a tiny box. All sizes and colours of the site are variables set inside a layer. The words can still be read. With only the layers taken apart, the page looks nearly right | Measured, both ways |
| Inline `<svg>` | Rust Book: menu, theme, **search**, print, source, previous and next chapter. crontab.guru: logo | **(a)** with the mouse: nothing shows where the Rust Book's search button is. The keyboard shortcut for it remains | Measured |
| Style sheets switched off by a script (`disabled` of a `<link>`) | Rust Book: dark code themes. The site sends all of them switched on, and its script turns off those that do not fit | (b), badly: code words inside sentences are black on black, code blocks are dark | Measured |
| `hsl()` colours | Rust Book | (b) the chapter list looks greyed out, notes have no background, a line too many under the title. All of this goes once the colours are rewritten | Measured, both ways |
| `mask-image` with SVG | crates.io: **search button**, theme, next page, all small icons. GOV.UK: loupe beside each suggestion | (b) black squares and bars. The search button is an empty field | Measured |
| `:where()` | crates.io | (b) links run into each other ("HomepageDocumentationRepository"), boxes stand without space between them | Measured, both ways |
| Web fonts, with ligatures | Go Playground: Material Icons | (b) "arrow_drop_down" stands beside three menu items and makes the menu wider | Measured |
| `clip: rect()` | Go Playground | (b) "Skip to Main Content" lies over the logo or the first menu item | Measured |
| SVG files in `<img>` | Rust Book: 5 diagrams in the chapter, a crab. Go Playground: logos. Python documentation: logo | (b) the diagrams are content: broken pictures, and the page is 1,700 pixels shorter | Measured |
| `width: min-content` | Wikipedia, sorted table: box of the pie chart | (b) the box is wider than it should be and the text beside it breaks elsewhere | Measured |
| `clip-path: polygon()` with `rotate()` | Wikipedia, sorted table: pie chart | (b) the chart is missing. Its numbers stand below it | Measured |
| SVG as `background` | Wikipedia: arrows in the heads of sortable tables | (b) they say which way a column is sorted. The table still sorts | Reasoned: `robots.txt` closes the files |
| `subgrid`, `max-content`, `fit-content` | crates.io front page: dates of the blog list | (b) six words stand elsewhere | Measured |
| `:is()` and `:has()` | crates.io package page | (c) some texts 9 pixels off | Measured |
| `display: contents` | crates.io | (c) everything 7 or 8 pixels lower | Measured |
| `<canvas>` | crates.io package page: chart of downloads | (b) an empty space. Belongs to the script interfaces, not here | Measured |
| Long form of `text-decoration` (`underline 1px`) | Python documentation | (b) links in the text are told apart only by colour | Measured |
| `<details>` that closes | crates.io package page | (c) three more links show. The Rust Book and Python use none | Measured |
| WebP | Wikipedia, in Edge | Nothing expected: the same kind of address should give PNG to us. See below | Reasoned |
| AVIF | crates.io: small picture of a box | Nothing: a PNG is offered too | Measured |
| `light-dark()`, `color-mix()`, `oklch()` | crates.io | (c) `light-dark()` colours the words of code on a package page, the other two changed nothing seen | Measured |
| `text-shadow`, `filter`, gradients, `aspect-ratio`, `rotate` and `translate` as properties, animations | crates.io: its decoration for the winter holidays. crontab.guru: glow | (c) | Measured |
| `:hover` | Rust Book: copy button of a code block | (c) the button does not appear. No task needs it | Reasoned |
| Characters the shipped fonts lack | Rust Book: arrow in the chapter list. Go Playground: two characters in its first program | Empty boxes. Settled in decision record 0012 | Measured |

**crontab.guru** looks right but for its logo, glow and font, also for a wrong entry. **Hacker
News** adds nothing to milestone 3. Nested rules, `@container` and `text-wrap` appear in several
style sheets, but taking them away changed nothing of weight on the pages opened.

## Buttons and links that show only an icon

| Site | Control | Drawn by | On the way of a task |
|---|---|---|---|
| GOV.UK | Search button of the front page and of the news filter | Inline SVG | **Yes**, milestones 3 and 4 |
| GOV.UK | Search link or button in the header | Inline SVG | No, another way to search |
| GOV.UK | Logo | Inline SVG | No |
| DuckDuckGo | Search button | PNG background | Yes, milestone 3. Our engine can read it |
| Wikipedia | Main menu, Tools | SVG mask | No. They show as squares |
| Wikipedia | Bookmark | SVG mask | No |
| Hacker News | Vote arrows, logo | SVG background, SVG file | No |
| Rust Book | **Search**, menu, theme, print, source, previous, next | Inline SVG | **Yes** for search, milestone 4 |
| crates.io | **Search** | SVG mask in a `data:` address | **Yes**, milestone 4 |
| crates.io | Theme, next page, "Learn more" | SVG mask in a `data:` address | No |
| Go Playground | Theme, logos in the footer | SVG file | No. Run, Format and Share have words |
| crontab.guru | Logo | Inline SVG | No |

The Arch Linux forums, Debian Packages, LWN and the Python documentation have no button with only
an icon on the pages seen.

## How large the part of SVG is that these sites use

Counted over the pictures that really show: 24 different ones on the pages of milestone 3, and 75
more on those of milestone 4. Most of the 75 are small icons of crates.io and its holiday picture.

| | Milestone 3 (24) | Milestone 4 adds (75) |
|---|---|---|
| How they come | 9 inline, 4 `<img>`, 5 `background`, 6 `mask` (2 in `data:`) | 19 inline, 19 `<img>`, 7 `background`, 29 `mask` (27 in `data:`), 1 `content` |
| Shapes | `path` in 22, `circle` in 7, `line` in 2 | `path` in 73, `polygon` and `polyline` in 5, `circle` in 4, `rect` in 2, `ellipse` in 1, `line` in 1 |
| Structure | `g` in 12, `clipPath` in 2, `mask` in 1 (all three Wikipedia) | `g` in 15, `use` in 1, `image` in 3 (crates.io) |
| Paint | One colour for fill or stroke. `currentColor` in 5. No gradient | `linearGradient` in 4: logos of Go and Python, crates.io's holiday picture. `currentColor` in 28 |
| `transform` | None | In 14: `translate`, `scale`, `rotate` |
| Text | None | In the 5 diagrams of the Rust Book |
| Lines | `stroke-width`, `stroke-dasharray` in 1 | also `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit` |
| Largest | 35 KB (GOV.UK's crest) | 460 KB and 229 KB (crates.io's holiday picture), else 25 KB |

- All path commands occur, in both forms: lines, both kinds of curves with their short forms, arcs.
- `fill-rule`, `opacity`, `viewBox` and `preserveAspectRatio` are used too. Many pictures have no
  `width`, so their size comes from `viewBox` or from the page's style sheet.
- **The page's own CSS reaches into inline SVG:** `fill: currentcolor` on GOV.UK and in the Rust
  Book, and nearly all colours of crates.io's holiday picture. A reader that gets the SVG as a file
  of its own does not see these rules.
- **Not found in anything that shows:** filters, patterns, radial gradients, `<style>` inside an
  SVG, `<symbol>`, `<marker>`, `<foreignObject>`, scripts, animations, addresses of other files.
- Six small SVG files of Wikipedia (sort arrows, mark at outside links and the like) are not
  counted, because `robots.txt` closes them.

## WebP and what we ask for

Wikipedia's picture server sends WebP under addresses ending in `.png` to Edge. The same kind of
address gave PNG when milestone 2's pages were saved, by a client that
asks for `*/*` and names no kind. Our
request says `image/png,image/jpeg,image/gif` (`request-rules/src/question.rs`). So PNG is what
to expect, though our own request was not tried. Whoever adds
WebP to that line will get it from Wikipedia for nearly every picture, and from then on needs it.
LWN's logo is a `.webp` file whatever one asks for.

SVG files have to be let in by the browser too: today it passes on only what starts like a PNG,
JPEG or GIF file. Decision record 0010 already names `image/svg+xml` as the way to know an SVG.

## Libraries

Read on 2027-01-01 from crates.io and the published source. "`unsafe`" is what the library's own
source says. The libraries it brings along were only looked at where named. Whether somebody has
published a review (`cargo vet`) was not checked.

**SVG**

| Library | Version, last release | Licence | `unsafe` | Notes |
|---|---|---|---|---|
| `resvg` | 0.51.0, 2026-12-07 | Apache-2.0 or MIT | Forbidden | Draws a file with `tiny-skia`, a second rasteriser beside ours |
| `usvg` | 0.51.0, 2026-12-07 | Apache-2.0 or MIT | Forbidden | Turns a file into plain paths, 18,000 lines. Text and the system's fonts are on by default and can be turned off. **Its default rule for `<image>` reads files from the disk**, which has to be replaced. Nesting limit 1,024 |
| `tiny-skia` | 0.12.0, 2026-02-02 | BSD-3-Clause | About 150 lines with it | 0.11.4 is in our lock file through `winit`, for window frames on Linux, not in the page program |
| `roxmltree` | 0.21.3, 2026-12-11 | MIT or Apache-2.0 | Forbidden | XML reader of `usvg`. Has a limit for nodes, off by default |
| `svgtypes` | 0.16.2, 2026-11-04 | Apache-2.0 or MIT | Forbidden | Reads only values: paths, `transform`, colours, lengths. 6,300 lines. Brings `kurbo` |
| `kurbo` | 0.13.2, 2026-12-17 | Apache-2.0 or MIT | None found | Curves, arcs and outlines of strokes. 24,000 lines |
| `quick-xml` | 0.43.0, 2026-12-20 | MIT | Not checked | 0.41.0 is in our lock file already, for the layout tests |

**Web fonts.** Every web font that these sites sent is WOFF2, 17 to 128 KB each. WOFF2 is an
outer packing (Brotli and a changed order of the outlines). The font inside goes to `read-fonts`,
`skrifa` and `harfrust`, which the engine has, but has used only for the fonts we ship.

| Library | Version, last release | Licence | `unsafe` | Notes |
|---|---|---|---|---|
| `wuff` | 0.2.10, 2026-11-05 | MIT | None found | WOFF and WOFF2, 2,500 lines. At most 128 MiB unpacked. Its Brotli library can be replaced |
| `woff2-patched` | 0.4.0, 2025-02-25 | Apache-2.0 | None found | WOFF2 only, 1,700 lines, a fork |
| `otf-fonts-woff` | 0.12.0, 2026-12-30 | Apache-2.0 | Says none, not checked | First published 2026-12-02, hardly used |
| `woofwoof` | 1.0.2, 2026-01-02 | MIT or Apache-2.0 | Yes | Calls Google's C++ code |
| `allsorts` | 0.17.0, 2026-05-13 | Apache-2.0 | Yes, 37 places | A whole font library, 59,000 lines |
| `brotli-decompressor` | 6.4.3, 2027-01-01 | BSD-3-Clause or MIT | Forbidden unless asked for | For `wuff`, 29,000 lines |

**WebP**

| Library | Version, last release | Licence | `unsafe` | Notes |
|---|---|---|---|---|
| `image-webp` | 0.2.5, 2026-12-02 | MIT or Apache-2.0 | Forbidden | Both kinds of WebP and moving pictures, 10,700 lines. Has a memory limit that can be set |
| `zenwebp` | 0.6.0, 2026-12-28 | AGPL-3.0 or paid | Not checked | The licence does not fit |
| `libwebp-sys` | 0.14.5, 2026-11-28 | MIT | Calls C code | Google's C library. Decision record 0009 accepts C for the cryptography only |

## Proposals

These are suggestions for #401, not decisions.

**Milestone 3**

1. SVG without scripts, motion or outside addresses, by all five ways in: inline, `<img>`,
   `background`, `mask`, and `data:`. Start with shapes, `g`, `viewBox`, one colour,
   `currentColor`, lines, `clipPath` and `transform`.
2. `mask-image` with its size, place and repetition, and `background-size`, several backgrounds and
   at least linear gradients. Until masks work, an element with a mask could draw no background at
   all: an icon that is missing misleads less than a black square.
3. `clip-path: inset()`, `clip`, and `transform` with `rotate()` and `scale()`.
4. WebP only if LWN's logo is worth a new reader. If it is added, `image-webp` looks suitable.
5. Leave web fonts out.

**Milestone 4**

6. `@layer`, `hsl()` with the other ways to write a colour, `disabled` on `<link>`, `:where()` and
   `:is()`. They need no new library and repair two sites. `hsl()` looks small. `disabled` is more
   than an attribute in the HTML: a script has to be able to switch off a style sheet that is
   already loaded, and the page then needs new styles. So it belongs with the script interfaces too.
7. `min-content`, `max-content` and `fit-content`, `clip-path: polygon()`, the long form of
   `text-decoration`, and linear gradients and text inside SVG.
8. Web fonts: either read WOFF2 for the Go Playground's three arrows, or accept that exception. A
   middle way is to hide text set in a font that did not load and whose name says it holds icons,
   but that is a guess by name.
9. Leave out for now: `subgrid`, `display: contents`, `light-dark()`, `color-mix()`, `oklch()`,
   `filter`, `text-shadow`, `aspect-ratio`, animations, AVIF.

**On libraries.** For inline SVG the page's own rules have to apply, so it needs our style code,
which `usvg` cannot use. One way for both is to read SVG files into our own tree and draw them with
our own rasteriser, with `svgtypes` for the values, or nothing new but a path reader. Our rasteriser
then has to learn strokes. `usvg` and `resvg` would save work for files only, and add a second way
to draw the same thing.

**On limits and fuzzing.** Each new reader needs its own fuzz target and crash tests, as PNG, JPEG
and GIF have. Things to limit in an SVG: elements, path pieces (the largest picture seen has 460
KB), nesting, `use` that points to itself or doubles at each step, the size in pixels, and time for
each drawing. For a font: size unpacked, number of fonts for a page, and the shaping libraries,
which would read hostile fonts for the first time. Their records in `docs/library-records.md` were
written for our own fonts and would need another look.

**A trap.** Sites name an older form first and a newer one after it. DuckDuckGo names a PNG, then an
SVG with a size and a gradient. As long as the engine refuses the second as a whole, the PNG counts.
If it learns sizes and gradients but not SVG, the logo is lost. So these have to come together, or a
`background` with a picture of an unknown kind has to stay refused.

## What in our notes needs correcting

- #359 lists Debian Packages as a plain site. On 2027-01-01 it put a check before its pages ("One
  moment, please", with a calculation by a script). Without scripts it relies on a cookie and on the
  page reloading itself after 8 seconds, which our tabs leave out on purpose (#227). A link to
  reload by hand is there. The check came on the first page opened. The results address was then
  reached by the site's own redirects. Nothing was done to get past it.
- #359 lists DuckDuckGo's HTML version as well. It answered the one search made here with a picture
  puzzle. That was a headless Edge and may not happen to a person.

**To look at again for milestone 4, not wrong:** decision record 0012 says that no site on the
reading list needs a web font for its icons. That also holds for the form list as far as seen. The
Go Playground, on the script list, does need one.

## Not checked

- **SourceHut:** nothing was fetched, by the owner's decision. #359 says only that the sign-in page
  has two fields and no script. What its style sheets and icons need is unknown.
- **LWN:** only the three saved pages. The sign-in page and the display settings are unknown.
- **Every page behind a sign-in**, on all sites, and Hacker News' own sign-in page, which
  `robots.txt` closes.
- **DuckDuckGo's results**, its second page and its list of regions. Its style sheet was read: it
  uses `background-size`, `text-overflow`, flexbox, a PNG arrow for the list, and an icon font whose
  arrow is replaced by that PNG in the HTML version.
- **Debian Packages' form page.** Only results were seen.
- **Arch Linux forums:** the message for a wrong password, and the search, which `robots.txt`
  closes.
- **Wikipedia's search results and GOV.UK's search results**, closed by `robots.txt`.
- **Go Playground's output.** Pressing Run sends the program to the site, so it was not pressed.
- Which kind of picture Wikipedia sends for exactly our request.
- Dark pages, narrow windows, other languages, and how the pages look while they load.
- At 150% zoom the two engines were compared by eye on 17 pages. Single features were switched off
  only at 100%.
- Switching a feature off in Edge compares the first screen's picture, and the words of the whole
  page. A picture lower down that moves no words was seen only if the lists of pictures named it.
- crates.io had its holiday look on the day it was opened. On other days it uses less SVG.

## Sources

Opened or read on 2027-01-01, unless another day is named.

- Sites, one visit each: <https://www.gov.uk/>, <https://www.gov.uk/calculate-your-holiday-entitlement>,
  <https://www.gov.uk/search/news-and-communications>, <https://html.duckduckgo.com/html/>,
  <https://packages.debian.org/>, <https://bbs.archlinux.org/>, <https://news.ycombinator.com/>,
  <https://crontab.guru/>, <https://doc.rust-lang.org/book/>, <https://go.dev/play/>,
  <https://en.wikipedia.org/>, <https://crates.io/>, <https://docs.python.org/3/>.
- Saved pages of milestone 2, by `engine/tests/saved-pages/pages.txt`, with the days named there.
- Libraries: `https://crates.io/api/v1/crates/NAME` and the source of the versions named above, from
  <https://static.crates.io/>. Projects: <https://github.com/linebender/resvg>,
  <https://github.com/linebender/svgtypes>, <https://github.com/linebender/kurbo>,
  <https://github.com/RazrFalcon/roxmltree>, <https://github.com/nicoburns/wuff>,
  <https://github.com/image-rs/image-webp>.
- Tasks and rules: issues #365, #374, #359, #368 and #369, decision records 0009, 0010 and 0012.
