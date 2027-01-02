---
status: accepted
---

# Real sites are tested from saved pages in a private repository

Automated tests of real sites never visit them. They use saved pages, kept in a separate private GitHub repository that CI reads with a read-only key. This public repository holds only their addresses, dates and checksums. Beside each saved page lies the system engine's result for it with scripts off, recorded once, and the own engine is compared with that. Tests of the network process use a small server of our own on the same machine.

Amended on 2027-01-01 (#372), before forms and cookies are built: pages behind a sign-in are never saved, not even from throwaway accounts, because they hold an account's name and secret tokens, and agents read the private repository. For those pages alone, the imitation rejected below is used: our own test server imitates how the four sites with signing in on the form list take a login and answer forms, from facts noted about them and without their text. This guards less than saved pages do. A change on the real site goes unnoticed until the owner, who repeats signing in on the live sites before each release, meets it. Signed-out pages with forms are still saved.

## Considered Options

- **Saved pages in this repository**: rejected. The repository is public, so committing a page republishes it. The terms of Hacker News and lite.cnn.com forbid that, no licence was found on danluu.com, and reader comments on LWN belong to their authors.
- **Only the openly licensed sites, the others imitated**: rejected. An imitation shows what we thought of, not what the site does.
- **Saved pages on the owner's PC only**: rejected. No pull request would be checked against a real page.
- **Visiting the live sites from CI**: rejected. Pages change by the hour, Project Gutenberg allows human users only, and Hacker News asks robots to wait 30 seconds between requests.
- **Comparing exact pictures of real pages**: rejected. Every harmless change in drawing would break them. Exact pictures stay for test pages.

## Consequences

- Someone without access to the private repository cannot run these checks. A pull request without the key, such as Dependabot's, skips them with a visible note, and they run on `main` after merging.
- Reports and files that CI uploads must not contain text or pictures from a saved page, because CI results here are public.
- lite.cnn.com's terms forbid private copies too. The owner accepted that risk on 2026-12-21.
- A bug found on a saved page needs a small test of our own in this repository, without the site's text or pictures.
- The network process refuses local addresses and unknown certificate issuers, so its tests need a build that accepts the test server. That exception is left out of release builds when they are compiled, and a test shows that a release build still refuses the server.
- Saved pages only guard against steps backwards. The owner judges the live sites.
