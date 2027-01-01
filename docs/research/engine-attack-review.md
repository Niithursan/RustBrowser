# Attack on the own engine before the opening gate

Issue #220, 2026-12-23, on `main` at `c52f21a`. Decision record 0014 asks for it before any
build opens a real website.

**This is not an independent review by a person.** Three agents that had not written the code
attacked it, and the agent that led them fixed what they found. They are the same kind of
program as the one that wrote much of the code, so they may miss what it missed. They were
given the code, the decision records and the threat list in `SECURITY.md`. The project's
history was removed from their copies and they were told to ignore it, but the program they
run in may still have shown them `AGENTS.md`.

They attacked only our own processes on one Windows 11 PC and contacted no outside server and
no device in the network.

## Result

Nobody got out of the lockdown, no bad message harmed the browser through its contents, and
no page process held two sites. Eight things did not hold. One counts as serious, because it
went around a hard limit; seven more broke a sentence in `SECURITY.md` or could mislead a
person. Seven are fixed, and the owner accepted the eighth.

| Finding | Severity | What became of it | Test, which failed before |
| --- | --- | --- | --- |
| 1. A page process that reads nothing makes the browser itself hold gigabytes | Serious | Fixed | `a_page_sent_in_tiny_pieces_fills_little_memory_when_the_page_process_does_not_read` and the two after it in `page/tests/flood.rs` |
| 2. Devices in the visitor's own network with a public IPv6 address are contacted | Other | Fixed | `a_name_that_leads_to_a_private_address_or_a_neighbour_is_not_contacted`, `a_name_that_leads_outside_the_public_internet_is_not_contacted` |
| 3. After a click on a link, the new site's address stands above the old site's page | Other | Fixed | `native_own_engine_follows_links_across_sites` |
| 4. Two sites can recognise the same person by their certificates | Other | Fixed | `whatever_a_tab_found_the_next_one_asks_for_the_same_again` |
| 5. Four parts of the lockdown are set but never confirmed | Other | Fixed | `a_lockdown_of_which_any_part_is_missing_keeps_the_page_closed` |
| 6. A page process can save clicks and follow links with them later | Other | Fixed | `a_click_is_good_for_a_link_for_5_seconds_while_the_page_is_shown` |
| 7. A title can turn the direction of the browser's own text beside it | Other | Fixed | `a_title_cannot_turn_the_text_around_it` |
| 8. A certificate below a withdrawn issuer's certificate is accepted | Other | Not fixed (#304); the owner accepted it on 2026-12-23 | See below |

Ordinary bugs were filed: #296 (titles without end, fixed since), #297 (loading that Stop does not end, fixed since), #298
(slow pictures, fixed since), #299 (memory of style rules, fixed since), #300 (slow pages, fixed since), #301 (certificates and
answers read too leniently, fixed since). #302 was an idea for a tighter
lockdown, built since.

## Findings and how to repeat them

To see a fixed one fail, put its test on `c52f21a`. The lockdown is LPAC unless
`PAGE_LOCKDOWN=appcontainer` is set.

1. **Memory in the browser.** What the browser sends a page process waited in a queue without
   a limit, about 94 bytes for each piece of a page. The server decides how small the pieces
   are. A page process that was taken over can stop reading and still answer "are you still
   there?" by counting, so it never counts as hung. 4 MiB in pieces of one byte took 376 MiB
   in the browser, and eight pages of 16 MiB after each other took 130 MiB, as nothing sent
   for an earlier page was dropped. Now small pieces are joined, what is left of an earlier page is
   dropped, and a process for which more than about 96 MiB wait is ended
   (`page-bridge/src/outgoing.rs`). `cargo test -p rust-browser-page --test flood`.
2. **The visitor's own network.** With IPv6 every device at home has a public address. A
   server learns the first half of it from the visitor and can name `http://` and the
   router's address in its certificate, or a picture there. The network process then sent the
   router a `GET` with a path of the server's choice, from inside the network. Now every
   address in the same network as one of this computer's own is refused, with the first 64 bits compared
   for IPv6 and 24 for IPv4. `cargo test -p fetching --features test-server`.
3. **The wrong address above a page.** A tab took the address of a link's target at once,
   while the page with the link stayed until the new site answered, up to 30 seconds and
   longer. A page that looks like a bank could link to that bank's real, slow address. Now the
   tab keeps the address of the page it shows until the other site answers. For a typed
   address, Back and Forward the new address still shows at once, as in other browsers, but the page before
   cannot draw anything new unless the window changes its size. The test holds the answer back.
   See the native tests in `.github/workflows/ci.yml` for how to build the two programs first.
