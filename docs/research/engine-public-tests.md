# Public tests for an engine without JavaScript

**Short answer.** About 9,100 parser checks (leaving out colours) and 22,578 picture tests need no JavaScript.

- HTML parser: 6,824 tokenizer tests (html5lib-tests) and 1,959 of 1,973 tree tests (now in web-platform-tests, WPT). Only a parser is needed.
- CSS parser: 305 syntax cases and 8,061 colour cases (css-parsing-tests). Only a CSS parser is needed.
- Layout and drawing: 22,578 of 28,413 WPT reference tests for CSS and HTML run no script. 5,939 of them are the CSS 2 tests.
- Smallest useful feature set: blocks, inline text, positioning, floats, images and backgrounds, plus an XHTML reader in the test runner. It makes 4,029 of the 22,578 runnable, including 57% of the CSS 2 ones. Adding lists and generated content gives 4,526 (62% of CSS 2); adding tables gives 5,847 (82%).
- The XHTML reader matters most: 95% of the script-free CSS 2 tests are XHTML files. Without it, 4,526 falls to 800.
- Copy in the parser tests (about 2.6 MB). Fetch WPT pages at a pinned commit in CI.

"Runnable" means that every feature the test uses is in the set. It does not mean that the test will pass.

## What was counted

| Source | Pinned at |
| --- | --- |
| [web-platform-tests/wpt](https://github.com/web-platform-tests/wpt/tree/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b) | `4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b` (2026-12-11) |
| [html5lib/html5lib-tests](https://github.com/html5lib/html5lib-tests/tree/c5495c539ca8a79c3c5107f5f14010bcff9a35d5) | `c5495c539ca8a79c3c5107f5f14010bcff9a35d5` (2026-11-05) |
| [CourtBouillon/css-parsing-tests](https://github.com/CourtBouillon/css-parsing-tests/tree/203ce36bffd617db7f118c551e32794561fb273d) | `203ce36bffd617db7f118c551e32794561fb273d` (2025-09-24) |

The list of WPT tests is WPT's own manifest, which the project publishes for each merged change ([release for this commit](https://github.com/web-platform-tests/wpt/releases/tag/merge_pr_66503)). WPT says its manifest tool is the canonical way to find tests and their types ([custom runner docs](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/docs/running-tests/custom-runner.md)). The method and script are at the end.

## Suite by suite

| Suite | Checks | Runs without JavaScript | Needed before any can pass | How results are compared | Licence | Copy or fetch |
| --- | --- | --- | --- | --- | --- | --- |
| html5lib-tests, tokenizer | HTML tokens | 6,824 tests (7,050 runs, as some start in several states) | HTML tokenizer | Token list, JSON | MIT | Copy |
| html5lib-tests, serializer | Writing HTML out | 230 | Serializer, not needed in milestone 1 | Text | MIT | Skip |
| WPT `html/syntax/parsing/resources/*.dat` | HTML tree building | 1,959 of 1,973 | Full HTML parser and a tree dump | Text dump of the tree | 3-clause BSD | Copy |
| css-parsing-tests | CSS tokens, rules, colours | 305 syntax, 8,061 colour | CSS parser that can print its result | JSON | CC0 | Copy |
| WPT `css/CSS2` reference tests | CSS 2 layout and drawing | 5,939 of 6,263 | Whole path from file to picture | Two pictures from our own engine | 3-clause BSD | Fetch, pinned |
| Other WPT reference tests (`css`, `html`, `quirks`, `compat`, `acid`) | Newer CSS, HTML rendering | 16,639 of 22,150 | The same, plus each test's features | The same | 3-clause BSD | Fetch, pinned |
| WPT layout checks (`check-layout-th.js`) | Box sizes and positions | 673 of 1,242 files, if our runner does the check itself | Mostly flexbox and grid | Numbers in `data-` attributes | 3-clause BSD | Fetch, later |
| WPT crash tests (same folders) | No crash or hang | 654 of 1,505 | Load and lay out a page | Engine is still alive | 3-clause BSD | Fetch, early |

Licences: [html5lib-tests](https://github.com/html5lib/html5lib-tests/blob/c5495c539ca8a79c3c5107f5f14010bcff9a35d5/LICENSE), [WPT](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/LICENSE.md), [css-parsing-tests](https://github.com/CourtBouillon/css-parsing-tests/blob/203ce36bffd617db7f118c551e32794561fb273d/LICENSE). MIT and 3-clause BSD both let us copy files into an MIT project if we keep their notice beside the files.

### HTML parsing

- **The tree tests have moved.** The html5lib-tests readme now says they are maintained only in WPT ([readme](https://github.com/html5lib/html5lib-tests/blob/c5495c539ca8a79c3c5107f5f14010bcff9a35d5/README.md)). An older guide that points to a `tree-construction` folder there is out of date. The tokenizer tests are still in html5lib-tests.
- WPT runs the tree tests through wrapper pages that need JavaScript, but the `.dat` files are plain text in a documented format ([format](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/html/syntax/parsing/resources/README.md), [wrapper readme](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/html/syntax/parsing/README)). Our tests can read them directly.
- Of 1,973 tree tests, 14 are marked `#script-on`. The other 1,959 can run with the parser's scripting flag off. The format says that unmarked tests should run in both modes.
- 206 of them parse a fragment (the `innerHTML` path), 312 involve SVG or MathML and 126 use `<template>`. These can come later; the simple pages do not need them.
- 4,210 of the 6,824 tokenizer tests only check named character references, such as `&amp;`. One table in the parser answers most of them, so count passes by file, not only in total.

### CSS parsing

- WPT has almost nothing here without JavaScript: `css/css-syntax` holds 50 script tests and 1 reference test.
- css-parsing-tests fills that gap. Each JSON file pairs an input with the expected result ([readme](https://github.com/CourtBouillon/css-parsing-tests/blob/203ce36bffd617db7f118c551e32794561fb273d/README.rst)). Start with the 305 syntax cases; most colour cases are for `lab`, `lch`, `oklab`, `oklch` and `color()`.
- The readme says the suite follows the 2021 draft of CSS Syntax Level 3. The specification has changed since, so a mismatch may be the test's fault. I did not check which cases are affected.

### CSS 2 tests

- The current home of the CSS 2 tests is WPT's `css/CSS2`. W3C also keeps [dated archives](https://www.w3.org/Style/CSS/Test/CSS2.1/), up to the 2011 set used to make CSS 2.1 a standard. Use the WPT copy.
- `css/CSS2` also holds 2,313 "visual" and 558 "manual" tests. They have no reference page, so a person must judge them. Ignore them.

## How pictures are compared

- A test page names one or more reference pages with `<link rel="match">` or `rel="mismatch"`. Our own engine draws both, so no stored pictures from another browser are needed. A `match` pair must be identical, pixel for pixel, in an 800x600 window ([reference test docs](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/docs/writing-tests/reftests.md)).
- With several references, at least one `match` must match and every `mismatch` must differ (same page).
- A test may allow small differences with `<meta name=fuzzy>`: a range for the largest colour-channel difference and a range for the number of differing pixels. Both must hold. Without it, WPT's runner allows no difference ([runner code](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/tools/wptrunner/wptrunner/executors/base.py#L452-L499)).
- Only 857 of the 22,578 script-free tests allow a difference, and 15 of the 4,526 in the suggested set. Exact comparison is the right default for us.
- **An engine that draws nothing passes.** In the suggested set, 4,414 of 4,526 tests have only `match` references, and two blank pictures match. Blitz fails a test whose picture is empty ([Blitz code](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/wpt/runner/src/test_runners/ref_test.rs#L42-L45)). We should do the same, and keep a few pictures of our own pages that we have checked by eye.
- A test can also pass for the wrong reason when the engine ignores the same feature in both pages. Count a test only when its features are in our supported list.

## Fonts

- Ahem is a test font whose glyphs are mostly solid squares of an exact size ([Ahem docs](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/docs/writing-tests/ahem.md)). 3,707 of the 22,578 script-free tests name it, and 1,097 of the 4,526 in the suggested set.
- WPT tells tests to load Ahem as a web font from `/fonts/ahem.css`. So the engine needs `@import` or `<link>` style sheets, `@font-face` with a local TrueType file, and addresses that start at the WPT root. The alternative is for the test runner to register Ahem itself.
- The font file is 22 KB and is in the public domain, with CC0 where that does not apply ([Ahem readme](https://www.w3.org/Style/CSS/Test/Fonts/Ahem/README)).
- Most other text uses the default font. Both pages use the same one, so any fixed font works, but ship one with the tests so that results do not depend on the computer. Blitz installs an extra Thai font in CI because some text tests need real glyph widths ([Blitz workflow](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/.github/workflows/wpt.yml)).
- WPT also assumes a white page, black text, a 16 px default font size and no minimum font size ([assumptions](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/docs/writing-tests/assumptions.md)).

## Which features unlock which tests

Each row adds one group to all the groups above it. Percentages are of the 22,578 script-free tests, and of the 5,939 in CSS 2.

| Step | Group added | Runnable | Share | CSS 2 | CSS 2 share |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | Core: block and inline boxes, text, sizes, margins, padding, borders, plain colours, fonts, basic selectors, Ahem | 208 | 1% | 50 | 1% |
| 2 | XHTML files | 1,734 | 8% | 1,453 | 24% |
| 3 | `position`, `z-index` | 2,063 | 9% | 1,751 | 29% |
| 4 | `float`, `clear` | 2,278 | 10% | 1,959 | 33% |
| 5 | Inline details: `inline-block`, `vertical-align`, `white-space`, `text-decoration`, `overflow: hidden`, `box-sizing` and similar | 2,986 | 13% | 2,451 | 41% |
| 6 | `<img>` and background images | 4,029 | 18% | 3,407 | 57% |
| 7 | Lists, counters, `::before`, `::after`, `content` | 4,526 | 20% | 3,685 | 62% |
| 8 | Tables | 5,847 | 26% | 4,843 | 82% |
| 9 | `::first-letter`, `::first-line` | 6,128 | 27% | 5,080 | 86% |
| 10 | Right-to-left text | 6,621 | 29% | 5,393 | 91% |
| 11 | Flexbox and box alignment | 7,311 | 32% | 5,393 | 91% |
| 12 | Rounded corners, shadows, outlines, gradients, background size | 7,832 | 35% | 5,437 | 92% |
| 13 | `@media`, `@supports`, `calc()`, variables, content sizes | 8,568 | 38% | 5,459 | 92% |
| 14 | Grid | 9,146 | 41% | 5,459 | 92% |
| 15 | Vertical writing, transforms, scroll boxes, columns, inline SVG, other web fonts, other scripts | 12,948 | 57% | 5,706 | 96% |

The other 43% use something outside all these groups, such as `contain`, masks, filters, form controls or ruby.

What each group is worth in the step 7 set (4,526 tests), measured by taking out that group alone:

| Left out | Tests lost |
| --- | ---: |
| XHTML files | 3,726 |
| Inline details | 1,183 |
| Images and background images | 1,069 |
| `position` | 933 |
| Lists and generated content | 497 |
| `float` | 466 |

The best single additions to step 7 are tables (+1,321), then rounded corners and friends (+470), right-to-left text (+422), flexbox (+400) and vertical writing (+399). After tables, nothing gives a large jump.

### What this suggests for milestone 1

- Aim for steps 1 to 6, with step 7 if time allows. Tables are the natural next milestone.
- If flexbox is wanted because real sites use it, choose it for that reason. On its own it unlocks about 400 of these tests.
- Read XHTML in the test runner only, with an XML library as a test dependency that builds our page tree. The shipped engine does not need XHTML for this. The files are simple: in the step 7 set only 17 of 3,726 close a non-empty element with `/>`, but 2,184 wrap their CSS in `CDATA`, which an HTML parser would not remove.
- The reference pages need the same features as the tests; the counts above already include them.

### By area

"Step 7" and "step 10" are the runnable counts for those sets.

| WPT folder | Reference tests | Without JavaScript | Step 7 | Step 10 |
| --- | ---: | ---: | ---: | ---: |
| `css/CSS2` | 6,263 | 5,939 | 3,685 | 5,393 |
| `css/css-grid` | 1,828 | 1,675 | 0 | 0 |
| `css/css-text` | 1,664 | 1,485 | 252 | 328 |
| `css/css-writing-modes` | 1,174 | 1,130 | 1 | 7 |
| `css/css-break` | 1,160 | 1,126 | 0 | 0 |
| `css/css-flexbox` | 1,025 | 955 | 0 | 0 |
| `css/css-transforms` | 797 | 714 | 0 | 0 |
| `css/css-overflow` | 767 | 589 | 1 | 1 |
| `css/css-sizing` | 618 | 565 | 33 | 34 |
| `css/css-gaps` | 583 | 556 | 0 | 0 |
| `css/css-backgrounds` | 599 | 488 | 24 | 28 |
| `css/css-images` | 496 | 429 | 7 | 7 |
| `css/css-fonts` | 388 | 348 | 63 | 67 |
| `css/css-color` | 321 | 309 | 77 | 85 |
| `css/selectors` | 344 | 234 | 66 | 77 |
| `css/css-lists` | 205 | 160 | 49 | 55 |
| `css/css-tables` | 172 | 143 | 0 | 92 |
| `css/css-position` | 261 | 124 | 14 | 43 |
| `html/rendering` | 347 | 278 | 32 | 63 |
| All of `css` | 26,775 | 21,943 | | |
| All of `html` | 1,566 | 577 | | |
| `quirks`, `compat` and `acid` | 72 | 58 | | |

Inside `css/CSS2`:

| Folder | Reference tests | Without JavaScript | Step 7 | Step 10 |
| --- | ---: | ---: | ---: | ---: |
| `normal-flow` | 795 | 740 | 602 | 689 |
| `margin-padding-clear` | 683 | 683 | 533 | 682 |
| `positioning` | 520 | 513 | 305 | 455 |
| `borders` | 506 | 504 | 344 | 504 |
| `selectors` | 479 | 468 | 66 | 328 |
| `text` | 410 | 387 | 294 | 379 |
| `backgrounds` | 336 | 333 | 205 | 319 |
| `syntax` | 275 | 275 | 224 | 225 |
| `tables` | 373 | 250 | 0 | 250 |
| `floats-clear` | 214 | 211 | 147 | 192 |
| `generated-content` | 226 | 205 | 134 | 187 |
| `linebox` | 191 | 191 | 155 | 185 |
| `floats` | 134 | 124 | 91 | 114 |

### Layout checks without pictures

1,242 WPT files in `css` use `check-layout-th.js`. They state the expected size and position of boxes in attributes such as `data-expected-width` and `data-offset-x` ([script](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/resources/check-layout-th.js)). In 673 of them the only script is the call to that checker, so a runner can read the attributes itself. Blitz does this ([Blitz code](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/wpt/runner/src/test_runners/mod.rs)). Most cover grid (189), flexbox (188), alignment (97) and sizing (65), so they are for a later milestone.

## How other young engines ran them

- **Servo** keeps a copy of WPT in its repository, with a file that lists the folders it runs and files that record expected failures ([Servo book](https://github.com/servo/book/blob/main/src/contributing/testing.md), [folder list](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/tests/wpt/include.ini)). Its second layout engine began with almost every CSS property switched off, and turned each on as layout gained support ([Layout 2020](https://github.com/servo/servo/wiki/Layout-2020)). It tracked a short list of CSS 2 folders: `abspos`, `box-display`, `floats`, `floats-clear`, `linebox`, `margin-padding-clear`, `normal-flow` and `positioning` ([layout engines report](https://github.com/servo/servo/wiki/Servo-Layout-Engines-Report)). That list fits our steps 1 to 6 well.
- **Servo's parsers** use the same parser suites. html5ever has html5lib-tests as a Git submodule, and a copy of WPT's tree tests with a file that records the WPT commit ([html5ever](https://github.com/servo/html5ever/tree/492f52a02fd07c2321e59ccff90038e26b9c90bc/rcdom)). rust-cssparser has a copy of css-parsing-tests ([rust-cssparser](https://github.com/servo/rust-cssparser/tree/caa4d97c8bdc7b18974e8f389269d28bf1f74563/src/css-parsing-tests)).
- **Ladybird** copies single WPT tests into its repository once it passes them, using an import script, and can also run the whole suite from a separate checkout ([testing guide](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Documentation/Testing.md)). I counted about 3,850 imported reference test pages there, against 1,333 of its own layout tests, which compare a text dump of the layout tree and need no JavaScript. Its picture comparison is exact unless the test allows a difference ([code](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Tests/LibWeb/test-web/Fuzzy.cpp)).
- **Blitz** is the closest match: a Rust engine with its own small runner (which can now run scripts too). It stores one WPT commit in a file, and CI fetches exactly that commit and runs the `css` and `svg` folders in one job with a 15-minute limit ([commit file](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/wpt/WPT_COMMIT), [workflow](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/.github/workflows/wpt.yml)). It reads pages from disk instead of running WPT's server, and reads `.xht` files as XML. It is less strict than WPT: without a stated allowance it uses an image comparison with a threshold of 0.1 ([code](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/wpt/runner/src/test_runners/ref_test.rs#L190)).

## Copy in, or fetch at a pinned commit

**Copy in the parser tests.** They are small (tokenizer 1.6 MB, tree tests 0.5 MB, CSS 0.5 MB), change rarely and should run in every `cargo test` with no network. Keep each licence file and record the commit beside them.

**Fetch the WPT pages.** The step 7 set needs about 6,500 files (7 MB) and step 10 about 9,500 files (12 MB); all of `css/CSS2` is about 13,000 files (16 MB). That is too much to add to this repository's history for tests that change often. A fetch of one commit, limited to some folders, took 24 seconds on one Windows computer:

```sh
git clone --depth 1 --filter=blob:none --sparse \
  --revision 4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b \
  https://github.com/web-platform-tests/wpt target/wpt
git -C target/wpt sparse-checkout set css/CSS2 css/reference css/support css/css-text \
  css/selectors fonts html/syntax/parsing images
```

`--revision` needs a recent Git (this ran on 2.56). CI can cache the folder by commit. Change the commit only in its own pull request, so that a change in results has one cause.

Points for this repository:

- **Line endings.** `.gitattributes` has `* text=auto eol=lf`, which would change copied tests that contain carriage returns on purpose. WPT turns this off with `* -text`. Three of the tree test files contain carriage returns, so a copied folder needs `-text`.
- **The em dash test.** `tests/source_text.rs` walks the whole repository except `target`, `.git`, `work` and `node_modules`. Four `css/CSS2` files of a type it checks contain an em dash. Fetching into `target/` avoids that. None of the parser files of a checked type has one.
- **Safety.** The runner must treat fetched pages as untrusted and read only files inside the WPT folder. 39 of the 22,578 script-free tests need WPT's server; leave them out. None is in the suggested sets.
- **Expected results.** Keep one text file that lists the tests we expect to pass. CI fails when a listed test fails, and the list only grows. This is simpler than Servo's file per test, and enough for a small team.

## What I could not verify

- **Passing.** No engine ran these tests for this note. The counts say which features a test uses, not how exactly they must work. Expect fewer passes than runnable tests.
- **Counting errors.** The script reads CSS with simple rules, not a real CSS parser. It ignores unknown properties, as an engine should. It leaves out a test when it sees something unfamiliar, so counts should be a little low. Some needs stay hidden, such as exact line breaking or margin collapsing. I read nine randomly chosen step 7 tests and found no missing feature; a tenth had Hebrew text, and I then added a rule for right-to-left text.
- **Other licences.** I checked the licence of WPT as a whole and of Ahem, not of each font and image in WPT.
- **Caching and run time in our CI.** Not tried. The 24 seconds is one run on one computer.
- **Servo's early years.** I found what its second layout engine did (2020 onwards), not which tests its first one used at the start.

## How to repeat the count

1. Clone WPT at the commit above with `sparse-checkout set css fonts html quirks acid compat resources images`.
2. Download `MANIFEST-4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b.json.gz` from the release above (SHA-256 `1a00342153a9089b02b7cd461a685517468f96595a8ed0496cfe74cc6481ebe4`) and W3C's [list of CSS properties](https://www.w3.org/Style/CSS/all-properties.en.json) (it changes; 754 names on 2026-12-11).
3. Save the script below in a folder outside the clone and run it with `python -I`. It only reads files. It took about 30 seconds on Python 3.10.

Rules:

- A test is one entry of type `reftest` in the manifest, in `css`, `html`, `quirks`, `compat` or `acid`. Variants of one file count separately.
- A test needs JavaScript if the test, any of its reference pages, or a page that one of them embeds has a JavaScript `<script>`, an `on...` attribute or the `reftest-wait` class. Scripts inside HTML comments do not count.
- A test's features are the elements, properties, chosen values, units, functions, selectors and at-rules found in all those pages and their style sheets. A test is runnable when all of them are in the allowed groups.
- As a check, a plain text search for scripts over every page counted as script-free found 16 pages. In all 16 the script is inside an HTML comment.

Parser counts: tests in the `tests` or `xmlViolationTests` list of each `tokenizer/*.test` file; `#document` lines in the `.dat` files; input and result pairs in each css-parsing-tests file. Layout checks: `testharness` entries under `css` that mention `check-layout-th.js`, less those whose inline script has anything other than `checkLayout(...)` or `setup(...)`, or that load another script. Crash tests: manifest entries of type `crashtest` in the same folders, with the same JavaScript rule.

<details>
<summary>The script</summary>

```python
# usage: python -I count.py WPT_DIR MANIFEST.json.gz all-properties.en.json
# Reads files only; runs nothing from the checkout.
import collections, gzip, json, os, re, sys
from html.parser import HTMLParser
from urllib.parse import urljoin, urlsplit, unquote
WPT, MAN, PROPS = sys.argv[1:4]
known = {p["property"] for p in json.load(open(PROPS, encoding="utf-8"))} | {"src"}
ENUM = {"display", "position", "float", "clear", "overflow", "overflow-x", "overflow-y", "white-space",
        "box-sizing", "visibility", "direction", "unicode-bidi", "writing-mode", "text-align",
        "vertical-align", "list-style-type", "list-style", "border-collapse", "background-repeat",
        "background-attachment", "font-variant", "text-transform", "text-decoration", "width", "height"}
JS = {"", "text/javascript", "application/javascript", "module", "text/ecmascript", "application/ecmascript"}

def read(path):
    try:
        b = open(os.path.join(WPT, path), "rb").read()
    except OSError:
        return None
    if b[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return b.decode("utf-16", "replace")
    return b.decode("utf-8", "replace")

def local(base, href):
    """A path in the checkout, or None for another origin, data:, about: and templated addresses."""
    u = urlsplit(urljoin("http://wpt/" + base, href.strip()))
    return unquote(u.path.lstrip("/")) if u.netloc == "wpt" else None

def value(tok, name, v):
    s = re.sub(r"\"[^\"]*\"|'[^']*'", " ", v.lower())
    if name in ("font", "font-family") and "ahem" in v.lower(): tok.add("font:ahem")
    s = re.sub(r"url\([^)]*\)", " URL ", s)
    if name == "src":
        for f in re.findall(r"url\(\s*[\"']?([^\"')]+)", v): tok.add("note:ahem-loaded" if "ahem" in f.lower() else "font:web")
    if "URL" in s and name != "src": tok.add("fn:url")  # "src" names a font file
    if name.startswith("--"): return
    for f in re.findall(r"([a-z-][\w-]*)\(", s): tok.add("fn:" + f)
    for u in re.findall(r"(?<![\w#-])[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?([a-z]+|%)", s): tok.add("unit:" + u)
    if name in ENUM:
        for k in re.findall(r"(?<![\w#(.-])[a-z][a-z-]*(?![\w(-])", s):
            if k not in ("important", "initial", "inherit", "unset"): tok.add(name + ":" + k)
    for k in ("initial", "inherit", "unset", "revert"):
        if re.search(r"(?<![\w-])" + k + r"(?![\w-])", s): tok.add("kw:" + k)

def decls(tok, text):
    for d in re.split(r";(?![^(]*\))", text):
        name, c, v = d.partition(":")
        name = name.strip()
        if not c: continue
        if name.startswith("--"): tok.add("prop:--*"); value(tok, name, v); continue
        name = name.lower()
        if name in known or name.startswith("-webkit-"):
            tok.add("prop:" + name); value(tok, name, v)

def selector(tok, s):
    s = re.sub(r"\"[^\"]*\"|'[^']*'", "", s)
    for p in re.findall(r"::?([a-zA-Z-]+)", s): tok.add("pseudo:" + p.lower())
    if "[" in s: tok.add("sel:attr")
    if "~" in re.sub(r"\[[^\]]*\]", "", s) : tok.add("sel:~")
    if "+" in re.sub(r"\([^)]*\)", "", s): tok.add("sel:+")

def css(tok, text, base, seen):
    text = re.sub(r"/\*.*?(\*/|$)", " ", text, flags=re.S)
    text = text.replace("<![CDATA[", " ").replace("]]>", " ").replace("<!--", " ").replace("-->", " ")
    for h in re.findall(r"@import\s+(?:url\(\s*)?[\"']?([^\"')\s;]+)", text, flags=re.I): sheet(tok, base, h, seen)
    stack, buf, quote, i = [], "", "", 0
    def flush(b):
        b = b.strip()
        if not b: return
        if b.startswith("@"): tok.add("at:" + re.match(r"@([\w-]*)", b).group(1).lower())
        elif stack and stack[-1] != "group": decls(tok, b)
    for ch in text:
        if quote:
            buf += ch
            if ch == quote or ch == "\n": quote = ""
        elif ch in "\"'": quote = ch; buf += ch
        elif ch == "{":
            head = buf.strip()
            if stack and stack[-1] != "group" and ";" in head:
                pre, _, head = head.rpartition(";"); decls(tok, pre); head = head.strip()
            if head.startswith("@"):
                name = re.match(r"@([\w-]*)", head).group(1).lower(); tok.add("at:" + name)
                stack.append("group" if name in ("media", "supports", "layer", "container", "scope", "starting-style") else name)
            else:
                if stack and stack[-1] == "rule": tok.add("css:nesting")
                selector(tok, head); stack.append("rule")
            buf = ""
        elif ch == "}":
            flush(buf); buf = ""
            if stack: stack.pop()
        elif ch == ";" and (not stack or buf.strip().startswith("@")): flush(buf); buf = ""
        else: buf += ch
    flush(buf)

def sheet(tok, base, href, seen):
    p = local(base, href)
    if p is None or p in seen: return
    seen.add(p)
    if p.endswith((".py", ".asis")) or ".sub." in p or "pipe=" in href: tok.add("x:server")
    t = read(p)
    if t is None: tok.add("x:missing-css"); return
    css(tok, t, p, seen)

VOID = set("area base br col embed hr img input link meta param source track wbr".split())
class Page(HTMLParser):
    def __init__(self, path):
        super().__init__(convert_charrefs=True)
        self.path, self.tok, self.seen, self.sub, self.raw, self.text, self.skip = path, set(), set(), [], None, False, 0
        self.doctype = False; self.script = False
        ext = os.path.splitext(path)[1].lower()
        self.xml = ext in (".xht", ".xhtml", ".xml", ".svg")
    def handle_decl(self, d): self.doctype |= d.lower().startswith("doctype")
    def handle_startendtag(self, tag, attrs):
        if self.xml and tag.split(":")[-1] not in VOID: self.tok.add("xml:selfclose")
        self.handle_starttag(tag, attrs)
        if self.raw is not None and self.xml: self.raw = None
        if tag.split(":")[-1] in ("title",): self.skip = 0
        self.clear_cdata_mode()
    def handle_starttag(self, tag, attrs):
        if ":" in tag: self.tok.add("xml:prefix"); tag = tag.split(":")[-1]
        a = {k.lower(): (v or "") for k, v in attrs}
        if any(k.startswith("on") and len(k) > 3 for k in a): self.script = True; self.tok.add("js:handler")
        if tag == "script":
            if a.get("type", "").strip().lower() in JS: self.script = True; self.tok.add("js:script")
            return
        self.tok.add("el:" + tag)
        if "reftest-wait" in a.get("class", ""): self.script = True; self.tok.add("js:wait")
        if "style" in a: self.tok.add("attr:style"); decls(self.tok, re.sub(r"/\*.*?\*/", " ", a["style"], flags=re.S))
        if "dir" in a: self.tok.add("attr:dir")
        for k in ("width", "height", "align", "valign", "bgcolor", "border", "cellspacing", "cellpadding", "color", "size", "background"):
            if k in a and tag not in ("svg", "canvas", "rect", "image", "img"): self.tok.add("attr:" + k)
        if tag == "title": self.skip = 1
        if tag == "style": self.raw = ""
        if tag == "link" and "stylesheet" in a.get("rel", "").lower().split() and "href" in a: sheet(self.tok, self.path, a["href"], self.seen)
        src = a.get("src") if tag in ("iframe", "embed", "frame") else a.get("data") if tag == "object" else None
        if src:
            p = local(self.path, src)
            if p and p.lower().endswith((".html", ".htm", ".xht", ".xhtml", ".svg")): self.sub.append(p)
        if tag == "iframe" and "srcdoc" in a:
            if "<script" in a["srcdoc"].lower(): self.script = True; self.tok.add("js:script")
    def handle_endtag(self, tag):
        tag = tag.split(":")[-1]
        if tag == "title": self.skip = 0
        if tag == "style" and self.raw is not None:
            if self.xml and "<![CDATA[" in self.raw: self.tok.add("xml:cdata")
            css(self.tok, self.raw, self.path, self.seen); self.raw = None
    def handle_data(self, d):
        if self.raw is not None: self.raw += d
        elif d.strip() and not self.skip and self.lasttag not in ("script", "style"):
            self.text = True
            if re.search("[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]", d): self.tok.add("txt:rtl")
            if re.search("[\u0900-\u1dff\u2c00-\ud7ff\uf900-\ufb1c\U00010000-\U0003ffff]", d): self.tok.add("txt:script")
    def unknown_decl(self, d):
        if self.xml: self.tok.add("xml:cdata")
        if self.raw is not None: self.raw += d.partition("[")[2]

cache = {}
def page(path, depth=0):
    if path in cache: return cache[path]
    cache[path] = (frozenset(), False)
    t = read(path)
    if t is None: cache[path] = (frozenset(["x:missing-page"]), False); return cache[path]
    p = Page(path)
    try:
        p.feed(t); p.close()
    except Exception as e: p.tok.add("x:parse-error")
    if p.raw: css(p.tok, p.raw, path, p.seen)
    if p.xml:
        p.tok.add("xml")
        if path.endswith(".svg"): p.tok.add("svg-doc")
    elif not p.doctype: p.tok.add("quirks")
    if p.text: p.tok.add("text")
    if ".sub." in path or path.endswith(".py"): p.tok.add("x:server")
    if os.path.exists(os.path.join(WPT, path + ".headers")): p.tok.add("x:headers")
    tok, js = set(p.tok), p.script
    for s in p.sub:
        st, sj = page(s)
        tok |= st; js |= sj
    cache[path] = (frozenset(tok), js)
    return cache[path]

items = json.load(gzip.open(MAN))["items"]
def walk(o, pre):
    for k, v in o.items():
        if isinstance(v, dict): yield from walk(v, pre + "/" + k if pre else k)
        else: yield (pre + "/" + k if pre else k), v[1:]
tests = []
for path, variants in walk(items["reftest"], ""):
    if not path.startswith(("css/", "html/", "quirks/", "compat/", "acid/")): continue
    for v in variants:
        tok, js = page(path); tok = set(tok); todo, refs = [r[0] for r in v[1]], set()
        while todo:
            r = local(path, todo.pop())
            if r is None or r in refs: continue
            refs.add(r); rt, rj = page(r); tok |= rt; js |= rj
        tests.append(dict(path=path, js=js, tok=tok, refs=refs, ops={r[1] for r in v[1]}, fuzzy=v[-1].get("fuzzy")))

def P(s): return {"prop:" + x for x in s.split()}
def S(s): return set(s.split())
side = "top right bottom left".split()
G = {}
G["core"] = (S("prop:display at:page text quirks attr:style font:ahem at:font-face at:import at:charset kw:inherit kw:initial x:headers fn:rgb fn:rgba fn:format fn:local")
  | {"el:" + e for e in "html head body title meta link style base div p span strong em b i u s br h1 h2 h3 h4 h5 h6 a section article header footer main nav aside small code address hr pre font center big tt cite dfn var samp kbd abbr acronym sub sup del ins strike blockquote dl dt dd noscript figure figcaption wbr".split()}
  | {"unit:" + u for u in "px em % in cm mm pt pc ex rem q ch".split()}
  | P("width height min-width max-width min-height max-height margin padding border background background-color color font font-family font-size font-weight font-style line-height text-align src cursor page size orphans widows page-break-before page-break-after page-break-inside")
  | P(" ".join("margin-%s padding-%s border-%s border-%s-width border-%s-style border-%s-color" % ((x,) * 6) for x in side))
  | P("border-width border-style border-color")
  | S("display:block display:inline display:none width:auto height:auto text-align:left text-align:right text-align:center text-align:start text-align:end")
  | {"pseudo:" + x for x in "root first-child last-child link nth-child not first-of-type last-of-type nth-of-type only-child empty".split()} | S("sel:attr sel:+ sel:~"))
G["position"] = P("position top right bottom left z-index inset") | S("position:absolute position:relative position:static position:fixed")
G["float"] = P("float clear") | S("float:left float:right float:none clear:left clear:right clear:both clear:none")
G["xhtml"] = S("xml xml:selfclose xml:cdata xml:prefix")
G["images"] = S("el:img fn:url background-repeat:no-repeat background-repeat:repeat background-repeat:repeat-x background-repeat:repeat-y background-attachment:fixed background-attachment:scroll") | P("background-image background-repeat background-position background-attachment")
G["inline"] = P("vertical-align white-space text-indent letter-spacing word-spacing text-transform text-decoration visibility overflow box-sizing opacity") | S("display:inline-block display:flow-root overflow:hidden overflow:visible visibility:hidden visibility:visible visibility:collapse box-sizing:border-box box-sizing:content-box white-space:pre white-space:nowrap white-space:normal white-space:pre-wrap white-space:pre-line text-align:justify text-decoration:none text-decoration:underline text-decoration:overline text-decoration:line-through text-transform:uppercase text-transform:lowercase text-transform:capitalize text-transform:none") | {"vertical-align:" + x for x in "top bottom middle baseline sub super text-top text-bottom".split()}
G["scroll"] = S("overflow:auto overflow:scroll prop:overflow-x prop:overflow-y") | {"overflow-%s:%s" % (a, b) for a in "xy" for b in "hidden visible auto scroll clip".split()} | {"overflow:clip"}
G["generated"] = P("content quotes counter-reset counter-increment list-style list-style-type list-style-position list-style-image") | S("pseudo:before pseudo:after fn:counter fn:counters fn:attr display:list-item el:ul el:ol el:li el:q el:menu el:dir list-style:none list-style:square list-style:disc list-style:circle list-style:decimal list-style:inside list-style:outside list-style-type:none list-style-type:square list-style-type:disc list-style-type:circle list-style-type:decimal")
G["first-letter/line"] = S("pseudo:first-letter pseudo:first-line")
G["table"] = P("border-collapse border-spacing table-layout caption-side empty-cells") | {"display:" + x for x in "table inline-table table-cell table-row table-row-group table-header-group table-footer-group table-column table-column-group table-caption".split()} | {"el:" + x for x in "table tr td th tbody thead tfoot col colgroup caption".split()} | S("border-collapse:collapse border-collapse:separate attr:border attr:cellspacing attr:cellpadding attr:width attr:height attr:align attr:valign attr:bgcolor attr:color attr:size")
G["flex"] = P("flex flex-direction flex-wrap flex-flow flex-grow flex-shrink flex-basis order") | S("display:flex display:inline-flex")
G["align"] = P("align-items align-self align-content justify-content justify-items justify-self place-items place-content place-self gap row-gap column-gap grid-gap grid-row-gap grid-column-gap")
G["intrinsic"] = S("width:min-content width:max-content width:fit-content height:min-content height:max-content height:fit-content fn:fit-content prop:aspect-ratio")
G["grid"] = P("grid grid-area grid-row grid-column grid-row-start grid-row-end grid-column-start grid-column-end grid-template grid-template-rows grid-template-columns grid-template-areas grid-auto-flow grid-auto-rows grid-auto-columns") | S("display:grid display:inline-grid fn:repeat fn:minmax unit:fr")
G["bidi"] = P("direction unicode-bidi") | S("txt:rtl direction:rtl direction:ltr attr:dir el:bdo el:bdi unicode-bidi:embed unicode-bidi:bidi-override unicode-bidi:normal unicode-bidi:isolate unicode-bidi:plaintext unicode-bidi:isolate-override")
G["writing-mode"] = P("writing-mode text-orientation inline-size block-size margin-inline margin-block margin-inline-start margin-inline-end margin-block-start margin-block-end padding-inline padding-block padding-inline-start padding-inline-end padding-block-start padding-block-end") | {"writing-mode:" + x for x in "vertical-rl vertical-lr horizontal-tb sideways-rl sideways-lr".split()}
G["calc/var"] = S("fn:calc fn:var prop:--* fn:min fn:max fn:clamp")
G["scripts"] = S("txt:script")
G["webfont"] = S("font:web")
G["at-rules"] = S("at:media at:supports")
G["transform"] = P("transform transform-origin") | {"fn:" + x for x in "rotate translate translatex translatey scale scalex scaley skew skewx skewy matrix".split()} | {"unit:deg"}
G["backgrounds3"] = P("background-size background-clip background-origin border-radius box-shadow outline outline-offset outline-width outline-style outline-color") | S("fn:linear-gradient fn:radial-gradient")
G["multicol"] = P("columns column-count column-width column-fill column-rule column-span column-rule-width column-rule-style column-rule-color break-before break-after break-inside")
G["inline-svg"] = {"el:" + x for x in "svg rect g defs circle path line".split()} | S("svg-doc")

ORDER = ["core", "xhtml", "position", "float", "inline", "images", "generated", "table", "first-letter/line", "bidi", "flex", "align",
         "backgrounds3", "at-rules", "calc/var", "intrinsic", "grid", "writing-mode", "transform", "scroll", "multicol", "inline-svg", "webfont", "scripts"]
def need(t): return {x for x in t["tok"] if not x.startswith("note:")}
def run(groups): ok = set().union(*(G[g] for g in groups)); return [t for t in nojs if need(t) <= ok]
def area(t, n=2): return "/".join(t["path"].split("/")[:n])
def is2(t): return t["path"].startswith("css/CSS2/")
nojs = [t for t in tests if not t["js"]]
every, free = collections.Counter(map(area, tests)), collections.Counter(map(area, nojs))
if __name__ == "__main__":
    print("reference tests", len(tests), "without JavaScript", len(nojs))
    a, b = (collections.Counter(map(area, run(ORDER[:n]))) for n in (7, 10))
    for k, n in free.most_common(): print(k, every[k], n, a[k], b[k])
    for n in range(1, len(ORDER) + 1):
        r = run(ORDER[:n]); print("+" + ORDER[n - 1], len(r), "CSS2", sum(map(is2, r)), "html only", sum("xml" not in t["tok"] for t in r), "ahem", sum("font:ahem" in t["tok"] for t in r))
```

</details>
