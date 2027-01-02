# What the script tasks need, and what scripts do to the earlier tasks

Research for ticket #399 of map #358, done on 2027-01-01 and 2027-01-02 with
Edge 159 (headless) on Windows 11, signed out. It goes on from #362, with the same
89 groups of page features and the same way of taking them away.

Facts are marked **M** (measured here), **S** (read in the source named) or **E**
(estimated or judged). "Needed" means that the task failed, or the screen showed
other words, without it. It is one set that is enough, not the only one.

## Short answer

- **All eight script tasks work in the system engine as written**, with the mouse, with the keyboard alone, at 150% and after a reload (**M**). One end stays open: GOV.UK's results page is closed to programs, so "reach the results" is shown only as far as the right request.
- **"28 groups" was right for the one task a site that #362 measured, and is too low for the whole tasks.** The whole tasks need **36** groups by #362's own rule. To get through the steps alone, without comparing the words on the screen, **33** are enough (**M**).
- **The eight new ones are:** canvas 2D, `MutationObserver`, `ResizeObserver`, `IntersectionObserver`, `Intl`, scrolling by scripts, `document.cookie` and session storage. The first six are all needed for one step: opening a package on crates.io. Its page draws a chart of downloads, and **without a canvas the whole page turns into "Internal Error"**.
- **New syntax also comes only from that page:** BigInt literals, tagged templates, named groups and the flag `y` in regular expressions, and `new.target`. Without the files that hold them the package does not open (**M**; for `new.target` see the table).
- **The earlier lists add one group: SVG elements made by scripts** (`createElementNS`), for Wikipedia's search field. They add no syntax.
- **With those 34 groups and nothing else, every earlier task that could be measured succeeds with scripts on** (**M**).
- **Half an engine is worse than none on two sites.** GOV.UK and Wikipedia hide things early and open them later by script. If a script stops in between, they stay hidden: GOV.UK's news filters, and Wikipedia's contents at 150%. Wikipedia's search field is lost at any size if `createElementNS` is missing. If no script runs at all, both fall back to the page without scripts and everything works.
- **Open:** everything on LWN and SourceHut, everything behind a sign-in, DuckDuckGo's results and Debian's search (both stop programs with a check), and Wikipedia's search results and suggestions.

## How it was done

1. Each host's `robots.txt` was read first and followed. Each task was then done live once, slowly, and every answer recorded. Everything after that ran from the recordings with the network cut.
2. Every chain of steps was replayed in full and its pictures looked at before anything was taken away.
3. **Script tasks:** groups were removed before the page's scripts ran, first all that were never used, then one after the other, as in #362. Each group that seemed needed was then removed once more alone (**M**: all failed again but `fetch` in the Rust Book), and each task was run with only its needed groups, in all three ways.
4. **Two rules.** #362's rule (*same words*): every step ends, and at least 90% of the words on the screen are those of the full page. The weaker rule (*steps only*): every step ends and its result is still there once the page has settled.
5. **Earlier tasks** work without scripts, so "it still works" says little. Each was done with all scripts, with none, and then with something failing: every script refused by the parser, only the files, only the scripts in the page, each file alone, all 89 groups missing, each used group missing, and only the groups of the script list present. The groups that a page was not seen to use were taken away together. Each try was compared with both the full page and the one without scripts.

The programs are in [`script-task-needs/`](script-task-needs/), the results in
[`results.json`](script-task-needs/results.json). The recordings hold pages of
other people and are not in the repository.

## Part 1: the script tasks

### What each needs

All **M**. "New" means on top of #362's one task for that site.

