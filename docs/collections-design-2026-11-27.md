# Collections — several discographies in one database (design, 2026-11-27)

**Status:** agreed with the user in conversation on 2026-11-27. **Nothing is
built.** This supersedes the backlog's *More than one discography* sketch
(`docs/backlog.md`, § Ideas, not agreed), which assumed a database or a column
per discography — § 2 shows why neither works once the key question is
settled.

**Amended 2026-11-28**, after reading the code and a second conversation.
Three changes, each marked where it lands: a collection is a **scope**, not a
filter (§ 3); a collection can be **publishing-locked**, and that lock never
decides what *kind* its releases publish as (§ 5a); and the **Apple Music
import is already built** (§ 7, § 10), which the first draft had wrong. Still
nothing built of collections themselves.

**Stage 2 built 2026-11-29, in 0.11.0** (on Linux) — see § 11 for what was
built and where it departs from this text.

A **collection** is a named set of releases the user curates, several of which
can exist side by side in one catalogue, with a release free to belong to more
than one. Two kinds of user are in mind:

- a **listener** keeping their sources apart — what they bought on Bandcamp
  against what sits in an Apple Music library;
- an **artist, label or store** managing projects, aliases, sublabel series or
  an artist roster. Management is the idea, and the direction of travel is
  towards music *creation* more than collecting.

The near test case is this Mac: 162 digital releases that are Bandcamp-shaped
for our purposes, plus an Apple Music library on an external drive in Apple's
own encodings. Both are real, both are local, and they are different enough to
exercise the design.

**It is not essential.** Publishing is partly a demonstration — that a
discography can be read back from a website and from an app, and that a label
could show *portions* of one catalogue in different ways. That framing is why
§ 5 matters and why the rest can be built without it.

## 1. Decisions taken (2026-11-27, amended 2026-11-28)

| Question | Decision | What follows |
|---|---|---|
| Is a second collection published? | Yes — but readers are a demonstration, not a requirement | § 5 is wanted, not urgent |
| How many keypairs? | **One per machine.** One identity, one Blossom server, one relay | No per-collection key, no keyring change |
| Separate databases? | **No** | Forced by the two rows above — see § 2 |
| Can a release be in two collections? | **Yes.** Duplicate purchases are real, and physical/digital pairs more so | Junction table, not a column (§ 3) |
| Non-FLAC audio? | **Read-only.** If the file is not FLAC, ndisc does not write tags to it | § 7 |
| Deleting a collection | Retire first, then delete; never cascade to releases | § 3 |
| Subscription libraries | **No.** Streaming subscriptions are not what ndisc is about | § 7 |
| Removable media | Supported if the user insists, never designed for | § 8 |
| How a collection is reached | **Opened, not filtered** — a scope, like the database path (2026-11-28) | § 3 |
| Publishing a collection | **Locked by default**; the lock blocks, never retracts (2026-11-28) | § 5a |
| Samples, mixes, other non-releases | **Publishable as releases** — `type: sample` and `category: mix` already exist in the contract (corrected 2026-11-28) | § 5a |

## 2. Why one database is forced, not merely preferred

The published address of a release is

```
31237:<pubkey>:disco-vault:<release_id>
```

and `release_id` is the **SQLite rowid**. `d` is the only structurally
guaranteed tag in `release.v2`, and the `disco-vault:` prefix is frozen.

With one keypair and two databases, both hold a release with rowid 1, both
publish to `31237:<pk>:disco-vault:1`, and the second silently replaces the
first. The labels manifest is worse: it is a single `disco-vault:labels`
per key, so two catalogues would overwrite each other's label library on every
publish.

So "one keypair" and "separate databases" cannot both hold. Since the keypair
decision is the firm one, the database question answers itself: **one database,
collections inside it**, where every rowid is unique by construction and the
manifest stays coherent.

This also keeps backup simple — one file to copy, one file on Proton.

## 3. The model

A release can be in several collections, so the link is a junction table, not
a column:

```sql
CREATE TABLE collections (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    name      TEXT    NOT NULL,
    note      TEXT,
    retired   INTEGER NOT NULL DEFAULT 0,
    position  INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

CREATE TABLE release_collections (
    release_id    INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    PRIMARY KEY (release_id, collection_id)
);
```

