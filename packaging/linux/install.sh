#!/bin/sh
# Installs Vireo from the folder this script is in, or removes it again.
#
#   ./install.sh                   for the current user, under ~/.local
#   sudo ./install.sh              for everyone, under /usr/local
#   ./install.sh --prefix /opt/x   under another folder
#   ./install.sh --uninstall       removes what an install put there
#
# Nothing else is touched: the program, its desktop entry, its icons, its
# manual page, its licenses and a note that says it was put here by this script, which is what
# lets Vireo replace its own program when a newer version is out (where it may
# write the folder). Settings and extensions stay in ~/.config/vireo.

set -eu

here=$(cd "$(dirname "$0")" && pwd)

if [ "$(id -u)" -eq 0 ]; then
    prefix=/usr/local
else
    prefix=${HOME:?HOME is not set}/.local
fi
uninstall=no

while [ $# -gt 0 ]; do
    case $1 in
        --prefix)
            [ $# -ge 2 ] || { echo "install.sh: --prefix needs a folder" >&2; exit 2; }
            prefix=$2
            shift 2
            ;;
        --uninstall)
            uninstall=yes
            shift
            ;;
        -h | --help)
            sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "install.sh: unknown option $1 (see --help)" >&2
            exit 2
            ;;
    esac
done

# The prefix ends up in the Exec line of the desktop entry, where these have a meaning.
case $prefix in
    *'"'* | *'`'* | *'$'* | *'\'* | *'&'* | *'|'*)
        echo "install.sh: the prefix may not contain any of \" \` \$ \ & |" >&2
        exit 2
        ;;
    /*) ;;
    *) echo "install.sh: the prefix must be an absolute path, not $prefix" >&2; exit 2 ;;
esac

bin=$prefix/bin/vireo
desktop=$prefix/share/applications/vireo.desktop
docs=$prefix/share/doc/vireo
icons=$prefix/share/icons/hicolor
man=$prefix/share/man/man1
# What Vireo reads to know how it was installed; see PACKAGED_BY in crates/update.
state=$prefix/lib/vireo

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$icons" >/dev/null 2>&1 || true
    fi
}

if [ "$uninstall" = yes ]; then
    rm -f "$bin" "$desktop" "$man/vireo.1"
    rm -rf "$docs" "$state"
    for icon in "$icons"/*/apps/vireo.png "$icons"/scalable/apps/vireo.svg; do
        if [ -e "$icon" ]; then rm -f "$icon"; fi
    done
    refresh_caches
    echo "Vireo was removed from $prefix"
    exit 0
fi

[ -f "$here/vireo" ] || { echo "install.sh: $here/vireo is missing; run this script from the unpacked folder" >&2; exit 1; }

mkdir -p "$prefix/bin" "$prefix/share/applications" "$man" "$docs" "$state"
cp "$here/vireo" "$bin"
chmod 755 "$bin"
echo archive >"$state/packaged-by"
chmod 644 "$state/packaged-by"

# The entry names the program by its whole path, so that it starts from a
# launcher that does not have the prefix's bin folder in its PATH.
sed "s|^Exec=.*|Exec=\"$bin\" %f|" "$here/share/applications/vireo.desktop" >"$desktop"
chmod 644 "$desktop"

for icon in "$here"/share/icons/hicolor/*/apps/vireo.*; do
    [ -e "$icon" ] || continue
    folder=${icon#"$here"/share/icons/hicolor/}
    folder=${folder%/vireo.*}
    mkdir -p "$icons/$folder"
    cp "$icon" "$icons/$folder/"
    chmod 644 "$icons/$folder/${icon##*/}"
done

if [ -f "$here/share/man/man1/vireo.1" ]; then
    cp "$here/share/man/man1/vireo.1" "$man/"
    chmod 644 "$man/vireo.1"
fi

for file in LICENSE-MIT LICENSE-APACHE THIRD-PARTY-LICENSES.html README.txt; do
    if [ -f "$here/$file" ]; then cp "$here/$file" "$docs/"; fi
done

refresh_caches
echo "Vireo was installed in $prefix"
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo "Add $prefix/bin to your PATH to start it from a terminal with: vireo" ;;
esac
