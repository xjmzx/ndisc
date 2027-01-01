import { invoke } from "@tauri-apps/api/core";

export interface Release {
  id?: number;
  artist: string;
  title: string;
  year?: number | null;
  medium?: "physical" | "digital" | null;
  format?: string | null;
  label?: string | null;
  catalogNumber?: string | null;
  country?: string | null;
  condition?: string | null;
  notes?: string | null;
  source?: string | null;
  filePath?: string | null;
  coverArtPath?: string | null;
  coverArtUrl?: string | null;
  discogsId?: number | null;
  bandcampId?: string | null;
  // MusicBrainz release MBID — published as `i` musicbrainz:release:<mbid>.
  musicbrainzReleaseId?: string | null;
  releaseType?: string | null;
  category?: string | null;
  // Acquisition source — the user-assigned category for where/how this release
  // was obtained (Bandcamp, a record store, …). Local-only, never published.
  // Null when uncategorised; the per-name colour lives in localStorage
  // ("ndisc.sources"). See sourceColor / releaseSourceColor in lib/source.ts.
  sourceLabel?: string | null;
  /** Every source, in order (the first is `sourceLabel`), at most 5. See
   *  docs/multi-source-design-2026-12-09.md. */
  sourceLabels?: string[];
  /** Links after `source`, in order. Local: only `source` is published. */
  moreLinks?: string[];
  // Per-release pairing override: null/undefined = auto (the default from its
  // source and files), true = forced paired (physical + digital), false =
  // forced solo.
  pairedOverride?: boolean | null;
  // v2: five ordered genre slots, primary first (cap raised 3 → 5 in the
  // 2026-11 round). Each slot is one of the 41 active slugs (see
  // schema/release.v2.json) or null. Invariants (distinct, dense ordering)
  // enforced by setReleaseGenres in the backend. Use genreSlots() from
  // lib/genre-slots to read them as an array.
  genrePrimary?: string | null;
  genreSecondary?: string | null;
  genreTertiary?: string | null;
  genreQuaternary?: string | null;
  genreQuinary?: string | null;
  lastPublishedAt?: number | null;
  lastPublishedNaddr?: string | null;
  publishState?: PublishState | null;
  // Event id of the live kind:31237. Lets an unpublish name the exact event it
  // is killing — relays running nostr-rs-relay honour nothing else.
  lastPublishedEventId?: string | null;
  addedAt?: number | null;
  updatedAt?: number | null;
  // Leaf count — audio files in the release folder (0–99). Local-only,
  // derived from filePath on import / recount; null when unknown (e.g. a
  // physical release with no folder). Not published to Nostr.
  trackCount?: number | null;
  // Expected total tracks (from the TRACKTOTAL tag, else file count). A
  // release property — IS published as the `tracks` tag. present (trackCount)
  // vs total = how many tracks are missing locally.
  trackTotal?: number | null;
  // Physical disc count, from the Discogs enrichment pass (sum of format
  // quantities). Null for digital / un-enriched rows. DB-local — not published
  // to Nostr yet.
  discTotal?: number | null;
  // Count of video (audio-visual) files in the release folder, extension-
  // detected on recount. >0 means the release carries video and IS published
  // as the additive `video` tag. Null when unscanned, 0 when audio-only.
  videoCount?: number | null;
}

// Four-state publish lifecycle for a release. NULL/absent reads as "never".
export type PublishState = "never" | "published" | "stale" | "retracted";
/** The publish-state filter: the four states, plus `locked`, every release in
 *  a locked collection. With `never`, locked releases are left out. */
export type PublishStateFilter = PublishState | "locked";
export type LabelFilter = "with_label" | "without_label";
export type GenreFilter = "with_genre" | "without_genre";
export type VideoFilter = "with_video" | "without_video";
// Presence of a published web image link (cover_art_url), distinct from a
// local cover.jpg (cover_art_path) — "with_link" only counts the web URL.
export type CoverLinkFilter = "with_link" | "without_link";
// Presence of the release's published source link (`source`), distinct from
// the acquisition source name (`sourceLabel`, SourceFilter below).
export type SourceLinkFilter = "with_source" | "without_source";
// Acquisition-source filter, by the source you chose (`sourceLabel`):
// "unset" = no source chosen, for finding the releases still to fill in;
// "source:<name>" = releases with that source (case-insensitive).
export type SourceFilter = "unset" | `source:${string}`;

export interface Stats {
  total: number;
  physical: number;
  digital: number;
  uniqueArtists: number;
  yearMin: number | null;
  yearMax: number | null;
}

// Multi-dimension library composition for the Stats view. Each breakdown
// is a list of { value, count } rows. Year rows hold the year as text
// ("1968") — parse to int if you need positions on a sparkline. Sorted
// server-side: count DESC + alpha tiebreak for genre/country/medium/label,
// year ASC for year. Future dimensions (e.g. a price rollup mirroring
// Discogs) drop in as new sibling fields without changing BreakdownRow.
export interface BreakdownRow {
  value: string;
  count: number;
}

export interface LibraryBreakdown {
  genre: BreakdownRow[];
  country: BreakdownRow[];
  year: BreakdownRow[];
  // Binary physical/digital split — the high-level shape kept alongside
  // the more granular format breakdown for at-a-glance reading.
  medium: BreakdownRow[];
  // 9 quality/media buckets: "lossless" | "lossy" | "vinyl_12" | "vinyl_10"
  // | "vinyl_7" | "cd" | "cassette" | "box" | "other_physical".
  // Bucketing happens server-side via bucket_format() — see Rust lib.rs.
  format: BreakdownRow[];
  label: BreakdownRow[];
}

export interface ImportSummary {
  scanned: number;
  imported: number;
  skipped: number;
  /** Held back by an ignored-folder row (see listMergedPaths). */
  ignored: number;
  /** New releases filed into a collection named by their library root. */
  filed: number;
  errors: string[];
}

export interface ScanReport {
  totalDirs: number;
  totalFiles: number;
  totalBytes: number;
}

export interface ScanDiscogsReport {
  totalRows: number;
  withCondition: number;
  rows: DiscogsRow[];
}

/** One row of the export, and what the catalogue has for it. */
export interface DiscogsRow {
  artist: string;
  title: string;
  format: string;
  medium: "physical" | "digital";
  discogsId: number | null;
  /** `have`: this exact Discogs release. `similar`: the same artist and title
   *  under another edition, or not linked to Discogs. `new`: neither. */
  status: "have" | "similar" | "new";
  matches: CatalogueMatch[];
}

/** A release in the catalogue that a row of an import is, or looks like. */
export interface CatalogueMatch {
  id: number;
  artist: string;
  title: string;
  medium: string;
  format: string | null;
  discogsId: number | null;
  published: boolean;
}

/** For a row that isn't here by its ID: file the one it looks like (`similar`
 *  only), add it, or leave it out. */
export type ImportChoice = "have" | "new" | "skip";

export interface DiscogsImport {
  medium?: "physical" | "digital";
  /** File every release of the export here, those already in the catalogue
   *  too. Made if there is none of that name. */
  collection?: string;
  /** Whether a collection made here is locked against publishing. */
  lockNew?: boolean;
  /** By Discogs ID. A row left out of it is added. */
  choices?: Record<string, ImportChoice>;
}

export interface ScanBandcampReport {
  totalRows: number;
  withLink: number;
  withReceipt: number;
}

export interface BandcampImportSummary {
  scanned: number;
  enriched: number;
  inserted: number;
  skipped: number;
  errors: string[];
}

export interface ImportProgress {
  current: number;
  total: number;
  currentDir: string;
}

// Read before anything opens (and so creates) the database: the startup
// screen decides between the Startup check and Setup from this.
export interface StartupStatus {
  dbPath: string;
  dbExists: boolean;
  releases: number | null;
  // Null until this database has taken its labels in (its first launch).
  labels: number | null;
  dbError: string | null;
  libraryRoot: string | null;
  libraryRootExists: boolean;
  lastSeenVersion: string | null;
}

export async function startupStatus(): Promise<StartupStatus> {
  return invoke<StartupStatus>("startup_status");
}

export async function setLastSeenVersion(version: string): Promise<void> {
  return invoke<void>("set_last_seen_version", { version });
}

export async function initDb(): Promise<string> {
  return invoke<string>("init_db");
}

export async function setDbPath(path: string): Promise<string> {
  return invoke<string>("set_db_path", { path });
}

export async function addRelease(release: Release): Promise<number> {
  return invoke<number>("add_release", { release });
}

export async function restoreRelease(release: Release): Promise<number> {
  return invoke<number>("restore_release", { release });
}

/** Release id → number of tracks with a lyrics file beside them (`<track>.lrc`
 *  or `.txt`), for releases that have any. Read from disk on each call; lyrics
 *  are local files, never catalogue data and never published. */
export function lyricsCounts(): Promise<Record<number, number>> {
  return invoke("lyrics_counts");
}

/** Release id → number of files, for mixes whose whole tracklist is in one file,
 *  or one per side or part. Read from disk on each call, like lyrics; never
 *  stored and never published. */
export function wholeMixes(): Promise<Record<number, number>> {
  return invoke("whole_mixes");
}

