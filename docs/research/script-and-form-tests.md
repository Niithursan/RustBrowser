# Which public tests cover forms, cookies, JavaScript and the page features scripts use

Research for #363 (map #358), done on 2027-01-01. Nothing of the project was built, and nothing from the fetched tests was run: every count comes from reading files with the scripts at the end, every share from published results.

## The answer

**Milestone 3 (forms, cookies, signing in, no scripts): the public tests cannot give a share.**

- All 89 cookie tests, all 79 URL tests and all 47 tests about sending forms are scripts (one crash test apart).
- What they check can still be used. Many keep their cases in plain tables, which a runner of ours can read without running a script, as we already do for URLs, page checks and `meta refresh`: 176 cookie cases, about 60 form bodies and 2,763 host names.
- 127 picture tests with form controls need no script and nothing else we lack by name. Edge passes 120 of them.
- Everything else of this milestone (redirects that set cookies, a session that lasts, POST and Back) needs tests of our own against our own test server.

**Milestone 4 (JavaScript): test262 first, then web-platform-tests in steps.**

- test262 needs no page. It can judge the engine from its first day, starting with the reader alone. We should run its files directly, not in the wrapped form that web-platform-tests offers.
- `testharness.js`, which nearly all scripted page tests load, is one file of 5,209 lines in the syntax of ES2020. It has to parse as a whole before a single test runs, but it uses no classes, no generators and no modules.
- In the areas a page script needs, 10,170 tests use it. 3,469 of them need only files: no special server, second host, frame, popup, worker or simulated input. Edge passes 92.4% of those, Ladybird 90.9%, Servo 72.0%.
- Small interpreters do well on test262: of the newest 54,111 tests QuickJS passes 99% and Boa, written in Rust, 95%.

## What was used

