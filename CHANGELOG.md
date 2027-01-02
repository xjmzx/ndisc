# Changelog

**Contract:** `release.v2` @ `b2e2524831d1d92595972024363b757e65fd0ba9c60d8ee17ecdabd6dbffcda8`
(2026-12 additive `acquired` tag — one per source; 2026-11b genre round — 74 active slugs, up to 5 genre slots)

**Feed contract:** `feed.v1` @ `077fe7a6f70831ccf7c9640185c29e0b9c289ea22a1e4283064a1803ed1ea50c`
(kind:31239 feed-note channel — frozen 2026-06-23, pinned by `mod schema_feed_v1`)

**Clip contract:** `clip.v1` @ `9650699f8d133c2e32250dc436eb7f6deb03dddc5e2204b5402e5a76d3a2469e`
(kind:1063 clip/sample provenance — **provisionally pinned, not yet frozen**;
guarded by `mod schema_clip_v1`. Flips frozen when ntree + nsmpl emit the tag set.)

ndisc now sits on two frozen contracts — `release.v2` (the discography wire) and
`feed.v1` (the feed-note channel) — each on its own SHA, each moved as its own
coordinated wave. A third, `clip.v1` (the clip/sample provenance wire), is
**provisionally SHA-pinned** at the authority but not yet frozen — ndisc guards
the canonical file though `ntree` / `nsmpl` are its emitters.

ndisc uses two version axes — this app's semver (below) and the shared
`release.vN` contract (above). A contract change moves the whole suite in one
wave; an app-only change bumps ndisc alone. See
[`schema/README.md`](schema/README.md) → "Versioning & release cycle".

## Unreleased

## 0.29.0 — 2027-01-02

### Added
- **`catalogue.json` says which folders were merged into a release** and left on
  disk, as `mergedFolders`, so nplay 0.17.0 can show both copies as one album.
  Apps that read the file today are unaffected.

### Changed
- Merging, removing a copy, and un-ignoring or trashing an ignored folder now
  update the shared files at once, without waiting for a publish.
- When a release that others were merged into is itself merged into another, or
  removed as its copy, those folders follow it.

## 0.28.0 — 2027-01-01

### Added
- **`catalogue.json` lists releases that have no folder**, such as a record never
  ripped, so nplay can show the whole discography. They are in a list of their
  own, `withoutFolder`, and the apps that read the file today are unaffected.

## 0.27.0 — 2027-01-01

### Added
- **`catalogue.json` can be understood on another device.** Until now it found
  albums only by their full path on this computer. Each release now also says
  which named library folder it is in and where inside it, and its year.
- **It says whose discography it is, and how recent.** The identity is made once
  and kept in the database, so a copied database is still the same discography.
  Its date moves only when the contents change. Starting ndisc on a backup
  doesn't make the backup look newer.

Nothing is taken out, so nplay, ntree and nsmpl read the file as before. None of
them uses the new parts yet. Nothing here is published. This is step 1 of the
device sync plan in nref.

## 0.26.0 — 2027-01-01

### Added
- **A release can have up to five links**, such as its Bandcamp page, its Apple
  Music page and its Discogs master. The link box adds a link and no longer
  replaces the one that's there. The card lists them, and any can be moved to the
  front or removed. **Only the first is published for now**, so adding a further
  link doesn't make a published release need publishing again.
- **Merging keeps both releases' links**, and shows which ones it adds. If that
  would make more than five, it stops before changing anything.
- **A library folder can name the source of what it finds**: `"acquired": "Apple
  Music"` on a root in `roots.json`. New releases found there get that source,
  with "(partial)" when only some of the tracks are there.

### Changed
- A Discogs master or MusicBrainz release group is added like any other link,
  instead of being refused when there's already one.

## 0.25.1 — 2027-01-01

### Fixed
- **A scan no longer adds an album a second time when its folder name has an
  accent.** macOS opens one folder by several spellings of its name, and an Apple
  Music export and a folder scan write accents, and sometimes capitals,
  differently. Folders were compared as text, so a scan after an import added
  those albums again. The scan, the Apple Music import, the check that gives
  releases folders, and the "already linked" note now compare the folder itself.
  Duplicates already made are still there: merge them in Duplicate review.
- Merging two entries for one folder no longer lists that folder as ignored.
- **Duplicate review shows each folder in full.** It was cut off after a few
  characters, which hid the one thing two copies often differ in. The merge and
  *remove a copy* panels show it too.

## 0.25.0 — 2027-01-01

### Added
- **An Apple Music import can file into a collection**, with the preview a Discogs
  import has: the albums already here, the new ones, and those that look like one
  you have under a slightly different title, each with a choice. Albums already in
  the catalogue are filed too, and their details are left alone.
- **Setup asks which collection to file a Discogs or Apple Music export into.** It
  reads the file when you pick it, so a wrong one is refused there and then.

### Changed
- Setup no longer adds a Discogs release that looks like one you already have; it
  files the one you have.
- When a complete and a partial Apple Music album share a folder, the complete one
  is the one imported.

### Fixed
- A release with no medium recorded stopped the Discogs preview.

## 0.24.2 — 2027-01-01

### Added
- In the Discogs preview, each new release can be added or skipped. All are added
  unless you say otherwise.

## 0.24.1 — 2027-01-01

### Fixed
- **The Discogs preview counted some releases as new that were already here**: a
  second edition of one that is also in the export, such as a record and its
  files, and one whose artists are written another way but whose catalogue
  number and title agree. Both are now among those to check.

## 0.24.0 — 2027-01-01

### Added
- **A Discogs collection import can file into a collection.** It files the
  releases that are already in the catalogue as well as the new ones, so your
  Discogs collection can be a collection here. The name is yours to choose, and
  a collection made this way can be left unlocked.
- **A preview before a Discogs import**: how many releases are already here, how
  many are new, and which look like one you have under another edition. For each
  of those, choose to use yours, add another, or leave it out.

### Changed
- A CSV that isn't a Discogs collection export is refused.

## 0.23.3 — 2027-01-01

### Fixed
- **Discogs tracks numbered 1.10 and up are all counted** when the listing pads
  its numbers (1.01, 1.02 … 1.12). Since 0.22.0 they were taken for parts of one
  track, so a 36-track DVD expected 30. Press enrich on a release to correct a
  count it already has.

## 0.23.2 — 2027-01-01

### Fixed
- **A folder that another release uses can't be trashed or ignored.** When
  several entries point at one folder, or one's folder is inside another's,
  deleting an entry with its files took the others' files too, and resolving a
  duplicate could do the same. Both now refuse and name the other release.
  *Remove and don't re-import* refuses as well when the folder is shared. The
  delete dialog says why an option is off; *Remove from library* always works.

## 0.23.1 — 2027-01-01

### Fixed
- `catalogue.json`, `published.json` and `cover-marks.json` are replaced whole.
  They were rewritten in place, so another app reading at that moment could get
  half a file, and ntree could miss a publishing lock.

## 0.23.0 — 2027-01-01

### Added
- **A colour for each collection.** Every row in the collections menu has a
  swatch. Click it to OK the colour ndisc offers, shuffle for another, or set an
  exact one with the picker or as hex. The first offer is the source's own colour
  when the collection is named after one (Bandcamp, Apple Music); otherwise it is
  random, kept apart from your other collections' colours. A new collection is
  offered one as soon as it is made. Nothing is saved until you OK it, and
  **None** takes it away again.
- `catalogue.json` carries a collection's `color` (`#rrggbb`) when it has one, and
  nplay 0.13.0 draws its button in it. Colours are local and never published.

## 0.22.0 — 2027-01-01

### Added
- **A video counts as a track when the audio falls short of the expected total.**
  Discogs lists the videos of an enhanced CD or a CD + DVD among the tracks, so
  15 audio files and a video are now 16 of 16, in the track dots and the
  Incomplete count. The tooltip says how many are video. On a release whose audio
  is already complete, a video changes nothing.

### Fixed
- Parts written with a dot and a letter on Discogs (8.a, 8.b, 8.c) count as one
  track, like 8a and 8.1.

## 0.21.1 — 2027-01-01

### Fixed
- **Dotted parts on Discogs count as one track too**: 13.1 and 13.2, like 13a and
  13b. Sets that number their tracks by disc (1.1, 1.2, 2.1) still count every
  row. Press enrich on a release to correct a count it already has.

## 0.21.0 — 2027-01-01

