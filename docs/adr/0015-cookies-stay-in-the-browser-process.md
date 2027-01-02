---
status: accepted
---

# Cookies stay in the browser process, and related hosts may share them

Signing in needs cookies. We decided that the browser process alone keeps the own engine's cookies, in a small package of our own that follows RFC 10025 (December 2026). The network process sees them only as they pass through, and a page process never gets one. Hosts under one registrable domain may share a cookie, which needs the public suffix list that decision record 0010 had rejected. A page process still holds one exact origin. All rules are in issue #366; the research is in `docs/research/cookies.md` on the branch `research/cookies`. Nothing of this is built yet.

## Considered Options

- **Keep cookies in the network process, as Chromium does**: rejected. A process that reads hostile bytes would hold every site's cookies at once, and it cannot use Windows' encryption for the person's account.
- **Accept only cookies for one exact host**: rejected. A sign-in at `login.example.com` would not count at `www.example.com`. 11 of 30 public pages asked set a cookie for a whole domain.
- **Accept shared cookies without the public suffix list**: rejected. Any site under `co.uk` could plant a cookie in all others there.
- **The library `psl` for that list**: rejected. Each update would need a library record. The official file is data, and its official tests check our reader.
- **A cookie library**: rejected. None that is mature knows `SameSite`, the name prefixes and the limits, which are the parts that protect.
- **Send a cookie without `SameSite` along with forms from other sites**, always as Firefox does or for 2 minutes as Chromium does: rejected. Such a cookie counts as `Lax`. Chromium's exception is added only if a site on the form list needs it.
- **Bring session cookies back with restored tabs**: rejected. A cookie without an expiry date is never written to disk and ends when the browser closes, so some restored tabs come back signed out.

## Consequences

- Every address that a page passes through while it opens gets and sets its own cookies, because sign-ins set them on redirects. A tracker on the way can therefore recognise the person. Style sheets and pictures are asked for with cookies only from the page's own origin.
- The browser decides from its own knowledge who opened a page, never from what a page process says. Tabs and the saved session have to remember it, because Reload, Back and restored tabs count as the page was first opened.
- The file is encrypted as a whole for the Windows account, so it does not show which sites were visited. It does not protect from a program that runs as the same person, as with saved logins (decision record 0001).
- A damaged file is replaced by an empty one, with a notice, unlike saved logins, because signing in brings cookies back.
- The list of public suffixes is refreshed for each release, and a release with a list older than 30 days is refused. Under a suffix added since, hosts could share cookies.
- Some accepted risks grow. A network process that was taken over sees the cookies it carries and can plant others. A page process that was taken over can send out the text of a signed-in page, though not the cookie. Sites can recognise the person from visit to visit. The owner accepted this on 2027-01-01 for throwaway accounts only; issue #373 decides about real ones.
- No finished sign-in had been seen when this was decided. The owner's trial (#387) then saw Hacker News and LWN: the one cookie that each keeps on disk is for its own host only, with `Secure` and `SameSite=Lax`, which fits this record. Cookies without an expiry date could not be seen. The Arch Linux forums and SourceHut were not tried. If one of them shows something else, this record is corrected.
