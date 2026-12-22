---
status: accepted
---

# One locked-down network process fetches for all own-engine tabs

Real websites mean reading bytes from any server: HTTP headers, TLS messages and certificates. A page process has no network (decision record 0005), so something else must fetch. We decided on a network process (see `GLOSSARY.md`), one for each running browser profile, in an LPAC container of its own, so that a bug in that code does not reach the browser or the person's files. It looks up names, connects, does TLS, checks certificates and reads HTTP headers. The browser stands between it and every page process and makes the decisions. The measurements are in `docs/research/engine-network-isolation.md` on the branch `research/engine-network-isolation`.

## Considered Options

- **Fetch in the browser process, as Firefox does**: rejected. It is simpler and works with every VPN, but hostile bytes would be read with full access to the person's account.
- **One network process per tab or site**: rejected. Without cookies, sign-ins or a disk cache there is nothing stored to keep apart between tabs, and memory ranks above speed.
- **Check certificates in the browser process, as Chromium does**: rejected. The network process would need two Windows permissions fewer, but Windows' C code would read hostile certificates, and fetch addresses named in them, in the browser. A taken-over network process could fake what a site sent either way.
- **Let page processes talk to the network process directly**: rejected. It saves a copy, but the network process would have to judge what each page may have, and a hostile page could attack it with nothing in between.
- **Unpack compressed responses in the network process**: rejected. One bad file could then slow down or stop loading for every tab.
- **Refuse a certificate whose revocation cannot be checked**: rejected. Good sites would stop opening whenever a certificate company's server is slow or blocked.

## Consequences

- The container has `internetClient` and `registryRead`, and for revocation checks `lpacIdentityServices` and `lpacEnterprisePolicyChangeNotifications`. It never has `privateNetworkClientServer`. The two extra permissions were measured on 2026-12-21 (`docs/research/engine-network-process-permissions.md` on the branch `research/network-process-permissions`). A network process that is taken over learns the person's Windows account name, can read most machine-wide registry settings and can send messages to LSASS, Windows' sign-in service, but could not sign in as the person, read stored secrets or start programs. The owner accepted this on 2026-12-21, and certificates stay in the network process. The browser confirms exactly these four permissions at each start, because with one missing Windows accepts revoked certificates without an error.
- The page process gives only an address and a purpose. The browser knows which site it belongs to, decides, writes the whole request, and decides whether the answer may be passed on. It never unpacks or interprets the contents, apart from comparing a picture's first bytes.
- The network process connects to exactly the address it checked, and reports each redirect to the browser instead of following it. The HTTP library must allow both.
- The page process unpacks, up to a size limit. Pictures are requested uncompressed, and one that arrives compressed anyway is refused, because its first bytes could not be checked.
- Known bad and revoked certificates are refused, with no way to continue. Someone who holds a stolen certificate and also blocks the revocation check stays unnoticed; this is accepted. A test must show that a revoked certificate is refused, because with too few permissions Windows only ever answers "could not check".
- If the network process crashes, hangs for 5 seconds or sends a message it could never correctly send, it is ended. Open pages stay, loads under way fail, nothing is retried by itself, and the next request starts a new one. A hostile server that can crash it can therefore interrupt loading in other own-engine tabs, and one that takes it over can see and change what they load. Both are accepted.
- If its lockdown cannot be set up or confirmed, no real site opens, and no setting changes that.
- It starts with the first real address and ends when the last own-engine tab showing a real site closes. Test pages never start it. Each start gets a new container with a random name, as a page process does (decision record 0005), so nothing carries over from one run to the next. Its folder is deleted before the network process runs; certificate checks do not need it. (Amended on 2026-12-21; before, each browser profile kept one container.)
- Amended on 2026-12-22, after it was built (#212): the container does not close the whole local network. Windows refuses it only the addresses of the computer's own network, when that is marked private, and connections to the computer itself. Other private addresses count as the internet, and one was reached in a test; in a network marked public, such as a VPN's, no address is refused. Against those our own check of every address holds, which a process that was taken over could leave out. The owner has not decided yet whether to accept that; it has to be decided before any real site opens (decision record 0014). Windows' certificate check is given a function of ours to ask with, so it keeps to public addresses too (decision record 0010).
- By Chromium's account, some VPN and virtual network connections do not work from such a container. NordVPN (NordLynx) works, tried on 2026-12-22; others are untested. A failed connection says so and offers "Open in system engine". It is never retried with less protection.
