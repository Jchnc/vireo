# Security policy

## Reporting a vulnerability

Report a problem privately through GitHub: [Security, Report a vulnerability](https://github.com/Jchnc/vireo/security/advisories/new). Please do not open a public issue for it. Say which version is affected (`vireo --version`), how to reproduce it, and what an attacker gains. A proof of concept helps.

Vireo is maintained by one person: expect an answer within a few days, not hours. A confirmed problem is fixed in the next release, or in a patch release when it is serious, and the advisory credits you unless you prefer otherwise.

Only the latest release is supported.

## What counts

Vireo runs code you did not write (extensions, project tasks, language servers) and keeps secrets (SSH credentials), so these are the areas where a report matters most:

- **Update signing.** An update is installed only when its SHA-256 digest and its Ed25519 signature check against the public key compiled into Vireo. Any way to make Vireo install a file the release key did not sign, to read or leak the signing key, or to downgrade a release without the user's consent is in scope. A build without a public key refuses to install updates.
- **The extension sandbox and permissions.** Extensions run in Luau VMs without access to the network, processes, or files outside the project unless the manifest lists a permission that the user accepted. Reaching an API without its permission, escaping the VM, exceeding its time or memory limits to harm the editor, or getting a package accepted by the gallery that does not match its signed index is in scope.
- **Remote credentials.** Passwords and key passphrases belong in the system keychain and never in a file or a log. Writing them elsewhere, connecting to a host whose key has changed, or sending them to the wrong host is in scope. So is a remote server running code on your machine through Vireo.
- **Files and paths.** Path handling that lets a file, an archive or an extension package write outside the folder it should stay in is in scope.

## Not a vulnerability

- Code that runs because you ran it: a task you started, a language server or formatter you installed, an extension you installed and allowed.
- Anything that needs write access to the folder where Vireo is installed, or to your configuration directory, since that already allows running programs as you.
- Missing hardening in an unsupported setup, such as a build from source with a changed public key.