Notes on the shape:

- **`ON DELETE CASCADE` is on the membership rows only.** Deleting a
  collection removes memberships, never releases. A release that ends up in no
  collection is **unfiled**, which is a real and permanently valid state — the
  162 releases here start that way.
- **Retire before delete.** `retired` hides a collection from pickers and
  filters while leaving its memberships intact, the same shape `gtrack` uses
  for archived/retired repositories. Deleting is then a second, deliberate act.
- **No default collection is created on migration.** Inventing "Bandcamp" for
  162 rows would be a guess; `source_label` already says where they came from
  (§ 4), and the user can file them in bulk from that.
- SQLite has no difficulty here. At 162 releases and 216 KB this is not a
  performance question at any plausible size.

### A collection is a scope — opened, not filtered (amended 2026-11-28)

The first draft called a collection a **filter**. That was wrong, and the
correction matters more than it sounds. There are three distinct kinds of
thing in ndisc, and the draft collapsed two of them:

- a **view** — Home, Stats, Table, Labels, Current: a *way of looking* at the
  catalogue, chosen in the view-switch group;
- a **filter** — lives inside the release list, resets, and answers "which of
  these rows" (medium, label, genre, A/V, cover link, source, source link);
- a **scope** — *which catalogue am I in*. There is exactly one today, and it
  is the database path.

A collection is the third. This is also why separate databases felt right at
first: the user was reaching for a scope, and the database path was the only
scope ndisc had. What § 2 rules out is the *storage*, not the feel.

The user's own test of it (2026-11-28): "Where's my apple music collection,
I'll open it (not filter it), where are my mixes, samples?" The goal is that
collections *feel* independent even though the user knows they are not.

Three things follow, and all three are improvements:

- **It takes no filter slot.** The filter row is full; the backlog's
  *recently added* idea frees exactly one slot by folding A/V into the medium
  cycle, and wanted it for *Recent*. With a collection as a scope the two stop
  competing: **Recent takes the freed slot** (`docs/backlog.md`).
- **The top-bar grammar already has a home for it.** `SUITE.md` § Top-bar
  grammar allows the left/identity group to hang **one app-scoped
  affordance** — the cited example is nplay's music-folder path. ndisc has
  nothing there. A collection chip beside the version chip is exactly that
  kind of control: it states what you are looking at.
- **A scope persists across view switches; a filter cannot.** Open *Mixes* and
  Stats, Table, Labels and Current all stay inside it. That persistence *is*
  the independence, and it falls out of the architecture rather than being
  faked. The centre focal module is ndisc's library-stats readout, so it
  narrows too and the headline counts become that collection's — free, and the
  strongest signal of the lot.

**A view across all of them is still the default**, so the draft's rule
survives intact: nothing is reachable *only* by choosing a collection first.
"All releases" is simply one state of the scope selector, and the state it
starts in.

**Cost, since the user raised storage and overhead.** `list_releases` already
takes all ten filters as optional SQL parameters and filters in the database,
so a scope is one more parameter and the query returns only that collection's
rows. You only ever fetch the open collection, so the *number* of collections
costs nothing at display time. Four call sites thread it through —
`ReleaseList`, `BatchEditView`, `CurrentView`, `ReleaseDetail` — which is also
exactly the list of things that ought to narrow.

**Sellers become collections by one deliberate act.** A user wanting their CPU
Records or Móatún 7 purchases as a thing they open filters by seller once
(§ 4), bulk-files the result, and from then on opens it. Sources describe;
a collection is the decision to present one.

**"All is all" (the user, 2026-11-28).** The across-all view is not narrowed by
anything a collection says: there is **no "exclude this collection from All"
flag**, and one was proposed and deliberately turned down. The case for it was
that the Apple library here is 1,325 albums, 800 of them partial purchases, and
would swamp a 162-release catalogue in the default view. The case against is
stronger: **partial is a transient state.** Apple offers "complete this album"
on every partial purchase, so some will become full over time and others will
be dropped and unpublished — and a condition that changes should not become a
permanent structural property of a collection. The question the flag was
reaching for is better asked **at import**: "*n* partial releases are present —
exclude them?" Which the importer already asks, as the *Full albums only* tick
box, and already has the numbers for (`newFull` / `newPartial` in the scan
report); only the wording leaves the count unsaid.

