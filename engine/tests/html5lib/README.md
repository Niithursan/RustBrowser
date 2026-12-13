# html5lib tests

The tokenizer tests from [html5lib-tests](https://github.com/html5lib/html5lib-tests),
copied unchanged from commit `c5495c539ca8a79c3c5107f5f14010bcff9a35d5`
(2026-11-04) under the MIT licence in `LICENSE`. They are read by
`engine/src/html/html5lib_tokenizer.rs`, which checks every token and every parse
error with its line and column.

The suite holds 6,824 tests (the number ticket #125 gives), which make 7,050 runs:
each test runs once per starting state it lists. The test reads the 7,046 runs
outside `xmlViolation.test`. Left out, each with its reason:

- `tokenizer/xmlViolation.test` (4 runs): it expects the changes of "coercing an
  HTML DOM into an infoset", which the engine never makes.
- The 4 runs whose input holds a lone surrogate (`unicodeCharsProblematic.test`):
  the engine reads only UTF-8, which cannot hold one.

To update, copy the `tokenizer/*.test` files from a newer commit, record that
commit here and run `cargo test -p own-engine html5lib`.
