#!/bin/bash
# Checks the macOS release the way a person meets it: opens the disk image, copies the
# application to the Applications folder, looks at its signature and its Info.plist, starts it
# through the system as a double click would, shows it a small project, a page in the browser tab
# and the web page of an extension, and takes a picture after each; then removes it again.
#
#   macos.sh <folder with the files of the release> <version> <arch: arm64 or x64> <output folder>
#
# Runs on a Mac of the architecture it is asked about, with a session that has a screen. Anything
# that is not as it should be stops the script with a message.

set -euo pipefail

dist=$(cd "$1" && pwd)
version=$2
arch=$3
out=$4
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

plist() { plutil -extract "$1" raw -o - "$2"; }

image="$dist/Vireo-$version-macos-$arch.dmg"
zip="$dist/Vireo-$version-macos-$arch.zip"
check "the disk image $image was built" test -f "$image"
check "the zip $zip was built" test -f "$zip"

# --- The disk image --------------------------------------------------------------------------------

step "Disk image"
hdiutil verify "$image"
# What a person sees: the window the Finder opens when the image is double-clicked. The picture is
# kept for whoever looks at the run; the checks below read the files themselves.
open "$image"
for _ in $(seq 30); do
    if [ -d /Volumes/Vireo ]; then break; fi
    sleep 1
done
sleep 8
screencapture -x "$out/disk-image.png" || true
osascript -e 'tell application "Finder" to close every window' >/dev/null 2>&1 || true
hdiutil detach /Volumes/Vireo >/dev/null 2>&1 || true
mounted="$work/volume"
rm -rf "$mounted"
mkdir -p "$mounted"
hdiutil attach "$image" -nobrowse -readonly -mountpoint "$mounted"
trap 'hdiutil detach "$mounted" -force >/dev/null 2>&1 || true' EXIT
ls -la "$mounted"
check "the image holds Vireo.app" test -x "$mounted/Vireo.app/Contents/MacOS/vireo"
check "the image holds the link to Applications" test "$(readlink "$mounted/Applications")" = /Applications
check "the image holds the README" test -f "$mounted/README.txt"
# Where the icons sit and what the window looks like is kept in the image itself.
check "the image has a Finder window layout" test -f "$mounted/.DS_Store"
check "the image has a background for its window" test -n "$(find "$mounted" -maxdepth 1 -name ".background*" 2>/dev/null | head -1)"
check "the image has an icon of its own" test -f "$mounted/.VolumeIcon.icns"
end

step "Copy to Applications"
app=/Applications/Vireo.app
rm -rf "$app"
ditto "$mounted/Vireo.app" "$app"
hdiutil detach "$mounted"
trap - EXIT
check "the application is in /Applications" test -d "$app"
end

step "The bundle"
contents="$app/Contents"
plutil -lint "$contents/Info.plist"
check "the bundle says it is version $version" test "$(plist CFBundleShortVersionString "$contents/Info.plist")" = "$version"
check "the bundle names its program" test "$(plist CFBundleExecutable "$contents/Info.plist")" = vireo
check "the bundle has an identifier" test -n "$(plist CFBundleIdentifier "$contents/Info.plist")"
check "the bundle has its icon" test -f "$contents/Resources/$(plist CFBundleIconFile "$contents/Info.plist").icns"
check "the bundle holds the licenses" test -f "$contents/Resources/THIRD-PARTY-LICENSES.html"
file "$contents/MacOS/vireo"
case $arch in
    arm64) expected=arm64 ;;
    x64) expected=x86_64 ;;
esac
check "the program is built for $expected" test "$(lipo -archs "$contents/MacOS/vireo")" = "$expected"

# The signature that lets a program of Apple silicon run at all, and that seals the bundle.
codesign --verify --deep --strict --verbose=2 "$app"
codesign --display --verbose=2 "$app" 2>&1 | tee "$out/codesign.txt"
check "the bundle is signed ad hoc" grep -q 'Signature=adhoc' "$out/codesign.txt"
check "the signature seals the bundle's files" grep -q 'Sealed Resources' "$out/codesign.txt"
# Gatekeeper refuses what is not notarized; this only records what it says.
spctl --assess --type execute --verbose=2 "$app" 2>&1 | tee "$out/spctl.txt" || true

said=$("$contents/MacOS/vireo" --version)
check "the program says Vireo $version (it said '$said')" test "$said" = "Vireo $version"
end

# --- A run -------------------------------------------------------------------------------------------