export async function listReleases(
  query?: string,
  medium?: "physical" | "digital",
  needsCover?: boolean,
  publishStateFilter?: PublishStateFilter,
  labelFilter?: LabelFilter,
  genreFilter?: GenreFilter,
  videoFilter?: VideoFilter,
  coverLinkFilter?: CoverLinkFilter,
  sourceFilter?: SourceFilter,
  sourceLinkFilter?: SourceLinkFilter,
  /** The open collection (a scope, not a filter). Omit for all releases. */
  collectionId?: number,
): Promise<Release[]> {
  return invoke<Release[]>("list_releases", {
    query,
    medium,
    needsCover,
    publishStateFilter,
    labelFilter,
    genreFilter,
    videoFilter,
    coverLinkFilter,
    sourceFilter,
    sourceLinkFilter,
    collectionId,
  });
}

export async function deleteRelease(id: number): Promise<void> {
  return invoke("delete_release", { id });
}

// Outcome of merging two rows that are one logical release.
export interface MergeSummary {
  survivorId: number;
  // Field names the survivor absorbed from the loser (gaps it filled).
  foldedFields: string[];
  // The loser had a live kind:31237 that was retracted before deletion.
  loserRetracted: boolean;
  // The survivor was published and a wire field changed → flagged stale.
  survivorMarkedStale: boolean;
}

// A cluster of releases suspected to be the same (shared normalized
// artist+title). `key` is stable — used to remember dismissals.
export interface DuplicateGroup {
  key: string;
  releases: Release[];
}

// Suspected-duplicate groups (2+ each), largest first. Read-only — suggests
// candidates for the review UI; nothing is merged.
export async function findDuplicateGroups(): Promise<DuplicateGroup[]> {
  return invoke<DuplicateGroup[]>("find_duplicate_groups");
}

// Collapse two rows that are the same logical release into one. The survivor
// keeps its own non-empty fields and absorbs the loser's only where empty; the
// loser is deleted (its live event retracted first). `relays` is only used when
// the loser has something live to retract. Callers pass survivor = the
// published row.
export async function mergeReleases(
  survivorId: number,
  loserId: number,
  relays: string[],
): Promise<MergeSummary> {
  return invoke<MergeSummary>("merge_releases", {
    survivorId,
    loserId,
    relays,
  });
}

/**
 * Backfill / refresh each release's leaf count (trackCount) from the audio
 * files in its folder. Default fills only releases whose count is unknown
 * (cheap to call on every launch); `force` recounts every foldered release.
 * Returns how many rows were updated.
 */
export async function recountTracks(force = false): Promise<number> {
  return invoke("recount_tracks", { force });
}

export async function setCoverArtUrl(
  releaseId: number,
  url: string | null,
): Promise<void> {
  return invoke("set_cover_art_url", { releaseId, url });
}

export async function setReleaseType(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_type", { releaseId, value });
}

export async function setReleaseCategory(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_category", { releaseId, value });
}

export async function setReleaseCountry(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_country", { releaseId, value });
}

export async function setReleaseNotes(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_notes", { releaseId, value });
}

// One distinct note and the releases that carry it.
export interface NoteGroup {
  note: string;
  count: number;
  // Of those, how many are live on relays — where the note is public.
  published: number;
  // A few "artist — title" to recognise it by.
  examples: string[];
}

// Every distinct note in the catalogue, most widespread first.
export async function listReleaseNotes(): Promise<NoteGroup[]> {
  return invoke<NoteGroup[]>("list_release_notes");
}

// Clear the notes of every release whose note is exactly one of `notes`.
// Marks them stale (a note is published content) and keeps the cleared text in
// the cleared_notes table. Returns how many releases changed.
export async function clearReleaseNotes(notes: string[]): Promise<number> {
  return invoke<number>("clear_release_notes", { notes });
}

export async function setReleaseCondition(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_condition", { releaseId, value });
}

export async function setReleaseLabel(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_label", { releaseId, value });
}

// Set/clear a release's acquisition source, replacing the list with this one.
// Sources are published (`acquired` tags), so a published release goes stale.
export async function setReleaseSource(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_source", { releaseId, value });
}

// Per-release pairing override. null = auto (inference), true = forced paired,
// false = forced solo. Local-only — does not clear publish state.
export async function setReleasePaired(
  releaseId: number,
  value: boolean | null,
): Promise<void> {
  return invoke("set_release_paired", { releaseId, value });
}

// Ordered genre slots, primary first, at most GENRE_SLOT_CAP (lib/genre).
export async function setReleaseGenres(
  releaseId: number,
  genres: (string | null)[],
): Promise<void> {
  return invoke("set_release_genres", { releaseId, genres });
}

// The five genre slot fields of a Release, in priority order.
export const GENRE_SLOT_FIELDS = [
  "genrePrimary",
  "genreSecondary",
  "genreTertiary",
  "genreQuaternary",
  "genreQuinary",
] as const;

export function genreSlots(r: Release): (string | null)[] {
  return GENRE_SLOT_FIELDS.map((f) => r[f] ?? null);
}

export async function setReleaseCatalogNumber(
  releaseId: number,
  value: string | null,
): Promise<void> {
  return invoke("set_release_catalog_number", { releaseId, value });
}

// Set/clear a release's Discogs id from free text (bare integer or a
// discogs.com/release/… URL). Returns the parsed id (null when cleared);
// rejects unparseable input. Also keeps the `source` URL coherent.
// The release pane's one link box: a Discogs or MusicBrainz release (or a bare
// id), a Discogs master or MusicBrainz release group, or a release page on any
// https site. The backend sorts it into discogs_id, musicbrainz_release_id or
// the links and returns the new state; anything else rejects with a message.
// A link is added after the ones already there, up to five.
// Empty clears the id the box shows (Discogs first, else MusicBrainz).
export interface ReleaseLinkState {
  discogsId: number | null;
  musicbrainzReleaseId: string | null;
  source: string | null;
  moreLinks: string[];
}

export async function setReleaseLink(
  releaseId: number,
  value: string,
): Promise<ReleaseLinkState> {
  return invoke<ReleaseLinkState>("set_release_link", { releaseId, value });
}

// What saving a link would do: the cleaned link (exactly what is saved), its
// site's name, its place among the release's links (from 1; only the first is
// published), and whether it's already one of them.
export interface SourcePreview {
  url: string;
  site: string;
  position: number;
  unchanged: boolean;
}

// Check the link box's text without saving. Null means it sets or clears an
// id, which needs no preview. Rejects as `setReleaseLink` would. Pass a null
// id for a release that hasn't been added yet.
export async function checkReleaseLink(
  releaseId: number | null,
  value: string,
): Promise<SourcePreview | null> {
  return invoke<SourcePreview | null>("check_release_link", { releaseId, value });
}

// Remove one link. The next takes its place, or the release's own id link.
export async function removeReleaseLink(
  releaseId: number,
  url: string,
): Promise<ReleaseLinkState> {
  return invoke<ReleaseLinkState>("remove_release_link", { releaseId, url });
}

// Make one of the links the first, which is the one published.
export async function setFirstReleaseLink(
  releaseId: number,
  url: string,
): Promise<ReleaseLinkState> {
  return invoke<ReleaseLinkState>("set_first_release_link", { releaseId, url });
}

export async function setReleaseDiscogsId(
  releaseId: number,
  value: string,
): Promise<number | null> {
  return invoke<number | null>("set_release_discogs_id", { releaseId, value });
}

// Manually set/clear a release's physical disc count (null or <=0 clears).
// Discogs enrichment stays canonical and may overwrite on a later enrich.
export async function setReleaseDiscTotal(
  releaseId: number,
  value: number | null,
): Promise<void> {
  return invoke("set_release_disc_total", { releaseId, value });
}

export interface LabelCount {
  name: string;
  count: number;
  // Top-3 most-tagged genres for this label, across all slots (slot 0/1/2
  // tags treated as equivalent tallies); ranked by count desc with
  // alphabetical tie-break. Slot N is null when the label has fewer than
  // N distinct genres tagged across its releases.
  dominantGenre: string | null;
  dominantGenre2: string | null;
  dominantGenre3: string | null;
}

export async function listDistinctLabels(): Promise<LabelCount[]> {
  return invoke<LabelCount[]>("list_distinct_labels");
}

// One acquisition-source category + its release count. The distinct set of
// these IS the source vocabulary (derived from rows, no registry table) —
// mirrors LabelCount / listDistinctLabels.
export interface SourceCount {
  name: string;
  count: number;
}

/** Pass the open collection to count within it; omit for the whole catalogue
 *  (the vocabulary a picker offers should stay whole). */
export async function listDistinctSources(collectionId?: number): Promise<SourceCount[]> {
  return invoke<SourceCount[]>("list_distinct_sources", { collectionId });
}

export async function exportMarkdown(
  destPath: string,
  filter?: {
    query?: string;
    medium?: "physical" | "digital";
    needsCover?: boolean;
    publishStateFilter?: PublishStateFilter;
    labelFilter?: LabelFilter;
    collectionId?: number;
  },
): Promise<number> {
  return invoke<number>("export_markdown", {
    destPath,
    query: filter?.query,
    medium: filter?.medium,
    needsCover: filter?.needsCover,
    publishStateFilter: filter?.publishStateFilter,
    labelFilter: filter?.labelFilter,
    collectionId: filter?.collectionId,
  });
}

