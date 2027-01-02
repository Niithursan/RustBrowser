---
status: accepted
---

# Real sites open behind two gates, and public builds stop opening them after 60 days

Opening real websites means reading bytes from anyone. We decided on two gates (see `GLOSSARY.md`). The opening gate must be passed before any build opens a real site, the owner's included, and it asks for safety only. The release gate must be passed before a public release may contain the own engine's switch. Rust Browser has no updater and its builds are not signed, so a security fix never reaches someone who does not update. A public build therefore stops opening real sites in the own engine 60 days after it was built. The conditions of both gates are listed in issue #191.

Amended on 2027-01-01 (#373): there is a third gate, the form gate. It must be passed before any build, the owner's included, gives a real site cookies, anything a person types or chooses in a form, or a saved login. Like the opening gate it asks for safety only, is held by one constant in the code, opens with one pull request that the owner approves, and is shut again by a flaw that breaks one of its promises. Shutting the opening gate shuts it too. Its conditions are listed in #373. Once it is passed, the owner uses throwaway accounts only. Real accounts, and a public release whose own engine has cookies and forms, both wait for a review of the border around the page process (lockdown, messages, cookies and forms) by someone outside. A public release without that review can contain the switch only with the form gate shut. Not built yet.

## Considered Options

- **Allow real accounts after some months without trouble** (2027-01-01): rejected. That nobody noticed a flaw does not show that there is none.
- **Ask for the outside review at the form gate already** (2027-01-01): rejected. Throwaway accounts lose little, and without real sign-ins nobody could find out what the sites really do. If no reviewer is found or can be paid, throwaway accounts are where it stays.
- **Send searches and other `GET` forms before the form gate** (2027-01-01): rejected. What is typed reaches the page process either way, and one rule is easier to test and to shut.
- **Ask for correct layout, speed and memory budgets at the opening gate too**: rejected. They protect nobody, and real pages would first be seen at the very end.
- **Let the owner look at real sites before the gate**: rejected. A hostile page is as dangerous on the owner's PC as on any other.
- **Rely on people to update by hand**: rejected. Someone could read hostile pages with a vulnerable version for years.
- **Build a signed updater first**: put off. It is a project of its own (`packaging/windows/UPDATE_SECURITY.md`), required before the own engine becomes the default. The expiry needs no server, no signing and no contact with us.
- **Require a review by an outside person**: rejected for script-free view that is off by default. A fresh agent attacks the code before the opening gate instead. That is not an independent review, and we say so. (Done on 2026-12-23 in #220: `docs/research/engine-attack-review.md`.) The milestone that adds scripts must answer this again.
- **Read every line of the libraries ourselves**: rejected. We use reviews that others publish, through `cargo vet`, and write a short record for each library or version they do not cover.

## Consequences

- One constant in the code holds the opening gate shut. A single pull request turns it on, with the evidence for each condition on its exact commit, and the owner approves it. A flaw that breaks one of the gate's promises turns it off on `main` first; the fix and its test come after that. (Passed with issue #221, whose pull request has the evidence. How to shut it again is in `SECURITY.md`, "Shutting the opening gate again".)
- Once a public release contains the switch, the next release has to follow within 60 days, or real sites stop opening in the own engine for everyone. A notice says so during the last 14 days. The rest of the browser is not affected, and test pages still open. The expiry goes by the PC's own clock.
- In a public release, real sites open only on Windows versions on which the attack tests passed under the full lockdown. Today that is Windows 11. This narrows decision record 0011. (Amended on 2026-12-23, when it was built (#229): the rule holds in every build, also from source, and is "Windows 11 or later": later versions need no new test, because the lockdown is confirmed at every start.)
- While the PC's clock is set to a time before the build, no real site opens either, because the build's age is then unknown. The refusal page says that the clock is wrong. (Added on 2026-12-23, #229.)
- Saved pages, memory budgets and speed goals hold back only releases that contain the switch. This narrows decision record 0007.
- A serious flaw is fixed in a release within 7 days of a fix existing. If there is no fix after 30 days, a version without the switch is released. An urgent release that contains nothing but the fix may skip the owner's trial, the speed goals and the memory budgets. It never skips the safety tests.
- Passing the release gate does not end the hold on releases that the owner set on 2026-12-21 (`AGENTS.md`). Ending that needs scripts, whose milestone adds conditions of its own to this gate. (Amended on 2027-01-01, #385: the hold can end once the own engine passes the majority bar. It works on at least 60 of 100 sites that are drawn at random from Chrome's public list of the most visited ones and were not known while it was improved, and it is stable in 14 days of daily use. The bar and this gate are separate: the first is about releases at all, the second about the switch in them. During the hold, a serious security flaw in the published browser may still be fixed in a small release that the owner approves.)
