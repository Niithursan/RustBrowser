# Layout tests

The picture and crash tests of
[web-platform-tests](https://github.com/web-platform-tests/wpt), run against the own
engine by the program in `engine/layout-tests/`. The tests themselves are not in this
repository: they are fetched into `target/wpt`, treated as untrusted data, and nothing
from them is run.

| File | What it is |
| --- | --- |
| `commit.txt` | The commit of web-platform-tests that is used |
| `must-pass.txt` | The must-pass list: the picture tests that must keep passing, sorted, one path on each line |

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

The report gives the share that passes, what crashed or hung, what was lost from the
must-pass list, what newly passes, and the failures by area. In CI it is also in the job
summary. `target/layout-tests/` then holds `results.tsv`, with each test's result and
what the engine ignored on its page, and `pictures/`, with the test, its reference and
the difference (red) of each failing test that was asked for or that is on the must-pass
list.

Pull requests run the second command. The full run is part of the nightly workflow
**Engine nightly** (`.github/workflows/engine-nightly.yml`, on `main`, Linux) and of the
release workflow (Windows and Linux). To get one for a pull request, start that workflow
by hand on its branch, in the Actions tab or with
`gh workflow run engine-nightly.yml --ref BRANCH`. Its report also says whether the share
reaches milestone 1's target of 75%, which nothing enforces.

What each milestone reached, beside Edge's result, is in `docs/engine-milestones.md`.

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
run none. A picture test counts only when milestone 1 supports every feature that it and
its references use: 4,526 do. The rules and the supported features are in
`engine/layout-tests/src/features.rs`; they are those of the research that first counted
them (`docs/research/engine-public-tests.md` on the branch
`research/engine-public-tests`), and give the same tests. The supported features are
never widened to reach a number.

web-platform-tests is under the 3-clause BSD licence (`LICENSE.md` in the fetched
folder), and Ahem is in the public domain.
