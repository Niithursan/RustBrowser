# Which simple sites need JavaScript, and what their scripts use

Research for ticket #362 of map #358, done on 2027-01-01 with Edge 159 on
Windows 11.

**Short answer.**

- 27 sites were measured, each with one task that fails with scripts off. 24 are candidates; three are left out (one needs WebAssembly and one probably WebGL, which the map rules out, and one is a demo, not a site).
- **Recommended list of eight:** Hacker News (collapse a thread), crontab.guru, GOV.UK (search suggestions), the Rust Book (search), the Go Playground (Run), Wikipedia (sort a table), crates.io (search) and MDN (search). Together they need 34 of the 89 groups of page features tried, on top of the everyday ones, and 12 groups of newer syntax. Each still ran to the end with everything it does not need taken away. None of them needs a third party's sign-in, a canvas, a worker, a WebSocket, IndexedDB or a service worker.
- **The language comes first and is not optional.** A script that does not parse never runs, and 26 of the 27 pages contain syntax from ES2015 or later. 18 of the 24 candidates contain async functions, 14 `?.` or `??`, 9 modules, 8 class fields or private names. A modern parser is needed from about the eighth site on, whatever the page features.
- **Pages touch far more than they need.** All sites together used 1,013 different members of the page's objects, and a single one between 18 and 432. But when features were taken away one after the other, the easiest eight sites still worked with at most 11 of the 89 groups tried, and the hardest with 34.
- **`document.cookie` was used by 16 sites and needed by none** of these signed-out tasks. The same holds for service workers, WebSocket, `PerformanceObserver` and `requestIdleCallback`.
- **An interpreter without a JIT looks sufficient for this list.** With V8's own JIT turned off, most sites took the same script time. The exceptions are large search indexes (the Rust Book: 0.35 s became 1.2 s) and the big apps. V8's interpreter is hand-tuned, so ours will be slower than these figures.
- **Layout is the hidden cost.** Scripts ask for sizes in between changes, which forces a new layout each time: 442 layouts for one Python search, 138 for one jump on pkg.go.dev.

Facts are marked **M** (measured here), **S** (read in the source named) or **E**
(estimated or judged). "Used" means that it ran. "Needed" means that the task
failed, or the screen showed other words, without it.

## The candidates, in rising difficulty

The order is the unlock order of the next section. **M** throughout.

- *Scripts*: KB as sent, then KB unpacked, other companies' scripts included as far as they loaded.
- *Ran*: the share of that text that was ever run.
- *Members*: different members of the page's objects that were used.
- *Script* and *Layout*: processor time in ms for opening the page and doing the task, the median of three, with the number of layouts.
- *Heap*: MB of script memory at the end.

