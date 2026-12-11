# PROTOTYPE: a CPU-drawn page from the locked-down Windows process

Throwaway code for issue #105. It is never merged. `page.exe` runs with the restrictions of `experiments/servo/isolation/` and draws a text page in safe Rust (`src/engine.rs`). `browser.exe` owns the window and all shared memory, checks every message and paints only its own copy.

## Try it

```powershell
cargo run --release --bin browser              # needs page.exe, so run `cargo build --release` first
cargo run --release --bin browser -- --measure # all numbers, about 90 seconds; leave the window alone
```

Add `--appcontainer` to use a standard AppContainer instead of LPAC. Scroll with the wheel, resize the window, and use the buttons to make the page process misbehave. The coloured bar at the left edge changes with every frame; it is how mixed pictures are found.

## Answer: yes

The page process had an AppContainer token with no capabilities, low integrity, a filtered token without admin rights, Win32k disabled and no child processes. All of that was read back before it ran. LPAC showed in its effect: a file open to all app packages was refused under LPAC and allowed under AppContainer. The pixels on the screen were exactly those the page drew.

Measured on 2026-12-11: Windows 11 build 26200, Ryzen 5 5600, RTX 3060 Ti, two 1920x1080 screens, one drawing thread. Full output is in `results/`. The numbers below are LPAC medians with one shared buffer; AppContainer gave the same within noise.

| Per scroll step, whole page redrawn | 1200x820 | 1920x940 | 3840x2160 |
| --- | --- | --- | --- |
| Draw, in the page process | 0.9 ms | 1.6 ms | 8.4 ms |
| Both messages | 0.02 ms | 0.03 ms | 0.03 ms |
| Copy to the browser's own picture | 0.14 ms | 0.26 ms | 1.5 ms |
| Paint | 0.4 ms | 0.6 ms | 1.0 ms (see limits) |
| Wheel turn to painted window | 1.5 ms | 2.5 ms | 11.0 ms |
| 95 of 100 were within | 2.0 ms | 3.1 ms | 12.3 ms |
| Shared memory, one buffer | 3.8 MiB | 6.9 MiB | 31.6 MiB |
| The browser's own picture | 3.8 MiB | 6.9 MiB | 31.6 MiB |

- **Isolation costs little.** The same drawing in an ordinary process took 0.7, 1.3 and 7.2 ms. Passing the picture over adds about 0.2 ms at 1200x820 and 1.5 ms at 4K.
- **One shared buffer is enough.** A second one did not shorten the wait at any size, and at 4K did not raise the frame rate.
- **The page process** used 0.6 MiB of its own before drawing. The prototype's font library adds 20 MiB; that is the library, not the method.
- **Starting** a page process until its first picture: about 45 ms.

### Resize

- A new size was painted 7 ms after one resize at 1200x820, and about 40 ms near 4K.
- 200 quick resizes ended with the right size, shared memory peaked at 21 MiB and was freed, and the window's thread never kept anything waiting longer than about 4 ms.

### When the page process misbehaves

| What it does | What the window does |
| --- | --- |
| Hangs while drawing | Keeps the last picture and keeps working. Noticed after 5 to 6 s (the limit we chose plus the 1 s between checks) |
| Crashes | Keeps the last picture. Noticed in about 4 ms |
| Sends bad data, 12 kinds | Ends the process within about 1.5 ms and keeps the last picture |
| Keeps writing after handing a buffer over | Its own page shows mixed pictures. Nothing else is touched |

In every case the window's thread kept nothing waiting longer than about 4 ms. A new page process had a picture about 45 ms after being started.

### Tearing

With the page standing still, 0 of 1,349 looks at the screen were mixed. Painting without a pace, 12 of 1,083 were. When a buffer is returned only after the screen's next update (`DwmFlush`), 1 of 1,373 was, and 0 of 1,375 in the AppContainer run.

## Found on the way

- **A job limit does not stop memory growth.** With a 256 MiB limit, ordinary memory stopped at 224 MiB, but shared memory the page process made itself reached 1,024 MiB, where the test stopped. This is so for the per-process limit and for the whole-job limit.
- The page process can read `C:\Windows\Fonts\segoeui.ttf`, even under LPAC.
- `user32.dll` and `gdi32.dll` do not load there, so nothing the page process links to may need them.
- "The same buffer sent twice" cannot be told from a normal new frame, because the browser copies and returns a buffer before it reads the next message. It does no harm.

## Limits

- One machine and one Windows version.
- No screen here is 4K. Of the 4K window only the visible part was painted, so the 1.0 ms is too low. Copying a whole 4K picture off screen with the same call took about 2.1 ms, so expect about 12 ms in total.
- "Painted" means that Windows accepted the picture, not that the light left the screen.
- The page is made up: text, boxes and a colour pattern, redrawn whole, with the letters' shapes kept. Real pages can cost more. Nothing here reuses unchanged parts or draws on several cores.
- One paint at 4K took 127 ms in an earlier run. It did not come back in six later series and was not explained.