### Added
- **A mix in one or a few files no longer looks short of tracks.** Its track dots
  are all filled ("2 files · 31-track mix") and it leaves the Incomplete count.
  - When every file has an `.ndj` tracklist of the same name, the tracklists
    decide: together they must list at least three quarters of the expected
    tracks, so one side of a tape does not pass for both.
  - With no tracklists, the category must be "mix", every file 30 minutes or
    longer, and there must be a file for each disc (AVI and MKV need a tracklist,
    as their length can't be read).

  Read from the folders each time, like lyrics; the file counts and what is
  published do not change.

### Fixed
- **Lettered parts on Discogs count as one track.** A CD track that holds several
  pieces is listed there as 13a, 13b and 13c, and each was counted, so a 23-track
  mix CD expected 30. Press enrich on a release to correct a count it already has;
  a published release then needs republishing. Record sides (1A, 1B) still count.

## 0.20.1 — 2027-01-01

### Fixed
- **A scan now finds releases that are only video.** A mix video or a VHS rip in
  its own folder is added like any other release, named from its folders, with
  the file type as its format. Before, only folders with audio were found.
  Left out: videos loose in the library folder, videos inside another release's
  folder, and "Unknown Album" folders, where iTunes keeps single music videos.
- **Refresh keeps the label on a video-only release.** It used to clear it,
  because there are no audio tags to read one from.
- Linking a folder that has only video no longer warns about missing audio.

## 0.20.0 — 2026-12-30

### Added — collections for the other apps

- **`catalogue.json` carries the collections**: their names in ndisc's order, and
  which ones each release is in. Retired collections are left out. nplay shows a
  button for each. The file stays on this machine, and nothing about publishing
  changes.
- The file is also refreshed at launch, not only after an edit or a publish.

## 0.19.0 — 2026-12-10

### Added — sources on the wire (stage 2)

- **Published releases carry their sources.** Each source goes out as one
  `acquired` tag, in order: `["acquired", <name>, <colour>, "partial"?]`, with
  your own name for it and the dot colour you chose (`""` for grey). glmps and
  nview draw one dot per tag. Design: `docs/multi-source-design-2026-12-09.md`.
- **Contract:** `release.v2` amended additively (optional, repeatable
  `acquired` tag, up to five); SHA `1c3169bb…` → `b2e2524c…`. The v2 full
  fixture gains three `acquired` tags. glmps (all three forks) and nview
  re-vendor in the same wave.
- The source colours, which live in this window's storage, are handed to the
  backend (`set_source_palette`) after every reload and colour edit, and kept
  in the config, so a publish carries them even before the window has synced.

### Changed

- **Changing a release's sources now makes a published release stale**,
  like any other published field (card, batch Set/Add source). Changing a
  source's *colour* doesn't mark anything stale: republish to update readers.
- Releases published before this carry no `acquired` tags until republished;
  ndisc's relay check will show them as differing from the relays until then.

## 0.18.0 — 2026-12-09

### Added — up to five sources per release

- **A release can have several sources**, up to five: the same album bought on
  Bandcamp and on Apple Music, or a record-shop copy plus a download. The first
  is the primary. Design: `docs/multi-source-design-2026-12-09.md`.
- **One dot per source**, in order, wherever the source dot was: the list row,
  the cover grids and the release card. The cover wall shows the first two and
  a small "+n".
- **The release card edits the list:** each source keeps its own editor (name,
  colour, "gives downloads"); **+** adds one, clearing a name removes it, and
  the arrow beside a source makes it the primary.
- **Batch edit has "Add source"**, which adds a source to each selected release
  that has room. "Set source" still replaces them all with one.
- `cover-marks.json` version 2 carries every source's dot (`sources`), for
  nplay. Version-1 readers still get the first.

### Changed

- **The source filter matches a release if any of its sources does.** The
  filter's counts and the Stats view count a release under each of its
  sources, so they can add up to more than the number of releases. "No source"
  is now counted directly.
- **Merging two releases keeps both releases' sources**, the survivor's first.
- **Digital and physical copies take every source into account.** A release has
  a download if any of its sources gives one. It's only "partial" if every
  download source is partial: a whole Bandcamp download beats a partial Apple
  Music copy.

Nothing about sources is published; the `source` link on the wire is
unchanged.

## 0.17.0 — 2026-12-09

### Added
- **`cover-marks.json` for the rest of the suite.** ndisc writes the mark it
  draws on each cover (medium, source colour or grey, partial copy, the hover
  text, and the genre dots) to the suite directory, so nplay's Home grid can
  draw the same mark. It's computed with the cover grids' own rules, after every
  reload and every source-colour edit, and rewritten only when a mark changed.

## 0.16.2 — 2026-12-09

### Added
- **`catalogue.json` marks locked releases** (`"locked": true`, version 2), so
  ntree can refuse to publish clips of them. It's rewritten after every rescan
  and every collection change (filing, removing, locking, deleting), not only
  on publish.

## 0.16.1 — 2026-12-09

### Added
- **A "Locked" choice in the publish-state filter.** It lists every release
  in a locked collection, such as your mixes, whatever its state.
- **A lock chip by the release name** on the release card, naming the
  collection that locks it. Before, the only sign was a greyed-out Publish
  button.

### Changed
- **"Never" in the publish-state filter leaves locked releases out**, so it
  lists only what you still mean to publish.

## 0.16.0 — 2026-12-08

### Added
- **More than one library folder.** Rescan now also walks every source root in
  the suite's `roots.json` (`~/.config/ndisc-suite/roots.json`), not just the
  library folder. A root that isn't there, such as an unmounted drive, is
  reported and skipped; the main library still scans. Without the file,
  nothing changes. Design: `docs/library-roots-design-2026-12-08.md`.
- **A root can file what it finds.** Give a root a `collection` and new
  releases found under it are filed into that collection as they are added.
  If there's no such collection, a locked one is made, so those releases
  never publish. A `category` sets their category, for example `mix`.
- The rescan prompt lists every folder and where its releases are filed. The
  summary gets a "new" count per extra root, or "missing" when its folder isn't
  there.
- `catalogue.json` gains a `roots` map (name → folder) next to `libraryRoot`.
- **The Library folder dialog lists every folder.** Under the main folder,
  each extra one shows its name, its path, the collection its new releases go
  to and whether that collection is locked, or "not found" when its drive
  isn't mounted.
- **The startup check covers the extra folders.** A missing one warns, the
  same as a missing main folder, instead of going unnoticed until a rescan.
  It has no *Fix* button, because the fix is to mount the drive (or change
  `roots.json`), not to pick a new main folder.

### Fixed
- **An unmounted drive no longer turns its releases into orphans.** Rescan
  and *Re-read tags & art* leave releases under a missing library folder
  unread and count them as "not mounted". They used to be listed as orphans,
  each with a Delete button. This applies to the main folder too, for
  *Re-read tags & art*.
- **The header counts and "scanned … ago" update after a rescan.** They
  stayed stale until something else refreshed them. The same goes for fixing
  or deleting an orphan.

### Changed
- Trashing an ignored folder, or a release's folder, is allowed inside any
  library root, not just the main one. Clearing missing ignored folders keeps
  the ones under a root that isn't there, so they aren't read as gone.

## 0.15.0 — 2026-12-06

### Added
- **Genre dots on the cover views.** Up to five, in the same colours and the
  same order as the readers use, with the full list on hover. ndisc has had
  the genre data all along; the cover views were the one place that didn't
  show it.

### Changed
- **What you have and where it came from now read as one mark, on every cover
  view.** They were two chips side by side, about two separate things. The
  medium glyph, the word where there's room for it, and the source dot now sit
  on one background: filled for physical, hollow for digital, and the dot's
  colour for the platform. The cover wall gets the same mark a size smaller.
  This is how glmps and nview have always drawn it — the cover views are the
  newest thing in ndisc and had drifted.
- **The large cover view shows the source too.** It used to show the medium
  and nothing else, not even on hover, so it was the one view that couldn't
  tell you where a release came from. Every cover view now names the medium,
  what you have, and the source on hover.
- **Add Release has its own placeholder** where the cover will go, instead of
  the blank square the rest of the app uses.

### Fixed
- **The source box no longer clips its own suggestions.** The input was
  narrower than the list it drops down, so longer platform names were cut off
  mid-word in both the release card and batch edit.

## 0.14.0 — 2026-12-02

### Added
- **Save a Discogs master or MusicBrainz release group as a source**, when
  there's no exact release to link to. It's never saved as an ID, and never
  replaces a real source. A link that only repeats the release's own ID isn't
  a real source, so it can be replaced. Until nview and the glmps sites are
  updated, they hide a Discogs master when the release also has a Discogs ID.
- **Use a release page on any https site as a source.** The link box removes
  tracking codes, and refuses home pages, short links, and links that look
  private, such as orders, downloads, and accounts. It can't catch every
  private link, so check each one before you save it.
- **See a source before it's saved.** Sources are published, so the link box
  and the Add Release form show the exact link first. The link box also shows
  any source it would replace.
- **Remove a source** with the × beside it on the release card. If the release
  has an ID, the ID's link takes its place.

### Changed
- **A link to a different Discogs or MusicBrainz release now counts as a real
  source.** Setting or clearing an ID no longer replaces it.

## 0.13.1 — 2026-12-02

### Fixed
- **The Discogs CSV import no longer copies your Collection Notes into
  release notes.** Release notes are published, but Collection Notes can hold
  private details, such as what you paid or an order number. Sleeve condition
  is still added. **Notes from earlier imports aren't changed, so check any
  releases you imported from Discogs.** If you find private details, remove
  them and publish the release again. That replaces the old version on relays
  that accept the update, but other relays and people may still have a copy.

## 0.13.0 — 2026-12-02

### Added
- **Sort the cover grids by year.** An **artist / year** switch beside the
  layout buttons sorts all three grids, and ndisc remembers your choice. Year
  order is newest first, then artist and title, with "No year" last. Years
  follow on from each other. Each starts with its year, its number of
  releases, and a faint line that ends at its last cover on that row. nplay
  uses the same year labels. The list keeps its artist order, and bulk publish,
  bulk unpublish and filing act on the same releases in either order.

### Changed
- **The two smaller grids show each release's source** instead of its medium:
  the list's source dot, with its colour and partial fade, on a small dark
  chip. Hover over a cover to see its source and which copies you have. The
  large grid still says digital or physical.

### Fixed
- **Cover grids could stop loading more covers** after a filter or search
  change, even if you kept scrolling. If a reset and a page load landed in one
  update, the grid could stop checking whether you'd reached the bottom.

## 0.12.0 — 2026-12-01

### Added
- **Any source can be partial.** End a source's name with `(partial)`, as in
  `Bandcamp (partial)`, when it only gave you part of a release. It keeps that
  source's colour and *gives downloads* setting, and its dot fades from left
  to right in the list, source field, source filter, and Table. Stats draws
  its bar paler. Missing tracks don't make a source partial. Any separate
  settings saved for a `(partial)` name are no longer used.
- **A `physical` label in the list**, after the format, on every release you
  have physically.

### Changed
- **The card's medium row shows which copies you have**, digital and
  physical, and replaces the *+physical* / *+digital* tick box. The main
  medium, which is what's published, is fixed. Click the other to turn it on
  or off. That choice is local, as before, and never marks a release stale.
- **A Discogs link no longer means you own the record.** Most digital
  purchases have one, so it marked most digital releases as physical. A
  digital release now counts as physical by default only if its source is
  Record Store. Choices you've already made are kept.
- **The physical filter finds everything you have physically**, including
  digital releases you also have physically. It used to go by the main medium
  alone. **Bulk publish, bulk unpublish, and filing into a collection act on
  what the list shows, so with this filter on they now include those releases
  too.** The digital filter still goes by the main medium.
- **The publish and source dots are flat and the same size.** Physical
  releases no longer have a spindle hole. The source dot's tooltip says which
  copies you have.
- **Record Store, Unknown, and no source share one grey**, so the first two
  no longer take a colour of their own. Stats uses the same grey for any
  source without a colour.
- **The collections menu is clearer.** Filing appears only when there's a
  collection to file into. It says how many releases *File* will add, and
  its tooltip warns you if the collection is locked. *Remove* also gives the
  number, and the box for naming a new collection looks like one.

### Fixed
- **An empty folder no longer counts as a digital copy.** If a physical
  release's folder was checked and has no tracks or videos, the release is
  physical only, even if its source gives downloads. Your own choice for that
  release still wins. A folder that hasn't been counted yet still counts.

### Notes
- Nothing published changes: the contracts and the database are the same.

## 0.11.7 — 2026-11-30

### Fixed
- **A row's thumbnail falls back to the local cover file when the published
  one will not load.** `coverImageSrc` returns the web URL whenever there is
  one, so a list of a thousand rows puts a thousand requests to the Blossom
  server in flight at once. A dropped request latched the dashed placeholder
  for the rest of the session, and the row read as "no cover" although the
  file was on disk and the URL served perfectly when asked again — which is
  why the same release could show art in the grid and none in the list. The
  thumbnail now tries the chosen source, then the local file, then the
  placeholder, remounting the image between attempts so the retry really
  fetches. Nothing about which cover is canonical changes: the published URL
  is still what is tried first and still what readers see.

## 0.11.6 — 2026-11-30

### Changed
- **The cover download moved next to the cover URL, beside the upload.** It
  had been sitting in the release action row between *Open the cover in the
  file manager* and *Choose a cover image* — three image buttons in a row, two
  of them added the same day. Hitting the wrong one is easy, and this is the
  one that acts immediately: it fetches the published cover and writes it into
  the release folder, which on an externally managed library means writing
  into another application's folder and silently re-pointing the release away
  from its cover directory. It now sits with the upload button on the cover-URL
  line, where up and down arrows read as the two directions of one thing and
  the pair is next to the URL both act on.

## 0.11.5 — 2026-11-30

### Added
- **Choose a cover image for a release.** Every other route to
  `cover_art_path` derives it from the release's own folder — *Match local
  covers* and *Extract embedded artwork* write there, a refresh reads
  `find_cover_deep` over it, the published-cover download lands in it. That
  holds while the audio tree is ours to write to, and fails when the library
  belongs to another application or sits on removable media and its covers are
  kept in a directory of their own: ndisc could *read* such a path but had no
  way to create one, so a cover placed there by hand stayed invisible. A new
  button in the release pane opens a file dialog and points the release at
  whatever you pick. It copies and moves nothing, and does not mark the
  release stale — the published event carries `cover_art_url`, so a local path
  is invisible to a relay. The backend command validates that the file exists
  and has a cover-image extension before writing.

## 0.11.4 — 2026-11-30

### Added
- **Reveal the cover file when it is not in the release folder.** The folder
  button opens a release's own directory, which was always where its cover
  lived. That stops being true for a library we do not own: on the macOS
  catalogue 1,315 of 1,483 releases have their audio inside Music.app's
  managed media folder on a removable disk, so their covers now sit in a tree
  of their own and the folder button lands nowhere near them. A second button
  beside it reveals `cover_art_path` itself, shown only when the cover is
  outside the release folder — 982 rows there, and none of the 160 whose cover
  sits beside its own audio. The containment test compares against the folder
  path plus a separator, so a sibling whose name merely starts the same way
  (`…/Quique` against `…/Quique (Redux Edition)`) is not read as a parent.
  Making the cover root the app's own setting, rather than a convention kept
  in machine notes, is in [`docs/backlog.md`](docs/backlog.md) § "Covers when
  the library is not ours to write to".

## 0.11.3 — 2026-11-30

### Changed
- **The Apple import keeps Apple's album name.** It used to strip a trailing
  `- EP` / `- Single` into `category` and store the shortened title. Every
  other route into a title — relink, per-release Refresh — takes the file's
  tag verbatim, so the two disagreed by construction and a library scan
  reported drift on releases nobody had edited: 441 of them on the macOS
  catalogue, 405 of which were exactly this suffix. The suffix is still read
  for `category`, so nothing is lost; it is simply no longer removed from the
  title. `match_key` splits the suffix off itself, so de-duplication against
  the catalogue and within an export is unchanged — a new import still
  recognises an existing `Blen` when Apple calls it `Blen - EP`.

### Fixed
- **The `- EP` suffix is matched without regard to case.** `- Ep` slipped
  past a case-sensitive `strip_suffix`, so those albums kept the suffix in the
  title *and* were filed as `album` — the one outcome the split exists to
  prevent. Two releases in the macOS catalogue showed it (`De:10.02 - Ep`,
  `Stonetapes001 - Ep`).

### Added
- **Drift review can take the files' values for every listed release**, beside
  the bulk that writes yours into them. The dialog had a bulk one way only, so
  a catalogue that wanted the files' spelling faced one click per release —
  441 of them here. Both bulks keep their two-step confirm, and neither stops
  at the first failure: a release that cannot be settled is counted, named and
  left in the list.

## 0.11.2 — 2026-11-29

### Fixed
- **The publish strip says when it cannot read the locks, instead of drawing
  the same strip as an unlocked library.** The "n won't publish · publishing
  locked by …" line is built from a lookup whose failure used to fall back to
  zero — and zero is indistinguishable from "nothing here is locked", which is
  the one wrong thing a safety feature may say. Found on this Mac with 1,322
  releases in a locked collection and no line on screen. A failed or
  unanswered lookup now reads `lock check failed · …` in the strip and
  `· lock state unknown` on the publish confirm. The lock itself is unchanged:
  it is enforced in Rust at both publish paths, so what failed here was the
  explanation, never the refusal.

## 0.11.1 — 2026-11-29

### Fixed
- **The Apple Music import no longer turns away an album because another
  album in the same export has a similar name.** Its duplicate key ignores
  bracketed qualifiers and a trailing EP/Single, which is right for finding
  one album under two spellings and wrong for two albums: it collapsed
  *Halloween* into *Halloween (Part Two)*, both of Killing Joke's *Change*
  mix sets into one, and three EPs into the albums they share a name with.
  Where an album has a folder of its own that no release has claimed, that
  folder is now its identity and the key no longer gates it; an album with
  no folder is unchanged. On this Mac's 1,325-album library that is 15 real
  releases recovered, taking the import from 1,307 to 1,322. An album the
  catalogue already holds is still skipped, and two albums in one folder are
  still one release.
- **The import dry run now predicts what the import does.** It did not model
  the `file_path` check added in 0.10.6, so it promised one release more than
  it delivered, and its *in catalogue* count silently included albums that
  were nothing of the kind. It now reports the three reasons apart: already
  in the catalogue, folder claimed by another album, and (with no folder) a
  repeat of another album.

## 0.11.0 — 2026-11-29

### Added
- **Collections.** Several named sets of releases in one catalogue, such as
  a Bandcamp library beside an Apple Music one, or mixes and samples kept
  apart from albums. A release can be in several collections or in none;
  **unfiled** is a normal state, and no collection is made for you.
  Design: `docs/collections-design-2026-11-27.md` (stage 2).
- **A collection is opened, not filtered.** A chip beside the version chip
  says which catalogue you are in. Open a collection and every view stays
  inside it: Home's list, Stats, the Table, Current's release picker, the
  header's counts, the source counts and *Export markdown*. The app always
  starts at **All releases**, which is never narrowed by anything a
  collection says.
- **Filing.** Filter the release list, open the chip and *File* what the
  list shows into a collection. With one open, *Remove these* takes the
  shown releases out again. On a release's card, a chip per collection
  files or unfiles that one release.
- **Rename, retire, delete.** From the chip's menu. A retired collection is
  hidden but keeps its filing; only a retired collection can be deleted,
  after a confirm. Deleting one never touches its releases.
- **Publishing locks.** A new collection is **locked**: nothing filed in it
  publishes until you unlock it (unlocking asks first). A release in any
  locked collection is refused by Publish and skipped by bulk publish,
  and the strip says how many won't publish and why. A lock never
  retracts what is already published, and never blocks an unpublish.
  Enforced in Rust at both publish paths, not only in the UI.

### Changed
- **Merging two releases** files the survivor into every collection the
  other was in.
- **The publish strip** names an open collection in its filter line
  (`in Mixes`) and counts its releases rather than offering to publish
  the whole library.

### Notes
- Two new tables, `collections` and `release_collections`, created on
  first open. Nothing published changes: collections are local and carry
  no wire tag yet (stage 3, optional).
- Known gap: undoing a release delete brings it back without its
  collections.

## 0.10.6 — 2026-11-27

### Added
- **Replace a shared label image on every label at once.** When the label in
  the form has an image other labels use too, and the URL field now holds a
  different one, a second button appears under Save: *Save on all N labels
  with this image*. After a confirm it swaps the old address for the new on
  every label that had it; names, websites, parents and art files are left
  alone. Publish the labels manifest once to send them all.

## 0.10.5 — 2026-11-27

### Added
- **A release on a sublabel shows its parent.** Beside the label field:
  `part of Clone`; clicking it opens Clone in the Labels view.

### Changed
- **PNG is no longer flagged.** Some artwork is better kept as PNG, so the
  cover check and the label-art check report a file's format but don't flag
  PNG, the PNG filter buttons are gone, and Export list no longer writes
  `png` or `ncover:convert` (ncover's Convert still works when chosen by
  hand). WebP, GIF and AVIF label art is still flagged as another format.

## 0.10.4 — 2026-11-27

### Added
- **Sublabels.** A label can name another label as its parent: an imprint
  or a series under a label, such as Clone's series or Warp's AI series.
  Set or clear it with the **Parent label** field on the label form. A
  sublabel shows `↑ Parent` and a parent shows `↓` followed by its
  sublabels, each one click away. In the label list a sublabel has a `↳`
  before its name, with its parent in the tooltip. One level only: a label
  with sublabels stays top-level. The parent is stored by name in a new
  `labels.parent` column. Design: `docs/sublabels-design-2026-11-26.md`.
- **Rename/merge carries families.** Renaming a parent moves its sublabels
  with it. A merge keeps the target's parent, or takes the merged label's
  when the target has none. The result stays one level deep.
- **`labels.v1` gains an optional `parent`** (kind 31238; still unfrozen,
  `schemaVersion` unchanged). An entry with a parent may omit `image`.
  glmps and nview ignore the field until they are updated to read it.
  Setting a parent lights the publish dot; labels without one fingerprint
  as before, so upgrading does not.

## 0.10.3 — 2026-11-26

### Added
- **"Is this file the published image?" on the label form.** Under the
  label's art file a line says whether that local file is the image at the
  address in the image field (`✓ this file is the image at the address
  above`) or not. When it differs, or the label has no address yet, **Use
  this file** uploads that exact file to Blossom and fills in its address;
  Save and publishing stay with you. The check hashes the local file and
  compares it with the SHA-256 a Blossom address is named by — nothing is
  fetched.
- **After Save the panel stays on the label just saved**, with a line
  saying it is saved in ndisc and the labels manifest still needs
  publishing, instead of falling straight back into the carousel.

### Changed
- **One "no art" image everywhere.** A release with no cover, a label with
  no image, the carousel's breather slides (the old "ndisc" wordmark cards)
  and feed notes without an image all show the suite's transparent no-art
  frame (`ndisc-no_cover_blank-sq.svg`) at half opacity, in place of dashed
  boxes, captions and icons. A cover that fails to load still says so. The
  label panel's frame has only a faint outline.

## 0.10.2 — 2026-11-26

### Added
- **The rename field says what Rename will do before you click it.** A line
  under the field reads `→ merges into "X" (N releases)` as soon as the name
  typed is another existing label, or says it is a rename to a new name, a
  case change, or a spelling tidy. A merge no longer shows itself only in the
  confirm dialog.

## 0.10.1 — 2026-11-26

### Fixed
- **The rename field could act on the previous label.** It kept the name it
  was opened on after another label came up in the panel, so *Rename* while
  looking at Satamile would have renamed Tresor. The field now closes as soon
  as a different label is shown.

## 0.10.0 — 2026-11-26

### Added
- **Rename / merge a label.** A pencil on the label panel renames the label
  on screen on every release *and* in the label list, in one transaction.
  Typing a label that already exists merges into it: the target keeps its own
  image, website and art pick, and an empty one is filled from the merged
  entry. An image shared by three or more labels counts as the placeholder,
  so a merge never trades real art for it. Names compare without case, so a
  case-only rename (`Firescope Records` → `FireScope Records`) works, and
  renaming a label to itself makes every release's spelling match. Changed
  releases that were on the relays go stale for republishing; the labels
  manifest shows its pending-changes dot as usual.

### Changed
- **Label art filenames: one forgiving key, one suggested form.** A label and
  a file in the label art folder are compared by one key everywhere
  (matching, the art pick fallback and Fill `_labels`): case ignored; `.`,
  space, `-` and `_` one separator; a trailing `label` after any of them
  optional; accents folded (`moatun-7` is *Móatún 7*); `μ` read as `mu`;
  apostrophes dropped. Fill `_labels` now writes the suggested form,
  `stuff-records-label.jpg`: lower case, dashes, `-label` on the end. Any
  other spelling with the same key still matches.

### Fixed
- **Fill `_labels` no longer writes a second file for one already there
  under another spelling.** It looked for the label's exact name (case and
  extension aside), so `Werk.Discs.label.jpg` did not count as *Werk Discs*'
  file and a fill copied `Werk Discs.jpg` in beside it.

