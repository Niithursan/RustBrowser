---
status: accepted
---

# The own engine runs in one locked-down process per tab and site

Web pages are untrusted, so a page that breaks the own engine must not reach the browser, the computer or another site. We decided that the own engine runs only in a page process (see `GLOSSARY.md`), from milestone 1 on, although that milestone opens only our own test pages. Each tab has its own, and it never holds two sites: going to another site starts a new one. Parsing, styles, layout, drawing, image decoding and later scripts all happen there. The browser keeps the window, input, tabs and history, and paints its own copy of each picture. The measurements are in `experiments/own-engine/cpu-page-prototype/README.md` on the branch `prototype/cpu-page-locked-process`.

Amended on 2026-12-21, before real sites open: each page process also gets a Windows container (AppContainer) of its own. Until then all of them shared one, so a page process that was taken over could open another one, share memory with it and leave files behind. The measurements are in `experiments/own-engine/page-process-isolation/README.md` on the branch `prototype/page-process-isolation`.

Amended on 2026-12-22, before real sites open: a thread of the browser that does nothing else now checks the memory of every page process every 10 ms and ends one over 1 GiB itself. Until then the browser's main thread did so once a second, which left a hostile page a second or more to take the computer's memory. Decision record 0011 has the reasons and the risk that is left.

## Considered Options

- **Run inside the browser first, and move out later**: rejected. The first page would come sooner, but the engine could come to depend on things the sandbox forbids. There is no such mode in the product; only the engine's tests run it without the page process.
- **One process for all pages, or one per site shared by its tabs**: rejected. The first mixes sites; with the second, one crash loses several tabs. The price is more memory with many tabs.
- **A separate process for decoding images**: rejected for now. The chosen decoders are Rust without C code and the page process is already locked down. A decoder written in C would reopen this.
- **One container for each site and tab**: rejected. It saves about 16 ms on a reload, but its folder has to be managed, and a new page process could find what the one before left there.
- **A spare page process kept ready**: rejected. It would save about 45 ms per start, but memory ranks above speed.
- **Continue with weaker protection when the lockdown fails**: rejected. The page does not open, and no setting changes that.

## Consequences

- The page process opens no files and has no network. The browser gives it everything it needs, even where Windows would allow more. Fonts are shared read-only; page content and images are copied.
- On Windows it runs under LPAC without capabilities, Win32k or child processes. It is a small program of its own, because `user32.dll` and `gdi32.dll` do not load there. (Amended on 2027-01-01, #302: nor can it make code while it runs, which also rules out a compiler for scripts in this process, or load libraries from other computers or from files that programs with low rights can write.)
- Every page process starts in a new container with a random name that is never used again. Its folder and registry entries are deleted while the process is still paused, before any page code runs. This adds about 16 ms to a start. Containers left by a browser that crashed in between are cleared at the next start.
- A page process does not learn the name of the person's Windows account. (Added on 2027-01-01.) So the programs run from a folder in `%ProgramData%` instead of the person's temporary folder, and the browser erases what Windows writes of the browser's own path into the paused process. If that fails, the page does not open.
- At every start the browser reads back from Windows that the process is in its own container and that the folder is gone. Attacks from one page process on another run in automated tests, not at every start, because a page process should not be told about others.
- If the container cannot be made, confirmed or deleted, the lockdown has failed and the page does not open, test pages included.
- The engine stays a library without `unsafe` that knows nothing about processes. The `unsafe` code for processes and shared memory lives in one small Windows package used by both sides.
- The browser treats every message as hostile. One that a correct page process could not send ends that process. A followed link is only a request.
- A page process may use 1 GiB, a first estimate. Windows enforces it for ordinary memory only, so the browser also checks the total, shared memory included, every 10 ms. A hostile page can still take much memory before it is ended and disturb the whole computer. Decision record 0011 accepts this for real sites too and has what was measured; `SECURITY.md` also has what the check cannot see.
- If drawing moves to the GPU, it needs another process, because Direct3D 11 does not work in this one.
