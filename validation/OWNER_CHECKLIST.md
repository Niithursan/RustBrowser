# Owner checklist (about 192 minutes)

Checks only a person can do. Automated tests cover the rest (see
[VALIDATION.md](../VALIDATION.md)). Do them on the build under review, note
**pass** or **fail** for each, and report back with anything you noticed. A fail
needs only one sentence about what you saw.

Use a normal window with a **fresh disposable test profile**, not your daily profile.
Browsing, searches, sign-in, sessions and permission choices can all save test data.
Keep the test profile after a failure so the result can be investigated; do not post
its contents or credentials in an issue.

Before starting, obtain a validation-identity installer and an isolated launch command
for the exact build under review. The ordinary installer in the CI review package
uses the production identity; do not run it over your real installation for this
checklist. Do not enable Windows Sandbox, create a VM or change Windows features
as part of these checks. Those require a separate owner decision.

Use the bundle prepared by `validation/prepare-owner-build.ps1`, following its
`OWNER_BUILD.md`. Check `owner.json` against the reviewed PR's commit and SHA-256.
Run `.\Launch.ps1 -VerifyOnly`, then `.\Launch.ps1` for the portable copy, or
`.\Launch.ps1 -Installed` after installing that bundle's validation-only Setup.
Use the same launcher for every restart. It checks the executable hash, installation
identity when applicable and explicit disposable profile. The bundle must remain at
its prepared location because Setup's destination is fixed. Technical acceptance
does not authorize declaring, tagging or publishing an RC.

## 1. Installer wizard (4 minutes)

Only use a **validation-identity installer** whose directory and shortcuts are
distinct from your real installation. Confirm that the launch uses the disposable
profile; the production profile is `%LOCALAPPDATA%\RustBrowser\v0.1` and must stay
untouched during this milestone.

1. Run the validation-identity Setup supplied for this build.
2. Read each page: licence, notice, the optional desktop shortcut task, ready,
   finish. There is no folder page; the folder is fixed per user.
3. Tick **Create a desktop shortcut** (it is off by default) and finish. Setup does
   not start the browser. Inspect the Start Menu and desktop shortcut icons without
   opening them. Start the installed executable only through the supplied
   isolated-profile launch command. The validation installer changes installation
   identity and destination, not the application's default profile path.

**Pass:** every page is readable and its buttons work; Windows warns about an
unknown publisher (expected, the build is unsigned) and nothing else; the browser
opens with the local new-tab page; the validation desktop shortcut and Start Menu entry show the
Rust Browser icon.

## 2. Taskbar and window identity (1 minute)

1. With the browser open, look at the taskbar button, the window title and Alt+Tab.

**Pass:** the Rust Browser icon appears in all three, and the title shows the
version.

## 3. Narrator over the toolbar (4 minutes)

1. Press **Ctrl+Windows+Enter** to start Narrator.
2. Click into the page, then press **Ctrl+L**. Narrator should say the address field.
3. Press **Tab** and **Shift+Tab** through the toolbar.
4. Press **Ctrl+Windows+Enter** to stop Narrator.

**Pass:** each control is announced with a name that says what it does (for
example "Back", "Reload", "Website address or search", "Default search engine");
the active tab is announced as selected; nothing is announced as an unlabelled
"button".

## 4. Contrast theme (2 minutes)

1. Open **Settings > Accessibility > Contrast themes**, pick **Night sky**, apply.
2. Look at the toolbar, tabs, address bar and the More (...) menu.
3. Set the contrast theme back to **None**.

**Pass:** all text and every control border is visible; the active tab is clearly
marked; the focus outline is visible when you press Tab.

## 5. IME text entry (2 minutes)

Needs any input method other than plain English, for example Japanese or Chinese
(Pinyin). Skip and say so if you have none installed.

1. Switch to the input method (Windows+Space), click the address bar.
2. Type a word that needs composition (for example `nihon` then Space for 日本).
3. Press Enter to confirm the composition, then Enter again to search.

**Pass:** the composition window appears next to the address bar, the first Enter
only confirms the text and does not search, the second Enter searches for the
composed word.

## 6. One real sign-in (3 minutes)

Use a site and account you control, preferably a test account, in the disposable
profile. Enter credentials yourself and do not include them in the report.

