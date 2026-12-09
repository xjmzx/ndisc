# More than one source per release (design, 2026-12-09)

**Status:** agreed with the user in conversation on 2026-12-09: **local
first, wire later**. **Stage 1 was built on 2026-12-09** (ndisc, unreleased
after 0.17.0; nplay, unreleased after 0.6.0). **Stage 2 was built on
2026-12-10** (§ 6): the `acquired` tag, see the end of this note.

Built as written, with two changes:
- **The Apple Music importer is unchanged.** It never overwrote a source; it
  skips releases already in the catalogue, so there was nothing to append to.
- **Two sync triggers in SQLite** keep `source_labels` in step with every
  older code path that writes `source_label` alone (seed backfills, import,
  restore). Such a write means "this is the source", so the list becomes that
  one. The new write path sets both columns together, and the triggers stay
  out of it. Stage 1 (§ 3) is ndisc and nplay only
and changes nothing that is published. Stage 2 (§ 6) is the `release.v2`
change for glmps and nview, and waits on decisions that are still open.

This amends `docs/collections-design-2026-11-27.md` § 4, which says "A
**source** is a *fact* about a release — where it came from. One per
release". It is still a fact, but a release can have **several** of them: the
same album bought on Bandcamp and on Apple Music, or a record-shop copy plus a
download. Forcing one meant choosing between two true answers.

## 1. The ask

- A release can have **up to 5 sources**. The number is a sane cap, not a
  model limit; five dots still fit a cover chip.
- **Every source shows**, as one dot each, where the source dot is today.
- This also settles the "which one do I pick" problem. Neither has to lose.

## 2. What exists (read 2026-12-09)

- **ndisc stores one `source_label`** per release (text, local only, never
  published). On Linux: 1,475 of 2,075 releases have one (Record Store 445,
  Apple Music 373, Apple Music (partial) 307, Bandcamp 112, Planet Mu 76, CPU
  Records 72, Boomkat 43, Bleep 19, Warp 12, Radio Archive 12, Promo 4).
- **Colour and flags are per name**, in the frontend: `SOURCE_PLATFORMS`
  seeds plus the user's `ndisc.sources` overrides in local storage
  (`src/lib/source.ts`). "(partial)" is a suffix on the name, sharing the
  base name's colour.
- **The Rust side uses `source_label` in about 30 places.** These cover:
  - the source filter and `list_distinct_sources` (the filter's counts);
  - the Apple Music importer, which writes "Apple Music" or
    "Apple Music (partial)";
  - merge (`fold_str`, survivor wins);
  - restore (undo of a delete);
  - the two seed backfills (CPU Records and Bandcamp) in `open()`;
  - the row mapping and tests.
- **The frontend reads `sourceLabel` in about 37 places**: `source.ts` (the
  colour, pairing, partial and summary rules), BatchEditView (13),
  AddReleaseForm, ReleaseDetail, StatsView, ReleaseList, MergeConfirm and
  CoverGrid.
- **The `source` URL is separate.** It's a reference link, mostly Discogs, and
  is what reaches the wire. This design leaves it alone.
- **nplay** draws whatever ndisc writes to `cover-marks.json`: one colour and
  one partial flag today.

## 3. Stage 1 — local, ndisc and nplay

### Storage: a list, with the first one mirrored

- **New column `source_labels`**: a JSON array of source names, ordered, at
  most 5, no duplicates (case ignored). The names are exactly today's labels,
  "(partial)" suffix included, so every colour, flag and override keeps
  working by name.
- **`source_label` stays**, always equal to the first entry, written by the
  same statement. It's the "primary". Everything that needs one answer (sort,
  the existing tests, older code paths) keeps working unchanged, and a
  downgrade to an older ndisc still sees a sensible single source.
- **Migration:** `source_labels = [source_label]` where a label is set, else
  `[]`. One `UPDATE`, idempotent.
- **One write path in Rust** (`set_release_sources(id, names)`) trims,
  de-duplicates, caps at 5 (refuses a sixth, rather than dropping one
  silently) and writes both columns. `set_release_source` becomes "replace
  the list with one", so existing callers keep their meaning.

Chosen over a child table: SQLite's JSON functions (`json_each`, bundled)
cover the filter and the counts, and a single row stays a single row for merge,
restore and the batch editor.

### Rules that change meaning (in `source.ts`)

| Rule | Today, one name | With several |
|---|---|---|
| Source dot(s) | one dot, colour by name | one dot per source, in order |
| Neutral (Record Store, Unknown) | grey dot | a grey dot in its place |
| Digital half (`hasDigitalCounterpart`) | the source gives downloads | **any** source does |
| Physical half (`hasPhysicalCounterpart`) | source is Record Store | **any** source is Record Store |
| Partial copy (`digitalCopy`) | name ends "(partial)" | partial only if **every** digital source is partial. A full Bandcamp download beats a partial Apple Music copy |
| Summary text | "Source: Bandcamp" | "Sources: Bandcamp, Apple Music" |