## 4. Source, seller, reference — three facts in two fields

This is independent of collections, smaller, and should be settled first,
because it is what makes the counts honest. Today's catalogue:

| `source_label` | host in `source` | n |
|---|---|---|
| Bandcamp | discogs.com | 62 |
| Bandcamp | bandcamp.com | 47 |
| CPU Records | discogs.com | 29 |
| CPU Records | other | 4 |
| (none) | — | 19 |
| Record Store | discogs.com | 1 |

Two problems are visible in that table:

1. **`source` is not an acquisition link.** 62 of the 109 Bandcamp releases
   point at discogs.com. That field is mostly *where the metadata came from* —
   a reference. It is also the one that reaches the wire (`source` tag,
   emitted only when http(s)).
2. **`source_label` carries two facts.** Bandcamp is a **platform**; CPU
   Records is a **seller** — and CPU Records is itself a Bandcamp shop. So
   those 33 releases are missing from the 109 rather than forming a separate
   channel, and no field records which shop a Bandcamp purchase came from.

Three facts, two fields. The refinement is to name them separately:

- **platform** — Bandcamp, Discogs, Apple Music, a record store, direct;
- **seller** — CPU Records, Móatún 7, the shop's own name on that platform;
- **reference** — the existing `source` URL, renamed in meaning if not in
  column, and left as the thing that reaches readers.

**Most of this already exists in the frontend (read 2026-11-28).**
`src/lib/source.ts` holds `SOURCE_PLATFORMS` — a curated roster with domain,
colour and digital/physical seeds — and per-name overrides live in the
`ndisc.sources` setting. CPU Records is *already* an entry there, annotated
"CPU's own shop (Bandcamp-backed)". So stage 1 is not inventing a concept: it
is giving the platform a column of its own and backfilling it, then letting
`source_label` mean the seller alone. One sign of the conflation is in the
Apple importer, which writes `source_label` as `Apple Music` **or**
`Apple Music (partial)` — a completeness flag riding inside a platform name.

This matters beyond tidiness: a full-label purchase on Bandcamp can be
hundreds of releases from one seller on one platform, and that is a shape the
current single field cannot describe.

### The line between a source and a collection

Worth stating, so this does not collapse into "sources with extra steps":

- A **source** is a *fact* about a release — where it came from. One per
  release, inherent, not chosen.
- A **collection** is a *decision* by the user — curation, and the unit a
  portion of the catalogue is published as. Many per release.

Sources describe; collections present. The label, artist and sublabel-series
cases are all the second kind, which is why sources alone do not reach them.

## 5. The wire: letting a reader see a portion

Today nothing on the wire says which collection a release is in, and
glmps / nview show everything published by the owner key. For the "display
aspects or portions" case, a tag has to carry it.

`release.v2.json` is **frozen, additive-only**, and the precedent is well
worn: `tracks` and `discs` were added as optional tags without bumping the
version, and `labels.v1` took `parent` additively on 2026-11-26. So this is a
normal amendment, not a coordinated wave — older readers ignore an unknown
tag and keep working.

Proposed, to settle when it is built:

- a **repeatable optional tag**, one per collection a release belongs to
  (repeatable because a release can be in two);
- the tag's **name** — `collection` reads plainly; a `t` tag would be
  conventional Nostr but collides with topic/hashtag use;
- the **value** — the collection's name, matched the way label names are
  (trimmed, case-insensitive), rather than a rowid, which `labels` already
  taught us churns;
- **unfiled releases carry nothing**, so the common case adds no bytes;
- whether a reader **groups** by it or merely filters is each reader's choice,
  not the publisher's.

Deliberately out of scope: any change to `d`, which stays
`disco-vault:<release_id>` and frozen.

## 5a. Publishing locks, and what a collection may not decide (2026-11-28)