1. Sign in normally.
2. Close the browser window, then start it again through the same isolated-profile
   launch command.

**Pass:** the sign-in page works (including any second factor), you are still
signed in after the restart, and the site looks as it does in your usual browser.

## 7. One video call page (2 minutes)

1. Open a video-call page you control, for example <https://meet.jit.si/>, and create
   a fresh private test room. Do not join an existing room or invite anyone.
2. When the browser asks for camera and microphone, choose **Allow** once.
3. Leave the meeting and close the tab.

**Pass:** the prompt names the site you chose; your camera preview appears after you
allow it; the camera light goes off within a few seconds of closing the tab.

## 8. Two monitors with different scale (2 minutes)

Needs two available monitors with different display scales. If that setup is not
available, mark this item not tested. Record each original scale before changing it.

1. **Settings > System > Display**, select one display, set **Scale** to 150%.
2. Drag the browser window from one display to the other and back.
3. Set the scale back to its previous value (normally 100%).

**Pass:** on each display the toolbar is sharp (not blurry), correctly sized, and
the page area starts directly below it with no gap or overlap.

## 9. Find in a website (2 minutes)

Use a public documentation page or controlled fixture without sensitive text.
Press Ctrl+F, enter a word present several times, and use the native find arrows
or Enter to move between matches. Close its bar with Escape. Repeat using
**Menu (⋮) > Find in page** while the toolbar has focus.

**Pass:** the native find bar appears over the website, highlights the expected
matches, accepts text and closes. Browser controls are not searched or changed.

## 10. Zoom (2 minutes)

1. On the website press Ctrl+plus, Ctrl+minus and Ctrl+0. Try Ctrl+wheel with the
   pointer over content. Use **Menu (⋮) > Zoom + / Zoom - / Reset zoom (100%)** too.
2. Away from 100%, use the toolbar percentage/reset button. Open a second tab
   to the same website and switch between them.

**Pass:** page size and the percentage agree; the reset returns to 100% and hides
the percentage row. The toolbar's own text size stays unchanged. Each open tab
keeps its controller's zoom, and a new tab starts at 100%. Zoom is not restored
from Rust Browser's session after closing/recreating a controller.

## 11. Print preview and cancellation (2 minutes)

On the same nonsensitive page press Ctrl+P, inspect preview, then cancel with
Escape. Repeat using **Menu (⋮) > Print**, starting with toolbar focus. Inspect the
selected output without changing system printer settings. No paper print or PDF
save is required by this checklist; report actual output separately if you test it.

**Pass:** preview contains the selected website, no browser controls or profile
contents, and Escape/Cancel returns to the usable page. Opening preview does not
silently print, save output, execute a file or request elevation. Output explicitly
created by a person can remain on disk, including from private browsing.

## 12. Make the validation build your default browser (3 minutes)

Use the bundle's validation-only Setup (`Launch.ps1 -Installed` flow). Its links
open the bundle's own disposable profile, never your daily one.

1. Start it with `.\Launch.ps1 -Installed`, open Menu (⋮) → Settings → System,
   and select **Make default browser**.
2. In the Windows Settings page that opens, choose the entry named
   "Rust Browser validation ..." for HTTP and HTTPS.
3. Afterwards, set your usual browser back the same way in Settings → Apps →
   Default apps.

**Pass:** the button says Windows asks you to choose and opens Default apps on the
validation entry's page (or the general page on older Windows 11 builds); Rust
Browser changed nothing by itself; your usual browser can be chosen back.

## 13. Links from two other apps (3 minutes)

While the validation build is the default:

1. Click an https link in a chat app (for example Teams or Discord).
2. Click an https link in a mail app or a PDF reader.

**Pass:** each link opens as a new tab in the running validation window, which comes
to the front; no second window appears; no "already running" message.

## 14. Launch it twice (1 minute)

1. With the window open, run `.\Launch.ps1 -Installed` again.

**Pass:** no error; a second browser window opens on the new-tab page and comes to
the front. (Before 0.18 this opened a new tab instead.)

## 15. Second window (1 minute)

1. Press Ctrl+N, then use Menu (⋮) → New window.

**Pass:** each opens one new window on the new-tab page, with its own taskbar and
Alt+Tab entry. Close the extra windows with their close buttons; the browser stays
open until the last one closes.

## 16. Right-click paste in the address field (1 minute)

