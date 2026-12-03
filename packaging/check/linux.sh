#!/bin/bash
# Checks the Linux release the way a person meets it: installs the Debian package with apt, looks
# for what it should have put in place, starts Vireo on a display and shows it a small project, a
# page in the browser tab and the web page of an extension, takes a picture after each, removes
# the package, then does the same with the archive and its install.sh.
#
#   linux.sh <folder with the files of the release> <version> <output folder>
#
# Needs a Debian-based system with sudo. It starts Xvfb, and a headless Sway for a run under
# Wayland, itself. Anything that is not as it should be stops the script with a message.

set -euo pipefail

dist=$(cd "$1" && pwd)
version=$2
out=$3
mkdir -p "$out"
out=$(cd "$out" && pwd)
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=${RUNNER_TEMP:-$(mktemp -d)}/package-check
mkdir -p "$work"
port=8123

step() { echo "::group::$*"; }
end() { echo "::endgroup::"; }
ok() { echo "ok: $*"; }
fail() { echo "::error::$*"; exit 1; }

# `apt_get <arguments...>` runs apt-get as root, waiting a while for the package database when the
# system is updating itself, retrying downloads, and giving up with an error instead of hanging
# until the job's time runs out. The error goes to the log even where apt's output is silenced.
exec 3>&1
apt_get() {
    timeout 15m sudo apt-get -o DPkg::Lock::Timeout=300 -o Acquire::Retries=3 \
        -o Acquire::http::Timeout=60 -o Acquire::https::Timeout=60 "$@" || {
        echo "::error::apt-get $* did not finish" >&3
        exit 1
    }
}

# `check <message> <command...>` runs the command and fails with the message when it does not.
check() {
    local message=$1
    shift
    if "$@"; then ok "$message"; else fail "$message"; fi
}

# `wait_for_log <log> <pattern> [seconds]` waits until the log has a line with the pattern, for at
# most the given time (30 seconds by default). A runner that is slow is no failure; something that
# never comes is, and the check that follows says so.
wait_for_log() {
    local log=$1 pattern=$2 seconds=${3:-30}
    for _ in $(seq $((seconds * 2))); do
        if grep -q "$pattern" "$log"; then return 0; fi
        sleep 0.5
    done
    return 1
}

# What `<program> --version` says.
version_of() { "$1" --version; }

# --- The displays --------------------------------------------------------------------------------

# An X server that draws to memory.
display_pid=
x11_display=:99
start_display() {
    Xvfb "$x11_display" -screen 0 1600x1000x24 -nolisten tcp >"$out/xvfb.log" 2>&1 &
    display_pid=$!
    for _ in $(seq 50); do
        if DISPLAY=$x11_display xdpyinfo >/dev/null 2>&1; then return; fi
        sleep 0.2
    done
    fail "the X display did not start"
}

# A Wayland compositor that draws to memory, for the run that is not on X11. Sway has the seat
# that programs ask a compositor for even where there is no keyboard or mouse; Weston has none
# there, and a program that needs one stops.
compositor_pid=
wayland_socket=
start_wayland() {
    export XDG_RUNTIME_DIR="$work/runtime"
    mkdir -p "$XDG_RUNTIME_DIR"
    chmod 700 "$XDG_RUNTIME_DIR"
    cat >"$work/sway.conf" <<'CONF'
output HEADLESS-1 mode 1600x1000
default_border none
focus_follows_mouse no
CONF
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
        sway --unsupported-gpu --config "$work/sway.conf" >"$out/sway.log" 2>&1 &
    compositor_pid=$!
    for _ in $(seq 100); do
        wayland_socket=$(cd "$XDG_RUNTIME_DIR" && ls -d wayland-* 2>/dev/null | grep -v '[.]lock$' | head -1 || true)
        if [ -n "$wayland_socket" ] && [ -S "$XDG_RUNTIME_DIR/$wayland_socket" ]; then return; fi
        sleep 0.2
    done
    cat "$out/sway.log"
    fail "the Wayland compositor did not start"
}

# The kind of display the run being made draws on: x11 or wayland.
session=x11

# A picture of the whole display.
shot() {
    if [ "$session" = x11 ]; then
        DISPLAY=$x11_display import -window root "$1"
        return
    fi
    WAYLAND_DISPLAY=$wayland_socket grim "$1" || echo "::warning::no picture of the Wayland session was taken"
}

# Waits until the program says it is ready, which it does once its first window has been drawn.
wait_ready() {
    local pid=$1 log=$2
    for _ in $(seq 180); do
        kill -0 "$pid" 2>/dev/null || fail "Vireo ended before it showed a window"
        if grep -q 'ready in' "$log"; then return; fi
        sleep 0.5
    done
    fail "Vireo was not ready within 90 seconds"
}

