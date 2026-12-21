# How browsers isolate networking and decide what a page process may receive

Research for issue #179, read and measured on 2026-12-21. "Page process" means the locked-down process that runs a page's engine. "Browser" means the process that owns the window. "Site" is explained [below](#what-one-site-is).

## Short answer

1. **No page process makes its own connections** in the three engines. Chromium and WebKit use a separate network process. Firefox does its networking in the browser process again: it removed the code for a separate one on 29 October 2026.
2. **An LPAC process can do DNS, TCP and TLS, but a network capability alone is not enough** (measured). It also needs `registryRead`, or Windows Sockets does not start. With those two, `rustls` works, and Windows checks certificates except for revocation. Revocation needs two more capabilities.
3. **A site is the scheme plus the registrable domain** (`https` and `example.co.uk`). Chromium and Firefox give each site its own process. The final choice is made when the response arrives, after all redirects.
4. **Opaque response blocking (ORB) is not in the Fetch standard yet.** Chromium and Firefox check a response from another site before their page process gets it; WebKit has no such check that we found. For us a much simpler and stricter rule is possible, because only style sheets and pictures ever cross sites.
5. **Local addresses are protected by looking at the address actually connected to**, not at the name. That is what defeats DNS rebinding. An AppContainer blocks the computer itself and part of the local network as well, but not reliably enough to be the only check.
6. **Everything that decides who is asking is set outside the page process**: the site it belongs to, security headers, redirects and address checks. The page process only asks for an address.

