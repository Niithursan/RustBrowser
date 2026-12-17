# Own engine milestones

What each milestone of the own engine reached, measured once when it ended, so
that progress toward Edge can be followed (user story 69 of #115). Each
milestone adds a section; earlier sections are not changed.

## Milestone 1 (#115)

Measured on 2026-12-17 on `feat/engine-137-layout-share` (for the integration
branch `feat/engine-milestone-1`), at commit `8fd89ac`.

### Public layout tests

The 4,526 picture tests of web-platform-tests that milestone 1 counts, at the
pinned commit in `engine/tests/wpt-layout/commit.txt`, as the runner in
`engine/layout-tests/` judges them (see `engine/tests/wpt-layout/README.md`).
The nightly workflow (`.github/workflows/engine-nightly.yml`) cannot be started
by hand until it is on `main`, so this is the runner's `--full` mode run by hand
on the owner's PC (Windows 11) and in the Linux container (Ubuntu 24.04).

| | Own engine | Edge |
| --- | ---: | ---: |
| Picture tests passed | 4,094 of 4,526 (90.5%) | 4,343 of 4,526 (96.0%) |
| Passed by both | 4,029 | 4,029 |
| Pages that crashed or hung (23,232 drawn: the picture tests, 654 crash tests and 18,052 other script-free pages) | 0 | not measured |

- The two systems give the same result for every test. A full run takes about
  13 s on Windows and 23 s in the Linux container, once built.
- Milestone 1's target was 75%. The first full run (#135) passed 4,082
  (90.2%); #137 added 12 (see below).
- **How Edge's figure was measured:** not by our runner. It is Edge's own
  result on [wpt.fyi](https://wpt.fyi) for the same 4,526 test paths, from the
  run of 2026-12-11 (Edge 159.0.4402.55 stable on Windows 11 26100, WPT
  `9145fa2dc4`, the wpt.fyi run closest to our pinned `4cbaf9ecb5` of the same
  day; its summary file `summary_v2.json.gz` reports each reference test as
  passed or failed). That run uses web-platform-tests' own runner, a real web
  server and Edge's own fonts and comparison (which allows the differences a
  test declares, as ours does). The run of 2026-12-12 gives the same figure.
  The research note on the branch `research/engine-public-tests` gives no
  browser's result.
- 65 tests pass in our engine and fail in Edge, mostly old CSS 2 tests whose
  expectations later standards changed.

### Test pages: time and memory

`cargo test --release -p own-engine --test measure -- --nocapture` at 1920 x
1080, scale 1, each page in a process of its own. Scroll and resize
steps are the 95th percentile of 100 steps. Peak memory is the process's `VmHWM` on Linux;
on Windows it is the page process's private and shared memory after its first
picture at 1200 x 820, from
`cargo test --release -p rust-browser-page --test page_process every_test_page_stays_within_its_memory_limit -- --nocapture`
(under LPAC). Limits (enforced): on Linux 48 MiB a page and 96 MiB for Long; on
Windows 22 MiB a page and 64 MiB for Long, half as much again as measured; the speed goals
of #115 are 7 ms for a scroll step and 16.7 ms for a resize step.

| Page | Windows: open / first picture (ms) | Scroll 95% | Resize 95% | Page process memory (MiB) | Linux: open / first picture (ms) | Scroll 95% | Resize 95% | Peak memory (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Article | 3.1 / 3.1 | 0.9 | 1.1 | 14 | 2.1 / 2.8 | 0.7 | 0.8 | 26.2 |
| Boxes | 2.0 / 1.8 | 0.8 | 1.0 | 13 | 1.9 / 1.4 | 0.6 | 0.9 | 26.1 |
| Broken | 5.3 / 2.9 | 1.0 | 1.3 | 13 | 2.4 / 3.3 | 0.8 | 1.1 | 26.3 |
| Lists | 3.7 / 2.5 | 0.8 | 1.2 | 13 | 2.4 / 3.3 | 0.7 | 0.9 | 26.3 |
| Long | 60.4 / 19.8 | 2.4 | 9.3 | 42 | 53.2 / 27.0 | 2.0 | 6.9 | 51.7 |
| Magazine | 2.5 / 3.7 | 1.1 | 1.4 | 14 | 2.1 / 2.9 | 1.0 | 1.2 | 26.2 |
| Pictures | 3.2 / 4.2 | 1.4 | 1.9 | 14 | 2.6 / 3.5 | 1.3 | 1.5 | 26.5 |
| Rules | 4.0 / 1.6 | 0.5 | 1.1 | 13 | 2.1 / 1.6 | 0.4 | 0.8 | 26.0 |
| Start | 2.3 / 2.3 | 0.7 | 0.8 | 13 | 1.3 / 1.6 | 0.5 | 0.8 | 25.8 |

Every page is within its memory limit and the speed goals on both systems.

### What still fails, by cause

432 tests fail. Each is counted once, under the first cause that applies.

| Cause | Tests | In milestone 1? |
| --- | ---: | --- |
| The test or its reference shows an SVG picture (the engine reads PNG only) | 47 | No |
| Style sheets or pages in encodings other than UTF-8, or HTTP headers (`@charset`, `charset` attributes, `.headers` files) | 51 | No: the engine reads UTF-8 only |
| A feature that the counting rules do not see, which the engine lists as ignored (such as `:nth-child(... of S)`, namespace prefixes, `min-content`, `revert-layer`, `text-fit`, several background pictures, `background-size`, `content: url()`) | 73 | No |
| Letter shapes are not fitted to whole pixels: Ahem's square edges at fractional heights are grey where Edge's are solid | 60 | Text is, hinting is not (see below) |
| Edge fails them too (mostly web fonts named `CSSTest`, the CSS Lists 3 numbering of reversed lists with `value`, and old CSS 2 expectations) | 100 | Mixed |
| Other differences from Edge | 101 | Mixed: see below |

The 101 other differences, by area:

- Quirks mode layout (the body fills the html element, line heights in quirks
  mode, percentage heights): 12. Quirks mode is recorded but layout follows the
  standard mode.
- Language-dependent text: quote marks by language (5) and `text-transform`
  rules by language (6): 11.
- White space kept by `pre-wrap` with tabs, a float, or at a wrap: 8.
- Pictures: sizes with percentages and aspect ratios (5), colour profiles (4),
  EXIF orientation (2), and others (3): 14.
- Line breaking before and after inline blocks and pictures: 6.
- Floats and clearance in rare margin cases: 6.
- Fonts: web fonts other than Ahem, metric overrides, emoji and `system-ui`: 9.
- Right-to-left text and bidirectional controls: 3.
- HTML list items whose list is not their parent: 3.
- A reference that is blank, which the runner always fails (user story 63): 3.
- Single cases (such as `vertical-align: sub` and `super`, counters past the
  largest number, type selectors that ignore case in XHTML, `hidden=until-found`,
  kerning across elements, root opacity): 26.

### Letter shapes fitted to whole pixels

An experiment, not part of the engine: drawing every letter through skrifa's
light automatic hinting (vertical only, as FreeType's light hinting that
Chromium uses on Linux) made 60 more tests pass (4,151 of 4,526, 91.7%,
measured before the `pre-wrap` fix of #137) and failed none on the must-pass
list, but changed the stored pictures of the test pages (all ten at scale 1
that the run reported differed, by their text). It would have needed
a hinting instance kept for each font and size, and new pictures approved beside
Edge. The owner decided on 2026-12-17 not to fit letter edges to whole pixels, so
the engine keeps drawing letters unhinted.
