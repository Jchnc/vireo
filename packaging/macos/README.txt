Vireo for macOS

Drag Vireo.app to your Applications folder and open it.

Vireo is not signed with an Apple developer certificate yet, so the first time the system
says it cannot check it for malicious software. To open it anyway:

  * macOS 15 and later: try to open it once, then open System Settings, Privacy & Security,
    scroll down and choose Open Anyway beside the message about Vireo.
  * macOS 14 and earlier: Control-click (or right-click) Vireo.app, choose Open, then Open.

Or, from a terminal, clear the mark that a download leaves on it:

  xattr -dr com.apple.quarantine /Applications/Vireo.app

The system asks only once. Vireo is open source, and the files of every release are listed,
with their checksums, on https://github.com/Jchnc/vireo/releases.

Settings, themes and extensions are kept in ~/Library/Application Support/Vireo, whether
Vireo is in Applications or not. Delete that folder to start from nothing.

What Vireo needs from the system: macOS 11 or later, on a Mac with Apple silicon or an Intel
processor (take the file named for yours); Git, when you open a repository, for what Vireo
does not do itself. The passwords of remote connections are kept in your keychain.

Updates: when a newer version is out, Vireo downloads it, checks its signature and, when
you choose Restart to Update, replaces its own application and opens it again. If Vireo.app
is in a folder you may not change, it shows you the downloaded zip in Finder instead: unzip
it and drag the new Vireo over the old one.

The browser tab and the web pages of extensions need a web view that Vireo does not have on
macOS yet; links open in your own browser instead.