| What | Version |
| --- | --- |
| web-platform-tests (WPT) | `4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b` (2026-12-11), the commit this repository already uses |
| Its list of tests | the manifest published with that commit, SHA-256 `1a00342153a9089b02b7cd461a685517468f96595a8ed0496cfe74cc6481ebe4` |
| test262 | `b0f0d0972a66d8d35665c16edba725889faef15b` (2026-12-04), the commit that WPT carries in `third_party/test262/vendored.toml` |
| Results on [wpt.fyi](https://wpt.fyi) | see "Shares" |
| Results on [test262.fyi](https://test262.fyi) | data files generated 2027-01-01, for test262 `3bdf15a` |

**Proposal: pin these two commits for both milestones**, so that our lists, the layout tests and WPT's own copy of test262 agree.

### How I counted

- **Which tests there are** comes from WPT's manifest, so one file can be several tests (`.any.js` runs in a window and in a worker).
- **What a test needs** is found by searching its text, and that of every helper file it names, for words such as `iframe`, `window.open`, `.py` or `{{hosts`. This is a word search, not a reading: a helper that could open a frame counts as needing one. Needs are therefore more often overstated than missed, but a few can be missed. Every test file of the counted areas, and every helper the search found a name for, was checked to be on disk.
- **Script-free picture tests** are found with the earlier research's script, unchanged. It gives that research's 22,578, 4,526 and 7,695 again, which is the check that it still works.
- **test262** is counted by its own header fields.
- **Shares** use the manifest's number of tests as the whole, so a test without a result counts as failed. "Passes" means every check inside the test passes.

## Milestone 3: what can be judged without scripts

| Area | Scripted tests | Picture tests | Crash tests | Cases readable without running anything |
| --- | --- | --- | --- | --- |
| Sending forms (`form-submission-0`, `-target`) | 47 | 0 | 1 | 60 form bodies, 3 pages with the query they give |
| Form controls and their rules (rest of `html/semantics/forms`) | 514 | 159 | 50 | none in tables |
| Cookies (`cookies/`) | 89 | 0 | 0 | 176, and 90 more that the script puts together |
| Addresses (`url/`) | 79 | 0 | 0 | see below |
| Navigation and history | 688 | 12 | 10 | 73 for `meta refresh`, already used |

There are 49 manual tests for form controls and 11 for navigation as well; they need a person.

### Form controls as pictures

- 583 script-free picture tests in the whole of WPT contain a form element.
- 127 of them need only what milestone 2 supports, the form elements themselves and their states. Most are in `html/rendering` (74) and `html/semantics/forms` (13). The elements they use most: `input` 46, `option` 29, `fieldset` 27, `select` 25, `button` 18, `legend` 18, `textarea` 11.
- Passed: Edge 120, Chrome 120, Firefox 119, Safari 108, Ladybird 105, Servo 90, Flow 85.
- What the other 456 need most often: `appearance` (156), vertical writing (87), `direction` (43), `outline` (36), `resize` (29).
- 54 crash tests contain a form element, 8 of them without scripts.
- How many of the 127 our engine passes today was not tried.

These tests show how controls look. They say nothing about typing, ticking, choosing or sending.

### Tables we can read

Counted by parsing the scripts and looking for rows that are written out in full.

**Cookies**, in `cookies/`. Each row has the header a server sends and the `Cookie` text expected back.

| File or folder | Rows | File or folder | Rows |
| --- | --- | --- | --- |
| `name` | 27 | `expires` | 12 |
| `value` | 26 | `secure` over http | 11 |
| invalid and odd headers | 26 | `secure` over https | 9 |
| `path` | 21 | `charset` | 6 |
| `path`, after a redirect | 18 | `domain` | 3 (51 more are computed) |
| `max-age` | 15 | `ordering` | 2 (2 more are computed) |

The rest of the 90 computed rows are control characters (10), sizes (25) and two values. A few lines of our own code can make the same rows.

Things to know before using them:

- The tests set a cookie by HTTP, then read `document.cookie` on a page. A cookie jar without scripts is asked for the header it would send, which is the same text except for `HttpOnly` cookies. Each group has to be looked at for that.
- `expires` holds a cookie valid until `Fri, 07 Aug 2027 08:04:19 GMT`. The jar needs a clock that a test can set, or the test fails from that day on.
- `domain` rows need several names under one parent (see "The test server").
- WPT has no list of public suffixes and no test file for one. I found no separate machine-readable file of cookie cases in it either.

**Form bodies**, in `html/semantics/forms/form-submission-0/`: `urlencoded2`, `multipart-formdata` and `text-plain` have 20 rows each with a name, a value and the exact body expected. Each has 11 more with a file, which are out of scope because uploads are. Other files of the folder hold forms in markup, with the expected result inside their script; they would have to be copied by hand.

**Addresses**, in `url/resources/`: `urltestdata.json` is in use here already (987 cases). Not used yet: `IdnaTestV2.json` (2,676 names), `toascii.json` (87) and `percent-encoding.json` (8, for queries in other encodings, which forms with GET need). `setters_tests.json` (about 300) needs the `URL` object, so milestone 4.

### What is left for tests of our own

No public test shows these without scripts: which cookie goes with which request after a redirect; signing in and staying signed in after a restart; POST, then Back or Reload; what Enter does in a field; the order of fields that were changed by a person; cookies kept apart between profiles and deleted on request.

WPT's scripted versions are a good list of cases to copy by hand. The third-party, `SameSite` frame and popup cases mostly do not apply, because only the site in the address field has cookies and frames stay links.

## Milestone 4: what each scripted test needs

Six steps, each needing more than the one before. In brackets: tests that also use no frame, popup or worker.

| Step | Needs | Tests |
| --- | --- | --- |
| 0 | the files as they are | 4,598 (3,230) |
| 1 | a page made around a `.any.js`, `.window.js` or `.worker.js` file | 1,105 (430) |
| 2 | the same over `https` | 229 (37) |
| 3 | answers made by WPT's Python server | 2,469 (772) |
| 4 | several hosts, or HTTP/2 | 1,064 (288) |
| 5 | `testdriver.js`, simulated input | 705 (480) |
| All areas below | | 10,170 (5,237) |

The areas nearest to the question (the script prints all 31):

| Area | Tests | 0 | 1 | 2 | 3 | 4 | 5 | Without frame, popup, worker |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Sending forms | 47 | 30 | 4 | 0 | 8 | 2 | 3 | 7 |
| Form controls | 514 | 366 | 11 | 1 | 2 | 3 | 131 | 470 |
| Cookies | 89 | 3 | 1 | 1 | 5 | 54 | 25 | 13 |
| Navigation and history | 688 | 362 | 14 | 1 | 150 | 142 | 19 | 250 |
| `url` | 79 | 12 | 62 | 0 | 5 | 0 | 0 | 46 |
| `dom` | 833 | 583 | 109 | 2 | 22 | 7 | 110 | 680 |
| `html/syntax` | 408 | 265 | 1 | 0 | 134 | 7 | 1 | 52 |
| `html/dom` | 268 | 152 | 9 | 1 | 96 | 8 | 2 | 221 |
| Script element, template, slot | 605 | 347 | 43 | 6 | 182 | 27 | 0 | 396 |

Three things stand out:

- **Frames matter more than the server.** 33 of the 47 tests about sending forms load the answer in a frame, as do 355 of 408 in `html/syntax`. Frames are out of scope, so those stay closed however good the engine gets.
- **Cookies stay nearly closed.** 79 of 89 fetch from the Python server, 55 need a second site and 55 a popup. Without them 13 are left, and only 5 of these need neither several hosts nor simulated input.
- **Form controls are the best area.** 470 of 514 stand alone; 131 need simulated typing or clicking.

### The first 3,469

Steps 0 and 1 without frames, popups, workers or features still marked tentative: `dom` 522, `css/selectors` 391, form controls 321, scripts and templates 280, `css/cssom` 244, `navigation-api` 239, `html/webappapis` 193, `css/cssom-view` 191, navigation 172, `html/dom` 115 and others.

- 2,363 of them only use `test()`, which runs at once: no promises, timers or `async`. They are the natural first set.
- 546 use `promise_test`, 489 `async_test`.
- About 2,190 use newer syntax themselves (`let`, `const`, arrows or classes) and about 650 template strings (a word search, so at most), so an engine limited to old JavaScript does not get far.
- 518 ask for layout or computed styles from the script.

## The least that `testharness.js` needs

Found by reading the file and parsing it; **not tried in an engine**.

**To read it.** A parser set to ES2019 refuses it at line 4591 (`??`); ES2020 takes it. Beside ES5 it uses `let` and `const` (37 declarations), arrows, one template string, default and rest parameters, `for of`, one array pattern, short property names, one `async` function with `await`, and `??` twice. It uses no classes, generators, spread, optional chaining or `import`. As it is one file, all of this has to parse even if it never runs. `const`, an arrow and the template string do run, while the file loads (line 1389).

**To load it in a page.** It looks for `document` in the global object and then needs, before the first test:

- `window` and `self` with `addEventListener`, for `load`, `message`, `error` and `unhandledrejection`
- `document.getElementsByTagName`, with `name` and `content` of `<meta>`
- `setTimeout`; `clearTimeout` is used if it is there, and the limit on a test's time needs it
- from the language: closures, prototypes, `Object.create`, `Object.keys`, `call`, `apply`, `bind`, `arguments`, exceptions, array methods, regular expressions, `RegExp` made from a string, and `String.fromCharCode`

**To run one `test()` and report it.**

- `window.parent` has to be the window itself at the top (it loops until that holds), and `window.opener` has to be `null`.
- For a test without a name it reads the function's own text (`toString`) and the page's `<title>`.
- It finishes after the `load` event and one more `setTimeout`.
- It draws a table of results through the DOM unless told not to. `testharnessreport.js` is the file meant for us to replace: `setup({output: false})` and `add_completion_callback` there give the results without that table.

**For the other kinds.** `async_test` needs timers that really run. `promise_test` needs `Promise` and its queue. Simulated input needs `testdriver.js` (3,153 lines) and a file of our own behind it. In the form and cookie folders the calls are above all `Actions` (136 uses), `send_keys` (135), `click` (102), `bless` (77) and `delete_all_cookies` (14).

**Without a page.** If there is no `document` and no worker, it takes itself to be in a plain shell: then it needs a global named `self` and `Promise` at load, but no events or timers, as it has a stand-in for `setTimeout`. That could run some `.any.js` files before the DOM exists. It is a small gain, as test262 covers the language far better.

test262's own helpers, `assert.js` (184 lines) and `sta.js` (28), parse even as ES3, and so do `propertyHelper.js`, `compareArray.js` and `doneprintHandle.js`.

## test262

### How it is organised

By its [INTERPRETING.md](https://github.com/tc39/test262/blob/b0f0d0972a66d8d35665c16edba725889faef15b/INTERPRETING.md):

- A test is one `.js` file with a header in comments: `description`, `flags`, `features`, `includes` (helpers), `negative` (the error expected, and whether at `parse`, `resolution` or `runtime`).
- It runs in a fresh global, once as sloppy code and once as strict, unless a flag says otherwise. `assert.js` and `sta.js` come first.
- The host gives `print` and an object `$262` (new globals, `evalScript`, detaching buffers, threads, garbage collection). Most tests need neither; the async ones report through `print`.
- Files with `_FIXTURE` in the name are parts of other tests (294).

| Folder | Tests | Runs | |
| --- | --- | --- | --- |
| `built-ins` | 23,897 | 47,485 | 4,626 of them `Temporal` |
| `language` | 23,832 | 44,709 | |
| `intl402` | 3,409 | 6,818 | a standard of its own; to be left out by engines without it |
| `staging` | 1,487 | 2,791 | not yet sorted in, mostly Firefox's own tests |
| `annexB` | 1,086 | 1,377 | old behaviour that browsers must have |
| `harness` | 117 | 234 | tests of the helpers |
| All | 53,828 | 103,414 | |

Flags: `generated` 17,107, `async` 5,624, `noStrict` 2,689, `module` 843, `onlyStrict` 680, `raw` 32. Negative: 4,680 at parsing, 40 at running, 34 at linking. 198 different feature tags are in use; 18,675 tests have none. The most used: `Temporal` 6,762, `destructuring-binding` 6,637, `async-iteration` 4,971, `class` 4,916, `generators` 4,129.

### Subsets for a growing engine

The shares come from WPT's copy, which runs each test once (see below for what is wrong with it).

| | Subset | Tests | Runs | Edge | Ladybird |
| --- | --- | --- | --- | --- | --- |
| A | `language` tests that must fail to parse | 4,470 | 8,288 | 99.9% | 100% |
| B | `language` and `built-ins` without any feature tag, no `async` or `module` flag | 15,597 | 29,742 | 99.3% | 99.9% |
| | of them `language` | 5,745 | 10,209 | 98.3% | 99.9% |
| C | all of `language` without features that are still proposals | 23,300 | 43,802 | 99.2% | 99.7% |
| | the same without modules | 22,602 | 43,104 | 99.2% | 99.7% |
| D | `language` and `built-ins` without proposals, `Temporal`, threads and shared memory, and second globals | 41,508 | 79,937 | 99.3% | 99.8% |
| E | D and `annexB` | 42,533 | 81,192 | 99.3% | 99.8% |

- A needs a parser only. An engine that refuses everything passes A, so it has to be counted together with "every other `language` test parses".
- B is not "old JavaScript": tags came later than many tests, and newer ones without a tag can use `let` or arrows. It is a start, not a clean line.
- "Proposals" are the 17 tags that test262's own `features.txt` lists above its standard features.

### Do not use WPT's wrapped copy for the score

WPT now serves test262 as well (53,891 entries of its manifest: 53,828 tests, 43 helper files of test262 and 20 tests of its own). Each test loads `testharness.js` and a frame, and both are more than the engine needs for it. It also runs each test only once. And it loses tests: 906 fail in all seven browsers I compared, 386 of them in `Atomics` and `SharedArrayBuffer`, which a page only has with special headers. V8 passes 275 of the 398 `Atomics` tests on test262.fyi, Edge 27.5% in WPT's copy.

## Shares

### Scripted page tests

Runs for WPT `9145fa2dc4` (2026-12-11, 31 commits before our pin; Ladybird's is at the pin itself). Edge is 159.0.4402.55 on Windows, the same run the earlier milestones are compared with; Chrome 159.0.8154.59, Firefox 162.0, Safari 27.2, Servo 0.9.0 (`7e190feb6`), Flow 7.0.0, Ladybird `0167462bc52`. Percent of tests that pass completely:

| Area | Tests | Edge | Chrome | Firefox | Safari | Ladybird | Servo | Flow |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Sending forms | 47 | 100 | 100 | 95.7 | 93.6 | 85.1 | 83.0 | 34.0 |
| Form controls | 514 | 86.4 | 86.4 | 66.0 | 65.0 | 72.6 | 63.2 | 27.8 |
| Cookies | 89 | 77.5 | 80.9 | 65.2 | 37.1 | 77.5 | 47.2 | 31.5 |
| Navigation and history | 688 | 79.8 | 80.1 | 78.5 | 71.7 | 70.2 | 59.7 | 43.3 |
| `url` | 79 | 62.0 | 62.0 | 60.8 | 97.5 | 98.7 | 70.9 | 74.7 |
| `dom` | 833 | 91.6 | 92.1 | 82.5 | 70.7 | 86.7 | 68.8 | 57.3 |
| `html/dom` | 268 | 84.0 | 84.0 | 84.0 | 76.9 | 75.0 | 58.6 | 47.8 |
| `html/webappapis` | 373 | 92.5 | 92.5 | 92.5 | 86.1 | 91.4 | 83.9 | 77.7 |
| Script element, template, slot | 605 | 93.9 | 93.7 | 85.1 | 70.4 | 84.6 | 81.7 | 63.8 |
| `css/selectors` | 490 | 92.7 | 93.3 | 93.5 | 89.8 | 93.1 | 72.2 | 59.8 |
| All areas counted | 10,170 | 87.7 | 88.0 | 84.1 | 76.4 | 82.5 | 66.1 | 54.9 |
| **The first 3,469** | 3,469 | **92.4** | 92.9 | 90.1 | 83.1 | 90.9 | 72.0 | 59.9 |

A test with 300 checks counts as failed for one of them. By checks instead of tests Edge has 94.3% in `url`, 91.8% in cookies and 95.5% in the first 3,469.

### JavaScript alone

test262.fyi, one computer, newest test262. I read its data files ([index](https://data.test262.fyi/index.json), [built-ins](https://data.test262.fyi/built-ins.json), [versions](https://data.test262.fyi/meta.json)), which change daily, and did not repeat the runs.

| Engine | All (54,111) | `language` (23,987) | `built-ins` (24,008) | `annexB` (1,074) | `intl402` (3,436) |
| --- | --- | --- | --- | --- | --- |
| QuickJS | 53,551 (99.0%) | 23,555 | 23,932 | 1,073 | 3,435 |
| SpiderMonkey (Firefox) | 53,280 (98.5%) | 23,502 | 23,688 | 1,073 | 3,430 |
| V8 (Edge, Chrome) | 52,842 (97.7%) | 23,345 | 23,497 | 1,023 | 3,401 |
| Boa (Rust) | 51,626 (95.4%) | 23,491 | 23,002 | 1,000 | 2,718 |
| Kiesel | 51,304 (94.8%) | 22,808 | 23,620 | 648 | 2,769 |
| QuickJS-NG | 45,130 (83.4%) | 23,545 | 19,024 | 1,038 | 23 |
| XS | 44,002 (81.3%) | 23,511 | 18,793 | 241 | 25 |
| Nova (Rust) | 41,553 (76.8%) | 22,894 | 16,900 | 551 | 26 |

- In `language` all of these are between 95% and 98%. The large differences come from `Temporal` and from `intl402`, not from the language.
- LibJS, Ladybird's engine, shows 0 there that day, which can only be a broken run. In WPT's copy Ladybird passes 97.8% of test262, Edge 97.3%.
- **Servo and Flow are no measure for a small JavaScript engine**: both embed SpiderMonkey ([Servo's Cargo.toml](https://github.com/servo/servo/blob/main/Cargo.toml), [Flow's feature list](https://www.ekioh.com/flow-browser/)). Ladybird's engine is its own.

## The test server

WPT's server (`tools/serve/serve.py`, [documentation](https://web-platform-tests.org/writing-tests/server-features.html)) is a Python program that makes answers by running `.py` files from the checkout, replaces `{{...}}` in files and can delay or cut answers.

| It asks for | Our rule today | Consequence |
| --- | --- | --- |
| Names `web-platform.test` and `not-web-platform.test`, with `www`, `www1`, `www2` and two names outside ASCII, all leading to this computer | only public addresses (decision record 0010) | refused outside test builds |
| `http` on port 8000 and others, `https` on 8443 and 8444, HTTP/2 on 9000 | only port 443, `http` becomes `https` | refused; tests about plain `http` cannot work at all |
| Its own certificate authority, in `tools/certs/` (the present server certificate ends on 2027-11-12) | Windows decides | must never be trusted on a person's computer. WPT's README says the same |
| A name that must not exist | | no problem |
| Python, and running code from the checkout | the repository treats fetched tests as data and runs nothing of them | a new decision |

What we have fits better: in test builds the network process already reaches a server of ours through a named pipe, where every name under `.example` leads to it, with certificates made for each run. That gives several hosts and sites without touching the rules for real use. So:

- For milestone 3, add cookies, forms and redirects to that server.
- For milestone 4, steps 0 and 1 need no server: the runner can hand over files, as the layout test runner does.
- Steps 3 and 4 would need the few most used `.py` answers written again in Rust. That is worth it only once steps 0 and 1 are mostly passed.

Record 0010 says itself that cookies and scripts reopen it, because `Domain` and `SameSite` go by the registrable domain. Tests for that need the public suffix list, which is a source and a licence of its own.

## Licences

- **WPT**: 3-clause BSD ([LICENSE.md](https://github.com/web-platform-tests/wpt/blob/4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b/LICENSE.md)). Tables may be copied if the notice comes along, as the URL and HTML cases here already do. `testharness.js` has no notice of its own in its first lines.
- **test262**: a BSD licence by Ecma ([LICENSE](https://github.com/tc39/test262/blob/b0f0d0972a66d8d35665c16edba725889faef15b/LICENSE)). It says that it gives no rights to patents of others. 577 files in `staging` are in the public domain instead.
- Neither stops us from fetching both at a fixed commit, as the layout tests do, and copying only the tables and lists. For test262 I would copy nothing but the list of tests that must pass.

This is a reading of the texts, not legal advice.

## Options and recommendation (proposals)

### Milestone 3

1. **Tables and pictures (recommended).** Read the cookie, form body and host name tables in unit tests; add the 127 pictures to the layout test runner as a group of their own; write everything about signing in against our own server.
2. Build enough scripting to run the cookie tests. Not possible in this milestone, as it has no scripts.
3. Only tests of our own. Less work, but the odd cases of other browsers would be missed, and the tables are where those are.

Proposed conditions: every cookie and form body row that applies passes, or is listed with the reason; the 127 pictures are reported with a must-pass list and **without a target**, until the first run shows where we start; no percentage for cookies or forms is claimed from WPT.

### Milestone 4

1. **test262 directly, then the first 3,469 (recommended).**
   - A runner of ours for test262, in worker processes with a time limit, like the layout tests.
   - Steps: A with the parser, then B, C and E. `Temporal`, `intl402`, threads, shared memory and proposals stay out and are reported as left out, never as passed.
   - Then `testharness.js`: first the 2,363 tests that only use `test()`, then the rest of the 3,469.
   - Cookies, sending forms and navigation stay with our own server.
2. WPT's own runner and server for everything. It gives figures that compare directly with wpt.fyi, but needs Python, WebDriver, the certificates, and code from the checkout run on our computers.
3. test262 only. It says nothing about pages.

Proposed conditions, for the owner to decide when the first results are known: at least 95% of E (Boa passes 96.8% of these three folders, even with what E leaves out); and for the 3,469 no number before the first run. Servo's 72% shows that a real engine can be far from Edge's 92%. The owner's list of real sites decides, as before.

## Not proven

- Nothing was run. What `testharness.js` needs comes from reading it; the first engine that loads it will show what I missed.
- The needs of each test come from a word search. The 3,469 can contain tests that need more, and a few that need less are missing from it.
- Names of features decide which pictures count, so some of the 127 will need more than their names say, as happened in both earlier milestones.
- The numbers of test262.fyi and wpt.fyi are theirs. Edge's run and our pin are 31 commits apart; 10 of the 3,469 have no result there.
- I did not check how long test262 takes in an interpreter. 81,192 runs (subset E) are many for each pull request; a smaller set for pull requests and all of it at night may be needed.

## The scripts

All were run with Python 3 (`-I`) or Node 24 and only read files. They used a sparse, blobless checkout of WPT, `git checkout` of test262, and the summary files of the runs. Runs on wpt.fyi: Edge 6315685530304512, Chrome 5969252235083776, Firefox 6501703894171648, Safari 4919831938465792, Servo 5167335904903168, Flow 4745031198703616, Ladybird 5069292371181568. `first.py` reads what `count_wpt.py` wrote (`rows2.json`). `controls.py` loads the script of the earlier report on `research/engine-public-tests`, unchanged, as `count_old.py`.

<details>
<summary><code>count_wpt.py</code></summary>

```python
# usage: python -I count_wpt.py WPT_DIR MANIFEST.json.gz RUNS_DIR OUT.json
# Reads files only; runs nothing from the checkout.
import collections, gzip, json, os, posixpath, re, sys
WPT, MAN, RUNS, OUT = sys.argv[1:5]
ENGINES = ["edge", "chrome", "firefox", "safari", "servo", "flow", "ladybird"]
runs = {e: json.load(open(os.path.join(RUNS, e + ".json"), encoding="utf-8")) for e in ENGINES}
items = json.load(gzip.open(MAN))["items"]
def walk(o, pre=""):
    for k, v in o.items():
        p = pre + "/" + k if pre else k
        if isinstance(v, dict): yield from walk(v, p)
        else:
            for x in v[1:]: yield p, x
AREAS = [  # name, prefixes; the first that fits counts
 ("forms: sending", ["html/semantics/forms/form-submission-0/", "html/semantics/forms/form-submission-target/"]),
 ("forms: controls and rules", ["html/semantics/forms/"]),
 ("cookies", ["cookies/"]),
 ("navigation and history", ["html/browsers/browsing-the-web/", "html/browsers/history/", "html/semantics/links/", "html/semantics/document-metadata/"]),
 ("url", ["url/"]),
 ("html/syntax", ["html/syntax/"]),
 ("html/dom", ["html/dom/"]),
 ("html/webappapis", ["html/webappapis/"]),
 ("html: script element, template, slot", ["html/semantics/scripting-1/"]),
 ("html/browsers, the rest", ["html/browsers/"]),
 ("dom", ["dom/"]), ("domparsing", ["domparsing/"]), ("uievents", ["uievents/"]), ("encoding", ["encoding/"]),
 ("console", ["console/"]), ("hr-time", ["hr-time/"]), ("webidl", ["webidl/"]), ("js", ["js/", "ecmascript/"]),
 ("webstorage", ["webstorage/"]), ("xhr", ["xhr/"]), ("fetch", ["fetch/"]), ("FileAPI", ["FileAPI/"]), ("streams", ["streams/"]),
 ("custom-elements", ["custom-elements/"]), ("shadow-dom", ["shadow-dom/"]), ("selection", ["selection/"]), ("cookiestore", ["cookiestore/"]),
 ("navigation-api", ["navigation-api/"]),
 ("css/selectors", ["css/selectors/"]), ("css/cssom", ["css/cssom/"]), ("css/cssom-view", ["css/cssom-view/"]),
]
def area(p):
    for n, ps in AREAS:
        if p.startswith(tuple(ps)): return n
LIB = ("resources/testharness.js", "resources/testharnessreport.js", "resources/testdriver.js", "resources/testdriver-vendor.js",
       "resources/testdriver-actions.js", "resources/check-layout-th.js")
cache = {}
def text(p):
    if p not in cache:
        try:
            b = open(os.path.join(WPT, *p.split("/")), "rb").read()
            t = b.decode("utf-16", "replace") if b[:2] in (b"\xff\xfe", b"\xfe\xff") else b.decode("utf-8", "replace")
            cache[p] = re.sub(r"<!--.*?-->|/\*.*?\*/", " ", t, flags=re.S) if len(t) < 2_000_000 else ""
        except OSError: cache[p] = None
    return cache[p]
REF = re.compile(r"""[\w./%@+~-]+\.(?:sub\.)?(?:js|mjs|html?|xhtml|xht|svg|xml|py|asis|json|css|txt)\b""")
FEATURES = {
 "iframe": r"<i?frame\b|['\"]i?frame['\"]|<object\b|<embed\b|['\"](?:object|embed)['\"]|contentWindow|contentDocument|with_iframe",
 "popup": r"\bwindow\.open\s*\(|(?<![\w.])open\s*\(\s*['\"`/u]|_blank|openWindow|RemoteContext",
 "worker": r"new (?:Shared)?Worker\b|serviceWorker|importScripts|fetch_tests_from_worker",
 "testdriver": r"\btest_driver\b|testdriver\.js",
 "fetch": r"(?<![\w.])fetch\s*\(|self\.fetch|window\.fetch",
 "xhr": r"XMLHttpRequest",
 "promise": r"promise_test|\bPromise\b|\basync\b|\bawait\b",
 "module": r"type=[\"']?module|\bimport\s*\(",
 "idlharness": r"idlharness\.js|idl_test",
 "postMessage": r"postMessage",
}
FEATURES = {k: re.compile(v) for k, v in FEATURES.items()}
HOSTS = re.compile(r"\{\{\s*(?:hosts|domains|host|ports)\b|get-host-info|get_host_info|(?:SECURE|CROSS|SUBDOMAIN|HTTPS?)_\w*ORIGIN|cookie-helper\.sub", re.I)
SECOND = re.compile(r"\{\{\s*(?:hosts\[alt|domains\[|hosts\[\]\[)|get-host-info|get_host_info|CROSS_SITE|SUBDOMAIN|RemoteContext")
PY = re.compile(r"\.py\b|\.asis\b|pipe=")
def closure(p):
    seen, todo, out = {p}, [p], []
    while todo:
        q = todo.pop(); t = text(q)
        if t is None: continue
        out.append((q, t))
        if len(seen) > 60: continue
        if q.endswith((".json", ".txt", ".css", ".py", ".asis")): continue
        for r in set(REF.findall(t)):
            base = "" if r.startswith("/") else posixpath.dirname(q)
            r = posixpath.normpath(posixpath.join(base, r.lstrip("/")))
            if r in seen or r in LIB or r.startswith(".."): continue
            if text(r) is not None: seen.add(r); todo.append(r)
    return out
memo = {}
def traits(p):
    if p in memo: return memo[p]
    c = closure(p); f = set()
    for q, t in c:
        for k, rx in FEATURES.items():
            if rx.search(t): f.add(k)
        if PY.search(t) or q.endswith((".py", ".asis")): f.add("python")
        if HOSTS.search(t): f.add("hosts")
        if SECOND.search(t): f.add("second site")
        if ".sub." in q: f.add("sub")
        if os.path.exists(os.path.join(WPT, *(q + ".headers").split("/"))) or os.path.exists(os.path.join(WPT, *(q + ".sub.headers").split("/"))) or os.path.exists(os.path.join(WPT, *posixpath.dirname(q).split("/"), "__dir__.headers")): f.add("headers")
    memo[p] = f
    return f
rows = []
for typ in ("testharness", "reftest", "crashtest", "manual", "visual", "wdspec", "print-reftest"):
    for p, x in walk(items.get(typ, {})):
        a = area(p)
        if not a: continue
        url = "/" + (x[0] or p); f = set(traits(p)); ex = x[-1]
        if typ == "testharness":
            f.discard("testdriver")
            if ex.get("testdriver"): f.add("testdriver")
            if re.search(r"\.any\.(worker|sharedworker|serviceworker|worker-module|sharedworker-module|serviceworker-module|shadowrealm\S*)\.|\.worker\.html|\.(https\.)?any\.[\w-]*worker", url) or p.endswith(".worker.js"): f.add("in worker")
            if re.search(r"\.any\.js$|\.window\.js$|\.worker\.js$", p): f.add("wrapper")
        if ".https." in url or "wpt_flags=https" in url or ".serviceworker" in url: f.add("https")
        if ".h2." in url or "wpt_flags=h2" in url: f.add("h2")
        if ".tentative" in url or "/tentative/" in url: f.add("tentative")
        if "optional" in url: f.add("optional")
        rows.append((typ, a, p, url, sorted(f)))
json.dump(rows, open(OUT, "w"))
def rung(f):
    f = set(f)
    if f & {"testdriver"}: return "5 testdriver"
    if "h2" in f or "hosts" in f or "second site" in f: return "4 several hosts or h2"
    if f & {"python", "sub", "headers"}: return "3 answers made by the server"
    if "https" in f: return "2 files, over https"
    if "wrapper" in f: return "1 files and a made wrapper"
    return "0 files"
if __name__ == "__main__":
    by = collections.defaultdict(collections.Counter)
    for t, a, p, u, f in rows: by[a][t] += 1
    print("== tests by type"); 
    for n, _ in AREAS: print(n, dict(by[n]))
    print("== testharness by rung; then [no iframe/popup/worker]")
    tot = collections.Counter(); totn = collections.Counter()
    for n, _ in AREAS:
        c, m, ft = collections.Counter(), collections.Counter(), collections.Counter()
        for t, a, p, u, f in rows:
            if t == "testharness" and a == n:
                r = rung(f); c[r] += 1; tot[r] += 1
                for k in f: ft[k] += 1
                if not set(f) & {"iframe", "popup", "worker", "in worker"}: m[r] += 1; totn[r] += 1
        print(n, sum(c.values()), "|", " ".join(f"{k[0]}:{c[k]}({m[k]})" for k in sorted(c)), "| alone", sum(m.values()), "|", dict(ft.most_common()))
    print("all", sum(tot.values()), sorted(tot.items()), sorted(totn.items()))

    def share(e, rs):
        ok = part = miss = 0
        for t, a, p, u, f in rs:
            r = runs[e].get(u)
            if r is None: miss += 1; continue
            if t == "testharness":
                if r["s"] == "O" and r["c"][1] and r["c"][0] == r["c"][1]: ok += 1
                if r["c"][1]: part += r["c"][0] / r["c"][1]
            elif r["s"] == "P": ok += 1; part += 1
        n = len(rs) or 1
        return f"{100*ok/n:.1f}/{100*part/n:.1f}" + (f" (-{miss})" if miss else "")
    print("== share: fully passed % / average subtest % (tests without a result)")
    print("area", "tests", *ENGINES)
    th = [r for r in rows if r[0] == "testharness"]
    for n, _ in AREAS:
        rs = [r for r in th if r[1] == n]; print(n, len(rs), *[share(e, rs) for e in ENGINES], sep=" | ")
    print("all", len(th), *[share(e, th) for e in ENGINES], sep=" | ")
    for lab, test in (("rung 0, no iframe popup worker", lambda f: rung(f)[0] == "0" and not set(f) & {"iframe", "popup", "worker", "in worker", "tentative"}),
                      ("rung 0-1, same", lambda f: rung(f)[0] in "01" and not set(f) & {"iframe", "popup", "worker", "in worker", "tentative"})):
        rs = [r for r in th if test(r[4])]; print(lab, len(rs), *[share(e, rs) for e in ENGINES], sep=" | ")
    rs = [r for r in rows if r[0] == "reftest" and r[1].startswith("forms")]; print("form reftests", len(rs), *[share(e, rs) for e in ENGINES], sep=" | ")
```

</details>

<details>
<summary><code>first.py</code></summary>

```python
import json, collections, re, os
rows = json.load(open("rows2.json")); C = collections.Counter
bad = {"iframe","popup","worker","in worker","tentative","testdriver","h2","hosts","second site","python","sub","headers","https"}
s = [r for r in rows if r[0]=="testharness" and not set(r[4]) & bad]
print(len(s), "without promise/async", sum("promise" not in r[4] for r in s), "and no fetch/xhr/module/idl", sum(not set(r[4]) & {"promise","fetch","xhr","module","idlharness"} for r in s))
c = C(); areas = C(); t0 = C()
for r in s:
    t = open(os.path.join("wpt", *r[2].split("/")), encoding="utf-8", errors="replace").read(); k = []
    for n, x in (("async_test", r"\basync_test\s*\("), ("promise_test", r"\bpromise_test\s*\("), ("single or explicit done", r"single_test|explicit_done"), ("timers", r"setTimeout|step_timeout|requestAnimationFrame"), ("layout read", r"offset(Width|Height|Top|Left)|getBoundingClientRect|getComputedStyle|client(Width|Height)"), ("innerHTML", r"innerHTML"), ("arrow/let/const/class", r"=>|\blet\b|\bconst\b|\bclass\s+\w+\s*(extends|\{)"), ("template string", r"`")):
        if re.search(x, t): c[n] += 1; k.append(n)
    if not {"async_test","promise_test","single or explicit done","timers"} & set(k) and "promise" not in r[4]: t0["sync only"] += 1; areas[r[1]] += 1
print(c, t0); print(areas.most_common())
print("by area", C(r[1] for r in s).most_common())
```

</details>

<details>
<summary><code>complete.py</code> (is every file the count reads there; <code>tree.txt</code> is <code>git ls-tree -r --name-only HEAD</code>)</summary>

```python
import json, os, re, posixpath, collections, importlib.util, sys
tree = set(open("tree.txt", encoding="utf-8").read().split("\n"))
src = open("scripts/count_wpt.py").read().split("\nmemo = {}")[0]
sys.argv = ["x", "wpt", "manifest.json.gz", "runs", "none"]
g = {}; exec(src, g)
rows = json.load(open("rows2.json"))
on = lambda p: os.path.exists(os.path.join("wpt", *p.split("/")))
ps = {r[2] for r in rows}
print("test files", len(ps), "not on disk", [p for p in ps if p in tree and not on(p)][:5], sum(not on(p) for p in ps))
miss = collections.Counter(); who = collections.defaultdict(set)
for p in {r[2] for r in rows if r[0] == "testharness"}:
    for q, t in g["closure"](p):
        if q.endswith((".json", ".txt", ".css", ".py", ".asis")): continue
        for r in set(g["REF"].findall(t)):
            n = posixpath.normpath(posixpath.join("" if r.startswith("/") else posixpath.dirname(q), r.lstrip("/")))
            if n in tree and not on(n): miss[n] += 1; who[n].add(p)
print("helpers in the tree but not on disk", len(miss), collections.Counter("/".join(m.split("/")[:2]) for m in miss).most_common(40)); print("tests touched", len(set().union(*who.values())) if who else 0)
```

</details>

<details>
<summary><code>controls.py</code></summary>

```python
# usage: python -I controls.py WPT_DIR MANIFEST.json.gz all-properties.en.json features.rs count_old.py
# Uses the earlier research's script (count_old.py, unchanged) for reading pages and the milestone lists of our runner (features.rs).
import collections, re, sys
WPT, MAN, PROPS, RS, OLD = sys.argv[1:6]
sys.argv = [OLD, WPT, MAN, PROPS]
ns = {"__name__": "old"}; exec(compile(open(OLD, encoding="utf-8").read(), OLD, "exec"), ns)
src = open(RS, encoding="utf-8").read()
def groups(name):
    body = re.search(r"const %s: Groups = &\[(.*?)\n\];" % name, src, re.S).group(1)
    body = re.sub(r"//.*", "", body); out = set()
    for pre, names in re.findall(r'\(\s*"([^"]*)",\s*"((?:[^"\\]|\\.|\\\n)*)",?\s*\)', body, re.S):
        for n in re.sub(r"\\\n\s*", "", names).split():
            for s in (["top", "right", "bottom", "left"] if "-%" in n else [""]): out.add(pre + n.replace("-%", "-" + s))
    return out
m1, m2 = groups("MILESTONE_1"), groups("MILESTONE_2"); m2 |= m1
IGN = {"text", "attr:style", "x:headers", "xml", "xml:cdata", "xml:selfclose", "xml:prefix"}
tests = ns["nojs"]; need = lambda t: {x for x in t["tok"] if not x.startswith("note:")} - IGN
print("script-free", len(tests), "m1", sum(need(t) <= m1 for t in tests), "m2", sum(need(t) <= m2 for t in tests))
CONTROLS = {"el:" + x for x in "form input button select option optgroup textarea fieldset legend label output datalist meter progress".split()}
PSEUDO = {"pseudo:" + x for x in "enabled checked disabled required optional read-only read-write placeholder-shown default indeterminate valid invalid in-range out-of-range focus focus-within focus-visible placeholder user-valid user-invalid autofill".split()}
has = [t for t in tests if t["tok"] & CONTROLS]
print("script-free with a form element", len(has), collections.Counter("/".join(t["path"].split("/")[:3]) for t in has).most_common(40))
new = [t for t in has if need(t) <= m2 | CONTROLS | PSEUDO]
already = [t for t in has if need(t) <= m2]
print("need only milestone 2 + form elements + their states", len(new), "already in milestone 2", len(already))
print(collections.Counter("/".join(t["path"].split("/")[:3]) for t in new).most_common(40))
print("by element", collections.Counter(x for t in new for x in t["tok"] & CONTROLS).most_common())
what = collections.Counter(x for t in has for x in need(t) - m2 - CONTROLS - PSEUDO); print("what else the rest needs", what.most_common(25))
import gzip, json, os
RUNS = os.path.join(os.path.dirname(MAN), "runs")
for e in ["edge", "chrome", "firefox", "safari", "servo", "flow", "ladybird"]:
    d = json.load(open(os.path.join(RUNS, e + ".json"), encoding="utf-8"))
    print(e, sum(d.get("/" + t["path"], {}).get("s") == "P" for t in new), len(new))
c = [p for p, v in ns["walk"](ns["items"]["crashtest"], "") if p.startswith(("html/semantics/forms", "html/rendering/widgets"))]
print("crash tests, forms", len(c), "script-free", sum(not ns["page"](p)[1] for p in c))
```

</details>

<details>
<summary><code>count_262.py</code></summary>

```python
# usage: python -I count_262.py TEST262_DIR MANIFEST.json.gz RUNS_DIR
# Reads files only; runs nothing from the checkout.
import collections, gzip, json, os, re, sys
T, MAN, RUNS = sys.argv[1:4]
ENGINES = ["edge", "chrome", "firefox", "safari", "servo", "flow", "ladybird"]
runs = {e: json.load(open(os.path.join(RUNS, e + ".json"), encoding="utf-8")) for e in ENGINES}
def listed(meta, key):
    m = re.search(r"^%s:[ \t]*\[(.*?)\]" % key, meta, re.M | re.S)
    if m: return [x.strip() for x in m.group(1).replace("\n", " ").split(",") if x.strip()]
    m = re.search(r"^%s:[ \t]*\n((?:[ \t]*-[ \t]*.+\n?)+)" % key, meta, re.M)
    return [x.strip().lstrip("-").strip() for x in m.group(1).strip().split("\n")] if m else []
tests, fixtures, nometa = [], 0, 0
for d, _, fs in os.walk(os.path.join(T, "test")):
    for f in fs:
        if not f.endswith(".js"): continue
        if "_FIXTURE" in f: fixtures += 1; continue
        p = os.path.relpath(os.path.join(d, f), os.path.join(T, "test")).replace(os.sep, "/")
        s = open(os.path.join(d, f), encoding="utf-8", errors="replace", newline="").read().replace("\r\n", "\n").replace("\r", "\n")
        m = re.search(r"/\*---(.*?)---\*/", s, re.S)
        if not m: nometa += 1; meta = ""
        else: meta = m.group(1)
        flags = set(listed(meta, "flags")); ph = re.search(r"^\s+phase:\s*(\w+)", meta, re.M)
        tests.append(dict(p=p, flags=flags, feat=set(listed(meta, "features")), inc=listed(meta, "includes"), neg=ph.group(1) if ph and re.search(r"^negative:", meta, re.M) else None))
N = len(tests); print("tests", N, "fixtures", fixtures, "without metadata", nometa)
single = {"onlyStrict", "noStrict", "module", "raw"}
runs_n = lambda t: 1 if t["flags"] & single else 2
print("runs", sum(map(runs_n, tests)))
top = lambda t: t["p"].split("/")[0]
print("folders", collections.Counter(map(top, tests)).most_common(), "runs", dict(sum((collections.Counter({top(t): runs_n(t)}) for t in tests), collections.Counter())) if N < 100 else "")
c = collections.Counter()
for t in tests: c[top(t)] += runs_n(t)
print("runs by folder", dict(c))
print("second level", [(k, v) for k, v in collections.Counter("/".join(t["p"].split("/")[:2]) for t in tests).most_common(60)])
print("flags", collections.Counter(f for t in tests for f in t["flags"]).most_common())
print("negative", collections.Counter(t["neg"] for t in tests))
print("no feature tag", sum(not t["feat"] for t in tests))
fc = collections.Counter(f for t in tests for f in t["feat"]); print("feature tags used", len(fc), fc.most_common(70))
print("includes", collections.Counter(i for t in tests for i in t["inc"]).most_common(25), "no include", sum(not t["inc"] for t in tests))
# wpt.fyi
def share(ts):
    out = []
    for e in ENGINES:
        ok = miss = 0
        for t in ts:
            b = "/third_party/test262/test/" + t["p"][:-3]; r = None
            for s in (".test262.html", ".test262.strict.html", ".test262-module.html"):
                r = runs[e].get(b + s)
                if r: break
            if r is None: miss += 1
            elif r["s"] == "O" and r["c"][1] and r["c"][0] == r["c"][1]: ok += 1
        out.append(f"{100 * ok / max(1, len(ts)):.1f}" + (f"(-{miss})" if miss else ""))
    return out
txt = open(os.path.join(T, "features.txt"), encoding="utf-8").read()
prop, std = txt.split("## Standard language features")[0], txt.split("## Standard language features")[1]
names = lambda s: {l.split("#")[0].strip() for l in s.split("\n") if l.split("#")[0].strip()}
prop, std = names(prop), names(std); print("proposal flags", len(prop), sorted(prop)); print("standard flags", len(std))
MODERN = {"Temporal", "Atomics", "SharedArrayBuffer", "Atomics.waitAsync", "Atomics.pause", "ShadowRealm", "IsHTMLDDA", "cross-realm", "CanBlockIsFalse"}
main = [t for t in tests if top(t) in ("language", "built-ins")]
sets = [("all", tests)] + [(k, [t for t in tests if top(t) == k]) for k in ("language", "built-ins", "annexB", "intl402", "staging", "harness")]
sets += [
 ("Temporal tag, all folders", [t for t in tests if "Temporal" in t["feat"]]),
 ("A parse errors: negative phase parse, language", [t for t in tests if t["neg"] == "parse" and top(t) == "language"]),
 ("B language + built-ins, no feature tag, no async or module flag", [t for t in main if not t["feat"] and not t["flags"] & {"async", "module"}]),
 ("  of them language", [t for t in main if not t["feat"] and not t["flags"] & {"async", "module"} and top(t) == "language"]),
 ("C language, standard features only", [t for t in main if top(t) == "language" and not t["feat"] & prop]),
 ("  of them without module", [t for t in main if top(t) == "language" and not t["feat"] & prop and "module" not in t["flags"]]),
 ("D language + built-ins without proposals, Temporal, threads, other realms", [t for t in main if not t["feat"] & (prop | MODERN)]),
 ("E D + annexB", [t for t in tests if top(t) in ("language", "built-ins", "annexB") and not t["feat"] & (prop | MODERN)]),
]
for n, s in sets: print(n, "|", len(s), "| runs", sum(map(runs_n, s)), "|", " | ".join(share(s)))
g = collections.defaultdict(list)
for t in main: g["/".join(t["p"].split("/")[:2])].append(t)
for k, s in sorted(g.items(), key=lambda x: -len(x[1]))[:30]: print("  ", k, len(s), " ".join(share(s)))
```

</details>

<details>
<summary><code>tables.js</code></summary>

```js
// usage: node --expose-internals scripts/tables.js WPT_DIR
// Parses the scripts of some tests with Node's own copy of acorn and counts rows of data. Runs nothing from the checkout.
const acorn = require('internal/deps/acorn/acorn/dist/acorn'), walk = require('internal/deps/acorn/acorn-walk/dist/walk');
const fs = require('fs'), path = require('path'), root = process.argv[2];
function files(d) { return fs.readdirSync(path.join(root, d), {withFileTypes: true}).flatMap(e => e.isDirectory() ? files(d + '/' + e.name) : [d + '/' + e.name]); }
function scripts(f) {
  const t = fs.readFileSync(path.join(root, f), 'utf8');
  if (f.endsWith('.js')) return [t];
  return [...t.matchAll(/<script(?![^>]*\bsrc=)[^>]*>([\s\S]*?)<\/script>/gi)].map(m => m[1]);
}
function lit(n) { // a value written out in full
  switch (n && n.type) {
    case 'Literal': return !n.regex;
    case 'TemplateLiteral': return n.expressions.length === 0;
    case 'ArrayExpression': return n.elements.every(lit);
    case 'ObjectExpression': return n.properties.every(p => lit(p.value));
    case 'UnaryExpression': return lit(n.argument);
    case 'BinaryExpression': return n.operator === '+' && lit(n.left) && lit(n.right);
    case 'Identifier': return n.name === 'undefined';
  } return false;
}
const isFile = n => n && n.type === 'NewExpression';
function rows(f, keys, call) {
  let full = 0, other = 0, file = 0;
  for (const s of scripts(f)) {
    let ast; try { ast = acorn.parse(s, {ecmaVersion: 'latest', sourceType: 'script', allowAwaitOutsideFunction: true}); } catch (e) { console.log('  cannot parse', f, e.message); continue; }
    walk.full(ast, n => {
      if (n.type === 'ObjectExpression') {
        const p = Object.fromEntries(n.properties.filter(p => p.key).map(p => [p.key.name ?? p.key.value, p.value]));
        if (!keys.every(k => k in p)) return;
        if (keys.every(k => lit(p[k]))) full++; else if (Object.values(p).some(isFile)) file++; else other++;
      } else if (call && n.type === 'CallExpression' && call.includes(n.callee.name) && n.arguments.length > 1 && n.arguments[0].type !== 'MemberExpression' && !(n.arguments[0].type === 'Identifier')) {
        if (lit(n.arguments[0]) && lit(n.arguments[1])) full++; else other++;
      }
    });
  }
  return {full, other, file};
}
function report(title, list, keys, call) {
  const sum = {full: 0, other: 0, file: 0}; console.log('==', title);
  for (const f of list) { const r = rows(f, keys, call); if (r.full + r.other + r.file) { console.log(' ', f, JSON.stringify(r)); for (const k in sum) sum[k] += r[k]; } }
  console.log('  sum', JSON.stringify(sum));
}
report('cookies', files('cookies').filter(f => /\.(html|js)$/.test(f) && !/cookie-test\.js/.test(f)), ['cookie', 'expected'], ['httpCookieTest', 'domCookieTest', 'httpRedirectCookieTest']);
const sub = 'html/semantics/forms/form-submission-0/';
report('form bodies', files('html/semantics/forms/form-submission-0').filter(f => /\.(html|js)$/.test(f) && !/helper/.test(f)), ['name', 'value', 'expected']);
report('form markup', files('html/semantics/forms').filter(f => /\.(html|js)$/.test(f)), ['input', 'output']);
report('form markup, expected', files('html/semantics/forms').filter(f => /\.(html|js)$/.test(f)), ['input', 'expected']);
report('meta refresh', files('html/semantics/document-metadata/the-meta-element').filter(f => /\.html$/.test(f)), ['input', 'expected']);
```

</details>

<details>
<summary><code>harness.js</code></summary>

```js
// usage: node --expose-internals scripts/harness.js FILE...
// Parses files (never runs them) and lists the syntax and the global names they use.
const acorn = require('internal/deps/acorn/acorn/dist/acorn'), walk = require('internal/deps/acorn/acorn-walk/dist/walk'), fs = require('fs');
for (const f of process.argv.slice(2)) {
  const s = fs.readFileSync(f, 'utf8'); let min;
  for (const v of [3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]) { try { acorn.parse(s, {ecmaVersion: v}); min = v; break; } catch (e) { if (v < 13) console.log('   not as', v, e.message, JSON.stringify(s.split('\n')[e.loc.line - 1].trim().slice(0, 70))); } }
  const ast = acorn.parse(s, {ecmaVersion: 'latest', locations: true}); const c = {}, add = (k, n) => { (c[k] ||= []).push(n.loc.start.line); };
  walk.full(ast, n => {
    add(n.type, n);
    if (/Function/.test(n.type)) { if (n.async) add('async function', n); if (n.generator) add('generator', n);
      for (const p of n.params) { if (p.type === 'AssignmentPattern') add('default parameter', n); if (p.type === 'RestElement') add('rest parameter', n); if (/ObjectPattern|ArrayPattern/.test(p.type)) add('destructured parameter', n); } }
    if (n.type === 'VariableDeclaration') add(n.kind, n);
    if (n.type === 'Property' && n.kind !== 'init') add('getter/setter in object', n);
    if (n.type === 'Property' && n.computed) add('computed key', n);
    if (n.type === 'Property' && n.shorthand) add('shorthand key', n);
    if (n.type === 'Literal' && n.regex) add('regex', n);
    if (n.type === 'BinaryExpression' && /^(in|instanceof|\*\*)$/.test(n.operator)) add(n.operator, n);
    if (n.type === 'LogicalExpression' && n.operator === '??') add('??', n);
    if (n.type === 'ClassDeclaration' && n.superClass) add('extends', n);
    if (n.type === 'MemberExpression' && n.object.type === 'Identifier' && /^(document|window|self|navigator|location|performance|Object|Array|Reflect|JSON|Symbol|Promise|Math|Number|String|Date|global_scope)$/.test(n.object.name) && n.property.name && !n.computed) add('. ' + n.object.name + '.' + n.property.name, n);
    if (n.type === 'NewExpression' && n.callee.name) add('new ' + n.callee.name, n);
  });
  console.log('==', f, 'lines', s.split('\n').length, 'parses as ES', min);
  for (const k of Object.keys(c).sort()) console.log('  ', k, c[k].length, c[k].slice(0, 6).join(','));
}
```

</details>