## 0.9.2 — 2026-11-24

### Added
- **Update check on the version chip.** Once a day the chip asks GitHub for
  the latest published release (`/releases/latest`, so pre-release tags never
  count). When one is newer, a dot appears on the chip's corner; clicking the
  chip opens a popover with the status, a link to the release page, **Check
  now**, and a **Check daily** switch to turn it off. Notify-only: nothing is
  downloaded or installed. The same three files are vendored into ntree,
  nplay and nsmpl; see SUITE.md § Version format → Update check.

## 0.9.1 — 2026-11-22

### Fixed
- **A label's own file is its file whatever its extension.** n.cover's
  Convert turns `Peak Oil.png` into `Peak Oil.jpg` beside it, and both
  places ndisc records a label's art name an extension — so after a convert
  the label read as having **no local file**, and *Fill `_labels`* would have
  copied the PNG straight back in beside the JPEG.
  - A hand pick whose file is gone now falls back to a file whose name **is**
    the label's (`<Label name>.<ext>`, the name this app writes), and says so:
    "the picked file (Peak Oil.png) is gone — this one matches the name". A
    *close* match does not stand in: a pick is not something to re-guess from
    a near miss, so that stays "missing" and waits for a person.
  - *Plan fill* counts a label as already filled when any image for it is
    there, and names the file that **is** there rather than the one it was
    about to write.

## 0.9.0 — 2026-11-21

### Added
- **`_labels`, one clean label art folder under the library root.** Label
  art now has a home: `<library root>/_labels` (`/data/music/_labels`),
  one image per label named after it, written by ndisc. It is the default
  label art folder — the folder picker stays as an override — so it follows
  each machine's library root with no new setting. Review → Labels has
  **Plan fill…**: what filling it would copy from the folder in use (each
  matched master once, two names of one label sharing it) and download from
  Blossom (each label's own published image, never the placeholder, checked
  against the hash in its address), then **Fill _labels** (nothing is
  overwritten, every file is logged to `label-art-fill.tsv` in ndisc's data
  folder) and **Use _labels**, which points every label at its new file and
  reads label art from there. The old folder is not changed. Real plan: 305
  masters copied for 315 labels, 17 images downloaded for 19, nothing for
  249 (the placeholder). Stage 3e.
- **Library scans skip `_labels`.** The import and the scan never enter a
  folder of that name, even if it held audio: label art is not a release.

## 0.8.1 — 2026-11-20

### Added
- **The startup check counts labels.** "Catalogue loaded" reads e.g.
  "2,017 releases / 583 labels". On a database's first launch after the
  move to the database, before its labels are taken in, it shows releases
  only rather than "0 labels".
- **Export list for labels.** Review → Labels → Local files has **Export
  list**: one line per flagged label file, in the cover list's format
  (the label art folder, the label's file, its name, local and published
  size, format, flags, actions), for ncover's *From a list…*. Every line
  names its file, so ncover takes only that file from the shared folder;
  labels with no file are left out. Actions come from the covers' table,
  plus `ndisc:upload` for a master the label does not publish and `review`
  for a format ncover does not write. First real export: 76 lines — 14 to
  cap, 5 to square, 43 to upload, 5 to review, 15 to re-source. Stage 3c.

### Fixed
- **"Published is larger" counted the placeholder.** A label publishing
  the shared 1024 px placeholder was flagged as having a larger published
  copy of its 600 px master, though the placeholder is no copy of it. The
  flag is now set only when the published image is the label's own: 4
  labels instead of 43, and their export lines no longer ask for review.

## 0.8.0 — 2026-11-20

### Added
- **A label art folder.** The folder icon in the Labels list header sets
  where the label images are kept on this computer (per machine; the
  database does not hold the path). Each label is matched to a file there
  by name: the same words first, then the same words without "Records",
  "Recordings", "Music" and the like, then the same letters without spaces
  ("29 Speedway" finds `29speedway.label.jpg`). The last two are shown as
  close matches to check. A label's form shows its file, how it was found,
  and **Pick…** to choose one by hand (kept in the database as a file name)
  or × to go back to the name match. On the real folder 315 of 583 labels
  match (287 by name, 28 close); 51 files are unused. Stage 3a of label art
  getting the covers' checks.
- **Check label art reads the local files too.** With a label art folder
  set, Review's Labels tab has **Published images** and **Local files**.
  Local files sets each label's own file (size, format, dimensions, the
  covers' flags) beside its published image, with chips for low-res, over
  600 px, PNG, not square, another format, **Not its own image** (the
  label publishes an image that is not this file — usually the placeholder
  — so its master was never published; two names for one label sharing
  their own image are not counted) and **Published is larger**, plus
  **No file**, the labels to pick a file for. The inspector shows the two
  side by side. First run: 315 with a file, 268 without; 43 masters never
  published. Stage 3b.
- **Labels live in the database.** The label library (name, image address,
  website) was kept only in the app's webview storage, which has had to be
  restored by hand before. It is now a `labels` table in the catalogue
  database. The first time each database opens, the existing list is taken
  in unchanged — same labels, same order, duplicates and all — and the old
  webview copy is left where it was as a backup, no longer written. Clearing
  every label stays cleared: the backup is never read again. The published
  labels manifest (kind:31238) is built from the same list as before, so
  nothing republishes. Labels now belong to the catalogue they were made
  for: opening another database shows its own labels (the first time, a
  copy of the backup). Stage 2 of label art getting the covers' checks.
- **Review**, an overlay for the results of *Local covers vs Blossom* and
  *Check label art*, over the app like *Relays & servers* but nearly
  window-sized, with a Covers and a Labels tab and a Run button for each.
  A check's progress line stays where it was; when the check finishes, its
  summary line stays there too and Review opens on the results. Closing it
  loses nothing: the summary line (or its Review button) opens it again
  with ticks and filters as they were. An upload or a save to disk closes
  it while the list shows the progress, then opens it again. The results
  no longer fill the release list's column, and survive switching pages.
  While results are held, the Labels scan icon and the *Local covers vs
  Blossom* maintenance item open them rather than checking again; Review's
  *Run again* is the new check.
- **Review's inspector.** Click a row (a cover, or a label image) and it
  shows large on the right. A cover shows the file on disk and the
  published image side by side, each with its size, dimensions and path or
  address, why it is listed, and its own *Keep Blossom · save to disk* /
  *Keep disk · upload* where they apply, and *Open release*, which closes
  Review and shows the release on Home. A label image shows its size,
  format, host and flags, and every label that uses it, each one click
  from its edit form. Tick boxes still tick; the row around them inspects.
- **Check label art** (the scan icon in the Labels list header): the size,
  format and shape of every published label image, read from each image's
  first 128 KB, flagged as the covers' quality group is — low-res, over the
  publishing size, PNG, not square — plus another format, not on the
  primary Blossom server, or unreadable. An image several labels share is
  read once and lists them all, so 583 labels are 292 reads. Filter chips
  pick one flag; clicking a label opens it for editing. Read-only: nothing
  is downloaded whole, uploaded or published. Stage 1 of label art getting
  the covers' checks (docs/backlog.md, 4b).

### Fixed
- The label fingerprint's separator is written as `\u0000` rather than a raw
  NUL byte, which made git treat `LabelPanel.tsx` as binary (no diffs, no
  merges). The string is identical, so publish state is unchanged.
- **Two releases sharing one folder no longer take each other's cover.** A
  release folder holds exactly one `cover.*` — the siblings are removed on
  purpose, so every reader agrees which image is the cover — and nothing stops
  two releases pointing at the same folder. Both were gaps at the start of a
  **Reconcile published covers** run, so the second download deleted or
  overwrote the file the first had just written, and the run reported both as
  fixed. Only the first now writes; the rest are listed as *folder already
  claimed by another release in this run*, with the release that holds it
  named, and the Materialize count is again the number of files the run will
  write. **Keep Blossom** had the same ordering with the attic underneath it
  (nothing was lost, but a folder quietly ended up with one of the two covers);
  the second release is now left alone and says why.
  Found by auditing these jobs against the same bug in the GTK n.cover, which
  plans a whole run's output names for this reason. *Give every release a
  folder* already guarded against it and is unchanged.

## 0.7.7 — 2026-11-18

### Added
- **Keep Blossom.** In Local covers vs Blossom, ticked releases can take the
  published image as their cover on disk: it is downloaded, checked against
  the hash in its address, and written as `cover.*`. The file it replaces is
  moved to ndisc's `cover-attic` folder with a log line, never deleted.
  Nothing needs republishing. The upload button is now **Keep disk**.
- **Size and shape filters** on the covers that differ: larger on disk,
  larger on Blossom (over 5%), close (within 5%), same size; square or not,
  on disk and on Blossom. The buttons act only on ticked rows that are shown.
- **Labels: release-count filter** (100+ down to exactly 1, and 1–2).
- **Labels: one image for the long tail.** With "no artwork" on, set one
  image address on every shown label that has none (labels with art are
  never touched), with an Upload to Blossom button for it.
- **Labels: Upload to Blossom** in the label form.

## 0.7.6 — 2026-11-18

### Added
- **Local covers vs Blossom checks every published release.** Besides the
  covers that differ from Blossom, it now lists the ones it couldn't compare
  before: **published from elsewhere** (not on the primary server; upload the
  local file), **published with no file on disk** (sized and flagged; fixed
  by Reconcile published covers), and **no cover** (upload when a file is on
  disk that was never published).
- **Cover quality survey** in the same check: local covers with a long side
  under 400 px (worth a better source), over 600 px, PNG, or more than 2% off
  square, with filter chips. Read from each file's header; nothing changes.
- **Export list** writes the result as a text file for ncover: one line per
  release with the folder, the exact cover file, both sizes, format, what
  was found, and the action each needs (`resource`, `review`,
  `ncover:square`, `ncover:cap`, `ncover:convert`, `ndisc:reconcile`,
  `ndisc:upload`).

## 0.7.5 — 2026-11-18

### Added
- **Cover grid on Home.** A four-icon toggle in the release list's header
  switches between **Grid**, **Small grid**, **Cover wall** and **≡ List +
  editor**, the same control glmps uses. The grids take the full width and
  keep search and every filter; they load 60 covers at a time and add more as
  you scroll. Covers come from the local file first, with the published URL
  as the fallback. Clicking a tile opens that release in the list and editor.
  The chosen layout is remembered.

## 0.7.4 — 2026-11-17

### Added
- **Feed images on Blossom, by choice.** The Current note editor still takes
  an image link from any image host; an **Upload to Blossom** button beside
  it uploads a local image to the primary Blossom server and adds its
  address. **Move N images to Blossom** in Current's header copies images
  hosted elsewhere to Blossom (dead links that return a host's placeholder
  are refused), records each move with its old address, and leaves the
  changed notes as drafts until you republish them. The originals are not
  deleted.
- **Drafts show their images** as an icon with a count; the tooltip lists the
  URLs.

## 0.7.3 — 2026-11-17

### Added
- **Discogs token step in Setup**, after Fill the catalogue. Optional. Paste a
  Discogs personal access token and ndisc checks it with Discogs, shows the
  account's username, and saves it to the keyring only if Discogs accepts it.
  A token already stored can be checked the same way. Enrich needs the token;
  until now only the Enrich panel asked for it.

### Changed
- **Nostr identity is in the footer only.** The header's NIP-05 chip and
  forget-identity button are gone (they crowded the controls at narrow
  widths). The footer reads NIP-05 (or the display name when there is none),
  the short npub, a lock with the keyring store (the full sentence is its
  tooltip), and a small forget-identity button. SUITE.md's top-bar grammar
  now says the same.

### Fixed
- **Ignored folders: no bulk clear while the library folder is missing.** With
  the drive unmounted, every ignored folder read as "not on disk" and
  "clear N not on disk" would have emptied the whole ignore list. The button
  is now hidden, with a line saying why, and the command refuses as well.

## 0.7.2 — 2026-11-16

### Added
- **Apple Music library XML import** (a header import button beside the Discogs one, and Setup's
  Catalogue step). In the Music app: File → Library → Export Library. Tracks
  are grouped into albums; each album not already in the catalogue becomes a
  digital release: title without Apple's " - EP" / " - Single" (which set the
  category), year, "AAC 256" or "ALAC", tracks bought vs the album's total,
  discs, and Apple's genre where it maps cleanly to a slug. Source is
  "Apple Music", or "Apple Music (partial)" when only some tracks were bought.
  Albums already in the catalogue (artist + title, ignoring bracketed
  qualifiers and a trailing EP) are skipped and left untouched, so a second
  run changes nothing. A preview shows albums, already in the catalogue, new
  full and new partial, with a **Full albums only** option. The export has no
  label, catalogue number or store link, so those stay empty.

### Changed
- **Filter line colour.** In the Home feedback area the filter line (and the
  dot) match the list's publish-state dots: amber when filtering on stale, red
  on retracted, purple otherwise.
- **Bulk publish confirm is one line:** "Publishing is public and permanent:
  N kind:31237" (or "Unpublishing broadcasts deletions: N kind:5") with
  cancel and Publish / Unpublish, on a plain amber fill. The full explanation
  is the line's tooltip.

## 0.7.1 — 2026-11-16

### Changed
- **Home feedback area.** Release detail and Add release both end in one
  output area with a single dot that is always shown: muted with nothing to
  report, otherwise the colour of the most serious line (red, then amber, then
  purple). The publishing strip's filter line and errors moved into it, and
  Add release now confirms a save ("added artist — title").
- **Published signals are purple** (`--c-nostr`) everywhere: the publish
  result line, your upvote, the batch publish tile, reconcile / purge counts,
  "Relays agree", and the Feed and Contributors status lines.
- **Release detail layout.** Genres on one row, styles on the next; notes chip
  twice as wide; naddr shows the first 26 and last 16 characters.
- **Discs** use the rounded square throughout: solid with the count for a
  physical release (or digital ticked +physical), flat and muted for a
  digital-only release or an unset count.

## 0.7.0 — 2026-11-16

Includes 0.6.26, which was not released on its own.