| # | Site | Task that needs scripts | Scripts | Ran | Members | Script | Layout (times) | Heap |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Hacker News, a thread | collapse a comment and its replies | 2 / 5 | 45% | 18 | 1 | 48 (2) | 1 |
| 2 | time.gov | see the clock run | 7 / 21 | 83% | 39 | 10 | 24 (11) | 1 |
| 3 | arXiv, an abstract | read formulas instead of raw TeX | 455 / 520 | 49% | 121 | 66 | 169 (101) | 4 |
| 4 | WebAIM contrast checker | type a colour, read the ratio | 40 / 110 | 41% | 87 | 16 | 88 (54) | 2 |
| 5 | hn.algolia.com | search Hacker News | 2552 / 2557 | 85% | 147 | 100 | 51 (19) | 12 |
| 6 | crontab.guru | type `*/5 9 * * 1`, read what it means | 20 / 65 | 68% | 126 | 40 | 63 (78) | 1 |
| 7 | Wikipedia, a list | sort a table by a column | 304 / 1178 | 53% | 182 | 117 | 269 (13) | 6 |
| 8 | Go Playground | run a program | 58 / 148 | 43% | 124 | 22 | 48 (46) | 2 |
| 9 | The Rust Book | search the book | 825 / 4890 | 99% | 117 | 352 | 94 (40) | 25 |
| 10 | Python documentation | search | 886 / 3796 | 99% | 77 | 97 | 233 (442) | 24 |
| 11 | GOV.UK | search suggestions while typing | 42 / 222 | 31% | 85 | 23 | 48 (28) | 2 |
| 12 | pkg.go.dev | jump to an identifier | 69 / 70 | 41% | 86 | 28 | 184 (138) | 2 |
| 13 | Rust standard library | search | 1782 / 6876 | 99% | 87 | 330 | 145 (21) | 34 |
| 14 | DevDocs | search and open an entry | 187 / 630 | 80% | 156 | 82 | 48 (38) | 12 |
| 15 | crates.io | search | 110 / 267 | 55% | 168 | 79 | 120 (71) | 9 |
| 16 | caniuse.com | search | 123 / 467 | 69% | 130 | 44 | 58 (14) | 6 |
| 17 | MDN | search | 105 / 253 | 70% | 133 | 34 | 87 (19) | 9 |
| 18 | Excalidraw | draw a rectangle | 674 / 2036 | 33% | 270 | 144 | 38 (23) | 9 |
| 19 | Pomofocus | start a timer | 598 / 1814 | 33% | 364 | 433 | 60 (17) | 16 |
| 20 | Desmos scientific | calculate 7*8+1 | 1389 / 4312 | 43% | 223 | 245 | 63 (27) | 16 |
| 21 | Our World in Data | show a chart's table | 1065 / 3627 | 41% | 352 | 401 | 167 (25) | 39 |
| 22 | Rust users forum (Discourse) | open a topic inside the app | 833 / 9986 | 59% | 258 | 253 | 121 (52) | 54 |
| 23 | GitHub | open an issue from the list | 3176 / 11634 | 28% | 432 | 438 | 305 (26) | 32 |
| 24 | Bluesky | open a post from a profile | 3038 / 10216 | 34% | 272 | 974 | 186 (25) | 68 |

Left out after measuring:

- **play2048.co**: the page hands its board to a worker, and the drawing library it loads asks for WebGL by name in its code. That it really uses WebGL here was not seen (**E**), because the measuring does not reach into workers.
- **Rust Playground**: runs two WebAssembly files, and without `WebAssembly` the task failed.
- **TodoMVC (React)**: a demo. It is useful as a small React test (235 KB, needs 9 groups and the `with` statement in generated code).

**What shows without scripts.** Blank, or only a line asking for JavaScript:
hn.algolia.com, crates.io, DevDocs, Excalidraw, Desmos, Pomofocus and nearly so
Bluesky. The other pages can be read and only lose the task. The Rust users forum
and GitHub show their lists without scripts, and their links are ordinary links,
so there the need is for what happens inside the app; for reading they belong to
the script-free view.

## Which features unlock how many sites

**How it was counted.** Page features were put into 89 groups, rare and dear ones
first. For each site all groups that it never used were removed before its scripts
ran, then one group after the other. A group stayed away if the task still
succeeded and at least 90% of the words on the screen were those of the full page;
else it was needed. Each failure was tried twice. Syntax cannot be taken away, so
there "present in any loaded script" counts, run or not.

Each row adds what the sites before it did not need (**M**). The order is greedy:
always the site with the fewest missing features next. Everyday things that were
not taken away are listed under "The ground every site stands on".