/** Headline counts, narrowed to the open collection when one is given. */
export async function getStats(collectionId?: number): Promise<Stats> {
  return invoke<Stats>("get_stats", { collectionId });
}

export async function getLibraryBreakdown(collectionId?: number): Promise<LibraryBreakdown> {
  return invoke<LibraryBreakdown>("get_library_breakdown", { collectionId });
}

export async function scanDirectory(root: string): Promise<ScanReport> {
  return invoke<ScanReport>("scan_directory", { root });
}

export async function importDirectory(root: string): Promise<ImportSummary> {
  return invoke<ImportSummary>("import_directory", { root });
}

export async function scanDiscogsCsv(path: string): Promise<ScanDiscogsReport> {
  return invoke<ScanDiscogsReport>("scan_discogs_csv", { path });
}

export async function importDiscogsCsv(
  path: string,
  options?: DiscogsImport,
): Promise<ImportSummary> {
  return invoke<ImportSummary>("import_discogs_csv", { path, options });
}

export interface ScanAppleReport {
  tracks: number;
  /** Music videos and tracks without an album name. */
  skippedTracks: number;
  /** Albums whose tracks agree on one folder — the ones that get a file path. */
  withPath: number;
  /** Of those, the folders on disk right now (a library on an unmounted drive
   *  still imports its paths). */
  pathOnDisk: number;
  rows: AppleRow[];
}

/** One album of the export, and what the catalogue has for it. */
export interface AppleRow {
  key: string;
  artist: string;
  title: string;
  format: string;
  held: number;
  trackTotal: number | null;
  full: boolean;
  /** `have`, `similar`, `new` as for Discogs. The rest are left out: another
   *  album of the export has its `folder`, it has none and is a `repeat`, or its
   *  folder was `removed` from the catalogue. */
  status: "have" | "similar" | "new" | "folder" | "repeat" | "removed";
  matches: CatalogueMatch[];
}

export interface AppleImport {
  /** Only albums with every track bought. */
  fullOnly?: boolean;
  collection?: string;
  lockNew?: boolean;
  /** By `AppleRow.key`. */
  choices?: Record<string, ImportChoice>;
}

export async function scanAppleXml(path: string): Promise<ScanAppleReport> {
  return invoke<ScanAppleReport>("scan_apple_xml", { path });
}

/** One release per album not already in the catalogue. */
export async function importAppleXml(
  path: string,
  options?: AppleImport,
): Promise<ImportSummary> {
  return invoke<ImportSummary>("import_apple_xml", { path, options });
}

export async function scanBandcampCsv(path: string): Promise<ScanBandcampReport> {
  return invoke<ScanBandcampReport>("scan_bandcamp_csv", { path });
}

export async function importBandcampCsv(
  path: string,
): Promise<BandcampImportSummary> {
  return invoke<BandcampImportSummary>("import_bandcamp_csv", { path });
}

// --- Discogs metadata enrichment --------------------------------------------
// Fills track_total + disc_total for Discogs-sourced releases (which the CSV
// export omits) by fetching the canonical release from the Discogs API.

export interface EnrichResult {
  releaseId: number;
  trackTotal: number | null;
  discTotal: number | null;
  // "ok" | "no_discogs_id"
  status: string;
}

export interface EnrichSummary {
  scanned: number;
  enriched: number;
  skipped: number;
  errors: string[];
}

export interface EnrichProgress {
  current: number;
  total: number;
  label: string;
}

// The Discogs personal access token lives in the OS keychain; the frontend
// only ever sees whether one is set, never the value itself.
export async function setDiscogsToken(token: string): Promise<void> {
  await invoke("set_discogs_token", { token });
}

export async function getDiscogsTokenStatus(): Promise<boolean> {
  return invoke<boolean>("get_discogs_token_status");
}

export async function clearDiscogsToken(): Promise<void> {
  await invoke("clear_discogs_token");
}

// Ask Discogs whose token this is. Checks `token` when given, else the stored
// one; resolves to the account's username, rejects with a readable reason.
// Stores nothing.
export async function checkDiscogsToken(token?: string): Promise<string> {
  return invoke<string>("check_discogs_token", { token: token ?? null });
}

export async function enrichDiscogsRelease(
  releaseId: number,
): Promise<EnrichResult> {
  return invoke<EnrichResult>("enrich_discogs_release", { releaseId });
}

// Batch-enrich every linked release not yet enriched from its current
// Discogs link (or all, when `force`). Emits enrich:started / enrich:progress / enrich:done events.
export async function enrichDiscogsLibrary(
  force = false,
  ids?: number[],
): Promise<EnrichSummary> {
  return invoke<EnrichSummary>("enrich_discogs_library", { force, ids });
}

// Physical releases whose `format` holds a codec instead of a pressing —
// casualties of the pre-0.2.0-beta.11 clobber. Discogs-linked only, since that
// is the only set a re-enrich can repair.
export async function physicalReleasesMissingPressing(): Promise<number[]> {
  return invoke<number[]>("physical_releases_missing_pressing");
}

// --- Embedded cover-art extraction ------------------------------------------

export interface ExtractSummary {
  scanned: number;
  extracted: number;
  noEmbedded: number;
  noAudio: number;
  errors: string[];
}

export async function extractEmbeddedCovers(): Promise<ExtractSummary> {
  return invoke<ExtractSummary>("extract_embedded_covers");
}

export interface RescanSummary {
  scanned: number;
  matched: number;
  noMatch: number;
  noDir: number;
  errors: string[];
}

export async function rescanLocalCovers(): Promise<RescanSummary> {
  return invoke<RescanSummary>("rescan_local_covers");
}

// --- Interop: refresh from disk + sync cover to disk ------------------------

// --- Content audit: does the wire still say what the catalogue says? -------
// publish_state is a flag and the relay audit checks existence + timestamps;
// neither reads the served event's CONTENT. This is the check that catches a
// release whose row changed without anything marking it stale.

export interface TagDiff {
  tag: string;
  /** What the relays serve. null = absent on the wire. */
  published: string | null;
  /** What we would emit from the current row. null = we would not emit it. */
  local: string | null;
}

export interface ContentDrift {
  id: number;
  artist: string;
  title: string;
  publishedAt: number;
  diffs: TagDiff[];
}

export interface ContentAudit {
  expected: number;
  found: number;
  matching: number;
  drifted: ContentDrift[];
  absent: number[];
  relaysChecked: string[];
  errors: RelayError[];
  checkedAt: number;
}

// Queue audit findings for republish. The audit itself is read-only; this is
// the route from "found" to "fixed" for releases whose events predate an
// additive contract tag and which nothing local would ever mark stale.
export async function queueForRepublish(ids: number[]): Promise<number> {
  return invoke<number>("queue_for_republish", { ids });
}

export async function auditPublishedContent(
  relays: string[],
): Promise<ContentAudit> {
  return invoke<ContentAudit>("audit_published_content", { relays });
}

export interface RefreshResult {
  status: string;
  changes: string[];
  // Curated fields the batch scan found disagreeing with the file tags and
  // deliberately did NOT apply. Always empty for a per-release Refresh.
  drift: FieldDrift[];
}

// One curated field where the DB and the file tag disagree.
export interface FieldDrift {
  field: "title" | "artist" | "year" | string;
  current: string; // the curated DB value (kept)
  onDisk: string; // what the file says (not applied)
}

export interface ReleaseDrift {
  id: number;
  artist: string;
  title: string;
  fields: FieldDrift[];
}

export async function refreshRelease(releaseId: number): Promise<RefreshResult> {
  return invoke<RefreshResult>("refresh_release", { releaseId });
}

export interface WriteCuratedSummary {
  filesWritten: number;
  filesUnchanged: number;
  filesFailed: number;
  errors: string[];
  remaining: FieldDrift[]; // drift still present after the write (goal: none)
}

// Drift review, third outcome: keep the curated value and write it into the
// files. Values come from the DB row; the release stays published.
export async function writeCuratedToFiles(
  releaseId: number,
  fields: string[],
): Promise<WriteCuratedSummary> {
  return invoke<WriteCuratedSummary>("write_curated_to_files", {
    releaseId,
    fields,
  });
}

// --- Interop: WRITE tags back to the audio files (folder-level batch) --------

// A batch of tag edits applied to every audio file in a release folder. Each
// field: omit = leave untouched; present = set (empty string clears the tag).
// Keys mirror ndisc's read priority so a write round-trips on the next scan.
export interface TagEdits {
  album?: string;
  artist?: string;
  year?: string;
  label?: string;
  discNumber?: string;
  discTotal?: string;
}

// One field delta on one file, for the dry-run preview.
export interface FileChange {
  relpath: string;
  field: string;
  old: string | null;
  new: string | null;
}

export interface WriteTagsSummary {
  filesWritten: number;
  filesUnchanged: number;
  filesFailed: number;
  errors: string[];
  refresh: RefreshResult;
}

// Dry-run: the exact per-file changes `writeReleaseTags` would make. No writes.
export async function previewReleaseTags(
  releaseId: number,
  edits: TagEdits,
): Promise<FileChange[]> {
  return invoke<FileChange[]>("preview_release_tags", { releaseId, edits });
}

