# vireo-gallery

Registries of extensions: reading their indexes, searching them, checking what is downloaded, installing, updating and rolling back, and preparing releases. The crate is headless and blocks; Vireo runs it off the interface thread. The workflow for publishers is in [Publishing an extension](../../docs/extensions/publishing.md); this page is the reference for the index.

## The index

A registry is an `index.json` and the packages it links to. [`registry.schema.json`](registry.schema.json) is the JSON Schema of the file, generated from the types that read it (`vireo_gallery::json_schema`); a unit test fails when it is stale. Use it in an editor with `"$schema": "./registry.schema.json"`. Fields Vireo does not know are ignored, so an index can be read by an older Vireo.

```json
{
  "schema": 1,
  "name": "Acme extensions",
  "updated": "2026-11-24",
  "extensions": [
    {
      "id": "acme.word-count",
      "name": "Word Count",
      "publisher": { "name": "Acme", "key": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08" },
      "description": "Counts the words in the selection.",
      "categories": ["Productivity"],
      "tags": ["words", "count"],
      "icon": "icons/word-count.png",
      "readme": "readmes/acme.word-count.md",
      "homepage": "https://example.org/word-count",
      "repository": "https://example.org/word-count.git",
      "license": "MIT",
      "featured": false,
      "versions": [
        {
          "version": "1.2.0",
          "url": "packages/acme.word-count-1.2.0.vireoext",
          "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
          "size": 4096,
          "signature": "3045a1…",
          "api": 1,
          "min_vireo": "0.30.0",
          "permissions": ["network"],
          "date": "2026-11-24",
          "notes": "Counts words in selections too.",
          "yanked": false
        }
      ]
    }
  ]
}
```

### The file

| Key | Meaning |
| --- | --- |
| `schema` | The layout, `1`. A file of another layout is refused with the reason. |
| `name` | What the registry is called in the gallery. |
| `updated` | The day it last changed. |
| `extensions` | The listings. A listing that is not valid is left out, with its reason, and the rest are shown. |

### A listing

| Key | Meaning |
| --- | --- |
| `id` | The extension's id, as in its `extension.toml`. Required; an id is listed once. |
| `name` | The name in the list. Required. |
| `publisher` | `{ "name", "key", "previous_keys" }`. `key` is the Ed25519 public key as 64 hexadecimal digits; without it nothing of the listing can be verified. `previous_keys` is the history of keys, see [Changing the key](#changing-the-key). |
| `description` | One line. |
| `categories` | How it is filed (`Themes`, `Languages`, `Tools`, `Productivity`…). The Browse tab offers the ones the registries have. |
| `tags` | Words a search finds it by. |
| `icon`, `readme` | Links to a PNG or SVG and to a Markdown file. The README is fetched when the page is opened. |
| `homepage`, `repository`, `license` | Shown on the page. |
| `featured` | Puts it in the featured row of Browse. |
| `versions` | The downloadable versions, in any order. At least one. |

### A version

| Key | Meaning |
| --- | --- |
| `version` | As in `extension.toml`; a `-pre` suffix marks a pre-release, which is only offered when there is no finished release. |
| `url` | The package. Relative to the index when it has no scheme. |
| `sha256`, `size` | The digest and the size of the package, both checked. |
| `signature` | The Ed25519 signature, in hexadecimal, of the message below. Without it the release is shown as unsigned. |
| `api` | The extension API it is written for; `1` when left out. A version newer than the Vireo's is not offered. |
| `min_vireo` | The oldest Vireo that runs it. |
| `permissions` | What it asks for, as a hint for the list. The package's own manifest decides at install time. |
| `date`, `notes` | When and what changed. |
| `yanked` | Withdrawn: never offered or installed, and shown as withdrawn. `vireo ext yank` sets it. |
| `yank_reason` | Why it was withdrawn, in a sentence; shown with the version. |

### What is signed

The message is the text

```text
vireo-extension/1
id=<id>
version=<version>
sha256=<digest in lowercase>
```

(each line ends with a line feed), signed with Ed25519 (strict verification) by the key of the publisher. `vireo ext publish` makes it.

### Changing the key

`publisher.previous_keys` lists the keys the publisher signed with before, oldest first:

```json
"publisher": {
  "name": "Acme",
  "key": "<current key>",
  "previous_keys": [
    { "key": "<first key>", "signature": "<first key's signature over the second key>" },
    { "key": "<second key>", "signature": "<second key's signature over the current key>" }
  ]
}
```

Each entry names an old key and carries that key's signature, in hexadecimal, of the text

```text
vireo-key-rotation/1
new=<the key that follows it, in lowercase hexadecimal>
```

(each line ends with a line feed), where the key that follows is the next entry's, or the current `key` for the last one. `vireo ext rotate-key` writes it and signs the releases again with the new key. `trust::rotated_from` checks a chain from a given key. At most 16 earlier keys are read.

## Trust

Before anything is unpacked, in this order: the version can run here, the digest matches the index, the signature matches the publisher's key, and, after unpacking, the package is the extension the index lists. Then the key is compared with the one the extension was installed with (see `ledger.rs`): a different key, or none, is refused unless the publisher's `previous_keys` lead from the recorded key to the new one, every step signed by the key it names; the new key is then the one recorded. A withdrawn version is refused at this point too. The ledger, the versions that updates replaced and the cache live in the `gallery` folder of the configuration folder.

## The built-in registry

`build.rs` embeds the example extensions of `examples/extensions` as the Starters registry. They are installed from the embedded files, with no download, and are shown as built in.

## Modules

- `index`: the layout and `Index::parse`, which leaves out bad listings.
- `location`: addresses and paths; links are `https`, or `http` to this computer.
- `client`: fetches with `ETag` and `If-Modified-Since`, keeps a cache, falls back to it offline, resumes downloads.
- `trust`: the signed message and `verify`.
- `install`: `Gallery::prepare` downloads and checks, `Candidate::commit` installs and keeps the replaced version, `Gallery::rollback` swaps them back.
- `updates`, `search`: which extensions have newer versions, and ranking.
- `probe`: what a registry offers, for the settings page: whether it can be reached, how many extensions it lists and whose signatures it can check.
- `publish`, `maintain`, `cli`: `vireo ext keygen`, `publish`, `yank`, `rotate-key` and `registry check`.
