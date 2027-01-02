---
status: accepted
---

# A site is one exact origin, and a page process gets only what a short list allows

A page process never holds two sites (decision record 0005), but that record did not define a site for real addresses. We decided that a site is one exact origin: scheme, host and port. Browsers group by registrable domain because scripts could once join subdomains, and script-free view runs no scripts. We also decided that the browser hands a page process only page contents, style sheets and pictures that pass a short list of checks, and that no address outside the public internet is ever contacted. The research is in `docs/research/engine-network-isolation.md` on the branch `research/engine-network-isolation`.

Amended on 2026-12-22: there is one exception to the last rule. Windows' own certificate check contacts the addresses that a server's certificate names, over plain HTTP and on any host and port, private ones included, before the server is trusted. A hostile server can so make the computer send a request it chose, but does not see the answer. This was proved in the review of pull request #265, and the library offers no switch for it. We keep Windows' check, because it follows the computer's own trust settings. The network process (decision record 0008) must stop the requests to private addresses, and a test must show it, before any real site opens.

Amended again on 2026-12-22 (#212): the exception is closed, though not by the lockdown, which leaves most private addresses open. Windows lets a program replace the function with which it asks for what a certificate names. The network process does so, and ours asks only public addresses, on port 80 without encryption, since these files are signed themselves. Which certificates are accepted stays Windows' decision, but it now decides without what ours may not get: a list of withdrawn certificates that is only at another port, over `https`, behind a redirect or over 4 MiB is missing, and the certificate then counts as good. That was not found on any site tried, and not measured more widely. Refusing to ask at all was rejected, because withdrawn certificates would be accepted, and sites that forget to send their issuer's certificate would not open.

Amended on 2026-12-23 (#220): an address on the public internet can still be in the visitor's own network, because IPv6 gives every device there a public one. So addresses in the same network as one of this computer's own are refused as well, for pages, files and what certificates name. The first 64 bits are compared for IPv6 and 24 for IPv4. A website in the same part of a network as the computer, such as a university's own, can then not be read in the own engine; the system engine opens it. The router's public IPv4 address and other parts of a divided network are not recognised, which the owner accepted.

Amended on 2026-12-31 (#301): Windows' decision about a certificate no longer stands alone. The certificate also has to list the site itself, a name among its names and a number among its numbers, which Windows does not insist on and public issuers have to do. A certificate whose check is still going on when the time for an answer is over counts as a bad one.

Amended on 2027-01-01 (#366, decision record 0015): cookies follow the registrable domain, so the Public Suffix List is used for them, and only for them. Which page process may hold which page still goes by the exact origin. Not built yet.

Amended again on 2027-01-01 (#367, decision record 0016): the same list also tells related hosts from other sites when a form is sent and in the `Sec-Fetch-Site` header. Of a site's Content Security Policy, `form-action` is followed. Not built yet.

## Considered Options

- **Scheme and registrable domain, as Chromium and Firefox do**: rejected. It needs the Public Suffix List, about 10,600 rules to ship and keep current, and groups more than an exact origin. It would save starting a page process, about 45 ms, when moving between subdomains.
- **Block only known bad answers from other sites, as Chromium's response blocking does**: rejected. Only style sheets and pictures ever cross sites here, so a list of what may pass is shorter and stricter.
- **Accept wrongly labelled style sheets on quirks mode pages, as the HTML standard does**: rejected. The browser would have to trust the page process about the page's mode.
- **Let a typed address reach the local network, as other browsers do**: rejected. Reading public sites does not need it, and the system engine can open it.
- **Allow every port except a list of risky ones**: rejected. Every address checked on the reading list uses 443.

## Consequences

- The browser follows all redirects first and then compares only the final address. The same site keeps the page process; another site gets a new one. This holds for links, typed addresses, back and forward. Reload always starts a new one, and so does moving between a test page and a real site.
- A page opens only as `text/html`, a style sheet passes only as `text/css`, and a picture only if its first bytes match a format we decode. SVG, if we support it, passes by its declared type.
- `Cross-Origin-Resource-Policy` is obeyed. Without the Public Suffix List `same-site` is treated as `same-origin`, so some pictures that a site shares between its subdomains will be missing. This is looked at again if a site on the reading list is affected.
- Only port 443 and public addresses are contacted, checked on the address really connected to and again for each redirect. If a name has public and other addresses, only the public ones are used. `localhost`, `.localhost`, `.local`, names without a dot and addresses with a username or password are refused before any lookup.
- With a page or a style sheet the page process gets the contents, final address, declared encoding and compression; with a picture only the contents. For a refused file it learns only that it could not be loaded. The browser counts reasons as codes, never with addresses.
- A request that a correct page process could never send ends it. A correct request that the rules refuse only makes the file missing.
- A site's own content rules (Content Security Policy) are not applied in milestone 2. An injected picture or style may load where other browsers block it, and a page may look slightly different.
- A page process that was taken over can send out what it holds, by putting it in the address of a picture. This is accepted: it holds one site's page and files, without cookies or sign-ins, though some pages are readable only from where the person is, such as journals on a university network. (Amended on 2027-01-01: once cookies are built, it may hold a signed-in page, though never a cookie. The owner accepted that for throwaway accounts only; see decision record 0015. Accepted with it in #373: it can also send out what the person types there, passwords included, and have a saved password sent into the wrong field of the same site.)
- Scripts or cookies would reopen this record, because both have rules that follow the registrable domain.