// Write `edits` to every audio file in the release folder, then re-scan so the
// DB row reflects the new tags. DESTRUCTIVE — always preview + confirm first.
export async function writeReleaseTags(
  releaseId: number,
  edits: TagEdits,
): Promise<WriteTagsSummary> {
  return invoke<WriteTagsSummary>("write_release_tags", { releaseId, edits });
}

export async function updateReleasePath(
  releaseId: number,
  newPath: string,
): Promise<RefreshResult> {
  return invoke<RefreshResult>("update_release_path", { releaseId, newPath });
}

/** Point a release at a cover image anywhere on disk — the only route that
 *  does not derive the path from the release folder. Copies nothing. */
export async function setCoverArtPath(
  releaseId: number,
  path: string,
): Promise<string> {
  return invoke<string>("set_cover_art_path", { releaseId, path });
}

export async function clearReleasePath(releaseId: number): Promise<void> {
  return invoke<void>("clear_release_path", { releaseId });
}

export async function getRelease(id: number): Promise<Release | null> {
  return invoke<Release | null>("get_release", { id });
}

export interface OrphanInfo {
  id: number;
  artist: string;
  title: string;
  filePath: string;
}

export interface LibraryScanSummary {
  scanned: number;
  refreshed: number;
  drifted: number;
  drifts: ReleaseDrift[];
  noChanges: number;
  orphaned: number;
  noAudio: number;
  noPath: number;
  orphans: OrphanInfo[];
  /** Under a library root whose folder isn't there: left unread, and not
   *  orphans. */
  unmounted: number;
  unmountedByRoot: Record<string, number>;
  errors: string[];
}

export async function scanLibraryChanges(): Promise<LibraryScanSummary> {
  return invoke<LibraryScanSummary>("scan_library_changes");
}

// One-click library reconcile: discover new album folders under the root, then
// refresh every existing release against disk. `root` defaults to the derived
// common path prefix of all local releases (see get_library_root).
/** One folder library discovery walks: the primary `libraryRoot`, plus every
 *  `type: "source"` root in the suite's roots.json. */
export interface LibraryRoot {
  name: string;
  path: string;
  /** New releases found here are filed into this collection. */
  collection: string | null;
  category: string | null;
  primary: boolean;
  /** The folder is there now. */
  exists: boolean;
  /** The collection's lock, or null when it doesn't exist yet (it is made,
   *  locked, on the first release found). */
  collectionLocked: boolean | null;
}

export interface RootScan {
  name: string;
  path: string;
  primary: boolean;
  /** The folder wasn't there; nothing was imported from it, and its
   *  releases weren't read (`unmounted`). */
  missing: boolean;
  unmounted: number;
  imported: number;
  skipped: number;
  ignored: number;
  filed: number;
  collection: string | null;
}

export interface LibraryReconcileSummary {
  root: string;
  roots: RootScan[];
  imported: number;
  skipped: number;
  ignored: number;
  refreshed: number;
  drifted: number;
  drifts: ReleaseDrift[];
  noChanges: number;
  orphaned: number;
  noAudio: number;
  orphans: OrphanInfo[];
  /** Releases under a missing root, left unread. */
  unmounted: number;
  errors: string[];
  scannedAt: number;
}

export async function reconcileLibrary(
  root?: string,
): Promise<LibraryReconcileSummary> {
  return invoke<LibraryReconcileSummary>("reconcile_library", {
    root: root ?? null,
  });
}

export async function getLibraryRoots(): Promise<LibraryRoot[]> {
  return invoke<LibraryRoot[]>("get_library_roots");
}

export async function getLibraryRoot(): Promise<string | null> {
  return invoke<string | null>("get_library_root");
}

export async function setLibraryRoot(root: string): Promise<void> {
  return invoke<void>("set_library_root", { root });
}

export interface LibrarySummary {
  releases: number;
  tracks: number;
  incomplete: number;
  videos: number;
  orphaned: number;
  lastScannedAt: number | null;
  libraryRoot: string | null;
}

export async function getLibrarySummary(collectionId?: number): Promise<LibrarySummary> {
  return invoke<LibrarySummary>("get_library_summary", { collectionId });
}

export interface OrphanEvent {
  id: number;
  artist: string;
  title: string;
}

export interface ReconcileSummary {
  eventsFound: number;
  matched: number;
  updated: number;
  alreadyMarked: number;
  unmatched: number;
  orphans: OrphanEvent[];
}

export async function reconcilePublished(
  relays: string[],
): Promise<ReconcileSummary> {
  return invoke<ReconcileSummary>("reconcile_published", { relays });
}

/** What one relay is actually serving in our name, diffed against the DB. */
export interface RelayAuditRow {
  relay: string;
  /** Distinct release coordinates this relay serves for us. */
  live: number;
  /** Live, and the DB agrees it should be. */
  ok: number;
  /** Live and expected, but the relay's copy predates our last publish. */
  stale: number;
  /** Live, but the DB says this release is not published. */
  ghosts: number[];
  /** Live, but no local release has this id (DB rebuilt, ids shifted). */
  orphans: number[];
  /** DB says published, but this relay isn't serving it. */
  missing: number[];
  /** kind:5 deletions the relay is holding for us — stored is not applied. */
  deletions: number;
  error: string | null;
}

export interface RelayAudit {
  rows: RelayAuditRow[];
  /** Union of everything that should not be live anywhere — the purge set. */
  purgeable: number[];
  /** Union of published releases some relay isn't serving — the re-publish set. */
  missing: number[];
  dbTotal: number;
  dbPublished: number;
}

export interface PurgeSummary {
  total: number;
  purged: number;
  failed: number;
  skipped: number;
  errors: RelayError[];
}

/** Read-only summary of one record label — the LABEL panel's at-a-glance strip.
 *  Derived entirely from existing release rows; adds no publishing surface and
 *  cannot touch the labels.v1 image manifest. */
export interface LabelOverview {
  name: string;
  releases: number;
  firstYear: number | null;
  lastYear: number | null;
  published: number;
  tracks: number;
}

export async function getLabelOverview(name: string): Promise<LabelOverview> {
  return invoke<LabelOverview>("get_label_overview", { name });
}

/** Liveness of one configured relay. */
export interface RelayHealth {
  relay: string;
  ok: boolean;
  /** Round trip to a real answer (a REQ), not just an open socket. */
  rttMs: number | null;
  error: string | null;
}

/** Probe every relay concurrently. Read-only — signs and sends nothing. */
export async function checkRelays(relays: string[]): Promise<RelayHealth[]> {
  return invoke<RelayHealth[]>("check_relays", { relays });
}

/** Read-only: ask each relay what it serves for us. Signs and sends nothing. */
export async function auditRelays(relays: string[]): Promise<RelayAudit> {
  return invoke<RelayAudit>("audit_relays", { relays });
}

/** Retract stray events (ghosts + orphans) by naming their event ids. Anything
 *  the DB still calls published is skipped, whatever ids are passed. */
export async function purgeRelayEvents(
  ids: number[],
  relays: string[],
): Promise<PurgeSummary> {
  return invoke<PurgeSummary>("purge_relay_events", { ids, relays });
}

export interface CoverSyncResult {
  status: string;
  written: string | null;
  bytes: number | null;
}

export async function syncCoverToDisk(
  releaseId: number,
): Promise<CoverSyncResult> {
  return invoke<CoverSyncResult>("sync_cover_to_disk", { releaseId });
}

// A published release whose canonical art (cover_art_url, the kind:31237 `image`
// tag) has no on-disk file in its folder — so nplay/nview/glmps show it blank.
export interface PublishedCoverGap {
  id: number;
  artist: string;
  title: string;
  dir: string;
  coverArtUrl: string;
  // Fix outcome when the sweep ran with fix=true ("ok" or an error); null in
  // flag-only mode.
  fixed: string | null;
  bytes: number | null;
  written: string | null;
}

export interface PublishedCoverReconcile {
  considered: number;
  onDisk: number;
  gaps: PublishedCoverGap[];
  fixed: number;
  // Gaps whose folder another gap in the same run already claims — two
  // releases sharing one file_path. A folder holds one cover.*, so only the
  // first is in `gaps` and these are left alone, with the reason in `fixed`.
  shared: PublishedCoverGap[];
  errors: string[];
}

// Sweep every published release for art that's live on relays but not on disk.
// fix=false flags the gaps (dry run); fix=true downloads each into the release
// root as cover.<ext>. Emits `cover-reconcile:started` / `cover-reconcile:progress`
// (ImportProgress) while fixing.
export async function reconcilePublishedCovers(
  fix: boolean,
): Promise<PublishedCoverReconcile> {
  return invoke<PublishedCoverReconcile>("reconcile_published_covers", { fix });
}

// --- Covers on Blossom -------------------------------------------------------
//
// `servers` is the ordered Blossom server list: the first is the primary (the
// URL that gets published), the rest are mirrors. Moving covers only involves
// the primary; copying to the mirrors is its own step (mirrorCoversToBlossom).

// One release's cover, as the Blossom migration sees it.
export interface CoverMigrationItem {
  id: number;
  artist: string;
  title: string;
  oldUrl: string;
  newUrl: string | null;
  sha256: string | null;
  bytes: number | null;
  // "ok" once moved, else the error; null in check-only mode.
  status: string | null;
}

export interface CoverMigration {
  server: string;
  considered: number;
  already: number;
  pending: CoverMigrationItem[];
  migrated: number;
  errors: string[];
  warnings: string[];
}

