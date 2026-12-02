# How the disk image looks when it is opened: a window with Vireo.app, a link to Applications to
# drag it onto, an arrow between them and the README below. `cargo xtask dist` gives this file to
# dmgbuild (pip install dmgbuild), with the files it needs as -D app=, -D background= and
# -D readme=. The positions are in points from the top left of the window, and the arrow of
# dmg-background.svg is drawn to match them.

app = defines["app"]
readme = defines["readme"]

format = "UDZO"
filesystem = "HFS+"
compression_level = 9

files = [app, (readme, "README.txt")]
symlinks = {"Applications": "/Applications"}

background = defines["background"]
if "volume_icon" in defines:
    icon = defines["volume_icon"]

# The Finder counts the title bar (32 points) in the height of a window, and the picture is
# drawn under what is left of it.
window_rect = ((200, 140), (660, 420 + 32))
default_view = "icon-view"
icon_size = 96
text_size = 13
arrange_by = None
show_icon_preview = False
include_icon_view_settings = "auto"
include_list_view_settings = False
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False

icon_locations = {
    "Vireo.app": (180, 170),
    "Applications": (480, 170),
    "README.txt": (330, 318),
}
