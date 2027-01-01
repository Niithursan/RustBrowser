# How to build a JavaScript engine in safe Rust, how large it is and how fast

Research for issue [#361](https://github.com/Niithursan/RustBrowser/issues/361), 2027-01-01. Everything under "Recommendation" and "Order of work" is a proposal, not a decision.

## Short answer

1. **It can be built without `unsafe`.** One engine shows it: ViperJS forbids `unsafe`, uses no library, and passes 86% of the public JavaScript tests by its own count. Every other Rust engine we counted uses `unsafe` in hundreds of places, mostly for its collector and for packing values.
2. **Size: about 45,000 to 80,000 lines [E]** for a language that real pages can use, without `Intl` and `Temporal` and without the connection to the document. ViperJS has about 45,000 lines without its Unicode tables. Our engine's own code (`engine/src`) has 50,000 today, so this is about as much code again.
3. **Design we propose:** compile to register bytecode, run it with frames of our own, keep objects in one numbered table per kind (the scheme of our node table), and collect with one tracing collector that never moves anything.
4. **Speed on tight loops: 7 to 27 times slower than V8 with its compiler** in our small test, and mostly as fast as V8 without it. That is the best case: a complete young engine will be slower. On most parts of a common benchmark, Boa was another 4 to 19 times slower than V8 without its compiler in early 2026; Nova was up to 28 times slower.
5. **Speed on ordinary pages: far smaller differences.** Code that runs once, as most code does while a page loads, took 1.3 times as long without the compiler in our test. Microsoft saw page loads about 17% slower on average where they became slower at all. We found no loading times of real pages in a young safe Rust interpreter.
6. **The largest gain is safety.** The machine code that compilers make while a page runs cannot be checked by any language. Without a compiler and without `unsafe`, a mistake gives a wrong value or ends the page instead of corrupting memory. What is left is mostly scripts that use up time or memory.

## How to read the numbers

- **[M] measured** here. How is described in "Our own test".
- **[S] from a source** that is linked. We did not build or run any of these engines.
- **[E] estimate** or reasoning of ours.

Source code was read at the commits listed at the end. "Lines" are lines of code without blank lines, comments and tests, counted by our own script, so they differ from counts published elsewhere.

"The public tests" are [test262](https://github.com/tc39/test262), the official test suite of the language.

## Size, time and conformance

| Engine | Language, start | Lines [M] | `unsafe` blocks [M] | Public tests, 2027-01-01 [S] | Core language, May 2026 [S] | How it runs code [S] |
|---|---|---|---|---|---|---|
| ViperJS | Rust, 2026-07 | 90,550, half of it Unicode tables | 0 | 86.4% by its own count | not listed | stack bytecode |
| Brimstone | Rust, 2022 | 94,557 | 213 | not listed | 97.5% | register bytecode |
| Nova | Rust, 2022 | 115,962, parser not included | 974 | 76.8% | 93.2% | stack bytecode |
| Boa | Rust, 2018 | 131,158 | 332 | 95.4% | 99.6% | register bytecode since 2025 |
| jsse | Rust, 2026-01 | 209,884 | 201 | not listed | 99.9% | walks the tree |
| Yavashark | Rust, 2024 | 239,696 | 369 | not listed | 75.3% | walks the tree |
| goja | Go, 2016 | 50,320 | not counted | not listed | 79.3% (March 2026) | stack bytecode |
| Duktape | C, 2013 | 67,173 | does not apply | not listed | 41.6% (build of 2024) | register bytecode |
| JerryScript | C, 2014 | 96,605 | does not apply | not listed | 90.0% | stack bytecode |
| QuickJS | C, public since 2019-07 | 176,034 raw lines with tables | does not apply | 99.0% | 99.4% | stack bytecode |
| Hermes | C++, public since 2019 | 235,086 with a compiler for machine code | does not apply | 41.7% (2026-11-11) | 90.2% | register bytecode |
| LibJS (Ladybird) | C++, now largely Rust, 2020 | 252,696 with a compiler for machine code | 953 | 98.5% (2026-11-10) | 99.4% | register bytecode |
| V8, for comparison | C++ | not counted | does not apply | 97.7% | not looked up | bytecode and compilers |

Sources: the daily results of [test262.fyi](https://test262.fyi/) ([data](https://data.test262.fyi/index.json), 54,111 tests on 2027-01-01); "core language" is the share without proposals, `Intl`, old browser behaviour and staging tests, from the [JavaScript engines zoo](https://github.com/ivankra/javascript-zoo/tree/a17d4e0aabe52719fab1074f4b566d16d08a563c/engines) (41,549 tests); ViperJS from its [README](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/README.md) (each test in both modes, 93,161 runs, so the share cannot be compared exactly).

Traps in these numbers:

- **The total depends on two large additions.** `Temporal` alone has 4,628 tests and `Intl` 3,436. QuickJS rose from 82% to 97% in one day of October 2026, when a version with both was first measured. An engine without both can reach about 85%.
- **Hermes' two figures** come from different builds and ways of running the tests. We did not find out why they are so far apart.
- **LibJS' newest figure** is from November because its later runs in that data are broken (0 passed).

### What the time of others says

Two kinds of project must be kept apart:

- **Written at the pace of people.** Boa began in 2018, passed 69% in September 2023, 83% in May 2024, 92% in April 2025 and 95% now ([history](https://data.test262.fyi/history.json)), with 336 contributors and 4,072 commits. Nova went from nothing in May 2024 to 77% in January 2026 and has stayed there. Brimstone is the work of one person: 1,341 commits since November 2022.
- **Written by software agents.** jsse says that no person touched its code; its repository began on 2026-01-27, and the zoo measured 99.9% of all tests on 2026-05-21. ViperJS has 556 commits from 2026-07-27 to 2026-11-01; whether people or agents wrote it is not stated clearly.

So the public tests are a usable target to work against. They say little about speed: jsse walks the syntax tree, and the two tree-walking Rust engines that the zoo measured are the slowest Rust engines there.

### What takes the space

| Part | ViperJS | Brimstone | Boa |
|---|---|---|---|
| Reading source (parser, tree) | 8,933 | 14,817 | 31,410 |
| Compiling and running bytecode | 12,992 | 18,552 | 17,812 |
| Objects and collector | 3,902 (heap) | 2,021 (collector) | 12,321 |
| Regular expressions | 1,885 | 4,825 | library |
| Built-in objects | 14,526 | 29,634 | 40,966 with `Temporal` and `Intl` |

All [M]. Built-in objects are the largest part everywhere. The interpreter loop is small.

By number of tests, the largest areas are `Temporal` 4,628, `Object` 3,415, `Array` 3,094, `RegExp` 1,897, typed arrays 2,197, `String` 1,238, `Promise` 736, iterators 723 and `Date` 614 ([data](https://data.test262.fyi/built-ins.json)).

## What the Rust engines use `unsafe` for

- **Boa**: 83 of 332 blocks in the collector, 65 in strings, 81 in built-in objects (mostly raw bytes of `ArrayBuffer`), 24 for packing values into 8 bytes [M].
- **Nova**: 974 blocks. Many do not touch raw memory: Nova marks functions `unsafe` to make its own rules about handles visible [M]. Its objects are numbers into tables, as ours would be ([README](https://github.com/trynova/nova/blob/726b174175abf2382c3d119fa768057553e69fab/README.md)).
- **Brimstone**: 213 blocks, mostly its moving collector, which its [README](https://github.com/Hans-Halverson/brimstone/blob/3688945d79de34d3a6d01e76894a62d5a5848680/README.md) itself warns about.
- **ViperJS**: none, enforced by [`forbid(unsafe_code)`](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/src/lib.rs#L20).

No case we looked at needs `unsafe` to be correct. It buys speed or memory. Packing a value into 8 bytes does not need it either: our test does so with `f64::to_bits` and `f64::from_bits`, which are safe functions, although ViperJS' notes say otherwise.

## Ways to run code

| | Tree walking | Stack bytecode | Register bytecode |
|---|---|---|---|
| Time for one pass of a small loop [M] | 30 to 66 ns | 20 to 24 ns | 9 to 11 ns |
| Recursion in Rust | as deep as the page's code | none | none |
| Can stop at any instruction | hard | easy | easy |
| Generators and `await` | hard | keep the frame | keep the frame |
| Compiler | none | simplest | must give out registers |

- Our two loops were not tuned equally (the register version checks its bounds once for a whole frame, the stack version at every access), so the factor of two is too kind to registers. Better evidence: a study with Java found that registers need 47% fewer instructions and 32% less time when each instruction goes through a `switch` ([Shi and others, 2005](https://usenix.org/legacy/events/vee05/full_papers/p153-yunhe.pdf)) [S]. Safe Rust has only that kind of dispatch, so fewer instructions count for more [E].
- Boa moved from stack to registers in [February 2025](https://github.com/boa-dev/boa/pull/3798). Its authors found the compiler easier to follow afterwards, but the change itself made it 1% to 3% **slower**, because copying a value there also counts references [S]. Values that are plain numbers do not have that cost.
- QuickJS is the other side: a stack machine, chosen for its simplicity ([manual](https://github.com/bellard/quickjs/blob/f0fd61a8dcbd85ab6cacd6fb48bef919c0bb6930/doc/quickjs.texi#L923)), and 4 to 5 times as fast as Boa. Good work everywhere else matters more than this choice [E].
- **Tree walking is ruled out by our own rules.** Code that walks something the page controls must not recurse (decision record 0004), and the page program must answer messages every few milliseconds.

Calls between JavaScript functions need no Rust recursion. Built-in functions that call back into scripts (`sort`, `replace`, getters, `toString`) do, unless they are written as steps. ViperJS allows 10,000 frames but only 200 such [re-entries](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/decisions/DR-0011-coercion-re-enters-the-interpreter-and-is-bounded.md) [S].

## Values and objects as numbers into tables

A value would be undefined, null, true or false, a number, or the kind and number of a string, symbol, object or big integer.

What it costs [M]:

| | Time |
|---|---|
| Follow a link to another object, 1,000 objects in order | 1.7 ns unchecked generation, 2.0 ns checked |
| The same, 1,000 objects in mixed order | 3.9 and 4.0 ns |
| The same, 1,000,000 objects in mixed order | 85 ns either way: waiting for memory |

- **Checking the generation is nearly free.** Every read also checks the table's bounds.
- **8 or 16 bytes per value.** With 8 bytes, the register programs took between 11% more and 23% less time than with 16, and an object with four properties needed 96 instead of 128 bytes. The price is a generation of 16 bits inside values instead of 32; a slot whose counter is used up is then never used again.
- **A stale number** finds nothing, as with nodes. ViperJS met this while building its collector: missed objects showed as `undefined`, never as a crash ([DR-0023](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/decisions/DR-0023-the-interpreter-may-collect-and-only-where-it-owns-every-value.md)) [S].
- **`Rc` is out** for the reasons in decision record 0004. Boa's maintainers measured what counting costs: without it, scripts score [10% to 18% higher](https://github.com/boa-dev/boa/issues/5567) [S].

## Collecting memory without `unsafe`

Mark and sweep over tables needs no `unsafe`: a list of work, a mark for each slot, and a list of free slots.

One whole collection [M], objects with three links each, pointing anywhere:

| Objects | All alive | 9 of 10 dead |
|---|---|---|
| 10,000 | 0.2 ms | 0.1 ms |
| 100,000 | 2.9 ms | 0.8 ms |
| 1,000,000 | 78 ms | 13 ms |

The earlier report measured 6 ms for 1,000,000 nodes, but in the best order for the processor. Real links point anywhere.

- **Pauses.** Ordinary pages stay within a few milliseconds if they have up to about 100,000 objects [E]. A page near our memory limit could hold several million, so a whole collection could take over half a second [E]. Marking must therefore be able to work in pieces, like everything else in the page program. That needs one more check at every write to an object (a "write barrier"), which tables can do safely. We did not measure it.
- **A second core does not help easily.** Hermes collects [beside the running script](https://github.com/facebook/hermes/blob/791bfaeb00cc317413a1350aa4afa0704ed17953/doc/Hades.md) and also has a mode that works in pieces [S]. Two threads changing the same tables is what safe Rust forbids, so only marking while the script stands still could be shared [E].
- **Moving objects together** is not worth it at first. Nova does it, and has to make every number held in Rust code wrong at that moment. ViperJS [decided against it](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/decisions/DR-0019-a-swept-slot-is-reused-and-a-handle-carries-a-generation.md) for that reason [S].

### When may it run?

This is the hard part: the collector must know every object that Rust code still holds.

| Option | For | Against |
|---|---|---|
| Only between tasks | no value is held by Rust code, nothing to get wrong | one long script can fill the memory before it ends |
| Also between instructions, while no built-in function is running | the interpreter's own registers hold everything | a long `sort` with a callback cannot collect |
| Anywhere | memory is freed soonest | every built-in function must register what it holds |

Boa's issue describes how lifetimes alone [do not solve this](https://github.com/boa-dev/boa/issues/5567). ViperJS uses the second way after a bug in `sort` lost elements that only a Rust list held. It also tests by collecting at every possible moment, which finds such mistakes [S].

How often matters as well: in Boa, collecting took 36% of the time of a benchmark that creates many objects, but under 1% in another (same issue) [S]. In our test the next collection came after as many new objects as were alive, and after at least 65,536.

## Shapes and remembered places

A "shape" is a shared list of property names. Objects made the same way share one, and each place in the code remembers where it found a name for that shape (an "inline cache"). Both are plain numbers into tables, so neither needs `unsafe`.

Time to find a name [M]:

| | Compared one by one | Hash table | Remembered by shape |
|---|---|---|---|
| 4 names, in the object itself | 3.2 ns | 4.0 ns | 1.4 ns |
| 30 names, in the object itself | 12.0 ns | 4.4 ns | 1.8 ns |
| 10 names each, found 1 object up | 9.4 ns | 5.8 ns | 2.7 ns |
| 10 names each, found 3 objects up | 16.6 ns | 8.6 ns | 3.8 ns |

- In a whole loop with two reads and one write it gained only 7% to 15% on small objects [M]. The gain is larger for methods, which are found on another object.
- Boa's last automatic measurement showed [fixed property reads 22% faster and changing ones 3% slower](https://github.com/boa-dev/boa/pull/2767), with more noise than difference, when it added this in 2023, and remembering up to four shapes for each place [raised its score from 179 to 206](https://github.com/boa-dev/boa/pull/4740) in March 2026, as its author measured [S].
- ViperJS measured that shapes would not help it and left them out [S]. Its largest gap was elsewhere: reading `a[i]` turned each number into text until [array numbers became keys of their own](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/decisions/DR-0026-an-array-index-is-a-key-of-its-own.md), and its `push` stayed slow.

So arrays need storage of their own from the first day. Shapes should be in the object layout from the start, because they also save memory (names are stored once); remembering places can be added later without changing anything else.

## Regular expressions

They matter more than their size suggests: when V8 ran without its compiler, [half of the loss in Speedometer](https://v8.dev/blog/jitless) came from them (2019) [S].

| Option | Size | `unsafe` | Limit on time | Remarks |
|---|---|---|---|---|
| Our own, with backtracking | 2,000 to 5,000 lines [E] | none | a budget of steps, ours to set | what QuickJS, Brimstone and ViperJS do |
| `regress` 0.13.0 | 11,036 lines | 24 blocks, can be switched off; uses `memchr` (113 blocks) | a budget of [steps back](https://github.com/ridiculousfish/regress/blob/97296dd3830ebda7a50c28dde727c4f9b978bcce/src/api.rs#L483) for each call, only in its special functions | used by Boa; a search cannot pause and go on later |
| `es-regex` | 33,193 lines | none | built so that each accepted pattern has a bound | its repository is ten days old |
| The common `regex` library | not counted | not counted | grows evenly with the text | lacks look-around and back references, so many page patterns fail |

Any engine that tries possibilities one after another can be made to take years by a short pattern. The budget must cover the whole search, not each starting point. ViperJS first counted each starting point anew, so a long text could still take for ever, and now also charges the work to the [budget of the whole run](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/src/regexp/matcher.rs#L33) [S]. Two cheap measures brought ViperJS from 776 to 97 ms on a real library: not copying the pattern for each match, and looking for the first character first.

## Which jobs could go to libraries

Decision record 0003 allows established libraries for web connections, pictures, fonts, addresses, Unicode rules and encodings. **Only Unicode is on that list.** Everything else here needs the owner's decision.

| Job | Library | `unsafe` [M] | Proposal |
|---|---|---|---|
| Unicode (upper and lower case, normal forms, names) | the `icu` family we already use | already recorded | use it |
| Reading numbers | Rust itself | none of ours | use it: 1,000,000 random numbers all read back exactly [M] |
| Printing numbers | `ryu-js` 1.0.4, 2,984 lines | 16 blocks, 23 functions | Rust itself differs from V8 in the last digit of 244 of 1,000,000 random numbers [M]; write our own small correction or ask for the library |
| `Math.sin`, `pow` and so on | `libm` 0.2.16, 10,650 lines | 46 blocks, 9 functions | ask the owner |
| Big integers | `num-bigint` 0.5.1, 8,018 lines | 8 blocks | our own, simple and limited in size: ViperJS needs 869 lines |
| Regular expressions | see above | | our own |
| Reading JavaScript | `oxc`, used by Nova | not counted | our own: it decides what attackers' text reaches |
| `Temporal` | `temporal_rs`, used by Boa and Nova | not counted | not at first |
| `Intl` | `icu` family | not counted | only what the chosen sites need |

`Math` is a small trap. The language leaves the last digits open and recommends one known set of formulas ([specification](https://tc39.es/ecma262/multipage/numbers-and-dates.html#sec-function-properties-of-the-math-object)), and Rust says that its own functions [vary between systems](https://doc.rust-lang.org/std/primitive.f64.html). Our engine promises the same result on Windows and Linux (decision record 0007), so it cannot use them as they are.

## How much slower than engines with compilers?

### Benchmarks

Scores from the zoo ([data](https://zoo.js.org/engines.json)), higher is better. All are builds from December 2025 to March 2026 on the same kind of processor, so they do not belong to the January 2027 sizes above [S].

| | Richards | DeltaBlue | RayTrace | RegExp | Splay | PdfJS | CodeLoad |
|---|---|---|---|---|---|---|---|
| V8 | 37,102 | 106,675 | 119,952 | 9,499 | 42,718 | 59,381 | 36,999 |
| V8 without compiler | 1,460 | 1,668 | 4,152 | 2,506 | 6,780 | 8,540 | 37,364 |
| Hermes v1 | 1,580 | 1,717 | 4,938 | 548 | 5,150 | 9,022 | 6,308 |
| QuickJS | 787 | 722 | 1,316 | 326 | 2,608 | 3,594 | 13,094 |
| Boa | 170 | 146 | 297 | 45 | 652 | 691 | 3,889 |
| Brimstone | 122 | 184 | 399 | 131 | 961 | 925 | 14,340 |
| Nova | 52 | 66 | 164 | none | 149 | 359 | failed |
| Yavashark (tree) | 15 | 16 | 61 | none | 138 | failed | failed |

There are two gaps. From V8 to V8 without its compiler: 4 to 64 times, and none at all for CodeLoad, which mostly reads code. From there to Boa: 4 to 19 times on 11 of the 12 parts that both finished, and 55 times on regular expressions. Nova is 25 to 28 times behind on the first two parts. The first gap is the price of our decision. The second is work that can be done well or badly.

### Our own test

The same small programs in our test interpreter and in Node 24.15 [M]:

| | Node | Node without compiler | Ours, 8-byte values |
|---|---|---|---|
| Add up 20 million numbers | 13 ms | 238 ms | 185 to 215 ms |
| `fib(32)`, 7 million calls | 17 ms | 141 ms | 141 to 147 ms |
| Read and write properties, 20 million times | 13 ms | 336 ms | 333 to 364 ms |
| Read from an array, 20 million times | 14 ms | 346 ms | 275 ms |
| Make 10 million objects | 22 ms | 194 ms | 177 ms |
| The same beside 1 million living objects | 63 ms | 244 ms | 414 to 422 ms |

**Safe Rust by itself need not be slow.** Only many living objects cost clearly more than in V8, because every collection goes through all of them. But read this with care: our test knows 17 instructions and no exceptions, getters, strings or odd cases. A complete engine has to check for all of them. It shows what is possible, not what we will get.

### Ordinary pages

- **Code that runs once** [M]: loading 514 modules (2.6 MB of source, the `npm` tool on this computer) took 271 to 276 ms in Node and 357 to 360 ms without its compiler, 1.3 times as long (first runs left out).
- **V8 without its compiler** ([V8, 2019](https://v8.dev/blog/jitless)): Speedometer 2.0 about 40% slower, a set of web tools 80%, browsing a recorded YouTube session 6% [S].
- **Edge without its compiler** ([Microsoft, 2021](https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/)): most tests showed no change; where pages loaded more slowly, it was 17% on average; Speedometer 2.0 lost up to 58% [S].
- **Firefox**: compilers make scripts 3.5 to 7 times as fast, as cited in a [2026 paper](https://www.usenix.org/conference/osdi26/presentation/sharma) on its engine [S].
- **Why pages differ from benchmarks**: V8's authors found in [2016](https://v8.dev/blog/real-world-performance) that most websites spend their time reading and compiling code, while the old benchmark spends it running loops [S].
- **ViperJS** against Node: 26 to 2,800 times slower on single repeated operations, most of them over 200, but 2.2 times on starting 1.2 MB of real libraries ([notes](https://github.com/MerlijnW70/viperjs/blob/6a25ec47d6e776996062509edfc1164b4f7f3bb5/lab/NOTES.md)) [S].

Our reading [E]: reading articles, menus and simple forms should feel much the same. Large applications that build the whole page with scripts will be several times slower. Games, editors and charts will not be usable. The time to **read and compile** source is as important as the speed of the loop, so functions should be compiled only when they are first called.

These pages also spend time in the document, style and layout. Those are ours already, but scripts will ask for layout again and again, which no number here covers.

## Attack surface

- **What goes away.** About 45% of V8's security holes after 2019 were related to its compiler ([Microsoft, 2021](https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/)). V8's authors say that 60% of the Chrome attacks seen in use from 2021 to 2023 began in V8, and that a safe language would not help **them**, because the faults are in machine code made at run time ([2024](https://v8.dev/blog/sandbox)) [S]. We make none.
- **No compiler is not enough by itself.** Five of the 12 attacks on Chrome's engine in 2025 would have worked without it, and a study found 23 serious holes in the interpreter of Edge's protected mode ([paper of 2026](https://www.usenix.org/conference/osdi26/presentation/sharma), section 1) [S]. Those engines are written in C++; safe Rust is what closes this part [E].
- **What stays** [E]: faults in libraries with `unsafe`; mistakes that make Rust stop the whole page process (a "panic"); faults in the links between scripts and the document, such as a wrong object of the same page; scripts that use up time, memory or nesting; patterns that never end; and reading secrets through timing, which we did not study. One process for each site limits all of them to that site.

Limits every part needs, with others' values as a start [S]: nesting in source (ViperJS: 64, and one real file needed 77), frames (10,000), re-entries (200), steps between two looks at the clock (1,000), length of strings and arrays, steps for one regular expression, and the memory of all tables counted toward the page's hard limit.

## Recommendation for each open point (proposals)

1. **How code runs:** register bytecode, one Rust function for the loop, frames in a list of our own. Stack bytecode is the fallback if the compiler turns out too complicated.
2. **Values:** 8 bytes, packed with safe functions, hidden behind a type so that 16 bytes remain possible.
3. **Objects:** one table for each kind, numbers with a generation, free slots used again, nothing moved. Nodes keep their own table and number; a script's object for a node holds that number.
4. **Collector:** one for nodes and script objects. First between tasks and between instructions while no built-in function runs. Marking in pieces from the start, because adding the check at every write later means touching everything. A test mode that collects at every chance.
5. **Objects' properties:** shapes and separate storage for arrays from the first day. Remembered places as soon as the loop is stable.
6. **Built-in functions that call scripts:** written as steps or in bytecode where they are common (`forEach`, `map`, `sort`, `replace`), so that they neither recurse nor block the collector.
7. **Regular expressions:** our own, with one budget for each search, able to pause between two messages. `regress` is a sound fallback if the owner allows it: it has a budget and can be built without `unsafe` of its own.
8. **Libraries:** Unicode only. Ask the owner about `libm` and `ryu-js`; the alternative to each is code of our own.
9. **Reading source:** our own, never recursing past a fixed depth. The second core could read a script while the page goes on: LibJS reads scripts [on other threads in safe Rust](https://ladybird.org/newsletter/2026-03-31) [S].
10. **Scripts stay on the page's main thread.** They and layout use the same document, so a thread of their own would only wait.
11. **Measure from the first step:** the public tests with a list of those that must pass, as we do for layout, and three kinds of speed tests: loops, code that runs once, and the saved pages of the chosen sites.

## Order of work (proposal)

Sizes are estimates [E], taken from the counts above. Each step ends with something that runs.

| Step | What | Lines | What works then |
|---|---|---|---|
| 1 | Values, tables, strings, shapes, arrays, collector with its test mode | 4,000 to 7,000 | tests of our own |
| 2 | Reading **all** of today's syntax; compiling and running the older half; exceptions, closures, limits; runner for the public tests | 13,000 to 20,000 | small programs |
| 3 | `Object`, `Function`, `Array`, `String`, `Number`, `Math`, `JSON`, errors, `Map`, `Set`, `Symbol` | 9,000 to 15,000 | most old library code |
| 4 | Connection to the document: finding and changing nodes, events, timers, order of tasks | another ticket | **first simple sites**: menus, tabs, forms that check themselves |
| 5 | Classes, destructuring, iterators, generators, promises, `await`, modules | 7,000 to 12,000 | sites built with today's tools |
| 6 | Regular expressions, `Date`, more of `String` | 5,000 to 9,000 | most remaining small scripts |
| 7 | Speed: remembered places, compiling on first call, common paths; numbers decided by the saved pages | 2,000 to 5,000 | the speed goals |
| 8 | Typed arrays, `Proxy`, `Reflect`, weak references, big integers, parts of `Intl` | 5,000 to 12,000 | larger frameworks |
| Later | `Temporal`, the rest of `Intl`, shared memory | over 12,000 in Boa | rarely needed today |

Why this order:

- **Read all syntax first.** One unknown sign makes a whole file fail, while a missing function fails only where it is used.
- **The document comes before modern features**, because nothing shows on a page without it, and because the collector must cover both from the start.
- **If the chosen sites use today's tools, step 5 moves before step 4.** Their list is a ticket of its own; it should be checked for which features their scripts use before this order is fixed.
- **Regular expressions may have to come earlier**, as small libraries often use them while they start.

## What we could not verify

- Loading times of the same real pages with and without a compiler, under controlled conditions. We found none published.
- What a write barrier costs in tables, and how long marking in pieces takes as a whole.
- How fast a complete safe Rust engine with registers, shapes and array storage would be. None exists: ViperJS has neither shapes nor array storage.
- ViperJS' own share of the public tests. We ran none of these engines.
- Who wrote ViperJS.
- The share of time that the document takes on pages with scripts.
- Attacks that read secrets through timing in an interpreter.

## Our own test

- **Computer:** AMD Ryzen 5 5600, Windows 11, Rust 1.99.1, optimised build (`lto = "fat"`, one code unit), one thread, run on 2027-01-01 while other programs were open. Each figure is the middle of five runs; where two figures are given, the whole test was run twice.
- **Interpreter:** about 400 lines, tests and measuring included, with `forbid(unsafe_code)`: 17 register instructions of 8 bytes, a stack version and a tree version of the same language, objects with four properties inside and more outside, shapes, one remembered shape for each place, calls through an object, whole numbers apart from others, and a collector that runs while the program does. Every table access is checked.
- **Node:** version 24.15.0 (V8 13.6), with and without `--jitless`, the same programs written in JavaScript. The time includes V8 warming up in the first of five runs, which the middle value leaves out.
- **Printing numbers:** 1,000,000 random numbers printed by Rust and compared with `toExponential()` in Node. They differ only where two equally short results are possible.
- The code was thrown away with the temporary folder; it is not part of the repository.

## Commits read

All read on 2026-12-31 or 2027-01-01.

| Project | Commit | Date of the commit |
|---|---|---|
| [Boa](https://github.com/boa-dev/boa) | `74210c4d33db80c10d9f6bbf3eeb454e7528a2c9` | 2027-01-01 |
| [Nova](https://github.com/trynova/nova) | `726b174175abf2382c3d119fa768057553e69fab` | 2026-12-13 |
| [Brimstone](https://github.com/Hans-Halverson/brimstone) | `3688945d79de34d3a6d01e76894a62d5a5848680` | 2026-12-07 |
| [ViperJS](https://github.com/MerlijnW70/viperjs) | `6a25ec47d6e776996062509edfc1164b4f7f3bb5` | 2026-10-26 |
| [jsse](https://github.com/pmatos/jsse) | `d4028807444e1e53de1a112c13744d2d77b9535a` | 2026-11-15 |
| [Yavashark](https://github.com/Sharktheone/yavashark) | `6a5c27fef217512f460508ca45c1d0c2a54ac5cb` | 2026-12-31 |
| [QuickJS](https://github.com/bellard/quickjs) | `f0fd61a8dcbd85ab6cacd6fb48bef919c0bb6930` | 2026-12-28 |
| [JerryScript](https://github.com/jerryscript-project/jerryscript) | `b7069350c2e52e7dc721dfb75f067147bd79b39b` | 2025-10-08 |
| [Duktape](https://github.com/svaarala/duktape) | `3afa016bbe6eb13418fba6eaca003c660bc4c241` | 2026-09-05 |
| [goja](https://github.com/dop251/goja) | `7afbd42b7bb6a3a7de00f027e13bd8ddc99dd2b1` | 2027-01-01 |
| [Hermes](https://github.com/facebook/hermes) | `791bfaeb00cc317413a1350aa4afa0704ed17953` | 2026-12-31 |
| [Ladybird](https://github.com/LadybirdBrowser/ladybird) (LibJS) | `1912192a3c9dbc798901a6a3b711e7b97acf446b` | 2027-01-01 |
| [regress](https://github.com/ridiculousfish/regress) | `97296dd3830ebda7a50c28dde727c4f9b978bcce` | 2026-12-31 |
| [es-regex](https://github.com/quectosecond/es-regex) | `836ee66f5799d9a4eb801d60f35dbcd3c8fd866b` | 2026-12-23 |
| [JavaScript engines zoo](https://github.com/ivankra/javascript-zoo) | `a17d4e0aabe52719fab1074f4b566d16d08a563c` | 2026-05-27 |