// Move every release's cover onto the Blossom servers. fix=false only reports
// what would move; fix=true downloads each cover from its current URL, uploads
// it and re-points the release, leaving it stale — it never publishes. Safe to
// re-run: releases already on the primary are skipped. Emits
// `cover-migrate:started` / `cover-migrate:progress` (ImportProgress) while
// fixing; the first progress events cover a check of the source host.
export async function migrateCoversToBlossom(
  servers: string[],
  fix: boolean,
): Promise<CoverMigration> {
  return invoke<CoverMigration>("migrate_covers_to_blossom", { servers, fix });
}

export interface CoverUpload {
  url: string;
  sha256: string;
  bytes: number;
  warnings: string[];
}

// Upload a release's local cover file to Blossom and make it the published
// cover. Leaves the release stale.
export interface FeedImageMigration {
  server: string;
  skipped: number;
  migrated: number;
  /** Notes whose images changed; each now needs a republish. */
  notes: number[];
  errors: string[];
}

// Move every feed-note image that isn't on the primary Blossom server onto
// it. Rewrites the notes' image lists and leaves them needing a republish.
export async function migrateFeedImagesToBlossom(
  servers: string[],
): Promise<FeedImageMigration> {
  return invoke<FeedImageMigration>("migrate_feed_images_to_blossom", { servers });
}

// Upload a local image file to Blossom; resolves to its address.
export async function uploadFeedImage(path: string, servers: string[]): Promise<string> {
  return invoke<string>("upload_feed_image", { path, servers });
}

export async function uploadCoverToBlossom(
  releaseId: number,
  servers: string[],
): Promise<CoverUpload> {
  return invoke<CoverUpload>("upload_cover_to_blossom", { releaseId, servers });
}

export interface LocalCoverItem {
  // The release folder, as published.json keys it; null when there is none.
  folder: string | null;
  id: number;
  artist: string;
  title: string;
  localPath: string;
  publishedUrl: string;
  localBytes: number;
  // [width, height]; null when the header could not be read.
  localDims: [number, number] | null;
  publishedDims: [number, number] | null;
  // The file on disk was modified after the release was last published.
  changedSincePublish: boolean;
  // The published image is a larger copy of the same shape.
  publishedLarger: boolean;
  // Both: shrunk since publishing. A larger published image with an unchanged
  // file means the copy on disk is the poorer one.
  shrunk: boolean;
}

// Published elsewhere: the cover isn't on the primary Blossom server, but a
// file is on disk. Uploading the local file is the fix.
export interface ElsewhereCoverItem {
  // The release folder, as published.json keys it; null when there is none.
  folder: string | null;
  id: number;
  artist: string;
  title: string;
  localPath: string;
  publishedUrl: string;
  host: string;
  localBytes: number;
  localDims: [number, number] | null;
  publishedDims: [number, number] | null;
  // true/false when the URL names a SHA-256; null when it carries none.
  samePicture: boolean | null;
}

// Published with a cover URL but no readable file on disk.
export interface NoLocalCoverItem {
  // The release folder, as published.json keys it; null when there is none.
  folder: string | null;
  id: number;
  artist: string;
  title: string;
  publishedUrl: string;
  host: string;
  // The recorded path that no longer reads; null when none is recorded.
  missingPath: string | null;
  publishedDims: [number, number] | null;
}

// Published with no cover URL. localPath: a file on disk never published.
export interface NoCoverItem {
  // The release folder, as published.json keys it; null when there is none.
  folder: string | null;
  id: number;
  artist: string;
  title: string;
  localPath: string | null;
}

// A local cover outside the shape the library keeps. Header-only read.
export interface CoverQualityItem {
  id: number;
  artist: string;
  title: string;
  folder: string | null;
  localPath: string;
  localBytes: number;
  dims: [number, number] | null;
  format: "jpeg" | "png" | "other";
  lowRes: boolean;
  overSize: boolean;
  offSquarePct: number;
  notSquare: boolean;
}

export interface LocalCoverCheck {
  published: number;
  considered: number;
  same: number;
  differing: LocalCoverItem[];
  elsewhere: ElsewhereCoverItem[];
  noLocal: NoLocalCoverItem[];
  noCover: NoCoverItem[];
  quality: CoverQualityItem[];
  // Long side below which a cover is low resolution.
  lowPx: number;
  squareTolerancePct: number;
  primary: string | null;
  // The long side the library's cover files are kept to.
  libraryPx: number;
  warnings: string[];
}

// Read-only sweep of every published release's cover: compare the local file
// with the image on the primary Blossom server (by the SHA-256 in its URL),
// and list the ones that can't be compared — published from another host,
// published with no file on disk, no cover at all. Sizes the published images
// it lists. Emits `cover-local:started` / `cover-local:progress`.
export async function checkLocalCovers(servers: string[]): Promise<LocalCoverCheck> {
  return invoke<LocalCoverCheck>("check_local_covers", { servers });
}

// The label library, in the database since 0.8.0 (it was localStorage only).
// The first load of each database takes `fromStorage` (the old localStorage
// list) if the table is empty, and never again.
export interface LabelRow {
  name: string;
  imageUrl: string;
  siteUrl?: string;
  // A file in the label art folder picked by hand (a file name).
  artFile?: string;
  // The parent label's name, when this is a sublabel (one level only).
  parent?: string;
}

export async function loadLabelsDb(
  fromStorage: LabelRow[] | null,
): Promise<{ labels: LabelRow[]; imported: number }> {
  return invoke("load_labels", { fromStorage });
}

export interface LabelRenameResult {
  // Releases whose label text changed.
  releases: number;
  // Of those, how many were on the relays and now wait to be republished.
  stale: number;
  // True when two or more label entries became one.
  merged: boolean;
  // The label list after the rename.
  labels: LabelRow[];
}

// Rename a label on every release and in the label list, merging it into
// `to` when that label exists already (names compare without case). One
// transaction; the result carries the new label list.
export async function renameLabel(from: string, to: string): Promise<LabelRenameResult> {
  return invoke("rename_label", { from, to });
}

// Replace every label with `labels` (the whole list, as the app holds it).
export async function saveLabelsDb(labels: LabelRow[]): Promise<void> {
  return invoke("save_labels", {
    labels: labels.map((l) => ({
      name: l.name,
      imageUrl: l.imageUrl,
      siteUrl: l.siteUrl,
      artFile: l.artFile,
      parent: l.parent,
    })),
  });
}

// Which file in the label art folder is each label's (backlog 4b, stage 3).
export interface LabelArtMatch {
  name: string;
  file: string | null;
  // "picked" | "name" | "close" | "fallback" | "missing" | "none"
  // "fallback": the picked file is gone and a file whose name IS the
  // label's stood in for it — ncover's Convert renames `X.png` to `X.jpg`.
  how: string;
  others: string[];
  // The pick that is no longer in the folder ("fallback" and "missing").
  lost?: string;
}

export interface LabelArtMatches {
  folder: string;
  files: number;
  matches: LabelArtMatch[];
  unused: string[];
}

// `<library root>/_labels`, the default label art folder (backlog 4b, 3e).
export async function labelArtDefault(): Promise<{ path: string; exists: boolean }> {
  return invoke("label_art_default");
}

export interface LabelFillItem {
  labels: string[];
  // "copy" | "download" | "exists"
  action: string;
  source: string;
  file: string;
}

export interface LabelFillPlan {
  target: string;
  targetExists: boolean;
  source: string | null;
  items: LabelFillItem[];
  nothing: string[];
}

export interface LabelFillRun {
  target: string;
  written: number;
  results: { file: string; labels: string[]; status: string }[];
  log: string;
}

// Read-only: what filling `_labels` would copy from `source` (the old label
// art folder, or null) and download from Blossom.
export async function planLabelsFill(
  source: string | null,
  labels: { name: string; imageUrl: string; artFile?: string }[],
): Promise<LabelFillPlan> {
  return invoke("plan_labels_fill", {
    source,
    labels: labels.map((l) => ({ name: l.name, imageUrl: l.imageUrl, artFile: l.artFile ?? null })),
  });
}

// Write the plan into `_labels`: never overwrites, logs every file.
// Emits `label-fill:progress`.
export async function runLabelsFill(items: LabelFillItem[]): Promise<LabelFillRun> {
  return invoke("run_labels_fill", { items });
}

// SHA-256 (hex) of one file in the label art folder: what a Blossom address
// for that exact file would be named by.
export async function labelArtFileHash(folder: string, file: string): Promise<string> {
  return invoke<string>("label_art_file_hash", { folder, file });
}

export async function matchLabelArt(
  folder: string,
  labels: { name: string; artFile?: string }[],
): Promise<LabelArtMatches> {
  return invoke("match_label_art", {
    folder,
    labels: labels.map((l) => ({ name: l.name, artFile: l.artFile ?? null })),
  });
}

// One published label image, read from its first bytes. Labels sharing an
// image share one item.
export interface LabelArtItem {
  url: string;
  host: string;
  labels: string[];
  dims: [number, number] | null;
  format: string;
  onPrimary: boolean;
  lowRes: boolean;
  overSize: boolean;
  offSquarePct: number;
  notSquare: boolean;
  otherFormat: boolean;
  unreadable: string | null;
}