| # | Site | Adds page features | Adds language |
| ---: | --- | --- | --- |
| 1 | Hacker News | `URL`, `innerHTML` | ES2015 syntax |
| 2 | time.gov | `XMLHttpRequest`, `DOMParser`, `setInterval` | |
| 3 | arXiv | sizes and places of boxes, `cloneNode` and `importNode` | `eval` and `new Function` |
| 4 | WebAIM | `URLSearchParams`, document fragments | |
| 5 | hn.algolia.com | `localStorage`, SVG elements made by scripts, `querySelector` | |
| 6 | crontab.guru | `requestAnimationFrame`, `history.pushState` and `replaceState` | async functions, object spread |
| 7 | Wikipedia | `classList`, `createHTMLDocument` | async generators, `for await` |
| 8 | Go Playground | `getComputedStyle`, `closest` and `matches` | `?.`, `??` |
| 9 | Rust Book | custom elements, `matchMedia`, `append`, `prepend`, `before`, `after`, `replaceWith` | |
| 10 | Python docs | `fetch`, `dataset` | regular expressions of ES2018 |
| 11 | GOV.UK | | modules |
| 12 | pkg.go.dev | `<dialog>`, `IntersectionObserver` | |
| 13 | Rust std docs | `TextEncoder` and `TextDecoder`, `insertAdjacentHTML` | generators |
| 14 | DevDocs | `CSS.supports` and `CSS.escape`, `new Event` and `CustomEvent` | `??=` and its like, class fields, private names, static blocks |
| 15 | crates.io | `AbortController`, `queueMicrotask`, `<template>` | `Proxy`, `WeakMap`, `import()`, `**` |
| 16 | caniuse.com | shadow DOM, constructed style sheets, tree walkers, `FormData` | |
| 17 | MDN | ranges and selection, `crypto` random numbers, `performance.now` | |
| 18 | Excalidraw | canvas 2D, pointer events, performance entries | |
| 19 | Pomofocus | workers, IndexedDB, audio objects | |
| 20 | Desmos | `ResizeObserver`, `MutationObserver`, `Blob` and object URLs | |
| 21 | Our World in Data | the navigation API | `Intl`, BigInt |
| 22 | Rust users forum | `structuredClone` | `WeakRef`, `FinalizationRegistry` |
| 23 | GitHub | scrolling by scripts, `atob` and `btoa` | |
| 24 | Bluesky | streams, web animations, `sessionStorage` | |

**What it means (E).** Three steps stand out:

1. *Sites 1 to 13.* A full language up to async functions, `?.` and modules, the classic document functions, XHR and `fetch`, boxes measured by scripts, `localStorage`, `history`. No observer but one, no shadow DOM.
2. *Sites 14 to 17.* The rest of today's syntax, `Proxy`, and web components.
3. *Sites 18 to 24.* Each needs something of its own that no other site here needs, so there is no cheap next step. Of these, `ResizeObserver` and `MutationObserver` help most (5 sites each).

How many of the 24 need the features most often needed (**M**):

| Feature | Needed by | Language, present on | |
| --- | ---: | --- | ---: |
| `querySelector` | 18 | ES2015 syntax | 23 |
| `innerHTML` | 18 | async functions | 18 |
| `URL` | 15 | `?.`, `??` | 14 |
| `classList` | 14 | object spread | 13 |
| `URLSearchParams` | 12 | regular expressions of ES2018 | 10 |
| sizes and places of boxes | 11 | generators | 10 |
| `append` and its like | 10 | `WeakMap`, `WeakSet` (needed) | 10 |
| `fetch`, `dataset`, `matchMedia`, `closest`, `cloneNode`, `requestAnimationFrame` | 9 each | modules, `??=` and its like | 9 each |
| `getComputedStyle` | 8 | class fields and private names, async generators | 8 each |
| `localStorage`, `history.pushState`, XHR, fragments, `IntersectionObserver`, `AbortController`, text encoding | 6 each | `Proxy` (needed), `**` | 7 each |

**Used, but never needed (M, 26 sites; play2048.co was not taken through this).** `document.cookie` (used by 16),
client hints (9), `PerformanceObserver` (9), `requestIdleCallback` (8), network
information (7), style sheet rules (7), trusted types (6), service workers (5),
`document.fonts` (4), `visualViewport` (4), `sendBeacon` (4), clipboard (3),
`BroadcastChannel` (2), notifications (2), popover (2), `crypto.subtle` (2), locks
(1), WebSocket (1). Never even used: EventSource, shared workers, `caches`,
`execCommand`, `SharedArrayBuffer`, view transitions, the scheduler,
`elementFromPoint`.

Never needed does not mean safe to leave out for other tasks: cookies are needed
for signing in, and sites often have a second way when a feature is missing.

## Every site by itself

What each site needs in all, and the newer syntax in its scripts (**M**). Short
names stand for the groups above. The full lists, with every page member and
built-in that was used, are in [`results.json`](script-needs/results.json).

