# What the network process's Windows permissions open up

Research for issue #193, measured on 2026-12-21. The network process fetches for all own-engine tabs from an LPAC container (decision record 0008). It has four permissions: `internetClient`, `registryRead`, `lpacIdentityServices` and `lpacEnterprisePolicyChangeNotifications`. The last two are there only so that Windows can check whether a certificate was revoked. The question is what a network process that was taken over gains from each.

## Short answer

1. **Nothing serious enough to move the certificate check into the browser process.** With all four permissions, every attempt we made to sign in as the person, read a stored secret, list accounts or start a program was refused.
2. **`lpacIdentityServices` is the one that matters.** It lets the process talk to LSASS, the Windows service that handles sign-ins and keys. The process then learns the person's account name. The larger risk is one we cannot measure: an unfixed bug in LSASS could be used to break out of the container.
3. **`lpacEnterprisePolicyChangeNotifications` opens almost nothing:** five notifications about company policy.
4. **The decided certificate check works in this container.** `rustls-platform-verifier` refused all five revoked test sites on a first visit with nothing cached.
5. **It fails silently if one of the two permissions is missing.** The same five revoked sites then opened without any error.
6. **The container's folder is not needed.** Certificate and revocation checks gave the same results when the folder and its registry entries were deleted before the process ran.

## How this was checked

- **Measured** on Windows 11 Pro build 26300 without administrator rights, on a computer that is not in a company domain. A small test program stood in for a network process that was taken over. It ran under the page process's lockdown (LPAC, low integrity, no Win32k, no child processes), in a new container each time. Code: `experiments/own-engine/network-process-permissions` on this branch.
- Each question was asked with no permission, with each one alone, with several mixtures and with all four, and once outside any container to show that the test itself works.
- Every call was an ordinary Windows call with harmless arguments. Password tests used an account name that does not exist. Names, tokens and secrets were never printed.
- **Sourced** facts link to the source. **Inference** marks our own reasoning.

## What each permission adds

`registryRead` is needed for everything else: without it Windows Sockets, Windows' remote calls and the security service do not work at all.

| Permission | What becomes reachable (measured) |
| --- | --- |
| `registryRead` | Reading most of the registry: 474,247 of 480,310 keys under `HKLM\SOFTWARE`, 24,022 of 41,535 under `HKLM\SYSTEM`, and 2,499 of 12,835 under the person's own `HKCU\Software`. Two PlayReady troubleshooting keys can also be opened for writing. Windows' endpoint mapper answers. |
| `internetClient` | Connections to the internet. Windows' DNS, DHCP, firewall, proxy and connection services answer (10 local endpoints). Five notifications about the network. |
| `lpacIdentityServices` | LSASS (3 local endpoints) and the User Manager service (1). |
| `lpacEnterprisePolicyChangeNotifications` | Five notifications about company data protection policy. No service, key, file or named object. |

What the four do **not** change, compared with a container without any:

- **Files:** the same 40,432 of 113,679 tested files and folders could be opened for reading with no permission and with all four. The test covered the first levels of the person's folder, `ProgramData` and the Windows folder. Which of them could be read was not broken down.
- **Services:** the service manager refused, so none of 864 services could be queried, started or changed.
- **Named pipes:** none of 409 could be opened.
- **Named objects:** of 2,165, only one differed, a shared section that comes with `internetClient`.

The test also reports the three registry roots as open for writing. That is not a finding: Windows hands back a root key it is asked for by its own name ([RegOpenKeyExW][ms-regopen]).

## Can it act as the person?

Everything below was allowed outside a container unless noted.

| Attempt | With all four permissions |
| --- | --- |
| Sign in to a server with the person's Windows account (Negotiate, NTLM, Kerberos) | Refused: no credentials |
| Have Windows judge a password for a made-up account | Refused before the password was looked at |
| Decrypt data protected for the person (DPAPI) | Refused |
| List Credential Manager, Windows' vaults or `PasswordVault` | Refused |
| List software, Windows Hello or TPM keys | Refused |
| Ask the Windows sign-in broker for accounts | Refused |
| List this computer's accounts | Refused |
| Read the security service's private data | Refused, as it is outside a container |
| Start a program | Refused |
| **Learn the person's account name** | **Allowed** |
| Turn account numbers (SIDs) into names | Allowed |
| Learn how many sign-in sessions exist | Allowed, without their details |
| Learn whether the computer belongs to a domain | Allowed |
| Make a request with Windows' own HTTP | Allowed; the process may connect to the internet anyway |

