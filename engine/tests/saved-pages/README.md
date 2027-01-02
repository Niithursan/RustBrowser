# Saved pages

Real sites are tested from saved pages, never from the live web (decision record
`docs/adr/0013-real-sites-are-tested-from-private-saved-pages.md`). The pages belong to
their sites, so they are in the private repository `RustBrowser-saved-pages`. This folder
has only `pages.txt`: for each page a name, the views it is recorded in, the day it was
saved, a checksum and its address; `counting.txt`: which pages have to pass; `memory.txt`:
which have to meet their memory budget; `tasks.txt`: which reading tasks have to go well;
`answers.txt`: a checksum of what the system engine answers to those tasks on each page; and
`first-results.md`: how each did when it was first compared.

The program in `engine/saved-pages/` saves the pages and records beside each what the
system engine (WebView2) shows for it with scripts off. Saving and recording work on
Windows only; reading, checking and comparing work everywhere. Nothing in CI saves a page
or visits a site, and `live` refuses to run there. CI tests the program with pages of our own, and compares the own engine
with the recordings (below).

## Using it

```powershell
# Once: the pages, as a clone of the private repository.
git clone -c core.autocrlf=false https://github.com/Niithursan/RustBrowser-saved-pages target/saved-pages

# Compare every page with its checksum in the list.
cargo run --release -p own-engine-saved-pages -- check

# Open every page in the own engine and compare it with what was recorded.
cargo run --release -p own-engine-saved-pages --no-default-features -- judge

# Do the reading tasks on every page in the own engine and compare with the answers.
cargo run --release -p own-engine-saved-pages --no-default-features -- tasks

# Open every page in a page process and compare the memory it takes with its budget
# (Windows only; the first command builds the program that is started for each page).
cargo build --release -p rust-browser-page
cargo run --release -p own-engine-saved-pages --no-default-features -- memory --both-zooms

# Time every page in a page process and compare with the goals (Windows only, after the
# same build). Use the computer for nothing else meanwhile.
cargo run --release -p own-engine-saved-pages --no-default-features -- speed

# Save the pages that are in the list but not there yet, and record them.
cargo run --release -p own-engine-saved-pages -- save
cargo run --release -p own-engine-saved-pages -- by-hand

# Ask the system engine about the reading tasks (after saving or recording a page).
cargo run --release -p own-engine-saved-pages -- answers

# Open the pages on their sites and say which still look as they did (below).
cargo run --release -p own-engine-saved-pages -- live

# Record all pages again and compare: nothing may differ. Changes nothing.
cargo run --release -p own-engine-saved-pages -- compare

# Memory and times. Use the computer for nothing else meanwhile.
cargo run --release -p own-engine-saved-pages -- measure
```

Every command also takes names from the list. Windows open on the second screen, if there
is one, and stay in front. Afterwards commit the changed folders in `target/saved-pages`
and `pages.txt` and `answers.txt` here.

## Comparing the own engine