| Site | Page features needed | Syntax that ran | Only present |
| --- | --- | --- | --- |
| Hacker News | URL, innerHTML | none | ES2015 |
| time.gov | DOMParser, XMLHttpRequest, setInterval, innerHTML | none |  |
| arXiv | eval, box sizes, cloneNode, innerHTML | ES2015 |  |
| WebAIM | box sizes, URLSearchParams, cloneNode, fragments, innerHTML | ES2015 |  |
| hn.algolia.com | eval, localStorage, box sizes, XMLHttpRequest, SVG elements, innerHTML, querySelector | ES2015 |  |
| crontab.guru | requestAnimationFrame, pushState | ES2015, async, object spread |  |
| Wikipedia | createHTMLDocument, requestAnimationFrame, eval, localStorage, URL, cloneNode, fragments, classList, innerHTML, querySelector | ES2015, async | async generators |
| Go Playground | createHTMLDocument, getComputedStyle, box sizes, XMLHttpRequest, URL, closest, cloneNode, fragments, classList, innerHTML, querySelector | ES2015, async, `?.` `??` |  |
| Rust Book | custom elements, matchMedia, box sizes, append and its like, classList, innerHTML | ES2015, `?.` `??` |  |
| Python docs | DOMParser, localStorage, fetch, URLSearchParams, dataset, classList, innerHTML, querySelector | ES2015, async, ES2018 regex, `?.` `??` |  |
| GOV.UK | fetch, URL, dataset, closest, innerHTML, querySelector | ES2015, modules (tags only) | async |
| pkg.go.dev | dialog, IntersectionObserver, dataset, closest, classList, querySelector | ES2015, async, object spread, `?.` `??`, modules |  |
| Rust std docs | text encoding, insertAdjacentHTML, append and its like, classList, innerHTML, querySelector | ES2015, generators, async, async generators, ES2018 regex |  |
| DevDocs | CSS.supports, requestAnimationFrame, localStorage, matchMedia, getComputedStyle, pushState, new Event, XMLHttpRequest, URL, insertAdjacentHTML, closest, cloneNode, classList, innerHTML, querySelector | ES2015, async, object spread, ES2018 regex, `?.` `??`, `??=`, class fields, modules |  |
| crates.io | custom elements, queueMicrotask, text encoding, AbortController, Proxy, WeakMap, matchMedia, pushState, fetch, URLSearchParams, URL, template element, append and its like, closest, cloneNode, fragments, innerHTML, querySelector | ES2015, async, `**`, object spread, ES2018 regex, `?.` `??`, `??=`, class fields, modules, `import()` | generators |
| caniuse.com | FormData, tree walkers, shadow DOM, custom elements, constructed sheets, Proxy, WeakMap, matchMedia, getComputedStyle, XMLHttpRequest, fetch, URLSearchParams, URL, template element, append and its like, cloneNode, fragments, classList, innerHTML, querySelector | ES2015, generators, async, object spread, `?.` `??`, `??=` |  |
| MDN | dialog, performance.now, crypto random, tree walkers, ranges and selection, shadow DOM, custom elements, constructed sheets, AbortController, WeakMap, fetch, URLSearchParams, URL, template element, dataset, cloneNode, innerHTML, querySelector | ES2015, async, object spread, ES2018 regex, `?.` `??`, `??=`, class fields, modules, `import()` |  |
| Excalidraw | canvas 2D, performance entries, crypto random, ranges and selection, requestAnimationFrame, WeakMap, pointer events, localStorage, getComputedStyle, box sizes, URLSearchParams, URL, SVG elements, append and its like, dataset, closest, classList, querySelector | ES2015, generators, async, `**`, object spread, ES2018 regex, `?.` `??`, modules, `import()` | async generators |
| Pomofocus | audio and media, worker, IndexedDB, performance entries, performance.now, requestAnimationFrame, AbortController, Proxy, WeakMap, URLSearchParams, URL, SVG elements, querySelector | ES2015, async, object spread, `?.` `??`, `??=`, class fields | generators, async generators |
| Desmos | URL, worker, crypto random, Blob, ResizeObserver, MutationObserver, requestAnimationFrame, eval, WeakMap, matchMedia, box sizes, URLSearchParams, append and its like, dataset, cloneNode, fragments, classList, innerHTML, querySelector, IntersectionObserver | ES2015, generators, async, `**`, object spread |  |
| Our World in Data | CSS.supports, navigation API, performance.now, crypto random, IntersectionObserver, ResizeObserver, MutationObserver, requestAnimationFrame, Intl, text encoding, AbortController, Proxy, WeakMap, pointer events, matchMedia, getComputedStyle, box sizes, fetch, URLSearchParams, URL, SVG elements, append and its like, dataset, closest, classList, querySelector | ES2015, generators, async, `**`, object spread, ES2018 regex, `?.` `??`, `??=`, class fields | async generators, BigInt, `import()` |
| Rust users forum | structuredClone, FormData, CSS.supports, performance entries, WeakRef, createHTMLDocument, IntersectionObserver, ResizeObserver, MutationObserver, Intl, text encoding, AbortController, Proxy, WeakMap, matchMedia, getComputedStyle, box sizes, pushState, new Event, XMLHttpRequest, fetch, URLSearchParams, URL, SVG elements, insertAdjacentHTML, append and its like, dataset, setInterval, classList, innerHTML, querySelector | ES2015, generators, async, `**`, object spread, ES2018 regex, `?.` `??`, `??=`, class fields, modules, `import()` | async generators, BigInt |
| GitHub | Blob, performance entries, performance.now, tree walkers, custom elements, IntersectionObserver, ResizeObserver, MutationObserver, queueMicrotask, requestAnimationFrame, Intl, text encoding, AbortController, base64, Proxy, WeakMap, matchMedia, getComputedStyle, box sizes, scrolling by scripts, pushState, new Event, fetch, URLSearchParams, URL, SVG elements, template element, append and its like, dataset, closest, setInterval, classList, innerHTML, querySelector | ES2015, generators, async, `**`, object spread, ES2018 regex, `?.` `??`, `??=`, class fields, modules, `import()` | async generators, BigInt |
| Bluesky | streams, web animations, performance.now, IntersectionObserver, ResizeObserver, MutationObserver, queueMicrotask, requestAnimationFrame, Intl, text encoding, base64, Proxy, WeakMap, sessionStorage, localStorage, matchMedia, getComputedStyle, box sizes, scrolling by scripts, pushState, fetch, URLSearchParams, URL, SVG elements, append and its like, closest, setInterval, classList, querySelector | ES2015, generators, async, object spread, ES2018 regex, `?.` `??`, `??=`, class fields | `**`, async generators, BigInt |

