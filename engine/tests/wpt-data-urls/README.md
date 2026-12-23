# `data:` address tests

`base64.json` and `data-urls.json` are copied unchanged from `fetch/data-urls/resources/`
of [web-platform-tests](https://github.com/web-platform-tests/wpt) at commit
`4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b`, the one the layout tests use, under the
3-clause BSD licence in `LICENSE.md`. The unit tests of `engine/src/image/data.rs` read
them and compare the bytes in each address.

All pass but `data://test:test/,X`, which the URL standard refuses for its port; the engine
never asks for a `data:` address, so it does not look. The types in `data-urls.json` are not
compared: what a picture is follows from its first bytes.

To update, copy the files from a newer commit, record that commit here and run
`cargo test -p own-engine --lib image::data`.