// A label's own file in the label art folder beside its published image.
export interface LabelLocalItem {
  name: string;
  file: string;
  how: string;
  // The pick that is gone, when `how` is "fallback".
  lost?: string;
  bytes: number;
  dims: [number, number] | null;
  format: string;
  lowRes: boolean;
  overSize: boolean;
  offSquarePct: number;
  notSquare: boolean;
  otherFormat: boolean;
  publishedUrl: string | null;
  publishedDims: [number, number] | null;
  publishedShared: number;
  // The published image is someone else's (a placeholder, or another
  // label's own file): this master has never been published.
  publishedNotOwn: boolean;
  publishedLarger: boolean;
}

export interface LabelArtCheck {
  labels: number;
  withImage: number;
  images: number;
  items: LabelArtItem[];
  lowPx: number;
  libraryPx: number;
  squareTolerancePct: number;
  primary: string | null;
  folder: string | null;
  locals: LabelLocalItem[];
  noLocal: string[];
}

// Read-only survey of every published label image (backlog 4b, stage 1):
// one header read per distinct address, flagged as the cover quality group
// is. Emits `label-art:started` / `label-art:progress`.
export async function checkLabelArt(
  labels: { name: string; imageUrl: string; artFile?: string }[],
  servers: string[],
  folder: string | null,
): Promise<LabelArtCheck> {
  return invoke<LabelArtCheck>("check_label_art", {
    labels: labels.map((l) => ({ name: l.name, imageUrl: l.imageUrl, artFile: l.artFile ?? null })),
    servers,
    folder,
  });
}

// The flags of one local label file, in the same words.
export function labelLocalKinds(r: LabelLocalItem, check: LabelArtCheck): string[] {
  const k: string[] = [];
  if (r.lowRes) k.push(`low-res<${check.lowPx}`);
  if (r.overSize) k.push(`over-${check.libraryPx}`);
  if (r.otherFormat) k.push(r.format);
  if (r.notSquare) k.push(`off-square-${Math.round(r.offSquarePct)}%`);
  if (r.publishedNotOwn) k.push("not-its-own-image");
  if (r.publishedLarger) k.push("published-larger");
  return k;
}

// The flags of one label image, in the cover quality group's words.
export function labelArtKinds(r: LabelArtItem, check: LabelArtCheck): string[] {
  const k: string[] = [];
  if (r.unreadable) k.push("unreadable");
  if (r.lowRes) k.push(`low-res<${check.lowPx}`);
  if (r.overSize) k.push(`over-${check.libraryPx}`);
  if (r.otherFormat) k.push(r.format);
  if (r.notSquare) k.push(`off-square-${Math.round(r.offSquarePct)}%`);
  if (check.primary && !r.onPrimary) k.push("not-on-primary");
  return k;
}

// The cover list for ncover's "From a list…" scope: one line per release, no
// header, tab-separated:
//   folder · cover file · artist — title · disk WxH · published WxH · format ·
//   kinds · actions
// `folder` is the release folder (or "artist — title" when there is none);
// `cover file` is the exact image the flags are about ("-" when there is
// none), so ncover touches that file and not the rest of the folder. Kinds
// and actions are comma-separated; "-" marks an empty field. Built from a
// check already in hand; nothing is re-read.
//
// Actions, a fixed vocabulary (COVER_ACTIONS), in the order they should run:
//   resource         find a better source by hand (low-res, no cover)
//   review           look before doing anything (different picture, …)
//   ncover:square    crop to square
//   ncover:cap       shrink to the publishing size
//   ndisc:reconcile  download the published cover into the folder
//   ndisc:upload     upload the local file and republish
// A cover marked `resource` gets no ncover action: re-sourcing replaces it,
// so processing it first is wasted work.
export const COVER_ACTIONS = [
  "resource",
  "review",
  "ncover:square",
  "ncover:cap",
  "ndisc:reconcile",
  "ndisc:upload",
] as const;

const KIND_ACTION: [RegExp, (typeof COVER_ACTIONS)[number]][] = [
  // Label art (backlog 4b, 3c): a master the label's published image is
  // not, and a master in a format ncover does not write.
  [/^not-its-own-image$/, "ndisc:upload"],
  [/^other-format:/, "review"],
  [/^shrunk$/, "ndisc:upload"],
  [/^published-larger$/, "review"],
  [/^different-picture$/, "review"],
  [/^elsewhere:/, "ndisc:upload"],
  [/^no-local-file$/, "ndisc:reconcile"],
  [/^never-published$/, "ndisc:upload"],
  [/^no-cover$/, "resource"],
  [/^unreadable$/, "review"],
  [/^low-res/, "resource"],
  [/^over-/, "ncover:cap"],
  [/^off-square-/, "ncover:square"],
];

export function coverActions(kinds: string[]): string[] {
  const set = new Set<string>();
  for (const k of kinds) for (const [re, a] of KIND_ACTION) if (re.test(k)) set.add(a);
  if (set.has("resource")) for (const a of [...set]) if (a.startsWith("ncover:")) set.delete(a);
  return COVER_ACTIONS.filter((a) => set.has(a));
}

export function coverListText(check: LocalCoverCheck): string {
  const dims = (d: [number, number] | null | undefined) => (d ? `${d[0]}x${d[1]}` : "-");
  const clean = (v: string) => v.replace(/[\t\r\n]+/g, " ").trim();
  type Line = {
    folder: string | null;
    file: string | null;
    name: string;
    disk: [number, number] | null | undefined;
    published: [number, number] | null | undefined;
    format: string;
    kinds: string[];
  };
  const byId = new Map<number, Line>();
  const add = (
    r: { id: number; folder: string | null; artist: string; title: string },
    file: string | null,
    disk: [number, number] | null | undefined,
    published: [number, number] | null | undefined,
    kind: string,
    format?: string,
  ) => {
    const line = byId.get(r.id) ?? {
      folder: r.folder,
      file: null,
      name: clean(`${r.artist} — ${r.title}`),
      disk,
      published,
      format: "-",
      kinds: [],
    };
    line.file ??= file;
    line.disk ??= disk;
    line.published ??= published;
    if (format) line.format = format;
    line.kinds.push(kind);
    byId.set(r.id, line);
  };
  for (const r of check.differing)
    add(r, r.localPath, r.localDims, r.publishedDims, r.shrunk ? "shrunk" : r.publishedLarger ? "published-larger" : "different-picture");
  for (const r of check.elsewhere) add(r, r.localPath, r.localDims, r.publishedDims, `elsewhere:${r.host}`);
  for (const r of check.noLocal) add(r, null, null, r.publishedDims, "no-local-file");
  for (const r of check.noCover) add(r, r.localPath, null, null, r.localPath ? "never-published" : "no-cover");
  for (const r of check.quality) {
    const kinds = qualityKinds(r, check);
    kinds.forEach((k, n) => add(r, r.localPath, r.dims, null, k, n === 0 ? r.format : undefined));
  }
  const lines = [...byId.values()].map((l) =>
    [
      l.folder ? clean(l.folder) : l.name,
      l.file ? clean(l.file) : "-",
      l.name,
      dims(l.disk),
      dims(l.published),
      l.format,
      l.kinds.join(","),
      coverActions(l.kinds).join(",") || "-",
    ].join("\t"),
  );
  return lines.length ? lines.join("\n") + "\n" : "";
}

// The label list for ncover's "From a list…" (backlog 4b, stage 3c): the
// cover list's format, one line per label whose own file in the label art
// folder is flagged:
//   label art folder · the label's file (full path) · label name ·
//   local WxH · published WxH · format · kinds · actions
// Every line names its file, so ncover takes only that file from the shared
// folder (ncover's list scope keeps several named files per folder). Labels
// with no file are left out: a line without a file would ask ncover for the
// whole folder. Kinds as the label check's chips; actions from the same
// table as covers, so Square and Cap pick the lines they are for.
export function labelListText(check: LabelArtCheck): string {
  if (!check.folder) return "";
  const folder = check.folder.replace(/[\\/]+$/, "");
  const dims = (d: [number, number] | null) => (d ? `${d[0]}x${d[1]}` : "-");
  const clean = (v: string) => v.replace(/[\t\r\n]+/g, " ").trim();
  const lines = check.locals
    .map((r) => {
      const kinds: string[] = [];
      if (!r.dims && !r.otherFormat) kinds.push("unreadable");
      if (r.lowRes) kinds.push(`low-res<${check.lowPx}`);
      if (r.overSize) kinds.push(`over-${check.libraryPx}`);
      if (r.otherFormat) kinds.push(`other-format:${r.format}`);
      if (r.notSquare) kinds.push(`off-square-${r.offSquarePct}%`);
      if (r.publishedNotOwn) kinds.push("not-its-own-image");
      if (r.publishedLarger) kinds.push("published-larger");
      return { r, kinds };
    })
    .filter(({ kinds }) => kinds.length > 0)
    .map(({ r, kinds }) =>
      [
        clean(folder),
        clean(`${folder}/${r.file}`),
        clean(r.name),
        dims(r.dims),
        dims(r.publishedDims),
        r.format,
        kinds.join(","),
        coverActions(kinds).join(",") || "-",
      ].join("\t"),
    );
  return lines.length ? lines.join("\n") + "\n" : "";
}