## The eight

Chosen so that each step adds something, the tasks are ones a reader would really
do, and everyday kinds of site are there (**E**). Three are already on milestone
2's list: Hacker News, Wikipedia and GOV.UK.

| Site | Why it is on the list | Adds to the ones before it |
| --- | --- | --- |
| Hacker News | smallest possible: 5 KB, one click, classes and a label changed | `URL`, `innerHTML` |
| crontab.guru | answers while typing | `requestAnimationFrame`, `history`; async functions |
| GOV.UK | suggestions fetched while typing, scripts as modules | `fetch`, `dataset`, `closest`, `querySelector`; modules |
| Rust Book | heavy work: a search index of 4.9 MB | sizes of boxes, `matchMedia`, `classList`, custom elements; `?.` |
| Go Playground | sends a request and shows the answer | XHR, `getComputedStyle`, fragments, `cloneNode`, `createHTMLDocument` |
| Wikipedia | jQuery and a loader that keeps scripts as text | `localStorage`, `new Function`; async generators |
| crates.io | blank without scripts, a real app, 53 modules | `Proxy`, `WeakMap`, `AbortController`, `<template>`; class fields, `import()` |
| MDN | web components and a dialog | shadow DOM, constructed style sheets, `<dialog>`, ranges |

The table names the main additions. All 34 groups of page features the eight need:
`URL`, `URLSearchParams`, `innerHTML`, `querySelector`, `classList`, `dataset`,
`closest` and `matches`, `append` and its like, `cloneNode` and `importNode`,
fragments, `<template>`, `createHTMLDocument`, tree walkers, ranges and selection,
`<dialog>`, custom elements, shadow DOM, constructed style sheets, sizes and places
of boxes, `getComputedStyle`, `matchMedia`, `requestAnimationFrame`,
`queueMicrotask`, `performance.now`, `history.pushState` and `replaceState`,
`localStorage`, `fetch`, XHR, `AbortController`, text encoding, `crypto` random
numbers, `eval` and `new Function`, `Proxy`, `WeakMap` and `WeakSet`. Their syntax:
ES2015, async functions, generators, async generators, object spread, `**`, regular
expressions of ES2018, `?.` and `??`, `??=` and its like, class fields and private
names, modules, `import()` (**M**).