| Site | Task as written | Groups, same words | Groups, steps only | New against #362 |
| --- | --- | ---: | ---: | --- |
| Hacker News | works | 2 | 2 | none |
| crontab.guru | works | 2 | 2 | none |
| GOV.UK | works up to the request for the results | 7 | 6 | `document.cookie`, only after the reload: without it the cookie banner that was answered comes back |
| The Rust Book | works | 11 | 5 | session storage, scrolling by scripts, `cloneNode`, `querySelector`, `fetch`, all at "open a result" |
| Go Playground | works | 11 | 5 | none |
| Wikipedia | works | 15 | 10 | `IntersectionObserver`, `matchMedia`, `getComputedStyle`, `dataset`, `closest`, all at "sort the other way" and only for the words |
| crates.io | works | 28 | 27 | canvas 2D, `MutationObserver`, `ResizeObserver`, `IntersectionObserver`, `Intl`, scrolling by scripts, `requestAnimationFrame`, `getComputedStyle`, sizes of boxes, all at "open a package"; `classList` only for the words |
| Python docs | works | 8 | 7 | none |

Notes to the table:

- **The Rust Book.** Session storage and scrolling keep the list of chapters where it was. Without them the result still opens, but the list stands elsewhere, so other words show (**M**). `fetch` was needed only together with other missing groups; alone it was not missed. Five groups for the steps alone include `querySelector`, which only the keyboard way asked for.
- **Wikipedia.** The five new groups are for the menu "Appearance" beside the article (text size, width, colour). Without them it is not there, and 88% of the words are the same, just under the limit of 90%. The table was sorted the right way in each case (**M**). So they are an extra.
- **crates.io.** A snow effect runs there from 1 December to 10 January, by the computer's clock. The same groups are needed without it (**M**).
- **The wrong one on crontab.guru.** The page says so by colour only: the field turns red and the name of the part that is wrong is marked. There is no sentence (**M**). Whoever judges the task has to know that, and the colours have to show.

### The other ways: keyboard, 150%, reload

- **Keyboard alone** works on all eight (**M**). It needs no further group by #362's rule. By the weaker rule the Rust Book needs `querySelector`. What it does need is ordinary behaviour of the browser: moving from link to link and field to field with Tab, Enter on a link or button, arrow keys reaching the page's scripts as `keydown` before the field uses them, and `focus()` called by scripts (GOV.UK, the Rust Book, Go Playground, crates.io).
- **150%** works on all eight and needs nothing more, but for one button on Wikipedia (**M**).
- **Reload** works on all eight (**M**). crontab.guru, the Python docs and crates.io find their place again from the address, which the first changes at every letter. The Go Playground and the Wikipedia table start afresh, as they do in Edge.

- **150% on Wikipedia,** in numbers: the table was sorted in 10 of 10 replays. By #362's rule the needed groups do not quite suffice there: the same words are 87%, because the floating button for the contents is missing. With `CustomEvent` as well, all words are the same (**M**). That button is an extra, so `CustomEvent` is not in the totals; whoever wants it counts 37 by #362's rule.

### How "go back" works

| Site | What going back is (**M**) |
| --- | --- |
| crates.io | `popstate` in the same document. The page is never loaded again; the script fetches the results again and draws them |
| Python docs, Hacker News, GOV.UK pages, Wikipedia | an ordinary way back. Edge takes the page from its back/forward cache, as it was. With that cache off, the page loads again and the task still succeeds: the Python docs search once more from `?q=` in the address |
| danluu.com footnotes, Wikipedia's contents | moves inside the page |

So a back/forward cache is a matter of speed here, not of whether the task works.

### Time and layouts

Script time in ms for the whole chain of steps, reload included: the smallest of
three runs, as in #362. "Forced" counts layouts that began while a script was
running (**M**).

| Site | Script | Without V8's compiler | Layout and styles | Layouts | of them forced | Script memory, MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Hacker News | 4 | 3 | 119 | 17 | 0 | 2 |
| crontab.guru | 57 | 67 | 78 | 146 | 49 | 2 |
| GOV.UK | 27 | 28 | 43 | 43 | 4 | 2 |
| The Rust Book | 386 | 1195 | 122 | 116 | 24 | 28 |
| Go Playground | 32 | 34 | 63 | 299 | 95 | 3 |
| Wikipedia | 391 | 414 | 370 | 100 | 3 | 11 |
| crates.io | 177 | 291 | 190 | 386 | 28 | 18 |
| Python docs | 163 | 147 | 303 | 1402 | 0 | 20 |

