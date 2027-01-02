---
status: accepted
---

# The script engine is a package of its own, runs bytecode and contains no `unsafe`

The own engine gets its own script engine (see `GLOSSARY.md`) in milestone 4. A page process cannot make machine code while it runs, so scripts are interpreted. We decided that the script engine translates scripts into register bytecode and runs that in one loop, holds objects as numbers into tables like the page's nodes (decision record 0004), and lives in `engine/script/`, a package that knows nothing about pages. All of its own code is safe Rust, without exceptions. The figures and sources are in `docs/research/javascript-engine.md` on the branch `research/javascript-engine`, and the full answer is in issue #375. Nothing of this is built yet.

## Considered Options

- **Walking the script's syntax tree**: rejected. It recurses as deep as the page's code, can hardly stop halfway, and was the slowest in our test.
- **Stack bytecode**: kept as the way back if giving out registers turns out too complicated. It is simpler, but needs more instructions, and choosing the next instruction is what costs most in safe Rust.
- **Values of 16 bytes**: put off. Eight bytes save memory and were mostly no slower. The value is one opaque type, so its size can change later. The price is a shorter counter: a slot whose counter is used up is never used again.
- **Modules inside `engine/`**: rejected. In a package of its own, the public JavaScript tests and fuzzing run the script engine without a page, and its rules are checked apart.
- **`unsafe` where it is faster**, as in most Rust engines: rejected. Scripts are written by strangers, and no case we looked at needs `unsafe` to be correct. If speed falls short, the design changes, not this rule.
- **Taking over or translating parts of other open-source engines**: rejected. It would no longer be our own engine, and we would inherit their mistakes and licence duties. Ideas, measurements and the public tests are free to use.

## Consequences

- A script can stop after any instruction and go on later, so a page process still answers the browser during a long one. It can also pause in the middle of a call that waits for the browser or the person. No other script of that page runs meanwhile.
- Built-in functions that often call the page's code, such as `sort`, `replace`, promises and getters, hand control back to the loop. Rare ones may run nested to a fixed depth. Nested calls can be stopped but not paused, so a call that would have to wait fails there.
- Every change to an object goes through one place, so that memory can be collected in small pieces. One collector covers script objects and nodes: the script engine runs it and asks the page's side what each node leads to.
- The script engine says what it needs from a page, and `engine/` provides it. The public JavaScript tests provide a second, tiny page side.
- Text in scripts is stored in 16-bit units, or in one byte for each where that is enough, and converted on its way to and from the page. Half of a split character becomes U+FFFD in the page, where other browsers keep it.
- `eval` and `new Function` also make only bytecode, so the Windows restriction on making code stays.
- Scripts run on the page process's main thread, and the types refused in `engine/` (decision record 0007) are refused here too. Reading large scripts on the second core needs a measurement and the owner's approval.
- `libm` is the only library beyond the Unicode ones that decision record 0003 already allowed.
- Speed is checked once the language core runs, before most built-in functions are written. On the owner's PC, loops, calls, objects and arrays, and reading and translating the script list's scripts, may each take at most 3 times as long as in V8 without its compiler. If that is missed, the owner decides before work goes on. The 3 is our own choice.