1. Copy two lines of text from Notepad.
2. Right-click the address field and choose Paste. Then try Cut, Copy and Select all.

**Pass:** the menu shows exactly Cut, Copy, Paste and Select all; the pasted text is
on one line; right-clicking elsewhere in the toolbar shows no menu.

## 17. Three windows with tabs (3 minutes)

1. Open two more windows with Ctrl+N, so three are open.
2. In each window open two or three websites in separate tabs. Use Ctrl+Tab,
   Ctrl+T and Ctrl+W in each.

**Pass:** tabs, shortcuts, the address field and notices act only in the window you
are using; each window's title and taskbar entry show its own page.

## 18. Close and reopen the browser (2 minutes)

1. With the three windows from step 17 open, use Menu (⋮) → Exit.
2. Start the browser again with the same launcher.

**Pass:** all three windows return with their tabs, pinned tabs and selected tabs;
the window you used last is in front.

## 19. A link lands in the last-used window (2 minutes)

1. With two or more windows open, click one window to use it, then click a link in
   another app (as in step 13).

**Pass:** the link opens as a new tab in the window you used last, and that window
comes to the front.

## 20. Drag windows between monitors (2 minutes)

Needs two monitors; otherwise report not tested.

1. Drag one window to the other monitor and back, and leave another window on each
   monitor.

**Pass:** each window redraws sharply at each monitor's scale, its toolbar fits and
its page stays usable.

## 21. Narrator on a second window's toolbar (3 minutes)

1. Open a second window, start Narrator (Ctrl+Windows+Enter) and move through the
   second window's toolbar with Tab and Shift+Tab.

**Pass:** Narrator reads that window's buttons, tabs and address field, not the
first window's. Turn Narrator off afterwards.

Steps 22 to 27 use the bundle's disposable owner profile only. For step 22 use a
throwaway test account you created for this check, never a real account or a
password you use anywhere else.

## 22. Save a password (4 minutes)

1. Menu (⋮) → Settings → Privacy & security → turn on **Save and fill passwords**.
2. Sign in to your throwaway test account on its website, then click the key button in
   the address field and choose **Save**.
3. Sign out, go back to the sign-in page, click the key button and choose the login.

**Pass:** the key button offers to save after signing in, nothing is filled until you
choose the login, and then the user name and password are filled.

## 23. A private window never offers to save (2 minutes)

1. Open a private window (Ctrl+Shift+N) and sign in to the same test account there.

**Pass:** no offer to save the password appears, the saved password is not offered,
and the two switches are greyed out in that window's Settings → Privacy & security.

## 24. Fill in a form (3 minutes)

1. Turn on **Fill in forms automatically**.
2. On a test form such as https://httpbin.org/forms/post, type a made-up name and
   address and **submit** the form (autofill saves entries when a form is submitted).
   Never enter real details.
3. Open the same form again and click the name field.

**Pass:** the earlier entry is suggested and fills the form. With the switch off
again, nothing is suggested.

## 25. Clear saved passwords (2 minutes)

1. Settings → Clear browsing data → check only **Saved passwords** →
   Clear selected data.
2. Go back to the test account's sign-in page.

**Pass:** the key button no longer lists the saved login. Bookmarks and history are still
there.

## 26. Import Firefox bookmarks (4 minutes)

1. In Firefox: Bookmarks → Manage bookmarks → Import and Backup → Export Bookmarks
   to HTML, and save the file.
2. In Rust Browser: Menu (⋮) → Settings → Import → **Import bookmarks…** and choose
   that file.

**Pass:** a notice says how many were added, skipped and refused; the bookmarks and
their folders appear in the bookmark manager. Importing the same file again adds
nothing.

## 27. Remove the test data (1 minute)

1. Clear **Saved passwords** and **Autofill data** again, and delete the throwaway
   test account if the site allows it.

**Pass:** nothing from steps 22 to 26 remains outside the disposable profile.

## 28. Block ads with uBlock Origin Lite (5 minutes)

Use the disposable owner profile from the bundle.

1. Download the latest `uBOLite_<version>.chromium.zip` from
   https://github.com/uBlockOrigin/uBOL-home/releases and check its SHA-256 against
   the digest GitHub shows next to the file (README, "Extensions and ad blocking").
