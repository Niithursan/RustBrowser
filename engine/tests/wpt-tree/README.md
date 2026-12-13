# Tree construction tests

The HTML tree construction tests, which moved from html5lib-tests to
[web-platform-tests](https://github.com/web-platform-tests/wpt). The `.dat` files are
copied unchanged from `html/syntax/parsing/resources/` at commit
`e6f4b94258d1135a30d91f5390491227ba109c31` (2026-12-11), under the 3-clause BSD
licence in `LICENSE.md`. They are read by `engine/src/html/html5lib_tree.rs`, which
builds each page and compares the whole tree in the tests' notation.

The suite holds 1,973 tests. Left out, each with its reason:

- The 206 tests with `#document-fragment`: they read a fragment in a context
  element, which the engine never does.
- The 14 tests with `#script-on`: they expect scripting, and the engine runs no
  scripts. The 28 `#script-off` tests run.

All 1,753 others pass. Parse errors (`#errors`, `#new-errors`) are not compared:
the tokenizer's errors are checked by the html5lib tokenizer tests, and pages do
not report errors.

Every prefix of every test's input is also read, to check that the tree is always
sound.

To update, copy the `.dat` files from a newer commit, record that commit here,
adjust the counts in `html5lib_tree.rs` and run `cargo test -p own-engine tree`.