- The four allowed answers about accounts need `lpacIdentityServices` and `registryRead`; Windows' own HTTP needs all four permissions.
- The display name and the sign-in address (often an email address) stayed refused.
- Signing in as the person is what the separate permission `enterpriseAuthentication` is for. The network process must never get it.
- Programs reached through COM could not be asked, because COM did not start in the container. It has a permission of its own, `lpacCom`, which the network process does not have.

### What stays open: LSASS

With `lpacIdentityServices`, code in the container can send messages to the parts of LSASS for sign-in, accounts, DPAPI, keys and vaults. The calls above show that LSASS checks who is asking and refuses. They do not show that its code has no bugs, and LSASS runs with far more power than the browser. This is a real increase over a page process, which reaches none of it.

Reasons to accept it (inference):

- Chromium gives its network process `lpacIdentityServices` as well, together with `enterpriseAuthentication` and `lpacCryptoServices`, which ours does not get ([sandbox_win.cc][cr-sandbox-win]).
- An attacker first needs a bug in our Rust code, in `aws-lc-rs` or in Windows' certificate code, and then a second one in LSASS.
- Checking certificates in the browser process would remove LSASS from the network process's reach. But Windows' certificate code would then read hostile certificates with full access to the person's account, where one bug is enough.

## Certificates

**Revoked certificates, all four permissions, first visit, nothing cached.** `rustls-platform-verifier` 0.7.1 refused all five that answered: two of ssl.com, badssl.com, Amazon and DigiCert. The same held through `ureq` with only its own settings. A sixth test site, `revoked.globalsign.com`, could no longer be found by name. Before each check, Windows confirmed that it had no cached answer.

**One permission missing.** With `lpacIdentityServices`, `lpacEnterprisePolicyChangeNotifications` or both left out, all five revoked sites opened. Windows answered "could not check", and the verifier accepts that on purpose ([its code][verifier]). Nothing tells the program that the check never happened. Without `registryRead` the test program did not get as far as an answer.

**Good sites.** All eight sites on the reading list and `example.com` opened, with the certificate confirmed as not revoked. The first check of a site took 59 to 474 ms, revocation included. Without the two permissions the eight sites opened too, unchecked. Expired, wrong-name, self-signed and unknown-root certificates were refused either way.

## What the container keeps

- **While it exists:** each of two visits left two files in `AC\Microsoft\CryptnetUrlCache` in the container's folder: the revocation answer (677 bytes for one site, a 146 KB list for another) and where it came from. An answer about a single certificate can show which site was visited.
- **The person's own certificate cache** (456 files) did not change.
- **After the container is deleted:** the folder and its registry entries are gone.
- **When the container is deleted before the process runs:** all checks above gave the same results, and no folder existed afterwards. Repeated checks in the same process were still answered at once, so Windows also remembers answers in memory (inference).

## What this means for our design

1. **Keep certificate checks in the network process, with these four permissions.** Decision record 0008 stands.
2. **Delete the network process's container before it runs**, as for a page process. Nothing about visited sites then reaches the disk.
3. **Confirm the permissions at every start.** The lockdown check should compare the exact set of four, because a missing one turns revocation off silently and an extra one opens more.
4. **The revoked-certificate test must run in the real container.** Outside it, the test passes for the wrong reason. It needs more than one public test site, since one of six could no longer be found.
5. **Accept in writing:** a network process that is taken over learns the person's Windows account name, can read most machine-wide settings in the registry and some of the person's own, and can attack LSASS.

## Not tested

- A computer in a company domain or signed in with a work account, where more sign-in methods exist.
- Windows versions other than build 26300.
- LSASS and the User Manager beyond the calls listed here. We did not look for bugs in them.
- The real network process, which does not exist yet.
- A revocation server that is blocked or slow.

[cr-sandbox-win]: https://github.com/chromium/chromium/blob/159.0.8154.113/sandbox/policy/win/sandbox_win.cc#L380-L438
[ms-regopen]: https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regopenkeyexw
[verifier]: https://docs.rs/crate/rustls-platform-verifier/0.7.1/source/src/verification/windows.rs