2. Extract it to a new folder outside the bundle.
3. Menu (⋮) → Settings → Extensions → **Add from folder…**, and choose the
   folder that contains `manifest.json`. Read the warning shown with the list.
4. Open a news website you know shows ads (do not sign in) and compare it with the
   same page in your usual browser without an ad blocker.
5. Turn the extension off in the list, reload the page, then turn it on again.
6. Open a private window (Ctrl+Shift+N) and open the same page.

**Pass:** uBlock Origin Lite appears in the list as On; the news page shows clearly fewer ads than without a
blocker; with the extension off the ads return; the private window shows the ads
(extensions never run there) and its Extensions section says so. Note the site you
used. Remove the extension afterwards.

## 29. The new layout (6 minutes)

1. Without a mouse, use Tab, Shift+Tab, arrow keys and Enter to reach and use: the
   tabs, + (new tab), back, forward, reload, home, the site-information badge, the
   address field, the bookmark star, Menu (⋮) and every item in it.
2. With the mouse, find each action you used before 0.20: find in page, zoom, print,
   pin, move tab, keep awake, search engine, bookmarks, history, downloads, Privacy &
   security, new window, reopen closed window, private window and Exit.
3. Turn on Narrator (Ctrl+Windows+Enter) and move through the toolbar.
4. Turn on a Windows contrast theme (Settings → Accessibility → Contrast themes), check
   the toolbar, then turn it off.

**Pass:** every action is findable and works; Narrator reads a useful name for every
button, including the icon-only ones; in the contrast theme the selected tab, focus
and all icons stay visible. Report anything you could not find.

## 30. Clean install in a new Windows user account (15 minutes)

This is the clean-machine check for the release candidate build. It uses a separate,
new Windows user account so your own account, browser and profile are not touched.
Creating the account is your decision and your action; Rust Browser and its tests
never create accounts or change system settings.

1. Create a new local standard (not administrator) Windows user account, sign in to
   it once and let Windows finish setting it up.
2. In that account, copy in the release candidate Setup file and its `.sha256` file
   from the bundle, check the SHA-256 as the release notes describe, and run Setup.
   Note any SmartScreen warning and what you clicked.
3. Start Rust Browser from the Start menu. Browse a few websites, open a second tab
   and a second window, add and use a bookmark, then close it and start it again.
4. Uninstall it from Settings → Apps → Installed apps.
5. Sign out, then delete the test account (Settings → Accounts → Other users), which
   also removes its data.

**Pass:** Setup runs without administrator rights; the browser starts, browses and
restores its tabs; if the WebView2 Runtime or Visual C++ Redistributable was missing
in that account, Setup said so clearly; uninstall removes the Start menu entry. Report
the exact SmartScreen text you saw.

When you finish, set your usual default browser back (step 12.3) and uninstall the
validation entry from Apps & Features.

## 31. The shield (4 minutes)

1. With no extension added, click the shield at the end of the address line.
2. Add uBlock Origin Lite as in step 28, open the same news website, and click the
   shield again. Then press Escape.
3. Turn the extension off, reload, and open the shield. Turn it on again.
4. Turn off Settings > Extensions > Count blocked requests, reload the news
   page and open the shield; turn it back on.
5. Open a private window and click its shield.

**Pass:** without an extension the panel says none is added and Rust Browser has no
blocker of its own; with uBlock Origin Lite on, it is listed under "Can block
requests", the shield shows a number and the panel says how many requests were
blocked on this page and what it cannot do (which extension, frames from other sites,
one site); Escape closes it and returns to the shield; the page moves down while the
panel is open and is never covered; turned off, the panel says so; with counting off
the shield says counting is off and shows no number; the private window says
extensions never run there. Note the number and site.

## 32. The library beside a live page (4 minutes)

1. Open a website that plays a video or updates by itself.
2. Press Ctrl+Shift+B, then open History and Downloads from the menu.
3. Keep using the page while the library is open: scroll, click a link.
4. Drag the library's left edge wider and narrower; then Tab to the edge and press
   Left and Right.
5. Open Settings from the menu, then close it.

**Pass:** the page shrinks to the left and keeps playing and responding; nothing is
drawn over it; the width changes and stops at a sensible minimum and maximum; Privacy
& security fills the window and, when closed, the library is back.

## 33. Vertical tabs on and off in two windows (5 minutes)

