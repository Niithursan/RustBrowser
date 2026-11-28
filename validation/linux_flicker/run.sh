#!/bin/bash
# Flicker check for the Linux build (WebKitGTK through wry on X11).
#
# Runs the debug build under Xvfb with Openbox, opens two solid-colour pages and
# reads screen pixels under the page area in a tight loop (grab.c) while it
# switches tabs, opens and closes a new tab and opens, closes and reopens
# History. Any read showing neither the view before nor the view after fails
# the step. Run it in the Linux build image (see AGENTS.md), with the
# repository at /src and a built /target/debug/rust-browser:
#
#   docker run --rm -v <repo>:/src -v rb-target:/target -e CARGO_TARGET_DIR=/target \
#     -w /src rust-browser-linux bash validation/linux_flicker/run.sh
#
# Needs gcc, libx11-dev, Xvfb, openbox, xdotool, python3 and dbus-run-session.
set -u
here=$(cd "$(dirname "$0")" && pwd)
export DISPLAY=:99 RUST_BROWSER_PROFILE=/tmp/flicker-profile NO_AT_BRIDGE=1
gcc -O2 -o /tmp/grab "$here/grab.c" -lX11 || exit 2
Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 1
openbox >/dev/null 2>&1 &
(cd "$here/site" && exec python3 -m http.server 8000 >/dev/null 2>&1) &
sleep 1
dbus-run-session -- "${CARGO_TARGET_DIR:-target}/debug/rust-browser" \
    http://127.0.0.1:8000/red.html http://127.0.0.1:8000/blue.html >/tmp/flicker-browser.log 2>&1 &
sleep 8
window=$(xdotool search --onlyvisible --class rust-browser | head -1)
[ -z "$window" ] && window=$(xdotool getactivewindow)
eval "$(xdotool getwindowgeometry --shell "$window")"
# Keys reach the browser only once it has the keyboard.
xdotool mousemove $((X + WIDTH / 2)) $((Y + HEIGHT * 6 / 10)) click 1
sleep 1
# Away from text on the new-tab page and its clock.
points="$((X + WIDTH / 4)) $((Y + HEIGHT * 95 / 100)) $((X + WIDTH / 10)) $((Y + HEIGHT * 9 / 10)) $((X + WIDTH * 9 / 10)) $((Y + HEIGHT * 9 / 10))"
failed=0
step() {
    /tmp/grab 1500 $points >/tmp/flicker-$1.txt &
    local grab=$!
    sleep 0.1
    xdotool key --clearmodifiers "$2"
    wait $grab
    python3 "$here/flicker.py" "$1" /tmp/flicker-$1.txt ${3:-} || failed=1
    sleep 0.8
}
# The launch opens the new-tab page, red and blue; blue is selected.
step to-red ctrl+2 --changes
step to-blue ctrl+3 --changes
step to-red-again ctrl+2 --changes
step to-blue-again ctrl+3 --changes
step newtab ctrl+t --changes
step close-newtab ctrl+w --changes
step history ctrl+h
step history-close ctrl+shift+b
step history-again ctrl+h
pkill -f rust-browser
pkill -f http.server
pkill openbox
pkill Xvfb
[ $failed = 0 ] && echo "No flicker." || echo "Flicker seen."
exit $failed