Collections are not only about commercial releases — the user's framing is
curation, collaboration, sharing media and creating (nsmpl). Two of the
planned test collections, long mixes / radio recordings and audio samples,
are not releases in any ordinary sense. So a collection needs to be able to
say "this is not for publishing", and the user may genuinely want to share a
sample library on the suite's own relay.

Those are two different wants, and keeping them apart is the point of this
section.

### The lock

A `locked` column on `collections`, enforced in **Rust** at the two choke
points — `publish_release` and `publish_ids` — not in the UI, because it is a
safety property and the UI is not where safety lives.

- **Locked by default on creation.** Unfiled releases are unaffected, so the
  162 here behave exactly as they do today; anything deliberately filed is
  also deliberately unlocked. The irreversible failure is an accidental bulk
  publish — retracting events afterwards is the expensive direction — so the
  default goes the safe way.
- **Any locked membership blocks.** A release in two collections, one locked,
  does not publish. Safe composition.
- **A lock never retracts.** It blocks new publishes; it never unpublishes.
  The same principle as § 8's "nothing destructive on absence".
- **It reports rather than hides.** Otherwise a locked collection's
  edited-since-published members sit permanently `stale` with no explanation.
  The publish panel should say "4 stale · publishing locked by Samples".

### What the lock is not

**A collection decides whether its releases publish. It never decides what
*kind* they publish as.** That principle holds — but it is a much smaller
claim than the first version of this section made, because what a release
publishes as is already a per-release field, and the contract already covers
the cases that prompted the question.

**Corrected 2026-11-28, same day, from the contract and the readers.** The
first version of this section argued that samples and long mixes should not be
published as kind 31237 at all, and that they belonged to nsmpl's clip kinds.
That was wrong twice over, and it was agreed on before it was checked:

- `schema/release.v2.json` carries a **`type`** tag whose enum is
  `music · sample · stem · field-recording · message · other`, and
  **`category`** includes `mix`. So the contract was built for exactly this.
- **ndisc already emits `type`** (`lib.rs`, `push_tag(…, "type", t)`), and the
  catalogue on this Mac already uses `category: mix` on three releases. Every
  one of its 162 is `type: music`.
- **glmps already filters on it.** `src/components/FilterBar.tsx` holds
  `TYPE_ORDER` with the full enum and `CATEGORY_ORDER` with `mix`, commented
  "Schema enums from ndisc". So the reader side is built, and the fear that a
  reader would draw a sample pack as an album was unfounded.
- `clip.v1` / kind 1063 is a **clip of a track** — ntree and nsmpl's
  ten-second previews, eleven of them in nurture's events. That is not a
  sample someone made, so it was the wrong home to point at.

So "maybe we want a library of samples we made on our relay, maybe we want to
share them all" (the user, 2026-11-28) is **already supported end to end**: set
`type: sample`, publish, and a reader can tell them apart. No new kind, no
contract change, no nsmpl dependency.

What survives unchanged is the **lock**, and its default, for the reason given
above: an accidental bulk publish is the expensive direction whatever the
releases are. And the boundary survives in its narrow form — `type` is a fact
about a release that the user sets per release, so a collection should neither
set it nor override it.

One consequence worth keeping in view: because `type` already distinguishes
them, the § 5 `collection` tag is **not** needed to keep samples out of a
reader's album view. Stage 3 stays optional, which is what § 10 assumed.

## 6. Settings scope

Twelve `ndisc.*` keys exist today in one flat namespace. Drawing the line now
costs nothing and avoids migrating them later; two of these arrived this month.

| Scope | Keys |
|---|---|
| Per machine / identity | `relays`, `blossomServers`, `theme`, `forceSetup` |
| Per catalogue | `sources`, `labels`, `labelArtFolder`, `labelSort`, `homeLayout`, `statsPage`, `driftDismissed`, `dupDismissed` |

With one database the per-catalogue set needs no namespacing yet. The rule to
hold is that **nothing new should be keyed per collection** unless it is
genuinely a property of the collection, in which case it belongs in the
`collections` table rather than in localStorage.

## 7. Importing, and the libraries we actually have

Four onboarding shapes, each different:

