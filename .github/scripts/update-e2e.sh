#!/usr/bin/env bash
# End-to-end test of updating Vireo, for one way of being installed.
#
#   update-e2e.sh <mode> <old-version> <new-version> <old-dist> <new-dist>
#
# <mode> is windows-installer, windows-portable, linux-deb, linux-archive or
# macos-app. <old-dist> and <new-dist> are the `dist` folders that
# `cargo xtask dist --version <version>` made for the two versions; the program
# of both was built with the public half of a throwaway key, and the feed in
# <new-dist> is signed with the private half (see update-check.yml).
#
# The test installs the old version the way a person does, serves a feed from
# this machine, and checks that:
#   - a download that is damaged, truncated or signed wrongly is refused, with
#     the old version still installed and the settings untouched;
#   - `vireo update --check` reports the newer version, and `vireo update`
#     installs it, so that `vireo --version` says the new one (on Windows through the
#     console launcher in `bin`, as a terminal runs them, so that the output and the exit
#     codes are those a script reads);
#   - the settings are as they were, and the new version starts;
#   - a second `vireo update` finds nothing to do.
#
# Everything it writes is under $RUNNER_TEMP (or /tmp), apart from the install
# itself, which is where a person's install would be.

set -euo pipefail

mode=${1:?mode}
old=${2:?old version}
new=${3:?new version}
old_dist=${4:?folder of the old build}
new_dist=${5:?folder of the new build}

export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'

root=${RUNNER_TEMP:-/tmp}
if command -v cygpath >/dev/null 2>&1; then root=$(cygpath -m "$root"); fi
work=$root/update-e2e-$mode
rm -rf "$work"
mkdir -p "$work"
port=${E2E_PORT:-8765}
site=$work/site
config=$work/config
base=http://127.0.0.1:$port
# The settings and a file of the person's, which no update may touch.
export VIREO_CONFIG_DIR=$(command -v cygpath >/dev/null 2>&1 && cygpath -w "$config" || echo "$config")

python=$(command -v python3 || command -v python)

# macOS has no `timeout`: the step of the workflow has its own limit there.
if ! command -v timeout >/dev/null 2>&1; then
    timeout() {
        shift
        "$@"
    }
fi

step() { printf '\n==> %s\n' "$*"; }
fail() { printf '::error::%s\n' "$*" >&2; exit 1; }

# --- how a copy is installed, and where its program is ----------------------

exe=
# What a terminal runs for `vireo`: on Windows the console launcher in `bin`, since the program
# is a window program whose output a shell does not read, and the program elsewhere.
cli=
case $mode in
    windows-installer)
        install_dir=${E2E_INSTALL_DIR:-$(cygpath -u "$LOCALAPPDATA")/Programs/Vireo}
        exe=$install_dir/vireo.exe
        cli=$install_dir/bin/vireo.exe
        ;;
    windows-portable)
        exe=$work/portable/vireo.exe
        cli=$work/portable/bin/vireo.exe
        ;;
    linux-deb) exe=/usr/bin/vireo ;;
    linux-archive) exe=$work/prefix/bin/vireo ;;
    macos-app) exe=$HOME/Applications/Vireo.app/Contents/MacOS/vireo ;;
    *) fail "unknown mode $mode" ;;
esac
cli=${cli:-$exe}

install_old() {
    case $mode in
        windows-installer)
            local setup="$old_dist/Vireo-Setup-$old-x64.exe" args=(/VERYSILENT /SUPPRESSMSGBOXES /NORESTART)
            if [ -n "${E2E_INSTALL_DIR:-}" ]; then
                args+=("/DIR=$(cygpath -w "$E2E_INSTALL_DIR")" '/TASKS=')
            fi
            [ -f "$setup" ] || fail "$setup is missing"
            "$setup" "${args[@]}"
            ;;
        windows-portable)
            mkdir -p "$work/portable"
            "$python" -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
                "$(native "$old_dist/Vireo-$old-x64-portable.zip")" "$(command -v cygpath >/dev/null 2>&1 && cygpath -w "$work/portable" || echo "$work/portable")"
            ;;
        linux-deb)
            sudo apt-get install --yes "$old_dist/Vireo-$old-amd64.deb"
            ;;
        linux-archive)
            tar -xzf "$old_dist/Vireo-$old-x86_64-linux.tar.gz" -C "$work"
            "$work/Vireo-$old-x86_64-linux/install.sh" --prefix "$work/prefix"
            ;;
        macos-app)
            local image="$old_dist/Vireo-$old-macos-arm64.dmg" mount="$work/dmg"
            mkdir -p "$mount" "$HOME/Applications"
            hdiutil attach "$image" -nobrowse -readonly -mountpoint "$mount"
            cp -R "$mount/Vireo.app" "$HOME/Applications/"
            hdiutil detach "$mount"
            ;;
    esac
}

uninstall() {
    case $mode in
        windows-installer)
            timeout 300 "$(dirname "$exe")/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART || true
            ;;
        linux-deb) sudo apt-get remove --yes vireo || true ;;
        *) ;;
    esac
}

