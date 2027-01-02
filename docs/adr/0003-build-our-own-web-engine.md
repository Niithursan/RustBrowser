---
status: accepted
---

# Build our own web engine in Rust, and keep the system engine until it is on par

The browser shows websites through the system engine: WebView2 on Windows and WebKitGTK on Linux, both through wry. The owner wants the browser to have an engine of its own, so we decided to write one from scratch in Rust: HTML, CSS, layout, drawing and JavaScript. The system engine stays the one people browse with until the own engine is on par (see `GLOSSARY.md`) and the owner approves the switch. This adds to the decision of 2026-11-22 to keep wry on both platforms; it does not replace it.

## Considered Options

- **Embed Servo**: rejected, because the goal is our own engine, not another project's. Servo v0.9.0 also has no sandbox on Windows, declined extension support, and uses a JavaScript engine written in C++. The earlier experiments are in `experiments/servo/`.
- **Keep only the system engine**: rejected as the long-term goal, because the project would never control its own engine. It remains the daily engine.
- **Write everything, including encryption, images and fonts**: rejected. Our own encryption would be a security risk, and the others would delay the first visible page. Established Rust libraries are allowed for TLS, image decoding, fonts, web addresses, Unicode text rules and text encodings. (Amended on 2027-01-01, for #375: also `libm` for the mathematical functions that scripts use, because those of Rust itself can differ between Windows and Linux. Reading JavaScript, regular expressions, big integers and printing numbers stay our own code.)

## Consequences

- Being on par may take many years or never happen. The browser must stay fully useful without the own engine.
- The own engine is a separate package in this repository that knows nothing about the browser, its windows or WebView2. Its own code has no `unsafe` Rust unless the owner approves an exception.
- When goals conflict, the order is security, correct pages, memory, then speed.
- It opens only test pages that ship with the browser until it runs in a sandbox, and stays out of public releases until then.