**For our design:** one network process for all tabs, in an LPAC of its own, that fetches; the browser decides which requests are allowed and what each page process may receive. See [What this means for our design](#what-this-means-for-our-design).

## How this was checked

- **Sourced** facts link to source at fixed versions: Chromium [159.0.8154.113][cr-tag] (the stable Windows release that day), Firefox commit [b5b8c8b][fx-commit], WebKit commit [6cfa708][wk-commit], Fetch [a6bf604][fetch-commit], HTML [eddeccc][html-commit]. No code was copied.
- **Measured** marks results of a throwaway Rust program on Windows 11 build 26300, on a network Windows calls "private". It started itself in an AppContainer of its own, which was deleted afterwards. No setting was changed and no administrator rights were used.
- **Inference** marks our own reasoning. **Estimated** marks numbers we did not measure.
- A default in source is what the code does with no experiment switched on. Browser makers can switch features on from outside.

## Where networking runs and how it is locked down

| | Process | Lockdown on Windows |
| --- | --- | --- |
| Chromium | A "network service" process, one for the whole browser. Restarted when it crashes; only Android runs it inside the browser by default ([README][cr-net-readme]) | AppContainer or LPAC exists, off by default in source |
| Firefox | The browser process ("parent"). The separate socket process [was removed][fx-socket-gone] | None beyond the browser's own |
| WebKit | A `WebKitNetworkProcess` | None: [plain `CreateProcess`][wk-launcher]. On macOS it has a [sandbox profile][wk-sb] |

**Chromium's sandbox for the network service, on Windows:**

- The switch `kNetworkServiceSandbox` is [disabled by default][cr-sbx-features] in source, and so is the LPAC variant. A second switch or an administrator's policy can turn it on. If a sandboxed start failed recently, Chrome [starts it without the sandbox][cr-sysnet].
- Measured, by reading the tokens of WebView2 processes already running on this computer (version 159.0.4402.72): at least one network service was in an AppContainer at low integrity, and at least one was not. So the sandbox is really used, but not everywhere.
- Its capabilities are `internetClient`, `privateNetworkClientServer`, `enterpriseAuthentication`, `registryRead`, `lpacIdentityServices`, `lpacCryptoServices` and one for its own files ([sandbox_win.cc][cr-sandbox-win]). It also may not create code at run time.
- **Certificates are checked in the browser process**, not in the network service ([network_service_instance_impl.cc][cr-certs]).
- **Connections to anything that is not a public address are opened by the browser process** and handed over. The [reason given][cr-broker] matters to us: Windows' firewall blocks an AppContainer from loopback, and also drops its traffic on network interfaces Windows has not classified, such as those of VPN clients and virtual machines, whatever its capabilities.

Chromium's [Rule of 2][cr-rule2] explains the aim: of untrusted input, an unsafe language and high privilege, pick no more than two. HTTP headers and compressed bodies are untrusted input.

**Who unpacks compressed responses?** Chromium does it in the network service; a switch to do it in the page process exists and is [off by default][cr-decode]. Firefox passes the compressed bytes on, and the [page process unpacks them][fx-decode], with exceptions.

### What a locked-down process can do with a network capability

**Measured.** "Page lockdown" in the last line means Win32k disabled and no child processes, as in our page process.

| Container and capabilities | DNS | Public TCP | `rustls` with its own root list | SChannel (Windows' TLS) | Windows certificate check | Revocation, nothing cached |
| --- | --- | --- | --- | --- | --- | --- |
| AppContainer, none | no | refused | - | - | - | - |
| AppContainer, `internetClient` | yes | yes | yes | yes | yes | yes |
| LPAC, none | Windows Sockets does not start (error 10107) | | | | | |
| LPAC, `internetClient` | the same | | | | | |
| LPAC, `registryRead` and `lpacCryptoServices`, no network | no | refused | - | - | - | - |
| LPAC, `internetClient`, `registryRead` | yes | yes | yes | no (0x80090305) | yes | **no answer** (0x80092013) |
| the same and `lpacIdentityServices` | yes | yes | yes | yes | yes | no answer |
| the same and `lpacEnterprisePolicyChangeNotifications` | yes | yes | yes | yes | yes | yes |

- "Windows certificate check" means `CertGetCertificateChain` and the SSL policy on the certificates that `rustls` received. In every line that says yes, it accepted `example.com` and refused an expired certificate, a wrong name and an unknown root with the same codes as outside a container.
- **Revocation needs care.** Windows caches answers per container, so an early run looked as if two capabilities were enough. With a fresh container the answer was "could not check" and a revoked certificate was accepted unless that answer counts as a failure. The answers in the last three lines come from fresh containers; the last one was repeated.
- WinHTTP failed in LPAC (error 5) until both extra capabilities were present.
- **Page lockdown:** DNS, TCP, `rustls` and the Windows certificate check worked with it. `user32.dll` could not load. The test program did not start as a console program (0xC0000142), but did as a windowed one, which our page program already is. SChannel and WinHTTP loaded, but were not used, under this lockdown.
- Our present page process has no capabilities. Measured in LPAC without a network capability: no DNS, no TCP. So decision record 0005's "has no network" holds for the cases tried here.

Microsoft describes AppContainer network access as split into [Internet, intranet and acting as a server][ms-isolation], and says [loopback is blocked by default][ms-loopback].

## What "one site" is

**The standard.** An [origin][html-origin] is scheme, host and port. A [site][html-site] is the scheme and the registrable domain, or the whole host if it has none (an IP address, for example). Ports are ignored. The registrable domain comes from the [Public Suffix List][psl]. HTML warns that same-site checks "should be avoided when possible, in favor of same origin checks", because [lists differ between programs][url-psl].

| | Process per | Where |
| --- | --- | --- |
| Chromium desktop | Site; an origin can ask for its own, and all origins can be separated with a setting | [process model][cr-process] |
| Firefox desktop | Site | [ProcessIsolation.cpp][fx-isolation], [preference][fx-prefs] |
| WebKit | Registrable domain, for whole pages. Separate processes for frames are [off by default][wk-prefs] | [WebProcessPool.cpp][wk-pool] |

Chromium uses sites and not origins because pages can loosen their origin through `document.domain` and then reach into each other. That needs scripts, so it does not apply to us.

**Examples from our list** (Public Suffix List, fetched on the day):

- `gov.uk` and `service.gov.uk` are public suffixes. So `www.gov.uk` is a site of its own, and `assets.publishing.service.gov.uk` is another.
- `en.wikipedia.org` and `de.wikipedia.org` are one site; its pictures come from `upload.wikimedia.org` and `thumb.wikimedia.org`, which are another.
- `github.io` is a public suffix, so every user's pages there are a separate site.

**When the process changes.** In Chromium and Firefox the browser process follows the redirects of a page load, so the old page process does not see where they lead. We did not trace this in WebKit.

- Chromium locks a process to a site before it holds any content, "either at the start of a navigation or at OnResponseStarted time", and the lock never changes ([process model][cr-process]). It [works out the process again][cr-redirect] at each redirect.
- Firefox decides [when the response starts][fx-switch].
- WebKit lets a back or forward step reuse the old process [only if it is the same site][wk-pool].
- Firefox and WebKit keep the same process for a move within the site. Chromium's rules for that were not traced.

## What a page process may receive from other sites

Three rules stack up in a normal browser. They cover requests a page makes without asking the other site's permission ("no-cors"), such as pictures.

**1. `nosniff`** (`X-Content-Type-Options: nosniff`) is [in Fetch][fetch-nosniff]. It blocks a style sheet that is not `text/css` and a script that is not JavaScript. Pictures are not covered, because that broke real sites. Without the header, HTML still accepts a wrongly labelled style sheet, but [only in quirks mode and only from the same origin][html-quirk]. That exception was narrowed after an attack (CVE-2010-0654) that read other sites' pages as style sheets.

**2. `Cross-Origin-Resource-Policy`** is [in Fetch][fetch-corp]. A server can say `same-origin` or `same-site`, and the browser must then refuse to hand the response to other sites. Chromium [checks it in the network service][cr-compromised] and WebKit [in its network process][wk-loadcheck].

**3. Opaque response blocking (ORB)** stops data that a page could not use anyway from entering its process. It is a [proposal][orb]; the [change to Fetch][orb-pr] is still open and was last touched in 2022.

| Response from another site | Chromium ([orb_impl.cc][cr-orb]) | Firefox ([HttpBaseChannel.cpp][fx-orb]) |
| --- | --- | --- |
| `text/css`, `image/svg+xml` | allowed | allowed |
| PDF, ZIP, Office files, CSV and similar | blocked | blocked |
| HTML, JSON, XML, plain text with `nosniff` | blocked | blocked |
| First bytes look like a picture, sound or video | allowed | allowed |
| First 1,024 bytes look like HTML, XML or JSON | blocked | goes on to the script check |
| Anything else | **allowed** | blocked unless it parses as a script |

Both check in the trusted process, before the bytes are passed on. We found no such check in WebKit's network process.

**What still matters without scripts, cookies or frames?** (Inference.) ORB exists because of two dangers: scripts that read their own process's memory through processor timing ("Spectre"), and a page process taken over by an attacker.

- Timing attacks need scripts, so they drop out.
- A taken-over page process remains. Without cookies or saved sign-ins, most of what it could fetch is public, and the attacker could fetch it directly.
- What is left is content that depends on **where the computer is**: devices and servers on the local network, company sites behind a VPN, and sites that let people in by IP address, such as journals at a university.
- An attacker inside the page process can also send data out, by asking for a picture whose address contains it. So whatever a page process may read, it can leak. No response filter prevents that; only keeping secrets out does.
- A narrow filter has a second use: it keeps strange input away from our parsers.

## Protecting the local network and the computer

**The rule.** The [Local Network Access][lna] draft sorts IP addresses into loopback, local and public, and asks the user before a public site may connect to a less public address. It replaces Chrome's earlier Private Network Access. The draft's table lists the ranges, among them `100.64.0.0/10`, `169.254.0.0/16`, `fc00::/7`, `0.0.0.0` and IPv4 addresses written inside IPv6 ones.

| | Default | How |
| --- | --- | --- |
| Chromium | [on][cr-lna-feature] for pictures, style sheets and frames; [off for whole-page navigations][cr-lna-nav] | Checks the address [once connected][cr-connected], again after every redirect, and when it changes during one request ([checker][cr-lna]) |
| Firefox | [on][fx-prefs]; whole-page navigations are let through | [Checks the address][fx-lna] at connection time. For local addresses over HTTPS it waits until the certificate was accepted, so a wrong DNS answer does not cause a question |
| WebKit | [off][wk-prefs], still in development | Checks in the network process |

**DNS rebinding** means that `evil.example` first resolves to a public address and later to `192.168.0.1`, so that the name stays "the same site". Checking the name does not help. Checking the address of the connection itself does. Two gaps to know:

- Through a proxy, the browser does not see the final address; Chromium then [treats it as unknown, and compares that as public][cr-space].
- Looking up a name, checking the answer and then letting a library look it up again leaves a gap. The address that was checked must be the address that is connected to.

**What HTTPS adds** (inference). A rebinding attack on a local device fails, because the device has no valid certificate for `evil.example`. But the connection and the first TLS message still arrive there, so ports can be probed. That is why the address check has to come before the connection, or at the latest before anything is sent.

**Blocked ports.** Fetch has a list of [bad ports][fetch-ports] (mail, SSH, printers and others) that all HTTP requests refuse. Chromium and Firefox [enforce][cr-ports] [it][fx-ports].

**What an AppContainer blocks by itself** (measured, with `internetClient` but not `privateNetworkClientServer`):

- `127.0.0.1`, `::1` and the computer's own network address: no connection, by time-out.
- The router, on the local subnet: refused at once (error 10013). With `privateNetworkClientServer` it was reachable.
- Unused private addresses outside the local subnet: timed out with and without the capability, not refused. They were probably allowed out (inference). So this is a second line of defence, not the check itself.

## Which checks are not left to the page process

| Check | Who does it | Source |
| --- | --- | --- |
| Which site is asking | Chromium: the browser creates each connection to the network service with the site built in. A request that claims another one ends the page process | [IsValidRequest][cr-valid], [threat model][cr-compromised] |
| Address scheme | WebKit, when a page process asks for a picture to decode: a scheme other than HTTP or HTTPS is treated as a broken page process. Other paths were not traced | [NetworkConnectionToWebProcess.cpp][wk-conn] |
| Headers | `Host`, `Content-Length`, `Transfer-Encoding`, `Proxy-*` and similar are refused; `Sec-*` headers are written by the network service | [header_util.cc][cr-headers] |
| Method | Forbidden methods and invalid characters end the page process | [IsValidRequest][cr-valid] |
| Redirects | At most 20 in Fetch; only to HTTP or HTTPS; `Authorization` dropped when the origin changes; all other checks run again for each step | [Fetch][fetch-redirect], [Chromium][cr-saferedirect], [Firefox][fx-redirects] |
| Response headers | Chromium takes cookies out before headers go to the page process. It stops at 256 KiB of headers, Firefox at 384 KiB | [threat model][cr-compromised], [Chromium][cr-headersize], [Firefox][fx-prefs] |
| Certificates | Browser or network process, never the page process | [Chromium][cr-certs] |

Chromium's [threat model][cr-compromised] says it plainly: assume the page process runs the attacker's own code and can send any message.

## What this means for our design

These are recommendations for the decision tickets, not decisions. They assume the map's limits: no scripts, cookies or frames, and HTTPS only.

**Where networking runs (#183)**

1. **One network process for all tabs, in an LPAC of its own**, separate from the page processes' container. It has no windows, no child processes and no files. A bug in HTTP, TLS or DNS code then does not reach the user's files, unlike in Firefox's design. One process is enough because it holds no secrets that separate the tabs: no cookies, no cache on disk.
2. Capabilities: `internetClient` and `registryRead`; for Windows' revocation checks also `lpacIdentityServices` and `lpacEnterprisePolicyChangeNotifications`. **Not** `privateNetworkClientServer`. This would be a wider container than the page process has, so it must stay a different one.
3. **The cost is reliability.** By Chromium's account, some VPN and virtual network interfaces do not work from an AppContainer. We could not test that. A failure must show a clear message with "Open in system engine", never a quiet retry with less protection, which would contradict decision record 0005.
4. If the certificate check moves to the browser process, as in Chromium, the network process needs only the first two capabilities. The price is that the browser then handles untrusted certificates, through Windows' own C code.
5. **Unpack in the page process**, as Firefox does, or in the network process, but not in the browser. Either way, limit the unpacked size, since a small file can unpack to gigabytes.
6. If the network process crashes, loads under way fail and it is started again; open pages stay.

**What one site is (#185)**

7. **Use the origin, not the site.** Browsers use sites because of `document.domain`, and that cannot happen without scripts. An origin needs no Public Suffix List and never groups too much. The price is a new page process when moving between subdomains, such as from `en.wikipedia.org` to `de.wikipedia.org`: about 45 ms, going by decision record 0005. If the site is preferred, use HTML's definition with a list built into the browser.
8. **Follow redirects before choosing the process.** The browser learns the final address first, then reuses the page process only if the origin is the same. Back and forward follow the same rule. A page process is told its final address, not the steps to it.

**What may reach a page process (#185)**

9. An allow list instead of ORB. The page process says what it wants the file for, and only these pass:
   - a **style sheet** if the type is `text/css`, or from the same origin in a quirks mode page without `nosniff`;
   - a **picture** if the first bytes are those of a format we decode, whatever the type says;
   - anything else is reported as "could not be loaded", without a reason.
10. Honour `Cross-Origin-Resource-Policy`. It is a short check, and the site has asked for it.
11. Pass on only the few response headers the engine needs, such as the content type.

**Local addresses (#185)**

12. **Refuse everything that is not public**, using the Local Network Access table, with no question asked. Reading public sites does not need local ones, and "Open in system engine" remains. This is stricter than Chromium and Firefox, which let whole-page navigations through.
13. Resolve the name, check every address, and connect to exactly the address that was checked. Do it again for each redirect. This rules out an HTTP library that resolves names itself without a way to step in, which #178 and #184 should know.
14. With a proxy, the address cannot be checked. Refuse at least names such as `localhost` and `*.local`, and written-out private addresses.
15. Refuse Fetch's bad ports, or allow only 443.

**Who checks (#183, #186)**

16. The browser writes the method, all headers and the language itself. A page process sends an address and a purpose, nothing more.
17. The browser knows which origin each page process belongs to and never takes it from a message. A page process that asks for something other than `https://`, or before its page is open, is treated as hostile, as today. An `http://` address in a page is ordinary, so the page process should upgrade it before asking.
18. Limit the number of requests, the size of each response and the total for a page. A taken-over page process can still send data out through addresses; accept that and write it down.

## Not verified

- Whether Chrome's or Edge's own network service is sandboxed on ordinary computers today. Source says off by default; we saw both states in WebView2 on one computer.
- VPN clients, virtual machines, proxies, a network Windows calls "public", company networks and IPv6-only networks. All tests ran on one home computer and one Windows version. Windows 10 was not tried.
- Whether packets to private addresses outside the local subnet really leave an AppContainer.
- Whether LPAC with these capabilities allows anything else we would not want. The capabilities `registryRead` and `lpacIdentityServices` widen what the process can read and talk to; how far was not measured.
- Whether a process without a network capability can leak data in ways other than those tried, such as other Windows services that make requests for it.
- Speed and memory of a network process. Times in the tests were not measured with care.
- That WebKit has no response blocking at all: we searched its loader and network process, not every file.
- Firefox's response blocking was read, not run. The step "goes on to the script check" is simplified.
- The recommendation numbers above on limits (requests, sizes) are left open on purpose.

[cr-tag]: https://github.com/chromium/chromium/tree/159.0.8154.113
[fx-commit]: https://github.com/mozilla-firefox/firefox/commit/b5b8c8bc91218839a01908264908d0899c57e06a
[wk-commit]: https://github.com/WebKit/WebKit/commit/6cfa708bdaf297894478e664d1f3717b55276b51
[fetch-commit]: https://github.com/whatwg/fetch/commit/a6bf6049c21a475a4eb11e747021201174f1d683
[html-commit]: https://github.com/whatwg/html/commit/eddeccca3952f9dcc84e959354de806564240f7f
[cr-net-readme]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/README.md
[cr-sbx-features]: https://github.com/chromium/chromium/blob/159.0.8154.113/sandbox/policy/features.cc#L18-L68
[cr-sysnet]: https://github.com/chromium/chromium/blob/159.0.8154.113/chrome/browser/net/system_network_context_manager.cc#L272-L317
[cr-sandbox-win]: https://github.com/chromium/chromium/blob/159.0.8154.113/sandbox/policy/win/sandbox_win.cc#L380-L438
[cr-certs]: https://github.com/chromium/chromium/blob/159.0.8154.113/content/browser/network_service_instance_impl.cc#L902-L950
[cr-broker]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/broker_helper_win.cc#L41-L92
[cr-rule2]: https://github.com/chromium/chromium/blob/159.0.8154.113/docs/security/rule-of-2.md
[cr-decode]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/public/cpp/features.cc#L295
[cr-process]: https://github.com/chromium/chromium/blob/159.0.8154.113/docs/process_model_and_site_isolation.md
[cr-redirect]: https://github.com/chromium/chromium/blob/159.0.8154.113/content/browser/renderer_host/navigation_request.cc#L4245-L4252
[cr-orb]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/public/cpp/orb/orb_impl.cc
[cr-compromised]: https://github.com/chromium/chromium/blob/159.0.8154.113/docs/security/compromised-renderers.md
[cr-lna-feature]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/public/cpp/features.cc#L204-L210
[cr-lna-nav]: https://github.com/chromium/chromium/blob/159.0.8154.113/content/common/features.cc#L455-L475
[cr-lna]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/local_network_access_checker.cc
[cr-connected]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/url_loader.cc#L870
[cr-space]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/public/cpp/ip_address_space_util.cc#L379-L398
[cr-ports]: https://github.com/chromium/chromium/blob/159.0.8154.113/net/base/port_util.cc#L35
[cr-valid]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/cors/cors_url_loader_factory.cc#L550
[cr-headers]: https://github.com/chromium/chromium/blob/159.0.8154.113/services/network/public/cpp/header_util.cc#L36
[cr-saferedirect]: https://github.com/chromium/chromium/blob/159.0.8154.113/net/url_request/url_request_http_job.cc#L1569
[cr-headersize]: https://github.com/chromium/chromium/blob/159.0.8154.113/net/http/http_stream_parser.h#L165-L169
[fx-socket-gone]: https://github.com/mozilla-firefox/firefox/commit/7f008e7c8dd4916736c264162934215e278fb4a4
[fx-decode]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/netwerk/protocol/http/HttpChannelParent.cpp#L1242-L1246
[fx-isolation]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/dom/ipc/ProcessIsolation.cpp#L58-L73
[fx-switch]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/netwerk/ipc/DocumentLoadListener.cpp#L3373-L3378
[fx-prefs]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/modules/libpref/init/StaticPrefList.yaml
[fx-orb]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/netwerk/protocol/http/HttpBaseChannel.cpp#L3635
[fx-lna]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/netwerk/protocol/http/nsHttpTransaction.cpp#L4458
[fx-ports]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/netwerk/base/nsIOService.cpp#L119
[fx-redirects]: https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/modules/libpref/init/all.js#L1155
[wk-launcher]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WebKit/UIProcess/Launcher/win/ProcessLauncherWin.cpp
[wk-sb]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WebKit/NetworkProcess/mac/com.apple.WebKit.NetworkProcess.sb.in
[wk-prefs]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WTF/Scripts/Preferences/UnifiedWebPreferences.yaml
[wk-pool]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WebKit/UIProcess/WebProcessPool.cpp#L2705
[wk-loadcheck]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WebKit/NetworkProcess/NetworkLoadChecker.cpp#L205-L216
[wk-conn]: https://github.com/WebKit/WebKit/blob/6cfa708bdaf297894478e664d1f3717b55276b51/Source/WebKit/NetworkProcess/NetworkConnectionToWebProcess.cpp#L280
[html-origin]: https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
[html-site]: https://html.spec.whatwg.org/multipage/browsers.html#sites
[html-quirk]: https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
[url-psl]: https://url.spec.whatwg.org/#warning-avoid-psl
[psl]: https://publicsuffix.org/list/public_suffix_list.dat
[fetch-nosniff]: https://fetch.spec.whatwg.org/#x-content-type-options-header
[fetch-corp]: https://fetch.spec.whatwg.org/#cross-origin-resource-policy-header
[fetch-ports]: https://fetch.spec.whatwg.org/#port-blocking
[fetch-redirect]: https://fetch.spec.whatwg.org/#http-redirect-fetch
[orb]: https://github.com/annevk/orb/blob/61c1be761fca35288b6c90249da66ab563f1074c/README.md
[orb-pr]: https://github.com/whatwg/fetch/pull/1442
[lna]: https://wicg.github.io/local-network-access/
[ms-isolation]: https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation
[ms-loopback]: https://learn.microsoft.com/en-us/windows/security/operating-system-security/network-security/windows-firewall/troubleshooting-uwp-firewall
