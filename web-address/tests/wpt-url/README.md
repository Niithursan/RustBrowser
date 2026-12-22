# URL tests

`urltestdata.json` is copied unchanged from `url/resources/` of
[web-platform-tests](https://github.com/web-platform-tests/wpt) at commit
`4cbaf9ecb5dca1c547d8a06906cabbbe9affd94b`, the one the layout tests use, under the
3-clause BSD licence in `LICENSE.md`. `web-address/tests/url_standard.rs` reads it: each
of its 987 tests is an address and mostly a base, with the address they give together or
that they give none. For `https` addresses the site is compared with the test's origin.

935 pass. The 52 others are listed in `EXCEPTIONS` in that file, which fails when one of
them starts to pass. All come from the `url` library:

- 36 `file:` addresses, mostly with several slashes or a Windows drive. The own engine
  never opens such addresses.
- 7 names that start like an encoded international one (`xn--`) and are not. The
  standard keeps them as they are; here the address is refused.
- 8 addresses with schemes that no page is fetched with: spaces before a query or a
  fragment, and backslashes.
- 1 where `..` follows a part that looks like a Windows drive, such as `/a/C:/..`: the
  part stays. The test has another scheme, but `https` addresses go wrong in the same way.
  The result is another path on the same site.

The other files of `url/` are not used: they test JavaScript's `URL` object, setters,
percent-encoding in other text encodings, and names on their own.

To update, copy the file from a newer commit, record that commit here and run
`cargo test -p web-address`.
