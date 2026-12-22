---
status: accepted
---

# Fetch with `ureq` and `rustls`, and accept C code for the cryptography only

The network process (decision record 0008) needs HTTP and TLS. We decided to use two Rust libraries: `ureq`, with HTTP/1.1 only, and `rustls`, with TLS 1.2 and 1.3 and certificates checked by Windows through `rustls-platform-verifier`. `rustls` needs a cryptography library, and we take `aws-lc-rs`, which is C and assembly. This is the only C code that we add to the program that reads bytes from the network. The versions, sites and measurements are in `docs/research/engine-http-tls.md` on the branch `research/engine-http-tls`.

## Considered Options

- **Write HTTP/1.1 ourselves**: rejected. It would take an estimated 800 to 1,500 lines, with a risk of subtle parsing mistakes, and would save only a few libraries. `ureq` forbids `unsafe` and has no known advisory.
- **Windows' own HTTP or TLS**: rejected. Windows' C++ code would read the hostile bytes, both Windows interfaces we tried opened revoked sites unless set up differently, and Linux would need a second implementation, so tests there would not test what people run.
- **`hyper`, for HTTP/2**: rejected for now. All eight sites on the reading list work over HTTP/1.1, one of them offers nothing newer, and `hyper` brings an async runtime. Measurements on real pages can reopen this.
- **`graviola`, cryptography without C**: rejected for now. It worked on every listed site, but calls itself very new, and we found no independent review. Changing to it later is a few lines.

## Consequences

- `rustls` parses what a server sends in safe Rust. The C code mostly does arithmetic on keys and data, inside the locked-down process.
- On Windows, `aws-lc-rs` ships ready-made machine code for builds without the NASM assembler. Builds given to people install NASM and set `AWS_LC_SYS_PREBUILT_NASM=0`, so that everything is built from source. Everyday and pull request builds may use the ready-made files.
- We supply `ureq`'s name lookup, so that it connects only to addresses we have checked, and turn its redirects, proxy detection and unpacking off. The lookup interface may change in any minor release, so its version is pinned.
- A security fix in these libraries reaches people only through a release of ours. Decision record 0014 says how soon that release follows, and what protects people who do not update.
- System proxies are not supported yet. If Windows has a proxy or a proxy script set, no real site opens in the own engine, because connecting directly could bypass a proxy the person relies on.