`judge` checks the checksums, opens each page from its files alone in every view it is
recorded in, and compares every word and picture with the recording. A page passes if it
does in every view. It fails if any of this is true (issue #190):

| What | In detail |
| --- | --- |
| More than 10% of the letters are out of place | A text is out of place if it moved sideways by more than 24 CSS pixels, if its width changed by more than a quarter and 40 pixels, or if only one engine shows it. The shift counts at its left edge, middle or right edge, whichever moved least, because other fonts make text wider. Texts that go on where the one before ends, as around a link, are judged as one, by the outline of all their lines; so is a text that had to begin the next line because it had no room. Up and down does not count, as in the research that chose the 10% |
| More than 5% of the letters are hard to see | Their contrast is under 3 and at least a third less than the system engine's, or than nothing known, or the picture behind them is not there |
| A word is missing | It has no place, is invisible or is covered. Also if it has empty boxes for letters that another shipped font has |
| A word is cut off | Its middle, or more than a quarter of it, by something around it, or because it is beside the page. The recordings say only whether a word's middle is cut, so a page that cuts part of a word on purpose fails too |
| Words overlap | Each other by more than a quarter of their height, and by 15% more than in the system engine; or a word's middle lies on an `<img>` and does not there |
| Texts are out of order | A text comes after the one before it in the HTML (right of it or below it) in one engine and not in the other |
| A content picture is missing | An `<img>` that the system engine shows, with sides over 2 pixels |
| A content picture is misplaced | More than 24 pixels sideways, more than 60 up or down from the text nearest to it, a side that is off by more than 8 pixels and a tenth, or more than a quarter of it cut off |

Backgrounds, drawings (`<svg>`) and the title are not compared. A picture of a kind that
the own engine does not have (SVG, WebP) only has to keep its place and size (issue #187).

Accepted exceptions, each counted in a column of its own, in words but for the last. A new
one needs the owner's agreement and a written reason:

- GOV.UK's footer may have its links in one column: what is in a `<footer>` there may stand
  at the left edge of its first column and below the text before it, but not be missing.
- Empty boxes may stand for letters that no shipped font has. A text with some may be wider
  or narrower by as much as those words are.
- Hebrew words that follow each other on a line may be in the wrong order.
- What the system engine hides in a closed `<details>` may show.
- A word that is cut off only by boxes a person can scroll to show it does not count (owner
  decision 2026-12-26). Our fonts are wider, so other words lie at such a box's edge than in
  the system engine, and all of them can be reached. A word cut by any other box still fails.
- A picture of a kind the own engine does not have may be missing or have another size if the
  page does not give both its width and height (owner decision 2026-12-26). Its size is only in
  the file, which a page process never gets for such kinds (issue #185). If it shows, it
  still has to be in its place and not be cut. The text around it is compared as ever.

`counting.txt` has a line for every page. `counts` means that it passed once: a change that
makes it fail is held up. `waits` means that it never passed yet; once it does, `judge` fails
until `judge --update-list` has let it count. A page that counts may only leave with a
written reason, as `left REASON`: `.github/scripts/counting_pages.py` compares the list
with the one a change started from. Whatever the list says, a page that is missing, has
another checksum, cannot be read or crashes the own engine is always a failure.

What `judge` prints is names, views and numbers, and errors are fixed texts, because CI's
logs are public. `judge --details NAME` also says which words and pictures count, **with
text of the page**. Use it only on your own computer, and paste nothing of it into an
issue, a commit or a test: a bug found here gets a small page of our own. The program
refuses it in CI.

CI does this and the reading tasks, and on Windows measures the memory too (both below), in both engine jobs of every pull request that touches the engine and on
`main`, every night, and before a release (`.github/actions/saved-pages/action.yml`). It
reads the private repository with the key `SAVED_PAGES_KEY`, keeps the pages out of caches
and artifacts, and deletes them afterwards. A pull request from a fork or from Dependabot has no key: it gets
a visible note instead, and the pages are checked on `main` after merging. A failure there
is fixed before the next change of the own engine is merged. When a page was replaced, a branch
from before that has another checksum than the private repository until `main` is merged
into it.

## Reading tasks

`tasks` does the reading tasks of issue #182 on the saved pages through the engine's own
input, with clicks and keys as a person would, at 1920x1080 and 100% zoom, and compares with what the system engine did
(issue #250). Each page has up to seven tasks:

| Task | What is done | It goes well if |
| --- | --- | --- |
| `links` | The address of every link with text that the system engine shows is compared. Up to 400 a page, spread evenly, are clicked, and so are those that lead on to another saved page | Each leads to the same address, nothing else is a link, and one leads to each page that the task goes on to. Links that hold only a picture are not looked at, as the recordings do not name them |
| `sections` | The page goes to the address of every link to a part of itself, from 600 pixels down, as the browser asks for it after such a click | The part is as far below the top of the window as in the system engine, within 12 pixels, less than a line. At the end of a page, where the part cannot reach the top, the page has to go as far down as it can and the part has to be in the window. `#top` leads to the top, and a part that is not there leaves the page where it is |
| `back` | A link further down is clicked. If the page has a link to a part of itself, that is followed and the page scrolled back; and the page is opened anew where it was left | The page is exactly where it was, and a click at the same place hits the same link |
| `find` | Up to four words or phrases from the page are searched | The number of matches is the same. The own engine counts to 1,000, and past that only says that there are more, as for the most frequent word of the two novels |
| `copy-paragraphs` | Up to six paragraphs are marked with a triple-click | The text is the same |
| `copy-page` | Ctrl+A | The text is the same |
| `zoom` | 110, 125, 150, 125, 110 and 100% | The word at the top stays there, within 12 pixels, and at the end the page is exactly where it began |

A page has no line for a task that it gives no occasion for: `sections` without links to a
part; `back` without a link between the first screen and the last (both lists of Hacker News,
`gutenberg-details`, `cnn-article`); `copy-paragraphs` without a paragraph of the length that
is looked for (the lists of Hacker News, `danluu-front`); `zoom` on a page less than 200
pixels higher than the window (the lists of Hacker News). A task that is in `tasks.txt` and
finds no occasion any more fails.

This is what the page process does. The tab's list of pages, which remembers where each was
left, the address field, the find bar and the clipboard are the browser's and are tested with
pages of our own (`src/own_place.rs`, `src/windows_validation/`). So `back` hands the page its
old position as the browser would, and copied text is compared as it leaves the engine.
Whether a page can be read is what `judge` says.

What each site's task in issue #182 is replayed with:

| Site | Replayed | Not replayed |
| --- | --- | --- |
| Wikipedia | From the front page to an article (`wikipedia-front`). In the long article (`wikipedia-web-browser`) every link of the contents list and every footnote, a link to another article (`wikipedia-linked`) and back. The article about Japan with all its links and parts | |
| Hacker News | From the front page to a story's comments and to the next page. The links between comments | Zoom and copying a paragraph on the two lists: they have no paragraphs and hardly scroll |
| LWN | From the front page to an open article (`lwn-linked`), its comments and those of `lwn-eevdf` | The link to `lwn-eevdf`: the saved front page is from another day and has none |
| Project Gutenberg | From the front page to a book's details and on to Frankenstein, every chapter of its contents list. Pride and Prejudice too, which is there for its memory | |
| GOV.UK | All links of the three pages. A link from one to a related page (`gov-uk-goods` to `gov-uk-vat`) | From `gov-uk-vat` to a related page: it links to none that is saved |
| Rust blog | From the list to a post, the parts of the post | |
| lite.cnn.com | From the list to an article and back to the list | |
| danluu.com | From the list to a post with a wide table, its footnote there and back | |
| Every site | Finding words, copying a paragraph and the page, 150% zoom and back | Pasting elsewhere (the browser's clipboard) |

**The answers** are in the folder `answers/` of the private repository, beside `pages/` and
not in it, one file a page, because they have text of the pages. So the checksums in
`pages.txt` stay as they are, and a version of this program that knows nothing of answers
passes over them. `answers.txt` has their checksums, and each says which copy of the page it
is for: answers of another copy, or none, are always a failure. WebView2 gave them with
scripts off and without a network. Copied text is what it would drag to another program,
read without touching the clipboard of whoever records. It is the text of its clipboard: for
the small pages in `engine/tests/copying.rs`, whose texts were read from Edge's clipboard,
it gave the same.

Copied text may differ from the system engine's in two agreed ways (issue #198): soft hyphens
are left out, and non-breaking spaces are ordinary ones. Beside that, what is in a closed
`<details>` is open in the own engine. Three columns of the report count what that explains:

- Links to a part inside one, and lines copied from one: both are compared with the system
  engine's answer after opening them all.
- Paragraphs in the heading of a `<details>`, which are not tried: a triple-click opens and
  closes it in the system engine.

Finding words has no exception. The system engine opens a closed `<details>` itself if it
finds something there. Its find bar also counts text that cannot be marked, which the script
that asks (`window.find()`) could pass over, so all text can be marked while it asks.

`tasks.txt` has a line for each task of each page, `PAGE/TASK`, with the words of
`counting.txt` and the same rules: one that went well once holds up a change that makes it
fail, and `tasks --update-list` lets one count that goes well for the first time. Three
`waits`: copying the whole page on GOV.UK, where a space is missing after a drawing that the
own engine gives no room (issue #338).

Each kind of task has failed on purpose: the tests in `engine/saved-pages/tests/replaying.rs`
do it with pages of our own, and `back` and the way back from 150% were seen to fail with
`tasks.rs` changed to return to another place.

As with `judge`, the report has names and numbers only, and `tasks --details NAME` says more,
**with text of the page**, on your own computer only.

## Memory budgets

`memory` opens each page in a real page process, locked down as in the browser, with a page
area of 1920x1080 and all its files at hand. It waits a second, scrolls a screen at a time to
the end with a tenth of a second at each, and compares the most memory that took with the
page's budget (decision record 0011, issue #188). There is no margin.

- **What counts:** the page process's own memory at its highest, which Windows keeps, however
  short that was; its shared memory at its highest, read every 10 ms by the check that also
  enforces the hard limit; and the browser's copy of the page's picture (7.9 MiB). The first
  two need not have been at the same time, so the figure is never too low for that.
- **The budget:** what the page adds to the system engine's first tab, `added` in the page's
  `measures.json`, at the same zoom. A page saved anew has to be measured there first
  (`measure`), or it has no budget and fails. The illustrated Pride and Prejudice keeps the
  114 MiB that issue #188 gave it from a smaller window, at both zooms.
- **Which pages have to meet it:** `memory.txt` has a line for every page at each zoom, with
  the words of `counting.txt` and the same rules: a page that met its budget once holds up a
  change that takes it over, one that `waits` is only reported when it is over, and
  `memory --both-zooms --update-list` lets a page count that meets it for the first time. A
  page that meets it for the first time at 150% only is reported, as pull requests do not
  measure that.
- **What always fails:** a page without a figure, whether it counts or not. That includes one
  that asks for a file which was neither saved nor left out on purpose, as it would take less
  memory without it.
- **When:** pull requests and `main` at 100% zoom; the nightly run and releases at 150% too.

Runs differ a little. Of three runs in a row on four processor cores at 100%, 20 of the 24
pages were within 0.5 MiB of each other, and four took about 4 MiB more in some runs. Two runs
at 150% differed in the same way. The computer matters more: the linked Wikipedia page took
60 MiB with all cores of the owner's PC and 70 with four, and Frankenstein between 70 and 74.
The page closest to its budget has 7 MiB to spare.
So that one odd run decides nothing, a page is measured twice more, and the middle figure
counts, unless the first one says what the list says and is at least 10 MiB away from the
budget. A page process that could not start, was too slow or was ended because the computer
ran low on memory gets one more try.

On 2026-12-27 every page met its budget at both zooms, all but one with about half of it or
less. The illustrated Pride and Prejudice took 101 MiB at 100% and 106 at 150% of its 114, 167
and 170 before #255. Its pictures' files alone are 24 MiB.

## Speed

`speed` opens each page in a real page process, locked down as in the browser, at 1920x1080
and scale 1 with all its files at hand, one page after the other. The table it prints has a
time and a goal for each of these, and what misses its goal in bold (issue #195). Nothing is
averaged across pages.

| Moment | Goal | Judged by |
| --- | --- | --- |
| First show, page complete | 100 ms, or the system engine's time on that page if longer | The middle of five openings, each in a new page process, after one that does not count |
| Scroll step | 7 ms | What 95 of 100 turns of the wheel stayed within, 100 CSS pixels each, from the top and back from the end |
| Resize step, zoom step | 16.7 ms, or the system engine's time on that page if longer | The same of 100 steps, from three screens down |
| Longest wait while loading | 100 ms | The longest in five more openings, in which the wheel turns again as soon as the last turn is answered |

- **From and to:** from handing the page over, or from the turn of the wheel or the new size,
  until the browser has its own copy of the new picture. The page process is started and
  locked down before that, which takes about 18 ms more when a page needs a new one.
- **A step ends with its last picture,** as the system engine's do: a page that is slow to
  make its styles for a new size shows with the old ones first. The program waits until the
  page process uses no processor cycles any more before it takes the next step.
- **The system engine's time** is the one in the page's `measures.json`. Nothing measures it
  here again.
- **`none`** means that there was nothing to time: the page fits into its window and has no
  scroll step, or it was complete before the wheel could turn. That misses no goal.
- **On your own computer** the command fails if a page misses a goal. Close other programs
  first: a build beside it makes first shows twice as long.
- **In pull requests** the job "Engine speed (reported only)" times the pages with the
  programs of `main` and then with those of the change, on the same machine, and shows both in
  its summary. It never fails, as GitHub's machines differ too much. If `main` cannot do this
  yet, or not every page could be timed there, it says so.
  `--save=FILE` and `--before=FILE` do the same by hand.

On 2026-12-28 (#255) all 24 pages met every goal on the owner's PC, 18 before. The closest is
the time until Pride and Prejudice is complete: 121 to 125 ms where the system engine takes
126.9, and 575 before. After #256 it takes 126.9 (median of 108 openings), so it misses the
goal in about half the runs. That comes from where the compiler puts the code, not from more
work: built as one unit, the engine takes the same time before and after. It shows after 36 ms. On one core it took 204, so its text and its cover
are now worked on by two (decision record 0007). On a computer with two processors for each
core, runs differ by more if both threads end up on the same one, which the page process asks
Windows to avoid.

On 2026-12-31 (#257) all 24 pages met every goal again. Pride and Prejudice was complete after
120 ms in both runs of that day, so another build of the same code can be on either side of the
goal. The figures are in `docs/engine-milestones.md`.

## How pages are saved

- WebView2 opens the page with scripts off, and shows it in every window width and at every
  zoom that anything is recorded or measured in, as it may need other pictures there. It
  has no network: the program answers all its requests, and fetches a file when it is asked
  for one that it does not have yet. A picture that comes in several sizes is asked for in
  each, because WebView2 may show another one from run to run. So a page is saved with
  exactly what the system engine needs for it.
- One request at a time, with at least 2 seconds between two to the same server, or as long
  as its `robots.txt` asks (30 seconds for Hacker News). What `robots.txt` does not allow
  programs is left out and named in the page's `page.json`. The system engine was told that
  such a file failed, so `judge` tells the own engine the same (owner decision 2026-12-27).
  It then shows a missing picture as broken also if its name says that it is of a kind we do
  not have, for which the browser leaves an empty space. A page of which something else did
  not arrive is not saved, nor is one that has moved: its new address belongs in the list.
- The program calls itself `GenericReader/1.0`. Only Wikimedia's servers, which ask programs
  for a contact, are also given the address of this repository.
- What was fetched for any page on the same day is not fetched again, so saving a page twice
  a day gives the same page.
- Files are written byte for byte as they came, still packed with gzip if they were. Of the
  headers only those that matter for showing a page are kept, and no cookies: some sites
  send each visitor's own network address back.
- The program never asks Project Gutenberg, lite.cnn.com or LWN for anything: the first is
  for people only, the `robots.txt` of the second allows programs nothing, and that of LWN
  closes the site to several AI crawlers, so the owner decided on 2027-01-01 that no agent
  fetches anything there. LWN's pages of 2026-12-26 were saved before that. `by-hand` opens
  a window with a list of their pages. A person opens each one, and WebView2 loads it as any
  browser does. The program then makes the page narrower and zooms it, and keeps what
  arrived, which WebView2 hands over unpacked. The list comes back when a page is kept.

## What lies in a page's folder

| File | What it is |
| --- | --- |
| `page.json` | The address, the day, and each file with its own address, status and headers |
| `files/` | The files |
| `system-engine/1920x1080-100.json` | The layout at 1920x1080, scale 1 and 100% zoom |
| `system-engine/960x1080-100.json` | The same in a window half as wide, for one page of each site |
| `system-engine/1920x1080-150.json` | The same at 150% zoom, for one page of each site |
| `system-engine/measures.json` | Memory and times |

`engine/saved-pages/src/recording.rs` says what each number means. In short:

- **Layout:** every word in the order of the page's HTML with its place in CSS pixels,
  whether a person can see it (or why not: invisible, cut off, covered, beside the page, or
  without a place, as in a closed `<details>`), its link and its size, and how well it
  stands out from the colours behind it, with a remark if a picture is there too. What only
  shows once someone scrolls inside a box counts as cut off. Every `<img>`, background and
  `<svg>` with its place, and an `<img>` with its own size or that it is missing.
- **Not in it:** text that the engine makes itself, such as list bullets and `content`; the
  text of fields and lists to choose from; pictures of `::before`, `::after`, lists, masks,
  `<object>` and `<video>`.
- **Memory:** what the page adds to the private memory of all of WebView2's processes, once
  it no longer changes, at 100% and at 150% zoom, in the middle of three runs, each with a
  new WebView2. Measured as in issue #181 but with a page area of 1920x1080. The most it
  added while it opened and was scrolled from start to end is beside it.
- **Times:** from handing over the page, or from the new size or zoom, until the picture
  that shows it was ready, read from WebView2's own trace. Opening is the middle of five
  runs with every file in memory. Each file still goes through this program, which may take
  a little longer than WebView2's own cache would. Resizing and zooming are 100 steps each,
  the same as the own engine's in `engine/tests/measure.rs`. A step ends with its last
  picture: zooming a page that has sharper pictures includes loading them.

Beside `pages/`, `answers/NAME.json` has what the system engine answers to the reading tasks
(`engine/saved-pages/src/answers.rs`).

The checksum is SHA-256 over one line for each file of the folder, sorted by name: the
file's SHA-256, two spaces, its name with `/`, and a line feed. It covers the recordings.

## Comparing with the live sites

`live` opens each page of the list once on its site and says how it differs from the saved
copy (issue #253). A person runs it about once a month, and again shortly before the final
judging (`validation/ENGINE_MILESTONE_2.md`), so that a redesign is known before then. It changes no saved page.

- **How it visits:** as pages are saved (above): WebView2 with scripts off, one request at a
  time, with the pauses and the rules of each site. A picture that was saved with the page
  is not asked for again, so one that changed at the same address is not noticed. The page
  is recorded only once all its files are there: with a font that comes late, WebView2 shows
  another one.
- **What a person opens:** the pages of Project Gutenberg, lite.cnn.com and LWN, which want no
  programs. The command lists them, and asks those sites for nothing. Open each one and look
  whether its reading tasks (issue #182) still work as before.
- **What is compared:** the live page and the saved copy, both as this computer's WebView2
  shows them now, in every view that is recorded. The view that changed most decides.

| It says | When |
| --- | --- |
| The same | Every word, link and content picture is as it was, and so is the layout |
| New contents only | Something of that is another, but it looks as before. New stories, comments and edits are no reason to do anything |
| Changed layout | More than 10% of the letters that both copies have moved sideways by more than 24 pixels, got another size, or are in a column more than a quarter and 40 pixels wider or narrower. Or more than 40% of the saved copy's letters stood where the live page has nothing of their kind: the same element, with letters of the same size, within 8 pixels of the same left edge. Or more than 25% of the content pictures that both have moved or got another size |
| Gone | Its server answers 404 or 410, or leads to another address, which is named |
| Not compared | The site answered something else, refuses programs, or a file did not arrive. The command then fails. Try that page again later, by its name |

Only text that begins a line or a column counts, as the place of any other goes by the
words before it. Text that both copies have counts only if it is at least 10% of the saved
one. Text that only one of them shows counts as moved, and a column has to be about as wide
as before to be in its place. Text that moved down counts only if the contents are the same,
because new contents move everything below them. The 40% and the 25% come from the saved
pages themselves: two pages of one site with the same layout and other contents came to 26%
of places gone and 23% of pictures moved at most, and two with another layout to 82% of
places gone at least.

So the verdict is a hint, and a person decides. The numbers behind it are in the report:
look at a page also if a few percent of its text moved, as a menu or a column at the side
has little text. Colours, drawings, backgrounds and text that a style sheet makes are not
compared, and a picture that is not displayed at all counts as other contents.

What it saw is kept in `target/live-pages` until the next visit, and `live --kept` compares
that once more without asking the sites. Of a page that was gone or not compared nothing is
kept, and `--kept` says so. The folder has text of the pages, so never publish it. The
report has only names, addresses and numbers, and may be written on an issue.

## Replacing a page

Only on purpose (issue #190): a redesign that affects a reading task, or a page that is
gone. New stories are no reason. For a page that is gone, a similar one of the same site
takes its place without asking; only the owner drops a site or takes another.

It is a change of its own with the reason in it, never together with a change of the
engine:

1. If the page has another address now, write that into `pages.txt`.
2. Save and record it with `save NAME`, or `by-hand NAME` for Project Gutenberg,
   lite.cnn.com and LWN. That removes the old copy with its recordings, budget and times. If the
   page is the first of a pair in `tasks::WAYS`, such as `hacker-news-front`, save the page
   that its link leads to in the same change, because a new front page has other links.
3. Measure it with `measure NAME`, with nothing else running, and ask for its answers with
   `answers NAME`.
4. Run `check`, `judge`, `tasks`, `memory --both-zooms` and `speed` for it. If `tasks` finds
   a task that the list does not have, `tasks --update-list` adds it.
5. If it fails any of the first ones, write `left REASON` in its line in `counting.txt`,
   `tasks.txt` or `memory.txt`, and open an issue. It has to pass again before the final
   judging. Then set its line back to `counts` by hand, as `--update-list` leaves a line
   with `left` alone.
6. Commit the page's folder and its file in `answers/` to the private repository, with the
   reason. Its history keeps the old copy.
7. Commit the lists here, with the same reason, open a pull request, and push both
   together: until this one is merged, other branches have the old checksum and fail.