# --- One run ---------------------------------------------------------------------------------------

# `smoke <label> <program> [x11|wayland] [first-run]` starts the program on a fresh project and configuration,
# shows it a file, a page and the pages of two extensions, and keeps a picture after each. Another
# launch of the same program hands each of them over, as the person's terminal does. The pages are
# drawn by the program itself from what WebKitGTK paints off screen, so they show in the pictures
# under X11 and under Wayland alike.
smoke() {
    local label=$1 program=$2
    session=${3:-x11}
    step "Run $label"
    local box="$work/$label" logs="$out/$label"
    rm -rf "$box"
    mkdir -p "$box/config/extensions" "$logs"
    cp -r "$repo/packaging/check/project" "$box/project"
    cp -r "$repo/examples/extensions/kanban" "$box/config/extensions/vireo.kanban"
    cp -r "$repo/packaging/check/extensions/web-chart" "$box/config/extensions/check.web-chart"
    # A person's first run opens the welcome that asks for a look; every other run has said which.
    if [ "${4:-}" != first-run ]; then echo '{}' >"$box/config/onboarding.json"; fi

    python3 -m http.server "$port" --bind 127.0.0.1 --directory "$box/project/site" >/dev/null 2>&1 &
    local server=$!
    export VIREO_CONFIG_DIR="$box/config" VIREO_LOG=debug
    if [ "$session" = wayland ]; then
        export WAYLAND_DISPLAY=$wayland_socket
        unset DISPLAY
    else
        unset WAYLAND_DISPLAY
        export DISPLAY=$x11_display
    fi
    # The log of the program is on its standard output.
    "$program" "$box/project" >"$logs/stdout.log" 2>"$logs/stderr.log" &
    local pid=$!
    # What is left running or written is kept, however this ends.
    finish() {
        kill "$pid" "$server" 2>/dev/null || true
        for name in sessions.log crash.log; do
            if [ -f "$box/config/$name" ]; then cp "$box/config/$name" "$logs/"; fi
        done
        unset VIREO_CONFIG_DIR VIREO_LOG WAYLAND_DISPLAY
        session=x11
    }
    trap finish EXIT

    wait_ready "$pid" "$logs/stdout.log"
    sleep 6
    shot "$logs/1-folder.png"
    check "$label shows its window and stays running" kill -0 "$pid"
    if [ "${4:-}" = first-run ]; then
        finish
        trap - EXIT
        end
        return
    fi

    "$program" "$box/project/src/main.rs"
    sleep 4
    shot "$logs/2-editor.png"
    check "$label is still running after a file was handed to it" kill -0 "$pid"
    check "$label was handed the file by another launch" grep -q 'handed 1 path' "$box/config/sessions.log"

    "$program" "http://127.0.0.1:$port/index.html"
    sleep 6
    shot "$logs/3-browser.png"
    check "$label is still running with a page in the browser tab" kill -0 "$pid"

    "$program" "$box/project/launches.chart.json"
    # The page asks its script for the chart and draws what it gets, which the script logs. The
    # picture is taken once that is done, or after the time that is given for it.
    wait_for_log "$logs/stdout.log" 'web chart drew 6 bars' || true
    sleep 2
    shot "$logs/4-web-extension.png"
    check "$label is still running with the web page of an extension" kill -0 "$pid"

    "$program" "$box/project/welcome.board.json"
    sleep 4
    shot "$logs/5-board.png"
    check "$label is still running with the page of an extension" kill -0 "$pid"

    check "the web page of the extension drew its chart and told the script" \
        grep -q 'web chart drew 6 bars' "$logs/stdout.log"
    # The program has an empty crash.log ready while it runs, and takes it away when it ends on
    # its own; one with something in it is a crash.
    check "$label has written nothing to crash.log" test ! -s "$box/config/crash.log"

    kill -TERM "$pid"
    for _ in $(seq 40); do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.5
    done
    check "$label quits when asked to" test ! -d "/proc/$pid"
    check "$label wrote nothing to crash.log while it quit" test ! -s "$box/config/crash.log"
    finish
    trap - EXIT
    end
}

# --- The Debian package ------------------------------------------------------------------------------

deb="$dist/Vireo-$version-amd64.deb"
check "the package $deb was built" test -f "$deb"

step "Package"
apt_get update -qq
apt_get install --yes --no-install-recommends -qq lintian desktop-file-utils >/dev/null
dpkg-deb --info "$deb"
# Lintian speaks of what a package manager and a distribution care about. What it flags is kept
# as a report; an error stops the check.
lintian --info --display-info --no-tag-display-limit "$deb" | tee "$out/lintian.txt" || true
if grep -q '^E:' "$out/lintian.txt"; then fail "lintian reports errors"; fi
end