# --- what is looked at -------------------------------------------------------

version_of() { timeout 60 "$cli" --version 2>/dev/null | tr -d '\r'; }

# Runs a program with a time limit, its output in a file rather than a pipe, so that nothing it
# starts and leaves running (the program started again after an update) can hold this script up;
# sets $code and $said.
run_limited() {
    local seconds=$1 out=$work/last-output.txt
    shift
    set +e
    timeout "$seconds" "$@" >"$out" 2>&1
    code=$?
    set -e
    said=$(cat "$out")
}

# The names and contents of the files in the folders and files given, as one digest.
tree() {
    "$python" -I -c '
import hashlib, os, sys
digest = hashlib.sha256()
for top in sys.argv[1:]:
    paths = [top] if os.path.isfile(top) else sorted(
        os.path.join(folder, name) for folder, _, names in os.walk(top) for name in names
    )
    for path in paths:
        digest.update(os.path.relpath(path, os.path.dirname(top)).replace(os.sep, "/").encode())
        digest.update(hashlib.sha256(open(path, "rb").read()).digest())
print(digest.hexdigest())
' "$@"
}

# The native form of a path, for what is not a program of the shell.
native() { if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }

config_digest() { tree "$(native "$config")"; }

# The folder an update puts its files in, and what it holds.
swap_dir() {
    case $mode in
        windows-portable) echo "$work/portable" ;;
        linux-archive) echo "$work/prefix/bin" ;;
        macos-app) echo "$HOME/Applications" ;;
        *) echo "" ;;
    esac
}

# What the copy holds, for the copies that are replaced in place.
install_snapshot() {
    case $mode in
        windows-portable) tree "$(native "$work/portable")" ;;
        linux-archive) tree "$work/prefix" ;;
        macos-app) tree "$HOME/Applications/Vireo.app" ;;
        linux-deb) echo "$(dpkg-query --show --showformat='${Version}' vireo) $(tree "$exe")" ;;
        windows-installer) tree "$(native "$(dirname "$exe")")" ;;
    esac
}

# Runs `vireo update` with the arguments; sets $code and $said.
update() {
    local feed=$1
    shift
    VIREO_UPDATE_PRIVILEGE=sudo run_limited 600 "$cli" update --feed-url "$base/$feed/feed-2.json" "$@"
    printf '%s\n' "$said"
    printf '(exit code %s)\n' "$code"
}

expect_code() {
    [ "$code" -eq "$1" ] || fail "vireo update ended with $code, not $1: $said"
}

# --- the site the feed is served from ------------------------------------------

make_site() {
    mkdir -p "$site/good"
    cp "$new_dist"/feed-2.json "$new_dist"/feed.json "$site/good/"
    # Only the files that this system downloads.
    for file in "$new_dist"/Vireo-*"$new"*; do
        case $file in
            *-symbols.zip) ;;
            *.dmg) ;;
            *) cp "$file" "$site/good/" ;;
        esac
    done
    local asset
    asset=$("$python" -I - "$site/good/feed-2.json" <<'PY'
import json, platform, sys
feed = json.load(open(sys.argv[1]))
system = {"Windows": "windows", "Linux": "linux", "Darwin": "macos"}[platform.system()]
for asset in feed["releases"][0]["assets"]:
    if asset["platform"].startswith(system):
        print(asset["kind"], asset["url"])
PY
    )
    printf 'the feed lists for this system:\n%s\n' "$asset"

    # One byte of the download changed: the digest does not match.
    cp -R "$site/good" "$site/bad-digest"
    # Half of the download: the server stops before the size the feed says.
    cp -R "$site/good" "$site/truncated"
    # The signature of the file is not the release key's.
    cp -R "$site/good" "$site/bad-signature"
    "$python" -I - "$site" <<'PY'
import json, os, sys
site = sys.argv[1]
feed = json.load(open(os.path.join(site, "good", "feed-2.json")))
names = [a["url"] for a in feed["releases"][0]["assets"]]
for name in names:
    path = os.path.join(site, "bad-digest", name)
    if not os.path.isfile(path):
        continue
    data = bytearray(open(path, "rb").read())
    data[len(data) // 2] ^= 0xFF
    open(path, "wb").write(data)
    path = os.path.join(site, "truncated", name)
    data = open(path, "rb").read()
    open(path, "wb").write(data[: len(data) // 2])
path = os.path.join(site, "bad-signature", "feed-2.json")
for asset in feed["releases"][0]["assets"]:
    first = asset["signature"][0]
    asset["signature"] = ("1" if first == "0" else "0") + asset["signature"][1:]
json.dump(feed, open(path, "w"))
PY
}

serve() {
    (cd "$site" && exec "$python" -I -m http.server "$port" --bind 127.0.0.1 >"$work/server.log" 2>&1) &
    server=$!
    trap 'kill "$server" 2>/dev/null || true' EXIT
    for _ in $(seq 1 50); do
        if curl -fsS "$base/good/feed-2.json" >/dev/null 2>&1; then return; fi
        sleep 0.2
    done
    fail "the feed server did not start"
}

# Waits for the new version to be in place: where a program in use cannot be
# replaced, the installation finishes a moment after the command ends.
wait_for_new() {
    for _ in $(seq 1 90); do
        if [ "$(version_of || true)" = "Vireo $new" ]; then return; fi
        sleep 2
    done
    fail "the installed version is $(version_of || echo unknown), not $new"
}

# --- the test ------------------------------------------------------------------

step "installing $old as a person does ($mode)"
install_old
[ -f "$exe" ] || fail "$exe is not there after the installation"
[ -f "$cli" ] || fail "$cli is not there after the installation"
[ "$(version_of)" = "Vireo $old" ] || fail "the installed copy says '$(version_of)', not 'Vireo $old'"

mkdir -p "$config"
printf '{ "update": { "channel": "preview" } }\n' >"$config/settings.json"
printf 'a file of the person\n' >"$config/canary.txt"
settings_before=$(tree "$(native "$config/settings.json")" "$(native "$config/canary.txt")")
config_before=$(config_digest)
installed_before=$(install_snapshot)

make_site
serve

step "a stable channel is never offered a pre-release"
update good --channel stable
expect_code 0
case $said in *"up to date"*) ;; *) fail "expected 'up to date': $said" ;; esac

