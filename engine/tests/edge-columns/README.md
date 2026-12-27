# How Edge lays out columns

Boxes with columns (`engine/src/layout/columns.rs`) should have their lines, boxes and
markers where Edge has them. The standards (CSS Multi-column Layout and CSS Fragmentation)
leave much of that open, so it was measured on 2026-12-27 with Edge 159 on Windows 11. All
text and boxes here are our own.

`cases.txt` has the pages and Edge's numbers. A case is a name, a line of HTML, and a line for
each thing that was measured, in CSS pixels:

| Line | What it is |
| --- | --- |
| `text` | The left edge and the top of the letters of each piece of text, sorted |
| `scroll` | How wide and high the contents of the box with the `id` `c` are (`scrollWidth`, `scrollHeight`) |
| anything else | The parts of the element with that `id`: left edge, top, width and height |

`columns_are_where_edge_has_them` (`engine/src/layout/columns/tests.rs`) compares each with the
own engine. To measure again, or after adding a case with the names of what to measure:

```powershell
python measure.py
```

Edge's numbers elsewhere were measured in the same way: how the lines between columns look
and which letter is nearest to a point (`document.caretRangeFromPoint`), both in
`engine/tests/columns.rs`, and which values are read (`CSS.supports`), in
`engine/src/style/values.rs`.

## What is different on purpose

These are left out of `cases.txt`. Each was decided for issue #330, because the pages that
milestone 2 is for do not need it.

- **What is laid out on its own stays whole.** Tables, floats, flex containers, grids,
  `display: flow-root`, boxes with columns of their own and boxes out of the flow go to one
  column, and reach past its end if they are taller. Edge divides them too. Both keep inline
  blocks, pictures and boxes that scroll or cut with `hidden` whole.
- **`column-span: all` is ignored**, and `@supports` says so. In Edge such a box stands
  across all columns, which start again below it.
- **`columns` with a height** (`columns: 3em / 10em`) is not read.
- What is taller than the set height of the box around it goes on below that box, where Edge
  has it beside what follows.
- A divided box whose first part ends with nothing but room before its lower border reaches
  the end of the column. In Edge that part ends where its contents do.
- A divided box with `overflow: clip` cuts what is in it only around all its parts together, not
  around each.
- Flex containers, grids and form controls have no columns of their own, as in Edge, and
  neither does a box with `-webkit-line-clamp`.
- All boxes of a page together have at most 100,000 columns and 200,000 parts, in equal shares
  but at least two for each.
  The last column of a box has all that is left, and a box past the parts shows only where it
  starts.