step "Install the package with apt"
apt_get install --yes "$deb"
check "the program is in /usr/bin" test -x /usr/bin/vireo
check "the desktop entry is installed" test -f /usr/share/applications/vireo.desktop
check "the desktop entry is valid" desktop-file-validate /usr/share/applications/vireo.desktop
for size in 16 24 32 48 64 128 256 512; do
    check "the ${size}px icon is installed" test -f "/usr/share/icons/hicolor/${size}x${size}/apps/vireo.png"
done
check "the scalable icon is installed" test -f /usr/share/icons/hicolor/scalable/apps/vireo.svg
check "the licenses are installed" test -f /usr/share/doc/vireo/THIRD-PARTY-LICENSES.html
check "the copyright file is installed" test -f /usr/share/doc/vireo/copyright
check "the changelog is installed" test -f /usr/share/doc/vireo/changelog.gz
check "the manual page is installed" test -f /usr/share/man/man1/vireo.1.gz
check "the program knows it came from a package" grep -qx deb /usr/lib/vireo/packaged-by
check "WebKitGTK came with the package" dpkg -s libwebkit2gtk-4.1-0
said=$(version_of vireo)
check "vireo --version says Vireo $version (it said '$said')" test "$said" = "Vireo $version"
# Nothing the program is linked to is missing.
if ldd /usr/bin/vireo | grep -q 'not found'; then
    ldd /usr/bin/vireo
    fail "the program is linked to libraries that are not installed"
fi
apt_get install --yes --no-install-recommends -qq xvfb imagemagick x11-utils python3 sway grim >/dev/null
end

start_display
smoke first-run /usr/bin/vireo x11 first-run
smoke deb /usr/bin/vireo
start_wayland
smoke deb-wayland /usr/bin/vireo wayland

step "Remove the package"
apt_get remove --yes vireo
check "the program is gone" test ! -e /usr/bin/vireo
check "the desktop entry is gone" test ! -e /usr/share/applications/vireo.desktop
check "the icons are gone" test ! -e /usr/share/icons/hicolor/256x256/apps/vireo.png
check "the folder of the package is gone" test ! -e /usr/lib/vireo
apt_get purge --yes vireo
end

# --- The archive ---------------------------------------------------------------------------------------

archive="$dist/Vireo-$version-x86_64-linux.tar.gz"
check "the archive $archive was built" test -f "$archive"

step "Install the archive"
unpacked="$work/archive-files"
rm -rf "$unpacked"
mkdir -p "$unpacked"
tar -xzf "$archive" -C "$unpacked"
folder="$unpacked/Vireo-$version-x86_64-linux"
check "the archive says Vireo $version" test "$(version_of "$folder/vireo")" = "Vireo $version"

home="$work/home"
rm -rf "$home"
mkdir -p "$home"
HOME="$home" "$folder/install.sh"
prefix="$home/.local"
check "the program is installed for the user" test -x "$prefix/bin/vireo"
check "the desktop entry is installed" test -f "$prefix/share/applications/vireo.desktop"
check "the desktop entry is valid" desktop-file-validate "$prefix/share/applications/vireo.desktop"
check "the desktop entry starts the installed program" grep -q "^Exec=\"$prefix/bin/vireo\" %f" "$prefix/share/applications/vireo.desktop"
check "the icons are installed" test -f "$prefix/share/icons/hicolor/256x256/apps/vireo.png"
check "the manual page is installed" test -f "$prefix/share/man/man1/vireo.1"
check "the program knows it came from the archive" grep -qx archive "$prefix/lib/vireo/packaged-by"
check "the installed program says Vireo $version" test "$(version_of "$prefix/bin/vireo")" = "Vireo $version"
end

smoke archive "$prefix/bin/vireo"

step "Remove the archive's install"
HOME="$home" "$folder/install.sh" --uninstall
check "the program is gone" test ! -e "$prefix/bin/vireo"
check "the desktop entry is gone" test ! -e "$prefix/share/applications/vireo.desktop"
check "the icons are gone" test ! -e "$prefix/share/icons/hicolor/256x256/apps/vireo.png"
check "the manual page is gone" test ! -e "$prefix/share/man/man1/vireo.1"
check "the folder of the install is gone" test ! -e "$prefix/lib/vireo"
end

step "Install the archive for everyone"
sudo "$folder/install.sh"
check "the program is in /usr/local/bin" test -x /usr/local/bin/vireo
check "the program says Vireo $version" test "$(version_of /usr/local/bin/vireo)" = "Vireo $version"
sudo "$folder/install.sh" --uninstall
check "the program is gone from /usr/local/bin" test ! -e /usr/local/bin/vireo
end

for process in $display_pid $compositor_pid; do kill "$process" 2>/dev/null || true; done
echo "Every check of the Linux release passed."
