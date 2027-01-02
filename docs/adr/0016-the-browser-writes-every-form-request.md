---
status: accepted
---

# The browser writes every form request, and asks before a `POST` to another site

Forms let a page cause requests that change something, and a page process that was taken over can lie about all of a form. We decided that a page process hands over only a list of names and values with the address, method, type and text encoding. The browser checks it, decides whether it may be sent and writes the request with all its headers. A `POST` to any site but the page's own and its related hosts is sent only once the person agreed to a question that names the other site. All rules are in issue #367. Nothing of this is built yet.

## Considered Options

- **The page process sends finished bytes**: rejected. The browser would pass on what it cannot check, and a saved password could never be put in only as the form is sent.
- **Send to other sites without asking, as other browsers do**: rejected. Cookies that say nothing about `SameSite` stay behind already, but a forged form can also sign the person in as somebody else, which needs no cookie.
- **Ask only when a form with a password goes to another site**: not enough alone. Only the page process knows which field is a password. That question is asked as well for a `GET`, but protects only from careless or tricky pages.
- **Tell other sites the origin in `Referer`, as other browsers do**: rejected. `Origin` says it where a form needs it.
- **Repeat a `POST` after a connection that closed, or send it again on Back**: rejected. Both could post or change something twice.

## Consequences

- A press counts only if the browser itself passed it on: a click, Enter or Space, each for one form or link within 5 seconds.
- `Origin` goes with every `POST` and `Sec-Fetch-*` with every request, so sites can refuse forged forms. Telling related hosts from others in these headers, and when to ask, uses the public suffix list, which decision record 0010 had allowed for cookies only.
- `Referer` carries the full address within one site and is not sent to others. A site that insists on it from another site fails.
- A redirect with 307 or 308 sends the form on, so to another site it asks too. Otherwise a page could send the form to itself first and get around the question.
- The list of a tab has to hold more than addresses: the answers to the latest `POST`s, kept in memory for Back. What was sent is kept in memory only while its answer shows, for Reload, which asks first. Neither is ever written to disk.
- A page that answers a `POST` may forward by itself once within its site and related hosts, because some sites answer a sign-in so. Every other forward still asks.
- Of a site's Content Security Policy only `form-action` is followed.
- No finished sign-in had been seen when this was decided. In the owner's trial (#387) signing in worked in Edge without scripts on Hacker News and LWN, but nobody saw the redirects that follow the password, and the Arch Linux forums and SourceHut were not tried. The own engine's first real sign-ins have to check this. If they show something else, this record is corrected.