// The flags of one quality item, as export kinds.
export function qualityKinds(r: CoverQualityItem, check: LocalCoverCheck): string[] {
  const k: string[] = [];
  if (!r.dims) k.push("unreadable");
  if (r.lowRes) k.push(`low-res<${check.lowPx}`);
  if (r.overSize) k.push(`over-${check.libraryPx}`);
  if (r.notSquare) k.push(`off-square-${r.offSquarePct}%`);
  return k;
}

export async function writeCoverList(destPath: string, text: string): Promise<void> {
  return invoke<void>("write_cover_list", { destPath, text });
}

export interface SavePublishedCovers {
  saved: number;
  results: { id: number; status: string; written: string | null }[];
  // Where this run moved the replaced local covers.
  attic: string;
}

// "Blossom is the right one": download each release's published cover and
// make it the cover on disk. The download must match the hash in its URL;
// every cover.* it replaces is moved to the app's cover-attic (with a log),
// never deleted. Publishes nothing: the disk then matches what's published.
export async function savePublishedCoversToDisk(
  releaseIds: number[],
): Promise<SavePublishedCovers> {
  return invoke<SavePublishedCovers>("save_published_covers_to_disk", { releaseIds });
}

export interface LocalCoverUploads {
  uploaded: number;
  results: { id: number; status: string; newUrl: string | null }[];
  warnings: string[];
}

// Upload the local cover of each release, as the per-release button does.
// Leaves each uploaded release stale; never publishes.
export async function uploadLocalCovers(
  releaseIds: number[],
  servers: string[],
): Promise<LocalCoverUploads> {
  return invoke<LocalCoverUploads>("upload_local_covers", { releaseIds, servers });
}

export interface ArtworkRename {
  releaseId: number;
  artist: string;
  title: string;
  from: string;
  to: string;
  // After an apply: "ok", or the error. null in check-only mode.
  status: string | null;
}

export interface ArtworkTidy {
  folders: number;
  // Folders already holding exactly one image named cover.<ext>.
  already: number;
  // Folders with more than one image — left for a person.
  several: number;
  renames: ArtworkRename[];
  skipped: { artist: string; title: string; file: string; reason: string }[];
  renamed: number;
  // Where the renames were recorded, after an apply.
  log: string | null;
}

// Rename each release folder's only image to cover.<ext> and point the release
// at it. apply=false only reports. Never overwrites; publishes nothing.
export async function tidyArtworkNames(apply: boolean): Promise<ArtworkTidy> {
  return invoke<ArtworkTidy>("tidy_artwork_names", { apply });
}

export interface FolderAssignment {
  releaseId: number;
  artist: string;
  title: string;
  medium: string;
  folder: string;
  // "create" | "link" | "taken"; after an apply "ok" or the error.
  action: string;
}

export interface FolderAssignments {
  root: string;
  items: FolderAssignment[];
  done: number;
}

// Give every release without a folder one under the library root
// (<root>/<Artist>/<Title>). apply=false only reports. Publishes nothing.
export async function assignReleaseFolders(apply: boolean): Promise<FolderAssignments> {
  return invoke<FolderAssignments>("assign_release_folders", { apply });
}

export interface CoverMirroring {
  primary: string;
  mirrors: string[];
  // Distinct images on the primary server — covers plus label art.
  covers: number;
  // Copies still to make — one per cover per mirror that lacks it.
  pending: number;
  mirrored: number;
  errors: string[];
}

// Copy every cover on the primary server to the mirrors. fix=false reports how
// many copies are outstanding; fix=true makes them. What was sent is recorded,
// so a re-run sends only what is new. `extraUrls` are other images on the
// primary to mirror alongside — the label art, which lives in the UI's store.
// Emits `cover-mirror:started` / `cover-mirror:progress` (ImportProgress).
export async function mirrorCoversToBlossom(
  servers: string[],
  extraUrls: string[],
  fix: boolean,
): Promise<CoverMirroring> {
  return invoke<CoverMirroring>("mirror_covers_to_blossom", {
    servers,
    extraUrls,
    fix,
  });
}

export interface LabelArtMove {
  name: string;
  oldUrl: string;
  newUrl: string | null;
  // "ok" once moved, else the error.
  status: string;
}

export interface LabelArtMigration {
  server: string;
  skipped: number;
  moves: LabelArtMove[];
  migrated: number;
  errors: string[];
}

// Move record-label images onto the primary Blossom server. The labels are
// the UI's, so they go in and the new addresses come back — the caller stores
// them. Does not publish the labels manifest. Emits `label-art:started` /
// `label-art:progress` (ImportProgress).
export async function migrateLabelArtToBlossom(
  servers: string[],
  labels: Array<{ name: string; imageUrl: string }>,
): Promise<LabelArtMigration> {
  return invoke<LabelArtMigration>("migrate_label_art_to_blossom", {
    servers,
    labels,
  });
}

// Publish the Blossom server list (kind:10063) so clients can find a cover by
// hash on any of the servers.
export async function publishBlossomServers(
  servers: string[],
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_blossom_servers", { servers, relays });
}

// --- Nostr identity ----------------------------------------------------------

export interface Keypair {
  npub: string;
  nsec: string;
}

export async function generateKeypair(): Promise<Keypair> {
  return invoke<Keypair>("generate_keypair");
}

export async function importKeypair(nsec: string): Promise<string> {
  return invoke<string>("import_keypair", { nsec });
}

export async function getNpub(): Promise<string | null> {
  return invoke<string | null>("get_npub");
}

/** Which OS store this build compiled in. Named by Rust so the UI cannot
 *  claim a keychain the binary has no backend for. */
export async function keyringBackend(): Promise<string> {
  return invoke<string>("keyring_backend");
}

export async function clearKeypair(): Promise<void> {
  return invoke("clear_keypair");
}

// --- Nostr publish -----------------------------------------------------------

export interface RelayError {
  relay: string;
  error: string;
}

export interface PublishResult {
  eventId: string;
  naddr: string;
  acceptedBy: string[];
  rejected: RelayError[];
}

export interface PublishProgress {
  current: number;
  total: number;
  title: string;
  artist: string;
  acceptedBy: string[];
  rejected: RelayError[];
}

export interface PublishLibrarySummary {
  total: number;
  published: number;
  /** Rows left untouched — e.g. unpublishing a never/already-retracted row. */
  skipped: number;
  failed: number;
  /** Refused because a locked collection holds them. Always 0 on unpublish:
   *  a lock never retracts and never blocks a retraction. */
  locked: number;
}

// Collections — named sets of releases, opened as a scope
// (docs/collections-design-2026-11-27.md). A release may be in several or none.
export interface Collection {
  id: number;
  name: string;
  note: string | null;
  retired: boolean;
  /** Blocks publishing of every member. On by default; enforced in Rust. */
  locked: boolean;
  position: number;
  createdAt: number;
  /** `#rrggbb`, or null. Shown here and on nplay's buttons; never published. */
  color: string | null;
  count: number;
}

export interface CollectionPatch {
  name?: string;
  /** "" clears it. */
  note?: string;
  locked?: boolean;
  retired?: boolean;
  position?: number;
  /** `#rrggbb`; "" clears it. */
  color?: string;
}

/** A release publishing would refuse, and the locked collections holding it. */
export interface PublishLock {
  releaseId: number;
  collections: string[];
}

export function listCollections(includeRetired = false): Promise<Collection[]> {
  return invoke("list_collections", { includeRetired });
}

export function createCollection(name: string, note?: string): Promise<Collection> {
  return invoke("create_collection", { name, note });
}

export function updateCollection(id: number, patch: CollectionPatch): Promise<Collection> {
  return invoke("update_collection", { id, patch });
}

/** Only a retired collection can be deleted. Releases are never touched. */
export function deleteCollection(id: number): Promise<void> {
  return invoke("delete_collection", { id });
}

/** Returns how many were newly filed. */
export function addToCollection(id: number, releaseIds: number[]): Promise<number> {
  return invoke("add_to_collection", { id, releaseIds });
}

/** Returns how many were unfiled. */
export function removeFromCollection(id: number, releaseIds: number[]): Promise<number> {
  return invoke("remove_from_collection", { id, releaseIds });
}

/** Ids of the collections a release is filed in, retired ones included. */
export function releaseCollections(releaseId: number): Promise<number[]> {
  return invoke("release_collections", { releaseId });
}

export function listPublishLocks(ids?: number[]): Promise<PublishLock[]> {
  return invoke("list_publish_locks", { ids });
}

export async function publishRelease(
  releaseId: number,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_release", { releaseId, relays });
}

export async function unpublishRelease(
  releaseId: number,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("unpublish_release", { releaseId, relays });
}

export async function publishReaction(
  releaseId: number,
  content: string,
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_reaction", { releaseId, content });
}

export async function deleteReaction(
  reactionEventId: string,
): Promise<PublishResult> {
  return invoke<PublishResult>("delete_reaction", { reactionEventId });
}

/** Publish the labels.v1 manifest (kind:31238). Only entries with a
 *  non-empty name + imageUrl are included; the Rust side drops empties
 *  too. Republishing replaces (d-tag is fixed at `disco-vault:labels`). */
// labels.v1 (kind:31238). `parent` names the label's parent (sublabels,
// amendment 2026-11-26); an entry may have a parent and an empty imageUrl.
export async function publishLabels(
  labels: Array<{ name: string; imageUrl: string; parent?: string }>,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_labels", { labels, relays });
}