for refused in bad-digest truncated bad-signature; do
    step "a download that is $refused is refused"
    update "$refused"
    expect_code 1
    case $said in *"as it was"*) ;; *) fail "the failure does not say the copy is as it was: $said" ;; esac
    [ "$(version_of)" = "Vireo $old" ] || fail "the version changed after $refused"
    [ "$(install_snapshot)" = "$installed_before" ] || fail "the files of the install changed after $refused"
    [ "$(config_digest)" = "$config_before" ] || fail "the settings changed after $refused"
done

step "checking for an update"
update good --check
expect_code 10
case $said in *"Vireo $new is available"*) ;; *) fail "the newer version is not announced: $said" ;; esac

step "updating"
update good
expect_code 0
wait_for_new
[ -e "$config/update.log" ] && fail "the update says it failed: $(cat "$config/update.log")"

step "what is left"
[ "$(config_digest)" = "$config_before" ] || fail "the settings changed by the update"
[ "$(tree "$(native "$config/settings.json")" "$(native "$config/canary.txt")")" = "$settings_before" ] || fail "the settings changed"
case $mode in
    windows-installer)
        [ -f "$(dirname "$exe")/unins000.exe" ] || fail "the uninstaller is gone"
        [ -f "$cli" ] || fail "the vireo command is gone"
        [ ! -e "$(dirname "$cli")/vireo.cmd" ] || fail "the batch file of an earlier release is back"
        ;;
    windows-portable)
        [ -f "$work/portable/vireo.portable" ] || fail "the portable marker is gone"
        [ -f "$cli" ] || fail "the vireo command is gone"
        ;;
    linux-deb)
        [ "$(cat /usr/lib/vireo/packaged-by)" = deb ] || fail "the package no longer says it is a deb"
        # Debian orders a pre-release before its release with a tilde where the version has a hyphen.
        tilde='~'
        [ "$(dpkg-query --show --showformat='${Version}' vireo)" = "${new//-/$tilde}" ] || fail "dpkg has version $(dpkg-query --show --showformat='${Version}' vireo), not $new"
        ;;
    linux-archive) [ "$(cat "$work/prefix/lib/vireo/packaged-by")" = archive ] || fail "the marker is gone" ;;
    macos-app) [ -f "$HOME/Applications/Vireo.app/Contents/Info.plist" ] || fail "the bundle is not whole" ;;
esac
# No staged files or backups beside the program.
if [ -n "$(swap_dir)" ]; then
    folders=("$(swap_dir)")
    # The portable copy has the console launcher in a folder of its own.
    if [ "$mode" = windows-portable ]; then folders+=("$(swap_dir)/bin"); fi
    left=$(find "${folders[@]}" -maxdepth 1 \( -name '.vireo-update' -o -name '*.vireo-old' \))
    [ -z "$left" ] || fail "an update left files behind: $left"
fi

step "the new version starts"
started=none
case $mode in
    linux-*)
        run_limited 120 xvfb-run --auto-servernum "$exe" --startup-time
        ;;
    *)
        run_limited 120 "$exe" --startup-time
        ;;
esac
# The program may log to the same stream; the number is the line of digits alone.
started=$(printf '%s\n' "$said" | grep -E '^[0-9]+$' | tail -n 1 || true)
case $started in
    '' | *[!0-9]*) fail "--startup-time printed no number of microseconds" ;;
esac
echo "the window opened in $started microseconds"
[ "$(tree "$(native "$config/settings.json")" "$(native "$config/canary.txt")")" = "$settings_before" ] || fail "the settings changed by starting"

step "a second update finds nothing to do"
update good
expect_code 0
case $said in *"up to date"*) ;; *) fail "expected 'up to date': $said" ;; esac

step "removing what the test installed"
kill "$server" 2>/dev/null || true
uninstall
printf '\nupdate end-to-end test passed (%s: %s -> %s)\n' "$mode" "$old" "$new"