### Added
- **Startup check.** ndisc now opens on a short checklist: database, library folder, signing key, publishing relay, Blossom server, catalogue. When everything passes, the app opens by itself. A warning or failure waits, with **Fix** on the row (the same controls as Setup) and **Continue anyway**; only a database that won't open blocks the app. The check is local and adds well under a second. Relays and Blossom servers are only tested for reachability on the first launch after an upgrade and after a Fix.
- **Setup**, for a new install (no database, or an empty one): database (create new or open existing), library folder, filling the catalogue (scan the library folder and/or import a Discogs collection CSV; the Apple Music XML import comes in 0.7.1), then the optional publishing steps: signing key (paste an nsec; it goes to the OS keyring), relay (your own, tested, including whether its NIP-11 document says it restricts writes; nos.lol, with a note that it doesn't keep old events; or later) and Blossom server. Opening an existing database with releases in it goes to the Startup check instead. **Setup…** in the ⋮ menu runs it again. Once a database exists, Setup can be closed with ✕: what was chosen so far is kept, the imports don't run, and an empty catalogue then gets the Startup check rather than Setup at the next launch.
- The window is dark from its first frame: the window and webview background colour is set in the Tauri config, and the page's background before its stylesheet loads, so a launch no longer flashes white. The page title is now `ndisc`.
- The startup screen uses the app's own frame: the ndisc wordmark and version chip in the header, the stack line and database path in the footer.
- Design: [`docs/onboarding-design-2026-11-16.md`](docs/onboarding-design-2026-11-16.md).

### Changed
- **Library maintenance menu** (release list ⋮): now only the five groups. **Set library folder…** and **Ignored folders…** moved into the **Library folder** dialog, under its jobs, which also shows the current library folder. **Relays & servers…** is gone from the menu: the relay and server summary beside **Publish library** opens the same window.

### Fixed (0.6.26)
- **Expected track total on a release linked to Discogs but never enriched.** A refresh treated any Discogs link as "Discogs owns the total" and left the stored total alone, even when Discogs had never supplied it, so a stale total from the import could never be corrected (*Luke Vibert Presents Amen Andrews* showed 14 of 23 against 14 files and a 14-track Discogs release). The total is now protected only once the release has been enriched from the Discogs release it is linked to; until then a refresh reads it from the files as for any unlinked release. A change in the total marks a published release for republishing, as before.

## 0.6.25 — 2026-11-15

### Changed
- **Library maintenance menu** (release list ⋮): the 19 items are now five groups — **Library folder**, **Covers on disk**, **Blossom**, **Relays & published**, **Catalogue data** — with **Set library folder…**, **Ignored folders…** and **Relays & servers…** under a divider. Each group opens a dialog that describes its jobs, marks the ones that list their changes before making them (*checks first*) or never write (*read-only*), and runs each with its own button. Results still appear in the summary panel under the toolbar. While a job runs, its group's icon pulses in the menu.
- Three jobs renamed so they are easier to tell apart: **Rescan library folder** is now **Find new folders**, **Scan library for changes** is **Re-read tags & art**, and **Rescan local covers** is **Match local covers**.

## 0.6.24 — 2026-11-13

### Changed
- **New icon**: the circled n.
- **Stats, Music**: four equal quarters (Genre, Country, Label, Source library), each a stacked bar of the largest few plus one "Other" segment, over a paged two-column legend of every row (16 a page), so no label or genre is out of reach. Genre counts genre tags (a release can carry up to five) and no longer lists genres nobody uses.
- **Stats, Library**: Media kind and Format side by side, above a taller year chart in which each decade is a full box and each year its own slot, with no gaps between years.
- **Stats header**: eight equal tiles: the Music and Library buttons (no outline) and the six totals.
- **Home**: the relay summary, Publish library and Unpublish library are three equal widths.
- **Labels**: names are no longer cut at 36 characters, only when the row is too narrow (the tooltip has the full name). The list runs in two columns and takes three fifths of the page, with an A–Z strip to show one letter (`#` for digits and symbols), a "by count" reset, and a toggle between release-count and A–Z order, A–Z with a heading per letter.

## 0.6.23 — 2026-11-13

### Added
- **Give every release a folder** (release list ⋮ menu): for each release with no folder, physical ones included, create `<library root>/<Artist>/<Title>` and attach it, so every release has a place for its artwork and a future rip. Names are made safe for every OS (`/ : ? *` and the like become `_`, trailing dots go), and an artist folder that already exists under another capitalisation is reused. A folder of that name that already exists is linked when no release owns it, and left alone and reported when one does. A check lists every folder first; nothing happens until you confirm. Nothing is published, and an empty folder reads as "no rip yet": the release is not refreshed, so its track counts are untouched. Run **Reconcile published covers** afterwards to download each release's published cover into its new folder.

## 0.6.22 — 2026-11-13

### Added
- **Tidy artwork names** (release list ⋮ menu): for each release folder that holds exactly one image, rename it to `cover.<ext>` (`.jpeg` becomes `.jpg`) and point the release at it. A check lists every rename first; nothing happens until you confirm. Never renames over an existing file, never publishes, and logs each rename (from, to, time) to `artwork-renames.tsv` in ndisc's data folder. Left alone and listed: a sole image in a subfolder, and one named like other artwork (back, tray, inlay, disc, label…). Folders with several images are only counted.

### Changed
- Extract embedded artwork names the file `cover.<ext>` when the release folder has no image yet, and `cover-extracted.<ext>` otherwise (it was always `cover-extracted`).

## 0.6.21 — 2026-11-13

### Fixed
- Local covers vs Blossom: one stalled read no longer slows the whole check. Sizing the published images keeps eight reads in flight and starts the next as soon as any finishes (it used to wait for each group of eight to complete), a read gives up after 15 s instead of two minutes, and a failed read is tried once more before it becomes a warning.

## 0.6.20 — 2026-11-13

### Added
- **Local covers vs Blossom** (release list ⋮ menu): finds every published release whose cover file on disk is not the image its event points at — by the SHA-256 in the Blossom URL, so nothing is downloaded for a match — and shows the two side by side with their sizes. Upload the ticked ones in one run, exactly as the per-release upload does (primary, then the mirrors, old address kept on record); each is left stale for the ordinary publish, nothing is published. Pre-ticked are only covers shrunk since publishing: the file changed after the last publish *and* the published image is a larger copy of the same shape. A larger published copy beside an unchanged file is flagged instead — there the disk copy is the poorer one.

## 0.6.19 — 2026-11-12

### Changed
- Add release: Enter in a field no longer saves — only the Save button does — and Save stays off until Digital or Physical is chosen (neither is preselected any more) and artist, title, year and format are filled, with what's missing named beside it.
- The source editor's tick is now "gives downloads", with a tooltip saying it applies to every release from that source, so it no longer reads as a second copy of a release's own +digital tick.

## 0.6.18 — 2026-11-12

### Changed
- Release detail: the cover is 200 × 200 (was 195) — half the 400 × 400 cover art, so it's pixel-exact on a 2× screen.
- Add release is laid out as a mirror of Release detail: the same 200 × 200 cover square (it previews the cover URL as you type it), with Digital / Physical, artist, title and year · format · condition beside it; under it the same rows as detail — cover URL | notes, then type · category · label · source · catalog · country · link, then electronic + genres — at the same widths; Save at the bottom where detail has its action bar.
- Release detail and Add release lay their fields out in the same three fixed rows (type · category · label · source / catalog · country · link / electronic + genres), 8px apart, and Add release's inputs take detail's resting style — faint fill, thin border, italic placeholders.
- Genres sit apart from the release's fields under a faint rule, the same divider that sets off the action bar.
- New genre picker, shared by Release detail and Add release: quick checkboxes for electronic, rock, jazz, hip-hop, reggae, pop and classical, then every other style and combining form as a removable chip, added from one "+ style…" field that suggests as you type — grouped like the contract, most-used first, with counts. Replaces the per-slot dropdowns; still five slugs at most, still saved in house order.
- Add release gains notes, the acquisition source and genres. The link box works as it does in detail — a Discogs or MusicBrainz release link links the release, a store link becomes its source.
- The Add release heading drops its + icon, so it lines up with a release's name in Release detail.

### Added
- A way back to Add release once a release is selected: a + button in Release detail's header, or click the selected release in the list again to deselect it.

## 0.6.17 — 2026-11-12

### Changed
- Labels have their own view: a tag button in the header, next to Batch edit, holds the label list and the label-art editor side by side at full height.
- Home: under the release card is now a single publishing row — a relay summary button (● 3 relays · 2 servers, the dot purple when every relay answers, amber when some do, red when none do) and Publish / Unpublish library side by side — so the release card keeps the column.
- Relays and Blossom servers moved to a **Relays & servers** window, opened from that summary button or the release list's ⋮ menu: one row per server with its full URL, relay health or primary/mirror role, and remove; add fields and Publish server list below.
- Add release and release detail no longer collapse: the card fills the column, so the publishing row sits at the bottom, level with the release list.
- Dropped the decorative section icons on the release list, release detail and publishing panel.

## 0.6.16 — 2026-11-12

### Added
- Ignored folders: tick boxes (shift-click for a run, plus tick-all) and a batch bar to Trash, Drop or Un-ignore many folders at once. Each asks once, then works through the list; a refused folder doesn't stop the rest.
- Ignored folders: trashed folders get **Drop** instead of Un-ignore — it removes the folder from the discography entirely. If it ever reappears at the same path, a rescan imports it.

## 0.6.15 — 2026-11-12

### Added
- Ignored folders: a Trash button on each folder still on disk moves it to the system Trash. The folder stays on the list, marked trashed, so a restored copy isn't imported; Un-ignore is the override. Refused for anything outside the library root or holding a release's folder.
- Ignored folders: "clear N not on disk" drops the rows whose folder is gone. Trashed folders are kept.

### Fixed
- Add Release: the source-URL example now shows a Discogs release link instead of a master link. ndisc links to the edition you own, and the link box rejects master links.

## 0.6.14 — 2026-11-10

### Added
- Batch edit: set or clear the notes on every ticked row at once, beside the existing source and label fields. Like label, it asks first and queues the rows for republishing.

### Changed
- Batch edit: the "comment" column is now called "notes". It always was the release notes, which are published as the event's content; the name suggested the files' own COMMENT tag.

## 0.6.13 — 2026-11-10

### Added
- **Apple Music Classical links** (`classical.music.apple.com/<country>/album/<id>`)
  are accepted in the link box. Classical shares Apple Music's album numbers,
  so the link is saved in the regular form, `music.apple.com/album/<id>` —
  it opens for anyone, without the Classical app, and colours the source dot
  as Apple Music.
- **Electronic checkbox** at the start of the genre line. Ticking it puts
  `electronic` first; the slots beside it hold the other genres and no longer
  offer `electronic`. What's published is unchanged: the same five ordered
  `genre` tags, electronic first when present.
- **Source link filter** (link icon): has a source link / no source link /
  any. Separate from the acquisition-source menu.

### Changed
- **Genres save in house order: electronic, then genres, then combining
  forms** (dub, acid, post, minimal…), each band keeping the order you gave
  it. `dub, reggae` is saved as `reggae, dub`, so the primary genre is a genre
  whenever there is one. The catalogue was brought into this order, and given
  the missing Discogs family genres, on 2026-11-10.
- **One image filter instead of two.** The web-image filter now uses an image
  icon, struck through for "no web image", and that state shows the inline
  URL box on each row — the job the separate "without a cover" button did.
  That button is gone; a local cover.jpg no longer counts, since publishing
  needs a web link.

## 0.6.12 — 2026-11-09

### Fixed
- **Discogs shop links no longer pass for Discogs releases.** Discogs' new
  shop (`newreleases.discogs.com/release/<n>`) numbers its items separately
  from the Discogs database, so in 0.6.10–0.6.11 pasting a shop link saved an
  unrelated Discogs id (shop 772398 is a 2026 album; Discogs release 772398 is
  a 2003 one). Only `www.discogs.com` links now count as Discogs releases.

### Added
- A Discogs shop link in the link box is saved as the release's source, like a
  Bandcamp, Apple Music or Spotify link, and colours the source dot as Discogs.
  A shop link in Source is never replaced or cleared as if ndisc had made it.

## 0.6.11 — 2026-11-09

### Added
- **Copy artist and title.** A small copy button at the right of the release
  pane's title bar copies `Artist - Title` (as stored, not the uppercase the
  bar shows) — for pasting into a store or Discogs search. Clicking it doesn't
  collapse the release.
- **Apple Music and Spotify links in the link box.** Alongside Bandcamp, an
  Apple Music or Spotify album link now becomes the release's source. Apple
  links are saved without the country (`music.apple.com/album/<id>`), so each
  reader lands in their own store; Spotify links lose the `?si=` share code.
  Artist, song and playlist pages are refused, as are short share links
  (`spotify.link`), whose real address can't be read.
- Apple Music (red) and Spotify (green) are now built-in sources, so a link
  to either colours the source dot by itself. Your own settings for a source
  of the same name still take precedence.

## 0.6.10 — 2026-11-09

### Added
- **One link box for Discogs, MusicBrainz and Bandcamp.** The release pane's
  "discogs id" box now takes any of three links and files it in the right place:
  a Discogs release → Discogs id (as before, with enrich); a MusicBrainz release
  (or a bare MBID) → a new MusicBrainz release id; a Bandcamp album/track →
  the release's `source` URL. Nothing new on screen — the box shows the Discogs
  id, else the MusicBrainz id, and Source shows whichever URL applies. A
  Bandcamp link always becomes the source; a catalogue link only fills an empty
  or catalogue-made source. Any other link (a Discogs master, a MusicBrainz
  release group, an artist page, Wikipedia…) is refused with a short inline
  note (e.g. "Not a Discogs release URL!"), and nothing is stored.
- MusicBrainz release ids publish as a second `i` tag,
  `musicbrainz:release:<mbid>` — already allowed by `release.v2`, so **no
  contract change**. glmps and nview show it as plain text until they learn to
  link it. Merges carry the id across.

### Fixed
- An inline edit that the app refused (e.g. an unrecognised link) now shows its
  reason while the box is still open; before, the message was hidden until the
  box closed, so a refused entry looked like it simply hadn't saved.

## 0.6.9 — 2026-11-09

### Fixed

- **"Enrich missing" no longer refetches the same releases every run.** It
  picked any linked release with no disc count, but Discogs gives a digital
  (File) release none, so about 700 digital releases were fetched again each
  time. ndisc now records which Discogs release each release was enriched
  from, and "enrich missing" fetches only releases never enriched, or re-linked
  to a different Discogs release since. On first launch every linked release
  is recorded as enriched; use "re-enrich all" for anything that wasn't.

### Changed

- **Stats: page buttons line up with the cards below.** The Music and Library
  buttons now sit over the Genre card and show just their names; the totals
  sit over the Country and Label cards.
- **Stats: the Genre card lists every genre.** Genres with no releases show
  at 0 after the ones in use, up to the card's 54 rows; the rest fold into
  "Other".
- **Stats: the Year chart always shows 8 whole decades**, the current one and
  the 7 before it (1950s–2020s today), sliding on as the decade turns.
  Releases older than that fold into one narrow bar at the left, labelled
  with the year the chart starts.
- **Stats: the Library cards are titled** (Media Kind; Collection, by year
  and decade; Discography by Source Library; Format), with more space
  between the rows.
- **Footer:** drops "scaffold"; the stack now reads "Tauri 2 · React ·
  TypeScript · Tailwind · SQLite".

## 0.6.8 — 2026-11-09

### Fixed

- **Discogs enrich no longer fails on a null list.** Discogs sometimes sends
  an explicit `null` for a list field, for example a CD format with
  `"descriptions": null`. The enrich read it as an error and skipped the
  release. It now reads null as an empty list.

## 0.6.7 — 2026-11-08

### Contract — the 2026-11b genre round: 74 genres, three groups

`release.v2` gains 33 genres (41 → 74), and every existing genre is kept, so
no release changes and nothing needs republishing.

- **New electronic/dance:** bleep (covers chiptune), glitch, grime, trip-hop.
- **New other genres:** alternative (covers indie and shoegaze), bossa-nova,
  celtic, choral, country, dancehall, drone, easy-listening, gospel, gothic,
  grunge, industrial, krautrock, library, punk, ska, swing.
- **New combining forms:** acoustic, afro, contemporary, hardcore, indian,
  instrumental, italo, post, proto, psychedelic, roots, synth.

The groups are now **electronic/dance**, **other genres** and **combining
forms** (modifiers that stack onto any genre: dub + techno, post + punk,
classical + contemporary), replacing acoustic / electronic / bridge /
tertiary. Groups set colour families only and are never published. The
contract's new `slugNotes` records the intended reading of the ambiguous ones,
such as `contemporary` (contemporary composition, paired with classical) and
`hardcore` (pair with punk or breaks). Each new genre has its own colour. A
new test checks that ndisc's genre lists match the contract exactly. glmps and
nview update their copies in the same wave.

### Changed — the Genre card never grows past 54 rows

The Genre card on the Music page shows at most 54 genres, two columns of 27,
so it stays the height of the Country and Label cards beside it. If more
genres are in use, the 53 most-used show and the rest fold into one
"Other (N)" row with its real count.

## 0.6.6 — 2026-11-07

### Changed — Batch edit's source dot shows the source you chose

