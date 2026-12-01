# Publishing an extension

A registry is a folder of static files: an `index.json` that lists extensions and a `.vireoext` package for each version. Nothing runs on the server, so any place that serves files can host one: a git repository, GitHub Pages or a release page, an object store, or a plain web server. People add the registry's address in Vireo and the extensions show up in the Browse tab of the Extensions view.

This page is the workflow. The format of `index.json`, field by field, is in [crates/gallery/README.md](../../crates/gallery/README.md).

## What people are told

Every package is checked before anything is installed, and the Browse tab and the install dialog say what the check found:

| Shown as | Meaning |
| --- | --- |
| Verified publisher | The release is signed, the registry lists the publisher's key, and the signature matches that key. |
| Unsigned | The release has no signature. Its digest is still checked, but nothing shows who made it, so Vireo asks first and says so. |
| Built in | One of the starters that ship inside Vireo. |

A release whose signature does not match is not installed at all, and neither is a download whose SHA-256 digest differs from the index's: the message says the package was refused and nothing is left behind. Vireo also remembers the key an extension was installed with. An update signed with another key, or not signed, is refused: a registry that is taken over cannot swap in a different publisher.

## Make a signing key

```text
vireo ext keygen acme.key
```

writes the key to `acme.key` and prints the public key. The file holds the 32 bytes of an Ed25519 private key in hexadecimal. Keep it out of the repository, back it up, and give it only to whatever publishes. Whoever has it can publish as you; if it is lost, extensions people installed from you cannot be updated, because Vireo refuses updates signed with another key. `keygen` never overwrites a file.

## Publish a release

From the extension's folder:

```text
vireo ext publish --registry ../registry --key ../acme.key --publisher Acme
```

This

1. runs the checks of `vireo ext check` and stops on an error;
2. packs the extension to `registry/packages/<id>-<version>.vireoext`;
3. hashes the package (SHA-256) and signs the id, the version and the digest with your key;
4. adds the release to `registry/index.json`, creating the registry when the folder has none, and copies the README to `registry/readmes/<id>.md`.

The listing (name, description, categories, tags, website, repository) is read from `extension.toml`; the `categories`, `keywords`, `homepage` and `repository` keys are for this. `--publisher` names the publisher the first time; after that the index remembers it. `--min-vireo 0.30.0` says the oldest Vireo that runs the release, `--notes "..."` adds a line about what changed and `--icon logo.png` (or `.svg`) copies an icon into `registry/icons/` and links it; the page of the extension shows it.

A published version never changes: publishing the same version with other contents is refused, so raise `version` for every release. Publishing the very same package again is accepted and changes nothing. A registry keeps one key per extension; `publish` refuses a different key, or none, once an extension is listed with one.

To withdraw a release, set `"yanked": true` on it in `index.json`. It is no longer offered, and people who have it are told to update.

## Host it

Copy the folder to wherever it is served and point Vireo at `index.json`:

- **A git repository.** Commit the registry folder and serve it with GitHub Pages or any host that serves raw files. The address is the URL of `index.json`.
- **Release assets.** Upload `index.json` and the packages as assets of a release and publish with `--base-url https://example.org/downloads` so the links in the index are absolute.
- **A web server.** Put the folder anywhere under its document root.

Links in the index are relative to the index by default, so the folder can be moved or mirrored as a whole. Vireo only fetches `https` addresses, and `http` to the computer itself for testing.

To try it before it is hosted, serve the folder on the loopback address (`python -m http.server 8080` in the registry folder), or give Vireo the folder itself: a path works as a registry.

## Add the registry in Vireo

In the settings, under Extension Gallery, `gallery.registries` is a list of addresses separated by semicolons:

```json
{ "gallery": { "registries": "https://example.org/extensions/index.json; D:/registries/mine" } }
```

Vireo reads registries only when Browse is opened and, once a day, to look for updates to the extensions that came from one (`gallery.check_updates`, on by default). Without registries it makes no network request at all; the starters are part of the program.

## Check a registry

```text
vireo ext registry check ../registry
```

reads the index, reports listings that Vireo would leave out and why, and for a folder checks every package against its digest, size and signature. It exits with 1 when it finds a problem, so it can run in CI before the folder is deployed.

## Updates and rollback

People who installed from a registry see an update when a newer version of an extension is listed that their Vireo can run (`min_vireo`, and an `api` no newer than theirs). They can update one extension or all of them; an update that asks for permissions the installed version did not shows exactly the new ones first. An extension can be set to update itself, which only ever happens when the new version asks for nothing new. The version an update replaced is kept, and the extension's page offers to go back to it.