4. **A mark left by certificates.** If nothing is at the address where a certificate says its
   issuer is, Windows remembered that address for 12 to 15 seconds in the whole network
   process and did not ask again. A site could load pictures from some of 16 servers, and
   another site could see which were not asked again: 16 bits that name a person. Now Windows
   gets two bytes that are no certificate in place of nothing, and remembers nothing. Lists of
   withdrawn certificates leave no such mark, as Windows asks for none that an unknown issuer
   names. `cargo test -p rust-browser-network --test certificate_memory`.
5. **Unconfirmed lockdown.** `SECURITY.md` said that every part is read back before the
   process runs. That it is in its job, what the job limits, that it has no privileges and
   that it is an LPAC were not: with any of the four left out on purpose, the page opened. All
   four are read back now. `cargo test -p rust-browser-page --test containers`.
6. **Saved clicks.** A page process may follow one link for each click, but nothing said when.
   One that was taken over could use a click much later, also while its tab was hidden. Now a
   click counts for 5 seconds, for one link and only while the page is shown.
   `cargo test -p page-bridge --lib session`.
7. **Titles.** Characters such as U+202E turned the text after a title around. They are
   removed for both engines. `cargo test --lib tabs`.
8. **Withdrawn issuers.** The library that asks Windows about certificates
   (`rustls-platform-verifier` 0.7.1) has only the site's own certificate looked up, not its
   issuer's. Somebody with the key of an issuer whose certificate was withdrawn could pose as any site.
   Such keys are rare, and Windows also has a list of issuers it no longer trusts, which was not tested here. To
   repeat it: make a root, an issuer and a server's certificate, put the issuer's in the
   root's list of withdrawn ones, and check the server's with `Verifier::new_with_extra_roots`.
   It is accepted and the list is never asked for.

## What was tried and held

**The lockdown**, for both programs, under LPAC and a standard AppContainer unless said:

| Attack | Result |
| --- | --- |
| The network from a page process: TCP, a raw socket, WinHTTP, a named pipe, a shared folder | Nothing arrived at our listener. Under LPAC Windows' network library does not even start |
| Windows and other programs | Refused (Windows errors 1114 and 367) |
| Other processes: seven ways to open one, named memory, files of another container | Refused |
| Files, raw disks, the registry with its list of programs to start, variables of the browser | Refused, or not there |
| Services that run as somebody else (WMI, Task Scheduler, the shell) | Refused |
| Rights: administrator, privileges, permissions | None but passing through folders; the network process has exactly its four permissions |
| Memory: much at once, private and shared, reserved only; 16 busy threads at a raised priority | Over the limit it was ended. The check still ran 48 times in half a second |
| Leaving out steps on purpose: permissions, name, folder and registry of the container | Each was noticed. What was not noticed is finding 5 |

**Messages**, in both directions:

| Attack | Result |
| --- | --- |
| Every message number there can be with false lengths; 3 million damaged messages | Refused; none made the browser take more memory than its length limit |
| 400,000 random conversations with a page process, against a model made from the promises | Every message out of place ended it, and nothing about an earlier page counted |
| 60,000 random conversations with the network process and the loading rules | Only public names were asked for, at most 64 MiB of a page were passed on, and no two sites shared connections |
| Markup in titles, addresses and notices; links to the browser's own pages | Read only: always shown as text, and refused |

**Addresses, certificates and answers:**

| Attack | Result |
| --- | --- |
| 60,000 odd addresses: strange numbers, IPv6 forms, invisible characters, logins, ports; typed, as a picture and as a redirect | Only public addresses on port 443, at most one lookup, clean requests |
| Our list of private ranges against a second one made from the IANA registries | The same, or stricter |
| A name that changes its address after it was judged; mixed answers; more than 20 redirects | Held |
| Bad certificates: wrong name or purpose, expired, limits of the issuer, an issuer that may not be one | Refused with nothing sent, apart from the two kinds in #301 (fixed since) |
| 29 malformed answers, whole and cut, each with a second request after it; answers nobody asked for | Never a wrong second answer |

**Readers of hostile bytes** (HTML, CSS, PNG, JPEG, GIF, text encodings, gzip, `data:`): no
crash, and every limit on size held. Slow and memory-hungry cases are #298 to #300. No element
or property made a page ask for anything but style sheets and pictures.

**What only tests may do:** neither the way to the test server nor the test-only modes are in
an ordinary build, a release build with the test server fails, and packaging refuses programs
with the test-only modes.

The large random tests were made for this and not kept; the nightly fuzzing covers the same
readers and messages.

## What was not tried

- Windows 10, company-managed PCs and real devices in a network.
- A page process really taken over through a fault: the test-only modes stood in for one.
- Windows' network driver without its library, and name lookups through Windows' service.
- Whether Windows writes a crashed process's memory to a file for its error reports.
- Racing the browser while it copies a picture. The code was read: the browser copies as many bytes as
  it decided itself.
- How long an attacker's server would need for finding 1; the memory was measured with the
  pieces already there.