The dot beside each release in Batch edit used to light up only when its link
pointed at Bandcamp, whatever source you'd set, so two Bandcamp releases could
look different. It now follows the **source** column:

- **filled** in the source's colour (grey for one without a colour, such as
  Record Store) when a source is chosen;
- **a ring** when no source is chosen but the link points at a store, as a
  suggestion;
- **nothing** when there's no source and no hint.

Sorting by the dot groups releases by source, then suggestions, then gaps;
click again to put the gaps on top.

### Added — edit many releases at once in Batch edit

Batch edit has a tick box on every row. Click to tick a release; shift-click
to tick the whole run between it and the last one you clicked; the tick in the
header ticks everything in the list. Ticked rows are strongly highlighted, and
a bar appears at the top: **N selected · Set source · Set label · clear**.
Type a source (with suggestions) or a label and apply it to every ticked
release; leave the box empty to clear that field. Sources are local, so no
republish is needed; a label change asks first and queues the releases for
republishing. Esc unticks everything.

Text you drag across is now highlighted in the accent colour, so it's easy to
see.

### Added — filter the release list by any source

The shopping-bag button now opens a menu: every source you've used, each with
its colour and release count, then **Not set** and **Any source**. Pick one
and the button fills with that source's colour (a grey outline for Not set).
It matches the source you chose, not the release's link. This replaces the
old click-to-cycle Bandcamp / not set / any toggle.

### Added — CPU Records is a built-in source, in white

CPU Records now comes with ndisc: white (it reads well on the dark panel), and
counted as both digital and physical, since CPU's shop sells downloads and
vinyl. A link to CPU's shop is recognised as CPU Records rather than Bandcamp,
and releases with no source and a CPU-shop link are filed under it on start.
A colour you set yourself in the source editor still wins.

### Changed — releases with no source show a darker grey

In the release list, a release's dot was white whenever it had no source
colour, so a gap looked the same as a white source. Now Record Store and
Unknown show mid grey, and a release with no source at all shows a darker
grey. Hovering says "no source set".

### Changed — Batch edit highlights the rows you're working on

The row you're editing gets a clear tint, and every row you've
changed this session keeps a softer tint with a bar on its left edge, source
edits included. Sorting by the source dot now starts with chosen sources
grouped; a second click puts the gaps on top.

## 0.6.5 — 2026-11-06

### Changed — `electronic` always comes first among a release's genres

When a release has the `electronic` genre, ndisc now puts it first, and the
other genres keep the order you gave them. `electronic` stands for the
electronic/dance family, so everything else on the release reads as its own
genre or as secondary to it. The editor moves it as soon as you pick it, and
releases saved with genres follow the same rule. Nothing is dropped: a release
with all five slots full just reorders. Releases saved before this keep their
current order until they're edited. The contract still allows any order; this
is how ndisc writes releases.

### Changed — Library Stats splits into Music and Library

Stats had grown to a lot on one screen. A switch at the top now splits it in
two: **Music** (genre, country, label) and **Library** (year,
digital/physical, source, format). Both halves are always named on the
switch, with what each holds, so the other one isn't missed. The totals sit
beside the switch, in the same top row, so they stay put on both halves, and
ndisc remembers which half you last opened. The Library bars go back to their
taller size now there's room.

The Year chart now runs full width and covers the whole catalogue, from the
decade of your oldest release to this year. It used to show only the last 50
years, which left older releases off. Each decade sits over a faint bracket
with its label, so the decades read as blocks.

### Changed — the source filter finds releases with no source set

The shopping-bag filter in the release list cycles Bandcamp → **not set** →
any. Its second state used to mean "no Bandcamp link or receipt", which
ignored the source you'd chosen. It now shows the releases whose source is
empty, so they can be found and filled in.

## 0.6.4 — 2026-11-06

### Changed — a lone extra source shows by name in Library Stats

The Source bar folds sources past the top nine into "Other (N)". When only one
source is left over, it now shows under its own name instead of "Other (1)" —
the same single row, so the layout doesn't move.

## 0.6.3 — 2026-11-06

### Added — a Source bar in Library Stats

Library Stats now shows where your releases came from (Apple Music, Bandcamp, a
record store…), between the Digital/Physical and Lossless/Lossy bars. It counts
releases, uses each source's own colour, and ends with a grey "Not set" segment
for releases with no source yet. Past the nine largest sources the rest fold
into one "Other (N)" entry, so adding stores never grows the card. The three left-hand bars are now thinner so
all three fit beside Genre.

### Changed — Library Stats totals stand out; Genre drops its bar

The totals at the top of Library Stats (releases, labels, countries, genres,
formats, years) are larger and bold, and sit on one line. With the year chart's
bars a little shorter, the top row takes less height. The Genre card keeps its coloured legend
and counts but no longer draws the stacked bar above them, which was dozens of
slivers too thin to read.

## 0.6.2 — 2026-11-06

### Fixed — Delete still said "Unpublish it first" after unpublishing

Unpublishing a release worked on the relay and in the database, but the detail
panel kept treating the release as published until you selected another one,
so the Delete dialog wouldn't offer "move files to Trash". The panel now shows
the release as retracted straight away.

## 0.6.1 — 2026-11-06

### Fixed — a source carried over to the next release you clicked

The acquisition-source editor stays open after you set a source, so the
colour and "digital" controls are at hand. The detail panel is reused when you
select another release, and the open editor kept the previous release's text:
the next release showed the old source, and clicking into the box and away
saved it there. The editor now starts fresh for each release. The bug dates
from the source dimension's introduction.

## 0.6.0 — 2026-11-05

### Changed — relay.fizx.uk is gone; relay.nfunc.xyz is the only default

The fizx box was decommissioned on 2026-11-05 and `relay.fizx.uk` no longer
resolves. It is dropped from the default relay list and from the reaction
relays (frontend and backend), leaving `wss://relay.nfunc.xyz` alone. Saved
relay lists are migrated on launch: a stored `relay.fizx.uk` (or the old
`relay.damus.io`) becomes `relay.nfunc.xyz`, keeping its place, with no
duplicates. This replaces the old damus → fizx swap, which would have put the
dead relay back. The minimum-relay floor is now 1, since one default exists.

### Contract — 2026-11 genre round (release.v2, additive)

- **Three new genres:** `minimal` (electronic), `abstract` and `world`
  (tertiary). 38 → 41 active slugs. Colours: `--c-g-minimal 255 240 140`,
  `--c-g-abstract 210 140 230`, `--c-g-world 140 170 80`.
- **Up to five genres per release.** `genreInvariants.slotCap` 3 → 5. A
  relaxation, not a v3 bump: every earlier event stays valid, and a reader
  still on the old cap keeps the first three (the highest-priority ones).