- The whole tasks change nothing in #362's finding: only the Rust Book's search index gains much from a compiler. crates.io gains some.
- **The Python docs' many layouts are not forced by scripts.** The search adds its results one by one and waits 5 ms after each (**S**: `searchtools.js`), and each pause lets the page be laid out (**E**). #362 took them for forced ones. An engine that does not lay out for every pause would save nearly all of them (**E**).
- The chain of the Python docs searches three times (search, back, reload).

### Language

Every script file of the eight was read with a parser. All of #362's list is
there. New against it (**M**):

| Syntax | Where | If the file is refused |
| --- | --- | --- |
| BigInt literal | crates.io, `BACZU_x2.js` | the package does not open |
| tagged template | crates.io, three files | the package does not open |
| named groups, flag `y` in regular expressions | crates.io, `B_YY5Xmj.js` | the package does not open |
| `new.target` | crates.io, `Dg7hdfWv.js`, the chart | the package opens without its chart |

All four files load only for a package's page. That the chart's file may be
missing but the canvas may not is no contradiction: a file that fails to load is
caught, a canvas that gives nothing is not. Named groups belong to the same
standard, ES2018, as look-behind and `\p{}`, which #362 already had.

- **`new Function`:** Wikipedia (its start check and its loader), and it is named in GOV.UK's scripts and the Python docs'. Only Wikipedia needs it. Its start check builds an async generator with it, so a parser without async generators gets the page without scripts there (**S**: the start file).
- **Not in any script of these tasks:** `document.write`, `with`, WebAssembly.

### Other things asked about

All **M** unless marked.

| Question | Answer |
| --- | --- |
| `document.cookie` | read by crontab.guru, GOV.UK, the Go Playground, Wikipedia and lite.cnn.com. Needed by no step. GOV.UK remembers with it that the banner was answered |
| shadow DOM, `<dialog>`, ranges, tree walkers, `crypto`, `performance.now` | needed by none. Tree walkers mark the found words in the Rust Book, which is an extra |
| synchronous questions | no synchronous XHR, no `alert`, `confirm` or `prompt` in any task. The sign-in page of the Arch Linux forums has an `alert` for an empty field |
| workers, service workers, WebSocket | needed by none |
| Content-Security-Policy | sent by Hacker News, GOV.UK (one-time numbers on its inline scripts), go.dev (checksums of its inline scripts), Wikipedia (allows `eval`) and lite.cnn.com. None from crontab.guru, the Rust Book, crates.io, the Python docs, the Rust blog, danluu.com and the Arch forums |
| requests by scripts | GOV.UK: suggestions by `fetch`, filters by XHR. Go Playground: two `POST`s for each run, `/_/fmt` and `/_/compile`. crates.io: its own API. Python docs: one request for each result's page. Rust Book: a `POST` to play.rust-lang.org that no step needs. Wikipedia: scripts through its loader, and reports by `sendBeacon` |
| other hosts | seven of the eight do their task without asking another host for anything that shows in it (**E**). crates.io's package page asks seven others (docs.rs, static.crates.io, rustsec.org and more); the package's description comes from static.crates.io. Whether the page opens if they do not answer was not tried |

Script sizes, KB as sent and unpacked: Hacker News 2 / 5, crontab.guru 20 / 62,
GOV.UK 54 / 221, the Rust Book 828 / 4,877, Go Playground 58 / 147, Wikipedia
361 / 1,401, crates.io 276 / 821 in 76 files (the search alone 110 / 267),
Python docs 884 / 3,791 (**M**).

## Part 2: the earlier tasks with scripts on

(a) scripts do not touch the task; (b) scripts take it over, so it breaks if they
run only in part; (c) a missing group only loses an extra.