/** Publish an explicit set of releases by id (kind:31237). This is the ONLY
 *  bulk publish path — the caller passes exactly the ids on screen, so the op
 *  can't drift from the visible list. Reuses the publish:started /
 *  publish:progress event channel. */
export async function publishByIds(
  ids: number[],
  relays: string[],
): Promise<PublishLibrarySummary> {
  return invoke<PublishLibrarySummary>("publish_ids", { ids, relays });
}

/** Bulk retract by id — the mirror of publishByIds. Broadcasts a kind:5
 *  deletion for each id, skipping rows with nothing live to retract (never /
 *  already-retracted), and clears local publish markers the relays accept. */
export async function unpublishByIds(
  ids: number[],
  relays: string[],
): Promise<PublishLibrarySummary> {
  return invoke<PublishLibrarySummary>("unpublish_ids", { ids, relays });
}

// Feed-note drafts — the `current` view authoring side. The published wire
// form is kind:31239 (schema/feed.v1.json); these are the local, editable
// source rows. last_published_at NULL = draft / needs-republish.
export interface FeedDraft {
  id?: number | null;
  title?: string | null;
  body?: string | null;
  releaseRef?: string | null; // the `a` coordinate, or null (standalone)
  images: string[];
  links: string[];
  topics: string[];
  publishedAt?: number | null;
  lastPublishedAt?: number | null;
  lastPublishedEvent?: string | null;
  createdAt?: number | null;
  updatedAt?: number | null;
}

export async function listFeedDrafts(): Promise<FeedDraft[]> {
  return invoke<FeedDraft[]>("list_feed_drafts");
}

/** Insert (id null) or update a draft; returns the row id. Editing a
 *  previously published draft clears its publish-state → needs republish. */
export async function saveFeedDraft(draft: FeedDraft): Promise<number> {
  return invoke<number>("save_feed_draft", { draft });
}

export async function deleteFeedDraft(id: number): Promise<void> {
  return invoke("delete_feed_draft", { id });
}

export async function publishFeedNote(
  id: number,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_feed_note", { id, relays });
}

export async function unpublishFeedNote(
  id: number,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("unpublish_feed_note", { id, relays });
}

// Contributor curation — registry (kind:30000) + sign-off (kind:4550) / revoke.

/** Replace the contributor registry. Accepts npub or hex; the full list is
 *  published each call (empty list removes all contributors). */
export async function publishRegistry(
  contributors: string[],
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("publish_registry", { contributors, relays });
}

/** Owner sign-off (kind:4550) on a contributor feed note. */
export async function approveFeedNote(
  noteAddress: string,
  noteEventId: string,
  authorPubkey: string,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("approve_feed_note", {
    noteAddress,
    noteEventId,
    authorPubkey,
    relays,
  });
}

/** Revoke a prior sign-off (kind:5 referencing the kind:4550 event). */
export async function revokeApproval(
  approvalEventId: string,
  relays: string[],
): Promise<PublishResult> {
  return invoke<PublishResult>("revoke_approval", { approvalEventId, relays });
}

/** Summary of the suite-shared published manifest ndisc exports for the other
 *  apps (ntree samples only released material, for instance). */
export interface ManifestSummary {
  path: string;
  releases: number;
  /** Published, but with no folder on disk — a consumer can't act on these. */
  withoutPath: number;
}

/** Write the list of Nostr-published releases to ~/.local/share/ndisc-suite/
 *  published.json. ndisc is the only app that knows what is published; this is
 *  how the others find out, without coupling to this schema. */
export async function exportPublishedManifest(): Promise<ManifestSummary> {
  return invoke<ManifestSummary>("export_published_manifest");
}

// ---- duplicate resolution (trash the losing copy) ---------------------------

/// What a release's folder actually holds — the evidence for choosing which
/// duplicate copy to keep. Read-only.
export interface FolderAudit {
  dir: string;
  exists: boolean;
  fileCount: number;
  totalBytes: number;
  /** e.g. "FLAC 192000/24" — exposes a 24/192 copy vs a 16/44.1 one. */
  formats: string[];
  /** Audio file names, so the UI can show what only ONE copy has. */
  tracks: string[];
}

export async function auditReleaseFolder(releaseId: number): Promise<FolderAudit> {
  return invoke<FolderAudit>("audit_release_folder", { releaseId });
}

export interface ResolveSummary {
  trashedDir: string;
  files: number;
  bytes: number;
  retracted: boolean;
}

/// Move the losing release's folder to the OS trash, drop its row, and remember
/// the path so a rescan cannot re-import it. Guarded server-side; irreversible
/// from ndisc (recover from the desktop Trash if needed).
export async function resolveDuplicate(
  keepId: number,
  trashId: number,
  relays: string[],
): Promise<ResolveSummary> {
  return invoke<ResolveSummary>("resolve_duplicate", { keepId, trashId, relays });
}

/** Advisory notes about a folder being linked to a release — outside the
 *  library root, no audio inside, already claimed, or the home directory.
 *  Purely informational: nothing is refused, odd layouts are legitimate. */
export async function inspectReleasePath(
  path: string,
  releaseId?: number,
): Promise<string[]> {
  return invoke<string[]>("inspect_release_path", { path, releaseId });
}

/** Delete a release AND move its folder to the OS trash. Unpublished releases
 *  only — a live event must be retracted (Unpublish) first, so no naddr is left
 *  pointing at files that no longer exist. Guarded server-side; irreversible
 *  from ndisc (recover from the desktop Trash). */
export async function deleteReleaseWithFiles(
  releaseId: number,
): Promise<ResolveSummary> {
  return invoke<ResolveSummary>("delete_release_with_files", { releaseId });
}

/** Another release using a folder, or (`same: false`) one inside it. */
export interface FolderUser {
  id: number;
  artist: string;
  title: string;
  same: boolean;
}

/** The other releases using this one's folder. While there are any, the backend
 *  refuses to trash it, and refuses to ignore it if one has the same folder. */
export async function releaseFolderUsers(releaseId: number): Promise<FolderUser[]> {
  return invoke<FolderUser[]>("release_folder_users", { releaseId });
}

/** Delete a release AND record its folder so a rescan won't re-import it — the
 *  "keep the files but don't catalogue this" middle option. Files untouched.
 *  Returns the ignored path. Undo with restoreRelease + forgetMergedPath. */
export async function deleteReleaseIgnorePath(releaseId: number): Promise<string> {
  return invoke<string>("delete_release_ignore_path", { releaseId });
}

/** A folder a rescan is told to skip (a `merged_paths` row). */
export interface MergedPath {
  path: string;
  /** Set when it lost a duplicate resolution; null for delete-and-ignore. */
  survivorId: number | null;
  survivorArtist: string | null;
  survivorTitle: string | null;
  /** The folder was moved to the Trash at the time. */
  trashed: boolean;
  mergedAt: number;
  exists: boolean;
  /** On disk with audio a rescan would import — i.e. currently hidden. */
  hasAudio: boolean;
}

/** Every ignored folder, newest first, checked against disk. */
export async function listMergedPaths(): Promise<MergedPath[]> {
  return invoke<MergedPath[]>("list_merged_paths");
}

/** Un-ignore a folder so a rescan imports it again (undoes delete-and-ignore). */
export async function forgetMergedPath(path: string): Promise<void> {
  return invoke("forget_merged_path", { path });
}

/** Move an ignored folder to the Trash. Its row stays, marked trashed, so a
 *  restored copy is still skipped; un-ignore it to allow an import again. */
export async function trashIgnoredFolder(path: string): Promise<ResolveSummary> {
  return invoke<ResolveSummary>("trash_ignored_folder", { path });
}

/** Drop ignored-folder rows whose folder is gone from disk (trashed rows are
 *  kept). Returns how many were dropped. */
export async function clearMissingIgnoredFolders(): Promise<number> {
  return invoke<number>("clear_missing_ignored_folders");
}

/** Decrement the persisted orphan snapshot by one when an orphan is resolved
 *  (relocated/deleted) outside a full reconcile, so the header count tracks
 *  reality without an expensive re-scan. Clamped at 0. Returns the new count. */
export async function decrementOrphaned(): Promise<number> {
  return invoke<number>("decrement_orphaned");
}

/** Every source of a release, in order (the first is its primary). Published as
 *  `acquired` tags, so a published release goes stale. Returns the list as
 *  stored. */
export async function setReleaseSources(releaseId: number, names: string[]): Promise<string[]> {
  return invoke<string[]>("set_release_sources", { releaseId, names });
}

export interface AddSourceSummary {
  added: number;
  /** Already had that source. */
  already: number;
  /** Already had the maximum of 5. */
  full: number;
}

/** Add one source to each of these releases that has room. */
export async function addReleaseSource(releaseIds: number[], name: string): Promise<AddSourceSummary> {
  return invoke<AddSourceSummary>("add_release_source", { releaseIds, name });
}

/** The cap on sources per release (the backend enforces it too). */
export const MAX_SOURCES = 5;

/** Releases with no source at all (in the open collection, if given). */
export async function countReleasesWithoutSource(collectionId?: number): Promise<number> {
  return invoke<number>("count_releases_without_source", { collectionId });
}
