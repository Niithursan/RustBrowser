---
status: accepted
---

# A saved password never enters a page process

A password that is put into a field can be read by everything that runs in the page's process, in every browser. In own-engine tabs the browser writes every form request itself (decision record 0016), so it does not have to hand the password over at all. We decided that a page process is told only that its password field is filled, by a **stand-in**, and that the browser puts the saved password into the request as the form is sent. It does so only in a `POST` to the exact site the login is saved for. All rules are in issue #370. Nothing of this is built yet.

## Considered Options

- **Put the password into the field, as other browsers and our system-engine tabs do**: rejected. A page process that was taken over could read it and send it anywhere.
- **Send a saved password wherever the form may go**, asking first for other sites, as for typed contents: rejected. A question like that is agreed to without reading. Whoever needs it can type the password.
- **Use the real password where the stand-in fails**: rejected. A page could make it fail on purpose. If a site on the form list needs it, the owner decides again.

## Consequences

- A site whose sign-in form leads to a related host, or sends the password in an address, needs the password typed. None of the sign-in forms of the four sites on the form list does; the one of Hacker News, not seen when this was decided, was read in the owner's trial (#387).
- A redirect with 307 or 308 is followed with a saved password only within the exact site, more strictly than decision record 0016 has it for other forms.
- The browser keeps which login was chosen, not its password, and reads the store when the form is sent.
- Some dangers stay. A page process that was taken over says which field is the password and where on the site the form goes, so it can have the password sent into the wrong field of the same site, such as a public comment, or one whose contents the site shows again. The network process sees the password as it passes through. A typed password is in the page process from the first key.
- Once scripts run (milestone 4), a script that reads the field finds no password there, and sites that sign in by script fail. What happens then is decided before scripts are built.
