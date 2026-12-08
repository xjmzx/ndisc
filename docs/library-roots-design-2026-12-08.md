# Library roots — a second source folder for mixes (design, 2026-12-08)

**Status:** agreed with the user in conversation on 2026-12-08. **ndisc's
part (§ 5, ndisc) was built on 2026-12-08** (unreleased, for 0.16.0), along
with step 1 of § 6 on oobn. nplay and ntree are not built.

**ntree's part was built on 2026-12-09** (unreleased, after ntree 0.4.9),
with option (b) of § 5: ndisc's `catalogue.json` (version 2) marks `locked`
releases, and ntree refuses to publish their clips. It departs from the
"one saved scan for all roots" idea discussed in conversation: ntree works on
**one source at a time**, switched beside *Source*, and each source keeps its
own clip folder and saved scan (`last_scan.<name>.json`). That keeps every
orphan check within one source/clips pair. The mixes' clip folder is
`music_mixes_clips` in roots.json.

One departure from § 4: the root's category is a roots.json key (`"category":
"mix"`), not hard-coded for mix roots. On oobn the entry reads `"collection":
"Mixes", "category": "mix"`. This is the first concrete use of the roots model sketched in
`schema/terrain-roots-design-2026-06-16.md`, and it leans on the collections
publishing lock (`docs/collections-design-2026-11-27.md` § 5a, built in
0.11.0).

## 1. The ask

`/data/music_mixes` holds DJ mixes and live sets: three Radio 1 Essential
Mixes (1993–95, one or two long files each) and `AMKS_mix/<Artist>/AMKS_live`.
That is 4 folders and 2.6 GB on 2026-12-08. The user wants them:

- **catalogued in ndisc**,
- **analysed in ntree**,
- **played in nplay**,
- and **kept local**: never published to Nostr, from any app.

## 2. Decisions taken (2026-12-08)

1. **Mixes are catalogued, not published.** The user chose "keep local" over
   publishing them as kind 31237 releases. This is a choice, not a contract
   limit: `release.v2` already has `category: mix`, and glmps filters on it
   (collections § 5a, corrected 2026-11-28). Publishing them later stays
   open, as a lock toggle and a republish, with no contract change.
2. **Locality is enforced by the collections lock, not by something new.**
   ndisc already refuses to publish any release in a locked collection, in
   Rust at both publish paths (`publish_locks`). Mixes go into a locked
   collection. No second mechanism should exist for the same safety property.
3. **The folder is a named root in the existing suite `roots.json`.** It is
   not a second ndisc-only setting. The terrain note's rule, "declared once,
   read by every app", is the point.
4. **The root is named `music_mixes`, not `mixes`.** The terrain note
   reserves `mixes` as an **output** root for mix-downs that nsmpl *makes*.
   These are bought or recorded mixes that the suite only *reads*, so they
   are a **source** root, and the name matches the folder.

## 3. What exists today

| Piece | State |
|---|---|
| `~/.config/ndisc-suite/roots.json` | Live on oobn. `music` (source, `/data/music`) and `music_clips` (output, `mirrorOf: music`). **Only nsmpl reads it** (`load_roots_manifest`, clip→source resolution and the `released` filter). |
| ndisc | One `libraryRoot` in its own config, or derived as the common prefix of every `file_path` (`library_root()`, `lib.rs`). A full scan **discovers** under that root only, then **refreshes every row** wherever it lives (`scan_library_changes_blocking` is not root-scoped). *Import folder…* (`import_directory`) already accepts any folder. |
| ndisc, root-bound features | Folder assignment (`<root>/<Artist>/<Title>`), `guard_library_dir` (ignored-folder trash guard), `clear_missing_ignored_folders`, `_labels` label art, `libraryRoot` in `catalogue.json` / `published.json`. |
| ntree | `scan_library(root)` scans any picked folder. It learns what is released only from `published.json`. It publishes kind 1063 clips. |
| nplay | One `musicRoot` in its own config. `bpm.json` keys entries by root name, today only `"music"`. |

Note that SUITE.md § *Shared architecture conventions* says ndisc "keeps
**no root setting at all**". That has been out of date since `libraryRoot`
was added. Fix it when this lands.

## 4. The roots file

Add one entry; nothing else in the file changes:

```jsonc
{
  "version": 1,
  "roots": {
    "music":       { "type": "source", "paths": ["/data/music"] },
    "music_clips": { "type": "output", "paths": ["/data/music_clips"], "mirrorOf": "music" },
    "music_mixes": { "type": "source", "paths": ["/data/music_mixes"],
                     "collection": "Mixes" }
  }
}
```

- **`collection`** (new, optional, ndisc-only meaning): rows discovered under
  this root are filed into the named collection on import. If the collection
  does not exist, ndisc creates it, which means **locked** (the lock's
  default). nsmpl's tolerant parser ignores unknown keys, so this is not a
  breaking change. *Check serde's `deny_unknown_fields` is not set on
  `RootEntry` before relying on it. It isn't on 2026-12-08.*
- **No `publish: false` flag in the file.** That was the first idea in
  conversation, and it is dropped: the lock already says it, in the
  database, where `publish_release` can see it. A second flag would be two
  answers to one question that could disagree.
- `roots.json` is **per-machine and never committed** (terrain note). Each
  box that has mixes declares its own.

## 5. Per app

### ndisc (the bulk of the work)

1. **Read `roots.json`.** Every `type: source` root is a discovery root.
   `libraryRoot` stays as a **fallback** when the file is absent or has no
   source roots, so Windows and macOS (no `roots.json` yet) behave exactly
   as today.
2. **Discovery loops over roots.** `reconcile_library_blocking` calls
   `import_directory_blocking` once per source root, then refreshes once as
   now. Summary counts are per root in the UI ("music 3 new · music_mixes 1
   new").
3. **Auto-file on import.** A newly inserted row under a root with
   `collection` is filed into it in the same transaction. Rows that exist
   already are filed by a one-off pass (or simply by the first rescan:
   filing is idempotent).
4. **Root-bound features decide per root:**
   - `guard_library_dir` and `clear_missing_ignored_folders`: "inside **any**
     source root". The unmounted-root check applies per root. A missing
     `/data/music_mixes` must not read as "every mix row is gone".
   - Folder assignment: the row's **own** root.
   - `_labels`: **`music` only**.
   - Manifests: `catalogue.json` gains a `roots` map alongside
     `libraryRoot` (kept for older readers). `published.json` is
     unchanged: locked rows never publish, so they never appear there.
5. **`derive_common_root` stays as a fallback only.** With rows under two
   roots it derives `/data`. That is harmless while a root is configured,
   but it should never be the answer when `roots.json` exists.
6. **Metadata defaults for mix rows:** `category: mix` on import, and
   `type: music`. Collections § 5a says a collection never sets `type`. This
   sets `category` from the *root*, not the collection, and only as an
   import default the user can change.

### ntree

- **Analysis needs nothing.** Pick `/data/music_mixes` and scan.
- **Publishing a clip of a mix must be refused.** A kind 1063 clip is
  public, and "local" has to mean local suite-wide. ntree cannot see
  ndisc's lock directly. Two options:
  - **(a) Root-level rule:** ntree reads `roots.json` and refuses Publish
    for files under a root that has `collection` set. This is simple, but
    it ties "has a collection" to "unpublishable", which is a coincidence.
  - **(b) Manifest rule:** ndisc exports a `locked.json` (or a `locked`
    list in `catalogue.json`) of release folders that publishing refuses.
    ntree climbs a clip's source path (the terrain note's climb rule) and
    refuses if it lands in one. This is right in general: it also covers a
    locked Apple Music collection. It costs a manifest change.

  **Recommendation: (b)**, since the same gap already exists for every
  locked collection, not just mixes. Until it is built, don't clip mixes.
  **Open; needs the user's call.**
- This sits next to the `clip.v1` wave (CLAUDE.md, *known open seam*). If
  that wave lands first, the refusal belongs in its reconcile step.

### nplay

- **Read the source roots from `roots.json`.** `musicRoot` stays as the
  fallback. The scan indexes each source root.
- **BPM** for a mix file is stored under `"music_mixes"` in `bpm.json`.
  The store already maps names to paths (`roots`), so this is code only,
  with no format change.
- Long files: an Essential Mix is about 2 h as one file. Worth a check that
  nplay's seek bar and aubio pass behave at that length. *Not verified.*

### nsmpl

Already reads `roots.json`. It should tolerate the new entry (unknown key
`collection`) and needs no change. Confirm when ndisc lands.

## 6. Order

1. Add `music_mixes` to oobn's `roots.json` (by hand; per machine).
2. **ndisc**: roots reader, multi-root discovery, auto-file into a locked
   *Mixes*, per-root guards, `category: mix` default. Bump to 0.16.0.
3. **nplay**: roots reader, per-root BPM.
4. **ntree**: the publish refusal, (a) or (b) per § 5.
5. **SUITE.md**: a *Library roots* subsection under shared conventions,
   pointing here and at the terrain note. Fix the "no root setting" line.
   **nref is unaffected**: no kind changes.

Each app keeps working alone with no `roots.json`, so the order is
flexible. The one hard rule is that **ntree must not publish a mix clip
before step 4**.

## 7. Open questions

1. **ntree's refusal: (a) or (b)?** See § 5.
2. **Windows filenames.** `AMKS_mix/S>>D` contains `>`, which Windows
   refuses. This only matters if mixes ever sync to the Windows box.
3. **Folder shape: settled 2026-12-08.** The user reshaped the root to
   `<Artist>/<Mix>/`, the same as `music` (for example
   `The Future Sound of London/Radio 1 Essential Mix (1994)/`). **But tags
   beat folders.** Import takes album artist, then track artist, then album
   title, and uses the folder names only when a tag is missing. **Artist tags
   were aligned with ndisc's existing spelling on 2026-12-08**:
   - The S>>D album artist was changed from `S__D` to `S>>D`, and its folder
     renamed `S__D`. That is the same convention as `/data/music/S__D`.
   - The 1994 FSOL artist was changed from `EM` to `The Future Sound of
     London`.
   - Gescom, SDEM and FSOL already matched ndisc. Cash Bailey and Roel
     Funcken are new to it.

   Titles were left as tagged, so the rows will show titles such as
   `AMKS_mix`, `AMKS.live` and `FSOL 1994`, and year 2008 for the 1993 mix.
   Edit those in ndisc if wanted.
4. **Where `collection` lives long-term.** It is an ndisc concept stored in
   a suite file. Fine while ndisc is the only reader. Revisit if a second
   app ever needs it.
