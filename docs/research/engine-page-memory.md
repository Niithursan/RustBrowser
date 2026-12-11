# How safe Rust can hold a page in memory for JavaScript

Research for issue [#104](https://github.com/Niithursan/RustBrowser/issues/104), 2026-12-11.

## Short answer

1. Store nodes in an **arena** (a growable table) and name each one by a number plus a **generation** (a counter that changes when a slot is reused). Links between nodes are numbers, not pointers. This needs no `unsafe`.
2. Later, free nodes with **one tracing collector that walks both the node table and the script object table**. Cycles between scripts and nodes then need no special handling. Milestone 1 needs no collector: it drops the whole page at once.
3. Do not use `Rc` and `Weak` for the tree. Script and node cycles leak, memory is larger, and dropping a very deep tree overflowed the stack in our test.
4. Keep styles in side tables and layout results in a separate tree with its own numbers. Layout never owns a node.
5. A stale number then finds nothing. If a bug slips past the check, the result is a wrong node of the same page, not corrupted memory.
6. Cost in our test: 36 bytes per node with 4-byte numbers or 60 with 8-byte numbers, against 88 for `Rc`. A checked lookup took about 2 to 3 ns when nodes were read in order.

## How to read the numbers

- **[M] measured** here, with the small test described at the end.
- **[S] from a source**, which is linked. We did not run those engines.
- **[E] estimate** or reasoning of ours.

All links to source code are pinned to a commit read on 2026-12-11.

## What existing engines do

| Engine | Who owns a node | Memory per node | Script to node cycles |
|---|---|---|---|
| Servo | SpiderMonkey's collector, through a script object per node | `Node` 136, `Element` 288, `Text` 168 bytes [S] | one tracing collector |
| Ladybird | its own collector, LibGC | `Node` 96, `Element` 184, `Text` 104 bytes [S] | one tracing collector |
| Chromium | Oilpan, joined with V8's collector | about 56 bytes plus an 8-byte header [E] | one tracing collector |
| WebKit | reference counts plus a "has a parent" flag | not worked out | counts plus a rule about tree roots |
| Blitz | an arena, no JavaScript | not worked out | not needed |
| Nova (JavaScript only) | typed arenas with 32-bit numbers | not applicable | tracing over arenas |
| Boa (JavaScript only) | a tracing collector with counted roots | not applicable | tracing |

### Servo

- Every DOM object is a Rust struct owned by a matching JavaScript object, the "reflector". The struct is deleted when SpiderMonkey's collector finds the reflector dead ([design notes](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/script/dom/mod.rs#L23-L120)). So each node also costs a JavaScript object, which the sizes above leave out.
- The sizes come from Servo's [size test](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/tests/unit/script/size_of.rs), not from a run of ours.
- A node holds [five tree links, its document, rare data and a box for layout data](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/script/dom/node/node.rs#L133-L173). Layout puts [shared pointers to its boxes](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/layout/dom.rs#L52-L57) there.
- It is not a safe-Rust design. Links are raw pointers, and Servo's own comment calls the type ["very dangerous"](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/script_bindings/root.rs#L144-L155): a collection while one is on the stack can leave it pointing to freed memory. Layout reads nodes through [`unsafe` calls](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/script/dom/node/layout_dom.rs#L172-L215).

### Ladybird

- The size checks are in the source for [Node](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/DOM/Node.cpp#L171-L172), [Element](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/DOM/Element.cpp#L175) and [Text](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/DOM/Text.cpp#L18). The `Node` check applies to x86-64 outside Windows.
- Tree links are [32-bit offsets into the collector's memory](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibGC/CompressedPointer.h#L17-L40). In effect they are numbers, without a generation.
- **Script wrappers are made only when needed.** The wrapper holds its node strongly and the node holds its wrapper weakly. If a script stores its own data on the wrapper, the node starts to hold it strongly, so the data is not lost ([liveness and preservation rules](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Documentation/WrapperArchitecture.md#preservation-and-wrapper-state)).
- **Fast property reads.** For links such as `parentNode`, the script engine reads the field at a known offset and goes straight to that node's wrapper [without calling the getter](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/dom/bindings.rs#L246-L267).
- **Layout and style are already arenas, written in Rust.** This is the closest match to what we need:
  - A layout node is named by [a 24-bit number and an 8-bit generation in 4 bytes](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibCompositing/Rust/src/node_slot_id.rs#L14-L47), and its main row is [48 bytes](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/layout/node_data.rs#L476), with more columns beside it.
  - Every read [checks the generation and stops the program on a stale number](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/layout/layout_node_arena.rs#L2087-L2100).
  - A slot whose generation reaches 255 is [never used again](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/layout/layout_node_arena.rs#L1980-L1990), so an old number can never match by wrapping round.
  - A DOM node refers to its style by [another 4-byte number](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/css/style/tree.rs#L74-L82). Retired style numbers [wait until no reader can still hold them](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/css/style/tree.rs#L601-L632).

### Chromium

- Blink checks its [node size](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/core/dom/node.cc#L187-L198) in code, but as a list of fields, not a number. Our total adds them up for 64-bit with compressed pointers; we did not compile it. Oilpan puts [a header](https://github.com/v8/v8/blob/a282af4cc73d25545d38d57b01129e60f727aa6e/src/heap/cppgc-internal/heap-object-header.h) before each object.
- Most links are 4 bytes, but the [parent and tree scope stay at full size because they are read so often](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/core/dom/node.h#L1474-L1491).
- Reference cycles between collected objects are [allowed](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/platform/heap/BlinkGCAPIReference.md#member-weakmember). Blink once needed a separate mechanism to trace through JavaScript. It now uses a ["unified heap"](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/platform/bindings/TraceWrapperReference.md) instead. This is the strongest evidence for one collector over both sides.
- Blink tries to collect [between tasks, when the stack holds no object references](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/platform/heap/BlinkGCAPIReference.md#mode-of-operation).
- A layout object [belongs to its DOM node](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/core/layout/layout_object.h#L243-L264), and a node with `display: none` has none. Layout results are separate "fragments" with [positions relative to the parent fragment, cached and reused](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/core/layout/layout_ng.md#fragment-caching) when the inputs are the same. One box can have [several fragments](https://github.com/chromium/chromium/blob/d12d5704b3a42c9c8b422887928f97fe919a5109/third_party/blink/renderer/core/layout/layout_ng.md#block-fragmentation), so "one layout result per node" is the wrong shape.

### WebKit: what counting looks like at full scale

WebKit is the real example of the `Rc` route. Its own [introduction](https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Introduction.md#reference-counting-of-dom-nodes) explains the extra rules it needs: a flag that stands for the parent's reference, a ban on nodes holding counted references to other nodes, and a wrapper made for each node removed from its parent.

Its good idea is the ["opaque root"](https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Introduction.md#opaque-roots): all nodes of one tree live or die together, so the collector only needs to know whether the tree's root was reached. We could use this later to avoid visiting every node.

### Blitz: an arena DOM in Rust

- Blitz stores nodes in a versioned map and [names them by a 32-bit slot and a 32-bit version](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/packages/blitz-traits/src/node_id.rs#L3-L12). After a slot is reused, [an old number finds nothing](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/packages/blitz-dom/src/tree.rs#L27-L34).
- Layout data sits in [a separate box made only when needed](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/packages/blitz-dom/src/node/element.rs#L139-L155), because most nodes on text-heavy pages never need one.
- Two things to avoid. Each node keeps [a raw pointer back to the tree, marked "This is unsafe!!"](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/packages/blitz-dom/src/node/node.rs#L90-L92); passing the tree to functions avoids it. And its number is a plain `u64`, so an optional link takes 16 bytes instead of 8 [M, same type shape]. Using `NonZeroU32` for the generation fixes that.
- Blitz has [no JavaScript bindings](https://github.com/DioxusLabs/blitz/blob/6952488426f02c7569f1cb2d2474a4d6bb45cbbb/README.md?plain=1#L56), so it does not prove the script side.

### Rust JavaScript engines and collector crates

- **Nova** keeps each kind of object in its own arena and uses 32-bit numbers. Its notes state the trade well: mistakes can still act like use-after-free from JavaScript's point of view, but [the borrow checker prevents real memory corruption](https://github.com/trynova/nova/blob/591bf7ba0d35b095656dd31cdf397ef813a17fc2/nova_vm/src/heap/README.md?plain=1#L300-L308). It uses a [marker value that makes the compiler reject object numbers kept across a collection](https://github.com/trynova/nova/blob/591bf7ba0d35b095656dd31cdf397ef813a17fc2/GARBAGE_COLLECTOR.md). Its code does contain `unsafe`.
- **Boa** uses pointers with [two counters and a type table per object](https://github.com/boa-dev/boa/blob/4c56bfec2a369d8c9513b7db682822f027a23ba6/core/gc/src/internals/gc_box.rs#L6-L13), and works out its roots from the counts. Its maintainers measured that counting costs [about 10 to 18% of script speed](https://github.com/boa-dev/boa/issues/5567) [S], and plan to move to uncounted handles with collection only at safe points. This is a warning against counted handles in our script engine too.
- **safe-gc** shows that a tracing collector over arenas with [no `unsafe` at all](https://github.com/fitzgen/safe-gc/blob/6a184a8ca5d7d9be69f01819ec6f59f2193a29cb/README.md) is possible. Its author says it is not high-performance. It has no generations, so a forgotten link can reach [a "wrong" object](https://github.com/fitzgen/safe-gc/blob/6a184a8ca5d7d9be69f01819ec6f59f2193a29cb/src/lib.rs#L25-L28). We should add them.
- **gc-arena** has a safe interface, but `unsafe` inside, and its tracing trait is [unsafe to write by hand](https://github.com/kyren/gc-arena/blob/5ea967ab6de74eede60014b75b4960b9e380ddca/README.md?plain=1#L14-L26). It collects only when no script code is running.
- **Arena crates:** `slotmap` uses [checked `unsafe` inside](https://github.com/orlp/slotmap/blob/eccedefc5e09746944678ddcb854d1d709abb444/src/lib.rs#L90-L118); `thunderdome` [denies `unsafe`](https://github.com/LPGhatguy/thunderdome/blob/7b321fb0a309e79675a28a212c50394955532d99/src/lib.rs#L73). In both, the generation [eventually wraps round](https://github.com/LPGhatguy/thunderdome/blob/7b321fb0a309e79675a28a212c50394955532d99/src/generation.rs#L24-L29), after about 2 or 4 billion reuses of one slot. A small arena of our own can retire the slot instead.

## Designs possible in safe Rust

| | A. Arena, nodes freed by hand | B. `Rc` with `Weak` | C. Arena with a tracing collector |
|---|---|---|---|
| Memory per node (same fields) | 36 bytes with 4-byte numbers, 60 with 8-byte numbers [M] | 88 bytes, before allocator overhead [M] | as A, plus one mark bit [E] |
| Freeing | explicit. Wrong if a script still holds the node | automatic, at once. A deep tree can overflow the stack [M] | in batches, when nothing reaches the node |
| Script and node cycles | no answer: leak, or free too early | leak: 0 of 1 freed [M] | freed: 1 of 1 [M] |
| Parent kept alive by a child the script holds | by hand | no: the parent link must be weak | yes, the collector follows the parent link [M] |
| Property read | bounds check, generation check, read | count up, borrow check, read, count down | same as A |
| One step along a sibling list, 1,000,000 nodes in order | 2.1 to 2.8 ns [M] | 23 to 28 ns [M] | same as A |
| The same, in random order | 62 to 86 ns [M] | 91 to 99 ns [M] | same as A |
| Attaching layout data | side table by node number | a field in each node, or a map | side table by node number, cleared when a node is freed |
| Stale node numbers | found by the generation check | cannot happen | should not happen; the check catches our mistakes |
| Several CPU cores | shared reads work in safe Rust [E] | no: [`Rc` cannot cross threads](https://doc.rust-lang.org/std/rc/index.html) | as A, outside a collection |
| Verdict | right for milestone 1 | reject | right once scripts exist |

A and C use **the same storage**. Only who calls "free" changes. That is why milestone 1 can start with A without blocking JavaScript.

### Why a parent must stay alive

A script can keep one detached node and then read its `parentNode`. WebKit notes that [the JavaScript API requires ancestors to stay alive](https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Introduction.md#reference-counting-of-dom-nodes), although its counts do not provide that. `Rc` has the same gap. Tracing follows every link, so it has no gap.

### Property reads from scripts

With arenas, reading `node.parentNode` would be [E]:

1. The script value gives a script object number.
2. That object holds a node number. Check the generation, then read the parent number.
3. Look up the parent's script object in a side table, or create it.

That is three or four table lookups. No counts and no run-time borrow checks are needed if scripts get one exclusive reference to "the world" (nodes plus script objects). It will be slower than Ladybird's direct read. We have no script engine, so this whole path is **not measured**; only one node lookup is.

### What a stale number can and cannot do

- Safe Rust rules out reading freed memory. The worst case is a logic error.
- Without generations, a stale number silently names whichever node reused the slot.
- With generations, it finds nothing. Returning `Option` lets the caller decide. Stopping, as Ladybird's layout arena does, is safer for links that must never be stale.
- A generation that wraps round can match again. Retire the slot instead.
- Numbers from two arenas can be mixed up by mistake. Use a different Rust type for each arena, so that mixing kinds does not compile. Two arenas of the same kind still need care.

## What this means for milestone 1

These are recommendations for the storage decision, not decisions.

1. **One opaque `NodeId` type.** Nothing outside the tree module sees the index or generation, so its size can change later. Start with 8 bytes (32-bit index, 32-bit `NonZeroU32` generation). The 4-byte form saves 24 bytes per node, about 240 KB for 10,000 nodes [E], but allows at most 16.7 million slots and 255 uses of each.
2. **Do not tie the arena to one document.** Scripts can move a node [from one document to another](https://dom.spec.whatwg.org/#concept-node-adopt), and it stays the same object. Same-origin frames can [reach each other's objects](https://html.spec.whatwg.org/multipage/webappapis.html#similar-origin-window-agent). So the arena should later cover all documents whose scripts can reach each other, with the document as a field of the node. In milestone 1 that is one document.
3. **Removing is not freeing.** Taking a node out of the tree must not free its slot, because a script may still hold it. Keep one private "free" function. In milestone 1 only dropping the page uses it.
4. **The tree owns nodes; everything else holds numbers.** Style, layout, focus, hit testing and later events hold a `NodeId` and accept that it may find nothing.
5. **Styles and layout stay out of the node row.** Use a side table from node to computed style, with equal styles shared. Layout builds its own tree, because some boxes have no node (anonymous boxes, `::before`) and one node can have several boxes. Its output should not change after it is made and should use positions relative to the parent, so unchanged parts can be reused.
6. **One function that lists every link a node has.** It can check the tree in tests now, and the collector will need it later.
7. **No recursion over the page** in drop, walk or layout code where depth comes from the page. A hostile page can nest deeply.
8. **Store rows in fixed-size chunks**, as Ladybird does with [256 per chunk](https://github.com/LadybirdBrowser/ladybird/blob/f728f33b38a9146e9f2db73a1b7a2fd378670c20/Libraries/LibWeb/Rust/src/layout/layout_node_arena.rs#L56), so a growing page is not copied as one block [E].

Nothing is needed now for script wrappers. A side table from node to script object can be added later without changing the node row.

## Measurements

Machine: AMD Ryzen 5 5600, Windows, Rust 1.100.0, release build. Two runs, each the median of 15. The design code had `forbid(unsafe_code)`; only the byte counter around it used `unsafe`. The test lived outside this repository and was not kept.

Each node had five links, a name number, a data number, a document number, flags and a kind. Real nodes need more: attributes, text and an entry for style.

| Test | 8-byte numbers | 4-byte numbers | `Rc<RefCell<..>>` |
|---|---|---|---|
| Bytes per node | 60 | 36 | 88 |
| 10,000 nodes in order, per step | 2.0 to 2.1 ns | 1.9 ns | 4.2 to 4.3 ns |
| 10,000 nodes, random order | 6.2 to 6.4 ns | 4.0 to 4.2 ns | 10.0 to 11.1 ns |
| 1,000,000 nodes in order | 2.8 ns | 2.1 to 2.2 ns | 23.5 to 27.6 ns |
| 1,000,000 nodes, random order | 79 to 86 ns | 62 to 73 ns | 91 to 99 ns |

- A stale 8-byte number found nothing after its slot's generation moved on.
- An `Rc` cycle between one node and one script object was never freed. The tracing test freed the same shape, and kept a detached parent whose child a script held.
- Dropping an `Rc` chain 1,000 deep worked; 100,000 deep overflowed the stack and ended the program.
- Marking and sweeping 1,000,000 live nodes, all children of one root, took 6.2 to 6.6 ms. This is a best case: simple rows, in memory order, almost no script objects.

## Not verified

- We did not build or run Servo, Ladybird, Chromium, WebKit, Blitz, Nova or Boa. Their sizes are from source checks. Chromium's is our own sum.
- The sizes do not compare like with like. Some include the collector's header; none include attributes, text, styles, layout or script wrappers.
- Property read cost in those engines. We found no published figure in the sources we read.
- The cost of the generation check alone. Our times include it but do not separate it.
- Memory and pauses on real pages, and how a collector of ours would behave with many script objects.
- The size of SpiderMonkey's per-node object in Servo, and of Blitz's nodes.
- Whether `gc-arena`'s generated code passes `forbid(unsafe_code)` in a crate that uses it.

## Open questions

1. Does "no `unsafe` in our engine code" also cover small storage crates that use `unsafe` inside, such as `slotmap`? A small arena of our own avoids the question.
2. When a lookup finds a stale number, should the engine stop the page or carry on without the node? Security suggests stopping for links inside the tree and carrying on for numbers held outside it.
3. Should the engine limit nodes and nesting depth per page, so a hostile page cannot use up memory or the stack?
4. For the later JavaScript map: when may collection run? Between tasks only is simplest, but one long script could then use a lot of memory. Safe points inside scripts need a rule for values held in Rust variables.