step "Run"
box="$work/run"
logs="$out/run"
rm -rf "$box"
mkdir -p "$box/config/extensions" "$logs"
cp -r "$repo/packaging/check/project" "$box/project"
cp -r "$repo/examples/extensions/kanban" "$box/config/extensions/vireo.kanban"
cp -r "$repo/packaging/check/extensions/web-chart" "$box/config/extensions/check.web-chart"
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$box/project/site" >/dev/null 2>&1 &
server=$!
program="$contents/MacOS/vireo"

# A person's first run opens the welcome that asks for a look: a picture of it, then the program is
# closed and the run that follows has said which look it wants.
open -n -a "$app" --env VIREO_CONFIG_DIR="$box/config" --env VIREO_LOG=debug \
    --stdout "$logs/first-run-stdout.log" --stderr "$logs/first-run-stderr.log" --args "$box/project"
for _ in $(seq 120); do
    if [ -n "$(pgrep -f "$program" | head -1 || true)" ]; then break; fi
    sleep 0.5
done
sleep 10
screencapture -x "$logs/0-first-run.png"
osascript -e 'tell application "Vireo" to quit' || true
for _ in $(seq 40); do
    if [ -z "$(pgrep -f "$program" | head -1 || true)" ]; then break; fi
    sleep 0.5
done
check "the first run quits when asked to" test -z "$(pgrep -f "$program" | head -1 || true)"
echo '{}' >"$box/config/onboarding.json"

pid_of_app() { pgrep -f "$contents/MacOS/vireo" | head -1 || true; }
finish() {
    kill "$server" 2>/dev/null || true
    local pid
    pid=$(pid_of_app)
    if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; fi
    for name in sessions.log crash.log; do
        if [ -f "$box/config/$name" ]; then cp "$box/config/$name" "$logs/"; fi
    done
}
trap finish EXIT

shot() { screencapture -x "$1"; }

# Through the system, as a double click starts it; it does not hand the program the variables of
# this shell, so they are given to it.
open -n -a "$app" --env VIREO_CONFIG_DIR="$box/config" --env VIREO_LOG=debug \
    --stdout "$logs/stdout.log" --stderr "$logs/stderr.log" --args "$box/project"
pid=
for _ in $(seq 120); do
    pid=$(pid_of_app)
    if [ -n "$pid" ]; then break; fi
    sleep 0.5
done
check "the system started the program" test -n "$pid"
sleep 10
shot "$logs/1-folder.png"
check "Vireo shows its window and stays running" kill -0 "$pid"

# What the `vireo` command does: starts the program of the bundle, which hands the request over.
export VIREO_CONFIG_DIR="$box/config"
"$program" "$box/project/src/main.rs"
sleep 4
shot "$logs/2-editor.png"
check "Vireo is still running after a file was handed to it" kill -0 "$pid"
check "Vireo was handed the file by another launch" grep -q 'handed 1 path' "$box/config/sessions.log"

"$program" "http://127.0.0.1:$port/index.html"
sleep 6
shot "$logs/3-browser.png"
check "Vireo is still running with a page in the browser tab" kill -0 "$pid"

"$program" "$box/project/launches.chart.json"
# The page asks its script for the chart and draws what it gets, which the script logs. The
# picture is taken once that is done, or after the time that is given for it.
wait_for_log "$logs/stdout.log" 'web chart drew 6 bars' || true
sleep 2
shot "$logs/4-web-extension.png"
check "Vireo is still running with the web page of an extension" kill -0 "$pid"

"$program" "$box/project/welcome.board.json"
sleep 4
shot "$logs/5-board.png"
check "Vireo is still running with the page of an extension" kill -0 "$pid"

check "the web page of the extension drew its chart and told the script" \
    grep -q 'web chart drew 6 bars' "$logs/stdout.log"
# The program has an empty crash.log ready while it runs, and takes it away when it ends on its
# own; one with something in it is a crash.
check "Vireo has written nothing to crash.log" test ! -s "$box/config/crash.log"

# Quit as the Quit menu does, through the system.
osascript -e 'tell application "Vireo" to quit' || true
for _ in $(seq 40); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.5
done
check "Vireo quits when asked to" test -z "$(pid_of_app)"
check "Vireo left no crash.log" test ! -e "$box/config/crash.log"
finish
trap - EXIT
end

step "Remove"
rm -rf "$app"
check "the application is gone" test ! -e "$app"
end

echo "Every check of the macOS release passed."