| Site and task | | What was seen |
| --- | --- | --- |
| Hacker News: front page, comments, next page | (a) | One file, `hn.js`. It acts only on links of the class `clicky` (voting, hiding, collapsing, jumps to parent, previous and next). Ordinary links are left alone. Without `URL` or `innerHTML` a jump follows its link, as without scripts (**M**) |
| GOV.UK: VAT rates, income tax, a related page | (a) | No try broke a step or lost a word (**M**) |
| GOV.UK: holiday calculator, a question back and to the end | (a) | The same. The forms are sent the ordinary way (**M**) |
| GOV.UK: search from the front page | (b), lightly | Works in every try but one: without `innerHTML` the suggestions fail in a way that also stops Enter (**M**, up to the request) |
| **GOV.UK: filter the news by a word and a box** | **(b)** | See below |
| Wikipedia: main page, article, contents, infobox, link and back, Japan to the end, at 100% | (a), (c) | No try broke a step. Without `innerHTML` 6 to 17 words of boxes go missing (**M**) |
| **Wikipedia: contents at 150%** | **(b)** | See below |
| **Wikipedia: search for a title** | **(b)** | See below; only up to the request |
| Rust blog: open a post | (a) | A small script sets the theme. If it fails, the page is light and readable, without the button for the theme. With scripts off on a computer set to dark, the examples are black on black, because the `<noscript>` part loads the dark colours for them alone (**M**) |
| danluu.com | (a) | No script of its own. The one it names, Cloudflare's counter, was not fetched |
| Arch Linux forums, signed out: open a forum | (a) | No script files. The list "jump to" goes by an inline `onchange`; without it the Go button remains (**M**) |
| lite.cnn.com: an article and back | (a) | From the saved copy: an inline script reads two cookies and rewrites one link. Its consent script loads only in some regions, or when asked for; what that does is open |
| Project Gutenberg: details, book, chapters | (a) | From the saved copies: no scripts on the front page and in the books, two small inline ones on the details page |

### GOV.UK's news filter

An inline script at the top of the page sets the classes `js-enabled` and
`govuk-frontend-supported`. The style sheet then hides the filters, the button
"Filter results" and the contents of folded parts. `application.js` opens them
again and takes the form over.

| What is missing | What happens (**M**) |
| --- | --- |
| all scripts refused, or no scripts | works, the ordinary form is sent |
| only the files | **breaks at the box:** the filters stay hidden, 3,357 words are gone, and there is no button. Filtering by a word still works |
| `querySelector`, or all 89 groups | the same |
| `matchMedia`, `append` and its like, `classList` | **breaks at the box:** the part with the people cannot be opened |
| `XMLHttpRequest`, `history.pushState`, `closest` | **breaks at the word:** "Loading..." for ever. The form is not sent any more |
| `innerHTML` | **breaks at the word:** the answer arrives and nothing shows; the filters lose their names |
| only the scripts in the page (as when a Content-Security-Policy is read wrongly) | **breaks at the word:** the classes are not set, `application.js` runs all the same, and the invisible button of a folded part lies over the search field. A press on the field opens the part "Topic" instead |

The cookie banner of GOV.UK shows only with working scripts. With scripts off or
failing files it is not there and is in nobody's way (**M**).

All of these groups are on the script list. With only the groups of the script
list it works, by mouse and at 150%.

### Wikipedia

Its start file tests the browser first: `querySelector`, `localStorage`, the flag
`s` in regular expressions, `Object.fromEntries`, and an async generator through
`new Function` (**S**). If one is missing it sets the class `client-nojs` and the
page is exactly the one without scripts. That way out is clean: with `querySelector`, `localStorage` or
`new Function` missing, no word was lost (**M**). The other two were not tried.

After the test there is no way back. Measured:

- **Some text stays folded.** Navigation boxes at the end of articles are folded by the style sheet as soon as `client-js` is set, and the lower levels of the contents too. With full scripts a press on "show" opens them. If the files fail, 875 of 21,436 words on the page about Japan and 1,019 of 4,576 on "Web browser" are hidden. There is no "show" to press then, so nothing opens them (**M**). No task of the lists asks for these words, but a reader may.
- **At 150% the contents break.** The page is narrow then, and the contents move behind a button by script. With the files failing, or without `createHTMLDocument`, `requestAnimationFrame`, `URL`, `cloneNode` or fragments, the button opens an empty box. Without `matchMedia`, `dataset`, `closest` or `classList` the contents cannot be opened either. All nine are on the script list. If the start test fails, or no script runs, the contents stand in the page and work (**M**).
- **The search field is replaced by a script once it is pressed.** The new one is built with SVG elements for its icons. Without `createElementNS` the old field goes and no new one comes, so the search is gone (**M**). This is the one thing the earlier lists need that the script list does not. Every other try at 100% sent the right request.
- **At 150% the search is behind an icon,** which is a link to the search page as long as no script has taken it over. In every try but the one without `createElementNS` either the right request went out or the link led to the search page (**M**).

## Totals

### For #378: page features

**The script tasks as written: 36 groups** (**M**, #362's rule).

- *The 28 that #374 named, all confirmed:* `URL`, `URLSearchParams`, `innerHTML`, `querySelector`, `classList`, `dataset`, `closest` and `matches`, `append` and its like, `cloneNode` and `importNode`, fragments, `<template>`, `createHTMLDocument`, `DOMParser`, custom elements, sizes and places of boxes, `getComputedStyle`, `matchMedia`, `requestAnimationFrame`, `queueMicrotask`, `history.pushState` and `replaceState`, local storage, `fetch`, `XMLHttpRequest`, `AbortController`, text encoding, `eval` and `new Function`, `Proxy`, `WeakMap` and `WeakSet`.
- *Six more that a step fails without:* canvas 2D, `MutationObserver`, `ResizeObserver`, `IntersectionObserver`, `Intl`, scrolling by scripts. All for crates.io's package page.
- *Two more that change what is on the screen:* `document.cookie` (GOV.UK after a reload), session storage (the Rust Book's list of chapters).

**To get through the steps alone: 33**, which is the 36 without `DOMParser`,
`document.cookie` and session storage. Without `DOMParser` the Python docs find
and open pages, but show no extracts of them: only a quarter of the words on the screen are the same.

What the new groups stand for, as far as these tasks use them (**M**; the canvas counted with the snow):

| Group | Used members |
| --- | --- |
| canvas 2D | `getContext('2d')`, size; `save`, `restore`, `setTransform`, `resetTransform`, `translate`, `rotate`, `clearRect`, `clip`; paths with `moveTo`, `lineTo`, `bezierCurveTo`, `arc`, `rect`, `closePath` and `Path2D`; `stroke`, `fill`, line width, dashes, caps, joins, colours; `font`, `textAlign`, `textBaseline`, `measureText`, `fillText`. No pixels are read and no pictures drawn |
| `ResizeObserver`, `IntersectionObserver`, `MutationObserver` | `observe`, `disconnect`, `contentRect`, `isIntersecting`, `target` |
| `Intl` | `NumberFormat`, `DateTimeFormat`, `Collator` |
| scrolling by scripts | `scrollTo`; in the Rust Book also `scrollIntoView` and `scrollTop` |
| session storage | `getItem`, `setItem` and removing (**E**, only the object was seen) |
| `document.cookie` | reading and writing |
| SVG elements by script | `createElementNS` |

**The earlier lists add:** SVG elements made by scripts, for Wikipedia (the search
field). That makes 37, or 34 for the steps alone. GOV.UK, Hacker News, the Rust blog,
danluu.com, the Arch forums (signed out), lite.cnn.com and Project Gutenberg
(saved copies) add none.

**If crates.io's task ended at the search,** the script list would need 32 groups by
#362's rule: the 28, `document.cookie`, session storage, scrolling by scripts (the
Rust Book) and `IntersectionObserver` (Wikipedia). By the steps alone
25: the 28 without `DOMParser`, `getComputedStyle` and sizes of boxes (**E**, counted from each site's set, not run).

### For #377: language

- On top of #362's list: BigInt literals, tagged templates, named groups and the flag `y` in regular expressions, `new.target`. All from crates.io's package page (**M**).
- The earlier lists add nothing.
- `Intl` is a built-in of the language, counted among the groups here.

## What stays open, and why

| Site, task | Why |
| --- | --- |
| LWN, SourceHut: everything | nothing is fetched there by agents |
| Signing in, editing, signing out (Hacker News, the Arch Linux forums, with and without "each time") | nobody signed in. The Arch forums' sign-in page has one inline script that uses `alert` for an empty field and puts the keyboard in the name field (**S**: the page) |
| DuckDuckGo's HTML version: search, second page, region | the front page has no scripts; the search was answered with a picture puzzle. Nothing was done to pass it |
| Debian packages: an exact name, reset | the search led to a check that wants a cookie set by a script. The index names one script, `/packages.js`, which was not fetched. So a browser may need scripts and cookies just to get in |
| GOV.UK: the results of a search | closed by `robots.txt` (`/search/all`). Only the request was seen |
| Wikipedia: the results of a search, the page for words that are no title, suggestions while typing | closed by `robots.txt` (`/w/`, `/api/`, `/wiki/Special:`) |
| GOV.UK: the news after the ordinary form was sent | the answer was not recorded. The same page without a filter stood in for it, marked as such. So the request and the next page's filters were seen, not its results |
| lite.cnn.com in regions with the consent script, and everything live on Project Gutenberg and lite.cnn.com | only saved copies were read |
| Reading tasks "find", "copy" and zoom on every earlier site | find and copy belong to the browser, not to the page. 150% was tried on Wikipedia, and on GOV.UK's filter, search and calculator |
| The earlier tasks with the keyboard alone, scripts on | not done: only the script tasks were. Half-hidden parts could be reached in another order |
| Form tasks "correct a mistake" and "paste" | not tried one by one. The scripts listen to `input`, `keydown` and `paste` (**M**) |

## What the method misses

- **One day, one window size, signed out, in English, one path through each task.** Another search or package can take another way.
- **The set depends on the order** in which groups are taken away, as in #362.
- **A group is removed whole.** `document.cookie` was made always empty, the canvas gives no drawing context, `eval` throws. A half-built feature can do other harm.
- **The servers were not tested.** A recording answers whatever headers and cookies come.
- **Scripts that other hosts serve** were recorded only where their `robots.txt` allows it: Python's and Cloudflare's counters were not.
- **Advertising and banners** of other days can bring other scripts, as the snow on crates.io did.
- **150% was set before the page loaded,** by the size of the window in page pixels. Zooming a page that is already open was not tried.
- **Wikipedia at 150% was unsteady at first.** 5 of 14 replays with everything present failed at the first sort. The step was then changed to go to the table and wait before pressing, and 10 of 10 went well (**M**). The likely cause is that larger pictures, which no recording has, fail as they come into view and move the page under the pointer (**E**). The needed groups for this way were looked for with the old step; only the sets found were run again with the new one.
- **Words, then eyes.** Pictures were looked at for the full chains and for tries that failed or differed, not for all.
- **Headless Edge, not WebView2,** and times on a computer that others used too.
- The pages are data. None of them had text addressed to an agent.

## Least sure of

1. **The canvas on crates.io.** It was taken away by giving no drawing context, which is what a browser without one would do. The page may treat a canvas element without `getContext` in another way. The chart's own file may fail without harm.
2. **The five groups for Wikipedia's second sort, and the line between 36 and 33.** They hang on a limit of 90% of the words.
3. **GOV.UK's filter without scripts,** because a stand-in page was used for the server's answer.
4. **Forced layouts.** They are counted from the browser's own trace by time. That the Python search forces none contradicts what #362 concluded from the number alone.
5. **How sites behave behind a sign-in,** where `document.cookie` and more may be needed. Nothing here says anything about that.
