# Libraries for HTTP and TLS

Research for issue #178 (map: #176). Facts were read and measured on 2026-12-21 on Windows 11 (build 26300) and in the project's Ubuntu container. This file recommends; it does not decide, and no dependency was added.

Marks used below: **(M)** measured here, **(S)** sourced, with a link, **(E)** our estimate or judgement.

## Short answer

| Job | Recommendation | Runner-up | Why |
| --- | --- | --- | --- |
| TLS | `rustls` 0.23.49 | Windows' SChannel | No `unsafe` in it, TLS 1.3 on Windows 10 too, the same code on Linux |
| Cryptography under `rustls` | `aws-lc-rs` 1.20.0 (C and assembly) | `ring` 0.17.14 (less C); `graviola` 0.4.6 (no C) once it is older | The `rustls` team's own choice, active, has post-quantum key exchange |
| Certificate checks | `rustls-platform-verifier` 0.7.1 | `webpki-roots` 1.0.12 | Asks Windows: its certificate store, its distrust list and revocation |
| HTTP | `ureq` 3.6.0, HTTP/1.1 only | Our own HTTP/1.1 with `httparse` | Forbids `unsafe`, no async runtime, no known advisory |
| Decompression | gzip only, with `flate2` 1.1.11 | Add `brotli-decompressor` 6.4.2 later | Every listed site sends gzip; `flate2` is already in the lock file |
| DNS | The system's, through the standard library | None | `hickory-resolver` brings 83 crates and a run of 2026 advisories |
| System proxy | Ask Windows (WinHTTP's proxy functions) in the browser process | `ureq`'s `win-system-proxy` | `ureq`'s version ignores proxy scripts |
| Web addresses | `url` 2.5.9 | None | Already in the browser |
| Public suffix list | `psl` 2.1.282 | `public-suffix` 0.2.0 | No `unsafe`, new list about every three days |

Five things to know before accepting the table:

1. **HTTP/2 is not needed.** All eight listed sites gave their full page over HTTP/1.1 (M). LWN offers nothing newer.
2. **Windows' own HTTP does not check revocation unless told to.** WinHTTP opened five revoked test sites by default. The `schannel` crate opened them too on a first visit. `rustls` with the platform verifier refused all five (M).
3. **The recommendation includes C code.** `rustls` itself does the parsing of what the server sends, in safe Rust. The C part does arithmetic on keys and blocks (E). Avoiding C means `graviola`, whose README says "This project is very new, so exercise due caution".
4. **On Windows, the certificate check uses the network itself.** Windows fetches revocation data and missing certificates from inside the process that asks. That process therefore needs network access and access to Windows' certificate store. `rustls` lets us put the check elsewhere (see below).
5. **On Linux there is no revocation check** with this set (S, M). Own-engine tabs are Windows only, so this affects tests, not people.

The recommended set was built as one program (`ureq`, `rustls`, `aws-lc-rs`, platform verifier, `flate2`, `psl`, `url`). It read all eight sites with gzip (M).

## How this was checked

- **Versions, dates, licences:** the crates.io API, for example [rustls](https://crates.io/api/v1/crates/rustls).
- **`unsafe`, C and assembly:** a script removed comments, strings and test modules from the published source, then counted the word `unsafe` and the lines of `.c`, `.cc`, `.cpp`, `.h`, `.hpp`, `.S`, `.asm` and `.pl` files. It counts code for every processor and system, so it is an upper bound and not an audit.
- **Crates:** `cargo tree` for the running program (no build-only crates, no procedural macros themselves, though crates those use are included). "New" means the name is not in the project's `Cargo.lock` at `f244068`.
- **Size:** a stripped release program that only fetches pages. An empty one is 147 kB. This is not what the browser would grow by, but the differences between rows are useful.
- **Advisories:** RustSec at commit [068bac9](https://github.com/rustsec/advisory-db/tree/068bac9e95e91bee1954a626d600301380d8cbe2). Windows' own parts: a keyword search in the [NVD](https://nvd.nist.gov/).
- **Sites:** Wikipedia, Hacker News, LWN, Project Gutenberg, GOV.UK, the Rust blog, lite.cnn.com and danluu.com, one page each. Bad certificates: [badssl.com](https://badssl.com/) and the revoked test sites of ssl.com, Amazon, GlobalSign and DigiCert.

## The realistic combinations

All rows are (M). All eight sites worked with every row on Windows. TLS rows use a small hand-written HTTP/1.1 client with `httparse`, so that only the TLS part differs. Licences all allow use in an MIT project.

| Combination | Crates (new) | C lines | Program | Listed sites over | Revoked site refused, first visit |
| --- | --- | --- | --- | --- | --- |
| **TLS only** | | | | | |
| `rustls` + `ring` + platform verifier | 15 (9) | 30,900 | 1.56 MB | HTTP/1.1 | Yes |
| `rustls` + `aws-lc-rs` + platform verifier | 14 (10) | 454,000 | 2.47 MB | HTTP/1.1 | Yes |
| `rustls` + `graviola` + platform verifier | 16 (10) | 0 | 3.14 MB | HTTP/1.1 | Yes |
| `rustls` + `rustls-cng-crypto` (Windows' cryptography) | 35 (16) | 0 of ours | 1.18 MB | HTTP/1.1 | Yes |
| `rustls` + `rustls-rustcrypto` | 72 (56) | 0 | 1.98 MB | HTTP/1.1 | Yes |
| `rustls` + `ring` + `webpki-roots` | 12 (9) | 30,900 | 1.66 MB | HTTP/1.1 | **No** |
| `schannel` 0.1.31 | 2 (2) | 0 of ours | 0.22 MB | HTTP/1.1 | **No** |
| **HTTP and TLS** | | | | | |
| `ureq` + `rustls` + `ring` | 23 (12) | 30,900 | 2.20 MB | HTTP/1.1 | Yes |
| `hyper` + `hyper-rustls` + `ring` | 50 (25) | 30,900 | 3.16 MB | HTTP/2, LWN 1.1 | Yes |
| `reqwest` 0.13.5 + `ring` | 87 (30) | 30,900 | 4.09 MB | HTTP/2, LWN 1.1 | Yes |
| WinHTTP | 2 (0) | 0 of ours | 0.15 MB | HTTP/2, LWN 1.1 | **No** by default, yes with the option on |

"0 of ours" means the C and C++ is in Windows. Windows updates it for us, but it still reads the server's bytes. In the WinHTTP row the revocation test was not strictly a first visit; it accepted sites already known to be revoked, which is worse, not better.

The recommended set as one program: 58 crates (15 new by name) and 4.23 MB, of which `psl` is about 0.8 MB. With `ring` it is 3.32 MB, with `graviola` 4.90 MB (M). None of its crates has an open RustSec advisory (M).

## TLS: `rustls` or SChannel

| | `rustls` 0.23.49 | SChannel, through `schannel` 0.1.31 |
| --- | --- | --- |
| Released | 2026-12-11, 19 releases in a year | 2026-12-08, 3 in a year |
| Licence | Apache-2.0, ISC or MIT | MIT (the crate) |
| `unsafe` | Forbidden in the crate (M) | 144 in the crate (M), and Windows' C++ below it |
| TLS 1.3 | Everywhere | Windows 11 and Server 2022 on ([Microsoft](https://github.com/MicrosoftDocs/win32/blob/bc82a65f74ef2c4f2f44a3d7db5f7cfebfdc3583/desktop-src/SecAuthN/protocols-in-tls-ssl--schannel-ssp-.md)) |
| Linux | Same code | A second TLS library is needed |
| Security history | 7 advisories, 5 of them in 2026, all fixed in this version | See below |

**`rustls` history.** The 2026 advisories include handshake messages accepted at the wrong encryption level ([RUSTSEC-2026-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285.html)) and up to 1 GiB allocated for a compressed certificate before the server is known ([RUSTSEC-2026-0348](https://rustsec.org/advisories/RUSTSEC-2026-0348.html)). None is memory corruption. Its certificate reader `rustls-webpki` 0.103.17 has 6, all fixed; on Windows with the platform verifier it does not decide trust. Security fixes go to release lines less than two years old ([policy](https://github.com/rustls/rustls/blob/b99155a4332a0fe7da78661da8b1c1a18d4130bb/SECURITY.md)). `rustls` 0.24 is in development and moves the cryptography into separate crates ([README](https://github.com/rustls/rustls/blob/b99155a4332a0fe7da78661da8b1c1a18d4130bb/README.md)), so expect one change of our setup code.

**SChannel history.** A search of NVD gives ten flaws in Windows SChannel published from July to November 2026. Two are described as memory errors that let someone run code over the network ([CVE-2026-72940](https://nvd.nist.gov/vuln/detail/CVE-2026-72940), rated 8.8; [CVE-2026-105005](https://nvd.nist.gov/vuln/detail/CVE-2026-105005), 8.1), and two as spoofing, both rated 9.0 ([CVE-2026-85818](https://nvd.nist.gov/vuln/detail/CVE-2026-85818), [CVE-2026-105008](https://nvd.nist.gov/vuln/detail/CVE-2026-105008)). The descriptions do not say whether a client or only a server is affected. In its favour, Windows Update fixes it without a browser release; with `rustls` we must ship the fix.

**Judgement (E):** with security first, a safe-Rust TLS library is the better place to read hostile bytes. The project also needs the code to run on Linux, where SChannel does not exist.

`openssl` was not a candidate: it brings the OpenSSL C library, and there are 18 advisories for the Rust wrapper alone.

### Cryptography under `rustls`

| | `aws-lc-rs` 1.20.0 | `ring` 0.17.14 | `graviola` 0.4.6 | `rustls-cng-crypto` 0.1.2 | `rustls-rustcrypto` 0.1.0-pre.0 |
| --- | --- | --- | --- | --- | --- |
| Released | 2026-12-12, 16 in a year | 2025-03-11, none in a year | 2026-12-04, 8 in a year | 2026-09-23, 1 in a year | 2026-11-09, pre-release |
| Licence | ISC, Apache-2.0, MIT, BSD-3-Clause | Apache-2.0 and ISC | Apache-2.0, ISC or MIT-0 | MIT | MIT or Apache-2.0 |
| C in the crate | 454,000 lines, plus assembly | 30,900 lines, plus assembly | None; verified assembly inside Rust files | None; calls Windows | None |
| `unsafe` | 387, and 10,797 in generated bindings | 218 | 336 | 68, plus the `windows` crate | 1, more in its many parts |
| Clean build, `-j 4` | 48 s | 16 s | 14 s | 18 s | 27 s |
| Post-quantum key exchange used | Yes, on 7 of 8 sites | No | Yes, on 7 of 8 sites | No | No |
| Advisories | 5, all 2026, fixed | 1 real, fixed | None | None | None |

Rows on build time and key exchange are (M). Notes:

- **`aws-lc-rs`** is what the `rustls` team recommends for its "complete feature set and performance" (README above). Its five advisories are in certificate, PKCS7 and AES-CCM code. `rustls` reads certificates itself and its default ciphers here are AES-GCM and ChaCha20 ([source](https://docs.rs/crate/rustls/0.23.49/source/src/crypto/aws_lc_rs/mod.rs)), so we expect not to reach that code (E). It built on Windows without CMake or NASM, using assembly objects that come ready-made in the crate, and in the Linux container without CMake (M). Those ready-made objects are binaries we would trust; installing NASM on the build machine avoids them ([README](https://docs.rs/crate/aws-lc-rs/1.20.0/source/README.md)).
- **`ring`** is smaller and well known. An "unmaintained" notice was withdrawn in 2025 ([RUSTSEC-2025-0007](https://rustsec.org/advisories/RUSTSEC-2025-0007.html)), and its repository is active, but there has been no release for 21 months and users are asking for one ([issue 2840](https://github.com/briansmith/ring/issues/2840)).
- **`graviola`** is by a `rustls` author and is the only one without C that is close to ready. It needs a processor with AVX2 and similar features, most of those made since about 2014 ([README](https://docs.rs/crate/graviola/0.4.6/source/README.md)). We found no independent review. Because `rustls` takes the provider as a value, changing to it later is a few lines.
- **`rustls-rustcrypto`** says "DO NOT USE THIS IN PRODUCTION" ([README](https://docs.rs/crate/rustls-rustcrypto/0.1.0-pre.0/source/README.md)). **`rustls-cng-crypto`** works, but has a small user base and does nothing for Linux. **`rustls-symcrypt`** 0.3.0 (Microsoft) needs a separate `symcrypt.dll` to ship ([README](https://docs.rs/crate/rustls-symcrypt/0.3.0/source/README.md)); not built.

The browser already compiles C (SQLite, through `rusqlite`), so C is not new to the build. It would be new in the program that reads the network.

### How certificates are checked

| | Windows certificate store | Windows' distrust list | Revocation |
| --- | --- | --- | --- |
| `rustls-platform-verifier` | Yes | Yes | Yes: asks the network, 10 s limit, unknown counts as good |
| `rustls-native-certs` + webpki | Reads the roots | No | Only with lists we supply |
| `webpki-roots` + webpki | No, Mozilla's list built in | No | Only with lists we supply |
| `schannel` crate | Yes | Yes | Only what Windows already has cached |
| WinHTTP | Yes | Yes | Off unless `WINHTTP_ENABLE_SSL_REVOCATION` is set |

Sources: the verifier's [README](https://docs.rs/crate/rustls-platform-verifier/0.7.1/source/README.md) and [Windows code](https://docs.rs/crate/rustls-platform-verifier/0.7.1/source/src/verification/windows.rs); [schannel's code](https://docs.rs/crate/schannel/0.1.31/source/src/tls_stream.rs), flag `CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY`; [WinHTTP options](https://github.com/MicrosoftDocs/win32/blob/bc82a65f74ef2c4f2f44a3d7db5f7cfebfdc3583/desktop-src/WinHttp/option-flags.md).

- **Measured, in this order, on five revoked sites not visited before:** `schannel` opened all five; `rustls` with the platform verifier refused all five; then `schannel` refused all five too, because Windows now had the answers cached. WinHTTP still opened all five, and refused them with the option on.
- **All choices refused** expired, wrong-name, self-signed and untrusted-root certificates (M).
- The verifier's settings (check only the site's own certificate, use the network, 10 s, ignore "unknown") are what Microsoft recommends for this call ([CertGetCertificateChain](https://github.com/MicrosoftDocs/sdk-api/blob/656e9656bfaef34dd29cd7ee9e1146aec17e924c/sdk-api-src/content/wincrypt/nf-wincrypt-certgetcertificatechain.md)). "Unknown counts as good" means someone who blocks the revocation request can hide a revocation.
- With WinHTTP's option on, revocation data that cannot be fetched is an error unless `WINHTTP_OPTION_IGNORE_CERT_REVOCATION_OFFLINE` is also set, which exists for this purpose (same options page).
- Using Windows' check also means a company's or antivirus program's own root certificate works, and that such a program can read the traffic, as in other Windows programs.
- `rustls-platform-verifier` says programs that connect to very many hostile servers are safer with the pure Rust check (its README). A browser is closer to that than most programs. We still prefer Windows' check for distrust and revocation (E).
- On Linux the verifier loads the system's certificates once at the start and has no revocation; the revoked test site opened there (M).

**The check can move to another process.** `rustls` calls a trait, `ServerCertVerifier`, with the certificates and the name, and waits for the answer ([source](https://docs.rs/crate/rustls/0.23.49/source/src/verify.rs)). A locked-down network process could send these to the browser process, which asks Windows. This was not built.

## HTTP: a library, Windows' own, or ours

| | `ureq` 3.6.0 | `hyper` 1.13.1 | WinHTTP | Our own HTTP/1.1 |
| --- | --- | --- | --- | --- |
| Released | 2026-12-05, 11 in a year | 2026-12-07, 8 in a year | Part of Windows | - |
| Licence | MIT or Apache-2.0 | MIT | Windows' | MIT |
| Versions of HTTP | 1.1 | 1.1 and 2 | 1.1, 2 and 3 | 1.1 |
| `unsafe` | Forbidden, also in `ureq-proto` | 55, and 1,046 in `tokio` | C++, and our calls to it | 77 in `httparse`, none needed in ours |
| Style | Blocking threads | Async, needs `tokio` | Blocking or callbacks | Ours |
| Advisories | None | 7 old, last 2022; `h2` 4 (last August 2026), `tokio` 7 | 3 in NVD from November and December 2026 (two local, one from a nearby network), 2 from 2009 | - |
| Linux | Same code | Same code | None | Same code |

**`ureq`** fits reading pages: HTTPS only, redirects off so that we check each one, limits on header size and body size, a time limit for each step, and connection reuse ([config](https://docs.rs/crate/ureq/3.6.0/source/src/config.rs)). At most 128 response headers are accepted ([source](https://docs.rs/crate/ureq-proto/0.7.2/source/src/client/mod.rs)). We can supply our own name lookup, which is where private addresses would be refused, but that interface is in its `unversioned` module and may change in a minor release ([source](https://docs.rs/crate/ureq/3.6.0/source/src/unversioned/resolver.rs)). Two limits: each request holds a thread, and addresses are tried one after another with a share of the time each, so a broken IPv6 network makes the first connection slow.

**`hyper`** is the choice of Servo, with `rustls` and the platform verifier ([manifest](https://github.com/servo/servo/blob/2c50337920fb12351f5564c7dc6c08ace8fa9b03/components/net/Cargo.toml)). It costs 27 more crates than `ureq`, mostly the async runtime. Take it only if HTTP/2 becomes necessary. `reqwest` is `hyper` with conveniences we do not need.

**WinHTTP** is the smallest and has the system proxy, HTTP/2, HTTP/3 and IPv6 fallback built in. But the HTTP and TLS parsing is Windows' C++, revocation is off by default, it unpacks only gzip and deflate (options page above), and Linux would need another HTTP client, so our tests there would not test what people run.

**Our own HTTP/1.1** is possible: the test client here is about 25 lines, but it closes each connection and does not decode chunked bodies. A correct one needs chunked bodies, connection reuse, limits, time limits and proxies. We estimate 800 to 1,500 lines with tests (E). It would save about 0.6 MB and 3 new crates (M). The risk is subtle parsing mistakes, the kind behind `hyper`'s older advisories. The library already exists, forbids `unsafe` and has a clean record, so we see little gain.

`isahc` and `curl` were left out: 211,000 lines of C for libcurl.

### Is HTTP/2 needed?

No (M). Every site answered HTTP/1.1 with the full page, and TLS 1.2 and 1.3 both worked on all of them. Seven of eight also offer HTTP/2; LWN does not.

HTTP/2 sends many files over one connection, which helps pages with many small files. The listed pages can use a few connections at once instead. How many requests they make is in #177. If a page needs dozens of pictures from one server, measure again. HTTP/2 also has a cost: `h2` has had four advisories, all about using up memory or time.

## Around it

### Decompression

What each site sent when offered one format at a time (M):

| Site | gzip | Brotli | Zstandard |
| --- | --- | --- | --- |
| Wikipedia, Hacker News, LWN, Rust blog | Yes | No | No |
| Project Gutenberg, GOV.UK, lite.cnn.com | Yes | Yes, 8 to 15% smaller | No |
| danluu.com | Yes | Yes, 3% smaller | Yes, 2% larger |

The answer can differ by server and day. **gzip alone is enough** and is the smallest amount of code reading hostile bytes.

| | `flate2` 1.1.11 | `brotli-decompressor` 6.4.2 | `ruzstd` 0.9.1 | `zstd` 0.14.5 |
| --- | --- | --- | --- | --- |
| Licence | MIT or Apache-2.0 | BSD-3-Clause and MIT | MIT | BSD-3-Clause |
| C | None (with `miniz_oxide`) | None used (a 97-line header) | None | 81,500 lines |
| `unsafe` | 34; `miniz_oxide` forbids it | Forbidden unless two features are turned on | 39 | 110 |
| New crates | 0 | 3 | 2 | 3 |
| Adds to a program | 65 kB | 229 kB | 112 kB | 370 kB |
| Advisories | None | None (the old C crate `brotli-sys` has 1) | 2, last October 2026, fixed | 3, and 1 in `zstd-sys`, fixed |

All unpacked the real pages correctly; the largest, 1.1 MB of Wikipedia, took 1.5 ms (M). Rules for any of them: unpack as a stream, stop at a size limit, and count the unpacked bytes, because a tiny file can unpack to gigabytes (that was `ruzstd`'s last advisory, [RUSTSEC-2026-0344](https://rustsec.org/advisories/RUSTSEC-2026-0344.html)). Do the unpacking ourselves instead of turning on `ureq`'s feature, so it can run in whichever process #183 chooses, including the page process: none of these crates needs the system.

### DNS

The standard library asks Windows or Linux, so the hosts file, VPNs, company networks and any encrypted DNS set in Windows keep working. The call cannot be cancelled; `ureq` runs it in a thread when a time limit is set ([source](https://docs.rs/crate/ureq/3.6.0/source/src/unversioned/resolver.rs)).

`hickory-resolver` 0.26.4 is a resolver in Rust. It resolves to 83 crates on Windows (24 new). RustSec has 4 advisories for it and 18 for its base `hickory-proto`, nearly all from 2026, many about DNSSEC (M). Nothing in milestone 2 needs it.

### System proxy

- **Windows:** settings can be a fixed proxy, a script address, or automatic discovery. WinHTTP answers "which proxy for this address" for all three ([WinHttpGetProxyForUrlEx](https://github.com/MicrosoftDocs/sdk-api/blob/656e9656bfaef34dd29cd7ee9e1146aec17e924c/sdk-api-src/content/winhttp/nf-winhttp-winhttpgetproxyforurlex.md)) without doing the request itself. It runs downloaded script code and can take seconds ([Microsoft](https://github.com/MicrosoftDocs/win32/blob/bc82a65f74ef2c4f2f44a3d7db5f7cfebfdc3583/desktop-src/WinHttp/autoproxy-issues-in-winhttp.md)), so call it outside the UI thread. The browser already uses `windows-sys` and `windows`, so there is no new crate, but some `unsafe` calls.
- **`ureq`'s `win-system-proxy`** reads two registry values. It ignores scripts and automatic discovery, and a setting with one proxy per protocol fails to parse and is silently treated as no proxy (our reading of the [source](https://docs.rs/crate/ureq/3.6.0/source/src/proxy.rs)).
- **Linux:** `ureq` reads the usual environment variables, which is enough for tests.
- A first version could leave the proxy out and say so: on a network that requires one, own-engine tabs would not load.

### Web addresses

`url` 2.5.9 follows the web's URL standard, is by the Servo project, and is already a dependency of the browser. It resolves to 29 crates, none new, no C, and 1 use of `unsafe` of its own (its Unicode tables bring most of the rest). Licence MIT or Apache-2.0. One advisory, fixed in this version ([RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html)); its helper `idna` also has one, fixed since 1.0.0. The engine now resolves addresses with simple code of its own, which must be replaced for real sites.

### Public suffix list

Needed to tell which addresses belong to one site: `a.co.uk` and `b.co.uk` are different sites.

| | `psl` 2.1.282 | `public-suffix` 0.2.0 | `publicsuffix` 2.3.0 |
| --- | --- | --- | --- |
| Released | 2026-12-20, 111 in a year | 2026-12-07, 1 in a year | 2024-11-14 |
| List | Compiled in | Compiled in | Read from a file we supply |
| `unsafe`, C | Forbidden, none | None found, none | Forbidden, none |
| Crates | 2 | 1 | Not measured |
| Adds to a program | 798 kB | Not measured | Not measured |
| Licence | MIT or Apache-2.0 | MIT or Apache-2.0 | MIT or Apache-2.0 |

None has an advisory. `psl` gave the right answer for GOV.UK, GitHub Pages and `co.uk` addresses (M). The list's keepers warn against built-in copies that are never updated ([publicsuffix.org](https://publicsuffix.org/learn/)), so update it with each release. An old list errs both ways: a missing entry would put two owners' pages in one site.

## Running in a locked-down process

Issue #179 tests SChannel, `rustls` and WinHTTP inside an AppContainer, so this was **not tested here**. What the libraries need, from their source:

| | Files | Other needs |
| --- | --- | --- |
| `rustls`, `aws-lc-rs`, `ring`, `graviola`, `ureq`, `psl`, `url`, the decompressors | None on Windows | Random numbers from Windows; `ureq` needs sockets and name lookup |
| `rustls-platform-verifier` | Through Windows' certificate functions | The certificate store, and network for revocation |
| `webpki-roots` | None | None |
| `schannel`, WinHTTP | Through Windows | Windows' security services, and for WinHTTP its proxy service |

So `rustls` with the check moved out, or with `webpki-roots`, asks the least of the lockdown (E). Today's page process has no network capability and must stay that way (decision record 0005), so none of this belongs in it except decompression.

## Not verified

- Any of this inside an AppContainer or LPAC (see #179), and the certificate check moved to another process.
- Windows 10. TLS 1.3 there with `rustls` follows from it being our own code; it was not run.
- A company network: proxies, proxy scripts, a company root certificate.
- What the libraries do with hostile servers beyond bad certificates. Issue lists and advisories were read; nothing was fuzzed.
- Whether the 2026 SChannel flaws reach a client, and whether the AWS-LC advisories are truly unreachable through `rustls`.
- Memory use, speed under many parallel requests, and pages with many pictures. Each site was tried from one computer on one day, one page each.
- Whether revocation answers were cached before the first-visit test. The `schannel` result says they were not.
- The `unsafe` was counted, not reviewed. `rustls-symcrypt` was not built. The other public suffix crates were not run.

## Questions for the map

1. Is C code (`aws-lc-rs`) acceptable in the process that does networking, or do we take `graviola` and accept that it is young? (#184)
2. Does the certificate check run in the process that has the network, or does the browser process do it on request? (#183)
3. Revocation that cannot be checked counts as good, as Microsoft recommends. Is that acceptable beside "a bad certificate is refused"?
4. Is the system proxy, with scripts, part of milestone 2?
5. `rustls` fixes reach people only through our releases. Who watches the advisories, and how fast do we release? The scheduled audit already runs daily.