| Source | State |
|---|---|
| Discogs CSV | Built. Still untested on Windows against a real export (backlog) |
| Bandcamp | Manual today. No export route exists; purchase emails and the ledgers were the noted dead end |
| Apple Music | **Built** — `src-tauri/src/apple_import.rs`; see below (corrected 2026-11-28) |
| A folder of files | Built — the local library import |

**Apple formats need no conversion.** `AUDIO_EXTS` already accepts `m4a`,
`alac` and `aac` alongside `flac`, so that library imports as it stands.

**The Apple Music import is already built — the first draft had this wrong
(read 2026-11-28).** `src-tauri/src/apple_import.rs` is 426 lines: it groups
purchased tracks into albums, derives the format (`AAC 256` / `ALAC`), marks
full against partial, maps Apple genres to `release.v2` slugs where the
meaning matches, and carries a duplicate match key checked against the 2026-11
Apple ledger at 95%. `scan_apple_xml` (a dry run) and `import_apple_xml` are
wired into **both** `LibraryPanel.tsx` and `Startup.tsx`, so it is in
onboarding as well as the running app.

Two consequences, both of which shorten the path:

- It writes **no `file_path` and no `source` URL** — metadata only. So § 8's
  removable drive does **not** stand between this Mac and a second
  collection. The drive only returns if local files or covers are wanted from
  it.
- It stamps `source_label` as `Apple Music` / `Apple Music (partial)`, which
  the existing source filter finds exactly. So filing an Apple library into
  its own collection needs **no importer change at all**: file the existing
  catalogue in bulk from a filter, run the import, then bulk-file the new rows
  from the `Apple Music` filter.

Nothing has imported it here yet: the catalogue is 162 rows with no
`Apple Music` source label, so it is a clean first test.

**What the export actually holds here (read 2026-11-28):** 4,694 tracks, 25
videos skipped, **1,325 albums — 524 full, 801 partial**; 4,611 m4a and 25 m4v
under `/Volumes/AV/Music_Apple/Music/<Artist>/<Album>/`, with 1,316 albums
having every track located on disk. Track kinds: 4,560 Purchased AAC, 94 AAC,
**10 Protected AAC** (old FairPlay — those will not play and cannot be
tag-read) and 5 Apple Lossless. The folder tree is the same shape the folder
import expects, which is why either importer can read this library.

**`file_path` is filled from the export itself (built 2026-11-28).** The
Location of every track was already in the XML and `apple_import` discarded
it; it now derives the album's folder (`album_dir`) and the import writes it,
so one pass gives Apple's own facts *and* the files. That also makes the two
importers mutually idempotent, since the folder import de-duplicates on
`file_path` alone — before this, an Apple import and a later scan of the same
tree each created their own copy of every album.

**Nothing re-judges "partial" on a second run.** The import skips an album
already in the catalogue (by `match_key`), so an album completed on Apple later
keeps its `Apple Music (partial)` label. With `file_path` filled the live
record is the folder rather than the export: `track_count` against
`track_total` after a library rescan is what will show an album completed.
Re-reading an export to update existing rows would be a separate mode, and is
not built.

**The 18 the import will skip are not 18 albums ndisc already has — only 2
are (read 2026-11-29).** `NOTE-for-macos-2026-11-29-collections.md` § 3 step 5
reads the dry run's "18 skipped" as 18 releases already in the catalogue, to
be filed by hand. Checked against the live 162-row database and this code, it
is three different things. The check is a faithful reproduction of
`import_apple_albums`'s loop rather than the code itself, but it reproduces
the dry run's figures exactly — 1,325 albums, 1,307 imported, 18 skipped — and
the loop's order matters, since the `file_path` check runs before the match-key
one so an album turned away on its path does not consume its key.

- **2 are already in the catalogue.** Cygnus *Radical User Interfaces* (#118,
  CPU Records) and Marsen Jules *Les fleurs* (#121, Bandcamp — matched through
  the case fold against *LES FLEURS*). Those two are the whole of step 5.
- **1 loses its folder to an earlier album in the same export.** Model 500
  *Classics* against Aphex Twin *Classics*: Apple filed both under
  `Compilations/Classics`, and the first in wins the path. A different album,
  lost to a folder name.
