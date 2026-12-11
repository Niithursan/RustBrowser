---
status: accepted
---

# Import logins only from exported CSV files, and never import cookies

People switching browsers want their sign-ins to come with them. We decided the browser imports logins only from a CSV file the user exports from the other browser (Chromium's columns for Chrome, Edge and Brave, and Firefox's), and imports no cookies. Reading another browser's files directly is not sanctioned and, on Windows, not possible for Chrome without elevation or code injection; see `docs/research/browser-data-import.md` for the sources.

## Considered Options

- **Read Chromium's `Login Data` and `Cookies` directly**: Chrome's App-Bound Encryption (Chrome 127 and later on Windows) covers both, and only SYSTEM rights or code inside Chrome can decrypt them. Google says direct reading was never supported. On Linux the key sits in the desktop keyring, but reading another app's keyring secret is how infostealers work. Firefox and Brave both moved to CSV for Chrome passwords.
- **Read Firefox's `key4.db` and `logins.json` directly**: needs either loading Firefox's `nss3.dll` into this browser or our own decryption of untrusted files, and handling the user's Firefox Primary Password. CSV export avoids both.
- **Import Firefox cookies only** (`cookies.sqlite` is plain text): rejected, because most people switch from Chrome or Edge on Windows, where it cannot help; imported cookies carry third-party tracking cookies (why Brave removed cookie import); and neither WebView2 nor WebKitGTK can store partitioned cookies. Signing in once per site with filled logins is close enough to seamless.

## Consequences

- The exported CSV is plain text. The importer reads it once into memory, never copies it or logs any field, and suggests deleting it afterwards.
- Rows that would never fill (not HTTPS or loopback), sites on "Never for this site", rows past the per-site limit and malformed rows are skipped and counted in the import report. A clash with a saved login keeps the saved one.