In reserve, in this order: Python docs, arXiv abstracts, WebAIM, pkg.go.dev,
DevDocs, caniuse.com. Each needs little or nothing beyond the eight. Goals for
later than that: the Rust users forum and GitHub, because people use them daily.

## The ground every site stands on

These were used by nearly every site and were not taken away one at a time, so
they count as needed (**M** for the use, **E** for the need):

- *Documents:* `getElementById`, `createElement`, `createTextNode`, attributes, `appendChild`, `insertBefore`, `removeChild`, walking the tree, `textContent`, `className`, `id`, `style`, `value` of fields, `document.head`, `body`, `readyState`, `activeElement`.
- *Events:* `addEventListener` on all 27 sites. Events that arrived on five or more: `load`, `click`, `focus`, `mousedown`, `DOMContentLoaded`, `keydown`, `input`, `mouseover`, `blur`, `focusin`, `focusout`, `mouseup`, `mousemove`, `keyup`, `keypress`, pointer events, `pageshow`, `transitionend`, `error`, `selectionchange`, `readystatechange`.
- *Window:* `setTimeout`, `location`, `navigator.userAgent` (read by 19), `performance`.
- *Language:* `Map`, `Set`, `Promise`, `Symbol.iterator`, `RegExp` (with look-ahead on 20 sites), `JSON`, `Date`, `Object.defineProperty` and its like. 311 built-in members in all, 160 of them on five or more sites.

## What the scripts contain but never run

Most apps run between a quarter and three quarters of their script text; nearly
all of it runs only where a script is data (**M**). Named somewhere in the scripts, and really used:

| Feature | Sites that name it | Sites that use it |
| --- | ---: | ---: |
| WebSocket | 11 | 1 |
| WebAssembly | 12 | 1 (left out above) |
| EventSource | 8 | 0 |
| `execCommand` | 14 | 0 |
| `element.animate` | 11 | 1 |
| workers | 12 | 3 |
| canvas | 11 | 5 |
| service workers | 8 | 4 |
| selection | 18 | 4 |
| `new Function` | 17 | 5 |
| async generators | 8 | 1 |
| BigInt literals | 5 | 0 |

So a list made by searching the scripts for names would have asked for far too
much. For syntax it is the other way round: BigInt never ran, but
four of the 24 need a parser that accepts it.

## What this asks of the rest of the map

- **Other servers.** arXiv, hn.algolia.com, DevDocs, the Rust users forum, GitHub and Bluesky get scripts or data they need from other hosts. The eight seem to do their tasks with their own site's servers alone (**E**, from the lists of requests). 12 of the 27 send a Content-Security-Policy (**M**).
- **Requests.** One Python search fetched about 90 pages for its snippets. GitHub loaded 232 script files, more than any other (**M**).
- **Formats.** Web fonts (WOFF2) on 14 of the 27 sites, SVG pictures on 19, WebP on 4, AVIF on 2 (**M**). Missing fonts and pictures do not stop any of the tasks, but icons drawn as SVG are often all that a button shows (**E**).
- **Interpreter speed.** Script time with V8's JIT off, as a multiple of the time with it on: the Rust Book 3.4, DevDocs 1.7, Our World in Data 1.7, Bluesky 1.6, Pomofocus 1.5, and between 0.9 and 1.3 for most others (**M**, two runs, smallest taken). The standard library search was 3.6, but its layouts differed between the runs. An own interpreter several times slower than V8's would still finish the eight in well under a second each, except the Rust Book (**E**).

