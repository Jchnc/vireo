Vireo for Linux

Run ./vireo from this folder to try it, or install it:

  ./install.sh                  for you, under ~/.local
  sudo ./install.sh             for everyone, under /usr/local
  ./install.sh --prefix DIR     under another folder
  ./install.sh --uninstall      removes it again

Installing adds the program, its entry in the application menu and its icons.
Settings, themes and extensions are kept in ~/.config/vireo (or in
$XDG_CONFIG_HOME/vireo), whether Vireo is installed or not. Delete that folder
to start from nothing.

What Vireo needs from the system:

  * a graphics driver with Vulkan, or OpenGL 3.3 (Mesa works), on X11 or Wayland
  * fontconfig, and a font such as DejaVu or Noto
  * a Secret Service provider such as GNOME Keyring or KWallet, to remember the
    passwords of remote connections; without one they are asked for each time
  * Git, when you open a repository, for what Vireo does not do itself

Updates: a copy that ./install.sh put in a folder you can write, such as ~/.local,
downloads a newer version, checks its signature and replaces its own program when
you choose Restart to Update. A copy in a folder you cannot write is not changed
behind your back: Vireo downloads and checks the update for you and shows the command
that installs it. Releases are at https://github.com/Jchnc/vireo/releases.

The browser tab and the web pages of extensions need a web view that Vireo does
not have on Linux yet; links open in your own browser instead.
