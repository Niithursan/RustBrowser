# Passing drawn pages and input between a locked-down page process and the window

Research for issue #101, read on 2026-12-11. "Page process" means the locked-down process that will run the own engine. "Browser" means the process that owns the window.

## Short answer

1. In none of the three engines does the page process draw to the window. It hands over pixels, a texture or drawing commands, and a more trusted process shows the result.
2. Pictures drawn on the CPU travel in unnamed shared memory, passed as a handle. This works from AppContainer and LPAC with Win32k disabled (checked here).
3. Direct3D 11 does not work there: creating a device failed, even with WARP, Windows' software renderer. A GPU route needs a separate, less locked-down graphics process.
4. Tearing is prevented by ownership: the page process leaves a buffer alone until it is returned. A hostile one can ignore that, so the browser shows only its own copy.
5. Each resize gets a new number; frames with an old number or a wrong size are dropped.
6. Input goes the other way as small typed messages. Mouse moves and wheel turns are merged, and a missing reply reveals a hang.
7. For #105: the browser creates and sizes all memory, accepts no handles back, checks every message and copies each frame into a private bitmap.

## How this was checked

- Source was read at fixed versions: Chromium [160.0.8195.19][cr-tag], Firefox commit [98c13f2][fx-commit] and WebKit commit [3d20da2][wk-commit]. No code was copied.
- Windows behaviour comes from Microsoft Learn.
- **Checked here** marks results of a small throwaway C++ program run on Windows 11 build 26200. They are our measurements, not documentation. See [What works from the locked-down process](#what-works-from-the-locked-down-process) for the results and their limits.
- "Inference" marks our own reasoning.

## Who draws, who owns the memory, who shows it

| Engine and mode | What the page process sends | Who creates the memory | Who puts it on screen |
| --- | --- | --- | --- |
| Chromium, CPU drawing | Tiles in shared memory, plus a frame that says where they go | Page process | The GPU process combines the tiles and draws to the window |
| Chromium, GPU drawing | Paint commands | GPU process creates the textures | GPU process |
| Firefox (WebRender) | A display list, with fonts and images in shared memory | Page process | The compositor. In CPU mode it draws into a buffer that the browser created, and the browser copies that to the window |
| WebKit on Windows, simple pages | One bitmap with the changed area, plus rectangles | Page process | The browser copies it into its own bitmap and paints that |
| WebKit on Windows, layered pages | Layer updates to its GPU process | Not traced further | GPU process, or a bitmap passed back through the page process |

WebKit's simple path is the closest to what #105 needs: no graphics process, and the browser keeps its own copy. Firefox's CPU buffer is the best example of memory created by the browser.

## Chromium

**Drawing on the CPU.** The page process draws tiles into shared memory that the software compositor reads directly ([how cc works][cr-cc]). The page process creates the memory and sends the handle ([client_shared_image_interface.cc][cr-client]).

**Checks on the size.** The service recalculates the size with overflow checks, rejects a row length ("stride") that is misaligned or too short, and maps only the size it calculated ([shared_memory_region_wrapper.cc][cr-wrapper]). It does not copy the pixels first ([shared_memory_image_backing.cc][cr-backing]). Inference: that is acceptable for pixels, where a late change only spoils the picture, but not for data that gets parsed. Chromium's own rule is to copy data out of shared memory from an untrusted process before processing it ([mojo.md][cr-bigbuffer]).

**Checks on the handle.** Chromium refuses memory sections that map an executable image, and checks that a handle has the expected access. When it creates memory it removes extra rights from the handle and sets an empty access list ([platform_shared_memory_region_win.cc][cr-shm]). Firefox's equivalent explains the empty list: without it, a process could turn a read-only handle back into a writable one ([SharedMemoryPlatform_windows.cpp][fx-shm]). Chromium also rejects "pseudo handles", because a failed open could otherwise pass on a handle to the process itself ([Windows handle guidelines][cr-handles]).

**Moving handles.** The trusted side copies handles into and out of the other process with `DuplicateHandle` ([platform_handle_in_transit.cc][cr-transit], [channel_win.cc][cr-channel]).

**To the window.** In CPU mode the compositor has three kinds of output ([software_output_device_win.cc][cr-sod]):

- a GDI copy of the changed rectangle to the window;
- a DXGI swap chain shown through DirectComposition ([swap chain version][cr-swap]);
- for layered windows, shared memory that the browser process draws with `UpdateLayeredWindow` ([layered_window_updater_impl.cc][cr-layered]). The reply to `Draw` says when the memory may be changed again ([layered_window_updater.mojom][cr-layered-mojom]).

**Tearing.** The compositor returns buffers for reuse (`ReclaimResources`). It also acknowledges each frame, which stops a page from sending frames faster than they can be handled ([compositor_frame_sink.mojom][cr-sink]).

**Resizing.** Each size has an identifier whose numbers may only increase ([local_surface_id.h][cr-lsid]). The compositor closes the connection when the identifier goes backwards or the frame size does not match ([compositor_frame_sink_support.cc][cr-support], [compositor_frame_sink_impl.cc][cr-sinkimpl], [surface.cc][cr-surfacecc]). Pages are assumed to be untrusted, so waiting for their frames has a deadline ([surface.h][cr-surface]). On Windows the browser does not normally block the resize, and it sets a background colour for uncovered space ([delegated_frame_host.cc][cr-dfh]).

**GPU surfaces.** Shared Direct3D textures are created as NT handles with a keyed mutex ([d3d_image_backing_factory.cc][cr-d3d]). The GPU process has a weaker sandbox than the page process: a stricter token "breaks both the DirectX backend and the OpenGL backend", and the process is connected to the interactive desktop ([gpu_process_host.cc][cr-gpuhost]).

**The sandbox itself.** Page processes have Win32k disabled ([sandbox.md][cr-sandbox]). An AppContainer for page processes exists but is off by default in this version ([features.cc][cr-appcontainer]). So Chromium does not prove our exact combination.

## Firefox

**From the page.** Content processes turn the page into a self-contained display list. Drawing happens in the GPU process on some platforms ([rendering overview][fx-overview]). The messages are `SetDisplayList` and `UpdateResources`, the second with shared memory attached ([PWebRenderBridge.ipdl][fx-wrbridge]). The receiver checks offsets and lengths before reading ([IpcResourceUpdateQueue.cpp][fx-queue]).

**The CPU buffer.** It is used only with software WebRender ([CompositorWidgetChild.cpp][fx-widget]). All of it is in [RemoteBackbuffer.cpp][fx-backbuffer]:

- The browser process creates the memory, takes the size from its own window (`GetClientRect`) and duplicates the handle into the compositor's process.
- Two events signal "request ready" and "response ready". The compositor waits for the answer before it continues, so there is one owner at a time.
- On a resize the browser makes a new buffer and copies the old pixels into it.
- The browser copies a paint request out of shared memory before acting on it. A request holds at most eight changed rectangles, and each is cut to the buffer's bounds.
- The buffer is a GDI bitmap (a DIB section) on top of the shared memory, copied to the window with `BitBlt` ([GdiBackBuffer.cpp][fx-gdi]).

Two limits for our use. The other side here is Firefox's compositor, not a content process, so this code has a more trusted partner. And the waits have no time limit, which the browser must never allow with a page process.

**GPU surfaces.** A shared texture is locked through its keyed mutex with a 10-second limit, and a timeout is logged and reported ([TextureD3D11.cpp][fx-texture]).

**The sandbox itself.** Win32k is disabled for content processes by default ([StaticPrefList.yaml][fx-pref]), on Windows 10 version 1709 or later and only when all media decoders run in other processes ([nsAppRunner.cpp][fx-apprunner]). Content processes are restricted through token, job and integrity levels ([sandboxBroker.cpp][fx-broker]). We found no AppContainer for content processes in that file; its LPAC setup is used for a utility process.

## WebKit on Windows

**From the page.** The page process draws the changed area into a shared bitmap and sends it with the changed rectangles and a scroll offset. It sends no further update until the browser confirms ([DrawingAreaWC.cpp][wk-page], [UpdateInfo.h][wk-updateinfo]).

**In the browser.** The browser maps the bitmap, applies the scroll and copies the changed rectangles into its own bitmap ([BackingStoreSkia.cpp][wk-store]). `WM_PAINT` draws from that private copy ([WebView.cpp][wk-view]). Inference: a hung page process therefore still leaves a picture that can be repainted.

**Resizing.** The browser drops its old bitmap, adds one to a state number and sends the new size. Updates with another number are not used ([DrawingAreaProxyWC.cpp][wk-proxy]).

**Checks.** The shared memory must be at least as large as the stated bitmap size needs, with overflow checked ([ShareableBitmap.cpp][wk-bitmap]). Mapping uses the stated memory size ([SharedMemoryWin.cpp][wk-shm]), and Windows refuses a size beyond the real one (checked here). The comparison of the update's view size with the expected size is only a debug assertion.

**The sandbox itself.** The Windows launcher calls plain `CreateProcess` with no token, AppContainer or mitigation settings ([ProcessLauncherWin.cpp][wk-launcher]). WebKit on Windows is a model for moving pixels, not for isolation.

## Input

All three receive Windows messages in a trusted process and send typed events to the page process.

| Topic | Chromium | Firefox | WebKit |
| --- | --- | --- | --- |
| Form | Typed events with position, buttons, keys and time ([input_handler.mojom][cr-input]) | A message per kind of event ([PBrowser.ipdl][fx-pbrowser]) | Typed events ([WebPageProxy.cpp][wk-pageproxy]) |
| Mouse moves | Not traced | Of two waiting moves in a row, the older is dropped | A waiting move is replaced and kept in a list of merged moves |
| Wheel | Merged while one waits for a reply ([mouse_wheel_event_queue.cc][cr-wheel]) | Not traced | Queued while one is being handled ([WebWheelEventCoalescer.cpp][wk-wheel]) |
| Resize | A new surface identifier | Waiting size messages are merged (`Compress=all`) | A new state number |
| Hang | 15 seconds without a reply, then a ping with 1 second to answer ([input_constants.h][cr-hang], [render_input_router.cc][cr-router]) | Not traced | 3 seconds by default ([ResponsivenessTimer.h][wk-timer]) |

Replies come from the page process, so they can be false. They may steer scrolling, but must never grant a permission (inference).

## What the browser must check

Assume the page process runs an attacker's code. It can send any bytes, write to shared memory at any moment, stop answering, or exit.

| Risk | Check | Seen in |
| --- | --- | --- |
| Width, height or stride that overflows or reads past the end | The browser decides the size, with checked arithmetic | Chromium and WebKit check; Firefox's browser side decides |
| A frame for an old size | The size's number must match | Chromium, WebKit |
| Pixels or numbers changed while they are read | Copy once, then use only the copy | WebKit for pixels; Chromium's rule and Firefox's paint request for data |
| A harmful handle: an image section, a pseudo handle, wrong rights | Accept no handles from the page process at all | Stricter than all three |
| Memory that is reserved but not committed (`SEC_RESERVE`), so reading it faults | The browser creates the memory, committed | Inference from [CreateFileMapping][ms-cfm] |
| Changed rectangles outside the page | Limit the count, and cut each to the page's bounds | Firefox |
| Too many frames | One owner per buffer | Chromium, WebKit |
| A hang | Never wait on the window's thread; use a timer; end the job | Timers in Chromium and WebKit |
| A page that draws fake browser buttons | Limit its picture to the page area | Inference |

## What works from the locked-down process

**Checked here.** A parent started a child with no child processes allowed and an explicit list of inherited handles. It ran as the ordinary user, in an AppContainer with no capabilities, and in the same AppContainer with the LPAC opt-out, all with Win32k disabled. A fourth run was LPAC with Win32k left on. Numbers are Windows error codes.

| Operation in the child | User, Win32k off | AppContainer, Win32k off | LPAC, Win32k off | LPAC, Win32k on |
| --- | --- | --- | --- | --- |
| Map the parent's memory and write a 1200x820 picture that the parent reads | Works | Works | Works | Works |
| Map memory whose handle was duplicated in after the process was created | Not run | Works | Works | Not run |
| Signal the parent's event | Works | Works | Works | Works |
| Map a read-only handle for writing, or reopen it as writable | Denied, 5 | Denied, 5 | Denied, 5 | Denied, 5 |
| Map more than the memory's size | Denied, 5 | Denied, 5 | Denied, 5 | Denied, 5 |
| Reopen the memory with the right to change its access list (`WRITE_DAC`) | **Allowed** | Denied, 5 | Denied, 5 | Denied, 5 |
| Create its own unnamed shared memory | Works | Works | Works | Works |
| Load `user32.dll` | Fails, 1114 | Fails, 1114 | Fails, 1114 | Works |
| Load `gdi32.dll` | Fails, 8 | Fails, 8 | Fails, 8 | Works |
| Load `dcomp.dll` (DirectComposition) | Fails, 1359 | Fails, 1359 | Fails, 1359 | Works |
| Load `dxgi.dll`, `d3d11.dll`, `d3d10warp.dll`, `dwrite.dll` | Works | Works | Works | Works |
| Create a Direct3D 11 device on the graphics card | 0x8000FFFF | 0x8000FFFF | 0x8000FFFF | 0x887A0004 |
| Create a Direct3D 11 device with WARP | 0x8000FFFF | 0x8000FFFF | 0x8000FFFF | Works, with a shareable texture |

Another run put the child in a job limited to 64 MiB of memory per process. Private memory of 96 MiB was refused (error 1455), but 96 MiB of the parent's shared memory could be mapped and written. **Shared memory did not count against that limit.**

What this means:

- The CPU route has no obstacle at the memory and signalling level.
- The child cannot load GDI, so it cannot make a DIB section. To the child the buffer is plain bytes.
- Disabling Win32k, not LPAC, is what stops Direct3D 11 here. WARP is no way round it.
- Giving the page process a DirectComposition surface to draw on is ruled out too: the library does not load, and there is no Direct3D 11 device.
- That `dwrite.dll` loads does not tell us whether fonts can be read.

Limits of this check:

- It used the ordinary user token, not the filtered token from `experiments/servo/isolation/`.
- The child confirmed its AppContainer token and that Win32k was off. Asking Windows whether the token is LPAC returned error 87, as in our earlier notes, so LPAC is what we requested, not what we confirmed.
- It ran on one machine and showed nothing in a window.
- The graphics-card failure with Win32k on (0x887A0004, "unsupported") was not investigated.

## Recommended design for the CPU prototype (#105)

### Pieces

- **Own engine:** safe Rust. It draws into a `&mut [u8]` it is given, with a width, height and stride. It knows nothing about processes or handles.
- **Page-side platform package:** maps the memory, reads messages and calls the engine. Needs `unsafe`.
- **Browser-side platform package:** starts the process, creates the memory, checks messages, copies and paints. Needs `unsafe`.

### Who creates what

1. The browser starts the page process as `experiments/servo/isolation/` does: suspended, in a job, token checked, then resumed. It inherits exactly two pipe ends through `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` ([UpdateProcThreadAttribute][ms-attr]).
2. For each page size the browser creates **two** unnamed sections with `CreateFileMappingW(INVALID_HANDLE_VALUE, ...)`, `PAGE_READWRITE | SEC_COMMIT` and an empty access list. The list matters because `DuplicateHandle` can sometimes give a new handle more rights than the original had ([DuplicateHandle][ms-dup]).
3. The browser maps its own view with `FILE_MAP_READ` only.
4. The browser calls `DuplicateHandle` with the page process as the target and exactly `FILE_MAP_READ | FILE_MAP_WRITE` ([access rights][ms-rights]), not inheritable and without `DUPLICATE_SAME_ACCESS`. It sends the resulting number in a message.
5. The page process never sends a handle, a name, a pointer, or a size that the browser uses for memory.

Format: 32-bit BGRX, top row first, stride always `width * 4`, the fourth byte ignored. That matches a top-down `BI_RGB` bitmap.

| Page size | One buffer |
| --- | --- |
| 1200x820 | 3,936,000 bytes (3.8 MiB) |
| 3840x2160 | 33,177,600 bytes (31.6 MiB) |

Two shared buffers and the browser's copy make three of these, about 95 MiB at 4K. Memory ranks above speed for this project, so also measure one shared buffer, and free the shared buffers of hidden tabs.

### Messages

Fixed size and numbers only, as in `wire_protocol.h`: magic, version, kind, size, sequence and process instance in every message.

| Direction | Message | Content |
| --- | --- | --- |
| To the page | `Configure` | Generation, width, height, scale, two handle values |
| To the page | `Input` | Input sequence, kind, position, buttons, modifiers, wheel amount or key |
| To the page | `Release` | Generation, buffer number |
| To the page | `Ping`, `Visible`, `Close` | Nothing, or one flag |
| To the browser | `FrameReady` | Generation, buffer number, frame sequence, last input sequence handled, up to 8 changed rectangles |
| To the browser | `Unmapped` | The generation whose memory the page has let go |
| To the browser | `Pong` | Nothing |

### One frame

1. The page process draws into a buffer it owns, sends `FrameReady` and stops touching the buffer.
2. A browser worker thread reads the message and checks it.
3. The browser copies the changed rectangles into a **private** DIB section (`CreateDIBSection` with no section handle). It must call `GdiFlush` before writing to the bits ([CreateDIBSection][ms-dib]).
4. The browser sends `Release` and asks for a repaint.
5. `WM_PAINT` copies from the private bitmap with `BitBlt`, limited to the page area. It never reads shared memory.

The two buffers take turns, so rectangles must cover everything that changed since that buffer was last drawn, or the page must redraw the whole buffer. The prototype should start with whole frames.

With an honest page process no frame tears, because a buffer has one owner. A hostile one can spoil only its own picture, because the browser reads it once. Windows adds a second layer: windows draw to off-screen surfaces that the Desktop Window Manager combines ([DWM][ms-dwm]). We found no Microsoft statement that a single `BitBlt` can never be shown half finished.

Putting the DIB section directly on the shared memory, as Firefox does, saves one copy. It needs a section the browser can also write to, and gives up the private copy. Try it only if the copy proves too slow.

### What the browser checks in `FrameReady`

- Exact message size, magic, version, instance and next sequence number.
- The generation is the current one. An older one that the browser did issue is ignored, because that is normal during a resize. One that was never issued is an error.
- The buffer number is 0 or 1, and the page owns that buffer now.
- At most 8 rectangles. Each has a positive size, its edges are calculated with checked 64-bit arithmetic, and it is cut to the page's bounds.
- The input sequence is not higher than the last one sent.

Any error ends the page process with `TerminateJobObject`. There is no repair and no second chance.

### Resize, hang and crash

- **Resize:** the browser raises the generation and sends the newest size, merging sizes that arrive in between. Until a matching frame arrives it paints the old picture at its original scale from the top left, and fills the rest with the page's background colour.
- **Old memory:** a mapped view keeps the memory alive after the browser closes its handle ([CreateFileMapping][ms-cfm]). So allow at most two generations without `Unmapped`, then wait before sending a new size. If `Unmapped` never comes, treat it as a hang.
- **Size limit:** cap width and height at 16,384 and one buffer at 256 MiB. These are our proposals, not values from another engine.
- **Hang:** the window's thread never waits for the page process. If input or a `Ping` gets no reply for 5 seconds (our proposal, between WebKit's 3 and Chromium's 15), keep painting the last picture and offer to close the page.
- **Crash:** watch the process handle and the pipe. Keep the last picture, free the buffers, and start again with a new instance number.

### Input

- The browser owns the window, focus, mouse capture and shortcuts. It handles its own shortcuts first.
- Positions are sent in page pixels.
- Keep at most one waiting mouse move and one waiting wheel total. Never drop or reorder keys and buttons, and do not merge moves across them. A full queue counts as a hang.
- Text input methods and screen readers will also need browser-side code, because the page process cannot load `user32.dll`.

### Rust notes

- On the page side, a `&mut [u8]` over the buffer is reasonable while the page owns it, because the browser's view is read-only. The slice must not exist between `FrameReady` and `Release`.
- On the browser side, never make a `&[u8]` over shared memory: the other process can change it at any time. Copy through raw pointers in one small reviewed function. The standard library says volatile access has no bearing on questions of concurrent access ([read_volatile][rs-volatile]). We found no official Rust statement on memory written by a hostile process.

### What to measure

- Time from input to paint, and its parts: draw, message, copy, paint. At 1200x820 and at 4K.
- One buffer against two, and the private copy against the direct DIB section.
- Memory in both processes, counting shared memory separately.
- 200 quick resizes, a hang during drawing, a crash after `FrameReady`, random and wrong messages, and a child that keeps writing after `FrameReady`.
- Use a blocking or overlapped pipe read. The current probe asks to poll every 1 ms, and `DIAGNOSTICS_V010.md` notes that the real interval can be much coarser, which would hide the true delay.

## A later GPU route

Add a separate graphics process that keeps Win32k and creates the textures, as Chromium does. The page process would send drawing commands or CPU pictures, never Direct3D calls. `FrameReady` and `Release` can stay the same if they speak of "buffer 0 or 1" and not of shared memory. If only `BitBlt` is too slow, the browser can switch to a swap chain with no change in the page process.

## Not verified

- A complete frame shown in a real window from the locked-down process, and any timing. That is #105.
- The check above with the filtered token and all other settings of `experiments/servo/isolation/` together.
- Why Direct3D 11 fails with Win32k disabled. We saw the error code, not the cause, and found no Microsoft page that explains it. Direct3D 12 and other Windows versions were not tried.
- Whether a limit on the whole job, instead of on each process, counts shared memory.
- The parts marked "not traced": Chromium's mouse-move merging, Firefox's wheel and hang handling, and WebKit's GPU process on Windows.

## New questions

1. What limits the total memory of a page process? Shared memory escaped the job's per-process limit, and the page process can create its own shared memory.
2. Which window does the page area belong to? `src/engine_api.rs` already has `HostPresented` and `Forwarded` for this case, but today's page views are windows of their own.
3. Does one page process serve one tab or one site? That decides how many buffers exist.
4. Who scrolls? Chromium and Firefox can scroll without waiting for the page's main thread ([how cc works][cr-cc], [AsyncPanZoom][fx-apz]). With plain pictures every scroll step needs a new frame, unless the page draws more than is visible.

[cr-tag]: https://github.com/chromium/chromium/tree/160.0.8195.19
[cr-cc]: https://github.com/chromium/chromium/blob/160.0.8195.19/docs/how_cc_works.md
[cr-client]: https://github.com/chromium/chromium/blob/160.0.8195.19/gpu/ipc/client/client_shared_image_interface.cc#L236-L248
[cr-wrapper]: https://github.com/chromium/chromium/blob/160.0.8195.19/gpu/command_buffer/service/shared_memory_region_wrapper.cc
[cr-backing]: https://github.com/chromium/chromium/blob/160.0.8195.19/gpu/command_buffer/service/shared_image/shared_memory_image_backing.cc
[cr-bigbuffer]: https://github.com/chromium/chromium/blob/160.0.8195.19/docs/security/mojo.md#copy-data-out-of-bigbuffer-before-parsing
[cr-shm]: https://github.com/chromium/chromium/blob/160.0.8195.19/base/memory/platform_shared_memory_region_win.cc
[cr-handles]: https://github.com/chromium/chromium/blob/160.0.8195.19/docs/security/windows-handle-security-guidelines.md
[cr-transit]: https://github.com/chromium/chromium/blob/160.0.8195.19/mojo/core/platform_handle_in_transit.cc
[cr-channel]: https://github.com/chromium/chromium/blob/160.0.8195.19/mojo/core/channel_win.cc#L259-L273
[cr-sod]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/display_embedder/software_output_device_win.cc
[cr-swap]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/display_embedder/software_output_device_win_swapchain.cc
[cr-layered]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/host/layered_window_updater_impl.cc
[cr-layered-mojom]: https://github.com/chromium/chromium/blob/160.0.8195.19/services/viz/privileged/mojom/compositing/layered_window_updater.mojom
[cr-sink]: https://github.com/chromium/chromium/blob/160.0.8195.19/services/viz/public/mojom/compositing/compositor_frame_sink.mojom
[cr-lsid]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/common/surfaces/local_surface_id.h
[cr-support]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/frame_sinks/compositor_frame_sink_support.cc#L898-L1063
[cr-sinkimpl]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/frame_sinks/compositor_frame_sink_impl.cc#L160-L185
[cr-surfacecc]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/surfaces/surface.cc#L253-L261
[cr-surface]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/viz/service/surfaces/surface.h#L58-L97
[cr-dfh]: https://github.com/chromium/chromium/blob/160.0.8195.19/content/browser/renderer_host/delegated_frame_host.cc#L358-L390
[cr-d3d]: https://github.com/chromium/chromium/blob/160.0.8195.19/gpu/command_buffer/service/shared_image/d3d_image_backing_factory.cc#L406-L480
[cr-gpuhost]: https://github.com/chromium/chromium/blob/160.0.8195.19/content/browser/gpu/gpu_process_host.cc#L410-L418
[cr-sandbox]: https://github.com/chromium/chromium/blob/160.0.8195.19/docs/design/sandbox.md
[cr-appcontainer]: https://github.com/chromium/chromium/blob/160.0.8195.19/sandbox/policy/features.cc#L63
[cr-input]: https://github.com/chromium/chromium/blob/160.0.8195.19/third_party/blink/public/mojom/input/input_handler.mojom
[cr-wheel]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/input/mouse_wheel_event_queue.cc#L56-L80
[cr-hang]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/input/input_constants.h
[cr-router]: https://github.com/chromium/chromium/blob/160.0.8195.19/components/input/render_input_router.cc#L420-L480
[fx-commit]: https://github.com/mozilla-firefox/firefox/tree/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68
[fx-overview]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/gfx/docs/RenderingOverview.md
[fx-apz]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/gfx/docs/AsyncPanZoom.md
[fx-wrbridge]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/gfx/layers/ipc/PWebRenderBridge.ipdl#L48-L64
[fx-queue]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/gfx/layers/wr/IpcResourceUpdateQueue.cpp
[fx-widget]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/widget/windows/CompositorWidgetChild.cpp
[fx-backbuffer]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/widget/windows/RemoteBackbuffer.cpp
[fx-gdi]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/widget/windows/GdiBackBuffer.cpp
[fx-shm]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/ipc/glue/SharedMemoryPlatform_windows.cpp#L126-L148
[fx-texture]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/gfx/layers/d3d11/TextureD3D11.cpp#L244-L272
[fx-pref]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/modules/libpref/init/StaticPrefList.yaml#L19631-L19636
[fx-apprunner]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/toolkit/xre/nsAppRunner.cpp#L784-L795
[fx-broker]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/security/sandbox/win/src/sandboxbroker/sandboxBroker.cpp#L1168-L1284
[fx-pbrowser]: https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/dom/ipc/PBrowser.ipdl#L699-L805
[wk-commit]: https://github.com/WebKit/WebKit/tree/3d20da2afd8666664624a2b848753420cab47e45
[wk-page]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/WebProcess/WebPage/wc/DrawingAreaWC.cpp
[wk-updateinfo]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/Shared/UpdateInfo.h
[wk-store]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/skia/BackingStoreSkia.cpp
[wk-view]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/win/WebView.cpp#L490-L555
[wk-proxy]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/wc/DrawingAreaProxyWC.cpp
[wk-bitmap]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebCore/platform/graphics/ShareableBitmap.cpp
[wk-shm]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebCore/platform/win/SharedMemoryWin.cpp
[wk-launcher]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/Launcher/win/ProcessLauncherWin.cpp
[wk-pageproxy]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/WebPageProxy.cpp#L5405-L5425
[wk-wheel]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/Shared/WebWheelEventCoalescer.cpp
[wk-timer]: https://github.com/WebKit/WebKit/blob/3d20da2afd8666664624a2b848753420cab47e45/Source/WebKit/UIProcess/ResponsivenessTimer.h#L52
[ms-cfm]: https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-createfilemappingw
[ms-dup]: https://learn.microsoft.com/en-us/windows/win32/api/handleapi/nf-handleapi-duplicatehandle
[ms-rights]: https://learn.microsoft.com/en-us/windows/win32/memory/file-mapping-security-and-access-rights
[ms-attr]: https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute
[ms-dib]: https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-createdibsection
[ms-dwm]: https://learn.microsoft.com/en-us/windows/win32/dwm/dwm-overview
[rs-volatile]: https://doc.rust-lang.org/std/ptr/fn.read_volatile.html
