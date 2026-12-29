# Layout tests

The picture tests, crash tests, and size and position checks of
[web-platform-tests](https://github.com/web-platform-tests/wpt), run against the own
engine by the program in `engine/layout-tests/`. The tests themselves are not in this
repository: they are fetched into `target/wpt`, treated as untrusted data, and nothing
from them is run.

| File | What it is |
| --- | --- |
| `commit.txt` | The commit of web-platform-tests that is used |
| `must-pass.txt` | The must-pass list: the picture tests and checks that must keep passing, sorted, one path on each line |

## Running them

```sh
# Once, and after commit.txt changed: fetch the tests (about a minute, 300 MB).
cargo run --release -p own-engine-layout-tests -- --fetch

# Everything a pull request checks: a few seconds once it is built.
cargo run --release -p own-engine-layout-tests

# One area or one test, with the pictures of those that fail.
cargo run --release -p own-engine-layout-tests -- --pictures css/CSS2/floats

# Also draw every other page that runs no script, for crashes and hangs.
cargo run --release -p own-engine-layout-tests -- --full
```

Run the release build: the time limit is meant for it. `--help` lists every option.

The report gives the share of milestone 2's picture tests that passes, milestone 1's
share beside it, the tests that also need columns and the size and position checks apart from both, what crashed or hung, what was lost from the
must-pass list, what newly passes, and the failures by area. In CI it is also in the job
summary. `target/layout-tests/` then holds `results.tsv`, with each test's result,
what the engine ignored on its page and which share it counts in, and `pictures/`, with the test, its reference and
the difference (red) of each failing test that was asked for or that is on the must-pass
list.

Pull requests run the second command. The full run is part of the nightly workflow
**Engine nightly** (`.github/workflows/engine-nightly.yml`, on `main`, Linux) and of the
release workflow (Windows and Linux). To get one for a pull request, start that workflow
by hand on its branch, in the Actions tab or with
`gh workflow run engine-nightly.yml --ref BRANCH`. Its report also says whether the shares
reach milestone 1's target of 75% and milestone 2's of 80%, which nothing enforces.

What each milestone reached, beside Edge's result, is in `docs/engine-milestones.md`.
Milestone 2 started, before any of its features was built, at 5,103 of 7,695 picture
tests (66.3%) and 29 of 578 size and position checks (5.0%), the same tests on Windows and
Linux.

The program fails when a test on the must-pass list does not pass, or when any page
crashes or hangs the engine. A test that passes without being listed, or fails without
being listed, is only reported.

## The must-pass list

After a change that makes more tests pass, add them in the same pull request:

```sh
cargo run --release -p own-engine-layout-tests -- --update-list
```

This only adds. Take a test off the list by hand, and write the reason in the pull
request. To move to a newer commit, change `commit.txt` in a pull request of its own,
fetch, and bring the list up to date with it.

## How a test is judged

- A test page names its reference pages with `<link rel="match">` or `rel="mismatch"`.
  The engine draws all of them at 800x600 and scale 1. One of the matching references
  has to be identical, pixel for pixel, and each of the others has to differ. A test can
  allow a difference with `<meta name="fuzzy">`.
- A picture on which nothing was drawn fails, or an engine that draws nothing would pass
  most tests.
- A crash test only has to be drawn.
- A size and position check states what it expects in attributes such as
  `data-expected-width` and `data-offset-x`. In a browser the script
  `resources/check-layout-th.js` compares them with the page. Here no script runs: the
  program reads the selectors from the page's `checkLayout("...")` calls, the engine
  measures what they select (`engine/src/measure.rs`), and the program compares
  (`engine/layout-tests/src/checks.rs`) by the script's rule, less than a pixel apart.
  Every value on the page has to be right. A page on which nothing was checked fails.
- The engine cannot say scrolled sizes (`data-expected-scroll-...`), paddings, margins
  and `display` yet. A check that asks for one fails as "not measured": 9 of the 578 do.
- Pages are drawn without the page area's scrollbars, whatever their `overflow` says: the
  bars are the browser's and take room, on a test and its reference alike. Boxes that scroll
  on their own scroll there too, with bars that have no width.
- 10 seconds for a test and its references together count as a hang (`LIMIT` in
  `engine/layout-tests/src/main.rs`; change it only with a written reason). Tests run in
  processes of their own, so a crash or a hang costs only that test.
- The engine reads only HTML, so the program reads XHTML with an XML library and hands
  over the tree. It also hands over the Ahem test font from the checkout, under the name
  that the tests use for it. Both need the engine's `layout-tests` feature, which
  nothing else turns on.
- References that name references of their own are tests themselves, and are not
  followed further.

## Which tests count

At the pinned commit, the folders `css`, `html`, `quirks`, `compat` and `acid` hold
28,413 picture tests, of which 22,578 run no script, and 1,505 crash tests, of which 654
run none. A picture test counts only when a milestone supports every feature that it and
its references use: 4,526 do for milestone 1, and 7,695 for milestone 2, those 4,526
included. The rules and the supported features are in
`engine/layout-tests/src/features.rs`. The rules and milestone 1's features are those of
the research that first counted them (`docs/research/engine-public-tests.md` on the
branch `research/engine-public-tests`), and give the same tests. Milestone 2's features
are those chosen in #187. The supported features are never widened to reach a number.

#187 estimated 7,666 tests from an unpublished list. A list that gives exactly that
number, and #187's three other totals with columns, right-to-left text and web fonts
added, is the research's own groups with viewport units, `overflow-wrap`, `word-break`
and `border-radius`. The list here differs from it in four ways:

| Change | Tests | Total |
| --- | ---: | ---: |
| The estimate | | 7,666 |
| `overflow: clip` is left out: only `auto` and `scroll` were chosen | -15 | 7,651 |
| The four corners of `border-radius`, such as `border-top-left-radius` | +34 | 7,685 |
| Logical borders, and logical smallest and largest sizes | +8 | 7,693 |
| `<nobr>` and the `background` attribute, from the ticket for old attributes (#240) | +2 | 7,695 |

**Columns** (#330) came later than #187's choice, so their tests do not count toward the 80%
either. 949 more tests need only `columns` and the properties beside it (`COLUMNS` in
`features.rs`) on top of milestone 2's features; #187 estimated 950. The report has a line of
their own for them, and those that pass are on the must-pass list. At first 317 passed
(33.4%). Most of the others divide what the own engine keeps whole, such as flex containers,
tables, grids and floats, or use `column-span`
(`engine/tests/edge-columns/README.md` says what was decided).

`position: sticky`, form controls, `<details>` and `fit-content()` do not count, because
only a part of each was chosen and names alone do not tell that part apart.

Twelve tests of text encodings fail because of what the runner does not hand over, not
because of the engine (`css/CSS2/syntax`). It reads no `.headers` files, with which the
server names the encoding of a style sheet (`at-charset-002` to `-006` and
`character-encoding-032` to `-037`), and gives no encoding for a page it reads as XML
(`at-charset-012`). `engine/tests/encodings.rs` tests both rules.

Some tests pass only because the engine ignores the same feature in the test and in its
reference. They count and join the must-pass list like any other; a feature that is
only half built can then make one fail, which has to be fixed or written down.

**Size and position checks:** 1,247 pages in these folders use `check-layout-th.js`. In
677 the only scripts are the test harness and plain calls of the checker, 673 of them in
`css`, as the research counted. The 578 for alignment (97), flexbox (188), grid (189),
sizing (65) and tables (39) are judged, by their folders `css/css-align`,
`css/css-flexbox`, `css/css-grid`, `css/css-sizing` and `css/css-tables`; the other 99 are
only drawn, in a full run. 105 of the 578 need only milestone 2's features, which the
report says too. Pages that first wait for `document.fonts.ready` are not counted, like
in the research: that is a script of their own.

web-platform-tests is under the 3-clause BSD licence (`LICENSE.md` in the fetched
folder), and Ahem is in the public domain.
