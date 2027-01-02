---
status: accepted
---

# The own engine stores a page in tables of numbered nodes

The own engine needs to hold a page without `unsafe` Rust, and in a way that its JavaScript engine can use later. We decided to keep the page's nodes in a table we write ourselves. Links between nodes are numbers, each with a counter that shows when the number is out of date, and not pointers or `Rc`. Styles and layout are kept apart from the page's structure and refer to nodes by number. A later milestone adds one tracing collector that walks both the nodes and the script objects. The figures and sources are in `docs/research/engine-page-memory.md` on the branch `research/engine-page-memory`.

Amended on 2027-01-01 (#376), before scripts are built: scripts change a page's table in place, and a node is freed once nothing can reach it. Everything in the page is alive; a part taken out of it lives, whole, as long as a script, a timer or a file still loading can reach any node in it. Documents that scripts make and never show are further roots in the same table, so a node that moves keeps its number. The collector works in pieces of at most 2 ms, between tasks or between two instructions, and never inside a built-in function, because each of those would otherwise have to register every value it holds. The place of a freed node is used again at once, so every list that outlives one piece of work has to store the counter too; some go by the place alone today. Tables are made of blocks of a fixed size, so that growing copies nothing and an empty block can be given back. Nothing of this is built yet.

## Considered Options

- **`Rc` with `Weak`**, the usual Rust approach: rejected. Cycles between scripts and nodes are never freed, a node took 88 bytes against 60, and dropping a tree 100,000 levels deep overflowed the stack.
- **A library such as `slotmap`**: rejected. It uses `unsafe` inside, and the table is small and central to the engine.
- **4-byte numbers**: put off. They save 24 bytes per node but allow only 255 uses of each slot. The number is one opaque type, so its size can change later.

## Consequences

- A mistake with numbers can reach the wrong node, but cannot corrupt memory.
- An out-of-date number inside the page's own structure stops that page. One held outside it, such as the last element clicked, is treated as "nothing there".
- Taking a node out of the page does not free it, because a script may still hold it. In milestone 1, nodes are freed only when the whole page is, and so are those of pages without scripts later.
- A number held by a script that finds nothing is our own mistake, as the collector freed something still in use. It stops the page too, instead of showing the script `undefined` (#376).
- Finished layouts are never edited, and positions are relative to the parent box, so later milestones can reuse unchanged parts.
- Code that walks a page never recurses to a depth the page controls.
