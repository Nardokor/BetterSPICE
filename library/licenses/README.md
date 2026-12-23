# Model licence ledger

`sources.json` lists every source of the model catalog (`ui/public/catalog/models-*.json`) with its licence status and the evidence read for it. The hosted web app (`npm run build:web`, https://app.bspicesim.com) ships no vendor model text from any source; its notices page lists the `allowed` sources. The desktop app and the Model library packages are not affected by it.

## What is a source

The catalog entry's `source` field and the top folder of its `file` give the key:

| catalog `source` | ledger `source` | example |
|---|---|---|
| `raw` | the top folder of `file` | `murata`, `gh-FOSSEE-eSim` |
| `rawfix` | `rawfix/<top folder>` | `rawfix/cat` |
| `kicad`, `ltspice` | the origin itself | `kicad` |

## Fields

| field | meaning |
|---|---|
| `source`, `origin` | the key above, and the catalog `source` value |
| `models` | models of this source in the catalog of the main working tree when the ledger was written; `models_in_committed_catalog` is the same for the catalog committed then; `encrypted_models` are Cadence-encrypted entries (the web build drops those whatever the status) |
| `status` | `allowed`, `not-allowed` or `unknown` |
| `licence` | what the licence is, in a few words |
| `evidence` | the file (path relative to the repository root, under `library/raw/`, and the line) or the report that was read to reach the status |
| `allow_prefixes` | optional, only for `allowed`: only files whose path inside the source folder starts with one of these are allowed |
| `exclude_prefixes` | optional, only for `allowed`: files whose path inside the source folder starts with one of these are not allowed |
| `made_from` | only for `rawfix/dsfix`, our corrected copies of vendor models: copies per original source, read from each catalog row's `original` |
| `notice` | the attribution or notice duty that the web build's notices page must honour (copyleft and attribution licences) |

## Rules

* `allowed` needs a licence that permits redistribution (MIT, BSD, Apache-2.0, GPL, LGPL, CC0, CC-BY, public domain) read from the files themselves, and model files that the repository author made or that carry the same open licence. A repository licence file does not cover third-party maker models copied into the repository: such a source stays `unknown` or becomes `not-allowed` (or is `allowed` with `allow_prefixes` / `exclude_prefixes` for the part that is the author's own).
* `not-allowed` is for sources whose files say all rights reserved, nontransferable, confidential or restricted.
* A corrected copy (`rawfix/dsfix`) stays under the terms of the model it was made from. The source has the strictest status of its originals: `allowed` only when every original is. `refresh-counts.mjs` works this out.
* `unknown` is the default and counts as not allowed. When in doubt, a source is not allowed.
* The ledger is a record of what was read, not legal advice.

## How the web build uses it

`ui/vite-web.ts` (mode `web`) writes every catalog row and our generic model data to `ui/dist-web/catalog/`, never vendor model text, whatever the status. The status and the notice of each `allowed` source go on the notices page. The build lists sources that the ledger does not know: run `refresh-counts.mjs` and fill in the new entry.

## Changing a status

1. Edit the entry in `sources.json`: set `status`, fill `licence` and `evidence` (the licence file and line, or the vendor's terms page and the date, or the vendor's written permission and its date). A vendor's written permission flips a source to `allowed`; keep the letter (or a reference to where it is kept) as the evidence.
2. For a copyleft or attribution licence write the duty in `notice`.
3. Run `node library/licenses/refresh-counts.mjs [catalog dir]` to update the counts and to add new catalog sources as `unknown`.
4. Rebuild: `cd ui && npm run build:web`. The notices page of the web build (`/notices.html`) lists every `allowed` source with its licence and notice.