## Closed or refused

- **Not visited, closed to AI agents** by their `robots.txt`, of which nothing else was fetched: lwn.net, mastodon.social (also fosstodon.org, hachyderm.io, mstdn.social), regexr.com, bbc.com, yr.no, news.lavx.hu, openlibrary.org, lemmy.ml, codeberg.org, lobste.rs, stackoverflow.com. SourceHut was not contacted at all. No page of a site closed to AI agents was opened.
- **Refused this browser**, which says honestly that it is headless, and were dropped: openstreetmap.org (too many requests), lichess.org and lemmy.world (checks for robots, which were not solved).
- Wikipedia's search suggestions were left out because its `robots.txt` closes their address.

## What the method misses

- **One task, one day, one window size, signed out, in English.** Another task on the same site can need more.
- **"Needed" is one set that suffices, not the only one.** Groups were removed in a fixed order. Where a site can use either of two features, the one tried later counts as needed.
- **A feature was removed whole.** A site that only checks that a name exists counts as needing it, though an empty stand-in might do.
- **Words, not looks.** The screens were compared by their words, and then by eye for the 24 candidates. Desmos kept its loading picture over the calculator, so `IntersectionObserver` was added by hand. Differences in looks that remain and were not counted: the search field of GOV.UK loses its styling, time.gov its drawn clock face (canvas), and the Rust standard library its dark theme.
- **Servers were not tested.** The recording answers every request by its address, whatever cookies or headers it carries. So "cookies not needed" is about `document.cookie` only; whether a server wants its cookies or a token back was not seen.
- **Some needs hold only in combination:** box sizes on WebAIM, `<dialog>` on pkg.go.dev, `localStorage` on DevDocs, the navigation API on Our World in Data, workers and `Blob` on Desmos. Taken away alone, they were not missed.
- **Up to 12 browsers ran at once** while features were taken away, so a slow run could look like a need. For the eight, every need was therefore tried once more, one browser at a time, and all held.
- **Workers are not seen inside**, nor calls made through `call`, `apply` and `bind`; those on `location` come from the syntax.
- **Advertising and statistics scripts** mostly failed to load in the recordings, so their needs are not counted.
- **Headless Edge, not WebView2.** Both use Chromium; the difference was not measured.
- **Times** are processor time on a computer that others used too. Small differences mean nothing.

## Not verified

- Whether these sites accept the own engine's requests (its name, HTTP/1.1, no cookies).
- Whether the own engine lays these pages out well. Nothing was opened in it.
- How far `Intl` data, `Promise`, `Map` and the other built-ins that were not taken away could be simplified.
- How fast an interpreter of our own would be.

## How it was done

The programs are in [`script-needs/`](script-needs/) and need Node and Edge, no
other packages. They were used in this order:

1. `run.mjs record NAME` opens a page once in headless Edge with a fresh temporary profile, does the task and keeps every answer of the servers. Each page was opened this way two to four times, slowly, after reading the host's `robots.txt`. No name was changed: the browser said `HeadlessChrome` and `Edg`. Optional cookies were declined where the page asked and the task allowed it.
2. Everything after that ran from the recordings with the network cut: `run.mjs off` (scripts off), `run.mjs probe` (counts calls, with `probe.js`), `run.mjs cover` and `node --expose-internals syntax.cjs` (syntax, and which of it ran), `timing.mjs` (with and without JIT).
3. `base.mjs` notes the words of the full page, `ablate.mjs` takes features away (`without.mjs` has the 89 groups), `unlock.cjs` puts the sites in order.

`sites.mjs` has the addresses, the tasks and how each is judged. Recordings are
not in the repository.

Two things to know: the pages sent their usual page-view and error reports to
their owners by themselves while being recorded, and the two worker scripts of
Pomofocus were fetched separately with `curl` as `GenericReader/1.0`, because the
recording had missed them.
