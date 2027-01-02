---
status: accepted
---

# Memory budgets beside the system engine, and a hard limit checked every 10 ms

The own engine has two memory numbers. A memory budget for each reading-task page is checked by our tests and never closes a page. A hard limit of 1 GiB ends a page process. We set each budget to what the system engine's first tab adds for that page with scripts off, because that is the cost of one more tab in the browser people use today. We check the hard limit every 10 ms from a thread of its own, because no Windows means without administrator rights stops a page process from taking shared memory (research for #180 in `docs/research/engine-memory-limits.md` on the branch `research/engine-memory-limits`; system engine figures for #181 in `docs/research/system-engine-memory.md` on `research/system-engine-memory`).

Amended on 2026-12-22, after the check was built (#204): it stops memory that Windows counts for the page process, and not all memory can be counted. A thread that waits on shared memory keeps it after its handle is closed, and `SharedCommitUsage` then leaves it out: 280 MiB were held at a reading of 6 MiB. Only a page that runs its own machine code can do this, and it cannot use that memory again. We know of no reading without administrator rights that shows it. The memory comes back when the process ends. The low memory rule goes by the same reading, so it can end other pages before such a process. The owner accepted this knowingly on 2026-12-29, for the opening gate (#221).

Amended on 2027-01-01 (#376), before scripts are built: what scripts hold counts toward the memory estimate (see `GLOSSARY.md`), which is then kept all the time and not only while a page is made. Near its limit of 850 MiB, decoded pictures are dropped first, because they can be made again. Then the collector (decision record 0004) finishes a full run, and only then is the script refused more. So a greedy script is stopped long before the hard limit ends the whole page. How much of the estimate scripts may take is still open (#380).

## Considered Options

- **Compare with the system engine's renderer process alone**: rejected. It leaves out WebView2's GPU process, whose work our page process does itself on the CPU.
- **One budget for every page**: rejected. The pages differ by a factor of three in the system engine, and a flat number would hide steps backwards on small pages.
- **Count only private memory, as the system engine figures do**: rejected for our side. Our number is private plus shared memory, and the browser's copy of the tab's picture, which is the stricter comparison.
- **Check once a second on the browser's thread, as milestone 1 does**: rejected. A hostile page could write about 14 GiB (estimated) in that time, and a busy browser thread can make the check later still.
- **The undocumented job limit for shared memory**: not used. It refuses mapping a section but not making or reserving one, and could change without notice.
- **Fall back to `TotalCommitUsage` on Windows without `SharedCommitUsage`**: rejected. A limit that cannot see shared memory misses what it exists to stop.
- **Let own-engine tabs sleep**: rejected for milestone 2. With no disk cache, waking would fetch everything again, and the system engine's sleeping gave back only 3 to 8 MiB a tab.

## Consequences

- A tab's budget counts its page process (private plus shared) and the browser's copy of its picture. The network process is shared, so it is left out of every tab's budget and has a hard limit of its own, 256 MiB.
- Each task page is measured from saved copies in a 1920x1080 window at scale 1, the system engine with the #181 harness at the same size. Our highest reading while the page opens and scrolls from start to end, at 100% and at 150% zoom, must be at or below the system engine's number, with no margin. Task pages the research did not measure are measured the same way first.
- The illustrated Pride and Prejudice is checked the same way (about 114 MiB). This needs pictures decoded near the size they are shown at and dropped when far off screen; the 256 MiB limit on decoded pictures held at once stays.
- With scripts off, `loading="lazy"` pictures are fetched at once, as the HTML standard says.
- A hidden tab keeps its page process but gives up both copies of its picture and its decoded pictures.
- Unpacked (gzip) contents count in the page process. The cap per file is set with the other limits for real pages.
- A page that a broken engine runs its own machine code in can still take the computer's free memory for a short time before it is ended: measured medians of 4 to 10 ms and 74 ms at the longest, for a page process that took 1.1 GiB at once without writing to it (estimated before as 10 to 20 ms). This is accepted. For memory that is not counted, see the amendment above.
- When Windows reports that memory is running low, the browser ends the biggest own-engine page process, a hidden one before the shown one.
- At the hard limit, or when ended for low memory, the tab shows its stopped page with "Try again" (which is Reload) and "Open in system engine", with a sentence for each cause. Nothing restarts by itself.
- Real sites open only on Windows that has `SharedCommitUsage` (from the September 2023 updates of Windows 10 22H2 and Windows 11 22H2). Elsewhere the own engine refuses them and says why; test pages still open. In every build, real sites open only on Windows 11 or later, where the attack tests passed (decision record 0014, as amended on 2026-12-23; before, this was for public releases only).
- The network process ending makes every page still loading fail; pages already loaded stay.
