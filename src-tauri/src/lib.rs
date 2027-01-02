// Tauri commands for ndisc. SQLite-backed local discography.
// See https://tauri.app/develop/calling-rust/

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use std::time::Duration;

use keyring::Entry;
use lofty::config::{ParseOptions, ParsingMode, WriteOptions};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::flac::FlacFile;
use lofty::ogg::VorbisComments;
use lofty::probe::Probe;
// NB: `lofty::tag::Tag` is referenced fully-qualified below — importing it here
// would collide with `nostr_sdk::Tag` used by the publisher.
use lofty::tag::{ItemKey, TagExt};
use nostr_sdk::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use walkdir::WalkDir;

const KEYRING_SERVICE: &str = "ndisc";
const KEYRING_USER: &str = "nostr-nsec";
// Discogs personal access token (for the metadata enrichment pass). Stored in
// the same keychain service as the nsec, under its own user so the two never
// collide; it follows the dev/install service split via keyring_service().
const KEYRING_USER_DISCOGS: &str = "discogs-token";
const LEGACY_KEYRING_SERVICE: &str = "disco-vault";
const LEGACY_BUNDLE_ID: &str = "uk.fizx.discovault";
const KIND_RELEASE: u16 = 31237;
const KIND_LABELS: u16 = 31238;
// Feed note — its OWN kind, deliberately NOT 31238 (that is labels.v1). The
// commentary-points-at-a-release channel. See schema/feed.v1.json.
const KIND_FEED: u16 = 31239;
const KIND_REGISTRY: u16 = 30000; // NIP-51 contributor people set
const KIND_APPROVAL: u16 = 4550; // NIP-72 per-note sign-off
const LABELS_D_TAG: &str = "disco-vault:labels";
const LABELS_ALT: &str = "ndisc record-label image library";

const SCHEMA: &str = r#"
-- Release folders deliberately removed (duplicate resolution: the losing copy
-- was trashed). Import consults this so a rescan does NOT re-import the folder
-- as a fresh release — without it, every resolved duplicate comes back on the
-- next scan, because the row is gone but the folder is still on disk.
CREATE TABLE IF NOT EXISTS merged_paths (
    path        TEXT PRIMARY KEY,
    survivor_id INTEGER,
    trashed     INTEGER NOT NULL DEFAULT 0,
    merged_at   INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
CREATE TABLE IF NOT EXISTS releases (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    artist          TEXT    NOT NULL,
    title           TEXT    NOT NULL,
    year            INTEGER,
    medium          TEXT,           -- 'physical' | 'digital'
    format          TEXT,           -- LP, 12", CD, cassette, FLAC, MP3, ...
    label           TEXT,
    catalog_number  TEXT,
    country         TEXT,
    condition       TEXT,           -- M, NM, VG+, VG, G, F, P (physical only)
    notes           TEXT,
    source          TEXT,           -- discogs URL, Bandcamp, store, ...
    file_path       TEXT,           -- digital: path to file/folder
    cover_art_path  TEXT,
    discogs_id      INTEGER,
    bandcamp_id     TEXT,           -- Bandcamp order/receipt id (local-only, purchase provenance); repurposed from the dead musicbrainz_id column
    musicbrainz_release_id TEXT,    -- MusicBrainz release MBID (published as `i` musicbrainz:release:<mbid>)
    added_at        INTEGER NOT NULL DEFAULT (strftime('%s','now')),
    updated_at      INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

CREATE INDEX IF NOT EXISTS releases_artist_idx ON releases(artist);
CREATE INDEX IF NOT EXISTS releases_title_idx  ON releases(title);
CREATE INDEX IF NOT EXISTS releases_year_idx   ON releases(year);
CREATE INDEX IF NOT EXISTS releases_medium_idx ON releases(medium);

-- Feed-note drafts (the `current` view authoring side). The published wire
-- form is kind:31239 per schema/feed.v1.json; this table is the local,
-- editable source. The d-tag identifier is derived from `id` (glmps:<id>),
-- so the row id IS the stable replaceable-event identity. images/links/topics
-- are JSON arrays of strings. last_published_at NULL = draft or needs-republish
-- (an edit clears it, mirroring the release publish-state model).
CREATE TABLE IF NOT EXISTS feed_notes (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    title                TEXT,
    body                 TEXT,
    release_ref          TEXT,           -- the `a` coordinate, or NULL (standalone)
    images               TEXT NOT NULL DEFAULT '[]',  -- JSON array of URLs
    links                TEXT NOT NULL DEFAULT '[]',  -- JSON array of URLs
    topics               TEXT NOT NULL DEFAULT '[]',  -- JSON array of lowercased slugs
    published_at         INTEGER,        -- the published_at tag value (seconds)
    last_published_at    INTEGER,        -- publish-state; NULL = draft / stale
    last_published_event TEXT,           -- event id of the last publish
    publish_state        TEXT DEFAULT 'never',  -- never|published|stale|retracted
    created_at           INTEGER NOT NULL DEFAULT (strftime('%s','now')),
    updated_at           INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
-- One row each time a release's published cover URL is replaced by a Blossom
-- one (migrate_covers_to_blossom, upload_cover_to_blossom). It keeps the URL
-- the release carried before, so a move can be audited or undone by hand: the
-- old host's copy is never deleted.
CREATE TABLE IF NOT EXISTS cover_migrations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    release_id  INTEGER NOT NULL,
    old_url     TEXT    NOT NULL,
    new_url     TEXT    NOT NULL,
    sha256      TEXT    NOT NULL,
    bytes       INTEGER NOT NULL,
    migrated_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
-- Notes removed in bulk by the notes review (clear_release_notes), so a note
-- cleared by mistake can be read back and retyped.
CREATE TABLE IF NOT EXISTS cleared_notes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    release_id  INTEGER NOT NULL,
    notes       TEXT    NOT NULL,
    cleared_at  INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
-- Which mirror servers hold which cover, by hash. A mirror cannot be asked
-- reliably — a shared host answers "yes" for a blob some other key uploaded —
-- so what this key has sent is remembered here, and mirror_covers_to_blossom
-- sends only what is missing.
-- The same record for record-label images. Labels live in the UI's own store
-- (ndisc.labels), not in a table, so this is keyed by the label's name as it
-- was when its image moved (migrate_label_art_to_blossom).
CREATE TABLE IF NOT EXISTS label_image_migrations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    label       TEXT    NOT NULL,
    old_url     TEXT    NOT NULL,
    new_url     TEXT    NOT NULL,
    sha256      TEXT    NOT NULL,
    bytes       INTEGER NOT NULL,
    migrated_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
-- The same record for feed-note (kind:31239) images moved to Blossom
-- (migrate_feed_images_to_blossom), keyed by the note's local id.
CREATE TABLE IF NOT EXISTS feed_image_migrations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    note_id     INTEGER NOT NULL,
    old_url     TEXT    NOT NULL,
    new_url     TEXT    NOT NULL,
    sha256      TEXT    NOT NULL,
    bytes       INTEGER NOT NULL,
    migrated_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
CREATE TABLE IF NOT EXISTS cover_mirrors (
    sha256      TEXT    NOT NULL,
    server      TEXT    NOT NULL,
    mirrored_at INTEGER NOT NULL DEFAULT (strftime('%s','now')),
    PRIMARY KEY (sha256, server)
);
-- The label library: one row per label, in the order the app keeps them.
-- Until 0.8.0 this lived only in the webview's localStorage (`ndisc.labels`);
-- `load_labels` imports that once per database (`label_store`). Names are
-- not unique here because they were not unique there: the rows are what the
-- app had, unchanged. The labels.v1 manifest (kind:31238) is built from
-- these exactly as it was from localStorage.
CREATE TABLE IF NOT EXISTS labels (
    position    INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    image_url   TEXT    NOT NULL DEFAULT '',
    site_url    TEXT
);
-- One row once this database has taken its labels from localStorage (or
-- found none to take), so a later empty table is a real "no labels".
CREATE TABLE IF NOT EXISTS label_store (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    imported    INTEGER NOT NULL,
    at          INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
-- Which discography this is, for the copies of it that other devices hold
-- (`discography_mark`). One row, made once: a copied database keeps it, so the
-- copy is the same discography. `content` is a checksum of what catalogue.json
-- last said, and `changed_at` is when that last became different.
CREATE TABLE IF NOT EXISTS discography (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    uid         TEXT    NOT NULL,
    content     TEXT    NOT NULL DEFAULT '',
    changed_at  INTEGER NOT NULL DEFAULT 0
);
-- Collections: named sets of releases the user curates, opened as a scope
-- (docs/collections-design-2026-11-27.md § 3). A release may be in several,
-- or in none — unfiled is a real and permanently valid state, and no default
-- collection is ever created. `retired` hides a collection before it can be
-- deleted. `locked` blocks publishing of every member (§ 5a); it is ON by
-- default and enforced in Rust at publish_release / publish_ids, and it never
-- retracts anything already published. `color` is a `#rrggbb` the user chose,
-- or null; local only, handed to nplay's buttons in catalogue.json.
CREATE TABLE IF NOT EXISTS collections (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL,
    note       TEXT,
    retired    INTEGER NOT NULL DEFAULT 0,
    locked     INTEGER NOT NULL DEFAULT 1,
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (strftime('%s','now')),
    color      TEXT
);
CREATE TABLE IF NOT EXISTS release_collections (
    release_id    INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    PRIMARY KEY (release_id, collection_id)
);
CREATE INDEX IF NOT EXISTS release_collections_collection_idx
    ON release_collections(collection_id);
-- The cascades above only act when PRAGMA foreign_keys is on, which SQLite
-- leaves off per connection. These triggers make the same guarantee on every
-- connection: removing a release or a collection removes its membership rows,
-- and never anything else.
CREATE TRIGGER IF NOT EXISTS release_collections_on_release_delete
    AFTER DELETE ON releases
BEGIN
    DELETE FROM release_collections WHERE release_id = OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS release_collections_on_collection_delete
    AFTER DELETE ON collections
BEGIN
    DELETE FROM release_collections WHERE collection_id = OLD.id;
END;
"#;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    #[serde(default)]
    pub id: Option<i64>,
    pub artist: String,
    pub title: String,
    pub year: Option<i32>,
    pub medium: Option<String>,
    pub format: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub country: Option<String>,
    pub condition: Option<String>,
    pub notes: Option<String>,
    pub source: Option<String>,
    // Further links for the release, in order, after `source` (MAX_LINKS in
    // all). Local for now: only `source` is published. Empty unless `source`
    // is a real one (see LinkState).
    #[serde(default)]
    pub more_links: Vec<String>,
    pub file_path: Option<String>,
    pub cover_art_path: Option<String>,
    pub cover_art_url: Option<String>,
    pub discogs_id: Option<i64>,
    pub bandcamp_id: Option<String>,
    // MusicBrainz release MBID (lowercase UUID). Published as a second `i`
    // tag (`musicbrainz:release:<mbid>`, already allowed by release.v2).
    // Deliberately not named `musicbrainz_id`: that legacy column held
    // Bandcamp receipts and is auto-renamed to bandcamp_id on open.
    #[serde(default)]
    pub musicbrainz_release_id: Option<String>,
    pub release_type: Option<String>,
    pub category: Option<String>,
    // Acquisition source — the user-assigned category for where/how this
    // release was obtained (Bandcamp, a record store, …). Local-only, never
    // published. Null when uncategorised. The colour for a given name is a
    // frontend concern (localStorage["ndisc.sources"]).
    pub source_label: Option<String>,
    // Every source, in order, up to MAX_SOURCES (docs/multi-source-design-
    // 2026-12-09.md). `source_label` is always the first of these. Empty when
    // there is none.
    #[serde(default)]
    pub source_labels: Vec<String>,
    // Per-release pairing override. None = auto (follow the source / Discogs
    // inference in isPaired); Some(true) = force paired (exists physical AND
    // digital); Some(false) = force solo. Lets a dual-nature source like
    // Bandcamp be physical for one release and digital-only for another,
    // instead of a single source-wide flag. Local-only, never published.
    #[serde(default)]
    pub paired_override: Option<bool>,
    // Genre slots — primary / secondary / tertiary / quaternary / quinary;
    // ordered (slot 0 wins), each optional, each one of the 41 active slugs in
    // schema/release.v2.json (cap 5 since the 2026-11 round).
    // See genreInvariants there: distinct slugs, no parent+own-sub, dense
    // (no holes — a value at slot N requires every slot < N to be filled).
    // Enforced in set_release_genres.
    #[serde(default)]
    pub genre_primary: Option<String>,
    #[serde(default)]
    pub genre_secondary: Option<String>,
    #[serde(default)]
    pub genre_tertiary: Option<String>,
    #[serde(default)]
    pub genre_quaternary: Option<String>,
    #[serde(default)]
    pub genre_quinary: Option<String>,
    #[serde(default)]
    pub last_published_at: Option<i64>,
    #[serde(default)]
    pub last_published_naddr: Option<String>,
    // Four-state publish lifecycle: never | published | stale | retracted.
    // NULL is treated as "never" (older rows predate the column).
    #[serde(default)]
    pub publish_state: Option<String>,
    // Event id of the live kind:31237, so a deletion can name it with an `e`
    // tag (see the migration note — some relays honour nothing else).
    #[serde(default)]
    pub last_published_event_id: Option<String>,
    #[serde(default)]
    pub added_at: Option<i64>,
    #[serde(default)]
    pub updated_at: Option<i64>,
    // Number of audio files in the release folder (the "leaves" on this branch).
    // Local-only: derived from file_path on import / recount, NOT published to
    // Nostr (release.v2 is frozen). Null when unknown (e.g. physical releases
    // with no folder). Capped at 99.
    #[serde(default)]
    pub track_count: Option<i64>,
    // Expected total tracks for the release, read from the audio files'
    // TRACKTOTAL tag (falls back to the file count). Unlike track_count
    // (present files on this device) this is a property of the release, so it
    // IS published — `tracks` tag on kind:31237. present vs total = how many
    // tracks are missing locally.
    #[serde(default)]
    pub track_total: Option<i64>,
    // Number of physical discs (LP/CD/etc.) in the release. Populated by the
    // Discogs enrichment pass (sum of the format quantities) for physical
    // releases that carry a discogs_id; null for folder-imported digital and
    // un-enriched rows. NOT published to Nostr yet (release.v2 is frozen — a
    // `discs` tag would be an additive contract wave). Capped at 99.
    #[serde(default)]
    pub disc_total: Option<i64>,
    // Number of video files (audio-visual content) in the release folder,
    // extension-detected on recount (see VIDEO_EXTS). Local-derived per device,
    // but UNLIKE track_count its >0 truth IS published — the additive `video`
    // tag on kind:31237 (release.v2 additive amendment 2026-06) — so a release
    // that carries video is discoverable by A/V-aware consumers. Null when
    // unscanned; 0 when scanned and audio-only. Capped at 99.
    #[serde(default)]
    pub video_count: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub total: i64,
    pub physical: i64,
    pub digital: i64,
    pub unique_artists: i64,
    pub year_min: Option<i32>,
    pub year_max: Option<i32>,
}

fn app_data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

// Debug builds (`tauri dev`) use separate `*-dev` config + DB files so
// development never reads or writes the real release database, which sits in
// the same data directory. Release builds (`tauri build`) are unaffected.
fn default_db_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let name = if cfg!(debug_assertions) {
        "discography-dev.db"
    } else {
        "discography.db"
    };
    Ok(app_data_dir(app)?.join(name))
}

fn config_file_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let name = if cfg!(debug_assertions) {
        "config.dev.json"
    } else {
        "config.json"
    };
    Ok(app_data_dir(app)?.join(name))
}

fn db_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Ok(cfg) = config_file_path(app) {
        if let Ok(s) = std::fs::read_to_string(&cfg) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                if let Some(p) = v.get("dbPath").and_then(|x| x.as_str()) {
                    let p = PathBuf::from(p);
                    if !p.as_os_str().is_empty() {
                        return Ok(p);
                    }
                }
            }
        }
    }
    default_db_path(app)
}

/// Read the persisted config JSON as an object (empty map if absent/invalid).
fn read_config(app: &tauri::AppHandle) -> serde_json::Map<String, serde_json::Value> {
    if let Ok(cfg) = config_file_path(app) {
        if let Ok(s) = std::fs::read_to_string(&cfg) {
            if let Ok(serde_json::Value::Object(m)) = serde_json::from_str(&s) {
                return m;
            }
        }
    }
    serde_json::Map::new()
}

/// Merge `patch` into the persisted config, preserving all other keys. The old
/// `save_db_path` rewrote the file with only `dbPath`, silently dropping any
/// other settings; every writer now goes through here so keys like
/// `libraryRoot` / `lastScannedAt` survive a `dbPath` change and vice versa.
fn write_config_patch(
    app: &tauri::AppHandle,
    patch: &[(&str, serde_json::Value)],
) -> Result<(), String> {
    let cfg = config_file_path(app)?;
    let mut m = read_config(app);
    for (k, v) in patch {
        m.insert((*k).to_string(), v.clone());
    }
    std::fs::write(&cfg, serde_json::Value::Object(m).to_string())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn save_db_path(app: &tauri::AppHandle, path: &Path) -> Result<(), String> {
    write_config_patch(
        app,
        &[(
            "dbPath",
            serde_json::Value::String(path.to_string_lossy().into_owned()),
        )],
    )
}

/// Longest common *directory* prefix (component-wise, so we never split
/// mid-segment) across every non-empty `file_path`, or None when there are
/// none. A library entirely under `/data/music` derives `/data/music`.
fn derive_common_root(conn: &Connection) -> Result<Option<String>, String> {
    let mut stmt = conn
        .prepare("SELECT file_path FROM releases WHERE file_path IS NOT NULL AND file_path <> ''")
        .map_err(|e| e.to_string())?;
    let paths: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    let split = |p: &str| -> Vec<String> {
        Path::new(p)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let mut common = split(&paths[0]);
    for p in &paths[1..] {
        let comps = split(p);
        let mut i = 0;
        while i < common.len() && i < comps.len() && common[i] == comps[i] {
            i += 1;
        }
        common.truncate(i);
        if common.is_empty() {
            break;
        }
    }
    if common.is_empty() {
        return Ok(None);
    }
    let mut pb = PathBuf::new();
    for c in &common {
        pb.push(c);
    }
    Ok(Some(pb.to_string_lossy().into_owned()))
}

/// The library root to reconcile against: the persisted `libraryRoot` when set,
/// else the derived common path prefix of all local releases. Errors when
/// neither is available (no configured root and no local paths to derive from).
fn library_root(app: &tauri::AppHandle) -> Result<String, String> {
    let m = read_config(app);
    if let Some(r) = m.get("libraryRoot").and_then(|v| v.as_str()) {
        if !r.trim().is_empty() {
            return Ok(r.to_string());
        }
    }
    let conn = open(app)?;
    derive_common_root(&conn)?
        .ok_or_else(|| "no library root set and no local file paths to derive one from".into())
}

// ---------------------------------------------------------------------------
// Suite library roots (docs/library-roots-design-2026-12-08.md)
//
// `library_root()` above stays the PRIMARY root: the one folder assignment,
// `_labels` and the manifests' `libraryRoot` mean. Extra discovery roots come
// from the suite's shared `roots.json` (the terrain model, also read by
// nsmpl): every `type: "source"` root whose path isn't the primary's is
// scanned too. With no roots.json, or none of it usable, the list is just the
// primary, so a box without the file behaves exactly as before.
//
// A root may name a `collection`: releases discovered under it are filed into
// that collection in the same transaction that inserts them, so they are never
// for a moment unfiled. A new collection is locked, so this is what keeps a
// folder of mixes local. `category` sets the release's category on import.
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
struct SuiteRootEntry {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    collection: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    acquired: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct SuiteRootsManifest {
    #[serde(default)]
    roots: BTreeMap<String, SuiteRootEntry>,
}

/// One folder library discovery walks.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRoot {
    /// The roots.json name, or `music` for a primary that roots.json doesn't name.
    pub name: String,
    pub path: String,
    /// Collection new releases under this root are filed into.
    pub collection: Option<String>,
    /// Category new releases under this root get.
    pub category: Option<String>,
    /// Source name new releases under this root get ("Apple Music").
    pub acquired: Option<String>,
    /// The configured `libraryRoot` (see `library_root`).
    pub primary: bool,
}

/// Config counterpart of `suite_shared_dir`: where `roots.json` lives. Must
/// resolve exactly as nsmpl's `suite_config_dir` does.
fn suite_config_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let base =
            std::env::var("LOCALAPPDATA").map_err(|e| format!("LOCALAPPDATA: {e}"))?;
        Ok(PathBuf::from(base).join("ndisc-suite"))
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var("HOME").map_err(|e| format!("HOME: {e}"))?;
        Ok(PathBuf::from(home).join(".config/ndisc-suite"))
    }
}

/// Tolerant, like nsmpl's reader: a missing or malformed file is "no extra
/// roots", never an error.
fn load_suite_roots() -> SuiteRootsManifest {
    suite_config_dir()
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join("roots.json")).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The discovery roots, primary first. Pure, so it can be tested without disk.
/// A source path inside (or equal to) one already listed is skipped, since
/// walking the outer one finds it anyway and a release must not import twice.
fn discovery_roots_from(primary: Option<&str>, manifest: &SuiteRootsManifest) -> Vec<LibraryRoot> {
    let norm = |p: &str| PathBuf::from(p.trim().trim_end_matches(['/', '\\']));
    let mut out: Vec<LibraryRoot> = Vec::new();
    if let Some(p) = primary.map(str::trim).filter(|p| !p.is_empty()) {
        let pp = norm(p);
        // Take the roots.json entry that names this same folder, if any.
        let named = manifest.roots.iter().find(|(_, e)| {
            e.kind.as_deref() == Some("source") && e.paths.iter().any(|x| norm(x) == pp)
        });
        out.push(LibraryRoot {
            name: named.map(|(n, _)| n.clone()).unwrap_or_else(|| "music".into()),
            path: p.to_owned(),
            collection: named.and_then(|(_, e)| non_empty(&e.collection)),
            category: named.and_then(|(_, e)| non_empty(&e.category)),
            acquired: named.and_then(|(_, e)| non_empty(&e.acquired)),
            primary: true,
        });
    }
    for (name, e) in &manifest.roots {
        if e.kind.as_deref() != Some("source") {
            continue;
        }
        for raw in &e.paths {
            let path = raw.trim();
            if path.is_empty() {
                continue;
            }
            let pp = norm(path);
            if out.iter().any(|r| pp.starts_with(norm(&r.path))) {
                continue;
            }
            out.push(LibraryRoot {
                name: name.clone(),
                path: path.to_owned(),
                collection: non_empty(&e.collection),
                category: non_empty(&e.category),
                acquired: non_empty(&e.acquired),
                primary: false,
            });
        }
    }
    out
}

fn discovery_roots(app: &tauri::AppHandle) -> Vec<LibraryRoot> {
    let primary = library_root(app).ok();
    discovery_roots_from(primary.as_deref(), &load_suite_roots())
}

/// The root `path` lives under, by deepest match (component-wise, so
/// `/data/music_mixes` is never under `/data/music`).
fn root_for_path<'a>(roots: &'a [LibraryRoot], path: &str) -> Option<&'a LibraryRoot> {
    let p = Path::new(path);
    roots
        .iter()
        .filter(|r| p.starts_with(Path::new(r.path.trim())))
        .max_by_key(|r| Path::new(r.path.trim()).components().count())
}

/// Every discovery root that exists, canonicalised, for the trash guards.
fn canonical_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
    discovery_roots(app)
        .iter()
        .filter_map(|r| PathBuf::from(r.path.trim()).canonicalize().ok())
        .collect()
}

/// The open collection called `name`, case ignored.
fn open_collection_named(conn: &Connection, name: &str) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM collections
          WHERE retired = 0 AND LOWER(TRIM(name)) = LOWER(TRIM(?1))
          ORDER BY id LIMIT 1",
        params![name],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// The open collection called `name`, created if there is none. Created means
/// locked (see `collection_create`).
fn collection_for_filing(conn: &Connection, name: &str) -> Result<i64, String> {
    match open_collection_named(conn, name)? {
        Some(id) => Ok(id),
        None => Ok(collection_create(
            conn,
            name,
            Some("Filed automatically from a library root in roots.json."),
        )?
        .id),
    }
}

/// Apply a root's `collection` and `category` to a release that was just
/// imported under it.
fn apply_root_to_new_release(
    conn: &Connection,
    root: &LibraryRoot,
    release_id: i64,
    collection_ids: &mut HashMap<String, i64>,
) -> Result<(), String> {
    if let Some(cat) = &root.category {
        conn.execute(
            "UPDATE releases SET category = ?1 WHERE id = ?2",
            params![cat, release_id],
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(name) = &root.acquired {
        // Named as the Apple Music import names it: only part of the album
        // here means that source gave part of it.
        let partial: bool = conn
            .query_row(
                "SELECT COALESCE(track_count < track_total, 0) FROM releases WHERE id = ?1",
                params![release_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let name = if partial { format!("{name} (partial)") } else { name.clone() };
        write_sources(conn, release_id, &[name])?;
    }
    if let Some(name) = &root.collection {
        let id = match collection_ids.get(name) {
            Some(id) => *id,
            None => {
                let id = collection_for_filing(conn, name)?;
                collection_ids.insert(name.clone(), id);
                id
            }
        };
        conn.execute(
            "INSERT OR IGNORE INTO release_collections (release_id, collection_id) VALUES (?1, ?2)",
            params![release_id, id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A discovery root as the UI shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRootView {
    #[serde(flatten)]
    pub root: LibraryRoot,
    /// The folder is there now.
    pub exists: bool,
    /// The root's collection: Some(locked) when it exists, None when it
    /// doesn't yet (it is created, locked, on the first release found).
    pub collection_locked: Option<bool>,
}

/// Every discovery root, for the UI (rescan prompt, Library folder dialog,
/// startup check).
#[tauri::command]
fn get_library_roots(app: tauri::AppHandle) -> Vec<LibraryRootView> {
    let conn = open(&app).ok();
    discovery_roots(&app)
        .into_iter()
        .map(|root| {
            let exists = Path::new(root.path.trim()).is_dir();
            let collection_locked = match (&conn, &root.collection) {
                (Some(c), Some(name)) => c
                    .query_row(
                        "SELECT locked FROM collections
                          WHERE retired = 0 AND LOWER(TRIM(name)) = LOWER(TRIM(?1))
                          ORDER BY id LIMIT 1",
                        params![name],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .map(|l| l != 0),
                _ => None,
            };
            LibraryRootView { root, exists, collection_locked }
        })
        .collect()
}

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> Result<(), String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({})", table))
        .map_err(|e| e.to_string())?;
    let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let existing: String = row.get(1).map_err(|e| e.to_string())?;
        if existing == column {
            return Ok(());
        }
    }
    drop(rows);
    drop(stmt);
    conn.execute(
        &format!("ALTER TABLE {} ADD COLUMN {} {}", table, column, decl),
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// Which Discogs release each release was last enriched from. "Enrich missing"
// fetches only releases with no row here, or whose discogs_id has changed
// since. It used to pick releases with no disc count, but Discogs gives a
// digital (File) release no disc count, so those were fetched again on every
// run. Created on first open; at that point every linked release is recorded
// as enriched, because the library had just been through full enrich passes
// (2026-11). A release linked but never enriched before this table existed
// needs "re-enrich all" or its own Enrich button.
fn ensure_discogs_enrichments(conn: &Connection) -> Result<(), String> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                           WHERE type = 'table' AND name = 'discogs_enrichments')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists {
        return Ok(());
    }
    conn.execute_batch(
        "BEGIN;
         CREATE TABLE discogs_enrichments (
             release_id  INTEGER PRIMARY KEY,
             discogs_id  INTEGER NOT NULL,
             enriched_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
         );
         INSERT INTO discogs_enrichments (release_id, discogs_id)
             SELECT id, discogs_id FROM releases WHERE discogs_id IS NOT NULL;
         COMMIT;",
    )
    .map_err(|e| e.to_string())
}

// "Enrich missing": linked releases never enriched, or re-linked since.
const ENRICH_MISSING_SQL: &str = "SELECT r.id, r.discogs_id, r.artist, r.title
     FROM releases r
     LEFT JOIN discogs_enrichments e ON e.release_id = r.id
     WHERE r.discogs_id IS NOT NULL
       AND (e.discogs_id IS NULL OR e.discogs_id <> r.discogs_id)
     ORDER BY r.id";

fn open(app: &tauri::AppHandle) -> Result<Connection, String> {
    let path = db_path(app)?;
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    rename_legacy_musicbrainz_column(&conn)?;
    ensure_discogs_enrichments(&conn)?;
    ensure_column(&conn, "releases", "cover_art_url", "TEXT")?;
    ensure_column(&conn, "releases", "release_type", "TEXT")?;
    ensure_column(&conn, "releases", "category", "TEXT")?;
    // A label's hand-picked file in the label art folder (a file name, not a
    // path: the folder is set per machine, the database may travel).
    ensure_column(&conn, "labels", "art_file", "TEXT")?;
    // A label's parent label, by name (sublabels, docs/sublabels-design-2026-11-26.md).
    ensure_column(&conn, "labels", "parent", "TEXT")?;
    // A collection's colour.
    ensure_column(&conn, "collections", "color", "TEXT")?;
    // Legacy single-slot `genre` column — pre-v2 schema. Kept as a tombstone
    // because SQLite can't DROP COLUMN cleanly, and so the v1→v2 backfill
    // below can find data to copy. New code MUST NOT read or write it.
    ensure_column(&conn, "releases", "genre", "TEXT")?;
    ensure_column(&conn, "releases", "genre_primary", "TEXT")?;
    ensure_column(&conn, "releases", "genre_secondary", "TEXT")?;
    ensure_column(&conn, "releases", "genre_tertiary", "TEXT")?;
    // Slots 4 and 5 — the 2026-11 round raised the contract's cap 3 → 5.
    ensure_column(&conn, "releases", "genre_quaternary", "TEXT")?;
    ensure_column(&conn, "releases", "genre_quinary", "TEXT")?;
    // Leaf count — audio files per release folder. See Release.track_count.
    ensure_column(&conn, "releases", "track_count", "INTEGER")?;
    // Expected total tracks (from TRACKTOTAL tags). See Release.track_total.
    ensure_column(&conn, "releases", "track_total", "INTEGER")?;
    // Physical disc count, from Discogs enrichment. See Release.disc_total.
    ensure_column(&conn, "releases", "disc_total", "INTEGER")?;
    // Video-file count (audio-visual presence). See Release.video_count.
    ensure_column(&conn, "releases", "video_count", "INTEGER")?;
    ensure_column(&conn, "releases", "last_published_at", "INTEGER")?;
    ensure_column(&conn, "releases", "last_published_naddr", "TEXT")?;
    ensure_column(&conn, "releases", "publish_state", "TEXT")?;
    // Event id of the last kind:31237 we published for this release. Needed so
    // an unpublish can carry an `e` tag alongside the `a` coordinate: relays
    // running nostr-rs-relay (relay.nfunc.xyz) only honour NIP-09 deletion by
    // event id and silently ignore `a`-tag deletion of addressable events.
    // NULL for rows published before this column existed — "Reconcile relays"
    // recovers those ids from the relays themselves.
    ensure_column(&conn, "releases", "last_published_event_id", "TEXT")?;
    // Acquisition source — a user-curated, extensible category for where/how a
    // release was obtained (Bandcamp, a record store, a marketplace…). Local-
    // only, never published; distinct from `source` (the release URL) and
    // `bandcamp_id` (a purchase receipt). The vocabulary is the distinct set of
    // values in use (see list_distinct_sources), mirroring how `label` works;
    // per-name colours live in localStorage on the frontend. See Release.source_label.
    ensure_column(&conn, "releases", "source_label", "TEXT")?;
    // Every source of a release, as a JSON array of names in order (at most
    // MAX_SOURCES); `source_label` mirrors the first. See
    // docs/multi-source-design-2026-12-09.md.
    ensure_column(&conn, "releases", "source_labels", "TEXT")?;
    ensure_source_list_sync(&conn)?;
    // The links after `source`, as a JSON array of addresses in order.
    ensure_column(&conn, "releases", "more_links", "TEXT")?;
    // Per-release pairing override (NULL auto / 0 solo / 1 paired) — see
    // Release.paired_override. Lets Bandcamp-style dual-nature sources be marked
    // physical per release instead of via one source-wide flag.
    ensure_column(&conn, "releases", "paired_override", "INTEGER")?;
    ensure_column(&conn, "releases", "musicbrainz_release_id", "TEXT")?;
    // Seed the category for rows we already recognise as Bandcamp (a purchase
    // receipt or a Bandcamp source URL) so their grouping ring reads blue
    // without any manual tagging. Idempotent — only fills rows still unset, so
    // a later manual re-categorisation is never clobbered.
    // CPU's own shop is its own source (CPU Records), checked first so a CPU
    // link with a Bandcamp receipt isn't filed under Bandcamp.
    conn.execute(
        "UPDATE releases SET source_label = 'CPU Records'
           WHERE (source_label IS NULL OR source_label = '')
             AND source LIKE '%shop.cpurecords.net%'",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE releases SET source_label = 'Bandcamp'
           WHERE (source_label IS NULL OR source_label = '')
             AND (source LIKE '%bandcamp.com%'
                  OR (bandcamp_id IS NOT NULL AND bandcamp_id <> ''))",
        [],
    )
    .map_err(|e| e.to_string())?;
    // Backfill the four-state column for rows that predate it: anything with a
    // live publish marker is 'published'; the rest stay NULL (read as 'never').
    // Idempotent — only touches rows still NULL. We can't recover 'stale' or
    // 'retracted' history retroactively, so those begin from the next action.
    conn.execute(
        "UPDATE releases SET publish_state = 'published'
          WHERE publish_state IS NULL AND last_published_at IS NOT NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    backfill_type_category(&conn)?;
    backfill_source(&conn)?;
    backfill_genre_v2(&conn)?;
    backfill_genre_slug_renames(&conn)?;
    backfill_genre_restructure_2026_06(&conn)?;
    backfill_genre_renames_2026_06b(&conn)?;
    Ok(conn)
}

/// One-shot rename of the legacy `musicbrainz_id` column to `bandcamp_id`.
/// The MusicBrainz slot was never populated by any code path, so it is
/// repurposed to hold a Bandcamp order/receipt id (purchase provenance). The
/// migration itself is all-platform; only the catalog that fills the column is
/// Windows-side today. Local-only: never emitted to Nostr (the frozen v2 `i`
/// tag has no bandcamp namespace; the
/// Bandcamp link travels via `source`). Idempotent — once renamed, or on a fresh
/// DB already created with `bandcamp_id`, the column check makes it a no-op.
/// SQLite `RENAME COLUMN` preserves existing row data.
fn rename_legacy_musicbrainz_column(conn: &Connection) -> Result<(), String> {
    let has = |name: &str| -> Result<bool, String> {
        conn.prepare("SELECT 1 FROM pragma_table_info('releases') WHERE name = ?1")
            .map_err(|e| e.to_string())?
            .exists([name])
            .map_err(|e| e.to_string())
    };
    if has("musicbrainz_id")? && !has("bandcamp_id")? {
        conn.execute(
            "ALTER TABLE releases RENAME COLUMN musicbrainz_id TO bandcamp_id",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

mod blossom;
mod apple_import;
mod mixes;
mod source_links;

#[cfg(test)]
mod master_key;

#[cfg(test)]
mod release_folders {
    use super::*;

    #[test]
    fn folder_names_are_safe_everywhere() {
        assert_eq!(safe_folder_name("Vulcan Princess / Arcturus"), "Vulcan Princess _ Arcturus");
        assert_eq!(safe_folder_name("ex:el"), "ex_el");
        assert_eq!(safe_folder_name("You Should Get Out More..."), "You Should Get Out More");
        assert_eq!(safe_folder_name("  A   B  "), "A B");
        assert_eq!(safe_folder_name("Anybody Home ?"), "Anybody Home _");
        assert_eq!(safe_folder_name("a<b>c\"d|e*f\\g"), "a_b_c_d_e_f_g");
        assert_eq!(safe_folder_name("..."), "_");
        assert_eq!(safe_folder_name("Funkstörung"), "Funkstörung");
    }
}

#[cfg(test)]
mod artwork_names {
    use super::*;

    #[test]
    fn extracted_art_is_the_cover_only_in_an_empty_folder() {
        assert_eq!(extracted_cover_name(&[], "jpg"), "cover.jpg");
        assert_eq!(extracted_cover_name(&["cover.png".into()], "jpg"), "cover-extracted.jpg");
        assert_eq!(extracted_cover_name(&["back.jpg".into()], "png"), "cover-extracted.png");
    }

    #[test]
    fn tidy_names() {
        assert_eq!(tidy_cover_name("folder.jpg").as_deref(), Some("cover.jpg"));
        assert_eq!(tidy_cover_name("Cover.JPG").as_deref(), Some("cover.jpg"));
        assert_eq!(tidy_cover_name("cover.jpeg").as_deref(), Some("cover.jpg"));
        assert_eq!(tidy_cover_name("cover-extracted.png").as_deref(), Some("cover.png"));
        assert_eq!(tidy_cover_name("shop-name-release.webp").as_deref(), Some("cover.webp"));
        assert_eq!(tidy_cover_name("cover.jpg"), None);
        assert_eq!(tidy_cover_name("cover.png"), None);
        assert_eq!(tidy_cover_name("noext"), None);
    }

    #[test]
    fn alternate_art_is_recognised_and_shop_names_are_not() {
        for s in ["back", "Back", "tray", "cd-label", "disc_2", "back cover", "inlay 1"] {
            assert!(is_alternate_art_name(s), "{s}");
        }
        for s in ["folder", "cover-extracted", "artist-release-name", "R-46375-1247107150", "Front"] {
            assert!(!is_alternate_art_name(s), "{s}");
        }
        // The cover score still vetoes them.
        assert_eq!(cover_name_score("back", "Album"), 0);
        assert_eq!(cover_name_score("cover", "Album"), 100);
    }
}

#[cfg(test)]
mod notes_review {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        for (col, ty) in [
            ("last_published_at", "INTEGER"),
            ("last_published_naddr", "TEXT"),
            ("publish_state", "TEXT"),
        ] {
            ensure_column(&conn, "releases", col, ty).unwrap();
        }
        let add = |title: &str, notes: Option<&str>, state: Option<&str>| {
            conn.execute(
                "INSERT INTO releases (artist, title, notes, publish_state, last_published_at)
                 VALUES ('a', ?1, ?2, ?3, 1)",
                params![title, notes, state],
            )
            .unwrap();
        };
        add("one", Some("Visit https://shop.example"), Some("published"));
        add("two", Some("Visit https://shop.example"), Some("published"));
        add("three", Some("Visit https://shop.example"), None);
        add("four", Some("my own note"), Some("published"));
        add("five", None, Some("published"));
        add("six", Some("   "), Some("published"));
        conn
    }

    #[test]
    fn notes_are_grouped_by_text_most_widespread_first() {
        let groups = note_groups(&db()).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].note, "Visit https://shop.example");
        assert_eq!((groups[0].count, groups[0].published), (3, 2));
        assert_eq!(groups[0].examples.len(), 3);
        assert_eq!((groups[1].count, groups[1].published), (1, 1));
    }

    #[test]
    fn clearing_removes_only_the_chosen_text_and_marks_stale() {
        let mut conn = db();
        let cleared =
            clear_notes(&mut conn, &["Visit https://shop.example".to_string()]).unwrap();
        assert_eq!(cleared, 3);

        let left: Vec<(String, Option<String>, Option<String>)> = conn
            .prepare("SELECT title, notes, publish_state FROM releases ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        // The two published ones went stale; the never-published one did not
        // become anything it was not.
        assert_eq!(left[0], ("one".into(), None, Some("stale".into())));
        assert_eq!(left[1], ("two".into(), None, Some("stale".into())));
        assert_eq!(left[2], ("three".into(), None, None));
        // A different note, and its release's publish state, are untouched.
        assert_eq!(
            left[3],
            ("four".into(), Some("my own note".into()), Some("published".into()))
        );

        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM cleared_notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 3);
        assert_eq!(note_groups(&conn).unwrap().len(), 1);
    }
}

#[cfg(test)]
mod distinct_label_list {
    use super::*;

    /// The label panel decides "in use or orphan" from this list, so it must
    /// hold every label however many there are.
    #[test]
    fn every_label_is_listed_past_five_hundred() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        // The genre slots postdate SCHEMA; `open` adds them the same way.
        for col in [
            "genre_primary",
            "genre_secondary",
            "genre_tertiary",
            "genre_quaternary",
            "genre_quinary",
        ] {
            ensure_column(&conn, "releases", col, "TEXT").unwrap();
        }
        for i in 0..620 {
            conn.execute(
                "INSERT INTO releases (artist, title, label) VALUES ('a', ?1, ?2)",
                params![format!("t{i}"), format!("Label {i:04}")],
            )
            .unwrap();
        }
        // One label with two releases sorts first; the rest tie on one each.
        conn.execute(
            "INSERT INTO releases (artist, title, label) VALUES ('a', 'extra', 'Label 0619')",
            [],
        )
        .unwrap();

        let labels = distinct_labels(&conn).unwrap();
        assert_eq!(labels.len(), 620);
        assert_eq!(labels[0].name, "Label 0619");
        assert_eq!(labels[0].count, 2);
        assert!(labels.iter().any(|l| l.name == "Label 0618"));
    }
}

#[cfg(test)]
mod cover_migration {
    use super::*;

    #[test]
    fn origin_is_scheme_and_host_only() {
        assert_eq!(
            url_origin(" https://i.example.com/abc.jpg?x=1 ").as_deref(),
            Some("https://i.example.com")
        );
        assert_eq!(
            url_origin("http://127.0.0.1:3000/abc").as_deref(),
            Some("http://127.0.0.1:3000")
        );
        assert_eq!(url_origin("not a url"), None);
        assert_eq!(url_origin("data:image/png;base64,AAAA"), None);
    }

    #[test]
    fn hash_is_read_from_a_primary_url_only() {
        let s = "https://b.example";
        let h = "bc804a45701773bc3ea2551b8168ff6d50348909dc814f5b9bc0f2c76a456392";
        assert_eq!(blob_hash_in_url(&format!("{s}/{h}.jpg"), s).as_deref(), Some(h));
        assert_eq!(blob_hash_in_url(&format!("{s}/{h}"), s).as_deref(), Some(h));
        assert_eq!(
            blob_hash_in_url(&format!("{s}/{}.PNG?x=1", h.to_uppercase()), s).as_deref(),
            Some(h)
        );
        assert_eq!(blob_hash_in_url(&format!("https://other.example/{h}.jpg"), s), None);
        assert_eq!(blob_hash_in_url(&format!("{s}/eVUUkHRvlNovRy7HQU4GpL.jpg"), s), None);
        assert_eq!(blob_hash_in_url(&format!("{s}/sub/{h}.jpg"), s), None);
    }

    #[test]
    fn schema_has_the_migration_record() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO cover_migrations (release_id, old_url, new_url, sha256, bytes)
             VALUES (1, 'https://old.example/a.jpg', 'https://new.example/h.jpg', 'h', 10)",
            [],
        )
        .unwrap();
        let (old, at): (String, i64) = conn
            .query_row(
                "SELECT old_url, migrated_at FROM cover_migrations WHERE release_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(old, "https://old.example/a.jpg");
        assert!(at > 0);

        conn.execute(
            "INSERT INTO label_image_migrations (label, old_url, new_url, sha256, bytes)
             VALUES ('Tamla', 'https://old.example/t.jpg', 'https://new.example/h.jpg', 'h', 10)",
            [],
        )
        .unwrap();
        let label: String = conn
            .query_row("SELECT label FROM label_image_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(label, "Tamla");
    }

    /// Against a real image host. Ignored by default.
    ///
    /// NDISC_PLACEHOLDER_TEST_ORIGIN=https://… [NDISC_PLACEHOLDER_TEST_REAL=<url of a real image there>] \
    ///   cargo test cover_migration::live_placeholders -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_placeholders() {
        let origin = std::env::var("NDISC_PLACEHOLDER_TEST_ORIGIN").expect("NDISC_PLACEHOLDER_TEST_ORIGIN");
        tauri::async_runtime::block_on(async {
            let http = cover_http_client().unwrap();
            let started = std::time::Instant::now();
            let learned = learn_placeholders(&http, &origin).await;
            println!("{origin}: {} placeholder image(s) in {:?}", learned.len(), started.elapsed());

            // A second batch of made-up ids should hit nothing new.
            let again = learn_placeholders(&http, &origin).await;
            let missed = again.difference(&learned).count();
            println!("second pass: {} image(s), {missed} not seen the first time", again.len());

            if let Ok(real) = std::env::var("NDISC_PLACEHOLDER_TEST_REAL") {
                let body = fetch_bytes(&http, &real).await.unwrap();
                assert!(blossom::sniff_image(&body).is_some());
                assert!(!learned.contains(&blossom::sha256_hex(&body)), "a real image was taken for a placeholder");
            }
        });
    }
}

mod bandcamp_id_migration {
    use rusqlite::Connection;

    fn has(c: &Connection, name: &str) -> bool {
        c.prepare("SELECT 1 FROM pragma_table_info('releases') WHERE name = ?1")
            .unwrap()
            .exists([name])
            .unwrap()
    }

    /// Existing Linux/macOS user DB: legacy `musicbrainz_id` column with data
    /// is renamed to `bandcamp_id`, row data preserved, and re-running is safe.
    #[test]
    fn renames_legacy_column_and_preserves_data() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE releases (id INTEGER PRIMARY KEY, artist TEXT, musicbrainz_id TEXT);",
        )
        .unwrap();
        c.execute(
            "INSERT INTO releases (artist, musicbrainz_id) VALUES ('Aphex', 'keep-me')",
            [],
        )
        .unwrap();
        super::rename_legacy_musicbrainz_column(&c).unwrap();
        assert!(has(&c, "bandcamp_id") && !has(&c, "musicbrainz_id"));
        let v: String = c
            .query_row("SELECT bandcamp_id FROM releases WHERE artist = 'Aphex'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "keep-me");
        super::rename_legacy_musicbrainz_column(&c).unwrap(); // idempotent
    }

    /// Already-migrated DB (the live 120-row Windows catalog): `bandcamp_id`
    /// present, no `musicbrainz_id` — the migration must be a clean no-op so
    /// the shipped v0.1.4-beta.2 DB stays openable.
    #[test]
    fn noop_on_already_migrated_db() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE releases (id INTEGER PRIMARY KEY, bandcamp_id TEXT);")
            .unwrap();
        c.execute("INSERT INTO releases (bandcamp_id) VALUES ('order-7891')", [])
            .unwrap();
        super::rename_legacy_musicbrainz_column(&c).unwrap();
        let v: String = c
            .query_row("SELECT bandcamp_id FROM releases", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "order-7891");
    }
}

/// 2026-06b genre round: 1:1 renames poetry → spoken, spiritual → conscious
/// (both retired to `deprecated`, remapped here). Published rows carrying the
/// old slug have their publish-state cleared so the new slug re-emits (the
/// on-relay kind:31237 keeps the old slug until republished; v2 readers treat
/// the retired slug as a valid legacy read). Idempotent — once remapped no row
/// matches, so repeat launches are no-ops and won't re-clear publish state.
fn backfill_genre_renames_2026_06b(conn: &Connection) -> Result<(), String> {
    // Clear publish-state on affected published rows BEFORE the rename (after it
    // they no longer match the old slug).
    conn.execute(
        "UPDATE releases
            SET last_published_at = NULL, last_published_naddr = NULL,
                publish_state = CASE WHEN publish_state = 'published'
                                     THEN 'stale' ELSE publish_state END
          WHERE last_published_at IS NOT NULL
            AND ( genre_primary   IN ('poetry','spiritual')
               OR genre_secondary IN ('poetry','spiritual')
               OR genre_tertiary  IN ('poetry','spiritual') )",
        [],
    )
    .map_err(|e| e.to_string())?;

    for col in &["genre_primary", "genre_secondary", "genre_tertiary", "genre"] {
        conn.execute(
            &format!("UPDATE releases SET {c} = 'spoken' WHERE {c} = 'poetry'", c = col),
            [],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            &format!("UPDATE releases SET {c} = 'conscious' WHERE {c} = 'spiritual'", c = col),
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// One-shot renames of genre slugs that were superseded between v2 minor
/// versions. Idempotent — each UPDATE matches only rows still on the old
/// slug, so once migrated, repeated app starts are no-ops. Affected rows
/// will need re-publishing to update the corresponding kind:31237 events
/// on relays (the published wire data carries the old slug verbatim until
/// then; v2 readers should treat unknown slugs as absent per the strict-
/// but-recoverable validation policy).
fn backfill_genre_slug_renames(conn: &Connection) -> Result<(), String> {
    // v2.1.1 (2026-06-10): dub-techno → dub. The compound was redundant
    // under v2.1's pure-peer model — meaning composes by stacking, so
    // `dub` + `techno` can be tagged independently when applicable.
    //
    // NOTE: the v2.1.2 `classical → classical-folk` rename was REMOVED in the
    // 2026-06 restructure. classical-folk is now a retired compound pair and
    // `classical` is an atomic slug in its own right — keeping the rename
    // would feed backfill_genre_restructure_2026_06 and re-split plain
    // `classical` into classical + folk on every launch. See that function.
    for col in &["genre_primary", "genre_secondary", "genre_tertiary", "genre"] {
        conn.execute(
            &format!(
                "UPDATE releases SET {} = 'dub' WHERE {} = 'dub-techno'",
                col, col
            ),
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 2026-06 genre restructure migration. The four compound slash-pairs were
/// retired and split/collapsed into atomic slugs:
///   classical-folk → classical + folk      drone-noise   → noise
///   dnb-jungle     → dnb + jungle           footwork-trap → footwork
/// Any local row still carrying a pair in a genre slot is remapped to the
/// atomic slug(s), preserving slot order, dropping duplicates, and capping at
/// the 3 dense slots (a split that would overflow keeps the leading atomic and
/// drops the overflow). Affected rows are marked unpublished
/// (last_published_at / _naddr cleared) so their now-stale kind:31237 events
/// can be re-emitted in one pass via Publish Library → unpublished — the new
/// events replace the addressable (kind:31237, same d-tag) events on relays.
/// The legacy single-slot `genre` tombstone (never emitted) is renamed 1:1 to
/// the pair's leading atomic. Idempotent: once migrated, no row matches a
/// pair, so repeat runs are no-ops and won't re-clear publish state.
/// Pure slot remap for the 2026-06 restructure: expand each retired compound
/// pair to its atomic slug(s), de-dupe preserving slot order, and return a
/// dense ≤3-slot array. Factored out of the DB migration so it can be unit
/// tested without a database.
fn remap_restructured_genre_slots(slots: [Option<String>; 3]) -> [Option<String>; 3] {
    fn expand(slug: &str) -> &'static [&'static str] {
        match slug {
            "classical-folk" => &["classical", "folk"],
            "dnb-jungle" => &["dnb", "jungle"],
            "drone-noise" => &["noise"],
            "footwork-trap" => &["footwork"],
            _ => &[],
        }
    }
    let mut out: Vec<String> = Vec::new();
    for slot in slots.iter() {
        let v = match slot {
            Some(v) if !v.is_empty() => v.as_str(),
            _ => continue,
        };
        let expanded = expand(v);
        if expanded.is_empty() {
            if !out.iter().any(|x| x == v) {
                out.push(v.to_string());
            }
        } else {
            for atomic in expanded {
                if !out.iter().any(|x| x == *atomic) {
                    out.push((*atomic).to_string());
                }
            }
        }
    }
    out.truncate(3);
    [out.first().cloned(), out.get(1).cloned(), out.get(2).cloned()]
}

fn backfill_genre_restructure_2026_06(conn: &Connection) -> Result<(), String> {
    // Snapshot the affected rows (immutable borrow released before updating).
    let affected: Vec<(i64, Option<String>, Option<String>, Option<String>)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, genre_primary, genre_secondary, genre_tertiary
                 FROM releases
                 WHERE genre_primary   IN ('classical-folk','dnb-jungle','drone-noise','footwork-trap')
                    OR genre_secondary IN ('classical-folk','dnb-jungle','drone-noise','footwork-trap')
                    OR genre_tertiary  IN ('classical-folk','dnb-jungle','drone-noise','footwork-trap')",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        out
    };

    for (id, p, s, t) in affected {
        let [new_p, new_s, new_t] = remap_restructured_genre_slots([p, s, t]);
        conn.execute(
            "UPDATE releases
             SET genre_primary = ?1,
                 genre_secondary = ?2,
                 genre_tertiary = ?3,
                 last_published_at = NULL,
                 last_published_naddr = NULL,
                 publish_state = CASE WHEN publish_state = 'published'
                                      THEN 'stale' ELSE publish_state END
             WHERE id = ?4",
            params![new_p, new_s, new_t, id],
        )
        .map_err(|e| e.to_string())?;
    }

    // Legacy single-slot `genre` tombstone — not emitted; rename 1:1 to the
    // pair's leading atomic so it stops surfacing a retired slug.
    for (pair, atomic) in [
        ("classical-folk", "classical"),
        ("dnb-jungle", "dnb"),
        ("drone-noise", "noise"),
        ("footwork-trap", "footwork"),
    ] {
        conn.execute(
            "UPDATE releases SET genre = ?1 WHERE genre = ?2",
            params![atomic, pair],
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// One-shot backfill of the v1 single-slot `genre` column into v2's
/// `genre_primary`. Idempotent — only copies when `genre_primary` is
/// still NULL, so once migrated, repeated app starts are no-ops.
fn backfill_genre_v2(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "UPDATE releases
         SET genre_primary = genre
         WHERE genre IS NOT NULL
           AND genre <> ''
           AND genre_primary IS NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Converts the legacy provenance-keyword `source` values
/// (`'discogs'`, `'import'`) into the new URL-only semantics:
///   - `source='discogs'` rows → synthesize the Discogs release URL from
///     `discogs_id` when present, otherwise clear to NULL.
///   - `source='import'` rows (or anything that isn't an http(s) URL) → NULL.
/// Idempotent: after the first run the WHERE clauses match nothing.
fn backfill_source(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "UPDATE releases
         SET source = 'https://www.discogs.com/release/' || discogs_id
         WHERE source = 'discogs' AND discogs_id IS NOT NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE releases
         SET source = NULL
         WHERE source IS NOT NULL
           AND source NOT LIKE 'http://%'
           AND source NOT LIKE 'https://%'",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// One-shot backfill for rows imported before `release_type` and `category`
/// existed. Idempotent — only touches rows where the destination column is
/// NULL. After the first run leaves nothing NULL, subsequent calls are no-ops.
fn backfill_type_category(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "UPDATE releases SET release_type = 'music' WHERE release_type IS NULL",
        [],
    )
    .map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT id, format FROM releases
             WHERE category IS NULL AND format IS NOT NULL AND format <> ''",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);

    for (id, format) in rows {
        if let Some(cat) = category_from_discogs_format(&format) {
            conn.execute(
                "UPDATE releases SET category = ?1 WHERE id = ?2",
                rusqlite::params![cat, id],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

// --- Startup check / first-run setup (0.7.0) --------------------------------
//
// Everything the startup screen needs to decide between the Startup check and
// Setup, read WITHOUT creating anything. `init_db` (and every command that
// calls `open`) creates the database file when it is missing, so this has to
// answer first: the frontend calls it before any of those run.

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub db_path: String,
    pub db_exists: bool,
    /// Release count, read-only. None when the file is missing or unreadable
    /// (no `releases` table yet counts as 0).
    pub releases: Option<i64>,
    /// Label count, once the database holds its labels (see
    /// `count_labels_read_only`).
    pub labels: Option<i64>,
    pub db_error: Option<String>,
    /// The configured or derived library root; derived only when the database
    /// exists, since deriving opens it.
    pub library_root: Option<String>,
    pub library_root_exists: bool,
    /// The app version the startup check last passed on (config.json). A
    /// different value means this is the first launch after an upgrade.
    pub last_seen_version: Option<String>,
}

fn count_releases_read_only(path: &std::path::Path) -> Result<i64, String> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'releases')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !has_table {
        return Ok(0);
    }
    conn.query_row("SELECT COUNT(*) FROM releases", [], |r| r.get(0))
        .map_err(|e| e.to_string())
}

/// Label count, read-only, for the startup check. None until this database
/// has taken its labels in (`label_store`): on the first launch after the
/// move to the database the check runs before the import, and "0 labels"
/// would be a claim about a moment, not about the catalogue.
fn count_labels_read_only(path: &std::path::Path) -> Option<i64> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let imported: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'label_store')",
            [],
            |r| r.get(0),
        )
        .ok()?;
    if !imported {
        return None;
    }
    let marked: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM label_store WHERE id = 1)", [], |r| r.get(0))
        .ok()?;
    if !marked {
        return None;
    }
    conn.query_row("SELECT COUNT(*) FROM labels", [], |r| r.get(0)).ok()
}

#[tauri::command]
fn startup_status(app: tauri::AppHandle) -> Result<StartupStatus, String> {
    let path = db_path(&app)?;
    let db_exists = path.is_file();
    let (releases, db_error) = if db_exists {
        match count_releases_read_only(&path) {
            Ok(n) => (Some(n), None),
            Err(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };
    let config = read_config(&app);
    let configured_root = config
        .get("libraryRoot")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_owned);
    let library_root = match configured_root {
        Some(r) => Some(r),
        None if db_exists && db_error.is_none() => library_root(&app).ok(),
        None => None,
    };
    let library_root_exists = library_root
        .as_deref()
        .map(|r| std::path::Path::new(r).is_dir())
        .unwrap_or(false);
    let last_seen_version = config
        .get("lastSeenVersion")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let labels = if db_exists && db_error.is_none() { count_labels_read_only(&path) } else { None };
    Ok(StartupStatus {
        db_path: path.to_string_lossy().into_owned(),
        db_exists,
        releases,
        labels,
        db_error,
        library_root,
        library_root_exists,
        last_seen_version,
    })
}

#[tauri::command]
fn set_last_seen_version(app: tauri::AppHandle, version: String) -> Result<(), String> {
    write_config_patch(&app, &[("lastSeenVersion", serde_json::Value::String(version))])
}

#[tauri::command]
fn init_db(app: tauri::AppHandle) -> Result<String, String> {
    let path = db_path(&app)?;
    let conn = open(&app)?;
    // Refresh the shared catalogue at launch, so a new version's fields reach
    // the other apps without waiting for the next edit or publish. Best-effort.
    // Never from a debug build: the folder is shared with the installed app.
    if !cfg!(debug_assertions) {
        let _ = refresh_catalogue_at_launch(&app, &conn);
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Does nothing for an empty catalogue, so opening a new database doesn't wipe
/// what the other apps know.
fn refresh_catalogue_at_launch(app: &tauri::AppHandle, conn: &Connection) -> Result<(), String> {
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM releases", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let dir = suite_shared_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let library_root = get_library_root(app.clone()).ok().flatten();
    write_catalogue_manifest(conn, &dir, library_root, &discovery_roots(app))?;
    Ok(())
}

#[tauri::command]
fn set_db_path(app: tauri::AppHandle, path: String) -> Result<String, String> {
    let p = PathBuf::from(&path);
    if p.as_os_str().is_empty() {
        return Err("empty path".into());
    }
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    // Open (creates file if missing) and apply schema. CREATE TABLE IF NOT
    // EXISTS makes this safe for both new and existing DBs.
    let conn = Connection::open(&p).map_err(|e| e.to_string())?;
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    save_db_path(&app, &p)?;
    Ok(p.to_string_lossy().into_owned())
}

// Restore a release using its prior id. Used by the in-app undo toast so a
// recently-deleted row comes back with the same id (so previously-published
// Nostr d-tags still address it).
#[tauri::command]
fn restore_release(app: tauri::AppHandle, release: Release) -> Result<i64, String> {
    let id = release
        .id
        .ok_or_else(|| "release.id is required for restore".to_string())?;
    let conn = open(&app)?;
    conn.execute(
        "INSERT INTO releases
         (id, artist, title, year, medium, format, label, catalog_number, country,
          condition, notes, source, file_path, cover_art_path, cover_art_url,
          discogs_id, bandcamp_id, release_type, category,
          genre_primary, genre_secondary, genre_tertiary,
          genre_quaternary, genre_quinary,
          last_published_at, last_published_naddr, added_at, updated_at,
          track_count, track_total, source_label, paired_override)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                 ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28,
                 ?29, ?30, ?31, ?32)",
        params![
            id,
            release.artist,
            release.title,
            release.year,
            release.medium,
            release.format,
            release.label,
            release.catalog_number,
            release.country,
            release.condition,
            release.notes,
            release.source,
            release.file_path,
            release.cover_art_path,
            release.cover_art_url,
            release.discogs_id,
            release.bandcamp_id,
            release.release_type,
            release.category,
            release.genre_primary,
            release.genre_secondary,
            release.genre_tertiary,
            release.genre_quaternary,
            release.genre_quinary,
            release.last_published_at,
            release.last_published_naddr,
            release.added_at,
            release.updated_at,
            release.track_count,
            release.track_total,
            release.source_label,
            release.paired_override,
        ],
    )
    .map_err(|e| e.to_string())?;
    // The insert trigger gave it its first source; put back the rest.
    if release.source_labels.len() > 1 {
        write_sources(&conn, id, &release.source_labels)?;
    }
    if !release.more_links.is_empty() {
        write_more_links(&conn, id, &release.more_links)?;
    }
    Ok(id)
}

#[tauri::command]
fn add_release(app: tauri::AppHandle, release: Release) -> Result<i64, String> {
    // Same ordering rule as set_release_genres, so a release added with genres
    // starts out in house order.
    let g = house_genre_order(vec![
        release.genre_primary.clone(),
        release.genre_secondary.clone(),
        release.genre_tertiary.clone(),
        release.genre_quaternary.clone(),
        release.genre_quinary.clone(),
    ]);
    let conn = open(&app)?;
    conn.execute(
        "INSERT INTO releases
         (artist, title, year, medium, format, label, catalog_number, country,
          condition, notes, source, file_path, cover_art_path, cover_art_url,
          discogs_id, bandcamp_id, release_type, category,
          genre_primary, genre_secondary, genre_tertiary,
          genre_quaternary, genre_quinary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                 ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
        params![
            release.artist,
            release.title,
            release.year,
            release.medium,
            release.format,
            release.label,
            release.catalog_number,
            release.country,
            release.condition,
            release.notes,
            release.source,
            release.file_path,
            release.cover_art_path,
            release.cover_art_url,
            release.discogs_id,
            release.bandcamp_id,
            release.release_type,
            release.category,
            g[0],
            g[1],
            g[2],
            g[3],
            g[4],
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn.last_insert_rowid())
}

#[tauri::command]
fn set_cover_art_url(
    app: tauri::AppHandle,
    release_id: i64,
    url: Option<String>,
) -> Result<(), String> {
    let normalized = url.and_then(|s| {
        let t = s.trim().to_owned();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    });
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET cover_art_url = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    // cover_art_url is the published `image` tag — editing it makes any prior
    // kind:31237 event stale.
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

/// Clear a release's published-state markers so it re-enters the "unpublished"
/// bucket and gets re-emitted by Publish Library → unpublished (the new
/// replaceable event overwrites the old one by d-tag). Called by every setter
/// that mutates data carried in the kind:31237 event, so an edited-but-
/// published release reads as stale. No-op for never-published rows (markers
/// already NULL). Setters touching ONLY local-only data (file_path,
/// cover_art_path, track_count) deliberately do NOT call this.
fn mark_unpublished(conn: &Connection, release_id: i64) -> Result<(), String> {
    // Editing content that's on-relay makes the live event stale. Only a
    // 'published' row transitions to 'stale'; never/retracted are unaffected.
    conn.execute(
        "UPDATE releases
         SET last_published_at = NULL, last_published_naddr = NULL,
             publish_state = CASE WHEN publish_state = 'published'
                                  THEN 'stale' ELSE publish_state END
         WHERE id = ?1",
        params![release_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn normalize_field(v: Option<String>) -> Option<String> {
    v.and_then(|s| {
        let t = s.trim().to_owned();
        if t.is_empty() { None } else { Some(t) }
    })
}

#[tauri::command]
fn set_release_type(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET release_type = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

#[tauri::command]
fn set_release_category(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET category = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

#[tauri::command]
fn set_release_country(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET country = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

// Notes are free-form and may be multi-line; normalize_field only trims the
// ends, so interior newlines survive. Notes ARE published — they are the kind:31237
// event content (see release_event) — so editing them marks the release stale.
#[tauri::command]
fn set_release_notes(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET notes = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

/// One distinct note and the releases that carry it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteGroup {
    pub note: String,
    /// Releases with exactly this note.
    pub count: usize,
    /// Of those, how many are live on relays — where the note is public.
    pub published: usize,
    /// A few "artist — title" to recognise it by.
    pub examples: Vec<String>,
}

/// Every distinct note in the catalogue, most widespread first.
///
/// Notes are published, and many arrived from file tags rather than from the
/// owner. Grouping them by text is what makes reviewing them possible: sixty
/// releases sharing one store's "Visit https://…" line are one decision, not
/// sixty.
#[tauri::command]
fn list_release_notes(app: tauri::AppHandle) -> Result<Vec<NoteGroup>, String> {
    let conn = open(&app)?;
    note_groups(&conn)
}

fn note_groups(conn: &Connection) -> Result<Vec<NoteGroup>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT notes, artist, title, publish_state FROM releases
              WHERE notes IS NOT NULL AND TRIM(notes) <> ''
              ORDER BY artist COLLATE NOCASE, title COLLATE NOCASE",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut groups: Vec<NoteGroup> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (note, artist, title, state) in rows.filter_map(|r| r.ok()) {
        let at = *index.entry(note.clone()).or_insert_with(|| {
            groups.push(NoteGroup {
                note,
                count: 0,
                published: 0,
                examples: Vec::new(),
            });
            groups.len() - 1
        });
        let group = &mut groups[at];
        group.count += 1;
        if matches!(state.as_deref(), Some("published") | Some("stale")) {
            group.published += 1;
        }
        if group.examples.len() < 3 {
            group.examples.push(format!("{artist} — {title}"));
        }
    }
    groups.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.note.to_lowercase().cmp(&b.note.to_lowercase()))
    });
    Ok(groups)
}

/// Clear the notes of every release whose note is exactly one of `notes`.
///
/// Each cleared note is kept in `cleared_notes`, and each release is marked
/// stale — its note was published content, so the event on the relays still
/// carries it until the release is published again. Returns how many releases
/// changed.
#[tauri::command]
fn clear_release_notes(app: tauri::AppHandle, notes: Vec<String>) -> Result<usize, String> {
    let mut conn = open(&app)?;
    clear_notes(&mut conn, &notes)
}

fn clear_notes(conn: &mut Connection, notes: &[String]) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut cleared = 0usize;
    for note in notes {
        let ids: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT id FROM releases WHERE notes = ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![note], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            rows.filter_map(|r| r.ok()).collect()
        };
        for id in ids {
            tx.execute(
                "INSERT INTO cleared_notes (release_id, notes) VALUES (?1, ?2)",
                params![id, note],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE releases
                 SET notes = NULL, updated_at = strftime('%s','now')
                 WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
            mark_unpublished(&tx, id)?;
            cleared += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(cleared)
}

#[tauri::command]
fn set_release_condition(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET condition = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

// Genre slug groups — mirror schema/release.v2.json `genreSlugs` and
// src/lib/genre.ts. Held here as the canonical EMITTABLE-slug list for publish
// validation; release.v2.json is the wire spec (a test below checks the two
// agree). The grouping is semantic / palette ONLY — all 74 active slugs are
// pure peers and may be freely combined (see genreInvariants). Retired slugs
// (the four compound pairs, poetry, spiritual) are deliberately ABSENT: never
// emitted on new events. They stay valid for legacy *reads* in consumers, but
// the emitter must never write them — backfill_genre_slug_renames migrates any
// local rows still carrying them to the atomic slugs.
const GENRE_ELECTRONIC_DANCE: &[&str] = &[
    "ambient", "bass", "bleep", "breaks", "dnb", "downtempo", "electro", "electronic",
    "footwork", "garage", "glitch", "grime", "house", "jungle", "techno", "trance",
    "trap", "trip-hop",
];
const GENRE_OTHER: &[&str] = &[
    "alternative", "blues", "bossa-nova", "celtic", "choral", "classical", "country",
    "dancehall", "disco", "drone", "easy-listening", "experimental", "folk", "funk",
    "gospel", "gothic", "grunge", "hip-hop", "industrial", "jazz", "krautrock", "latin",
    "library", "metal", "noise", "pop", "punk", "reggae", "rnb", "rock", "ska", "soul",
    "soundtrack", "spoken", "swing",
];
const GENRE_COMBINING: &[&str] = &[
    "abstract", "acid", "acoustic", "afro", "boom-bap", "conscious", "contemporary",
    "dub", "hardcore", "indian", "instrumental", "italo", "lo-fi", "minimal", "post",
    "proto", "psychedelic", "roots", "synth", "turntablism", "world",
];

/// Genre slots per release — release.v2 `genreInvariants.slotCap` (3 → 5 in
/// the 2026-11 round).
const GENRE_SLOT_CAP: usize = 5;

fn is_valid_genre_slug(s: &str) -> bool {
    GENRE_ELECTRONIC_DANCE.iter().any(|&g| g == s)
        || GENRE_OTHER.iter().any(|&g| g == s)
        || GENRE_COMBINING.iter().any(|&g| g == s)
}

/// Enforces the v2 invariants from schema/release.v2.json `genreInvariants`:
/// each non-null slot is one of the 74 active slugs; all non-null slots are
/// distinct; dense ordering (no holes — slot N+1 set requires slot N set).
/// No parent+sub gate — `electronic` + `techno` is valid.
fn validate_genre_slots(slots: &[Option<String>]) -> Result<(), String> {
    if slots.len() > GENRE_SLOT_CAP {
        return Err(format!(
            "at most {} genre slots (got {})",
            GENRE_SLOT_CAP,
            slots.len()
        ));
    }
    // Each non-null slot must be a known slug.
    for (i, s) in slots.iter().enumerate() {
        if let Some(v) = s {
            if !is_valid_genre_slug(v) {
                return Err(format!("slot {}: unknown genre slug '{}'", i, v));
            }
        }
    }

    // Density.
    let mut seen_empty = false;
    for (i, s) in slots.iter().enumerate() {
        match s {
            None => seen_empty = true,
            Some(_) if seen_empty => {
                return Err(format!(
                    "slot {}: slots must be dense (cannot skip an earlier slot)",
                    i
                ));
            }
            Some(_) => {}
        }
    }

    // Distinct.
    let mut present: Vec<&str> = Vec::new();
    for s in slots.iter().flatten() {
        if present.contains(&s.as_str()) {
            return Err(format!("duplicate genre slug '{}'", s));
        }
        present.push(s.as_str());
    }

    Ok(())
}

/// The house ordering rule, in three bands: `electronic` first, then the
/// genres, then the combining forms (dub, acid, post, minimal…), each band
/// keeping the order it was given. So `dub, reggae` is stored `reggae, dub`
/// and `acid, house, electronic` as `electronic, house, acid`: the primary
/// slot always names a genre when there is one, and the modifiers follow.
/// Takes dense slots and returns dense slots of the same length; nothing is
/// added or dropped, so it can't overflow the cap. This is ndisc's convention
/// as the emitter — release.v2 itself allows any order.
fn house_genre_order(slots: Vec<Option<String>>) -> Vec<Option<String>> {
    let len = slots.len();
    let present: Vec<String> = slots.into_iter().flatten().collect();
    let band = |g: &str| {
        if g == "electronic" {
            0
        } else if GENRE_COMBINING.contains(&g) {
            2
        } else {
            1
        }
    };
    let mut ordered = present;
    ordered.sort_by_key(|g| band(g)); // stable: order within a band is kept
    let mut out: Vec<Option<String>> = ordered.into_iter().map(Some).collect();
    out.resize(len.max(out.len()), None);
    out
}

/// Ordered genre slots, primary first. Up to GENRE_SLOT_CAP; missing trailing
/// entries are empty slots. Saved in house order (see house_genre_order).
#[tauri::command]
fn set_release_genres(
    app: tauri::AppHandle,
    release_id: i64,
    genres: Vec<Option<String>>,
) -> Result<(), String> {
    let slots: Vec<Option<String>> = genres.into_iter().map(normalize_field).collect();
    validate_genre_slots(&slots)?;
    let mut slots = house_genre_order(slots);
    slots.resize(GENRE_SLOT_CAP, None);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET genre_primary = ?1,
             genre_secondary = ?2,
             genre_tertiary = ?3,
             genre_quaternary = ?4,
             genre_quinary = ?5,
             updated_at = strftime('%s','now')
         WHERE id = ?6",
        params![slots[0], slots[1], slots[2], slots[3], slots[4], release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

#[tauri::command]
fn set_release_label(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET label = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

#[tauri::command]
fn set_release_catalog_number(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    let normalized = normalize_field(value);
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET catalog_number = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

// Set (or clear, on empty/None) a release's acquisition source, replacing the
// whole list with this one. Since 2026-12 sources are published (one
// `acquired` tag each, see `acquired_tags`), so a published release goes stale.
#[tauri::command]
fn set_release_source(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<String>,
) -> Result<(), String> {
    // Replaces the whole list with this one source (or none): the meaning it
    // has always had, from the days of one source per release.
    let names: Vec<String> = normalize_field(value).into_iter().collect();
    let conn = open(&app)?;
    write_sources(&conn, release_id, &names)?;
    // Sources are published (the `acquired` tags), so a published release is
    // now stale.
    mark_unpublished(&conn, release_id)
}

/// Every source of a release, in order (the first is the primary). Published as
/// `acquired` tags, so a published release goes stale.
#[tauri::command]
fn set_release_sources(
    app: tauri::AppHandle,
    release_id: i64,
    names: Vec<String>,
) -> Result<Vec<String>, String> {
    let conn = open(&app)?;
    let clean = clean_sources(&names)?;
    write_sources(&conn, release_id, &clean)?;
    mark_unpublished(&conn, release_id)?;
    Ok(clean)
}

/// Add one source to each release that has room. Returns how many got it;
/// the rest already had it, or already had MAX_SOURCES.
#[tauri::command]
fn add_release_source(
    app: tauri::AppHandle,
    release_ids: Vec<i64>,
    name: String,
) -> Result<AddSourceSummary, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("empty source".into());
    }
    let mut conn = open(&app)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut out = AddSourceSummary { added: 0, already: 0, full: 0 };
    for id in release_ids {
        let mut list = read_sources(&tx, id)?;
        if list.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            out.already += 1;
        } else if list.len() >= MAX_SOURCES {
            out.full += 1;
        } else {
            list.push(name.clone());
            write_sources(&tx, id, &list)?;
            mark_unpublished(&tx, id)?;
            out.added += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddSourceSummary {
    pub added: usize,
    pub already: usize,
    pub full: usize,
}

/// The cap on sources per release: still fits a cover chip as dots.
const MAX_SOURCES: usize = 5;

/// Trimmed, empty ones dropped, duplicates (case ignored) dropped keeping the
/// first. More than MAX_SOURCES is refused rather than cut, so nothing is lost
/// without being asked.
fn clean_sources(names: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim();
        if n.is_empty() || out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            continue;
        }
        out.push(n.to_string());
    }
    if out.len() > MAX_SOURCES {
        return Err(format!("at most {MAX_SOURCES} sources per release"));
    }
    Ok(out)
}

/// `first`, then each of `second` not already there (case ignored), capped at
/// MAX_SOURCES.
fn merge_sources(first: &[String], second: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in first.iter().chain(second.iter()) {
        let n = n.trim();
        if n.is_empty() || out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            continue;
        }
        if out.len() == MAX_SOURCES {
            break;
        }
        out.push(n.to_string());
    }
    out
}

/// The release's sources, in order.
fn read_sources(conn: &Connection, release_id: i64) -> Result<Vec<String>, String> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT source_labels FROM releases WHERE id = ?1",
            params![release_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    Ok(parse_sources(raw.as_deref()))
}

fn parse_sources(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|r| serde_json::from_str::<Vec<String>>(r).ok())
        .unwrap_or_default()
}

/// The one write path: the list, and the first of it as `source_label`, in
/// one statement, so the sync triggers see them agree and stay out of it.
fn write_sources(conn: &Connection, release_id: i64, names: &[String]) -> Result<(), String> {
    let json = serde_json::to_string(names).map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE releases
            SET source_labels = ?1, source_label = ?2,
                updated_at = strftime('%s','now')
          WHERE id = ?3",
        params![json, names.first(), release_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Keep `source_labels` in step with code that writes only `source_label`
/// (the seed backfills, imports, merge and restore from before there were
/// several): writing `source_label` alone means "this is the source", so the
/// list becomes just that one. A write through `write_sources` sets both to
/// agree, and the triggers' WHEN leaves it alone. Rows from before the column
/// get their list from their label, once.
fn ensure_source_list_sync(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "UPDATE releases
            SET source_labels = CASE
                  WHEN TRIM(COALESCE(source_label, '')) = '' THEN '[]'
                  ELSE json_array(source_label) END
          WHERE source_labels IS NULL;
         CREATE TRIGGER IF NOT EXISTS releases_source_list_on_insert
           AFTER INSERT ON releases
           WHEN NEW.source_labels IS NULL
         BEGIN
           UPDATE releases SET source_labels = CASE
               WHEN TRIM(COALESCE(NEW.source_label, '')) = '' THEN '[]'
               ELSE json_array(NEW.source_label) END
            WHERE id = NEW.id;
         END;
         CREATE TRIGGER IF NOT EXISTS releases_source_list_on_label
           AFTER UPDATE OF source_label ON releases
           WHEN NEW.source_label IS NOT json_extract(COALESCE(NEW.source_labels, '[]'), '$[0]')
         BEGIN
           UPDATE releases SET source_labels = CASE
               WHEN TRIM(COALESCE(NEW.source_label, '')) = '' THEN '[]'
               ELSE json_array(NEW.source_label) END
            WHERE id = NEW.id;
         END;",
    )
    .map_err(|e| e.to_string())
}

// Set (or clear, on None) a release's pairing override. Local-only, exactly like
// set_release_source — a pairing tweak is provenance, not wire data, and must
// not make a published release stale. None → auto (inference); Some(true) →
// forced paired; Some(false) → forced solo.
#[tauri::command]
fn set_release_paired(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<bool>,
) -> Result<(), String> {
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET paired_override = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![value, release_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// Manually set (or clear, on None/<=0) a release's physical disc count. Discogs
// enrichment also fills disc_total (and stays canonical — a later enrich on a
// Discogs-linked release will overwrite this), but this lets non-Discogs
// releases get a disc count, and acts as an override otherwise. Capped at 99
// to mirror track_total's sanity clamp. Publishes via the additive `discs` tag.
#[tauri::command]
fn set_release_disc_total(
    app: tauri::AppHandle,
    release_id: i64,
    value: Option<i64>,
) -> Result<(), String> {
    let normalized = match value {
        Some(n) if n > 0 => Some(n.min(99)),
        _ => None,
    };
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET disc_total = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![normalized, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&conn, release_id)?;
    Ok(())
}

// Parse a Discogs release id from free text — a bare integer, or a
// discogs.com release URL (…/release/123456[-slug]). Empty input clears the id.
fn parse_discogs_input(raw: &str) -> Result<Option<i64>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    // A Discogs shop link carries the shop's own numbering, not a release id.
    if t.to_ascii_lowercase().contains("newreleases.discogs.com") {
        return Err(format!("not a valid Discogs release id or URL: {t}"));
    }
    // From a URL, take the run of digits right after "/release/"; otherwise
    // treat the whole string as the id.
    let candidate = if let Some(rest) = t.split("/release/").nth(1) {
        rest.trim_start_matches(['/'])
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
    } else {
        t.to_string()
    };
    match candidate.parse::<i64>() {
        Ok(id) if id > 0 => Ok(Some(id)),
        _ => Err(format!("not a valid Discogs release id or URL: {t}")),
    }
}

// Set (or clear, on empty) a release's discogs_id from free text. Keeps the
// `source` URL coherent: a valid id canonicalises source to the Discogs release
// URL unless source already points elsewhere (e.g. a Bandcamp link the user
// set); clearing the id also clears a source that was a Discogs URL.
#[tauri::command]
fn set_release_discogs_id(
    app: tauri::AppHandle,
    release_id: i64,
    value: String,
) -> Result<Option<i64>, String> {
    let parsed = parse_discogs_input(&value)?;
    let conn = open(&app)?;
    let current_source: Option<String> = conn
        .query_row(
            "SELECT source FROM releases WHERE id = ?1",
            params![release_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let source_is_discogs = current_source
        .as_deref()
        .map(is_discogs_release_url)
        .unwrap_or(false);
    let source_is_empty = current_source
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true);

    let new_source: Option<String> = match parsed {
        // Canonicalise source only when it's empty or already a Discogs URL —
        // never clobber a user-set non-Discogs source.
        Some(id) if source_is_empty || source_is_discogs => {
            Some(format!("https://www.discogs.com/release/{id}"))
        }
        Some(_) => current_source,
        // Cleared: drop a now-orphaned Discogs source, keep anything else.
        None if source_is_discogs => None,
        None => current_source,
    };

    conn.execute(
        "UPDATE releases
         SET discogs_id = ?1, source = ?2, updated_at = strftime('%s','now')
         WHERE id = ?3",
        params![parsed, new_source, release_id],
    )
    .map_err(|e| e.to_string())?;
    // discogs_id (`i` tag) and source are both published — mark stale.
    mark_unpublished(&conn, release_id)?;
    // The source may have gone, or now only repeat the id: a further link
    // takes its place.
    let cur = read_link_state(&conn, release_id)?;
    write_link_state(&conn, release_id, &cur, &cur.clone().settled())?;
    Ok(parsed)
}

// --- Release link box -------------------------------------------------------
// One input in the release pane takes any of three kinds of link and routes it
// to the right field, so the pane needs no extra boxes:
//   Discogs release      → discogs_id               (`i` discogs:release:<id>)
//   MusicBrainz release  → musicbrainz_release_id   (`i` musicbrainz:release:<mbid>)
//   Release page         → source                   (`source`)
//     (Bandcamp album/track, Apple Music album, Spotify album, or a page on
//     any other https site that passes source_links)
//   Discogs master or MusicBrainz release group
//                        → source
// A release can have several links, up to MAX_LINKS: the first is `source`, the
// rest `more_links`. Adding one never replaces another.
// A master is never an id: master and release ids are separate sets of
// numbers, so one saved as `discogs_id` would name some other release.
// Anything else is rejected with a message saying what was expected, and
// nothing is written.

#[derive(Debug, PartialEq)]
enum LinkInput {
    Clear,
    Discogs(i64),
    MusicBrainz(String),
    // A page for the release (a store, a label's site), already cleaned to its
    // canonical form. Becomes the source.
    Store(String),
    // A Discogs master or MusicBrainz release group: it points at the release
    // without saying which version. Also a link, never an id.
    Reference(String),
}

// Kept short: the message sits inline beside the box in the release pane.
const LINK_EXPECTED: &str = "Not a supported release URL!";

// A MusicBrainz id: a UUID, 8-4-4-4-12 hex digits.
fn is_mbid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

fn leading_digits(s: &str) -> Option<i64> {
    let d: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    d.parse::<i64>().ok().filter(|&n| n > 0)
}

fn parse_link_input(raw: &str) -> Result<LinkInput, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(LinkInput::Clear);
    }
    // Bare ids and the wire forms.
    if t.chars().all(|c| c.is_ascii_digit()) {
        return leading_digits(t)
            .map(LinkInput::Discogs)
            .ok_or_else(|| LINK_EXPECTED.to_string());
    }
    let lower = t.to_ascii_lowercase();
    if is_mbid(&lower) {
        return Ok(LinkInput::MusicBrainz(lower));
    }
    if let Some(rest) = lower.strip_prefix("discogs:release:") {
        if let Some(id) = leading_digits(rest).filter(|_| rest.chars().all(|c| c.is_ascii_digit())) {
            return Ok(LinkInput::Discogs(id));
        }
    }
    if let Some(rest) = lower.strip_prefix("musicbrainz:release:") {
        if is_mbid(rest) {
            return Ok(LinkInput::MusicBrainz(rest.to_string()));
        }
    }
    // Spotify's app URI; the id is case-sensitive, so read it from `t`.
    if lower.starts_with("spotify:") {
        let id = t.splitn(3, ':').nth(2).filter(|_| lower.starts_with("spotify:album:"));
        return id
            .filter(|id| is_spotify_id(id))
            .map(|id| LinkInput::Store(format!("https://open.spotify.com/album/{id}")))
            .ok_or_else(|| "Not a Spotify album URL!".to_string());
    }

    // URLs: split into host + path segments, dropping scheme, query, fragment.
    let no_scheme = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t);
    let no_scheme = no_scheme.split(['?', '#']).next().unwrap_or("");
    let (host, path) = no_scheme.split_once('/').unwrap_or((no_scheme, ""));
    let host = host.to_ascii_lowercase();
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));

    // The Discogs shop sells new releases directly; its product numbers are
    // NOT Discogs release ids, so a shop link is a store link (the source).
    if host == "newreleases.discogs.com" {
        if let (Some(kind), Some(id)) = (segs.first(), segs.get(1).and_then(|s| leading_digits(s))) {
            if kind.eq_ignore_ascii_case("release") {
                return Ok(LinkInput::Store(format!("https://newreleases.discogs.com/release/{id}")));
            }
        }
        return Err("Not a Discogs shop release URL!".into());
    }
    if host == "discogs.com" || host == "www.discogs.com" {
        // Discogs URLs may carry a language prefix (/fr/release/…).
        if let Some(i) = segs.iter().position(|s| s.eq_ignore_ascii_case("release")) {
            if let Some(id) = segs.get(i + 1).and_then(|s| leading_digits(s)) {
                return Ok(LinkInput::Discogs(id));
            }
        }
        if let Some(i) = segs.iter().position(|s| s.eq_ignore_ascii_case("master")) {
            if let Some(id) = segs.get(i + 1).and_then(|s| leading_digits(s)) {
                return Ok(LinkInput::Reference(format!("https://www.discogs.com/master/{id}")));
            }
        }
        return Err("Not a Discogs release or master URL!".into());
    }
    if on("musicbrainz.org") {
        match segs.first().map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("release") => {
                if let Some(m) = segs.get(1).map(|s| s.to_ascii_lowercase()).filter(|m| is_mbid(m)) {
                    return Ok(LinkInput::MusicBrainz(m));
                }
            }
            Some("release-group") => {
                if let Some(m) = segs.get(1).map(|s| s.to_ascii_lowercase()).filter(|m| is_mbid(m)) {
                    return Ok(LinkInput::Reference(format!(
                        "https://musicbrainz.org/release-group/{m}"
                    )));
                }
            }
            _ => {}
        }
        return Err("Not a MB release or release group URL!".into());
    }
    if host.ends_with(".bandcamp.com") {
        if let (Some(kind), Some(slug)) = (segs.first(), segs.get(1)) {
            let kind = kind.to_ascii_lowercase();
            if kind == "album" || kind == "track" {
                return Ok(LinkInput::Store(format!("https://{host}/{kind}/{slug}")));
            }
        }
        return Err("Not a Bandcamp album/track URL!".into());
    }
    // Apple Music: …/<country>/album/<name>/<id>. Saved without the country so
    // every reader lands in their own store (Apple redirects). The old iTunes
    // form ends in id<digits>. Apple Music Classical shares the same album
    // numbers, so its links are saved in the regular (universal) form too.
    if host == "music.apple.com" || host == "itunes.apple.com" || host == "classical.music.apple.com" {
        if let Some(i) = segs.iter().position(|s| s.eq_ignore_ascii_case("album")) {
            if let Some(last) = segs.get(i + 1..).and_then(|r| r.last()) {
                let digits = last.strip_prefix("id").unwrap_or(last);
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    return Ok(LinkInput::Store(format!("https://music.apple.com/album/{digits}")));
                }
            }
        }
        return Err("Not an Apple Music album URL!".into());
    }
    // Spotify: open.spotify.com/[intl-xx/]album/<22-char id>; the ?si= share
    // code goes with the query. Short share links hide the real address.
    if host == "open.spotify.com" {
        let rest: &[&str] = match segs.first() {
            Some(s) if s.to_ascii_lowercase().starts_with("intl-") => &segs[1..],
            _ => &segs[..],
        };
        if let [kind, id, ..] = rest {
            if kind.eq_ignore_ascii_case("album") && is_spotify_id(id) {
                return Ok(LinkInput::Store(format!("https://open.spotify.com/album/{id}")));
            }
        }
        return Err("Not a Spotify album URL!".into());
    }
    if host == "spotify.link" || host == "spoti.fi" {
        return Err("Use the full Spotify album URL!".into());
    }
    // The rest of a site with its own rules above (a Bandcamp download page, an
    // Apple account page) isn't a release page, so it can't come in as one.
    if ["bandcamp.com", "discogs.com", "apple.com", "spotify.com"].iter().any(|d| on(d)) {
        return Err(LINK_EXPECTED.to_string());
    }
    source_links::clean_page_url(t).map(LinkInput::Store)
}

// A Spotify id: 22 base-62 characters.
fn is_spotify_id(s: &str) -> bool {
    s.len() == 22 && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn discogs_release_url(id: i64) -> String {
    format!("https://www.discogs.com/release/{id}")
}

fn musicbrainz_release_url(mbid: &str) -> String {
    format!("https://musicbrainz.org/release/{mbid}")
}

// A Discogs *database* release page (www.discogs.com/release/…). Deliberately
// host-exact: the Discogs shop (newreleases.discogs.com/release/<n>) uses its
// own numbering, so a shop link must never read as a catalogue link.
fn is_discogs_release_url(s: &str) -> bool {
    let rest = s
        .trim()
        .strip_prefix("https://")
        .or_else(|| s.trim().strip_prefix("http://"))
        .unwrap_or(s.trim());
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    (host == "www.discogs.com" || host == "discogs.com")
        && path.split('/').any(|seg| seg.eq_ignore_ascii_case("release"))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkState {
    discogs_id: Option<i64>,
    musicbrainz_release_id: Option<String>,
    source: Option<String>,
    // The links after `source`. Always empty when `source` isn't a real one.
    more_links: Vec<String>,
}

// Links per release, `source` included.
const MAX_LINKS: usize = 5;

impl LinkState {
    // True when the source only repeats this release's own id, as ndisc fills
    // it in. That isn't a real source, so a real one may replace it. A link to
    // any other Discogs or MusicBrainz release is real: it's a reference.
    fn source_repeats_id(&self) -> bool {
        let Some(src) = self.source.as_deref().filter(|s| s.starts_with("http")) else {
            return false;
        };
        match parse_link_input(src) {
            Ok(LinkInput::Discogs(id)) => self.discogs_id == Some(id),
            Ok(LinkInput::MusicBrainz(m)) => {
                self.musicbrainz_release_id.as_deref() == Some(m.as_str())
            }
            _ => false,
        }
    }

    fn has_real_source(&self) -> bool {
        self.source.as_deref().is_some_and(|s| !s.trim().is_empty()) && !self.source_repeats_id()
    }

    // The link ndisc fills in when there's no real source: the release's own
    // id, Discogs first.
    fn link_from_ids(&self) -> Option<String> {
        self.discogs_id
            .map(discogs_release_url)
            .or_else(|| self.musicbrainz_release_id.as_deref().map(musicbrainz_release_url))
    }

    // Every real link, in order.
    fn links(&self) -> Vec<String> {
        let first = self.source.iter().filter(|_| self.has_real_source());
        first.chain(&self.more_links).cloned().collect()
    }

    // The same ids with these links. With none, the source is the release's
    // own id as a link.
    fn with_links(&self, links: Vec<String>) -> LinkState {
        let mut next = LinkState { source: None, more_links: Vec::new(), ..self.clone() };
        let mut links = links.into_iter();
        next.source = links.next().or_else(|| next.link_from_ids());
        next.more_links = links.collect();
        next
    }

    // Keeps the rule that further links only follow a real source.
    fn settled(self) -> LinkState {
        if self.more_links.is_empty() || self.has_real_source() {
            return self;
        }
        self.with_links(self.more_links.clone())
    }
}

// Pure routing: the current state + one parsed input → the new state.
// A page or a reference joins the end of the links, unless it's already one of
// them; past MAX_LINKS it's refused, so nothing is lost silently. With no real
// source, the source is the release's own id as a link, Discogs before
// MusicBrainz, so setting or clearing an id updates it. Clearing removes the id
// the box shows (Discogs first, else MusicBrainz).
fn route_link(cur: &LinkState, input: LinkInput) -> Result<LinkState, String> {
    let mut next = cur.clone();
    match input {
        LinkInput::Discogs(id) => next.discogs_id = Some(id),
        LinkInput::MusicBrainz(m) => next.musicbrainz_release_id = Some(m),
        LinkInput::Store(url) | LinkInput::Reference(url) => {
            let mut links = cur.links();
            if links.contains(&url) {
                return Ok(next);
            }
            if links.len() >= MAX_LINKS {
                return Err(format!("This release already has {MAX_LINKS} links. Remove one first!"));
            }
            links.push(url);
            return Ok(cur.with_links(links));
        }
        LinkInput::Clear => {
            if cur.discogs_id.is_some() {
                next.discogs_id = None;
            } else if cur.musicbrainz_release_id.is_some() {
                next.musicbrainz_release_id = None;
            } else {
                return Ok(next);
            }
        }
    }
    if !cur.has_real_source() {
        next.source = next.link_from_ids();
    }
    Ok(next.settled())
}

// Remove one real link. The next takes its place; with none left, the source is
// the release's own id as a link, if it has one. A source that only repeats the
// id isn't a real one, so it stays.
fn without_link(cur: &LinkState, url: &str) -> LinkState {
    let links = cur.links();
    if !links.iter().any(|l| l == url) {
        return cur.clone();
    }
    cur.with_links(links.into_iter().filter(|l| l != url).collect())
}

// Put one of the links first, which makes it the published source.
fn with_link_first(cur: &LinkState, url: &str) -> LinkState {
    let links = cur.links();
    if !links.iter().any(|l| l == url) {
        return cur.clone();
    }
    let rest = links.into_iter().filter(|l| l != url);
    cur.with_links(std::iter::once(url.to_string()).chain(rest).collect())
}

// The links two releases have between them: the first's, then the second's it
// lacks. Refused past MAX_LINKS, since only the owner can say which to drop.
fn merge_links(first: &LinkState, second: &LinkState) -> Result<Vec<String>, String> {
    let mut out = first.links();
    for l in second.links() {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    if out.len() > MAX_LINKS {
        return Err(format!(
            "These two releases have {} different links, and one can keep {MAX_LINKS}. \
             Remove some first. Nothing was merged.",
            out.len()
        ));
    }
    Ok(out)
}

fn write_more_links(conn: &Connection, release_id: i64, links: &[String]) -> Result<(), String> {
    let json = (!links.is_empty())
        .then(|| serde_json::to_string(links))
        .transpose()
        .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE releases SET more_links = ?1, updated_at = strftime('%s','now') WHERE id = ?2",
        params![json, release_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn read_link_state(conn: &Connection, release_id: i64) -> Result<LinkState, String> {
    conn.query_row(
        "SELECT discogs_id, musicbrainz_release_id, source, more_links FROM releases WHERE id = ?1",
        params![release_id],
        |r| {
            Ok(LinkState {
                discogs_id: r.get(0)?,
                musicbrainz_release_id: r.get(1)?,
                source: r.get(2)?,
                more_links: parse_sources(r.get::<_, Option<String>>(3)?.as_deref()),
            })
        },
    )
    .map_err(|e| e.to_string())
}

// Save a changed link state. The ids and `source` are published, so a change to
// one marks the release stale. `more_links` isn't, so a change to it alone
// leaves a published release published. No change writes nothing.
fn write_link_state(
    conn: &Connection,
    release_id: i64,
    cur: &LinkState,
    next: &LinkState,
) -> Result<(), String> {
    if next.more_links != cur.more_links {
        write_more_links(conn, release_id, &next.more_links)?;
    }
    let published = |s: &LinkState| (s.discogs_id, s.musicbrainz_release_id.clone(), s.source.clone());
    if published(next) == published(cur) {
        return Ok(());
    }
    conn.execute(
        "UPDATE releases
         SET discogs_id = ?1, musicbrainz_release_id = ?2, source = ?3,
             updated_at = strftime('%s','now')
         WHERE id = ?4",
        params![next.discogs_id, next.musicbrainz_release_id, next.source, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(conn, release_id)
}

// What saving a source link would do. None from `check_release_link` means the
// input sets or clears an id, which needs no look first.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourcePreview {
    // The cleaned link: exactly what is saved.
    url: String,
    site: String,
    // Its place among the links, from 1. Only the first is published.
    position: usize,
    // Already one of the links, so saving would change nothing.
    unchanged: bool,
}

fn preview_link(cur: &LinkState, value: &str) -> Result<Option<SourcePreview>, String> {
    let input = parse_link_input(value)?;
    let url = match &input {
        LinkInput::Store(url) | LinkInput::Reference(url) => url.clone(),
        _ => return Ok(None),
    };
    let next = route_link(cur, input)?;
    let unchanged = next == *cur;
    Ok(Some(SourcePreview {
        site: source_links::site_name(&url),
        position: next.links().iter().position(|l| *l == url).map_or(1, |i| i + 1),
        unchanged,
        url,
    }))
}

// Check what's in the link box, saving nothing. `release_id` is None for a
// release that hasn't been added yet.
#[tauri::command]
fn check_release_link(
    app: tauri::AppHandle,
    release_id: Option<i64>,
    value: String,
) -> Result<Option<SourcePreview>, String> {
    let cur = match release_id {
        Some(id) => read_link_state(&open(&app)?, id)?,
        None => LinkState::default(),
    };
    preview_link(&cur, &value)
}

// Remove one of a release's links (see `without_link`).
#[tauri::command]
fn remove_release_link(app: tauri::AppHandle, release_id: i64, url: String) -> Result<LinkState, String> {
    let conn = open(&app)?;
    let cur = read_link_state(&conn, release_id)?;
    let next = without_link(&cur, &url);
    write_link_state(&conn, release_id, &cur, &next)?;
    Ok(next)
}

// Make one of a release's links the first, which is the one published.
#[tauri::command]
fn set_first_release_link(app: tauri::AppHandle, release_id: i64, url: String) -> Result<LinkState, String> {
    let conn = open(&app)?;
    let cur = read_link_state(&conn, release_id)?;
    let next = with_link_first(&cur, &url);
    write_link_state(&conn, release_id, &cur, &next)?;
    Ok(next)
}

// Set a release's id or source from the one link box.
// Returns the new state so the pane can update without a reload.
#[tauri::command]
fn set_release_link(
    app: tauri::AppHandle,
    release_id: i64,
    value: String,
) -> Result<LinkState, String> {
    let input = parse_link_input(&value)?;
    let conn = open(&app)?;
    let cur = read_link_state(&conn, release_id)?;
    let next = route_link(&cur, input)?;
    write_link_state(&conn, release_id, &cur, &next)?;
    Ok(next)
}

#[tauri::command]
fn export_markdown(
    app: tauri::AppHandle,
    dest_path: String,
    query: Option<String>,
    medium: Option<String>,
    needs_cover: Option<bool>,
    publish_state_filter: Option<String>,
    label_filter: Option<String>,
    collection_id: Option<i64>,
) -> Result<usize, String> {
    let releases = list_releases(
        app,
        query,
        medium,
        needs_cover,
        publish_state_filter,
        label_filter,
        None, // genre_filter — export is not genre-scoped
        None, // video_filter — export is not video-scoped
        None, // cover_link_filter — export is not cover-link-scoped
        None, // source_filter — export is not source-scoped
        None, // source_link_filter — export is not source-link-scoped
        collection_id, // the open collection — export follows the scope
    )?;
    let md = build_markdown(&releases);
    std::fs::write(&dest_path, md).map_err(|e| e.to_string())?;
    Ok(releases.len())
}

fn build_markdown(releases: &[Release]) -> String {
    let mut s = String::new();
    s.push_str("| Cover | Artist | Title | Catalog | Label | Year | Country |\n");
    s.push_str("|-------|--------|-------|---------|-------|------|---------|\n");
    for r in releases {
        let cover = r
            .cover_art_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .map(|u| format!("<img src=\"{}\" width=\"80\">", html_attr_escape(u)))
            .unwrap_or_default();
        let year = r.year.map(|y| y.to_string()).unwrap_or_default();
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            cover,
            md_cell(&r.artist),
            md_cell(&r.title),
            md_cell(r.catalog_number.as_deref().unwrap_or("")),
            md_cell(r.label.as_deref().unwrap_or("")),
            year,
            md_cell(r.country.as_deref().unwrap_or("")),
        ));
    }
    s
}

fn md_cell(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\n', " ")
        .replace('\r', "")
}

fn html_attr_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelCount {
    pub name: String,
    pub count: i64,
    // Top-3 most-tagged genres for this label, ranked across all slots
    // (primary/secondary/tertiary treated as equivalent tallies). Ties
    // broken alphabetically. Slot N is None when the label has fewer than
    // N distinct genres tagged across its releases.
    pub dominant_genre: Option<String>,
    pub dominant_genre_2: Option<String>,
    pub dominant_genre_3: Option<String>,
}

/// One acquisition-source category and how many releases carry it. The distinct
/// set of these IS the source vocabulary (there is no separate registry table),
/// mirroring list_distinct_labels. Ordered by count desc, then name.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCount {
    pub name: String,
    pub count: i64,
}

/// Read-only summary of one record label, for the LABEL panel's at-a-glance
/// strip. Purely derived from rows we already have — it adds no publishing
/// surface and cannot mutate the labels.v1 image manifest.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelOverview {
    pub name: String,
    pub releases: i64,
    /// Year span across the label's releases. None when no release has a year.
    pub first_year: Option<i64>,
    pub last_year: Option<i64>,
    /// How many of those releases are live on relays (publish_state).
    pub published: i64,
    /// Audio files across the label's releases (the "leaves").
    pub tracks: i64,
}

#[tauri::command]
fn get_label_overview(
    app: tauri::AppHandle,
    name: String,
) -> Result<LabelOverview, String> {
    let conn = open(&app)?;
    let (releases, first_year, last_year, published, tracks) = conn
        .query_row(
            "SELECT COUNT(*),
                    MIN(year),
                    MAX(year),
                    SUM(CASE WHEN publish_state = 'published' THEN 1 ELSE 0 END),
                    COALESCE(SUM(COALESCE(track_count, 0)), 0)
               FROM releases
              WHERE label = ?1",
            params![name],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                    row.get::<_, i64>(4)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;

    Ok(LabelOverview {
        name,
        releases,
        first_year,
        last_year,
        published,
        tracks,
    })
}

// All distinct labels, ordered by release count desc (then alphabetical) —
// including single-release labels so the user can assign an image to anything
// they own. Each row is paired with its release count so the panel can render
// a per-label chip.
//
// Every label, with no row cap. This list is also what the label panel tests
// "is this label in use?" against, so a cap here does not just shorten a
// display: it made every label past the cut look unused. With 548 labels and a
// cap of 500, the panel offered nine in-use labels for deletion as orphans.
#[tauri::command]
fn list_distinct_labels(app: tauri::AppHandle) -> Result<Vec<LabelCount>, String> {
    let conn = open(&app)?;
    distinct_labels(&conn)
}

fn distinct_labels(conn: &Connection) -> Result<Vec<LabelCount>, String> {
    // Aggregate label rows + top-3 most-tagged genres per label, across
    // ALL five slots (treated as equivalent tallies).
    // Each release contributes 1-5 slot-tags to its label's pool; we tally,
    // rank by count desc with alphabetical tie-break, then pivot the top
    // three ranks into three named columns for the IPC payload. Labels with
    // no genre data anywhere keep all three dominant_* slots NULL.
    let mut stmt = conn
        .prepare(
            "WITH slot_tags AS (
               SELECT label, genre_primary AS g FROM releases
                 WHERE label IS NOT NULL AND label <> ''
                   AND genre_primary IS NOT NULL AND genre_primary <> ''
               UNION ALL
               SELECT label, genre_secondary FROM releases
                 WHERE label IS NOT NULL AND label <> ''
                   AND genre_secondary IS NOT NULL AND genre_secondary <> ''
               UNION ALL
               SELECT label, genre_tertiary FROM releases
                 WHERE label IS NOT NULL AND label <> ''
                   AND genre_tertiary IS NOT NULL AND genre_tertiary <> ''
               UNION ALL
               SELECT label, genre_quaternary FROM releases
                 WHERE label IS NOT NULL AND label <> ''
                   AND genre_quaternary IS NOT NULL AND genre_quaternary <> ''
               UNION ALL
               SELECT label, genre_quinary FROM releases
                 WHERE label IS NOT NULL AND label <> ''
                   AND genre_quinary IS NOT NULL AND genre_quinary <> ''
             ),
             tally AS (
               SELECT label, g, COUNT(*) AS gn FROM slot_tags GROUP BY label, g
             ),
             ranked AS (
               SELECT label, g,
                 ROW_NUMBER() OVER (
                   PARTITION BY label
                   ORDER BY gn DESC, g COLLATE NOCASE
                 ) AS rk
               FROM tally
             ),
             top3 AS (
               SELECT
                 label,
                 MAX(CASE WHEN rk = 1 THEN g END) AS g1,
                 MAX(CASE WHEN rk = 2 THEN g END) AS g2,
                 MAX(CASE WHEN rk = 3 THEN g END) AS g3
               FROM ranked WHERE rk <= 3 GROUP BY label
             )
             SELECT r.label, COUNT(*) AS n,
                    t.g1 AS dominant_genre,
                    t.g2 AS dominant_genre_2,
                    t.g3 AS dominant_genre_3
             FROM releases r
             LEFT JOIN top3 t ON t.label = r.label
             WHERE r.label IS NOT NULL AND r.label <> ''
             GROUP BY r.label, t.g1, t.g2, t.g3
             ORDER BY n DESC, r.label COLLATE NOCASE",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(LabelCount {
                name: row.get::<_, String>(0)?,
                count: row.get::<_, i64>(1)?,
                dominant_genre: row.get::<_, Option<String>>(2)?,
                dominant_genre_2: row.get::<_, Option<String>>(3)?,
                dominant_genre_3: row.get::<_, Option<String>>(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// The acquisition-source vocabulary in use: every distinct `source_label`
/// value and how many releases carry it. Derived from rows (no registry table),
/// mirroring list_distinct_labels — this is what the source filter and the
/// per-source colour UI enumerate.
#[tauri::command]
fn list_distinct_sources(
    app: tauri::AppHandle,
    collection_id: Option<i64>,
) -> Result<Vec<SourceCount>, String> {
    let conn = open(&app)?;
    let mut stmt = conn
        .prepare(&scoped_sql(
            // A release counts under each of its sources, so these can add up
            // to more than the number of releases.
            "SELECT s.value AS name, COUNT(*) AS n
             FROM releases, json_each(COALESCE(releases.source_labels, '[]')) AS s
             WHERE TRIM(s.value) <> ''
             GROUP BY s.value COLLATE NOCASE
             ORDER BY n DESC, s.value COLLATE NOCASE
             LIMIT 500",
            collection_id,
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![collection_id], |row| {
            Ok(SourceCount {
                name: row.get::<_, String>(0)?,
                count: row.get::<_, i64>(1)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// Releases with no source at all. Not "releases minus the per-source counts":
/// a release counts under each of its sources, so those can add up to more.
#[tauri::command]
fn count_releases_without_source(
    app: tauri::AppHandle,
    collection_id: Option<i64>,
) -> Result<i64, String> {
    let conn = open(&app)?;
    conn.query_row(
        &scoped_sql(
            "SELECT COUNT(*) FROM releases
              WHERE json_array_length(COALESCE(source_labels, '[]')) = 0",
            collection_id,
        ),
        params![collection_id],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

// ── Collections (docs/collections-design-2026-11-27.md, stage 2) ─────────────
//
// A collection is a scope, not a filter: the UI opens one and every view stays
// inside it. Storage is the two tables in SCHEMA. The helpers take a
// Connection so they can be tested without an AppHandle; the commands are thin.

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub note: Option<String>,
    pub retired: bool,
    pub locked: bool,
    pub position: i64,
    pub created_at: i64,
    /// `#rrggbb`, or none.
    pub color: Option<String>,
    /// Members, counted live.
    pub count: i64,
}

/// A release that publishing would refuse, and the locked collections that
/// hold it (by name, in collection order).
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PublishLock {
    pub release_id: i64,
    pub collections: Vec<String>,
}

fn collections_list(conn: &Connection, include_retired: bool) -> Result<Vec<Collection>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.name, c.note, c.retired, c.locked, c.position, c.created_at, c.color,
                    (SELECT COUNT(*) FROM release_collections rc
                      WHERE rc.collection_id = c.id) AS n
             FROM collections c
             WHERE ?1 OR c.retired = 0
             ORDER BY c.position, c.name COLLATE NOCASE, c.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![include_retired], |r| {
            Ok(Collection {
                id: r.get(0)?,
                name: r.get(1)?,
                note: r.get(2)?,
                retired: r.get::<_, i64>(3)? != 0,
                locked: r.get::<_, i64>(4)? != 0,
                position: r.get(5)?,
                created_at: r.get(6)?,
                color: r.get(7)?,
                count: r.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

fn collection_get(conn: &Connection, id: i64) -> Result<Collection, String> {
    collections_list(conn, true)?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("no collection {id}"))
}

/// Names are trimmed and must be non-empty and unique (case-insensitive)
/// among collections that are not retired — two open scopes with one name
/// could not be told apart in the selector.
fn collection_name_ok(conn: &Connection, name: &str, except: Option<i64>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a collection needs a name".into());
    }
    let clash: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM collections
                            WHERE retired = 0 AND name = ?1 COLLATE NOCASE
                              AND (?2 IS NULL OR id <> ?2))",
            params![name, except],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if clash {
        return Err(format!("a collection called \"{name}\" already exists"));
    }
    Ok(name.to_string())
}

/// New collections are locked: an accidental bulk publish is the expensive
/// direction, so filing a release never makes it publishable by itself (§ 5a).
fn collection_create(conn: &Connection, name: &str, note: Option<&str>) -> Result<Collection, String> {
    let name = collection_name_ok(conn, name, None)?;
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    conn.execute(
        "INSERT INTO collections (name, note, locked, position)
         VALUES (?1, ?2, 1, (SELECT COALESCE(MAX(position), -1) + 1 FROM collections))",
        params![name, note],
    )
    .map_err(|e| e.to_string())?;
    collection_get(conn, conn.last_insert_rowid())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPatch {
    pub name: Option<String>,
    /// `Some("")` clears the note.
    pub note: Option<String>,
    pub locked: Option<bool>,
    pub retired: Option<bool>,
    pub position: Option<i64>,
    /// `#rrggbb`; `Some("")` clears it.
    pub color: Option<String>,
}

/// A colour as stored: `#rrggbb` in lower case, or none for an empty string.
fn collection_color_ok(color: &str) -> Result<Option<String>, String> {
    let c = color.trim().to_ascii_lowercase();
    if c.is_empty() {
        return Ok(None);
    }
    match c.strip_prefix('#') {
        Some(hex) if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Some(c)),
        _ => Err(format!("\"{color}\" is not a colour like #1da0c3")),
    }
}

fn collection_update(conn: &Connection, id: i64, patch: &CollectionPatch) -> Result<Collection, String> {
    let current = collection_get(conn, id)?;
    // Un-retiring brings a name back into the open set, so it is checked too.
    let reopening = patch.retired == Some(false) && current.retired;
    let name = match &patch.name {
        Some(n) => collection_name_ok(conn, n, Some(id))?,
        None if reopening => collection_name_ok(conn, &current.name, Some(id))?,
        None => current.name,
    };
    let note = match &patch.note {
        Some(n) => Some(n.trim().to_string()).filter(|n| !n.is_empty()),
        None => current.note,
    };
    let color = match &patch.color {
        Some(c) => collection_color_ok(c)?,
        None => current.color,
    };
    conn.execute(
        "UPDATE collections SET name = ?2, note = ?3, locked = ?4, retired = ?5, position = ?6,
                color = ?7
         WHERE id = ?1",
        params![
            id,
            name,
            note,
            patch.locked.unwrap_or(current.locked),
            patch.retired.unwrap_or(current.retired),
            patch.position.unwrap_or(current.position),
            color,
        ],
    )
    .map_err(|e| e.to_string())?;
    collection_get(conn, id)
}

/// Delete is the second, deliberate act: only a retired collection can go.
/// Its membership rows go with it (trigger); its releases are never touched.
fn collection_delete(conn: &Connection, id: i64) -> Result<(), String> {
    let c = collection_get(conn, id)?;
    if !c.retired {
        return Err(format!("retire \"{}\" before deleting it", c.name));
    }
    conn.execute("DELETE FROM collections WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// File releases into a collection. Ids that are not releases, and releases
/// already filed there, are passed over. Returns how many were added.
fn collection_add(conn: &mut Connection, id: i64, release_ids: &[i64]) -> Result<usize, String> {
    collection_get(conn, id)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut added = 0;
    {
        let mut stmt = tx
            .prepare(
                "INSERT OR IGNORE INTO release_collections (release_id, collection_id)
                 SELECT id, ?2 FROM releases WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        for rid in release_ids {
            added += stmt.execute(params![rid, id]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(added)
}

/// Unfile releases from a collection. The releases themselves are untouched.
fn collection_remove(conn: &mut Connection, id: i64, release_ids: &[i64]) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut removed = 0;
    {
        let mut stmt = tx
            .prepare("DELETE FROM release_collections WHERE collection_id = ?1 AND release_id = ?2")
            .map_err(|e| e.to_string())?;
        for rid in release_ids {
            removed += stmt.execute(params![id, rid]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(removed)
}

/// The collections one release is filed in, retired ones included (a retired
/// collection's lock still holds).
fn collections_of_release(conn: &Connection, release_id: i64) -> Result<Vec<i64>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT rc.collection_id FROM release_collections rc
             JOIN collections c ON c.id = rc.collection_id
             WHERE rc.release_id = ?1
             ORDER BY c.position, c.name COLLATE NOCASE, c.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![release_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

/// Every release a locked collection holds — any locked membership blocks,
/// retired collections included. `only` narrows to those ids (None = all).
/// This is the one place the lock is decided; both publish paths and the
/// UI's "publishing locked by …" report read it.
fn publish_locks(conn: &Connection, only: Option<&[i64]>) -> Result<Vec<PublishLock>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT rc.release_id, c.name FROM release_collections rc
             JOIN collections c ON c.id = rc.collection_id
             WHERE c.locked = 1
             ORDER BY rc.release_id, c.position, c.name COLLATE NOCASE, c.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let wanted: Option<HashSet<i64>> = only.map(|ids| ids.iter().copied().collect());
    let mut out: Vec<PublishLock> = Vec::new();
    for row in rows {
        let (rid, name) = row.map_err(|e| e.to_string())?;
        if wanted.as_ref().is_some_and(|w| !w.contains(&rid)) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.release_id == rid => last.collections.push(name),
            _ => out.push(PublishLock { release_id: rid, collections: vec![name] }),
        }
    }
    Ok(out)
}

fn lock_message(lock: &PublishLock) -> String {
    format!("publishing locked by {}", lock.collections.join(", "))
}

#[tauri::command]
fn list_collections(app: tauri::AppHandle, include_retired: Option<bool>) -> Result<Vec<Collection>, String> {
    collections_list(&open(&app)?, include_retired.unwrap_or(false))
}

/// Rewrite published.json + catalogue.json after anything that can change what
/// is locked, so a suite app checking `locked` never reads a stale answer.
/// Best-effort: the change itself already succeeded.
fn refresh_suite_manifests(app: &tauri::AppHandle) {
    let _ = write_published_manifest(app);
}

#[tauri::command]
fn create_collection(app: tauri::AppHandle, name: String, note: Option<String>) -> Result<Collection, String> {
    collection_create(&open(&app)?, &name, note.as_deref())
}

#[tauri::command]
fn update_collection(app: tauri::AppHandle, id: i64, patch: CollectionPatch) -> Result<Collection, String> {
    let c = collection_update(&open(&app)?, id, &patch)?;
    refresh_suite_manifests(&app);
    Ok(c)
}

#[tauri::command]
fn delete_collection(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    collection_delete(&open(&app)?, id)?;
    refresh_suite_manifests(&app);
    Ok(())
}

#[tauri::command]
fn add_to_collection(app: tauri::AppHandle, id: i64, release_ids: Vec<i64>) -> Result<usize, String> {
    let n = collection_add(&mut open(&app)?, id, &release_ids)?;
    refresh_suite_manifests(&app);
    Ok(n)
}

#[tauri::command]
fn remove_from_collection(app: tauri::AppHandle, id: i64, release_ids: Vec<i64>) -> Result<usize, String> {
    let n = collection_remove(&mut open(&app)?, id, &release_ids)?;
    refresh_suite_manifests(&app);
    Ok(n)
}

#[tauri::command]
fn release_collections(app: tauri::AppHandle, release_id: i64) -> Result<Vec<i64>, String> {
    collections_of_release(&open(&app)?, release_id)
}

/// Locked releases, optionally narrowed to `ids` — for "n stale · publishing
/// locked by Samples" rather than a row left stale with no explanation.
#[tauri::command]
fn list_publish_locks(app: tauri::AppHandle, ids: Option<Vec<i64>>) -> Result<Vec<PublishLock>, String> {
    publish_locks(&open(&app)?, ids.as_deref())
}

#[cfg(test)]
mod collections_tests {
    use super::*;

    fn db(releases: usize) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for i in 0..releases {
            c.execute(
                "INSERT INTO releases (artist, title) VALUES (?1, ?2)",
                params![format!("A{i}"), format!("T{i}")],
            )
            .unwrap();
        }
        c
    }

    fn members(c: &Connection, id: i64) -> Vec<i64> {
        let mut s = c
            .prepare("SELECT release_id FROM release_collections WHERE collection_id = ?1 ORDER BY 1")
            .unwrap();
        s.query_map([id], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn a_colour_is_checked_kept_and_cleared() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let id = collection_create(&c, "Mixes", None).unwrap().id;
        assert_eq!(collection_get(&c, id).unwrap().color, None);
        let set = |v: &str| {
            let p = CollectionPatch { color: Some(v.into()), ..Default::default() };
            collection_update(&c, id, &p).map(|x| x.color)
        };
        assert_eq!(set(" #A1B2C3 ").unwrap().as_deref(), Some("#a1b2c3"));
        for bad in ["red", "#fff", "#12345g", "a1b2c3", "#a1b2c3d4"] {
            assert!(set(bad).is_err(), "{bad}");
        }
        // Any other edit leaves the colour alone.
        let rename = CollectionPatch { name: Some("Sets".into()), ..Default::default() };
        assert_eq!(collection_update(&c, id, &rename).unwrap().color.as_deref(), Some("#a1b2c3"));
        assert_eq!(set("").unwrap(), None);
    }

    #[test]
    fn collections_from_before_colours_open_without_one() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch("ALTER TABLE collections DROP COLUMN color").unwrap();
        c.execute("INSERT INTO collections (name) VALUES ('Mixes')", []).unwrap();
        ensure_column(&c, "collections", "color", "TEXT").unwrap();
        let all = collections_list(&c, false).unwrap();
        assert_eq!((all.len(), all[0].color.clone()), (1, None));
    }

    #[test]
    fn new_collections_are_locked_and_names_are_unique_while_open() {
        let c = db(0);
        let mixes = collection_create(&c, "  Mixes ", None).unwrap();
        assert_eq!(mixes.name, "Mixes");
        assert!(mixes.locked && !mixes.retired);
        assert!(collection_create(&c, "mixes", None).is_err());
        assert!(collection_create(&c, "   ", None).is_err());
        // A retired name is free again — and un-retiring the old one is refused.
        collection_update(&c, mixes.id, &CollectionPatch { retired: Some(true), ..Default::default() }).unwrap();
        collection_create(&c, "Mixes", None).unwrap();
        assert!(collection_update(&c, mixes.id, &CollectionPatch { retired: Some(false), ..Default::default() }).is_err());
        assert_eq!(collections_list(&c, false).unwrap().len(), 1);
        assert_eq!(collections_list(&c, true).unwrap().len(), 2);
    }

    #[test]
    fn filing_is_idempotent_and_skips_unknown_ids() {
        let mut c = db(3);
        let s = collection_create(&c, "Samples", None).unwrap();
        assert_eq!(collection_add(&mut c, s.id, &[1, 2, 99]).unwrap(), 2);
        assert_eq!(collection_add(&mut c, s.id, &[1, 2, 3]).unwrap(), 1);
        assert_eq!(members(&c, s.id), vec![1, 2, 3]);
        assert_eq!(collection_remove(&mut c, s.id, &[2]).unwrap(), 1);
        assert_eq!(members(&c, s.id), vec![1, 3]);
        assert_eq!(collection_get(&c, s.id).unwrap().count, 2);
        assert!(collection_add(&mut c, 42, &[1]).is_err());
    }

    #[test]
    fn delete_needs_retire_and_never_touches_releases() {
        let mut c = db(2);
        let a = collection_create(&c, "Apple Music", None).unwrap();
        collection_add(&mut c, a.id, &[1, 2]).unwrap();
        assert!(collection_delete(&c, a.id).is_err());
        collection_update(&c, a.id, &CollectionPatch { retired: Some(true), ..Default::default() }).unwrap();
        collection_delete(&c, a.id).unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM releases", [], |r| r.get(0)).unwrap();
        let m: i64 = c.query_row("SELECT COUNT(*) FROM release_collections", [], |r| r.get(0)).unwrap();
        assert_eq!((n, m), (2, 0));
    }

    #[test]
    fn deleting_a_release_drops_only_its_memberships() {
        // No PRAGMA foreign_keys here: the triggers must do it alone.
        let mut c = db(2);
        let a = collection_create(&c, "A", None).unwrap();
        collection_add(&mut c, a.id, &[1, 2]).unwrap();
        c.execute("DELETE FROM releases WHERE id = 1", []).unwrap();
        assert_eq!(members(&c, a.id), vec![2]);
        assert_eq!(collections_list(&c, false).unwrap().len(), 1);
    }

    #[test]
    fn any_locked_membership_blocks_publishing() {
        let mut c = db(4);
        let open_ = collection_create(&c, "Discography", None).unwrap();
        collection_update(&c, open_.id, &CollectionPatch { locked: Some(false), ..Default::default() }).unwrap();
        let samples = collection_create(&c, "Samples", None).unwrap();
        let mixes = collection_create(&c, "Mixes", None).unwrap();
        collection_add(&mut c, open_.id, &[1, 2, 3]).unwrap();
        collection_add(&mut c, samples.id, &[2, 3]).unwrap();
        collection_add(&mut c, mixes.id, &[3]).unwrap();
        // 1: unlocked only → free. 4: unfiled → free. 2, 3: locked.
        assert_eq!(
            publish_locks(&c, None).unwrap(),
            vec![
                PublishLock { release_id: 2, collections: vec!["Samples".into()] },
                PublishLock { release_id: 3, collections: vec!["Samples".into(), "Mixes".into()] },
            ]
        );
        assert_eq!(lock_message(&publish_locks(&c, Some(&[3])).unwrap()[0]), "publishing locked by Samples, Mixes");
        assert!(publish_locks(&c, Some(&[1, 4])).unwrap().is_empty());
        // Retiring does not lift a lock; unlocking does.
        collection_update(&c, samples.id, &CollectionPatch { retired: Some(true), ..Default::default() }).unwrap();
        assert_eq!(publish_locks(&c, Some(&[2])).unwrap().len(), 1);
        collection_update(&c, samples.id, &CollectionPatch { locked: Some(false), ..Default::default() }).unwrap();
        assert!(publish_locks(&c, Some(&[2])).unwrap().is_empty());
        assert_eq!(collections_of_release(&c, 3).unwrap(), vec![open_.id, samples.id, mixes.id]);
    }

    #[test]
    fn scope_clause_narrows_to_the_open_collection() {
        let mut c = db(5);
        let m = collection_create(&c, "Mixes", None).unwrap();
        collection_add(&mut c, m.id, &[2, 4]).unwrap();
        let n = |scope: Option<i64>| -> i64 {
            c.query_row(
                &format!("SELECT COUNT(*) FROM (SELECT * FROM releases WHERE {SCOPE_CLAUSE})"),
                params![scope],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!((n(None), n(Some(m.id)), n(Some(999))), (5, 2, 0));
    }

    #[test]
    fn scoped_sql_shadows_releases_in_plain_and_with_queries() {
        let mut c = db(4);
        for col in ["genre_primary", "genre_secondary", "genre_tertiary", "genre_quaternary", "genre_quinary"] {
            ensure_column(&c, "releases", col, "TEXT").unwrap();
        }
        c.execute("UPDATE releases SET medium = 'digital', genre_primary = 'ambient'", []).unwrap();
        let m = collection_create(&c, "M", None).unwrap();
        collection_add(&mut c, m.id, &[1, 3]).unwrap();
        let plain = |s: Option<i64>| -> i64 {
            c.query_row(&scoped_sql("SELECT COUNT(*) FROM releases WHERE medium = 'digital'", s), params![s], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((plain(None), plain(Some(m.id))), (4, 2));
        let b = library_breakdown_from_conn(&c, Some(m.id)).unwrap();
        assert_eq!(b.medium[0].count, 2);
        assert_eq!(b.genre[0].count, 2);
        assert_eq!(library_breakdown_from_conn(&c, None).unwrap().genre[0].count, 4);
    }

    #[test]
    fn schema_is_reapplied_safely() {
        let c = db(1);
        collection_create(&c, "X", None).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        assert_eq!(collections_list(&c, false).unwrap().len(), 1);
    }
}

fn row_to_release(row: &rusqlite::Row) -> rusqlite::Result<Release> {
    Ok(Release {
        id: row.get(0)?,
        artist: row.get(1)?,
        title: row.get(2)?,
        year: row.get(3)?,
        medium: row.get(4)?,
        format: row.get(5)?,
        label: row.get(6)?,
        catalog_number: row.get(7)?,
        country: row.get(8)?,
        condition: row.get(9)?,
        notes: row.get(10)?,
        source: row.get(11)?,
        file_path: row.get(12)?,
        cover_art_path: row.get(13)?,
        discogs_id: row.get(14)?,
        bandcamp_id: row.get(15)?,
        added_at: row.get(16)?,
        updated_at: row.get(17)?,
        cover_art_url: row.get(18)?,
        release_type: row.get(19)?,
        category: row.get(20)?,
        genre_primary: row.get(21)?,
        genre_secondary: row.get(22)?,
        genre_tertiary: row.get(23)?,
        last_published_at: row.get(24)?,
        last_published_naddr: row.get(25)?,
        track_count: row.get(26)?,
        track_total: row.get(27)?,
        disc_total: row.get(28)?,
        video_count: row.get(29)?,
        publish_state: row.get(30)?,
        last_published_event_id: row.get(31)?,
        source_label: row.get(32)?,
        paired_override: row.get(33)?,
        genre_quaternary: row.get(34)?,
        genre_quinary: row.get(35)?,
        musicbrainz_release_id: row.get(36)?,
        source_labels: parse_sources(row.get::<_, Option<String>>(37)?.as_deref()),
        more_links: parse_sources(row.get::<_, Option<String>>(38)?.as_deref()),
    })
}

/// "This release is in the open collection" — `?1` is the collection id, or
/// NULL for all releases. Shared by the scoped aggregate queries.
const SCOPE_CLAUSE: &str =
    "?1 IS NULL OR id IN (SELECT release_id FROM release_collections WHERE collection_id = ?1)";

/// Run an aggregate written against `releases` inside the open collection: a
/// CTE named `releases` shadows the table (`main.releases` still names the
/// table), so the query text is unchanged. Always bind the collection id as
/// ?1; with none open the CTE is the whole table and never touches
/// release_collections.
fn scoped_sql(sql: &str, collection_id: Option<i64>) -> String {
    let filter = if collection_id.is_some() { SCOPE_CLAUSE } else { "?1 IS NULL" };
    let cte = format!("releases AS (SELECT * FROM main.releases WHERE {filter})");
    let t = sql.trim_start();
    match t.get(..5) {
        Some(w) if w.eq_ignore_ascii_case("WITH ") => format!("WITH {cte}, {}", &t[5..]),
        _ => format!("WITH {cte} {t}"),
    }
}

const RELEASE_SELECT_COLS: &str =
    "id, artist, title, year, medium, format, label, catalog_number,
     country, condition, notes, source, file_path, cover_art_path,
     discogs_id, bandcamp_id, added_at, updated_at, cover_art_url,
     release_type, category, genre_primary, genre_secondary, genre_tertiary,
     last_published_at, last_published_naddr, track_count, track_total,
     disc_total, video_count, publish_state, last_published_event_id,
     source_label, paired_override, genre_quaternary, genre_quinary,
     musicbrainz_release_id, source_labels, more_links";

#[tauri::command]
fn list_releases(
    app: tauri::AppHandle,
    query: Option<String>,
    medium: Option<String>,
    needs_cover: Option<bool>,
    publish_state_filter: Option<String>,
    label_filter: Option<String>,
    genre_filter: Option<String>,
    video_filter: Option<String>,
    cover_link_filter: Option<String>,
    source_filter: Option<String>,
    source_link_filter: Option<String>,
    collection_id: Option<i64>,
) -> Result<Vec<Release>, String> {
    let conn = open(&app)?;
    let q = query.unwrap_or_default();
    let q_like = format!("%{}%", q);

    // SQLite treats NULL and empty string differently; cover may legitimately
    // be either, so check both for emptiness.
    let no_cover_clause = "(cover_art_url IS NULL OR cover_art_url = '')
                       AND (cover_art_path IS NULL OR cover_art_path = '')";
    let cover_filter = match needs_cover {
        Some(true) => format!("AND {}", no_cover_clause),
        Some(false) => format!("AND NOT ({})", no_cover_clause),
        None => String::new(),
    };

    // Four-state publish lifecycle. NULL is read as 'never' (pre-column rows).
    // `locked` is a fifth filter, not a state: releases in any locked
    // collection (retired ones included, as `publish_locks` decides). "Never"
    // leaves them out, so it lists only what is still meant to be published;
    // the other states keep them, since a locked release can have been
    // published before it was locked.
    let state_clause = match publish_state_filter.as_deref() {
        Some("never") => {
            "AND (publish_state IS NULL OR publish_state = 'never')
             AND id NOT IN (SELECT rc.release_id FROM release_collections rc
                              JOIN collections c ON c.id = rc.collection_id
                             WHERE c.locked = 1)"
        }
        Some("published") => "AND publish_state = 'published'",
        Some("stale") => "AND publish_state = 'stale'",
        Some("retracted") => "AND publish_state = 'retracted'",
        Some("locked") => {
            "AND id IN (SELECT rc.release_id FROM release_collections rc
                          JOIN collections c ON c.id = rc.collection_id
                         WHERE c.locked = 1)"
        }
        _ => "",
    };

    let label_clause = match label_filter.as_deref() {
        Some("with_label") => "AND label IS NOT NULL AND label <> ''",
        Some("without_label") => "AND (label IS NULL OR label = '')",
        _ => "",
    };

    // "Has any genre slot set" check — slot 0 being filled is sufficient
    // because density is enforced (no holes), so genre_primary IS NOT NULL
    // implies at least one slot tagged.
    let genre_clause = match genre_filter.as_deref() {
        Some("with_genre") => "AND genre_primary IS NOT NULL AND genre_primary <> ''",
        Some("without_genre") => "AND (genre_primary IS NULL OR genre_primary = '')",
        _ => "",
    };

    // Audio-visual presence — video_count > 0 means the release carries video.
    let video_clause = match video_filter.as_deref() {
        Some("with_video") => "AND video_count > 0",
        Some("without_video") => "AND (video_count IS NULL OR video_count = 0)",
        _ => "",
    };

    // Published web image link presence — cover_art_url only (a local
    // cover.jpg lives in cover_art_path and does NOT count as a web link).
    let cover_link_clause = match cover_link_filter.as_deref() {
        Some("with_link") => "AND cover_art_url IS NOT NULL AND cover_art_url <> ''",
        Some("without_link") => "AND (cover_art_url IS NULL OR cover_art_url = '')",
        _ => "",
    };

    // Published source link presence (`source`, the release's URL) — distinct
    // from the acquisition source name below.
    let source_link_clause = match source_link_filter.as_deref() {
        Some("with_source") => "AND source IS NOT NULL AND source <> ''",
        Some("without_source") => "AND (source IS NULL OR source = '')",
        _ => "",
    };

    // Acquisition source, by the source you chose (source_label):
    //   "unset"        → no source chosen;
    //   "source:<name>" → that source (case-insensitive), bound as ?4 so any
    //                     name is safe in the query.
    // ?4 is always in the SQL (NULL when unused) so the parameter count holds.
    let source_name: Option<String> = source_filter
        .as_deref()
        .and_then(|f| f.strip_prefix("source:"))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    let source_clause = match source_filter.as_deref() {
        // `?4 IS NULL` is always true here; it only keeps ?4 in the SQL.
        Some("unset") => "AND json_array_length(COALESCE(source_labels, '[]')) = 0 AND ?4 IS NULL",
        // Any of its sources (docs/multi-source-design-2026-12-09.md).
        _ => "AND (?4 IS NULL OR EXISTS (SELECT 1 FROM json_each(COALESCE(source_labels, '[]'))
                                          WHERE value = ?4 COLLATE NOCASE))",
    };

    // The open collection (a scope, not a filter): ?5, NULL = all releases.
    let select_sql = format!(
        "SELECT {cols}
         FROM releases
         WHERE (?1 = '' OR artist LIKE ?2 OR title LIKE ?2
                          OR label  LIKE ?2 OR catalog_number LIKE ?2)
           AND (?3 IS NULL OR medium = ?3)
           {cover}
           {state}
           {label}
           {genre}
           {video}
           {cover_link}
           {source_link}
           {source}
           AND (?5 IS NULL OR id IN (SELECT release_id FROM release_collections
                                     WHERE collection_id = ?5))
         ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
        cols = RELEASE_SELECT_COLS,
        cover = cover_filter,
        state = state_clause,
        label = label_clause,
        genre = genre_clause,
        video = video_clause,
        cover_link = cover_link_clause,
        source_link = source_link_clause,
        source = source_clause,
    );
    let mut stmt = conn
        .prepare(&select_sql)
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![q, q_like, medium, source_name, collection_id], row_to_release)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

#[tauri::command]
fn delete_release(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    let conn = open(&app)?;
    conn.execute("DELETE FROM releases WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Fetch a single release by id — used by the detail view to re-read fresh
/// state (e.g. the recomputed track_count) after a backend mutation whose
/// result doesn't itself carry the full row.
#[tauri::command]
fn get_release(app: tauri::AppHandle, id: i64) -> Result<Option<Release>, String> {
    let conn = open(&app)?;
    let sql = format!("SELECT {} FROM releases WHERE id = ?1", RELEASE_SELECT_COLS);
    conn.query_row(&sql, params![id], row_to_release)
        .optional()
        .map_err(|e| e.to_string())
}

/// Count audio files directly inside `dir` (non-recursive — matches the import
/// grain, where each leaf folder is one release). Capped at 99 ("0–99 leaves").
/// None when the folder can't be read (e.g. an unmounted drive) so the caller
/// leaves track_count untouched and retries later.
/// Count audio + video files in a folder in a single directory read.
/// Returns (audio_count, video_count), each capped at 99. None if the dir
/// can't be read.
fn count_media_in_dir(dir: &str) -> Option<(i64, i64)> {
    let base = Path::new(dir);
    // Count the release folder PLUS any disc subfolders (collapsed multi-disc
    // release), so track_count/video_count span all discs. A flat release has no
    // disc subfolders, so this counts exactly the one folder as before.
    let mut roots: Vec<PathBuf> = vec![base.to_path_buf()];
    roots.extend(disc_subdirs(base));
    let (mut audio, mut video): (i64, i64) = (0, 0);
    let mut any_read = false;
    for r in &roots {
        let Ok(entries) = std::fs::read_dir(r) else {
            continue;
        };
        any_read = true;
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            if is_audio(&p) {
                if audio < 99 {
                    audio += 1;
                }
            } else if is_video(&p) && video < 99 {
                video += 1;
            }
        }
    }
    if !any_read {
        return None;
    }
    Some((audio, video))
}

/// How many tracks in a release folder have a lyrics sidecar: a `.lrc` or
/// `.txt` whose name matches an audio or video file beside it — the same rule
/// nplay uses to find one, so a stray `info.txt` never counts. Spans disc
/// subfolders like `count_media_in_dir`.
fn count_lyrics_in_dir(dir: &str) -> i64 {
    let base = Path::new(dir);
    let mut roots: Vec<PathBuf> = vec![base.to_path_buf()];
    roots.extend(disc_subdirs(base));
    let mut n = 0;
    for r in &roots {
        let Ok(entries) = std::fs::read_dir(r) else {
            continue;
        };
        let files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        let tracks: HashSet<&std::ffi::OsStr> = files
            .iter()
            .filter(|p| is_audio(p) || is_video(p))
            .filter_map(|p| p.file_stem())
            .collect();
        // A track with both a .lrc and a .txt still has lyrics once.
        let with_lyrics: HashSet<&std::ffi::OsStr> = files
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lrc") || e.eq_ignore_ascii_case("txt"))
            })
            .filter_map(|p| p.file_stem())
            .filter(|stem| tracks.contains(stem))
            .collect();
        n += with_lyrics.len() as i64;
    }
    n
}

#[cfg(test)]
mod lyrics_count_tests {
    use super::count_lyrics_in_dir;
    use std::fs;

    #[test]
    fn counts_only_sidecars_that_match_a_track() {
        let dir = std::env::temp_dir().join(format!("ndisc-lyrics-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for f in [
            "01 - One.flac",
            "01 - One.lrc",
            "02 - Two.flac",
            "02 - Two.txt",
            "02 - Two.lrc", // both kinds: still one track with lyrics
            "03 - Three.flac",
            "info.txt",        // no track of that name
            "04 - Gone.lrc",   // lyric with no track
            "cover.jpg",
        ] {
            fs::write(dir.join(f), b"x").unwrap();
        }
        assert_eq!(count_lyrics_in_dir(dir.to_str().unwrap()), 2);
        assert_eq!(count_lyrics_in_dir("/nonexistent/ndisc-lyrics"), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// Release id → number of tracks with lyrics, for releases that have any.
///
/// Read from the folders on every call and never stored: lyrics are local
/// files beside the audio (nplay shows and edits them), not catalogue data, so
/// there is no column, nothing to migrate, and nothing here is ever published.
/// One directory read per release; off the main thread because a cold cache on
/// a large library is slow enough to stall the window.
#[tauri::command]
async fn lyrics_counts(app: tauri::AppHandle) -> Result<HashMap<i64, i64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare("SELECT id, file_path FROM releases WHERE file_path IS NOT NULL AND file_path != ''")
            .map_err(|e| e.to_string())?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        Ok(rows
            .into_iter()
            .filter_map(|(id, dir)| {
                let n = count_lyrics_in_dir(&dir);
                (n > 0).then_some((id, n))
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Release id → number of files, for mixes that are all here in one file, or
/// one per side or part — see `mixes`.
#[tauri::command]
async fn whole_mixes(app: tauri::AppHandle) -> Result<HashMap<i64, usize>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mixes::whole_mixes(&open(&app)?).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The `video` tag is emitted only when the count is > 0; this is the form a
/// change is compared against to decide publish-staleness (NULL/0 both mean
/// "no tag"). Returns the emitted value, or None when nothing would be emitted.
fn video_emit(count: Option<i64>) -> Option<i64> {
    count.filter(|&n| n > 0)
}

/// Backfill / refresh each release's leaf count (track_count) AND video count
/// (video_count) from its folder, in one walk. Default fills only releases
/// missing EITHER count (NULL) — cheap to call on every launch; `force`
/// recounts every release that has a folder. Returns how many rows were
/// updated.
///
/// track_count is local-only and never affects publishing. video_count's >0
/// truth IS published (the additive `video` tag), so when a recount changes a
/// *published* release's emitted video value (e.g. the first scan finds video
/// on an already-published release), its publish markers are cleared via
/// mark_unpublished — it now reads as "needs republish" so the new tag can be
/// emitted. Audio-only releases (video stays 0) are never affected.
#[tauri::command]
async fn recount_tracks(app: tauri::AppHandle, force: Option<bool>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || recount_tracks_blocking(app, force))
        .await
        .map_err(|e| e.to_string())?
}

// Off the main thread — see `scan_library_changes`.
fn recount_tracks_blocking(app: tauri::AppHandle, force: Option<bool>) -> Result<usize, String> {
    let conn = open(&app)?;
    let where_clause = if force.unwrap_or(false) {
        "file_path IS NOT NULL AND file_path <> ''"
    } else {
        "(track_count IS NULL OR video_count IS NULL) \
         AND file_path IS NOT NULL AND file_path <> ''"
    };
    let targets: Vec<(i64, String, Option<i64>, Option<String>)> = {
        let sql = format!(
            "SELECT id, file_path, video_count, last_published_naddr \
             FROM releases WHERE {}",
            where_clause
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m.map_err(|e| e.to_string())?);
        }
        v
    };
    let mut updated = 0usize;
    for (id, path, old_video, published_naddr) in targets {
        if let Some((audio, video)) = count_media_in_dir(&path) {
            conn.execute(
                "UPDATE releases SET track_count = ?1, video_count = ?2 WHERE id = ?3",
                params![audio, video, id],
            )
            .map_err(|e| e.to_string())?;
            // Only a *published* release whose emitted video value actually
            // changes needs to drop to "needs republish".
            if published_naddr.is_some()
                && video_emit(old_video) != video_emit(Some(video))
            {
                mark_unpublished(&conn, id)?;
            }
            updated += 1;
        }
    }
    Ok(updated)
}

#[tauri::command]
fn get_stats(app: tauri::AppHandle, collection_id: Option<i64>) -> Result<Stats, String> {
    let conn = open(&app)?;
    // The headline counts narrow to the open collection (collections § 3).
    let scoped = format!("(SELECT * FROM releases WHERE {})", SCOPE_CLAUSE);
    let total: i64 = conn
        .query_row(&format!("SELECT COUNT(*) FROM {scoped}"), params![collection_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let physical: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM {scoped} WHERE medium = 'physical'"),
            params![collection_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let digital: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM {scoped} WHERE medium = 'digital'"),
            params![collection_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let unique_artists: i64 = conn
        .query_row(
            &format!("SELECT COUNT(DISTINCT artist COLLATE NOCASE) FROM {scoped}"),
            params![collection_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let year_min: Option<i32> = conn
        .query_row(
            &format!("SELECT MIN(year) FROM {scoped} WHERE year IS NOT NULL"),
            params![collection_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let year_max: Option<i32> = conn
        .query_row(
            &format!("SELECT MAX(year) FROM {scoped} WHERE year IS NOT NULL"),
            params![collection_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(Stats {
        total,
        physical,
        digital,
        unique_artists,
        year_min,
        year_max,
    })
}

// ---------------------------------------------------------------------------
// Library breakdown — multi-dimension composition for the Stats view
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownRow {
    /// The bucket label. Always serialised as a string so the IPC payload
    /// stays uniform across breakdowns; year rows hold the year as text
    /// ("1968"). Frontend parses if it needs the integer.
    pub value: String,
    pub count: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryBreakdown {
    /// Genre share across all 3 slots — a release tagged with N distinct
    /// genres contributes N tallies (matches the v2.1 pure-peer model where
    /// secondary/tertiary slugs carry the same weight as primary).
    pub genre: Vec<BreakdownRow>,
    /// Country composition; rows with NULL/empty country are dropped.
    pub country: Vec<BreakdownRow>,
    /// Year composition; rows with NULL year are dropped. Sorted ASC so the
    /// frontend sparkline can iterate left-to-right.
    pub year: Vec<BreakdownRow>,
    /// Medium composition — the binary `physical`/`digital` split kept as
    /// the high-level shape, since users still want the simple divide at a
    /// glance even when `format` provides finer granularity. NULL/empty
    /// dropped.
    pub medium: Vec<BreakdownRow>,
    /// Format-quality composition. The varied per-release `format` strings
    /// (e.g. `"FLAC 16/44.1"`, `"MP3 320"`, `"12\", EP, Ltd"`) are bucketed
    /// into 9 tiers by `bucket_format()`: `lossless`, `lossy`, `vinyl_12`,
    /// `vinyl_10`, `vinyl_7`, `cd`, `cassette`, `box`, `other_physical`.
    /// Rows with NULL/empty format are dropped. Sorted by count DESC.
    pub format: Vec<BreakdownRow>,
    /// Label composition; NULL/empty dropped. Full list — the frontend
    /// decides on a top-N cap and "Other (N)" collapse for the chart.
    pub label: Vec<BreakdownRow>,
}

/// Returns the full library composition across five dimensions in a single
/// call. Each row is `(value, count)`. Sorted by count DESC (tie-broken
/// alphabetically) for genre/country/medium/label, and by year ASC for year.
///
/// This is the data source for the Stats view (`<StatsView />`). Future
/// dimensions (e.g. a price/value rollup mirroring Discogs) slot in as new
/// fields on `LibraryBreakdown` without changing the row shape.
#[tauri::command]
fn get_library_breakdown(
    app: tauri::AppHandle,
    collection_id: Option<i64>,
) -> Result<LibraryBreakdown, String> {
    let conn = open(&app)?;
    library_breakdown_from_conn(&conn, collection_id)
}

/// Connection-level implementation of `get_library_breakdown`, factored out
/// so the SQL can be exercised against an in-memory DB in tests without
/// requiring a Tauri AppHandle.
fn library_breakdown_from_conn(
    conn: &Connection,
    collection_id: Option<i64>,
) -> Result<LibraryBreakdown, String> {
    // Every query is scoped to the open collection (scoped_sql, ?1).
    let collect = |sql: &str| -> Result<Vec<BreakdownRow>, String> {
        let mut stmt = conn.prepare(&scoped_sql(sql, collection_id)).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![collection_id], |r| {
                Ok(BreakdownRow {
                    value: r.get::<_, String>(0)?,
                    count: r.get::<_, i64>(1)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    };

    // Genre: UNION ALL across the five slot columns, then tally. Pure-peer
    // model — a release tagged classical + downtempo + experimental
    // contributes one tally to each.
    let genre = collect(
        "WITH slot_tags AS (
           SELECT genre_primary   AS g FROM releases WHERE genre_primary   IS NOT NULL AND genre_primary   <> ''
           UNION ALL
           SELECT genre_secondary AS g FROM releases WHERE genre_secondary IS NOT NULL AND genre_secondary <> ''
           UNION ALL
           SELECT genre_tertiary  AS g FROM releases WHERE genre_tertiary  IS NOT NULL AND genre_tertiary  <> ''
           UNION ALL
           SELECT genre_quaternary AS g FROM releases WHERE genre_quaternary IS NOT NULL AND genre_quaternary <> ''
           UNION ALL
           SELECT genre_quinary   AS g FROM releases WHERE genre_quinary   IS NOT NULL AND genre_quinary   <> ''
         )
         SELECT g, COUNT(*) AS n
         FROM slot_tags
         GROUP BY g
         ORDER BY n DESC, g ASC",
    )?;

    let country = collect(
        "SELECT country, COUNT(*) AS n
         FROM releases
         WHERE country IS NOT NULL AND country <> ''
         GROUP BY country
         ORDER BY n DESC, country ASC",
    )?;

    // Year stored as INTEGER; cast to TEXT for the uniform row shape.
    let year = collect(
        "SELECT CAST(year AS TEXT), COUNT(*) AS n
         FROM releases
         WHERE year IS NOT NULL
         GROUP BY year
         ORDER BY year ASC",
    )?;

    let medium = collect(
        "SELECT medium, COUNT(*) AS n
         FROM releases
         WHERE medium IS NOT NULL AND medium <> ''
         GROUP BY medium
         ORDER BY n DESC, medium ASC",
    )?;

    // Format tiers: bucket the per-release `format` string into a small
    // set of quality categories. Done in Rust rather than CASE-WHEN SQL
    // because the bucketing rules are easier to read and test as a
    // dedicated function (see `bucket_format`).
    let mut format_counts: std::collections::HashMap<&'static str, i64> =
        std::collections::HashMap::new();
    let mut stmt = conn
        .prepare(&scoped_sql(
            "SELECT format, COUNT(*) AS n
             FROM releases
             WHERE format IS NOT NULL AND format <> ''
             GROUP BY format",
            collection_id,
        ))
        .map_err(|e| e.to_string())?;
    let raw = stmt
        .query_map(params![collection_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?;
    for row in raw {
        let (fmt, n) = row.map_err(|e| e.to_string())?;
        *format_counts.entry(bucket_format(&fmt)).or_insert(0) += n;
    }
    let mut format: Vec<BreakdownRow> = format_counts
        .into_iter()
        .map(|(k, n)| BreakdownRow {
            value: k.to_string(),
            count: n,
        })
        .collect();
    // Sort: count DESC, then alpha asc for stable tie-break.
    format.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));

    let label = collect(
        "SELECT label, COUNT(*) AS n
         FROM releases
         WHERE label IS NOT NULL AND label <> ''
         GROUP BY label
         ORDER BY n DESC, label ASC",
    )?;

    Ok(LibraryBreakdown {
        genre,
        country,
        year,
        medium,
        format,
        label,
    })
}

/// Bucket a raw `format` string into one of nine media tiers. Digital
/// tiers split lossless vs lossy; vinyl splits 12"/10"/7"; physical
/// splits CD / cassette / box / residual. Rules (checked in order):
///   1. Contains a lossless stream marker (`FLAC`, `AIFF`, `ALAC`, `AIF `)
///      → `"lossless"`. Catches composite strings like `8xFile, FLAC, Comp`.
///   2. Contains a lossy stream marker (`MP3`, `OGG`, `AAC`, `WMA`) →
///      `"lossy"`. MP3 dominates the data but the lossy bucket covers the
///      family.
///   3. Vinyl size at start. 12"-family (`12"`, `LP`, `2xLP`, `3xLP`,
///      `4xLP`, `2x12"`, `3x12"`) → `"vinyl_12"`. 10"-family → `"vinyl_10"`.
///      7"-family → `"vinyl_7"`.
///   4. CD prefix → `"cd"`. Cassette (`Cass`) → `"cassette"`. Box → `"box"`.
///   5. Anything else (flexi, file, unrecognised) → `"other_physical"`.
/// Case-insensitive; the contains checks run on an uppercased copy.
fn bucket_format(format: &str) -> &'static str {
    let upper = format.to_uppercase();
    if upper.contains("FLAC")
        || upper.contains("AIFF")
        || upper.contains("ALAC")
        || upper.contains("AIF ")
    {
        return "lossless";
    }
    if upper.contains("MP3")
        || upper.contains("OGG")
        || upper.contains("AAC")
        || upper.contains("WMA")
    {
        return "lossy";
    }
    let trimmed = format.trim_start();
    let trimmed_upper = trimmed.to_uppercase();
    // Order matters: check 2x12" / 3x12" before 12" so the wider prefix wins;
    // same for 2x10"/2x7" if they ever appear.
    if trimmed.starts_with("2x12\"")
        || trimmed.starts_with("3x12\"")
        || trimmed.starts_with("12\"")
        || trimmed_upper.starts_with("LP")
        || trimmed_upper.starts_with("2XLP")
        || trimmed_upper.starts_with("3XLP")
        || trimmed_upper.starts_with("4XLP")
    {
        return "vinyl_12";
    }
    if trimmed.starts_with("2x10\"") || trimmed.starts_with("10\"") {
        return "vinyl_10";
    }
    if trimmed.starts_with("2x7\"") || trimmed.starts_with("7\"") {
        return "vinyl_7";
    }
    if trimmed_upper.starts_with("CD") {
        return "cd";
    }
    if trimmed_upper.starts_with("CASS") {
        return "cassette";
    }
    if trimmed_upper.starts_with("BOX") {
        return "box";
    }
    "other_physical"
}

// ---------------------------------------------------------------------------
// Interop: refresh metadata from disk; sync published cover URL to local file
// ---------------------------------------------------------------------------

/// One curated field whose DB value disagrees with the file tag, observed on a
/// library scan and deliberately NOT applied. Scan reports; the user decides.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FieldDrift {
    pub field: String,   // "title" | "artist" | "year"
    pub current: String, // the curated DB value (kept)
    pub on_disk: String, // what the file tag says (not applied)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshResult {
    pub status: String, // "ok" | "no_changes" | "missing_path" | "no_path" | "no_audio"
    pub changes: Vec<String>,
    /// Curated fields left untouched because this was a batch scan
    /// (`trust_files = false`) and the file disagrees. Always empty for an
    /// explicit per-release Refresh, which trusts the file by definition.
    #[serde(default)]
    pub drift: Vec<FieldDrift>,
}

#[tauri::command]
fn refresh_release(
    app: tauri::AppHandle,
    release_id: i64,
) -> Result<RefreshResult, String> {
    // Per-release Refresh is an explicit "trust the file" action — the user
    // pointed at this release and asked for the tags, so the file wins on
    // every field, including the curated ones (title/artist/year/label).
    // Batch scan callers pass trust_files = false: they never overwrite a
    // curated value, they only REPORT the disagreement as drift.
    refresh_release_inner(app, release_id, true)
}

/// Outcome of resolving one curated field against the file tags: the value to
/// store, plus the disagreement to report when the file lost.
pub struct Resolved<T> {
    pub value: T,
    pub drift: Option<FieldDrift>,
}

/// Resolve a curated **string** field (`title`, `artist`) for a refresh.
///
/// `trust_files` — the user explicitly asked for the tags, so the file wins.
/// Otherwise the DB value is kept and a disagreement is recorded rather than
/// applied. This is the guard: a background library scan must never silently
/// replace metadata the user curated. See CHANGELOG 0.2.0-beta.8.
pub fn resolve_curated_str(
    field: &str,
    db: &str,
    file: Option<&str>,
    trust_files: bool,
) -> Resolved<String> {
    if trust_files {
        return Resolved {
            value: file.unwrap_or(db).to_string(),
            drift: None,
        };
    }
    let drift = file.filter(|f| *f != db).map(|f| FieldDrift {
        field: field.to_string(),
        current: db.to_string(),
        on_disk: f.to_string(),
    });
    Resolved {
        value: db.to_string(),
        drift,
    }
}

/// Resolve `year`. Same guard, with one asymmetry: a year the DB simply does
/// not have is still backfilled from the tag, because filling a gap is not
/// overwriting a curated value.
pub fn resolve_curated_year(
    db: Option<i32>,
    file: Option<i32>,
    trust_files: bool,
) -> Resolved<Option<i32>> {
    if trust_files {
        return Resolved {
            value: file.or(db),
            drift: None,
        };
    }
    let drift = match (db, file) {
        (Some(d), Some(f)) if d != f => Some(FieldDrift {
            field: "year".to_string(),
            current: d.to_string(),
            on_disk: f.to_string(),
        }),
        _ => None,
    };
    Resolved {
        value: db.or(file),
        drift,
    }
}

/// Whether a refresh should give up on a folder: nothing playable of any kind.
/// Audio-less is NOT the same as empty — see the call site.
pub fn refresh_has_nothing(has_audio: bool, has_video: bool) -> bool {
    !has_audio && !has_video
}

/// Resolve `track_total` on a refresh.
///
/// Two things protect the stored value:
/// - **Discogs owns it** once it has actually supplied it, i.e. the release was
///   enriched from the Discogs release it is linked to now (Discogs = canonical,
///   disk = present), so an enriched total is never overwritten by a local tag.
///   Being linked is not enough: a release linked but never enriched still holds
///   whatever the import read from the files (see `discogs_owns_total`).
/// - **No audio, no answer.** With no audio files there is no TRACKTOTAL tag to
///   read, and falling back to the present count would write 0 over a real
///   catalogue total — which is exactly what a video-only release would hit.
pub fn resolve_track_total(
    db: Option<i64>,
    tag_total: Option<i64>,
    present: i64,
    discogs_owned: bool,
    has_audio: bool,
) -> Option<i64> {
    if discogs_owned || !has_audio {
        return db;
    }
    Some(tag_total.unwrap_or(present).min(99))
}

/// Has Discogs supplied this release's track total? Only when the release was
/// enriched from the Discogs release it is linked to now: a row in
/// `discogs_enrichments` with the same `discogs_id`. A release linked after
/// that table was created, and never enriched, has no row, and its total is
/// still the import's (2026-11-16: *Luke Vibert Presents Amen Andrews* kept a
/// stale 23 against 14 files and a 14-track Discogs release, because a refresh
/// treated "linked" as "Discogs owns it"). A re-link counts as not enriched,
/// the same rule "Enrich missing" uses.
fn discogs_owns_total(conn: &Connection, release_id: i64, discogs_id: Option<i64>) -> bool {
    let Some(did) = discogs_id else {
        return false;
    };
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM discogs_enrichments
                       WHERE release_id = ?1 AND discogs_id = ?2)",
        params![release_id, did],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// Fields this refresh wrote that are ALSO carried in the kind:31237 event.
/// Any of them changing makes a published release's live event stale — the
/// invariant `mark_unpublished` documents. The refresh path used to exempt
/// itself and check only `video`, which let a disk-sync rewrite a published
/// title while the row still read "published".
const EMITTED_TAGS: [&str; 6] = ["artist", "title", "year", "format", "label", "tracks"];

/// Does this `format` value describe a codec (a rip) rather than a pressing?
///
/// Deliberately a prefix test on the codec names `build_format_string` emits:
/// `FLAC 16/44.1`, `MP3 320`. A pressing string starts with the physical form
/// (`12"`, `2xLP`, `7"`, `LP`, `CD`) and never with a codec name.
pub fn looks_like_codec(s: &str) -> bool {
    const CODECS: [&str; 12] = [
        "FLAC", "MP3", "ALAC", "AAC", "OGG", "OPUS", "WAV", "AIFF", "APE", "WV", "DSF", "DFF",
    ];
    let head = s.trim_start();
    CODECS.iter().any(|c| {
        head.len() >= c.len()
            && head[..c.len()].eq_ignore_ascii_case(c)
            && head[c.len()..]
                .chars()
                .next()
                .map(|ch| !ch.is_alphanumeric())
                .unwrap_or(true)
    })
}

/// Whether a refresh's `changes` should drop a published release to stale.
/// `video_emit_changed` is passed separately because only the >0 truth of the
/// video count is emitted, not the count itself.
pub fn refresh_marks_stale(changes: &[String], video_emit_changed: bool) -> bool {
    changes
        .iter()
        .any(|c| EMITTED_TAGS.contains(&c.as_str()))
        || (changes.iter().any(|c| c == "video") && video_emit_changed)
}

/// `trust_files`: an explicit, user-initiated "read the tags" action (the
/// per-release Refresh button, or the re-read after ndisc itself wrote tags).
/// The file then wins on the curated fields. The batch library scan passes
/// `false` — it must never silently overwrite curated metadata, because the
/// DB value is frequently the deliberate one and the file tag is the retail
/// string. Disagreements come back as `RefreshResult::drift` for review.
fn refresh_release_inner(
    app: tauri::AppHandle,
    release_id: i64,
    trust_files: bool,
) -> Result<RefreshResult, String> {
    let conn = open(&app)?;
    let sql = format!(
        "SELECT {} FROM releases WHERE id = ?1",
        RELEASE_SELECT_COLS
    );
    let release: Release = conn
        .query_row(&sql, params![release_id], row_to_release)
        .map_err(|e| e.to_string())?;

    let Some(file_path) = release.file_path.as_deref() else {
        return Ok(RefreshResult {
            status: "no_path".into(),
            changes: vec![],
            drift: vec![],
        });
    };
    let path = PathBuf::from(file_path);
    if !path.exists() {
        return Ok(RefreshResult {
            status: "missing_path".into(),
            changes: vec![],
            drift: vec![],
        });
    }

    // Treat file_path as the album dir for folder-imported releases, or fall
    // back to its parent for manually-added single-file entries.
    let dir = if path.is_dir() {
        path.clone()
    } else {
        path.parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    };

    // Spans disc subfolders for a collapsed multi-disc release (parent file_path);
    // exactly the folder's own audio for a flat release.
    let audio_files = gather_release_audio(&dir);

    // A video-only release is a legitimate shape in this catalogue (a VHS rip,
    // a mix video). Bailing on "no audio" alone returned BEFORE the video
    // count, the cover lookup and everything else — so such a release was
    // never refreshed by any scan, and `video_count` stayed frozen at whatever
    // import set it. `video` is an emitted tag, so a published video release
    // could silently drift from its live event with nothing able to detect it.
    //
    // Reading tags from an empty file list simply yields an all-None DirInfo,
    // and absent tags are not drift, so the rest of the function is safe to
    // run. Bail only when the folder holds neither.
    let has_video = count_media_in_dir(&dir.to_string_lossy())
        .map(|(_, v)| v > 0)
        .unwrap_or(false);
    if refresh_has_nothing(!audio_files.is_empty(), has_video) {
        return Ok(RefreshResult {
            status: "no_audio".into(),
            changes: vec![],
            drift: vec![],
        });
    }

    let info = read_dir_tags(&audio_files);

    // Curated identity fields. On an explicit Refresh the file wins; on a
    // batch scan the DB value is kept and the disagreement is recorded instead.
    // These three are emitted tags AND the fields a user is most likely to have
    // deliberately edited (stripping a "(Deluxe Version)" suffix, fixing an
    // artist's spelling, setting the original year on a reissue), so a
    // background disk-sync overwriting them is data loss, not a sync.
    let mut drift: Vec<FieldDrift> = Vec::new();

    let r = resolve_curated_str("artist", &release.artist, info.artist.as_deref(), trust_files);
    let new_artist = r.value;
    drift.extend(r.drift);

    let r = resolve_curated_str("title", &release.title, info.title.as_deref(), trust_files);
    let new_title = r.value;
    drift.extend(r.drift);

    let r = resolve_curated_year(release.year, info.year, trust_files);
    let new_year = r.value;
    drift.extend(r.drift);

    // `format` holds two different kinds of fact. For a digital release it is
    // the codec of the files, and tracking disk is right — replacing an MP3 rip
    // with a FLAC one should update it. For a physical release it is the
    // PRESSING (`12", Ltd, Whi`, `2xLP, Album, Gat`), which is catalogue data
    // about the object, usually Discogs-enriched, and a codec describes the rip
    // sitting in the folder rather than the record on the shelf.
    //
    // beta.9 guarded title/artist/year and left this one classified as
    // disk-derived. The content audit then found 109 of 126 physical releases
    // carrying a codec where a pressing string used to be — the same silent
    // clobber, one field over. The rule is narrow and needs no new state: a
    // codec never overwrites something that is not a codec.
    let new_format_str = match (info.codec.is_some(), release.format.as_deref()) {
        (true, Some(cur)) if !looks_like_codec(cur) && !cur.trim().is_empty() => {
            // A pressing string. Keep it — and say NOTHING.
            //
            // beta.11 reported this as drift, which pushed the scan's drift
            // count from 10 to 318: a physical release's folder always holds a
            // rip, so its codec always differs from the pressing, forever. That
            // is the intended state, not a disagreement, and a count that can
            // never reach zero stops carrying information — the same reason
            // dismissals exist for title drift.
            release.format.clone()
        }
        (true, _) => Some(build_format_string(&info)),
        (false, _) => release.format.clone(),
    };
    // Two modes for label:
    //   trust_files = true  (per-release Refresh) — file tag wins, so
    //     editing the GROUPING tag and hitting Refresh propagates the change.
    //     A now-empty tag clears the DB value too.
    //   trust_files = false (batch Scan library) — only fill when the DB
    //     value is empty. Protects curated Discogs labels and prior backfills
    //     from getting clobbered by drift in local tags.
    // A Discogs-linked release forces fill-empty even in per-release Refresh:
    // Discogs owns the label (it's enrich-filled), so a local tag must never
    // overwrite/clear it — same "Discogs = canonical" rule as track/disc_total.
    // With no audio there is no tag to trust, so a typed label is kept.
    let overwrite_label =
        trust_files && release.discogs_id.is_none() && !audio_files.is_empty();
    let new_label = if overwrite_label {
        info.label.clone()
    } else {
        let current_label_empty = release
            .label
            .as_deref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if current_label_empty {
            info.label.clone().or_else(|| release.label.clone())
        } else {
            release.label.clone()
        }
    };
    let new_cover_path = find_cover_deep(&dir).or_else(|| release.cover_art_path.clone());

    // source — fill-when-empty in BOTH modes, regardless of `overwrite_label`.
    // We never overwrite a non-empty value, so a curated source URL survives a
    // rescan. This only backfills releases that have none yet — e.g. lifting a
    // Bandcamp store URL out of a file's COMMENT tag into `source`.
    //
    // notes are NOT touched by a scan. They are the published content of the
    // release's event, and a file's COMMENT tag is whatever a store or a ripper
    // left there ("Visit https://…", a download site's watermark). Copying it
    // in put that text on the relays under the owner's name — and silently,
    // because a scan does not mark a release stale. Notes are the owner's words
    // or nothing; the one useful thing in a comment, a store URL, goes to
    // `source` below.
    let new_notes = release.notes.clone();
    let new_source = if release.source.as_deref().map(str::trim).unwrap_or("").is_empty() {
        info.source_url.clone().or_else(|| release.source.clone())
    } else {
        release.source.clone()
    };

    // Present (audio files on disk) + expected (TRACKTOTAL tag, else present).
    // present vs total = how many tracks are missing locally.
    let present = (audio_files.len() as i64).min(99);
    let new_track_count = Some(present);
    // Discogs owns the canonical total once it has supplied it (the release
    // was enriched from its current link): a disk refresh must not overwrite
    // the enriched track_total with the local tag value (that's the dual-source
    // guard — Discogs = canonical, disk = present). Linked but never enriched,
    // the files decide. Present count still updates from disk; disc_total
    // isn't touched here.
    let new_track_total = resolve_track_total(
        release.track_total,
        info.track_total,
        present,
        discogs_owns_total(&conn, release.id.unwrap_or(release_id), release.discogs_id),
        !audio_files.is_empty(),
    );

    // Audio-visual presence — count recognised video files in the same dir, so
    // a Refresh (or the bulk Scan-library-changes pass) picks up videos added
    // after the initial recount. Its >0 truth IS published, so a change on a
    // published release trips publish-staleness after the write.
    // Video count spans disc subfolders too (collapsed multi-disc release).
    let new_video_count: Option<i64> = Some(
        count_media_in_dir(&dir.to_string_lossy())
            .map(|(_, v)| v)
            .unwrap_or(0),
    );

    let mut changes: Vec<String> = Vec::new();
    if new_artist != release.artist {
        changes.push("artist".into());
    }
    if new_title != release.title {
        changes.push("title".into());
    }
    if new_year != release.year {
        changes.push("year".into());
    }
    if new_format_str != release.format {
        changes.push("format".into());
    }
    if new_label != release.label {
        changes.push("label".into());
    }
    if new_notes != release.notes {
        changes.push("notes".into());
    }
    if new_source != release.source {
        changes.push("source".into());
    }
    if new_cover_path != release.cover_art_path {
        changes.push("cover_art_path".into());
    }
    if new_track_count != release.track_count {
        changes.push("tracks".into());
    }
    if new_track_total != release.track_total {
        changes.push("track_total".into());
    }
    if new_video_count != release.video_count {
        changes.push("video".into());
    }

    if changes.is_empty() {
        // Nothing written — but drift may still be non-empty, which is the
        // whole point of the scan mode: report the disagreement, apply nothing.
        return Ok(RefreshResult {
            status: if drift.is_empty() { "no_changes" } else { "drift" }.into(),
            changes,
            drift,
        });
    }

    conn.execute(
        "UPDATE releases
         SET artist = ?1,
             title = ?2,
             year = ?3,
             format = ?4,
             label = ?5,
             notes = ?6,
             source = ?7,
             cover_art_path = ?8,
             track_count = ?9,
             track_total = ?10,
             video_count = ?11,
             updated_at = strftime('%s','now')
         WHERE id = ?12",
        params![
            new_artist,
            new_title,
            new_year,
            new_format_str,
            new_label,
            new_notes,
            new_source,
            new_cover_path,
            new_track_count,
            new_track_total,
            new_video_count,
            release_id,
        ],
    )
    .map_err(|e| e.to_string())?;

    // Any field this function writes that is ALSO carried in the kind:31237
    // event makes a published release's live event stale — same invariant the
    // DB-side setters follow via mark_unpublished (see its doc comment). This
    // path used to exempt itself and check only `video`, so a disk-sync that
    // rewrote title/artist/year/format/label left the row reading "published"
    // while the relay served the old value — silent divergence with nothing in
    // the UI to show for it.
    //
    // `cover_art_path` / `track_total` are deliberately absent: neither is an
    // emitted tag (the event carries `image` = cover_art_url, and `tracks` =
    // track_count).
    let video_emit_changed = video_emit(release.video_count) != video_emit(new_video_count);
    if release.last_published_naddr.is_some()
        && refresh_marks_stale(&changes, video_emit_changed)
    {
        mark_unpublished(&conn, release_id)?;
    }

    Ok(RefreshResult {
        status: "ok".into(),
        changes,
        drift,
    })
}

// ---------------------------------------------------------------------------
// Interop: WRITE metadata back to the audio files (folder-level batch edit)
// ---------------------------------------------------------------------------
// ndisc otherwise only READS tags (read_dir_tags). This is the one path that
// mutates the files on disk. It is release-scoped: a value is written to every
// audio file in the release folder — which is exactly right because one folder
// is one release (and, for multi-disc rips, one disc), so ALBUM / DISCNUMBER /
// DISCTOTAL are uniform within it. Only the targeted tag keys are touched; all
// other items (e.g. a rip's DISCOGS_* block) are preserved. lofty (already the
// read dependency) provides the write side, so no new crate is pulled in.

// A batch of tag edits. Each field: absent (None) = leave untouched; present =
// set to that value, where an empty/whitespace string CLEARS the tag. Keys are
// chosen to mirror read_dir_tags' read priority so a write round-trips on the
// next scan (label ↔ ContentGroup/GROUPING, year ↔ RecordingDate/DATE).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEdits {
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub disc_number: Option<String>,
    #[serde(default)]
    pub disc_total: Option<String>,
}

// One planned/observed field change on one file, for the dry-run preview.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub relpath: String,
    pub field: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteTagsSummary {
    pub files_written: usize,
    pub files_unchanged: usize,
    pub files_failed: usize,
    pub errors: Vec<String>,
    // Result of the internal re-scan that syncs the DB row to the new tags.
    pub refresh: RefreshResult,
}

// Load a single release row by id (shared by the preview/write commands).
fn load_release(conn: &Connection, release_id: i64) -> Result<Release, String> {
    let sql = format!("SELECT {} FROM releases WHERE id = ?1", RELEASE_SELECT_COLS);
    conn.query_row(&sql, params![release_id], row_to_release)
        .map_err(|e| e.to_string())
}

// Enumerate the audio files of a release — the folder itself (or the parent for
// a single-file entry), spanning disc subfolders for a collapsed multi-disc
// release (see gather_release_audio). Sorted for stable ordering.
fn release_audio_files(release: &Release) -> Result<Vec<PathBuf>, String> {
    let file_path = release
        .file_path
        .as_deref()
        .ok_or_else(|| "release has no file path".to_string())?;
    let path = PathBuf::from(file_path);
    if !path.exists() {
        return Err("file path missing on disk".into());
    }
    let dir = if path.is_dir() {
        path
    } else {
        path.parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let audio = gather_release_audio(&dir);
    if audio.is_empty() {
        return Err("no audio files in directory".into());
    }
    Ok(audio)
}

// Whether any tag field is being edited at all — drives the "nothing to do"
// early-out in preview/write.
fn has_edits(e: &TagEdits) -> bool {
    e.album.is_some()
        || e.artist.is_some()
        || e.year.is_some()
        || e.label.is_some()
        || e.disc_number.is_some()
        || e.disc_total.is_some()
}

// The present edits for ONE file, resolved to (field name, tag key, value). Kept
// per-file (not global) because on a collapsed multi-disc release DISCNUMBER is
// derived from the file's disc subfolder (CD1 → 1, CD2 → 2); every other field
// is uniform across the release. Preview and write both call this, so they stay
// in lockstep.
fn edit_items_for(edits: &TagEdits, path: &Path) -> Vec<(&'static str, ItemKey, String)> {
    let mut v = Vec::new();
    if let Some(x) = &edits.album {
        v.push(("album", ItemKey::AlbumTitle, x.clone()));
    }
    if let Some(x) = &edits.artist {
        v.push(("artist", ItemKey::AlbumArtist, x.clone()));
    }
    if let Some(x) = &edits.year {
        // DATE (Vorbis) / TDRC (ID3) — the tag these files actually carry.
        v.push(("year", ItemKey::RecordingDate, x.clone()));
    }
    if let Some(x) = &edits.label {
        // GROUPING/ContentGroup — read_dir_tags' first-choice label key.
        v.push(("label", ItemKey::ContentGroup, x.clone()));
    }
    if let Some(x) = &edits.disc_number {
        // A file inside a disc subfolder takes that folder's number, so a
        // collapsed release tags each disc correctly; else the entered value.
        let dn = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .and_then(disc_no_from_dir_name)
            .map(|n| n.to_string())
            .unwrap_or_else(|| x.clone());
        v.push(("discNumber", ItemKey::DiscNumber, dn));
    }
    if let Some(x) = &edits.disc_total {
        v.push(("discTotal", ItemKey::DiscTotal, x.clone()));
    }
    v
}

// Normalise a raw tag value for comparison: trimmed, empty → None (= cleared).
fn norm_tag(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

// Apply one field to a mutable tag. Returns whether anything changed (so we can
// skip an untouched file's rewrite). Empty value removes the key.
fn set_tag_field(tag: &mut lofty::tag::Tag, key: ItemKey, value: &str) -> bool {
    let trimmed = value.trim();
    let current = tag.get_string(&key).map(str::trim);
    if trimmed.is_empty() {
        if current.is_some() {
            tag.remove_key(&key);
            return true;
        }
        return false;
    }
    if current == Some(trimmed) {
        return false;
    }
    tag.insert_text(key, trimmed.to_string());
    true
}

// The Vorbis comment name for each key this module writes.
fn vorbis_key(key: &ItemKey) -> Option<&'static str> {
    Some(match key {
        ItemKey::AlbumTitle => "ALBUM",
        ItemKey::AlbumArtist => "ALBUMARTIST",
        ItemKey::RecordingDate => "DATE",
        ItemKey::ContentGroup => "GROUPING",
        ItemKey::DiscNumber => "DISCNUMBER",
        ItemKey::DiscTotal => "DISCTOTAL",
        _ => return None,
    })
}

// FLAC: edit the Vorbis comment block directly, one named comment at a time.
//
// The generic path below round-trips the whole block through lofty's
// format-neutral `Tag`, and that conversion is not neutral for Vorbis: saving
// renames TOTALTRACKS → TRACKTOTAL and ORGANIZATION → LABEL (duplicating the
// value when both spellings exist), folds ORIGINALYEAR into ORIGINALDATE, drops
// empty comments, rewrites `01` as `1`, and adds an ENCODER comment from the
// vendor string. Found 2026-10-02 by diffing written copies against their
// originals. Touching only the named comment is what "preserving every other
// tag item" has to mean.
fn apply_edits_to_flac(
    path: &Path,
    items: &[(&'static str, ItemKey, String)],
) -> Result<bool, String> {
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut flac = FlacFile::read_from(&mut file, opts).map_err(|e| e.to_string())?;
    drop(file);
    if flac.vorbis_comments().is_none() {
        flac.set_vorbis_comments(VorbisComments::default());
    }
    let vc = flac
        .vorbis_comments_mut()
        .ok_or_else(|| "no writable tag".to_string())?;
    let mut changed = false;
    for (_field, key, val) in items {
        let name = vorbis_key(key).ok_or_else(|| format!("no Vorbis name for {key:?}"))?;
        let trimmed = val.trim();
        let current: Vec<String> = vc.get_all(name).map(|v| v.trim().to_string()).collect();
        if trimmed.is_empty() {
            if !current.is_empty() {
                let _ = vc.remove(name).count();
                changed = true;
            }
        } else if current.len() != 1 || current[0] != trimmed {
            vc.insert(name.to_string(), trimmed.to_string());
            changed = true;
        }
    }
    if changed {
        flac.save_to_path(path, WriteOptions::default())
            .map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

// Write the resolved edits into one file, preserving every other tag item.
// Returns true if the file was actually modified and saved.
fn apply_edits_to_file(
    path: &Path,
    items: &[(&'static str, ItemKey, String)],
) -> Result<bool, String> {
    let is_flac = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    if is_flac {
        return apply_edits_to_flac(path, items);
    }
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    let mut tagged = Probe::open(path)
        .map_err(|e| e.to_string())?
        .options(opts)
        .read()
        .map_err(|e| e.to_string())?;
    // Ensure there's a primary tag of the file's native type to write into.
    if tagged.primary_tag().is_none() {
        let tag_type = tagged.primary_tag_type();
        tagged.insert_tag(lofty::tag::Tag::new(tag_type));
    }
    let changed = {
        let tag = tagged
            .primary_tag_mut()
            .ok_or_else(|| "no writable tag".to_string())?;
        let mut c = false;
        for (_field, key, val) in items {
            c |= set_tag_field(tag, key.clone(), val);
        }
        c
    };
    if changed {
        tagged
            .primary_tag()
            .ok_or_else(|| "no tag to save".to_string())?
            .save_to_path(path, WriteOptions::default())
            .map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

// Dry-run: compute the exact per-file field deltas without touching any file.
// Drives the confirm dialog so a destructive write is always previewed.
#[tauri::command]
fn preview_release_tags(
    app: tauri::AppHandle,
    release_id: i64,
    edits: TagEdits,
) -> Result<Vec<FileChange>, String> {
    let conn = open(&app)?;
    let release = load_release(&conn, release_id)?;
    drop(conn);
    let files = release_audio_files(&release)?;
    if !has_edits(&edits) {
        return Ok(vec![]);
    }
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    let mut changes = Vec::new();
    for f in &files {
        let relpath = f
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let Ok(probe) = Probe::open(f) else { continue };
        let Ok(tagged) = probe.options(opts).read() else {
            continue;
        };
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
        let items = edit_items_for(&edits, f);
        for (field, key, val) in &items {
            let old = tag.and_then(|t| t.get_string(key)).and_then(norm_tag);
            let new = norm_tag(val);
            if old != new {
                changes.push(FileChange {
                    relpath: relpath.clone(),
                    field: field.to_string(),
                    old,
                    new,
                });
            }
        }
    }
    Ok(changes)
}

// Write the edits to every audio file in the release folder, then re-scan so
// the DB row reflects the new tags. Per-file errors are isolated (one locked or
// unreadable file doesn't abort the batch) and reported in the summary.
#[tauri::command]
fn write_release_tags(
    app: tauri::AppHandle,
    release_id: i64,
    edits: TagEdits,
) -> Result<WriteTagsSummary, String> {
    let conn = open(&app)?;
    let release = load_release(&conn, release_id)?;
    drop(conn);
    let files = release_audio_files(&release)?;
    if !has_edits(&edits) {
        return Ok(WriteTagsSummary {
            files_written: 0,
            files_unchanged: files.len(),
            files_failed: 0,
            errors: vec![],
            refresh: RefreshResult {
                status: "no_changes".into(),
                changes: vec![],
                drift: vec![],
            },
        });
    }

    let mut files_written = 0usize;
    let mut files_unchanged = 0usize;
    let mut files_failed = 0usize;
    let mut errors = Vec::new();
    for f in &files {
        let items = edit_items_for(&edits, f);
        match apply_edits_to_file(f, &items) {
            Ok(true) => files_written += 1,
            Ok(false) => files_unchanged += 1,
            Err(e) => {
                files_failed += 1;
                let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                errors.push(format!("{name}: {e}"));
            }
        }
    }

    if files_written > 0 {
        // A tag edit changes the release's on-wire fields (title/discs/…), so
        // drop publish markers to "needs republish" — same rule the DB-side
        // metadata setters follow via mark_unpublished.
        if let Ok(conn) = open(&app) {
            let _ = mark_unpublished(&conn, release_id);
        }
    }
    // Keep the DB disc-count column coherent with the DISCTOTAL tag we wrote.
    if let Some(dt) = &edits.disc_total {
        let parsed = dt.trim().parse::<i64>().ok().filter(|&n| n > 0);
        let _ = set_release_disc_total(app.clone(), release_id, parsed);
    }
    // Re-read the folder into the DB row (title/artist/year/label) — the same
    // path the manual Refresh button uses (file tags win).
    let refresh =
        refresh_release_inner(app, release_id, true).unwrap_or(RefreshResult {
            status: "refresh_failed".into(),
            changes: vec![],
            drift: vec![],
        });

    Ok(WriteTagsSummary {
        files_written,
        files_unchanged,
        files_failed,
        errors,
        refresh,
    })
}

/// The tag edits that bring a release's files into line with its curated DB
/// values, for the given drifting fields only (`title` / `artist` / `year`).
/// A field that is not drifting is left `None`, so its tag is never touched.
pub fn curated_edits(title: &str, artist: &str, year: Option<i32>, fields: &[String]) -> TagEdits {
    let has = |f: &str| fields.iter().any(|x| x == f);
    TagEdits {
        album: has("title").then(|| title.to_string()),
        artist: has("artist").then(|| artist.to_string()),
        year: year.filter(|_| has("year")).map(|y| y.to_string()),
        ..TagEdits::default()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteCuratedSummary {
    pub files_written: usize,
    pub files_unchanged: usize,
    pub files_failed: usize,
    pub errors: Vec<String>,
    /// Drift still present after the write, re-read from disk. Empty is the
    /// goal; anything left is a tag this write could not reach.
    pub remaining: Vec<FieldDrift>,
}

// The third outcome of a drift review: keep the curated value AND make the
// files say it. The mirror image of `write_release_tags`, and deliberately not
// a call to it:
//   - the values come from the DB row, never from the caller, so this can only
//     ever move a file TOWARDS the catalogue;
//   - it does NOT mark the release unpublished. The live event was emitted from
//     the DB row, which does not change here, so there is nothing to republish;
//   - it does not run a trust-the-file refresh. It re-reads in scan mode purely
//     to report what drift is left.
#[tauri::command]
fn write_curated_to_files(
    app: tauri::AppHandle,
    release_id: i64,
    fields: Vec<String>,
) -> Result<WriteCuratedSummary, String> {
    let conn = open(&app)?;
    let release = load_release(&conn, release_id)?;
    drop(conn);
    let files = release_audio_files(&release)?;
    let edits = curated_edits(&release.title, &release.artist, release.year, &fields);

    let mut summary = WriteCuratedSummary {
        files_written: 0,
        files_unchanged: 0,
        files_failed: 0,
        errors: Vec::new(),
        remaining: Vec::new(),
    };
    if has_edits(&edits) {
        for f in &files {
            let items = edit_items_for(&edits, f);
            match apply_edits_to_file(f, &items) {
                Ok(true) => summary.files_written += 1,
                Ok(false) => summary.files_unchanged += 1,
                Err(e) => {
                    summary.files_failed += 1;
                    let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                    summary.errors.push(format!("{name}: {e}"));
                }
            }
        }
    } else {
        summary.files_unchanged = files.len();
    }
    summary.remaining = refresh_release_inner(app, release_id, false)?.drift;
    Ok(summary)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OrphanInfo {
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub file_path: String,
}

/// A release whose curated fields disagree with its files. Surfaced by the
/// batch scan, never applied by it.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseDrift {
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub fields: Vec<FieldDrift>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryScanSummary {
    pub scanned: usize,
    pub refreshed: usize,
    /// Releases where a curated field disagrees with the file tag. Nothing was
    /// written for these — they are for the user to review and apply.
    pub drifted: usize,
    pub drifts: Vec<ReleaseDrift>,
    pub no_changes: usize,
    pub orphaned: usize,
    pub no_audio: usize,
    pub no_path: usize,
    pub orphans: Vec<OrphanInfo>,
    /// Releases under a library root whose folder isn't there (an unmounted
    /// drive). Not read and NOT orphans: with the drive back they are fine,
    /// and an orphan offers Delete.
    pub unmounted: usize,
    /// `unmounted`, by root name.
    pub unmounted_by_root: BTreeMap<String, usize>,
    pub errors: Vec<String>,
}

// The three library walks — discover, refresh, and the two together — read
// tags from every file under the library root. As plain `#[tauri::command] fn`
// they ran on the main thread, so for the length of the walk the window could
// not answer the compositor: on a cold file cache (the first scan after a
// reboot) GNOME on Wayland offered to force-quit a perfectly healthy app, and
// the progress events they emit had nothing to paint them. Each is now an
// async command that runs its `*_blocking` body on the blocking pool; the
// bodies are unchanged.
#[tauri::command]
async fn scan_library_changes(app: tauri::AppHandle) -> Result<LibraryScanSummary, String> {
    tauri::async_runtime::spawn_blocking(move || scan_library_changes_blocking(app))
        .await
        .map_err(|e| e.to_string())?
}

fn scan_library_changes_blocking(
    app: tauri::AppHandle,
) -> Result<LibraryScanSummary, String> {
    // Pull all releases that have a file_path. Physical releases without a
    // path are excluded — there's nothing on disk to scan against. Fetch
    // artist/title up front so we can surface orphan details without a
    // second DB round-trip per orphan.
    let candidates: Vec<(i64, String, String, String)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, file_path
                 FROM releases
                 WHERE file_path IS NOT NULL AND file_path <> ''
                 ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    // Library roots whose folder isn't there. A release under one is skipped,
    // not read as an orphan (library-roots design § 5).
    let roots = discovery_roots(&app);
    let missing: Vec<&LibraryRoot> = roots
        .iter()
        .filter(|r| !Path::new(r.path.trim()).is_dir())
        .collect();

    let total = candidates.len();
    let mut summary = LibraryScanSummary {
        scanned: total,
        refreshed: 0,
        drifted: 0,
        drifts: Vec::new(),
        no_changes: 0,
        orphaned: 0,
        no_audio: 0,
        no_path: 0,
        orphans: Vec::new(),
        unmounted: 0,
        unmounted_by_root: BTreeMap::new(),
        errors: Vec::new(),
    };
    let _ = app.emit("scan:started", total);

    for (i, (release_id, artist, title, file_path)) in candidates.iter().enumerate() {
        let _ = app.emit(
            "scan:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: file_path.clone(),
            },
        );

        if !missing.is_empty() {
            if let Some(root) = root_for_path(&roots, file_path) {
                if missing.iter().any(|m| m.name == root.name && m.path == root.path) {
                    summary.unmounted += 1;
                    *summary.unmounted_by_root.entry(root.name.clone()).or_default() += 1;
                    continue;
                }
            }
        }

        match refresh_release_inner(app.clone(), *release_id, false) {
            Ok(result) => {
                if !result.drift.is_empty() {
                    summary.drifted += 1;
                    summary.drifts.push(ReleaseDrift {
                        id: *release_id,
                        artist: artist.clone(),
                        title: title.clone(),
                        fields: result.drift.clone(),
                    });
                }
                match result.status.as_str() {
                "ok" => summary.refreshed += 1,
                // Drift-only: nothing was written, so it is not a refresh —
                // but it is not "unchanged" either, because there IS something
                // for the user to look at. Counted only in `drifted`, so the
                // buckets partition: refreshed + drifted + no_changes +
                // orphaned + no_audio + no_path + unmounted == scanned.
                "drift" => {}
                "no_changes" => summary.no_changes += 1,
                "missing_path" => {
                    summary.orphaned += 1;
                    summary.orphans.push(OrphanInfo {
                        id: *release_id,
                        artist: artist.clone(),
                        title: title.clone(),
                        file_path: file_path.clone(),
                    });
                }
                "no_audio" => summary.no_audio += 1,
                "no_path" => summary.no_path += 1,
                _ => {}
                }
            }
            Err(e) => summary
                .errors
                .push(format!("release {}: {}", release_id, e)),
        }
    }

    Ok(summary)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootScan {
    pub name: String,
    pub path: String,
    pub primary: bool,
    /// The folder isn't there (a drive not mounted?). Nothing was imported
    /// from it, and its releases were not read (`unmounted`), so none of them
    /// is reported as an orphan.
    pub missing: bool,
    /// Releases under this root left unread because its folder is missing.
    pub unmounted: usize,
    pub imported: usize,
    pub skipped: usize,
    pub ignored: usize,
    /// New releases filed into the root's collection.
    pub filed: usize,
    pub collection: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryReconcileSummary {
    /// The primary root that was reconciled against (resolved from config or
    /// derived). `roots` has every root, this one first.
    pub root: String,
    pub roots: Vec<RootScan>,
    // Discovery phase (import_directory) — new album folders found on disk.
    pub imported: usize,
    pub skipped: usize,
    /// Folders on disk held back by `merged_paths` (see `list_merged_paths`).
    pub ignored: usize,
    // Refresh phase (scan_library_changes) — existing releases re-read.
    pub refreshed: usize,
    /// Curated fields disagreeing with disk. Reported, never applied.
    pub drifted: usize,
    pub drifts: Vec<ReleaseDrift>,
    pub no_changes: usize,
    pub orphaned: usize,
    pub no_audio: usize,
    pub orphans: Vec<OrphanInfo>,
    /// Releases under a missing root, left unread (see `RootScan.unmounted`).
    pub unmounted: usize,
    pub errors: Vec<String>,
    /// Unix seconds this reconcile completed (also persisted to config).
    pub scanned_at: i64,
}

/// One-click library reconcile: discover new album folders under `root`
/// (idempotent — `import_directory` skips paths already in the DB) then refresh
/// every release with a path against disk (`scan_library_changes` — recount
/// tracks/videos, backfill empty label/notes/source, flag orphans). Persists
/// the resolved root + completion time + orphan count so the library summary
/// can show a "last scanned" readout without re-walking the disk. `root`
/// defaults to the derived common prefix of all local releases.
#[tauri::command]
async fn reconcile_library(
    app: tauri::AppHandle,
    root: Option<String>,
) -> Result<LibraryReconcileSummary, String> {
    tauri::async_runtime::spawn_blocking(move || reconcile_library_blocking(app, root))
        .await
        .map_err(|e| e.to_string())?
}

fn reconcile_library_blocking(
    app: tauri::AppHandle,
    root: Option<String>,
) -> Result<LibraryReconcileSummary, String> {
    let root = match root {
        Some(r) if !r.trim().is_empty() => r.trim().to_owned(),
        _ => library_root(&app)?,
    };

    let _ = app.emit("reconcile:phase", "discover");
    // The primary is an error if it's missing, as before. Extra roots from
    // roots.json are reported and skipped when missing, so an unmounted mixes
    // drive never stops the main library from scanning.
    let import = import_directory_blocking(app.clone(), root.clone())?;
    let mut roots_scanned: Vec<RootScan> = Vec::new();
    let all_roots = discovery_roots_from(Some(&root), &load_suite_roots());
    let mut extra_errors: Vec<String> = Vec::new();
    let (mut imported, mut skipped, mut ignored) = (import.imported, import.skipped, import.ignored);
    if let Some(p) = all_roots.first() {
        roots_scanned.push(RootScan {
            name: p.name.clone(),
            path: p.path.clone(),
            primary: true,
            missing: false,
            imported: import.imported,
            skipped: import.skipped,
            ignored: import.ignored,
            filed: import.filed,
            unmounted: 0,
            collection: p.collection.clone(),
        });
    }
    for r in all_roots.iter().skip(1) {
        let mut row = RootScan {
            name: r.name.clone(),
            path: r.path.clone(),
            primary: false,
            missing: false,
            imported: 0,
            skipped: 0,
            ignored: 0,
            filed: 0,
            unmounted: 0,
            collection: r.collection.clone(),
        };
        if !Path::new(r.path.trim()).is_dir() {
            // Reported by `missing` (and the UI's "not mounted" chip), not as
            // an error: an unmounted drive is a state, not a failure.
            row.missing = true;
        } else {
            match import_directory_blocking(app.clone(), r.path.clone()) {
                Ok(s) => {
                    row.imported = s.imported;
                    row.skipped = s.skipped;
                    row.ignored = s.ignored;
                    row.filed = s.filed;
                    imported += s.imported;
                    skipped += s.skipped;
                    ignored += s.ignored;
                    extra_errors.extend(s.errors);
                }
                Err(e) => extra_errors.push(format!("library root {}: {e}", r.name)),
            }
        }
        roots_scanned.push(row);
    }
    let _ = app.emit("reconcile:phase", "refresh");
    let scan = scan_library_changes_blocking(app.clone())?;
    for row in roots_scanned.iter_mut() {
        row.unmounted = scan.unmounted_by_root.get(&row.name).copied().unwrap_or(0);
    }
    // New releases may have been filed into a locked collection.
    refresh_suite_manifests(&app);

    let scanned_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut errors = import.errors;
    errors.extend(extra_errors);
    errors.extend(scan.errors);

    write_config_patch(
        &app,
        &[
            ("libraryRoot", serde_json::Value::String(root.clone())),
            ("lastScannedAt", serde_json::json!(scanned_at)),
            ("lastOrphaned", serde_json::json!(scan.orphaned)),
        ],
    )?;

    Ok(LibraryReconcileSummary {
        root,
        roots: roots_scanned,
        imported,
        skipped,
        ignored,
        refreshed: scan.refreshed,
        drifted: scan.drifted,
        drifts: scan.drifts,
        no_changes: scan.no_changes,
        orphaned: scan.orphaned,
        no_audio: scan.no_audio,
        orphans: scan.orphans,
        unmounted: scan.unmounted,
        errors,
        scanned_at,
    })
}

/// The effective reconcile root (configured or derived), or None if neither
/// exists yet. Lets the frontend show the current root and prefill the picker.
#[tauri::command]
fn get_library_root(app: tauri::AppHandle) -> Result<Option<String>, String> {
    Ok(library_root(&app).ok())
}

/// Persist an explicit library root (the "Set library folder…" action).
#[tauri::command]
fn set_library_root(app: tauri::AppHandle, root: String) -> Result<(), String> {
    let trimmed = root.trim();
    if trimmed.is_empty() {
        return Err("empty library root".into());
    }
    write_config_patch(
        &app,
        &[(
            "libraryRoot",
            serde_json::Value::String(trimmed.to_owned()),
        )],
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySummary {
    pub releases: i64,
    /// Sum of present track counts (local audio files across the library).
    pub tracks: i64,
    /// Releases missing tracks locally (present < expected TRACKTOTAL), less
    /// the mixes that are whole in one or a few files.
    pub incomplete: i64,
    /// Releases with at least one recognised video file.
    pub videos: i64,
    /// Orphan count from the last reconcile (path went missing on disk).
    pub orphaned: i64,
    pub last_scanned_at: Option<i64>,
    pub library_root: Option<String>,
}

// ---------------------------------------------------------------------------
// Published manifest — the suite's cross-app bridge
// ---------------------------------------------------------------------------
//
// ndisc is the only app that knows what has been published to Nostr. Other suite
// apps sometimes need that fact — ntree, for instance, wants to sample only the
// released library. Rather than have them read ndisc's SQLite (which would
// couple them to this schema AND this file's location), ndisc EXPORTS a small
// manifest to a suite-shared path and they read that.
//
// This is the "option B, shared manifest" direction already chosen for the
// suite's terrain/roots model. The manifest is derived and disposable: safe to
// regenerate at any time, and nothing breaks if it is absent.

/// Where suite apps look for cross-app state. Deliberately NOT ndisc's own
/// app-data dir — this is shared, not private.
fn suite_shared_dir() -> Result<PathBuf, String> {
    // Deliberately OUTSIDE each app's private data dir — the whole point is that
    // the other suite apps can read it, so every app must resolve this the same
    // way. Linux is unchanged (existing installs depend on the path); macOS gets
    // the same location because nothing there uses it yet, so there is nothing
    // to migrate and consistency beats platform idiom. Windows uses LOCALAPPDATA
    // rather than APPDATA on purpose: everything here is MACHINE-specific
    // (roots.json points at local library paths), so it must not roam.
    #[cfg(windows)]
    {
        let base =
            std::env::var("LOCALAPPDATA").map_err(|e| format!("LOCALAPPDATA: {e}"))?;
        Ok(PathBuf::from(base).join("ndisc-suite"))
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var("HOME").map_err(|e| format!("HOME: {e}"))?;
        Ok(PathBuf::from(home).join(".local/share/ndisc-suite"))
    }
}

/// Write a shared file so that another app reading it sees the old one or the
/// new one, never half of each: beside it first, then moved over it.
fn write_whole(path: &std::path::Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("write {}: {e}", path.display())
        })
}

// The WHOLE catalogue (not just published), with the local metadata other suite
// apps need to enrich their own view of the same files — currently label +
// catalog, joined by `dir`. Deliberately a SIBLING of published.json rather than
// an extension of it: published.json means "what ndisc has published" and ntree
// scopes its released filter to it, so it must never gain unpublished rows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueRelease {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// Absolute path of the release folder on disk — the join key for consumers
    /// on this machine. It means nothing on another: see `root` and `relpath`.
    pub dir: String,
    /// The named library folder holding it, a key of the manifest's `roots`,
    /// and the folder inside that, with `/` between its parts on every system.
    /// Another device finds the release by these, under its own idea of where
    /// `root` is. Both omitted for a folder outside every library folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relpath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    pub label: Option<String>,
    pub catalog: Option<String>,
    /// In a locked collection: ndisc refuses to publish it, and suite apps
    /// that publish derived media (ntree's clips) must refuse too. Omitted
    /// when false, so older readers see the same file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// The collections holding it, as ids into the manifest's `collections`
    /// and in that order. Omitted when unfiled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<i64>,
    /// Folders of other copies merged into this release and left on disk
    /// (ndisc 0.29.0), such as an Apple Music copy of a Bandcamp album. A
    /// player that lists folders shows them as part of this one. Omitted when
    /// there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merged_folders: Vec<CatalogueFolder>,
}

/// A folder named as a release's own is: see `CatalogueRelease`.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueFolder {
    pub dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relpath: Option<String>,
}

/// A collection as other suite apps see it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueCollection {
    pub id: i64,
    pub name: String,
    /// `#rrggbb`. Omitted when the collection has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Whose catalogue a file is, and how recent. `id` is the same in every copy of
/// one discography and different in any other; release and collection ids mean
/// something only together with it. Of two files with the same `id`, the larger
/// `changedAt` is the newer. `generatedAt` can't say that: it moves every time
/// the file is written, as when ndisc merely starts on a backup.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscographyMark {
    pub id: String,
    pub changed_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueManifest {
    pub version: u32,
    pub generated_at: i64,
    pub discography: DiscographyMark,
    pub library_root: Option<String>,
    /// Every library root by name (roots.json name, or `music`) → path. The
    /// primary is also `libraryRoot`, kept for older readers.
    pub roots: BTreeMap<String, String>,
    /// ndisc's collections in their own order, retired ones left out. Always
    /// present, so a reader can tell "no collections" from an older ndisc.
    pub collections: Vec<CatalogueCollection>,
    pub releases: Vec<CatalogueRelease>,
    /// Releases with no folder, such as a record never ripped (ndisc 0.28.0).
    /// Apart from `releases`, whose readers join every row by `dir`; here that
    /// is an empty string. Omitted when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub without_folder: Vec<CatalogueRelease>,
}

/// One release's cover mark, as ndisc's own cover grids draw it: the medium
/// ring, the source dot (colour, or none for grey; faded when the source gave
/// only part of the digital copy) and the genre dots. Computed by ndisc's
/// frontend, which holds the source colours (they live in its local storage,
/// not the database) and the rules that combine them, so a reader drawing the
/// same mark can't drift from ndisc's.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CoverMark {
    /// The release folder: the join key, as in catalogue.json.
    pub dir: String,
    pub physical: bool,
    /// CSS colour of the source dot; None draws it grey.
    pub color: Option<String>,
    pub partial: bool,
    /// The mark's hover text: what you have, and where it came from.
    pub have: String,
    pub source: String,
    /// Up to five genre slugs, in ndisc's order (`--c-g-<slug>` colours them).
    pub genres: Vec<String>,
    /// One dot per source, in order (version 2). `color`/`partial` above are
    /// the first of these, kept for readers of version 1.
    #[serde(default)]
    pub sources: Vec<MarkSource>,
}

/// One source dot of a cover mark.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MarkSource {
    pub name: Option<String>,
    pub color: Option<String>,
    pub partial: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CoverMarksFile {
    version: u32,
    generated_at: i64,
    releases: Vec<CoverMark>,
}

/// Write `cover-marks.json` to the suite directory, for players and readers
/// that draw ndisc's cover marks (nplay). Rewritten only when a mark changed,
/// so a reload that changes nothing doesn't touch the file. Returns whether it
/// was written.
#[tauri::command]
fn write_cover_marks(mut marks: Vec<CoverMark>) -> Result<bool, String> {
    marks.sort_by(|a, b| a.dir.cmp(&b.dir));
    let dir = suite_shared_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join("cover-marks.json");
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(old) = serde_json::from_str::<CoverMarksFile>(&raw) {
            if old.releases == marks {
                return Ok(false);
            }
        }
    }
    let file = CoverMarksFile {
        // 2: each mark carries `sources` (every dot), not just the first.
        version: 2,
        generated_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        releases: marks,
    };
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    write_whole(&path, &json)?;
    Ok(true)
}

/// `dir` as the named folder it is in and the path inside that, or None outside
/// every one. The path is as written, with `/` between its parts.
fn place_in_roots(roots: &[LibraryRoot], dir: &str) -> Option<(String, String)> {
    let root = root_for_path(roots, dir)?;
    let inside = Path::new(dir).strip_prefix(Path::new(root.path.trim())).ok()?;
    let parts: Vec<_> = inside.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    Some((root.name.clone(), parts.join("/")))
}

/// The discography's own mark (see `DiscographyMark`), with its date moved to
/// `now` if what the catalogue says has changed since the last time. Where the
/// library is on this machine isn't part of that: a copy on another computer
/// says the same thing.
fn discography_mark(
    conn: &Connection,
    collections: &[CatalogueCollection],
    releases: &[CatalogueRelease],
    now: i64,
) -> Result<DiscographyMark, String> {
    let said: Vec<_> = releases
        .iter()
        .map(|r| {
            let place = match (&r.root, &r.relpath) {
                (Some(root), Some(rel)) => (root.as_str(), rel.as_str()),
                _ => ("", r.dir.as_str()),
            };
            let about = (&r.artist, &r.title, r.year, &r.label, &r.catalog);
            (r.id, about, place, r.locked, &r.collections)
        })
        .collect();
    let content = blossom::sha256_hex(
        &serde_json::to_vec(&(collections, said)).map_err(|e| e.to_string())?,
    );
    conn.execute(
        "INSERT OR IGNORE INTO discography (id, uid) VALUES (1, lower(hex(randomblob(16))))",
        [],
    )
    .map_err(|e| e.to_string())?;
    // Later than the last date even if the clock was put back.
    conn.execute(
        "UPDATE discography SET content = ?1, changed_at = MAX(?2, changed_at + 1)
          WHERE id = 1 AND content <> ?1",
        params![content, now],
    )
    .map_err(|e| e.to_string())?;
    conn.query_row("SELECT uid, changed_at FROM discography WHERE id = 1", [], |r| {
        Ok(DiscographyMark { id: r.get(0)?, changed_at: r.get(1)? })
    })
    .map_err(|e| e.to_string())
}

/// The folders merged into each release and still on disk as far as ndisc
/// knows. Not one that a release has as its own.
fn merged_folders(
    conn: &Connection,
    roots: &[LibraryRoot],
) -> Result<HashMap<i64, Vec<CatalogueFolder>>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT survivor_id, path FROM merged_paths
              WHERE trashed = 0 AND survivor_id IS NOT NULL AND TRIM(path) <> ''
                AND path NOT IN (SELECT file_path FROM releases WHERE file_path IS NOT NULL)
              ORDER BY path",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut out: HashMap<i64, Vec<CatalogueFolder>> = HashMap::new();
    for row in rows {
        let (id, dir) = row.map_err(|e| e.to_string())?;
        let (root, relpath) = place_in_roots(roots, &dir).unzip();
        out.entry(id).or_default().push(CatalogueFolder { dir, root, relpath });
    }
    Ok(out)
}

/// What was merged into `from` belongs to `to`, now that `from` is a copy of it.
fn pass_on_merged(conn: &Connection, from: i64, to: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE merged_paths SET survivor_id = ?2 WHERE survivor_id = ?1",
        params![from, to],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Write `catalogue.json` beside `published.json`: every release that has a
/// folder on disk (the join key), and apart from them those that have none.
/// label/catalog are null when unset. Returns how many have a folder.
fn write_catalogue_manifest(
    conn: &rusqlite::Connection,
    dir: &std::path::Path,
    library_root: Option<String>,
    roots: &[LibraryRoot],
) -> Result<usize, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, artist, title,
                    CASE WHEN TRIM(COALESCE(file_path,'')) = '' THEN '' ELSE file_path END,
                    NULLIF(TRIM(COALESCE(label,'')),''),
                    NULLIF(TRIM(COALESCE(catalog_number,'')),''),
                    CASE WHEN typeof(year) = 'integer' THEN year END
               FROM releases
              ORDER BY artist, title, id",
        )
        .map_err(|e| e.to_string())?;
    let locked: HashSet<i64> = publish_locks(conn, None)?
        .into_iter()
        .map(|l| l.release_id)
        .collect();
    let collections = collections_list(conn, false)?;
    let mut filed: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT release_id FROM release_collections WHERE collection_id = ?1")
            .map_err(|e| e.to_string())?;
        for c in &collections {
            let ids = stmt
                .query_map(params![c.id], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            for id in ids {
                filed.entry(id.map_err(|e| e.to_string())?).or_default().push(c.id);
            }
        }
    }
    let merged = merged_folders(conn, roots)?;
    let rows = stmt
        .query_map([], |r| {
            let id: i64 = r.get(0)?;
            let dir: String = r.get(3)?;
            let (root, relpath) = place_in_roots(roots, &dir).unzip();
            Ok(CatalogueRelease {
                id,
                artist: r.get(1)?,
                title: r.get(2)?,
                dir,
                root,
                relpath,
                year: r.get(6)?,
                label: r.get(4)?,
                catalog: r.get(5)?,
                locked: locked.contains(&id),
                collections: filed.get(&id).cloned().unwrap_or_default(),
                merged_folders: merged.get(&id).cloned().unwrap_or_default(),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut releases = Vec::new();
    for row in rows {
        releases.push(row.map_err(|e| e.to_string())?);
    }
    let collections: Vec<CatalogueCollection> = collections
        .into_iter()
        .map(|c| CatalogueCollection { id: c.id, name: c.name, color: c.color })
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let discography = discography_mark(conn, &collections, &releases, now)?;
    let (releases, without_folder): (Vec<_>, Vec<_>) =
        releases.into_iter().partition(|r| !r.dir.is_empty());
    let manifest = CatalogueManifest {
        // 2: releases carry `locked`. A reader must not take a missing flag in
        // a version-1 file to mean "not locked". `collections` came later and
        // is additive: its presence is the test for it. So are `discography`,
        // and a release's `root`, `relpath`, `year` and `mergedFolders`.
        version: 2,
        generated_at: now,
        discography,
        library_root,
        roots: roots
            .iter()
            .map(|r| (r.name.clone(), r.path.clone()))
            .collect(),
        collections,
        releases,
        without_folder,
    };
    let path = dir.join("catalogue.json");
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_whole(&path, &json)?;
    Ok(manifest.releases.len())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestTrack {
    /// Source audio file path relative to the release `dir`.
    pub relpath: String,
    pub title: Option<String>,
    /// Track number within its disc, as a string (wire form). None when unknown.
    pub track: Option<String>,
    /// Disc number; None (or "1") for single-disc releases.
    pub disc: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestRelease {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// Absolute path of the release folder on disk.
    pub dir: String,
    /// Authoritative NIP-19 `naddr` for this release's kind:31237 event, stored
    /// at publish time (`last_published_naddr`). Materialises the coordinate so a
    /// clip's `a`-ref resolves relay -> folder without re-deriving the d-tag.
    /// None on rows published before the column existed — "Reconcile relays"
    /// backfills them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub naddr: Option<String>,
    /// Track-level join data `{relpath,title,track,disc}` for the clip.v1
    /// reconcile. EMPTY for now: ndisc persists no tracklist (only track COUNTS;
    /// the Discogs tracklist is fetched transiently) — see `write_published_manifest`
    /// and clip-mapping-design-2026-07-17.md §2. Populating it needs a source
    /// decision (walk the release folder at export, or hand off ntree's scan).
    /// Consumers MUST read an absent/empty `tracks` as "not yet indexed", never
    /// "zero tracks".
    pub tracks: Vec<ManifestTrack>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedManifest {
    pub version: u32,
    pub generated_at: i64,
    /// Publisher pubkey (hex). Consumers build the release coordinate
    /// `31237:<ndiscPubkey>:disco-vault:<id>` and filter their own clips with it,
    /// instead of hard-coding the author key. None when no identity is stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ndisc_pubkey: Option<String>,
    pub library_root: Option<String>,
    pub releases: Vec<ManifestRelease>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSummary {
    pub path: String,
    pub releases: usize,
    /// Published, but with no folder on disk — a consumer cannot act on these,
    /// so they are counted rather than silently dropped.
    pub without_path: usize,
}

/// Build + write `published.json` (and refresh the sibling `catalogue.json`) to
/// the suite-shared dir. Read-only against the library. Extracted from the
/// #[tauri::command] so the auto-export hooks on publish/unpublish can keep the
/// manifest in step with publish state without a manual button press.
fn write_published_manifest(app: &tauri::AppHandle) -> Result<ManifestSummary, String> {
    let conn = open(app)?;

    // ndiscPubkey — the author key consumers use to build the release coordinate
    // and to filter their own clips. Best-effort: None when no identity is stored
    // (a keyless export is still a valid manifest, just without the coordinate key).
    let ndisc_pubkey = load_nsec()
        .ok()
        .flatten()
        .and_then(|nsec| keys_from_nsec(&nsec).ok())
        .map(|keys| keys.public_key().to_string());

    let mut stmt = conn
        .prepare(
            "SELECT id, artist, title, file_path, last_published_naddr
               FROM releases
              WHERE publish_state = 'published'
              ORDER BY artist, title",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut releases = Vec::new();
    let mut without_path = 0usize;
    for row in rows {
        let (id, artist, title, dir, naddr) = row.map_err(|e| e.to_string())?;
        match dir {
            Some(d) if !d.trim().is_empty() => releases.push(ManifestRelease {
                id,
                artist,
                title,
                dir: d,
                naddr,
                // See the struct doc: ndisc has no per-track data to populate yet.
                tracks: Vec::new(),
            }),
            _ => without_path += 1,
        }
    }

    let library_root = get_library_root(app.clone()).ok().flatten();
    let manifest = PublishedManifest {
        version: 2,
        generated_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        ndisc_pubkey,
        library_root: library_root.clone(),
        releases,
    };

    let dir = suite_shared_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join("published.json");
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_whole(&path, &json)?;

    // Refresh the sibling catalogue export in the same action, so the two suite
    // manifests never drift apart. Consumers: nplay (label filter).
    write_catalogue_manifest(&conn, &dir, library_root, &discovery_roots(&app))?;

    Ok(ManifestSummary {
        path: path.to_string_lossy().to_string(),
        releases: manifest.releases.len(),
        without_path,
    })
}

/// Write the Nostr-published releases that have a folder on disk to the
/// suite-shared manifest. Read-only against the library. Thin wrapper over
/// `write_published_manifest` for the manual "Export published manifest" action.
#[tauri::command]
fn export_published_manifest(app: tauri::AppHandle) -> Result<ManifestSummary, String> {
    write_published_manifest(&app)
}

/// Passive library readout for the header: cheap live SQL for
/// releases/tracks/incomplete/videos, plus orphan count + last-scanned time
/// carried from the last reconcile (so we never re-walk the disk just to
/// render the summary line).
/// Decrement the persisted orphan snapshot by one — called when an orphan is
/// resolved (relocated or deleted) OUTSIDE a full reconcile. `orphaned` is the
/// one header stat that isn't a live COUNT(*) (recomputing it means stat-ing
/// every release's folder, which is exactly the per-render filesystem cost we
/// don't want), so it's a cached snapshot the resolution actions must keep in
/// step. Clamped at 0; a full reconcile still rewrites the authoritative value.
#[tauri::command]
fn decrement_orphaned(app: tauri::AppHandle) -> Result<i64, String> {
    let cur = read_config(&app)
        .get("lastOrphaned")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let next = (cur - 1).max(0);
    write_config_patch(&app, &[("lastOrphaned", serde_json::json!(next))])?;
    Ok(next)
}

#[tauri::command]
async fn get_library_summary(
    app: tauri::AppHandle,
    collection_id: Option<i64>,
) -> Result<LibrarySummary, String> {
    tauri::async_runtime::spawn_blocking(move || library_summary_blocking(app, collection_id))
        .await
        .map_err(|e| e.to_string())?
}

/// Ids of the releases with fewer files here than tracks expected, less the
/// mixes that are all here (see `mixes`). Videos count as well as audio: Discogs
/// lists the videos of an enhanced CD or a CD + DVD among the tracks.
fn incomplete_ids(conn: &Connection, collection_id: Option<i64>) -> rusqlite::Result<Vec<i64>> {
    let mixes = mixes::whole_mixes(conn)?;
    let mut stmt = conn.prepare(&scoped_sql(
        "SELECT id FROM releases \
         WHERE track_count IS NOT NULL AND track_total IS NOT NULL \
           AND track_count + COALESCE(video_count, 0) < track_total",
        collection_id,
    ))?;
    let ids = stmt
        .query_map(params![collection_id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids.into_iter().filter(|id| !mixes.contains_key(id)).collect())
}

// Off the main thread: finding the whole mixes reads some folders.
fn library_summary_blocking(
    app: tauri::AppHandle,
    collection_id: Option<i64>,
) -> Result<LibrarySummary, String> {
    let conn = open(&app)?;
    // Counts narrow to the open collection; orphaned + last-scanned are about
    // the library folder, not the catalogue, so they stay whole.
    let scalar = |sql: &str| -> Result<i64, String> {
        conn.query_row(&scoped_sql(sql, collection_id), params![collection_id], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())
    };
    let releases = scalar("SELECT COUNT(*) FROM releases")?;
    let tracks = scalar("SELECT COALESCE(SUM(track_count), 0) FROM releases")?;
    let incomplete = incomplete_ids(&conn, collection_id)
        .map_err(|e| e.to_string())?
        .len() as i64;
    let videos = scalar(
        "SELECT COUNT(*) FROM releases WHERE video_count IS NOT NULL AND video_count > 0",
    )?;

    let m = read_config(&app);
    let orphaned = m.get("lastOrphaned").and_then(|v| v.as_i64()).unwrap_or(0);
    let last_scanned_at = m.get("lastScannedAt").and_then(|v| v.as_i64());
    let library_root = m
        .get("libraryRoot")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| library_root(&app).ok());

    Ok(LibrarySummary {
        releases,
        tracks,
        incomplete,
        videos,
        orphaned,
        last_scanned_at,
        library_root,
    })
}

/// Advisory sanity notes about a folder being linked to a release. Deliberately
/// ADVISORY — odd layouts are legitimate (a release really can live outside the
/// main root), so nothing here refuses anything; it only says what looks off.
/// Exists because a row once ended up pointing at `$HOME`, which then made
/// "sync cover to disk" want to write a cover.jpg into the home directory.
#[tauri::command]
fn inspect_release_path(
    app: tauri::AppHandle,
    path: String,
    release_id: Option<i64>,
) -> Result<Vec<String>, String> {
    let mut notes: Vec<String> = Vec::new();
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(notes);
    }
    let p = PathBuf::from(trimmed);
    if !p.is_dir() {
        notes.push("that path is not a directory".into());
        return Ok(notes);
    }
    // A home directory is essentially never a release folder, and it's the
    // specific mistake that motivated this check.
    if let Ok(home) = std::env::var("HOME") {
        if p == PathBuf::from(&home) {
            notes.push("that is your home directory, not a release folder".into());
        }
    }
    let roots = discovery_roots(&app);
    if !roots.is_empty() && root_for_path(&roots, trimmed).is_none() {
        let names: Vec<&str> = roots.iter().map(|r| r.path.as_str()).collect();
        if names.len() == 1 {
            notes.push(format!("outside the library root ({})", names[0]));
        } else {
            notes.push(format!("outside the library roots ({})", names.join(", ")));
        }
    }
    let media = std::fs::read_dir(&p)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    let q = e.path();
                    q.is_file() && (is_audio(&q) || is_video(&q))
                })
                .count()
        })
        .unwrap_or(0);
    if media == 0 {
        notes.push("no audio or video files directly in this folder".into());
    }
    let conn = open(&app)?;
    if let Some(u) = folder_users(&conn, &p, release_id)?.iter().find(|u| u.same) {
        notes.push(format!("already linked to \"{} — {}\"", u.artist, u.title));
    }
    Ok(notes)
}

/// Point a release at a cover image anywhere on disk.
///
/// Every other way `cover_art_path` gets set derives it from the release's own
/// folder: *Match local covers* and *Extract embedded artwork* both write
/// there, a refresh reads `find_cover_deep` over it, and the published-cover
/// download lands in it. That is right while the audio tree is ours to write
/// to. It is wrong when the library belongs to another application or sits on
/// removable media and its covers are kept in a directory of their own —
/// ndisc can *read* such a path happily, but until now had no way to create
/// one, so a cover placed there by hand was invisible.
///
/// Nothing is copied or moved: the file stays where it is and the release
/// points at it. The release is NOT marked stale, because the published event
/// carries `cover_art_url` — a local path is invisible to a relay.
#[tauri::command]
fn set_cover_art_path(
    app: tauri::AppHandle,
    release_id: i64,
    path: String,
) -> Result<String, String> {
    let trimmed = path.trim().to_owned();
    if trimmed.is_empty() {
        return Err("empty path".into());
    }
    let file = Path::new(&trimmed);
    if !file.is_file() {
        return Err(format!("not a file: {trimmed}"));
    }
    if !is_image_ext(file) {
        return Err(format!(
            "not a cover image: {trimmed} (expected one of {})",
            COVER_IMAGE_EXTS.join(", ")
        ));
    }
    let conn = open(&app)?;
    let changed = conn
        .execute(
            "UPDATE releases
             SET cover_art_path = ?1, updated_at = strftime('%s','now')
             WHERE id = ?2",
            params![trimmed, release_id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no release with id {release_id}"));
    }
    Ok(trimmed)
}

#[tauri::command]
fn update_release_path(
    app: tauri::AppHandle,
    release_id: i64,
    new_path: String,
) -> Result<RefreshResult, String> {
    let trimmed = new_path.trim().to_owned();
    if trimmed.is_empty() {
        return Err("empty path".into());
    }
    {
        let conn = open(&app)?;
        conn.execute(
            "UPDATE releases
             SET file_path = ?1, updated_at = strftime('%s','now')
             WHERE id = ?2",
            params![trimmed, release_id],
        )
        .map_err(|e| e.to_string())?;
    }
    refresh_release(app, release_id)
}

/// Detach a release's local folder — reverts it to "object-only" (no folder to
/// count against), clearing the derived present-count so completeness falls
/// back to present = total. The opposite of update_release_path; used when a
/// path was attached in error or the files have moved out of the library.
/// A folder name that is valid on Linux, macOS and Windows: the characters
/// Windows forbids (`<>:"/\\|?*` and control characters) become `_`, runs of
/// whitespace collapse to one space, and trailing dots and spaces go (Windows
/// drops them silently). Empty after that, it is `_`.
fn safe_folder_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_end_matches(['.', ' ']).trim_start().to_string();
    if trimmed.is_empty() {
        "_".into()
    } else {
        trimmed
    }
}

/// One release without a folder, as the folder assignment sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAssignment {
    pub release_id: i64,
    pub artist: String,
    pub title: String,
    pub medium: String,
    pub folder: String,
    /// "create" (nothing there yet), "link" (an unlinked folder of that name
    /// exists and will be used), or "taken" (it belongs to another release;
    /// left alone). After an apply: "ok", or the error.
    pub action: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAssignments {
    pub root: String,
    pub items: Vec<FolderAssignment>,
    pub done: usize,
}

/// Give every release without a folder one under the library root:
/// `<root>/<Artist>/<Title>`, names made safe for every OS. An artist folder
/// that already exists under another capitalisation is reused, so a release
/// joins its artist's other releases. A release folder that already exists is
/// linked when no release owns it, and left alone (reported) when one does.
///
/// With `apply = false` it only reports. With `apply = true` it creates the
/// folders and records `file_path`. It does NOT refresh the release: an empty
/// folder must read as "no rip yet", and refresh already bails on a folder
/// with no audio or video, so the track counts stay as they are. Library
/// discovery imports only folders holding audio and skips linked ones, so an
/// artwork-only folder never becomes a release of its own, and a rip added
/// later lands in this release. Nothing is published; `file_path` is not part
/// of the event. Follow with "Reconcile published covers" to download each
/// release's published cover into its new folder.
#[tauri::command]
fn assign_release_folders(app: tauri::AppHandle, apply: bool) -> Result<FolderAssignments, String> {
    let root = PathBuf::from(library_root(&app)?);
    if !root.is_dir() {
        return Err(format!("library root {} is not a folder", root.display()));
    }
    let conn = open(&app)?;
    let rows: Vec<(i64, String, String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, COALESCE(medium, '') FROM releases
                  WHERE file_path IS NULL OR TRIM(file_path) = ''
                  ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    // Existing artist folders by lower-cased name, to reuse their spelling.
    let artist_dirs: HashMap<String, String> = std::fs::read_dir(&root)
        .map_err(|e| format!("read {}: {e}", root.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir() && e.file_name() != LABELS_DIR)
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .map(|n| (n.to_lowercase(), n))
        .collect();

    let mut out = FolderAssignments {
        root: root.to_string_lossy().into_owned(),
        items: Vec::new(),
        done: 0,
    };
    let known = KnownFolders::load(&conn)?;
    let mut planned: HashSet<PathBuf> = HashSet::new();
    for (id, artist, title, medium) in rows {
        let a = safe_folder_name(&artist);
        let a = artist_dirs.get(&a.to_lowercase()).cloned().unwrap_or(a);
        let folder = root.join(&a).join(safe_folder_name(&title));
        let folder_str = folder.to_string_lossy().into_owned();
        let action = if !planned.insert(folder.clone()) {
            "taken".to_string() // two releases without folders want one name
        } else if folder.exists() {
            if known.used.contains(&folder_key(&folder)) { "taken".into() } else { "link".into() }
        } else {
            "create".into()
        };
        out.items.push(FolderAssignment {
            release_id: id,
            artist,
            title,
            medium,
            folder: folder_str,
            action,
        });
    }
    if !apply {
        return Ok(out);
    }
    for item in out.items.iter_mut() {
        if item.action == "taken" {
            continue;
        }
        let made = if item.action == "create" {
            std::fs::create_dir_all(&item.folder).map_err(|e| format!("create folder: {e}"))
        } else {
            Ok(())
        };
        let linked = made.and_then(|_| {
            conn.execute(
                "UPDATE releases SET file_path = ?1, updated_at = strftime('%s','now')
                  WHERE id = ?2 AND (file_path IS NULL OR TRIM(file_path) = '')",
                params![item.folder, item.release_id],
            )
            .map_err(|e| e.to_string())
        });
        match linked {
            Ok(_) => {
                item.action = "ok".into();
                out.done += 1;
            }
            Err(e) => item.action = e,
        }
    }
    Ok(out)
}

#[tauri::command]
fn clear_release_path(app: tauri::AppHandle, release_id: i64) -> Result<(), String> {
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET file_path = NULL, track_count = NULL,
             updated_at = strftime('%s','now')
         WHERE id = ?1",
        params![release_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverSyncResult {
    pub status: String, // "ok" | "no_url" | "no_path" | "missing_path"
    pub written: Option<String>,
    pub bytes: Option<u64>,
}

fn ext_for_content_type(content_type: Option<&str>, url: &str) -> &'static str {
    if let Some(ct) = content_type {
        let lower = ct.to_lowercase();
        if lower.contains("png") {
            return "png";
        }
        if lower.contains("webp") {
            return "webp";
        }
        if lower.contains("gif") {
            return "gif";
        }
        if lower.contains("jpeg") || lower.contains("jpg") {
            return "jpg";
        }
    }
    // Fallback: URL extension.
    if let Some(idx) = url.rfind('.') {
        let ext = &url[idx + 1..].to_lowercase();
        if ["jpg", "jpeg", "png", "webp", "gif"].contains(&ext.as_str()) {
            return if ext == "jpeg" { "jpg" } else { Box::leak(ext.clone().into_boxed_str()) };
        }
    }
    "jpg"
}

/// Download `cover_url` into `dir` as `cover.<ext>` and return the written path
/// plus its byte length. The single place the suite turns a published image URL
/// into an on-disk `cover.*` — shared by the per-release `sync_cover_to_disk`
/// and the bulk `reconcile_published_covers` sweep, so both name and place the
/// file identically.
///
/// Before writing it collapses any prior `cover.<other-ext>` in the dir to a
/// single canonical file: the release-front score treats *every* `cover.*` as a
/// top (100) match, so a stale `cover.png` left beside a fresh `cover.jpg` makes
/// the winner fall to `read_dir` order — nplay, ndisc and glmps could then
/// disagree on which image is the cover. Removing the siblings guarantees one
/// `cover.*` per release (which every consumer's scan then picks up as a normal
/// file change). Scoped to a stem of exactly `cover`, so `cover-extracted.*`,
/// `folder.*`, booklet scans and the like are left untouched.
async fn download_cover_into_dir(
    cover_url: &str,
    dir: &Path,
) -> Result<(PathBuf, u64), String> {
    let response = reqwest::get(cover_url)
        .await
        .map_err(|e| format!("fetch {}: {}", cover_url, e))?;
    let ct = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());
    let ext = ext_for_content_type(ct.as_deref(), cover_url);
    let body = response
        .bytes()
        .await
        .map_err(|e| format!("read body: {}", e))?;
    let out = dir.join(format!("cover.{}", ext));

    // Remove any other `cover.<image-ext>` first (never the file we're about to
    // write — that one `fs::write` overwrites in place). Best-effort: a cover we
    // couldn't unlink is not worth failing the sync over.
    if let Ok(entries) = std::fs::read_dir(dir) {
        for p in entries.filter_map(|e| e.ok()).map(|e| e.path()) {
            let stem_is_cover = p
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("cover"))
                .unwrap_or(false);
            if p != out && p.is_file() && stem_is_cover && is_image_ext(&p) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    std::fs::write(&out, &body)
        .map_err(|e| format!("write {}: {}", out.display(), e))?;
    Ok((out, body.len() as u64))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedCoverGap {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// The release folder we checked (resolved from `file_path`).
    pub dir: String,
    /// The published image tag (kind:31237 `image`) that isn't on disk.
    pub cover_art_url: String,
    /// Fix outcome when the sweep ran with `fix = true`: "ok" on success, else
    /// the error string. None in flag-only (dry-run) mode.
    pub fixed: Option<String>,
    pub bytes: Option<u64>,
    /// Absolute path written, when fixed.
    pub written: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedCoverReconcile {
    /// Published releases examined (published + an image URL + a folder).
    pub considered: usize,
    /// Of those, how many already carry on-disk folder art (nothing to do).
    pub on_disk: usize,
    /// The gaps — published, art online, nothing on disk. Ordered artist/year.
    pub gaps: Vec<PublishedCoverGap>,
    /// Gaps materialized this run (0 in flag-only mode).
    pub fixed: usize,
    /// Gaps whose folder another gap in this same run already claims — two
    /// releases sharing one `file_path`. Each would write that folder's one
    /// `cover.*`, so only the first is in `gaps`; these are reported and left
    /// alone. `fixed` carries the reason.
    pub shared: Vec<PublishedCoverGap>,
    pub errors: Vec<String>,
}

/// Split gaps into the ones a run can write and the ones whose folder is
/// already taken by an earlier gap in the same run.
///
/// A release folder holds exactly one `cover.*` — `download_cover_into_dir`
/// removes the siblings on purpose, so one canonical file per release is
/// guaranteed and every consumer agrees on which image is the cover. Nothing
/// stops two releases sharing a `file_path`, though: there is no unique index
/// on it, and a folder can be set by hand. Two such releases are both gaps at
/// partition time, and without this the second download would delete or
/// overwrite the file the first had just written, with the run reporting both
/// as fixed.
///
/// So the second is set aside, with the reason in `fixed`, and the first keeps
/// the folder. The count the Materialize button shows is a promise about how
/// many of someone's files are about to be written, and it has to be a number
/// the loop can keep. Order is preserved in both lists.
fn split_shared_folders(
    gaps: Vec<PublishedCoverGap>,
) -> (Vec<PublishedCoverGap>, Vec<PublishedCoverGap>) {
    let mut claimed: HashMap<String, i64> = HashMap::new();
    let mut keep: Vec<PublishedCoverGap> = Vec::new();
    let mut shared: Vec<PublishedCoverGap> = Vec::new();
    for gap in gaps {
        match claimed.get(&gap.dir) {
            Some(&first) => shared.push(PublishedCoverGap {
                fixed: Some(format!(
                    "shares this folder with release {first}, which this run writes; left alone"
                )),
                ..gap
            }),
            None => {
                claimed.insert(gap.dir.clone(), gap.id);
                keep.push(gap);
            }
        }
    }
    (keep, shared)
}

#[cfg(test)]
mod shared_folder_tests {
    use super::{split_shared_folders, PublishedCoverGap};

    fn gap(id: i64, dir: &str) -> PublishedCoverGap {
        PublishedCoverGap {
            id,
            artist: format!("artist {id}"),
            title: format!("title {id}"),
            dir: dir.into(),
            cover_art_url: format!("https://example.invalid/{id}.jpg"),
            fixed: None,
            bytes: None,
            written: None,
        }
    }

    #[test]
    fn two_releases_in_one_folder_leave_the_second_alone() {
        // Both would write <dir>/cover.<ext>, and the second download would
        // take the first's file with it.
        let (keep, shared) = split_shared_folders(vec![
            gap(1, "/lib/Autechre/Amber"),
            gap(2, "/lib/Autechre/Amber"),
        ]);
        assert_eq!(keep.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(shared.iter().map(|g| g.id).collect::<Vec<_>>(), vec![2]);
        assert!(keep[0].fixed.is_none(), "the one that will be written is not pre-judged");
        assert_eq!(
            shared[0].fixed.as_deref(),
            Some("shares this folder with release 1, which this run writes; left alone"),
            "the reason names the release holding the folder"
        );
    }

    #[test]
    fn folders_nothing_else_wants_are_all_kept_in_order() {
        let (keep, shared) = split_shared_folders(vec![
            gap(1, "/lib/A/One"),
            gap(2, "/lib/A/Two"),
            gap(3, "/lib/B/Three"),
        ]);
        assert_eq!(keep.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!(shared.is_empty());
    }

    #[test]
    fn a_third_release_in_the_same_folder_names_the_first_too() {
        // Not the second: the first is the one that actually holds the folder.
        let (keep, shared) = split_shared_folders(vec![
            gap(7, "/lib/A/One"),
            gap(8, "/lib/A/One"),
            gap(9, "/lib/A/One"),
        ]);
        assert_eq!(keep.len(), 1);
        assert_eq!(shared.iter().map(|g| g.id).collect::<Vec<_>>(), vec![8, 9]);
        assert!(shared.iter().all(|g| g.fixed.as_deref() == Some(
            "shares this folder with release 7, which this run writes; left alone"
        )));
    }
}

/// Reconcile each *published* release's canonical art against what's on disk,
/// and (optionally) close the gaps.
///
/// A release published to the relays carries its cover as `cover_art_url` (the
/// kind:31237 `image` tag). But the suite's local players — nplay, the nview
/// mobile viewer, the glmps web reader, a plain file manager — only ever see
/// art that is a real file inside the release folder. So a release can be live
/// on relays with its cover visible everywhere online yet blank in nplay, until
/// the art is materialized to disk. `sync_cover_to_disk` does that one release
/// at a time; this sweeps the whole catalogue.
///
/// It flags every published release whose `cover_art_url` is set but whose
/// folder yields no cover under the *same* finder nplay uses (`find_cover_deep`:
/// scored name match → disc subfolders → lone image). With `fix = false` it only
/// reports the gaps — a dry run to review. With `fix = true` it downloads each
/// gap's `cover_art_url` into the release root as `cover.<ext>` and records the
/// new path on the row, closing the gap for every on-disk consumer at once.
#[tauri::command]
async fn reconcile_published_covers(
    app: tauri::AppHandle,
    fix: bool,
) -> Result<PublishedCoverReconcile, String> {
    // 1. Read candidates, then DROP the connection before any await: the fix
    //    path awaits on the network and a rusqlite Connection is not Send, so it
    //    must never be held across an await. Writes go in a fresh tx at the end.
    let candidates: Vec<(i64, String, String, String, String)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, file_path, cover_art_url
                   FROM releases
                  WHERE publish_state = 'published'
                    AND cover_art_url IS NOT NULL AND TRIM(cover_art_url) <> ''
                    AND file_path     IS NOT NULL AND TRIM(file_path)     <> ''
                  ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let considered = candidates.len();
    let mut on_disk = 0usize;
    let mut gaps: Vec<PublishedCoverGap> = Vec::new();

    // 2. Partition — pure filesystem, no network, no DB. `file_path` is the
    //    release folder (or a file whose parent is). A folder that already
    //    yields a scored cover is materialized; everything else is a gap.
    for (id, artist, title, file_path, cover_art_url) in candidates {
        let path = PathBuf::from(&file_path);
        let dir = if path.is_file() {
            path.parent().map(|p| p.to_path_buf()).unwrap_or(path)
        } else {
            path
        };
        if find_cover_deep(&dir).is_some() {
            on_disk += 1;
            continue;
        }
        gaps.push(PublishedCoverGap {
            id,
            artist,
            title,
            dir: dir.to_string_lossy().into_owned(),
            cover_art_url,
            fixed: None,
            bytes: None,
            written: None,
        });
    }
    // 2b. One folder, one `cover.*`: set aside any gap whose folder an earlier
    //     gap in this same run already claims.
    let (mut gaps, shared) = split_shared_folders(gaps);

    // 3. Flag-only: report and stop. Nothing written.
    if !fix {
        return Ok(PublishedCoverReconcile {
            considered,
            on_disk,
            gaps,
            fixed: 0,
            shared,
            errors: Vec::new(),
        });
    }

    // 4. Fix: materialize each gap. Sequential on purpose — network-bound and
    //    gentle on the host image origin. No DB handle is held across the awaits.
    let total = gaps.len();
    let _ = app.emit("cover-reconcile:started", total);
    let mut updates: Vec<(i64, String)> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut fixed = 0usize;

    for (i, gap) in gaps.iter_mut().enumerate() {
        let _ = app.emit(
            "cover-reconcile:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: gap.dir.clone(),
            },
        );
        let dir = PathBuf::from(&gap.dir);
        match download_cover_into_dir(&gap.cover_art_url, &dir).await {
            Ok((out, bytes)) => {
                let out_str = out.to_string_lossy().into_owned();
                updates.push((gap.id, out_str.clone()));
                gap.fixed = Some("ok".into());
                gap.bytes = Some(bytes);
                gap.written = Some(out_str);
                fixed += 1;
            }
            Err(e) => {
                gap.fixed = Some(e.clone());
                errors.push(format!("release {}: {}", gap.id, e));
            }
        }
    }

    // 5. Persist the new cover paths in one transaction.
    if !updates.is_empty() {
        let mut conn = open(&app)?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "UPDATE releases
                        SET cover_art_path = ?1, updated_at = strftime('%s','now')
                      WHERE id = ?2",
                )
                .map_err(|e| e.to_string())?;
            for (id, path) in &updates {
                if let Err(e) = stmt.execute(params![path, id]) {
                    errors.push(format!("release {}: DB update: {}", id, e));
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    Ok(PublishedCoverReconcile {
        considered,
        on_disk,
        gaps,
        fixed,
        shared,
        errors,
    })
}

#[tauri::command]
async fn sync_cover_to_disk(
    app: tauri::AppHandle,
    release_id: i64,
) -> Result<CoverSyncResult, String> {
    let (file_path, cover_url) = {
        let conn = open(&app)?;
        let row: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT file_path, cover_art_url FROM releases WHERE id = ?1",
                params![release_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        row
    };

    let Some(cover_url) = cover_url.filter(|s| !s.trim().is_empty()) else {
        return Ok(CoverSyncResult {
            status: "no_url".into(),
            written: None,
            bytes: None,
        });
    };
    let Some(file_path) = file_path.filter(|s| !s.trim().is_empty()) else {
        return Ok(CoverSyncResult {
            status: "no_path".into(),
            written: None,
            bytes: None,
        });
    };

    let path = PathBuf::from(&file_path);
    let dir = if path.is_dir() {
        path.clone()
    } else if let Some(parent) = path.parent() {
        parent.to_path_buf()
    } else {
        return Ok(CoverSyncResult {
            status: "missing_path".into(),
            written: None,
            bytes: None,
        });
    };
    if !dir.exists() {
        return Ok(CoverSyncResult {
            status: "missing_path".into(),
            written: None,
            bytes: None,
        });
    }

    let (out, bytes) = download_cover_into_dir(&cover_url, &dir).await?;
    let out_str = out.to_string_lossy().into_owned();
    let conn = open(&app)?;
    conn.execute(
        "UPDATE releases
         SET cover_art_path = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![out_str, release_id],
    )
    .map_err(|e| e.to_string())?;

    Ok(CoverSyncResult {
        status: "ok".into(),
        written: Some(out_str),
        bytes: Some(bytes),
    })
}

// ---------------------------------------------------------------------------
// Covers on Blossom
// ---------------------------------------------------------------------------
//
// A release's published cover is one URL (`cover_art_url`, the kind:31237
// `image` tag). These commands put the image on the user's own Blossom servers,
// where its address is its SHA-256, and point that URL there. The protocol is
// in `blossom.rs`; this is the catalogue side.
//
// Servers arrive as an ordered list from the UI, like relays do. The first is
// the primary: its URL is what gets published, and a failure there fails the
// cover. The rest are mirrors, and copying to them is a separate step
// (`mirror_covers_to_blossom`) — a mirror can be far slower than the primary,
// and moving two thousand covers should not wait on it.

/// One release's cover, as the Blossom migration sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverMigrationItem {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// The URL the release carried when the run started.
    pub old_url: String,
    /// Where the cover lives now — set once moved.
    pub new_url: Option<String>,
    pub sha256: Option<String>,
    pub bytes: Option<u64>,
    /// "ok" once moved, else the error. None in check-only mode.
    pub status: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverMigration {
    /// The primary server — the one the new URLs point at.
    pub server: String,
    /// Releases that carry a cover URL at all.
    pub considered: usize,
    /// Of those, how many already point at the primary (nothing to do).
    pub already: usize,
    /// The rest. Ordered artist/year.
    pub pending: Vec<CoverMigrationItem>,
    /// Releases whose URL was rewritten this run (0 in check-only mode).
    pub migrated: usize,
    pub errors: Vec<String>,
    /// Things worth a look that did not stop a cover moving, such as two
    /// releases sharing one image under different URLs.
    pub warnings: Vec<String>,
}

/// A cover that is now on the primary server.
#[derive(Clone)]
struct StoredCover {
    url: String,
    sha256: String,
    bytes: u64,
    mime: &'static str,
}

fn cover_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("ndisc/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

async fn fetch_bytes(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = http
        .get(url)
        .send()
        .await
        .map_err(|e| format!("fetch {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("fetch {url}: {}", response.status()));
    }
    let body = response
        .bytes()
        .await
        .map_err(|e| format!("read {url}: {e}"))?;
    Ok(body.to_vec())
}

/// `scheme://host[:port]` of a URL, or None when it does not parse.
fn url_origin(url: &str) -> Option<String> {
    let parsed = Url::parse(url.trim()).ok()?;
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// Learn the images a host serves for covers that do not exist.
///
/// A well-behaved host answers 404 for an unknown id. Some image hosts answer
/// 200 with a stock picture instead — one of a small rotating set — so neither
/// the status nor the content type says whether a cover is still there. Moving
/// such a response would publish the stock picture as the release's cover.
///
/// So ask for ids that cannot exist and remember what comes back. Probing stops
/// once the host has clearly refused (the first few all fail) or once a long run
/// of probes has produced no picture not already seen.
async fn learn_placeholders(http: &reqwest::Client, origin: &str) -> HashSet<String> {
    const MAX_PROBES: usize = 64;
    const QUIET_RUN: usize = 16;
    const REFUSALS_TO_TRUST: usize = 3;

    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut quiet = 0usize;
    let mut refused = 0usize;

    for i in 0..MAX_PROBES {
        let id = &blossom::sha256_hex(format!("ndisc-probe-{seed}-{i}").as_bytes())[..22];
        match fetch_bytes(http, &format!("{origin}/{id}.jpg")).await {
            Ok(body) if blossom::sniff_image(&body).is_some() => {
                if seen.insert(blossom::sha256_hex(&body)) {
                    quiet = 0;
                } else {
                    quiet += 1;
                }
            }
            _ => {
                refused += 1;
                if seen.is_empty() && refused >= REFUSALS_TO_TRUST {
                    break;
                }
                quiet += 1;
            }
        }
        if quiet >= QUIET_RUN {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    seen
}

/// Put one image on the primary server and return its address there.
async fn store_cover(
    http: &reqwest::Client,
    keys: &Keys,
    primary: &str,
    bytes: &[u8],
) -> Result<StoredCover, String> {
    let (ext, mime) = blossom::sniff_image(bytes)
        .ok_or_else(|| "not a JPEG, PNG, WebP or GIF image".to_string())?;
    let sha256 = blossom::sha256_hex(bytes);
    blossom::upload(http, keys, primary, bytes, mime, &sha256).await?;
    Ok(StoredCover {
        url: blossom::blob_url(primary, &sha256, ext),
        sha256,
        bytes: bytes.len() as u64,
        mime,
    })
}

/// Fetch the image at `url` and put it on the primary server.
///
/// Refuses what the source host is known to serve for images that are not
/// there (`placeholders`, per origin — see `learn_placeholders`): moving that
/// would publish the host's stock picture in place of the real one.
async fn move_image(
    http: &reqwest::Client,
    keys: &Keys,
    primary: &str,
    placeholders: &HashMap<String, HashSet<String>>,
    url: &str,
) -> Result<StoredCover, String> {
    let body = fetch_bytes(http, url).await?;
    let is_placeholder = url_origin(url)
        .and_then(|o| placeholders.get(&o))
        .map(|set| set.contains(&blossom::sha256_hex(&body)))
        .unwrap_or(false);
    if is_placeholder {
        return Err("the host returned its stock placeholder — the original is gone".to_string());
    }
    store_cover(http, keys, primary, &body).await
}

/// Copy one blob to each of `mirrors`, remembering every server that took it.
/// Returns the failures — a mirror that refuses is reported, never fatal.
async fn mirror_cover(
    app: &tauri::AppHandle,
    http: &reqwest::Client,
    keys: &Keys,
    mirrors: &[String],
    bytes: &[u8],
    mime: &str,
    sha256: &str,
) -> Vec<String> {
    let mut failures = Vec::new();
    for mirror in mirrors {
        let sent = blossom::upload(http, keys, mirror, bytes, mime, sha256)
            .await
            .and_then(|_| {
                let conn = open(app)?;
                conn.execute(
                    "INSERT OR REPLACE INTO cover_mirrors (sha256, server) VALUES (?1, ?2)",
                    params![sha256, mirror],
                )
                .map_err(|e| e.to_string())?;
                Ok(())
            });
        if let Err(e) = sent {
            failures.push(e);
        }
    }
    failures
}

/// Point a release at its Blossom cover, keeping a record of the URL it had.
///
/// One transaction per release, so a run that stops half-way leaves every
/// release either fully moved or untouched. The URL is part of the kind:31237
/// event, so a changed one marks the release stale for the next publish.
fn record_cover_move(
    app: &tauri::AppHandle,
    release_id: i64,
    old_url: Option<&str>,
    stored: &StoredCover,
) -> Result<(), String> {
    let old = old_url.map(str::trim).filter(|s| !s.is_empty());
    if old == Some(stored.url.as_str()) {
        return Ok(());
    }
    let mut conn = open(app)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    if let Some(old) = old {
        tx.execute(
            "INSERT INTO cover_migrations (release_id, old_url, new_url, sha256, bytes)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![release_id, old, stored.url, stored.sha256, stored.bytes as i64],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        "UPDATE releases
         SET cover_art_url = ?1, updated_at = strftime('%s','now')
         WHERE id = ?2",
        params![stored.url, release_id],
    )
    .map_err(|e| e.to_string())?;
    mark_unpublished(&tx, release_id)?;
    tx.commit().map_err(|e| e.to_string())
}

/// Move every release's cover onto the user's Blossom servers.
///
/// With `fix = false` it only reports: how many releases carry a cover URL, how
/// many already point at the primary server, and which are left. Nothing is
/// fetched, signed or written.
///
/// With `fix = true` each remaining cover is downloaded from the URL it has
/// now, checked, uploaded, and the release re-pointed. The bytes that are moved
/// are the published ones — not the local `cover_art_path` file, which for some
/// releases is a different rendition — so nothing changes for a reader except
/// the address. Each release is committed on its own, and a release already on
/// the primary is skipped, so an interrupted run is resumed by running it again.
///
/// It does not publish. Every moved release is left stale; sending the new
/// events is the ordinary publish step, taken when the operator chooses.
#[tauri::command]
async fn migrate_covers_to_blossom(
    app: tauri::AppHandle,
    servers: Vec<String>,
    fix: bool,
) -> Result<CoverMigration, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let primary = servers[0].clone();

    // Read candidates, then DROP the connection before any await — a rusqlite
    // Connection is not Send and must never be held across one.
    let rows: Vec<(i64, String, String, String)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, cover_art_url
                   FROM releases
                  WHERE cover_art_url IS NOT NULL AND TRIM(cover_art_url) <> ''
                  ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let considered = rows.len();
    let mut already = 0usize;
    let mut pending: Vec<CoverMigrationItem> = Vec::new();
    for (id, artist, title, url) in rows {
        if blossom::is_on_server(&url, &primary) {
            already += 1;
        } else {
            pending.push(CoverMigrationItem {
                id,
                artist,
                title,
                old_url: url.trim().to_string(),
                new_url: None,
                sha256: None,
                bytes: None,
                status: None,
            });
        }
    }

    let mut result = CoverMigration {
        server: primary,
        considered,
        already,
        pending,
        migrated: 0,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    if !fix || result.pending.is_empty() {
        return Ok(result);
    }

    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;

    let total = result.pending.len();
    let _ = app.emit("cover-migrate:started", total);

    // What each source host serves for a cover that is not there. Learned once
    // per host, before anything is moved.
    let mut placeholders: HashMap<String, HashSet<String>> = HashMap::new();
    for item in &result.pending {
        if let Some(origin) = url_origin(&item.old_url) {
            if !placeholders.contains_key(&origin) {
                // This can take most of a minute; say so rather than sit at 0.
                let _ = app.emit(
                    "cover-migrate:progress",
                    ImportProgress {
                        current: 0,
                        total,
                        current_dir: format!("checking {origin} for placeholder images"),
                    },
                );
                let learned = learn_placeholders(&http, &origin).await;
                placeholders.insert(origin, learned);
            }
        }
    }

    // A URL shared by several releases is fetched and uploaded once.
    let mut by_url: HashMap<String, Result<StoredCover, String>> = HashMap::new();
    // First release seen for each image, to notice two URLs with one picture.
    let mut by_hash: HashMap<String, (i64, String)> = HashMap::new();

    for (i, item) in result.pending.iter_mut().enumerate() {
        let _ = app.emit(
            "cover-migrate:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: format!("{} — {}", item.artist, item.title),
            },
        );

        let outcome = match by_url.get(&item.old_url) {
            Some(known) => known.clone(),
            None => {
                let fresh =
                    move_image(&http, &keys, &servers[0], &placeholders, &item.old_url).await;
                if let Ok(stored) = &fresh {
                    match by_hash.get(&stored.sha256) {
                        Some((other_id, other_url)) => result.warnings.push(format!(
                            "release {} and release {} have the same image at different URLs ({} / {})",
                            other_id, item.id, other_url, item.old_url
                        )),
                        None => {
                            by_hash.insert(stored.sha256.clone(), (item.id, item.old_url.clone()));
                        }
                    }
                }
                by_url.insert(item.old_url.clone(), fresh.clone());
                // Gentle on both ends — only after real network work.
                tokio::time::sleep(Duration::from_millis(100)).await;
                fresh
            }
        };

        let outcome = outcome.and_then(|stored| {
            record_cover_move(&app, item.id, Some(&item.old_url), &stored).map(|_| stored)
        });
        match outcome {
            Ok(stored) => {
                item.new_url = Some(stored.url);
                item.sha256 = Some(stored.sha256);
                item.bytes = Some(stored.bytes);
                item.status = Some("ok".into());
                result.migrated += 1;
            }
            Err(e) => {
                result.errors.push(format!("release {}: {}", item.id, e));
                item.status = Some(e);
            }
        }
    }

    Ok(result)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverUpload {
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

/// Upload one release's local cover file to Blossom and make it the published
/// cover. The everyday path for a new release: no separate upload, no URL to
/// paste. Leaves the release stale, like any edit to its cover URL.
#[tauri::command]
async fn upload_cover_to_blossom(
    app: tauri::AppHandle,
    release_id: i64,
    servers: Vec<String>,
) -> Result<CoverUpload, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;
    upload_local_cover(&app, &http, &keys, &servers, release_id).await
}

/// The one way a local cover file reaches Blossom: read it, store it on the
/// primary, re-point the release (stale), copy it to the mirrors. Shared by the
/// per-release button and the batch, so both record the move the same way.
async fn upload_local_cover(
    app: &tauri::AppHandle,
    http: &reqwest::Client,
    keys: &Keys,
    servers: &[String],
    release_id: i64,
) -> Result<CoverUpload, String> {
    let (cover_path, old_url): (Option<String>, Option<String>) = {
        let conn = open(app)?;
        conn.query_row(
            "SELECT cover_art_path, cover_art_url FROM releases WHERE id = ?1",
            params![release_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("release {release_id} not found"))?
    };
    let cover_path = cover_path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "this release has no local cover file".to_string())?;
    let body = std::fs::read(&cover_path).map_err(|e| format!("read {cover_path}: {e}"))?;

    let stored = store_cover(http, keys, &servers[0], &body).await?;
    record_cover_move(app, release_id, old_url.as_deref(), &stored)?;

    // One cover, so the mirrors are done here and now — a few seconds, against
    // having to remember a second step for every new release.
    let warnings = mirror_cover(
        app,
        http,
        keys,
        &servers[1..],
        &body,
        stored.mime,
        &stored.sha256,
    )
    .await
    .into_iter()
    .map(|e| format!("mirror {e}"))
    .collect();

    Ok(CoverUpload {
        url: stored.url,
        sha256: stored.sha256,
        bytes: stored.bytes,
        warnings,
    })
}

/// A published release whose cover file on disk is not the image its event
/// points at.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCoverItem {
    /// The release folder (`file_path`), the key published.json uses; None
    /// for a release with no folder.
    pub folder: Option<String>,
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub local_path: String,
    pub published_url: String,
    pub local_bytes: u64,
    /// `[width, height]`, None when the header could not be read.
    pub local_dims: Option<(u32, u32)>,
    pub published_dims: Option<(u32, u32)>,
    /// The file on disk was modified after the release was last published.
    pub changed_since_publish: bool,
    /// The published image is a larger copy of the same shape
    /// (`blossom::is_larger_same_shape`).
    pub published_larger: bool,
    /// Both of the above: the file was shrunk after publishing, so uploading
    /// it changes the download size and nothing a reader sees. A larger
    /// published image with an UNCHANGED file is the opposite case — the copy
    /// on disk is the poorer one — and must not be offered by default.
    pub shrunk: bool,
}

/// The long side, in pixels, the library's cover files are kept to. Shown in
/// the check so a published image over it, or a local one, stands out. Not a
/// setting yet (docs/backlog.md).
const LIBRARY_COVER_PX: u32 = 600;
/// Below this long side a cover is flagged low resolution: worth finding a
/// better source, not reprocessing.
const COVER_LOW_PX: u32 = 400;
/// How far off square (short side short of the long, as a fraction of the
/// long) a cover may be before it is flagged.
const COVER_SQUARE_TOLERANCE: f64 = 0.02;

/// A local cover file that is fine to publish but not in the shape the
/// library keeps: too small, over the publishing size, PNG, or not square.
/// Read from the file's header only; nothing is decoded or changed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverQualityItem {
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub folder: Option<String>,
    pub local_path: String,
    pub local_bytes: u64,
    pub dims: Option<(u32, u32)>,
    /// "jpeg", "png" or "other", from the file's first bytes.
    pub format: String,
    /// Long side under COVER_LOW_PX.
    pub low_res: bool,
    /// Long side over LIBRARY_COVER_PX.
    pub over_size: bool,
    /// How far off square, in percent (0 for square); flagged over the
    /// tolerance.
    pub off_square_pct: f64,
    pub not_square: bool,
}

fn image_format(b: &[u8]) -> &'static str {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if b.starts_with(&[0xff, 0xd8]) {
        "jpeg"
    } else {
        "other"
    }
}

/// A published release whose cover is not on the primary Blossom server, but
/// whose cover file is on disk. The fix is to upload the local file.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElsewhereCoverItem {
    /// The release folder (`file_path`), the key published.json uses; None
    /// for a release with no folder.
    pub folder: Option<String>,
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub local_path: String,
    pub published_url: String,
    /// The published URL's host, e.g. `i.nostr.build`.
    pub host: String,
    pub local_bytes: u64,
    pub local_dims: Option<(u32, u32)>,
    pub published_dims: Option<(u32, u32)>,
    /// Some(true) when the URL names a SHA-256 equal to the file's; None when
    /// the URL carries no hash to compare.
    pub same_picture: Option<bool>,
}

/// A published release with a cover URL but no readable cover file on disk.
/// Nothing to upload; "Reconcile published covers" downloads it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoLocalCoverItem {
    /// The release folder (`file_path`), the key published.json uses; None
    /// for a release with no folder.
    pub folder: Option<String>,
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub published_url: String,
    pub host: String,
    /// The recorded path when there is one that no longer reads; None when no
    /// path is recorded at all.
    pub missing_path: Option<String>,
    pub published_dims: Option<(u32, u32)>,
}

/// A published release with no cover URL.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoCoverItem {
    /// The release folder (`file_path`), the key published.json uses; None
    /// for a release with no folder.
    pub folder: Option<String>,
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// A readable cover file on disk, when there is one: it was never
    /// published, and uploading it is the fix.
    pub local_path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCoverCheck {
    /// Published releases looked at, every group included.
    pub published: usize,
    /// Releases compared by hash: a local cover and a cover URL on the
    /// primary Blossom server.
    pub considered: usize,
    /// Of those, how many have the published image on disk already.
    pub same: usize,
    pub differing: Vec<LocalCoverItem>,
    pub elsewhere: Vec<ElsewhereCoverItem>,
    pub no_local: Vec<NoLocalCoverItem>,
    pub no_cover: Vec<NoCoverItem>,
    /// Every published release's local cover that is low resolution, over
    /// the publishing size, PNG or not square — whatever its Blossom state.
    pub quality: Vec<CoverQualityItem>,
    pub low_px: u32,
    pub square_tolerance_pct: f64,
    /// The primary server compared against; None when no server is set, in
    /// which case "elsewhere" means a URL with no hash in it.
    pub primary: Option<String>,
    pub library_px: u32,
    pub warnings: Vec<String>,
}

fn url_host(url: &str) -> String {
    Url::parse(url.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

/// The first `n` bytes of `url`, by a ranged request. A server that ignores
/// the range sends the whole file, which is only slower.
async fn fetch_head(http: &reqwest::Client, url: &str, n: usize) -> Result<Vec<u8>, String> {
    let response = http
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes=0-{}", n - 1))
        // A header read is small; one that has not finished by now has
        // stalled, and waiting out the client's two-minute upload timeout
        // would hold the whole check up.
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("fetch {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("fetch {url}: {}", response.status()));
    }
    let body = response
        .bytes()
        .await
        .map_err(|e| format!("read {url}: {e}"))?;
    Ok(body[..body.len().min(n)].to_vec())
}

/// Sweep every published release's cover. Releases with a local cover and a
/// cover URL on the primary Blossom server are compared by SHA-256 (the hash
/// is in the URL, so nothing is downloaded for a match); each mismatch is
/// sized so the caller can tell a shrunk copy from a different picture. The
/// rest are sorted into the groups the comparison cannot cover: published
/// from another host, published with no file on disk, and no cover at all.
/// Their published images are sized too (first 128 KB each).
///
/// Read-only: nothing is uploaded, signed or written. Emits
/// `cover-local:started` / `cover-local:progress` (ImportProgress).
#[tauri::command]
async fn check_local_covers(
    app: tauri::AppHandle,
    servers: Vec<String>,
) -> Result<LocalCoverCheck, String> {
    let primary = blossom::normalize_servers(&servers)
        .ok()
        .and_then(|s| s.into_iter().next());
    let rows: Vec<(i64, String, String, Option<String>, Option<String>, i64, Option<String>)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, cover_art_path, cover_art_url, last_published_at, file_path
                   FROM releases
                  WHERE last_published_at IS NOT NULL
                  ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let trim = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    let total = rows.len();
    let _ = app.emit("cover-local:started", total);

    // Hashing ~2,000 files is disk work; keep it off the async runtime.
    let hash_app = app.clone();
    type Hashed = (String, u64, Option<(u32, u32)>, bool, &'static str);
    type Row = (i64, String, String, Option<String>, Option<String>, Option<Hashed>, Option<String>);
    let hashed: Vec<Row> = tauri::async_runtime::spawn_blocking(move || {
        rows.into_iter()
            .enumerate()
            .map(|(i, (id, artist, title, path, url, published_at, folder))| {
                let _ = hash_app.emit(
                    "cover-local:progress",
                    ImportProgress {
                        current: i + 1,
                        total,
                        current_dir: format!("{artist} — {title}"),
                    },
                );
                let path = trim(path);
                let local = path.as_deref().and_then(|p| {
                    let changed = std::fs::metadata(p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64 > published_at)
                        .unwrap_or(false);
                    std::fs::read(p).ok().map(|b| {
                        (
                            blossom::sha256_hex(&b),
                            b.len() as u64,
                            blossom::image_dims(&b[..b.len().min(256 * 1024)]),
                            changed,
                            image_format(&b),
                        )
                    })
                });
                (id, artist, title, path, trim(url), local, trim(folder))
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?;

    let mut result = LocalCoverCheck {
        published: hashed.len(),
        considered: 0,
        same: 0,
        differing: Vec::new(),
        elsewhere: Vec::new(),
        no_local: Vec::new(),
        no_cover: Vec::new(),
        quality: Vec::new(),
        low_px: COVER_LOW_PX,
        square_tolerance_pct: COVER_SQUARE_TOLERANCE * 100.0,
        primary: primary.clone(),
        library_px: LIBRARY_COVER_PX,
        warnings: Vec::new(),
    };
    for (id, artist, title, path, url, local, folder) in hashed {
        let Some(url) = url else {
            result.no_cover.push(NoCoverItem {
                id,
                folder: folder.clone(),
                artist,
                title,
                local_path: local.is_some().then(|| path.unwrap_or_default()),
            });
            continue;
        };
        if let (Some(p), Some((_, bytes, dims, _, format))) = (&path, &local) {
            let (low_res, over_size, off) = match dims {
                Some((w, h)) => {
                    let long = (*w).max(*h);
                    let short = (*w).min(*h);
                    (
                        long < COVER_LOW_PX,
                        long > LIBRARY_COVER_PX,
                        if long == 0 { 0.0 } else { (long - short) as f64 / long as f64 },
                    )
                }
                None => (false, false, 0.0),
            };
            // The format is reported, not flagged: PNG suits some art
            // better than JPEG (decided 2026-11-27).
            let not_square = off > COVER_SQUARE_TOLERANCE;
            if low_res || over_size || not_square || dims.is_none() {
                result.quality.push(CoverQualityItem {
                    id,
                    artist: artist.clone(),
                    title: title.clone(),
                    folder: folder.clone(),
                    local_path: p.clone(),
                    local_bytes: *bytes,
                    dims: *dims,
                    format: format.to_string(),
                    low_res,
                    over_size,
                    off_square_pct: (off * 1000.0).round() / 10.0,
                    not_square,
                });
            }
        }
        let Some((local_sha, local_bytes, local_dims, changed_since_publish, _)) = local else {
            result.no_local.push(NoLocalCoverItem {
                id,
                folder: folder.clone(),
                artist,
                title,
                host: url_host(&url),
                published_url: url,
                missing_path: path,
                published_dims: None,
            });
            continue;
        };
        let published_sha = blossom::sha256_in_url(&url);
        let on_primary = match &primary {
            Some(p) => blossom::is_on_server(&url, p),
            None => published_sha.is_some(),
        };
        if !on_primary {
            result.elsewhere.push(ElsewhereCoverItem {
                id,
                folder: folder.clone(),
                artist,
                title,
                local_path: path.unwrap_or_default(),
                host: url_host(&url),
                same_picture: published_sha.as_ref().map(|s| *s == local_sha),
                published_url: url,
                local_bytes,
                local_dims,
                published_dims: None,
            });
            continue;
        }
        let Some(published_sha) = published_sha else { continue };
        result.considered += 1;
        if local_sha == published_sha {
            result.same += 1;
            continue;
        }
        result.differing.push(LocalCoverItem {
            id,
            folder: folder.clone(),
            artist,
            title,
            local_path: path.unwrap_or_default(),
            published_url: url,
            local_bytes,
            local_dims,
            published_dims: None,
            changed_since_publish,
            published_larger: false,
            shrunk: false,
        });
    }

    // Size every published image the groups list, up to eight reads in
    // flight. A new read starts as soon as any one finishes, so a slow one
    // holds up only itself. A failed read is tried once more before it
    // becomes a warning.
    // (group, index in group, label, url): 0 differing, 1 elsewhere, 2 no_local.
    let mut jobs: Vec<(u8, usize, String, String)> = Vec::new();
    for (i, d) in result.differing.iter().enumerate() {
        jobs.push((0, i, format!("{} — {}", d.artist, d.title), d.published_url.clone()));
    }
    for (i, d) in result.elsewhere.iter().enumerate() {
        jobs.push((1, i, format!("{} — {}", d.artist, d.title), d.published_url.clone()));
    }
    for (i, d) in result.no_local.iter().enumerate() {
        jobs.push((2, i, format!("{} — {}", d.artist, d.title), d.published_url.clone()));
    }
    use futures::stream::{self, StreamExt};
    let http = cover_http_client()?;
    let n = jobs.len();
    let _ = app.emit("cover-local:started", n);
    let mut done = 0usize;
    let mut reads = stream::iter(jobs.into_iter())
        .map(|(g, i, label, url)| {
            let http = http.clone();
            async move {
                let mut head = fetch_head(&http, &url, 128 * 1024).await;
                if head.is_err() {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    head = fetch_head(&http, &url, 128 * 1024).await;
                }
                (g, i, label, head)
            }
        })
        .buffer_unordered(8);
    while let Some((g, i, label, head)) = reads.next().await {
        done += 1;
        let _ = app.emit(
            "cover-local:progress",
            ImportProgress {
                current: done,
                total: n,
                current_dir: format!("sizing {label}"),
            },
        );
        let dims = match head {
            Ok(head) => blossom::image_dims(&head),
            Err(e) => {
                result.warnings.push(format!("{label}: {e}"));
                None
            }
        };
        match g {
            0 => result.differing[i].published_dims = dims,
            1 => result.elsewhere[i].published_dims = dims,
            _ => result.no_local[i].published_dims = dims,
        }
    }
    for item in result.differing.iter_mut() {
        item.published_larger = match (item.local_dims, item.published_dims) {
            (Some(l), Some(p)) => blossom::is_larger_same_shape(l, p),
            _ => false,
        };
        item.shrunk = item.published_larger && item.changed_since_publish;
    }
    Ok(result)
}

/// A label as the front end holds it: the name and its image address. Labels
/// live in the webview (`ndisc.labels`), not the database, so the check is
/// handed them rather than reading them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtInput {
    pub name: String,
    pub image_url: String,
    /// The hand-picked file in the label art folder, if any.
    #[serde(default)]
    pub art_file: Option<String>,
}

/// One published label image, read from its first bytes. Several labels may
/// share one image (a placeholder for the long tail), so an image is read
/// once and lists every label that uses it.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtItem {
    pub url: String,
    pub host: String,
    /// Every label using this image, A–Z.
    pub labels: Vec<String>,
    pub dims: Option<(u32, u32)>,
    /// "jpeg", "png", "webp", "gif", "avif" or "other", from the first bytes.
    pub format: String,
    pub on_primary: bool,
    pub low_res: bool,
    pub over_size: bool,
    pub off_square_pct: f64,
    pub not_square: bool,
    /// Not JPEG or PNG: the readers show it, but it is outside the library's
    /// shape and its size cannot be read here.
    pub other_format: bool,
    /// The read failed, or the header held no size. The reason, when the
    /// read itself failed.
    pub unreadable: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtCheck {
    /// Labels handed in.
    pub labels: usize,
    /// Of those, labels with an image address.
    pub with_image: usize,
    /// Distinct image addresses read.
    pub images: usize,
    /// Every image, flagged or not, most labels first.
    pub items: Vec<LabelArtItem>,
    pub low_px: u32,
    pub library_px: u32,
    pub square_tolerance_pct: f64,
    pub primary: Option<String>,
    /// The label art folder the local files were read from; None when no
    /// folder is set (then `locals` is empty).
    pub folder: Option<String>,
    /// One per label with a file in the folder (stage 3b).
    pub locals: Vec<LabelLocalItem>,
    /// Labels with no file in the folder, by name.
    pub no_local: Vec<String>,
}

/// A label's own file in the label art folder, read from its first bytes,
/// beside what is published for it. Flags as `LabelArtItem`'s, of the local
/// file. Hashes are not compared: none of the masters is byte-identical to
/// its published copy (re-encoded on the way out), so size and shape it is.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LabelLocalItem {
    pub name: String,
    pub file: String,
    /// "picked", "name", "close" or "fallback" (see `LabelArtMatch`).
    pub how: String,
    /// The hand pick that is gone, when `how` is "fallback".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lost: Option<String>,
    pub bytes: u64,
    pub dims: Option<(u32, u32)>,
    pub format: String,
    pub low_res: bool,
    pub over_size: bool,
    pub off_square_pct: f64,
    pub not_square: bool,
    pub other_format: bool,
    pub published_url: Option<String>,
    pub published_dims: Option<(u32, u32)>,
    /// How many labels show the published image.
    pub published_shared: usize,
    /// The published image is someone else's: a placeholder several labels
    /// show, or a label whose own file is a different one. Then this master
    /// has never been published. Two names for one label (`Earache` and
    /// `Earache Records`) share an image that IS their master: not this.
    pub published_not_own: bool,
    /// The published copy is a larger copy of the same shape. Never set when
    /// `published_not_own`: someone else's image is no copy of this one.
    pub published_larger: bool,
}

/// Low-res, over the publishing size, how far off square, not square — the
/// cover quality flags, for any image's dimensions.
fn shape_flags(dims: Option<(u32, u32)>) -> (bool, bool, f64, bool) {
    match dims {
        Some((w, h)) => {
            let long = w.max(h);
            let short = w.min(h);
            let off = if long == 0 { 0.0 } else { (long - short) as f64 / long as f64 };
            (long < COVER_LOW_PX, long > LIBRARY_COVER_PX, off, off > COVER_SQUARE_TOLERANCE)
        }
        None => (false, false, 0.0, false),
    }
}

/// The first 256 KB of a file: enough for any header the size is read from.
fn read_file_head(path: &std::path::Path) -> std::io::Result<(Vec<u8>, u64)> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = Vec::with_capacity(256 * 1024);
    f.take(256 * 1024).read_to_end(&mut head)?;
    Ok((head, len))
}

/// Every label's file in `folder`, read and set beside its published image.
fn label_locals(
    folder: &str,
    labels: &[LabelArtInput],
    items: &[LabelArtItem],
) -> Result<(Vec<LabelLocalItem>, Vec<String>), String> {
    let files = label_art_files(folder)?;
    let picks: Vec<LabelPickInput> = labels
        .iter()
        .map(|l| LabelPickInput { name: l.name.clone(), art_file: l.art_file.clone() })
        .collect();
    let (matches, _) = match_label_files(&files, &picks);
    // Which local file each published image's labels resolve to.
    let mut files_by_url: std::collections::HashMap<&str, Vec<Option<&str>>> = Default::default();
    for (m, l) in matches.iter().zip(labels) {
        files_by_url.entry(l.image_url.trim()).or_default().push(m.file.as_deref());
    }
    let published: std::collections::HashMap<&str, &LabelArtItem> =
        items.iter().map(|i| (i.url.as_str(), i)).collect();
    let mut out = Vec::new();
    let mut none = Vec::new();
    for (m, l) in matches.iter().zip(labels) {
        let Some(file) = m.file.clone() else {
            none.push(l.name.clone());
            continue;
        };
        let not_own = files_by_url.get(l.image_url.trim()).is_some_and(|fs| {
            let mine = Some(file.as_str());
            let differs = fs.iter().any(|f| f.is_some() && *f != mine);
            differs || (fs.len() >= 3 && fs.iter().any(|f| *f != mine))
        });
        let path = std::path::Path::new(folder.trim()).join(&file);
        let (head, bytes) = read_file_head(&path).unwrap_or_default();
        let format = image_format_wide(&head);
        let dims = blossom::image_dims(&head);
        let (low_res, over_size, off, not_square) = shape_flags(dims);
        let url = l.image_url.trim();
        let pubd = published.get(url).copied();
        let published_dims = pubd.and_then(|p| p.dims);
        out.push(LabelLocalItem {
            name: l.name.clone(),
            file,
            how: m.how.clone(),
            lost: m.lost.clone(),
            bytes,
            dims,
            format: format.to_string(),
            low_res,
            over_size,
            off_square_pct: (off * 1000.0).round() / 10.0,
            not_square,
            other_format: !head.is_empty() && !matches!(format, "jpeg" | "png"),
            published_url: (!url.is_empty()).then(|| url.to_string()),
            published_dims,
            published_shared: pubd.map(|p| p.labels.len()).unwrap_or(0),
            published_not_own: not_own,
            // Only a copy of this master can be "larger": a placeholder
            // or another label's image is not a copy of it.
            published_larger: !not_own
                && match (dims, published_dims) {
                    (Some(a), Some(b)) => blossom::is_larger_same_shape(a, b),
                    _ => false,
                },
        });
    }
    Ok((out, none))
}

/// `image_format` plus the other web formats a label image turns up in.
fn image_format_wide(b: &[u8]) -> &'static str {
    match image_format(b) {
        "other" if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" => "webp",
        "other" if b.starts_with(b"GIF8") => "gif",
        "other" if b.len() >= 12 && &b[4..8] == b"ftyp" && (&b[8..12] == b"avif" || &b[8..12] == b"avis") => "avif",
        f => f,
    }
}

/// The distinct image addresses among `labels`, each with the labels using
/// it (A–Z), most-used first, then by address. Labels with no `http` address
/// have no image to read and are left out.
fn group_label_images(labels: &[LabelArtInput]) -> Vec<(String, Vec<String>)> {
    let mut by_url: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for l in labels {
        let url = l.image_url.trim();
        if url.starts_with("http") {
            by_url.entry(url.to_string()).or_default().push(l.name.trim().to_string());
        }
    }
    let mut out: Vec<(String, Vec<String>)> = by_url
        .into_iter()
        .map(|(u, mut n)| {
            n.sort_by_key(|s| s.to_lowercase());
            n.dedup();
            (u, n)
        })
        .collect();
    out.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The same flags the cover quality group sets, from one image's first bytes
/// (or the reason they could not be read).
fn label_art_item(
    url: String,
    labels: Vec<String>,
    head: Result<Vec<u8>, String>,
    primary: Option<&str>,
) -> LabelArtItem {
    let host = url_host(&url);
    let on_primary = primary.is_some_and(|p| blossom::is_on_server(&url, p));
    let (format, dims, unreadable) = match &head {
        Ok(b) => {
            let f = image_format_wide(b);
            let d = blossom::image_dims(b);
            let why = (d.is_none() && matches!(f, "jpeg" | "png"))
                .then(|| "the header holds no size".to_string());
            (f, d, why)
        }
        Err(e) => ("other", None, Some(e.clone())),
    };
    let (low_res, over_size, off) = match dims {
        Some((w, h)) => {
            let long = w.max(h);
            let short = w.min(h);
            (
                long < COVER_LOW_PX,
                long > LIBRARY_COVER_PX,
                if long == 0 { 0.0 } else { (long - short) as f64 / long as f64 },
            )
        }
        None => (false, false, 0.0),
    };
    LabelArtItem {
        url,
        host,
        labels,
        dims,
        format: format.to_string(),
        on_primary,
        low_res,
        over_size,
        off_square_pct: (off * 1000.0).round() / 10.0,
        not_square: off > COVER_SQUARE_TOLERANCE,
        other_format: head.is_ok() && !matches!(format, "jpeg" | "png"),
        unreadable,
    }
}

/// Stage 1 of label art getting the covers' checks (docs/backlog.md, 4b):
/// read the first 128 KB of every published label image and flag the ones
/// outside the library's shape — low-res, over the publishing size, not
/// square, a format other than JPEG or PNG, or not on the primary Blossom server. Each
/// distinct address is read once, however many labels share it, up to eight
/// at a time, a failed read tried once more.
///
/// Read-only: nothing is downloaded whole, uploaded, written or published.
/// Emits `label-art:started` / `label-art:progress` (ImportProgress).
#[tauri::command]
async fn check_label_art(
    app: tauri::AppHandle,
    labels: Vec<LabelArtInput>,
    servers: Vec<String>,
    folder: Option<String>,
) -> Result<LabelArtCheck, String> {
    let started = app.clone();
    survey_label_art(labels, &servers, folder, move |done, total, name| {
        if done == 0 {
            let _ = started.emit("label-art:started", total);
        } else {
            let _ = started.emit(
                "label-art:progress",
                ImportProgress { current: done, total, current_dir: name.to_string() },
            );
        }
    })
    .await
}

/// The check without the app: `progress(0, total, "")` once, then
/// `progress(done, total, label)` per image read.
async fn survey_label_art(
    labels: Vec<LabelArtInput>,
    servers: &[String],
    folder: Option<String>,
    progress: impl Fn(usize, usize, &str),
) -> Result<LabelArtCheck, String> {
    use futures::stream::{self, StreamExt};
    let primary = blossom::normalize_servers(servers)
        .ok()
        .and_then(|s| s.into_iter().next());
    let with_image = labels.iter().filter(|l| l.image_url.trim().starts_with("http")).count();
    let groups = group_label_images(&labels);
    let n = groups.len();
    progress(0, n, "");
    let http = cover_http_client()?;
    let mut reads = stream::iter(groups.into_iter())
        .map(|(url, names)| {
            let http = http.clone();
            async move {
                let mut head = fetch_head(&http, &url, 128 * 1024).await;
                if head.is_err() {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    head = fetch_head(&http, &url, 128 * 1024).await;
                }
                (url, names, head)
            }
        })
        .buffer_unordered(8);
    let mut items = Vec::with_capacity(n);
    let mut done = 0usize;
    while let Some((url, names, head)) = reads.next().await {
        done += 1;
        progress(done, n, names.first().map(String::as_str).unwrap_or(""));
        items.push(label_art_item(url, names, head, primary.as_deref()));
    }
    items.sort_by(|a, b| b.labels.len().cmp(&a.labels.len()).then_with(|| a.url.cmp(&b.url)));
    // The local files: a listing and a header read each, off the runtime.
    let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    let (labels, items, locals, no_local) = match folder.clone() {
        Some(f) => tauri::async_runtime::spawn_blocking(move || {
            let r = label_locals(&f, &labels, &items);
            (labels, items, r)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|(labels, items, r)| r.map(|(lo, none)| (labels, items, lo, none)))?,
        None => (labels, items, Vec::new(), Vec::new()),
    };
    Ok(LabelArtCheck {
        labels: labels.len(),
        with_image,
        images: n,
        items,
        low_px: COVER_LOW_PX,
        library_px: LIBRARY_COVER_PX,
        square_tolerance_pct: COVER_SQUARE_TOLERANCE * 100.0,
        primary,
        folder,
        locals,
        no_local,
    })
}

#[cfg(test)]
mod label_art_tests {
    use super::*;

    fn label(name: &str, url: &str) -> LabelArtInput {
        LabelArtInput { name: name.into(), image_url: url.into(), art_file: None }
    }

    fn png_head(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b
    }

    #[test]
    fn a_shared_image_is_read_once_and_lists_every_label() {
        let g = group_label_images(&[
            label("Warp", "https://b.example/aa.jpg"),
            label("mute", "https://b.example/ph.png"),
            label("Ultra", "https://b.example/ph.png"),
            label("No Art", ""),
            label("Local", "file:///x.jpg"),
            label("Ultra", " https://b.example/ph.png "),
        ]);
        assert_eq!(g.len(), 2, "two addresses; empty and non-http left out");
        assert_eq!(g[0].0, "https://b.example/ph.png", "the most shared first");
        assert_eq!(g[0].1, ["mute", "Ultra"], "A–Z, a label listed twice counted once");
        assert_eq!(g[1].1, ["Warp"]);
    }

    /// The real survey over a label list exported from the app's storage:
    /// `NDISC_LABELS_JSON=<file of [{name, imageUrl}]> cargo test real_label_art -- --ignored --nocapture`.
    /// Network reads, read-only.
    #[test]
    #[ignore]
    fn real_label_art() {
        let Ok(path) = std::env::var("NDISC_LABELS_JSON") else { return };
        let labels: Vec<LabelArtInput> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let servers = vec![std::env::var("NDISC_BLOSSOM").unwrap_or_default()];
        let folder = std::env::var("NDISC_LABEL_DIR").ok();
        let c = tauri::async_runtime::block_on(survey_label_art(labels, &servers, folder, |_, _, _| {})).unwrap();
        let count = |f: &dyn Fn(&LabelArtItem) -> bool| c.items.iter().filter(|r| f(r)).count();
        println!(
            "{} labels, {} with an image, {} images · low-res {} · over {} · not square {} · other format {} · not on primary {} · unreadable {}",
            c.labels, c.with_image, c.images,
            count(&|r| r.low_res), count(&|r| r.over_size), count(&|r| r.not_square),
            count(&|r| r.other_format), count(&|r| !r.on_primary), count(&|r| r.unreadable.is_some()),
        );
        for r in c.items.iter().take(5) {
            println!("  {} labels · {:?} {} · {}", r.labels.len(), r.dims, r.format, r.url);
        }
        for r in c.items.iter().filter(|r| r.unreadable.is_some()).take(5) {
            println!("  unreadable: {:?} {}", r.unreadable, r.url);
        }
        if let Ok(out) = std::env::var("NDISC_LABEL_CHECK_OUT") {
            std::fs::write(out, serde_json::to_string(&c).unwrap()).unwrap();
        }
        let lc = |f: &dyn Fn(&LabelLocalItem) -> bool| c.locals.iter().filter(|r| f(r)).count();
        println!(
            "local: {} with a file, {} without · low-res {} · over {} · not square {} · other {} · placeholder published {} · published larger {}",
            c.locals.len(), c.no_local.len(),
            lc(&|r| r.low_res), lc(&|r| r.over_size), lc(&|r| r.not_square),
            lc(&|r| r.other_format), lc(&|r| r.published_not_own), lc(&|r| r.published_larger),
        );
    }

    #[test]
    fn the_flags_are_the_covers_flags() {
        let p = Some("https://blossom.example");
        let wide = label_art_item("https://blossom.example/a.png".into(), vec![], Ok(png_head(800, 400)), p);
        assert!(wide.format == "png" && !wide.other_format && wide.over_size && wide.not_square && !wide.low_res);
        assert_eq!(wide.off_square_pct, 50.0);
        assert!(wide.on_primary && !wide.other_format && wide.unreadable.is_none());

        let small = label_art_item("https://elsewhere.example/b.png".into(), vec![], Ok(png_head(300, 300)), p);
        assert!(small.low_res && !small.not_square && !small.on_primary);

        let webp = label_art_item("https://x/c".into(), vec![], Ok(b"RIFF\0\0\0\0WEBPVP8 ".to_vec()), p);
        assert_eq!(webp.format, "webp");
        assert!(webp.other_format && webp.dims.is_none() && webp.unreadable.is_none());

        let gone = label_art_item("https://x/d".into(), vec![], Err("fetch: 404".into()), p);
        assert_eq!(gone.unreadable.as_deref(), Some("fetch: 404"));
        assert!(!gone.other_format, "a failed read is unreadable, not another format");
    }
}

/// Write the cover list the "Local covers vs Blossom" result exports for
/// ncover's `From a list…` scope: one release folder per line, further
/// tab-separated columns for the operator. The front end builds the text from
/// the check it already holds; this only writes it.
#[tauri::command]
fn write_cover_list(dest_path: String, text: String) -> Result<(), String> {
    std::fs::write(dest_path.trim(), text).map_err(|e| format!("write {dest_path}: {e}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePublishedItem {
    pub id: i64,
    /// "ok", or the error.
    pub status: String,
    pub written: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePublishedCovers {
    pub saved: usize,
    pub results: Vec<SavePublishedItem>,
    /// Where the replaced local covers were moved, for this run.
    pub attic: String,
}

/// "Blossom is the right one": for each release, download its published cover
/// and make it the cover on disk — the batch form of the per-release save to
/// disk, with two differences. The download must hash to the SHA-256 its URL
/// names (a hash-addressed URL is required), and every `cover.*` it replaces
/// is MOVED, not deleted, into `<app data>/cover-attic/<run>/` with a line in
/// `cover-attic/log.tsv` (release id, original path, kept as, written).
///
/// Nothing is published or marked stale: afterwards the file on disk is the
/// published image, so the release is already in step.
/// Emits `cover-local:started` / `cover-local:progress`.
#[tauri::command]
async fn save_published_covers_to_disk(
    app: tauri::AppHandle,
    release_ids: Vec<i64>,
) -> Result<SavePublishedCovers, String> {
    let attic_root = app_data_dir(&app)?.join(if cfg!(debug_assertions) {
        "cover-attic-dev"
    } else {
        "cover-attic"
    });
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let attic = attic_root.join(format!("run-{stamp}"));
    let log_path = attic_root.join("log.tsv");
    let http = cover_http_client()?;

    let total = release_ids.len();
    let _ = app.emit("cover-local:started", total);
    let mut out = SavePublishedCovers {
        saved: 0,
        results: Vec::new(),
        attic: attic.to_string_lossy().into_owned(),
    };
    // Which release this run has already written each folder's cover for. Two
    // releases can share a `file_path` (nothing enforces otherwise), and a
    // folder holds one `cover.*`: the second would move the first's fresh file
    // into the attic and write its own, with both reported "ok". Nothing would
    // be lost — the attic keeps it — but the folder would quietly end up with
    // one of the two covers and no sign of which.
    let mut written_dirs: HashMap<PathBuf, i64> = HashMap::new();
    for (i, id) in release_ids.into_iter().enumerate() {
        let row: Option<(String, Option<String>, Option<String>)> = open(&app)?
            .query_row(
                "SELECT artist || ' — ' || title, file_path, cover_art_url FROM releases WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let name = row.as_ref().map(|r| r.0.clone()).unwrap_or_else(|| format!("release {id}"));
        let _ = app.emit(
            "cover-local:progress",
            ImportProgress { current: i + 1, total, current_dir: name },
        );
        // The folder this release would write, worked out before the download
        // so a clash costs nothing and says so.
        let target_dir = row.as_ref().and_then(|r| r.1.as_deref()).and_then(|f| {
            let p = PathBuf::from(f.trim());
            if p.is_dir() { Some(p) } else { p.parent().map(Path::to_path_buf) }
        });
        if let Some(first) = target_dir.as_ref().and_then(|d| written_dirs.get(d)).copied() {
            out.results.push(SavePublishedItem {
                id,
                status: format!(
                    "shares its folder with release {first}, whose cover this run already wrote; left alone"
                ),
                written: None,
            });
            continue;
        }
        let result: Result<String, String> = async {
            let (_, folder, url) = row.ok_or("release not found")?;
            let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).ok_or("no cover URL")?;
            let want = blossom::sha256_in_url(&url).ok_or("cover URL has no SHA-256 to check against")?;
            let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).ok_or("release has no folder")?;
            let dir = PathBuf::from(&folder);
            let dir = if dir.is_dir() { dir } else { dir.parent().map(Path::to_path_buf).ok_or("no folder")? };
            if !dir.is_dir() {
                return Err(format!("folder not found: {}", dir.display()));
            }
            let response = http
                .get(&url)
                .timeout(Duration::from_secs(60))
                .send()
                .await
                .map_err(|e| format!("fetch {url}: {e}"))?;
            if !response.status().is_success() {
                return Err(format!("fetch {url}: {}", response.status()));
            }
            let ct = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = response.bytes().await.map_err(|e| format!("read {url}: {e}"))?;
            if blossom::sha256_hex(&body) != want {
                return Err("download does not match the hash in its URL; nothing changed".into());
            }
            let ext = ext_for_content_type(ct.as_deref(), &url);
            let dest = dir.join(format!("cover.{ext}"));

            // Keep every cover.* this replaces (the destination included).
            let mut log = String::new();
            for p in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()).map(|e| e.path()) {
                let is_cover = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("cover"));
                if !(p.is_file() && is_cover && is_image_ext(&p)) {
                    continue;
                }
                let kept_dir = attic.join(id.to_string());
                std::fs::create_dir_all(&kept_dir).map_err(|e| format!("attic: {e}"))?;
                let kept = kept_dir.join(p.file_name().unwrap_or_default());
                if std::fs::rename(&p, &kept).is_err() {
                    std::fs::copy(&p, &kept).map_err(|e| format!("keep {}: {e}", p.display()))?;
                    std::fs::remove_file(&p).map_err(|e| format!("remove {}: {e}", p.display()))?;
                }
                log.push_str(&format!("{stamp}\t{id}\t{}\t{}\t{}\n", p.display(), kept.display(), dest.display()));
            }
            std::fs::write(&dest, &body).map_err(|e| format!("write {}: {e}", dest.display()))?;
            if !log.is_empty() {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .map_err(|e| format!("log: {e}"))?;
                let _ = f.write_all(log.as_bytes());
            }
            let dest_s = dest.to_string_lossy().into_owned();
            open(&app)?
                .execute(
                    "UPDATE releases SET cover_art_path = ?1, updated_at = strftime('%s','now') WHERE id = ?2",
                    params![dest_s, id],
                )
                .map_err(|e| e.to_string())?;
            Ok(dest_s)
        }
        .await;
        match result {
            Ok(written) => {
                out.saved += 1;
                if let Some(d) = target_dir {
                    written_dirs.insert(d, id);
                }
                out.results.push(SavePublishedItem { id, status: "ok".into(), written: Some(written) });
            }
            // Claimed only on success: a folder the run failed to write is
            // still the next release's to try.
            Err(e) => out.results.push(SavePublishedItem { id, status: e, written: None }),
        }
    }
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCoverUploadItem {
    pub id: i64,
    /// "ok", or the error.
    pub status: String,
    pub new_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCoverUploads {
    pub uploaded: usize,
    pub results: Vec<LocalCoverUploadItem>,
    pub warnings: Vec<String>,
}

/// Upload the local cover of each release in `release_ids`, exactly as the
/// per-release button does (`upload_local_cover`), one after another. A failure
/// is recorded and the run goes on. It does not publish: every uploaded
/// release is left stale for the ordinary publish step.
/// Emits `cover-local:started` / `cover-local:progress`.
#[tauri::command]
async fn upload_local_covers(
    app: tauri::AppHandle,
    release_ids: Vec<i64>,
    servers: Vec<String>,
) -> Result<LocalCoverUploads, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;

    let total = release_ids.len();
    let _ = app.emit("cover-local:started", total);
    let mut out = LocalCoverUploads {
        uploaded: 0,
        results: Vec::new(),
        warnings: Vec::new(),
    };
    for (i, id) in release_ids.into_iter().enumerate() {
        let name = open(&app)
            .ok()
            .and_then(|c| {
                c.query_row(
                    "SELECT artist || ' — ' || title FROM releases WHERE id = ?1",
                    params![id],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            })
            .unwrap_or_else(|| format!("release {id}"));
        let _ = app.emit(
            "cover-local:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: name,
            },
        );
        match upload_local_cover(&app, &http, &keys, &servers, id).await {
            Ok(up) => {
                out.uploaded += 1;
                out.warnings
                    .extend(up.warnings.into_iter().map(|w| format!("release {id}: {w}")));
                out.results.push(LocalCoverUploadItem {
                    id,
                    status: "ok".into(),
                    new_url: Some(up.url),
                });
            }
            Err(e) => out.results.push(LocalCoverUploadItem {
                id,
                status: e,
                new_url: None,
            }),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(out)
}

/// One label's image, as the Blossom move sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtMove {
    pub name: String,
    pub old_url: String,
    /// Set once moved.
    pub new_url: Option<String>,
    /// "ok" once moved, else the error.
    pub status: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtMigration {
    pub server: String,
    /// Labels that already pointed at the primary, or had no web image.
    pub skipped: usize,
    /// One entry per label that needed moving, in the order given.
    pub moves: Vec<LabelArtMove>,
    pub migrated: usize,
    pub errors: Vec<String>,
}

/// Move record-label images onto the primary Blossom server.
///
/// The labels are the UI's (`ndisc.labels`), so they are passed in and the new
/// addresses handed back: this command uploads and reports, and the caller
/// stores the result. Each image is fetched from the address it has now and
/// goes through the same checks as a cover. Every move is also written to
/// `label_image_migrations`, so the old address survives even if the caller
/// never gets to store the new one.
///
/// It does not publish. The labels manifest (kind:31238) carries these URLs,
/// and sending the new one is the ordinary publish-labels step.
#[tauri::command]
async fn migrate_label_art_to_blossom(
    app: tauri::AppHandle,
    servers: Vec<String>,
    labels: Vec<LabelInput>,
) -> Result<LabelArtMigration, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let primary = servers[0].clone();

    let mut skipped = 0usize;
    let mut moves: Vec<LabelArtMove> = Vec::new();
    for label in labels {
        let url = label.image_url.trim();
        let is_web = url.starts_with("https://") || url.starts_with("http://");
        if !is_web || blossom::is_on_server(url, &primary) {
            skipped += 1;
        } else {
            moves.push(LabelArtMove {
                name: label.name,
                old_url: url.to_string(),
                new_url: None,
                status: String::new(),
            });
        }
    }
    let mut result = LabelArtMigration {
        server: primary.clone(),
        skipped,
        moves,
        migrated: 0,
        errors: Vec::new(),
    };
    if result.moves.is_empty() {
        return Ok(result);
    }

    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;

    let total = result.moves.len();
    let _ = app.emit("label-art:started", total);

    let mut placeholders: HashMap<String, HashSet<String>> = HashMap::new();
    for item in &result.moves {
        if let Some(origin) = url_origin(&item.old_url) {
            if !placeholders.contains_key(&origin) {
                let _ = app.emit(
                    "label-art:progress",
                    ImportProgress {
                        current: 0,
                        total,
                        current_dir: format!("checking {origin} for placeholder images"),
                    },
                );
                let learned = learn_placeholders(&http, &origin).await;
                placeholders.insert(origin, learned);
            }
        }
    }

    // Several labels can share one image (an imprint and its parent).
    let mut by_url: HashMap<String, Result<StoredCover, String>> = HashMap::new();
    for (i, item) in result.moves.iter_mut().enumerate() {
        let _ = app.emit(
            "label-art:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: item.name.clone(),
            },
        );
        let outcome = match by_url.get(&item.old_url) {
            Some(known) => known.clone(),
            None => {
                let fresh = move_image(&http, &keys, &primary, &placeholders, &item.old_url).await;
                by_url.insert(item.old_url.clone(), fresh.clone());
                tokio::time::sleep(Duration::from_millis(100)).await;
                fresh
            }
        };
        let outcome = outcome.and_then(|stored| {
            let conn = open(&app)?;
            conn.execute(
                "INSERT INTO label_image_migrations (label, old_url, new_url, sha256, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![item.name, item.old_url, stored.url, stored.sha256, stored.bytes as i64],
            )
            .map_err(|e| e.to_string())?;
            Ok(stored)
        });
        match outcome {
            Ok(stored) => {
                item.new_url = Some(stored.url);
                item.status = "ok".into();
                result.migrated += 1;
            }
            Err(e) => {
                result.errors.push(format!("{}: {}", item.name, e));
                item.status = e;
            }
        }
    }

    Ok(result)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedImageMigration {
    pub server: String,
    /// Images already on the primary server, or not web addresses.
    pub skipped: usize,
    pub migrated: usize,
    /// Notes whose image list changed. Each is left needing a republish.
    pub notes: Vec<i64>,
    pub errors: Vec<String>,
}

/// Move feed-note images onto the primary Blossom server, as label art was
/// moved: fetch each from where it is now, check it (placeholder detection,
/// image sniffing), upload it, and record the move in `feed_image_migrations`
/// so the old address survives. Each note's image list is rewritten in place
/// and its publish state cleared, so it shows as a draft until republished.
/// It does not publish.
#[tauri::command]
async fn migrate_feed_images_to_blossom(
    app: tauri::AppHandle,
    servers: Vec<String>,
) -> Result<FeedImageMigration, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let primary = servers[0].clone();

    let notes: Vec<(i64, Vec<String>)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare("SELECT id, images FROM feed_notes ORDER BY id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok())
            .map(|(id, json)| (id, json_str_array(&json)))
            .collect()
    };

    let needs_move = |url: &str| {
        let url = url.trim();
        (url.starts_with("https://") || url.starts_with("http://"))
            && !blossom::is_on_server(url, &primary)
    };
    let mut result = FeedImageMigration {
        server: primary.clone(),
        skipped: 0,
        migrated: 0,
        notes: Vec::new(),
        errors: Vec::new(),
    };
    let total: usize = notes
        .iter()
        .map(|(_, imgs)| imgs.iter().filter(|u| needs_move(u)).count())
        .sum();
    result.skipped = notes.iter().map(|(_, imgs)| imgs.len()).sum::<usize>() - total;
    if total == 0 {
        return Ok(result);
    }

    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;

    // nostr.build (and others) answer 200 with a stock image for a missing
    // file; learn each host's placeholders first, as the cover moves do.
    let mut placeholders: HashMap<String, HashSet<String>> = HashMap::new();
    for (_, imgs) in &notes {
        for url in imgs.iter().filter(|u| needs_move(u)) {
            if let Some(origin) = url_origin(url) {
                if !placeholders.contains_key(&origin) {
                    let learned = learn_placeholders(&http, &origin).await;
                    placeholders.insert(origin, learned);
                }
            }
        }
    }

    let mut done = 0usize;
    for (note_id, imgs) in notes {
        let mut changed = false;
        let mut next: Vec<String> = Vec::with_capacity(imgs.len());
        for url in imgs {
            if !needs_move(&url) {
                next.push(url);
                continue;
            }
            done += 1;
            let _ = app.emit(
                "feed-images:progress",
                ImportProgress { current: done, total, current_dir: url.clone() },
            );
            match move_image(&http, &keys, &primary, &placeholders, url.trim()).await {
                Ok(stored) => {
                    let conn = open(&app)?;
                    conn.execute(
                        "INSERT INTO feed_image_migrations (note_id, old_url, new_url, sha256, bytes)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![note_id, url, stored.url, stored.sha256, stored.bytes as i64],
                    )
                    .map_err(|e| e.to_string())?;
                    next.push(stored.url);
                    changed = true;
                    result.migrated += 1;
                }
                Err(e) => {
                    result.errors.push(format!("note #{note_id}: {url}: {e}"));
                    next.push(url);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if changed {
            let json = serde_json::to_string(&next).map_err(|e| e.to_string())?;
            let conn = open(&app)?;
            conn.execute(
                "UPDATE feed_notes
                 SET images = ?1, last_published_at = NULL, last_published_event = NULL,
                     updated_at = strftime('%s','now')
                 WHERE id = ?2",
                params![json, note_id],
            )
            .map_err(|e| e.to_string())?;
            result.notes.push(note_id);
        }
    }
    Ok(result)
}

/// Upload a local image file for a feed note to Blossom (primary, then the
/// mirrors) and return its address for the note's image list. Changes no note:
/// the editor adds the address and the user saves the draft.
#[tauri::command]
async fn upload_feed_image(path: String, servers: Vec<String>) -> Result<String, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;
    let body = std::fs::read(&path).map_err(|e| format!("read {path}: {e}"))?;
    let stored = store_cover(&http, &keys, &servers[0], &body).await?;
    Ok(stored.url)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverMirroring {
    pub primary: String,
    pub mirrors: Vec<String>,
    /// Distinct images on the primary server — covers plus label art.
    pub covers: usize,
    /// Copies still to make — one per cover per mirror that lacks it.
    pub pending: usize,
    /// Copies made this run (0 in check-only mode).
    pub mirrored: usize,
    pub errors: Vec<String>,
}

/// The hash a primary-server cover URL names: `<server>/<sha256>[.ext]`.
fn blob_hash_in_url(url: &str, server: &str) -> Option<String> {
    let rest = url.trim().strip_prefix(server)?.strip_prefix('/')?;
    let name = rest.split(['?', '#']).next()?;
    let hash = name.split('.').next()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

/// Copy every cover on the primary Blossom server to the mirror servers.
///
/// With `fix = false` it reports how many copies are outstanding. With
/// `fix = true` each missing one is fetched back from the primary, checked
/// against its hash, and uploaded to the mirrors that lack it. What has been
/// sent is recorded per server, so a later run sends only what is new — and an
/// interrupted one is resumed by running it again.
///
/// Nothing a release publishes changes: its cover URL stays on the primary.
#[tauri::command]
async fn mirror_covers_to_blossom(
    app: tauri::AppHandle,
    servers: Vec<String>,
    // Other images on the primary to mirror alongside the covers — the label
    // art, whose URLs live in the UI's store and so have to be handed in.
    extra_urls: Vec<String>,
    fix: bool,
) -> Result<CoverMirroring, String> {
    let servers = blossom::normalize_servers(&servers)?;
    let primary = servers[0].clone();
    let mirrors: Vec<String> = servers[1..].to_vec();
    if mirrors.is_empty() {
        return Err("no mirror configured — add a second Blossom server first".into());
    }

    // (hash, url on the primary, mirrors that still lack it), in a stable order.
    let todo: Vec<(String, String, Vec<String>)>;
    let covers: usize;
    {
        let conn = open(&app)?;
        let mut by_hash: BTreeMap<String, String> = BTreeMap::new();
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT cover_art_url FROM releases
                  WHERE cover_art_url IS NOT NULL AND TRIM(cover_art_url) <> ''",
            )
            .map_err(|e| e.to_string())?;
        let urls = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for url in urls.filter_map(|r| r.ok()).chain(extra_urls) {
            if let Some(hash) = blob_hash_in_url(&url, &primary) {
                by_hash.entry(hash).or_insert_with(|| url.trim().to_string());
            }
        }
        covers = by_hash.len();

        let mut done: HashSet<(String, String)> = HashSet::new();
        let mut stmt = conn
            .prepare("SELECT sha256, server FROM cover_mirrors")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        done.extend(rows.filter_map(|r| r.ok()));

        todo = by_hash
            .into_iter()
            .filter_map(|(hash, url)| {
                let missing: Vec<String> = mirrors
                    .iter()
                    .filter(|m| !done.contains(&(hash.clone(), (*m).clone())))
                    .cloned()
                    .collect();
                (!missing.is_empty()).then_some((hash, url, missing))
            })
            .collect();
    }

    let mut result = CoverMirroring {
        primary,
        mirrors,
        covers,
        pending: todo.iter().map(|(_, _, missing)| missing.len()).sum(),
        mirrored: 0,
        errors: Vec::new(),
    };
    if !fix || todo.is_empty() {
        return Ok(result);
    }

    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let http = cover_http_client()?;

    let total = todo.len();
    let _ = app.emit("cover-mirror:started", total);
    for (i, (hash, url, missing)) in todo.iter().enumerate() {
        let _ = app.emit(
            "cover-mirror:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: url.clone(),
            },
        );
        let body = match fetch_bytes(&http, url).await {
            Ok(body) => body,
            Err(e) => {
                result.errors.push(e);
                continue;
            }
        };
        // The primary is ours, but a mirror must receive exactly the blob the
        // URL names — never whatever came back.
        let mime = match blossom::sniff_image(&body) {
            Some((_, mime)) if blossom::sha256_hex(&body) == *hash => mime,
            _ => {
                result.errors.push(format!("{url}: the primary returned something else"));
                continue;
            }
        };
        let failures = mirror_cover(&app, &http, &keys, missing, &body, mime, hash).await;
        result.mirrored += missing.len() - failures.len();
        result.errors.extend(failures);
    }
    result.pending -= result.mirrored;

    Ok(result)
}

/// Publish the user's Blossom server list (kind:10063, BUD-03).
///
/// A cover's URL names one server. This list names all of them, in order, so a
/// client that cannot reach that server can ask the others for the same hash.
/// Replaceable: each publish supersedes the last.
#[tauri::command]
async fn publish_blossom_servers(
    servers: Vec<String>,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let servers = blossom::normalize_servers(&servers)?;
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let mut tags = Vec::new();
    for server in &servers {
        tags.push(Tag::parse(["server", server.as_str()]).map_err(|e| e.to_string())?);
    }
    let event = EventBuilder::new(Kind::Custom(blossom::KIND_BLOSSOM_SERVERS), "")
        .tags(tags)
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);
    if accepted_by.is_empty() {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

// ---------------------------------------------------------------------------
// Nostr identity (keypair stored in OS keychain)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keypair {
    pub npub: String,
    pub nsec: String,
}

// Debug builds (`tauri dev`) use a separate keychain service so development
// signs in with its own identity and never reads or writes the real release
// nsec. Release builds keep KEYRING_SERVICE unchanged.
fn keyring_service() -> &'static str {
    if cfg!(debug_assertions) {
        "ndisc-dev"
    } else {
        KEYRING_SERVICE
    }
}

/// The keyring backend this build actually compiled in.
///
/// Reported to the UI so the footer can name the real store instead of assuming
/// one. Before 2026-09-22 the macOS build had no backend at all and fell through
/// to keyring's in-memory `mock`, while the UI hardcoded "libsecret" — it named
/// a Linux store, on macOS, for a key that was never written anywhere.
#[tauri::command]
fn keyring_backend() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else if cfg!(target_os = "windows") {
        "Windows Credential Manager"
    } else if cfg!(target_os = "linux") {
        "libsecret"
    } else {
        "none — in-memory mock, nothing is persisted"
    }
}

fn keyring_entry() -> Result<Entry, String> {
    Entry::new(keyring_service(), KEYRING_USER).map_err(|e| e.to_string())
}

fn store_nsec(nsec: &str) -> Result<(), String> {
    keyring_entry()?
        .set_password(nsec)
        .map_err(|e| e.to_string())
}

fn load_nsec() -> Result<Option<String>, String> {
    match keyring_entry()?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn keys_from_nsec(nsec: &str) -> Result<Keys, String> {
    let sk = SecretKey::from_bech32(nsec).map_err(|e| format!("invalid nsec: {e}"))?;
    Ok(Keys::new(sk))
}

#[tauri::command]
fn generate_keypair() -> Result<Keypair, String> {
    let keys = Keys::generate();
    let nsec = keys
        .secret_key()
        .to_bech32()
        .map_err(|e| e.to_string())?;
    let npub = keys
        .public_key()
        .to_bech32()
        .map_err(|e| e.to_string())?;
    store_nsec(&nsec)?;
    Ok(Keypair { npub, nsec })
}

#[tauri::command]
fn import_keypair(nsec: String) -> Result<String, String> {
    let nsec = nsec.trim().to_owned();
    let keys = keys_from_nsec(&nsec)?;
    let npub = keys
        .public_key()
        .to_bech32()
        .map_err(|e| e.to_string())?;
    store_nsec(&nsec)?;
    Ok(npub)
}

#[tauri::command]
fn get_npub() -> Result<Option<String>, String> {
    let Some(nsec) = load_nsec()? else {
        return Ok(None);
    };
    let keys = keys_from_nsec(&nsec)?;
    let npub = keys
        .public_key()
        .to_bech32()
        .map_err(|e| e.to_string())?;
    Ok(Some(npub))
}

#[tauri::command]
fn clear_keypair() -> Result<(), String> {
    match keyring_entry()?.delete_credential() {
        Ok(_) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Discogs API token (for the metadata enrichment pass)
// ---------------------------------------------------------------------------

fn discogs_token_entry() -> Result<Entry, String> {
    Entry::new(keyring_service(), KEYRING_USER_DISCOGS).map_err(|e| e.to_string())
}

fn load_discogs_token() -> Result<Option<String>, String> {
    match discogs_token_entry()?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn clear_discogs_token_inner() -> Result<(), String> {
    match discogs_token_entry()?.delete_credential() {
        Ok(_) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// Store (or, when given an empty string, clear) the Discogs personal access
// token. The token is never returned to the frontend — only its presence is,
// via get_discogs_token_status.
#[tauri::command]
fn set_discogs_token(token: String) -> Result<(), String> {
    let t = token.trim();
    if t.is_empty() {
        return clear_discogs_token_inner();
    }
    discogs_token_entry()?
        .set_password(t)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_discogs_token_status() -> Result<bool, String> {
    Ok(load_discogs_token()?.is_some())
}

#[tauri::command]
fn clear_discogs_token() -> Result<(), String> {
    clear_discogs_token_inner()
}

#[derive(Deserialize)]
struct DiscogsIdentity {
    username: String,
}

// Ask Discogs who a token belongs to (`GET /oauth/identity`). Checks `token`
// when given, else the one in the keyring, and returns the account's username
// so Setup can show it for the user to confirm. Stores nothing: the caller
// saves the token only once this has passed.
#[tauri::command]
async fn check_discogs_token(token: Option<String>) -> Result<String, String> {
    let token = match token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        Some(t) => t,
        None => load_discogs_token()?.ok_or("No Discogs token is stored.")?,
    };
    let client = reqwest::Client::builder()
        // Discogs rejects requests without a descriptive User-Agent.
        .user_agent("ndisc/0.1 (+https://github.com/xjmzx/ndisc)")
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get("https://api.discogs.com/oauth/identity")
        .header("Authorization", format!("Discogs token={}", token))
        .send()
        .await
        .map_err(|e| format!("Couldn't reach Discogs: {}", e))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("Discogs didn't accept this token.".into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("Discogs is limiting requests. Try again in a minute.".into());
    }
    if !status.is_success() {
        return Err(format!("Discogs answered HTTP {}.", status));
    }
    let body = resp.bytes().await.map_err(|e| e.to_string())?;
    serde_json::from_slice::<DiscogsIdentity>(&body)
        .map(|i| i.username)
        .map_err(|e| format!("Unexpected answer from Discogs: {}", e))
}

// ---------------------------------------------------------------------------
// Nostr publish (kind:31237 release events)
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RelayError {
    pub relay: String,
    pub error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishResult {
    pub event_id: String,
    pub naddr: String,
    pub accepted_by: Vec<String>,
    pub rejected: Vec<RelayError>,
}

fn release_d_tag(release_id: i64) -> String {
    format!("disco-vault:{}", release_id)
}

const REACTION_RELAYS_DEFAULT: &[&str] = &["wss://relay.nfunc.xyz"];

/// Publish a kind:7 reaction targeting one of the user's own releases.
/// Builds the replaceable address `31237:<my_pk>:disco-vault:<release_id>`
/// from the stored keys, signs the event, publishes to a small relay
/// set. Mirrors the ndisc.view reaction format ([a, p, k] tags) so the
/// web viewer aggregates desktop-published reactions the same way it
/// aggregates its own.
#[tauri::command]
async fn publish_reaction(
    release_id: i64,
    content: String,
) -> Result<PublishResult, String> {
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity in keychain".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let d = release_d_tag(release_id);
    let address = format!(
        "{}:{}:{}",
        u16::from(Kind::Custom(KIND_RELEASE)),
        keys.public_key(),
        d
    );

    let tags = vec![
        Tag::parse(["a", &address]).map_err(|e| e.to_string())?,
        Tag::parse(["p", &keys.public_key().to_string()]).map_err(|e| e.to_string())?,
        Tag::parse(["k", &KIND_RELEASE.to_string()]).map_err(|e| e.to_string())?,
    ];

    let event = EventBuilder::new(Kind::Reaction, &content)
        .tags(tags)
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let relays: Vec<String> = REACTION_RELAYS_DEFAULT.iter().map(|s| s.to_string()).collect();
    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    if accepted_by.is_empty() {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

/// Publish a kind:5 deletion event for one of our prior kind:7 reactions.
#[tauri::command]
async fn delete_reaction(
    reaction_event_id: String,
) -> Result<PublishResult, String> {
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity in keychain".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let tags = vec![
        Tag::parse(["e", &reaction_event_id]).map_err(|e| e.to_string())?,
        Tag::parse(["k", "7"]).map_err(|e| e.to_string())?,
    ];

    let event = EventBuilder::new(Kind::EventDeletion, "")
        .tags(tags)
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let relays: Vec<String> = REACTION_RELAYS_DEFAULT.iter().map(|s| s.to_string()).collect();
    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

fn build_naddr(keys: &Keys, d: &str, relays: &[String]) -> Result<String, String> {
    let relay_hints: Vec<RelayUrl> = relays
        .iter()
        .take(3)
        .filter_map(|r| RelayUrl::parse(r).ok())
        .collect();
    let coordinate = Coordinate::new(Kind::Custom(KIND_RELEASE), keys.public_key())
        .identifier(d.to_string());
    let nip19 = Nip19Coordinate::new(coordinate, relay_hints);
    nip19.to_bech32().map_err(|e| e.to_string())
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PublishProgress {
    current: usize,
    total: usize,
    title: String,
    artist: String,
    accepted_by: Vec<String>,
    rejected: Vec<RelayError>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishLibrarySummary {
    pub total: usize,
    pub published: usize,
    // Rows left untouched because there was nothing to do (e.g. unpublishing a
    // never-published or already-retracted release — no live event to retract).
    pub skipped: usize,
    pub failed: usize,
    // Rows refused because a locked collection holds them (§ 5a). Counted
    // apart from `skipped` so the UI can say why. Always 0 when unpublishing:
    // a lock never retracts and never blocks a retraction.
    pub locked: usize,
}

fn push_tag(tags: &mut Vec<Tag>, name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Ok(());
    }
    let tag = Tag::parse([name, value]).map_err(|e| e.to_string())?;
    tags.push(tag);
    Ok(())
}

/// The tag set and content a `kind:31237` for this release WOULD carry.
///
/// Split out of `release_event` so the content audit can compute the expected
/// wire form without signing or publishing. Both go through this, which is the
/// point: an audit that built its own idea of the tags could drift from the
/// emitter and start reporting phantom differences — or, worse, miss real ones.
/// There is exactly one definition of "what this release looks like on the
/// wire", and it lives here.
// ---------------------------------------------------------------------------
// Published sources (docs/multi-source-design-2026-12-09.md, stage 2)
//
// Each source of a release goes on the wire as one `acquired` tag, in order:
//   ["acquired", <name>, <colour>, "partial"?]
// <name> is the source's own name with any "(partial)" suffix taken off (the
// fourth element says it instead); <colour> is its dot colour as "#rrggbb", or
// "" for grey. Names and colours are the user's own, so a reader must draw
// what it's given rather than look them up in a list.
//
// The colours live in the frontend (its local storage: seeds plus the user's
// overrides), so the frontend hands them over with `set_source_palette`. They
// are kept in the config, so a publish works before the window has synced.
// ---------------------------------------------------------------------------

static SOURCE_PALETTE: std::sync::OnceLock<std::sync::RwLock<HashMap<String, String>>> =
    std::sync::OnceLock::new();

fn source_palette() -> &'static std::sync::RwLock<HashMap<String, String>> {
    SOURCE_PALETTE.get_or_init(|| std::sync::RwLock::new(HashMap::new()))
}

/// The key a source's colour is looked up by, as the frontend's `sourceKey`:
/// the "(partial)" suffix off, trimmed, lower-cased.
fn source_key(name: &str) -> (String, bool) {
    const SUFFIX: &str = "(partial)";
    let t = name.trim();
    let cut = t.len().saturating_sub(SUFFIX.len());
    if t.len() >= SUFFIX.len() && t.is_char_boundary(cut) && t[cut..].eq_ignore_ascii_case(SUFFIX) {
        return (t[..cut].trim().to_string(), true);
    }
    (t.to_string(), false)
}

fn valid_hex_colour(c: &str) -> Option<String> {
    let c = c.trim();
    (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()))
        .then(|| c.to_lowercase())
}

/// The frontend's source colours: name key → "#rrggbb". Names that draw grey
/// are simply absent. Replaces the table, in memory and in the config.
#[tauri::command]
fn set_source_palette(app: tauri::AppHandle, palette: HashMap<String, String>) -> Result<(), String> {
    let clean: HashMap<String, String> = palette
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim().to_lowercase();
            valid_hex_colour(&v).filter(|_| !key.is_empty()).map(|c| (key, c))
        })
        .collect();
    if let Ok(mut g) = source_palette().write() {
        *g = clean.clone();
    }
    write_config_patch(&app, &[("sourcePalette", serde_json::json!(clean))])
}

fn load_source_palette(app: &tauri::AppHandle) {
    let saved: HashMap<String, String> = read_config(app)
        .get("sourcePalette")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    if let Ok(mut g) = source_palette().write() {
        *g = saved;
    }
}

/// The `acquired` tags for a release's sources, in order.
fn acquired_tags(r: &Release) -> Vec<Vec<String>> {
    let names: Vec<String> = if r.source_labels.is_empty() {
        r.source_label.iter().cloned().collect()
    } else {
        r.source_labels.clone()
    };
    let palette = source_palette().read().ok();
    names
        .iter()
        .filter_map(|n| {
            let (base, partial) = source_key(n);
            if base.is_empty() {
                return None;
            }
            let colour = palette
                .as_ref()
                .and_then(|p| p.get(&base.to_lowercase()).cloned())
                .unwrap_or_default();
            let mut t = vec!["acquired".to_string(), base, colour];
            if partial {
                t.push("partial".to_string());
            }
            Some(t)
        })
        .collect()
}

fn release_wire_form(r: &Release) -> Result<(Vec<Tag>, String), String> {
    let d = release_d_tag(r.id.unwrap_or_default());
    let mut tags: Vec<Tag> = Vec::new();
    push_tag(&mut tags, "d", &d)?;
    push_tag(&mut tags, "title", &r.title)?;
    push_tag(&mut tags, "artist", &r.artist)?;
    if let Some(t) = r.release_type.as_deref() {
        push_tag(&mut tags, "type", t)?;
    }
    if let Some(c) = r.category.as_deref() {
        push_tag(&mut tags, "category", c)?;
    }
    if let Some(m) = r.medium.as_deref() {
        push_tag(&mut tags, "medium", m)?;
    }
    if let Some(f) = r.format.as_deref() {
        push_tag(&mut tags, "format", f)?;
    }
    if let Some(y) = r.year {
        push_tag(&mut tags, "year", &y.to_string())?;
    }
    if let Some(l) = r.label.as_deref() {
        push_tag(&mut tags, "label", l)?;
    }
    if let Some(c) = r.catalog_number.as_deref() {
        push_tag(&mut tags, "catalog", c)?;
    }
    if let Some(c) = r.country.as_deref() {
        push_tag(&mut tags, "country", c)?;
    }
    if let Some(c) = r.condition.as_deref() {
        push_tag(&mut tags, "condition", c)?;
    }
    if let Some(s) = r.source.as_deref() {
        if s.starts_with("http://") || s.starts_with("https://") {
            push_tag(&mut tags, "source", s)?;
        }
    }
    if let Some(d_id) = r.discogs_id {
        push_tag(&mut tags, "i", &format!("discogs:release:{}", d_id))?;
    }
    if let Some(mb) = r.musicbrainz_release_id.as_deref().filter(|m| is_mbid(m)) {
        push_tag(&mut tags, "i", &format!("musicbrainz:release:{}", mb))?;
    }
    // bandcamp_id is intentionally NOT emitted as an `i` tag: the frozen v2
    // schema's `i` namespace is discogs/musicbrainz only, with no Bandcamp slot.
    // The Bandcamp link reaches consumers via the in-contract `source` URL.
    if let Some(url) = r.cover_art_url.as_deref() {
        push_tag(&mut tags, "image", url)?;
    }

    // v2: 0–5 ordered `genre` tags, slot 0 → 4. Order on the wire IS the
    // priority order (first = primary). Density is enforced upstream by
    // set_release_genres so we just emit what's set; a Some in slot N+1
    // without a Some in slot N never lands in the DB.
    for slot in [
        r.genre_primary.as_deref(),
        r.genre_secondary.as_deref(),
        r.genre_tertiary.as_deref(),
        r.genre_quaternary.as_deref(),
        r.genre_quinary.as_deref(),
    ] {
        if let Some(g) = slot {
            push_tag(&mut tags, "genre", g)?;
        }
    }

    // v2 additive: expected total tracks (the release's canonical size). Local
    // present-count (track_count) is NOT published — only this release-level
    // total. Omitted when unknown. Consumers treat it as optional.
    if let Some(tt) = r.track_total.filter(|&n| n > 0) {
        push_tag(&mut tags, "tracks", &tt.to_string())?;
    }

    // v2 additive: total disc count (Discogs-enrichment-derived). A release
    // property like `tracks`; emitted only when > 0, omitted otherwise.
    if let Some(dt) = r.disc_total.filter(|&n| n > 0) {
        push_tag(&mut tags, "discs", &dt.to_string())?;
    }

    // v2 additive (2026-06): `video` — count of audio-visual files in the
    // release, emitted only when > 0. Presence marks the release as carrying
    // video; A/V-unaware consumers ignore it. See video-incubation note.
    if let Some(vc) = r.video_count.filter(|&n| n > 0) {
        push_tag(&mut tags, "video", &vc.to_string())?;
    }

    // v2 additive (2026-12): one `acquired` tag per source, in order. See
    // `acquired_tags` above.
    for t in acquired_tags(r) {
        tags.push(Tag::parse(t).map_err(|e| e.to_string())?);
    }

    let content = r.notes.clone().unwrap_or_default();
    Ok((tags, content))
}

fn release_event(keys: &Keys, r: &Release) -> Result<Event, String> {
    let (tags, content) = release_wire_form(r)?;
    EventBuilder::new(Kind::Custom(KIND_RELEASE), content)
        .tags(tags)
        .sign_with_keys(keys)
        .map_err(|e| e.to_string())
}

async fn build_client(keys: Keys, relays: &[String]) -> Client {
    let client = Client::builder().signer(keys).build();
    for url in relays {
        let _ = client.add_relay(url.as_str()).await;
    }
    client.connect().await;
    client
}

/// Liveness of one configured relay.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RelayHealth {
    pub relay: String,
    pub ok: bool,
    /// Round trip to a real answer, not just a socket — see check_one_relay.
    pub rtt_ms: Option<u64>,
    pub error: Option<String>,
}

async fn check_one_relay(url: String) -> RelayHealth {
    let started = std::time::Instant::now();
    let fail = |e: String| RelayHealth {
        relay: url.clone(),
        ok: false,
        rtt_ms: None,
        error: Some(e),
    };

    // No signer: this is a read-only liveness probe, nothing is signed or sent.
    let client = Client::builder().build();
    if let Err(e) = client.add_relay(url.as_str()).await {
        return fail(e.to_string());
    }
    client.connect().await;

    // Issue a trivial REQ rather than trusting the socket. A relay can accept
    // the websocket and then never answer (or reject the subscription); "the
    // TCP connection opened" is not the same claim as "this relay will serve
    // us", and the dot is asserting the latter.
    let filter = Filter::new().kind(Kind::Custom(KIND_RELEASE)).limit(1);
    let result = client.fetch_events(filter, Duration::from_secs(6)).await;
    let _ = client.shutdown().await;

    match result {
        Ok(_) => RelayHealth {
            relay: url,
            ok: true,
            rtt_ms: Some(started.elapsed().as_millis() as u64),
            error: None,
        },
        Err(e) => fail(e.to_string()),
    }
}

/// Probe every configured relay concurrently. Read-only.
#[tauri::command]
async fn check_relays(relays: Vec<String>) -> Result<Vec<RelayHealth>, String> {
    // Concurrent, not sequential: three relays each allowed a 6s timeout would
    // otherwise take 18s to report a single dead one.
    let handles: Vec<_> = relays
        .into_iter()
        .map(|url| tokio::spawn(check_one_relay(url)))
        .collect();

    let mut out = Vec::new();
    for h in handles {
        match h.await {
            Ok(health) => out.push(health),
            Err(e) => return Err(format!("relay check panicked: {e}")),
        }
    }
    Ok(out)
}

fn split_send_output(output: &Output<EventId>) -> (Vec<String>, Vec<RelayError>) {
    let accepted: Vec<String> = output.success.iter().map(|u| u.to_string()).collect();
    let rejected: Vec<RelayError> = output
        .failed
        .iter()
        .map(|(url, err)| RelayError {
            relay: url.to_string(),
            error: err.clone(),
        })
        .collect();
    (accepted, rejected)
}

/// The release coordinate a kind:31237 lives at: "31237:<pubkey>:disco-vault:<id>".
fn release_address(keys: &Keys, release_id: i64) -> String {
    format!(
        "{}:{}:{}",
        u16::from(Kind::Custom(KIND_RELEASE)),
        keys.public_key(),
        release_d_tag(release_id)
    )
}

/// Build the kind:5 that retracts a release.
///
/// Carries BOTH the `a` coordinate and an `e` tag per known event id. The `a`
/// tag alone is not enough: nostr-rs-relay (which relay.nfunc.xyz runs) only
/// implements NIP-09 deletion by event id, so an `a`-only deletion is stored
/// and never applied — the release stays live forever. strfry (nos.lol) honours
/// `a`. Sending both satisfies each without a second event.
///
/// `event_ids` may be empty (nothing known); the deletion is then `a`-only and
/// will only take on relays that support addressable deletion.
fn release_delete_event(
    keys: &Keys,
    release_id: i64,
    event_ids: &[String],
) -> Result<Event, String> {
    let mut tags = vec![
        Tag::parse(["a", &release_address(keys, release_id)])
            .map_err(|e| e.to_string())?,
        Tag::parse(["k", &KIND_RELEASE.to_string()]).map_err(|e| e.to_string())?,
    ];
    for id in event_ids {
        tags.push(Tag::parse(["e", id]).map_err(|e| e.to_string())?);
    }
    EventBuilder::new(Kind::EventDeletion, "")
        .tags(tags)
        .sign_with_keys(keys)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn unpublish_release(
    app: tauri::AppHandle,
    release_id: i64,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    // Name the live event explicitly when we know its id (see the doc comment
    // on release_delete_event). Rows published before that column existed have
    // none — "Reconcile relays" is the path that cleans those up.
    let known: Vec<String> = open(&app)?
        .query_row(
            "SELECT last_published_event_id FROM releases WHERE id = ?1",
            params![release_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten()
        .into_iter()
        .collect();

    let event = release_delete_event(&keys, release_id, &known)?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    // Clear publish-state markers on accepted deletion. The naddr stays a
    // valid address technically, but it points at nothing on relays that
    // honoured the deletion — so we treat the release as unpublished again.
    if !accepted_by.is_empty() {
        let conn = open(&app)?;
        conn.execute(
            "UPDATE releases
             SET last_published_at = NULL, last_published_naddr = NULL,
                 last_published_event_id = NULL,
                 publish_state = CASE WHEN publish_state IN ('published','stale')
                                      THEN 'retracted' ELSE publish_state END
             WHERE id = ?1",
            params![release_id],
        )
        .map_err(|e| e.to_string())?;
    }

    // Best-effort manifest refresh so a retraction drops the release from
    // published.json without a manual export (never fails the unpublish).
    if !accepted_by.is_empty() {
        let _ = write_published_manifest(&app);
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

// ---------------------------------------------------------------------------
// Duplicate detection — suggest suspect same-release rows (never auto-acts)
// ---------------------------------------------------------------------------

/// Normalise a title/artist for duplicate grouping: lowercase, keep only
/// alphanumerics. So "No Comment_0007" == "No Comment 0007" == "nocomment0007",
/// but "Vol.1"/"Vol.2" and "0002"/"0007" stay distinct.
fn dup_norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    /// The shared normalized key (`artist|title`) — stable id for dismissal.
    pub key: String,
    /// The suspect rows (2+), full records for a side-by-side comparison.
    pub releases: Vec<Release>,
}

/// Suspected-duplicate groups: releases sharing a normalized artist+title key.
/// Read-only — this only surfaces candidates for the review UI; nothing is
/// merged or deleted. Groups of 2+ are returned, largest first then by artist.
#[tauri::command]
fn find_duplicate_groups(app: tauri::AppHandle) -> Result<Vec<DuplicateGroup>, String> {
    let conn = open(&app)?;
    let sql = format!("SELECT {RELEASE_SELECT_COLS} FROM releases");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], row_to_release).map_err(|e| e.to_string())?;

    let mut groups: HashMap<String, Vec<Release>> = HashMap::new();
    for r in rows {
        let r = r.map_err(|e| e.to_string())?;
        let a = dup_norm(&r.artist);
        let t = dup_norm(&r.title);
        if a.is_empty() && t.is_empty() {
            continue; // a blank artist+title shouldn't cluster
        }
        groups.entry(format!("{a}|{t}")).or_default().push(r);
    }

    let mut out: Vec<DuplicateGroup> = groups
        .into_iter()
        .filter(|(_, v)| v.len() >= 2)
        .map(|(key, mut releases)| {
            releases.sort_by_key(|r| r.id.unwrap_or_default());
            DuplicateGroup { key, releases }
        })
        .collect();
    out.sort_by(|a, b| {
        b.releases
            .len()
            .cmp(&a.releases.len())
            .then_with(|| {
                a.releases[0]
                    .artist
                    .to_lowercase()
                    .cmp(&b.releases[0].artist.to_lowercase())
            })
            .then_with(|| a.releases[0].title.to_lowercase().cmp(&b.releases[0].title.to_lowercase()))
    });
    Ok(out)
}

// ---------------------------------------------------------------------------
// Merge — collapse two rows that are one logical release into one
// ---------------------------------------------------------------------------

fn str_nonempty(s: &Option<String>) -> bool {
    s.as_deref().map(|x| !x.trim().is_empty()).unwrap_or(false)
}

/// Fold a String field: the survivor's own non-empty value always wins; the
/// loser fills only a gap. Records the field name + whether it's a wire field
/// (carried on the kind:31237 event) when the loser's value is taken.
fn fold_str(
    folded: &mut Vec<String>,
    wire_changed: &mut bool,
    name: &str,
    wire: bool,
    surv: Option<String>,
    lose: Option<String>,
) -> Option<String> {
    if str_nonempty(&surv) {
        return surv;
    }
    if str_nonempty(&lose) {
        folded.push(name.to_string());
        if wire {
            *wire_changed = true;
        }
        return lose;
    }
    surv
}

/// Fold an Option<i64> field (0/negative treated as absent for counts).
fn fold_i64(
    folded: &mut Vec<String>,
    wire_changed: &mut bool,
    name: &str,
    wire: bool,
    surv: Option<i64>,
    lose: Option<i64>,
) -> Option<i64> {
    if surv.map(|n| n > 0).unwrap_or(false) {
        return surv;
    }
    if lose.map(|n| n > 0).unwrap_or(false) {
        folded.push(name.to_string());
        if wire {
            *wire_changed = true;
        }
        return lose;
    }
    surv.or(lose)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSummary {
    pub survivor_id: i64,
    /// Field names the survivor absorbed from the loser (empty gaps it filled).
    pub folded_fields: Vec<String>,
    /// The loser had a live kind:31237 that we retracted before deleting it.
    pub loser_retracted: bool,
    /// The survivor was published and a wire field changed, so it was flagged
    /// stale for re-publish.
    pub survivor_marked_stale: bool,
}

/// Merge two rows that are the same logical release (a physical Discogs row and
/// its digital Bandcamp/folder twin). The SURVIVOR keeps every non-empty field
/// it already has and absorbs the LOSER's values only where the survivor is
/// empty — provenance (file_path, bandcamp_id, source, discogs_id, covers,
/// source_label), counts, descriptive metadata, and genres (only when the
/// survivor has none). The loser is then deleted. If the loser has a live
/// kind:31237 it is RETRACTED first (kind:5) so no naddr is stranded; if that
/// retraction is rejected by every relay the merge aborts rather than orphan an
/// event. If the survivor is published and a WIRE field changed, it is marked
/// stale so the enriched release re-publishes. Callers pass survivor == the
/// published row (see the UI), so the common path retracts nothing.
// ---- duplicate resolution: audit a folder, then trash the losing copy -------

/// What a release's folder actually contains — the evidence for choosing which
/// duplicate to keep. Purely read-only.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAudit {
    pub dir: String,
    pub exists: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    /// Distinct "codec sr/depth" summaries across the audio files, e.g.
    /// "flac 192000/24" — reveals a 24/192 copy vs a 16/44.1 one at a glance.
    pub formats: Vec<String>,
    /// Audio file names, so the UI can show what only ONE copy has (the guard
    /// against trashing away a hidden/bonus track).
    pub tracks: Vec<String>,
}

#[tauri::command]
fn audit_release_folder(app: tauri::AppHandle, release_id: i64) -> Result<FolderAudit, String> {
    let release = get_release(app, release_id)?
        .ok_or_else(|| format!("release {release_id} not found"))?;
    let dir = release.file_path.unwrap_or_default();
    let mut out = FolderAudit {
        dir: dir.clone(),
        exists: false,
        file_count: 0,
        total_bytes: 0,
        formats: Vec::new(),
        tracks: Vec::new(),
    };
    let p = PathBuf::from(&dir);
    if dir.trim().is_empty() || !p.is_dir() {
        return Ok(out);
    }
    out.exists = true;
    // Spans disc subfolders for a collapsed multi-disc release.
    let files = gather_release_audio(&p);
    for f in &files {
        out.file_count += 1;
        out.total_bytes += std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        if let Some(n) = f.file_name().and_then(|n| n.to_str()) {
            out.tracks.push(n.to_owned());
        }
    }
    let info = read_dir_tags(&files);
    let fmt = build_format_string(&info);
    if !fmt.trim().is_empty() {
        out.formats.push(fmt);
    }
    Ok(out)
}

/// What a folder is compared by: the real folder on disk, not how its path is
/// written. macOS opens one folder by several spellings (an accent composed or
/// decomposed, another case), and an Apple Music export and a folder scan
/// write them differently. A folder that isn't there is compared as written.
fn folder_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The folders a scan leaves alone.
struct KnownFolders {
    /// A release's own folder.
    used: HashSet<PathBuf>,
    /// Taken out of the catalogue on purpose (`merged_paths`).
    ignored: HashSet<PathBuf>,
}

impl KnownFolders {
    fn load(conn: &Connection) -> Result<Self, String> {
        let keys = |sql: &str| -> Result<HashSet<PathBuf>, String> {
            conn.prepare(sql)
                .map_err(|e| e.to_string())?
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .map(|p| p.map(|p| folder_key(Path::new(&p))).map_err(|e| e.to_string()))
                .collect()
        };
        Ok(Self {
            used: keys("SELECT file_path FROM releases WHERE file_path IS NOT NULL AND TRIM(file_path) <> ''")?,
            ignored: keys("SELECT path FROM merged_paths")?,
        })
    }
}

/// Another release that uses a folder, or one inside it.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FolderUser {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// The very same folder, not one inside it.
    pub same: bool,
}

/// Every release but `except` whose folder is `dir` or sits inside it. Several
/// entries can point at one folder (a DVD's mixes catalogued one by one), and
/// then the folder isn't any single entry's to trash or ignore. Real paths are
/// compared, so a symlink or a trailing slash doesn't hide a match.
fn folder_users(conn: &Connection, dir: &Path, except: Option<i64>) -> Result<Vec<FolderUser>, String> {
    let dir = folder_key(dir);
    let mut stmt = conn
        .prepare(
            "SELECT id, artist, title, file_path FROM releases
              WHERE file_path IS NOT NULL AND TRIM(file_path) <> '' ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<Vec<(i64, String, String, String)>>>()
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter(|(id, ..)| Some(*id) != except)
        .filter_map(|(id, artist, title, path)| {
            let p = folder_key(Path::new(path.trim()));
            p.starts_with(&dir).then(|| FolderUser { id, artist, title, same: p == dir })
        })
        .collect())
}

/// The refusal for trashing `dir`, which would take other releases' files too.
fn refuse_if_used(conn: &Connection, dir: &Path, except: Option<i64>) -> Result<(), String> {
    let users = folder_users(conn, dir, except)?;
    match users.first() {
        None => Ok(()),
        Some(u) => Err(format!(
            "refused: {} by \"{} — {}\"{}. Nothing was trashed.",
            if u.same { "that folder is also used" } else { "a folder inside it is used" },
            u.artist,
            u.title,
            if users.len() > 1 { format!(" and {} more", users.len() - 1) } else { String::new() },
        )),
    }
}

/// Which other releases use this one's folder, for the delete dialog.
#[tauri::command]
async fn release_folder_users(app: tauri::AppHandle, release_id: i64) -> Result<Vec<FolderUser>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = get_release(app.clone(), release_id)?
            .and_then(|r| r.file_path)
            .unwrap_or_default();
        if dir.trim().is_empty() {
            return Ok(Vec::new());
        }
        folder_users(&open(&app)?, Path::new(dir.trim()), Some(release_id))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Shared guard for "we are about to move a directory to the Trash". Every check
/// here is a REFUSAL, not a warning: the path must be non-empty, resolve to a
/// real directory, and live INSIDE the configured library root. Also measures
/// what is about to move, before it moves, so the summary can be truthful.
/// Used by both duplicate resolution and delete-with-files — guard logic like
/// this is the last thing that should be duplicated.
fn guard_library_dir(
    app: &tauri::AppHandle,
    dir: &str,
) -> Result<(PathBuf, usize, u64), String> {
    if dir.trim().is_empty() {
        return Err("that release has no folder on disk — nothing to trash".into());
    }
    let target = PathBuf::from(dir)
        .canonicalize()
        .map_err(|e| format!("{dir}: {e}"))?;
    if !target.is_dir() {
        return Err(format!("not a directory: {}", target.display()));
    }
    // Inside ANY library root (the primary or one from roots.json).
    let roots = canonical_roots(app);
    if roots.is_empty() {
        return Err("library root: no library folder is set, or none is there".into());
    }
    if !roots.iter().any(|root| target.starts_with(root)) {
        let names: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
        return Err(format!(
            "refused: {} is outside the library roots ({})",
            target.display(),
            names.join(", ")
        ));
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(&target) {
        for e in rd.filter_map(|e| e.ok()) {
            if e.path().is_file() {
                files += 1;
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    Ok((target, files, bytes))
}

/// Delete a release AND move its folder to the OS trash — the "I don't want this
/// music any more" action, as opposed to plain delete which only drops the row.
///
/// Offered for UNPUBLISHED releases only. A live `kind:31237` must be retracted
/// first (Unpublish), otherwise we would leave an `naddr` advertising a release
/// whose files no longer exist. Deliberately a refusal rather than an automatic
/// retraction: silently un-publishing something as a side effect of a delete is
/// too surprising for an irreversible action.
///
/// No `merged_paths` entry — the folder is gone, so there is nothing for a
/// rescan to re-import, and if the user restores it from Trash then re-importing
/// it is the correct behaviour.
#[tauri::command]
async fn delete_release_with_files(
    app: tauri::AppHandle,
    release_id: i64,
) -> Result<ResolveSummary, String> {
    let release = get_release(app.clone(), release_id)?
        .ok_or_else(|| format!("release {release_id} not found"))?;
    if release.last_published_naddr.is_some()
        || matches!(
            release.publish_state.as_deref(),
            Some("published") | Some("stale")
        )
    {
        return Err("that release is published — Unpublish it first, so no naddr \
                    is left pointing at files that no longer exist"
            .into());
    }
    let dir = release.file_path.clone().unwrap_or_default();
    let (target, files, bytes) = guard_library_dir(&app, &dir)?;
    refuse_if_used(&open(&app)?, &target, Some(release_id))?;

    let moved = target.clone();
    tauri::async_runtime::spawn_blocking(move || trash::delete(&moved))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("trash failed for {}: {e}", target.display()))?;

    let conn = open(&app)?;
    conn.execute("DELETE FROM releases WHERE id = ?1", params![release_id])
        .map_err(|e| e.to_string())?;

    Ok(ResolveSummary {
        trashed_dir: dir,
        files,
        bytes,
        retracted: false,
    })
}

/// Delete a release AND record its folder in `merged_paths` so a rescan will not
/// re-import it — the middle option between plain delete (which re-imports the
/// folder on the next scan) and trashing (which removes the files). The files
/// are left exactly where they are; only the catalogue forgets them, durably.
/// `trashed = 0`: the folder is intact, this is "not its own release", not "gone".
/// Undoable via `forget_merged_path` + `restore_release`.
#[tauri::command]
fn delete_release_ignore_path(
    app: tauri::AppHandle,
    release_id: i64,
) -> Result<String, String> {
    let release = get_release(app.clone(), release_id)?
        .ok_or_else(|| format!("release {release_id} not found"))?;
    let dir = release.file_path.unwrap_or_default().trim().to_owned();
    if dir.is_empty() {
        return Err("that release has no folder to ignore — plain delete already \
                    keeps it out until you re-add it"
            .into());
    }
    let conn = open(&app)?;
    // Only the same folder matters here: an ignored path hides nothing inside it.
    if let Some(u) = folder_users(&conn, Path::new(&dir), Some(release_id))?
        .into_iter()
        .find(|u| u.same)
    {
        return Err(format!(
            "refused: that folder is also used by \"{} — {}\", so it can't be ignored. \
             Nothing was removed.",
            u.artist, u.title
        ));
    }
    conn.execute("DELETE FROM releases WHERE id = ?1", params![release_id])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO merged_paths (path, survivor_id, trashed)
         VALUES (?1, NULL, 0)",
        params![dir],
    )
    .map_err(|e| e.to_string())?;
    Ok(dir)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedPath {
    pub path: String,
    pub survivor_id: Option<i64>,
    /// The survivor's artist/title, when that release still exists.
    pub survivor_artist: Option<String>,
    pub survivor_title: Option<String>,
    pub trashed: bool,
    pub merged_at: i64,
    pub exists: bool,
    /// The folder has audio a rescan would import as this path — directly, or
    /// in disc subfolders (CD1, Disc 2…) that collapse onto it. These are the
    /// rows actively hiding music.
    pub has_audio: bool,
}

/// Does `dir` hold audio that the importer would key on `dir` itself? Mirrors
/// `import_directory_blocking`: audio directly inside, or inside disc-named
/// subfolders (which `release_dir` collapses onto the parent).
fn dir_has_release_audio(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.is_file() && is_audio(&p) {
            return true;
        }
        let is_disc = p.is_dir()
            && p.file_name()
                .and_then(|n| n.to_str())
                .map(is_disc_dir_name)
                .unwrap_or(false);
        if is_disc {
            if let Ok(sub) = std::fs::read_dir(&p) {
                if sub
                    .filter_map(|e| e.ok())
                    .any(|e| e.path().is_file() && is_audio(&e.path()))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Every folder a rescan is told to skip, newest first, with whether it is
/// still on disk with audio in it. Read-only.
#[tauri::command]
async fn list_merged_paths(app: tauri::AppHandle) -> Result<Vec<MergedPath>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT m.path, m.survivor_id, r.artist, r.title, m.trashed, m.merged_at
                 FROM merged_paths m
                 LEFT JOIN releases r ON r.id = m.survivor_id
                 ORDER BY m.merged_at DESC, m.path",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)? != 0,
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|(path, survivor_id, artist, title, trashed, merged_at)| {
                let dir = Path::new(&path);
                let exists = dir.is_dir();
                let has_audio = exists && dir_has_release_audio(dir);
                MergedPath {
                    path,
                    survivor_id,
                    survivor_artist: artist,
                    survivor_title: title,
                    trashed,
                    merged_at,
                    exists,
                    has_audio,
                }
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Un-ignore a folder: drop its `merged_paths` row so a rescan imports it again.
/// Undoes delete-and-ignore, and is the general escape hatch for a path that was
/// merged/ignored and is now wanted back.
#[tauri::command]
fn forget_merged_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let conn = open(&app)?;
    conn.execute("DELETE FROM merged_paths WHERE path = ?1", params![path])
        .map_err(|e| e.to_string())?;
    refresh_suite_manifests(&app);
    Ok(())
}

/// Move an ignored folder to the OS trash and keep its `merged_paths` row,
/// now marked `trashed = 1`, so a copy restored from the Trash (or re-ripped
/// into the same path) still isn't imported. Un-ignore (`forget_merged_path`)
/// is the override for a folder you want back.
///
/// Refuses unless the path is an ignored folder, sits strictly inside the
/// library root, and holds no folder a release in the catalogue points at.
#[tauri::command]
async fn trash_ignored_folder(app: tauri::AppHandle, path: String) -> Result<ResolveSummary, String> {
    let (target, files, bytes) = check_ignored_folder_trashable(&app, &path)?;
    let moved = target.clone();
    tauri::async_runtime::spawn_blocking(move || trash::delete(&moved))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("trash failed for {}: {e}", target.display()))?;
    open(&app)?
        .execute("UPDATE merged_paths SET trashed = 1 WHERE path = ?1", params![path])
        .map_err(|e| e.to_string())?;
    refresh_suite_manifests(&app);
    Ok(ResolveSummary { trashed_dir: path, files, bytes, retracted: false })
}

/// The refusals for `trash_ignored_folder`, kept synchronous so no database
/// handle is held across the await.
fn check_ignored_folder_trashable(
    app: &tauri::AppHandle,
    path: &str,
) -> Result<(PathBuf, usize, u64), String> {
    let app = app.clone();
    let conn = open(&app)?;
    let known: bool = conn
        .query_row("SELECT 1 FROM merged_paths WHERE path = ?1", params![path], |_| Ok(true))
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or(false);
    if !known {
        return Err(format!("{path} is not an ignored folder"));
    }
    let (target, files, bytes) = guard_library_dir(&app, path)?;
    if canonical_roots(&app).iter().any(|root| *root == target) {
        return Err("refused: that is a library root itself".into());
    }
    refuse_if_used(&conn, &target, None)?;
    Ok((target, files, bytes))
}

/// Drop ignored-folder rows whose folder is no longer on disk. Rows marked
/// trashed are kept on purpose: they are what stops a restored copy from being
/// re-imported. Returns how many rows were dropped.
#[tauri::command]
async fn clear_missing_ignored_folders(app: tauri::AppHandle) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // Guard: with the library folder missing (an unmounted drive), every
        // ignored folder reads as gone, and this would empty the whole ignore
        // list — after which a rescan re-imports everything merged away.
        let root = library_root(&app)?;
        if !Path::new(&root).is_dir() {
            return Err(format!(
                "The library folder {} isn't there (is the drive mounted?). Nothing was cleared.",
                root
            ));
        }
        // The same guard per extra root: folders under a root that isn't
        // there are kept, not read as gone.
        let missing_roots: Vec<PathBuf> = discovery_roots(&app)
            .iter()
            .filter(|r| !r.primary && !Path::new(r.path.trim()).is_dir())
            .map(|r| PathBuf::from(r.path.trim()))
            .collect();
        let conn = open(&app)?;
        let paths: Vec<String> = conn
            .prepare("SELECT path FROM merged_paths WHERE trashed = 0")
            .map_err(|e| e.to_string())?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .filter(|p| !Path::new(p).is_dir())
            .filter(|p| !missing_roots.iter().any(|m| Path::new(p).starts_with(m)))
            .collect();
        for p in &paths {
            conn.execute("DELETE FROM merged_paths WHERE path = ?1", params![p])
                .map_err(|e| e.to_string())?;
        }
        Ok(paths.len())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveSummary {
    pub trashed_dir: String,
    pub files: usize,
    pub bytes: u64,
    /// True when the removed release had a live event that we retracted first.
    pub retracted: bool,
}

/// Resolve a duplicate: move the LOSING release's folder to the OS trash, drop
/// its row, and remember the path so a rescan cannot re-import it.
///
/// Deliberately conservative — every one of these is a refusal, not a warning:
///   • the folder must be inside the configured library root,
///   • it must exist and be a directory,
///   • it must not be the survivor's own folder,
///   • a live published event is retracted FIRST (aborting if no relay accepts),
///     so we never strand an naddr pointing at a release we deleted.
/// Files go to the desktop Trash (recoverable there); ndisc itself cannot undo it.
#[tauri::command]
async fn resolve_duplicate(
    app: tauri::AppHandle,
    keep_id: i64,
    trash_id: i64,
    relays: Vec<String>,
) -> Result<ResolveSummary, String> {
    if keep_id == trash_id {
        return Err("cannot resolve a release against itself".into());
    }
    let keep = get_release(app.clone(), keep_id)?
        .ok_or_else(|| format!("release {keep_id} not found"))?;
    let loser = get_release(app.clone(), trash_id)?
        .ok_or_else(|| format!("release {trash_id} not found"))?;

    let dir = loser.file_path.clone().unwrap_or_default();
    let (target, files, bytes) = guard_library_dir(&app, &dir)?;
    // Never the copy being kept.
    if let Some(k) = keep.file_path.as_deref() {
        if let Ok(kp) = PathBuf::from(k).canonicalize() {
            if kp == target {
                return Err("both releases point at the SAME folder — nothing to trash".into());
            }
        }
    }
    // Nor any other release's, including one kept inside this folder.
    refuse_if_used(&open(&app)?, &target, Some(trash_id))?;

    // Retract before deleting, so no naddr is left pointing at a dead release.
    let live = loser.last_published_naddr.is_some()
        || matches!(loser.publish_state.as_deref(), Some("published") | Some("stale"));
    let mut retracted = false;
    if live {
        let res = unpublish_release(app.clone(), trash_id, relays.clone()).await?;
        if res.accepted_by.is_empty() {
            return Err(format!(
                "aborted: could not retract that release's live event from any relay ({} rejected). Nothing was trashed.",
                res.rejected.len()
            ));
        }
        retracted = true;
    }

    let moved = target.clone();
    tauri::async_runtime::spawn_blocking(move || trash::delete(&moved))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("trash failed for {}: {e}", target.display()))?;

    let conn = open(&app)?;
    conn.execute("DELETE FROM releases WHERE id = ?1", params![trash_id])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO merged_paths (path, survivor_id, trashed)
         VALUES (?1, ?2, 1)",
        params![dir, keep_id],
    )
    .map_err(|e| e.to_string())?;
    pass_on_merged(&conn, trash_id, keep_id)?;
    refresh_suite_manifests(&app);

    Ok(ResolveSummary {
        trashed_dir: dir,
        files,
        bytes,
        retracted,
    })
}

#[tauri::command]
async fn merge_releases(
    app: tauri::AppHandle,
    survivor_id: i64,
    loser_id: i64,
    relays: Vec<String>,
) -> Result<MergeSummary, String> {
    if survivor_id == loser_id {
        return Err("cannot merge a release with itself".into());
    }
    let survivor = get_release(app.clone(), survivor_id)?
        .ok_or_else(|| format!("survivor release {survivor_id} not found"))?;
    let loser = get_release(app.clone(), loser_id)?
        .ok_or_else(|| format!("loser release {loser_id} not found"))?;
    // Kept aside because the fold consumes it: if the loser had its OWN folder
    // that the survivor doesn't end up owning, that folder is left on disk with
    // no row — and the next library rescan re-imports it as a fresh release,
    // resurrecting the duplicate you just merged. Recorded below so it doesn't.
    let loser_dir = loser.file_path.clone();

    // Links combine too, and before anything is retracted: too many refuses.
    let link_state = |r: &Release| LinkState {
        discogs_id: r.discogs_id,
        musicbrainz_release_id: r.musicbrainz_release_id.clone(),
        source: r.source.clone(),
        more_links: r.more_links.clone(),
    };
    let links = merge_links(&link_state(&survivor), &link_state(&loser))?;
    let had_links = link_state(&survivor).links().len();

    let mut folded: Vec<String> = Vec::new();
    let mut wire = false;
    // Descriptive + provenance (wire flag per release_event's tag set).
    let year = {
        let s = survivor.year.map(i64::from);
        let l = loser.year.map(i64::from);
        fold_i64(&mut folded, &mut wire, "year", true, s, l).map(|n| n as i32)
    };
    let format = fold_str(&mut folded, &mut wire, "format", true, survivor.format, loser.format);
    let label = fold_str(&mut folded, &mut wire, "label", true, survivor.label, loser.label);
    let catalog_number = fold_str(&mut folded, &mut wire, "catalog", true, survivor.catalog_number, loser.catalog_number);
    let country = fold_str(&mut folded, &mut wire, "country", true, survivor.country, loser.country);
    let condition = fold_str(&mut folded, &mut wire, "condition", true, survivor.condition, loser.condition);
    let notes = fold_str(&mut folded, &mut wire, "notes", true, survivor.notes, loser.notes);
    let (source, more_links) = match links.split_first() {
        Some((first, rest)) => {
            if links.len() > had_links {
                folded.push("links".to_string());
            }
            wire |= survivor.source.as_deref() != Some(first.as_str());
            (Some(first.clone()), rest.to_vec())
        }
        None => (
            fold_str(&mut folded, &mut wire, "source", true, survivor.source, loser.source),
            Vec::new(),
        ),
    };
    let cover_art_url = fold_str(&mut folded, &mut wire, "image", true, survivor.cover_art_url, loser.cover_art_url);
    let release_type = fold_str(&mut folded, &mut wire, "type", true, survivor.release_type, loser.release_type);
    let category = fold_str(&mut folded, &mut wire, "category", true, survivor.category, loser.category);
    let discogs_id = fold_i64(&mut folded, &mut wire, "discogs", true, survivor.discogs_id, loser.discogs_id);
    let musicbrainz_release_id = fold_str(&mut folded, &mut wire, "musicbrainz", true, survivor.musicbrainz_release_id, loser.musicbrainz_release_id);
    let track_total = fold_i64(&mut folded, &mut wire, "tracks", true, survivor.track_total, loser.track_total);
    let disc_total = fold_i64(&mut folded, &mut wire, "discs", true, survivor.disc_total, loser.disc_total);
    let video_count = fold_i64(&mut folded, &mut wire, "video", true, survivor.video_count, loser.video_count);
    // Local-only fields (wire = false — never force a re-publish).
    let file_path = fold_str(&mut folded, &mut wire, "file_path", false, survivor.file_path, loser.file_path);
    let bandcamp_id = fold_str(&mut folded, &mut wire, "bandcamp_id", false, survivor.bandcamp_id, loser.bandcamp_id);
    let cover_art_path = fold_str(&mut folded, &mut wire, "cover_art_path", false, survivor.cover_art_path, loser.cover_art_path);
    // Sources combine rather than fold: the survivor's first, then the loser's
    // it lacks, up to MAX_SOURCES. An Apple Music copy merged into a Bandcamp
    // copy keeps both (docs/multi-source-design-2026-12-09.md).
    let merged_sources = merge_sources(&survivor.source_labels, &loser.source_labels);
    if merged_sources.len() > survivor.source_labels.len() {
        folded.push("source".to_string());
    }
    let source_label = merged_sources.first().cloned();
    let track_count = fold_i64(&mut folded, &mut wire, "track_count", false, survivor.track_count, loser.track_count);
    // Genres move as a block only when the survivor has none (density/validity
    // are already enforced on each row, so copying all five slots is safe).
    let (gp, gs, gt, gq4, gq5) =
        if !str_nonempty(&survivor.genre_primary) && str_nonempty(&loser.genre_primary) {
            folded.push("genres".to_string());
            wire = true;
            (
                loser.genre_primary,
                loser.genre_secondary,
                loser.genre_tertiary,
                loser.genre_quaternary,
                loser.genre_quinary,
            )
        } else {
            (
                survivor.genre_primary,
                survivor.genre_secondary,
                survivor.genre_tertiary,
                survivor.genre_quaternary,
                survivor.genre_quinary,
            )
        };

    // Retract the loser's live event first (only when it actually has one), so a
    // delete never strands an naddr. Abort if no relay accepts the deletion.
    let loser_live = loser.last_published_naddr.is_some()
        || matches!(loser.publish_state.as_deref(), Some("published") | Some("stale"));
    let mut loser_retracted = false;
    if loser_live {
        let res = unpublish_release(app.clone(), loser_id, relays.clone()).await?;
        if res.accepted_by.is_empty() {
            return Err(format!(
                "aborted: could not retract the other release's live event from any relay ({} rejected). Nothing was merged.",
                res.rejected.len()
            ));
        }
        loser_retracted = true;
    }

    // Apply the fold, delete the loser, and (if needed) re-stale the survivor —
    // all in one transaction so a mid-way failure leaves both rows intact.
    let mut conn = open(&app)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE releases SET
           year = ?2, format = ?3, label = ?4, catalog_number = ?5, country = ?6,
           condition = ?7, notes = ?8, source = ?9, cover_art_url = ?10,
           release_type = ?11, category = ?12, discogs_id = ?13, track_total = ?14,
           disc_total = ?15, video_count = ?16, file_path = ?17, bandcamp_id = ?18,
           cover_art_path = ?19, source_label = ?20, track_count = ?21,
           genre_primary = ?22, genre_secondary = ?23, genre_tertiary = ?24,
           genre_quaternary = ?25, genre_quinary = ?26, musicbrainz_release_id = ?27,
           updated_at = strftime('%s','now')
         WHERE id = ?1",
        params![
            survivor_id, year, format, label, catalog_number, country, condition,
            notes, source, cover_art_url, release_type, category, discogs_id,
            track_total, disc_total, video_count, file_path, bandcamp_id,
            cover_art_path, source_label, track_count, gp, gs, gt, gq4, gq5,
            musicbrainz_release_id,
        ],
    )
    .map_err(|e| e.to_string())?;
    write_sources(&tx, survivor_id, &merged_sources)?;
    if more_links != survivor.more_links {
        write_more_links(&tx, survivor_id, &more_links)?;
    }
    // The survivor is now both releases, so it joins every collection the
    // loser was filed in (before the delete trigger drops the loser's rows).
    // A lock comes with it — the safe direction.
    tx.execute(
        "INSERT OR IGNORE INTO release_collections (release_id, collection_id)
         SELECT ?1, collection_id FROM release_collections WHERE release_id = ?2",
        params![survivor_id, loser_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM releases WHERE id = ?1", params![loser_id])
        .map_err(|e| e.to_string())?;

    pass_on_merged(&tx, loser_id, survivor_id)?;
    // Remember a folder the merge orphaned (loser had one, survivor kept its
    // own), so import skips it instead of re-importing the duplicate. The files
    // are untouched — trashed=0; this only says "not its own release".
    if let Some(d) = loser_dir.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        // One folder written two ways is still the survivor's own.
        let own = file_path.as_deref().map(|p| folder_key(Path::new(p.trim())));
        if own != Some(folder_key(Path::new(d))) {
            tx.execute(
                "INSERT OR REPLACE INTO merged_paths (path, survivor_id, trashed)
                 VALUES (?1, ?2, 0)",
                params![d, survivor_id],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    let survivor_marked_stale = wire && survivor.publish_state.as_deref() == Some("published");
    if survivor_marked_stale {
        tx.execute(
            "UPDATE releases
             SET last_published_at = NULL, last_published_naddr = NULL,
                 publish_state = 'stale'
             WHERE id = ?1",
            params![survivor_id],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    // So nplay shows the two as one album without waiting for a publish.
    refresh_suite_manifests(&app);

    Ok(MergeSummary {
        survivor_id,
        folded_fields: folded,
        loser_retracted,
        survivor_marked_stale,
    })
}

// ---------------------------------------------------------------------------
// Feed notes — kind:31239 authoring (the `current` view publish side)
// ---------------------------------------------------------------------------
// Local drafts live in the `feed_notes` table; publishing emits a kind:31239
// event per schema/feed.v1.json (the SHARED wire contract glmps + ndisc.view
// read via lib/feed.ts resolveFeed). Signing goes through the keychain owner
// key, exactly like releases/reactions — the nsec never leaves the OS keychain.

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FeedDraft {
    pub id: Option<i64>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub release_ref: Option<String>,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    pub published_at: Option<i64>,
    pub last_published_at: Option<i64>,
    pub last_published_event: Option<String>,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
}

fn feed_d_tag(note_id: i64) -> String {
    format!("glmps:{}", note_id)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn json_str_array(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn feed_row_to_draft(row: &rusqlite::Row) -> rusqlite::Result<FeedDraft> {
    let images: String = row.get("images")?;
    let links: String = row.get("links")?;
    let topics: String = row.get("topics")?;
    Ok(FeedDraft {
        id: row.get("id")?,
        title: row.get("title")?,
        body: row.get("body")?,
        release_ref: row.get("release_ref")?,
        images: json_str_array(&images),
        links: json_str_array(&links),
        topics: json_str_array(&topics),
        published_at: row.get("published_at")?,
        last_published_at: row.get("last_published_at")?,
        last_published_event: row.get("last_published_event")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const FEED_SELECT_COLS: &str =
    "id, title, body, release_ref, images, links, topics, published_at, \
     last_published_at, last_published_event, created_at, updated_at";

/// Build the kind:31239 feed-note event from a stored draft. Tag shape is
/// pinned to schema/feed.v1.json and the `schema_feed_v1` test.
fn feed_event(keys: &Keys, draft: &FeedDraft) -> Result<Event, String> {
    let id = draft.id.ok_or_else(|| "draft has no id".to_string())?;
    let mut tags: Vec<Tag> = Vec::new();
    push_tag(&mut tags, "d", &feed_d_tag(id))?;
    if let Some(t) = draft.title.as_deref() {
        push_tag(&mut tags, "title", t)?;
    }
    if let Some(a) = draft.release_ref.as_deref() {
        push_tag(&mut tags, "a", a)?;
    }
    let published_at = draft.published_at.unwrap_or_else(now_secs);
    push_tag(&mut tags, "published_at", &published_at.to_string())?;
    for url in &draft.images {
        push_tag(&mut tags, "image", url)?;
    }
    for url in &draft.links {
        push_tag(&mut tags, "r", url)?;
    }
    for t in &draft.topics {
        push_tag(&mut tags, "t", &t.to_lowercase())?;
    }
    // NIP-31 fallback so generic clients show something readable.
    let body = draft.body.clone().unwrap_or_default();
    let alt = draft
        .title
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| body.chars().take(80).collect());
    push_tag(&mut tags, "alt", &alt)?;

    EventBuilder::new(Kind::Custom(KIND_FEED), body)
        .tags(tags)
        .sign_with_keys(keys)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_feed_drafts(app: tauri::AppHandle) -> Result<Vec<FeedDraft>, String> {
    let conn = open(&app)?;
    let sql = format!(
        "SELECT {FEED_SELECT_COLS} FROM feed_notes ORDER BY updated_at DESC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], feed_row_to_draft)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// Insert a new draft or update an existing one. Any edit to a previously
/// published draft clears its publish-state (last_published_at/_event → NULL)
/// so it surfaces as "needs republish" — the release mark_unpublished pattern.
#[tauri::command]
fn save_feed_draft(app: tauri::AppHandle, draft: FeedDraft) -> Result<i64, String> {
    let conn = open(&app)?;
    let images = serde_json::to_string(&draft.images).map_err(|e| e.to_string())?;
    let links = serde_json::to_string(&draft.links).map_err(|e| e.to_string())?;
    let topics = serde_json::to_string(&draft.topics).map_err(|e| e.to_string())?;
    match draft.id {
        Some(id) => {
            conn.execute(
                "UPDATE feed_notes
                 SET title = ?1, body = ?2, release_ref = ?3,
                     images = ?4, links = ?5, topics = ?6,
                     last_published_at = NULL, last_published_event = NULL,
                     updated_at = strftime('%s','now')
                 WHERE id = ?7",
                params![draft.title, draft.body, draft.release_ref, images, links, topics, id],
            )
            .map_err(|e| e.to_string())?;
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO feed_notes (title, body, release_ref, images, links, topics)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![draft.title, draft.body, draft.release_ref, images, links, topics],
            )
            .map_err(|e| e.to_string())?;
            Ok(conn.last_insert_rowid())
        }
    }
}

/// Delete a draft locally. Does NOT touch relays — use `unpublish_feed_note`
/// first if the note is live and you want it gone from the network too.
#[tauri::command]
fn delete_feed_draft(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    let conn = open(&app)?;
    conn.execute("DELETE FROM feed_notes WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn publish_feed_note(
    app: tauri::AppHandle,
    id: i64,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let mut draft: FeedDraft = {
        let conn = open(&app)?;
        let sql = format!("SELECT {FEED_SELECT_COLS} FROM feed_notes WHERE id = ?1");
        conn.query_row(&sql, params![id], feed_row_to_draft)
            .map_err(|e| e.to_string())?
    };
    // Stamp published_at on first publish; keep it stable across republishes.
    let published_at = draft.published_at.unwrap_or_else(now_secs);
    draft.published_at = Some(published_at);

    let event = feed_event(&keys, &draft)?;
    let event_id = event.id.to_string();
    let naddr = build_feed_naddr(&keys, &feed_d_tag(id), &relays).unwrap_or_default();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    if !accepted_by.is_empty() {
        let conn = open(&app)?;
        conn.execute(
            "UPDATE feed_notes
             SET published_at = ?1,
                 last_published_at = strftime('%s','now'),
                 last_published_event = ?2
             WHERE id = ?3",
            params![published_at, event_id, id],
        )
        .map_err(|e| e.to_string())?;
    } else {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr,
        accepted_by,
        rejected,
    })
}

/// NIP-09 delete of a published feed note (kind:5 referencing its address) +
/// clear local publish-state. The draft row stays for re-editing.
#[tauri::command]
async fn unpublish_feed_note(
    app: tauri::AppHandle,
    id: i64,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let address = format!(
        "{}:{}:{}",
        KIND_FEED,
        keys.public_key(),
        feed_d_tag(id)
    );
    let tag_a = Tag::parse(["a", &address]).map_err(|e| e.to_string())?;
    let tag_k = Tag::parse(["k", &KIND_FEED.to_string()]).map_err(|e| e.to_string())?;

    let event = EventBuilder::new(Kind::EventDeletion, "")
        .tags([tag_a, tag_k])
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    if !accepted_by.is_empty() {
        let conn = open(&app)?;
        conn.execute(
            "UPDATE feed_notes
             SET last_published_at = NULL, last_published_event = NULL
             WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

fn build_feed_naddr(keys: &Keys, d: &str, relays: &[String]) -> Result<String, String> {
    let relay_hints: Vec<RelayUrl> = relays
        .iter()
        .take(3)
        .filter_map(|r| RelayUrl::parse(r).ok())
        .collect();
    let coordinate = Coordinate::new(Kind::Custom(KIND_FEED), keys.public_key())
        .identifier(d.to_string());
    let nip19 = Nip19Coordinate::new(coordinate, relay_hints);
    nip19.to_bech32().map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Contributor curation — registry (kind:30000) + sign-off (kind:4550)
// ---------------------------------------------------------------------------
// The owner curates a small feed: a NIP-51 people set names who may contribute,
// and a NIP-72 approval blesses each contributor note. Both are owner-signed
// (the keychain key, asserted by `load_nsec`) — the trust gate in lib/feed.ts
// keys every check on this pubkey. Mirrors the prototype registry.mjs /
// approve.mjs. The published wire form is pinned by schema/feed.v1.json.

const REGISTRY_D_TAG: &str = "glmps:contributors";

/// Accept an npub or 64-char hex pubkey, return canonical lowercase hex.
fn to_hex_pubkey(s: &str) -> Result<String, String> {
    let s = s.trim();
    let pk = if s.starts_with("npub1") {
        PublicKey::from_bech32(s).map_err(|e| e.to_string())?
    } else {
        PublicKey::from_hex(s).map_err(|e| e.to_string())?
    };
    Ok(pk.to_hex())
}

/// Build the kind:30000 contributor-registry event from already-hex pubkeys.
/// Tag shape pinned to schema/feed.v1.json (`contributor_registry`).
fn registry_event(keys: &Keys, contributor_hexes: &[String]) -> Result<Event, String> {
    let mut tags: Vec<Tag> = vec![
        Tag::parse(["d", REGISTRY_D_TAG]).map_err(|e| e.to_string())?,
        Tag::parse(["title", "glmps contributors"]).map_err(|e| e.to_string())?,
    ];
    for hex in contributor_hexes {
        tags.push(Tag::parse(["p", hex]).map_err(|e| e.to_string())?);
    }
    EventBuilder::new(Kind::Custom(KIND_REGISTRY), "")
        .tags(tags)
        .sign_with_keys(keys)
        .map_err(|e| e.to_string())
}

/// Build the kind:4550 sign-off event for a contributor note. Tag shape pinned
/// to schema/feed.v1.json (`approval`).
fn approval_event(
    keys: &Keys,
    note_address: &str,
    note_event_id: &str,
    author_hex: &str,
) -> Result<Event, String> {
    let tags = vec![
        Tag::parse(["a", note_address]).map_err(|e| e.to_string())?,
        Tag::parse(["e", note_event_id]).map_err(|e| e.to_string())?,
        Tag::parse(["p", author_hex]).map_err(|e| e.to_string())?,
        Tag::parse(["k", &KIND_FEED.to_string()]).map_err(|e| e.to_string())?,
    ];
    EventBuilder::new(Kind::Custom(KIND_APPROVAL), "")
        .tags(tags)
        .sign_with_keys(keys)
        .map_err(|e| e.to_string())
}

/// Publish (replace) the contributor registry — a NIP-51 kind:30000 people set,
/// `d=glmps:contributors`, one `p` tag per allowed contributor. Replaceable:
/// each call carries the FULL list; an empty list removes all contributors.
#[tauri::command]
async fn publish_registry(
    contributors: Vec<String>,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    // Normalise to hex + dedupe, preserving order.
    let mut seen: HashSet<String> = HashSet::new();
    let mut hexes: Vec<String> = Vec::new();
    for c in &contributors {
        if c.trim().is_empty() {
            continue;
        }
        let hex = to_hex_pubkey(c)?;
        if seen.insert(hex.clone()) {
            hexes.push(hex);
        }
    }

    let event = registry_event(&keys, &hexes)?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);
    if accepted_by.is_empty() {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

/// Owner sign-off on a contributor feed note — a NIP-72 kind:4550 approval
/// carrying `a` (note address), `e` (note event id), `p` (author), `k`=31239.
#[tauri::command]
async fn approve_feed_note(
    note_address: String,
    note_event_id: String,
    author_pubkey: String,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let author_hex = to_hex_pubkey(&author_pubkey)?;
    let event = approval_event(&keys, &note_address, &note_event_id, &author_hex)?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);
    if accepted_by.is_empty() {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

/// Revoke an approval — NIP-09 kind:5 referencing the kind:4550 event id.
#[tauri::command]
async fn revoke_approval(
    approval_event_id: String,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let tags = vec![
        Tag::parse(["e", &approval_event_id]).map_err(|e| e.to_string())?,
        Tag::parse(["k", &KIND_APPROVAL.to_string()]).map_err(|e| e.to_string())?,
    ];

    let event = EventBuilder::new(Kind::EventDeletion, "")
        .tags(tags)
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

/// One label as the app holds it. `site_url` is optional, as it was in
/// localStorage.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelRow {
    pub name: String,
    pub image_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_url: Option<String>,
    /// A file in the label art folder picked by hand for this label, when
    /// the name match is wrong or finds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_file: Option<String>,
    /// The parent label's name, when this label is a sublabel (an imprint or
    /// series). One level only: see `normalise_label_parents`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

fn label_key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Keep label families one level deep, whatever list arrives
/// (docs/sublabels-design-2026-11-26.md § 2): a blank parent or one naming
/// the label itself is dropped, and a label that another label names as its
/// parent stays top-level (its own parent is dropped, so the family it heads
/// stays together). With one level a cycle cannot exist.
fn normalise_label_parents(labels: &[LabelRow]) -> Vec<Option<String>> {
    let own: Vec<Option<String>> = labels
        .iter()
        .map(|l| {
            l.parent
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty() && label_key(p) != label_key(&l.name))
                .map(str::to_string)
        })
        .collect();
    let heads: std::collections::HashSet<String> =
        own.iter().flatten().map(|p| label_key(p)).collect();
    labels
        .iter()
        .zip(own)
        .map(|(l, p)| if heads.contains(&label_key(&l.name)) { None } else { p })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelLoad {
    pub labels: Vec<LabelRow>,
    /// How many rows were taken from localStorage on this call (only ever
    /// non-zero once per database).
    pub imported: usize,
}

fn read_labels(conn: &Connection) -> Result<Vec<LabelRow>, String> {
    let mut stmt = conn
        .prepare("SELECT name, image_url, site_url, art_file, parent FROM labels ORDER BY position, rowid")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LabelRow {
                name: r.get(0)?,
                image_url: r.get(1)?,
                site_url: r.get(2)?,
                art_file: r.get(3)?,
                parent: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Replace every label with `labels`, in one transaction: the app hands over
/// its whole list on each change, as it did to localStorage.
fn write_labels(conn: &mut Connection, labels: &[LabelRow]) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    replace_labels(&tx, labels)?;
    tx.commit().map_err(|e| e.to_string())
}

fn replace_labels(conn: &Connection, labels: &[LabelRow]) -> Result<(), String> {
    conn.execute("DELETE FROM labels", []).map_err(|e| e.to_string())?;
    let mut ins = conn
        .prepare(
            "INSERT INTO labels (position, name, image_url, site_url, art_file, parent) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(|e| e.to_string())?;
    let parents = normalise_label_parents(labels);
    for ((i, l), parent) in labels.iter().enumerate().zip(parents) {
        let site = l.site_url.as_deref().filter(|s| !s.trim().is_empty());
        let art = l.art_file.as_deref().filter(|s| !s.trim().is_empty());
        ins.execute(params![i as i64, l.name, l.image_url, site, art, parent])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ── Rename / merge a label ──────────────────────────────────────────────
//
// A label lives in two places: the `label` text on its releases, and its
// entry in the label list (image, website, art pick). Renaming has to move
// both or the entry is orphaned, and merging two spellings ("Challeger Deep"
// into "Challenger Deep") is the same operation with a target that already
// exists. Names compare without regard to case, so a case-only rename
// ("Firescope Records" → "FireScope Records") works too.

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelRenameResult {
    /// Releases whose label text changed.
    pub releases: usize,
    /// Of those, how many were on the relays and are now waiting to be republished.
    pub stale: usize,
    /// True when two or more label entries became one.
    pub merged: bool,
    /// The label list after the rename, for the app to show.
    pub labels: Vec<LabelRow>,
}

/// The label list with `from` renamed to `to`, merging entries that end up
/// under one name. The surviving entry is `to`'s own when there is one, and
/// keeps its fields; an empty field is filled from a merged entry. An image
/// shared by three or more labels is the placeholder and counts as empty, so
/// a merge never trades real art for it. Returns the list and whether
/// entries were merged.
///
/// Sublabels follow (docs/sublabels-design-2026-11-26.md § 3): every
/// entry whose parent names `from` now names `to`, the survivor's empty
/// parent is filled from a merged entry, and the result is kept one level
/// deep (`normalise_label_parents`) — so the list returned is the one stored.
fn rename_in_label_list(list: &[LabelRow], from: &str, to: &str) -> (Vec<LabelRow>, bool) {
    let (mut out, merged) = rename_entries_in_label_list(list, from, to);
    let fk = label_key(from);
    for l in out.iter_mut() {
        if l.parent.as_deref().is_some_and(|p| label_key(p) == fk) {
            l.parent = Some(to.trim().to_string());
        }
    }
    let parents = normalise_label_parents(&out);
    for (l, p) in out.iter_mut().zip(parents) {
        l.parent = p;
    }
    (out, merged)
}

fn rename_entries_in_label_list(list: &[LabelRow], from: &str, to: &str) -> (Vec<LabelRow>, bool) {
    let fk = from.trim().to_lowercase();
    let tk = to.trim().to_lowercase();
    let is = |l: &LabelRow, k: &str| l.name.trim().to_lowercase() == k;
    let hits: Vec<usize> = (0..list.len()).filter(|&i| is(&list[i], &fk) || is(&list[i], &tk)).collect();
    if hits.is_empty() {
        return (list.to_vec(), false);
    }
    let keep = hits.iter().copied().find(|&i| is(&list[i], &tk)).unwrap_or(hits[0]);
    let mut uses: std::collections::HashMap<&str, usize> = Default::default();
    for l in list {
        *uses.entry(l.image_url.trim()).or_default() += 1;
    }
    let real = |u: &str| !u.trim().is_empty() && uses.get(u.trim()).copied().unwrap_or(0) < 3;
    let blank = |s: &Option<String>| s.as_deref().map(str::trim).unwrap_or("").is_empty();
    let mut entry = list[keep].clone();
    entry.name = to.trim().to_string();
    for &i in hits.iter().filter(|&&i| i != keep) {
        let other = &list[i];
        if !real(&entry.image_url) && real(&other.image_url) {
            entry.image_url = other.image_url.clone();
        } else if entry.image_url.trim().is_empty() {
            entry.image_url = other.image_url.clone();
        }
        if blank(&entry.site_url) && !blank(&other.site_url) {
            entry.site_url = other.site_url.clone();
        }
        if blank(&entry.art_file) && !blank(&other.art_file) {
            entry.art_file = other.art_file.clone();
        }
        if blank(&entry.parent) && !blank(&other.parent) {
            entry.parent = other.parent.clone();
        }
    }
    let out = list
        .iter()
        .enumerate()
        .filter_map(|(i, l)| if i == keep { Some(entry.clone()) } else if hits.contains(&i) { None } else { Some(l.clone()) })
        .collect();
    (out, hits.len() > 1)
}

fn rename_label_conn(conn: &mut Connection, from: &str, to: &str) -> Result<LabelRenameResult, String> {
    let to = to.trim();
    let fk = from.trim().to_lowercase();
    if to.is_empty() {
        return Err("The new name is empty.".into());
    }
    if fk.is_empty() {
        return Err("No label to rename.".into());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // Compared in Rust, not with SQL lower(), which only folds ASCII.
    let ids: Vec<(i64, String, String)> = {
        let mut st = tx
            .prepare("SELECT id, label, COALESCE(publish_state, '') FROM releases WHERE label IS NOT NULL")
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|(_, l, _)| l.trim().to_lowercase() == fk && l != to)
            .collect()
    };
    let labels = read_labels(&tx)?;
    let (next, merged) = rename_in_label_list(&labels, from, to);
    if ids.is_empty() && next == labels {
        return Err(format!("No release or label is called \"{}\".", from.trim()));
    }
    let mut stale = 0;
    for (id, _, state) in &ids {
        tx.execute(
            "UPDATE releases SET label = ?1, updated_at = strftime('%s','now') WHERE id = ?2",
            params![to, id],
        )
        .map_err(|e| e.to_string())?;
        mark_unpublished(&tx, *id)?;
        if state == "published" {
            stale += 1;
        }
    }
    replace_labels(&tx, &next)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(LabelRenameResult { releases: ids.len(), stale, merged, labels: next })
}

/// Rename a label on every release and in the label list, merging it into
/// `to` when that label exists already. One transaction.
#[tauri::command]
fn rename_label(app: tauri::AppHandle, from: String, to: String) -> Result<LabelRenameResult, String> {
    let mut conn = open(&app)?;
    rename_label_conn(&mut conn, &from, &to)
}

/// The labels, from the database. The first time a database is asked, and
/// only then, `from_storage` (the app's localStorage list) is taken in if the
/// table is empty; either way the database is marked so it is never asked
/// again. localStorage itself is left as it was, as a backup.
fn load_labels_conn(conn: &mut Connection, from_storage: Option<Vec<LabelRow>>) -> Result<LabelLoad, String> {
    let done: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM label_store WHERE id = 1)", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let mut imported = 0;
    if !done {
        let have: i64 = conn
            .query_row("SELECT COUNT(*) FROM labels", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if have == 0 {
            if let Some(list) = from_storage.filter(|l| !l.is_empty()) {
                write_labels(conn, &list)?;
                imported = list.len();
            }
        }
        conn.execute(
            "INSERT OR IGNORE INTO label_store (id, imported) VALUES (1, ?1)",
            params![imported as i64],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(LabelLoad { labels: read_labels(conn)?, imported })
}

#[tauri::command]
fn load_labels(app: tauri::AppHandle, from_storage: Option<Vec<LabelRow>>) -> Result<LabelLoad, String> {
    let mut conn = open(&app)?;
    load_labels_conn(&mut conn, from_storage)
}

#[tauri::command]
fn save_labels(app: tauri::AppHandle, labels: Vec<LabelRow>) -> Result<(), String> {
    let mut conn = open(&app)?;
    write_labels(&mut conn, &labels)
}

#[cfg(test)]
mod label_rename_tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "labels", "art_file", "TEXT").unwrap();
        ensure_column(&c, "labels", "parent", "TEXT").unwrap();
        for (col, ty) in [("last_published_at", "INTEGER"), ("last_published_naddr", "TEXT"), ("publish_state", "TEXT")] {
            ensure_column(&c, "releases", col, ty).unwrap();
        }
        c
    }
    fn l(name: &str, url: &str) -> LabelRow {
        LabelRow { name: name.into(), image_url: url.into(), site_url: None, art_file: None, parent: None }
    }
    fn sub(name: &str, parent: &str) -> LabelRow {
        LabelRow { parent: Some(parent.into()), ..l(name, "") }
    }
    fn release(c: &Connection, label: &str, state: &str) -> i64 {
        c.execute(
            "INSERT INTO releases (artist, title, label, publish_state) VALUES ('a', 't', ?1, ?2)",
            params![label, state],
        )
        .unwrap();
        c.last_insert_rowid()
    }
    fn labels_of(c: &Connection) -> Vec<String> {
        let mut st = c.prepare("SELECT label FROM releases ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn a_case_only_rename_moves_releases_and_the_entry() {
        let mut c = db();
        release(&c, "Echospace [detroit]", "published");
        release(&c, "echospace [detroit]", "never");
        release(&c, "Warp", "published");
        replace_labels(&c, &[l("Warp", "w"), l("Echospace [detroit]", "e")]).unwrap();
        let r = rename_label_conn(&mut c, "Echospace [detroit]", "echospace [detroit]").unwrap();
        assert_eq!((r.releases, r.stale, r.merged), (1, 1, false), "the one already spelt that way is left");
        assert_eq!(labels_of(&c), ["echospace [detroit]", "echospace [detroit]", "Warp"]);
        assert_eq!(r.labels, [l("Warp", "w"), l("echospace [detroit]", "e")]);
        assert_eq!(read_labels(&c).unwrap(), r.labels);
        let state: String = c.query_row("SELECT publish_state FROM releases WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "stale");
    }

    #[test]
    fn a_merge_keeps_the_target_and_takes_real_art_over_the_placeholder() {
        let mut c = db();
        for _ in 0..3 {
            release(&c, "AP Music", "never");
        }
        release(&c, "AP Musik", "never");
        let ph = "https://b/placeholder.png";
        replace_labels(
            &c,
            &[l("AP Music", "https://b/ap.jpg"), l("Other", ph), l("AP Musik", ph), l("Else", ph)],
        )
        .unwrap();
        let r = rename_label_conn(&mut c, "AP Music", "AP Musik").unwrap();
        assert_eq!((r.releases, r.merged), (3, true));
        assert_eq!(labels_of(&c), ["AP Musik"; 4]);
        assert_eq!(r.labels, [l("Other", ph), l("AP Musik", "https://b/ap.jpg"), l("Else", ph)]);
    }

    #[test]
    fn a_merge_never_trades_the_target_s_own_art_and_fills_what_is_empty() {
        let list = vec![
            LabelRow { name: "Challeger Deep".into(), image_url: "https://b/old.jpg".into(), site_url: Some("https://cd".into()), art_file: Some("x.jpg".into()), parent: None },
            l("Challenger deep", "https://b/new.jpg"),
        ];
        let (out, merged) = rename_in_label_list(&list, "Challeger Deep", "Challenger Deep");
        assert!(merged);
        // "Challenger deep" is the target (same name, other case): its art stays.
        assert_eq!(
            out,
            [LabelRow { name: "Challenger Deep".into(), image_url: "https://b/new.jpg".into(), site_url: Some("https://cd".into()), art_file: Some("x.jpg".into()), parent: None }]
        );
    }

    #[test]
    fn renaming_a_parent_moves_its_sublabels_with_it() {
        let mut c = db();
        release(&c, "Clone", "never");
        replace_labels(
            &c,
            &[l("Clone", "c"), sub("Clone Aqualung Series", "clone"), sub("Clone Basement Series", "Clone"), l("Warp", "w")],
        )
        .unwrap();
        let r = rename_label_conn(&mut c, "Clone", "Clone Records").unwrap();
        let want = [
            l("Clone Records", "c"),
            sub("Clone Aqualung Series", "Clone Records"),
            sub("Clone Basement Series", "Clone Records"),
            l("Warp", "w"),
        ];
        assert_eq!(r.labels, want);
        assert_eq!(read_labels(&c).unwrap(), want, "stored in the same transaction");

        // A parent known only from releases (no entry of its own) still moves its sublabels.
        replace_labels(&c, &[sub("Imprint", "Ghost")]).unwrap();
        let r = rename_label_conn(&mut c, "ghost", "Ghost Records").unwrap();
        assert_eq!(r.labels, [sub("Imprint", "Ghost Records")]);
    }

    #[test]
    fn merging_two_parents_joins_their_families() {
        let mut c = db();
        release(&c, "Warp", "never");
        replace_labels(
            &c,
            &[
                l("Warp Records", "https://b/warp.jpg"),
                sub("Warp Artificial Intelligence Series", "Warp Records"),
                l("Warp", ""),
                sub("Warp Singles", "warp"),
            ],
        )
        .unwrap();
        let r = rename_label_conn(&mut c, "Warp", "Warp Records").unwrap();
        assert!(r.merged);
        assert_eq!(
            r.labels,
            [
                l("Warp Records", "https://b/warp.jpg"),
                sub("Warp Artificial Intelligence Series", "Warp Records"),
                sub("Warp Singles", "Warp Records"),
            ]
        );
        assert_eq!(read_labels(&c).unwrap(), r.labels);
    }

    #[test]
    fn a_merge_keeps_the_target_s_parent_fills_an_empty_one_and_stays_one_level() {
        // The target keeps its own parent.
        let list = vec![sub("Basement", "Clone"), sub("Basement Series", "Other")];
        let (out, _) = rename_in_label_list(&list, "Basement Series", "Basement");
        assert_eq!(out, [sub("Basement", "Clone")]);
        // An empty one is filled from the merged entry.
        let list = vec![l("Basement", ""), sub("Basement Series", "Clone")];
        let (out, _) = rename_in_label_list(&list, "Basement Series", "Basement");
        assert_eq!(out, [sub("Basement", "Clone")]);
        // A merged parent that heads a family drops its own parent (one level).
        let list = vec![sub("A", "Top"), l("B", ""), sub("Child", "B")];
        let (out, _) = rename_in_label_list(&list, "B", "A");
        assert_eq!(out, [l("A", ""), sub("Child", "A")]);
        // Merging a sublabel into its own parent leaves no self-parent.
        let list = vec![l("Clone", "c"), sub("Clone Series", "Clone")];
        let (out, _) = rename_in_label_list(&list, "Clone Series", "Clone");
        assert_eq!(out, [l("Clone", "c")]);
    }

    #[test]
    fn non_ascii_names_compare_without_case_and_nothing_found_is_an_error() {
        let mut c = db();
        release(&c, "WÉMÈ RECORDS", "never");
        replace_labels(&c, &[l("Weme", "w")]).unwrap();
        let r = rename_label_conn(&mut c, "wémè records", "WéMè Records").unwrap();
        assert_eq!(r.releases, 1);
        let r = rename_label_conn(&mut c, "Weme", "WéMè Records").unwrap();
        assert_eq!((r.releases, r.merged), (0, false));
        assert_eq!(r.labels, [l("WéMè Records", "w")]);
        assert!(rename_label_conn(&mut c, "Nobody", "Somebody").is_err());
        assert!(rename_label_conn(&mut c, "WéMè Records", "  ").is_err());
    }
}

#[cfg(test)]
mod labels_manifest_tests {
    use super::*;

    fn input(name: &str, url: &str, parent: Option<&str>) -> LabelInput {
        LabelInput { name: name.into(), image_url: url.into(), parent: parent.map(Into::into) }
    }

    #[test]
    fn the_manifest_carries_parents_and_image_less_sublabels() {
        let content = labels_manifest_content(&[
            input("Clone", "https://b/clone.jpg", None),
            input("Clone Aqualung Series", "https://b/aqualung.jpg", Some("Clone")),
            input("Clone Basement Series", "", Some("Clone")),
            input("No Art", "", None),          // neither: left out
            input("  ", "https://b/x.jpg", None), // no name: left out
            input("Self", "https://b/s.jpg", Some("self")), // own parent: dropped
        ]);
        assert_eq!(
            content,
            serde_json::json!({
                "schemaVersion": "labels.v1",
                "labels": {
                    "Clone": { "image": "https://b/clone.jpg" },
                    "Clone Aqualung Series": { "image": "https://b/aqualung.jpg", "parent": "Clone" },
                    "Clone Basement Series": { "parent": "Clone" },
                    "Self": { "image": "https://b/s.jpg" }
                }
            })
        );
    }

    #[test]
    fn without_parents_the_manifest_is_what_it_was() {
        // The pre-amendment shape, byte for byte: only `image`, nothing else.
        let content = labels_manifest_content(&[input("Warp", "https://b/w.jpg", None)]);
        assert_eq!(
            serde_json::to_string(&content).unwrap(),
            r#"{"labels":{"Warp":{"image":"https://b/w.jpg"}},"schemaVersion":"labels.v1"}"#
        );
    }

    #[test]
    fn a_parent_in_the_manifest_stays_one_level_deep() {
        let content = labels_manifest_content(&[
            input("Top", "https://b/t.jpg", None),
            input("Mid", "https://b/m.jpg", Some("Top")),
            input("Leaf", "", Some("Mid")),
        ]);
        assert_eq!(content["labels"]["Mid"], serde_json::json!({ "image": "https://b/m.jpg" }));
        assert_eq!(content["labels"]["Leaf"], serde_json::json!({ "parent": "Mid" }));
    }
}

#[cfg(test)]
mod label_store_tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "labels", "art_file", "TEXT").unwrap();
        ensure_column(&c, "labels", "parent", "TEXT").unwrap();
        c
    }
    fn l(name: &str, url: &str, site: Option<&str>) -> LabelRow {
        LabelRow { name: name.into(), image_url: url.into(), site_url: site.map(Into::into), art_file: None, parent: None }
    }
    fn sub(name: &str, parent: &str) -> LabelRow {
        LabelRow { parent: Some(parent.into()), ..l(name, "", None) }
    }
    fn parents(c: &Connection) -> Vec<(String, Option<String>)> {
        read_labels(c).unwrap().into_iter().map(|r| (r.name, r.parent)).collect()
    }

    #[test]
    fn a_parent_round_trips() {
        let mut c = db();
        load_labels_conn(&mut c, None).unwrap();
        let list = vec![l("Clone", "u", None), sub("Clone Basement Series", "Clone"), sub("Clone Aqualung Series", "clone ")];
        write_labels(&mut c, &list).unwrap();
        let mut want = list.clone();
        want[2].parent = Some("clone".into());
        assert_eq!(read_labels(&c).unwrap(), want, "stored as given, trimmed");
    }

    #[test]
    fn families_stay_one_level_deep() {
        let mut c = db();
        load_labels_conn(&mut c, None).unwrap();
        write_labels(
            &mut c,
            &[
                sub("Self", " self "),                   // its own parent: dropped
                sub("Blank", "  "),                      // blank: dropped
                sub("Warp Records", "Big Group"),        // heads a family: stays top-level
                sub("Warp Artificial Intelligence Series", "warp records"),
                sub("A", "B"),                           // a cycle: B heads A, A heads B
                sub("B", "A"),
            ],
        )
        .unwrap();
        let none = |n: &str| (n.to_string(), None);
        assert_eq!(
            parents(&c),
            vec![
                none("Self"),
                none("Blank"),
                none("Warp Records"),
                ("Warp Artificial Intelligence Series".into(), Some("warp records".into())),
                none("A"),
                none("B"),
            ]
        );
    }

    #[test]
    fn local_storage_is_taken_in_once_in_order_and_unchanged() {
        let mut c = db();
        let list = vec![
            l("Warp", "https://b/w.jpg", Some("https://warp.net")),
            l("Mute", "", None),
            l("Warp", "https://b/w2.jpg", None), // a duplicate name, kept as it was
        ];
        let first = load_labels_conn(&mut c, Some(list.clone())).unwrap();
        assert_eq!(first.imported, 3);
        assert_eq!(first.labels, list);

        // A second load never imports again, even with a different list.
        let again = load_labels_conn(&mut c, Some(vec![l("Other", "x", None)])).unwrap();
        assert_eq!(again.imported, 0);
        assert_eq!(again.labels, list);
    }

    /// The real label list round-trips exactly:
    /// `NDISC_LABELS_JSON=<file> cargo test real_label_import -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_label_import() {
        let Ok(path) = std::env::var("NDISC_LABELS_JSON") else { return };
        let list: Vec<LabelRow> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut c = db();
        let r = load_labels_conn(&mut c, Some(list.clone())).unwrap();
        let norm = |v: &[LabelRow]| -> Vec<LabelRow> {
            v.iter()
                .map(|l| LabelRow {
                    site_url: l.site_url.clone().filter(|s| !s.trim().is_empty()),
                    ..l.clone()
                })
                .collect()
        };
        assert_eq!(r.imported, list.len());
        assert_eq!(r.labels, norm(&list), "every label, in order, unchanged");
        println!("{} labels imported and read back identical", r.imported);
    }

    #[test]
    fn clearing_every_label_stays_cleared() {
        let mut c = db();
        load_labels_conn(&mut c, Some(vec![l("Warp", "u", None)])).unwrap();
        write_labels(&mut c, &[]).unwrap();
        // The old localStorage copy is still offered; it must not come back.
        let r = load_labels_conn(&mut c, Some(vec![l("Warp", "u", None)])).unwrap();
        assert!(r.labels.is_empty() && r.imported == 0);
    }

    #[test]
    fn a_fresh_database_with_nothing_to_take_is_marked_too() {
        let mut c = db();
        assert_eq!(load_labels_conn(&mut c, None).unwrap().imported, 0);
        let r = load_labels_conn(&mut c, Some(vec![l("Late", "u", None)])).unwrap();
        assert!(r.labels.is_empty(), "the first answer stands");
    }

    #[test]
    fn a_save_replaces_the_whole_list_and_drops_an_empty_site() {
        let mut c = db();
        load_labels_conn(&mut c, None).unwrap();
        write_labels(&mut c, &[l("A", "u", Some("  ")), l("B", "v", Some("https://b"))]).unwrap();
        write_labels(&mut c, &[l("B", "v", Some("https://b"))]).unwrap();
        assert_eq!(read_labels(&c).unwrap(), [l("B", "v", Some("https://b"))]);
        write_labels(&mut c, &[l("A", "u", Some(" "))]).unwrap();
        assert_eq!(read_labels(&c).unwrap()[0].site_url, None);
    }
}

// ---------- label art folder: which local file is which label's ----------
//
// Stage 3 of label art getting the covers' checks (docs/backlog.md, 4b). A
// label has no folder of its own: its art sits in one folder of masters
// named loosely after it (`4th.&.Broadway.label.jpg`, `Acido Records.label.jpg`,
// `Anti.Static.Recordings.label2.jpg`). A label is matched to a file by name,
// in three tiers, each tried only when the one before finds nothing:
//
// 1. the same words (case, dots, dashes and underscores aside);
// 2. the same words once "Records", "Recordings", "Music" and the like are
//    dropped from both (and the misspellings the folder actually holds);
// 3. the same letters with the spaces gone too ("29 Speedway" = 29speedway).
//
// Tiers 2 and 3 are reported as "close", for a person to confirm. A file
// picked by hand (`art_file`) beats any match. On the real folder
// (2026-11-20) the tiers find 252, 14 and 6 of the 303 labels with their own
// art; the rest need a pick or have no master.

const LABEL_ART_EXTS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "gif", "avif"];
const LABEL_NAME_FILLER: [&str; 10] = [
    "records", "recordings", "music", "rec", "recs", "label", "ltd", "inc", "rcords", "reocrds",
];

/// The key a label name and a label-art file are compared by. Lower case;
/// accents folded, so `moatun 7` is `Móatún 7` whatever the keyboard; `μ` is
/// `mu` (`Planet μ` = `planet-mu`); apostrophes dropped (`His Master's Voice`
/// = `his-masters-voice`); dots / dashes / underscores / spaces all one
/// separator; other punctuation dropped, keeping `&`, `!` and `+`, which tell
/// labels apart. Everything that reads or writes `_labels` goes through this.
fn label_words(s: &str) -> String {
    use unicode_normalization::char::is_combining_mark;
    use unicode_normalization::UnicodeNormalization;
    let s: String = s.nfkc().collect::<String>().to_lowercase();
    let folded: String = s.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let mut mapped = String::with_capacity(folded.len());
    for c in folded.chars() {
        match c {
            '\u{3bc}' => mapped.push_str("mu"),
            '\'' | '\u{2018}' | '\u{2019}' | '\u{2bc}' | '`' => {}
            '.' | '_' | '-' | '\u{2013}' | '\u{2014}' => mapped.push(' '),
            c if c.is_alphanumeric() || c == '&' || c == '!' || c == '+' || c == ' ' => mapped.push(c),
            _ => mapped.push(' '),
        }
    }
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A master's name without its extension and its `label` suffix:
/// `Ultra.Records.label.jpg`, `Exalt.Records.label2.jpg`, `!K7.label-out.png`,
/// `30mil.Reocrds.alt.label.jpg`, `Harmönia.label 2.jpg` → the label part.
fn label_file_stem(file: &str) -> String {
    let base = match file.rsplit_once('.') {
        Some((b, _)) => b,
        None => file,
    };
    let lower = base.to_lowercase();
    // Find the last "label" that is preceded by '.' or ' ' and followed by
    // nothing, digits, "-out" / " out", or "2"-style suffixes.
    if let Some(i) = lower.rfind("label") {
        let before_ok = i > 0 && matches!(lower.as_bytes()[i - 1], b'.' | b' ' | b'-' | b'_');
        let rest = lower[i + 5..].trim_start_matches([' ', '-']);
        let after_ok = rest.is_empty() || rest == "out" || rest.chars().all(|c| c.is_ascii_digit());
        if before_ok && after_ok {
            let mut head = &base[..i - 1];
            for alt in [".alt", " alt", "-alt", "_alt"] {
                if head.to_lowercase().ends_with(alt) {
                    head = &head[..head.len() - alt.len()];
                }
            }
            return head.to_string();
        }
    }
    base.to_string()
}

fn label_core(words: &str) -> String {
    words
        .split(' ')
        .filter(|w| !LABEL_NAME_FILLER.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Of several files for one label, the one to use: a plain `.label` master
/// before a `label2` / `-out` / `alt` variant, JPEG or PNG before another
/// format, then by name.
fn label_file_rank(file: &str) -> (u8, u8, String) {
    let lower = file.to_lowercase();
    let base = lower.rsplit_once('.').map(|(b, _)| b).unwrap_or(&lower);
    let plain = if base.ends_with(".label") || base.ends_with(" label") { 0 } else { 1 };
    let ext = lower.rsplit('.').next().unwrap_or("");
    let common = if matches!(ext, "jpg" | "jpeg" | "png") { 0 } else { 1 };
    (plain, common, lower)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelPickInput {
    pub name: String,
    #[serde(default)]
    pub art_file: Option<String>,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtMatch {
    pub name: String,
    /// The file in the folder, when there is one.
    pub file: Option<String>,
    /// "picked" (by hand), "name" (tier 1), "close" (tiers 2–3, worth a
    /// look), "fallback" (picked, the file is gone, and a file whose name IS
    /// the label's stood in), "missing" (picked and gone, with nothing exact
    /// to stand in) or "none".
    pub how: String,
    /// Other files that matched as well, when there were several.
    pub others: Vec<String>,
    /// The hand pick that is no longer in the folder, for "fallback" and
    /// "missing". Its own field rather than `others`, which means "more
    /// files that match" and is counted as such.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lost: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtMatches {
    pub folder: String,
    /// Image files in the folder.
    pub files: usize,
    pub matches: Vec<LabelArtMatch>,
    /// Image files no label uses, for picking from.
    pub unused: Vec<String>,
}

fn match_label_files(files: &[String], labels: &[LabelPickInput]) -> (Vec<LabelArtMatch>, Vec<String>) {
    type Index = std::collections::HashMap<String, Vec<String>>;
    let mut tiers: [Index; 3] = Default::default();
    for f in files {
        let w = label_words(&label_file_stem(f));
        let c = label_core(&w);
        tiers[0].entry(w).or_default().push(f.clone());
        if !c.is_empty() {
            tiers[2].entry(c.replace(' ', "")).or_default().push(f.clone());
            tiers[1].entry(c).or_default().push(f.clone());
        }
    }
    for t in tiers.iter_mut() {
        for v in t.values_mut() {
            v.sort_by_key(|f| label_file_rank(f));
        }
    }
    let have: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
    let mut used = std::collections::HashSet::new();
    let out = labels
        .iter()
        .map(|l| {
            if let Some(p) = l.art_file.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                if have.contains(p) {
                    used.insert(p.to_string());
                    return LabelArtMatch { name: l.name.clone(), file: Some(p.to_string()), how: "picked".into(), others: vec![], lost: None };
                }
                // The picked file is gone. A file whose name IS the label's —
                // `<Label name>.<ext>`, which is what this app writes into
                // `_labels` — stands in for it, because that is not a guess:
                // ncover's Convert turns `Peak Oil.png` into `Peak Oil.jpg`
                // beside it, and the pick names an extension. A *close* match
                // does not stand in: a hand pick is not something to re-guess.
                let exact = label_words(&l.name);
                if !exact.is_empty() {
                    if let Some(found) = tiers[0].get(&exact) {
                        used.extend(found.iter().cloned());
                        return LabelArtMatch {
                            name: l.name.clone(),
                            file: Some(found[0].clone()),
                            how: "fallback".into(),
                            others: found[1..].to_vec(),
                            lost: Some(p.to_string()),
                        };
                    }
                }
                return LabelArtMatch { name: l.name.clone(), file: None, how: "missing".into(), others: vec![], lost: Some(p.to_string()) };
            }
            let w = label_words(&l.name);
            let c = label_core(&w);
            let keys = [w.clone(), c.clone(), c.replace(' ', "")];
            for (tier, key) in keys.iter().enumerate() {
                if key.is_empty() {
                    continue;
                }
                if let Some(found) = tiers[tier].get(key) {
                    used.extend(found.iter().cloned());
                    return LabelArtMatch {
                        name: l.name.clone(),
                        file: Some(found[0].clone()),
                        how: if tier == 0 { "name" } else { "close" }.into(),
                        others: found[1..].to_vec(),
                        lost: None,
                    };
                }
            }
            LabelArtMatch { name: l.name.clone(), file: None, how: "none".into(), others: vec![], lost: None }
        })
        .collect();
    let mut unused: Vec<String> = files.iter().filter(|f| !used.contains(*f)).cloned().collect();
    unused.sort_by_key(|f| f.to_lowercase());
    (out, unused)
}

/// The image files directly in `folder` (not its subfolders), by name.
fn label_art_files(folder: &str) -> Result<Vec<String>, String> {
    let rd = std::fs::read_dir(folder.trim()).map_err(|e| format!("read {folder}: {e}"))?;
    let mut files: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .filter(|n| {
            n.rsplit_once('.')
                .is_some_and(|(_, x)| LABEL_ART_EXTS.contains(&x.to_lowercase().as_str()))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// The SHA-256 of one file in the label art folder, lower-case hex. A Blossom
/// address names its blob by this same hash, so comparing the two says
/// whether the label's local file is the image its address points at,
/// without fetching anything. `file` is a bare name in `folder`.
#[tauri::command]
fn label_art_file_hash(folder: String, file: String) -> Result<String, String> {
    let file = file.trim();
    if file.is_empty() || file.contains(['/', '\\']) || file == "." || file == ".." {
        return Err(format!("not a file name: {file}"));
    }
    let path = std::path::Path::new(folder.trim()).join(file);
    let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok(blossom::sha256_hex(&bytes))
}

/// Match every label to a file in the label art folder. Read-only.
#[tauri::command]
fn match_label_art(folder: String, labels: Vec<LabelPickInput>) -> Result<LabelArtMatches, String> {
    let files = label_art_files(&folder)?;
    let (matches, unused) = match_label_files(&files, &labels);
    Ok(LabelArtMatches { folder, files: files.len(), matches, unused })
}

#[cfg(test)]
mod label_match_tests {
    use super::*;

    fn pick(name: &str, art: Option<&str>) -> LabelPickInput {
        LabelPickInput { name: name.into(), art_file: art.map(Into::into) }
    }
    fn files(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_file_stem_drops_the_label_suffix_in_its_spellings() {
        assert_eq!(label_file_stem("Ultra.Records.label.jpg"), "Ultra.Records");
        assert_eq!(label_file_stem("Exalt.Records.label2.jpg"), "Exalt.Records");
        assert_eq!(label_file_stem("!K7.label-out.png"), "!K7");
        assert_eq!(label_file_stem("30mil.Reocrds.alt.label.jpg"), "30mil.Reocrds");
        assert_eq!(label_file_stem("Harmönia.label 2.jpg"), "Harmönia");
        assert_eq!(label_file_stem("Die Schachtel.jpg"), "Die Schachtel");
        assert_eq!(label_file_stem("Labelle.jpg"), "Labelle", "label inside a word is not the suffix");
    }

    #[test]
    fn three_tiers_and_a_pick_beats_them() {
        let f = files(&[
            "4th.&.Broadway.label.jpg",
            "Red.Rhino.rcords.label.jpg",
            "touchinbass.label.jpg",
            "!K7.label-out.png",
            "!K7.label.jpg",
            "Warp.label.jpg",
            "spare.jpg",
        ]);
        let (m, unused) = match_label_files(
            &f,
            &[
                pick("4th & Broadway", None),
                pick("Red Rhino Records", None),
                pick("Touchin Bass", None),
                pick("!K7 Records", None),
                pick("Warp", Some("spare.jpg")),
                pick("Gone", Some("not-there.jpg")),
                pick("Nobody", None),
            ],
        );
        let got: Vec<(&str, Option<&str>, &str)> =
            m.iter().map(|x| (x.name.as_str(), x.file.as_deref(), x.how.as_str())).collect();
        assert_eq!(
            got,
            [
                ("4th & Broadway", Some("4th.&.Broadway.label.jpg"), "name"),
                ("Red Rhino Records", Some("Red.Rhino.rcords.label.jpg"), "close"),
                ("Touchin Bass", Some("touchinbass.label.jpg"), "close"),
                ("!K7 Records", Some("!K7.label.jpg"), "close"),
                ("Warp", Some("spare.jpg"), "picked"),
                ("Gone", None, "missing"),
                ("Nobody", None, "none"),
            ]
        );
        assert_eq!(m[3].others, ["!K7.label-out.png"], "the plain master first, the variant listed");
        assert_eq!(unused, ["Warp.label.jpg"], "the pick took Warp off its name match");
    }

    #[test]
    fn a_pick_that_is_gone_falls_back_to_the_label_s_own_name() {
        // ncover's Convert turns `Peak Oil.png` into `Peak Oil.jpg` beside
        // it, and a pick names an extension. The label's own file is still
        // its file; a stored pick going stale must not read as "no file".
        let files: Vec<String> = ["Peak Oil.jpg", "ultra.jpg", "unrelated.png"]
            .iter().map(|s| s.to_string()).collect();
        let labels = vec![
            LabelPickInput { name: "Peak Oil".into(), art_file: Some("Peak Oil.png".into()) },
            // A pick that is gone with nothing EXACT to stand in stays
            // missing: `ultra.jpg` is a close match for "Ultra Records"
            // (the filler word dropped), and a hand pick is not something to
            // re-guess from a near miss.
            LabelPickInput { name: "Ultra Records".into(), art_file: Some("Ultra.png".into()) },
        ];
        let (m, unused) = match_label_files(&files, &labels);
        assert_eq!(
            m.iter().map(|x| (x.name.as_str(), x.file.as_deref(), x.how.as_str(), x.lost.as_deref())).collect::<Vec<_>>(),
            [
                ("Peak Oil", Some("Peak Oil.jpg"), "fallback", Some("Peak Oil.png")),
                ("Ultra Records", None, "missing", Some("Ultra.png")),
            ]
        );
        assert_eq!(unused, ["ultra.jpg", "unrelated.png"], "the close one did not stand in");

        // Without a pick at all, that same close match is used as before.
        let no_pick = vec![LabelPickInput { name: "Ultra Records".into(), art_file: None }];
        let (m2, _) = match_label_files(&files, &no_pick);
        assert_eq!((m2[0].file.as_deref(), m2[0].how.as_str()), (Some("ultra.jpg"), "close"));
    }

    #[test]
    fn a_fill_sees_a_label_s_file_whatever_its_extension() {
        // The same question in the fill's words: with `Peak Oil.jpg` already
        // there, filling must not copy the master back as `Peak Oil.png` and
        // leave the label with two files.
        let base = std::env::temp_dir().join("ndisc-fill-ext");
        let (src, target) = (base.join("masters"), base.join("_labels"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(src.join("peakoil.label.png"), b"x").unwrap();
        std::fs::write(target.join("Peak Oil.jpg"), b"x").unwrap();

        let labels = vec![LabelFillInput {
            name: "Peak Oil".into(),
            image_url: String::new(),
            art_file: None,
        }];
        let plan = plan_label_fill(&target, Some(src.to_str().unwrap()), &labels).unwrap();
        assert_eq!(
            plan.items.iter().map(|i| (i.action.as_str(), i.file.as_str())).collect::<Vec<_>>(),
            [("exists", "Peak Oil.jpg")],
            "the file that IS there, not the one it was about to write"
        );
    }

    /// The real folder: `NDISC_LABELS_JSON=<labels> NDISC_LABEL_DIR=<folder>
    /// cargo test real_label_match -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_label_match() {
        let (Ok(lj), Ok(dir)) = (std::env::var("NDISC_LABELS_JSON"), std::env::var("NDISC_LABEL_DIR")) else {
            return;
        };
        let rows: Vec<LabelRow> = serde_json::from_str(&std::fs::read_to_string(lj).unwrap()).unwrap();
        let input: Vec<LabelPickInput> =
            rows.iter().map(|r| LabelPickInput { name: r.name.clone(), art_file: None }).collect();
        let f = label_art_files(&dir).unwrap();
        let (m, unused) = match_label_files(&f, &input);
        let n = |h: &str| m.iter().filter(|x| x.how == h).count();
        println!(
            "{} files, {} labels: {} by name, {} close, {} none; {} files unused",
            f.len(), m.len(), n("name"), n("close"), n("none"), unused.len()
        );
        for x in m.iter().filter(|x| x.how == "close") {
            println!("  close: {} -> {}", x.name, x.file.as_deref().unwrap_or(""));
        }
    }
}

// ---------- `_labels`: the label art folder under the library root ----------
//
// Stage 3e (docs/backlog.md, agreed 2026-11-20). `<library root>/_labels`
// holds one image per label, named after the label, written by ndisc. The
// name is reserved suite-wide (SUITE.md): every library walk skips it, so it
// is never a release. It is the default label art folder; the folder picker
// stays an override. Filling it COPIES masters from the old working folder
// and DOWNLOADS labels' own published images; it never overwrites a file and
// logs every one.

/// The reserved folder name.
pub(crate) const LABELS_DIR: &str = "_labels";

/// For WalkDir's `filter_entry`: false for a `_labels` directory below the
/// walk's root, so neither it nor anything in it is visited.
fn not_label_art_dir(e: &walkdir::DirEntry) -> bool {
    !(e.depth() > 0 && e.file_type().is_dir() && e.file_name() == LABELS_DIR)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelArtDefault {
    pub path: String,
    pub exists: bool,
}

/// `<library root>/_labels`, and whether it is there yet.
#[tauri::command]
fn label_art_default(app: tauri::AppHandle) -> Result<LabelArtDefault, String> {
    let root = library_root(&app)?;
    let path = std::path::Path::new(root.trim()).join(LABELS_DIR);
    Ok(LabelArtDefault { exists: path.is_dir(), path: path.to_string_lossy().into_owned() })
}

/// The file name ndisc suggests and writes for a label: its matching key
/// with dashes for gaps and `-label` on the end — `Stuff Records` →
/// `stuff-records-label`, `Móatún 7` → `moatun-7-label`, `R & S Records` →
/// `r-&-s-records-label`. Lower case so no rename is ever case-only, ASCII
/// for Latin names so any keyboard can type it, nothing any OS forbids, and
/// `-label` rules out Windows' reserved names. A suggestion only: matching
/// takes any spelling with the same key.
fn label_file_name(name: &str) -> String {
    let w = label_words(name);
    if w.is_empty() {
        "label".into()
    } else {
        format!("{}-label", w.replace(' ', "-"))
    }
}

/// jpg, png, webp, gif or avif, from a file's own extension.
fn label_ext_of(file: &str) -> String {
    let e = file.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
    match e.as_str() {
        "jpeg" => "jpg".into(),
        "" => "jpg".into(),
        x => x.into(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelFillInput {
    pub name: String,
    pub image_url: String,
    #[serde(default)]
    pub art_file: Option<String>,
}

/// One file `_labels` would gain.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LabelFillItem {
    /// Every label this file is for (two names of one label share it).
    pub labels: Vec<String>,
    /// "copy" (from the old folder), "download" (the label's own published
    /// image) or "exists" (already in `_labels` under this name: only the
    /// labels are pointed at it).
    pub action: String,
    /// The old folder's file (full path) or the published address.
    pub source: String,
    /// The file name in `_labels`.
    pub file: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelFillPlan {
    pub target: String,
    pub target_exists: bool,
    /// The old folder copied from, if one was given.
    pub source: Option<String>,
    pub items: Vec<LabelFillItem>,
    /// Labels with nothing to fill from: no master in the old folder and no
    /// image of their own (the placeholder, or none at all).
    pub nothing: Vec<String>,
}

fn plan_label_fill(
    target: &std::path::Path,
    source: Option<&str>,
    labels: &[LabelFillInput],
) -> Result<LabelFillPlan, String> {
    // What is already in `_labels`, by lower-cased name, and by lower-cased
    // STEM as well: a label's file is its file whatever its extension, and
    // ncover's Convert turns `Peak Oil.png` into `Peak Oil.jpg` beside it. A
    // fill that looked only for the extension it was about to write would
    // copy the PNG straight back in and leave the label with two files.
    let present: Vec<String> =
        if target.is_dir() { label_art_files(&target.to_string_lossy())? } else { Vec::new() };
    let existing: std::collections::HashSet<String> =
        present.iter().map(|f| f.to_lowercase()).collect();
    // Keyed like matching is: `Werk.Discs.label.jpg` and `werk-discs-label.jpg`
    // are one label's file, so a fill never writes the other beside it.
    let by_stem: std::collections::HashMap<String, String> = present
        .iter()
        .map(|f| (label_words(&label_file_stem(f)), f.clone()))
        .collect();
    // The old folder's matches (name, close, hand pick), as 3a finds them.
    let src_matches: Vec<Option<String>> = match source.map(str::trim).filter(|s| !s.is_empty()) {
        Some(src) if std::path::Path::new(src) != target => {
            let files = label_art_files(src)?;
            let picks: Vec<LabelPickInput> = labels
                .iter()
                .map(|l| LabelPickInput { name: l.name.clone(), art_file: l.art_file.clone() })
                .collect();
            match_label_files(&files, &picks).0.into_iter().map(|m| m.file).collect()
        }
        _ => vec![None; labels.len()],
    };
    let mut used_names: std::collections::HashSet<String> = existing.clone();
    let mut claim = |base: &str, ext: &str, exists_ok: bool| -> (String, bool) {
        let first = format!("{base}.{ext}");
        if exists_ok {
            if existing.contains(&first.to_lowercase()) {
                return (first, true);
            }
            // The same label's file under another extension is still that
            // label's file — and the plan names the file that IS there.
            if let Some(found) = by_stem.get(&label_words(&label_file_stem(&first))) {
                return (found.clone(), true);
            }
        }
        let mut name = first;
        let mut n = 2;
        while used_names.contains(&name.to_lowercase()) {
            name = format!("{base} ({n}).{ext}");
            n += 1;
        }
        used_names.insert(name.to_lowercase());
        (name, false)
    };
    let mut items: Vec<LabelFillItem> = Vec::new();
    let mut covered = vec![false; labels.len()];

    // 1. Copies, one per source file, for every label that resolves to it.
    let mut by_file: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, m) in src_matches.iter().enumerate() {
        if let Some(f) = m {
            match by_file.iter_mut().find(|(g, _)| g == f) {
                Some((_, v)) => v.push(i),
                None => by_file.push((f.clone(), vec![i])),
            }
        }
    }
    for (file, idx) in by_file {
        // Named after the label whose words ARE the file's, else the first.
        let stem = label_words(&label_file_stem(&file));
        let lead = idx.iter().copied().find(|&i| label_words(&labels[i].name) == stem).unwrap_or(idx[0]);
        let base = label_file_name(&labels[lead].name);
        let (name, exists) = claim(&base, &label_ext_of(&file), true);
        let src = std::path::Path::new(source.unwrap_or("").trim()).join(&file);
        items.push(LabelFillItem {
            labels: idx.iter().map(|&i| labels[i].name.clone()).collect(),
            action: if exists { "exists" } else { "copy" }.into(),
            source: src.to_string_lossy().into_owned(),
            file: name,
        });
        for i in idx {
            covered[i] = true;
        }
    }

    // 2. Downloads: a label's OWN published image (an address fewer than
    // three labels share — three or more is a placeholder), for labels the
    // old folder had nothing for. One download per address; a second name
    // of one label shares it.
    let mut by_url: std::collections::HashMap<&str, Vec<usize>> = Default::default();
    for (i, l) in labels.iter().enumerate() {
        let u = l.image_url.trim();
        if u.starts_with("http") {
            by_url.entry(u).or_default().push(i);
        }
    }
    let mut urls: Vec<(&str, Vec<usize>)> = by_url.into_iter().collect();
    urls.sort_by_key(|(_, v)| v[0]);
    for (url, idx) in urls {
        if idx.len() >= 3 || idx.iter().any(|&i| covered[i]) {
            continue;
        }
        let lead = idx[0];
        let ext = url.rsplit('/').next().map(label_ext_of).filter(|e| e.len() <= 4).unwrap_or_else(|| "jpg".into());
        let (name, exists) = claim(&label_file_name(&labels[lead].name), &ext, true);
        items.push(LabelFillItem {
            labels: idx.iter().map(|&i| labels[i].name.clone()).collect(),
            action: if exists { "exists" } else { "download" }.into(),
            source: url.to_string(),
            file: name,
        });
        for i in idx {
            covered[i] = true;
        }
    }
    let nothing = labels.iter().zip(&covered).filter(|(_, c)| !**c).map(|(l, _)| l.name.clone()).collect();
    Ok(LabelFillPlan {
        target: target.to_string_lossy().into_owned(),
        target_exists: target.is_dir(),
        source: source.map(str::to_string),
        items,
        nothing,
    })
}

/// What filling `_labels` would do, read-only: copies from `source` (the
/// old label art folder, if given) and downloads of labels' own published
/// images, each with the file name it would get.
#[tauri::command]
fn plan_labels_fill(
    app: tauri::AppHandle,
    source: Option<String>,
    labels: Vec<LabelFillInput>,
) -> Result<LabelFillPlan, String> {
    let root = library_root(&app)?;
    let target = std::path::Path::new(root.trim()).join(LABELS_DIR);
    plan_label_fill(&target, source.as_deref(), &labels)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelFillResult {
    pub file: String,
    pub labels: Vec<String>,
    /// "ok", "exists", or the error.
    pub status: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelFillRun {
    pub target: String,
    pub written: usize,
    pub results: Vec<LabelFillResult>,
    pub log: String,
}

/// Write `bytes` as `target/file` unless a file is there: a temp name, then
/// a rename, so a half-written file never has the real name.
fn write_new_file(dir: &std::path::Path, file: &str, bytes: &[u8]) -> Result<(), String> {
    let dest = dir.join(file);
    if dest.exists() {
        return Err("a file of that name is already there; not overwritten".into());
    }
    let tmp = dir.join(format!(".{file}.ndisc-tmp"));
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    if dest.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Err("a file of that name appeared meanwhile; not overwritten".into());
    }
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename into {}: {e}", dest.display())
    })
}

/// Fill `_labels` from a plan: create the folder, copy, download (checked
/// against the SHA-256 in the address when it carries one), never overwrite,
/// and log every file to `<app data>/label-art-fill.tsv`.
/// Emits `label-fill:progress` (ImportProgress).
#[tauri::command]
async fn run_labels_fill(app: tauri::AppHandle, items: Vec<LabelFillItem>) -> Result<LabelFillRun, String> {
    let root = library_root(&app)?;
    let target = std::path::Path::new(root.trim()).join(LABELS_DIR);
    std::fs::create_dir_all(&target).map_err(|e| format!("create {}: {e}", target.display()))?;
    let log_path = app_data_dir(&app)?.join(if cfg!(debug_assertions) {
        "label-art-fill-dev.tsv"
    } else {
        "label-art-fill.tsv"
    });
    let http = cover_http_client()?;
    let n = items.len();
    let mut results = Vec::with_capacity(n);
    let mut written = 0;
    let mut log = String::new();
    let now = chrono_like_now();
    for (i, it) in items.into_iter().enumerate() {
        let _ = app.emit(
            "label-fill:progress",
            ImportProgress { current: i + 1, total: n, current_dir: it.labels.join(", ") },
        );
        let status = match it.action.as_str() {
            "exists" => "exists".to_string(),
            "copy" => match std::fs::read(&it.source) {
                Ok(b) => write_new_file(&target, &it.file, &b).map(|_| "ok".to_string()).unwrap_or_else(|e| e),
                Err(e) => format!("read {}: {e}", it.source),
            },
            "download" => match fetch_bytes(&http, &it.source).await {
                Ok(b) => match blossom::sha256_in_url(&it.source) {
                    Some(want) if blossom::sha256_hex(&b) != want => {
                        "the download does not match the hash in its address; not written".to_string()
                    }
                    _ => write_new_file(&target, &it.file, &b).map(|_| "ok".to_string()).unwrap_or_else(|e| e),
                },
                Err(e) => e,
            },
            other => format!("unknown action {other}"),
        };
        if status == "ok" {
            written += 1;
        }
        log.push_str(&format!(
            "{now}\t{}\t{}\t{}\t{}\t{}\n",
            it.action,
            it.labels.join("; ").replace(['\t', '\n'], " "),
            it.source.replace(['\t', '\n'], " "),
            it.file,
            status.replace(['\t', '\n'], " ")
        ));
        results.push(LabelFillResult { file: it.file, labels: it.labels, status });
    }
    {
        use std::io::Write;
        let fresh = !log_path.exists();
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("open {}: {e}", log_path.display()))?;
        if fresh {
            let _ = f.write_all(b"# time\taction\tlabels\tsource\tfile written\tstatus\n");
        }
        f.write_all(log.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(LabelFillRun {
        target: target.to_string_lossy().into_owned(),
        written,
        results,
        log: log_path.to_string_lossy().into_owned(),
    })
}

/// Seconds since the epoch, for the fill log (UTC; the log is for reading
/// back, not for display).
fn chrono_like_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod label_fill_tests {
    use super::*;

    fn input(name: &str, url: &str) -> LabelFillInput {
        LabelFillInput { name: name.into(), image_url: url.into(), art_file: None }
    }

    /// The real plan: `NDISC_LABELS_JSON=<labels> NDISC_LABEL_DIR=<old folder>
    /// cargo test real_label_fill -- --ignored --nocapture`. Read-only.
    #[test]
    #[ignore]
    fn real_label_fill() {
        let (Ok(lj), Ok(dir)) = (std::env::var("NDISC_LABELS_JSON"), std::env::var("NDISC_LABEL_DIR")) else {
            return;
        };
        let labels: Vec<LabelFillInput> = serde_json::from_str(&std::fs::read_to_string(lj).unwrap()).unwrap();
        let target = std::env::temp_dir().join("ndisc-real-fill-target").join(LABELS_DIR);
        let plan = plan_label_fill(&target, Some(&dir), &labels).unwrap();
        let n = |a: &str| plan.items.iter().filter(|i| i.action == a).count();
        let labels_in = |a: &str| plan.items.iter().filter(|i| i.action == a).map(|i| i.labels.len()).sum::<usize>();
        println!(
            "{} labels: copy {} files for {} labels, download {} for {}, nothing for {}",
            labels.len(), n("copy"), labels_in("copy"), n("download"), labels_in("download"), plan.nothing.len()
        );
        for i in plan.items.iter().filter(|i| i.action == "download") {
            println!("  download {} -> {}", i.labels.join(" + "), i.file);
        }
        for i in plan.items.iter().filter(|i| i.labels.len() > 1).take(8) {
            println!("  shared: {} -> {}", i.labels.join(" + "), i.file);
        }
    }

    /// One real download of the plan, hash-checked, into a temp folder:
    /// the same two steps `run_labels_fill` takes. Network; writes only temp.
    #[test]
    #[ignore]
    fn real_label_download() {
        let (Ok(lj), Ok(dir)) = (std::env::var("NDISC_LABELS_JSON"), std::env::var("NDISC_LABEL_DIR")) else {
            return;
        };
        let labels: Vec<LabelFillInput> = serde_json::from_str(&std::fs::read_to_string(lj).unwrap()).unwrap();
        let target = std::env::temp_dir().join("ndisc-real-download").join(LABELS_DIR);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::create_dir_all(&target).unwrap();
        let plan = plan_label_fill(&target, Some(&dir), &labels).unwrap();
        let it = plan.items.iter().find(|i| i.action == "download").expect("a download");
        let http = cover_http_client().unwrap();
        let bytes = tauri::async_runtime::block_on(fetch_bytes(&http, &it.source)).unwrap();
        let want = blossom::sha256_in_url(&it.source).expect("a hash in the address");
        assert_eq!(blossom::sha256_hex(&bytes), want, "the download is what the address names");
        write_new_file(&target, &it.file, &bytes).unwrap();
        let back = std::fs::read(target.join(&it.file)).unwrap();
        println!("{} -> {} ({} bytes, {:?})", it.labels.join(" + "), it.file, back.len(), blossom::image_dims(&back));
        assert!(write_new_file(&target, &it.file, b"x").is_err(), "a second write is refused");
    }

    #[test]
    fn a_label_name_is_a_file_name_on_every_os() {
        assert_eq!(label_file_name("Stuff Records"), "stuff-records-label");
        assert_eq!(label_file_name("Planet μ / Matador"), "planet-mu-matador-label");
        assert_eq!(label_file_name("Móatún 7"), "moatun-7-label");
        assert_eq!(label_file_name("WéMè Records"), "weme-records-label");
        assert_eq!(label_file_name("R & S Records"), "r-&-s-records-label");
        assert_eq!(label_file_name("!K7 Records"), "!k7-records-label");
        assert_eq!(label_file_name("His Master's Voice"), "his-masters-voice-label");
        assert_eq!(label_file_name("E’G"), "eg-label");
        assert_eq!(label_file_name("echospace [detroit]"), "echospace-detroit-label");
        assert_eq!(label_file_name("10/30 Uproar Records"), "10-30-uproar-records-label");
        assert_eq!(label_file_name("What?  Records."), "what-records-label");
        assert_eq!(label_file_name("CON"), "con-label", "never a reserved name");
        assert_eq!(label_file_name("Dear Boss."), "dear-boss-label");
        assert_eq!(label_file_name("трип"), "трип-label");
        assert_eq!(label_file_name("  "), "label");
        // Whatever is suggested is found again by its own label.
        for n in ["Stuff Records", "Móatún 7", "Planet μ", "R & S Records", "!K7 Records", "E’G", "Play Label"] {
            assert_eq!(label_words(&label_file_stem(&format!("{}.jpg", label_file_name(n)))), label_words(n), "{n}");
        }
    }

    #[test]
    fn every_spelling_of_a_label_file_is_one_key() {
        let key = |f: &str| label_words(&label_file_stem(f));
        for f in [
            "Stuff.Records.label.jpg",
            "stuff.records.label.jpg",
            "stuff records label.jpg",
            "stuff-records-label.jpg",
            "stuff_records_label.jpeg",
            "Stuff Records.png",
        ] {
            assert_eq!(key(f), "stuff records", "{f}");
        }
        assert_eq!(key("moatun-7-label.jpg"), label_words("Móatún 7"));
        assert_eq!(key("Moatun.7.label.jpg"), label_words("Móatún 7"));
        assert_eq!(key("Börft.Records.label.jpg"), key("borft-records-label.jpg"));
        assert_eq!(key("planet-mu-label.jpg"), label_words("Planet μ"));
        assert_eq!(key("HisMasters.Voice.label.jpg"), "hismasters voice");
        assert_eq!(key("labelle.jpg"), "labelle", "label inside a word is not the suffix");
    }

    #[test]
    fn a_fill_never_writes_a_second_file_for_a_renamed_one() {
        let base = std::env::temp_dir().join("ndisc-label-fill-renamed");
        let _ = std::fs::remove_dir_all(&base);
        let target = base.join(LABELS_DIR);
        std::fs::create_dir_all(&target).unwrap();
        for f in ["werk-discs-label.jpg", "Móatún.7.label.jpg", "Planet Mu.png"] {
            std::fs::write(target.join(f), b"x").unwrap();
        }
        let labels = vec![
            input("Werk Discs", "https://x/1.jpg"),
            input("Móatún 7", "https://x/2.jpg"),
            input("Planet μ", "https://x/3.jpg"),
        ];
        let plan = plan_label_fill(&target, None, &labels).unwrap();
        let got: Vec<(&str, &str)> = plan.items.iter().map(|i| (i.action.as_str(), i.file.as_str())).collect();
        assert_eq!(
            got,
            [("exists", "werk-discs-label.jpg"), ("exists", "Móatún.7.label.jpg"), ("exists", "Planet Mu.png")]
        );
    }

    #[test]
    fn copies_downloads_and_the_rest() {
        let base = std::env::temp_dir().join("ndisc-label-fill-plan");
        let _ = std::fs::remove_dir_all(&base);
        let old = base.join("old");
        let target = base.join("music").join(LABELS_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        for f in ["Red.Rhino.rcords.label.jpg", "rephlex.label.jpg", "Warp.label.png"] {
            std::fs::write(old.join(f), b"x").unwrap();
        }
        std::fs::write(target.join("Warp.png"), b"x").unwrap(); // already filled once
        let ph = "https://b.example/placeholder.png";
        let labels = vec![
            input("Red Rhino Records", ph),
            input("Rephlex Records", "https://b.example/r.jpg"),
            input("Rephlex", "https://b.example/r.jpg"),
            input("Warp", "https://b.example/w.png"),
            input("Metalheadz", "https://b.example/aa11.jpg"),
            input("EMI", "https://b.example/emi.jpg"),
            input("EMI America", "https://b.example/emi.jpg"),
            input("Nobody", ph),
            input("Nobody Else", ph),
            input("No Image", ""),
        ];
        let plan = plan_label_fill(&target, Some(old.to_str().unwrap()), &labels).unwrap();
        let got: Vec<(String, &str, String)> =
            plan.items.iter().map(|i| (i.labels.join("+"), i.action.as_str(), i.file.clone())).collect();
        assert_eq!(
            got,
            [
                ("Red Rhino Records".into(), "copy", "red-rhino-records-label.jpg".into()),
                ("Rephlex Records+Rephlex".into(), "copy", "rephlex-label.jpg".into()),
                ("Warp".into(), "exists", "Warp.png".into()),
                ("Metalheadz".into(), "download", "metalheadz-label.jpg".into()),
                ("EMI+EMI America".into(), "download", "emi-label.jpg".into()),
            ],
            "one copy per master, named after the label whose words it is; own images downloaded once; the placeholder never"
        );
        assert_eq!(plan.nothing, ["Nobody", "Nobody Else", "No Image"]);
    }

    #[test]
    fn a_name_two_labels_would_share_gets_a_number_and_nothing_is_overwritten() {
        let base = std::env::temp_dir().join("ndisc-label-fill-clash");
        let _ = std::fs::remove_dir_all(&base);
        let target = base.join(LABELS_DIR);
        std::fs::create_dir_all(&target).unwrap();
        let labels = vec![input("A/B", "https://x/1.jpg"), input("A:B", "https://x/2.jpg")];
        let plan = plan_label_fill(&target, None, &labels).unwrap();
        let files: Vec<&str> = plan.items.iter().map(|i| i.file.as_str()).collect();
        assert_eq!(files, ["a-b-label.jpg", "a-b-label (2).jpg"]);

        std::fs::write(target.join("Keep.jpg"), b"original").unwrap();
        assert!(write_new_file(&target, "Keep.jpg", b"new").is_err());
        assert_eq!(std::fs::read(target.join("Keep.jpg")).unwrap(), b"original");
        write_new_file(&target, "New.jpg", b"n").unwrap();
        assert!(!target.join(".New.jpg.ndisc-tmp").exists());
    }

    #[test]
    fn a_library_walk_never_enters_labels() {
        let base = std::env::temp_dir().join("ndisc-label-walk");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("A/One")).unwrap();
        std::fs::create_dir_all(base.join(LABELS_DIR)).unwrap();
        std::fs::write(base.join("A/One/01.flac"), b"x").unwrap();
        std::fs::write(base.join(LABELS_DIR).join("Warp.jpg"), b"x").unwrap();
        std::fs::write(base.join(LABELS_DIR).join("odd.flac"), b"x").unwrap();
        let seen: Vec<PathBuf> = WalkDir::new(&base)
            .into_iter()
            .filter_entry(not_label_art_dir)
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        assert_eq!(seen, [base.join("A/One/01.flac")], "even audio in _labels is not a release");
    }
}

/// Inbound shape for `publish_labels`. Carries the per-label image URL
/// the frontend already has (from the `labels` table, via load_labels).
/// Entries with an empty `name`, or with neither an image nor a parent, are
/// dropped at the Rust boundary so the published manifest only contains
/// real entries.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LabelInput {
    name: String,
    image_url: String,
    /// The parent label's name (sublabels). Not sent by the label-art move.
    #[serde(default)]
    parent: Option<String>,
}

/// The labels.v1 manifest content (kind:31238), per `schema/labels.v1.json`:
/// `image` when there is one, `parent` when there is one (amendment
/// 2026-11-26), and an entry with neither is left out. Parents are kept one
/// level deep, as they are stored (`normalise_label_parents`).
fn labels_manifest_content(labels: &[LabelInput]) -> serde_json::Value {
    let rows: Vec<LabelRow> = labels
        .iter()
        .map(|l| LabelRow {
            name: l.name.clone(),
            image_url: l.image_url.clone(),
            site_url: None,
            art_file: None,
            parent: l.parent.clone(),
        })
        .collect();
    let parents = normalise_label_parents(&rows);
    let mut labels_obj = serde_json::Map::new();
    for (entry, parent) in labels.iter().zip(parents) {
        let name = entry.name.trim();
        let url = entry.image_url.trim();
        if name.is_empty() || (url.is_empty() && parent.is_none()) {
            continue;
        }
        let mut value = serde_json::Map::new();
        if !url.is_empty() {
            value.insert("image".to_string(), serde_json::Value::String(url.to_string()));
        }
        if let Some(p) = parent {
            value.insert("parent".to_string(), serde_json::Value::String(p));
        }
        labels_obj.insert(name.to_string(), serde_json::Value::Object(value));
    }
    serde_json::json!({
        "schemaVersion": "labels.v1",
        "labels": labels_obj,
    })
}

/// Publish the labels.v1 manifest (kind:31238) so consumers (glmps web
/// viewers) can render record-label images on release detail pages.
/// d-tag is fixed at `disco-vault:labels` (one event per author —
/// republishing replaces). Content schema is locked at `labels.v1`.
/// See `schema/labels.v1.json`.
#[tauri::command]
async fn publish_labels(
    labels: Vec<LabelInput>,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let content = labels_manifest_content(&labels);
    let content_str = serde_json::to_string(&content).map_err(|e| e.to_string())?;

    let tags = vec![
        Tag::parse(["d", LABELS_D_TAG]).map_err(|e| e.to_string())?,
        Tag::parse(["alt", LABELS_ALT]).map_err(|e| e.to_string())?,
    ];

    let event = EventBuilder::new(Kind::Custom(KIND_LABELS), &content_str)
        .tags(tags)
        .sign_with_keys(&keys)
        .map_err(|e| e.to_string())?;
    let event_id = event.id.to_string();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    if accepted_by.is_empty() {
        let first = rejected
            .first()
            .map(|r| format!("{}: {}", r.relay, r.error))
            .unwrap_or_else(|| "no relays accepted the event".to_string());
        return Err(format!("publish failed — {first}"));
    }

    Ok(PublishResult {
        event_id,
        naddr: String::new(),
        accepted_by,
        rejected,
    })
}

#[tauri::command]
async fn publish_release(
    app: tauri::AppHandle,
    release_id: i64,
    relays: Vec<String>,
) -> Result<PublishResult, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let release: Release = {
        let conn = open(&app)?;
        // The publishing lock (collections § 5a) — enforced here, not in the
        // UI, because it is a safety property.
        if let Some(lock) = publish_locks(&conn, Some(&[release_id]))?.first() {
            return Err(lock_message(lock));
        }
        let sql = format!(
            "SELECT {} FROM releases WHERE id = ?1",
            RELEASE_SELECT_COLS
        );
        conn.query_row(&sql, params![release_id], row_to_release)
            .map_err(|e| e.to_string())?
    };

    let event = release_event(&keys, &release)?;
    let event_id = event.id.to_string();
    let naddr = build_naddr(&keys, &release_d_tag(release_id), &relays).unwrap_or_default();

    let client = build_client(keys, &relays).await;
    let send_result = client.send_event(&event).await;
    let _ = client.shutdown().await;

    let output = send_result.map_err(|e| e.to_string())?;
    let (accepted_by, rejected) = split_send_output(&output);

    // Persist publish state if at least one relay accepted. Mixed-result is
    // still "published" — the event exists on the network from then on.
    if !accepted_by.is_empty() {
        let conn = open(&app)?;
        conn.execute(
            "UPDATE releases
             SET last_published_at = strftime('%s','now'),
                 last_published_naddr = ?1,
                 last_published_event_id = ?2,
                 publish_state = 'published'
             WHERE id = ?3",
            params![naddr, event_id, release_id],
        )
        .map_err(|e| e.to_string())?;
    }

    // Keep the suite manifest in step with publish state, no manual export
    // needed. Best-effort — a manifest write must never fail the publish itself.
    if !accepted_by.is_empty() {
        let _ = write_published_manifest(&app);
    }

    Ok(PublishResult {
        event_id,
        naddr,
        accepted_by,
        rejected,
    })
}

#[tauri::command]
async fn publish_ids(
    app: tauri::AppHandle,
    ids: Vec<i64>,
    relays: Vec<String>,
) -> Result<PublishLibrarySummary, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    // Resolve the explicit id set to rows in the given order. This is the ONLY
    // bulk publish path — the caller passes exactly the ids on screen, so the
    // operation can never drift from what the user sees (no filter re-derived
    // on the backend). Ids that vanished between resolve and send are skipped.
    let releases = resolve_release_ids(&app, &ids)?;
    // The publishing lock (collections § 5a), decided once for the batch.
    let locks: HashMap<i64, PublishLock> = publish_locks(&open(&app)?, Some(&ids))?
        .into_iter()
        .map(|l| (l.release_id, l))
        .collect();

    let total = releases.len();
    let _ = app.emit("publish:started", total);
    let client = build_client(keys.clone(), &relays).await;

    let mut summary = PublishLibrarySummary {
        total,
        published: 0,
        skipped: 0,
        failed: 0,
        locked: 0,
    };

    for (i, r) in releases.iter().enumerate() {
        if let Some(lock) = r.id.and_then(|id| locks.get(&id)) {
            summary.locked += 1;
            emit_publish_progress(&app, i + 1, total, r, vec![], one_error(&lock_message(lock)));
            continue;
        }
        let event = match release_event(&keys, r) {
            Ok(e) => e,
            Err(_) => {
                summary.failed += 1;
                emit_publish_progress(&app, i + 1, total, r, vec![], one_error("could not build event"));
                continue;
            }
        };
        match client.send_event(&event).await {
            Ok(output) => {
                let (accepted_by, rejected) = split_send_output(&output);
                if !accepted_by.is_empty() {
                    summary.published += 1;
                    if let Some(id) = r.id {
                        let naddr = build_naddr(&keys, &release_d_tag(id), &relays)
                            .unwrap_or_default();
                        let conn = open(&app)?;
                        let _ = conn.execute(
                            "UPDATE releases
                             SET last_published_at = strftime('%s','now'),
                                 last_published_naddr = ?1,
                                 last_published_event_id = ?2,
                                 publish_state = 'published'
                             WHERE id = ?3",
                            params![naddr, event.id.to_string(), id],
                        );
                    }
                } else {
                    summary.failed += 1;
                }
                emit_publish_progress(&app, i + 1, total, r, accepted_by, rejected);
            }
            Err(e) => {
                summary.failed += 1;
                emit_publish_progress(&app, i + 1, total, r, vec![], one_error(&e.to_string()));
            }
        }
        // Be polite to relays — don't hammer.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let _ = client.shutdown().await;
    // One manifest refresh after the batch if anything actually published.
    if summary.published > 0 {
        let _ = write_published_manifest(&app);
    }
    Ok(summary)
}

#[tauri::command]
async fn unpublish_ids(
    app: tauri::AppHandle,
    ids: Vec<i64>,
    relays: Vec<String>,
) -> Result<PublishLibrarySummary, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let releases = resolve_release_ids(&app, &ids)?;

    let total = releases.len();
    let _ = app.emit("publish:started", total);
    let client = build_client(keys.clone(), &relays).await;

    let mut summary = PublishLibrarySummary {
        total,
        published: 0,
        skipped: 0,
        failed: 0,
        locked: 0,
    };

    for (i, r) in releases.iter().enumerate() {
        // Only a live event can be retracted. never / retracted rows have
        // nothing on relays, so a kind:5 would be noise — skip them and don't
        // mislabel their state.
        let state = r.publish_state.as_deref().unwrap_or("never");
        if state != "published" && state != "stale" {
            summary.skipped += 1;
            emit_publish_progress(&app, i + 1, total, r, vec![], vec![]);
            continue;
        }

        let build = || -> Result<Event, String> {
            let id = r.id.ok_or_else(|| "release has no id".to_string())?;
            let known: Vec<String> =
                r.last_published_event_id.clone().into_iter().collect();
            release_delete_event(&keys, id, &known)
        };
        let event = match build() {
            Ok(e) => e,
            Err(err) => {
                summary.failed += 1;
                emit_publish_progress(&app, i + 1, total, r, vec![], one_error(&err));
                continue;
            }
        };

        match client.send_event(&event).await {
            Ok(output) => {
                let (accepted_by, rejected) = split_send_output(&output);
                if !accepted_by.is_empty() {
                    summary.published += 1;
                    if let Some(id) = r.id {
                        let conn = open(&app)?;
                        let _ = conn.execute(
                            "UPDATE releases
                             SET last_published_at = NULL, last_published_naddr = NULL,
                                 last_published_event_id = NULL,
                                 publish_state = 'retracted'
                             WHERE id = ?1",
                            params![id],
                        );
                    }
                } else {
                    summary.failed += 1;
                }
                emit_publish_progress(&app, i + 1, total, r, accepted_by, rejected);
            }
            Err(e) => {
                summary.failed += 1;
                emit_publish_progress(&app, i + 1, total, r, vec![], one_error(&e.to_string()));
            }
        }
        // Be polite to relays — don't hammer.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let _ = client.shutdown().await;
    // One manifest refresh after the batch if any retraction landed.
    if summary.published > 0 {
        let _ = write_published_manifest(&app);
    }
    Ok(summary)
}

/// Fetch the given release ids in order, skipping any that no longer exist.
/// Shared by the by-id bulk publish/unpublish paths.
fn resolve_release_ids(app: &tauri::AppHandle, ids: &[i64]) -> Result<Vec<Release>, String> {
    let conn = open(app)?;
    let sql = format!("SELECT {} FROM releases WHERE id = ?1", RELEASE_SELECT_COLS);
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Ok(r) = stmt.query_row(params![id], row_to_release) {
            out.push(r);
        }
    }
    Ok(out)
}

/// One-line RelayError helper for the "*"-relay (whole-op) failure case.
fn one_error(msg: &str) -> Vec<RelayError> {
    vec![RelayError {
        relay: "*".into(),
        error: msg.to_string(),
    }]
}

/// Emit a `publish:progress` tick. Shared by publish_ids / unpublish_ids so the
/// frontend progress UI is identical for both.
fn emit_publish_progress(
    app: &tauri::AppHandle,
    current: usize,
    total: usize,
    r: &Release,
    accepted_by: Vec<String>,
    rejected: Vec<RelayError>,
) {
    let _ = app.emit(
        "publish:progress",
        PublishProgress {
            current,
            total,
            title: r.title.clone(),
            artist: r.artist.clone(),
            accepted_by,
            rejected,
        },
    );
}

// Backfill local publish state from what relays already hold. Read-only on the
// relay side: no events are signed or sent. For each kind:31237 event authored
// by our key, the `d` tag maps back to a local release id; releases that have
// no publish markers get them written from the event's own created_at.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OrphanEvent {
    pub id: i64,
    pub artist: String,
    pub title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileSummary {
    pub events_found: usize,
    pub matched: usize,
    pub updated: usize,
    pub already_marked: usize,
    pub unmatched: usize,
    // Relay events whose d-tag maps to no local release — typically left
    // behind when the DB was rebuilt and release ids shifted.
    pub orphans: Vec<OrphanEvent>,
}

// First value of a named tag on an event, e.g. tag_value(ev, "artist").
fn tag_value<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event.tags.iter().find_map(|t| {
        let s = t.as_slice();
        if s.len() >= 2 && s[0] == name {
            Some(s[1].as_str())
        } else {
            None
        }
    })
}

#[tauri::command]
async fn reconcile_published(
    app: tauri::AppHandle,
    relays: Vec<String>,
) -> Result<ReconcileSummary, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;
    let pubkey = keys.public_key();

    let client = build_client(keys.clone(), &relays).await;
    // Fetch release events and our own deletions together — a non-compliant
    // relay may still serve a release we have already deleted, so we need the
    // kind:5 events to filter those back out (NIP-09).
    let filter = Filter::new()
        .author(pubkey)
        .kinds([Kind::Custom(KIND_RELEASE), Kind::EventDeletion]);
    let fetch = client.fetch_events(filter, Duration::from_secs(10)).await;
    let _ = client.shutdown().await;
    let events = fetch.map_err(|e| e.to_string())?;

    // Release id -> timestamp of the newest kind:5 targeting it, parsed from
    // `a` tags of the form "<kind>:<pubkey>:disco-vault:<id>".
    let mut deleted: HashMap<i64, u64> = HashMap::new();
    for event in events.iter() {
        if event.kind != Kind::EventDeletion {
            continue;
        }
        for tag in event.tags.iter() {
            let s = tag.as_slice();
            if s.len() >= 2 && s[0] == "a" {
                if let Some(d) = s[1].splitn(3, ':').nth(2) {
                    if let Some(id_str) = d.strip_prefix("disco-vault:") {
                        if let Ok(id) = id_str.parse::<i64>() {
                            // Keep the NEWEST deletion per id. A deletion only
                            // kills events created at or before it — a release
                            // retracted and then published again is live, not
                            // deleted. Recording a bare id here (ignoring when
                            // it was deleted) made every id that had ever been
                            // unpublished look permanently dead, which after a
                            // bulk unpublish/republish cycle is the whole
                            // library.
                            let at = event.created_at.as_u64();
                            deleted
                                .entry(id)
                                .and_modify(|t| *t = (*t).max(at))
                                .or_insert(at);
                        }
                    }
                }
            }
        }
    }

    // Newest release event per id, skipping any the user has deleted.
    // Replaceable events should be unique per d-tag, but relays can briefly
    // carry stale copies — hence keeping the newest created_at wins.
    let mut latest: HashMap<i64, &Event> = HashMap::new();
    for event in events.iter() {
        if event.kind != Kind::Custom(KIND_RELEASE) {
            continue;
        }
        let Some(d) = event.tags.identifier() else {
            continue;
        };
        let Some(id_str) = d.strip_prefix("disco-vault:") else {
            continue;
        };
        let Ok(id) = id_str.parse::<i64>() else {
            continue;
        };
        if deleted
            .get(&id)
            .is_some_and(|&at| event.created_at.as_u64() <= at)
        {
            continue;
        }
        latest
            .entry(id)
            .and_modify(|e| {
                if event.created_at > e.created_at {
                    *e = event;
                }
            })
            .or_insert(event);
    }

    let mut summary = ReconcileSummary {
        events_found: latest.len(),
        matched: 0,
        updated: 0,
        already_marked: 0,
        unmatched: 0,
        orphans: Vec::new(),
    };

    let conn = open(&app)?;
    for (id, event) in latest {
        let existing: Option<Option<i64>> = conn
            .query_row(
                "SELECT last_published_at FROM releases WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match existing {
            None => {
                summary.unmatched += 1;
                summary.orphans.push(OrphanEvent {
                    id,
                    artist: tag_value(event, "artist").unwrap_or("").to_string(),
                    title: tag_value(event, "title").unwrap_or("").to_string(),
                });
            }
            Some(Some(_)) => {
                summary.matched += 1;
                summary.already_marked += 1;
                // Already marked published — but still adopt the event id the
                // relay is serving. Rows published before that column existed
                // have none, and without it their deletion can only carry an
                // `a` tag, which relays like nostr-rs-relay ignore outright.
                // This is the backfill path that makes those rows retractable.
                conn.execute(
                    "UPDATE releases SET last_published_event_id = ?1
                      WHERE id = ?2
                        AND (last_published_event_id IS NULL
                             OR last_published_event_id <> ?1)",
                    params![event.id.to_string(), id],
                )
                .map_err(|e| e.to_string())?;
            }
            Some(None) => {
                summary.matched += 1;
                let naddr = build_naddr(&keys, &release_d_tag(id), &relays)
                    .unwrap_or_default();
                conn.execute(
                    "UPDATE releases
                     SET last_published_at = ?1, last_published_naddr = ?2,
                         last_published_event_id = ?3,
                         publish_state = 'published'
                     WHERE id = ?4",
                    params![
                        event.created_at.as_u64() as i64,
                        naddr,
                        event.id.to_string(),
                        id
                    ],
                )
                .map_err(|e| e.to_string())?;
                summary.updated += 1;
            }
        }
    }

    summary.orphans.sort_by_key(|o| o.id);
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Relay reconciliation — what each relay actually serves, vs what we think
// ---------------------------------------------------------------------------
//
// reconcile_published (above) is the INBOUND direction: relays are the truth,
// local publish markers get backfilled from them. This is the OUTBOUND audit:
// the DB is the truth, and we ask each relay what it is still serving in our
// name. They diverge for two reasons that no amount of local bookkeeping can
// see:
//
//   * ghosts  — a release we retracted (or never published) that a relay still
//     serves, because it ignored our kind:5. relay.nfunc.xyz runs nostr-rs-relay,
//     which only honours deletion by `e` tag; every `a`-only deletion we ever
//     sent it was stored and never applied.
//   * orphans — an event whose d-tag points at a release id that no longer
//     exists locally (the DB was rebuilt and ids shifted). Nothing in the DB
//     can ever drive a deletion for these, so they are immortal until swept.
//
// Both are only discoverable by asking the relay, and both are fixable only by
// naming the live event id — which is why the audit collects them.

/// One relay's answer, and how it lines up with the DB.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAuditRow {
    pub relay: String,
    /// Distinct release coordinates this relay is serving for us.
    pub live: usize,
    /// Live, and the DB agrees it should be (publish_state = 'published').
    pub ok: usize,
    /// Live and expected, but the relay's copy predates our last publish.
    pub stale: usize,
    /// Live, but the DB says this release is not published. Should not exist.
    pub ghosts: Vec<i64>,
    /// Live, but there is no local release with this id at all.
    pub orphans: Vec<i64>,
    /// The DB says published, but this relay is not serving it.
    pub missing: Vec<i64>,
    /// kind:5 deletions this relay is holding for us (stored ≠ applied).
    pub deletions: usize,
    /// Set when the relay could not be reached; the counts are then meaningless.
    pub error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAudit {
    pub rows: Vec<RelayAuditRow>,
    /// Union across relays of everything that should not be live anywhere —
    /// the exact id set the purge acts on.
    pub purgeable: Vec<i64>,
    /// Union across relays of releases the DB calls published but that some
    /// relay is not serving. Re-publishing fixes them.
    pub missing: Vec<i64>,
    pub db_total: usize,
    pub db_published: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeSummary {
    pub total: usize,
    pub purged: usize,
    pub failed: usize,
    /// Ids that turned out to be legitimately published and were left alone.
    pub skipped: usize,
    pub errors: Vec<RelayError>,
}

// ---------------------------------------------------------------------------
// Content audit: does the wire still say what the catalogue says?
// ---------------------------------------------------------------------------
// The gap this closes. `publish_state` is a FLAG, set by whoever last touched
// the row; the relay audit checks existence and timestamps. Neither reads the
// served event's content. So a code path that mutates an emitted field without
// calling `mark_unpublished` leaves a release reading "published", its event
// newer than `last_published_at`, and its content silently wrong — which is
// exactly what happened for six days in September 2026 (see CHANGELOG
// 0.2.0-beta.8). Every existing check passed the whole time.
//
// This audit asks the only question that catches that class: for each release
// the DB believes is published, does the event the relays are serving carry
// the tags we would emit today? It derives "what we would emit" from
// `release_wire_form` — the same function `release_event` signs — so the audit
// cannot drift from the emitter.

/// One emitted tag whose served value differs from what we would emit now.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TagDiff {
    pub tag: String,
    /// What the relays are serving. None = the tag is absent on the wire.
    pub published: Option<String>,
    /// What we would emit from the current row. None = we would not emit it.
    pub local: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ContentDrift {
    pub id: i64,
    pub artist: String,
    pub title: String,
    /// Newest `created_at` seen for this coordinate, across all relays.
    pub published_at: i64,
    pub diffs: Vec<TagDiff>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentAudit {
    /// Releases the DB believes are published.
    pub expected: usize,
    /// Of those, found on at least one relay.
    pub found: usize,
    /// Found and byte-identical in every emitted tag.
    pub matching: usize,
    /// Found, but the wire disagrees with the row. THE POINT OF THIS AUDIT.
    pub drifted: Vec<ContentDrift>,
    /// Believed published, but no relay is serving it.
    pub absent: Vec<i64>,
    pub relays_checked: Vec<String>,
    pub errors: Vec<RelayError>,
    pub checked_at: i64,
}

/// Queue releases the content audit found drifted, so Publish re-emits them.
///
/// The audit is read-only by design, but a finding with no route to a fix is
/// half a feature: the largest group it surfaces is releases whose events
/// predate an ADDITIVE contract tag (`discs`, 2026-06). Nothing local changed,
/// so nothing ever marked them stale, and they would stay divergent forever.
///
/// Applies exactly `mark_unpublished`'s semantics — all three markers, not two
/// (see the beta.14 half-state). Ids are re-checked against the DB rather than
/// trusted from a possibly-stale dialog.
#[tauri::command]
fn queue_for_republish(app: tauri::AppHandle, ids: Vec<i64>) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let conn = open(&app)?;
    let mut queued = 0usize;
    for id in ids {
        let state: Option<String> = conn
            .query_row(
                "SELECT publish_state FROM releases WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        if state.as_deref() == Some("published") {
            mark_unpublished(&conn, id)?;
            queued += 1;
        }
    }
    Ok(queued)
}

/// Compare every published release's live event against its current row.
///
/// Read-only: no signing, no publishing, nothing written to the DB. It reports
/// what disagrees and leaves the decision to the operator, the same shape as
/// the scan's drift review.
#[tauri::command]
async fn audit_published_content(
    app: tauri::AppHandle,
    relays: Vec<String>,
) -> Result<ContentAudit, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    // Snapshot the rows we expect to be live, and the wire form each should
    // have. Done before any await — a rusqlite Connection is not Send.
    struct Expected {
        id: i64,
        artist: String,
        title: String,
        want: BTreeMap<String, String>,
    }
    let expected: Vec<Expected> = {
        let conn = open(&app)?;
        let sql = format!(
            "SELECT {} FROM releases WHERE publish_state = 'published'",
            RELEASE_SELECT_COLS
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_release)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            let r = r.map_err(|e| e.to_string())?;
            let Some(id) = r.id else { continue };
            let (tags, _content) = release_wire_form(&r)?;
            out.push(Expected {
                id,
                artist: r.artist.clone(),
                title: r.title.clone(),
                want: tag_map(&tags),
            });
        }
        out
    };

    // Progress is reported over two phases in one scale: fetching each relay,
    // then comparing each release. A relay fetch is the slow part (it pages
    // backwards through a whole library) so it gets its own step and its own
    // label rather than leaving the bar frozen.
    let total_steps = relays.len() + expected.len();
    let _ = app.emit("audit:started", total_steps);
    let mut step = 0usize;

    // Newest event per d-tag across every relay. A coordinate can differ
    // between relays; the newest is what a consumer resolves to.
    let mut live: HashMap<String, Event> = HashMap::new();
    let mut errors: Vec<RelayError> = Vec::new();
    for relay in &relays {
        step += 1;
        let _ = app.emit(
            "audit:progress",
            ImportProgress {
                current: step,
                total: total_steps,
                current_dir: format!("fetching {relay}"),
            },
        );
        match fetch_all_from_relay(relay, &keys, vec![Kind::Custom(KIND_RELEASE)]).await {
            Ok(events) => {
                for ev in events {
                    let Some(d) = tag_value(&ev, "d").map(str::to_string) else {
                        continue;
                    };
                    let newer = live
                        .get(&d)
                        .map(|e| ev.created_at > e.created_at)
                        .unwrap_or(true);
                    if newer {
                        live.insert(d, ev);
                    }
                }
            }
            Err(e) => errors.push(RelayError {
                relay: relay.clone(),
                error: e,
            }),
        }
    }

    let mut matching = 0usize;
    let mut found = 0usize;
    let mut drifted: Vec<ContentDrift> = Vec::new();
    let mut absent: Vec<i64> = Vec::new();

    for e in &expected {
        step += 1;
        let _ = app.emit(
            "audit:progress",
            ImportProgress {
                current: step,
                total: total_steps,
                current_dir: format!("{} — {}", e.artist, e.title),
            },
        );
        let d = release_d_tag(e.id);
        let Some(ev) = live.get(&d) else {
            absent.push(e.id);
            continue;
        };
        found += 1;
        let have = tag_map(ev.tags.as_slice());
        let diffs = diff_tag_maps(&have, &e.want);
        if diffs.is_empty() {
            matching += 1;
        } else {
            drifted.push(ContentDrift {
                id: e.id,
                artist: e.artist.clone(),
                title: e.title.clone(),
                published_at: ev.created_at.as_u64() as i64,
                diffs,
            });
        }
    }
    drifted.sort_by(|a, b| a.artist.cmp(&b.artist).then(a.title.cmp(&b.title)));
    absent.sort_unstable();

    Ok(ContentAudit {
        expected: expected.len(),
        found,
        matching,
        drifted,
        absent,
        relays_checked: relays,
        errors,
        checked_at: now_secs(),
    })
}

/// Flatten a tag list to name -> value for comparison.
///
/// Repeatable tags (`genre`, and `i` on some releases) are joined with `\u{1f}`
/// so ORDER IS PRESERVED — `genre` slot order is emission priority and a
/// reordering is a real difference, not a cosmetic one. The `d` tag is dropped:
/// it is the coordinate, so it is equal by construction and would only add
/// noise.
fn tag_map(tags: &[Tag]) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for t in tags {
        let v = t.clone().to_vec();
        if v.len() < 2 || v[0] == "d" {
            continue;
        }
        m.entry(v[0].clone()).or_default().push(v[1].clone());
    }
    m.into_iter()
        .map(|(k, vs)| (k, vs.join("\u{1f}")))
        .collect()
}

/// Tags present in one map and not the other, or present in both with
/// different values. Sorted by tag name so output is stable.
fn diff_tag_maps(
    published: &BTreeMap<String, String>,
    local: &BTreeMap<String, String>,
) -> Vec<TagDiff> {
    let mut names: Vec<&String> = published.keys().chain(local.keys()).collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .filter_map(|n| {
            let p = published.get(n);
            let l = local.get(n);
            (p != l).then(|| TagDiff {
                tag: n.clone(),
                published: p.cloned(),
                local: l.cloned(),
            })
        })
        .collect()
}

/// Every event of the given kinds that a single relay holds for `pubkey`.
///
/// Pages backwards through `until` rather than issuing one unbounded REQ:
/// relays cap a single response (nostr-rs-relay at 500), so a naive fetch of a
/// 2,600-event library silently returns a fifth of it and every diff computed
/// from it is wrong. Stops when a page adds nothing new.
async fn fetch_all_from_relay(
    relay: &str,
    keys: &Keys,
    kinds: Vec<Kind>,
) -> Result<Vec<Event>, String> {
    let client = Client::builder().signer(keys.clone()).build();
    client
        .add_relay(relay)
        .await
        .map_err(|e| e.to_string())?;

    // try_connect_relay, NOT connect(): connect() returns immediately and the
    // socket comes up in the background, so the first REQ could fire before the
    // relay was reachable and come back empty. That empty page then looked like
    // "this relay serves nothing" — a healthy relay holding 1,732 events was
    // reported as `serving 0`, and every release on it as `absent`. A relay we
    // cannot reach must be an error, never an empty result.
    client
        .try_connect_relay(relay, Duration::from_secs(15))
        .await
        .map_err(|e| e.to_string())?;

    let pubkey = keys.public_key();

    let mut all: HashMap<EventId, Event> = HashMap::new();
    let mut until: Option<Timestamp> = None;

    // 40 pages x 500 = 20k events, far above any realistic library; the loop
    // is bounded so a misbehaving relay can't spin us forever.
    for _ in 0..40 {
        let mut filter = Filter::new()
            .author(pubkey)
            .kinds(kinds.clone())
            .limit(500);
        if let Some(u) = until {
            filter = filter.until(u);
        }
        let page = client
            .fetch_events(filter, Duration::from_secs(30))
            .await
            .map_err(|e| e.to_string())?;

        let before = all.len();
        let mut oldest: Option<u64> = None;
        for event in page.into_iter() {
            let at = event.created_at.as_u64();
            oldest = Some(oldest.map_or(at, |o: u64| o.min(at)));
            all.insert(event.id, event);
        }
        // No new events on this page — either the relay is dry, or it keeps
        // returning the same boundary batch. Either way, done.
        if all.len() == before {
            break;
        }
        let Some(o) = oldest else { break };
        // Step to `oldest` INCLUSIVE, not oldest - 1. A bulk publish stamps
        // hundreds of events with the same created_at, so a page boundary can
        // fall in the middle of one second; excluding that second drops every
        // event in it that didn't fit on the page. Overlap is free — events are
        // deduped by id — whereas a gap is silent and corrupts the diff.
        until = Some(Timestamp::from(o));
    }

    let _ = client.shutdown().await;
    Ok(all.into_values().collect())
}

/// Release id from a "disco-vault:<id>" d-tag.
fn release_id_from_d(d: &str) -> Option<i64> {
    d.strip_prefix("disco-vault:")?.parse::<i64>().ok()
}

/// Ask every configured relay what it is serving for us, and diff it against
/// the DB. Read-only: signs and sends nothing.
#[tauri::command]
async fn audit_relays(
    app: tauri::AppHandle,
    relays: Vec<String>,
) -> Result<RelayAudit, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    // Local truth: id -> (publish_state, last_published_at, last_published_event_id).
    let (db_state, db_total, db_published) = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, publish_state, last_published_at, last_published_event_id
                   FROM releases",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut map: HashMap<i64, (String, Option<i64>, Option<String>)> = HashMap::new();
        for row in rows {
            let (id, state, at, event_id) = row.map_err(|e| e.to_string())?;
            map.insert(id, (state.unwrap_or_else(|| "never".into()), at, event_id));
        }
        let published = map.values().filter(|(s, _, _)| s == "published").count();
        let total = map.len();
        (map, total, published)
    };

    let mut rows: Vec<RelayAuditRow> = Vec::new();
    let mut purgeable: HashSet<i64> = HashSet::new();
    // Ids for which at least one relay serves an event that is NOT older than
    // our last publish — i.e. somebody out there has the current version.
    //
    // This is the only thing that decides whether a release needs re-publishing.
    // A reader unions its relays and keeps the newest event per coordinate
    // (NIP-01 replaceable), so one relay holding a stale copy is harmless as
    // long as another holds the current one — the newer event wins. Counting a
    // release as "needs work" because SOME relay lags would flag the whole
    // library the moment one under-populated relay (primal) is in the list.
    let mut current_anywhere: HashSet<i64> = HashSet::new();

    for relay in &relays {
        let events = match fetch_all_from_relay(
            relay,
            &keys,
            vec![Kind::Custom(KIND_RELEASE), Kind::EventDeletion],
        )
        .await
        {
            Ok(e) => e,
            Err(err) => {
                rows.push(RelayAuditRow {
                    relay: relay.clone(),
                    live: 0,
                    ok: 0,
                    stale: 0,
                    ghosts: Vec::new(),
                    orphans: Vec::new(),
                    missing: Vec::new(),
                    deletions: 0,
                    error: Some(err),
                });
                continue;
            }
        };

        let deletions = events
            .iter()
            .filter(|e| e.kind == Kind::EventDeletion)
            .count();

        // Newest release event per id — what this relay would actually serve.
        let mut latest: HashMap<i64, &Event> = HashMap::new();
        for event in events.iter() {
            if event.kind != Kind::Custom(KIND_RELEASE) {
                continue;
            }
            let Some(id) = event.tags.identifier().and_then(release_id_from_d) else {
                continue;
            };
            latest
                .entry(id)
                .and_modify(|e| {
                    if event.created_at > e.created_at {
                        *e = event;
                    }
                })
                .or_insert(event);
        }

        let mut row = RelayAuditRow {
            relay: relay.clone(),
            live: latest.len(),
            ok: 0,
            stale: 0,
            ghosts: Vec::new(),
            orphans: Vec::new(),
            missing: Vec::new(),
            deletions,
            error: None,
        };

        for (id, event) in latest.iter() {
            match db_state.get(id) {
                None => {
                    row.orphans.push(*id);
                    purgeable.insert(*id);
                }
                Some((state, at, event_id)) if state == "published" => {
                    // Identity, not timestamps: if the relay is serving the very
                    // event id we last published, it is current — no clock
                    // comparison can be more authoritative than that.
                    //
                    // Comparing created_at against last_published_at is what a
                    // previous version did, and it produced phantom staleness:
                    // the event is signed, send_event then waits on the relays,
                    // and only afterwards is the DB stamped — so a slow relay
                    // opens a gap of seconds between the two. Any fixed
                    // tolerance is a guess about relay latency.
                    let current = match (event_id, at) {
                        (Some(known), _) => event.id.to_string() == *known,
                        // Rows published before last_published_event_id existed
                        // have no id to match on. Fall back to timestamps, with
                        // a tolerance generous enough to survive a slow publish.
                        (None, Some(t)) => {
                            (event.created_at.as_u64() as i64) >= t - 300
                        }
                        (None, None) => false,
                    };
                    if current {
                        row.ok += 1;
                        current_anywhere.insert(*id);
                    } else {
                        row.stale += 1;
                    }
                }
                Some((state, _, _)) if state == "stale" => {
                    // Edited since publishing, so by definition NO relay can
                    // hold the current version — we never sent it. (The stored
                    // event id still matches what is live, which is exactly why
                    // this cannot be decided by id-matching alone.) Always needs
                    // a re-publish; never a purge — the live event is real and
                    // intentional, just out of date.
                    row.stale += 1;
                }
                Some(_) => {
                    // never / retracted locally, yet still being served: the
                    // relay is publishing something we did not ask it to.
                    row.ghosts.push(*id);
                    purgeable.insert(*id);
                }
            }
        }

        // Per-relay gaps, reported honestly in this relay's row — a relay that
        // holds only a slice of the library shows it here. This does NOT feed
        // the re-publish set (see live_anywhere).
        for (id, (state, _, _)) in db_state.iter() {
            if (state == "published" || state == "stale") && !latest.contains_key(id) {
                row.missing.push(*id);
            }
        }

        row.ghosts.sort_unstable();
        row.orphans.sort_unstable();
        row.missing.sort_unstable();
        rows.push(row);
    }

    let mut purgeable: Vec<i64> = purgeable.into_iter().collect();
    purgeable.sort_unstable();

    // The re-publish set: releases we call published or stale for which NO relay
    // holds the current event — either nothing serves them at all, or every copy
    // out there is out of date. Those, and only those, are actually broken.
    //
    // Deliberately NOT "missing from some relay" or "stale on some relay": with
    // an under-populated relay in the list (primal holds 34 of 1,731) either of
    // those would offer to re-publish almost the whole library, which is a
    // redundancy choice, not a repair. Readers union their relays and take the
    // newest event, so one lagging relay changes nothing they see.
    let mut missing: Vec<i64> = db_state
        .iter()
        .filter(|(id, (state, _, _))| {
            (state == "published" || state == "stale") && !current_anywhere.contains(id)
        })
        .map(|(id, _)| *id)
        .collect();
    missing.sort_unstable();

    Ok(RelayAudit {
        rows,
        purgeable,
        missing,
        db_total,
        db_published,
    })
}

/// Retract stray events (ghosts + orphans) from the relays.
///
/// Re-fetches the live events itself rather than trusting ids passed in from an
/// older audit, because the deletion must name the event id it is killing and
/// that id can only come from the relay. Every id is re-checked against the DB
/// first: anything that is legitimately published is skipped, so a stale UI can
/// never talk this into deleting live releases.
#[tauri::command]
async fn purge_relay_events(
    app: tauri::AppHandle,
    ids: Vec<i64>,
    relays: Vec<String>,
) -> Result<PurgeSummary, String> {
    if relays.is_empty() {
        return Err("no relays configured".into());
    }
    if ids.is_empty() {
        return Err("nothing to purge".into());
    }
    let nsec = load_nsec()?.ok_or_else(|| "no Nostr identity stored".to_string())?;
    let keys = keys_from_nsec(&nsec)?;

    let wanted: HashSet<i64> = ids.iter().copied().collect();

    // Collect every event id each coordinate is currently served under, across
    // all relays. A coordinate can carry different event ids on different
    // relays (a re-publish one relay took and another missed), and NIP-09
    // deletion by `e` names one specific event — so tag them all.
    let mut event_ids: HashMap<i64, HashSet<String>> = HashMap::new();
    for relay in &relays {
        let events =
            fetch_all_from_relay(relay, &keys, vec![Kind::Custom(KIND_RELEASE)]).await;
        let Ok(events) = events else { continue };
        for event in events {
            let Some(id) = event.tags.identifier().and_then(release_id_from_d) else {
                continue;
            };
            if wanted.contains(&id) {
                event_ids
                    .entry(id)
                    .or_default()
                    .insert(event.id.to_string());
            }
        }
    }

    // Belt and braces: never retract something the DB still calls live. 'stale'
    // counts as live — it means published-then-edited, so the event on the
    // relay is intentional and merely out of date; retracting it would silently
    // pull a release the user still wants public.
    let published: HashSet<i64> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id FROM releases
                  WHERE publish_state IN ('published','stale')",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        let mut set = HashSet::new();
        for row in rows {
            set.insert(row.map_err(|e| e.to_string())?);
        }
        set
    };

    let total = ids.len();
    let _ = app.emit("purge:started", total);
    let client = build_client(keys.clone(), &relays).await;

    let mut summary = PurgeSummary {
        total,
        purged: 0,
        failed: 0,
        skipped: 0,
        errors: Vec::new(),
    };

    for (i, id) in ids.iter().enumerate() {
        let _ = app.emit(
            "purge:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: format!("disco-vault:{id}"),
            },
        );

        if published.contains(id) {
            summary.skipped += 1;
            continue;
        }

        let known: Vec<String> = event_ids
            .get(id)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();

        let event = match release_delete_event(&keys, *id, &known) {
            Ok(e) => e,
            Err(err) => {
                summary.failed += 1;
                summary.errors.push(RelayError {
                    relay: format!("disco-vault:{id}"),
                    error: err,
                });
                continue;
            }
        };

        match client.send_event(&event).await {
            Ok(output) => {
                let (accepted_by, rejected) = split_send_output(&output);
                if accepted_by.is_empty() {
                    summary.failed += 1;
                    summary.errors.extend(rejected);
                } else {
                    summary.purged += 1;
                    // Ghosts with a local row: their state is already never or
                    // retracted (that is what made them ghosts), so there is
                    // nothing to update. Orphans have no row at all. Just make
                    // sure no stale publish marker survives.
                    let conn = open(&app)?;
                    let _ = conn.execute(
                        "UPDATE releases
                         SET last_published_at = NULL, last_published_naddr = NULL,
                             last_published_event_id = NULL,
                             publish_state = CASE
                                 WHEN publish_state IN ('published','stale')
                                 THEN 'retracted' ELSE publish_state END
                         WHERE id = ?1",
                        params![id],
                    );
                }
            }
            Err(err) => {
                summary.failed += 1;
                summary.errors.push(RelayError {
                    relay: format!("disco-vault:{id}"),
                    error: err.to_string(),
                });
            }
        }

        // Same courtesy pacing as the bulk publish — a few hundred deletions
        // in a tight loop trips relay rate limits and gets us dropped.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let _ = client.shutdown().await;
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Local library import (digital releases)
// ---------------------------------------------------------------------------

const AUDIO_EXTS: &[&str] = &[
    "flac", "mp3", "m4a", "alac", "aac", "ogg", "opus", "wav", "wave", "aiff",
    "aif", "ape", "wv", "dsf", "dff", "mka",
];

// Recognised video (audio-visual) container extensions. Extension-based by
// design (see schema/video-incubation-2026-06.md): simple and cheap. Accepted
// caveat — an audio-only .mp4/.mkv would count as video; stream-level probing
// is deferred to the cross-suite file-awareness layer.
const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "m4v", "avi", "wmv", "flv", "mpg", "mpeg",
    "ogv",
];

fn is_video(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

const COVER_IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| COVER_IMAGE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// A file stem that names artwork other than the front cover: back, tray,
/// inlay, inside, booklet, spine, label, obi or disc, as a standalone token or
/// a prefix/suffix, or "back cover" / "disc art". Such an image never becomes
/// the cover, even when it is the only one.
fn is_alternate_art_name(stem: &str) -> bool {
    let stem_lc = stem.to_lowercase();
    const NEG: &[&str] = &[
        "back", "tray", "inlay", "inside", "booklet", "spine", "label", "obi",
        "disc",
    ];
    for tok in NEG {
        if stem_lc == *tok
            || stem_lc.ends_with(&format!("_{}", tok))
            || stem_lc.ends_with(&format!("-{}", tok))
            || stem_lc.ends_with(&format!(" {}", tok))
            || stem_lc.starts_with(&format!("{}_", tok))
            || stem_lc.starts_with(&format!("{}-", tok))
            || stem_lc.starts_with(&format!("{} ", tok))
        {
            return true;
        }
    }
    if stem_lc.contains("back cover")
        || stem_lc.contains("back_cover")
        || stem_lc.contains("back-cover")
        || stem_lc.contains("disc art")
    {
        return true;
    }

    false
}

// Score a filename stem as a likely album-front cover. Higher = more likely.
// Returns 0 for files that match alternate-art patterns (back cover, tray,
// disc art, etc.) so we never prefer those even if no obvious cover exists.
fn cover_name_score(stem: &str, dir_name: &str) -> u32 {
    let stem_lc = stem.to_lowercase();
    let dir_lc = dir_name.to_lowercase();
    if is_alternate_art_name(stem) {
        return 0;
    }
    // Strict known names.
    match stem_lc.as_str() {
        "cover" | "folder" | "front" => return 100,
        "albumart" | "albumartlarge" | "albumartsmall" => return 95,
        "art" | "artwork" => return 90,
        _ => {}
    }

    if stem_lc.starts_with("cover") {
        return 85;
    }
    if stem_lc.starts_with("front") {
        return 80;
    }
    if stem_lc.starts_with("folder") {
        return 75;
    }
    if stem_lc.starts_with("albumart") {
        return 72;
    }
    if !dir_lc.is_empty() && stem_lc == dir_lc {
        return 70;
    }
    if !dir_lc.is_empty() && stem_lc.contains(&dir_lc) {
        return 60;
    }
    if stem_lc.contains("cover") {
        return 50;
    }
    if stem_lc.contains("front") {
        return 45;
    }
    0
}

fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Disc-aware folder helpers (multi-disc release collapse)
// ---------------------------------------------------------------------------
// A multi-disc release is laid out as sibling disc subfolders (…/Album/CD1,
// …/Album/CD2). ndisc treats such a parent as ONE release whose audio is the
// union of the disc subfolders. `is_disc_dir_name` is kept deliberately in step
// with the suite reference (nsmpl src-tauri/src/lib.rs, and the nplay/ntree
// vendored copies).

fn is_disc_dir_name(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    for prefix in ["cd", "disc", "disk"] {
        if let Some(rest) = n.strip_prefix(prefix) {
            let rest = rest.trim_start_matches([' ', '-', '_', '.']);
            if matches!(rest.chars().next(), Some(c) if c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// The disc number encoded in a disc-folder name ("CD2" → 2), for per-disc
/// DISCNUMBER tagging. None when the name isn't a disc folder.
fn disc_no_from_dir_name(name: &str) -> Option<i64> {
    let n = name.trim().to_ascii_lowercase();
    for prefix in ["cd", "disc", "disk"] {
        if let Some(rest) = n.strip_prefix(prefix) {
            let digits: String = rest
                .trim_start_matches([' ', '-', '_', '.'])
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            return digits.parse::<i64>().ok().filter(|&n| n > 0);
        }
    }
    None
}

/// Immediate subdirectories of `dir` that are disc-named, sorted.
fn disc_subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.path()))
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(is_disc_dir_name)
                    .unwrap_or(false)
        })
        .collect();
    v.sort();
    v
}

/// The release directory for an import bucket. When `dir` is a disc subfolder
/// AND every immediate subdirectory of its parent is disc-named, the release is
/// the PARENT (so the discs collapse into one release). Otherwise `dir` itself.
/// The "all siblings are discs" guard avoids collapsing a stray `CDx` sitting
/// among normal album folders.
fn release_dir(dir: &Path) -> PathBuf {
    let is_disc = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(is_disc_dir_name)
        .unwrap_or(false);
    if is_disc {
        if let Some(parent) = dir.parent() {
            let subdirs: Vec<PathBuf> = std::fs::read_dir(parent)
                .ok()
                .into_iter()
                .flat_map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            if !subdirs.is_empty()
                && subdirs.iter().all(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(is_disc_dir_name)
                        .unwrap_or(false)
                })
            {
                return parent.to_path_buf();
            }
        }
    }
    dir.to_path_buf()
}

/// Audio files of a release folder, spanning disc subfolders: audio directly in
/// `dir` PLUS audio in each immediate disc subfolder (one level), sorted. For a
/// flat release (no disc subfolders) this is exactly the folder's own audio, so
/// single-folder releases are unaffected.
fn gather_release_audio(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.path()))
        .filter(|p| p.is_file() && is_audio(p))
        .collect();
    for sub in disc_subdirs(dir) {
        if let Ok(entries) = std::fs::read_dir(&sub) {
            for e in entries.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_file() && is_audio(&p) {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    files
}

/// Like `find_cover`, but for a collapsed multi-disc release: try the release
/// (parent) folder first, then each disc subfolder — a multi-disc rip often
/// keeps its front art inside the disc folders.
fn find_cover_deep(dir: &Path) -> Option<String> {
    if let Some(c) = find_cover(dir) {
        return Some(c);
    }
    disc_subdirs(dir).iter().find_map(|sub| find_cover(sub))
}

fn find_cover(dir: &Path) -> Option<String> {
    let dir_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let entries = std::fs::read_dir(dir).ok()?;
    let images: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_image_ext(p))
        .collect();
    if images.is_empty() {
        return None;
    }

    let mut scored: Vec<(u32, &PathBuf)> = images
        .iter()
        .map(|p| {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            (cover_name_score(stem, dir_name), p)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));

    let (best_score, best_path) = scored[0].clone();
    if best_score > 0 {
        return Some(best_path.to_string_lossy().into_owned());
    }

    // No name match anywhere; if only one image lives in the directory it's
    // almost certainly the cover. With multiple unidentified images we bail
    // rather than guess.
    if images.len() == 1 {
        return Some(images[0].to_string_lossy().into_owned());
    }
    None
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RescanSummary {
    pub scanned: usize,
    pub matched: usize,
    pub no_match: usize,
    pub no_dir: usize,
    pub errors: Vec<String>,
}

#[tauri::command]
async fn rescan_local_covers(app: tauri::AppHandle) -> Result<RescanSummary, String> {
    tauri::async_runtime::spawn_blocking(move || rescan_local_covers_blocking(app))
        .await
        .map_err(|e| e.to_string())?
}

// Off the main thread — see `scan_library_changes`.
fn rescan_local_covers_blocking(app: tauri::AppHandle) -> Result<RescanSummary, String> {
    let mut conn = open(&app)?;

    let candidates: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, file_path
                 FROM releases
                 WHERE (cover_art_url IS NULL OR cover_art_url = '')
                   AND (cover_art_path IS NULL OR cover_art_path = '')
                   AND file_path IS NOT NULL AND file_path <> ''
                 ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let total = candidates.len();
    let mut summary = RescanSummary {
        scanned: total,
        matched: 0,
        no_match: 0,
        no_dir: 0,
        errors: Vec::new(),
    };
    let _ = app.emit("rescan:started", total);

    let tx = conn.transaction().map_err(|e| e.to_string())?;

    for (i, (release_id, file_path)) in candidates.iter().enumerate() {
        let path = PathBuf::from(file_path);
        let _ = app.emit(
            "rescan:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: file_path.clone(),
            },
        );

        // Walk the album directory (or its parent for manual file entries).
        let dir = if path.is_dir() {
            path.clone()
        } else if path.is_file() {
            match path.parent() {
                Some(p) => p.to_path_buf(),
                None => {
                    summary.no_dir += 1;
                    continue;
                }
            }
        } else {
            summary.no_dir += 1;
            continue;
        };

        match find_cover(&dir) {
            Some(cover_path) => {
                match tx.execute(
                    "UPDATE releases
                     SET cover_art_path = ?1, updated_at = strftime('%s','now')
                     WHERE id = ?2",
                    params![cover_path, release_id],
                ) {
                    Ok(_) => summary.matched += 1,
                    Err(e) => summary
                        .errors
                        .push(format!("release {}: DB update: {}", release_id, e)),
                }
            }
            None => {
                summary.no_match += 1;
            }
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub scanned: usize,
    pub imported: usize,
    /// Already in the catalogue.
    pub skipped: usize,
    /// Held back by a `merged_paths` row (deleted-and-ignored or a resolved
    /// duplicate). Counted apart from `skipped` so a hidden folder is visible.
    pub ignored: usize,
    /// Newly filed into a collection: the one of their library root, or the one
    /// chosen for a Discogs import.
    pub filed: usize,
    pub errors: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub total_dirs: usize,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ImportProgress {
    current: usize,
    total: usize,
    current_dir: String,
}

/// The media found for one release folder. `video` is filled only when there is
/// no audio: a release with audio gets its video count from its folder later.
#[derive(Debug, Default, PartialEq)]
struct FoundMedia {
    audio: Vec<PathBuf>,
    video: Vec<PathBuf>,
}

/// The folder name iTunes gives files with no album tag.
fn is_placeholder_album(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.trim().eq_ignore_ascii_case("unknown album"))
}

/// Every release folder under `root`: each folder that directly holds audio,
/// with multi-disc siblings (…/Album/CD1, …/Album/CD2) collapsed onto their
/// parent, plus each folder that holds only video (a VHS rip, a mix video).
///
/// A video-only folder is NOT a release when it is:
/// - `root` itself (loose files);
/// - named "Unknown Album", where iTunes files single music videos;
/// - inside another release (…/Album/Videos). An artist folder, one directly
///   under `root` or a library root, doesn't count as that release: a loose
///   file there must not hide the artist's video releases.
fn discover_releases(root: &Path, library_roots: &[PathBuf]) -> BTreeMap<PathBuf, FoundMedia> {
    let mut found: BTreeMap<PathBuf, FoundMedia> = BTreeMap::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(not_label_art_dir)
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
    {
        let path = entry.into_path();
        let (audio, video) = (is_audio(&path), is_video(&path));
        if !audio && !video {
            continue;
        }
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            continue;
        };
        let media = found.entry(parent).or_default();
        if audio {
            media.audio.push(path);
        } else {
            media.video.push(path);
        }
    }

    // A flat release maps to itself via release_dir.
    let mut releases: BTreeMap<PathBuf, FoundMedia> = BTreeMap::new();
    for (dir, media) in found {
        let r = releases.entry(release_dir(&dir)).or_default();
        r.audio.extend(media.audio);
        r.video.extend(media.video);
    }

    let is_root = |p: &Path| p == root || library_roots.iter().any(|r| r == p);
    let dirs: HashSet<PathBuf> = releases.keys().cloned().collect();
    releases.retain(|dir, media| {
        if !media.audio.is_empty() {
            media.video.clear();
            return true;
        }
        media.video.sort();
        let inside_release = dir
            .ancestors()
            .skip(1)
            .take_while(|a| !is_root(a))
            .any(|a| dirs.contains(a) && !a.parent().is_some_and(&is_root));
        !is_root(dir) && !is_placeholder_album(dir) && !inside_release
    });
    releases
}

#[tauri::command]
async fn scan_directory(root: String) -> Result<ScanReport, String> {
    tauri::async_runtime::spawn_blocking(move || scan_directory_blocking(root))
        .await
        .map_err(|e| e.to_string())?
}

// Off the main thread — see `scan_library_changes`.
fn scan_directory_blocking(root: String) -> Result<ScanReport, String> {
    let root = PathBuf::from(&root);
    if !root.is_dir() {
        return Err(format!("not a directory: {}", root.display()));
    }
    // The same discovery the import runs, so the preview counts what it would add.
    let found = discover_releases(&root, &[]);
    let mut report = ScanReport {
        total_dirs: found.len(),
        total_files: 0,
        total_bytes: 0,
    };
    for f in found.values().flat_map(|m| m.audio.iter().chain(&m.video)) {
        report.total_files += 1;
        if let Ok(md) = std::fs::metadata(f) {
            report.total_bytes += md.len();
        }
    }
    Ok(report)
}

struct DirInfo {
    artist: Option<String>,
    title: Option<String>,
    year: Option<i32>,
    // Record label, read from the "Grouping" tag first (FLAC GROUPING / ID3
    // TIT1 / MP4 ©grp — surfaced as Grouping in iTunes-style players) and
    // falling back to the canonical "Label" tag (FLAC LABEL or ORGANIZATION /
    // ID3 TPUB / MP4 ©pub).
    label: Option<String>,
    codec: Option<String>,
    bit_depth: Option<u8>,
    sample_rate: Option<u32>,
    bitrate_kbps: Option<u32>,
    // Raw COMMENT tag (FLAC/Vorbis COMMENT, ID3 COMM, MP4 ©cmt). Bandcamp
    // and other digital stores commonly stash the release/store URL here
    // (e.g. "Visit https://artist.bandcamp.com"). Preserved verbatim into
    // `notes`; any http(s) URL inside it is also lifted into `source_url`.
    comment: Option<String>,
    source_url: Option<String>,
    // Expected total tracks, from the TRACKTOTAL / TOTALTRACKS tag (the max
    // declared across the folder's files). Present even when some tracks are
    // missing — the remaining files still declare the full total.
    track_total: Option<i64>,
}

/// Pull the first `http(s)://…` token out of a free-text string, trimming
/// trailing punctuation/brackets. Used to lift a store URL out of a COMMENT
/// tag (e.g. Bandcamp's "Visit https://artist.bandcamp.com") so it can land
/// in `source` — which `backfill_source` requires to be a bare http(s) URL.
fn first_http_url(s: &str) -> Option<String> {
    s.split_whitespace()
        .filter_map(|w| {
            // Locate the scheme inside the token so a leading "(" / "<" etc.
            // (e.g. "(https://example.com)") doesn't defeat the match.
            let start = w.find("https://").or_else(|| w.find("http://"))?;
            let url = w[start..]
                .trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | ']' | '>' | '"' | '\'' | ';'));
            (url.len() > "https://".len()).then(|| url.to_owned())
        })
        .next()
}

fn read_dir_tags(files: &[PathBuf]) -> DirInfo {
    let mut info = DirInfo {
        artist: None,
        title: None,
        year: None,
        label: None,
        codec: None,
        bit_depth: None,
        sample_rate: None,
        bitrate_kbps: None,
        comment: None,
        source_url: None,
        track_total: None,
    };
    // Relaxed parsing tolerates malformed tag fields (e.g. non-4-digit year
    // strings) instead of erroring out — we'd rather get the artist/album
    // from a file with a bogus year than fall back to dir names.
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    for f in files {
        let Ok(probe) = Probe::open(f) else { continue };
        let Ok(tagged) = probe.options(opts).read() else {
            continue;
        };
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if info.artist.is_none() {
                info.artist = tag
                    .get_string(&ItemKey::AlbumArtist)
                    .or_else(|| tag.get_string(&ItemKey::TrackArtist))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
            }
            if info.title.is_none() {
                info.title = tag
                    .get_string(&ItemKey::AlbumTitle)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
            }
            if info.year.is_none() {
                info.year = tag
                    .get_string(&ItemKey::Year)
                    .or_else(|| tag.get_string(&ItemKey::RecordingDate))
                    .or_else(|| tag.get_string(&ItemKey::OriginalReleaseDate))
                    .and_then(|s| s.get(..4).and_then(|p| p.parse::<i32>().ok()));
            }
            if info.label.is_none() {
                info.label = tag
                    .get_string(&ItemKey::ContentGroup)
                    .or_else(|| tag.get_string(&ItemKey::Label))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
            }
            if info.comment.is_none() {
                info.comment = tag
                    .get_string(&ItemKey::Comment)
                    .or_else(|| tag.get_string(&ItemKey::AudioFileUrl))
                    .or_else(|| tag.get_string(&ItemKey::PaymentUrl))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
            }
            if info.source_url.is_none() {
                // Prefer an explicit URL tag; otherwise dig one out of COMMENT.
                info.source_url = tag
                    .get_string(&ItemKey::AudioFileUrl)
                    .or_else(|| tag.get_string(&ItemKey::PaymentUrl))
                    .and_then(first_http_url)
                    .or_else(|| info.comment.as_deref().and_then(first_http_url));
            }
            if info.track_total.is_none() {
                // TRACKTOTAL / TOTALTRACKS — album-wide, so the first file that
                // declares it wins. Parsed to a positive integer.
                info.track_total = tag
                    .get_string(&ItemKey::TrackTotal)
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&n| n > 0);
            }
        }
        let props = tagged.properties();
        if info.codec.is_none() {
            info.codec = f
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_uppercase());
        }
        if info.bit_depth.is_none() {
            info.bit_depth = props.bit_depth();
        }
        if info.sample_rate.is_none() {
            info.sample_rate = props.sample_rate();
        }
        if info.bitrate_kbps.is_none() {
            info.bitrate_kbps = props.audio_bitrate();
        }
        if info.artist.is_some()
            && info.title.is_some()
            && info.year.is_some()
            && info.label.is_some()
            && info.codec.is_some()
            && info.track_total.is_some()
        {
            break;
        }
    }
    info
}

fn build_format_string(info: &DirInfo) -> String {
    let codec = info.codec.clone().unwrap_or_else(|| "digital".into());
    if let (Some(bd), Some(sr)) = (info.bit_depth, info.sample_rate) {
        if bd > 0 && sr > 0 {
            let khz = sr as f32 / 1000.0;
            let khz_str = if (khz - khz.trunc()).abs() < 0.05 {
                format!("{:.0}", khz)
            } else {
                format!("{:.1}", khz)
            };
            return format!("{} {}/{}", codec, bd, khz_str);
        }
    }
    if let Some(kbps) = info.bitrate_kbps.filter(|&b| b > 0) {
        return format!("{} {}", codec, kbps);
    }
    codec
}

#[tauri::command]
async fn import_directory(app: tauri::AppHandle, root: String) -> Result<ImportSummary, String> {
    tauri::async_runtime::spawn_blocking(move || import_directory_blocking(app, root))
        .await
        .map_err(|e| e.to_string())?
}

fn import_directory_blocking(app: tauri::AppHandle, root: String) -> Result<ImportSummary, String> {
    let root = PathBuf::from(&root);
    if !root.is_dir() {
        return Err(format!("not a directory: {}", root.display()));
    }

    let library_roots: Vec<PathBuf> = discovery_roots(&app)
        .iter()
        .map(|r| PathBuf::from(r.path.trim()))
        .collect();
    let by_dir = discover_releases(&root, &library_roots);

    let total = by_dir.len();
    let mut summary = ImportSummary {
        scanned: total,
        imported: 0,
        skipped: 0,
        ignored: 0,
        filed: 0,
        errors: Vec::new(),
    };
    // Roots that file or categorise what they discover (library-roots design).
    // Read once; resolved per folder by deepest match, so this holds for the
    // "Import folder…" path as well as for a rescan.
    let roots: Vec<LibraryRoot> = discovery_roots(&app)
        .into_iter()
        .filter(|r| r.collection.is_some() || r.category.is_some() || r.acquired.is_some())
        .collect();
    let mut collection_ids: HashMap<String, i64> = HashMap::new();

    let _ = app.emit("import:started", total);

    let mut conn = open(&app)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let known = KnownFolders::load(&tx)?;

    for (i, (dir, FoundMedia { audio: files, video })) in by_dir.into_iter().enumerate() {
        let dir_str = dir.to_string_lossy().into_owned();

        let _ = app.emit(
            "import:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: dir_str.clone(),
            },
        );

        let key = folder_key(&dir);
        if known.used.contains(&key) {
            summary.skipped += 1;
            continue;
        }

        // Deliberately removed as a duplicate — do not resurrect it. The folder
        // may still be on disk (trashing is the user's call, and they may have
        // restored it from Trash), but they have already said it isn't wanted
        // as its own release.
        if known.ignored.contains(&key) {
            summary.ignored += 1;
            continue;
        }

        let mut info = read_dir_tags(&files);
        // Video-only: the container is the format. Tags aren't read from video,
        // so artist and title come from the folder names.
        if files.is_empty() {
            info.codec = video
                .first()
                .and_then(|f| f.extension())
                .and_then(|e| e.to_str())
                .map(str::to_uppercase);
        }
        // No audio, no track total (see `resolve_track_total`).
        let track_total = (!files.is_empty())
            .then(|| info.track_total.unwrap_or(files.len() as i64).min(99));
        // NULL when there is audio: `recount_tracks` counts the folder.
        let video_count = files.is_empty().then(|| (video.len() as i64).min(99));

        let dir_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        let parent_name = dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();

        let artist = info.artist.clone().unwrap_or_else(|| {
            if parent_name.is_empty() {
                "Unknown Artist".into()
            } else {
                parent_name
            }
        });
        let title = info.title.clone().unwrap_or_else(|| {
            if dir_name.is_empty() {
                "Unknown Album".into()
            } else {
                dir_name
            }
        });
        let format = build_format_string(&info);
        let cover = find_cover_deep(&dir);
        // Folder-derived disc count for a collapsed multi-disc release (>1 disc
        // subfolder). Fresh imports carry no Discogs link, so this never clobbers
        // a curated value; flat/single-folder releases leave it NULL.
        let disc_count = disc_subdirs(&dir).len() as i64;
        let disc_total = if disc_count > 1 { Some(disc_count) } else { None };

        match tx.execute(
            "INSERT INTO releases
             (artist, title, year, medium, format, label, notes, source,
              file_path, cover_art_path, release_type, track_count, track_total,
              disc_total, video_count)
             VALUES (?1, ?2, ?3, 'digital', ?4, ?5, ?6, ?7, ?8, ?9, 'music', ?10, ?11, ?12, ?13)",
            params![
                artist,
                title,
                info.year,
                format,
                info.label,
                // notes start empty — a file's COMMENT tag is not the owner's
                // note (see the scan's refresh path). Its store URL, if any,
                // is already in `source_url`.
                None::<String>,
                info.source_url,
                dir_str,
                cover,
                (files.len() as i64).min(99),
                // expected = TRACKTOTAL tag, else the present file count.
                track_total,
                disc_total,
                video_count,
            ],
        ) {
            Ok(_) => {
                summary.imported += 1;
                // A failure here aborts the whole import (the transaction rolls
                // back): a release from a locked root must never land unfiled,
                // because unfiled is publishable.
                if let Some(root) = root_for_path(&roots, &dir_str) {
                    let id = tx.last_insert_rowid();
                    apply_root_to_new_release(&tx, root, id, &mut collection_ids)
                        .map_err(|e| format!("{}: filing into {}: {e}", dir.display(), root.name))?;
                    if root.collection.is_some() {
                        summary.filed += 1;
                    }
                }
            }
            Err(e) => summary.errors.push(format!("{}: {}", dir.display(), e)),
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Embedded cover-art extraction (digital releases with no cover yet)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractSummary {
    pub scanned: usize,
    pub extracted: usize,
    pub no_embedded: usize,
    pub no_audio: usize,
    pub errors: Vec<String>,
}

fn ext_for_image(mime: Option<&lofty::picture::MimeType>, data: &[u8]) -> &'static str {
    use lofty::picture::MimeType;
    match mime {
        Some(MimeType::Jpeg) => "jpg",
        Some(MimeType::Png) => "png",
        Some(MimeType::Gif) => "gif",
        Some(MimeType::Bmp) => "bmp",
        Some(MimeType::Tiff) => "tiff",
        _ => sniff_image_ext(data),
    }
}

fn sniff_image_ext(data: &[u8]) -> &'static str {
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if data.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        "png"
    } else if data.starts_with(b"RIFF") && data.len() >= 12 && &data[8..12] == b"WEBP" {
        "webp"
    } else if data.starts_with(b"GIF8") {
        "gif"
    } else {
        "jpg"
    }
}

fn first_audio_in(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_audio(p))
        .collect();
    paths.sort();
    paths.into_iter().next()
}

fn extract_picture_from(audio_path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    let probe = Probe::open(audio_path).ok()?;
    let tagged = probe.options(opts).read().ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let picture = tag.pictures().first()?;
    let data = picture.data().to_vec();
    if data.is_empty() {
        return None;
    }
    let ext = ext_for_image(picture.mime_type(), &data);
    Some((data, ext))
}

/// File names of the images directly in `dir` (not its subfolders).
fn image_names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.path()))
        .filter(|p| p.is_file() && is_image_ext(p))
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
        .collect()
}

/// What to call artwork extracted from a release's audio: `cover.<ext>` when
/// the folder has no image yet, so a release with only embedded art ends up
/// with a properly named cover; otherwise `cover-extracted.<ext>`, which never
/// takes a name an existing image already has.
fn extracted_cover_name(existing: &[String], ext: &str) -> String {
    if existing.is_empty() {
        format!("cover.{ext}")
    } else {
        format!("cover-extracted.{ext}")
    }
}

/// One rename the artwork-name tidy proposes (or made).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkRename {
    pub release_id: i64,
    pub artist: String,
    pub title: String,
    pub from: String,
    pub to: String,
    /// After an apply: "ok", or the error. None in check-only mode.
    pub status: Option<String>,
}

/// A release folder the tidy left alone, and why.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkSkip {
    pub artist: String,
    pub title: String,
    pub file: String,
    pub reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkTidy {
    /// Release folders looked at.
    pub folders: usize,
    /// Of those, already holding exactly one image named `cover.<ext>`.
    pub already: usize,
    /// Folders with more than one image — for a person to sort out.
    pub several: usize,
    pub renames: Vec<ArtworkRename>,
    pub skipped: Vec<ArtworkSkip>,
    pub renamed: usize,
    /// Where each rename is recorded (from, to), so it can be undone.
    pub log: Option<String>,
}

/// The name a folder's only image should have: `cover.` plus its extension in
/// lower case, `.jpeg` written `.jpg`. None when it already has it.
fn tidy_cover_name(file_name: &str) -> Option<String> {
    let (_, ext) = file_name.rsplit_once('.')?;
    let ext = match ext.to_ascii_lowercase().as_str() {
        "jpeg" => "jpg".to_string(),
        e => e.to_string(),
    };
    let want = format!("cover.{ext}");
    (file_name != want).then_some(want)
}

/// Every image in a release folder, its disc subfolders and any other
/// subfolder, as paths. Hidden entries are ignored.
fn images_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let p = e.path();
            let hidden = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with('.'))
                .unwrap_or(true);
            if hidden {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() && is_image_ext(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Give every release folder that holds exactly one image the name
/// `cover.<ext>`, and point the release at it.
///
/// Only a sole image directly in the release folder is renamed. Left alone,
/// and listed: a sole image in a subfolder, and one named like other artwork
/// (back, tray, disc, label… — `is_alternate_art_name`), which should not become
/// the cover just because it is alone. A folder with several images is only
/// counted; choosing among them is a person's job.
///
/// With `apply = false` it only reports. With `apply = true` it renames, never
/// over an existing file, sets the release's `cover_art_path` to the new name,
/// and appends each rename to `artwork-renames.tsv` in the app's data folder.
/// The cover path is not part of the published event, so nothing goes stale.
#[tauri::command]
async fn tidy_artwork_names(app: tauri::AppHandle, apply: bool) -> Result<ArtworkTidy, String> {
    tauri::async_runtime::spawn_blocking(move || tidy_artwork_names_blocking(app, apply))
        .await
        .map_err(|e| e.to_string())?
}

fn tidy_artwork_names_blocking(app: tauri::AppHandle, apply: bool) -> Result<ArtworkTidy, String> {
    let rows: Vec<(i64, String, String, String)> = {
        let conn = open(&app)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, artist, title, file_path FROM releases
                  WHERE file_path IS NOT NULL AND TRIM(file_path) <> ''
                  ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let mut out = ArtworkTidy {
        folders: 0,
        already: 0,
        several: 0,
        renames: Vec::new(),
        skipped: Vec::new(),
        renamed: 0,
        log: None,
    };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (id, artist, title, file_path) in rows {
        let dir = PathBuf::from(file_path.trim());
        if !dir.is_dir() || !seen.insert(dir.clone()) {
            continue;
        }
        out.folders += 1;
        let images = images_under(&dir);
        if images.len() != 1 {
            if images.len() > 1 {
                out.several += 1;
            }
            continue;
        }
        let img = &images[0];
        let name = img.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let shown = img.strip_prefix(&dir).unwrap_or(img).to_string_lossy().into_owned();
        if img.parent() != Some(dir.as_path()) {
            out.skipped.push(ArtworkSkip {
                artist,
                title,
                file: shown,
                reason: "the only image is in a subfolder".into(),
            });
            continue;
        }
        let stem = img.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if is_alternate_art_name(stem) {
            out.skipped.push(ArtworkSkip {
                artist,
                title,
                file: shown,
                reason: "named like other artwork (back, tray, disc, label…)".into(),
            });
            continue;
        }
        match tidy_cover_name(&name) {
            None => out.already += 1,
            Some(to) => out.renames.push(ArtworkRename {
                release_id: id,
                artist,
                title,
                from: img.to_string_lossy().into_owned(),
                to: dir.join(&to).to_string_lossy().into_owned(),
                status: None,
            }),
        }
    }
    if !apply || out.renames.is_empty() {
        return Ok(out);
    }

    // Debug builds keep their own log, like their own DB and config.
    let log_name = if cfg!(debug_assertions) {
        "artwork-renames-dev.tsv"
    } else {
        "artwork-renames.tsv"
    };
    let log_path = app_data_dir(&app)?.join(log_name);
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("open {}: {e}", log_path.display()))?;
    out.log = Some(log_path.to_string_lossy().into_owned());
    let conn = open(&app)?;
    for r in out.renames.iter_mut() {
        let (from, to) = (Path::new(&r.from), Path::new(&r.to));
        // A case-only rename (Cover.jpg -> cover.jpg) is the same file on a
        // case-insensitive filesystem; anything else already there is not ours.
        let same_file = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
        if to.exists() && !same_file {
            r.status = Some(format!("{} already exists", to.display()));
            continue;
        }
        if let Err(e) = std::fs::rename(from, to) {
            r.status = Some(format!("rename failed: {e}"));
            continue;
        }
        use std::io::Write;
        let _ = writeln!(log, "{}\t{}\t{}", r.from, r.to, chrono_now_secs());
        match conn.execute(
            "UPDATE releases SET cover_art_path = ?1, updated_at = strftime('%s','now') WHERE id = ?2",
            params![r.to, r.release_id],
        ) {
            Ok(_) => {
                r.status = Some("ok".into());
                out.renamed += 1;
            }
            Err(e) => r.status = Some(format!("renamed, but the DB update failed: {e}")),
        }
    }
    Ok(out)
}

fn chrono_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

#[tauri::command]
async fn extract_embedded_covers(app: tauri::AppHandle) -> Result<ExtractSummary, String> {
    tauri::async_runtime::spawn_blocking(move || extract_embedded_covers_blocking(app))
        .await
        .map_err(|e| e.to_string())?
}

// Off the main thread — see `scan_library_changes`.
fn extract_embedded_covers_blocking(app: tauri::AppHandle) -> Result<ExtractSummary, String> {
    let mut conn = open(&app)?;

    // Pull every release that currently lacks a cover URL and a cover path,
    // restricted to digital (physical never has a file_path to extract from).
    let candidates: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, file_path
                 FROM releases
                 WHERE medium = 'digital'
                   AND (cover_art_url IS NULL OR cover_art_url = '')
                   AND (cover_art_path IS NULL OR cover_art_path = '')
                   AND file_path IS NOT NULL AND file_path <> ''
                 ORDER BY artist COLLATE NOCASE, year, title COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let total = candidates.len();
    let mut summary = ExtractSummary {
        scanned: total,
        extracted: 0,
        no_embedded: 0,
        no_audio: 0,
        errors: Vec::new(),
    };
    let _ = app.emit("extract:started", total);

    let tx = conn.transaction().map_err(|e| e.to_string())?;

    for (i, (release_id, file_path)) in candidates.iter().enumerate() {
        let path = PathBuf::from(file_path);
        let _ = app.emit(
            "extract:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: file_path.clone(),
            },
        );

        // file_path is typically a directory (album folder); fall back to
        // treating it as a single file for manual entries.
        let (album_dir, audio_path) = if path.is_dir() {
            let Some(audio) = first_audio_in(&path) else {
                summary.no_audio += 1;
                continue;
            };
            (path.clone(), audio)
        } else if path.is_file() && is_audio(&path) {
            let dir = path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            (dir, path.clone())
        } else {
            summary.no_audio += 1;
            continue;
        };

        let Some((data, ext)) = extract_picture_from(&audio_path) else {
            summary.no_embedded += 1;
            continue;
        };

        let out = album_dir.join(extracted_cover_name(&image_names_in(&album_dir), ext));
        if let Err(e) = std::fs::write(&out, &data) {
            summary
                .errors
                .push(format!("{}: write failed: {}", out.display(), e));
            continue;
        }

        let out_str = out.to_string_lossy().into_owned();
        match tx.execute(
            "UPDATE releases
             SET cover_art_path = ?1, updated_at = strftime('%s','now')
             WHERE id = ?2",
            params![out_str, release_id],
        ) {
            Ok(_) => summary.extracted += 1,
            Err(e) => summary
                .errors
                .push(format!("release {}: DB update: {}", release_id, e)),
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Discogs CSV import (physical + digital releases from a Discogs export)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDiscogsReport {
    pub total_rows: usize,
    pub with_condition: usize,
    pub rows: Vec<DiscogsRow>,
}

/// One row of the export, and what the catalogue has for it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DiscogsRow {
    pub artist: String,
    pub title: String,
    pub format: String,
    pub medium: &'static str,
    pub discogs_id: Option<i64>,
    /// `have`: this exact Discogs release. `similar`: the same artist and title
    /// under another edition, or not linked to Discogs. `new`: neither.
    pub status: &'static str,
    /// The releases for `have` (usually one), or the one most alike for `similar`.
    pub matches: Vec<CatalogueMatch>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueMatch {
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub medium: String,
    pub format: Option<String>,
    pub discogs_id: Option<i64>,
    pub published: bool,
}

fn medium_from_format(format: &str) -> &'static str {
    if format.contains("File") {
        "digital"
    } else {
        "physical"
    }
}

fn nonempty(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_owned())
    }
}

type CsvRow = HashMap<String, String>;

fn cell<'a>(row: &'a CsvRow, name: &str) -> &'a str {
    row.get(name).map(String::as_str).unwrap_or("").trim()
}

/// The rows of a Discogs collection export. Another CSV is refused here, rather
/// than read as a collection of nothing.
fn read_discogs_csv(path: &str) -> Result<Vec<CsvRow>, String> {
    let mut reader = csv::Reader::from_path(path).map_err(|e| e.to_string())?;
    let headers = reader.headers().map_err(|e| e.to_string())?;
    for need in ["Artist", "Title", "release_id"] {
        if !headers.iter().any(|h| h == need) {
            return Err(format!("not a Discogs collection export: it has no \"{need}\" column"));
        }
    }
    reader.deserialize().collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// An album's key for comparing, from Discogs' way of writing an artist:
/// "Freeform (2)" is the second artist of that name, a "*" marks a name
/// variation, and "Various" is "Various Artists".
fn discogs_match_key(artist: &str, title: &str) -> String {
    let mut a = artist.trim().trim_end_matches('*').trim_end();
    if let Some((name, n)) = a.strip_suffix(')').and_then(|x| x.rsplit_once(" (")) {
        if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            a = name;
        }
    }
    let a = if a.eq_ignore_ascii_case("various") { "Various Artists" } else { a };
    apple_import::match_key(a, title)
}

/// The same record by catalogue number and title, whoever it is under: Discogs
/// has "Tryphème, Akilam Feat. …" where a tag has "Akilam & Tryphème".
fn discogs_catalog_key(catalog: &str, title: &str) -> Option<String> {
    let cat: String = catalog.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let title = apple_import::match_key("", title);
    (cat.chars().any(|c| c.is_ascii_digit()) && title != "|").then(|| format!("{cat}{title}"))
}

/// What the catalogue has for each row. Shared by the preview and the import,
/// so the one does what the other showed.
fn plan_discogs(conn: &Connection, rows: &[CsvRow]) -> Result<Vec<DiscogsRow>, String> {
    let mut stmt = conn
        .prepare("SELECT id, artist, title, COALESCE(medium, ''), format, discogs_id, publish_state,
                    COALESCE(catalog_number, '')
               FROM releases ORDER BY id")
        .map_err(|e| e.to_string())?;
    let all = stmt
        .query_map([], |r| {
            let m = CatalogueMatch {
                id: r.get(0)?,
                artist: r.get(1)?,
                title: r.get(2)?,
                medium: r.get(3)?,
                format: r.get(4)?,
                discogs_id: r.get(5)?,
                published: r.get::<_, Option<String>>(6)?.is_some(),
            };
            Ok((m, r.get::<_, String>(7)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let mut by_discogs: HashMap<i64, Vec<&CatalogueMatch>> = HashMap::new();
    let mut by_name: HashMap<String, Vec<&CatalogueMatch>> = HashMap::new();
    let mut by_catalog: HashMap<String, Vec<&CatalogueMatch>> = HashMap::new();
    for (m, catalog) in &all {
        if let Some(d) = m.discogs_id {
            by_discogs.entry(d).or_default().push(m);
        }
        if let Some(k) = discogs_catalog_key(catalog, &m.title) {
            by_catalog.entry(k).or_default().push(m);
        }
        by_name.entry(discogs_match_key(&m.artist, &m.title)).or_default().push(m);
    }
    let id_of = |row: &CsvRow| cell(row, "release_id").parse::<i64>().ok();
    Ok(rows
        .iter()
        .map(|row| {
            let (artist, title, format) = (cell(row, "Artist"), cell(row, "Title"), cell(row, "Format"));
            let medium = medium_from_format(format);
            let discogs_id = id_of(row);
            let have = discogs_id.and_then(|d| by_discogs.get(&d));
            let (status, matches) = if let Some(ms) = have {
                ("have", ms.iter().map(|m| (*m).clone()).collect())
            } else {
                // The same medium first, then one not yet linked to Discogs. One
                // that is in the export itself counts too: a record and its
                // files are two rows there, and usually one release here.
                let by_cat = discogs_catalog_key(cell(row, "Catalog#"), title).and_then(|k| by_catalog.get(&k));
                let best = by_name
                    .get(&discogs_match_key(artist, title))
                    .into_iter()
                    .chain(by_cat)
                    .flatten()
                    .min_by_key(|m| (m.medium != medium, m.discogs_id.is_some(), m.id));
                match best {
                    Some(m) => ("similar", vec![(*m).clone()]),
                    None => ("new", Vec::new()),
                }
            };
            DiscogsRow {
                artist: artist.into(),
                title: title.into(),
                format: format.into(),
                medium,
                discogs_id,
                status,
                matches,
            }
        })
        .collect())
}

#[tauri::command]
fn scan_discogs_csv(app: tauri::AppHandle, path: String) -> Result<ScanDiscogsReport, String> {
    let rows = read_discogs_csv(&path)?;
    Ok(ScanDiscogsReport {
        total_rows: rows.len(),
        with_condition: rows.iter().filter(|r| !cell(r, "Collection Media Condition").is_empty()).count(),
        rows: plan_discogs(&open(&app)?, &rows)?,
    })
}

/// The release notes for one row of a Discogs collection CSV: its sleeve
/// condition, which has no column of its own.
///
/// Never "Collection Notes". Release notes are published, and people keep
/// private details there, such as what they paid or an order number.
fn discogs_csv_notes(row: &HashMap<String, String>) -> Option<String> {
    nonempty(row.get("Collection Sleeve Condition").map(String::as_str).unwrap_or(""))
        .map(|s| format!("Sleeve: {s}"))
}

#[cfg(test)]
mod discogs_csv_notes_tests {
    use super::*;

    fn notes(cells: &[(&str, &str)]) -> Option<String> {
        let row = cells.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        discogs_csv_notes(&row)
    }

    #[test]
    fn collection_notes_never_reach_the_published_notes() {
        let private = ("Collection Notes", "Paid 12.50 GBP, order 4471");
        assert_eq!(notes(&[private]), None);
        assert_eq!(notes(&[private, ("Collection Sleeve Condition", "  ")]), None);
        assert_eq!(
            notes(&[private, ("Collection Sleeve Condition", "Near Mint (NM or M-)")]).as_deref(),
            Some("Sleeve: Near Mint (NM or M-)"),
        );
    }
}

/// How to run the import. The default takes in every release that isn't there by
/// its Discogs ID, and files nothing.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DiscogsImport {
    /// "physical" | "digital" to take only that medium; None takes both.
    pub medium: Option<String>,
    /// File every release of the export into this collection, those already in
    /// the catalogue too. Made if there is none of that name.
    pub collection: Option<String>,
    /// Whether a collection made here is locked against publishing.
    pub lock_new: Option<bool>,
    /// For a `similar` or `new` row, by Discogs ID: "skip" leaves it out, "have"
    /// files the release that is there (`similar` only), anything else adds it.
    pub choices: HashMap<i64, String>,
}

#[tauri::command]
fn import_discogs_csv(
    app: tauri::AppHandle,
    path: String,
    options: Option<DiscogsImport>,
) -> Result<ImportSummary, String> {
    let rows = read_discogs_csv(&path)?;
    let _ = app.emit("import:started", rows.len());
    let mut conn = open(&app)?;
    let summary = import_discogs_rows(&mut conn, &rows, &options.unwrap_or_default(), |p| {
        let _ = app.emit("import:progress", p);
    })?;
    if summary.filed > 0 {
        refresh_suite_manifests(&app);
    }
    Ok(summary)
}

/// File what an import added or recognised into the collection called `name`,
/// and say how many were not in it before. No name, or nothing to file, makes no
/// collection; the lock of one that exists is left alone.
fn file_imported(
    conn: &Connection,
    name: Option<&str>,
    lock_new: Option<bool>,
    release_ids: &[i64],
) -> Result<usize, String> {
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty() && !release_ids.is_empty()) else {
        return Ok(0);
    };
    let id = match open_collection_named(conn, name)? {
        Some(id) => id,
        None => {
            let id = collection_create(conn, name, None)?.id;
            if lock_new == Some(false) {
                collection_update(conn, id, &CollectionPatch { locked: Some(false), ..Default::default() })?;
            }
            id
        }
    };
    let mut filed = 0;
    for rid in release_ids {
        filed += conn
            .execute(
                "INSERT OR IGNORE INTO release_collections (release_id, collection_id) VALUES (?1, ?2)",
                params![rid, id],
            )
            .map_err(|e| e.to_string())?;
    }
    Ok(filed)
}

fn import_discogs_rows(
    conn: &mut Connection,
    rows: &[CsvRow],
    options: &DiscogsImport,
    progress: impl Fn(ImportProgress),
) -> Result<ImportSummary, String> {
    let total = rows.len();
    let mut summary = ImportSummary {
        scanned: total,
        imported: 0,
        skipped: 0,
        ignored: 0,
        filed: 0,
        errors: Vec::new(),
    };
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let plan = plan_discogs(&tx, rows)?;
    let mut to_file: Vec<i64> = Vec::new();
    // A release owned twice has two rows with one ID.
    let mut added: HashMap<i64, i64> = HashMap::new();

    for (i, (row, p)) in rows.iter().zip(&plan).enumerate() {
        // Discogs guarantees artist+title, but defend against bad rows.
        if p.artist.is_empty() || p.title.is_empty() {
            summary.errors.push(format!("row {}: missing artist or title", i + 1));
            continue;
        }
        progress(ImportProgress {
            current: i + 1,
            total,
            current_dir: format!("{} — {}", p.artist, p.title),
        });
        if options.medium.as_deref().is_some_and(|want| want != p.medium) {
            summary.skipped += 1;
            continue;
        }
        let choice = p.discogs_id.and_then(|d| options.choices.get(&d)).map(String::as_str);
        let here: Vec<i64> = match (p.status, choice) {
            ("similar" | "new", Some("skip")) => {
                summary.skipped += 1;
                continue;
            }
            ("have", _) | ("similar", Some("have")) => p.matches.iter().map(|m| m.id).collect(),
            _ => p.discogs_id.and_then(|d| added.get(&d)).copied().into_iter().collect(),
        };
        if !here.is_empty() {
            summary.skipped += 1;
            to_file.extend(here);
            continue;
        }

        let year = cell(row, "Released").parse::<i32>().ok().filter(|&y| y > 0);
        match tx.execute(
            "INSERT INTO releases
             (artist, title, year, medium, format, label, catalog_number,
              country, condition, notes, source, discogs_id, release_type,
              category)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                     'music', ?13)",
            params![
                p.artist,
                p.title,
                year,
                p.medium,
                nonempty(&p.format),
                nonempty(cell(row, "Label")),
                nonempty(cell(row, "Catalog#")),
                nonempty(cell(row, "Country")),
                nonempty(cell(row, "Collection Media Condition")),
                discogs_csv_notes(row),
                p.discogs_id.map(|id| format!("https://www.discogs.com/release/{id}")),
                p.discogs_id,
                category_from_discogs_format(&p.format),
            ],
        ) {
            Ok(_) => {
                let id = tx.last_insert_rowid();
                summary.imported += 1;
                to_file.push(id);
                if let Some(d) = p.discogs_id {
                    added.insert(d, id);
                }
            }
            Err(e) => summary.errors.push(format!("row {}: {}", i + 1, e)),
        }
    }

    summary.filed = file_imported(&tx, options.collection.as_deref(), options.lock_new, &to_file)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Apple Music library XML import. The export is a plist of purchased tracks;
// apple_import groups them into albums. Each album not already in the
// catalogue (by normalised artist + title) becomes a digital release with
// source "Apple Music" or "Apple Music (partial)". Matches are skipped and
// left untouched, so a second run changes nothing.
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanAppleReport {
    pub tracks: usize,
    /// Music videos and tracks without an album name.
    pub skipped_tracks: usize,
    /// Albums whose tracks agree on one folder — the ones that can carry a
    /// `file_path` (2026-11-28).
    pub with_path: usize,
    /// Of those, the folders that are on disk right now. Lower when the
    /// library sits on a drive that is not mounted; the path is imported
    /// either way, since absence is not evidence the file has gone.
    pub path_on_disk: usize,
    /// One per album, in the export's order.
    pub rows: Vec<AppleRow>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppleRow {
    /// Names the album in `AppleImport::choices`.
    pub key: String,
    pub artist: String,
    pub title: String,
    pub format: String,
    pub held: i64,
    pub track_total: Option<i64>,
    pub full: bool,
    /// `have`: the release with its folder, or its artist and title. `similar`:
    /// one that differs in brackets or an "EP", or is a record. `new`: neither.
    /// Left out whatever is chosen: `folder`, another album of the export has
    /// its folder; `repeat`, it has no folder and repeats another album;
    /// `removed`, its folder was taken out of the catalogue.
    pub status: &'static str,
    /// The release for `have` and `similar`.
    pub matches: Vec<CatalogueMatch>,
}

/// How to run the import. The default takes in every album that isn't there,
/// and files nothing.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppleImport {
    /// Only albums with every track bought.
    pub full_only: bool,
    /// File what is added, and what is already here, into this collection.
    pub collection: Option<String>,
    /// Whether a collection made here is locked. None: locked.
    pub lock_new: Option<bool>,
    /// For a `similar` or `new` album, by its key: "skip" leaves it out, "new"
    /// adds it, "have" files the release that is there (`similar` only). One
    /// left out is filed if `similar`, and added if `new`.
    pub choices: HashMap<String, String>,
}

/// What the catalogue has for each album. Shared by the preview and the import,
/// so the one does what the other showed.
fn plan_apple(conn: &Connection, albums: &[apple_import::AppleAlbum]) -> Result<Vec<AppleRow>, String> {
    let mut stmt = conn
        .prepare("SELECT id, artist, title, COALESCE(medium, ''), format, discogs_id, publish_state,
                    COALESCE(file_path, '')
               FROM releases ORDER BY id")
        .map_err(|e| e.to_string())?;
    let all = stmt
        .query_map([], |r| {
            let m = CatalogueMatch {
                id: r.get(0)?,
                artist: r.get(1)?,
                title: r.get(2)?,
                medium: r.get(3)?,
                format: r.get(4)?,
                discogs_id: r.get(5)?,
                published: r.get::<_, Option<String>>(6)?.is_some(),
            };
            Ok((m, r.get::<_, String>(7)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let words = |s: &str| s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let spelled = |artist: &str, title: &str| (words(artist), words(title));
    let mut by_path: HashMap<PathBuf, &CatalogueMatch> = HashMap::new();
    let mut by_key: HashMap<String, Vec<&CatalogueMatch>> = HashMap::new();
    let mut by_id: HashMap<i64, &CatalogueMatch> = HashMap::new();
    for (m, path) in &all {
        if !path.trim().is_empty() {
            by_path.entry(folder_key(Path::new(path))).or_insert(m);
        }
        by_key.entry(apple_import::match_key(&m.artist, &m.title)).or_default().push(m);
        by_id.insert(m.id, m);
    }
    // A folder deliberately removed as a duplicate does not come back through
    // the XML: the user has already said it isn't wanted as its own release.
    // The release it was merged into is the album, if there is one.
    let mut stmt = conn.prepare("SELECT path, survivor_id FROM merged_paths").map_err(|e| e.to_string())?;
    let merged: HashMap<PathBuf, Option<i64>> = stmt
        .query_map([], |r| Ok((folder_key(Path::new(&r.get::<_, String>(0)?)), r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|e| e.to_string())?;

    // Within the export the FOLDER is the identity, not the key (2026-11-29).
    // `match_key` ignores bracketed qualifiers and a trailing EP/Single, which
    // is right for finding one album under two spellings but wrong for two
    // albums: it collapsed "Halloween" into "Halloween (Part Two)" and three EPs
    // into the albums they share a name with — 15 real releases on the Mac's
    // 1,325-album export. So the key turns away only an album with NO folder.
    //
    // Complete albums claim first, so "full albums only" never loses one to a
    // partial album it leaves out.
    let mut folders: HashSet<PathBuf> = HashSet::new();
    let mut keys: HashSet<String> = HashSet::new();
    let mut plan: Vec<Option<(&'static str, Option<&CatalogueMatch>)>> = vec![None; albums.len()];
    for full in [true, false] {
        for (i, a) in albums.iter().enumerate().filter(|(_, a)| a.full == full) {
            let key = apple_import::match_key(&a.artist, &a.title);
            plan[i] = Some((|| {
                if let Some(dir) = a.dir.as_deref().map(|d| folder_key(Path::new(d))) {
                    if let Some(survivor) = merged.get(&dir) {
                        let m = survivor.and_then(|id| by_id.get(&id)).copied();
                        return (if m.is_some() { "have" } else { "removed" }, m);
                    }
                    if let Some(m) = by_path.get(&dir) {
                        return ("have", Some(*m));
                    }
                    if !folders.insert(dir) {
                        return ("folder", None);
                    }
                }
                // The catalogue wins whatever folder the album has: a release's
                // file_path is wherever its own files are. A download first.
                let name = spelled(&a.artist, &a.title);
                let exact = |m: &CatalogueMatch| m.medium != "physical" && spelled(&m.artist, &m.title) == name;
                if let Some(m) = by_key
                    .get(&key)
                    .and_then(|ms| ms.iter().min_by_key(|m| (!exact(m), m.medium == "physical", m.id)))
                {
                    return (if exact(m) { "have" } else { "similar" }, Some(*m));
                }
                if !keys.insert(key.clone()) && a.dir.is_none() {
                    return ("repeat", None);
                }
                ("new", None)
            })());
        }
    }
    Ok(albums
        .iter()
        .zip(plan)
        .map(|(a, p)| {
            let (status, m) = p.unwrap_or(("new", None));
            AppleRow {
                key: format!("{}|{}|{}", a.artist, a.title, a.dir.as_deref().unwrap_or("")),
                artist: a.artist.clone(),
                title: a.title.clone(),
                format: a.format.clone(),
                held: a.held,
                track_total: a.track_total,
                full: a.full,
                status,
                matches: m.cloned().into_iter().collect(),
            }
        })
        .collect())
}

#[tauri::command]
fn scan_apple_xml(app: tauri::AppHandle, path: String) -> Result<ScanAppleReport, String> {
    let lib = apple_import::read_library(std::path::Path::new(&path))?;
    let dirs: Vec<&str> = lib.albums.iter().filter_map(|a| a.dir.as_deref()).collect();
    Ok(ScanAppleReport {
        tracks: lib.tracks,
        skipped_tracks: lib.skipped_tracks,
        with_path: dirs.len(),
        path_on_disk: dirs.iter().filter(|d| std::path::Path::new(d).is_dir()).count(),
        rows: plan_apple(&open(&app)?, &lib.albums)?,
    })
}

#[tauri::command]
fn import_apple_xml(
    app: tauri::AppHandle,
    path: String,
    options: Option<AppleImport>,
) -> Result<ImportSummary, String> {
    let lib = apple_import::read_library(std::path::Path::new(&path))?;
    let _ = app.emit("import:started", lib.albums.len());
    let mut conn = open(&app)?;
    let summary = import_apple_albums(&mut conn, &lib.albums, &options.unwrap_or_default(), |p| {
        let _ = app.emit("import:progress", p);
    })?;
    if summary.filed > 0 {
        refresh_suite_manifests(&app);
    }
    Ok(summary)
}

/// The insert half of the Apple import, apart from Tauri so it can be tested
/// against a real catalogue copy.
fn import_apple_albums(
    conn: &mut Connection,
    albums: &[apple_import::AppleAlbum],
    options: &AppleImport,
    progress: impl Fn(ImportProgress),
) -> Result<ImportSummary, String> {
    let total = albums.len();
    let mut summary = ImportSummary {
        scanned: total,
        imported: 0,
        skipped: 0,
        ignored: 0,
        filed: 0,
        errors: Vec::new(),
    };
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let plan = plan_apple(&tx, albums)?;
    let mut to_file: Vec<i64> = Vec::new();
    for (i, (a, p)) in albums.iter().zip(&plan).enumerate() {
        progress(ImportProgress {
            current: i + 1,
            total,
            current_dir: format!("{} — {}", a.artist, a.title),
        });
        if options.full_only && !a.full {
            summary.skipped += 1;
            continue;
        }
        match (p.status, options.choices.get(&p.key).map(String::as_str)) {
            ("removed", _) => {
                summary.ignored += 1;
                continue;
            }
            ("similar", Some("new")) => {}
            ("similar" | "new", Some("skip")) | ("folder" | "repeat", _) => {
                summary.skipped += 1;
                continue;
            }
            ("have" | "similar", _) => {
                summary.skipped += 1;
                to_file.extend(p.matches.iter().map(|m| m.id));
                continue;
            }
            _ => {}
        }
        let genre = a
            .genre
            .as_deref()
            .and_then(apple_import::genre_slug)
            .filter(|g| is_valid_genre_slug(g));
        let source_label = if a.full { "Apple Music" } else { "Apple Music (partial)" };
        match tx.execute(
            "INSERT INTO releases
             (artist, title, year, medium, format, release_type, category,
              genre_primary, track_count, track_total, disc_total, source_label,
              file_path)
             VALUES (?1, ?2, ?3, 'digital', ?4, 'music', ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                a.artist,
                a.title,
                a.year,
                a.format,
                a.category,
                genre,
                a.held.min(99),
                a.track_total,
                a.disc_total.map(|d| d.min(99)),
                source_label,
                a.dir,
            ],
        ) {
            Ok(_) => {
                summary.imported += 1;
                to_file.push(tx.last_insert_rowid());
            }
            Err(e) => summary
                .errors
                .push(format!("{} — {}: {}", a.artist, a.title, e)),
        }
    }
    summary.filed = file_imported(&tx, options.collection.as_deref(), options.lock_new, &to_file)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

#[cfg(test)]
mod apple_import_identity {
    use super::*;

    fn album(artist: &str, title: &str, dir: Option<&str>) -> apple_import::AppleAlbum {
        apple_import::AppleAlbum {
            artist: artist.into(),
            title: title.into(),
            category: "album",
            year: None,
            format: "AAC 256".into(),
            held: 1,
            track_total: Some(1),
            disc_total: None,
            full: true,
            genre: None,
            dir: dir.map(str::to_string),
            located: i64::from(dir.is_some()),
        }
    }

    // `open()` adds these with `ensure_column` and needs an AppHandle, so a
    // test connection adds by hand the ones this import writes.
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for (col, ty) in [
            ("release_type", "TEXT"),
            ("category", "TEXT"),
            ("genre_primary", "TEXT"),
            ("track_count", "INTEGER"),
            ("track_total", "INTEGER"),
            ("disc_total", "INTEGER"),
            ("source_label", "TEXT"),
            ("publish_state", "TEXT"),
        ] {
            ensure_column(&c, "releases", col, ty).unwrap();
        }
        c
    }

    fn run(c: &mut Connection, albums: &[apple_import::AppleAlbum]) -> ImportSummary {
        let out = import_apple_albums(c, albums, &AppleImport::default(), |_| {}).unwrap();
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        out
    }

    fn paths(c: &Connection) -> Vec<String> {
        let mut s = c
            .prepare("SELECT COALESCE(file_path,'') FROM releases ORDER BY id")
            .unwrap();
        s.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// The real shape on this Mac's export: an EP and an album of the same
    /// name, in folders of their own. `match_key` ignores the ` - EP`, so
    /// before 2026-11-29 the second was skipped as a duplicate.
    #[test]
    fn two_folders_are_two_albums_however_their_keys_read() {
        let mut c = db();
        let out = run(
            &mut c,
            &[
                album("The Future Sound of London", "Lifeforms", Some("/m/FSOL/Lifeforms")),
                album("The Future Sound of London", "Lifeforms", Some("/m/FSOL/Lifeforms - EP")),
            ],
        );
        assert_eq!((out.imported, out.skipped), (2, 0));
        assert_eq!(paths(&c), ["/m/FSOL/Lifeforms", "/m/FSOL/Lifeforms - EP"]);
    }

    /// One folder cannot be two releases, so the path check still turns the
    /// second away — Apple files both albums called "Classics" together.
    #[test]
    fn one_folder_is_still_one_release() {
        let mut c = db();
        let out = run(
            &mut c,
            &[
                album("Aphex Twin", "Classics", Some("/m/Compilations/Classics")),
                album("Model 500", "Classics", Some("/m/Compilations/Classics")),
            ],
        );
        assert_eq!((out.imported, out.skipped), (1, 1));
    }

    /// With no folder there is nothing to tell two albums apart by, so the
    /// key still decides. The one clash that survives the change.
    #[test]
    fn without_a_folder_the_key_still_decides() {
        let mut c = db();
        let out = run(
            &mut c,
            &[
                album("Orbital", "Snivilisation", None),
                album("Orbital", "Snivilisation (Expanded)", None),
            ],
        );
        assert_eq!((out.imported, out.skipped), (1, 1));
    }

    /// A folder of its own is no answer to the catalogue already holding it:
    /// an existing release's file_path points wherever its own files are.
    #[test]
    fn the_catalogue_still_wins_whatever_folder_the_album_has() {
        let mut c = db();
        c.execute(
            "INSERT INTO releases (artist, title, file_path) VALUES ('Cygnus', 'Radical User Interfaces', '/music/flac/cygnus')",
            [],
        )
        .unwrap();
        let out = run(
            &mut c,
            &[album("Cygnus", "Radical User Interfaces (Remastered)", Some("/m/Cygnus/RUI"))],
        );
        assert_eq!((out.imported, out.skipped), (0, 1));
    }

    /// An album turned away on its path must not consume its key on the way
    /// out, or a later album with a folder of its own would be blamed for it.
    #[test]
    fn a_path_clash_does_not_spend_the_key() {
        let mut c = db();
        c.execute(
            "INSERT INTO releases (artist, title, file_path) VALUES ('X', 'Other', '/m/X/Album')",
            [],
        )
        .unwrap();
        let out = run(
            &mut c,
            &[
                album("X", "Album", Some("/m/X/Album")),
                album("X", "Album", Some("/m/X/Album - EP")),
            ],
        );
        assert_eq!((out.imported, out.skipped), (1, 1));
        assert!(paths(&c).contains(&"/m/X/Album - EP".to_string()));
    }

    /// The export's spelling of a folder is not the scan's.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_album_is_found_by_its_folder_however_the_path_is_written() {
        let d = std::env::temp_dir().join(format!("ndisc-apple-key-{}", std::process::id()));
        for f in ["Bj\u{f6}rk/Volta", "Bj\u{f6}rk/Merged"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        let at = |p: &str| d.join(p).to_str().unwrap().to_string();
        let c = db();
        c.execute(
            "INSERT INTO releases (id, artist, title, file_path) VALUES (1, 'Tagged Otherwise', 'V', ?1)",
            params![at("Bj\u{f6}rk/Volta")],
        )
        .unwrap();
        c.execute("INSERT INTO merged_paths (path) VALUES (?1)", params![at("Bj\u{f6}rk/Merged")]).unwrap();
        let albums = [
            album("Bj\u{f6}rk", "Volta", Some(&at("Bjo\u{308}rk/Volta"))),
            album("Bj\u{f6}rk", "Merged", Some(&at("Bjo\u{308}rk/Merged"))),
        ];
        let plan = plan_apple(&c, &albums).unwrap();
        assert_eq!(plan.iter().map(|p| p.status).collect::<Vec<_>>(), ["have", "removed"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn filed(c: &Connection) -> Vec<i64> {
        let mut s = c.prepare("SELECT release_id FROM release_collections ORDER BY release_id").unwrap();
        s.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// 1 by its folder, 2 by its name, 3 loosely, 4 a record, 5 what a removed
    /// folder was merged into; then a new one, and one removed for good.
    fn mixed(c: &Connection) -> Vec<apple_import::AppleAlbum> {
        c.execute_batch(
            "INSERT INTO releases (id, artist, title, medium, file_path) VALUES
               (1, 'Tagged Otherwise', 'One', 'digital', '/m/A/One'),
               (2, 'a',  'two',  'digital', '/flac/two'),
               (3, 'A',  'Three EP', 'digital', NULL),
               (4, 'A',  'Four', 'physical', NULL),
               (5, 'A',  'Five (Deluxe)', 'digital', '/flac/five');
             INSERT INTO merged_paths (path, survivor_id) VALUES ('/m/A/Five', 5), ('/m/A/Gone', NULL);",
        )
        .unwrap();
        [("One", "/m/A/One"), ("Two", "/m/A/Two"), ("Three", "/m/A/Three"), ("Four", "/m/A/Four"),
         ("Five", "/m/A/Five"), ("Six", "/m/A/Six"), ("Gone", "/m/A/Gone")]
            .iter()
            .map(|(t, d)| album("A", t, Some(d)))
            .collect()
    }

    #[test]
    fn the_preview_tells_what_is_here_from_what_looks_like_it() {
        let c = db();
        let albums = mixed(&c);
        let plan = plan_apple(&c, &albums).unwrap();
        let got: Vec<_> = plan.iter().map(|p| (p.status, p.matches.first().map(|m| m.id))).collect();
        assert_eq!(
            got,
            [("have", Some(1)), ("have", Some(2)), ("similar", Some(3)), ("similar", Some(4)),
             ("have", Some(5)), ("new", None), ("removed", None)]
        );
    }

    #[test]
    fn what_is_already_here_is_filed_and_a_second_run_changes_nothing() {
        let mut c = db();
        let albums = mixed(&c);
        let o = AppleImport { collection: Some(" Apple Music ".into()), ..Default::default() };
        let s = import_apple_albums(&mut c, &albums, &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.ignored, s.filed), (1, 5, 1, 6));
        assert_eq!(filed(&c), [1, 2, 3, 4, 5, 6]);
        let locked: bool = c.query_row("SELECT locked FROM collections WHERE name = 'Apple Music'", [], |r| r.get(0)).unwrap();
        assert!(locked);
        let s = import_apple_albums(&mut c, &albums, &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.ignored, s.filed), (0, 6, 1, 0));
    }

    #[test]
    fn each_album_can_be_added_or_left_out() {
        let mut c = db();
        let albums = mixed(&c);
        let key = |i: usize| format!("A|{}|{}", albums[i].title, albums[i].dir.as_deref().unwrap());
        let o = AppleImport {
            collection: Some("Apple Music".into()),
            lock_new: Some(false),
            // Skipping one that is certainly here means nothing.
            choices: [(key(0), "skip"), (key(2), "new"), (key(3), "skip"), (key(5), "skip")]
                .map(|(k, v)| (k, v.to_string()))
                .into(),
            ..Default::default()
        };
        let s = import_apple_albums(&mut c, &albums, &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.filed), (1, 4));
        assert_eq!(filed(&c), [1, 2, 5, 6]);
        let (title, locked): (String, bool) = c
            .query_row("SELECT r.title, k.locked FROM releases r, collections k WHERE r.id = 6", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((title.as_str(), locked), ("Three", false));
    }

    /// A partial album listed first does not take the folder of a complete one
    /// that "full albums only" would then lose.
    #[test]
    fn full_only_keeps_a_complete_album_that_shares_a_folder() {
        let mut c = db();
        let mut part = album("Aphex Twin", "Classics", Some("/m/Compilations/Classics"));
        part.full = false;
        let whole = album("Model 500", "Classics", Some("/m/Compilations/Classics"));
        let o = AppleImport { full_only: true, collection: Some("Apple Music".into()), ..Default::default() };
        let s = import_apple_albums(&mut c, &[part, whole], &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.filed), (1, 1, 1));
        let artist: String = c.query_row("SELECT artist FROM releases", [], |r| r.get(0)).unwrap();
        assert_eq!(artist, "Model 500");
    }
}

#[cfg(test)]
mod apple_import_db {
    // Runs the real import against a copy of a catalogue. Ignored by default:
    // APPLE_XML=<export> NDISC_DB=<copy> cargo test apple_import_db -- --ignored --nocapture
    #[test]
    #[ignore]
    fn import_into_catalogue_copy() {
        let xml = std::env::var("APPLE_XML").expect("APPLE_XML");
        let db = std::env::var("NDISC_DB").expect("NDISC_DB");
        let lib = super::apple_import::read_library(std::path::Path::new(&xml)).unwrap();
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        let before: i64 = conn.query_row("SELECT COUNT(*) FROM releases", [], |r| r.get(0)).unwrap();
        let plan = super::plan_apple(&conn, &lib.albums).unwrap();
        for st in ["have", "similar", "new", "folder", "repeat", "removed"] {
            println!("{st}: {}", plan.iter().filter(|p| p.status == st).count());
        }
        for p in plan.iter().filter(|p| p.status == "similar").take(25) {
            println!("  {} — {} ~ {} — {} ({})", p.artist, p.title, p.matches[0].artist, p.matches[0].title, p.matches[0].medium);
        }
        let o = super::AppleImport { collection: Some("Apple test".into()), lock_new: Some(false), ..Default::default() };
        let first = super::import_apple_albums(&mut conn, &lib.albums, &o, |_| {}).unwrap();
        let again = super::import_apple_albums(&mut conn, &lib.albums, &o, |_| {}).unwrap();
        println!("filed {} then {}", first.filed, again.filed);
        let after: i64 = conn.query_row("SELECT COUNT(*) FROM releases", [], |r| r.get(0)).unwrap();
        println!(
            "before {before} imported {} skipped {} errors {:?} | second run imported {} | after {after}",
            first.imported, first.skipped, first.errors, again.imported
        );
        assert!(first.errors.is_empty());
        assert_eq!((again.imported, again.filed), (0, 0));
        assert_eq!(after - before, first.imported as i64);
    }
}

// ---------------------------------------------------------------------------
// Bandcamp collection import (mirrors the Discogs CSV import). Folds a Bandcamp
// collection CSV (columns: artist,title,link,receipt[,art_id,type]) into the
// catalog: ENRICHES an existing release when artist+title fuzzy-match (sets the
// `source` link if empty, `bandcamp_id` receipt, cover from art_id) — the Linux
// /data/music case — else INSERTS a new digital release — the Windows case.
// Cross-platform; the only published tag it touches is `source` (same shape).
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanBandcampReport {
    pub total_rows: usize,
    pub with_link: usize,
    pub with_receipt: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandcampImportSummary {
    pub scanned: usize,
    pub enriched: usize,
    pub inserted: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

// Fold common Latin-1 accents to ASCII so "Röskva" matches a "Roskva" folder.
fn bc_fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}

// Lowercase + accent-fold + split into ASCII-alphanumeric tokens (len > 1).
fn bc_tokens(s: &str) -> Vec<String> {
    let folded: String = s
        .chars()
        .flat_map(|c| c.to_lowercase())
        .map(bc_fold)
        .collect();
    folded
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() > 1)
        .map(|t| t.to_string())
        .collect()
}

fn bc_cover_url(art_id: &str) -> Option<String> {
    let id = art_id.trim();
    if id.is_empty() || id == "0" {
        None
    } else {
        Some(format!("https://f4.bcbits.com/img/a{}_16.jpg", id))
    }
}

#[tauri::command]
fn scan_bandcamp_csv(path: String) -> Result<ScanBandcampReport, String> {
    let mut reader = csv::Reader::from_path(&path).map_err(|e| e.to_string())?;
    let mut report = ScanBandcampReport {
        total_rows: 0,
        with_link: 0,
        with_receipt: 0,
    };
    for result in reader.deserialize::<HashMap<String, String>>() {
        let row = result.map_err(|e| e.to_string())?;
        report.total_rows += 1;
        if row.get("link").map(|s| !s.trim().is_empty()).unwrap_or(false) {
            report.with_link += 1;
        }
        if row.get("receipt").map(|s| !s.trim().is_empty()).unwrap_or(false) {
            report.with_receipt += 1;
        }
    }
    Ok(report)
}

struct BcRel {
    id: i64,
    artist: Vec<String>,
    title: Vec<String>,
    has_source: bool,
    has_cover: bool,
    digital: bool,
}

#[tauri::command]
fn import_bandcamp_csv(
    app: tauri::AppHandle,
    path: String,
) -> Result<BandcampImportSummary, String> {
    let mut reader = csv::Reader::from_path(&path).map_err(|e| e.to_string())?;
    let rows: Vec<HashMap<String, String>> = reader
        .deserialize::<HashMap<String, String>>()
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;

    let total = rows.len();
    let mut summary = BandcampImportSummary {
        scanned: total,
        enriched: 0,
        inserted: 0,
        skipped: 0,
        errors: Vec::new(),
    };
    let _ = app.emit("import:started", total);

    let mut conn = open(&app)?;

    // Index every existing release once for fuzzy artist+title matching.
    let mut existing: Vec<BcRel> = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, artist, title, source, cover_art_url, medium FROM releases")
            .map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in mapped {
            let (id, artist, title, source, cover, medium) = row.map_err(|e| e.to_string())?;
            existing.push(BcRel {
                id,
                artist: bc_tokens(&artist),
                title: bc_tokens(&title),
                has_source: source.map(|s| !s.trim().is_empty()).unwrap_or(false),
                has_cover: cover.map(|s| !s.trim().is_empty()).unwrap_or(false),
                digital: medium.as_deref() == Some("digital"),
            });
        }
    }

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (i, row) in rows.iter().enumerate() {
        let artist = nonempty(row.get("artist").map(String::as_str).unwrap_or(""));
        let title = nonempty(row.get("title").map(String::as_str).unwrap_or(""));
        let link = nonempty(row.get("link").map(String::as_str).unwrap_or(""));
        let receipt = nonempty(row.get("receipt").map(String::as_str).unwrap_or(""));
        let art_id = row.get("art_id").map(String::as_str).unwrap_or("");
        let typ = row.get("type").map(String::as_str).unwrap_or("");

        let (Some(artist), Some(title)) = (artist, title) else {
            summary.errors.push(format!("row {}: missing artist or title", i + 1));
            continue;
        };
        let Some(link) = link else {
            // Nothing to fold in without a release link.
            summary.skipped += 1;
            continue;
        };

        let _ = app.emit(
            "import:progress",
            ImportProgress {
                current: i + 1,
                total,
                current_dir: format!("{} — {}", artist, title),
            },
        );

        let at = bc_tokens(&artist);
        let tt = bc_tokens(&title);
        let cover = bc_cover_url(art_id);

        // Best fuzzy match: artist tokens ≥60% present AND title tokens ≥60%.
        let mut best: Option<usize> = None;
        let mut best_score = 0.0f32;
        if !at.is_empty() && !tt.is_empty() {
            for (idx, rel) in existing.iter().enumerate() {
                if rel.artist.is_empty() || rel.title.is_empty() {
                    continue;
                }
                let a_ov =
                    at.iter().filter(|t| rel.artist.contains(t)).count() as f32 / at.len() as f32;
                if a_ov < 0.6 {
                    continue;
                }
                let t_cov =
                    tt.iter().filter(|t| rel.title.contains(t)).count() as f32 / tt.len() as f32;
                if t_cov < 0.6 {
                    continue;
                }
                let score = a_ov + t_cov + if rel.digital { 0.1 } else { 0.0 };
                if score > best_score {
                    best_score = score;
                    best = Some(idx);
                }
            }
        }

        if let Some(idx) = best {
            // Enrich: set source only if empty (protect Discogs URLs); set the
            // receipt; set cover only if empty.
            let rel_id = existing[idx].id;
            let set_source = !existing[idx].has_source;
            let set_cover = !existing[idx].has_cover && cover.is_some();
            match tx.execute(
                "UPDATE releases SET
                   source        = CASE WHEN ?2 THEN ?3 ELSE source END,
                   bandcamp_id   = COALESCE(?4, bandcamp_id),
                   cover_art_url = CASE WHEN ?5 THEN ?6 ELSE cover_art_url END,
                   updated_at    = strftime('%s','now')
                 WHERE id = ?1",
                params![rel_id, set_source, link, receipt, set_cover, cover],
            ) {
                Ok(_) => {
                    summary.enriched += 1;
                    if set_source {
                        existing[idx].has_source = true;
                    }
                    if set_cover {
                        existing[idx].has_cover = true;
                    }
                }
                Err(e) => summary.errors.push(format!("row {}: {}", i + 1, e)),
            }
        } else {
            // Insert a new digital release (purchased, not yet filed locally).
            let category = match typ {
                "a" => Some("album"),
                "t" => Some("single"),
                _ => None,
            };
            let inserted_tokens = (at, tt);
            match tx.execute(
                "INSERT INTO releases
                   (artist, title, medium, source, bandcamp_id, cover_art_url,
                    release_type, category)
                 VALUES (?1, ?2, 'digital', ?3, ?4, ?5, 'music', ?6)",
                params![artist, title, link, receipt, cover, category],
            ) {
                Ok(_) => {
                    summary.inserted += 1;
                    existing.push(BcRel {
                        id: tx.last_insert_rowid(),
                        artist: inserted_tokens.0,
                        title: inserted_tokens.1,
                        has_source: true,
                        has_cover: cover.is_some(),
                        digital: true,
                    });
                }
                Err(e) => summary.errors.push(format!("row {}: {}", i + 1, e)),
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(summary)
}

/// Infer a category from a Discogs CSV Format column. Discogs typically
/// puts the broad release type as a substring like "12\", EP" or "LP, Album".
fn category_from_discogs_format(format: &str) -> Option<&'static str> {
    let lower = format.to_lowercase();
    if lower.contains("mixed") {
        return Some("mix");
    }
    if lower.contains("live") {
        return Some("live");
    }
    if lower.contains("comp") {
        return Some("compilation");
    }
    if lower.contains("ep") {
        return Some("ep");
    }
    if lower.contains("single") {
        return Some("single");
    }
    if lower.contains("album") {
        return Some("album");
    }
    if lower.contains("miscellaneous") {
        return Some("miscellaneous");
    }
    None
}

// ---------------------------------------------------------------------------
// Discogs metadata enrichment
//
// Discogs CSV exports carry no track or disc counts, so physical (Discogs-
// imported) releases land with track_total / disc_total NULL — they render no
// leaf-dots and publish no `tracks` tag, breaking parity with folder-imported
// digital releases. This pass fetches the canonical release from the Discogs
// API by the stored discogs_id and fills both counts: the tracklist length →
// track_total (which the existing `tracks` tag then publishes), and the sum of
// the format quantities → disc_total (DB-local for now; a published `discs`
// tag would be an additive contract wave, deferred).
// ---------------------------------------------------------------------------

// Discogs sometimes sends an explicit `null` for a list (e.g. a format's
// "descriptions": null). `#[serde(default)]` only covers a missing field, so
// read null as an empty list too.
fn null_as_empty<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
struct DiscogsRelease {
    #[serde(default, deserialize_with = "null_as_empty")]
    tracklist: Vec<DiscogsTrack>,
    #[serde(default, deserialize_with = "null_as_empty")]
    formats: Vec<DiscogsFormat>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty")]
    labels: Vec<DiscogsLabel>,
}

#[derive(Deserialize)]
struct DiscogsLabel {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    catno: Option<String>,
}

#[derive(Deserialize)]
struct DiscogsTrack {
    #[serde(default, rename = "type_")]
    kind: Option<String>,
    #[serde(default)]
    position: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty")]
    sub_tracks: Vec<DiscogsTrack>,
}

#[derive(Deserialize)]
struct DiscogsFormat {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    qty: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty")]
    descriptions: Vec<String>,
    // Free-text qualifier — Discogs stores the vinyl colour here ("Green"),
    // NOT in `descriptions`; the CSV export appends an abbreviated form of it.
    #[serde(default)]
    text: Option<String>,
}

// Count real tracks in a Discogs tracklist. Discogs interleaves "heading" rows
// (section titles, no audio) and "index" rows (a single track holding named
// sub-parts, e.g. a medley); only "track" rows — and the sub_tracks under an
// index — are playable. Older entries omit type_ entirely, so a typed-less row
// with a position counts as a track.
//
// Parts of a numbered track (13a, 13b, or 13.a, or 13.1: several pieces inside one
// CD track) count once, as the one track they are. Two look-alikes do count row
// by row: a tracklist where every row is lettered, as those are sides (a box of
// 7"s numbered 1a, 1b, 2a, 2b), and one where half the rows or more have dots,
// or any is padded, as those are disc and track (1.1, 1.2, 2.1; 1.01 to 1.12).
fn count_discogs_tracks(items: &[DiscogsTrack]) -> i64 {
    let mut rows = Vec::new();
    track_positions(items, &mut rows);
    let letters = !rows.iter().all(|p| lettered_part_of(p).is_some());
    // One padded number settles it: in 1.01 to 1.12, the last three look like parts.
    let dots = !rows.iter().any(|p| is_padded(p))
        && rows.iter().filter(|p| dotted_part_of(p).is_some()).count() * 2 < rows.len();
    let mut n = 0i64;
    let mut prev = "";
    for p in rows {
        // Only against the row before, so discs that both start at 1 stay apart.
        let part_of = lettered_part_of(p)
            .filter(|_| letters)
            .or_else(|| dotted_part_of(p).filter(|_| dots));
        if part_of.is_none_or(|track| track != prev) {
            n += 1;
        }
        prev = part_of.unwrap_or(p);
    }
    n
}

/// The positions of the playable rows, in order ("" where a row has none).
fn track_positions<'a>(items: &'a [DiscogsTrack], out: &mut Vec<&'a str>) {
    for t in items {
        let position = t.position.as_deref().unwrap_or("").trim();
        match t.kind.as_deref() {
            Some("track") => out.push(position),
            Some("index") => {
                let before = out.len();
                track_positions(&t.sub_tracks, out);
                if out.len() == before {
                    out.push(position);
                }
            }
            Some("heading") => {}
            // Unknown / absent type: treat a positioned row as a track.
            _ => {
                if !position.is_empty() {
                    out.push(position);
                }
            }
        }
    }
}

/// "13" for "13a" or "13.a". Lower case only: "1A" and "1B" are the sides of a record.
fn lettered_part_of(position: &str) -> Option<&str> {
    let track = position.strip_suffix(|c: char| c.is_ascii_lowercase())?;
    let track = track.strip_suffix('.').unwrap_or(track);
    track.ends_with(|c: char| c.is_ascii_digit()).then_some(track)
}

/// "1.01": a track on a disc, never a part of a track.
fn is_padded(position: &str) -> bool {
    position.rsplit_once('.').is_some_and(|(disc, track)| {
        disc.ends_with(|c: char| c.is_ascii_digit())
            && track.len() > 1
            && track.starts_with('0')
            && track.bytes().all(|b| b.is_ascii_digit())
    })
}

/// "13" for "13.1". Not for "1.01": see `is_padded`.
fn dotted_part_of(position: &str) -> Option<&str> {
    let (track, part) = position.rsplit_once('.')?;
    let is_part = !part.is_empty() && !part.starts_with('0') && part.bytes().all(|b| b.is_ascii_digit());
    (is_part && track.ends_with(|c: char| c.is_ascii_digit())).then_some(track)
}

// Discogs format names that do NOT denote a physical disc/platter, so their
// `qty` must not be counted as discs: "File" is digital (its qty is the file /
// track count — e.g. "4×File" is 4 tracks, 0 discs); "Box Set" / "All Media"
// are container wrappers whose qty is 1-for-the-box, not a disc count (the
// real discs are the inner format lines). A missing name is assumed physical.
fn is_disc_format(name: Option<&str>) -> bool {
    match name.map(str::trim) {
        Some(n) => !["File", "Box Set", "All Media"]
            .iter()
            .any(|d| n.eq_ignore_ascii_case(d)),
        None => true,
    }
}

// Physical disc count = sum of the per-format quantities across disc-bearing
// formats only (a 2×LP + bonus 7" → 3; a "4×File" digital release → no discs).
// Missing/garbage qty on a physical format counts as 1. Returns None when the
// release has no physical media (digital-only / containers) — that's a real
// "no discs" answer, distinct from an unknown count.
fn parse_disc_total(formats: &[DiscogsFormat]) -> Option<i64> {
    let discs: i64 = formats
        .iter()
        .filter(|f| is_disc_format(f.name.as_deref()))
        .map(|f| {
            f.qty
                .as_deref()
                .and_then(|q| q.trim().parse::<i64>().ok())
                .filter(|&q| q > 0)
                .unwrap_or(1)
        })
        .sum();
    (discs > 0).then_some(discs)
}

async fn fetch_discogs_release(
    id: i64,
    token: Option<String>,
) -> Result<DiscogsRelease, String> {
    let url = format!("https://api.discogs.com/releases/{}", id);
    let client = reqwest::Client::builder()
        // Discogs rejects requests without a descriptive User-Agent.
        .user_agent("ndisc/0.1 (+https://github.com/xjmzx/ndisc)")
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.get(&url);
    if let Some(t) = token.filter(|t| !t.trim().is_empty()) {
        req = req.header("Authorization", format!("Discogs token={}", t.trim()));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("discogs {}: {}", id, e))?;
    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("rate_limited".into());
    }
    if !resp.status().is_success() {
        return Err(format!("discogs {}: HTTP {}", id, resp.status()));
    }
    // reqwest's `json` feature isn't enabled; decode the body ourselves.
    let body = resp
        .bytes()
        .await
        .map_err(|e| format!("discogs {} body: {}", id, e))?;
    serde_json::from_slice::<DiscogsRelease>(&body)
        .map_err(|e| format!("discogs {} parse: {}", id, e))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnrichResult {
    release_id: i64,
    track_total: Option<i64>,
    disc_total: Option<i64>,
    status: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct EnrichSummary {
    scanned: usize,
    enriched: usize,
    skipped: usize,
    errors: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct EnrichProgress {
    current: usize,
    total: usize,
    label: String,
}

// Write enriched counts back. When the row was already published and EITHER
// published count (track_total → `tracks`, disc_total → `discs`) actually
// changes, clear the publish state so the now-stale kind:31237 event gets
// re-emitted on the next Publish pass — same mechanism the genre restructure
// migration uses. (Both counts gate publish since the 2026-06 `discs` tag.)
fn apply_enrichment(
    conn: &Connection,
    release_id: i64,
    discogs_id: i64,
    enr: &Enrichment,
) -> Result<(), String> {
    type Row = (
        Option<i64>,    // track_total
        Option<i64>,    // disc_total
        Option<String>, // format
        Option<String>, // category
        Option<String>, // label
        Option<String>, // catalog_number
        Option<String>, // country
        Option<i64>,    // last_published_at
        Option<String>, // medium
    );
    let (
        old_tt,
        old_dt,
        old_format,
        old_cat,
        old_label,
        old_catno,
        old_country,
        published,
        medium,
    ): Row = conn
        .query_row(
            "SELECT track_total, disc_total, format, category, label, catalog_number,
                    country, last_published_at, medium
             FROM releases WHERE id = ?1",
            params![release_id],
            |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?,
                    r.get(6)?, r.get(7)?, r.get(8)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;

    // Fill an EMPTY column from the API value; never clobber a value the user
    // already curated. Returns the resolved value + whether it changed.
    fn fill(cur: Option<String>, api: &Option<String>) -> (Option<String>, bool) {
        let set = |o: &Option<String>| o.as_deref().map_or(false, |s| !s.trim().is_empty());
        if set(&cur) {
            (cur, false)
        } else if set(api) {
            (api.clone(), true)
        } else {
            (cur, false)
        }
    }
    let (category, c_cat) = fill(old_cat, &enr.category);
    let (label, c_lab) = fill(old_label, &enr.label);
    let (catalog, c_cn) = fill(old_catno, &enr.catalog);
    let (country, c_co) = fill(old_country, &enr.country);

    // Format gets richer handling than the other metadata: the stored value is
    // usually non-empty but ABBREVIATED (the Discogs CSV clips "Green"→"Gre"),
    // so plain fill-empty wouldn't fix it. Replace it with the API's spelled-out
    // string when the current value is empty, or is recognisably the clipped
    // form of it; otherwise (a hand-curated, structurally-different format)
    // leave it be.
    let (format, c_fmt) = match enr.format.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(full) => {
            let cur = old_format.as_deref().map(str::trim).unwrap_or("");
            // A codec on a PHYSICAL release is not a curated format — it is the
            // rip's codec written over the pressing by a pre-0.2.0-beta.11 scan.
            // Without this the "structurally different, leave it be" branch
            // protects the damage and the repair silently does nothing, which
            // is exactly what happened on the first attempt.
            let stale_codec =
                medium.as_deref() == Some("physical") && looks_like_codec(cur);
            if cur.is_empty() || stale_codec || format_is_abbrev_of(cur, full) {
                let changed = cur != full;
                (Some(full.to_string()), changed)
            } else {
                (old_format.clone(), false)
            }
        }
        None => (old_format.clone(), false),
    };

    // A published event is stale if any emitted field moved. track_total is
    // COALESCE'd (a None API result keeps the existing value); disc_total is
    // authoritative/overwritten (a Some→None — a digital release losing a bogus
    // disc count — is a real change); metadata only changes when newly filled
    // (or, for format, replaced with the un-abbreviated form). `format` is a
    // published tag, so its change must re-flag too.
    let track_changed = enr.track_total.is_some() && enr.track_total != old_tt;
    let disc_changed = enr.disc_total != old_dt;
    let meta_changed = c_cat || c_lab || c_cn || c_co || c_fmt;
    let clear_pub = (track_changed || disc_changed || meta_changed) && published.is_some();

    // Moves publish_state as well as the markers. mark_unpublished sets all
    // three, and the app reads both: BatchEditView keys off lastPublishedNaddr
    // while MergeConfirm and the content audit key off publish_state. Clearing
    // only the markers left a release reading published with no naddr — the
    // repaired pressings landed in exactly that half-state.
    conn.execute(
        "UPDATE releases SET
             track_total = COALESCE(?1, track_total),
             disc_total = ?2,
             format = ?3,
             category = ?4,
             label = ?5,
             catalog_number = ?6,
             country = ?7,
             last_published_at =
                 CASE WHEN ?8 THEN NULL ELSE last_published_at END,
             last_published_naddr =
                 CASE WHEN ?8 THEN NULL ELSE last_published_naddr END,
             publish_state =
                 CASE WHEN ?8 AND publish_state = 'published' THEN 'stale'
                      ELSE publish_state END,
             updated_at = strftime('%s','now')
         WHERE id = ?9",
        params![
            enr.track_total,
            enr.disc_total,
            format,
            category,
            label,
            catalog,
            country,
            clear_pub,
            release_id
        ],
    )
    .map_err(|e| e.to_string())?;
    record_enrichment(conn, release_id, discogs_id)
}

fn record_enrichment(conn: &Connection, release_id: i64, discogs_id: i64) -> Result<(), String> {
    conn.execute(
        "INSERT INTO discogs_enrichments (release_id, discogs_id, enriched_at)
         VALUES (?1, ?2, strftime('%s','now'))
         ON CONFLICT(release_id) DO UPDATE SET
             discogs_id = excluded.discogs_id, enriched_at = excluded.enriched_at",
        params![release_id, discogs_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn counts_from(rel: &DiscogsRelease) -> (Option<i64>, Option<i64>) {
    let tracks = count_discogs_tracks(&rel.tracklist).clamp(0, 99);
    let discs = parse_disc_total(&rel.formats).map(|d| d.clamp(1, 99));
    (if tracks > 0 { Some(tracks) } else { None }, discs)
}

// Everything an enrichment pass pulls from a Discogs release. Counts are
// authoritative (overwrite); the metadata fields only ever fill EMPTY columns
// (a release's own curated label/category/etc. is never clobbered).
struct Enrichment {
    track_total: Option<i64>,
    disc_total: Option<i64>,
    format: Option<String>,
    category: Option<String>,
    label: Option<String>,
    catalog: Option<String>,
    country: Option<String>,
}

// Discogs writes "none" (literally) for a catalog-less release — treat as empty.
fn clean_catno(s: Option<&str>) -> Option<String> {
    let t = s?.trim();
    (!t.is_empty() && !t.eq_ignore_ascii_case("none")).then(|| t.to_string())
}

// Reconstruct a Discogs-style format string ("Vinyl, LP, Album") from the API
// formats so category_from_discogs_format can infer the category, exactly as it
// does from the CSV `Format` column.
fn discogs_format_string(formats: &[DiscogsFormat]) -> String {
    formats
        .iter()
        .flat_map(|f| f.name.iter().cloned().chain(f.descriptions.iter().cloned()))
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

// Reconstruct the human format string Discogs shows on the site — e.g.
// `7", Single, Green` or `2x12", Album` — from the API formats. Per medium:
// an `Nx` quantity prefix (N>1), then the format's descriptions and its colour
// `text`, joined with ", "; the medium NAME is kept only for non-vinyl (a
// vinyl's size already rides in `descriptions`, so prepending "Vinyl" would be
// noise). Multiple media are joined with " + ". This is the un-abbreviated
// counterpart to the Discogs CSV `Format` column.
fn discogs_format_display(formats: &[DiscogsFormat]) -> Option<String> {
    let blocks: Vec<String> = formats
        .iter()
        .filter_map(|f| {
            let mut bits: Vec<String> = Vec::new();
            if let Some(n) = f.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !n.eq_ignore_ascii_case("vinyl") {
                    bits.push(n.to_string());
                }
            }
            bits.extend(
                f.descriptions.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            );
            if let Some(t) = f.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                bits.push(t.to_string());
            }
            if bits.is_empty() {
                return None;
            }
            let joined = bits.join(", ");
            let qty = f
                .qty
                .as_deref()
                .and_then(|q| q.trim().parse::<i64>().ok())
                .filter(|&q| q > 1);
            Some(match qty {
                Some(q) => format!("{}x{}", q, joined),
                None => joined,
            })
        })
        .collect();
    (!blocks.is_empty()).then(|| blocks.join(" + "))
}

// Is `stored` merely an abbreviated form of `full`? The Discogs CSV `Format`
// column clips descriptor terms (vinyl colour → "Gre", and a handful of edition
// short-codes) while keeping the same tokens in the same order. We treat the
// stored value as safe-to-replace only when it lines up token-for-token with
// the reconstructed full string — each stored token being an exact match, a
// prefix ("Gre" of "Green", "Num" of "Numbered"), or a known non-prefix short
// code ("Ltd" of "Limited Edition"). Anything structurally different is assumed
// hand-curated and left alone.
fn format_is_abbrev_of(stored: &str, full: &str) -> bool {
    fn toks(s: &str) -> Vec<String> {
        s.split([',', '+'])
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect()
    }
    // Discogs short codes that aren't simple prefixes of the spelled-out term.
    fn alias_matches(short: &str, full: &str) -> bool {
        matches!(
            (short, full),
            ("ltd", "limited edition")
                | ("re", "reissue")
                | ("rp", "repress")
                | ("tp", "test pressing")
                | ("s/sided", "single sided")
                | ("w/lbl", "with label")
                | ("smplr", "sampler")
                | ("mp", "mispress")
        )
    }
    let (a, b) = (toks(stored), toks(full));
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(&b)
        .all(|(s, f)| f == s || f.starts_with(s.as_str()) || alias_matches(s, f))
}

fn enrichment_from(rel: &DiscogsRelease) -> Enrichment {
    let (track_total, disc_total) = counts_from(rel);
    Enrichment {
        track_total,
        disc_total,
        format: discogs_format_display(&rel.formats),
        category: category_from_discogs_format(&discogs_format_string(&rel.formats))
            .map(|s| s.to_string()),
        label: rel.labels.first().and_then(|l| l.name.as_deref()).and_then(nonempty),
        catalog: rel.labels.first().and_then(|l| clean_catno(l.catno.as_deref())),
        country: rel.country.as_deref().and_then(nonempty),
    }
}

// Enrich one release by its stored discogs_id (a manual "refresh from Discogs"
// on a single row). Always re-fetches.
#[tauri::command]
async fn enrich_discogs_release(
    app: tauri::AppHandle,
    release_id: i64,
) -> Result<EnrichResult, String> {
    let discogs_id: Option<i64> = {
        let conn = open(&app)?;
        conn.query_row(
            "SELECT discogs_id FROM releases WHERE id = ?1",
            params![release_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    };
    let Some(did) = discogs_id else {
        return Ok(EnrichResult {
            release_id,
            track_total: None,
            disc_total: None,
            status: "no_discogs_id".into(),
        });
    };
    let token = load_discogs_token()?;
    let rel = fetch_discogs_release(did, token).await?;
    let enr = enrichment_from(&rel);
    let (tt, dt) = (enr.track_total, enr.disc_total);
    let conn = open(&app)?;
    apply_enrichment(&conn, release_id, did, &enr)?;
    Ok(EnrichResult {
        release_id,
        track_total: tt,
        disc_total: dt,
        status: "ok".into(),
    })
}

// Batch pass over every Discogs-sourced release that's still missing a count
// (or all of them, when `force`). Throttled to stay under Discogs' rate limit
// and emits enrich:* events for a progress bar; stops early on a 429.
/// Physical releases whose `format` holds a codec rather than a pressing.
///
/// These are the casualties of the pre-beta.11 clobber: the scan wrote the rip's
/// codec over a Discogs pressing string. Discogs-linked only, because that is
/// the only set a re-enrich can actually repair.
#[tauri::command]
fn physical_releases_missing_pressing(app: tauri::AppHandle) -> Result<Vec<i64>, String> {
    let conn = open(&app)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, format FROM releases
             WHERE medium = 'physical' AND discogs_id IS NOT NULL
               AND format IS NOT NULL AND trim(format) <> ''
             ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (id, fmt) = row.map_err(|e| e.to_string())?;
        if looks_like_codec(&fmt) {
            out.push(id);
        }
    }
    Ok(out)
}

#[tauri::command]
async fn enrich_discogs_library(
    app: tauri::AppHandle,
    force: Option<bool>,
    ids: Option<Vec<i64>>,
) -> Result<EnrichSummary, String> {
    let force = force.unwrap_or(false);
    let token = load_discogs_token()?;

    // Three modes. `ids` is the targeted one, added so a specific set can be
    // re-enriched without a `force` pass over the whole library — the content
    // audit can identify, say, the physical releases whose pressing string was
    // clobbered, and only those need refetching. A blanket force would also
    // rewrite `label` on every linked release, reverting local label styling
    // to whatever Discogs spells it (`Planet μ` back to `Planet Mu`).
    let id_filter = ids.as_ref().filter(|v| !v.is_empty()).map(|v| {
        v.iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",")
    });
    let targeted_sql;
    let targets: Vec<(i64, i64, String, String)> = {
        let conn = open(&app)?;
        let sql = if let Some(list) = &id_filter {
            targeted_sql = format!(
                "SELECT id, discogs_id, artist, title FROM releases
                 WHERE discogs_id IS NOT NULL AND id IN ({list}) ORDER BY id"
            );
            targeted_sql.as_str()
        } else if force {
            "SELECT id, discogs_id, artist, title FROM releases
             WHERE discogs_id IS NOT NULL ORDER BY id"
        } else {
            ENRICH_MISSING_SQL
        };
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        out
    };

    let total = targets.len();
    let mut summary = EnrichSummary {
        scanned: total,
        enriched: 0,
        skipped: 0,
        errors: Vec::new(),
    };
    let _ = app.emit("enrich:started", total);

    for (i, (rid, did, artist, title)) in targets.iter().enumerate() {
        let _ = app.emit(
            "enrich:progress",
            EnrichProgress {
                current: i + 1,
                total,
                label: format!("{} — {}", artist, title),
            },
        );
        match fetch_discogs_release(*did, token.clone()).await {
            Ok(rel) => {
                let enr = enrichment_from(&rel);
                // Open a fresh connection per item: rusqlite's Connection is
                // !Send and must not be held across the .await above.
                let conn = open(&app)?;
                match apply_enrichment(&conn, *rid, *did, &enr) {
                    Ok(()) => summary.enriched += 1,
                    Err(e) => summary.errors.push(format!("release {}: {}", rid, e)),
                }
            }
            Err(e) if e == "rate_limited" => {
                summary
                    .errors
                    .push(format!("release {}: rate limited — stopped early", rid));
                break;
            }
            Err(e) => {
                summary.skipped += 1;
                summary.errors.push(format!("release {}: {}", rid, e));
            }
        }
        // Polite throttle — Discogs allows ~60 authenticated req/min.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    }

    let _ = app.emit("enrich:done", summary.clone());
    Ok(summary)
}

// One-shot migration from the disco-vault era. On first launch of the
// renamed binary we move user data (the SQLite DB and config.json) from the
// old app-data directory to the new one. The libsecret nsec is migrated
// separately via `migrate_legacy_keychain`. Idempotent: once user files are
// gone from the legacy path, subsequent runs are no-ops.
//
// We deliberately do NOT rename the whole directory: Tauri creates the new
// `app_data_dir` during webview initialisation (for CacheStorage, localstorage,
// etc.) BEFORE `setup` callbacks run, so the new dir effectively always exists
// by this point. We move individual user files instead, and leave webview
// state (which is per-bundle-id and not portable) where it sits.
fn migrate_legacy_data_dir(app: &tauri::AppHandle) -> Result<(), String> {
    let Ok(home) = std::env::var("HOME") else {
        return Ok(());
    };
    let old_dir = PathBuf::from(&home)
        .join(".local")
        .join("share")
        .join(LEGACY_BUNDLE_ID);
    if !old_dir.exists() {
        return Ok(());
    }

    let new_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {}", e))?;
    std::fs::create_dir_all(&new_dir).map_err(|e| e.to_string())?;
    let new_id = new_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    // 64 KiB: bigger than a schema-only SQLite stub (~28 KiB on Linux), small
    // enough that a real disco-vault DB with any releases will exceed it.
    // Used to distinguish "Tauri-created empty file" from "user already
    // started using the new install."
    const STUB_THRESHOLD: u64 = 64 * 1024;

    for filename in ["discography.db", "config.json"] {
        let src = old_dir.join(filename);
        if !src.exists() {
            continue;
        }
        let dst = new_dir.join(filename);

        if dst.exists() {
            let dst_size = std::fs::metadata(&dst)
                .map(|m| m.len())
                .unwrap_or(u64::MAX);
            if dst_size > STUB_THRESHOLD {
                eprintln!(
                    "ndisc: keeping existing {} ({} bytes) at new location; \
                     not overwriting from legacy",
                    filename, dst_size
                );
                continue;
            }
            let _ = std::fs::remove_file(&dst);
        }

        std::fs::rename(&src, &dst).map_err(|e| {
            format!(
                "rename {} -> {}: {}",
                src.display(),
                dst.display(),
                e
            )
        })?;

        if filename == "config.json" && !new_id.is_empty() {
            // Rewrite any legacy path references inside config.json.
            if let Ok(text) = std::fs::read_to_string(&dst) {
                let rewritten = text.replace(LEGACY_BUNDLE_ID, new_id);
                if rewritten != text {
                    let _ = std::fs::write(&dst, rewritten);
                }
            }
        }

        eprintln!(
            "ndisc: migrated {} -> {}",
            src.display(),
            dst.display()
        );
    }

    // If the legacy dir has nothing left, drop it. If it still holds webview
    // state (CacheStorage, localstorage, etc.) we leave it alone — that's
    // orphaned data for a now-defunct bundle id; the user can delete it by
    // hand if they want the space back.
    if let Ok(entries) = std::fs::read_dir(&old_dir) {
        if entries.filter_map(|e| e.ok()).next().is_none() {
            let _ = std::fs::remove_dir(&old_dir);
        }
    }

    Ok(())
}

fn migrate_legacy_keychain() -> Result<(), String> {
    let old = Entry::new(LEGACY_KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| e.to_string())?;
    let secret = match old.get_password() {
        Ok(s) => s,
        Err(keyring::Error::NoEntry) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let new = Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| e.to_string())?;
    match new.get_password() {
        Ok(_) => return Ok(()), // already migrated; leave old as-is for safety
        Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(e.to_string()),
    }
    new.set_password(&secret).map_err(|e| e.to_string())?;
    // Only delete the legacy entry after a successful write to the new one.
    let _ = old.delete_credential();
    eprintln!(
        "ndisc: migrated keychain entry {} -> {}",
        LEGACY_KEYRING_SERVICE, KEYRING_SERVICE
    );
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // The legacy migrations touch the real release data dir + `ndisc`
            // keychain. Skip them entirely in debug builds so `tauri dev`
            // never reads or writes the installed app's data.
            // The source colours the `acquired` tags carry (see set_source_palette).
            load_source_palette(&app.handle());
            if !cfg!(debug_assertions) {
                if let Err(e) = migrate_legacy_data_dir(&app.handle()) {
                    eprintln!("ndisc: data-dir migration error: {}", e);
                }
                if let Err(e) = migrate_legacy_keychain() {
                    eprintln!("ndisc: keychain migration error: {}", e);
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            lyrics_counts,
            whole_mixes,
            list_collections,
            create_collection,
            update_collection,
            delete_collection,
            add_to_collection,
            remove_from_collection,
            release_collections,
            list_publish_locks,
            startup_status,
            set_last_seen_version,
            init_db,
            set_db_path,
            add_release,
            restore_release,
            set_cover_art_url,
            set_release_type,
            set_release_category,
            set_release_country,
            set_release_notes,
            set_release_condition,
            set_release_label,
            set_release_source,
            set_release_sources,
            set_source_palette,
            count_releases_without_source,
            add_release_source,
            set_release_paired,
            set_release_catalog_number,
            set_release_discogs_id,
            set_release_link,
            check_release_link,
            remove_release_link,
            set_first_release_link,
            set_release_disc_total,
            preview_release_tags,
            write_release_tags,
            write_curated_to_files,
            set_release_genres,
            list_distinct_labels,
            list_distinct_sources,
            get_label_overview,
            export_markdown,
            list_releases,
            get_release,
            delete_release,
            merge_releases,
            audit_release_folder,
            resolve_duplicate,
            delete_release_with_files,
            delete_release_ignore_path,
            forget_merged_path,
            trash_ignored_folder,
            clear_missing_ignored_folders,
            list_merged_paths,
            find_duplicate_groups,
            recount_tracks,
            publish_reaction,
            delete_reaction,
            publish_labels,
            get_stats,
            get_library_breakdown,
            scan_directory,
            import_directory,
            scan_discogs_csv,
            import_discogs_csv,
            scan_apple_xml,
            import_apple_xml,
            scan_bandcamp_csv,
            import_bandcamp_csv,
            set_discogs_token,
            get_discogs_token_status,
            clear_discogs_token,
            check_discogs_token,
            enrich_discogs_release,
            enrich_discogs_library,
            physical_releases_missing_pressing,
            extract_embedded_covers,
            tidy_artwork_names,
            rescan_local_covers,
            refresh_release,
            scan_library_changes,
            reconcile_library,
            get_library_root,
            get_library_roots,
            set_library_root,
            get_library_summary,
            decrement_orphaned,
            export_published_manifest,
            write_cover_marks,
            sync_cover_to_disk,
            reconcile_published_covers,
            migrate_covers_to_blossom,
            upload_cover_to_blossom,
            check_local_covers,
            check_label_art,
            load_labels,
            save_labels,
            rename_label,
            match_label_art,
            label_art_file_hash,
            label_art_default,
            plan_labels_fill,
            run_labels_fill,
            write_cover_list,
            save_published_covers_to_disk,
            upload_local_covers,
            mirror_covers_to_blossom,
            migrate_label_art_to_blossom,
            migrate_feed_images_to_blossom,
            upload_feed_image,
            list_release_notes,
            clear_release_notes,
            publish_blossom_servers,
            update_release_path,
            set_cover_art_path,
            assign_release_folders,
            inspect_release_path,
            release_folder_users,
            clear_release_path,
            generate_keypair,
            import_keypair,
            keyring_backend,
            get_npub,
            clear_keypair,
            publish_release,
            publish_ids,
            unpublish_ids,
            unpublish_release,
            reconcile_published,
            audit_relays,
            purge_relay_events,
            audit_published_content,
            queue_for_republish,
            check_relays,
            list_feed_drafts,
            save_feed_draft,
            delete_feed_draft,
            publish_feed_note,
            unpublish_feed_note,
            publish_registry,
            approve_feed_note,
            revoke_approval
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod comment_url {
    use super::*;

    #[test]
    fn lifts_bandcamp_url_from_visit_comment() {
        assert_eq!(
            first_http_url("Visit https://artist.bandcamp.com"),
            Some("https://artist.bandcamp.com".into())
        );
    }

    #[test]
    fn trims_trailing_punctuation() {
        assert_eq!(
            first_http_url("See (https://example.com/album)."),
            Some("https://example.com/album".into())
        );
    }

    #[test]
    fn takes_first_url_when_several() {
        assert_eq!(
            first_http_url("http://a.test and https://b.test"),
            Some("http://a.test".into())
        );
    }

    #[test]
    fn none_when_no_url() {
        assert_eq!(first_http_url("just a plain note"), None);
        assert_eq!(first_http_url(""), None);
        // A bare scheme with no host is rejected (len guard).
        assert_eq!(first_http_url("https://"), None);
    }
}

// ---------------------------------------------------------------------------
// Schema contract test — kind:31237 release event (schema/release.v1.json)
// ---------------------------------------------------------------------------
// Pins `release_event`'s output to the frozen v1 wire contract shared with the
// glmps viewers. A failure here means the emitted event format drifted: that
// is a coordinated v2 bump (add schema/release.v2.json), never a test edit.
#[cfg(test)]
mod disc_collapse {
    use super::*;

    // Build a throwaway multi-disc + flat fixture under the temp dir. Files are
    // empty — is_audio / is_image_ext key on extension only, which is all the
    // collapse logic reads. `tag` makes each test's dir unique (parallel-safe).
    fn fixture(tag: &str) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("ndisc_collapse_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"").unwrap();
        };
        // Multi-disc: Artist/Album/{CD1: 2 flac, CD2: 1 flac + cover.jpg}
        mk("Artist/Album/CD1/01 - a.flac");
        mk("Artist/Album/CD1/02 - b.flac");
        mk("Artist/Album/CD2/01 - c.flac");
        mk("Artist/Album/CD2/cover.jpg");
        // Flat: Artist/Flat (2020)/{2 flac}
        mk("Artist/Flat (2020)/01 - x.flac");
        mk("Artist/Flat (2020)/02 - y.flac");
        root
    }

    #[test]
    fn helpers_span_discs_but_leave_flat_alone() {
        let root = fixture("helpers");
        let album = root.join("Artist/Album");
        let flat = root.join("Artist/Flat (2020)");

        // release_dir: disc folders collapse to the album; flat stays itself.
        assert_eq!(release_dir(&album.join("CD1")), album);
        assert_eq!(release_dir(&album.join("CD2")), album);
        assert_eq!(release_dir(&flat), flat);

        // Union audio across discs; flat unchanged.
        assert_eq!(gather_release_audio(&album).len(), 3);
        assert_eq!(gather_release_audio(&flat).len(), 2);

        // Disc-aware media count (audio, video).
        assert_eq!(count_media_in_dir(&album.to_string_lossy()), Some((3, 0)));
        assert_eq!(count_media_in_dir(&flat.to_string_lossy()), Some((2, 0)));

        // Cover found inside a disc subfolder.
        assert!(find_cover_deep(&album).is_some());

        assert_eq!(disc_subdirs(&album).len(), 2);
        assert_eq!(disc_subdirs(&flat).len(), 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_grouping_collapses_and_flat_untouched() {
        // Reproduce import_directory's grouping + collapse re-key and assert the
        // resulting release buckets.
        let root = fixture("grouping");
        let mut by_dir: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for entry in WalkDir::new(&root).into_iter().filter_map(|e| e.ok()) {
            if entry.file_type().is_file() && is_audio(entry.path()) {
                if let Some(parent) = entry.path().parent() {
                    by_dir
                        .entry(parent.to_path_buf())
                        .or_default()
                        .push(entry.into_path());
                }
            }
        }
        let mut collapsed: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for (dir, files) in by_dir {
            collapsed.entry(release_dir(&dir)).or_default().extend(files);
        }
        let album = root.join("Artist/Album");
        let flat = root.join("Artist/Flat (2020)");
        assert_eq!(collapsed.get(&album).map(|v| v.len()), Some(3));
        assert_eq!(collapsed.get(&flat).map(|v| v.len()), Some(2));
        assert!(!collapsed.contains_key(&album.join("CD1")));
        assert!(!collapsed.contains_key(&album.join("CD2")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn write_derives_discnumber_per_disc_folder() {
        let root = fixture("discnum");
        let album = root.join("Artist/Album");
        // Blanket disc_number "9" must be overridden by the per-disc folder.
        let edits = TagEdits {
            album: None,
            artist: None,
            year: None,
            label: None,
            disc_number: Some("9".into()),
            disc_total: Some("2".into()),
        };
        let dn = |items: &[(&'static str, ItemKey, String)]| {
            items
                .iter()
                .find(|(f, _, _)| *f == "discNumber")
                .map(|(_, _, v)| v.clone())
        };
        assert_eq!(dn(&edit_items_for(&edits, &album.join("CD1/01 - a.flac"))), Some("1".into()));
        assert_eq!(dn(&edit_items_for(&edits, &album.join("CD2/01 - c.flac"))), Some("2".into()));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod schema_v1 {
    use super::*;

    // A release with every optional column null.
    fn base_release() -> Release {
        Release {
            id: Some(42),
            artist: "Aphex Twin".into(),
            title: "Selected Ambient Works 85-92".into(),
            year: None,
            medium: None,
            format: None,
            label: None,
            catalog_number: None,
            country: None,
            condition: None,
            notes: None,
            source: None,
            file_path: None,
            cover_art_path: None,
            cover_art_url: None,
            discogs_id: None,
            bandcamp_id: None,
            musicbrainz_release_id: None,
            release_type: None,
            category: None,
            genre_primary: None,
            genre_secondary: None,
            genre_tertiary: None,
            genre_quaternary: None,
            genre_quinary: None,
            last_published_at: None,
            last_published_naddr: None,
            publish_state: None,
            last_published_event_id: None,
            added_at: None,
            updated_at: None,
            track_count: None,
            track_total: None,
            disc_total: None,
            video_count: None,
            source_label: None,
            source_labels: Vec::new(),
            more_links: Vec::new(),
            paired_override: None,
        }
    }

    fn tag_names(ev: &Event) -> Vec<String> {
        let mut names: Vec<String> = ev
            .tags
            .iter()
            .filter_map(|t| t.as_slice().first().cloned())
            .collect();
        names.sort();
        names
    }

    fn i_tags(ev: &Event) -> Vec<String> {
        ev.tags
            .iter()
            .filter_map(|t| {
                let s = t.as_slice();
                if s.len() >= 2 && s[0] == "i" {
                    Some(s[1].clone())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn kind_is_frozen_at_31237() {
        assert_eq!(KIND_RELEASE, 31237);
        let ev = release_event(&Keys::generate(), &base_release()).unwrap();
        assert_eq!(ev.kind, Kind::Custom(KIND_RELEASE));
    }

    #[test]
    fn d_tag_uses_frozen_disco_vault_prefix() {
        let ev = release_event(&Keys::generate(), &base_release()).unwrap();
        assert_eq!(tag_value(&ev, "d"), Some("disco-vault:42"));
    }

    #[test]
    fn minimal_release_emits_only_guaranteed_tags() {
        // Every optional column null -> only d/title/artist. Notably NO
        // `medium` tag: consumers must require only `d` structurally.
        let ev = release_event(&Keys::generate(), &base_release()).unwrap();
        assert_eq!(tag_names(&ev), vec!["artist", "d", "title"]);
        assert_eq!(tag_value(&ev, "medium"), None);
        assert_eq!(ev.content, "");
    }

    #[test]
    fn full_release_emits_every_tag_with_pinned_names() {
        let r = Release {
            year: Some(1992),
            medium: Some("digital".into()),
            format: Some("FLAC".into()),
            label: Some("Apollo".into()),
            catalog_number: Some("AMB3922".into()),
            country: Some("UK".into()),
            condition: Some("Near Mint (NM or M-)".into()),
            notes: Some("First three albums, remastered.".into()),
            source: Some("https://www.discogs.com/release/12345".into()),
            cover_art_url: Some("https://i.nostr.build/example.jpg".into()),
            discogs_id: Some(12345),
            bandcamp_id: Some("0000-aphex-saw8592".into()),
            release_type: Some("music".into()),
            category: Some("album".into()),
            ..base_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();

        assert_eq!(ev.content, "First three albums, remastered.");
        assert_eq!(tag_value(&ev, "d"), Some("disco-vault:42"));
        assert_eq!(tag_value(&ev, "title"), Some("Selected Ambient Works 85-92"));
        assert_eq!(tag_value(&ev, "artist"), Some("Aphex Twin"));
        assert_eq!(tag_value(&ev, "type"), Some("music"));
        assert_eq!(tag_value(&ev, "category"), Some("album"));
        assert_eq!(tag_value(&ev, "medium"), Some("digital"));
        assert_eq!(tag_value(&ev, "format"), Some("FLAC"));
        assert_eq!(tag_value(&ev, "year"), Some("1992"));
        assert_eq!(tag_value(&ev, "label"), Some("Apollo"));
        assert_eq!(tag_value(&ev, "catalog"), Some("AMB3922"));
        assert_eq!(tag_value(&ev, "country"), Some("UK"));
        assert_eq!(tag_value(&ev, "condition"), Some("Near Mint (NM or M-)"));
        assert_eq!(
            tag_value(&ev, "source"),
            Some("https://www.discogs.com/release/12345"),
        );
        assert_eq!(
            tag_value(&ev, "image"),
            Some("https://i.nostr.build/example.jpg"),
        );

        // `i` carries the discogs external ID (NIP-73). bandcamp_id is
        // local-only and intentionally never emitted — assert its absence.
        let ids = i_tags(&ev);
        assert!(ids.contains(&"discogs:release:12345".to_string()));
        assert!(!ids.iter().any(|s| s.starts_with("musicbrainz:")));
        assert!(!ids.iter().any(|s| s.starts_with("bandcamp:")));
    }

    #[test]
    fn musicbrainz_release_id_emits_a_second_i_tag() {
        let r = Release {
            discogs_id: Some(1512644),
            musicbrainz_release_id: Some("69b0805a-0c4b-4047-8bdb-fb55824f0213".into()),
            ..base_release()
        };
        let ids = i_tags(&release_event(&Keys::generate(), &r).unwrap());
        assert_eq!(
            ids,
            vec![
                "discogs:release:1512644".to_string(),
                "musicbrainz:release:69b0805a-0c4b-4047-8bdb-fb55824f0213".to_string(),
            ]
        );
        // A malformed stored value is never emitted.
        let bad = Release { musicbrainz_release_id: Some("nope".into()), ..base_release() };
        assert!(i_tags(&release_event(&Keys::generate(), &bad).unwrap()).is_empty());
    }

    #[test]
    fn source_tag_is_omitted_when_not_an_http_url() {
        let r = Release {
            source: Some("not-a-url".into()),
            ..base_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(tag_value(&ev, "source"), None);
    }

    // v2 minimal must be byte-equivalent to v1 minimal: a release with no
    // genre slots set emits the same tag set as v1 with the same fields
    // empty. This is the additive-rule guarantee.
    #[test]
    fn v2_minimal_is_indistinguishable_from_v1_minimal() {
        let ev = release_event(&Keys::generate(), &base_release()).unwrap();
        assert_eq!(tag_names(&ev), vec!["artist", "d", "title"]);
        // No genre tag when all three slots are None.
        assert!(
            ev.tags
                .iter()
                .filter(|t| t.as_slice().first().map(|s| s.as_str()) == Some("genre"))
                .count()
                == 0
        );
    }
}

// ---------------------------------------------------------------------------
// Schema contract test — kind:31237 release event v2 (schema/release.v2.json)
// ---------------------------------------------------------------------------
// Pins release_event()'s v2-specific output to the v2 wire contract shared
// with the glmps viewers. v2 is additive over v1: the only new tag is
// `genre` (0-3 repeatable, ordered). A failure here means v2 emission has
// drifted: that is a coordinated v3 bump, never a test edit.
//
// schema_v1 above still covers the no-genre case as the historic fixture;
// the two modules together cover the rollout window.
#[cfg(test)]
mod schema_v2 {
    use super::*;

    fn base_v2_release() -> Release {
        Release {
            id: Some(42),
            artist: "Aphex Twin".into(),
            title: "Selected Ambient Works 85-92".into(),
            year: None,
            medium: None,
            format: None,
            label: None,
            catalog_number: None,
            country: None,
            condition: None,
            notes: None,
            source: None,
            file_path: None,
            cover_art_path: None,
            cover_art_url: None,
            discogs_id: None,
            bandcamp_id: None,
            musicbrainz_release_id: None,
            release_type: None,
            category: None,
            genre_primary: None,
            genre_secondary: None,
            genre_tertiary: None,
            genre_quaternary: None,
            genre_quinary: None,
            last_published_at: None,
            last_published_naddr: None,
            publish_state: None,
            last_published_event_id: None,
            added_at: None,
            updated_at: None,
            track_count: None,
            track_total: None,
            disc_total: None,
            video_count: None,
            source_label: None,
            source_labels: Vec::new(),
            more_links: Vec::new(),
            paired_override: None,
        }
    }

    fn genre_tags(ev: &Event) -> Vec<String> {
        ev.tags
            .iter()
            .filter_map(|t| {
                let s = t.as_slice();
                if s.len() >= 2 && s[0] == "genre" {
                    Some(s[1].clone())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn one_slot_emits_one_genre_tag() {
        let r = Release {
            genre_primary: Some("techno".into()),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(genre_tags(&ev), vec!["techno"]);
    }

    #[test]
    fn three_slots_emit_three_genre_tags_in_order() {
        let r = Release {
            genre_primary: Some("techno".into()),
            genre_secondary: Some("dub".into()),
            genre_tertiary: Some("downtempo".into()),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        // Order is the priority order — must match field order exactly.
        assert_eq!(
            genre_tags(&ev),
            vec!["techno", "dub", "downtempo"]
        );
    }

    #[test]
    fn five_slots_emit_five_genre_tags_in_order() {
        // 2026-11: slotCap raised 3 → 5.
        let r = Release {
            genre_primary: Some("techno".into()),
            genre_secondary: Some("dub".into()),
            genre_tertiary: Some("downtempo".into()),
            genre_quaternary: Some("minimal".into()),
            genre_quinary: Some("abstract".into()),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(
            genre_tags(&ev),
            vec!["techno", "dub", "downtempo", "minimal", "abstract"]
        );
    }

    fn tracks_tag(ev: &Event) -> Option<String> {
        ev.tags.iter().find_map(|t| {
            let s = t.as_slice();
            (s.len() >= 2 && s[0] == "tracks").then(|| s[1].clone())
        })
    }

    // v2 additive: expected total tracks. Optional — present only when known.
    #[test]
    fn tracks_tag_emitted_when_total_known() {
        let r = Release {
            track_total: Some(12),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(tracks_tag(&ev), Some("12".into()));
    }

    #[test]
    fn tracks_tag_omitted_when_total_unknown() {
        let ev = release_event(&Keys::generate(), &base_v2_release()).unwrap();
        assert_eq!(tracks_tag(&ev), None);
    }

    fn discs_tag(ev: &Event) -> Option<String> {
        ev.tags.iter().find_map(|t| {
            let s = t.as_slice();
            (s.len() >= 2 && s[0] == "discs").then(|| s[1].clone())
        })
    }

    // v2 additive: total disc count. Optional — emitted only when > 0.
    #[test]
    fn discs_tag_emitted_when_disc_total_known() {
        let r = Release {
            disc_total: Some(32),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(discs_tag(&ev), Some("32".into()));
    }

    #[test]
    fn discs_tag_omitted_when_disc_total_absent_or_zero() {
        let ev = release_event(&Keys::generate(), &base_v2_release()).unwrap();
        assert_eq!(discs_tag(&ev), None);
        let zero = Release {
            disc_total: Some(0),
            ..base_v2_release()
        };
        let ev0 = release_event(&Keys::generate(), &zero).unwrap();
        assert_eq!(discs_tag(&ev0), None);
    }

    #[test]
    fn two_slots_emit_two_genre_tags_in_order() {
        let r = Release {
            genre_primary: Some("electronic".into()),
            genre_secondary: Some("jazz".into()),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(genre_tags(&ev), vec!["electronic", "jazz"]);
    }

    #[test]
    fn atomic_hyphen_slug_emitted_verbatim() {
        // `hip-hop` is a single atomic slug whose name contains a hyphen — it
        // is NOT a compound pair and must emit verbatim on the wire (the slash
        // render rule is scoped to the four retired pairs only).
        let r = Release {
            genre_primary: Some("hip-hop".into()),
            ..base_v2_release()
        };
        let ev = release_event(&Keys::generate(), &r).unwrap();
        assert_eq!(genre_tags(&ev), vec!["hip-hop"]);
    }

    #[test]
    fn deprecated_compound_pairs_rejected_by_validator() {
        // The 2026-06 restructure retired the four compound slash-pairs; they
        // must never validate for a new write (split/collapsed into atomic
        // slugs). They remain valid for legacy *reads* in consumers only.
        for slug in ["classical-folk", "dnb-jungle", "drone-noise", "footwork-trap"] {
            let slots = [Some(slug.to_string()), None, None, None, None];
            assert!(
                validate_genre_slots(&slots).is_err(),
                "deprecated pair '{}' must be rejected by the emitter validator",
                slug
            );
        }
    }

    #[test]
    fn every_emitted_tag_is_declared_in_the_contract_acquired_included() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../schema/release.v2.json")).unwrap();
        let declared = v["kinds"]["release"]["tags"].as_object().unwrap();
        let mut r = base_v2_release();
        r.year = Some(1992);
        r.label = Some("Apollo".into());
        r.source = Some("https://www.discogs.com/release/12345".into());
        r.genre_primary = Some("ambient".into());
        r.track_total = Some(12);
        r.source_labels = vec!["Bandcamp".into(), "Apple Music (partial)".into()];
        r.source_label = Some("Bandcamp".into());
        let (tags, _) = release_wire_form(&r).unwrap();
        let mut saw_acquired = 0;
        for t in &tags {
            let name = t.as_slice()[0].as_str();
            assert!(declared.contains_key(name), "emitted tag `{name}` is not in release.v2.json");
            if name == "acquired" {
                saw_acquired += 1;
                let parts = t.as_slice();
                assert!(parts.len() == 3 || (parts.len() == 4 && parts[3] == "partial"));
            }
        }
        assert_eq!(saw_acquired, 2);
    }

    #[test]
    fn genre_lists_match_the_contract() {
        // The emitter's slug lists must equal release.v2.json `genreSlugs`,
        // group by group, so a contract change can't land half-applied.
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../schema/release.v2.json")).unwrap();
        let g = &v["genreSlugs"];
        for (key, list) in [
            ("electronicDance", GENRE_ELECTRONIC_DANCE),
            ("otherGenres", GENRE_OTHER),
            ("combining", GENRE_COMBINING),
        ] {
            let mut want: Vec<String> = g[key]
                .as_array()
                .unwrap_or_else(|| panic!("genreSlugs.{key} missing"))
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            let mut have: Vec<String> = list.iter().map(|x| x.to_string()).collect();
            want.sort();
            have.sort();
            assert_eq!(have, want, "genre group {key} differs from the contract");
        }
        assert_eq!(
            GENRE_ELECTRONIC_DANCE.len() + GENRE_OTHER.len() + GENRE_COMBINING.len(),
            74
        );
    }

    #[test]
    fn restructure_atomic_slugs_accepted_by_validator() {
        // The atomic slugs the pairs split/collapsed into, plus a sampling of
        // the other slugs added in the restructure, must all validate.
        for slug in [
            "classical", "folk", "dnb", "jungle", "noise", "footwork", "blues",
            "latin", "metal", "spoken", "rnb", "soul", "boom-bap", "lo-fi",
            "conscious", "trance", "trap", "disco", "garage", "turntablism",
            // 2026-11 round
            "abstract", "minimal", "world",
            // 2026-11b round (a sampling)
            "contemporary", "gothic", "krautrock", "trip-hop", "bossa-nova",
            "easy-listening", "post", "proto", "bleep", "alternative",
        ] {
            let slots = [Some(slug.to_string()), None, None, None, None];
            assert!(
                validate_genre_slots(&slots).is_ok(),
                "active slug '{}' must be accepted by the emitter validator",
                slug
            );
        }
    }

    // --- 2026-06 restructure DB slot remap ---------------------------------

    fn slot(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn remap_collapses_pair_to_single_atomic() {
        // drone-noise → noise, footwork-trap → footwork (1:1 collapses).
        assert_eq!(
            remap_restructured_genre_slots([slot("drone-noise"), None, None]),
            [slot("noise"), None, None]
        );
        assert_eq!(
            remap_restructured_genre_slots([slot("footwork-trap"), None, None]),
            [slot("footwork"), None, None]
        );
    }

    #[test]
    fn remap_splits_pair_into_two_atomics_when_room() {
        // classical-folk alone → classical + folk across the first two slots.
        assert_eq!(
            remap_restructured_genre_slots([slot("classical-folk"), None, None]),
            [slot("classical"), slot("folk"), None]
        );
        // dnb-jungle in slot 0 with another genre in slot 1 → dnb, jungle, x.
        assert_eq!(
            remap_restructured_genre_slots([slot("dnb-jungle"), slot("techno"), None]),
            [slot("dnb"), slot("jungle"), slot("techno")]
        );
    }

    #[test]
    fn remap_split_overflow_drops_the_overflow() {
        // classical-folk + two more = would be 4 slugs; capped to 3 dense.
        assert_eq!(
            remap_restructured_genre_slots([
                slot("classical-folk"),
                slot("ambient"),
                slot("techno"),
            ]),
            [slot("classical"), slot("folk"), slot("ambient")]
        );
    }

    #[test]
    fn remap_dedupes_when_split_atomic_already_present() {
        // dnb-jungle then dnb → dnb + jungle (no duplicate dnb).
        assert_eq!(
            remap_restructured_genre_slots([slot("dnb-jungle"), slot("dnb"), None]),
            [slot("dnb"), slot("jungle"), None]
        );
    }

    #[test]
    fn remap_leaves_active_slugs_untouched() {
        assert_eq!(
            remap_restructured_genre_slots([slot("hip-hop"), slot("jazz"), None]),
            [slot("hip-hop"), slot("jazz"), None]
        );
        assert_eq!(remap_restructured_genre_slots([None, None, None]), [None, None, None]);
    }

    #[test]
    fn house_order_is_electronic_then_genres_then_combining() {
        let s = |v: &[&str]| -> Vec<Option<String>> {
            v.iter().map(|x| if x.is_empty() { None } else { Some(x.to_string()) }).collect()
        };
        // Moved to the front; the rest keep their order; length kept.
        assert_eq!(
            house_genre_order(s(&["downtempo", "dub", "electronic", "", ""])),
            s(&["electronic", "downtempo", "dub", "", ""])
        );
        // Already first, absent, or empty: unchanged.
        assert_eq!(
            house_genre_order(s(&["electronic", "techno"])),
            s(&["electronic", "techno"])
        );
        assert_eq!(
            house_genre_order(s(&["hip-hop", "turntablism", ""])),
            s(&["hip-hop", "turntablism", ""])
        );
        assert_eq!(house_genre_order(s(&["", ""])), s(&["", ""]));
        // A full set of five: reordered, nothing dropped.
        assert_eq!(
            house_genre_order(s(&["jazz", "funk", "soul", "dub", "electronic"])),
            s(&["electronic", "jazz", "funk", "soul", "dub"])
        );
        // Combining forms go after the genres, each band keeping its order.
        assert_eq!(
            house_genre_order(s(&["dub", "reggae"])),
            s(&["reggae", "dub"])
        );
        assert_eq!(
            house_genre_order(s(&["minimal", "acid", "electronic", "techno", "house"])),
            s(&["electronic", "techno", "house", "minimal", "acid"])
        );
        assert_eq!(
            house_genre_order(s(&["contemporary", "classical", "minimal", ""])),
            s(&["classical", "contemporary", "minimal", ""])
        );
        // Only combining forms: unchanged.
        assert_eq!(house_genre_order(s(&["dub", "abstract"])), s(&["dub", "abstract"]));
    }

    #[test]
    fn validate_genre_slots_accepts_five_and_rejects_six() {
        let five: Vec<Option<String>> = ["techno", "dub", "minimal", "abstract", "world"]
            .iter()
            .map(|s| Some(s.to_string()))
            .collect();
        assert!(validate_genre_slots(&five).is_ok());
        let mut six = five.clone();
        six.push(Some("house".into()));
        assert!(validate_genre_slots(&six).is_err());
    }

    #[test]
    fn validate_genre_slots_accepts_zero_slots() {
        let slots = [None, None, None, None, None];
        assert!(validate_genre_slots(&slots).is_ok());
    }

    #[test]
    fn validate_genre_slots_accepts_primary_only() {
        let slots = [Some("techno".into()), None, None, None, None];
        assert!(validate_genre_slots(&slots).is_ok());
    }

    #[test]
    fn validate_genre_slots_accepts_three_distinct() {
        let slots = [
            Some("techno".into()),
            Some("dub".into()),
            Some("downtempo".into()),
        ];
        assert!(validate_genre_slots(&slots).is_ok());
    }

    #[test]
    fn validate_genre_slots_rejects_unknown_slug() {
        let slots = [Some("hyperpop".into()), None, None];
        assert!(validate_genre_slots(&slots).is_err());
    }

    #[test]
    fn validate_genre_slots_rejects_duplicate() {
        let slots = [
            Some("techno".into()),
            Some("techno".into()),
            None,
        ];
        assert!(validate_genre_slots(&slots).is_err());
    }

    #[test]
    fn validate_genre_slots_rejects_renamed_2026_06b() {
        // poetry → spoken, spiritual → conscious: the old slugs are retired to
        // `deprecated` and must NOT be emittable (valid on read only).
        for old in ["poetry", "spiritual"] {
            let slots = [Some(old.to_string()), None, None];
            assert!(
                validate_genre_slots(&slots).is_err(),
                "retired slug '{}' must be rejected by the emitter validator",
                old
            );
        }
    }

    #[test]
    fn validate_genre_slots_accepts_electronic_plus_sub() {
        // v2.1: pure peers — `electronic` + `techno` is allowed; meaning
        // composes by stacking slugs.
        let slots = [
            Some("electronic".into()),
            Some("techno".into()),
            None,
        ];
        assert!(validate_genre_slots(&slots).is_ok());
    }

    #[test]
    fn validate_genre_slots_rejects_hole_at_slot_0() {
        let slots = [None, Some("techno".into()), None];
        assert!(validate_genre_slots(&slots).is_err());
    }

    #[test]
    fn validate_genre_slots_rejects_hole_at_slot_1() {
        let slots = [
            Some("techno".into()),
            None,
            Some("jazz".into()),
        ];
        assert!(validate_genre_slots(&slots).is_err());
    }

    #[test]
    fn validate_genre_slots_accepts_cross_family_pair() {
        // techno (electronic sub) + jazz (different main) — peers.
        let slots = [
            Some("techno".into()),
            Some("jazz".into()),
            None,
        ];
        assert!(validate_genre_slots(&slots).is_ok());
    }
}

// ---------------------------------------------------------------------------
// Schema contract test — kind:31239 feed note v1 (schema/feed.v1.json)
// ---------------------------------------------------------------------------
// Pins feed_event()'s output to the feed.v1 wire contract shared with the
// glmps + ndisc.view viewers (lib/feed.ts). A failure here means the emitter
// drifted from the contract: that is a coordinated feed.v2 bump, never a test
// edit. The kind is 31239 — its own kind, NOT 31238 (labels.v1).
#[cfg(test)]
mod schema_feed_v1 {
    use super::*;

    fn base_draft() -> FeedDraft {
        FeedDraft {
            id: Some(7),
            title: None,
            body: None,
            release_ref: None,
            images: vec![],
            links: vec![],
            topics: vec![],
            published_at: Some(1_700_000_000),
            last_published_at: None,
            last_published_event: None,
            created_at: None,
            updated_at: None,
        }
    }

    fn tag1(ev: &Event, name: &str) -> Option<String> {
        ev.tags.iter().find_map(|t| {
            let s = t.as_slice();
            (s.len() >= 2 && s[0] == name).then(|| s[1].clone())
        })
    }
    fn tag_all(ev: &Event, name: &str) -> Vec<String> {
        ev.tags
            .iter()
            .filter_map(|t| {
                let s = t.as_slice();
                (s.len() >= 2 && s[0] == name).then(|| s[1].clone())
            })
            .collect()
    }

    #[test]
    fn kind_is_31239_not_31238() {
        let ev = feed_event(&Keys::generate(), &base_draft()).unwrap();
        assert_eq!(u16::from(ev.kind), 31239);
        assert_ne!(u16::from(ev.kind), KIND_LABELS);
    }

    #[test]
    fn d_tag_is_glmps_id() {
        let ev = feed_event(&Keys::generate(), &base_draft()).unwrap();
        assert_eq!(tag1(&ev, "d"), Some("glmps:7".into()));
    }

    #[test]
    fn body_is_content_and_published_at_emitted() {
        let d = FeedDraft {
            body: Some("a few words".into()),
            ..base_draft()
        };
        let ev = feed_event(&Keys::generate(), &d).unwrap();
        assert_eq!(ev.content, "a few words");
        assert_eq!(tag1(&ev, "published_at"), Some("1700000000".into()));
    }

    #[test]
    fn release_reference_is_an_a_tag() {
        let d = FeedDraft {
            release_ref: Some("31237:abc:disco-vault:314".into()),
            ..base_draft()
        };
        let ev = feed_event(&Keys::generate(), &d).unwrap();
        assert_eq!(tag1(&ev, "a"), Some("31237:abc:disco-vault:314".into()));
    }

    #[test]
    fn standalone_note_has_no_a_tag() {
        let ev = feed_event(&Keys::generate(), &base_draft()).unwrap();
        assert_eq!(tag1(&ev, "a"), None);
    }

    #[test]
    fn images_links_topics_are_repeatable_and_topics_lowercased() {
        let d = FeedDraft {
            images: vec!["https://img/1.jpg".into(), "https://img/2.jpg".into()],
            links: vec!["https://label/x".into()],
            topics: vec!["Shoegaze".into(), "Reissue".into()],
            ..base_draft()
        };
        let ev = feed_event(&Keys::generate(), &d).unwrap();
        assert_eq!(tag_all(&ev, "image"), vec!["https://img/1.jpg", "https://img/2.jpg"]);
        assert_eq!(tag_all(&ev, "r"), vec!["https://label/x"]);
        assert_eq!(tag_all(&ev, "t"), vec!["shoegaze", "reissue"]);
    }

    #[test]
    fn alt_falls_back_to_title_then_body() {
        let titled = FeedDraft {
            title: Some("A headline".into()),
            body: Some("the body".into()),
            ..base_draft()
        };
        assert_eq!(
            tag1(&feed_event(&Keys::generate(), &titled).unwrap(), "alt"),
            Some("A headline".into())
        );
        let untitled = FeedDraft {
            body: Some("body becomes alt".into()),
            ..base_draft()
        };
        assert_eq!(
            tag1(&feed_event(&Keys::generate(), &untitled).unwrap(), "alt"),
            Some("body becomes alt".into())
        );
    }

    // Curation events (Phase 5) — registry (30000) + sign-off (4550).

    #[test]
    fn registry_is_30000_with_fixed_d_and_p_tags() {
        let ev = registry_event(
            &Keys::generate(),
            &["aa".repeat(32), "bb".repeat(32)],
        )
        .unwrap();
        assert_eq!(u16::from(ev.kind), 30000);
        assert_eq!(tag1(&ev, "d"), Some("glmps:contributors".into()));
        assert_eq!(tag_all(&ev, "p"), vec!["aa".repeat(32), "bb".repeat(32)]);
    }

    #[test]
    fn empty_registry_has_no_p_tags() {
        let ev = registry_event(&Keys::generate(), &[]).unwrap();
        assert_eq!(u16::from(ev.kind), 30000);
        assert!(tag_all(&ev, "p").is_empty());
    }

    #[test]
    fn approval_is_4550_with_a_e_p_k_tags() {
        let addr = "31239:cc00112233445566778899aabbccddeeff00112233445566778899aabbccddee:glmps:5";
        let note_id = "ff".repeat(32);
        let author = "dd".repeat(32);
        let ev = approval_event(&Keys::generate(), addr, &note_id, &author).unwrap();
        assert_eq!(u16::from(ev.kind), 4550);
        assert_eq!(tag1(&ev, "a"), Some(addr.into()));
        assert_eq!(tag1(&ev, "e"), Some(note_id));
        assert_eq!(tag1(&ev, "p"), Some(author));
        // k references the approved kind — the feed note kind, 31239.
        assert_eq!(tag1(&ev, "k"), Some("31239".into()));
    }
}

#[cfg(test)]
mod discogs_enrich {
    use super::*;

    fn parse(json: &str) -> DiscogsRelease {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn counts_plain_tracklist_and_single_disc() {
        let rel = parse(
            r#"{
              "formats": [{"name":"Vinyl","qty":"1","descriptions":["LP","Album"]}],
              "tracklist": [
                {"position":"A1","type_":"track","title":"One"},
                {"position":"A2","type_":"track","title":"Two"},
                {"position":"B1","type_":"track","title":"Three"}
              ]
            }"#,
        );
        let (tt, dt) = counts_from(&rel);
        assert_eq!(tt, Some(3));
        assert_eq!(dt, Some(1));
    }

    #[test]
    fn headings_are_not_counted_as_tracks() {
        let rel = parse(
            r#"{
              "formats": [{"qty":"1"}],
              "tracklist": [
                {"position":"","type_":"heading","title":"Side A"},
                {"position":"A1","type_":"track","title":"One"},
                {"position":"","type_":"heading","title":"Side B"},
                {"position":"B1","type_":"track","title":"Two"}
              ]
            }"#,
        );
        assert_eq!(counts_from(&rel).0, Some(2));
    }

    #[test]
    fn index_track_counts_its_subtracks() {
        let rel = parse(
            r#"{
              "formats": [{"qty":"1"}],
              "tracklist": [
                {"position":"A","type_":"index","title":"Medley","sub_tracks":[
                  {"position":"","type_":"track","title":"a"},
                  {"position":"","type_":"track","title":"b"}
                ]},
                {"position":"B","type_":"track","title":"Solo"}
              ]
            }"#,
        );
        // 2 sub-tracks + 1 plain = 3.
        assert_eq!(counts_from(&rel).0, Some(3));
    }

    fn tracks_at(positions: &[&str]) -> Option<i64> {
        let rows: Vec<String> = positions
            .iter()
            .map(|p| format!(r#"{{"position":"{p}","type_":"track","title":"t"}}"#))
            .collect();
        counts_from(&parse(&format!(r#"{{"formats":[{{"qty":"1"}}],"tracklist":[{}]}}"#, rows.join(",")))).0
    }

    #[test]
    fn lettered_parts_are_one_track() {
        // Blech II: Blechsdöttir (Discogs 3623) — 30 rows on a 23-track CD.
        let blech = [
            "1a", "1b", "2a", "2b", "3", "4", "5", "6", "7", "8a", "8b", "9", "10", "11", "12",
            "13a", "13b", "13c", "14a", "14b", "15", "16a", "16b", "17", "18", "19", "20", "21",
            "22", "23",
        ];
        assert_eq!(blech.len(), 30);
        assert_eq!(tracks_at(&blech), Some(23));
        // A row for the track itself, then its parts.
        assert_eq!(tracks_at(&["1", "2", "2a", "2b", "3"]), Some(3));
        // Two discs, each with a split track 1.
        assert_eq!(tracks_at(&["1-1a", "1-1b", "1-2", "2-1a", "2-1b"]), Some(3));
        assert_eq!(tracks_at(&["1", "2a", "2b", "1", "2a", "2b"]), Some(4));
    }

    #[test]
    fn dotted_parts_are_one_track() {
        // The Future Sound of London, Dead Cities — 14 rows on a 13-track CD.
        let dead_cities = [
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13.1", "13.2",
        ];
        assert_eq!(tracks_at(&dead_cities), Some(13));
        // Hallucinogen, Twisted — a dot and a letter.
        let twisted = ["1", "2", "3", "4", "5", "6", "7", "8.a", "8.b", "8.c"];
        assert_eq!(tracks_at(&twisted), Some(8));
        assert_eq!(tracks_at(&["1", "2", "3", "3.1", "3.2", "4", "5"]), Some(5));
        assert_eq!(tracks_at(&["1a", "1b", "2", "3", "4", "5.1", "5.2"]), Some(5));
    }

    #[test]
    fn dotted_disc_and_track_numbers_all_count() {
        assert_eq!(tracks_at(&["1.1", "1.2", "1.3", "2.1", "2.2"]), Some(5));
        // The same with a few rows of another kind, such as a DVD.
        assert_eq!(tracks_at(&["1.1", "1.2", "2.1", "2.2", "DVD1", "DVD2"]), Some(6));
        // Padded numbers are never parts, however few there are.
        assert_eq!(tracks_at(&["1", "2", "3", "4", "5", "2.01", "2.02"]), Some(7));
    }

    #[test]
    fn padded_disc_and_track_numbers_count_past_nine() {
        // X-Mix, The DVD Collection: three mixes to a DVD, 1.01 to 1.12 and on.
        let dvd = |mixes: &[usize]| {
            let rows: Vec<String> = mixes
                .iter()
                .enumerate()
                .flat_map(|(m, &n)| (1..=n).map(move |t| format!("{}.{t:02}", m + 1)))
                .collect();
            tracks_at(&rows.iter().map(String::as_str).collect::<Vec<_>>())
        };
        assert_eq!(dvd(&[15, 15, 17]), Some(47)); // Part I
        assert_eq!(dvd(&[12, 12, 12]), Some(36)); // Parts II and III
        assert_eq!(dvd(&[10]), Some(10));
        // Lettered parts still fold in such a listing.
        assert_eq!(tracks_at(&["1.01", "1.02a", "1.02b", "1.10", "1.11"]), Some(4));
    }

    #[test]
    fn lettered_parts_under_an_index_are_one_track() {
        let rel = parse(
            r#"{"formats":[{"qty":"1"}],"tracklist":[
                {"position":"1","type_":"track","title":"One"},
                {"position":"","type_":"index","title":"Two","sub_tracks":[
                  {"position":"2a","type_":"track","title":"a"},
                  {"position":"2b","type_":"track","title":"b"}
                ]}
            ]}"#,
        );
        assert_eq!(counts_from(&rel).0, Some(2));
    }

    #[test]
    fn sides_are_not_lettered_parts() {
        assert_eq!(tracks_at(&["A1", "A2", "B1", "B2"]), Some(4));
        assert_eq!(tracks_at(&["A", "B"]), Some(2));
        assert_eq!(tracks_at(&["1A", "1B", "2A", "2B"]), Some(4));
        assert_eq!(tracks_at(&["1a", "1b", "2a", "2b"]), Some(4));
        assert_eq!(tracks_at(&["", "", ""]), Some(3));
    }

    #[test]
    fn index_track_without_subtracks_counts_one() {
        let rel = parse(
            r#"{"formats":[{"qty":"1"}],"tracklist":[
                {"position":"A","type_":"index","title":"Suite"}
            ]}"#,
        );
        assert_eq!(counts_from(&rel).0, Some(1));
    }

    #[test]
    fn typeless_positioned_rows_count_as_tracks() {
        // Older Discogs entries omit type_ entirely.
        let rel = parse(
            r#"{"formats":[{"qty":"1"}],"tracklist":[
                {"position":"1","title":"One"},
                {"position":"2","title":"Two"}
            ]}"#,
        );
        assert_eq!(counts_from(&rel).0, Some(2));
    }

    #[test]
    fn disc_total_sums_format_quantities() {
        let rel = parse(
            r#"{"tracklist":[],"formats":[
                {"name":"Vinyl","qty":"2"},
                {"name":"Vinyl","qty":"1"}
            ]}"#,
        );
        // 2×LP + bonus 7" = 3 discs; empty tracklist → no track_total.
        let (tt, dt) = counts_from(&rel);
        assert_eq!(dt, Some(3));
        assert_eq!(tt, None);
    }

    #[test]
    fn missing_qty_on_physical_format_floors_to_one() {
        let rel = parse(r#"{"tracklist":[],"formats":[{"name":"CD"}]}"#);
        assert_eq!(counts_from(&rel).1, Some(1));
    }

    #[test]
    fn enrichment_extracts_label_catalog_country_category() {
        let rel = parse(
            r#"{
                "country":"UK",
                "labels":[{"name":"Warp Records","catno":"WARPCD21"}],
                "formats":[{"name":"CD","qty":"1","descriptions":["Album"]}],
                "tracklist":[{"position":"1","type_":"track"}]
            }"#,
        );
        let e = enrichment_from(&rel);
        assert_eq!(e.country.as_deref(), Some("UK"));
        assert_eq!(e.label.as_deref(), Some("Warp Records"));
        assert_eq!(e.catalog.as_deref(), Some("WARPCD21"));
        assert_eq!(e.category.as_deref(), Some("album"));
        assert_eq!(e.track_total, Some(1));
    }

    #[test]
    fn format_display_spells_out_colour_from_text() {
        // The vinyl colour lives in `text`, not `descriptions`; the rebuilt
        // string appends it spelled out (vs the CSV's clipped "Gre").
        let rel = parse(
            r#"{"tracklist":[],"formats":[
                {"name":"Vinyl","qty":"1","text":"Green","descriptions":["7\"","Single"]}
            ]}"#,
        );
        assert_eq!(
            enrichment_from(&rel).format.as_deref(),
            Some("7\", Single, Green")
        );
    }

    #[test]
    fn format_display_keeps_non_vinyl_name_and_qty_prefix() {
        // Non-vinyl keeps its medium name; qty>1 becomes an "Nx" prefix.
        let cd = parse(r#"{"tracklist":[],"formats":[{"name":"CD","qty":"1","descriptions":["Album"]}]}"#);
        assert_eq!(enrichment_from(&cd).format.as_deref(), Some("CD, Album"));
        let dbl = parse(r#"{"tracklist":[],"formats":[{"name":"Vinyl","qty":"2","descriptions":["12\"","Album"]}]}"#);
        assert_eq!(enrichment_from(&dbl).format.as_deref(), Some("2x12\", Album"));
    }

    #[test]
    fn format_display_joins_multiple_media() {
        let rel = parse(
            r#"{"tracklist":[],"formats":[
                {"name":"Vinyl","qty":"1","descriptions":["12\"","Album"]},
                {"name":"CD","qty":"1","descriptions":["Album"]}
            ]}"#,
        );
        assert_eq!(
            enrichment_from(&rel).format.as_deref(),
            Some("12\", Album + CD, Album")
        );
    }

    #[test]
    fn abbrev_detection_matches_clipped_and_short_codes() {
        // Clipped colour, prefix descriptor, and a non-prefix short code.
        assert!(format_is_abbrev_of("7\", Gre", "7\", Green"));
        assert!(format_is_abbrev_of("12\", EP, Num, Cle", "12\", EP, Numbered, Clear"));
        assert!(format_is_abbrev_of("12\", Ltd", "12\", Limited Edition"));
        // An identical (already-full) string trivially "matches".
        assert!(format_is_abbrev_of("CD, Album", "CD, Album"));
    }

    #[test]
    fn abbrev_detection_rejects_structurally_different() {
        // Different token count / hand-curated note must NOT be overwritten.
        assert!(!format_is_abbrev_of("7\", Green vinyl, my note", "7\", Green"));
        assert!(!format_is_abbrev_of("CD", "12\", Album"));
        assert!(!format_is_abbrev_of("", "7\", Green"));
    }

    #[test]
    fn enrichment_treats_catno_none_as_empty() {
        let rel = parse(
            r#"{"labels":[{"name":"Self","catno":"none"}],"formats":[],"tracklist":[]}"#,
        );
        let e = enrichment_from(&rel);
        assert_eq!(e.catalog, None);
        assert_eq!(e.label.as_deref(), Some("Self"));
    }

    #[test]
    fn no_physical_formats_yields_no_disc_count() {
        // No formats at all, and a container-only release, are not "1 disc".
        let empty = parse(r#"{"tracklist":[],"formats":[]}"#);
        assert_eq!(counts_from(&empty).1, None);
        let boxed = parse(r#"{"tracklist":[],"formats":[{"name":"Box Set","qty":"1"}]}"#);
        assert_eq!(counts_from(&boxed).1, None);
    }

    #[test]
    fn digital_file_format_has_no_discs() {
        // Regression: Discogs gives a digital release one "File" format whose
        // qty is the FILE (track) count, not a disc count — "4×File" is 4
        // tracks and 0 discs, never disc_total = 4.
        let rel = parse(
            r#"{"formats":[{"name":"File","qty":"4","descriptions":["ALAC"]}],
                "tracklist":[
                  {"position":"1","type_":"track"},{"position":"2","type_":"track"},
                  {"position":"3","type_":"track"},{"position":"4","type_":"track"}
                ]}"#,
        );
        let (tt, dt) = counts_from(&rel);
        assert_eq!(tt, Some(4));
        assert_eq!(dt, None);
    }

    #[test]
    fn box_set_container_excluded_inner_discs_counted() {
        // A box set lists the container plus the real disc lines; the box's
        // qty=1 must not inflate the count — only the inner CDs count.
        let rel = parse(
            r#"{"tracklist":[],"formats":[
                {"name":"Box Set","qty":"1"},
                {"name":"CD","qty":"5"}
            ]}"#,
        );
        assert_eq!(counts_from(&rel).1, Some(5));
    }

    #[test]
    fn parses_discogs_id_from_bare_int_and_urls() {
        assert_eq!(parse_discogs_input("123456"), Ok(Some(123456)));
        assert_eq!(parse_discogs_input("  789 "), Ok(Some(789)));
        assert_eq!(
            parse_discogs_input("https://www.discogs.com/release/20209-Whatever"),
            Ok(Some(20209)),
        );
        assert_eq!(
            parse_discogs_input("https://www.discogs.com/release/42"),
            Ok(Some(42)),
        );
        assert_eq!(parse_discogs_input(""), Ok(None));
        assert_eq!(parse_discogs_input("   "), Ok(None));
        assert!(parse_discogs_input("not-an-id").is_err());
        assert!(parse_discogs_input("0").is_err());
    }

    #[test]
    fn track_count_caps_at_99() {
        let items: String = (1..=120)
            .map(|i| format!(r#"{{"position":"{i}","type_":"track","title":"t"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let rel = parse(&format!(r#"{{"formats":[{{"qty":"1"}}],"tracklist":[{items}]}}"#));
        assert_eq!(counts_from(&rel).0, Some(99));
    }
}

#[cfg(test)]
mod stats {
    use super::*;
    use rusqlite::Connection;

    /// Spin up an in-memory DB with a `releases` table that mirrors the
    /// columns `library_breakdown_from_conn` reads. Only the columns the
    /// SQL touches need to exist; the production migration is irrelevant
    /// for breakdown testing.
    fn seed_conn(rows: &[(&str, &str, Option<i32>, Option<&str>, Option<&str>, &str, Option<&str>, Option<&str>, Option<&str>)]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE releases (
               artist          TEXT NOT NULL,
               title           TEXT NOT NULL,
               year            INTEGER,
               medium          TEXT,
               format          TEXT,
               country         TEXT,
               label           TEXT,
               genre_primary   TEXT,
               genre_secondary TEXT,
               genre_tertiary  TEXT,
               genre_quaternary TEXT,
               genre_quinary   TEXT
             );",
        )
        .unwrap();
        for (artist, title, year, medium, format, country, label, gp, gs) in rows {
            // (artist, title, year, medium, format, country, label,
            //  genre_primary, genre_secondary). genre_tertiary stays NULL.
            conn.execute(
                "INSERT INTO releases (artist, title, year, medium, format, country, label,
                                       genre_primary, genre_secondary, genre_tertiary)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL)",
                params![artist, title, year, medium, format, country, label, gp, gs],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn empty_db_yields_empty_breakdowns() {
        let conn = seed_conn(&[]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        assert!(b.genre.is_empty());
        assert!(b.country.is_empty());
        assert!(b.year.is_empty());
        assert!(b.medium.is_empty());
        assert!(b.format.is_empty());
        assert!(b.label.is_empty());
    }

    #[test]
    fn medium_aggregates_binary_divide() {
        let conn = seed_conn(&[
            ("A", "1", None, Some("digital"),  None, "UK", None, None, None),
            ("B", "2", None, Some("digital"),  None, "UK", None, None, None),
            ("C", "3", None, Some("physical"), None, "UK", None, None, None),
            ("D", "4", None, None,             None, "UK", None, None, None),
            ("E", "5", None, Some(""),         None, "UK", None, None, None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let m: Vec<_> = b.medium.iter().map(|r| (r.value.as_str(), r.count)).collect();
        assert_eq!(m, vec![("digital", 2), ("physical", 1)]);
    }

    #[test]
    fn genre_aggregates_across_slots_and_sorts_desc() {
        // electronic shows up 3x across slots, downtempo 2x, jazz 1x.
        let conn = seed_conn(&[
            ("A", "1", Some(2020), None, None, "UK", Some("L1"), Some("electronic"), Some("downtempo")),
            ("B", "2", Some(2021), None, None, "UK", Some("L1"), Some("electronic"), None),
            ("C", "3", Some(2022), None, None, "UK", Some("L2"), Some("electronic"), Some("downtempo")),
            ("D", "4", Some(2023), None, None, "US", Some("L2"), Some("jazz"),       None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let v: Vec<_> = b.genre.iter().map(|r| (r.value.as_str(), r.count)).collect();
        assert_eq!(v, vec![("electronic", 3), ("downtempo", 2), ("jazz", 1)]);
    }

    #[test]
    fn genre_skips_null_and_empty_slots() {
        let conn = seed_conn(&[
            ("A", "1", None, None, None, "UK", None, Some("techno"), Some("")),
            ("B", "2", None, None, None, "UK", None, None,           None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let v: Vec<_> = b.genre.iter().map(|r| (r.value.as_str(), r.count)).collect();
        // Empty string in secondary must NOT become a "" row.
        assert_eq!(v, vec![("techno", 1)]);
    }

    #[test]
    fn country_drops_null_and_empty() {
        let conn = seed_conn(&[
            ("A", "1", None, None, None, "UK", None, None, None),
            ("B", "2", None, None, None, "US", None, None, None),
            ("C", "3", None, None, None, "UK", None, None, None),
            ("D", "4", None, None, None, "",   None, None, None),
            ("E", "5", None, None, None, "",   None, None, None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let v: Vec<_> = b.country.iter().map(|r| (r.value.as_str(), r.count)).collect();
        assert_eq!(v, vec![("UK", 2), ("US", 1)]);
    }

    #[test]
    fn year_sorted_ascending_and_nulls_dropped() {
        let conn = seed_conn(&[
            ("A", "1", Some(2020), None, None, "UK", None, None, None),
            ("B", "2", Some(1968), None, None, "UK", None, None, None),
            ("C", "3", None,       None, None, "UK", None, None, None),
            ("D", "4", Some(2020), None, None, "UK", None, None, None),
            ("E", "5", Some(1992), None, None, "UK", None, None, None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let v: Vec<_> = b.year.iter().map(|r| (r.value.as_str(), r.count)).collect();
        assert_eq!(v, vec![("1968", 1), ("1992", 1), ("2020", 2)]);
    }

    #[test]
    fn label_sorted_desc_with_alpha_tiebreak() {
        let conn = seed_conn(&[
            ("A", "1", None, None, None, "UK", Some("Warp"),    None, None),
            ("B", "2", None, None, None, "UK", Some("Warp"),    None, None),
            ("C", "3", None, None, None, "UK", Some("Apollo"),  None, None),
            ("D", "4", None, None, None, "UK", Some("Apollo"),  None, None),
            ("E", "5", None, None, None, "UK", Some("Rephlex"), None, None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        // Warp=2, Apollo=2 (tie -> alpha) then Rephlex=1.
        let l: Vec<_> = b.label.iter().map(|r| (r.value.as_str(), r.count)).collect();
        assert_eq!(l, vec![("Apollo", 2), ("Warp", 2), ("Rephlex", 1)]);
    }

    #[test]
    fn format_buckets_aggregate_through_sql() {
        let conn = seed_conn(&[
            ("A",  "1",  None, None, Some("FLAC 16/44.1"),  "UK", None, None, None),
            ("B",  "2",  None, None, Some("FLAC 24/96"),    "UK", None, None, None),
            ("C",  "3",  None, None, Some("MP3 320"),       "UK", None, None, None),
            ("D",  "4",  None, None, Some("MP3 192"),       "UK", None, None, None),
            ("E",  "5",  None, None, Some("MP3 128"),       "UK", None, None, None),
            ("F",  "6",  None, None, Some("12\", EP, Ltd"), "UK", None, None, None),
            ("G",  "7",  None, None, Some("LP, Album"),     "UK", None, None, None),
            ("H",  "8",  None, None, Some("10\", Single"),  "UK", None, None, None),
            ("I",  "9",  None, None, Some("7\", Single"),   "UK", None, None, None),
            ("J",  "10", None, None, Some("CD, Ltd, Dig"),  "UK", None, None, None),
            ("K",  "11", None, None, Some("Cass, Mixed"),   "UK", None, None, None),
            ("L",  "12", None, None, Some("Box, Ltd, Num"), "UK", None, None, None),
            // Flexi/file with no recognised prefix lands in other_physical.
            ("M",  "13", None, None, Some("Flexi, 7\""),    "UK", None, None, None),
            // NULL format drops out — no bucket.
            ("N",  "14", None, None, None,                  "UK", None, None, None),
        ]);
        let b = library_breakdown_from_conn(&conn, None).unwrap();
        let f: Vec<_> = b.format.iter().map(|r| (r.value.as_str(), r.count)).collect();
        // count DESC, alpha tiebreak: lossy=3 leads; then the two count-2
        // buckets (lossless and vinyl_12 — 12" + LP both land in vinyl_12)
        // alpha-sorted; then the six 1-count buckets alpha-sorted.
        assert_eq!(
            f,
            vec![
                ("lossy", 3),
                ("lossless", 2),
                ("vinyl_12", 2),
                ("box", 1),
                ("cassette", 1),
                ("cd", 1),
                ("other_physical", 1),
                ("vinyl_10", 1),
                ("vinyl_7", 1),
            ]
        );
    }

    #[test]
    fn bucket_format_classifies_real_strings() {
        // Lossless: FLAC / AIFF / ALAC / AIF — even inside composite strings.
        assert_eq!(bucket_format("FLAC 16/44.1"), "lossless");
        assert_eq!(bucket_format("FLAC 24/96"), "lossless");
        assert_eq!(bucket_format("AIFF 16/44.1"), "lossless");
        assert_eq!(bucket_format("AIF 16/44.1"), "lossless");
        assert_eq!(bucket_format("8xFile, FLAC, Album, Comp"), "lossless");
        assert_eq!(bucket_format("4xFile, ALAC"), "lossless");
        // Lossy: MP3 / OGG / AAC / WMA — any bitrate, any descriptor.
        assert_eq!(bucket_format("MP3 320"), "lossy");
        assert_eq!(bucket_format("MP3 128"), "lossy");
        assert_eq!(bucket_format("MP3 24/48"), "lossy");
        // Vinyl 12" — also LP / 2xLP / 3xLP / 4xLP / 2x12" / 3x12".
        assert_eq!(bucket_format("12\""), "vinyl_12");
        assert_eq!(bucket_format("12\", EP, Ltd"), "vinyl_12");
        assert_eq!(bucket_format("LP, Album"), "vinyl_12");
        assert_eq!(bucket_format("2xLP, Album"), "vinyl_12");
        assert_eq!(bucket_format("3xLP, Comp"), "vinyl_12");
        assert_eq!(bucket_format("2x12\", Album"), "vinyl_12");
        // Vinyl 10" / 7"
        assert_eq!(bucket_format("10\""), "vinyl_10");
        assert_eq!(bucket_format("7\", Single, Ltd"), "vinyl_7");
        // Other physical sub-buckets
        assert_eq!(bucket_format("CD, Ltd, Dig"), "cd");
        assert_eq!(bucket_format("Cass, Mixed"), "cassette");
        assert_eq!(bucket_format("Box, Ltd, Num"), "box");
        // Residual: flexi prefix doesn't qualify as vinyl_7 even though the
        // string contains 7" — first-token match wins.
        assert_eq!(
            bucket_format("Flexi, 7\", S/Sided, Single, Whi"),
            "other_physical"
        );
    }

    #[test]
    fn breakdown_row_serialises_camel_case() {
        // Pin the IPC shape: { value, count } as plain camelCase.
        let row = BreakdownRow { value: "techno".into(), count: 42 };
        let json = serde_json::to_string(&row).unwrap();
        assert_eq!(json, r#"{"value":"techno","count":42}"#);
    }
}


#[cfg(test)]
mod multi_source_tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "releases", "source_label", "TEXT").unwrap();
        ensure_column(&c, "releases", "source_labels", "TEXT").unwrap();
        ensure_source_list_sync(&c).unwrap();
        c
    }
    fn add(c: &Connection, label: Option<&str>) -> i64 {
        c.execute(
            "INSERT INTO releases (artist, title, source_label) VALUES ('A', 'T', ?1)",
            params![label],
        )
        .unwrap();
        c.last_insert_rowid()
    }
    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn an_insert_with_one_label_gets_a_one_item_list() {
        let c = db();
        let a = add(&c, Some("Bandcamp"));
        let b = add(&c, None);
        assert_eq!(read_sources(&c, a).unwrap(), v(&["Bandcamp"]));
        assert!(read_sources(&c, b).unwrap().is_empty());
    }

    #[test]
    fn writing_the_label_alone_replaces_the_list_and_the_write_path_keeps_both() {
        let c = db();
        let id = add(&c, Some("Bandcamp"));
        write_sources(&c, id, &v(&["Bandcamp", "Apple Music"])).unwrap();
        assert_eq!(read_sources(&c, id).unwrap(), v(&["Bandcamp", "Apple Music"]));
        // A legacy writer: "the source is Record Store".
        c.execute("UPDATE releases SET source_label = 'Record Store' WHERE id = ?1", params![id]).unwrap();
        assert_eq!(read_sources(&c, id).unwrap(), v(&["Record Store"]));
        // Updating something else leaves the list alone.
        write_sources(&c, id, &v(&["Record Store", "Bandcamp"])).unwrap();
        c.execute("UPDATE releases SET title = 'X' WHERE id = ?1", params![id]).unwrap();
        assert_eq!(read_sources(&c, id).unwrap().len(), 2);
        // Clearing via the write path clears both.
        write_sources(&c, id, &[]).unwrap();
        let label: Option<String> = c
            .query_row("SELECT source_label FROM releases WHERE id = ?1", params![id], |r| r.get(0))
            .unwrap();
        assert_eq!(label, None);
        assert!(read_sources(&c, id).unwrap().is_empty());
    }

    #[test]
    fn rows_from_before_the_column_get_their_list_once() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "releases", "source_label", "TEXT").unwrap();
        c.execute("INSERT INTO releases (artist, title, source_label) VALUES ('A','T','Warp')", []).unwrap();
        c.execute("INSERT INTO releases (artist, title) VALUES ('B','U')", []).unwrap();
        ensure_column(&c, "releases", "source_labels", "TEXT").unwrap();
        ensure_source_list_sync(&c).unwrap();
        ensure_source_list_sync(&c).unwrap(); // idempotent
        assert_eq!(read_sources(&c, 1).unwrap(), v(&["Warp"]));
        assert!(read_sources(&c, 2).unwrap().is_empty());
    }

    #[test]
    fn cleaning_trims_dedupes_and_refuses_a_sixth() {
        assert_eq!(
            clean_sources(&v(&[" Bandcamp ", "bandcamp", "", "Apple Music"])).unwrap(),
            v(&["Bandcamp", "Apple Music"])
        );
        assert!(clean_sources(&v(&["a", "b", "c", "d", "e"])).is_ok());
        assert!(clean_sources(&v(&["a", "b", "c", "d", "e", "f"])).is_err());
    }

    #[test]
    fn merging_keeps_both_in_order_without_repeats_up_to_five() {
        assert_eq!(
            merge_sources(&v(&["Bandcamp"]), &v(&["Apple Music (partial)", "bandcamp"])),
            v(&["Bandcamp", "Apple Music (partial)"])
        );
        assert_eq!(merge_sources(&v(&["a", "b", "c"]), &v(&["d", "e", "f"])).len(), 5);
    }

    #[test]
    fn the_filter_and_the_counts_see_every_source() {
        let c = db();
        let a = add(&c, Some("Bandcamp"));
        write_sources(&c, a, &v(&["Bandcamp", "Apple Music"])).unwrap();
        add(&c, Some("Apple Music"));
        add(&c, None);
        let n = |name: &str| -> i64 {
            c.query_row(
                "SELECT COUNT(*) FROM releases WHERE EXISTS (SELECT 1 FROM json_each(COALESCE(source_labels, '[]'))
                                                             WHERE value = ?1 COLLATE NOCASE)",
                params![name],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(n("apple music"), 2);
        assert_eq!(n("Bandcamp"), 1);
        let unset: i64 = c
            .query_row("SELECT COUNT(*) FROM releases WHERE json_array_length(COALESCE(source_labels, '[]')) = 0", [], |r| r.get(0))
            .unwrap();
        assert_eq!(unset, 1);
        let counts: Vec<(String, i64)> = c
            .prepare(
                "SELECT s.value, COUNT(*) FROM releases, json_each(COALESCE(releases.source_labels, '[]')) AS s
                 WHERE TRIM(s.value) <> '' GROUP BY s.value COLLATE NOCASE ORDER BY 2 DESC, 1",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(counts, vec![("Apple Music".into(), 2), ("Bandcamp".into(), 1)]);
    }
}

#[cfg(test)]
mod acquired_tag_tests {
    use super::*;

    fn rel(labels: &[&str]) -> Release {
        let mut r: Release = serde_json::from_value(serde_json::json!({
            "artist": "A", "title": "T"
        }))
        .unwrap();
        r.source_labels = labels.iter().map(|s| s.to_string()).collect();
        r.source_label = r.source_labels.first().cloned();
        r
    }

    #[test]
    fn each_source_is_one_tag_in_order_with_colour_and_partial() {
        if let Ok(mut g) = source_palette().write() {
            g.insert("bandcamp".into(), "#1da0c3".into());
            g.insert("apple music".into(), "#fa2d48".into());
        }
        let tags = acquired_tags(&rel(&["Bandcamp", "Apple Music (partial)", "Record Store", "My Shop"]));
        assert_eq!(
            tags,
            vec![
                vec!["acquired", "Bandcamp", "#1da0c3"],
                vec!["acquired", "Apple Music", "#fa2d48", "partial"],
                vec!["acquired", "Record Store", ""],
                vec!["acquired", "My Shop", ""],
            ]
            .into_iter()
            .map(|v| v.into_iter().map(String::from).collect::<Vec<_>>())
            .collect::<Vec<_>>()
        );
        assert!(acquired_tags(&rel(&[])).is_empty());
    }

    #[test]
    fn source_keys_strip_partial_safely() {
        assert_eq!(source_key("Apple Music (Partial)"), ("Apple Music".into(), true));
        assert_eq!(source_key("  Bandcamp "), ("Bandcamp".into(), false));
        assert_eq!(source_key("Ünïcödé (partial)"), ("Ünïcödé".into(), true));
        assert_eq!(source_key("é"), ("é".into(), false));
        assert_eq!(valid_hex_colour("#ABCDEF"), Some("#abcdef".into()));
        assert_eq!(valid_hex_colour("red"), None);
    }
}

#[cfg(test)]
mod library_roots_tests {
    use super::*;

    fn manifest(json: &str) -> SuiteRootsManifest {
        serde_json::from_str(json).unwrap()
    }

    const LIVE: &str = r#"{
      "version": 1,
      "roots": {
        "music":       { "type": "source", "paths": ["/data/music"] },
        "music_clips": { "type": "output", "paths": ["/data/music_clips"], "mirrorOf": "music" },
        "music_mixes": { "type": "source", "paths": ["/data/music_mixes"],
                         "collection": "Mixes", "category": "mix" }
      }
    }"#;

    #[test]
    fn primary_first_then_other_source_roots_never_outputs() {
        let roots = discovery_roots_from(Some("/data/music"), &manifest(LIVE));
        let got: Vec<(&str, &str, bool)> =
            roots.iter().map(|r| (r.name.as_str(), r.path.as_str(), r.primary)).collect();
        assert_eq!(
            got,
            vec![("music", "/data/music", true), ("music_mixes", "/data/music_mixes", false)]
        );
        assert_eq!(roots[1].collection.as_deref(), Some("Mixes"));
        assert_eq!(roots[1].category.as_deref(), Some("mix"));
        assert_eq!(roots[0].collection, None);
    }

    #[test]
    fn no_manifest_means_just_the_primary() {
        let roots = discovery_roots_from(Some("D:\\music"), &SuiteRootsManifest::default());
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].name, "music");
        assert!(roots[0].primary);
        assert!(discovery_roots_from(None, &SuiteRootsManifest::default()).is_empty());
    }

    #[test]
    fn a_root_inside_another_is_not_walked_twice() {
        let m = manifest(
            r#"{"roots":{
                "music": {"type":"source","paths":["/data/music/"]},
                "inner": {"type":"source","paths":["/data/music/Live"]},
                "typeless": {"paths":["/elsewhere"]}
            }}"#,
        );
        let roots = discovery_roots_from(Some("/data/music"), &m);
        assert_eq!(roots.len(), 1, "inner is under the primary; typeless is not a source");
    }

    #[test]
    fn unknown_keys_and_garbage_are_tolerated() {
        let m = manifest(r#"{"version":9,"roots":{"x":{"type":"source","paths":["/x"],"future":true}}}"#);
        assert_eq!(discovery_roots_from(None, &m).len(), 1);
        let bad: SuiteRootsManifest = serde_json::from_str("not json").unwrap_or_default();
        assert!(bad.roots.is_empty());
    }

    #[test]
    fn deepest_root_wins_and_prefixes_are_component_wise() {
        let roots = discovery_roots_from(Some("/data/music"), &manifest(LIVE));
        let at = |p: &str| root_for_path(&roots, p).map(|r| r.name.as_str());
        assert_eq!(at("/data/music_mixes/SDEM/AMKS_live"), Some("music_mixes"));
        assert_eq!(at("/data/music/SDEM/Vortices"), Some("music"));
        assert_eq!(at("/home/x/elsewhere"), None);
    }

    #[test]
    fn a_folder_can_name_the_source_of_what_it_finds() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for (col, kind) in [("source_label", "TEXT"), ("source_labels", "TEXT"), ("track_count", "INTEGER"), ("track_total", "INTEGER")] {
            ensure_column(&c, "releases", col, kind).unwrap();
        }
        c.execute_batch(
            "INSERT INTO releases (id, artist, title, track_count, track_total) VALUES
               (1, 'A', 'Two of twelve', 2, 12), (2, 'A', 'Whole', 9, 9), (3, 'A', 'Video only', 0, NULL);",
        )
        .unwrap();
        let m = manifest(r#"{"roots":{
            "music_apple": {"type":"source","paths":["/apple"],"acquired":"Apple Music"},
            "music":       {"type":"source","paths":["/music"]}
        }}"#);
        let roots = discovery_roots_from(Some("/music"), &m);
        let apple = root_for_path(&roots, "/apple/A/T").unwrap();
        for id in 1..=3 {
            apply_root_to_new_release(&c, apple, id, &mut HashMap::new()).unwrap();
        }
        assert_eq!(read_sources(&c, 1).unwrap(), ["Apple Music (partial)"]);
        assert_eq!(read_sources(&c, 2).unwrap(), ["Apple Music"]);
        assert_eq!(read_sources(&c, 3).unwrap(), ["Apple Music"]);
        assert_eq!(root_for_path(&roots, "/music/A/T").unwrap().acquired, None);
    }

    #[test]
    fn a_mix_is_filed_into_a_new_locked_collection_and_reuses_it() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "releases", "category", "TEXT").unwrap();
        for t in ["One", "Two"] {
            c.execute("INSERT INTO releases (artist, title) VALUES ('A', ?1)", params![t])
                .unwrap();
        }
        let roots = discovery_roots_from(Some("/data/music"), &manifest(LIVE));
        let mixes = &roots[1];
        let mut ids = HashMap::new();
        apply_root_to_new_release(&c, mixes, 1, &mut ids).unwrap();
        // A fresh cache still finds the same collection, case ignored.
        apply_root_to_new_release(&c, mixes, 2, &mut HashMap::new()).unwrap();

        let (n, locked): (i64, i64) = c
            .query_row("SELECT COUNT(*), MIN(locked) FROM collections", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n, locked), (1, 1), "one Mixes collection, locked");
        let filed: i64 = c
            .query_row("SELECT COUNT(*) FROM release_collections", [], |r| r.get(0))
            .unwrap();
        assert_eq!(filed, 2);
        let cat: String = c
            .query_row("SELECT category FROM releases WHERE id = 2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cat, "mix");
        // And the publish lock sees them.
        assert_eq!(publish_locks(&c, None).unwrap().len(), 2);
    }

    #[test]
    fn a_shared_file_is_replaced_whole_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("ndisc-whole-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("catalogue.json");
        write_whole(&path, "a much longer first version").unwrap();
        write_whole(&path, "second").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let files = std::fs::read_dir(&dir).unwrap().count();
        let missing = write_whole(&dir.join("no/such/catalogue.json"), "x");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((text.as_str(), files), ("second", 1));
        assert!(missing.is_err());
    }

    #[test]
    fn catalogue_marks_locked_releases_and_only_those() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "releases", "category", "TEXT").unwrap();
        for (t, fp) in [("Mix", "/data/music_mixes/A/Mix"), ("Album", "/data/music/A/Album")] {
            c.execute(
                "INSERT INTO releases (artist, title, file_path) VALUES ('A', ?1, ?2)",
                params![t, fp],
            )
            .unwrap();
        }
        let roots = discovery_roots_from(Some("/data/music"), &manifest(LIVE));
        apply_root_to_new_release(&c, &roots[1], 1, &mut HashMap::new()).unwrap();
        let dir = std::env::temp_dir().join(format!("ndisc-cat-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_catalogue_manifest(&c, &dir, Some("/data/music".into()), &roots).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("catalogue.json")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let rels = v["releases"].as_array().unwrap();
        let by_title = |t: &str| rels.iter().find(|r| r["title"] == t).unwrap().clone();
        assert_eq!(by_title("Mix")["locked"], serde_json::json!(true));
        assert!(by_title("Album").get("locked").is_none(), "false is omitted");
        assert_eq!(v["roots"]["music_mixes"], "/data/music_mixes");
    }

    fn written(c: &Connection, name: &str, roots: &[LibraryRoot]) -> serde_json::Value {
        let dir = std::env::temp_dir().join(format!("ndisc-cat-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_catalogue_manifest(c, &dir, None, roots).unwrap();
        let text = std::fs::read_to_string(dir.join("catalogue.json")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        serde_json::from_str(&text).unwrap()
    }

    fn two_releases(music: &str, mixes: &str) -> (Connection, Vec<LibraryRoot>) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for (t, y, fp) in [
            ("Album", Some(1999), format!("{music}/A/Ålbum (1999)")),
            ("Mix", None, format!("{mixes}/A/Mix")),
        ] {
            c.execute(
                "INSERT INTO releases (artist, title, year, file_path) VALUES ('A', ?1, ?2, ?3)",
                params![t, y, fp],
            )
            .unwrap();
        }
        let root = |name: &str, path: &str| LibraryRoot {
            name: name.into(),
            path: path.into(),
            collection: None,
            category: None,
            acquired: None,
            primary: name == "music",
        };
        (c, vec![root("music", music), root("music_mixes", mixes)])
    }

    #[test]
    fn a_release_is_placed_inside_its_named_folder() {
        let (c, roots) = two_releases("/data/music", "/data/music_mixes/");
        c.execute("INSERT INTO releases (artist, title, file_path) VALUES ('Z', 'Elsewhere', '/mnt/x/Z')", [])
            .unwrap();
        let v = written(&c, "place", &roots);
        let rel = |i: usize, k: &str| v["releases"][i].get(k).cloned();
        assert_eq!(rel(0, "root"), Some("music".into()));
        assert_eq!(rel(0, "relpath"), Some("A/Ålbum (1999)".into()));
        assert_eq!(rel(0, "year"), Some(1999.into()));
        assert_eq!(rel(0, "dir"), Some("/data/music/A/Ålbum (1999)".into()), "kept for today's readers");
        // Not "music": the two names only begin alike.
        assert_eq!(rel(1, "root"), Some("music_mixes".into()));
        assert_eq!(rel(1, "relpath"), Some("A/Mix".into()));
        assert_eq!(rel(1, "year"), None, "omitted when unknown");
        assert_eq!((rel(2, "root"), rel(2, "relpath")), (None, None), "outside every library folder");
        assert_eq!(v["version"], 2);
    }

    /// Another computer's layout: a library on an external drive, its own names,
    /// clip folders that mirror other clip folders, and a main library whose
    /// name begins like the mixes' one.
    #[test]
    fn another_computers_layout_places_every_release() {
        let file = r#"{ "version": 1, "roots": {
            "music":       { "type": "source", "paths": ["/Users/b/Music/lib"] },
            "music_apple": { "type": "source", "paths": ["/Volumes/Disk/Apple/Music"],
                             "covers": "/Users/b/Music/lib-covers", "acquired": "Apple Music" },
            "music_mixes": { "type": "source", "paths": ["/Users/b/Music/lib_mixes"] },
            "clips":       { "type": "output", "paths": ["/Users/b/Music/clips"], "mirrorOf": "music" },
            "clips_comp":  { "type": "output", "paths": ["/Users/b/Music/clips_comp"], "mirrorOf": "clips" }
        }}"#;
        let roots = discovery_roots_from(Some("/Users/b/Music/lib"), &manifest(file));
        let at = |dir: &str| place_in_roots(&roots, dir);
        let some = |root: &str, rel: &str| Some((root.to_owned(), rel.to_owned()));
        assert_eq!(roots.len(), 3, "clip folders hold no releases");
        assert_eq!(at("/Users/b/Music/lib/A/B"), some("music", "A/B"));
        assert_eq!(at("/Users/b/Music/lib_mixes/A/B"), some("music_mixes", "A/B"));
        assert_eq!(at("/Volumes/Disk/Apple/Music/A/B"), some("music_apple", "A/B"), "the drive needn't be there");
        assert_eq!(at("/Users/b/Music/lib-covers/A/B"), None);
        assert_eq!(at("/Volumes/Disk/Other/A/B"), None);
    }

    #[test]
    fn a_release_without_a_folder_is_listed_apart() {
        let (c, roots) = two_releases("/data/music", "/data/music_mixes");
        assert!(written(&c, "none", &roots).get("withoutFolder").is_none(), "omitted when there are none");
        c.execute_batch(
            "INSERT INTO releases (artist, title, year) VALUES ('T', 'Vinyl', 1996);
             INSERT INTO releases (artist, title, file_path) VALUES ('T', 'Blank', '  ');",
        )
        .unwrap();
        let v = written(&c, "apart", &roots);
        // Every row here still has a folder, as its readers expect.
        let rows = v["releases"].as_array().unwrap();
        assert!(rows.len() == 2 && rows.iter().all(|r| r["dir"] != ""));
        let apart = v["withoutFolder"].as_array().unwrap();
        assert_eq!(apart.len(), 2);
        assert_eq!((&apart[1]["title"], &apart[1]["year"]), (&"Vinyl".into(), &1996.into()));
        assert!(apart[1].get("root").is_none());
    }

    #[test]
    fn a_release_lists_the_folders_merged_into_it() {
        let (c, roots) = two_releases("/data/music", "/data/music_mixes");
        assert!(written(&c, "merged", &roots)["releases"][0].get("mergedFolders").is_none());
        c.execute_batch(
            "INSERT INTO merged_paths (path, survivor_id, trashed) VALUES
               ('/data/music_mixes/A/Copy', 1, 0), ('/mnt/x/Copy', 1, 0),
               ('/data/music/A/In the Trash', 1, 1), ('/data/music/A/Ignored', NULL, 0),
               ('/data/music/A/No release', 99, 0), ('/data/music_mixes/A/Mix', 1, 0);",
        )
        .unwrap();
        let v = written(&c, "merged", &roots);
        assert_eq!(
            v["releases"][0]["mergedFolders"],
            serde_json::json!([
                {"dir": "/data/music_mixes/A/Copy", "root": "music_mixes", "relpath": "A/Copy"},
                {"dir": "/mnt/x/Copy"}
            ]),
            "not one in the Trash, nor another release's own folder"
        );
        assert!(v["releases"][1].get("mergedFolders").is_none());
        // Merged on into another release, its copies go along.
        pass_on_merged(&c, 1, 2).unwrap();
        let v = written(&c, "merged", &roots);
        assert!(v["releases"][0].get("mergedFolders").is_none());
        assert_eq!(v["releases"][1]["mergedFolders"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_copy_elsewhere_is_the_same_discography_and_no_newer() {
        let (a, a_roots) = two_releases("/data/music", "/data/music_mixes");
        let first = written(&a, "mark-a", &a_roots)["discography"].clone();
        assert_eq!(first["id"].as_str().unwrap().len(), 32);
        a.execute("UPDATE discography SET changed_at = 100", []).unwrap();
        // The same database opened where the folders are somewhere else.
        let (b, b_roots) = two_releases("/Volumes/Disk/Music", "/Users/a/Mixes");
        let (uid, content): (String, String) = a
            .query_row("SELECT uid, content FROM discography", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        b.execute("INSERT INTO discography VALUES (1, ?1, ?2, 100)", params![uid, content]).unwrap();
        let again = written(&a, "mark-a2", &a_roots)["discography"].clone();
        let copy = written(&b, "mark-b", &b_roots)["discography"].clone();
        assert_eq!(again["changedAt"], 100, "writing it again doesn't make it newer");
        assert_eq!(copy, again);
        // Someone else's with the very same releases is still another one.
        let (other, roots) = two_releases("/data/music", "/data/music_mixes");
        assert_ne!(written(&other, "mark-c", &roots)["discography"]["id"], first["id"]);
    }

    #[test]
    fn any_change_to_what_it_says_makes_it_newer() {
        let (mut c, roots) = two_releases("/data/music", "/data/music_mixes");
        written(&c, "newer", &roots);
        // Ahead of the clock, as after the clock was put back.
        let ahead = 9_000_000_000i64;
        c.execute("UPDATE discography SET changed_at = ?1", params![ahead]).unwrap();
        let mut last = ahead;
        let mut moved = |c: &Connection, what: &str| {
            let now = written(c, "newer", &roots)["discography"]["changedAt"].as_i64().unwrap();
            assert_eq!(now, last + 1, "{what}");
            last = now;
        };
        c.execute("UPDATE releases SET year = 2000 WHERE id = 1", []).unwrap();
        moved(&c, "a year");
        let id = collection_create(&c, "Shop", None).unwrap().id;
        moved(&c, "a collection");
        collection_add(&mut c, id, &[1]).unwrap();
        moved(&c, "a release filed");
        c.execute("DELETE FROM releases WHERE id = 2", []).unwrap();
        moved(&c, "a release removed");
    }

    /// Write a real catalogue's file from a COPY: NDISC_TEST_DB, NDISC_OUT.
    #[test]
    #[ignore]
    fn catalogue_from_a_copied_database() {
        let c = Connection::open(std::env::var("NDISC_TEST_DB").unwrap()).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let out = PathBuf::from(std::env::var("NDISC_OUT").unwrap());
        let roots = discovery_roots_from(Some("/data/music"), &load_suite_roots());
        let n = write_catalogue_manifest(&c, &out, Some("/data/music".into()), &roots).unwrap();
        println!("{n} releases");
    }

    #[test]
    fn catalogue_carries_collections_in_order_and_leaves_out_retired_ones() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for t in ["Both", "One", "Unfiled"] {
            c.execute(
                "INSERT INTO releases (artist, title, file_path) VALUES ('A', ?1, '/data/music/A/' || ?1)",
                params![t],
            )
            .unwrap();
        }
        let label = collection_create(&c, "Móatún 7", None).unwrap().id;
        let shop = collection_create(&c, "Bandcamp", None).unwrap().id;
        let old = collection_create(&c, "Old", None).unwrap().id;
        c.execute("UPDATE collections SET position = 1 WHERE id = ?1", params![label]).unwrap();
        c.execute("UPDATE collections SET position = 0 WHERE id = ?1", params![shop]).unwrap();
        c.execute("UPDATE collections SET retired = 1 WHERE id = ?1", params![old]).unwrap();
        collection_add(&mut c, label, &[1, 2]).unwrap();
        collection_add(&mut c, shop, &[1]).unwrap();
        let blue = CollectionPatch { color: Some("#1DA0C3".into()), ..Default::default() };
        collection_update(&c, shop, &blue).unwrap();
        c.execute("INSERT INTO release_collections (release_id, collection_id) VALUES (3, ?1)", params![old])
            .unwrap();

        let dir = std::env::temp_dir().join(format!("ndisc-cat-coll-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_catalogue_manifest(&c, &dir, Some("/data/music".into()), &[]).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("catalogue.json")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            v["collections"],
            serde_json::json!([{"id": shop, "name": "Bandcamp", "color": "#1da0c3"}, {"id": label, "name": "Móatún 7"}])
        );
        let of = |t: &str| {
            v["releases"].as_array().unwrap().iter().find(|r| r["title"] == t).unwrap()
                .get("collections").cloned()
        };
        assert_eq!(of("Both"), Some(serde_json::json!([shop, label])));
        assert_eq!(of("One"), Some(serde_json::json!([label])));
        assert_eq!(of("Unfiled"), None, "a retired collection doesn't count");
    }

    #[test]
    fn the_primary_files_nothing() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute("INSERT INTO releases (artist, title) VALUES ('A', 'T')", []).unwrap();
        let roots = discovery_roots_from(Some("/data/music"), &manifest(LIVE));
        apply_root_to_new_release(&c, &roots[0], 1, &mut HashMap::new()).unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
}

#[cfg(test)]
mod reconcile_root {
    use super::*;
    use rusqlite::Connection;

    fn seed(paths: &[Option<&str>]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE releases (file_path TEXT);")
            .unwrap();
        for p in paths {
            conn.execute("INSERT INTO releases (file_path) VALUES (?1)", params![p])
                .unwrap();
        }
        conn
    }

    #[test]
    fn common_prefix_of_a_shared_tree() {
        let conn = seed(&[
            Some("/data/music/Aphex Twin/SAW"),
            Some("/data/music/Autechre/Amber"),
            Some("/data/music/2562/Aerial"),
        ]);
        assert_eq!(
            derive_common_root(&conn).unwrap().as_deref(),
            Some("/data/music")
        );
    }

    #[test]
    fn ignores_null_and_empty_paths() {
        let conn = seed(&[
            None,
            Some(""),
            Some("/data/music/A/x"),
            Some("/data/music/B/y"),
        ]);
        assert_eq!(
            derive_common_root(&conn).unwrap().as_deref(),
            Some("/data/music")
        );
    }

    #[test]
    fn no_paths_yields_none() {
        let conn = seed(&[None, Some("")]);
        assert_eq!(derive_common_root(&conn).unwrap(), None);
    }

    #[test]
    fn single_path_returns_itself() {
        let conn = seed(&[Some("/data/music/Only/One")]);
        assert_eq!(
            derive_common_root(&conn).unwrap().as_deref(),
            Some("/data/music/Only/One")
        );
    }

    #[test]
    fn divergent_roots_collapse_to_filesystem_root() {
        // Two different absolute trees share only "/".
        let conn = seed(&[Some("/data/music/A/x"), Some("/mnt/media/B/y")]);
        assert_eq!(derive_common_root(&conn).unwrap().as_deref(), Some("/"));
    }
}

// ---------------------------------------------------------------------------
// clip.v1 — the NIP-94 clip/sample contract (kind:1063). ndisc is the schema
// AUTHORITY for it but NOT an emitter: ntree (clips) and nsmpl (samples) emit
// it. So this module cannot pin an emitter the way `schema_v2` / `schema_feed_v1`
// pin ndisc's own output; instead it pins the canonical FILE. It asserts
// schema/clip.v1.json parses and declares the clip.v1 tag set, and that its
// bytes still hash to the committed schema/clip.v1.json.sha256. Editing the
// schema without re-cutting the pin fails the build here — locking json<->pin
// coherence at the authority repo. The EMISSION conformance tests live in
// ntree/nsmpl when they adopt the tag set, at which point clip.v1 flips
// `frozen: true` (see the file's changePolicy).
#[cfg(test)]
mod schema_clip_v1 {
    use sha2::{Digest, Sha256};

    const CLIP_V1_JSON: &str = include_str!("../../schema/clip.v1.json");
    const CLIP_V1_SHA256: &str = include_str!("../../schema/clip.v1.json.sha256");

    #[test]
    fn schema_parses_and_declares_the_clip_v1_tag_set() {
        let v: serde_json::Value =
            serde_json::from_str(CLIP_V1_JSON).expect("schema/clip.v1.json must be valid JSON");
        assert_eq!(v["schemaVersion"], "clip.v1");
        // Provisionally pinned but not yet frozen — flips true when ntree + nsmpl
        // emit and add their emission tests (see the file's changePolicy).
        assert_eq!(v["frozen"], false);

        let tags = &v["kinds"]["clip"]["tags"];
        // NIP-94 essentials a consumer may require structurally.
        for essential in ["url", "m", "x", "t"] {
            assert!(tags[essential].is_object(), "clip.v1 missing NIP-94 tag `{essential}`");
        }
        // The provenance set clip.v1 adds — all OPTIONAL to consumers.
        for provenance in ["a", "track", "disc", "source-hash"] {
            assert!(
                tags[provenance].is_object(),
                "clip.v1 missing provenance tag `{provenance}`"
            );
        }
    }

    #[test]
    fn pinned_sha256_matches_the_schema_bytes() {
        let digest = Sha256::digest(CLIP_V1_JSON.as_bytes());
        let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        // sha256sum format: "<hex digest>  clip.v1.json".
        let pinned = CLIP_V1_SHA256
            .split_whitespace()
            .next()
            .expect("clip.v1.json.sha256 must start with the hex digest");
        assert_eq!(
            actual, pinned,
            "schema/clip.v1.json drifted from its pin — re-cut it in the same commit: \
             (cd schema && sha256sum clip.v1.json > clip.v1.json.sha256)"
        );
    }
}

// ---------------------------------------------------------------------------
// published.json shape (v2) — the suite-shared manifest ntree/nsmpl reconcile
// against and nplay/glmps read. Locks the serialized wire keys: camelCase names,
// `ndiscPubkey` + per-release `naddr` OMITTED when absent (so consumers test
// presence, not null), and `tracks` always an array (empty = "not yet indexed").
#[cfg(test)]
mod published_manifest_shape {
    use super::*;

    #[test]
    fn serialises_v2_camelcase_with_optional_omission() {
        let m = PublishedManifest {
            version: 2,
            generated_at: 1_700_000_000,
            ndisc_pubkey: Some("deadbeef".into()),
            library_root: Some("/music".into()),
            releases: vec![
                ManifestRelease {
                    id: 7,
                    artist: "Aphex Twin".into(),
                    title: "Windowlicker".into(),
                    dir: "/music/aphex".into(),
                    naddr: Some("naddr1xyz".into()),
                    tracks: vec![ManifestTrack {
                        relpath: "01.flac".into(),
                        title: Some("Windowlicker".into()),
                        track: Some("1".into()),
                        disc: None,
                    }],
                },
                // naddr None must be omitted; tracks empty must serialise as [].
                ManifestRelease {
                    id: 8,
                    artist: "Boards of Canada".into(),
                    title: "Geogaddi".into(),
                    dir: "/music/boc".into(),
                    naddr: None,
                    tracks: vec![],
                },
            ],
        };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["version"], 2);
        assert_eq!(v["ndiscPubkey"], "deadbeef");
        assert_eq!(v["libraryRoot"], "/music");

        let r0 = &v["releases"][0];
        assert_eq!(r0["naddr"], "naddr1xyz");
        assert_eq!(r0["tracks"][0]["relpath"], "01.flac");
        assert_eq!(r0["tracks"][0]["track"], "1");

        let r1 = &v["releases"][1];
        assert!(r1.get("naddr").is_none(), "None naddr must be omitted, not null");
        assert_eq!(r1["tracks"], serde_json::json!([]), "empty tracks must be []");
    }

    #[test]
    fn ndisc_pubkey_omitted_when_no_identity() {
        let m = PublishedManifest {
            version: 2,
            generated_at: 0,
            ndisc_pubkey: None,
            library_root: None,
            releases: vec![],
        };
        let v = serde_json::to_value(&m).unwrap();
        assert!(
            v.get("ndiscPubkey").is_none(),
            "ndiscPubkey must be omitted when no key is stored"
        );
    }
}

#[cfg(test)]
mod content_audit {
    use super::*;

    fn m(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn identical_tag_sets_report_nothing() {
        let a = m(&[("title", "Grush"), ("artist", "\u{3bc}-Ziq")]);
        assert!(diff_tag_maps(&a, &a).is_empty());
    }

    #[test]
    fn a_changed_value_is_reported_both_ways() {
        // The September case: the wire kept the curated title, the row was
        // overwritten from the file tags.
        let wire = m(&[("title", "Solo Piano")]);
        let local = m(&[("title", "Solo Piano (Deluxe Version)")]);
        let d = diff_tag_maps(&wire, &local);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].tag, "title");
        assert_eq!(d[0].published.as_deref(), Some("Solo Piano"));
        assert_eq!(d[0].local.as_deref(), Some("Solo Piano (Deluxe Version)"));
    }

    #[test]
    fn a_tag_added_locally_is_reported_with_no_published_side() {
        let d = diff_tag_maps(&m(&[]), &m(&[("video", "1")]));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].published, None);
        assert_eq!(d[0].local.as_deref(), Some("1"));
    }

    #[test]
    fn a_tag_dropped_locally_is_reported_with_no_local_side() {
        let d = diff_tag_maps(&m(&[("label", "Planet \u{3bc}")]), &m(&[]));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].published.as_deref(), Some("Planet \u{3bc}"));
        assert_eq!(d[0].local, None);
    }

    #[test]
    fn the_d_tag_is_not_compared() {
        // It is the coordinate: equal by construction, and noise in a diff.
        let t = vec![
            Tag::parse(["d", "disco-vault:1"]).unwrap(),
            Tag::parse(["title", "X"]).unwrap(),
        ];
        let got = tag_map(&t);
        assert!(!got.contains_key("d"));
        assert_eq!(got.get("title").map(String::as_str), Some("X"));
    }

    #[test]
    fn repeated_tags_keep_their_order() {
        // `genre` slot order is emission priority — a reordering IS a change.
        let a = vec![
            Tag::parse(["genre", "electronic"]).unwrap(),
            Tag::parse(["genre", "techno"]).unwrap(),
        ];
        let b = vec![
            Tag::parse(["genre", "techno"]).unwrap(),
            Tag::parse(["genre", "electronic"]).unwrap(),
        ];
        assert!(
            !diff_tag_maps(&tag_map(&a), &tag_map(&b)).is_empty(),
            "reordered genre slots must be reported, not silently equal"
        );
    }

    #[test]
    fn a_homoglyph_difference_is_reported() {
        // U+00B5 vs U+03BC render identically; the audit must not miss it.
        let wire = m(&[("artist", "\u{b5}-Ziq")]);
        let local = m(&[("artist", "\u{3bc}-Ziq")]);
        assert_eq!(diff_tag_maps(&wire, &local).len(), 1);
    }
}

// ---------------------------------------------------------------------------
// The refresh guard. THE REGRESSION THIS PINS (2026-09-22, ndisc 0.2.0-beta.8):
//
// A library scan took the file tags as truth for title/artist/year and
// overwrote ten curated titles — 'Solo Piano' became 'Solo Piano (Deluxe
// Version)' and so on — while `publish_state` stayed 'published', so the DB
// silently diverged from the live kind:31237 events on three relays. Both
// halves are covered here: the scan must KEEP the curated value and REPORT
// the disagreement, and any emitted tag it does write must mark the release
// stale. If either of these tests fails, that bug is back.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod refresh_guard {
    use super::*;

    fn ch(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    // ---- scan mode (trust_files = false): keep mine, report theirs --------

    #[test]
    fn scan_keeps_curated_title_and_reports_drift() {
        let r = resolve_curated_str(
            "title",
            "Solo Piano",
            Some("Solo Piano (Deluxe Version)"),
            false,
        );
        assert_eq!(r.value, "Solo Piano", "the curated title must survive a scan");
        let d = r.drift.expect("the disagreement must be reported");
        assert_eq!(d.field, "title");
        assert_eq!(d.current, "Solo Piano");
        assert_eq!(d.on_disk, "Solo Piano (Deluxe Version)");
    }

    #[test]
    fn scan_keeps_curated_artist_and_reports_drift() {
        // The lookalike that started it: U+00B5 MICRO SIGN vs U+03BC GREEK MU.
        let r = resolve_curated_str("artist", "\u{00b5}-Ziq", Some("\u{03bc}\u{2010}Ziq"), false);
        assert_eq!(r.value, "\u{00b5}-Ziq");
        assert_eq!(r.drift.expect("drift").on_disk, "\u{03bc}\u{2010}Ziq");
    }

    #[test]
    fn scan_reports_nothing_when_they_agree() {
        let r = resolve_curated_str("title", "Grush", Some("Grush"), false);
        assert_eq!(r.value, "Grush");
        assert!(r.drift.is_none());
    }

    #[test]
    fn scan_reports_nothing_when_the_file_has_no_tag() {
        let r = resolve_curated_str("title", "Grush", None, false);
        assert_eq!(r.value, "Grush");
        assert!(r.drift.is_none(), "an absent tag is not a disagreement");
    }

    // ---- explicit Refresh (trust_files = true): the file wins -------------

    #[test]
    fn explicit_refresh_takes_the_file_value() {
        let r = resolve_curated_str(
            "title",
            "Solo Piano",
            Some("Solo Piano (Deluxe Version)"),
            true,
        );
        assert_eq!(r.value, "Solo Piano (Deluxe Version)");
        assert!(r.drift.is_none(), "an applied change is not drift");
    }

    #[test]
    fn explicit_refresh_keeps_db_when_the_file_has_no_tag() {
        let r = resolve_curated_str("title", "Grush", None, true);
        assert_eq!(r.value, "Grush");
    }

    // ---- year: same guard, but a gap is still filled ----------------------

    #[test]
    fn scan_keeps_curated_year_and_reports_drift() {
        // Curated original-release year vs a reissue's DATE tag.
        let r = resolve_curated_year(Some(1994), Some(2011), false);
        assert_eq!(r.value, Some(1994));
        let d = r.drift.expect("drift");
        assert_eq!((d.current.as_str(), d.on_disk.as_str()), ("1994", "2011"));
    }

    #[test]
    fn scan_backfills_a_missing_year_without_calling_it_drift() {
        let r = resolve_curated_year(None, Some(1994), false);
        assert_eq!(r.value, Some(1994), "filling a gap is not overwriting");
        assert!(r.drift.is_none());
    }

    // ---- write mine to file: only the drifting fields, only DB values ------

    #[test]
    fn curated_edits_touch_only_the_drifting_fields() {
        let e = curated_edits("Voodoo Ray", "A Guy Called Gerald", Some(1988), &ch(&["title"]));
        assert_eq!(e.album.as_deref(), Some("Voodoo Ray"));
        assert!(e.artist.is_none() && e.year.is_none(), "untouched fields stay None");
        assert!(e.label.is_none() && e.disc_number.is_none() && e.disc_total.is_none());
    }

    #[test]
    fn curated_edits_carry_year_and_artist_when_they_drift() {
        let e = curated_edits("Head Hunters", "Herbie Hancock", Some(1973), &ch(&["year", "artist"]));
        assert_eq!(e.year.as_deref(), Some("1973"));
        assert_eq!(e.artist.as_deref(), Some("Herbie Hancock"));
        assert!(e.album.is_none());
    }

    #[test]
    fn curated_edits_never_clear_a_year_the_db_lacks() {
        // An empty string would CLEAR the tag; a missing DB year must be a no-op.
        let e = curated_edits("X", "Y", None, &ch(&["year"]));
        assert!(e.year.is_none());
        assert!(!has_edits(&e));
    }

    #[test]
    fn every_writable_field_has_a_vorbis_name() {
        // The FLAC path refuses a key it cannot name, so a field added to
        // TagEdits without a Vorbis name would fail every FLAC write.
        let all = TagEdits {
            album: Some("a".into()),
            artist: Some("b".into()),
            year: Some("1999".into()),
            label: Some("c".into()),
            disc_number: Some("1".into()),
            disc_total: Some("2".into()),
        };
        for (field, key, _) in edit_items_for(&all, Path::new("x/01.flac")) {
            assert!(vorbis_key(&key).is_some(), "{field} has no Vorbis name");
        }
    }

    #[test]
    fn scan_year_absent_on_both_sides() {
        let r = resolve_curated_year(None, None, false);
        assert_eq!(r.value, None);
        assert!(r.drift.is_none());
    }

    #[test]
    fn explicit_refresh_takes_the_file_year() {
        let r = resolve_curated_year(Some(1994), Some(2011), true);
        assert_eq!(r.value, Some(2011));
        assert!(r.drift.is_none());
    }

    // ---- video-only releases ---------------------------------------------

    fn discover_in(name: &str, files: &[&str], library: bool) -> Vec<(String, usize, usize)> {
        let base = std::env::temp_dir().join(format!("ndisc-discover-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for f in files {
            let p = base.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        let roots = if library { vec![base.clone()] } else { vec![] };
        let out = discover_releases(&base, &roots)
            .into_iter()
            .map(|(d, m)| {
                let rel = d.strip_prefix(&base).unwrap().to_string_lossy().into_owned();
                (rel, m.audio.len(), m.video.len())
            })
            .collect();
        let _ = std::fs::remove_dir_all(&base);
        out
    }

    #[test]
    fn a_video_only_folder_is_discovered() {
        assert_eq!(
            discover_in(
                "plain",
                &["VA/X-MIX-01/a.avi", "VA/X-MIX-03/c.MKV", "VA/X-MIX-03/c.ndj", "B/Album/1.flac", "B/Album/v.mp4"],
                true,
            ),
            [
                ("B/Album".to_string(), 1, 0),
                ("VA/X-MIX-01".to_string(), 0, 1),
                ("VA/X-MIX-03".to_string(), 0, 1),
            ]
        );
    }

    #[test]
    fn loose_and_placeholder_videos_are_not_releases() {
        assert!(discover_in("skip", &["loose.mp4", "Plaid/Unknown Album/Itsu.m4v"], true).is_empty());
        // Audio in an "Unknown Album" folder still imports, as it always has.
        assert_eq!(
            discover_in("skip-audio", &["Plaid/Unknown Album/1.mp3"], true),
            [("Plaid/Unknown Album".to_string(), 1, 0)]
        );
    }

    #[test]
    fn a_video_folder_inside_a_release_is_not_its_own() {
        assert_eq!(
            discover_in("nested", &["A/Album/1.flac", "A/Album/Videos/v.mp4"], true),
            [("A/Album".to_string(), 1, 0)]
        );
        // …but a loose file in the artist folder hides nothing.
        assert_eq!(
            discover_in("artist", &["A/loose.mp3", "A/Film/v.mp4"], true),
            [("A".to_string(), 1, 0), ("A/Film".to_string(), 0, 1)]
        );
    }

    #[test]
    fn discs_collapse_with_or_without_audio() {
        assert_eq!(
            discover_in("discs", &["A/Set/CD1/1.flac", "A/Set/CD2/v.mp4", "A/Film/Disc 1/v.mp4", "A/Film/Disc 2/v.mp4"], false),
            [("A/Film".to_string(), 0, 2), ("A/Set".to_string(), 1, 0)]
        );
    }

    #[test]
    fn a_video_only_release_is_still_refreshed() {
        // The Warp "Artificial Intelligence (Motion)" case: one .mp4, no audio.
        // Bailing here froze video_count — an EMITTED tag — at whatever import
        // set it, on a published release, undetectably.
        assert!(
            !refresh_has_nothing(false, true),
            "a folder with video but no audio must still be refreshed"
        );
    }

    #[test]
    fn a_folder_with_neither_is_given_up_on() {
        assert!(refresh_has_nothing(false, false));
    }

    #[test]
    fn audio_is_enough_on_its_own() {
        assert!(!refresh_has_nothing(true, false));
        assert!(!refresh_has_nothing(true, true));
    }

    // ---- track_total ------------------------------------------------------

    #[test]
    fn no_audio_never_writes_zero_over_a_real_total() {
        // A video-only release has no TRACKTOTAL to read; the present count is
        // 0, and writing that over a catalogue total would be data loss.
        assert_eq!(
            resolve_track_total(Some(10), None, 0, false, false),
            Some(10)
        );
    }

    #[test]
    fn discogs_still_owns_the_total_when_linked() {
        assert_eq!(
            resolve_track_total(Some(10), Some(3), 3, true, true),
            Some(10)
        );
    }

    #[test]
    fn an_unlinked_release_takes_the_tag_total_then_the_present_count() {
        assert_eq!(resolve_track_total(Some(1), Some(12), 9, false, true), Some(12));
        assert_eq!(resolve_track_total(Some(1), None, 9, false, true), Some(9));
    }

    #[test]
    fn track_total_is_capped() {
        assert_eq!(resolve_track_total(None, Some(500), 3, false, true), Some(99));
    }

    // ---- format: a codec must never overwrite a pressing ------------------

    #[test]
    fn codec_strings_are_recognised() {
        for s in ["FLAC 16/44.1", "MP3 320", "mp3 213", "ALAC", "FLAC 24/44.1"] {
            assert!(looks_like_codec(s), "{s:?} should read as a codec");
        }
    }

    #[test]
    fn pressing_strings_are_not_codecs() {
        // The real values the audit recovered from the relays.
        for s in [
            "12\"", "2xLP, Album, Gat", "7\", Single, W/Lbl", "12\", Ltd, Whi",
            "LP, Album", "12\", EP, Ltd, Num, Cle", "Cass, Mixed", "VHS, PAL",
        ] {
            assert!(!looks_like_codec(s), "{s:?} must not read as a codec");
        }
    }

    #[test]
    fn a_codec_name_inside_a_longer_word_is_not_a_codec() {
        assert!(!looks_like_codec("Flacon"));
        assert!(!looks_like_codec("MP3Players"));
    }

    // ---- the stale invariant ---------------------------------------------

    #[test]
    fn every_emitted_tag_marks_a_published_release_stale() {
        for f in ["artist", "title", "year", "format", "label", "tracks"] {
            assert!(
                refresh_marks_stale(&ch(&[f]), false),
                "changing the emitted tag `{f}` must mark the release stale"
            );
        }
    }

    #[test]
    fn video_marks_stale_only_when_its_emitted_truth_flips() {
        // Only the >0 truth of the video count is published, so 2 -> 3 is not
        // a wire change, but 0 -> 1 is.
        assert!(!refresh_marks_stale(&ch(&["video"]), false));
        assert!(refresh_marks_stale(&ch(&["video"]), true));
    }

    #[test]
    fn local_only_fields_do_not_mark_stale() {
        // Neither is an emitted tag: the event carries `image`
        // (= cover_art_url) and `tracks` (= track_count).
        assert!(!refresh_marks_stale(
            &ch(&["cover_art_path", "track_total", "notes", "source"]),
            false
        ));
        assert!(!refresh_marks_stale(&[], false));
    }

    #[test]
    fn a_mixed_change_set_still_marks_stale() {
        assert!(refresh_marks_stale(&ch(&["cover_art_path", "title"]), false));
    }
}

#[cfg(test)]
mod discogs_null_lists {
    use super::DiscogsRelease;

    // Discogs release 93710 sends `"descriptions": null` on its CD format.
    #[test]
    fn null_lists_read_as_empty() {
        let json = r#"{"tracklist": null, "labels": null, "formats": [
            {"name": "Vinyl", "qty": "1", "descriptions": ["12\""]},
            {"name": "CD", "qty": "1", "descriptions": null}]}"#;
        let r: DiscogsRelease = serde_json::from_str(json).expect("parses");
        assert_eq!(r.formats.len(), 2);
        assert!(r.formats[1].descriptions.is_empty());
        assert!(r.tracklist.is_empty() && r.labels.is_empty());
    }
}

#[cfg(test)]
mod enrich_missing_selection {
    use super::{
        discogs_owns_total, ensure_discogs_enrichments, record_enrichment, resolve_track_total,
        ENRICH_MISSING_SQL, SCHEMA,
    };
    use rusqlite::Connection;

    fn picked(c: &Connection) -> Vec<i64> {
        let mut st = c.prepare(ENRICH_MISSING_SQL).unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    }

    #[test]
    fn picks_only_never_enriched_or_relinked() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO releases (id, artist, title, medium, discogs_id)
             VALUES (1, 'a', 'linked before the table', 'digital', 100),
                    (2, 'b', 'unlinked', 'digital', NULL);",
        )
        .unwrap();
        // First open records every linked release as done.
        ensure_discogs_enrichments(&c).unwrap();
        assert!(picked(&c).is_empty());
        // A new link is picked up; enriching it clears it, with no disc count.
        c.execute("UPDATE releases SET discogs_id = 200 WHERE id = 2", []).unwrap();
        assert_eq!(picked(&c), vec![2]);
        record_enrichment(&c, 2, 200).unwrap();
        assert!(picked(&c).is_empty());
        // Re-linking to a different Discogs release picks it up again.
        c.execute("UPDATE releases SET discogs_id = 101 WHERE id = 1", []).unwrap();
        assert_eq!(picked(&c), vec![1]);
        // A second open leaves the table as it is.
        ensure_discogs_enrichments(&c).unwrap();
        assert_eq!(picked(&c), vec![1]);
    }

    #[test]
    fn discogs_owns_the_total_only_once_it_supplied_it() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_discogs_enrichments(&c).unwrap();
        c.execute_batch(
            "INSERT INTO releases (id, artist, title, medium, discogs_id)
             VALUES (1, 'a', 'linked, never enriched', 'digital', 100),
                    (2, 'b', 'unlinked', 'digital', NULL);",
        )
        .unwrap();
        // Linked after the table existed and never enriched: not Discogs's.
        assert!(!discogs_owns_total(&c, 1, Some(100)));
        assert!(!discogs_owns_total(&c, 2, None));
        // So a refresh lets the files correct the stale import total
        // (no TRACKTOTAL tag, 14 files present).
        assert_eq!(
            resolve_track_total(Some(23), None, 14, discogs_owns_total(&c, 1, Some(100)), true),
            Some(14)
        );
        // Once enriched from that link, Discogs owns it.
        record_enrichment(&c, 1, 100).unwrap();
        assert!(discogs_owns_total(&c, 1, Some(100)));
        assert_eq!(
            resolve_track_total(Some(14), Some(3), 3, discogs_owns_total(&c, 1, Some(100)), true),
            Some(14)
        );
        // A re-link to another Discogs release hands it back to the files.
        assert!(!discogs_owns_total(&c, 1, Some(101)));
    }
}

#[cfg(test)]
mod release_link_box {
    use super::{
        ensure_column, merge_links, params, parse_link_input, preview_link, read_link_state,
        with_link_first, without_link, write_link_state, Connection, LinkInput, LinkState,
        SourcePreview, MAX_LINKS, SCHEMA,
    };

    const MB: &str = "69b0805a-0c4b-4047-8bdb-fb55824f0213";

    #[test]
    fn sorts_the_three_kinds() {
        assert_eq!(parse_link_input("1512644"), Ok(LinkInput::Discogs(1512644)));
        assert_eq!(
            parse_link_input("https://www.discogs.com/release/1512644-Nik-Turners-Sphynx-Xitintoday?redirected=true"),
            Ok(LinkInput::Discogs(1512644))
        );
        assert_eq!(parse_link_input("https://www.discogs.com/fr/release/42"), Ok(LinkInput::Discogs(42)));
        assert_eq!(parse_link_input("discogs:release:7"), Ok(LinkInput::Discogs(7)));
        assert_eq!(parse_link_input(MB), Ok(LinkInput::MusicBrainz(MB.into())));
        assert_eq!(
            parse_link_input(&format!("https://musicbrainz.org/release/{}", MB.to_uppercase())),
            Ok(LinkInput::MusicBrainz(MB.into()))
        );
        assert_eq!(
            parse_link_input("https://nikturnermusic.bandcamp.com/album/xitintoday?from=search#x"),
            Ok(LinkInput::Store("https://nikturnermusic.bandcamp.com/album/xitintoday".into()))
        );
        assert_eq!(
            parse_link_input("moatun7.bandcamp.com/track/a-song"),
            Ok(LinkInput::Store("https://moatun7.bandcamp.com/track/a-song".into()))
        );
        assert_eq!(parse_link_input("  "), Ok(LinkInput::Clear));
        // Apple Music: any country, song pointer dropped, saved country-free.
        let apple = Ok(LinkInput::Store("https://music.apple.com/album/356347307".into()));
        assert_eq!(parse_link_input("https://music.apple.com/gb/album/midori-no-okinawa-ep/356347307"), apple);
        assert_eq!(parse_link_input("https://music.apple.com/tm/album/midori-no-okinawa-ep/356347307?i=356347310"), apple);
        assert_eq!(parse_link_input("https://music.apple.com/album/356347307"), apple);
        assert_eq!(parse_link_input("https://itunes.apple.com/gb/album/midori/id356347307?uo=4"), apple);
        assert_eq!(
            parse_link_input("https://classical.music.apple.com/in/album/978526152"),
            Ok(LinkInput::Store("https://music.apple.com/album/978526152".into()))
        );
        // Spotify: share code and intl prefix dropped; id case kept.
        let spot = Ok(LinkInput::Store("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy".into()));
        assert_eq!(parse_link_input("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy?si=Xyz123"), spot);
        assert_eq!(parse_link_input("https://open.spotify.com/intl-de/album/4aawyAB9vmqN3uQ7FjRGTy"), spot);
        assert_eq!(parse_link_input("spotify:album:4aawyAB9vmqN3uQ7FjRGTy"), spot);
        // Discogs shop: its own numbering, so a store link, never a release id.
        assert_eq!(
            parse_link_input("https://newreleases.discogs.com/release/772392-cracker-greenland?x=1"),
            Ok(LinkInput::Store("https://newreleases.discogs.com/release/772392".into()))
        );
    }

    #[test]
    fn wrong_kinds_explain_themselves() {
        let err = |s: &str| parse_link_input(s).unwrap_err();
        assert_eq!(err("https://www.discogs.com/master/"), "Not a Discogs release or master URL!");
        assert_eq!(err("https://www.discogs.com/master/view/1386146"), "Not a Discogs release or master URL!");
        assert_eq!(err("https://www.discogs.com/artist/152246"), "Not a Discogs release or master URL!");
        assert_eq!(err("https://musicbrainz.org/release-group/not-a-uuid"), "Not a MB release or release group URL!");
        assert_eq!(err("https://musicbrainz.org/artist/14fcc498-17c7-41b0-aaec-25f14d679bd5"), "Not a MB release or release group URL!");
        assert_eq!(err("https://musicbrainz.org/release/not-a-uuid"), "Not a MB release or release group URL!");
        assert_eq!(err("https://nikturnermusic.bandcamp.com/"), "Not a Bandcamp album/track URL!");
        // Sites with their own rules can't come in as "any other site".
        assert_eq!(err("https://bandcamp.com/download?id=1&sig=abc"), "Not a supported release URL!");
        assert_eq!(err("https://bandcamp.com/someone/purchases"), "Not a supported release URL!");
        assert_eq!(err("https://account.apple.com/x"), "Not a supported release URL!");
        assert_eq!(err("https://www.spotify.com/account/overview"), "Not a supported release URL!");
        assert_eq!(err("hello"), "Not a supported release URL!");
        assert_eq!(err("https://music.apple.com/gb/artist/seijin-noborikawa/356347293"), "Not an Apple Music album URL!");
        assert_eq!(err("https://music.apple.com/gb/playlist/x/pl.u-abc"), "Not an Apple Music album URL!");
        assert_eq!(err("https://open.spotify.com/artist/0OdUWJ0sBjDrqHygGUXeCF"), "Not a Spotify album URL!");
        assert_eq!(err("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"), "Not a Spotify album URL!");
        assert_eq!(err("spotify:artist:0OdUWJ0sBjDrqHygGUXeCF"), "Not a Spotify album URL!");
        assert_eq!(err("https://spotify.link/AbCdEf"), "Use the full Spotify album URL!");
        assert_eq!(err("https://newreleases.discogs.com/"), "Not a Discogs shop release URL!");
        assert_eq!(err("https://blog.discogs.com/release/123"), "Not a supported release URL!");
    }

    #[test]
    fn masters_and_release_groups_are_references_never_ids() {
        let master = Ok(LinkInput::Reference("https://www.discogs.com/master/3644829".into()));
        assert_eq!(parse_link_input("https://www.discogs.com/master/3644829"), master);
        assert_eq!(parse_link_input("discogs.com/fr/master/3644829-Some-Name?x=1#y"), master);
        assert_eq!(
            parse_link_input("https://musicbrainz.org/release-group/BA3FB21F-8C7D-46B9-8F64-5C46B012BE9E"),
            Ok(LinkInput::Reference(
                "https://musicbrainz.org/release-group/ba3fb21f-8c7d-46b9-8f64-5c46b012be9e".into()
            ))
        );
    }

    #[test]
    fn any_other_https_page_is_tidied_and_becomes_a_source() {
        assert_eq!(
            parse_link_input("https://tidal.com/album/123?utm_source=share"),
            Ok(LinkInput::Store("https://tidal.com/album/123".into()))
        );
        assert!(parse_link_input("https://example.com/record?token=abc").is_err());
    }

    fn route_link(cur: &LinkState, input: LinkInput) -> LinkState {
        super::route_link(cur, input).unwrap()
    }

    fn st(d: Option<i64>, m: Option<&str>, s: Option<&str>) -> LinkState {
        LinkState { discogs_id: d, musicbrainz_release_id: m.map(Into::into), source: s.map(Into::into), more_links: Vec::new() }
    }

    fn more(mut s: LinkState, links: &[&str]) -> LinkState {
        s.more_links = links.iter().map(|l| l.to_string()).collect();
        s
    }

    #[test]
    fn routes_into_the_right_field() {
        let bc = "https://x.bandcamp.com/album/y";
        let dg = "https://www.discogs.com/release/5";
        let mb = format!("https://musicbrainz.org/release/{MB}");
        // Discogs fills an empty or catalogue-made source, never a user one.
        assert_eq!(route_link(&st(None, None, None), LinkInput::Discogs(5)), st(Some(5), None, Some(dg)));
        assert_eq!(route_link(&st(None, Some(MB), Some(&mb)), LinkInput::Discogs(5)), st(Some(5), Some(MB), Some(dg)));
        assert_eq!(route_link(&st(None, None, Some(bc)), LinkInput::Discogs(5)), st(Some(5), None, Some(bc)));
        // MusicBrainz fills only an empty (or MusicBrainz-made) source.
        assert_eq!(route_link(&st(None, None, None), LinkInput::MusicBrainz(MB.into())), st(None, Some(MB), Some(&mb)));
        assert_eq!(route_link(&st(Some(5), None, Some(dg)), LinkInput::MusicBrainz(MB.into())), st(Some(5), Some(MB), Some(dg)));
        // Bandcamp always becomes the source and leaves the ids alone.
        assert_eq!(route_link(&st(Some(5), Some(MB), Some(dg)), LinkInput::Store(bc.into())), st(Some(5), Some(MB), Some(bc)));
    }

    #[test]
    fn a_shop_source_is_never_treated_as_catalogue_made() {
        let shop = "https://newreleases.discogs.com/release/772392";
        // Linking a Discogs release keeps the shop link as the source…
        assert_eq!(route_link(&st(None, None, Some(shop)), LinkInput::Discogs(5)), st(Some(5), None, Some(shop)));
        // …and clearing the Discogs id leaves it alone.
        assert_eq!(route_link(&st(Some(5), None, Some(shop)), LinkInput::Clear), st(None, None, Some(shop)));
        assert!(super::is_discogs_release_url("https://www.discogs.com/release/5"));
        assert!(super::is_discogs_release_url("https://www.discogs.com/fr/release/5-x"));
        assert!(!super::is_discogs_release_url(shop));
    }

    #[test]
    fn clearing_removes_the_shown_id_and_its_source() {
        let dg = "https://www.discogs.com/release/5";
        let mb = format!("https://musicbrainz.org/release/{MB}");
        let bc = "https://x.bandcamp.com/album/y";
        assert_eq!(route_link(&st(Some(5), Some(MB), Some(dg)), LinkInput::Clear), st(None, Some(MB), Some(&mb)));
        assert_eq!(route_link(&st(Some(5), None, Some(dg)), LinkInput::Clear), st(None, None, None));
        assert_eq!(route_link(&st(None, Some(MB), Some(&mb)), LinkInput::Clear), st(None, None, None));
        assert_eq!(route_link(&st(Some(5), None, Some(bc)), LinkInput::Clear), st(None, None, Some(bc)));
    }

    #[test]
    fn only_a_link_to_its_own_id_repeats_the_id() {
        let mb = format!("https://musicbrainz.org/release/{MB}");
        for (state, repeats) in [
            (st(Some(5), None, Some("https://www.discogs.com/release/5")), true),
            (st(Some(5), None, Some("http://discogs.com/fr/release/5-x?y=1")), true),
            (st(None, Some(MB), Some(&mb)), true),
            (st(Some(5), None, Some("https://www.discogs.com/release/55")), false),
            (st(None, None, Some("https://www.discogs.com/release/5")), false),
            (st(Some(5), None, Some("https://www.discogs.com/master/5")), false),
            (st(Some(5), None, Some("https://newreleases.discogs.com/release/5")), false),
            (st(Some(5), None, Some("5")), false),
            (st(Some(5), None, None), false),
        ] {
            assert_eq!(state.source_repeats_id(), repeats, "{state:?}");
        }
        // A link to another release is a reference, so a new id keeps it.
        let other = "https://www.discogs.com/release/7";
        assert_eq!(route_link(&st(None, None, Some(other)), LinkInput::Discogs(5)), st(Some(5), None, Some(other)));
        // A repeated id follows the id when it changes.
        assert_eq!(
            route_link(&st(Some(5), None, Some("https://www.discogs.com/release/5")), LinkInput::Discogs(6)),
            st(Some(6), None, Some("https://www.discogs.com/release/6"))
        );
    }

    const MASTER: &str = "https://www.discogs.com/master/9";
    const DG: &str = "https://www.discogs.com/release/5";
    const BC: &str = "https://x.bandcamp.com/album/y";
    const AP: &str = "https://music.apple.com/album/1";

    #[test]
    fn a_link_is_added_and_never_replaces_one() {
        // First when there's nothing there, or only the repeated id. The id stays.
        for input in [LinkInput::Reference(MASTER.into()), LinkInput::Store(MASTER.into())] {
            let (LinkInput::Reference(u) | LinkInput::Store(u)) = &input else { unreachable!() };
            let add = |s: LinkState| route_link(&s, LinkInput::Store(u.clone()));
            assert_eq!(add(st(None, None, None)), st(None, None, Some(MASTER)));
            assert_eq!(add(st(None, None, Some("  "))), st(None, None, Some(MASTER)));
            assert_eq!(add(st(Some(5), None, Some(DG))), st(Some(5), None, Some(MASTER)));
        }
        // After any real one, in the order added.
        let two = route_link(&st(None, None, Some(MASTER)), LinkInput::Store(BC.into()));
        assert_eq!(two, more(st(None, None, Some(MASTER)), &[BC]));
        let three = route_link(&two, LinkInput::Store(AP.into()));
        assert_eq!(three, more(st(None, None, Some(MASTER)), &[BC, AP]));
        // The same link again, first or further on, changes nothing.
        for again in [MASTER, BC, AP] {
            assert_eq!(route_link(&three, LinkInput::Store(again.into())), three);
        }
        // An id set or cleared later leaves them alone.
        let with_id = route_link(&three, LinkInput::Discogs(5));
        assert_eq!(with_id, more(st(Some(5), None, Some(MASTER)), &[BC, AP]));
        assert_eq!(route_link(&with_id, LinkInput::Clear), three);
    }

    #[test]
    fn a_sixth_link_is_refused() {
        let mut s = st(None, None, None);
        for i in 0..MAX_LINKS {
            s = route_link(&s, LinkInput::Store(format!("https://e.com/{i}")));
        }
        assert_eq!(s.links().len(), MAX_LINKS);
        assert!(super::route_link(&s, LinkInput::Store(BC.into())).is_err());
        assert_eq!(super::route_link(&s, LinkInput::Store("https://e.com/3".into())), Ok(s.clone()));
    }

    #[test]
    fn a_source_that_comes_to_repeat_the_id_gives_way_to_the_next_link() {
        // Release 5 was a reference; now it is the exact release.
        let s = more(st(None, None, Some(DG)), &[BC, AP]);
        assert_eq!(route_link(&s, LinkInput::Discogs(5)), more(st(Some(5), None, Some(BC)), &[AP]));
    }

    #[test]
    fn links_are_reordered_and_removed() {
        let s = more(st(Some(5), None, Some(MASTER)), &[BC, AP]);
        assert_eq!(with_link_first(&s, AP), more(st(Some(5), None, Some(AP)), &[MASTER, BC]));
        assert_eq!(with_link_first(&s, MASTER), s);
        assert_eq!(with_link_first(&s, "https://gone"), s);
        assert_eq!(without_link(&s, BC), more(st(Some(5), None, Some(MASTER)), &[AP]));
        assert_eq!(without_link(&s, MASTER), more(st(Some(5), None, Some(BC)), &[AP]));
        assert_eq!(without_link(&s, "https://gone"), s);
    }

    #[test]
    fn a_merge_keeps_both_releases_links() {
        let bandcamp = st(None, None, Some(BC));
        let apple = more(st(None, None, Some(AP)), &[BC, MASTER]);
        assert_eq!(merge_links(&bandcamp, &apple).unwrap(), [BC, AP, MASTER]);
        // A source that only repeats its release's id isn't a link to keep.
        assert_eq!(merge_links(&bandcamp, &st(Some(5), None, Some(DG))).unwrap(), [BC]);
        assert!(merge_links(&st(None, None, None), &st(Some(5), None, Some(DG))).unwrap().is_empty());
        let many = more(st(None, None, Some("https://a")), &["https://b", "https://c", "https://d"]);
        assert!(merge_links(&many, &apple).is_err());
    }

    /// Only the first link is published, so only a change to it (or an id)
    /// makes a published release need publishing again.
    #[test]
    fn a_further_link_leaves_a_published_release_published() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for col in ["musicbrainz_release_id", "more_links", "publish_state", "last_published_naddr"] {
            ensure_column(&c, "releases", col, "TEXT").unwrap();
        }
        ensure_column(&c, "releases", "last_published_at", "INTEGER").unwrap();
        c.execute("INSERT INTO releases (id, artist, title, source, publish_state) VALUES (1, 'A', 'T', ?1, 'published')", params![MASTER]).unwrap();
        let state = || -> String { c.query_row("SELECT publish_state FROM releases", [], |r| r.get(0)).unwrap() };
        let apply = |f: &dyn Fn(&LinkState) -> LinkState| {
            let cur = read_link_state(&c, 1).unwrap();
            let next = f(&cur);
            write_link_state(&c, 1, &cur, &next).unwrap();
            assert_eq!(read_link_state(&c, 1).unwrap(), next);
        };
        apply(&|s| route_link(s, LinkInput::Store(BC.into())));
        apply(&|s| route_link(s, LinkInput::Store(AP.into())));
        apply(&|s| without_link(s, AP));
        assert_eq!(state(), "published");
        apply(&|s| with_link_first(s, BC));
        assert_eq!(state(), "stale");
    }

    /// NDISC_TEST_DB is a COPY of a catalogue: gives every release a further
    /// link and takes it away again, and checks nothing published moved.
    #[test]
    #[ignore]
    fn a_copied_catalogue_gains_and_loses_a_link() {
        let mut c = Connection::open(std::env::var("NDISC_TEST_DB").unwrap()).unwrap();
        ensure_column(&c, "releases", "more_links", "TEXT").unwrap();
        let all = |c: &Connection| -> Vec<(i64, Option<String>, Option<String>, Option<String>)> {
            c.prepare("SELECT id, source, publish_state, last_published_naddr FROM releases ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let before = all(&c);
        let tx = c.transaction().unwrap();
        let (mut real, mut first) = (0, 0);
        for (id, ..) in &before {
            let cur = read_link_state(&tx, *id).unwrap();
            assert_eq!(cur.clone().settled(), cur);
            if !cur.has_real_source() {
                first += 1;
                continue;
            }
            real += 1;
            let next = route_link(&cur, LinkInput::Store("https://e.com/x".into()));
            write_link_state(&tx, *id, &cur, &next).unwrap();
            assert_eq!(read_link_state(&tx, *id).unwrap(), next);
        }
        assert_eq!(all(&tx), before);
        for (id, ..) in &before {
            let cur = read_link_state(&tx, *id).unwrap();
            write_link_state(&tx, *id, &cur, &without_link(&cur, "https://e.com/x")).unwrap();
        }
        assert_eq!(all(&tx), before);
        println!("{real} releases with a real link, {first} without one");
    }

    #[test]
    fn removing_the_last_link_leaves_the_id_link() {
        let mb = format!("https://musicbrainz.org/release/{MB}");
        assert_eq!(without_link(&st(None, None, Some(BC)), BC), st(None, None, None));
        assert_eq!(without_link(&st(Some(5), Some(MB), Some(BC)), BC), st(Some(5), Some(MB), Some(DG)));
        assert_eq!(without_link(&st(None, Some(MB), Some(BC)), BC), st(None, Some(MB), Some(&mb)));
        // Nothing real to remove.
        assert_eq!(without_link(&st(Some(5), None, Some(DG)), DG), st(Some(5), None, Some(DG)));
    }

    #[test]
    fn the_preview_shows_what_saving_would_do() {
        let dg = "https://www.discogs.com/release/5";
        let bc = "https://x.bandcamp.com/album/y";
        let preview = |s: &LinkState, v: &str| preview_link(s, v).unwrap();
        // Ids need no look first, and neither does clearing one.
        assert_eq!(preview(&st(None, None, None), "5"), None);
        assert_eq!(preview(&st(Some(5), None, Some(dg)), ""), None);
        // Replacing a repeated id isn't replacing a source.
        assert_eq!(
            preview(&st(Some(5), None, Some(dg)), "https://tidal.com/album/1?utm_source=x"),
            Some(SourcePreview {
                url: "https://tidal.com/album/1".into(),
                site: "Tidal".into(),
                position: 1,
                unchanged: false,
            })
        );
        let over = preview(&st(None, None, Some(bc)), "https://tidal.com/album/1").unwrap();
        assert_eq!((over.position, over.unchanged), (2, false));
        let same = preview(&st(None, None, Some(bc)), bc).unwrap();
        assert!(same.unchanged && same.position == 1);
        // A refusal comes before anything is saved.
        assert!(preview_link(&st(None, None, Some(bc)), "https://www.discogs.com/artist/9").is_err());
        // What the preview shows is what gets saved, and saving it again is a no-op.
        for v in ["https://example.com/p?id=1&gclid=2", "https://example.com/p?q=a%20b", "https://www.discogs.com/fr/master/9-x"] {
            let url = preview(&st(None, None, None), v).unwrap().url;
            assert!(preview(&st(None, None, Some(&url)), &url).unwrap().unchanged, "{url}");
        }
    }
}

#[cfg(test)]
mod folder_key_tests {
    use super::*;

    const NFC: &str = "Bj\u{f6}rk";
    const NFD: &str = "Bjo\u{308}rk";

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ndisc-key-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn known(used: &[&Path], ignored: &[&Path]) -> KnownFolders {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for p in used {
            c.execute("INSERT INTO releases (artist, title, file_path) VALUES ('A', 'T', ?1)", params![p.to_str()])
                .unwrap();
        }
        for p in ignored {
            c.execute("INSERT INTO merged_paths (path) VALUES (?1)", params![p.to_str()]).unwrap();
        }
        KnownFolders::load(&c).unwrap()
    }

    /// The Mac's 52 duplicates of 2026-12-30: an Apple Music export wrote the
    /// path one way, the scan found it another, and each folder came in twice.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_accent_or_a_case_written_another_way_is_the_same_folder() {
        let d = temp("spelling");
        std::fs::create_dir_all(d.join(NFC).join("Volta")).unwrap();
        std::fs::create_dir_all(d.join("NISENNENMONDAI")).unwrap();
        let k = known(&[&d.join(NFD).join("Volta")], &[&d.join("Nisennenmondai")]);
        assert!(k.used.contains(&folder_key(&d.join(NFC).join("Volta"))));
        assert!(k.ignored.contains(&folder_key(&d.join("NISENNENMONDAI"))));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Elsewhere the two spellings can be two folders, and both are releases.
    #[cfg(target_os = "linux")]
    #[test]
    fn two_real_folders_stay_two() {
        let d = temp("two");
        std::fs::create_dir_all(d.join(NFC)).unwrap();
        std::fs::create_dir_all(d.join(NFD)).unwrap();
        let k = known(&[&d.join(NFD)], &[]);
        assert!(!k.used.contains(&folder_key(&d.join(NFC))));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_that_is_not_there_is_compared_as_written() {
        let d = temp("gone");
        let k = known(&[&d.join("A/Gone")], &[&d.join("A/Merged")]);
        assert!(k.used.contains(&folder_key(&d.join("A/Gone"))));
        assert!(k.ignored.contains(&folder_key(&d.join("A/Merged"))));
        assert!(!k.used.contains(&folder_key(&d.join("A/Other"))));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// NDISC_TEST_DB is a COPY of a catalogue: scans each library root the way
    /// a rescan does and prints what it would add, by the old rule and the new.
    #[test]
    #[ignore]
    fn what_a_rescan_would_add_to_a_copied_catalogue() {
        let c = Connection::open(std::env::var("NDISC_TEST_DB").unwrap()).unwrap();
        let k = KnownFolders::load(&c).unwrap();
        let text: HashSet<String> = c
            .prepare("SELECT file_path FROM releases WHERE file_path IS NOT NULL UNION SELECT path FROM merged_paths")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let roots: Vec<PathBuf> = std::env::var("NDISC_ROOTS").unwrap().split(':').map(PathBuf::from).collect();
        for root in &roots {
            let found = discover_releases(root, &roots);
            let old = found.keys().filter(|d| !text.contains(d.to_string_lossy().as_ref())).count();
            let new: Vec<_> = found
                .keys()
                .filter(|d| {
                    let key = folder_key(d);
                    !k.used.contains(&key) && !k.ignored.contains(&key)
                })
                .collect();
            println!("{}: {} folders, old rule adds {old}, new rule adds {}: {new:?}", root.display(), found.len(), new.len());
        }
    }
}

#[cfg(test)]
mod folder_user_tests {
    use super::*;

    fn library(name: &str) -> (PathBuf, Connection) {
        let d = std::env::temp_dir().join(format!("ndisc-shared-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["VA/DVD", "VA/DVD 2", "VA/Box/Extra", "VA/Solo"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE releases (id INTEGER PRIMARY KEY, artist TEXT, title TEXT, file_path TEXT)")
            .unwrap();
        for (id, title, path) in [
            (1, "Mix 1", "VA/DVD"),
            (2, "The DVD", "VA/DVD/"),
            (3, "DVD 2", "VA/DVD 2"),
            (4, "Box", "VA/Box"),
            (5, "Extra", "VA/Box/Extra"),
            (6, "Solo", "VA/Solo"),
        ] {
            c.execute(
                "INSERT INTO releases VALUES (?1, 'VA', ?2, ?3)",
                params![id, title, format!("{}/{path}", d.display())],
            )
            .unwrap();
        }
        c.execute("INSERT INTO releases VALUES (7, 'VA', 'No folder', NULL)", []).unwrap();
        (d, c)
    }

    #[test]
    fn a_folder_two_entries_share_is_neither_s_to_trash() {
        let (d, c) = library("same");
        let users = folder_users(&c, &d.join("VA/DVD"), Some(1)).unwrap();
        // Not "DVD 2": its name only starts the same way.
        assert_eq!(users.iter().map(|u| (u.id, u.same)).collect::<Vec<_>>(), vec![(2, true)]);
        let why = refuse_if_used(&c, &d.join("VA/DVD"), Some(1)).unwrap_err();
        assert!(why.contains("The DVD"), "{why}");
        assert!(refuse_if_used(&c, &d.join("VA/DVD"), Some(2)).is_err());
        // Once the other entry is gone, the folder is its own again.
        c.execute("DELETE FROM releases WHERE id = 1", []).unwrap();
        assert!(refuse_if_used(&c, &d.join("VA/DVD"), Some(2)).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_with_another_entry_inside_is_kept_but_not_the_other_way_round() {
        let (d, c) = library("inside");
        let users = folder_users(&c, &d.join("VA/Box"), Some(4)).unwrap();
        assert_eq!(users.iter().map(|u| (u.id, u.same)).collect::<Vec<_>>(), vec![(5, false)]);
        assert!(refuse_if_used(&c, &d.join("VA/Box"), Some(4)).is_err());
        assert!(refuse_if_used(&c, &d.join("VA/Box/Extra"), Some(5)).is_ok());
        assert!(refuse_if_used(&c, &d.join("VA/Solo"), Some(6)).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// NDISC_TEST_DB is a COPY of a catalogue; prints every folder in use twice.
    #[test]
    #[ignore]
    fn shared_folders_in_a_copied_catalogue() {
        let c = Connection::open(std::env::var("NDISC_TEST_DB").unwrap()).unwrap();
        let rows: Vec<(i64, String, String)> = c
            .prepare("SELECT id, title, file_path FROM releases WHERE file_path LIKE '%/Various Artists/X-Mix%' OR file_path LIKE '%/Rob Hall/%'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for (id, title, path) in rows {
            println!("{id} {title}: {:?}", refuse_if_used(&c, Path::new(&path), Some(id)));
        }
    }
}

#[cfg(test)]
mod discogs_import_tests {
    use super::*;

    fn row(id: &str, artist: &str, title: &str, format: &str) -> CsvRow {
        [("release_id", id), ("Artist", artist), ("Title", title), ("Format", format), ("Released", "1995")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        ensure_column(&c, "releases", "publish_state", "TEXT").unwrap();
        ensure_column(&c, "releases", "category", "TEXT").unwrap();
        ensure_column(&c, "releases", "release_type", "TEXT").unwrap();
        for (id, artist, title, medium, discogs) in [
            (1, "Autechre", "Amber", "physical", Some(100)),
            (2, "Freeform", "Elastic Speakers", "digital", None),
            (3, "Various Artists", "Artificial Intelligence", "digital", Some(300)),
        ] {
            c.execute(
                "INSERT INTO releases (id, artist, title, medium, discogs_id) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, artist, title, medium, discogs],
            )
            .unwrap();
        }
        c
    }

    fn rows() -> Vec<CsvRow> {
        vec![
            row("100", "Autechre", "Amber", "2xLP, Album"),
            row("101", "Autechre", "Amber", "CD, Album"),
            row("200", "Freeform (2)", "Elastic Speakers", "12\""),
            row("301", "Various", "Artificial Intelligence", "LP, Comp"),
            row("400", "Seefeel", "Succour", "2xLP"),
            row("400", "Seefeel", "Succour", "2xLP"),
        ]
    }

    fn filed(c: &Connection) -> Vec<i64> {
        c.prepare("SELECT release_id FROM release_collections ORDER BY 1")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    #[test]
    fn a_row_is_here_alike_or_new() {
        let plan = plan_discogs(&db(), &rows()).unwrap();
        let got: Vec<_> = plan.iter().map(|p| (p.status, p.matches.first().map(|m| m.id))).collect();
        assert_eq!(
            got,
            [
                ("have", Some(1)),
                // The CD beside the LP that is in the export too: for the user.
                ("similar", Some(1)),
                ("similar", Some(2)),
                ("similar", Some(3)),
                ("new", None),
                ("new", None),
            ]
        );
    }

    #[test]
    fn another_way_of_naming_the_artists_is_caught_by_the_catalogue_number() {
        let c = db();
        c.execute(
            "INSERT INTO releases (id, artist, title, medium, catalog_number)
             VALUES (9, 'Akilam & Tryphème', 'Beauty Language (feat. Nasree Diop)', 'digital', 'PFU001')",
            [],
        )
        .unwrap();
        let plan = |cat: &str, title: &str| {
            let mut r = row("500", "Tryphème, Akilam Feat. Nasree Diop", title, "File");
            r.insert("Catalog#".into(), cat.into());
            plan_discogs(&c, &[r]).unwrap().remove(0).status
        };
        assert_eq!(plan("PFU 001", "Beauty Language"), "similar");
        assert_eq!(plan("PFU001", "Another Title"), "new");
        assert_eq!(plan("none", "Beauty Language"), "new");
    }

    #[test]
    fn what_is_already_here_is_filed_and_a_second_run_changes_nothing() {
        let mut c = db();
        let o = DiscogsImport {
            collection: Some(" Discogs ".into()),
            lock_new: Some(false),
            choices: [(101, "new".to_string()), (200, "have".to_string()), (301, "skip".to_string())].into(),
            ..Default::default()
        };
        let s = import_discogs_rows(&mut c, &rows(), &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.filed), (2, 4, 4), "{:?}", s.errors);
        assert_eq!(filed(&c), [1, 2, 4, 5]);
        let col = collections_list(&c, false).unwrap();
        assert_eq!((col.len(), col[0].name.as_str(), col[0].locked), (1, "Discogs", false));
        // The release that was there keeps what it has.
        let d: Option<i64> = c.query_row("SELECT discogs_id FROM releases WHERE id = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(d, None);

        let s = import_discogs_rows(&mut c, &rows(), &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.filed), (0, 0));
    }

    #[test]
    fn a_new_collection_is_locked_unless_asked_and_an_existing_one_is_left_be() {
        let mut c = db();
        let o = |lock| DiscogsImport { collection: Some("discogs".into()), lock_new: lock, ..Default::default() };
        import_discogs_rows(&mut c, &rows()[..1], &o(None), |_| {}).unwrap();
        assert!(collections_list(&c, false).unwrap()[0].locked);
        import_discogs_rows(&mut c, &rows()[..2], &o(Some(false)), |_| {}).unwrap();
        assert!(collections_list(&c, false).unwrap()[0].locked);
    }

    #[test]
    fn without_options_it_adds_what_has_no_discogs_match_and_files_nothing() {
        let mut c = db();
        let s = import_discogs_rows(&mut c, &rows(), &DiscogsImport::default(), |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.filed), (4, 2, 0));
        assert!(collections_list(&c, true).unwrap().is_empty());
    }

    /// Against a COPY of a catalogue, which it changes:
    /// `NDISC_TEST_DB=… NDISC_CSV=… cargo test discogs_on_a_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn discogs_on_a_copy() {
        let mut c = Connection::open(std::env::var("NDISC_TEST_DB").unwrap()).unwrap();
        let rows = read_discogs_csv(&std::env::var("NDISC_CSV").unwrap()).unwrap();
        let plan = plan_discogs(&c, &rows).unwrap();
        for s in ["have", "similar", "new"] {
            println!("{s}: {}", plan.iter().filter(|p| p.status == s).count());
        }
        for p in plan.iter().filter(|p| p.status != "have") {
            println!("  {} {} — {} [{}] ~ {:?}", p.status, p.artist, p.title, p.format, p.matches.first());
        }
        let choices = plan.iter().filter_map(|p| Some((p.discogs_id?, "have".to_string()))).collect();
        let o = DiscogsImport { collection: Some("Discogs".into()), lock_new: Some(false), choices, ..Default::default() };
        for _ in 0..2 {
            let s = import_discogs_rows(&mut c, &rows, &o, |_| {}).unwrap();
            println!("added {} here {} filed {} errors {:?}", s.imported, s.skipped, s.filed, s.errors);
        }
    }

    #[test]
    fn a_new_release_can_be_left_out() {
        let mut c = db();
        let skip = |ids: &[i64]| DiscogsImport {
            collection: Some("Discogs".into()),
            choices: ids.iter().map(|&i| (i, "skip".to_string())).collect(),
            ..Default::default()
        };
        // 400 is new, and there twice; 100 is here already, so skip means nothing.
        let s = import_discogs_rows(&mut c, &rows(), &skip(&[100, 101, 200, 301, 400]), |_| {}).unwrap();
        assert_eq!((s.imported, s.skipped, s.filed), (0, 6, 1));
        assert_eq!(filed(&c), [1]);
    }

    #[test]
    fn only_the_chosen_medium_is_filed() {
        let mut c = db();
        let o = DiscogsImport { medium: Some("digital".into()), collection: Some("D".into()), ..Default::default() };
        let s = import_discogs_rows(&mut c, &rows(), &o, |_| {}).unwrap();
        assert_eq!((s.imported, s.filed), (0, 0));
        assert!(collections_list(&c, true).unwrap().is_empty(), "nothing to file makes no collection");
    }
}