1. Open a second window (Ctrl+N) with two or three tabs in each.
2. In one window: Menu (⋮) → Settings → Appearance → Show tabs down the
   side.
3. In both windows: select, close, pin and drag tabs in the column; press Ctrl+Tab;
   click a tab and use the Up and Down keys.
4. Open the library (Ctrl+Shift+B) with the column showing.
5. Play a video full screen, then leave full screen.
6. Open a private window (Ctrl+Shift+N).
7. Turn the setting off from a normal window, then open another private window.

**Pass:** both windows change at once each time; each tab in the column is one row
tall; the column, toolbar, page and library never overlap; every tab action works in
the column; full screen gives the video the whole screen and the column returns when
it ends; the private window shows tabs down the side and its
switch cannot be changed there; turning it off brings the tab strip back in both
normal windows, and the new private window has the strip.

## 34. New-tab tiles (3 minutes)

1. On the new-tab page add two favourites: a site you then visit, and one you do not.
2. Visit the first site, then open a new tab.
3. Change Background to each choice in turn, in two themes.

**Pass:** the visited favourite shows its site's icon, the other a letter; every
background is readable with its text; nothing is loaded from the internet by the page.

## 35. The menu with the keyboard, Narrator and a contrast theme (4 minutes)

1. Without a mouse, Tab to Menu (⋮) and press Enter; move through the menu with the
   arrow keys, Tab and Shift+Tab; press Escape.
2. Turn on Narrator and open the menu again.
3. Turn on a Windows contrast theme and open the menu, the shield, the profile button's
   dropdown and the library.

