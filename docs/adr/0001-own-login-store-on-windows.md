---
status: accepted
---

# Rust Browser keeps its own logins on Windows

On Windows the browser used WebView2's built-in password saving, but WebView2 has no API to add, read or list saved passwords, so imported logins could not go into it. We decided Rust Browser keeps its own logins on Windows, as it already does on Linux: a DPAPI-protected file in the profile folder (deleted with the profile), filled by a form helper in its own script world, and the same key button, panel and Passwords list on both platforms. WebView2's password saving is turned off; its existing saved passwords are left in its data, unused, and cleared only by "Clear browsing data".

## Considered Options

- **Keep WebView2's password saving** and import nowhere on Windows: rejected, because Windows is the main daily-use platform and import would be useless there.
- **Windows Credential Manager**, one entry per login: rejected, because hundreds of imported logins clutter the user's Credential Manager, entries have a size limit, and deleting a profile would mean finding its entries. Both options are equally readable by any program running as the user.

## Consequences

- Passwords people already saved through WebView2 are stranded: they cannot be read out. A one-time notice tells people to re-save them or export them from Edge if they were synced there.
- WebView2 runs scripts in the page's own world, so the form helper is isolated through the DevTools Protocol (`Page.addScriptToEvaluateOnNewDocument` with `worldName`, `Runtime.addBinding` with `executionContextName`). If that proves impossible, running in the page's world is a fallback that needs the owner's approval first.
- Contact-detail filling stays with WebView2 on Windows for now.
- Private windows neither save nor fill logins, as on Linux.
