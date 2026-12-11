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

A published version never changes: publishing the same version with other contents is refused, so raise `version` for every release. Publishing the very same package again is accepted and changes nothing. A registry keeps one key per extension; `publish` refuses a different key, or none, once an extension is listed with one. To change the key, see [Change your key](#change-your-key).

## Withdraw a release

```text
vireo ext yank acme.word-count 1.2.0 --registry ../registry --reason "Deletes files when the selection is empty"
```

sets `yanked` and `yank_reason` on the release in `index.json`. A withdrawn version is never offered, never installed (not even when someone asks for it by name) and never counted as an update; the page of the extension lists it as withdrawn with your reason, and people who have it installed see the reason and are told to update. The package stays in the registry, so the index still checks. `--restore` offers the version again.

## Change your key

Keep the old key until the change is out. Make a new one and hand the registry over:

```text
vireo ext keygen ../acme-2.key
vireo ext rotate-key --registry ../registry --old-key ../acme.key --key ../acme-2.key
```

For every extension listed with the old key, `rotate-key` signs a short statement with the old key (it says "this key is followed by the new one"), adds it to the publisher's `previous_keys` in the index, lists the new key as the publisher's key and signs the releases again with it. Publish with the new key from then on.

People who installed an extension keep the key it was installed with and refuse updates signed by another one, unless the index proves the change: Vireo follows `previous_keys` from the key they have to the current one, and every step must be signed by the key it names. Each step is checked with the key of the step before it, so nobody but the holder of the old key can say who follows it. A statement that is missing, edited or signed by someone else leaves the update refused, with the reason. Rotate again whenever you need to: the history grows by one entry each time, and an installed extension accepts any chain that starts at its key.

A key that leaked is a different case: whoever holds it can sign a statement too, so a handover cannot be told from theirs. Publish under a new extension id with a new key and tell people to switch.

## Host it

Copy the folder to wherever it is served and point Vireo at `index.json`:

- **A git repository.** Commit the registry folder and serve it with GitHub Pages or any host that serves raw files. The address is the URL of `index.json`.
- **Release assets.** Upload `index.json` and the packages as assets of a release and publish with `--base-url https://example.org/downloads` so the links in the index are absolute.
- **A web server.** Put the folder anywhere under its document root.

Links in the index are relative to the index by default, so the folder can be moved or mirrored as a whole. Vireo only fetches `https` addresses, and `http` to the computer itself for testing.

To try it before it is hosted, serve the folder on the loopback address (`python -m http.server 8080` in the registry folder), or give Vireo the folder itself: a path works as a registry.

## Add the registry in Vireo

In the settings, under Extension Gallery, Registries is a list. Type a link to the `index.json` or a folder in the field under it: while you type, Vireo looks at the address and says whether it can be reached, how many extensions it lists and whose signatures it can check, and Add puts it at the end of the list. Each row says the same about a registry that is in the list, and moves up or down (the registry above wins when two list the same version of an extension) or is removed with the buttons that show under the pointer. The setting keeps the list as one text, `gallery.registries`, addresses separated by semicolons, which can also be edited in the file:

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

People who installed from a registry see an update when a newer version of an extension is listed that their Vireo can run (`min_vireo`, and an `api` no newer than theirs). They can update one extension or all of them; an update that asks for permissions the installed version did not shows exactly the new ones first. An extension can be set to update itself, which only ever happens when the new version asks for nothing new and the registry it comes from is the one the extension was installed from. An extension installed from a file is updated by no registry. The version an update replaced is kept, and the extension's page offers to go back to it. Going back restores how that version was vouched for too, so a version that came from a registry that was trusted does not turn into a signed one, or the other way round, by being swapped.