- **15 collide with another album inside the export**, on `match_key` doing
  exactly what it was built to do. Winner first in (artist, album) order:

| Skipped | Taken instead | Why they collide |
|---|---|---|
| 2562 — *Aerial (Album Sampler 2)* | *Aerial* | bracket |
| B12 — *Time Tourist (Expanded Edition)* | *Time Tourist* | bracket |
| Carcass — *The Heartwork EP* | *Heartwork* | trailing EP |
| Grandmaster Flash & The Furious Five — *The Message* | *The Message (Expanded Edition)* | bracket |
| Jean-Jacques Perrey & Luke Vibert — *Moog Acid* | *Moog Acid - EP* | ` - EP` suffix |
| Killing Joke — *Change (The Youth Mixes)* | *Change (Spiral Tribe Mixes)* | bracket |
| Killing Joke — *Killing Joke (Bonus Track Version)* | *Killing Joke* | bracket |
| Luke Vibert — *Halloween* | *Halloween (Part Two)* | bracket |
| Modeselektor — *Monkeytown (Deluxe Edition)* | *Monkeytown* | bracket |
| Source Direct — *A Made Up Sound / The Cult* | *… (2016 Remasters)* | bracket |
| The Future Sound of London — *Lifeforms* | *Lifeforms - EP* | ` - EP` suffix |
| The Orb — *Orblivion (Double Disc Version)* | *Orblivion* | bracket |
| The Orb — *…Ultraworld (Deluxe Edition) [Remastered Digital Version]* | *…Ultraworld (Deluxe Edition)* | bracket |
| Various Artists — *2oo* | *2Oo* | case only |
| Various Artists — *Warp20 (Unheard)* | *Warp20 (Recreated) [Bonus Track Version]* | bracket |

**Fixed the same day — 15 of the 16 now import.** Every one of the 15 has a
folder of its own, and all 15 are on disk; not one shares a folder with the
album that beat it. That is the whole argument: `match_key` earns its
looseness against the *catalogue*, where a release's `file_path` points
wherever its own files are and the title is all there is to compare, but
against the rest of the export the folder is a better identity than a
loosened title, and the `file_path` check already guarantees no two albums
claim one. So the key now gates only an album with **no** folder. The
catalogue check is untouched, and one folder is still one release. Against a
copy of the live catalogue: **1,322 imported, 3 skipped, no errors, and a
second run imports 0.** The dry run models the same rule now, and counts the
three reasons apart instead of calling all of them *in catalogue*.

