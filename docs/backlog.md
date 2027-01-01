# Backlog

Planned ndisc work that is agreed in outline but not started. Each entry says
why, what, and what is still open. Remove an entry when it ships (the
CHANGELOG takes over from there). Suite-level direction stays in
[`SUITE.md` § Direction / roadmap](../SUITE.md); known blind spots of the
existing checks are in [`open-issues-2026-09-22.md`](open-issues-2026-09-22.md).

## Filter: recently added (idea, 2026-11-25)

**Why.** After adding a few releases (3 on 2026-11-24) there is no way to
list just those to check or finish them. Search and the existing filters
don't know when a release came in.

**Data: already there.** `releases.added_at` (Unix seconds, set on insert)
holds a real date for every row. On the live catalogue: 2,020 rows over 48
distinct days. Most are bulk imports (1,404 on 2026-05-10, 234 on
2026-07-08, 45 on 2026-11-05), then a few a day since. So "recent" needs a
window, not "the last import": e.g. the last 7 days, or since a date.
`added_at` is local only, never published. Not yet checked: what a merge
or a re-import does to it.

**Where it goes (the user's idea, not settled).** The filter row is full
(Disc3 medium, Tag label, Music genre, Film A/V, Image link, Link source…).
Proposal: fold the **A/V filter** (has video / audio-only / any) into the
**medium filter** as a third value, so it cycles *physical / digital /
has audio+video / any*, and use the freed slot for **Recent**.

**The freed slot is uncontested (2026-11-28).** Collections were briefly the
other claim on it; they are now a **scope** (opened, like the database path),
not a filter, so they take no slot in this row. See
[`collections-design-2026-11-27.md`](collections-design-2026-11-27.md) § 3.
Recent is the only candidate.

To settle:
- The merge loses a state. Today A/V can select *audio-only* (digital with
  no video); in the merged cycle, *digital* would mean either all digital
  (overlapping with *has A/V*) or digital without video. Decide which, and
  whether anyone filters for audio-only.
- Recent as the same three-state cycle (`FilterButton`): filled = added in
  the last N days, outlined = older? Or a plain toggle. Fixed N (7?) or a
  setting; a "since" date picker is likely overkill.
- Icon (lucide): `CalendarPlus`, `Clock`, `History` or `Sparkles`. It must
  read differently from the refresh icon beside it.
- Optionally also a sort by date added (newest first), which may serve as
  well as a filter.

## Collections: filing is not obvious from the outset (2026-11-29)

**Why.** Filing the first Apple Music library into a collection on this Mac
worked, and the sequence was right, but it had to be explained. The natural
first move — open the collection you mean to fill — is the one move that
makes filing impossible, since a collection is never a target of itself
(`targets` in `CollectionScope.tsx`); the panel then read "no other
collection" with *File* greyed and nothing saying why. The flow itself is
sound: **switch to All releases → filter the list → file what it shows**.
It is discoverability, not design.

**Done.** The dead end now explains itself (0.11.1): in a collection with
nothing to file into, the panel says filing goes into a collection you are
not in, and to switch to All releases first.

**Open.** The first-time case, where the user has made a collection and has
no idea that filtering is the mechanism. Ideas, none chosen: a line in the
menu when no collection has any members yet; naming the filter in the empty
collection's own list ("nothing filed yet — filter All releases and file
what it shows"); or a note on the import summary, since an import is the
likeliest reason a collection exists at all. Keep it to one sentence
wherever it lands — the flow is two steps once seen.

## A busy database fails instantly: no `busy_timeout` (parked, 2026-11-29)

**Why it came up.** The publish strip's lock line was missing on this Mac
while 1,322 releases sat in a locked collection, and the lookup behind it
used to turn any failure into "nothing is locked". The line was there again
after a restart, so nothing in the query was wrong. The best remaining
explanation is contention: the strip re-reads the locks whenever the list
changes, which is exactly what a bulk filing does, and a read that lands
while another connection holds the write lock fails **at once**.

**What is actually missing.** `open()` sets no `busy_timeout` and the
database is not in WAL mode, so SQLite's default applies: zero wait, instant
`database is locked`. Every command opens its own connection and runs the
schema batch on it, so there are plenty of connections to collide. One
`PRAGMA busy_timeout` in `open()` would make a contended read wait its turn
instead of failing, and it would cover every command, not just this one.

**Why it is parked (the user, 2026-11-29).** It is only seen around a new
install while building, and where it shows up in earnest — a relay or Blossom
check — there is already a *continue anyway* to press. Not worth a change to
every database connection on one unreproduced incident.

**What to watch for.** 0.11.2 made the symptom self-reporting: the strip now
says `lock check failed · database is locked · asked about n releases`
instead of drawing an unlocked library. If that line is ever seen, or any
other read starts failing during a bulk operation, this is the fix — and the
hook should retry as well, since a cached zero outlives the contention that
caused it.

## Covers when the library is not ours to write to (2026-11-30)

**Why.** ndisc assumes a release's cover belongs in the release folder:
`find_cover_deep` looks there, *Extract embedded artwork* and *Match local
covers* write there, and `save_published_covers_to_disk` writes `cover.*`
there. That is right when the audio tree is the user's own. It is wrong when
the library is **managed by another application** or sits on **removable
media** — then ndisc is writing its data into someone else's folder, and a
cover stored only there disappears when the volume is unmounted.

**This is not hypothetical.** On the macOS box 1,315 of 1,483 releases have
their audio under `/Volumes/AV/Music_Apple`, which is Music.app's own managed
media folder (its `media-folder-url`) on a removable disk. On 2026-11-30 all
982 covers for that library were moved out to a parallel tree,
`~/Music/ndisc-covers/<Artist>/<Release>/cover.jpg`, with `cover_art_path`
pointing at it. It works — refresh and scan do
`find_cover_deep(&dir).or_else(|| release.cover_art_path.clone())`, so an
out-of-tree path survives as long as the release folder holds no image — but
the convention lives in a machine-local note and in one-off scripts, and
nothing in the app knows about it. The four writers above would each re-point
a row back onto the disk.

**What.** Make the cover root ndisc's own setting rather than a convention:

- **Detect it at import and at first-run setup**, which is where the user is
  already answering questions about the library. Signals, in rough order of
  confidence: the library root is on a removable or network volume; it is (or
  is under) a known managed location — macOS `~/Music/Music/Media.localized`
  or whatever `com.apple.Music`'s `media-folder-url` names, iTunes' old
  layout, the equivalents on Windows; the root is not writable. Any of these
  → offer a cover directory instead of writing beside the audio, with a
  sensible default beside the library root but never inside it.
- **Store it** (app config, next to `libraryRoot`), default empty meaning
  today's behaviour, and have the four writers resolve a destination through
  one function rather than each joining onto `file_path`.
- **Offer the move** for an existing install whose covers are already in the
  release folders — the macOS box needed a 774-row pass, which is exactly the
  job the app could do itself.

**Still open.**

- **A rename orphans a cover** in any tree keyed by artist and title; the
  release folder does not have this problem, because there the folder *is* the
  identity. Either key the tree by release id (robust, unreadable) or have
  ndisc move the cover when it renames a release. Not settled.
- Whether the setting is per library root (it should probably be, since one
  install can open several databases) or global.
- What `save_published_covers_to_disk` does when the cover root is set — it
  also keeps a `cover-attic` under the app's data folder, which is a second
  precedent for covers living outside the release folder.
- Nothing here changes publishing: the event carries `cover_art_url`, so
  moving a local file is not a reason to mark a release stale.

## Links a release can carry, and the ones it cannot (2026-12-01)

**Why.** A release often has several addresses that mean different things —
the Discogs entry, the Bandcamp album, the artist's or label's own page, and
the store page where it was bought. ndisc has slots for most of these, but
they were added one at a time and it is not obvious which is which, so the
free one ends up holding whatever was pasted last.

**What exists today**, with counts from the macOS catalogue (1,482 releases):

| slot | kind | published | in use |
|---|---|---|---|
| `discogs_id` | integer | yes, `i discogs:release:<id>` | 99 |
| `musicbrainz_release_id` | MBID | yes, `i musicbrainz:release:<mbid>` | **0** |
| `source` | free URL | **yes**, in contract | 150 |
| `labels.site_url` | free URL, per label | no | 8 of 43 labels |
| `bandcamp_id` | text | **no — local only** | **0** |

So there are five, not the two it feels like. Two are unused entirely.

**The collision is in the UI, not the schema.** The link box takes "a Discogs
release, MusicBrainz release or a store link (Bandcamp, Apple Music,
Spotify)" and files a store link as the `source`. There is one `source`, so
pasting an Apple album URL into a release whose `source` is its Bandcamp page
silently replaces one with the other. Both are legitimate; only one fits.

**The answer is several sources, not a private purchase link (the user,
2026-12-01).** This replaces the earlier idea of a local-only purchase link.
Private purchase details are a separate, future idea (see *Valuing a
collection* below).
Source links are other addresses for the same release. They're published so
readers can see where else it appears. They don't say where a copy was
bought or how much of it you have: those are the source name's job. Existing
links stay where they are. See *Decided: one ID, several sources* below.

**`labels.site_url` is the right home for an artist or label page**, and for a
self-publishing artist those are the same page: the label *is* the artist's
site. Recording it once per label beats repeating it per release. It is not
published, which is probably right, but worth deciding deliberately rather
than by omission.

### Discogs masters

**`discogs_id` must stay release-only, and the parser already enforces it** —
`discogs.com/master/…` is rejected with "Not a Discogs release URL!", with a
test, beside the same refusal for MusicBrainz release-groups.

The reason is sharper than "wrong kind of link". **Master ids and release ids
are separate namespaces of plain integers.** A master id stored in
`discogs_id` publishes as `i discogs:release:<n>`, and `discogs.com/release/<n>`
will very likely resolve to a real record that is not this one. A missing
identifier is honest; a confidently wrong one is worse than nothing. Widening
the `i` namespace to `discogs:master:` is not a local change either — the
contract is frozen — and the per-release enrich reads track and disc counts,
which a master does not have.

**But the use case is real, and a source link is the right place for it**
(though the link box can't add a master yet, see below). Three shapes:

- A digital-only release where Discogs holds a single entry. Discogs only
  creates a master once there are several versions, so there is often no
  master at all and the release id is both precise and the only option.
- **A purchase that matches no listed version.** Where a master does exist,
  the copy in hand may match no release under it. An example is a lossless
  download of *Play Monotonous EP*, where master 3644829 lists only a 12" and
  its test pressing. Discogs is then a valid and useful *source* for the
  record, while being unable to identify the *pressing*. That is exactly when
  a master URL in `source` is the honest entry: it points at where to look
  without claiming a specific version, and `source` is published as a URL
  with no namespace semantics, so nothing resolves it as an identifier.
- **No master, and the only release is another format.** *43 Sunsets Remixes*
  has one Discogs entry, release 4088623 ("7 × File, MP3, 320 kbps"), and no
  master. Apple sells the same seven tracks as AAC. The release is worth
  pointing at, but it isn't that copy. Pasting its link sets `discogs_id`,
  because the link box can't save a release as a reference only.

So the rule worth writing down: **`discogs_id` asserts this exact record;
`source` merely points.** A master belongs in the second.

### What the code does now (checked 2026-12-01, v0.12.0)

- **There is no way to enter a master on the release card.** The link box is
  the card's only way to add a link, and it rejects masters. A `source` can
  still hold one that got there some other way. Adding a Discogs release
  leaves that master in place, because `is_catalogue_source` doesn't
  recognise masters.
- **Some existing ids don't follow the exact-record rule.** Some digital
  releases have the `discogs_id` of a vinyl or CD version, and ndisc can't
  tell which. Fix them one at a time, when you come across them. Don't clear
  existing ids in bulk.
- **The Discogs API doesn't return the Apple Music link.** A Discogs page can
  show an Apple Music player, but its link wasn't in the API responses for
  release 4088623 or master 3644829. Enrich can't fill it in from there, so
  for now it has to be pasted.
- **Links that are already set are mostly kept.** A Discogs or MusicBrainz
  link never replaces a store link, and Refresh fills `source` from the file
  tags only when it's empty. Only a store link always replaces what's there.

### Decided: one ID, several sources (the user, 2026-12-01; stage 1 built 2027-01-01)

**Built, in ndisc only:** up to five links per release, added, reordered and
removed on the card, and combined by a merge. They're in a JSON column,
`releases.more_links`, after `source`, rather than the table suggested below: one
row stays one row for restore and merge, as with `source_labels`. A merge that
would pass five is refused and changes nothing, instead of asking which to keep.

**Not built:** publishing the further links (*The contract* and *The readers*
below), and saving a Discogs *release* link as a reference only. Until the
first is done, only the first link goes out, and adding a further one doesn't
mark a release stale. Once it is, releases with further links need republishing.

**An ID is an ID; sources are sources, plural.**

- **`discogs_id` still means this exact release.** Nothing about it changes.
- **The closest match is a source.** If there's no exact release, leave the
  ID empty and add the master as a source. If there's no master either, add
  the closest release as a source, without setting the ID.
- **A release can have several sources, in the order you prefer.** An example
  is its Bandcamp and Apple Music pages, then its Discogs master. Discogs has
  the most detail, but not every release is on it.
- **Up to five sources.** More would be clutter. The Discogs and MusicBrainz
  IDs don't count towards the five.
- **Each is labelled with its site name**, such as Bandcamp or Apple Music. A
  Discogs master is labelled "Discogs master", so it isn't mistaken for the
  exact release. The label comes from the link, so it isn't saved or
  published.
- **All of them are published**, so readers can show them.
- **Nothing moves.** Today's `source` becomes the first in the list, so
  nothing published changes until you add or reorder links.

**Storage (suggested).** Keep `releases.source` as the first link, and put
any others in a new table (`release_id`, `url`, `position`). There's nothing
to migrate and no release goes stale. Merging two releases must combine
their links, without duplicates.

**The link box (suggested).** It adds a link instead of replacing one, and
the card lists them so you can reorder or remove them. It doesn't add the
same link twice. When there are already five, it says so and doesn't replace
any. Merging two releases can go over five, so it must ask which to keep. A
master is always a
source, saved as `https://www.discogs.com/master/<id>`. For a Discogs
release link, it asks whether it's the **exact release** (sets the ID) or
**reference only** (adds a source). MusicBrainz could work the same way, with
release groups in place of masters.

**The contract.** `release.v2` has a single optional `source` and doesn't
mark it repeatable. Allowing up to five looks like an additive change, not a
v3: rule 3 of `changePolicy` allows "strictly more permissive constraints,
where every earlier emitter stays valid". nview and the glmps sites read the
first `source` tag, so until they're updated, they show the preferred link.
It's still a coordinated wave: amend and re-pin the contract, then re-vendor
it and update the readers.

Settle one conflict first: the JSON lets new optional tags be added without
a v3, but `schema/README.md` says adding any non-slug tag needs one.

**The readers.** nview and the glmps sites need to show the whole list. They
also hide any `discogs.com` source when the release has a Discogs ID, which
would hide a master. They should hide only the link that repeats the ID.
They colour the release by its first source link too, so reordering links
can change its colour.

**Still open.**

- How the list of sources looks on the card.
- Whether `labels.site_url` should be published, and under what tag.
- The two unused slots. `musicbrainz_release_id` is a published identifier
  going spare across the whole catalogue.

## Valuing a collection: wantlists, for-sale, worth (not approached, 2026-12-01)

**Why it is here.** Nothing in ndisc attaches value or intent to a release —
it records what you have, not what you want, what you would sell, or what it
is worth. Discogs puts all three on the same page (*Add to Collection*, *Add
to Wantlist*, *Sell a copy*, with Have / Want / Last Sold / Low / Median /
High), so the shape is familiar to anyone arriving from there. This entry
exists so the question is on the record before the data model hardens further,
not because the work is planned.

**What it would touch, in rough order of weight.**

- **A wantlist is not a release.** A wanted record has no files, no folder, no
  cover on disk and nothing to publish — so it is either a release row with a
  state that suppresses most of the app, or a separate table. The first
  infects every count and filter in the catalogue; the second duplicates
  artist/title/identifiers. Neither is obviously right, and picking wrong is
  expensive later.
- **For-sale and prices are market data with a date.** A single "worth" field
  is wrong within a month. Anything useful is a series, or a cached figure
  with a timestamp and a source — which is a different kind of data from
  everything ndisc holds, all of which describes the record itself.
- **Publishing.** The contract describes a *discography*. Whether a reader
  should see that something is wanted or for sale is a question about what
  these events are for, not a field to add. Value is settled: it's never
  published (see the direction below). Intent, such as a wantlist, stays
  local unless that's decided separately.
- **Collections already carry intent, partly.** A named, locked collection is
  close to a wantlist that happens to hold releases you own. Whether a
  wantlist is a collection with a flag is worth asking before building a
  parallel mechanism.

**Direction: a local record, shared only by choice (the user, 2026-12-01;
future scope).** ndisc's discography is a local database, and accounting in
it is there to help the user: what they paid, when, where, and in which
currency, plus estimates of what it's worth now. They could compare those
with other sources, mark releases to come back to, and update the estimates.

- **ndisc never publishes accounting details**, meaning anything tied to
  value. That includes prices, estimates, and totals. Publishing a release
  stays as it is today.
- **ndisc isn't a marketplace or a network.** Buying and selling, between
  people or businesses, is Discogs' business and out of scope. ndisc has no
  user accounts and doesn't collect data about its users. A wantlist or
  for-sale mark would only be the user's own note.
- **Sharing is the user's choice.** For example, they could have a website
  that shows their published discography beside the value details they
  choose. ndisc would make that possible without publishing the details
  itself. The suggested way is a file the user exports, with only the fields
  they pick, encrypted if they want. What happens to it after that is up to
  them. ndisc can't stop anyone taking a screenshot either.
- **Locked by default, with a warning: both, not one.** Accounting details
  start locked, like a new collection. Unlocking them shows a warning, and so
  does each export, as publishing does now. The warning says exactly what
  will be included. Unlocking only allows an export; it never allows
  publishing.
- **Never names, addresses, or anything else that identifies someone.** There
  are no fields for them. Fields for receipts, invoice codes, or purchase IDs
  may or may not be added. An order number can lead back to the buyer
  through the store, so leave them out unless there's a clear need. If
  they're ever added, they're never exported. One exists already:
  `bandcamp_id`, for a Bandcamp order or receipt id. It's local and not
  published. Decide whether to keep it before adding any others.
- **Store accounting separately.** Keep it apart from the fields that get
  published. Code that builds public events must have no way to read it, and
  tests should check that. A full backup includes it, so a backup needs the
  same care as the database. No other export includes it unless the user
  picks those fields.
- **Every amount needs a currency and a date.** Keep what was paid apart from
  estimates, note where each estimate came from, and don't overwrite the
  original amount when converting it.
- **Notes are still public.** Release notes are published, so they're no
  place for receipts, order details, or prices. Their tooltips say they're
  published, but separate storage can't stop someone typing those in. No
  import may copy private notes into them. The Discogs CSV import leaves out
  **Collection Notes** for this reason (`discogs_csv_notes`).

**Not decided, deliberately.** The point of recording it now is that the link
work above and the cover root both became harder for having been settled one
field at a time. If value and intent are ever wanted, they want designing as
one thing.

## Review overlay: docs (R5)

The overlay itself shipped in 0.8.0 (R1–R4: `src/lib/review.tsx`,
`ReviewOverlay.tsx`). Left: **R5, docs**: the README doesn't mention Review,
the covers check or the label art checks yet.

As built, the cover check, upload and save still run in `ReleaseList` (they
share its guard and progress line) and register as `coverActions` while Home
is open; off Home, the Covers tab is read-only. The other maintenance results
(Reconcile, Mirror errors, Relay audit, Tidy names) stay where they are; any
can move into the overlay later.

## Local covers vs Blossom: the size the library is kept to (open)

The full sweep, quality survey and Export list shipped in 0.7.6. One question
is still open: whether the 600 px the library is kept to (and the 400 px
low-res and 2% off-square thresholds) become a setting in ndisc, or stay fixed
numbers shown in the result for the operator to judge.

## Label art: upload a label's local file (stage 3d)

Stages 1–3c and 3e shipped in 0.8.0–0.9.1 (labels in the database, the label
art folder and its matching, local-file checks, Export list, `_labels`). See
the CHANGELOG.

**What.** In Review → Labels, an upload action for a label's local file
(read from `_labels`), the way covers have *Keep disk · upload*: upload to the
primary Blossom server, set the label's image address, republish the 31238
manifest. The export already writes `ndisc:upload` for such labels (43 masters
never published on 2026-11-20), but ndisc has no action that does it; today
the only label upload is the bulk image in the Labels panel.

**Before the first `_labels` fill.** metalheadz and Razors Edge publish one
image, so the plan gives both `metalheadz.jpg`; Razors Edge's published image
is likely wrong. Check it by hand.

## Discogs collection through the API (idea, 2026-11-17)

Setup's Discogs token step (built 2026-11-17, see the onboarding design) checks
the token with `GET /oauth/identity`, which also returns the username. With it,
Setup could import the collection through the API
(`/users/{username}/collection/folders/0/releases`) so a user with a token
needs no CSV export. It covers the same releases without a trip to discogs.com,
but is slow under the 60-requests-a-minute limit for a large collection and
needs a progress line. Open: where the username is kept, if anywhere (config,
not the keyring).

## Physical label: say which kind of media (possible addition, 2026-12-01)

**Why.** A list row says `physical` after the format when you have the release
physically. It doesn't say whether that is a record, a CD, or a cassette.

**Idea.** Show the kind of media instead: `12"`, `LP`, `CD`, `cassette`. Keep
the rule for when it shows (`ownedMedia(r).physical`), so the label, the
medium row, and the physical filter still agree. Keep it as text: marks in
the source dot's centre were tried and dropped as distracting and unclear.

**What the data can support.** On the live catalogue, 445 releases have the
label:

- 127 have a physical main medium. `format` holds the kind of media, as
  Discogs text (`12", 45 RPM, EP`, `2xLP, Album`, `Cass, Mixed`), so a short
  label means picking the media out of it. The row already shows that text.
- 318 have a digital main medium. `format` mostly describes the files
  (`FLAC 16/44.1`, `MP3 320`), so it can't name the physical copy. A linked
  Discogs release could, but a Discogs link alone doesn't prove you own that
  edition.

**Open.** Whether the kind of media is worth a new local field. Without one,
those 318 can only say `physical`.

## Ideas, not agreed (recorded 2026-11-17)

Loose thoughts for later, kept here so they aren't lost. None is planned and
none should shape current work.

### Genre interests

Ask the user which genres they care about, at Setup or later, and let that
shape how genres are presented: which come first in the genre picker and
filters, which are grouped or folded away. Not essential to the catalogue, so
it stays optional at most.

### More than one discography

**Superseded 2026-11-27 — see `docs/collections-design-2026-11-27.md`.**
The user settled the key questions that evening (one keypair per machine;
a release may belong to several discographies), and those two answers rule
out a database or a column per discography: with one key, two databases
collide on `disco-vault:<rowid>` and on the single labels manifest. The
design is **collections inside one database**, plus a split of platform
from seller in `source_label`. **Amended 2026-11-28:** a collection is a
*scope* the user opens, not a filter; it can be **publishing-locked** (locked
by default), and a lock never decides what event *kind* its releases publish
as. Corrected the same day: samples and mixes **are** publishable as releases —
`release.v2` already carries `type: sample`/`stem`/`field-recording` and
`category: mix`, ndisc emits `type`, and glmps already filters the full enum.
Also corrected there: the **Apple Music import is already built**. The sketch below is kept
as the record of how the question was first framed.

Keep several discographies side by side instead of one per database. Two kinds
of user in mind:

- a **listener** who wants separate discographies per source (e.g. what they
  own physically vs a streaming library);
- a **music-industry professional or enthusiast** managing an artist, a label
  and its sub-labels.

Sketch: on each import, ask whether the releases go into the current
discography or a new or different one; switch between discographies with a
selector, dropdown or tabs. Undeveloped. Things to settle before it becomes a
plan: whether a discography is a separate database file (works today through
Open / Create database) or a column within one; how it maps to publishing,
given the rule of **one keypair per discography or pseudonym** (otherwise the
`disco-vault:<id>` addresses collide); and whether a release can belong to two.

### Current feed: revisit

The Current view (kind 31239 feed notes) works, but hasn't been looked at
since it was built in June. Checked 2026-11-17: all four notes in the
catalogue are live on relay.nfunc.xyz with the event ids ndisc stored, and no
deletion touches them; they were not lost with relay.fizx.uk. (They looked
unpublished in the **dev** build, which reads its own `-dev` database.)

**What Current is for (the user, 2026-11-17).** It was a first build of
letting an ndisc user publish a Nostr note with a release from the
discography attached; the four live notes are tests of that. The direction is
to build it out into a proper note-publishing format, as either **regular
notes** or **long-form notes**. (Today's notes are kind 31239 under the frozen
`feed.v1` contract; moving to standard note kinds — kind 1 and NIP-23 kind
30023 — would be a contract decision, and glmps and nview read 31239.)

**Drafts.** Drafts stay drafts and don't need to show their image, but a draft
that has an image link should say so, e.g. a small image icon or count on
the card.

**Images on Blossom:** shipped in 0.7.4 (see CHANGELOG). The only
nostr.build files left are ntree/nsmpl's 11 audio clips (the clip.v1 work).

### Current: image gallery and formatted text (recorded 2026-11-17)

**Gallery.** A note can already carry several images: each line of the
editor's *Image URLs* becomes an `image` tag, and `feed.v1` already reads them
as lead + gallery. But no reader shows anything past the first: ndisc's Live
on relays card shows a thumbnail of `images[0]`, glmps's Current page shows
`images[0]` full width. Wanted: show the rest as a gallery, for promotional
images and the different views of a physical release (cover, back, inlays,
disc). Displaying them needs no contract change; it's a glmps change
(`src/pages/Current.tsx`, in both site forks) and optionally ndisc's card.
*Labelling* each view (back, inlay, disc…) would be a contract addition,
e.g. an optional second value on the tag, `["image", url, "back"]`, which
readers that don't know it ignore. Images go to Blossom (0.7.4).

**Formatted text.** Nostr has no formatting of its own: an event's content is
just a string, and what it means is up to the event kind. Regular notes
(kind 1) are plain text by convention; long-form notes (kind 30023, NIP-23)
are Markdown. For kind 31239, `feed.v1` currently says the content is
**plain text**, so headings, bold, lists and links would mean:

1. a contract decision: the content becomes Markdown (wording change and SHA
   bump in `schema/feed.v1.json`, so a coordinated wave with glmps and nview);
2. client-side rendering in every reader (ndisc, glmps, nview) with a Markdown
   renderer and HTML sanitising, and line breaks kept as they are today, so
   the four existing plain-text notes still render the same;
3. general clients would show the raw Markdown characters in their fallback,
   which only shows the title today anyway.

Feasible, and the existing notes survive it. Choose together with the gallery
labels, so `feed.v1` moves once.

**Decided 2026-11-17: `feed.v1` stays as it is.** Gallery and formatting are
directions to explore, not planned work. A later nice-to-have: let the user
choose between publishing as a standard note (kind 1) or a long-form note
(kind 30023). Not now; Current is fine for today's purposes while the
existing features are tested.

### Bandcamp import: no solution yet

Bandcamp is the one store with no standard structured export of a fan's
collection, so there is nothing to import it from the way Discogs (CSV) and
Apple Music (library XML) are imported. ndisc's existing Bandcamp handling only
records provenance (a receipt id and a store URL; see
[`file-data-handling-2026-09-22.md`](file-data-handling-2026-09-22.md)), not
metadata. Today Bandcamp releases come in through the library scan of the
downloaded files. Open: whether any route is worth it (e.g. purchase emails or
the per-account ledgers kept by hand) or this stays scan-only.

## Feasibility and a suggested order (2026-11-17, updated 2026-11-25)

Each line says how big the work is and what it leans on. The order
front-loads small, self-contained work and leaves the one structural change
until last, so nothing built earlier has to be redone.

1.–4b. Done: 0.7.3, the Current feed check and its images on Blossom (0.7.4),
   the cover grid (0.7.5), the covers report, quality survey and Export list
   (0.7.6), and label art stages 1–3e (0.8.0–0.9.1). See the CHANGELOG.
4c. **Label art 3d (upload a label's local file)** and **Review R5 (docs)**.
   Small; finish what 4b started.
4d. **Recently added filter.** Small once the filter-row layout is decided;
   the data (`added_at`) is already there.
5. **Discogs collection through the API.** Medium; builds on 0.7.3's token
   step (the username is already in hand). Needs progress reporting and rate
   limiting at 60 requests a minute.
6. **Genre interests.** Small to medium, and optional. Easier after the grid,
   since it changes how filters present genres in both views.
7. **More than one discography.** Designed 2026-11-27 as *collections in one
   database* — `docs/collections-design-2026-11-27.md`, which replaces the
   framing below and lists its own stages. Originally: large and structural,
   database or column,
   config, keys (one keypair per discography), publishing, and every view.
   Write a design doc first. Anything stored per user before this (genre
   interests, view choices such as the grid layout, kept today under the one
   `ndisc.homeLayout` localStorage key) should be kept where it can later
   become per discography.
8. **Bandcamp import.** No technical route today; stays research until
   Bandcamp offers an export, or another source (purchase emails, the hand-kept
   ledgers) turns out to be good enough.

## Still to test: Discogs CSV import on Windows

A fresh database with a Discogs CSV import has only run against a stand-in
backend, never the real one on Windows. It was meant to happen before 0.7.3;
0.7.3–0.9.2 shipped without it. Run it on the Windows machine with a new
database and a real collection export.