- SHA re-pinned `91e16cf1…` → `03f312cf…`. The full v2 fixture now carries
  five genre tags, one per genre family, and the additive `tracks` / `discs` /
  `video` tags it had been missing (glmps's copy already had them); all v2
  fixtures are now byte-identical across ndisc and the three glmps sites. Readers re-vendored in the same wave: glmps (fizx, upleb,
  nfunc) and nview.

### Changed — five genre slots in the release editor

The release detail editor showed two genre pickers (the third slot existed
but wasn't editable anywhere). It now shows up to five: each picker appears
once the one before it is set, so an untagged release still shows one. The
slots are grouped so they wrap together.

Storage: two new columns, `genre_quaternary` and `genre_quinary`, added on
launch; nothing to migrate. Stats and the label genre tally count all five
slots. `set_release_genres` now takes an ordered list.

## 0.5.3 — 2026-10-27

### Added — see and undo ignored folders

A folder deleted with "keep files, don't re-import", or the losing copy of a
resolved duplicate, is skipped by every rescan. The only way back was the undo
toast right after the delete, so a folder later re-ripped into the same path
was skipped silently.

- **Ignored folders** (maintenance menu). Every skipped folder, newest first,
  with how it got there (deleted, or which release it was a duplicate of) and
  whether it is still on disk with audio. Those are highlighted and listed
  first. Filter by path or artist/title; **Un-ignore** drops the folder from
  the list, and the next rescan imports it.
- **Rescans count ignored folders on their own.** The rescan summary shows
  "ignored N" (click to open the list); folder imports show an "ignored"
  figure. `skipped` now means "already in the catalogue" only.

### Changed — a shorter maintenance menu

- One line per item; the explanation moved to a hover tooltip. Rows are
  divided, and an item's icon lights with its label on hover.
- The menu button is now the last in the toolbar, so the dropdown covers the
  status dots rather than sitting beside them.

No wire-contract change.

## 0.5.2 — 2026-10-06

### Changed — notes are the owner's words, not a file's comment

A release's note is the content of its published event. Until now a scan filled
an empty note from the files' COMMENT tag — whatever a store or a ripper left
there ("Visit https://…", a download site's watermark) — and did so without
marking the release stale, so the text reached the relays unannounced on the
next publish.

- **Scans and imports no longer copy a file's comment into notes.** A store URL
  found in a comment still goes to `source`, as before. A cleared note now stays
  cleared.
- **Review notes** (maintenance menu). Every distinct note in the catalogue,
  most widespread first, with its release count and a few examples. Tick the
  unwanted ones and clear them together; the releases are marked stale and the
  cleared text is kept in a new `cleared_notes` table.
- **Notes in the release detail.** A narrow chip on the cover-URL line shows the
  first few characters; clicking opens an editor that floats over the card, so
  it never takes a row of its own.

**No contract change.** Nothing here publishes: clearing or editing a note leaves
the release stale until it is published again.

## 0.5.1 — 2026-10-05

### Fixed

- **The orphan view offered labels that are in use.** The label list was capped
  at 500 rows, and the panel decided "in use or orphan" from that same list — so
  in a catalogue with more than 500 labels, every one past the cut that had art
  was listed as an orphan and offered for deletion. The list is no longer
  capped; the panel's row limit now only bounds what is drawn. The artwork
  counter's total is the whole catalogue's label count as a result.

### Added — label art on Blossom

The record-label images follow the covers. **No contract change:** the labels
manifest (`labels.v1`, kind:31238) still carries one image URL per label.

- **Move label art to Blossom** (label panel, beside the publish icon; shown
  while any label image lives somewhere other than the primary server). Each
  image is downloaded from its current address, checked the same way a cover is,
  uploaded, and the label re-pointed. Labels that share one image move together.
- **Mirror covers** now copies label art along with the covers.

Moving the art changes the manifest, so the publish icon lights up — sending the
new manifest stays its own step. The address each label had before is kept in a
new `label_image_migrations` table.

## 0.5.0 — 2026-10-05

### Added — covers on Blossom

A release's published cover is one URL. Until now that URL came from uploading
the image somewhere by hand and pasting the address in. ndisc can now put the
image on your own **Blossom** servers — plain HTTP stores where a file's address
is its SHA-256 — and point the release there itself. **No contract change:**
`image` is still a URL, and readers follow it as before.

- **Blossom servers** (Nostr panel, under the relays). An ordered list: the
  first is the primary, whose address is what a release publishes; the rest are
  mirrors. Empty by default — a Blossom server accepts uploads only from keys it
  knows, so there is no shared default the way there is for a relay.
- **Upload a cover** (release detail, beside the cover URL). Sends the release's
  local cover file to the primary and the mirrors and makes it the cover URL.
- **Move covers to Blossom** (maintenance menu). First a read-only count of the
  covers that live elsewhere; then, on confirmation, each one is downloaded from
  the address it has now, checked, uploaded, and the release re-pointed. It moves
  the published image, not the local file, so nothing changes for a reader but
  the address. One release at a time, so it can be stopped and run again.
- **Mirror covers** (maintenance menu). Copies the covers on the primary to the
  mirrors, remembering what it has sent. Separate from the move because a mirror
  can be many times slower than your own server.
- **Publish server list** (Nostr panel). A kind:10063 event naming your Blossom
  servers, so a reader can look a cover up by hash on any of them.

Moving or uploading a cover changes the release's URL, so the release goes
stale like any other edit. **Nothing here publishes a release** — that stays the
ordinary publish step, taken when you choose. The address a release had before
is kept in a new `cover_migrations` table; nothing is deleted from the old host.

Two guards on the move. An image is identified by its bytes, never by the URL or
the content type a host claimed. And some image hosts answer a request for a
cover that no longer exists with a stock picture and a 200 — so before anything
moves, ndisc asks each source host for ids that cannot exist, learns what comes
back, and refuses to move a cover that matches.

See SUITE.md → "Media (beside the spine)" for the two kinds involved (24242,
the upload authorization, which never reaches a relay; 10063, the server list).

## 0.4.2 — 2026-10-04

### Added — a "has lyrics" marker on the release list

A release whose tracks have lyric files beside them (`<track>.lrc` or `.txt`,
the files nplay 0.3.3 shows and edits) carries a small microphone in its row,
with the count in the tooltip. Read from the folders each time the list loads:
no new column, no migration, **no contract change** — lyrics are local files
and nothing about them is published.

## 0.4.1 — 2026-10-02

### Fixed

- **A library rescan no longer freezes the window.** Rescan library folder,
  the folder import and the refresh scan ran on the main thread, so for the
  length of the walk the window could not answer the desktop. On a cold file
  cache, the first scan after a reboot, GNOME on Wayland offered to force-quit
  an app that was only busy; pressing it would have stopped the scan partway.
  They now run in the background, as do recount tracks, rescan local covers,
  the directory preview and extract embedded covers. The scan logic is
  unchanged. A side effect: the progress counter the scan already reported
  can now be painted while it runs.

## 0.4.0 — 2026-10-02

### Added

- **Drift review: write mine to file.** A third outcome beside *keep mine* and
  *use file*: keep the curated value and write it into the files' tags
  (`ALBUM`, `ALBUMARTIST`, `DATE`), per release or for every release listed.
  The values come from the catalogue row, so it can only move a file towards
  the catalogue, and it does **not** mark the release for republish: the live
  event was emitted from the row, which does not change. It re-reads the files
  afterwards and keeps any release that still disagrees in the list.

  This closes a loop left open in September. The suffix strip of 2026-09-16
  changed the catalogue only; a scan reverted it; the restore from the signed
  events on 2026-09-22 repaired the catalogue only. The files kept the retail
  names (`Voodoo Ray - EP`), so every scan re-reported the same ~250 releases
  and nothing but *use file* — which undoes the rename — could clear them.
  Run against the live library: 251 releases written, drift 0, 1,899 still
  published.

### Changed

- **Default relays are `relay.fizx.uk` + `relay.nfunc.xyz`.** `nos.lol` and
  `relay.primal.net` are gone from the built-in list, the startup top-up and
  the reaction relays. Neither keeps the catalogue: on 2026-10-02 both held
  nothing older than two days for the owner key, where `nos.lol` had held
  every release ten days earlier. `relay.nfunc.xyz` is a second
  whitelist-only relay carrying a byte-identical mirror of the hub (1,899
  releases, the label library, the feed notes). A saved relay list is
  untouched; this changes what a fresh install or a reset gets.
- **The paired fill is gone from the release list.** A release marked as
  existing in both physical and digital form swapped its neutral state pill
  for a source-tinted fill. 652 rows carried it, 439 of them only because a
  digital release had a Discogs link, and the fill repeated the source colour
  the medium dot already shows. Every row now has the same neutral pill;
  pairing is still recorded, still editable, and named in the pill's tooltip.
- **The state pair is one dot shape at one size.** The publish dot, the
  digital dot and the physical disc were three lucide glyphs at 10, 11 and 12,
  so the right-hand dot sat a pixel or two larger than the left on every row,
  and the glyph's stroke drew a brighter rim on the translucent neutral dot.
  All three are now a single unstroked circle at 10. A physical release is
  told by a spindle hole, since it is no longer told by size.
- **Warp and Boomkat have new built-in colours.** Warp moves from `#8b6be8`
  to a blue-violet `#3f5bf6`: the old value was nearly the published lilac
  (CIEDE2000 9.9; now 20.0, and 27.6 from Bandcamp). Boomkat moves from amber
  to its own brand olive, `#9d9d64`. A colour saved in settings still wins.
- **Checkboxes are drawn by ndisc, not the platform.** On Linux the native
  control came out in the desktop's accent colour, oversized against a 10px
  label and with its tick clipped. The `+physical` / `+digital` tick and the
  source editor's `digital` tick are now a themed rounded square with room
  around it.

### Fixed

- **Writing tags to a FLAC changed tags it was not asked to.** The write went
  through lofty's format-neutral `Tag`, and that round trip is not neutral for
  Vorbis comments: it renamed `TOTALTRACKS` → `TRACKTOTAL` and
  `ORGANIZATION` → `LABEL` (duplicating the value where both spellings
  existed), folded `ORIGINALYEAR` into `ORIGINALDATE`, and added an `ENCODER`
  comment from the vendor string. FLAC files now have the named comment edited
  directly in the Vorbis block. Found by diffing written copies against their
  originals; the same diff after the change shows only the intended comment
  moving. MP3 was already clean. Folders written by 0.3.2 or earlier may carry
  the renamed or duplicated comments.

  Still true: lofty's Vorbis *parser* drops empty-valued comments and rewrites
  `TRACKNUMBER` `01` as `1`, so a file carrying either is normalised on any
  write.

## 0.3.2 — 2026-09-30

### Fixed

- **macOS now actually stores the signing key.** The macOS build had no
  keychain backend compiled in, so the keyring library fell back to an
  in-memory placeholder: it accepted a key, reported success and kept nothing,
  not even until the next command. Every platform now names its backend
  explicitly (Keychain on macOS, Secret Service on Linux, Credential Manager
  on Windows), the UI reports the backend the build really has instead of
  saying "libsecret" everywhere, including the sign-in panel, and saving a key reads it back to confirm.
  Linux and Windows builds are unchanged.

### Changed

- **Linux releases ship a `.deb` only.** The AppImage bundled its own
  webkit2gtk (~80 MB against the `.deb`'s ~6 MB) for distros nobody here runs,
  and needs libfuse2 on current Ubuntu. Other distros can build from source.
  Earlier releases keep theirs.
- **New icon**, from the 2026-09-29 Figma export.

### Docs

- Windows status: confirmed for build, keychain and publish, and nothing else.
- SUITE.md: `public/icon.svg` is a second copy of the icon, and `make icons`
  must write it.
- Two exploratory design notes in `schema/`: a Nostr-connected player and the
  suite's site. No wire change.

## 0.3.1 — 2026-09-22

### Fixed

- **A new icon set now rebuilds the binary.** The `$(TAURI_BIN)` prerequisites
  listed `src`, `src-tauri/src` and the three config files, but not
  `src-tauri/icons`. So an icon export changed 50 PNGs and make still
  considered the binary current: `make install` re-copied a stale build in
  under a second and reported success.

  The launcher `.svg` was refreshed either way — install `sed`s it from
  `icon.svg` on every run — so the desktop entry showed the new artwork while
  the window and taskbar icons embedded in the binary stayed on the old set.
  Half-updated, with the half you would check first looking correct.

  Found after the 2026-09-22 export, where seven n-suite apps each reported a
  clean install in 0s. The same fix went into twelve other repos in the suite.

### Docs

- Windows status recorded: **v0.3.0 builds and launches, and that is the whole
  claim.** Nothing in the release was exercised there.

**Why this is a version and not just a commit.** It changes what `make install`
produces, and with the same source now checked out on Linux, Windows and macOS,
a version number is the cheapest way to say which build a machine is actually
running. `v0.3.0` on Windows and `v0.3.0` here were not the same install.

## 0.3.0 — 2026-09-22

**Versioning changed with this release.** ndisc leaves the `-beta.N` train and
joins `ntree` and `gtrack` on plain semver: **feature → minor, fix → patch**,
with `-beta.N` reserved for genuinely staging a release candidate. `0.x` already
means unstable, so a second instability axis was not earning its keep — and a
counter that only ever increments says nothing about whether a version brought
a feature or a bug fix. `0.2.0` was never tagged past `beta.7`, so nothing in
the tag history needed rewriting.

This entry consolidates the 2026-09-22 session, previously spread across
`0.2.0-beta.8` … `0.2.0-beta.15`. Those entries remain below as the working
record.

### Added

- **Content audit** (*Maintenance → Audit published content*) — compares every
  published release's live event, tag by tag, against what the catalogue would
  emit. The only check that reads the served event's *content*; derives its
  expectation from `release_wire_form`, the same function `release_event`
  signs, so it cannot drift from the emitter.
- **Drift review** — a library scan reports disagreements with the file tags
  instead of applying them. Per-field *yours* vs *on disk*, with **use file**
  or **keep mine**; dismissal is keyed on the file's current value so a later
  genuine retag resurfaces.
- **Queue for republish** from the audit — the route from *found* to *fixed*.
- **Repair pressing strings** — targeted Discogs re-enrich for physical
  releases carrying a codec, without a `force` pass over the whole library.
- **Progress feedback** for the audit and the repair. The audit reports over
  two phases in one scale — a relay fetch pages through a whole library, so it
  gets its own step and label rather than leaving the bar frozen. The repair
  listens to the `enrich:*` events, which were already emitted and had nobody
  listening.

### Fixed

- A library scan overwrote curated `title` / `artist` / `year` from file tags,
  and exempted itself from the staleness invariant — so published releases
  diverged from their live events undetectably. Found via the relays.
- A **video-only release was never refreshed** since import, freezing an
  emitted tag.
- A codec overwrote a **pressing** on physical releases (109 of 126 affected);
  71 recovered from the signed events, 38 re-enriched from Discogs.
- **Enrich left a publish half-state** — markers cleared, `publish_state` not.
- Format drift flooded the scan report (10 → 318) by reporting a permanent,
  intended difference.

### Docs

`schema/title-styling-2026-09-22.md` (naming conventions, with the decidable
collision rule), `schema/identity-normalisation-design-2026-09-22.md`,
`docs/file-data-handling-2026-09-22.md` (who writes tags across the suite;
cross-platform unknowns), `docs/open-issues-2026-09-22.md` (what each check is
blind to). README and introduction corrected where they described the old
behaviour.

## 0.2.0-beta.15 — 2026-09-22

### Added — queue audit findings for republish

The content audit was read-only, and a finding with no route to a fix is half a
feature. **Drift review → queue all N for republish** marks the drifted
releases unpublished so the next Publish pass re-emits them. Nothing is signed
or sent by the button itself; it applies `mark_unpublished` semantics (all
three markers) and re-checks each id against the DB rather than trusting the
dialog.

This closes the loop the first real audit exposed. Of 80 drifted releases,
**76 had a current event that simply predated an additive contract tag** —
`discs` was added in the 2026-06 round, and `disc_total` had come from a
Discogs enrich long before. Nothing local ever changed, so nothing ever marked
them stale, and no amount of publishing the stale queue would reach them: they
would have stayed divergent indefinitely. The remaining groups were 29 formats
in the same position and 21 releases no relay is serving.

Republishing the stale queue is therefore *not* sufficient on its own — an
additive contract change leaves every already-published release behind, and
only the audit can see it.

## 0.2.0-beta.14 — 2026-09-22

### Fixed — enrich left releases in a publish half-state

`apply_enrichment` cleared `last_published_at` and `last_published_naddr` when
an emitted field changed, but **not `publish_state`**. `mark_unpublished` sets
all three, and the app reads both markers: `BatchEditView` keys off
`lastPublishedNaddr`, while `MergeConfirm` and the content audit key off
`publish_state`. A release could therefore read `published` with no naddr and
be treated as published or unpublished depending on which screen you were on.

Surfaced by the pressing repair: all 38 repaired releases landed in exactly
that state — `format` changed, markers cleared, `publish_state` still
`published`. Enrich now moves `publish_state` to `stale` with the markers.

The 38 already in the half-state were corrected in place; a catalogue-wide
check now shows 0 rows published-with-no-naddr.

## 0.2.0-beta.13 — 2026-09-22

### Fixed — the pressing repair silently did nothing

beta.12's *Repair pressing strings* reported `checked 38 · repaired 38` and
changed **not one row**. Enrich only replaces a stored `format` when it is
empty or is a recognisable abbreviation of the Discogs string; anything else is
treated as "hand-curated, structurally different — leave it be". A codec is
structurally different from a pressing, so the guard that protects curated
formats was protecting the damage.

A codec on a **physical** release is now recognised as replaceable: it is the
rip's codec written over the pressing by a pre-beta.11 scan, not a curated
value. Digital releases are untouched by the clause.

### Fixed — format drift flooded the scan report

beta.11 reported a kept pressing string as `format` drift. A physical release's
folder always holds a rip, so its codec always differs from the pressing —
**forever**. That pushed a library scan's drift count from 10 to **318**, and a
count that can never reach zero stops carrying information, which is the whole
reason title drift has dismissals. The pressing is now kept silently.

### Corrected — an overstated warning about bulk enrich

beta.12's notes said a `force` enrich would revert local label styling to
Discogs' spelling. **It would not.** `category`, `label`, `catalog_number` and
`country` are fill-empty-only: `fill()` never clobbers a value already present.
Only `format` has a replacing rule, and only under the conditions above.
`title`, `artist` and `year` are never touched. Corrected in
`docs/file-data-handling-2026-09-22.md`.

## 0.2.0-beta.12 — 2026-09-22

### Added — targeted re-enrich

*Maintenance → Repair pressing strings.* Finds the physical, Discogs-linked
releases whose `format` holds a codec rather than a pressing — the casualties
of the pre-beta.11 clobber — and re-fetches only those.

`enrich_discogs_library` gains an optional `ids` list, so a specific set can be
repaired without a `force` pass over every linked release. That matters:
enrich rewrites `format`, `category`, **`label`**, `catalog_number`, `country`
and the track/disc counts, so a blanket force would revert local label styling
to Discogs' spelling (`Planet μ` back to `Planet Mu`). It does not touch
`title`, `artist` or `year`.

38 releases qualify here — those whose pressing was lost locally *and* on the
wire, so the relay could not supply it.

### Docs

- `README.md` — **Refresh from disk** rewritten: it described the old
  behaviour, where a batch scan wrote tag values into the DB. It now states
  the two modes, what a batch scan refuses to overwrite, and which writes mark
  a published release stale. Adds **Content audit** and **Naming conventions**.
- `ndisc-introduction.md` — corrects the Bandcamp claim. Bandcamp contributes
  **purchase provenance, not metadata**: `bandcamp_id` is a receipt and the CSV
  import records a store URL. Discogs is the only enrichment source.
- `docs/file-data-handling-2026-09-22.md` — new survey: which suite apps read
  and write tags (two write, not one — **nplay's per-track editor is a second
  mutation path and is governed by no styling rule, and no check sees a track
  title**), per-app normalisation, enrichment coverage, and an explicit list of
  cross-platform behaviours that are *unverified* with a test for each.

## 0.2.0-beta.11 — 2026-09-22

### Fixed — a codec could overwrite a pressing

Found by the content audit on its first run, which is the point of it.

`format` holds two different kinds of fact. For a **digital** release it is the
codec of the files, and tracking disk is right — replacing an MP3 rip with a
FLAC one should update it. For a **physical** release it is the *pressing*
(`12", Ltd, Whi`, `2xLP, Album, Gat`, `7", Single, W/Lbl`), which is catalogue
data about the object, usually Discogs-enriched. A codec describes the rip in
the folder, not the record on the shelf.

beta.9 guarded `title`/`artist`/`year` and classified `format` as disk-derived,
disk-always-wins. That was wrong for the physical half of the catalogue. The
audit found **109 of 126 physical releases** carrying a codec where a pressing
string used to be — the same silent clobber as beta.8, one field over, and
invisible to every check that existed before the audit.

- A codec no longer overwrites a format that is not a codec. Narrow rule, no
  new state, and digital releases still track their files.
- On a batch scan the disagreement is reported as `format` drift instead of
  being applied, like `title`/`artist`/`year`.
- `looks_like_codec` is pinned by tests over the real pressing strings the
  audit recovered, including `Cass, Mixed` and `VHS, PAL`, and rejects a codec
  name embedded in a longer word (`Flacon`). 125 tests.

**71 pressing strings were recovered** from the signed relay events. The other
38 were clobbered before their last publish, so the pressing is gone locally
*and* on the wire; those need re-enriching from Discogs.

### Changed — years reconciled to original release

Eleven releases disagreed with their published event on `year`, in both
directions — a reissue date overwriting an original (`Head Hunters` local 1999,
relay 1973) and the reverse (`Twoism` local 1996, relay 2013). Resolved to the
earlier of the two as a proxy for the original release: 7 took the relay value,
4 kept local. The proxy is not the same as the true original year, and two
(`Stop The Panic`, `Ischemic Folks`) are flagged in case the earlier value is
simply a bad tag.

## 0.2.0-beta.10 — 2026-09-22

### Added — published content audit

**Maintenance → Audit published content.** Fetches every published release
from the configured relays and compares the served event, tag by tag, against
what the catalogue would emit today. Read-only: nothing signed, sent, or
written.

This closes the gap that let beta.8's bug hide for six days. `publish_state` is
a *flag*, set by whoever last touched the row. The relay audit checks existence
and timestamps (`stale` is literally `event.created_at >= last_published_at`).
**Neither reads the served event's content.** So a code path that changed an
emitted field without calling `mark_unpublished` left a release reading
`published`, with an event newer than its last publish, and content silently
wrong — and every existing check passed, correctly, the whole time. They were
answering "is it there, and recent enough?", never "does it still say the same
thing?".

- The audit derives the expected wire form from **`release_wire_form`**, split
  out of `release_event` so the emitter and the audit share one definition. An
  audit that built its own idea of the tags could drift from the emitter and
  report phantom differences, or miss real ones.
- Reports per release which tags differ, with the served value beside the one
  we would emit. Repeatable tags keep their order (`genre` slot order is
  emission priority, so a reordering is a real difference). The `d` tag is
  excluded — it is the coordinate, equal by construction.
- Also reports releases the DB believes are published that no relay serves.
- `mod content_audit` pins the comparison, including the homoglyph case
  (U+00B5 vs U+03BC render identically and must still be reported). 122 tests.

Found on first run against the live catalogue: **275 published releases whose
titles no longer matched**, restored from the signed events.

### Changed — title styling applied catalogue-wide

Recorded in `schema/title-styling-2026-09-22.md` and applied: format and
edition suffixes dropped (22 titles), `E.P.` normalised to `EP` (6), needed
markers re-formed as parentheses (`Moog Acid (EP)`, `Skeng (Autechre Dub)`,
`Split 2`), the last Discogs disambiguator dropped (`Fah (2)`), split releases
joined with a spaced solidus (`Kyuss / Wool — Split`), and one genuine data
error corrected (`The Worlds Is A Ghetto` → `The World Is a Ghetto`). Titles
and file tags were moved together every time, so a rescan cannot revert them.

The collision rule — a suffix stays exactly when the stripped title already
exists for that artist — is derived from the catalogue rather than an
allowlist. Run blind over 2,040 releases it rediscovered both known cases.

## 0.2.0-beta.9 — 2026-09-22

### Fixed — a video-only release was never refreshed

`refresh_release_inner` gave up on any folder with no audio, returning
**before** the video count, the cover lookup and every other disk-derived
field. A video-only release — a legitimate shape here: a VHS rip, a mix video
— was therefore skipped by every library scan since import, and its
`video_count` stayed frozen at whatever the initial import set.

That matters because `video` is an **emitted tag**. A published video release
could drift from its live `kind:31237` event with nothing able to detect it —
the same silent-divergence shape as the title bug in beta.8, reached by a
different route. Found while identifying the two releases a scan reports as
`no audio`: *Various Artists — (Motion)* (Warp, *Artificial Intelligence:
Motion*, one 200 MB `.mp4`) is video-only and had been inert since import.

- A refresh now bails only when the folder holds **neither audio nor video**.
  With video present it proceeds; reading tags from an empty file list yields
  an all-`None` `DirInfo`, and absent tags are not drift.
- `track_total` is no longer derived from disk when there is **no audio**.
  There is no `TRACKTOTAL` tag to read, and the fallback to the present count
  would write `0` over a real catalogue total. (Both affected releases here
  are Discogs-linked, so the existing Discogs guard already covered them —
  this closes the unlinked case.)
- Both guards are pure functions (`refresh_has_nothing`, `resolve_track_total`)
  pinned by tests and mutation-verified, as in beta.8. Suite: 115.

The other `no audio` release, *VLR — CPU Mix*, is a cassette whose folder holds
only artwork. Correctly reported; nothing to fix.

## 0.2.0-beta.8 — 2026-09-22

### Fixed — a library scan could silently overwrite curated metadata

A **library scan / reconcile took the file tags as truth for `title`, `artist`
and `year`**, with none of the guards the other curated fields already had
(`notes`, `source` and `label` are all fill-empty-only on a batch pass, and
`track_total` defers to Discogs). A curated title therefore reverted to the
retail string from the file on the next scan.

Worse, it reverted **silently**. `mark_unpublished` is documented as being
called by "every setter that mutates data carried in the kind:31237 event", but
the refresh path exempted itself and fired only on a `video` change. So a
published release could have its title rewritten, keep reading `published`,
and diverge from the live event with nothing in the UI to show for it.

Observed on the maintainer's library: ten titles reverted, all ten confirmed
diverged from the events served by `relay.fizx.uk`, `nos.lol` and
`relay.primal.net`. Restored from the pre-scan values, which the signed relay
events independently corroborated — no republish was needed.

- A **batch scan no longer writes `title` / `artist` / `year`**. It compares,
  keeps your value, and reports the disagreement as **drift**.
- A **per-release Refresh still trusts the file** — that is an explicit,
  user-initiated action. The internal flag is renamed `overwrite_label` →
  `trust_files` to say what it actually governs.
- A year the DB simply lacks is still backfilled from the tag; that is a gap
  fill, not an overwrite.
- **Publish staleness now honours its own invariant**: the refresh path marks a
  published release stale when it changes *any* emitted tag (`artist`, `title`,
  `year`, `format`, `label`, `tracks`), not just `video`.

- The guard is **pinned by tests**. The compare-and-decide step is extracted
  into pure functions (`resolve_curated_str`, `resolve_curated_year`,
  `refresh_marks_stale`) so it can be tested without an `AppHandle`, and
  `mod refresh_guard` covers both halves: a scan keeps the curated value and
  reports the disagreement, and every emitted tag marks a published release
  stale. Verified by mutation — reintroducing either bug fails the suite.

### Added — drift review

- The scan / reconcile banner gains a **`drift N`** chip when files disagree
  with your curated fields. Nothing was changed; the chip is a prompt, not a
  report of work done.
- Clicking it opens **Drift review**: per release, each field side by side as
  *yours (kept)* vs *on disk*, with two outcomes —
  - **use file** — runs the ordinary per-release Refresh, so it is a
    whole-release "trust the file" action (other disk-derived fields move too,
    and a published release drops to stale);
  - **keep mine** — remembered against *that file value*, so a later genuine
    retag surfaces again instead of being permanently suppressed.
- **Rescan library folder** now shows its `no audio` count. It always had the
  number — the underlying scan reports it and the reconcile summary carries it
  — but the banner dropped it, so two releases with unreadable folders were
  visible under **Scan library for changes** and invisible under **Rescan
  library folder**. Same omission as the drift chip, same fix.
- The `drift N` chip counts what is **still unreviewed**, not the raw
  disk-vs-DB total. Dismissals are frontend-only (as `ndisc.dupDismissed` is),
  so the backend count cannot know about them; the chip and the dialog now
  read the same filtered list. Without this the chip could never reach zero
  and would stop carrying information.
- Scan buckets now partition: `refreshed + drifted + no_changes + orphaned +
  no_audio + no_path == scanned`. A drifted release is no longer also counted
  as unchanged.

### Design notes

- `schema/identity-normalisation-design-2026-09-22.md` — **proposed, not
  implemented.** A two-tier string-identity model (NFC at ingest; a mild NFKC +
  dash-fold + casefold match key for grouping, dedupe and search) sitting below
  the pinned master key. Written after a lookalike artist name — `µ-Ziq`
  (U+00B5 micro sign) vs `μ‐Ziq` (U+03BC Greek mu) — split one artist into two
  in both ndisc and nplay, and ndisc's own duplicate finder missed the pair.
  The note's governing rule is the one this release implements: ndisc does not
  write tags to the user's files, and does not silently replace a curated
  value. Nothing in it ships here.

## 0.2.0-beta.7 — 2026-09-02

### macOS builds

- The release workflow now builds a **macOS arm64 `.dmg`** alongside the Linux
  `.deb`/`.AppImage` and the Windows NSIS installer. The macOS job runs after the Linux one and only
  appends its asset, so the Linux job stays the single owner of the release
  name and notes.
- Unsigned and un-notarised, like the rest of the suite. Gatekeeper blocks the
  first launch until the app is opened from the context menu, or cleared with
  `xattr -dr com.apple.quarantine /Applications/ndisc.app`.
- **This dmg is untested.** It is known to build; it is not known to run. No
  macOS build of this app has been launched.

### Fixed

- `workflow_dispatch` checked out the default branch while publishing to the
  tag it was handed, so a manual run uploaded main-built artifacts to an older
  tag's release. Checkout now pins `ref` to the tag being released. Tag pushes
  were never affected.

## 0.2.0-beta.6 — 2026-07-27

### In-app file-tag editor — first on-disk tag write
- A new **edit tags** action on the release detail panel writes metadata back to
  the release's audio files (Album / Artist / Year / Label / Disc # / Disc total)
  via lofty — already the read dependency, so no new crate. Two-phase: a dry-run
  **preview** lists the exact per-file deltas, then the write applies them. Only
  the targeted tag keys are touched, so a rip's other tags (e.g. its `DISCOGS_*`
  block) are preserved. This is ndisc's first path that mutates audio files on
  disk. Commands `preview_release_tags` / `write_release_tags`; UI
  `WriteTagsDialog`. The tags are the portable, cross-app truth every player reads.

### Multi-disc folder collapse — one release across its disc subfolders
- A release whose folder is a multi-disc parent (`…/Album/CD1`, `…/Album/CD2`) is
  now treated as **one release** spanning both discs. Import groups disc-sibling
  folders under the parent; refresh, track/video recount, tag-write and cover
  lookup all span the disc subfolders; `DISCNUMBER` on tag-write is derived
  per-disc-folder (CD1 → 1, CD2 → 2); import fills a folder-derived `disc_total`
  for non-Discogs multi-disc rips. Flat single-folder releases are unaffected.
- New helpers `is_disc_dir_name` (vendored, kept in step with nsmpl/nplay/ntree),
  `disc_subdirs`, `release_dir`, `gather_release_audio`, `find_cover_deep`.
- **No wire change** — the publisher is untouched: a release's `d`-tag stays
  `disco-vault:{id}` and the `tracks` / `discs` tags read the (now-correct)
  columns; `release.v2` SHA unchanged. Guarded by a new `mod disc_collapse` test.
- Migration: an existing multi-disc row is collapsed by re-pointing its folder to
  the **parent** and refreshing (it recounts across discs); duplicate per-disc
  rows are removed/merged and future scans dedup on the parent path.

### Suite top-bar grammar + version chip
- Adopted the shared top-bar grammar (reference impl) and refined it: the header
  grid moves from `1fr_auto_1fr` to `auto_minmax(0,1fr)_auto` so the
  content-heavy controls zone always shows in full and the centre stats module is
  the track that yields (clipping its least-important trailing stats) instead of
  overflowing. The **version chip** now shows only `major.minor.patch`, with any
  `-beta.N` / `+build` suffix in the tooltip (`shortVersion`), keeping a fixed
  chip width across releases.

### Also
- Figma icon refresh (2026-07-25, two passes); monochrome brand lockup; the video
  marker muted to the suite muted-mauve convention; Library grammar + the nview
  platform-icon pipeline recorded in `SUITE.md`.

## 0.2.0-beta.5 — 2026-07-21

### Pin `clip.v1` at the authority + a drift-guard conformance test
- `clip.v1` (the kind:1063 clip/sample provenance wire, emitted by `ntree` +
  `nsmpl`) is now **SHA-pinned** in `schema/clip.v1.json.sha256` and guarded by a
  new `mod schema_clip_v1` test — a parse check plus a freeze check that fails the
  build if the schema bytes drift from the pin. ndisc is the schema **authority**
  for `clip.v1` though it doesn't emit it, so this is the honest analogue of the
  emission tests that pin `release.v2` / `feed.v1`.
- Kept **`frozen: false`** deliberately (mirroring `labels.v1`): a *provisional*
  pin that gives `ntree` / `nsmpl` a stable target to build against, not a freeze.
  It flips `frozen: true` once both producers emit the tag set and add their own
  emission tests — a clean forward promotion. Until then a schema edit is allowed
  but must re-cut the pin in the same commit.

### Monochrome dots in the mono theme, colour reserved for a source
- The suite's green dots were "green everywhere". Now the neutral source /
  pairing / track / disc dots share one token (`--c-medium`) that is **grey in
  the mono theme** (the default) and green in the colour themes — so mono is
  monochrome by default and colour is reserved for a **named acquisition
  source**, whose hex shows through in every theme. `--c-ok` stays green
  throughout: it means lossless/ok, which is information, not decoration.
- Applied across the list (leaf-dots, disc circles, pairing fill) and the detail
  panel (disc tile). Present dots + disc badges render at **full opacity** (only
  missing-track slots stay faint) for contrast against the near-black bg.
- **Inner-dot / ring model:** a neutral release's inner medium dot is white
  (`--c-fg`) over a `--c-medium` ring ("bright inner, darker ring"); a named
  source colours its inner dot with a theme-independent hex and its ring with
  that hex at 0.5 alpha. The model is documented in SUITE.md as the suite
  reference.

### Source-colour palette curated
- Replaced the ad-hoc platform list with a small curated roster. Because the dot
  **shape** already encodes physical-vs-digital (Disc3 vs Circle), colour is
  free to identify the **store**, not the bucket. Digital stores: Bandcamp
  `#1da0c3`, Boomkat `#e0913a`, Bleep `#e05a9c`, Warp `#8b6be8`, Planet Mu
  `#a8c94a`. Physical marketplace: Discogs `#5e5c64` — near-neutral, manual-only
  (a `discogs.com` link is a pairing signal via `discogsId`, not a source to
  auto-tint).
- Two forced-neutral defaults via `NEUTRAL_SOURCE_NAMES`: **Record Store** (the
  physical default) and **Unknown** (the digital / unavailable default), so a
  stale assigned colour can never override the default dot. Seed metadata keys by
  lowercased label so multi-word names ("Planet Mu") resolve, and `domain` is
  now optional (a source can be colour-only, no URL inference).
- Reset the stale per-name colour overrides in localStorage — a green Boomkat
  override was beating its amber seed — so the curated seeds plus neutral-forcing
  now govern every source name in the library. Kept byte-identical for the JS
  consumers (nview / glmps).

### Label art scales to the column
- The label viewer sat at a fixed 140px square that floated in a 200–285px
  column with lots of horizontal air, and stayed 140px even when collapsing Add
  Release freed vertical room. It is now **width-driven** with a cap that
  responds to the column — 200px compact, 248px when the detail card is collapsed
  and the column has spare height — so it fills the room without pushing the
  3-panel row taller than its neighbours. Image, brand carousel card, and the
  placeholder share the one responsive box, so they scale together and stay
  square; `object-cover` and the accent-lighten overlay are unchanged.

### Fix a stale orphan count in the header
- `orphaned` is the one header stat that is a cached snapshot (`lastOrphaned` in
  config), not a live `COUNT(*)` — because recomputing it means stat-ing every
  release folder, a per-render filesystem cost we deliberately avoid. But the
  per-orphan fix actions (`Locate…` / `delete` in the orphan list) only
  decremented the transient scan strip, never the snapshot — so resolving an
  orphan that way left the header count stuck until a full rescan.
- Those actions now call `decrement_orphaned` (a clamped-at-0 single-int config
  write, no disk walk), so the header tracks reality immediately. A full
  reconcile still rewrites the authoritative value.

### Header stats reclaim their horizontal space
- The eight header stats were eight separate pills, each paying a doubled
  padding boundary plus a gap — that is where the width was going, crowding the
  title on one side and the import button on the other. They are now **one
  segmented bar** with 2px grooves between segments, and **icons instead of
  word-labels** (full name on hover), which is the bulk of the reclaim.
- Each value reserves a fixed `ch` width, right-aligned with `tabular-nums`, so a
  count growing (9 → 9,999, or climbing during a scan) never reflows the bar.
- **Orphaned** goes red (not just amber) once it hits double digits — a single
  comparison, no percentage tier (a ratio is more than a stable personal library
  warrants).

### Pairing is now a per-release choice
- **Per-release `pairedOverride`** (new nullable column): null = auto (the old
  source/Discogs inference), true = forced paired, false = forced solo. A
  `+physical` / `+digital` checkbox on the detail panel sets it. Local-only —
  never published, never clears publish state.
- **Dropped the source-wide `physical` flag from pairing inference.** It was too
  coarse for a dual-nature store: flagging *Bandcamp* physical (for the handful
  bought on vinyl) silently painted **every** Bandcamp release as physically
  paired, because inference also consulted the platform guessed from the URL /
  receipt. A physical counterpart is now evidence-based (`discogsId`) or a
  deliberate per-release override. The stale localStorage flag becomes inert.
- **Source metadata edits now refresh the list live.** `setSourceMeta` writes
  localStorage, which React can't observe, so a colour / digital edit updated
  only the panel that made it while the release-list rings lagged until some
  unrelated render — which read as the view being unstable. A small external
  store (`subscribeSourceMeta` + `useSourceMetaVersion`) re-renders every derived
  view together.

### Duplicate resolution — remove the losing copy
- **"remove a copy"** in duplicate review, beside merge: compares both folders
  (path, file count, total size, format summary) and trashes the one you pick.
  Warns when **tracks exist only in the copy being removed** (loosely
  name-matched, so differing filename styles still line up), and retracts a live
  `kind:31237` first — aborting if no relay accepts, rather than stranding an
  `naddr`. Files go to the desktop Trash; ndisc cannot undo it.
- Guards are refusals, not warnings: inside the library root, an existing
  directory, never the survivor's own folder, `trash::delete` only.
- **`merged_paths` — merges and removals now survive a rescan.** Previously the
  loser's row was deleted while its folder stayed on disk unowned, so the next
  library scan re-imported it and the duplicate came back. Both `merge_releases`
  (files untouched) and the new removal record the path; import skips it.
- **Advisory notes when linking a folder** — outside the library root, no audio
  inside, already claimed, or the home directory. Warn-only: nothing is refused,
  because unusual layouts are legitimate. Prompted by a row that had ended up
  pointing at `$HOME`, which would have had "sync cover to disk" write a
  `cover.jpg` there.

### Delete offers a choice about the files
- Delete now opens a dialog with **two options** rather than a yes/no that could
  only mean one of them: **"Remove from library"** (drops the row, files
  untouched — still undoable, and it now *says* that a rescan will re-import the
  folder) and **"Remove and move files to Trash"** (drops the row and trashes
  the folder).
- The trash option is **gated, with the reason shown**: a **published** release
  must be Unpublished first (a refusal, not an automatic retraction — silently
  un-publishing as a side effect of a delete is too surprising for an
  irreversible action), and a release with no folder has nothing to trash.
- **No undo on the trash path**, deliberately: restoring the row would leave it
  pointing at files now sitting in the Trash, and a half-working Undo is worse
  than none. A warn line reports what moved instead.
- The trash guards are now factored into `guard_library_dir()` and shared with
  duplicate resolution — inside the library root, a real directory,
  `trash::delete` only. Security-critical checks should exist once.

### Suite catalogue export
- **`catalogue.json`**, written beside `published.json` by the same export
  action: the whole catalogue keyed by release folder, with `label` + `catalog`.
  A deliberate sibling — `published.json` means "what ndisc has published" and
  ntree scopes its released filter to it, so it must never gain unpublished
  rows. Consumed by nplay for its label filter.

## 0.2.0-beta.4 — 2026-07-15

Closes a small layout pass (with beta.2–beta.3): trimming rarely-used editable
fields from the add-release form and the release-detail card so the sections
beneath them — NOSTR / LABELS / LABEL, the publish toolbar — get a better view.
None of it touches the schema; every trimmed field stays editable in the
bulk-edit view.

- **Release detail genre editor caps at TWO slots.** The third genre slot is no
  longer surfaced here. The schema is **unchanged (0–3 ordered)** and the third
  genre stays in the data and editable in the bulk-edit view; `slots` still
  carries all three so option-filtering excludes an existing tertiary, and the
  cascade only clears a third genre when it becomes genuinely invalid — no silent
  data loss.

## 0.2.0-beta.3 — 2026-07-15

- **`condition` removed from the release detail card** — same treatment as
  `notes` in beta.2: gone as an editable field there, **unchanged in the schema
  and still editable in the bulk-edit view**. The genre/type/country row and the
  sections below reflow up.
- **Add-release form: Save tucked up beside `cover url`** as an icon-only disk
  button (no label, slightly smaller). The form loses its dedicated Save row, so
  NOSTR / LABELS / LABEL move up.

## 0.2.0-beta.2 — 2026-07-15

- **`notes` removed from the release detail card and the add-release form.** It
  was rarely useful there and cost a row on each; the sections below (publish
  toolbar, NOSTR / LABELS / LABEL) move up into the freed space. `notes` is
  **unchanged in the schema and still fully editable in the bulk-edit table**
  (the "comment" column) — this is a UI trim, not a data change, so existing
  notes are untouched and new releases just start empty.
- **App icon refreshed** from the 2026-07-15 Figma export (the suite's mauve
  vinyl-ring look).

## 0.2.0-beta.1 — 2026-07-14

### Monochrome theme — and it is now the default

- **New `mono` theme**, and the title now cycles **fizx → upleb → mono**.
- **Chrome goes greyscale; MEANING keeps its colour.** Each `.theme-mono` block
  declares *only* the greyscale tokens — anything it does not redeclare keeps its
  `:root` value, so `ok` / `warn` / `alert` / `nostr` / `medium` (and ndisc's
  genre + year palettes) stay coloured with no work. **The block is a list of
  what does not mean anything.** That is the whole design.
- The brand tokens (`accent` / `mauve` / `digital` / `auburn`) were each doing two
  jobs. Hue was never their only carrier — hierarchy also lives in indent, fill,
  icons and labels — so it moves onto **luminance**: `mauve` (upper tier) sits
  brighter than `digital` (lower tier), the order the hues implied.
- **Monochrome is the DEFAULT.** No stored choice, an unrecognised one, or no
  localStorage at all → `mono`. An existing choice is respected; only a fresh
  install lands there.
- **Fixes a theme flash on every launch.** The theme class was applied in a
  `useEffect`, which runs *after* the first paint — so each launch showed the
  old default before the real theme landed, and on a fresh install that flash
  *was* the user's first impression. It is now set pre-render by an inline script
  in `index.html`, with a `catch` that falls back to mono if storage throws.

## 0.1.4-beta.8 — unreleased

### Suite-shared published-release manifest
- **New maintenance action: "Export published manifest".** Writes
  `~/.local/share/ndisc-suite/published.json` — the releases ndisc has published
  to Nostr (kind:31237), keyed by their folder on disk.
- **Why an exported document rather than a shared database.** ntree needs to know
  what has been released so it can scope a mass sample to the published
  discography, but it has no business reading ndisc's SQLite — that would couple
  a filesystem-only app to this schema and this file location. ndisc exports what
  it knows; the consumer reads it. Derived and disposable: if it is absent or
  stale, the consumer simply cannot offer the filter, and nothing else breaks.
- Keyed by **release folder**, because that is what a filesystem-only consumer
  can actually match against. The summary reports both how many releases were
  exported and how many are published but have **no folder on disk** — those
  cannot be scoped by path, so they are counted rather than silently dropped.
- First consumer: ntree's `released` filter (1,609 releases here), which scoped
  the 12,407-track sample of the published discography.

## 0.1.4-beta.7 — unreleased

Three fixes to "Reconcile relays", all found by the audit disagreeing with
reality on a live library. No contract change.

### Fixed
- **A healthy relay could be reported as serving nothing.** The per-relay fetch
  used `client.connect()`, which returns immediately and brings the socket up in
  the background — so the first REQ could fire before the relay was reachable and
  come back empty. An empty page is indistinguishable from "this relay is empty":
  nos.lol, holding 1,732 events, was reported as `serving 0` with every release
  `absent`. Now uses `try_connect_relay` with a timeout, so **an unreachable relay
  is an error, never an empty result** — which for an audit is the whole point.
- **Phantom staleness from clock comparison.** "Current" was decided by comparing
  the relay event's `created_at` against `last_published_at` with a 5s tolerance.
  But the event is signed, `send_event` then waits on the relays, and only
  afterwards is the DB stamped — so a slow relay opens a multi-second gap and the
  release reads as stale. Any fixed tolerance is a guess about relay latency.
  Now matched on **identity**: if the relay serves the exact
  `last_published_event_id` we last published, it is current. Timestamps are only
  a fallback (300s window) for rows predating that column.
- **One lagging relay flagged the whole library.** A release was counted as
  needing re-publish if *any* relay held an outdated copy. But readers union their
  relays and keep the newest event per coordinate (NIP-01 replaceable), so a stale
  copy on one relay is harmless while another serves the current one. With an
  intentionally sparse relay in the set (primal holds 34 of 1,732) this offered to
  re-publish almost everything — a redundancy choice, not a repair. The re-publish
  set now means **no relay holds the current event**. Per-relay `stale` / `absent`
  remain as honest per-relay reporting.

Net effect on a real library: a reported 25 releases "unserved" resolved to 1
genuinely stale release. Relays and DB now agree exactly (1,732 each).

## 0.1.4-beta.6 — unreleased

Legibility pass over the publish indicators and the header/footer, plus two
read-only backend commands that let the panels say something useful when the
detail card is collapsed. No contract change.

### Fixed
- **Published and Stale were the same colour on the upleb theme.** The publish
  dot rode on `--c-mauve`, which is the theme's *brand* tint — and upleb repaints
  it orange (`255 179 71`), landing on top of `--c-warn` amber (`251 191 36`). No
  relabelling could separate them. Publish state now has its own **`--c-nostr`**
  token (purple, deliberately identical across both themes, like `--c-medium`),
  used by the state dot, the state filter, the batch-edit dot, the feed-note
  published badge, and the relay-audit `ok` count. `mauve` goes back to being
  only the brand tint. Four states now read cleanly on both themes: never grey ·
  published nostr-purple · stale amber · retracted red.
- **Header text clipped when maximised.** The version chip and the library stats
  competed for one squeezed row against a toolbar that never yields, so
  `v0.1.4-beta.…` clipped mid-string and `scanned N ago` truncated. Version and
  scan age both move to the footer — neither is something you act on.

### Changed
- Header stats are one family: the tracks/video/incomplete counts move onto the
  same `StatChip` as Total/Physical/Digital/Artists. `orphaned` keeps an amber
  value (new `tone` prop) — it means something is wrong and shouldn't read as a
  neutral count.
- Footer follows one colour rule instead of four competing tones: prose and
  labels `muted`, every machine value (version, npub, db path, scan age)
  `font-mono text-mauve`.
- Nostr panel: the publish controls are now a titled region closed off by rules
  top and bottom. The rows above edit local config; these buttons broadcast to
  the network and are not fully reversible — a boundary that load-bearing should
  be stated, not implied by whitespace. Publish/Unpublish take the same
  `font-semibold` weight as Add Release's Save. Unpublish drops its red outline
  for a heavier mauve fill (`bg-mauve/35`) with black type that shifts to mauve
  on hover — the fill is static, so the destructive action doesn't flash a solid
  block under the cursor. Red is now reserved for where it means something:
  retracted state, unreachable relays, and the purge.

### Added — "roomy" mode
When the detail card is collapsed the right-hand column has spare height. It is
now spent on information rather than stretched whitespace. Strictly additive in
that mode: with the detail card open, nothing shifts by a pixel.
- **Relay liveness.** New `check_relays` probes every relay concurrently and each
  row grows a dot (stacked above its ✕) plus a `connected · 142ms` readout, with
  an `n/n connected` rollup beside the Relays heading. The probe issues a real
  REQ, not a bare socket open — a relay can accept the websocket and never
  answer, and the dot is asserting that it will serve us. Re-probes every 60s,
  and only while the dots are on screen.
- **Label at-a-glance.** New `get_label_overview` backs a read-only strip under
  the label image: releases · published · tracks · year span, following whatever
  is on screen (including the idle carousel). Derived entirely from existing
  rows — it adds no publishing surface and cannot touch the labels.v1 manifest.
  Hidden while the add/edit form is open.

## 0.1.4-beta.5 — unreleased

Publish state grows from a single timestamp into a real lifecycle, and gains the
tooling to see — and repair — what the relays are *actually* serving. No contract
change: `release.v2` is untouched, and every new column is local-only.

### Publish lifecycle (four states)
- **`publish_state`: `never` | `published` | `stale` | `retracted`.** A new
  column, maintained at every transition, replacing the overloaded
  "`last_published_at IS NULL`" test — which could not tell never-published from
  retracted from edited-since-publishing. Filter control in the toolbar (state
  dropdown) and a four-colour dot per row. Rows predating the column backfill to
  `published` when they carry a publish marker; retraction history cannot be
  reconstructed retroactively.
- **Bulk unpublish**, mirroring bulk publish. State-aware: `never` and already
  `retracted` rows have nothing live to retract, so they are skipped and
  reported rather than spraying pointless kind:5 events.
- **Bulk ops are driven by an explicit id set, not a filter.** `publish_library`
  / `unpublish_library` are gone; `publish_ids` / `unpublish_ids` take exactly
  the ids the release list is showing. The count, the confirm-dialog
  description, and the operation are now the same set by construction. The old
  design re-derived the filter server-side from an object that knew about five
  of the seven active filters, so a view narrowed by an unknown filter looked
  "unfiltered" to the backend and the op silently addressed the whole library.
- **Web-image-link filter** — has / hasn't a published `cover_art_url`, distinct
  from having a local `cover.jpg`.

### Relay reconciliation
- **`e`-tag deletions.** A release retraction now carries both the `a`
  coordinate and an `e` tag naming the live event id (new
  `last_published_event_id` column, populated on publish and backfilled by
  "Reconcile published state"). `a`-only deletions are a **no-op on
  nostr-rs-relay** (which relay.fizx.uk runs) — it honours NIP-09 by event id
  only. Every unpublish ever sent to fizx was stored and never applied; it had
  accumulated 2,528 inert kind:5 events while still serving 770 retracted
  releases.
- **"Reconcile relays"** (Library maintenance). Read-only audit: asks each relay
  what it serves under our key and diffs it against the DB, per relay — `ok`,
  **ghosts** (served but not published locally), **orphans** (served, no local
  release — a DB rebuild shifted the ids, so nothing local can ever drive their
  deletion), `absent`, `stale`. Then purges the strays, recovering each event id
  from the relay itself. Anything still `published` or `stale` is re-checked
  against the DB and skipped, whatever the UI passes in.

### Fixed
- **`reconcile_published` treated any-ever-deleted as permanently deleted.** It
  collected kind:5 `a` tags into a bare id set, ignoring timestamps — but the
  coordinate is reused on every republish. After one bulk unpublish/republish
  cycle every id carried a deletion, so the whole library looked dead and the
  reconcile would have skipped all of it. A deletion now only kills events
  created at or before it (strict NIP-09).
- **Relay pagination dropped events sharing a `created_at`.** Stepping back
  through history with `until = oldest - 1` skips every event in that second
  that didn't fit on the page — and a bulk publish stamps hundreds of events per
  second. It hid 2 ghosts and made 3 published releases look unserved by any
  relay. Now steps to `oldest` inclusive and dedupes by id.
- `cargo check --tests` had not been run since `publish_state` landed; two test
  fixtures no longer compiled.

## 0.1.4-beta.1 — unreleased

### Contract (feed.v1 — frozen, coordinated with ndisc.view + glmps×2)
- **`feed.v1` frozen.** The feed-note channel wire contract
  (`schema/feed.v1.json`) is flipped `frozen: true` and SHA-pinned
  `077fe7a6…`. It pins: kind:31239 feed notes (`d=glmps:<id>`, optional `a`
  release reference, repeatable `image` / `r` / `t`, `alt` fallback; body in
  content), the NIP-51 contributor registry (kind:30000, `d=glmps:contributors`),
  the NIP-72 per-note sign-off (kind:4550), and the client-side trust gate +
  NIP-09 kind:5 deletes. Authority roots on the single owner key.
- **Emitter** shipped in Phase 4 (`feed_event` / `publish_feed_note` /
  `unpublish_feed_note`); output pinned by the `mod schema_feed_v1` contract
  test. The macOS/Linux desktop client is pinned by that test — it does not
  vendor the JSON.
- **Consumers** (ndisc.view + glmps×2) vendor this SHA and add kind:31239 to
  their subscriptions in the same wave — see the consumer-wave checklist.

### Contract (release.v2 — coordinated with ndisc.view + glmps×2)
- Genre **2026-06b round — now 38 active slugs.** Two 1:1 renames done the
  additive way (new slug active, old retired to `deprecated`, backfill remaps
  local rows): **`poetry` → `spoken`** and **`spiritual` → `conscious`** (both
  widen their catch: spoken-word, conscious hip-hop and beyond). Three new
  slugs: **`disco`** + **`spoken`** (acoustic), **`garage`** (electronic),
  **`conscious`** + **`turntablism`** (tertiary). Additive, no v3 bump; SHA
  re-pinned `179fd563…` → `91e16cf1…`. `backfill_genre_renames_2026_06b` clears
  publish-state on affected rows so the new slug re-emits; emitter +
  `schema_v2` tests updated. Glmps-side hue/CSS-var assignment for the new
  slugs lands in the same wave (build device).
- Genre vocabulary **restructured to 35 active slugs** in four groups
  (acoustic / electronic / bridge / tertiary); the four compound slash-pairs
  (`classical-folk`, `dnb-jungle`, `drone-noise`, `footwork-trap`) retired to
  a `deprecated` list — never emitted, still valid for legacy reads. Additive,
  no v3 bump; SHA re-pinned `bd76512c…` → `99a9b269…`. Emitter + `schema_v2`
  tests updated.
- `backfill_genre_restructure_2026_06` remaps local rows off the retired pairs
  (per the README mapping) and marks them unpublished, so the now-stale
  kind:31237 events can be re-emitted via Publish Library → unpublished.
- Additive **`discs` tag** — total disc count (Discogs-enrichment-derived),
  integer-as-string, emitted only when `> 0`. Optional/backward-compatible, no
  v3 bump. SHA re-pinned `99a9b269…` → `179fd563…`. Emitter + `schema_v2`
  tests added; coordinated with ndisc.view + glmps×2 (consumer read side ready,
  vendoring this SHA).

### App
- **`current` view** — a third top-level view (Radio toolbar toggle) for the
  feed-note channel: compose / publish / unpublish notes that point at a release
  (drafts persist locally), an owner curation panel (contributor registry +
  per-note Approve / Revoke), and a live-on-relays section reading the channel
  back through the shared trust gate. _Fix:_ the topics field and the image/link
  line-lists swallowed the separator while typing (a trailing comma/newline was
  stripped before the next entry) — they now hold the raw text and parse on
  change, so multi-value entry works.
- **Discogs enrichment** — physical (Discogs-imported) releases now get
  track + disc counts from the Discogs API (the CSV export carries neither),
  fetched by the stored `discogs_id`. New keychain-backed Discogs token, a
  Sparkles toolbar action + transient panel (throttled batch with progress),
  and a new local `disc_total` column. `track_total` flows through the
  existing `tracks` tag — so enriched physical releases publish counts and
  render leaf-dots like digital; physical meters read all-solid (you own the
  item, so present = total). `disc_total` now publishes via the additive
  `discs` tag (see Contract above). Re-enriching an already-published release
  whose total changes clears its publish state so the new tags re-emit.
- RELEASES list: alphabetical **index rail** — ruler ticks (longer at each
  letter change) + jump-to-letter chevrons, a dark-digital pill highlighting
  the first artist of each letter, and a merged mauve **state chip** (publish
  dot + medium disc icon, solid = physical / outline = digital).
- Genre picker: **flat alphabetical** dropdown (no family optgroups).

### Docs
- Audio-visual media-type **incubation note**
  (`schema/video-incubation-2026-06.md`).

## 0.1.3 and earlier

See git history / GitHub releases.