Two of the recovered pairs read as one release in the list — *Moog Acid* and
*Lifeforms* each appear twice, the album and the EP, because Apple's ` - EP`
suffix becomes `category` rather than part of the title. They differ by
category and track count, and the catalogue already had a pair of that shape
(Seefeel's *Sol.Hz* in FLAC and MP3), so nothing new is asked of the UI.

**Roughly half of those 15 are different releases, not editions of one
album** — *Change*'s two mix sets, *Halloween* against *Halloween (Part Two)*,
*Warp20 (Unheard)* against *(Recreated)*, *Aerial* against its sampler, two
compilations called *2oo* and *2Oo*, and in three cases an EP beside the album
of the same name. The match key's own note is right that a false match only
skips an album and never duplicates or changes one, so nothing is damaged —
but about eight real releases silently do not arrive, and the operator is not
told which.

**The import's own summary still cannot tell the reasons apart.** `skipped` is
one counter for "already in the catalogue" and "its folder is taken", and
`errors` stays empty for both. The dry run was split on 2026-11-29 and the
count it conflated is down from 18 to 3, so the pressure is off; a reason per
skip in `ImportSummary` would still read better, and is not built.

**Subscription downloads are out, firmly (2026-11-27).** ndisc is about files
the user has, not files they have access to. A streaming subscription's
downloads are not a discography, and no amount of tagging makes them one. If
some future thing wants to report that *n* files, releases or artists form
part of a rented library, it is not this one. The practical rule is narrower
and easier: **do not let subscription detail interfere with files.** An import
that meets such files should pass over them rather than try to describe them.

**Lossless against lossy is a suite question, not an ndisc one.** ntree
already scans both, and the useful goal — telling file types apart and
categorising them — spans the suite rather than this app: how ntree hands
files to nsmpl is worth probing before anything here depends on it, and nplay
straddling libraries in different directories with mixed file types is a high
bar, though a rewarding one if it can be reached. Nothing in this design waits
on it; the read-only rule below holds whatever the answer.

**But it is read-only for tags.** `apply_edits_to_file` is FLAC-only, so
nothing ndisc writes reaches an m4a file. The agreed rule is the simple one:
**if the file is not FLAC, it is read-only.** (Strictly, `m4a` is a container
that may hold AAC *or* ALAC, and ALAC is lossless — but the rule is drawn on
what ndisc can write, not on what the container holds, which keeps it true
whatever is inside.) The UI should say so where edits are offered, rather than
accepting an edit that silently never lands.

## 8. The removable drive

The Apple Music library lives on an external drive. Large libraries on
machines with little internal storage make that a common shape, so it is worth
handling — but **it is something to handle, not something to design for**
(the user, 2026-11-27). Removable media is a tall order and should not shape
the rest of this work.

The obligation is deliberately small: if the user wants it, allow it, and
guarantee one thing only — **nothing destructive on absence** — as gracefully
as can be managed. Onboarding is the better place to meet it, by asking
whether the library sits on removable media and saying plainly that it is not
a good idea.

When the drive is unmounted, every `file_path` for that library stops
resolving at once. Today that would read as damage: the drift check compares
database values against file tags and cannot read the file; the cover checks
would report `no_local` for the lot.

What needs deciding when this is built:

- a collection (or a path root) can be **offline** rather than broken, and
  checks skip it with a plain "not mounted" line instead of hundreds of
  findings;
- offline is **detected**, not declared — if the root is absent, say so;
- nothing destructive ever triggers on absence: no clearing of paths, no
  unpublishing, no bulk edits.

If that proves unworkable the fallback is to move the library to internal
storage, which costs only disk.

## 9. Open questions

0. *Settled 2026-11-28:* how a collection is reached (§ 3, a scope);
   publishing locks against event kinds (§ 5a, corrected the same day); and
   that the across-all view stays unfiltered — "all is all", with partials
   excluded at import time if at all (§ 3).
1. The tag name and value in § 5, and whether readers group or filter.
2. Whether **platform** and **seller** are two columns, or one column plus a
   vocabulary table — and what happens to the 19 releases with neither.
3. Whether a collection can be published as a whole (a manifest of its own,
   like `labels`), or only implied by the tags on its releases.
4. Whether `source` should be renamed on the wire now that its meaning is
   "reference", or left alone because it is frozen and readers rely on it.

## 10. Suggested stages

Each stage is useful on its own and none forces the next.

1. **Source split.** Separate platform from seller; keep `source` as the
   reference URL. Backfill from the existing data (`Bandcamp` → platform
   Bandcamp; `CPU Records` → platform Bandcamp, seller CPU Records). Small,
   local, no contract change, and it makes every count honest.
2. **Collections, local only.** *(Built 0.11.0 — § 11.)* The two tables plus the `locked` column
   (§ 5a), the scope selector in the left group (§ 3), `collection_id`
   threaded through `list_releases` and its four call sites, bulk
   file-from-filter, retire and delete, and the Rust publish guard. Nothing
   published changes.
3. **The wire tag.** Amend `release.v2` additively, emit the tag, publish.
   Readers continue to work untouched.
4. **Readers.** glmps and nview read the tag and offer a portion view. A
   separate wave, at the suite's pace.
5. **Apple Music import.** Already built (§ 7) — so what is left is *running*
   it into its own collection, which stage 2 is enough for. Only local files
   or covers from the drive would need § 8's offline handling.

The order is deliberate: stage 1 pays for itself whatever happens to the rest,
and stage 4 is the only one that needs other repositories.

**Where to start (2026-11-28).** For the near goal — two collections on this
Mac, and developing against Linux's larger library — **stage 2 is the stage
that delivers**, and stage 1 is not a prerequisite for it: the Apple import
already stamps a distinct source label that the existing filter finds. Stage 1
still earns its keep, but on Linux, where sellers (CPU Records, Móatún 7)
outnumber platforms — not on these 162. The test matrix the user has in mind:
this Mac, the current 162 plus Apple Music; Linux, the 1,899 plus long mixes /
radio recordings plus samples; Windows unchanged as the Bandcamp backup.

## 11. What stage 2 built (0.11.0, 2026-11-29)

As § 3 and § 5a describe, with these specifics and departures:

- **Storage.** The two tables, with `locked` defaulting to 1. SQLite only
  honours `ON DELETE CASCADE` with `PRAGMA foreign_keys` on, which ndisc never
  sets, so two `AFTER DELETE` triggers make the same guarantee on every
  connection: deleting a release or a collection removes membership rows and
  nothing else. Merging two releases files the survivor into the loser's
  collections first.
- **Names** are trimmed and unique (case-insensitive) among collections that
  are not retired; un-retiring is refused if the name has been reused.
  **Delete requires retired**, enforced in Rust.
- **The lock** is decided in one place (`publish_locks`): any membership in a
  locked collection, retired ones included. `publish_release` refuses with
  "publishing locked by …"; `publish_ids` skips and counts in a new
  `locked` field on its summary. Unpublish is untouched. The strip reports
  "n won't publish · publishing locked by …" from `list_publish_locks`.
- **Scope.** `collection_id` is threaded through `list_releases`, `get_stats`,
  `get_library_summary`, `get_library_breakdown`, `list_distinct_sources` and
  `export_markdown`. The aggregates use `scoped_sql`: a CTE named `releases`
  shadows the table, so the existing query text is unchanged.
- **Frontend.** Scope state lives in App (`lib/collections.tsx`) because the
  header's counts need it; the chip, menu and per-release chips are
  `components/CollectionScope.tsx`. It starts at All releases and is not
  remembered between launches; switching database resets it. Filing acts on
  the release list's exact visible ids, like bulk publish.
- **Departures from § 3's four call sites:**
  - `ReleaseDetail`'s merge picker stays **whole**. The commonest duplicate to
    merge is an Apple copy against a Bandcamp copy, in different collections.
  - In `CurrentView` only the **release picker** narrows; matching notes to
    releases stays whole, since a note is about its release wherever filed.
  - The **Labels view is not scoped yet.** It calls a library label no release
    uses an orphan, so narrowing its counts would show other collections'
    labels as orphans and invite deleting them. Needs its own pass.
- **Known gap.** The undo toast for a deleted release restores the row without
  its memberships.

### The lock line, seen at last (macOS, 2026-11-29)

Linux built the lock but could not watch it work: its test session had no
signing key, so the strip showed identity setup instead. This Mac has a key
and 1,322 locked releases, and the line is confirmed on screen:

> **all 1,322 won't publish · publishing locked by Apple Music**

It took a detour to get there, and the detour is the part worth keeping. The
line was **absent** on the first look, with the Apple Music (partial) source
filter on — 800 releases, every one of them in the locked collection. Nothing
in the query was at fault: the SQL returns its rows by hand, the command is
registered and present in the installed binary, and the ids reach the hook.
It was there again after a restart.

What that exposed is a flaw of a different kind. `usePublishLocks` turned any
failure into `{ count: 0 }`, and zero draws **exactly the same strip as an
unlocked library** — the one wrong thing a safety feature may say. One failed
call was enough, because the hook caches per id set and never retries.

**Fixed in 0.11.2**: a failed or unanswered lookup now reads
`lock check failed · …` in the strip and `· lock state unknown` on the
publish confirm. The lock itself never depended on any of this — it is
enforced in Rust at both publish paths, and the `locked` tile in the run
summary comes from the Rust summary — so what failed was the explanation,
never the refusal.

The likeliest cause of the one failure is contention during the filing of
1,322 rows: `open()` sets no `busy_timeout` and the database is not in WAL,
so a read that lands under a write lock fails instantly. Parked rather than
fixed, at the user's call — see `docs/backlog.md`, *A busy database fails
instantly*. If the new error line is ever seen, that is the fix.