**Pass:** the menu opens and closes with the keyboard and focus returns to ⋮;
Narrator reads each item; in the contrast theme the menu, shield panel, profile
dropdown (with each profile's colored initial) and library are fully visible with
visible focus.

## 36. Window frame and caption buttons (3 minutes)

1. Drag the window by an empty part of the tab strip; double-click it; double-click
   again.
2. Hover the Maximize button and pick a Snap layout; then press Win+Left and Win+Right.
3. Right-click an empty part of the tab strip (or press Alt+Space).
4. Drag the top edge of a restored window, then its left, right and bottom edges and
   a bottom corner (the pointer turns into a resize arrow just outside the window).

**Pass:** dragging moves the window, double-click maximizes and restores, Snap layouts
appear and work, the window menu appears, every edge and corner resizes, and Minimize,
Maximize/Restore and Close sit flush in the top-right corner.

## 37. Dropdowns over a playing video (2 minutes)

1. Play a video (any video site) and open the menu (⋮), the site information badge,
   the shield and the profile button's dropdown in turn.
2. With a dropdown open, click the page.

**Pass:** the video keeps playing and the page is not dimmed while each dropdown is
open; clicking the page closes the dropdown.

## 38. Profiles and the launch picker (8 minutes)

Use the bundle's disposable profile throughout (the launcher sets it).

1. Select the round profile button left of ⋮, then **Add profile**. Settings opens at
   Profiles with an editor; name it "Work", pick a color and choose **Add and open**.
2. In the Work window, sign in to a site or add a bookmark; in the first window, check
   it is not there.
3. In Settings > Profiles of the first window, check Work says "Open in another
   window" and its Delete is unavailable. Close the Work window and reopen Settings.
4. Close every window and start the browser again with the launcher. The "Who's
   browsing?" window appears: choose **Work**, then close it and start again and close
   the picker without choosing.
5. Delete Work from Settings > Profiles and confirm.

**Pass:** each profile keeps its own data; the picker appears in front with every
profile and Add profile, opens the chosen one, and closing it opens nothing; Work can
be deleted only once its windows are closed, and it disappears after confirming.

## 39. Tab menu and middle-click (3 minutes)

1. Open four tabs. Right-click the second tab, then press Shift+F10 on a tab you
   reach with Tab and the arrow keys.
2. From the menu: Duplicate, Pin, Move right, then Close other tabs on one tab, and
   Reopen closed tab.
3. Middle-click a pinned tab and an ordinary tab.

**Pass:** each action acts on the tab you opened the menu on, not the selected one;
pinned tabs survive Close other tabs; middle-click closes both tabs.

## 40. Bookmark menus (4 minutes)

1. Bookmark two pages into a folder on the bookmarks bar (star, then choose the
   folder), and one page straight onto the bar.
2. Right-click the bar bookmark: open it in a new tab, a new window and a private
   window; then rename it with Edit and copy its link into the address field.
3. Right-click the folder: Open all in tabs, Rename, then Delete and confirm.

**Pass:** each action does what it says; Delete asks first and removes the folder
but keeps the bookmarks that were inside it.

## 41. A full-screen video (3 minutes)

1. Maximize the window, play a video and press its full-screen button.
2. Wait five seconds, then press Esc.
3. Repeat from a restored window with tabs down the side and the library open.

**Pass:** the video covers the whole monitor, taskbar included, with no toolbar; for
about four seconds a notice at the top names the site and says to press Esc; Esc
brings back the window as it was, with its tab column and library.

## 42. The blocker's own panel (3 minutes)

Do this with uBlock Origin Lite added (item 28).

1. Open a news site and click the shield.
2. Change the filtering mode for the site, then close the panel by clicking the page.
3. Click the shield twice, then switch tabs with the panel open.
4. Right-click the shield.

**Pass:** uBlock Origin Lite's own panel opens under the shield and acts on the
current page; it closes on a click elsewhere, a second shield click, Escape and a tab
switch; right-click shows the shield's details dropdown.

## 43. The built-in ad blocker on Windows (3 minutes)

Do this in a fresh test profile, without adding an extension yourself.

1. Open a news site and click the shield.
2. Open a private window, open the same site and click the shield there.
3. Turn the built-in blocker off in Settings > Extensions, restart the browser with the
   same launcher, and check Settings > Extensions again.

**Pass:** uBlock Origin's own panel opens under the shield and shows requests blocked
on the page, in the normal and the private window; after it is turned off it stays
off after the restart.

## 44. Address suggestions (3 minutes)

1. Visit two pages of one site, then open a new tab.
2. Type the first letters of the site's name, without `www.`.
3. Press Down, then Enter. In another new tab, type a few letters, then click the page.

**Pass:** the site is completed in the field with the added part selected, and a list
under it shows what Enter does and the matching pages; Down and Enter open the picked
page; what you type stays while the list is open; clicking the page closes the list
and the field shows the page's address.

## 45. The new-tab page (4 minutes)

1. Open a new tab, then Customize, and try each drawn wallpaper with the light and the
   dark theme.
2. Choose **Your picture** with a PNG or JPEG of your own (not over 6 MB), then
   restart with the same launcher.
3. Make the window narrow.

**Pass:** the clock, greeting and date sit above the search; the site tiles and
recent cards fit without overlapping; each wallpaper suits both themes; your picture
is still there after the restart; nothing is cut off in the narrow window.

## 46. The .deb on Ubuntu (8 minutes)

Use the existing Ubuntu VM; do not create a new VM for this.

1. Copy `rust-browser-v<version>-linux-amd64.deb` and its `.sha256` file into the VM,
   run `sha256sum -c` on the `.sha256` file, then
   `sudo apt install ./rust-browser-v<version>-linux-amd64.deb`.
2. Check that `rust-browser --version` prints the candidate's version, then open Rust
   Browser from the applications menu.
3. Load a news site and a video site, click the shield, save a login on a test site,
   then make it the default browser in Settings > System and open a link from another
   app.
4. Remove it with `sudo apt remove rust-browser`.

**Pass:** apt installs it with its dependencies; the launcher has the browser's icon
and New window and New private window; pages and video play (if pages stay blank in
the VM, start it with `WEBKIT_DISABLE_DMABUF_RENDERER=1` and note it); the shield's
per-site switch is there; the login is offered for saving and filled from the key
button; the link opens in the browser; removing it leaves no launcher behind.

## 47. The Arch package (5 minutes, only with an Arch Linux machine)

1. On an up-to-date Arch Linux, run `sha256sum -c` on the package's `.sha256` file,
   then `sudo pacman -U rust-browser-v<version>-arch-x86_64.pkg.tar.zst`.
2. Check `rust-browser --version`, open it from the applications menu and load a page.
3. Remove it with `sudo pacman -R rust-browser-git`.

**Pass:** pacman installs it as `rust-browser-git`, the version matches, the browser
opens from its launcher and shows pages; removing it leaves no launcher behind. Mark
it not tested if no Arch machine is available.

## 48. The own engine's page process under LPAC (3 minutes, from a source checkout)

CI starts page processes under a standard AppContainer only. On a real Windows
machine, in a checkout of the release's commit, run
`cargo test -p rust-browser-page --test page_process` and then
`cargo test -p rust-browser-page --test containers` (without `PAGE_LOCKDOWN`).

**Pass:** every test passes; among them, the page process starts as LPAC, its picture of the
test page matches the engine's own, a picture for an old size is ignored, a file
opened to every app container is caught as a lockdown failure,
`a_lockdown_of_which_any_part_is_missing_keeps_the_page_closed` shows that no page opens
when a part of the lockdown is left out, and
`a_page_process_reaches_no_other_and_writes_nowhere` shows every attack on another
page process, files and the registry refused, and
`just_below_the_limit_a_page_process_stays_and_just_above_it_is_ended` shows the hard
limit of 1 GiB. The tests take up to about 1.5 GiB of memory at a time.

## 49. Own-engine tabs (4 minutes, owner build only)

Public releases leave this out; use the owner build or a source build with
`cargo build -p rust-browser-page` and `cargo build -p rust-browser-network` first.
Step 3 needs the internet.

1. Settings > System: turn on **Own engine (experimental)**. Open Menu > **New
   own engine tab**.
2. Compare the tab with Edge showing `engine/pages/start.html`: a warm off-white
   page with a heading and a card for each of the other test pages. Resize the
   window and switch to another tab and back.
3. Type `example.com` in the address field and press Enter. Then type `rust web browser`
   there, press Enter and press **Search in system engine**. Go back to the first tab and
   press Back twice.
4. Exit and start the browser: the test page tab returns. Turn the switch off,
   exit and start again: the tab is gone and the other tabs are kept.

**Pass:** the page appears within a second, follows the window size without
flicker, the typed address shows the website, the words show "That is not a web address" and
their button searches in a new tab, Back shows the website and then the test page again, and the tab returns
and leaves as described.
The menu item and switch are absent from private windows.

## 50. Import passwords (5 minutes)

Use a disposable profile, and an export from the browser you are switching from.

1. Follow the export steps in Menu (⋮) → Settings → Import → **How to export
   passwords, and what is imported** and note whether the menu names match that browser.
2. Click **Import passwords…** and choose the CSV file.
3. Open a site whose login was imported and choose it under the key button.
4. Import the same file again, then delete the CSV file.

**Pass:** the report counts what was added and skipped, **Save and fill passwords** is
on, the login fills, and the second import adds nothing.

## 51. Passwords list (3 minutes)

Continue in the profile from item 50.

1. Menu (⋮) → Settings → **Passwords**: search for one imported site, then for a
   username.
2. Click **Show** on a row, compare the password with the original browser, then **Hide**.
3. Click **Delete** on a login you do not need and confirm.

**Pass:** the search finds the logins, the password is right and disappears when hidden,
and only the deleted login is gone.

## 52. The Black theme and tab switching (3 minutes)

1. Settings > Appearance: choose **Black**. Look at the tabs, toolbar, menu, Settings
   and the new-tab page, then exit and start again.
2. In Black and in a light theme, switch between two loaded sites, open a new tab, and
   open and close Settings a few times.

**Pass:** every surface of the browser's own interface is pure black, text and the
selected tab stay easy to see, and the theme is kept after the restart. Nothing
flashes white or black between two pages.

## 53. Passwords saved before 0.24 (3 minutes, Windows)

Use a disposable copy of a profile in which 0.23.0 had **Save and fill passwords** on
and saved a login.

1. Start the candidate with that profile and read the notice, then exit and start
   again.
2. Open that login's sign-in page.

**Pass:** the notice that older passwords cannot be moved appears at the first start
only, the old password is not filled, and signing in again offers to save it.

## 54. The own engine's stopped and refusal pages with Narrator (4 minutes, owner build only)

Continue from item 49 with **Own engine (experimental)** on.

1. Open Menu > **New own engine tab**, then turn Narrator on (Ctrl+Win+Enter).
2. In Task Manager > Details, end `rust-browser-page.exe`.
3. Listen, press Tab once, listen again and press Enter.
4. Press Ctrl+L, type `two words`, press Enter, listen, press Tab once and listen again.
   Turn Narrator off.

**Pass:** the tab shows "This test page stopped"; Narrator reads that heading and the
sentence under it, then "Try again, button"; Enter brings the page back. After step 4 it
reads "That is not a web address" and then "Search in system engine, button".

## 55. The own engine's network process under LPAC (3 minutes, from a source checkout)

CI starts it under a standard AppContainer only. On a real Windows machine with an
internet connection, in a checkout of the release's commit, run (without `PAGE_LOCKDOWN`)
`cargo test -p rust-browser-network -- --include-ignored --nocapture`.
Then connect a VPN, if you have one, and run
`cargo test -p rust-browser-network --test certificates -- --ignored --nocapture` again.

**Pass:** every test passes, and at least three servers are listed as
`Err(Certificate(Revoked))` beside `example.com: Ok(200)`. With the VPN, report its name
and what is listed; a failure there is a known limit, not a failed item.

## 56. A proxy set in Windows (3 minutes, from a source checkout)

Automated tests only judge made-up answers of Windows, because they may not change your
settings. In a checkout of the release's commit:

1. Settings > Network & internet > Proxy > Manual proxy setup: note what is there, set
   `127.0.0.1` and port `9`, and turn it on. Websites do not open in other browsers now.
2. Run `cargo test --bin rust-browser the_proxy_of_this_computer_is_seen -- --ignored`.
3. Turn the proxy off again and put back what was there.
4. Run the same command again, now without a proxy.

**Pass:** the test passes in step 2 and fails in step 4 (`left: None`), also with
**Automatically detect settings** on.

## 57. The own engine's menus with Narrator (3 minutes, owner build only)

Continue from item 49 with **Own engine (experimental)** on.

1. Open Menu > **New own engine tab**, then right-click a link and an empty place.
2. Middle-click a link, and click another with Ctrl held.
3. Click an empty place, turn Narrator on (Ctrl+Win+Enter) and press the Menu key or
   Shift+F10. Press Down a few times, then Escape, then Page Down. Turn Narrator off.

**Pass:** each menu opens at the pointer; a link's offers to open it in a new tab and to copy
its address, the page's Back, Forward and Reload. Step 2 opens two tabs behind the page.
Narrator reads "Page menu" and each item, and after Escape the page scrolls.

## 58. Into the own engine and back out (3 minutes, owner build only)

Continue from item 57, with the internet. The automated test chooses from WebView2's menu without opening it.

1. Open `https://example.com` in an ordinary tab. Right-click its link, then an empty place,
   then the tab itself, and choose the own engine's item each time.
2. In one of the new tabs, click **Own engine** beside the lock and choose **Open in system
   engine**.
3. Press Ctrl+P in an own-engine tab that shows a test page.

**Pass:** the items read "Open link in own engine", "Open page in own engine" and "Open in own
engine", and each opens a new tab in front with that page in the own engine.
Step 2 opens the page in a new ordinary tab. Step 3 says that printing is not available yet.
The first tab never changes.

## 59. Find in an own-engine page (3 minutes, owner build only)

Continue from item 58, on the Article test page, with Narrator on for step 2.

1. Press Ctrl+F, type `the`, and press Enter a few times and Shift+Enter once.
2. Listen to what Narrator says while you type and after Enter.
3. Click the page, scroll with the wheel, press F3, look at another tab and come back.
4. Press Escape.

**Pass:** every match is yellow and the current one orange, and the page scrolls to it. Narrator
names the field and reads the count. The bar stays open through step 3 and is there again
with its words. Escape closes it and leaves the last match marked.

## Reporting

Report every item as pass, fail or not tested, with the exact version/commit
and executable SHA-256 from the bundle's `owner.json`. For the v0.24.0 candidate,
items 1 to 4, 12 to 14, 22 to 25, 30, 46, 48 and 50 to 53 matter most (the v0.22.0 candidate's
checks passed; the v0.21.0 candidate passed every item on bundle `o-656195c3`). The historical 2026-11-10 report covered only items 1 to 8
on bundle o-d8ee96f5, not the new items or a later candidate.
For a failure, include one sentence about what happened. Share only screenshots
without credentials, private messages, meeting links or other sensitive data.
Leave unavailable IME/monitor/device checks as not tested. These owner checks have
not been completed merely because the automated suites passed.