### Filters, counts, merge, import

- **Source filter:** matches a release if **any** of its sources matches
  (`EXISTS (SELECT 1 FROM json_each(source_labels) WHERE value = ?4 COLLATE NOCASE)`).
  "Unset" means an empty list.
- **Filter counts and Stats:** a release counts once under **each** of its
  sources, so the counts can add up to more than the release total. The
  Stats view says so in its footnote.
- **Merge:** the survivor's sources first, then the loser's that aren't
  already there, capped at 5. This is the case this change helps most: merging
  an Apple Music copy into a Bandcamp copy now keeps both sources.
- **Apple Music importer:** unchanged (see Status). A new release starts with
  its one Apple Music source.
- **The two seed backfills** in `open()` (CPU Records, Bandcamp) only touch
  releases with no source; unchanged apart from writing both columns.

### Editing

- **Release card:** the source field becomes a row of chips, one per source,
  each with its own dot. **+** adds one, from the same list of names as now
  (up to 5); **×** removes one. Dragging a chip to the front makes it the
  primary; no drag needed for anything else.
- **Batch edit:** today's "set source" keeps its meaning, replacing the list
  with one. A new **"add source"** appends a source to every selected release
  that has room, and reports any that were already full.
- **Add release form:** one source as now; more can be added on the card.

### The marks, ndisc and nplay

- **ndisc's chips** (list row pill, cover chips at three sizes, the release
  card's medium row) draw the medium ring and then one dot per source on the
  same background. At the cover wall's size: the first two dots, then a small
  "+n".
- **`cover-marks.json` version 2:** each mark gains
  `sources: [{ name, color, partial }]`, in order. `color` and `partial` stay
  too, describing the primary, so nplay 0.6.0 keeps drawing one dot until it
  is updated.
- **nplay:** draws the dots from `sources` (the same "first two + n" at its
  small size), and falls back to `color`/`partial` for a version-1 file.

## 4. Order of work

1. **ndisc backend:** column, migration, `set_release_sources`, filter and
   counts via `json_each`, merge, importer, restore, tests. Release list and
   card read `sourceLabels`.
2. **ndisc frontend:**
   - `source.ts` rules for several sources;
   - the chips: list pill, cover grid, card;
   - the card editor;
   - batch "add source";
   - Stats footnote;
   - `cover-marks.json` v2.
3. **nplay:** read v2, draw the dots.
4. Release ndisc and nplay together; CHANGELOGs; this note's status.

Estimate: two to three days, most of it in ndisc's frontend.

## 5. Open questions (stage 1)

1. **Platform vs seller is not split here.** "CPU Records" stays a source name
   with its own colour, exactly as today. The split (`collections-design`
   § 4) is still wanted, but it is a separate change. Multiple sources make it
   less urgent: a CPU release bought on Bandcamp can simply list both, if you
   want both dots.
2. **"(partial)" stays a suffix on the name**, not a per-entry flag. Moving it
   to a flag would be tidier but changes the vocabulary (307 releases, the
   counts, the overrides) for no visible gain now.
3. **Should collections suggest sources?** A release filed in both *Apple
   Music* and *Bandcamp* collections arguably has both sources. Proposed: no
   automatic link. Collections are your decisions and sources are facts (the
   collections design's own line), but a one-off "suggest from collections"
   tool could come later.

## 6. Stage 2 — the wire (later)

Not designed here; recorded so stage 1 doesn't block it.

- glmps (×3 forks) and nview only see the published `source` URL today. They
  need a repeatable source tag in `release.v2`, which is a coordinated contract
  wave (SHA bump, every reader re-vendors), then a republish.
- **Decisions waiting there** (see the suite source-picture plan):
  - publish the platform, the seller, or both;
  - whether to publish where things were bought at all (a privacy choice);
  - the Apple Music XML import on macOS and the Bandcamp tally across the
    three boxes, which were planned before that republish.
- Stage 1's `source_labels` is what stage 2 would publish from, so nothing
  built now is thrown away.

### Stage 2 as built (2026-12-10)

Decided with the user on 2026-12-09/10:
- **Publish the name and the colour.** Users name their own sources and pick
  their own colours, so readers draw what they're given; there is no fixed
  list on the reader side.
- **Republish later**, after the Apple Music XML import on macOS and the
  Bandcamp tally across the three machines.

The tag: `["acquired", <name>, <colour>, "partial"?]`, one per source, in
order, at most five. `<name>` has any "(partial)" suffix taken off (the fourth
element says it); `<colour>` is `#rrggbb` or `""` for grey. Added to
`release.v2.json` as an optional repeatable tag (additive amendment, new SHA),
re-vendored by glmps (three forks) and nview. Readers fall back to the `source`
link's platform when a release has no `acquired` tags.

Source edits now mark a published release stale. A colour change does not
(it would touch every release from that source); republish to carry it.

