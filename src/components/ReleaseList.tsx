import { useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Circle,
  Combine,
  Disc3,
  Film,
  MicVocal,
  FolderCog,
  FolderPlus,
  FolderX,
  ImageDown,
  Image as ImageIcon,
  ImageOff,
  Link2,
  Link2Off,
  Music,
  ShoppingBag,
  MoreVertical,
  Radar,
  Lock,
  Radio,
  RefreshCw,
  Settings,
  SatelliteDish,
  Search,
  Tag,
  type LucideIcon,
} from "lucide-react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ask, open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Section } from "./Section";
import {
  GridSortToggle,
  ViewToggle,
  readGridSort,
  saveGridSort,
  type GridSort,
  type ReleaseLayout,
} from "./ViewToggle";
import { CoverGrid } from "./CoverGrid";
import { CountBadge, LeafDots } from "./LeafIcon";
import { useReview } from "../lib/review";
import {
  auditRelays,
  deleteRelease,
  exportPublishedManifest,
  extractEmbeddedCovers,
  findDuplicateGroups,
  getLibraryRoot,
  getLibraryRoots,
  listReleases,
  lyricsCounts,
  publishByIds,
  purgeRelayEvents,
  reconcileLibrary,
  reconcilePublished,
  enrichDiscogsLibrary,
  physicalReleasesMissingPressing,
  auditPublishedContent,
  reconcilePublishedCovers,
  migrateCoversToBlossom,
  listReleaseNotes,
  mirrorCoversToBlossom,
  checkLocalCovers,
  savePublishedCoversToDisk,
  type SavePublishedCovers,
  coverListText,
  qualityKinds,
  writeCoverList,
  tidyArtworkNames,
  assignReleaseFolders,
  uploadLocalCovers,
  rescanLocalCovers,
  scanLibraryChanges,
  setCoverArtUrl,
  setLibraryRoot,
  unpublishRelease,
  updateReleasePath,
  decrementOrphaned,
  listDistinctSources,
  type SourceCount,
  type ExtractSummary,
  type ImportProgress,
  type CoverLinkFilter,
  type SourceLinkFilter,
  type SourceFilter,
  type GenreFilter,
  type LabelFilter,
  type LibraryReconcileSummary,
  type LibraryRoot,
  type LibraryScanSummary,
  type OrphanEvent,
  type OrphanInfo,
  type PublishStateFilter,
  type ManifestSummary,
  type PublishedCoverReconcile,
  type CoverMigration,
  type NoteGroup,
  type CoverMirroring,
  type LocalCoverCheck,
  type LocalCoverItem,
  type ArtworkTidy,
  type FolderAssignments,
  type LocalCoverUploads,
  type PurgeSummary,
  type ReconcileSummary,
  type ContentAudit,
  type EnrichSummary,
  type EnrichProgress,
  type RelayAudit,
  type Release,
  type RescanSummary,
  type VideoFilter,
} from "../lib/tauri";
import { coverImageSrc } from "../lib/cover";
import { convertFileSrc } from "@tauri-apps/api/core";
import { getDismissedDupKeys } from "../lib/dupDismiss";
import type { ReleaseDrift } from "../lib/tauri";
import { withoutDismissed } from "../lib/driftDismiss";
import { DuplicatesDialog } from "./DuplicatesDialog";
import { DriftDialog } from "./DriftDialog";
import { ContentAuditDialog } from "./ContentAuditDialog";
import { NotesReviewDialog } from "./NotesReviewDialog";
import { IgnoredFoldersDialog } from "./IgnoredFoldersDialog";
import {
  sourceColor,
  releaseSourceColor,
  sourceSummary,
  digitalCopy,
  ownedMedia,
  sourceIsPartial,
  hasBandcampReceipt,
} from "../lib/source";
import { Dot } from "./SourceDot";
import { useSourceMetaVersion } from "../hooks/useSourceMeta";
import {
  LOCKED_FILTER,
  PUBLISH_STATES,
  publishFilterMeta,
  publishStateMeta,
  publishStateOf,
} from "../lib/publishState";
import { useScope } from "../lib/collections";
import { cn } from "../lib/cn";
import { requestSetup } from "../lib/startupChecks";
import {
  MAINT_GROUPS,
  MaintenanceDialog,
  groupOfJob,
  type MaintGroupId,
} from "./MaintenanceDialog";

// Single source of truth for the release filter set — consumed by the list
// query, the filter description, AND the bulk publish/unpublish ops. Every
// filter that narrows the visible list lives here so the ops can never operate
// on a broader set than the user sees. `visibleIds` is the exact id set on
// screen; the bulk ops act on it directly (belt), while the filter fields drive
// the human-readable description (braces).
export interface FilterContext {
  query: string;
  medium: "physical" | "digital" | null;
  publishStateFilter: PublishStateFilter | null;
  labelFilter: LabelFilter | null;
  genreFilter: GenreFilter | null;
  videoFilter: VideoFilter | null;
  coverLinkFilter: CoverLinkFilter | null;
  sourceFilter: SourceFilter | null;
  sourceLinkFilter: SourceLinkFilter | null;
  /** The open collection's name — not a filter but a scope; carried here so
   *  the bulk ops and their description say what the list really is. */
  collection: string | null;
  count: number;
  visibleIds: number[];
}

interface Props {
  reloadKey: number;
  /** The catalogue changed underneath the app (a rescan added or re-read
   *  releases): the header's counts and "last scanned" must refetch. */
  onLibraryChanged?: () => void;
  onSelect: (r: Release) => void;
  selected: Release | null;
  onFilterChange?: (ctx: FilterContext) => void;
  relays: string[];
  // Ordered Blossom servers (first = primary), for the cover migration.
  blossomServers: string[];
  // Label-art URLs, so "Mirror covers" copies those along with the covers.
  labelImageUrls: string[];
  // Home layout: the three cover grids take the whole width (App hides the
  // editor column); "list" is the list + editor.
  layout: ReleaseLayout;
  onLayoutChange: (l: ReleaseLayout) => void;
}

type MediumFilter = "" | "physical" | "digital";

// The row's publish and source dots share one size, so they read as a pair.
const ROW_DOT = 9.17;

// Alphabetical index bucket for the left rail. Keys off the artist (the list's
// sort key). Diacritics fold to their base letter so accents don't spawn
// stray buckets; digits map to themselves; everything else (symbols, empty,
// non-Latin) collapses under "#". Order of markers down the rail: # · 0–9 · A–Z.
function indexBucket(artist: string | null | undefined): string {
  const raw = (artist ?? "").trim();
  if (!raw) return "#";
  const c = raw
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .charAt(0)
    .toUpperCase();
  if (c >= "A" && c <= "Z") return c;
  if (c >= "0" && c <= "9") return c;
  return "#";
}

export function ReleaseList({
  reloadKey,
  onLibraryChanged,
  onSelect,
  selected,
  onFilterChange,
  relays,
  blossomServers,
  labelImageUrls,
  layout,
  onLayoutChange,
}: Props) {
  // The open collection (a scope above the filters) — the query narrows to it.
  const { scopeId, current: openCollection } = useScope();
  const [query, setQuery] = useState("");
  const [medium, setMedium] = useState<MediumFilter>("");
  const [publishStateFilter, setPublishStateFilter] =
    useState<"" | PublishStateFilter>("");
  const [labelFilter, setLabelFilter] = useState<"" | LabelFilter>("");
  const [genreFilter, setGenreFilter] = useState<"" | GenreFilter>("");
  const [videoFilter, setVideoFilter] = useState<"" | VideoFilter>("");
  const [sourceFilter, setSourceFilter] = useState<"" | SourceFilter>("");
  const [coverLinkFilter, setCoverLinkFilter] = useState<"" | CoverLinkFilter>(
    "",
  );
  // "No web image" doubles as the cover-fixing mode: each row gets an inline
  // URL box. A local cover.jpg doesn't count — publishing needs a web link.
  const needsCoverOnly = coverLinkFilter === "without_link";
  const [sourceLinkFilter, setSourceLinkFilter] = useState<
    "" | SourceLinkFilter
  >("");
  // Cover grids only, and remembered. CoverGrid sorts its own copy, so `items`
  // (the list, its index rail and `visibleIds`) keeps artist order.
  const [gridSort, setGridSort] = useState<GridSort>(readGridSort);
  useEffect(() => saveGridSort(gridSort), [gridSort]);
  const [items, setItems] = useState<Release[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Re-render the whole list when a source's colour / digital / physical flag is
  // edited from a detail panel (localStorage — otherwise the pairing tooltips +
  // glyphs would lag until an unrelated render). Fixes the "changed all
  // releases" appearing only after a stale delay.
  useSourceMetaVersion();
  // Duplicate review: count of non-dismissed suspect groups (toolbar badge) +
  // whether the review dialog is open.
  const [dupCount, setDupCount] = useState(0);
  const [dupOpen, setDupOpen] = useState(false);
  const [ignoredOpen, setIgnoredOpen] = useState(false);
  // Which maintenance group's dialog is open (the ⋮ menu lists groups).
  const [maintGroup, setMaintGroup] = useState<MaintGroupId | null>(null);
  // The library root, shown in the Library folder dialog. Read when that
  // dialog opens and after it is changed there. The extra roots come from
  // the suite's roots.json and are shown read-only beneath it.
  const [libraryRoot, setLibraryRootShown] = useState<string | null>(null);
  const [extraRoots, setExtraRoots] = useState<LibraryRoot[]>([]);
  const [mainRootExists, setMainRootExists] = useState(true);
  useEffect(() => {
    if (maintGroup !== "disk") return;
    getLibraryRoot()
      .then((r) => setLibraryRootShown(r ?? null))
      .catch(() => setLibraryRootShown(null));
    getLibraryRoots()
      .then((rs) => {
        setExtraRoots(rs.filter((r) => !r.primary));
        setMainRootExists(rs.find((r) => r.primary)?.exists ?? true);
      })
      .catch(() => setExtraRoots([]));
  }, [maintGroup, libraryRoot]);

  // Scroll container, for the index-rail jump-to-letter chevrons.
  const listRef = useRef<HTMLUListElement>(null);
  // Coming back from a cover grid with a tile picked: bring that row into
  // view, since the list remounts at the top.
  useEffect(() => {
    if (layout !== "list" || selected?.id == null) return;
    const id = selected.id;
    requestAnimationFrame(() => {
      listRef.current
        ?.querySelector(`[data-release-id="${id}"]`)
        ?.scrollIntoView({ block: "center" });
    });
    // Only on entering the list layout, not on every selection in it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [layout]);

  // Jump the list to the next (dir=1) / previous (dir=-1) index character —
  // the nearest first-of-bucket row below / above the current scroll top.
  // Queries the live DOM, so it stays correct under search + filters.
  function jumpBucket(dir: 1 | -1) {
    const ul = listRef.current;
    if (!ul) return;
    const ulTop = ul.getBoundingClientRect().top;
    const offsets = Array.from(
      ul.querySelectorAll<HTMLElement>("li[data-bucket-start]"),
    ).map((el) => el.getBoundingClientRect().top - ulTop);
    const EPS = 2;
    let target: number | null = null;
    if (dir === 1) {
      for (const o of offsets) {
        if (o > EPS) {
          target = o;
          break;
        }
      }
    } else {
      for (let i = offsets.length - 1; i >= 0; i--) {
        if (offsets[i] < -EPS) {
          target = offsets[i];
          break;
        }
      }
    }
    if (target != null) {
      ul.scrollTo({ top: ul.scrollTop + target, behavior: "smooth" });
    }
  }

  // Inline cover-paste state (only used when needsCoverOnly is true).
  const [drafts, setDrafts] = useState<Map<number, string>>(new Map());
  const [savingId, setSavingId] = useState<number | null>(null);
  const [autoFocusPending, setAutoFocusPending] = useState(false);
  const inputRefs = useRef<Map<number, HTMLInputElement>>(new Map());

  // Cover-cleanup background ops. Extract reads embedded artwork from audio
  // file tags; rescan walks album directories for a wider set of cover
  // filename patterns.
  // "reconcile" = relay publish-state backfill; "reconcileDisk" = the two-phase
  // disk sync (discover new folders + refresh existing) behind "Rescan library
  // folder". Distinct axes, distinct summaries.
  // "audit" = the outbound relay reconcile: ask each relay what it still
  // serves for us and diff against the DB. "purge" = the follow-up action that
  // retracts what shouldn't be there. Both are relay-side; "reconcile" is the
  // inbound direction (relays → local markers).
  type OpKind =
    | "extract"
    | "rescan"
    | "scan"
    | "reconcile"
    | "reconcileDisk"
    | "contentAudit"
    | "repressing"
    | "audit"
    | "purge"
    | "republish"
    | "manifest"
    | "coverGap"
    | "coverMigrate"
    | "coverMirror"
    | "localCovers"
    | "artworkNames"
    | "folders";
  const [activeOp, setActiveOp] = useState<OpKind | null>(null);
  const review = useReview();
  // "localCovers" runs twice — the check, then the upload — and the progress
  // line says which.
  const [localUploading, setLocalUploading] = useState(false);
  const [localSaving, setLocalSaving] = useState(false);
  const [opProgress, setOpProgress] = useState<ImportProgress | null>(null);
  // Rows for the drift review dialog, captured from the last scan summary.
  // null = dialog closed.
  const [driftRows, setDriftRows] = useState<ReleaseDrift[] | null>(null);
  // The notes review's groups, when its dialog is open. null = closed.
  const [notesOpen, setNotesOpen] = useState<NoteGroup[] | null>(null);
  // The last content audit, when its dialog is open. null = closed.
  const [auditOpen, setAuditOpen] = useState<ContentAudit | null>(null);
  // Bumped whenever a dismissal is written, so the banner re-counts.
  const [driftTick, setDriftTick] = useState(0);
  const [opSummary, setOpSummary] = useState<
    | { kind: "extract"; data: ExtractSummary }
    | { kind: "rescan"; data: RescanSummary }
    | { kind: "scan"; data: LibraryScanSummary }
    | { kind: "reconcile"; data: ReconcileSummary }
    | { kind: "reconcileDisk"; data: LibraryReconcileSummary }
    | { kind: "contentAudit"; data: ContentAudit }
    | { kind: "enrich"; data: EnrichSummary }
    | { kind: "audit"; data: RelayAudit }
    | { kind: "purge"; data: PurgeSummary }
    | { kind: "manifest"; data: ManifestSummary }
    | { kind: "coverGap"; data: PublishedCoverReconcile }
    | { kind: "coverMigrate"; data: CoverMigration }
    | { kind: "coverMirror"; data: CoverMirroring }
    | { kind: "artworkNames"; data: ArtworkTidy }
    | { kind: "folders"; data: FolderAssignments }
    | null
  >(null);

  // Maintenance ops live behind a kebab to keep the toolbar from crowding the
  // search input. Click-outside + Escape close the popover.
  const [maintMenuOpen, setMaintMenuOpen] = useState(false);
  const maintMenuRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!maintMenuOpen) return;
    function onDown(e: MouseEvent) {
      if (
        maintMenuRef.current &&
        !maintMenuRef.current.contains(e.target as Node)
      ) {
        setMaintMenuOpen(false);
      }
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") setMaintMenuOpen(false);
    }
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [maintMenuOpen]);

  function setDraft(id: number, value: string) {
    setDrafts((prev) => {
      const next = new Map(prev);
      next.set(id, value);
      return next;
    });
  }

  // Retract the stray events the audit turned up. Destructive on the relay
  // side, so it is a separate opt-in step rather than something the audit does
  // on its own. The backend re-checks every id against the DB and refuses to
  // touch anything still published, so a stale audit can't cause a repeat of
  // the whole-library unpublish.
  async function runPurge(audit: RelayAudit) {
    if (activeOp !== null || audit.purgeable.length === 0) return;
    const n = audit.purgeable.length;
    const yes = await ask(
      `Retract ${n.toLocaleString()} stray event${n === 1 ? "" : "s"} from the relays?\n\n` +
        "These are releases the relays are still serving that your library " +
        "says should not be public — either retracted/never-published " +
        "releases a relay ignored the deletion for, or leftovers whose local " +
        "release no longer exists.\n\n" +
        "A kind:5 deletion naming each event id is signed and sent. Nothing " +
        "in your library is deleted, and anything still marked published is " +
        "skipped.",
      { title: "Purge stray relay events", kind: "warning" },
    );
    if (!yes) return;

    setActiveOp("purge");
    setOpSummary(null);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("purge:started", (e) => {
          setOpProgress({ current: 0, total: e.payload, currentDir: "" });
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("purge:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const data = await purgeRelayEvents(audit.purgeable, relays);
      setOpSummary({ kind: "purge", data });
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  // Re-send releases the DB calls published that some relay isn't serving —
  // either it never took the event, or its copy predates our last edit.
  async function runRepublishMissing(audit: RelayAudit) {
    if (activeOp !== null || audit.missing.length === 0) return;
    const n = audit.missing.length;
    const yes = await ask(
      `Re-publish ${n.toLocaleString()} release${n === 1 ? "" : "s"} to the relays?\n\n` +
        "Your library marks these published, but no relay is serving them — " +
        "so no reader can see them — or the only copies out there are out of " +
        "date.\n\n" +
        "Releases that merely one relay lacks are not included: readers " +
        "union their relay set, so another relay already covers those.",
      { title: "Re-publish unserved releases", kind: "info" },
    );
    if (!yes) return;

    setActiveOp("republish");
    setOpSummary(null);
    setOpProgress(null);
    setError(null);
    try {
      await publishByIds(audit.missing, relays);
      await reload();
      // Re-audit so the panel reflects the relays' new answer rather than a
      // count the user has to take on trust.
      setOpSummary({ kind: "audit", data: await auditRelays(relays) });
    } catch (e) {
      setError(String(e));
    } finally {
      setActiveOp(null);
    }
  }

  // Materialize the published covers the flag pass turned up — downloads each
  // release's published image into its folder as cover.jpg. Writes to disk, so
  // it's an explicit opt-in step separate from the read-only flag pass (which
  // runBackgroundOp("coverGap") ran to produce this summary).
  // The backend's `drifted` is the raw disk-vs-DB count; it cannot know what
  // the user has already judged, because dismissals are frontend-only (same
  // as `ndisc.dupDismissed`). The chip must show the UNDISMISSED count, or it
  // never reaches zero and stops meaning anything.
  const pendingDrifts = useMemo<ReleaseDrift[]>(() => {
    if (
      opSummary?.kind !== "scan" &&
      opSummary?.kind !== "reconcileDisk"
    ) {
      return [];
    }
    return withoutDismissed(opSummary.data.drifts);
    // driftTick re-runs this after a dismissal is written.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [opSummary, driftTick]);

  // Move the covers the check pass listed onto the Blossom servers. Signs
  // uploads and rewrites each release's cover URL, so it is an explicit step
  // after the read-only check (runBackgroundOp("coverMigrate")). It does not
  // publish — moved releases are left stale for the ordinary publish step.
  async function runCoverMigrateFix(migration: CoverMigration) {
    const todo = migration.pending.filter((p) => p.status !== "ok");
    if (activeOp !== null || todo.length === 0) return;
    const n = todo.length;
    const yes = await ask(
      `Move ${n.toLocaleString()} cover${n === 1 ? "" : "s"} to ${migration.server}?\n\n` +
        "Each cover is downloaded from the address it has now, checked, and " +
        "uploaded under its SHA-256 — the same image, at a new address. " +
        "The release then points at the new address and is marked stale; " +
        "the old address is kept on record and nothing is deleted from the " +
        "old host.\n\n" +
        "Nothing is published. Readers keep seeing the old covers until you " +
        "publish the stale releases. Safe to stop and run again.",
      { title: "Move covers to Blossom", kind: "info" },
    );
    if (!yes) return;

    setActiveOp("coverMigrate");
    setOpSummary(null);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("cover-migrate:started", (e) => {
          setOpProgress({ current: 0, total: e.payload, currentDir: "" });
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("cover-migrate:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const data = await migrateCoversToBlossom(blossomServers, true);
      setOpSummary({ kind: "coverMigrate", data });
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  // Copy the covers on the primary Blossom server to the mirrors — the
  // follow-up to the check pass (runBackgroundOp("coverMirror")). Changes
  // nothing a release publishes; it only adds copies elsewhere.
  // Create (or link) the listed folders. Changes the library on disk, so it
  // is confirmed. Nothing is published; covers follow via Reconcile.
  async function runFolderAssign(fa: FolderAssignments) {
    const n = fa.items.filter((i) => i.action === "create" || i.action === "link").length;
    if (activeOp !== null || n === 0) return;
    const yes = await ask(
      `Give ${n.toLocaleString()} release${n === 1 ? "" : "s"} a folder under ${fa.root}?\n\n` +
        "Each gets <Artist>/<Title>, created empty, or an existing unlinked " +
        "folder of that name is linked. Folders that belong to another release " +
        "are left alone.\n\nNothing is published. Run “Reconcile published " +
        "covers” afterwards to download each release's cover into its folder.",
      { title: "Give every release a folder", kind: "info" },
    );
    if (!yes) return;
    setActiveOp("folders");
    setError(null);
    try {
      setOpSummary({ kind: "folders", data: await assignReleaseFolders(true) });
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setActiveOp(null);
    }
  }

  // Rename each listed folder's only image to cover.<ext>. Changes files on
  // disk, so it is confirmed; every rename is logged and nothing is published.
  async function runArtworkRename(tidy: ArtworkTidy) {
    const n = tidy.renames.filter((r) => r.status !== "ok").length;
    if (activeOp !== null || n === 0) return;
    const yes = await ask(
      `Rename ${n.toLocaleString()} image${n === 1 ? "" : "s"} to cover.*?\n\n` +
        "Each is the only image in its release folder. It is renamed in place " +
        "(.jpeg becomes .jpg), never over an existing file, and the release " +
        "points at the new name. Every rename is logged in artwork-renames.tsv " +
        "in ndisc's data folder.\n\nNothing is published or uploaded.",
      { title: "Tidy artwork names", kind: "info" },
    );
    if (!yes) return;
    setActiveOp("artworkNames");
    setError(null);
    try {
      setOpSummary({ kind: "artworkNames", data: await tidyArtworkNames(true) });
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setActiveOp(null);
    }
  }

  // Local covers vs Blossom — CHECK pass (runBackgroundOp("localCovers")).
  // Read-only: hashes every published release's cover file against the hash in
  // its Blossom URL, then sizes the mismatches. Network: one ranged read per
  // mismatch, nothing signed.
  async function runLocalCoverCheck() {
    setActiveOp("localCovers");
    setOpSummary(null);
    setOpProgress({ current: 0, total: 0, currentDir: "" });
    setError(null);
    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("cover-local:started", (e) => {
          setOpProgress({ current: 0, total: e.payload, currentDir: "" });
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("cover-local:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const data = await checkLocalCovers(blossomServers);
      // The results live in the review store; the overlay opens on them as
      // soon as the check finishes, with the summary line left in place.
      review.setCover({ data, uploads: null, saves: null, run: (review.cover?.run ?? 0) + 1 });
      review.show("covers");
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  // Upload the chosen local covers to Blossom. Signs uploads and re-points each
  // release, so it is an explicit, confirmed step after the check. It does not
  // publish — uploaded releases are left stale for the ordinary publish step.
  async function runLocalCoverUpload(
    check: LocalCoverCheck,
    ids: number[],
    saves: SavePublishedCovers | null,
  ) {
    if (activeOp !== null || ids.length === 0) return;
    if (blossomServers.length === 0) {
      setError(
        "No Blossom server is set yet — add one under “Blossom servers” in the Nostr panel first.",
      );
      return;
    }
    const n = ids.length;
    const yes = await ask(
      `Upload ${n.toLocaleString()} local cover${n === 1 ? "" : "s"} to ${blossomServers[0]}?\n\n` +
        "Each release's cover file on disk is uploaded under its SHA-256 and " +
        "copied to the mirrors. The release then points at it and is marked " +
        "stale; the old address is kept on record and nothing is deleted.\n\n" +
        "Nothing is published. Readers keep seeing the old covers until you " +
        "publish the stale releases.",
      { title: "Upload local covers", kind: "info" },
    );
    if (!yes) return;

    // The progress line is the list's, under the overlay: close it while the
    // upload runs, and open it again on the result.
    review.close();
    setActiveOp("localCovers");
    setLocalUploading(true);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);
    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<ImportProgress>("cover-local:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const uploads = await uploadLocalCovers(ids, blossomServers);
      review.setCover({ data: check, uploads, saves, run: review.cover?.run ?? 0 });
      await reload();
      review.show("covers");
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setLocalUploading(false);
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  // Blossom wins: download the chosen releases' published covers over the
  // local files. The replaced files go to the cover attic, never deleted.
  async function runSavePublishedCovers(
    check: LocalCoverCheck,
    ids: number[],
    uploads: LocalCoverUploads | null,
  ) {
    if (activeOp !== null || ids.length === 0) return;
    const n = ids.length;
    const yes = await ask(
      `Replace ${n.toLocaleString()} local cover${n === 1 ? "" : "s"} with the published image?\n\n` +
        "Each release's published cover is downloaded from Blossom, checked " +
        "against the hash in its address, and written as cover.* in the " +
        "release folder. The cover file it replaces is moved to ndisc's " +
        "cover attic (with a log), not deleted.\n\n" +
        "Nothing is published: afterwards the file on disk is what readers " +
        "already see.",
      { title: "Keep the Blossom copy", kind: "info" },
    );
    if (!yes) return;

    review.close();
    setActiveOp("localCovers");
    setLocalSaving(true);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);
    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<ImportProgress>("cover-local:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const saves = await savePublishedCoversToDisk(ids);
      review.setCover({ data: check, uploads, saves, run: review.cover?.run ?? 0 });
      await reload();
      review.show("covers");
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setLocalSaving(false);
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  async function runCoverMirrorFix(mirroring: CoverMirroring) {
    if (activeOp !== null || mirroring.pending === 0) return;
    const n = mirroring.pending;
    const yes = await ask(
      `Make ${n.toLocaleString()} cop${n === 1 ? "y" : "ies"} on ${mirroring.mirrors.join(", ")}?\n\n` +
        `Each cover is read back from ${mirroring.primary}, checked against ` +
        "its hash, and uploaded to every mirror that doesn't have it yet. " +
        "Cover URLs stay as they are and nothing is published.\n\n" +
        "A mirror can be slow — allow several seconds per cover. Safe to " +
        "stop and run again; what has been copied is remembered.",
      { title: "Mirror covers", kind: "info" },
    );
    if (!yes) return;

    setActiveOp("coverMirror");
    setOpSummary(null);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("cover-mirror:started", (e) => {
          setOpProgress({ current: 0, total: e.payload, currentDir: "" });
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("cover-mirror:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const data = await mirrorCoversToBlossom(
        blossomServers,
        labelImageUrls,
        true,
      );
      setOpSummary({ kind: "coverMirror", data });
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  async function runCoverGapFix(reconcile: PublishedCoverReconcile) {
    if (activeOp !== null || reconcile.gaps.length === 0) return;
    const n = reconcile.gaps.length;
    const yes = await ask(
      `Download published cover art for ${n.toLocaleString()} release${n === 1 ? "" : "s"} and write it into each folder?\n\n` +
        "These are releases published to the relays whose cover isn't a file " +
        "on disk yet — so the local players (nplay, nview) and the web reader " +
        "show them blank. For each, the published image is fetched and saved " +
        "as cover.jpg in the release folder (replacing any stray cover.* so " +
        "there's exactly one). Nothing on the relays changes.",
      { title: "Materialize published covers", kind: "info" },
    );
    if (!yes) return;

    setActiveOp("coverGap");
    setOpSummary(null);
    setOpProgress({ current: 0, total: n, currentDir: "" });
    setError(null);

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("cover-reconcile:started", (e) => {
          setOpProgress({ current: 0, total: e.payload, currentDir: "" });
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("cover-reconcile:progress", (e) => {
          setOpProgress(e.payload);
        }),
      );
      const data = await reconcilePublishedCovers(true);
      setOpSummary({ kind: "coverGap", data });
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
      setOpProgress(null);
    }
  }

  // The Review overlay acts through these while Home is open. A ref keeps
  // them pointing at this render's functions and the latest results.
  const coverActRef = useRef({
    check: () => {},
    upload: (_ids: number[]) => {},
    save: (_ids: number[]) => {},
  });
  coverActRef.current = {
    check: () => {
      if (activeOp === null) void runLocalCoverCheck();
    },
    upload: (ids) => {
      const c = review.cover;
      if (c) void runLocalCoverUpload(c.data, ids, c.saves);
    },
    save: (ids) => {
      const c = review.cover;
      if (c) void runSavePublishedCovers(c.data, ids, c.uploads);
    },
  };
  const { setCoverActions } = review;
  useEffect(() => {
    setCoverActions({
      check: () => coverActRef.current.check(),
      upload: (ids) => coverActRef.current.upload(ids),
      save: (ids) => coverActRef.current.save(ids),
      busy: activeOp !== null,
    });
  }, [activeOp, setCoverActions]);
  useEffect(() => () => setCoverActions(null), [setCoverActions]);

  async function runBackgroundOp(kind: OpKind) {
    if (activeOp !== null) return;

    if (kind === "localCovers") {
      // With results held, the menu opens them; Review's Run again is the
      // new check, so looking again never costs a rescan.
      if (review.cover) {
        review.show("covers");
        return;
      }
      await runLocalCoverCheck();
      return;
    }

    // Release folders — CHECK pass. Local and read-only: lists the releases
    // with no folder and the one each would get. runFolderAssign applies it.
    if (kind === "folders") {
      setActiveOp("folders");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        setOpSummary({ kind: "folders", data: await assignReleaseFolders(false) });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Artwork names — CHECK pass. Read-only and local: lists the folders whose
    // only image is not yet called cover.<ext>. runArtworkRename applies it.
    if (kind === "artworkNames") {
      setActiveOp("artworkNames");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        setOpSummary({ kind: "artworkNames", data: await tidyArtworkNames(false) });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Export the published set for the other suite apps (ntree samples only
    // released material). ndisc is the only app that knows what is published;
    // a shared manifest is how the others find out, without coupling them to
    // this schema or this DB's location.
    if (kind === "manifest") {
      setActiveOp("manifest");
      setOpSummary(null);
      setError(null);
      try {
        setOpSummary({ kind: "manifest", data: await exportPublishedManifest() });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Repair the pressing strings a pre-beta.11 scan overwrote with a codec.
    // Targeted rather than a `force` pass over every Discogs-linked release:
    // force would also rewrite `label` everywhere, reverting local label
    // styling to whatever Discogs spells it.
    if (kind === "repressing") {
      let ids: number[] = [];
      try {
        ids = await physicalReleasesMissingPressing();
      } catch (e) {
        setError(String(e));
        return;
      }
      if (ids.length === 0) {
        setError("No physical release is missing its pressing string.");
        return;
      }
      const yes = await ask(
        `${ids.length} physical release(s) carry a codec where a pressing ` +
          "string belongs. Re-fetch those from Discogs?\n\n" +
          "Only these are touched — not the whole library. Discogs is " +
          "canonical for format, category, label, catalogue number and " +
          "country, so a local label spelling may be replaced by the " +
          "Discogs one.",
        { title: "Repair pressing strings", kind: "info" },
      );
      if (!yes) return;
      setActiveOp("repressing");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      const un: UnlistenFn[] = [];
      try {
        // enrich already emits these; the op just had nobody listening.
        un.push(
          await listen<number>("enrich:started", (e) => {
            setOpProgress({ current: 0, total: e.payload, currentDir: "" });
          }),
        );
        un.push(
          await listen<EnrichProgress>("enrich:progress", (e) => {
            setOpProgress({
              current: e.payload.current,
              total: e.payload.total,
              currentDir: e.payload.label,
            });
          }),
        );
        setOpSummary({
          kind: "enrich",
          data: await enrichDiscogsLibrary(false, ids),
        });
        await reload();
      } catch (e) {
        setError(String(e));
      } finally {
        un.forEach((f) => f());
        setOpProgress(null);
        setActiveOp(null);
      }
      return;
    }

    // The content audit — the only check that reads what the relays are
    // actually SERVING and compares it with the row. publish_state is a flag
    // and the relay audit checks existence/timestamps; neither would notice a
    // release whose content changed without anything marking it stale.
    if (kind === "contentAudit") {
      const yes = await ask(
        "Fetch every published release from the configured relays and " +
          "compare the served event, tag by tag, with what this catalogue " +
          "would emit today?\n\n" +
          "Read-only — nothing is signed, sent, or written. Reports which " +
          "releases the wire disagrees with, and on which tags.",
        { title: "Audit published content", kind: "info" },
      );
      if (!yes) return;
      setActiveOp("contentAudit");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      const unlisteners: UnlistenFn[] = [];
      try {
        unlisteners.push(
          await listen<number>("audit:started", (e) => {
            setOpProgress({ current: 0, total: e.payload, currentDir: "" });
          }),
        );
        unlisteners.push(
          await listen<ImportProgress>("audit:progress", (e) => {
            setOpProgress(e.payload);
          }),
        );
        const data = await auditPublishedContent(relays);
        setOpSummary({ kind: "contentAudit", data });
        if (data.drifted.length > 0) setAuditOpen(data);
      } catch (e) {
        setError(String(e));
      } finally {
        unlisteners.forEach((f) => f());
        setOpProgress(null);
        setActiveOp(null);
      }
      return;
    }

    // The outbound relay audit — read-only, and the only way to see events a
    // relay is serving that the DB has no idea about (ghosts and orphans).
    if (kind === "audit") {
      const yes = await ask(
        "Ask each configured relay what it is currently serving for your " +
          "key, and compare it with your library?\n\n" +
          "Read-only — nothing is signed or sent. Reports, per relay: how " +
          "many releases are live and correct, how many are still being " +
          "served that shouldn't be (relays that ignored a deletion), " +
          "leftovers with no local release, and any published release the " +
          "relay is missing.",
        { title: "Reconcile relays", kind: "info" },
      );
      if (!yes) return;
      setActiveOp("audit");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        setOpSummary({ kind: "audit", data: await auditRelays(relays) });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Reconcile is a network op, not a filesystem walk — no progress events,
    // a different summary shape, so it takes its own short path.
    if (kind === "reconcile") {
      const yes = await ask(
        "Fetch your published releases from the configured relays and " +
          "backfill local publish state?\n\n" +
          "Read-only on the relay side — no events are signed or sent. " +
          "Releases that relays already hold but the local DB still marks " +
          "as unpublished get their publish state restored.",
        { title: "Reconcile published state", kind: "info" },
      );
      if (!yes) return;
      setActiveOp("reconcile");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        const data = await reconcilePublished(relays);
        setOpSummary({ kind: "reconcile", data });
        await reload();
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Published-cover reconcile — FLAG pass. Read-only, no network: scans
    // published releases for ones whose canonical art (cover_art_url) has no
    // file on disk under the same finder nplay uses. The summary panel then
    // offers to materialize them (runCoverGapFix).
    if (kind === "coverGap") {
      setActiveOp("coverGap");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        const data = await reconcilePublishedCovers(false);
        setOpSummary({ kind: "coverGap", data });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Blossom cover migration — CHECK pass. Read-only, no network: counts the
    // covers already on the primary server and lists the rest. The summary
    // panel then offers to move them (runCoverMigrateFix).
    if (kind === "coverMigrate") {
      if (blossomServers.length === 0) {
        setError(
          "No Blossom server is set yet — add one under “Blossom servers” in the Nostr panel first.",
        );
        return;
      }
      setActiveOp("coverMigrate");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        const data = await migrateCoversToBlossom(blossomServers, false);
        setOpSummary({ kind: "coverMigrate", data });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Blossom mirror — CHECK pass. Read-only, no network: counts the covers on
    // the primary server and the copies the mirrors still lack. The summary
    // panel then offers to make them (runCoverMirrorFix).
    if (kind === "coverMirror") {
      if (blossomServers.length < 2) {
        setError(
          "No mirror is set — add a second server under “Blossom servers” in the Nostr panel first.",
        );
        return;
      }
      setActiveOp("coverMirror");
      setOpSummary(null);
      setOpProgress(null);
      setError(null);
      try {
        const data = await mirrorCoversToBlossom(
          blossomServers,
          labelImageUrls,
          false,
        );
        setOpSummary({ kind: "coverMirror", data });
      } catch (e) {
        setError(String(e));
      } finally {
        setActiveOp(null);
      }
      return;
    }

    // Disk reconcile — two phases (discover new folders, then refresh
    // existing) with their own import:*/scan:* progress events. Root is the
    // configured/derived library folder; bail with a nudge if there's none.
    if (kind === "reconcileDisk") {
      const root = await getLibraryRoot().catch(() => null);
      if (!root) {
        setError(
          "No library folder is set yet — use “Set library folder…” first.",
        );
        return;
      }
      // Extra roots from roots.json, each with the collection it files into.
      const roots = await getLibraryRoots().catch(() => []);
      const where =
        roots.length > 1
          ? roots
              .map(
                (r) =>
                  `${r.path}` +
                  (r.collection ? `  → filed in ${r.collection}` : ""),
              )
              .join("\n")
          : root;
      const yes = await ask(
        `Rescan the library ${roots.length > 1 ? "folders" : "folder"} for changes?\n\n${where}\n\n` +
          "Phase 1 discovers album folders on disk not yet in the library " +
          "and adds them (existing releases are skipped). Phase 2 re-reads " +
          "every release with a path — recounting tracks and videos, " +
          "backfilling empty labels/notes, and flagging any whose folder " +
          "has gone missing (orphans). Curated labels and Discogs data are " +
          "preserved.",
        { title: "Rescan library folder", kind: "info" },
      );
      if (!yes) return;

      setActiveOp("reconcileDisk");
      setOpSummary(null);
      setOpProgress({ current: 0, total: 0, currentDir: "" });
      setError(null);

      const unlisteners: UnlistenFn[] = [];
      try {
        for (const ev of ["import:started", "scan:started"]) {
          unlisteners.push(
            await listen<number>(ev, (e) => {
              setOpProgress((p) => ({
                current: 0,
                total: e.payload,
                currentDir: p?.currentDir ?? "",
              }));
            }),
          );
        }
        for (const ev of ["import:progress", "scan:progress"]) {
          unlisteners.push(
            await listen<ImportProgress>(ev, (e) => {
              setOpProgress(e.payload);
            }),
          );
        }
        const data = await reconcileLibrary();
        setOpSummary({ kind: "reconcileDisk", data });
        await reload();
        onLibraryChanged?.();
      } catch (e) {
        setError(String(e));
      } finally {
        unlisteners.forEach((f) => f());
        setActiveOp(null);
      }
      return;
    }

    const config =
      kind === "extract"
        ? {
            prompt:
              "Scan digital releases without a cover and extract embedded " +
                "artwork from their audio file tags?\n\n" +
                "For each release with embedded artwork, a file named " +
                "cover-extracted.{jpg,png,…} will be written into the album " +
                "directory and used as the local cover.",
            startEvent: "extract:started",
            progressEvent: "extract:progress",
          }
        : kind === "rescan"
          ? {
              prompt:
                "Re-scan album directories for cover-art image files using " +
                  "broader filename matching (albumart.*, art.*, files named " +
                  "after the album, etc.)?\n\n" +
                  "Only releases that still have no cover will be touched — " +
                  "no existing data is overwritten.",
              startEvent: "rescan:started",
              progressEvent: "rescan:progress",
            }
          : {
              prompt:
                "Scan the whole library for filesystem changes?\n\n" +
                  "For each release with a file path, re-reads audio tags " +
                  "and looks up the local cover, updating the DB to match " +
                  "what's on disk. Reports refreshed / unchanged / " +
                  "orphaned (path missing) counts at the end.\n\n" +
                  "Useful after editing files in another music app.",
              startEvent: "scan:started",
              progressEvent: "scan:progress",
            };

    const dialogTitle =
      kind === "extract"
        ? "Extract embedded artwork"
        : kind === "rescan"
          ? "Rescan local covers"
          : "Scan library for changes";
    const yes = await ask(config.prompt, {
      title: dialogTitle,
      kind: "info",
    });
    if (!yes) return;

    setActiveOp(kind);
    setOpSummary(null);
    setOpProgress({ current: 0, total: 0, currentDir: "" });
    setError(null);

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>(config.startEvent, (e) => {
          setOpProgress((p) => ({
            current: p?.current ?? 0,
            total: e.payload,
            currentDir: p?.currentDir ?? "",
          }));
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>(config.progressEvent, (e) => {
          setOpProgress(e.payload);
        }),
      );

      if (kind === "extract") {
        const data = await extractEmbeddedCovers();
        setOpSummary({ kind: "extract", data });
      } else if (kind === "rescan") {
        const data = await rescanLocalCovers();
        setOpSummary({ kind: "rescan", data });
      } else {
        const data = await scanLibraryChanges();
        setOpSummary({ kind: "scan", data });
      }
      await reload();
      onLibraryChanged?.();
    } catch (e) {
      setError(String(e));
    } finally {
      unlisteners.forEach((f) => f());
      setActiveOp(null);
    }
  }

  // Override the auto-derived reconcile root. Prefilled with the current
  // effective root so the picker opens where the library already lives.
  async function setLibraryFolder() {
    setMaintMenuOpen(false);
    const current = await getLibraryRoot().catch(() => null);
    let picked: string | null;
    try {
      const result = await openDialog({
        directory: true,
        multiple: false,
        title: "Set your music library folder",
        defaultPath: current ?? undefined,
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setError(String(e));
      return;
    }
    if (!picked) return;
    try {
      await setLibraryRoot(picked);
      setLibraryRootShown(picked);
      await reload();
    } catch (e) {
      setError(String(e));
    }
  }

  async function deleteOrphan(e: React.MouseEvent, orphan: OrphanInfo) {
    e.preventDefault();
    e.stopPropagation();
    const yes = await ask(
      `Delete the database row for "${orphan.artist} — ${orphan.title}"?\n\n` +
        `Old path: ${orphan.filePath}\n\n` +
        `The release is already missing from disk; this removes the orphaned ` +
        `DB row. Any previously-published Nostr event remains until you ` +
        `Unpublish it.`,
      { title: "Delete orphan", kind: "warning" },
    );
    if (!yes) return;
    try {
      await deleteRelease(orphan.id);
      setOpSummary((prev) => {
        if (prev?.kind === "scan") {
          return {
            kind: "scan",
            data: {
              ...prev.data,
              scanned: Math.max(0, prev.data.scanned - 1),
              orphaned: Math.max(0, prev.data.orphaned - 1),
              orphans: prev.data.orphans.filter((o) => o.id !== orphan.id),
            },
          };
        }
        if (prev?.kind === "reconcileDisk") {
          return {
            kind: "reconcileDisk",
            data: {
              ...prev.data,
              orphaned: Math.max(0, prev.data.orphaned - 1),
              orphans: prev.data.orphans.filter((o) => o.id !== orphan.id),
            },
          };
        }
        return prev;
      });
      await decrementOrphaned().catch(() => {});
      await reload();
      onLibraryChanged?.();
    } catch (err) {
      setError(String(err));
    }
  }

  async function relocateOrphan(
    e: React.MouseEvent,
    orphan: OrphanInfo,
  ) {
    e.preventDefault();
    e.stopPropagation();
    let picked: string | null;
    try {
      const result = await openDialog({
        directory: true,
        multiple: false,
        title: `New location for ${orphan.artist} — ${orphan.title}`,
      });
      picked = typeof result === "string" ? result : null;
    } catch (err) {
      setError(String(err));
      return;
    }
    if (!picked) return;

    try {
      await updateReleasePath(orphan.id, picked);
      setOpSummary((prev) => {
        if (prev?.kind === "scan") {
          return {
            kind: "scan",
            data: {
              ...prev.data,
              orphaned: Math.max(0, prev.data.orphaned - 1),
              refreshed: prev.data.refreshed + 1,
              orphans: prev.data.orphans.filter((o) => o.id !== orphan.id),
            },
          };
        }
        if (prev?.kind === "reconcileDisk") {
          return {
            kind: "reconcileDisk",
            data: {
              ...prev.data,
              orphaned: Math.max(0, prev.data.orphaned - 1),
              refreshed: prev.data.refreshed + 1,
              orphans: prev.data.orphans.filter((o) => o.id !== orphan.id),
            },
          };
        }
        return prev;
      });
      await decrementOrphaned().catch(() => {});
      await reload();
      onLibraryChanged?.();
    } catch (err) {
      setError(String(err));
    }
  }

  async function unpublishOrphan(
    e: React.MouseEvent,
    orphan: OrphanEvent,
  ) {
    e.preventDefault();
    e.stopPropagation();
    const label =
      [orphan.artist, orphan.title].filter(Boolean).join(" — ") ||
      `disco-vault:${orphan.id}`;
    const yes = await ask(
      `Delete the stale Nostr event for "${label}"?\n\n` +
        `This release has no local row (id ${orphan.id}) — the event is ` +
        `left over from a DB rebuild that shifted release ids. A kind:5 ` +
        `deletion will be sent to your relays to remove it.`,
      { title: "Unpublish orphan", kind: "warning" },
    );
    if (!yes) return;
    try {
      await unpublishRelease(orphan.id, relays);
      setOpSummary((prev) => {
        if (!prev || prev.kind !== "reconcile") return prev;
        return {
          kind: "reconcile",
          data: {
            ...prev.data,
            orphans: prev.data.orphans.filter((o) => o.id !== orphan.id),
          },
        };
      });
    } catch (err) {
      setError(String(err));
    }
  }

  async function saveCover(releaseId: number) {
    const url = drafts.get(releaseId)?.trim();
    if (!url || savingId !== null) return;
    setSavingId(releaseId);
    setError(null);
    try {
      await setCoverArtUrl(releaseId, url);
      const savedIdx = items.findIndex((r) => r.id === releaseId);
      const nextId =
        savedIdx >= 0 && savedIdx + 1 < items.length
          ? items[savedIdx + 1].id
          : undefined;
      setItems((prev) => prev.filter((r) => r.id !== releaseId));
      setDrafts((prev) => {
        const next = new Map(prev);
        next.delete(releaseId);
        return next;
      });
      if (nextId !== undefined) {
        requestAnimationFrame(() => {
          inputRefs.current.get(nextId)?.focus();
        });
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setSavingId(null);
    }
  }

  async function reload() {
    setLoading(true);
    setError(null);
    try {
      const list = await listReleases(
        query,
        // Physical is narrowed below, not in SQL: it means every release you
        // have physically, which follows from its source and your choices.
        medium === "digital" ? medium : undefined,
        undefined, // needsCover — superseded by the web-image filter
        publishStateFilter || undefined,
        labelFilter || undefined,
        genreFilter || undefined,
        videoFilter || undefined,
        coverLinkFilter || undefined,
        sourceFilter || undefined,
        sourceLinkFilter || undefined,
        scopeId,
      );
      setItems(
        medium === "physical"
          ? list.filter((r) => ownedMedia(r).physical)
          : list,
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reloadKey, scopeId, medium, publishStateFilter, labelFilter, genreFilter, videoFilter, coverLinkFilter, sourceFilter, sourceLinkFilter]);

  // Suspect-duplicate group count for the toolbar badge (non-dismissed only).
  // Cheap read; refreshed on the same beat as the list.
  function refreshDupCount() {
    const dismissed = getDismissedDupKeys();
    findDuplicateGroups()
      .then((gs) => setDupCount(gs.filter((g) => !dismissed.has(g.key)).length))
      .catch(() => setDupCount(0));
  }
  useEffect(() => {
    refreshDupCount();
  }, [reloadKey]);

  // Which releases have lyric files beside their tracks. A side lookup rather
  // than a field on the release: lyrics live in the folders (nplay shows and
  // edits them), so this is re-read from disk and a failure just means no
  // markers.
  const [lyrics, setLyrics] = useState<Record<number, number>>({});
  useEffect(() => {
    let alive = true;
    lyricsCounts()
      .then((m) => {
        if (alive) setLyrics(m);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  // Bubble the FULL filter set + the exact visible id list up so the Nostr
  // panel's bulk ops act on precisely what's on screen (and describe it in
  // full). Every filter must be represented here — a missing one silently
  // broadens the op vs the view.
  const visibleIds = items
    .map((r) => r.id)
    .filter((id): id is number => id !== undefined);
  const visibleIdsKey = visibleIds.join(",");
  useEffect(() => {
    if (!onFilterChange) return;
    onFilterChange({
      query,
      medium: medium === "" ? null : medium,
      publishStateFilter: publishStateFilter === "" ? null : publishStateFilter,
      labelFilter: labelFilter === "" ? null : labelFilter,
      genreFilter: genreFilter === "" ? null : genreFilter,
      videoFilter: videoFilter === "" ? null : videoFilter,
      coverLinkFilter: coverLinkFilter === "" ? null : coverLinkFilter,
      sourceFilter: sourceFilter === "" ? null : sourceFilter,
      sourceLinkFilter: sourceLinkFilter === "" ? null : sourceLinkFilter,
      collection: openCollection?.name ?? null,
      count: items.length,
      visibleIds,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    query,
    medium,
    publishStateFilter,
    labelFilter,
    genreFilter,
    videoFilter,
    coverLinkFilter,
    sourceFilter,
    sourceLinkFilter,
    openCollection?.name,
    visibleIdsKey,
    onFilterChange,
  ]);

  // When the no-web-image filter is turned on, autofocus the first row's URL
  // input once the list has loaded.
  useEffect(() => {
    if (needsCoverOnly) {
      setAutoFocusPending(true);
    } else {
      setDrafts(new Map());
      inputRefs.current.clear();
    }
  }, [needsCoverOnly]);

  useEffect(() => {
    if (!autoFocusPending || items.length === 0) return;
    const firstId = items[0].id;
    if (firstId !== undefined) {
      requestAnimationFrame(() => {
        inputRefs.current.get(firstId)?.focus();
      });
    }
    setAutoFocusPending(false);
  }, [items, autoFocusPending]);

  const publishedCount = items.filter(
    (r) => r.lastPublishedAt != null,
  ).length;
  const unpublishedCount = items.length - publishedCount;

  return (
    <Section
      title=""
      icon={
        <>
          <ViewToggle value={layout} onChange={onLayoutChange} />
          {layout !== "list" && (
            <GridSortToggle value={gridSort} onChange={setGridSort} />
          )}
        </>
      }
      bodyClassName="lg:min-h-0"
      right={
        <span className="text-xs text-muted">
          <span className="text-accent font-mono">{items.length}</span>{" "}
          {items.length === 1 ? "release" : "releases"}
          {items.length > 0 && (
            <>
              <span className="ml-1">
                ·{" "}
                <span className="text-mauve font-mono">
                  {publishedCount}
                </span>{" "}
                published
              </span>
              <span className="ml-1">
                ·{" "}
                <span className="text-fg font-mono">
                  {unpublishedCount}
                </span>{" "}
                unpublished
              </span>
            </>
          )}
          {needsCoverOnly && (
            <span className="ml-1 text-warn">· no web image</span>
          )}
        </span>
      }
      className="lg:flex-1 lg:min-h-0"
    >
      <div className="flex gap-2 items-center">
        <div className="relative flex-1">
          <Search
            size={14}
            className="absolute left-2 top-1/2 -translate-y-1/2 text-muted"
          />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && reload()}
            placeholder="search …"
            className="w-full pl-7 pr-3 py-2 rounded-md bg-surface text-fg
                       placeholder:text-muted outline-none border border-transparent
                       focus:border-accent/50 text-xs"
            spellCheck={false}
          />
        </div>
        <FilterToggle
          Icon={Disc3}
          value={medium}
          onChange={(v) => setMedium(v as MediumFilter)}
          filledValue="physical"
          outlinedValue="digital"
          tooltipDefault="Filter by medium — click cycles have physically / main medium digital / any"
          tooltipFilled="Everything you have physically, with or without a digital copy (click for digital)"
          tooltipOutlined="Main medium: digital (click to clear)"
        />
        <SourceFilterMenu
          value={sourceFilter}
          onChange={setSourceFilter}
          reloadKey={reloadKey}
        />
        <PublishStateFilter
          value={publishStateFilter}
          onChange={setPublishStateFilter}
        />
        <FilterToggle
          Icon={Tag}
          value={labelFilter}
          onChange={(v) => setLabelFilter(v as "" | LabelFilter)}
          filledValue="with_label"
          outlinedValue="without_label"
          tooltipDefault="Filter by presence of a record label — click cycles has / no / any"
          tooltipFilled="Label: has label (click for no label)"
          tooltipOutlined="Label: no label (click to clear)"
        />
        <FilterToggle
          Icon={Music}
          value={genreFilter}
          onChange={(v) => setGenreFilter(v as "" | GenreFilter)}
          filledValue="with_genre"
          outlinedValue="without_genre"
          tooltipDefault="Filter by presence of a genre tag — click cycles has / no / any"
          tooltipFilled="Genre: has genre (click for no genre)"
          tooltipOutlined="Genre: no genre (click to clear)"
        />
        <FilterToggle
          Icon={Film}
          value={videoFilter}
          onChange={(v) => setVideoFilter(v as "" | VideoFilter)}
          filledValue="with_video"
          outlinedValue="without_video"
          tooltipDefault="Filter by audio-visual content — click cycles has video / audio-only / any"
          tooltipFilled="Video: has video (click for audio-only)"
          tooltipOutlined="Video: audio-only (click to clear)"
        />
        <FilterToggle
          Icon={ImageIcon}
          OutlinedIcon={ImageOff}
          noFill
          value={coverLinkFilter}
          onChange={(v) => setCoverLinkFilter(v as "" | CoverLinkFilter)}
          filledValue="with_link"
          outlinedValue="without_link"
          tooltipDefault="Filter by web image link — click cycles has link / no link / any"
          tooltipFilled="Web image: has link (click for no link)"
          tooltipOutlined="Web image: no link — paste a URL on each row (click to clear)"
        />
        <FilterToggle
          Icon={Link2}
          OutlinedIcon={Link2Off}
          value={sourceLinkFilter}
          onChange={(v) => setSourceLinkFilter(v as "" | SourceLinkFilter)}
          filledValue="with_source"
          outlinedValue="without_source"
          tooltipDefault="Filter by source link — click cycles has link / no link / any"
          tooltipFilled="Source: has link (click for no link)"
          tooltipOutlined="Source: no link (click to clear)"
        />
        {dupCount > 0 && (
          <button
            onClick={() => setDupOpen(true)}
            className="relative p-2 rounded-md bg-surface hover:bg-surfaceHover text-fg"
            title={`Review ${dupCount} suspected duplicate group${dupCount === 1 ? "" : "s"}`}
          >
            <Combine size={14} />
            <span
              className="absolute -top-1 -right-1 min-w-[15px] h-[15px] px-0.5
                         rounded-full bg-warn text-bg text-[9px] font-medium
                         grid place-items-center"
            >
              {dupCount}
            </span>
          </button>
        )}
        <button
          onClick={reload}
          disabled={loading}
          className="p-2 rounded-md bg-surface hover:bg-surfaceHover text-fg
                     disabled:opacity-50"
          title="Reload"
        >
          <RefreshCw size={14} className={loading ? "animate-spin" : ""} />
        </button>
        <div className="relative" ref={maintMenuRef}>
          <button
            onClick={() => setMaintMenuOpen((v) => !v)}
            className="p-2 rounded-md bg-surface hover:bg-surfaceHover text-fg"
            title="Library maintenance"
            aria-haspopup="menu"
            aria-expanded={maintMenuOpen}
          >
            <MoreVertical
              size={14}
              className={activeOp ? "animate-pulse text-accent" : ""}
            />
          </button>
          {maintMenuOpen && (
            <div
              role="menu"
              className="absolute right-0 top-full mt-1 z-20 w-60
                         rounded-md bg-panel border border-surface/60
                         shadow-lg overflow-hidden text-xs"
            >
              {MAINT_GROUPS.map((g) => (
                <MaintMenuItem
                  key={g.id}
                  icon={g.icon}
                  label={`${g.title}…`}
                  detail={g.blurb}
                  count={g.jobs.length}
                  active={groupOfJob(activeOp) === g.id}
                  disabled={false}
                  onClick={() => {
                    setMaintMenuOpen(false);
                    setMaintGroup(g.id);
                  }}
                />
              ))}
              <div className="border-t border-muted/40" role="separator" />
              <MaintMenuItem
                icon={<Settings size={14} />}
                label="Setup…"
                detail="Run Setup again: library folder, import, key, relay, Blossom"
                active={false}
                disabled={activeOp !== null}
                onClick={() => {
                  setMaintMenuOpen(false);
                  requestSetup();
                }}
              />
            </div>
          )}
        </div>
      </div>

      {dupOpen && (
        <DuplicatesDialog
          relays={relays}
          onClose={() => setDupOpen(false)}
          onResolved={() => {
            refreshDupCount();
            reload();
          }}
        />
      )}

      {maintGroup && (
        <MaintenanceDialog
          group={maintGroup}
          activeOp={activeOp}
          onClose={() => setMaintGroup(null)}
          footer={
            maintGroup === "disk" ? (
              <div className="space-y-1.5">
                <div className="flex items-center gap-3 rounded-md px-3 py-2">
                  <span className="shrink-0 text-muted">
                    <FolderCog size={14} />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="text-xs text-fg">Library folder</div>
                    <div
                      className="text-[11px] text-muted font-mono truncate"
                      title={libraryRoot ?? undefined}
                    >
                      {libraryRoot ?? "not set"}
                    </div>
                    {libraryRoot && !mainRootExists && (
                      <div className="text-[11px] text-warn">
                        not found (a drive not mounted?)
                      </div>
                    )}
                  </div>
                  <button
                    onClick={setLibraryFolder}
                    disabled={activeOp !== null}
                    className="shrink-0 px-2 py-1 rounded-md text-[11px] bg-surface
                               hover:bg-surfaceHover text-fg
                               disabled:opacity-50 disabled:cursor-not-allowed"
                  >
                    Change…
                  </button>
                </div>
                {extraRoots.map((r) => (
                  <div
                    key={`${r.name}:${r.path}`}
                    className="flex items-center gap-3 rounded-md px-3 py-2"
                  >
                    <span className="shrink-0 text-muted">
                      <FolderPlus size={14} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-xs text-fg">
                        Also scanned{" "}
                        <span className="text-muted font-mono">{r.name}</span>
                      </div>
                      <div
                        className="text-[11px] text-muted font-mono truncate"
                        title={r.path}
                      >
                        {r.path}
                      </div>
                      <div
                        className={cn(
                          "text-[11px]",
                          r.exists ? "text-muted" : "text-warn",
                        )}
                      >
                        {!r.exists
                          ? "not found (a drive not mounted?) · skipped by the rescan"
                          : r.collection
                            ? `new releases filed in ${r.collection}` +
                              (r.collectionLocked === false
                                ? " · not locked, can publish"
                                : " · locked, never published") +
                              (r.category ? ` · category ${r.category}` : "")
                            : r.category
                              ? `category ${r.category}`
                              : "not filed"}
                      </div>
                    </div>
                  </div>
                ))}
                {extraRoots.length > 0 && (
                  <div className="px-3 text-[11px] text-muted">
                    Extra folders are set in{" "}
                    <span className="font-mono">roots.json</span>, shared with
                    the other suite apps.
                  </div>
                )}
                <div className="flex items-center gap-3 rounded-md px-3 py-2">
                  <span className="shrink-0 text-muted">
                    <FolderX size={14} />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="text-xs text-fg">Ignored folders</div>
                    <div className="text-[11px] text-muted">
                      Folders the rescan skips. Review them and un-ignore.
                    </div>
                  </div>
                  <button
                    onClick={() => {
                      setMaintGroup(null);
                      setIgnoredOpen(true);
                    }}
                    disabled={activeOp !== null}
                    className="shrink-0 px-2 py-1 rounded-md text-[11px] bg-surface
                               hover:bg-surfaceHover text-fg
                               disabled:opacity-50 disabled:cursor-not-allowed"
                  >
                    Open…
                  </button>
                </div>
              </div>
            ) : undefined
          }
          onRun={async (id) => {
            setMaintGroup(null);
            if (id === "notes") {
              setError(null);
              try {
                setNotesOpen(await listReleaseNotes());
              } catch (e) {
                setError(String(e));
              }
              return;
            }
            runBackgroundOp(id);
          }}
        />
      )}

      {ignoredOpen && (
        <IgnoredFoldersDialog onClose={() => setIgnoredOpen(false)} />
      )}

      {notesOpen && (
        <NotesReviewDialog
          groups={notesOpen}
          onClose={() => setNotesOpen(null)}
          onCleared={() => reload()}
        />
      )}

      {auditOpen && (
        <ContentAuditDialog
          audit={auditOpen}
          onClose={() => setAuditOpen(null)}
          onQueued={() => reload()}
        />
      )}

      {driftRows && (
        <DriftDialog
          drifts={driftRows}
          onClose={() => setDriftRows(null)}
          onApplied={() => reload()}
          onChanged={() => setDriftTick((t) => t + 1)}
        />
      )}

      {error && (
        <p className="mt-2 text-xs text-alert font-mono break-all">{error}</p>
      )}

      {activeOp && opProgress && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs">
          <div className="flex justify-between text-muted">
            <span>
              {activeOp === "extract"
                ? "extracting embedded artwork"
                : activeOp === "rescan"
                  ? "scanning for local cover files"
                  : activeOp === "reconcileDisk"
                    ? "reconciling library folder"
                    : activeOp === "purge"
                      ? "retracting stray events from relays"
                      : activeOp === "coverGap"
                        ? "materializing published covers"
                        : activeOp === "coverMigrate"
                          ? "moving covers to Blossom"
                          : activeOp === "coverMirror"
                            ? "copying covers to the mirrors"
                            : activeOp === "localCovers"
                              ? localUploading
                                ? "uploading local covers to Blossom"
                                : localSaving
                                  ? "saving published covers to disk"
                                  : "comparing local covers with Blossom"
                            : activeOp === "contentAudit"
                          ? "comparing published events with the catalogue"
                          : activeOp === "repressing"
                            ? "re-fetching pressings from Discogs"
                            : "scanning library for changes"}{" "}
              <span className="font-mono text-fg">
                {opProgress.current.toLocaleString()}/
                {(opProgress.total || 0).toLocaleString()}
              </span>
            </span>
          </div>
          <div className="mt-1 h-1.5 rounded-full bg-surface overflow-hidden">
            <div
              className="h-full bg-accent transition-[width] duration-150"
              style={{
                width: `${
                  opProgress.total > 0
                    ? Math.min(
                        100,
                        (opProgress.current / opProgress.total) * 100,
                      )
                    : 0
                }%`,
              }}
            />
          </div>
          <div className="mt-1 text-[10px] font-mono text-fg/60 truncate">
            {opProgress.currentDir}
          </div>
        </div>
      )}

      {activeOp === "reconcile" && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                        text-muted flex items-center gap-2">
          <SatelliteDish size={12} className="animate-pulse text-accent" />
          contacting relays — fetching published releases…
        </div>
      )}

      {activeOp === "coverGap" && !opProgress && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                        text-muted flex items-center gap-2">
          <ImageDown size={12} className="animate-pulse text-accent" />
          checking published releases for cover art missing on disk…
        </div>
      )}

      {activeOp === "audit" && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                        text-muted flex items-center gap-2">
          <Radar size={12} className="animate-pulse text-accent" />
          querying relays — this walks the full event set, give it a moment…
        </div>
      )}

      {activeOp === "republish" && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                        text-muted flex items-center gap-2">
          <SatelliteDish size={12} className="animate-pulse text-accent" />
          re-publishing missing releases…
        </div>
      )}

      {!activeOp && opSummary?.kind === "audit" && (
        <RelayAuditPanel
          audit={opSummary.data}
          onPurge={() => runPurge(opSummary.data)}
          onRepublish={() => runRepublishMissing(opSummary.data)}
          onDismiss={() => setOpSummary(null)}
        />
      )}

      {!activeOp && !opSummary && review.cover && (() => {
        const c = review.cover;
        return (
          <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                          flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => review.show("covers")}
              title="Open the results in Review"
              className="flex flex-wrap gap-x-3 gap-y-0.5 text-left hover:opacity-80"
            >
                {c.uploads && (
                  <span className="text-ok">
                    uploaded{" "}
                    <span className="font-mono">{c.uploads.uploaded}</span>
                  </span>
                )}
                <span
                  className={
                    c.data.differing.length > 0 ? "text-warn" : "text-muted"
                  }
                >
                  differ{" "}
                  <span className="font-mono">{c.data.differing.length}</span>
                </span>
                <span className="text-muted">
                  same as published{" "}
                  <span className="font-mono">{c.data.same}</span>
                </span>
                {c.data.elsewhere.length > 0 && (
                  <span className="text-warn">
                    elsewhere{" "}
                    <span className="font-mono">{c.data.elsewhere.length}</span>
                  </span>
                )}
                {c.data.noLocal.length > 0 && (
                  <span className="text-warn">
                    no local file{" "}
                    <span className="font-mono">{c.data.noLocal.length}</span>
                  </span>
                )}
                {c.data.quality.length > 0 && (
                  <span className="text-warn">
                    quality{" "}
                    <span className="font-mono">{c.data.quality.length}</span>
                  </span>
                )}
                {c.data.noCover.length > 0 && (
                  <span className="text-alert">
                    no cover{" "}
                    <span className="font-mono">{c.data.noCover.length}</span>
                  </span>
                )}
                {c.data.warnings.length > 0 && (
                  <span className="text-warn">
                    warnings{" "}
                    <span className="font-mono">{c.data.warnings.length}</span>
                  </span>
                )}
            </button>
            <span className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                onClick={() => review.show("covers")}
                className="px-2 py-0.5 rounded bg-accent/15 text-accent font-medium hover:bg-accent/25 transition-colors"
              >
                Review
              </button>
              <button
                type="button"
                onClick={() => {
                  review.close();
                  review.setCover(null);
                }}
                className="text-muted hover:text-fg text-[10px] px-1"
                aria-label="Dismiss"
                title="Dismiss these results"
              >
                ✕
              </button>
            </span>
          </div>
        );
      })()}

      {!activeOp && opSummary && opSummary.kind !== "audit" && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs
                        flex items-center justify-between gap-2">
          <div className="flex flex-wrap gap-x-3 gap-y-0.5">
            {opSummary.kind === "extract" && (
              <>
                <span className="text-ok">
                  extracted{" "}
                  <span className="font-mono">{opSummary.data.extracted}</span>
                </span>
                <span className="text-muted">
                  no embedded{" "}
                  <span className="font-mono">
                    {opSummary.data.noEmbedded}
                  </span>
                </span>
                {opSummary.data.noAudio > 0 && (
                  <span className="text-muted">
                    no audio{" "}
                    <span className="font-mono">{opSummary.data.noAudio}</span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "rescan" && (
              <>
                <span className="text-ok">
                  matched{" "}
                  <span className="font-mono">{opSummary.data.matched}</span>
                </span>
                <span className="text-muted">
                  no match{" "}
                  <span className="font-mono">{opSummary.data.noMatch}</span>
                </span>
                {opSummary.data.noDir > 0 && (
                  <span className="text-muted">
                    no dir{" "}
                    <span className="font-mono">{opSummary.data.noDir}</span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "scan" && (
              <>
                <span className="text-ok">
                  refreshed{" "}
                  <span className="font-mono">{opSummary.data.refreshed}</span>
                </span>
                <span className="text-muted">
                  unchanged{" "}
                  <span className="font-mono">{opSummary.data.noChanges}</span>
                </span>
                {pendingDrifts.length > 0 && (
                  <button
                    onClick={() => setDriftRows(pendingDrifts)}
                    className="text-warn underline decoration-dotted underline-offset-2
                      cursor-pointer hover:text-fg hover:decoration-solid"
                    title={
                      "Files disagree with your curated title/artist/year. " +
                      "Nothing was changed — click to review."
                    }
                  >
                    drift{" "}
                    <span className="font-mono">{pendingDrifts.length}</span>
                  </button>
                )}
                {opSummary.data.orphaned > 0 && (
                  <span className="text-warn">
                    orphaned{" "}
                    <span className="font-mono">{opSummary.data.orphaned}</span>
                  </span>
                )}
                {opSummary.data.noAudio > 0 && (
                  <span className="text-muted">
                    no audio{" "}
                    <span className="font-mono">{opSummary.data.noAudio}</span>
                  </span>
                )}
                {opSummary.data.unmounted > 0 && (
                  <span
                    className="text-warn"
                    title={
                      "Their library folder isn't there (is the drive mounted?). " +
                      "They weren't read and aren't orphans: " +
                      Object.entries(opSummary.data.unmountedByRoot)
                        .map(([name, n]) => `${name} ${n}`)
                        .join(", ")
                    }
                  >
                    not mounted{" "}
                    <span className="font-mono">{opSummary.data.unmounted}</span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "reconcileDisk" && (
              <>
                <span className="text-ok">
                  new{" "}
                  <span className="font-mono">{opSummary.data.imported}</span>
                </span>
                <span className="text-ok">
                  refreshed{" "}
                  <span className="font-mono">{opSummary.data.refreshed}</span>
                </span>
                <span className="text-muted">
                  unchanged{" "}
                  <span className="font-mono">{opSummary.data.noChanges}</span>
                </span>
                {pendingDrifts.length > 0 && (
                  <button
                    onClick={() => setDriftRows(pendingDrifts)}
                    className="text-warn underline decoration-dotted underline-offset-2
                      cursor-pointer hover:text-fg hover:decoration-solid"
                    title={
                      "Files disagree with your curated title/artist/year. " +
                      "Nothing was changed — click to review."
                    }
                  >
                    drift{" "}
                    <span className="font-mono">{pendingDrifts.length}</span>
                  </button>
                )}
                {opSummary.data.orphaned > 0 && (
                  <span className="text-warn">
                    orphaned{" "}
                    <span className="font-mono">{opSummary.data.orphaned}</span>
                  </span>
                )}
                {opSummary.data.noAudio > 0 && (
                  <span className="text-muted">
                    no audio{" "}
                    <span className="font-mono">{opSummary.data.noAudio}</span>
                  </span>
                )}
                {opSummary.data.roots
                  .filter((r) => !r.primary)
                  .map((r) =>
                    r.missing ? (
                      <span
                        key={r.name}
                        className="text-warn"
                        title={
                          `${r.path} isn't there (is the drive mounted?). ` +
                          "Nothing was imported from it" +
                          (r.unmounted > 0
                            ? `, and its ${r.unmounted} release${r.unmounted === 1 ? " was" : "s were"} left unread, not marked as orphans.`
                            : ".")
                        }
                      >
                        {r.name} not mounted
                        {r.unmounted > 0 && (
                          <>
                            {" "}
                            <span className="font-mono">{r.unmounted}</span>
                          </>
                        )}
                      </span>
                    ) : (
                      <span
                        key={r.name}
                        className="text-muted"
                        title={
                          `${r.path}` +
                          (r.collection
                            ? ` — new releases are filed in ${r.collection}`
                            : "")
                        }
                      >
                        {r.name} new{" "}
                        <span className="font-mono">{r.imported}</span>
                      </span>
                    ),
                  )}
                {opSummary.data.ignored > 0 && (
                  <button
                    onClick={() => setIgnoredOpen(true)}
                    className="text-muted underline decoration-dotted underline-offset-2
                      cursor-pointer hover:text-fg hover:decoration-solid"
                    title="Folders on disk the rescan skipped because they are ignored — click to review"
                  >
                    ignored{" "}
                    <span className="font-mono">{opSummary.data.ignored}</span>
                  </button>
                )}
              </>
            )}
            {opSummary.kind === "enrich" && (
              <>
                <span className="text-muted">
                  checked{" "}
                  <span className="font-mono">{opSummary.data.scanned}</span>
                </span>
                <span className="text-ok">
                  repaired{" "}
                  <span className="font-mono">{opSummary.data.enriched}</span>
                </span>
                {opSummary.data.skipped > 0 && (
                  <span className="text-muted">
                    skipped{" "}
                    <span className="font-mono">{opSummary.data.skipped}</span>
                  </span>
                )}
                {opSummary.data.errors.length > 0 && (
                  <span className="text-alert">
                    errors{" "}
                    <span className="font-mono">
                      {opSummary.data.errors.length}
                    </span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "contentAudit" && (
              <>
                <span className="text-muted">
                  checked{" "}
                  <span className="font-mono">{opSummary.data.found}</span>
                </span>
                <span className="text-ok">
                  match{" "}
                  <span className="font-mono">{opSummary.data.matching}</span>
                </span>
                {opSummary.data.drifted.length > 0 && (
                  <button
                    onClick={() => setAuditOpen(opSummary.data)}
                    className="text-warn underline decoration-dotted underline-offset-2
                      cursor-pointer hover:text-fg hover:decoration-solid"
                    title="The relays are serving something other than what this catalogue would emit — click to review."
                  >
                    drifted{" "}
                    <span className="font-mono">
                      {opSummary.data.drifted.length}
                    </span>
                  </button>
                )}
                {opSummary.data.absent.length > 0 && (
                  <span className="text-alert">
                    absent{" "}
                    <span className="font-mono">
                      {opSummary.data.absent.length}
                    </span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "coverGap" && (
              <>
                {opSummary.data.fixed > 0 && (
                  <span className="text-ok">
                    materialized{" "}
                    <span className="font-mono">{opSummary.data.fixed}</span>
                  </span>
                )}
                <span
                  className={
                    opSummary.data.gaps.some((g) => g.fixed === null) &&
                    opSummary.data.gaps.length > 0
                      ? "text-warn"
                      : "text-muted"
                  }
                >
                  missing on disk{" "}
                  <span className="font-mono">
                    {opSummary.data.gaps.filter((g) => g.fixed !== "ok").length}
                  </span>
                </span>
                {opSummary.data.shared.length > 0 && (
                  <span
                    className="text-warn"
                    title={opSummary.data.shared
                      .map((g) => `${g.artist} — ${g.title}: ${g.dir}`)
                      .join("\n")}
                  >
                    share a folder{" "}
                    <span className="font-mono">
                      {opSummary.data.shared.length}
                    </span>
                  </span>
                )}
                <span className="text-muted">
                  already on disk{" "}
                  <span className="font-mono">{opSummary.data.onDisk}</span>
                </span>
                <span className="text-muted">
                  published{" "}
                  <span className="font-mono">{opSummary.data.considered}</span>
                </span>
                {opSummary.data.gaps.length > 0 &&
                  opSummary.data.gaps.some((g) => g.fixed === null) && (
                    <button
                      onClick={() => runCoverGapFix(opSummary.data)}
                      className="px-2 py-0.5 rounded bg-mauve/15 text-mauve
                                 hover:bg-mauve hover:text-bg text-[10px]
                                 font-medium transition-colors"
                      title="Download each published cover into its release folder"
                    >
                      Materialize {opSummary.data.gaps.length} cover
                      {opSummary.data.gaps.length === 1 ? "" : "s"}
                    </button>
                  )}
              </>
            )}
            {opSummary.kind === "coverMigrate" && (
              <>
                {opSummary.data.migrated > 0 && (
                  <span className="text-ok">
                    moved{" "}
                    <span className="font-mono">{opSummary.data.migrated}</span>
                  </span>
                )}
                <span
                  className={
                    opSummary.data.pending.some((p) => p.status !== "ok")
                      ? "text-warn"
                      : "text-muted"
                  }
                >
                  {opSummary.data.pending.some((p) => p.status !== null)
                    ? "not moved"
                    : "to move"}{" "}
                  <span className="font-mono">
                    {opSummary.data.pending.filter((p) => p.status !== "ok").length}
                  </span>
                </span>
                <span className="text-muted">
                  already on Blossom{" "}
                  <span className="font-mono">{opSummary.data.already}</span>
                </span>
                <span className="text-muted">
                  with a cover URL{" "}
                  <span className="font-mono">{opSummary.data.considered}</span>
                </span>
                {opSummary.data.warnings.length > 0 && (
                  <span className="text-warn">
                    warnings{" "}
                    <span className="font-mono">
                      {opSummary.data.warnings.length}
                    </span>
                  </span>
                )}
                {opSummary.data.pending.some((p) => p.status !== "ok") && (
                  <button
                    onClick={() => runCoverMigrateFix(opSummary.data)}
                    className="px-2 py-0.5 rounded bg-nostr/15 text-nostr
                               hover:bg-nostr hover:text-bg text-[10px]
                               font-medium transition-colors"
                    title={`Upload each cover to ${opSummary.data.server} and point the release at it`}
                  >
                    {opSummary.data.pending.some((p) => p.status !== null)
                      ? "Retry "
                      : "Move "}
                    {opSummary.data.pending.filter((p) => p.status !== "ok").length}{" "}
                    cover
                    {opSummary.data.pending.filter((p) => p.status !== "ok")
                      .length === 1
                      ? ""
                      : "s"}
                  </button>
                )}
              </>
            )}
            {opSummary.kind === "folders" && (
              <>
                {opSummary.data.done > 0 && (
                  <span className="text-ok">
                    done <span className="font-mono">{opSummary.data.done}</span>
                  </span>
                )}
                {opSummary.data.done === 0 && (
                  <>
                    <span className={opSummary.data.items.length > 0 ? "text-warn" : "text-muted"}>
                      without a folder{" "}
                      <span className="font-mono">{opSummary.data.items.length}</span>
                    </span>
                    <span className="text-muted">
                      to create{" "}
                      <span className="font-mono">
                        {opSummary.data.items.filter((i) => i.action === "create").length}
                      </span>
                    </span>
                    <span className="text-muted">
                      to link{" "}
                      <span className="font-mono">
                        {opSummary.data.items.filter((i) => i.action === "link").length}
                      </span>
                    </span>
                  </>
                )}
                {opSummary.data.items.some((i) => i.action === "taken") && (
                  <span className="text-warn">
                    name taken{" "}
                    <span className="font-mono">
                      {opSummary.data.items.filter((i) => i.action === "taken").length}
                    </span>
                  </span>
                )}
                {opSummary.data.done === 0 &&
                  opSummary.data.items.some((i) => i.action === "create" || i.action === "link") && (
                    <button
                      onClick={() => runFolderAssign(opSummary.data)}
                      className="px-2 py-0.5 rounded bg-mauve/15 text-mauve
                                 hover:bg-mauve hover:text-bg text-[10px]
                                 font-medium transition-colors"
                      title="Create or link the listed folders"
                    >
                      Give{" "}
                      {opSummary.data.items.filter((i) => i.action === "create" || i.action === "link").length}{" "}
                      a folder
                    </button>
                  )}
              </>
            )}
            {opSummary.kind === "artworkNames" && (
              <>
                {opSummary.data.renamed > 0 && (
                  <span className="text-ok">
                    renamed{" "}
                    <span className="font-mono">{opSummary.data.renamed}</span>
                  </span>
                )}
                <span
                  className={
                    opSummary.data.renames.some((r) => r.status !== "ok")
                      ? "text-warn"
                      : "text-muted"
                  }
                >
                  {opSummary.data.renamed > 0 ? "not renamed" : "to rename"}{" "}
                  <span className="font-mono">
                    {opSummary.data.renames.filter((r) => r.status !== "ok").length}
                  </span>
                </span>
                <span className="text-muted">
                  already cover.*{" "}
                  <span className="font-mono">{opSummary.data.already}</span>
                </span>
                <span className="text-muted">
                  several images{" "}
                  <span className="font-mono">{opSummary.data.several}</span>
                </span>
                {opSummary.data.renamed === 0 && opSummary.data.renames.length > 0 && (
                  <button
                    onClick={() => runArtworkRename(opSummary.data)}
                    className="px-2 py-0.5 rounded bg-mauve/15 text-mauve
                               hover:bg-mauve hover:text-bg text-[10px]
                               font-medium transition-colors"
                    title="Rename each listed image to cover.* in its folder"
                  >
                    Rename {opSummary.data.renames.length}
                  </button>
                )}
              </>
            )}
            {opSummary.kind === "coverMirror" && (
              <>
                {opSummary.data.mirrored > 0 && (
                  <span className="text-ok">
                    copied{" "}
                    <span className="font-mono">{opSummary.data.mirrored}</span>
                  </span>
                )}
                <span
                  className={
                    opSummary.data.pending > 0 ? "text-warn" : "text-muted"
                  }
                >
                  to copy{" "}
                  <span className="font-mono">{opSummary.data.pending}</span>
                </span>
                <span className="text-muted">
                  images on Blossom{" "}
                  <span className="font-mono">{opSummary.data.covers}</span>
                </span>
                <span className="text-muted">
                  mirrors{" "}
                  <span className="font-mono">
                    {opSummary.data.mirrors.length}
                  </span>
                </span>
                {opSummary.data.pending > 0 && (
                  <button
                    onClick={() => runCoverMirrorFix(opSummary.data)}
                    className="px-2 py-0.5 rounded bg-nostr/15 text-nostr
                               hover:bg-nostr hover:text-bg text-[10px]
                               font-medium transition-colors"
                    title={`Copy to ${opSummary.data.mirrors.join(", ")}`}
                  >
                    {opSummary.data.errors.length > 0 ? "Retry " : "Copy "}
                    {opSummary.data.pending}
                  </button>
                )}
              </>
            )}
            {opSummary.kind === "reconcile" && (
              <>
                <span className="text-nostr">
                  restored{" "}
                  <span className="font-mono">{opSummary.data.updated}</span>
                </span>
                <span className="text-muted">
                  already marked{" "}
                  <span className="font-mono">
                    {opSummary.data.alreadyMarked}
                  </span>
                </span>
                <span className="text-muted">
                  on relays{" "}
                  <span className="font-mono">
                    {opSummary.data.eventsFound}
                  </span>
                </span>
                {opSummary.data.unmatched > 0 && (
                  <span className="text-warn">
                    no local match{" "}
                    <span className="font-mono">
                      {opSummary.data.unmatched}
                    </span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind === "manifest" && (
              <>
                <span className="text-ok">
                  exported{" "}
                  <span className="font-mono">{opSummary.data.releases}</span>{" "}
                  released
                </span>
                {opSummary.data.withoutPath > 0 && (
                  <span
                    className="text-muted"
                    title="Published, but with no folder on disk — nothing can sample them"
                  >
                    no folder{" "}
                    <span className="font-mono">
                      {opSummary.data.withoutPath}
                    </span>
                  </span>
                )}
                <span className="text-muted font-mono truncate max-w-[22rem]">
                  {opSummary.data.path}
                </span>
              </>
            )}
            {opSummary.kind === "purge" && (
              <>
                <span className="text-nostr">
                  retracted{" "}
                  <span className="font-mono">{opSummary.data.purged}</span>
                </span>
                {opSummary.data.skipped > 0 && (
                  <span className="text-muted">
                    left alone (still published){" "}
                    <span className="font-mono">{opSummary.data.skipped}</span>
                  </span>
                )}
                {opSummary.data.failed > 0 && (
                  <span className="text-warn">
                    failed{" "}
                    <span className="font-mono">{opSummary.data.failed}</span>
                  </span>
                )}
              </>
            )}
            {opSummary.kind !== "reconcile" &&
              opSummary.kind !== "manifest" &&
              opSummary.kind !== "artworkNames" &&
              opSummary.kind !== "folders" &&
              opSummary.data.errors.length > 0 && (
                <span className="text-alert">
                  errors{" "}
                  <span className="font-mono">
                    {opSummary.data.errors.length}
                  </span>
                </span>
              )}
          </div>
          <button
            onClick={() => setOpSummary(null)}
            className="text-muted hover:text-fg text-[10px] px-1"
            title="Dismiss"
          >
            ✕
          </button>
        </div>
      )}

      {!activeOp &&
        (opSummary?.kind === "scan" || opSummary?.kind === "reconcileDisk") &&
        opSummary.data.orphans.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="text-warn cursor-pointer text-xs">
            {opSummary.data.orphans.length} orphan
            {opSummary.data.orphans.length === 1 ? "" : "s"} — path missing on
            disk
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {opSummary.data.orphans.map((o) => (
              <li
                key={o.id}
                className="px-2 py-1 rounded bg-bg/50 flex items-start gap-2"
              >
                <div className="min-w-0 flex-1">
                  <div className="text-fg">
                    {o.artist}{" "}
                    <span className="text-muted">·</span> {o.title}
                  </div>
                  <div className="text-muted font-mono break-all">
                    {o.filePath}
                  </div>
                </div>
                <div className="shrink-0 flex items-center gap-1">
                  <button
                    onClick={(e) => relocateOrphan(e, o)}
                    className="px-2 py-1 rounded bg-mauve/15 text-mauve
                               hover:bg-mauve hover:text-bg text-[10px]
                               font-medium transition-colors"
                    title="Pick the new directory for this release"
                  >
                    Locate…
                  </button>
                  <button
                    onClick={(e) => deleteOrphan(e, o)}
                    className="px-2 py-1 rounded text-muted hover:text-alert
                               text-[10px] font-medium transition-colors"
                    title="Remove this orphaned row from the database"
                  >
                    delete
                  </button>
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}

      {!activeOp && opSummary?.kind === "coverMigrate" && (
        <CoverMigrationDetails migration={opSummary.data} />
      )}

      {!activeOp && opSummary?.kind === "folders" && opSummary.data.items.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open>
          <summary className="cursor-pointer text-xs text-muted">
            {opSummary.data.done > 0
              ? `${opSummary.data.done} folder${opSummary.data.done === 1 ? "" : "s"} assigned — run “Reconcile published covers” to fetch their covers`
              : `${opSummary.data.items.length} release${opSummary.data.items.length === 1 ? "" : "s"} without a folder`}
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {opSummary.data.items.map((i) => (
              <li key={i.releaseId} className="px-2 py-1 rounded bg-bg/50">
                <div className="text-fg">
                  {i.artist} <span className="text-muted">·</span> {i.title}{" "}
                  <span className="text-muted">({i.medium || "?"})</span>
                </div>
                <div className="text-muted font-mono break-all">
                  {i.folder.startsWith(opSummary.data.root + "/")
                    ? i.folder.slice(opSummary.data.root.length + 1)
                    : i.folder}
                </div>
                <div
                  className={cn(
                    i.action === "ok" || i.action === "create" || i.action === "link"
                      ? "text-muted"
                      : "text-alert",
                    "break-words",
                  )}
                >
                  {i.action === "create"
                    ? "will be created"
                    : i.action === "link"
                      ? "exists, not linked — will be linked"
                      : i.action === "taken"
                        ? "name already belongs to another release — left alone"
                        : i.action === "ok"
                          ? "done"
                          : i.action}
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}

      {!activeOp && opSummary?.kind === "artworkNames" && (
        <ArtworkTidyDetails tidy={opSummary.data} />
      )}


      {!activeOp &&
        opSummary?.kind === "coverMirror" &&
        opSummary.data.errors.length > 0 && (
          <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
            <summary className="text-alert cursor-pointer text-xs">
              {opSummary.data.errors.length} cop
              {opSummary.data.errors.length === 1 ? "y" : "ies"} not made
            </summary>
            <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
              {opSummary.data.errors.map((e, i) => (
                <li
                  key={i}
                  className="px-2 py-1 rounded bg-bg/50 text-muted break-words"
                >
                  {e}
                </li>
              ))}
            </ul>
          </details>
        )}

      {!activeOp &&
        opSummary?.kind === "coverGap" &&
        opSummary.data.gaps.length > 0 && (
          <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
            <summary className="text-warn cursor-pointer text-xs">
              {opSummary.data.gaps.length} published release
              {opSummary.data.gaps.length === 1 ? "" : "s"} — cover art missing
              on disk
            </summary>
            <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
              {opSummary.data.gaps.map((g) => (
                <li
                  key={g.id}
                  className="px-2 py-1 rounded bg-bg/50 flex items-start gap-2"
                >
                  <div className="min-w-0 flex-1">
                    <div className="text-fg">
                      {g.artist} <span className="text-muted">·</span> {g.title}
                    </div>
                    <div className="text-muted font-mono break-all">
                      {g.dir}
                    </div>
                  </div>
                  {g.fixed && (
                    <span
                      className={cn(
                        "shrink-0 font-mono",
                        g.fixed === "ok" ? "text-ok" : "text-alert",
                      )}
                      title={
                        g.fixed === "ok" ? (g.written ?? "written") : g.fixed
                      }
                    >
                      {g.fixed === "ok" ? "✓" : "✗"}
                    </span>
                  )}
                </li>
              ))}
            </ul>
          </details>
        )}

      {!activeOp &&
        opSummary?.kind === "coverGap" &&
        opSummary.data.shared.length > 0 && (
          <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
            <summary className="text-warn cursor-pointer text-xs">
              {opSummary.data.shared.length} release
              {opSummary.data.shared.length === 1 ? "" : "s"} — folder already
              claimed by another release in this run
            </summary>
            <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
              {opSummary.data.shared.map((g) => (
                <li
                  key={g.id}
                  className="px-2 py-1 rounded bg-bg/50 flex items-start gap-2"
                >
                  <div className="min-w-0 flex-1">
                    <div className="text-fg">
                      {g.artist} <span className="text-muted">·</span> {g.title}
                    </div>
                    <div className="text-muted font-mono break-all">
                      {g.dir}
                    </div>
                  </div>
                  {g.fixed && (
                    <span className="shrink-0 text-muted" title={g.fixed}>
                      left alone
                    </span>
                  )}
                </li>
              ))}
            </ul>
          </details>
        )}

      {!activeOp &&
        opSummary?.kind === "reconcile" &&
        opSummary.data.orphans.length > 0 && (
          <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
            <summary className="text-warn cursor-pointer text-xs">
              {opSummary.data.orphans.length} orphan
              {opSummary.data.orphans.length === 1 ? "" : "s"} — published on
              relays, no local release
            </summary>
            <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
              {opSummary.data.orphans.map((o) => (
                <li
                  key={o.id}
                  className="px-2 py-1 rounded bg-bg/50 flex items-start gap-2"
                >
                  <div className="min-w-0 flex-1">
                    <div className="text-fg">
                      {o.artist || "—"}{" "}
                      <span className="text-muted">·</span> {o.title || "—"}
                    </div>
                    <div className="text-muted font-mono">
                      disco-vault:{o.id}
                    </div>
                  </div>
                  <div className="shrink-0">
                    <button
                      onClick={(e) => unpublishOrphan(e, o)}
                      className="px-2 py-1 rounded bg-mauve/15 text-mauve
                                 hover:bg-mauve hover:text-bg text-[10px]
                                 font-medium transition-colors"
                      title="Send a kind:5 deletion to remove this stale event from your relays"
                    >
                      Unpublish
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          </details>
        )}

      {/* At lg+ the app is a fixed one-screen shell: the list flex-fills its
          column (capped to the viewport) and scrolls internally through the
          rest of the DB — so it shows as many rows as the monitor allows.
          Below lg the layout stacks and scrolls as a page, so we fall back to
          the viewport-minus-chrome height. */}
      {layout !== "list" ? (
        <div className="relative mt-1 h-[calc(100vh-220px)] lg:h-auto lg:flex-1 lg:min-h-0">
          {/* A tile opens the release in the editor: back to the list layout
              with it selected. */}
          <CoverGrid
            items={items}
            layout={layout}
            sort={gridSort}
            onSelect={(r) => {
              onSelect(r);
              onLayoutChange("list");
            }}
          />
        </div>
      ) : (
      <div className="relative mt-1 h-[calc(100vh-220px)] lg:h-auto lg:flex-1
                      lg:min-h-0">
        {/* Jump to previous / next index character. Pinned over the rail
            gutter; up = previous letter, down = next. */}
        <button
          type="button"
          onClick={() => jumpBucket(-1)}
          title="Jump to previous letter"
          aria-label="Jump to previous index letter"
          className="absolute left-0 top-1 z-10 grid place-items-center w-5 h-5
                     rounded bg-surface/90 text-fg ring-1 ring-fg/15
                     hover:bg-surfaceHover shadow-sm"
        >
          <ChevronUp size={12} strokeWidth={2.5} />
        </button>
        <button
          type="button"
          onClick={() => jumpBucket(1)}
          title="Jump to next letter"
          aria-label="Jump to next index letter"
          className="absolute left-0 bottom-1 z-10 grid place-items-center
                     w-5 h-5 rounded bg-surface/90 text-fg ring-1 ring-fg/15
                     hover:bg-surfaceHover shadow-sm"
        >
          <ChevronDown size={12} strokeWidth={2.5} />
        </button>
      <ul
        ref={listRef}
        className="h-full overflow-auto rounded-md
                   bg-bg/50 [scrollbar-gutter:stable]"
      >
        {items.length === 0 && !loading && !error && (
          <li className="px-3 py-3 text-muted text-xs">
            {needsCoverOnly
              ? "All releases in this view have a web image link."
              : "Empty library — add your first release on the right."}
          </li>
        )}
        {items.map((r, idx) => {
          const thumb = coverImageSrc(r);
          const showInlineEditor = needsCoverOnly && r.id !== undefined;
          const draftValue = r.id !== undefined ? drafts.get(r.id) ?? "" : "";
          const saveDisabled =
            !draftValue.trim() || savingId !== null;
          // Index rail: show the bucket marker only on the first row of each
          // run (the artist sort makes these runs contiguous), blank on the
          // continuations — so the left edge reads # · 0–9 · A–Z top to bottom.
          const bucket = indexBucket(r.artist);
          const marker =
            idx === 0 || indexBucket(items[idx - 1].artist) !== bucket
              ? bucket
              : "";
          return (
            <li
              key={r.id}
              onClick={() => onSelect(r)}
              data-bucket-start={marker ? "" : undefined}
              data-release-id={r.id}
              className={cn(
                "cursor-pointer hover:bg-surface/40 text-xs",
                "flex items-stretch",
                selected?.id === r.id && "bg-surface/70",
              )}
            >
              <div
                className="shrink-0 w-6 relative"
                aria-hidden={marker === ""}
              >
                {/* ruler ticks only: a short stub per release, longer where
                    the index character changes (top edge = the row boundary).
                    The section letter is no longer drawn here — the first
                    artist of each bucket is highlighted in the row instead. */}
                <div
                  className={cn(
                    "absolute right-0 top-0 h-px bg-fg/70",
                    marker ? "w-[6px]" : "w-[3px]",
                  )}
                />
              </div>
              <div
                className={cn(
                  "flex-1 min-w-0 flex flex-col gap-1.5 pl-2 pr-3 py-2",
                  idx > 0 && "border-t border-surface/60",
                )}
              >
              <div className="flex items-center gap-2">
                <CoverThumb
                  src={thumb}
                  fallback={
                    r.coverArtPath ? convertFileSrc(r.coverArtPath) : null
                  }
                />
                <div className="min-w-0 flex-1">
                  <div
                    className={cn(
                      "truncate",
                      selected?.id === r.id ? "text-accent" : "text-fg",
                    )}
                  >
                    {/* First release of each index bucket: highlight the
                        artist as a tinted pill — this is the section marker
                        now (the gutter letter box is gone). */}
                    {marker ? (
                      <span
                        className="rounded px-1.5 py-0.5"
                        style={{
                          backgroundColor:
                            "color-mix(in srgb, rgb(var(--c-digital)) 40%," +
                            " rgb(var(--c-bg)) 60%)",
                        }}
                      >
                        {r.artist}
                      </span>
                    ) : (
                      r.artist
                    )}{" "}
                    <span className="text-muted">·</span> {r.title}
                  </div>
                  <div className="text-muted text-[10px] truncate">
                    {/* The physical label follows the format: the format is
                        the copy you have (often the files), the label says
                        you have it physically too. Same rule as the card's
                        medium row and the physical filter. */}
                    {ownedMedia(r).physical ? (
                      <>
                        {[r.year, r.format].filter(Boolean).join(" · ")}
                        <span
                          className="mx-1.5 px-1 py-px rounded-sm bg-fg/15
                                     text-fg/80 text-[9px]"
                          title="You have a physical copy"
                        >
                          physical
                        </span>
                        {[r.label, r.catalogNumber].filter(Boolean).join(" · ")}
                      </>
                    ) : (
                      [r.year, r.format, r.label, r.catalogNumber]
                        .filter(Boolean)
                        .join(" · ")
                    )}
                  </div>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  {/* Leaf meter — present (green) vs expected (faint) tracks.
                      Completeness is keyed on whether there's a local folder to
                      count (file_path), NOT the medium enum: a folder-linked
                      release (digital, or a physical you've also ripped) shows
                      present-vs-total ("1 of 12"); an object-only release (no
                      folder) can't be "missing" tracks, so present = total →
                      all solid (reads as the release's size). Capped at 4 rows
                      — taller counts collapse to a solid green tile + 8-ball. */}
                  {(r.trackCount != null || r.trackTotal != null) && (
                    <LeafDots
                      n={
                        (r.filePath ? r.trackCount : r.trackTotal) ?? 0
                      }
                      total={r.trackTotal}
                      maxCols={8}
                      maxRows={4}
                    />
                  )}
                  {/* Disc count — same leaf green as the track tile (mauve is
                      reserved suite-wide for the published-to-Nostr state); the
                      circle shape keeps it distinct from the square track tile.
                      Single-disc stays unmarked. */}
                  {r.discTotal != null && r.discTotal > 1 && (
                    <CountBadge
                      value={r.discTotal}
                      title={`${r.discTotal} discs`}
                      shapeClassName="rounded-full"
                      // Neutral-dot token like the track dots — grey in mono,
                      // green in the colour themes. (Squares stay as they were.)
                      colorClassName="bg-medium text-bg"
                    />
                  )}
                  {/* Audio-visual marker — present when the release folder
                      holds video files. Discoverability only; the count is in
                      the tooltip. */}
                  {r.videoCount != null && r.videoCount > 0 && (
                    <span
                      className="shrink-0 grid place-items-center text-mauve/60"
                      title={`${r.videoCount} video file${r.videoCount === 1 ? "" : "s"}`}
                      aria-label="has video"
                    >
                      <Film size={12} />
                    </span>
                  )}
                  {/* Lyrics marker — same muted-mauve glyph treatment as the
                      video marker; the count is in the tooltip. */}
                  {r.id != null && lyrics[r.id] > 0 && (
                    <span
                      className="shrink-0 grid place-items-center text-mauve/60"
                      title={`Lyrics for ${lyrics[r.id]} track${lyrics[r.id] === 1 ? "" : "s"}`}
                      aria-label="has lyrics"
                    >
                      <MicVocal size={12} />
                    </span>
                  )}
                  {/* State cluster: the 4-state publish dot + the source dot
                      share one neutral pill (non-interactive — state only).
                      Publish colour = the shared publish-state vocabulary
                      (never grey · published nostr-purple · stale amber ·
                      retracted red), matching the toolbar state filter.
                      Both dots are ROW_DOT across. Each carries its own
                      tooltip and the pill has none. */}
                  <div
                    className="shrink-0 inline-flex items-center justify-center
                               gap-1 px-1.5 h-5 rounded-full bg-surface/60"
                  >
                    {(() => {
                      const m = publishStateMeta(publishStateOf(r));
                      return (
                        <span
                          title={`Publish state: ${m.label} — ${m.desc}`}
                          aria-label={`publish state: ${m.label}`}
                          className="inline-flex"
                        >
                          <Dot size={ROW_DOT} className={cn("shrink-0", m.dot)} />
                        </span>
                      );
                    })()}
                    {/* Source — its colour, fading if it only gave part of the
                        digital copy (see SourceDot). What you have physically
                        is the label after the format. */}
                    {(() => {
                      if (r.medium !== "physical" && r.medium !== "digital") {
                        return null;
                      }
                      // Tint by acquisition source — the assigned
                      // `sourceLabel` colour wins, falling back to the
                      // platform inferred from the URL/receipt.
                      // One grey without a source colour, whether that is
                      // Record Store or no source at all: no stated source
                      // means the same thing. The tooltip tells them apart.
                      const color = releaseSourceColor(r);
                      const copy = digitalCopy(r);
                      const { have, source } = sourceSummary(r);
                      const tip = [
                        have,
                        source,
                        hasBandcampReceipt(r) ? "Bandcamp purchase receipt" : null,
                        r.filePath ? `Files: ${r.filePath}` : null,
                      ]
                        .filter(Boolean)
                        .join("\n");
                      return (
                        <span
                          role="img"
                          title={tip}
                          aria-label={`${have}, ${source}`}
                          className={cn(
                            "inline-flex",
                            !color && "text-muted",
                          )}
                          style={color ? { color } : undefined}
                        >
                          <Dot
                            size={ROW_DOT}
                            shape={copy === "partial" ? "partial" : "full"}
                            className="shrink-0"
                          />
                        </span>
                      );
                    })()}
                  </div>
                </div>
              </div>

              {showInlineEditor && (
                <div
                  className="flex gap-1.5 items-center pl-11"
                  onClick={(e) => e.stopPropagation()}
                >
                  <input
                    ref={(el) => {
                      if (r.id !== undefined) {
                        if (el) inputRefs.current.set(r.id, el);
                        else inputRefs.current.delete(r.id);
                      }
                    }}
                    type="text"
                    value={draftValue}
                    onChange={(e) =>
                      r.id !== undefined && setDraft(r.id, e.target.value)
                    }
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        if (r.id !== undefined) saveCover(r.id);
                      }
                    }}
                    placeholder="https://…/cover.jpg"
                    className="flex-1 px-2 py-1 rounded bg-surface text-fg
                               text-[10px] font-mono outline-none border
                               border-transparent focus:border-accent/50"
                    spellCheck={false}
                    autoComplete="off"
                  />
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      if (r.id !== undefined) saveCover(r.id);
                    }}
                    disabled={saveDisabled}
                    className="px-2 py-1 rounded bg-accent text-bg font-semibold
                               hover:opacity-90 disabled:opacity-50
                               disabled:cursor-not-allowed text-[10px]"
                  >
                    {savingId === r.id ? "…" : "save"}
                  </button>
                </div>
              )}
              </div>
            </li>
          );
        })}
      </ul>
      </div>
      )}
    </Section>
  );
}

// Tri-state icon toggle for binary-ish filters in the RELEASES header.
// Each click cycles the value: "" → filledValue → outlinedValue → "".
// Visual state via the icon's fill: default muted, "filled" = accent + solid,
// "outlined" = accent + stroke only. Same w-9 footprint as the existing
// needsCover and maintenance icon buttons so the whole row reads uniform.
interface FilterToggleProps {
  Icon: LucideIcon;
  // Icon for the outlined ("without") state, e.g. ImageOff; defaults to Icon.
  OutlinedIcon?: LucideIcon;
  // Skip the solid fill in the filled state (an image glyph filled solid
  // loses its picture).
  noFill?: boolean;
  value: string;
  onChange: (v: string) => void;
  filledValue: string;
  outlinedValue: string;
  tooltipDefault: string;
  tooltipFilled: string;
  tooltipOutlined: string;
  // Optional brand colour. When set, the filled state paints this as its
  // background and the outlined state as its text colour (via inline style),
  // instead of the default `accent`. Used for the Bandcamp source toggle so it
  // reads in the same blue as the source dot.
  color?: string;
}

function FilterToggle({
  Icon,
  OutlinedIcon,
  noFill,
  value,
  onChange,
  filledValue,
  outlinedValue,
  tooltipDefault,
  tooltipFilled,
  tooltipOutlined,
  color,
}: FilterToggleProps) {
  const state =
    value === filledValue
      ? "filled"
      : value === outlinedValue
        ? "outlined"
        : "default";
  const next =
    state === "default"
      ? filledValue
      : state === "filled"
        ? outlinedValue
        : "";
  const tooltip =
    state === "filled"
      ? tooltipFilled
      : state === "outlined"
        ? tooltipOutlined
        : tooltipDefault;
  return (
    <button
      type="button"
      onClick={() => onChange(next)}
      title={tooltip}
      aria-label={tooltip}
      aria-pressed={state !== "default"}
      className={cn(
        "p-2 rounded-md transition-colors",
        state === "default" &&
          "bg-surface text-muted hover:text-fg hover:bg-surfaceHover",
        state === "filled" && (color ? "text-bg" : "bg-accent text-bg"),
        state === "outlined" &&
          (color
            ? "bg-surface hover:bg-surfaceHover"
            : "bg-surface text-accent hover:bg-surfaceHover"),
      )}
      style={
        color && state === "filled"
          ? { backgroundColor: color }
          : color && state === "outlined"
            ? { color }
            : undefined
      }
    >
      {state === "outlined" && OutlinedIcon ? (
        <OutlinedIcon size={14} />
      ) : (
        <Icon size={14} fill={state === "filled" && !noFill ? "currentColor" : "none"} />
      )}
    </button>
  );
}

// Source filter: a small menu of every source you've used, each with its
// colour and release count, then "Not set" and "Any source". The button takes
// the chosen source's colour (filled), or a grey outline for "Not set", so the
// active filter reads at a glance. Matches the source you chose, not the link.
function SourceFilterMenu({
  value,
  onChange,
  reloadKey,
}: {
  value: "" | SourceFilter;
  onChange: (v: "" | SourceFilter) => void;
  reloadKey: number;
}) {
  const [open, setOpen] = useState(false);
  const [sources, setSources] = useState<SourceCount[]>([]);
  const { scopeId } = useScope();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);
  // Refresh the list when the menu opens or the library changes, so a source
  // just typed in elsewhere shows up.
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    // Counted inside the open collection, like the list it filters.
    listDistinctSources(scopeId)
      .then((s) => {
        if (!cancelled) setSources(s);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [open, reloadKey, scopeId]);

  const chosen = value.startsWith("source:") ? value.slice("source:".length) : null;
  const chosenColor = chosen ? (sourceColor(chosen) ?? "rgb(var(--c-muted))") : null;
  const tooltip =
    value === "unset"
      ? "Source: not set"
      : chosen
        ? `Source: ${chosen}`
        : "Filter by source";
  const pick = (v: "" | SourceFilter) => {
    onChange(v);
    setOpen(false);
  };
  const item = (active: boolean) =>
    cn(
      "w-full flex items-center gap-2 px-3 py-1.5 text-left",
      "hover:bg-surface/60 transition-colors",
      active ? "bg-surface/50 text-fg" : "text-fg/80",
    );

  return (
    <div className="relative" ref={ref}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title={tooltip}
        aria-label={tooltip}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-pressed={value !== ""}
        className={cn(
          "p-2 rounded-md transition-colors",
          value === "" && "bg-surface text-muted hover:text-fg hover:bg-surfaceHover",
          value === "unset" && "bg-surface text-muted/60 hover:bg-surfaceHover",
          chosen && "text-bg",
        )}
        style={chosenColor ? { backgroundColor: chosenColor } : undefined}
      >
        <ShoppingBag size={14} fill={chosen ? "currentColor" : "none"} />
      </button>
      {open && (
        <div
          role="menu"
          className="absolute left-0 top-full mt-1 z-20 w-60 rounded-md
                     bg-panel border border-surface/60 shadow-lg
                     text-xs py-1 max-h-96 overflow-y-auto"
        >
          <button
            role="menuitemradio"
            aria-checked={value === ""}
            onClick={() => pick("")}
            className={item(value === "")}
          >
            <Circle size={8} className="text-muted/40" />
            Any source
          </button>
          {sources.map((s) => {
            const v = `source:${s.name}` as SourceFilter;
            return (
              <button
                key={s.name}
                role="menuitemradio"
                aria-checked={value === v}
                onClick={() => pick(v)}
                className={item(value === v)}
              >
                <Dot
                  size={10}
                  shape={sourceIsPartial(s.name) ? "partial" : "full"}
                  className="shrink-0"
                  style={{ color: sourceColor(s.name) ?? "rgb(var(--c-muted))" }}
                />
                <span className="flex-1 min-w-0 truncate">{s.name}</span>
                <span className="font-mono tabular-nums text-muted">
                  {s.count.toLocaleString()}
                </span>
              </button>
            );
          })}
          <button
            role="menuitemradio"
            aria-checked={value === "unset"}
            onClick={() => pick("unset")}
            className={cn(item(value === "unset"), "border-t border-surface/60 mt-1 pt-2")}
          >
            <Dot size={10} className="shrink-0 text-muted" />
            Not set
          </button>
        </div>
      )}
    </div>
  );
}

// Four-state publish-state filter. A toggle can't hold four values + "any", so
// this is a small dropdown; the button carries a coloured state dot when a
// state is selected, matching the per-row indicators.
function PublishStateFilter({
  value,
  onChange,
}: {
  value: "" | PublishStateFilter;
  onChange: (v: "" | PublishStateFilter) => void;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  // The dot on the button: a state's colour, or a lock for `locked`.
  const meta = value !== "" && value !== "locked" ? publishStateMeta(value) : null;
  const shown = value !== "" ? publishFilterMeta(value) : null;

  return (
    <div className="relative" ref={ref}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title={
          shown
            ? `Publish state: ${shown.label} — ${shown.desc}`
            : "Filter by Nostr publish state"
        }
        aria-haspopup="menu"
        aria-expanded={open}
        aria-pressed={value !== ""}
        className={cn(
          "relative p-2 rounded-md transition-colors",
          value !== ""
            ? "bg-accent text-bg"
            : "bg-surface text-muted hover:text-fg hover:bg-surfaceHover",
        )}
      >
        <Radio size={14} />
        {meta && (
          <Circle
            size={7}
            className={cn("absolute -top-0.5 -right-0.5", meta.dot)}
            fill="currentColor"
          />
        )}
        {value === "locked" && (
          <Lock size={8} className="absolute -top-0.5 -right-0.5 text-muted" />
        )}
      </button>
      {open && (
        <div
          role="menu"
          className="absolute right-0 top-full mt-1 z-20 w-52 rounded-md
                     bg-panel border border-surface/60 shadow-lg overflow-hidden
                     text-xs py-1"
        >
          <button
            role="menuitemradio"
            aria-checked={value === ""}
            onClick={() => {
              onChange("");
              setOpen(false);
            }}
            className={cn(
              "w-full flex items-center gap-2 px-3 py-1.5 text-left",
              "hover:bg-surface/60 transition-colors",
              value === "" ? "text-accent" : "text-fg/80",
            )}
          >
            <Circle size={8} className="text-muted/40" />
            Any state
          </button>
          {PUBLISH_STATES.map((s) => (
            <button
              key={s.value}
              role="menuitemradio"
              aria-checked={value === s.value}
              title={s.desc}
              onClick={() => {
                onChange(s.value);
                setOpen(false);
              }}
              className={cn(
                "w-full flex items-center gap-2 px-3 py-1.5 text-left",
                "hover:bg-surface/60 transition-colors",
                value === s.value ? "bg-surface/50 text-fg" : "text-fg/80",
              )}
            >
              <Circle size={8} className={s.dot} fill="currentColor" />
              {s.label}
            </button>
          ))}
          <div className="my-1 border-t border-surface/60" />
          <button
            role="menuitemradio"
            aria-checked={value === "locked"}
            title={LOCKED_FILTER.desc}
            onClick={() => {
              onChange("locked");
              setOpen(false);
            }}
            className={cn(
              "w-full flex items-center gap-2 px-3 py-1.5 text-left",
              "hover:bg-surface/60 transition-colors",
              value === "locked" ? "bg-surface/50 text-fg" : "text-fg/80",
            )}
          >
            <Lock size={8} className="text-muted" />
            {LOCKED_FILTER.label}
          </button>
        </div>
      )}
    </div>
  );
}

// Release-row thumbnail. Tries the cover as `coverImageSrc` chose it — the
// published URL whenever there is one — then the local file, then a dashed
// placeholder.
//
// The local fallback is not belt and braces. A list of a thousand rows puts
// a thousand requests to the Blossom server in flight at once, and a dropped
// one used to latch the placeholder for the rest of the session: the row read
// as "no cover" although the file was on disk and the URL served perfectly
// when asked again. Fetching is the thing that fails here, not the data.
function CoverThumb({
  src,
  fallback,
}: {
  src: string | null;
  fallback?: string | null;
}) {
  // 0: the chosen src · 1: the local file · 2: give up.
  const [stage, setStage] = useState<0 | 1 | 2>(0);
  useEffect(() => {
    setStage(0);
  }, [src, fallback]);

  const current =
    stage === 0 ? src : stage === 1 ? fallback ?? null : null;
  const showImage = current != null;

  return (
    <div
      className={cn(
        "shrink-0 w-9 h-9 rounded overflow-hidden flex items-center",
        "justify-center",
        showImage
          ? "bg-surface"
          : "border border-dashed border-mauve/40 bg-mauve/5",
      )}
    >
      {showImage ? (
        <img
          // Keyed by the attempt so a retry really remounts the element:
          // re-pointing `src` on the same <img> after an error does not
          // reliably fetch again.
          key={stage}
          src={current}
          alt=""
          className="w-full h-full object-cover"
          loading="lazy"
          onError={() =>
            setStage((st) =>
              st === 0 && fallback && fallback !== src ? 1 : 2,
            )
          }
        />
      ) : (
        <Disc3 size={14} className="text-mauve/50" />
      )}
    </div>
  );
}

interface MaintMenuItemProps {
  icon: React.ReactNode;
  label: string;
  detail: string;
  count?: number;
  active: boolean;
  disabled: boolean;
  onClick: () => void;
}

// The outbound relay audit, one row per relay. The point of the layout is that
// a relay in disagreement with the library is visible at a glance: `ok` is the
// only count that should be non-zero, so ghosts/orphans/missing are tinted and
// everything else stays quiet.
function RelayAuditPanel({
  audit,
  onPurge,
  onRepublish,
  onDismiss,
}: {
  audit: RelayAudit;
  onPurge: () => void;
  onRepublish: () => void;
  onDismiss: () => void;
}) {
  const clean =
    audit.purgeable.length === 0 &&
    audit.missing.length === 0 &&
    audit.rows.every((r) => !r.error);

  return (
    <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs">
      <div className="flex items-start justify-between gap-2">
        <span className="text-muted">
          library{" "}
          <span className="font-mono text-fg">
            {audit.dbPublished.toLocaleString()}
          </span>{" "}
          published of{" "}
          <span className="font-mono text-fg">
            {audit.dbTotal.toLocaleString()}
          </span>
        </span>
        <button
          onClick={onDismiss}
          className="text-muted hover:text-fg text-[10px] px-1"
          title="Dismiss"
        >
          ✕
        </button>
      </div>

      <div className="mt-1.5 space-y-1">
        {audit.rows.map((r) => (
          <div key={r.relay} className="flex flex-wrap items-baseline gap-x-3">
            <span className="font-mono text-fg/80 truncate">{r.relay}</span>
            {r.error ? (
              <span className="text-alert">unreachable — {r.error}</span>
            ) : (
              <>
                <span className="text-muted">
                  serving <span className="font-mono">{r.live}</span>
                </span>
                <span className="text-nostr">
                  ok <span className="font-mono">{r.ok}</span>
                </span>
                {r.ghosts.length > 0 && (
                  <span
                    className="text-alert"
                    title="Still served, but your library says they should not be public — this relay ignored the deletion"
                  >
                    ghosts <span className="font-mono">{r.ghosts.length}</span>
                  </span>
                )}
                {r.orphans.length > 0 && (
                  <span
                    className="text-alert"
                    title="Still served, but no local release has this id any more"
                  >
                    orphans{" "}
                    <span className="font-mono">{r.orphans.length}</span>
                  </span>
                )}
                {r.missing.length > 0 && (
                  <span
                    className="text-muted"
                    title="Your library says published, but this relay isn't serving it. Harmless on its own — readers union their relay set, so another relay can cover it."
                  >
                    absent{" "}
                    <span className="font-mono">{r.missing.length}</span>
                  </span>
                )}
                {r.stale > 0 && (
                  <span
                    className="text-warn"
                    title="This relay's copy predates your last publish"
                  >
                    stale <span className="font-mono">{r.stale}</span>
                  </span>
                )}
                {r.deletions > 0 && (
                  <span
                    className="text-muted/70"
                    title="kind:5 deletions this relay holds. A relay can store them and still ignore them — nostr-rs-relay only honours deletion by event id."
                  >
                    kind:5 <span className="font-mono">{r.deletions}</span>
                  </span>
                )}
              </>
            )}
          </div>
        ))}
      </div>

      {clean ? (
        <p className="mt-2 text-nostr">
          Relays agree with the library — nothing to fix.
        </p>
      ) : (
        <div className="mt-2 flex flex-wrap gap-2">
          {audit.purgeable.length > 0 && (
            <button
              onClick={onPurge}
              className="px-2 py-1 rounded-md border border-alert/60 text-alert
                         hover:bg-alert/10"
              title="Sign a kind:5 naming each stray event id and send it to every relay"
            >
              Purge {audit.purgeable.length.toLocaleString()} stray
            </button>
          )}
          {audit.missing.length > 0 && (
            <button
              onClick={onRepublish}
              className="px-2 py-1 rounded-md border border-accent/60 text-accent
                         hover:bg-accent/10"
              title="Releases no relay is serving (invisible to readers), or served only in an out-of-date form. A relay merely lacking its own copy is listed as 'absent' and is not counted here — readers union their relays."
            >
              Re-publish {audit.missing.length.toLocaleString()} unserved
            </button>
          )}
        </div>
      )}
    </div>
  );
}

// What a Blossom cover migration has to say beyond its counts. Before a run:
// a sample of what would move (the full list can be two thousand rows, and the
// count already says how many). After a run: every cover that did not move,
// with the reason, then the warnings — those are what needs a decision.
const COVER_MIGRATION_PREVIEW = 100;

// The renames the artwork-name tidy proposes (or the ones that failed, after a
// run), and the folders it left alone with the reason.
function ArtworkTidyDetails({ tidy }: { tidy: ArtworkTidy }) {
  const ran = tidy.renamed > 0 || tidy.renames.some((r) => r.status !== null);
  const rows = ran ? tidy.renames.filter((r) => r.status !== "ok") : tidy.renames;
  const base = (p: string) => p.split("/").pop() ?? p;
  return (
    <>
      {ran && tidy.log && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs text-muted break-all">
          {tidy.renamed.toLocaleString()} renamed · logged in{" "}
          <span className="font-mono">{tidy.log}</span>
        </div>
      )}
      {rows.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open={!ran}>
          <summary className={cn("cursor-pointer text-xs", ran ? "text-alert" : "text-warn")}>
            {ran
              ? `${rows.length} not renamed`
              : `${rows.length} folder${rows.length === 1 ? "" : "s"} whose only image is not cover.*`}
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {rows.map((r) => (
              <li key={r.releaseId} className="px-2 py-1 rounded bg-bg/50">
                <div className="text-fg">
                  {r.artist} <span className="text-muted">·</span> {r.title}
                </div>
                <div className="text-muted font-mono break-all">
                  {base(r.from)} → {base(r.to)}
                </div>
                {ran && <div className="text-alert break-words">{r.status}</div>}
              </li>
            ))}
          </ul>
        </details>
      )}
      {tidy.skipped.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="text-muted cursor-pointer text-xs">
            {tidy.skipped.length} left alone
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {tidy.skipped.map((k, i) => (
              <li key={i} className="px-2 py-1 rounded bg-bg/50">
                <div className="text-fg">
                  {k.artist} <span className="text-muted">·</span> {k.title}
                </div>
                <div className="text-muted font-mono break-all">
                  {k.file} — {k.reason}
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

// The releases whose cover file differs from the published image, side by
// side, with a tick per row. Ticked to start: the ones shrunk since publishing
// (changed on disk, and the published image is a larger copy of the same
// shape), where uploading changes the download size and nothing a reader
// sees. A larger published copy beside an UNCHANGED file is the opposite —
// the disk copy is the poorer one — and is flagged, never pre-ticked.
// Size and shape filters for the "differ" list. Every row with both sizes
// known is in exactly one size class: identical dims, long side within 5%
// ("close"), or more than 5% larger on one side.
const SIZE_BAND = 0.05;
type SizeFilter = "all" | "diskLarger" | "blossomLarger" | "close" | "sameSize";
type ShapeFilter = "all" | "diskSquare" | "diskOff" | "blossomSquare" | "blossomOff";
const longSide = (d: [number, number] | null) => (d ? Math.max(d[0], d[1]) : null);
const isSquare = (d: [number, number] | null, tolPct: number) =>
  d ? Math.abs(d[0] - d[1]) / Math.max(d[0], d[1]) <= tolPct / 100 : null;
function sizeClass(r: LocalCoverItem): Exclude<SizeFilter, "all"> | null {
  const l = longSide(r.localDims);
  const p = longSide(r.publishedDims);
  if (l == null || p == null) return null;
  if (r.localDims![0] === r.publishedDims![0] && r.localDims![1] === r.publishedDims![1])
    return "sameSize";
  if (l > p * (1 + SIZE_BAND)) return "diskLarger";
  if (p > l * (1 + SIZE_BAND)) return "blossomLarger";
  return "close";
}

// One row of the cover check, as Review's inspector shows it.
export interface CoverInspect {
  key: string;
  group: "differing" | "elsewhere" | "noLocal" | "noCover" | "quality";
  id: number;
  artist: string;
  title: string;
  localPath: string | null;
  publishedUrl: string | null;
  localDims: [number, number] | null;
  publishedDims: [number, number] | null;
  localBytes: number | null;
  // Why it is listed, in the row's own words.
  note: string;
  canUpload: boolean;
  canSave: boolean;
}

export function LocalCoverDetails({
  check,
  uploads,
  saves,
  onUpload,
  onSaveFromBlossom,
  onInspect,
  inspected = null,
}: {
  check: LocalCoverCheck;
  uploads: LocalCoverUploads | null;
  saves: SavePublishedCovers | null;
  onUpload: (ids: number[]) => void;
  onSaveFromBlossom: (ids: number[]) => void;
  // Review: clicking a row (not its tick box) shows it in the inspector.
  onInspect?: (item: CoverInspect) => void;
  inspected?: string | null;
}) {
  const rowCls = (key: string) =>
    cn(
      "flex items-center gap-2 px-2 py-1 rounded bg-bg/50",
      onInspect && "cursor-pointer hover:bg-bg/80",
      inspected === key && "ring-1 ring-accent/70",
    );
  // Rows an upload or a save has settled leave the lists.
  const done = useMemo(() => {
    const m = new Map<number, string>();
    uploads?.results.forEach((r) => m.set(r.id, r.status));
    saves?.results.forEach((r) => {
      if (m.get(r.id) !== "ok") m.set(r.id, r.status);
    });
    return m;
  }, [uploads, saves]);
  const [sizeF, setSizeF] = useState<SizeFilter>("all");
  const [shapeF, setShapeF] = useState<ShapeFilter>("all");
  const rows = check.differing.filter((d) => done.get(d.id) !== "ok");
  const [picked, setPicked] = useState<Set<number>>(
    () => new Set(check.differing.filter((d) => d.shrunk).map((d) => d.id)),
  );
  const tol = check.squareTolerancePct;
  const passSize = (r: LocalCoverItem, f: SizeFilter) => f === "all" || sizeClass(r) === f;
  const passShape = (r: LocalCoverItem, f: ShapeFilter) =>
    f === "all" ||
    (f === "diskSquare" && isSquare(r.localDims, tol) === true) ||
    (f === "diskOff" && isSquare(r.localDims, tol) === false) ||
    (f === "blossomSquare" && isSquare(r.publishedDims, tol) === true) ||
    (f === "blossomOff" && isSquare(r.publishedDims, tol) === false);
  const shown = rows.filter((r) => passSize(r, sizeF) && passShape(r, shapeF));
  // Actions take the ticked rows that are SHOWN, so a filter never hides
  // what a button is about to change.
  const chosen = shown.filter((r) => picked.has(r.id)).map((r) => r.id);
  const savedFailed = saves?.results.filter((r) => r.status !== "ok") ?? [];
  const larger = rows.filter((r) => r.shrunk).length;
  const failed = uploads?.results.filter((r) => r.status !== "ok") ?? [];
  const dims = (d: [number, number] | null) => (d ? `${d[0]}×${d[1]}` : "?");
  const elsewhere = check.elsewhere.filter((d) => done.get(d.id) !== "ok");
  const uploadableNoCover = check.noCover
    .filter((r) => r.localPath && done.get(r.id) !== "ok")
    .map((r) => r.id);
  const chosenElsewhere = elsewhere.filter((r) => picked.has(r.id)).map((r) => r.id);
  // Flags for a published image the library has no say over: over the size
  // the library is kept to, or more than 2% off square.
  const flags = (d: [number, number] | null) => {
    if (!d) return "";
    const long = Math.max(d[0], d[1]);
    const out: string[] = [];
    if (long > check.libraryPx) out.push(`over ${check.libraryPx} px`);
    if (Math.abs(d[0] - d[1]) / long > 0.02) out.push("not square");
    return out.length ? ` · ${out.join(" · ")}` : "";
  };
  const toggle = (id: number) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  // Rows an upload or save has settled are left out of the export.
  const listText = useMemo(() => {
    const open = (r: { id: number }) => done.get(r.id) !== "ok";
    return coverListText({
      ...check,
      differing: check.differing.filter(open),
      elsewhere: check.elsewhere.filter(open),
      noCover: check.noCover.filter(open),
    });
  }, [check, done]);
  const listCount = listText ? listText.split("\n").length - 1 : 0;
  const [qFilter, setQFilter] = useState<"all" | "low" | "over" | "shape">("all");
  const [exportMsg, setExportMsg] = useState<string | null>(null);
  async function exportList() {
    setExportMsg(null);
    try {
      const stamp = new Date().toISOString().slice(0, 10);
      const dest = await saveDialog({
        title: "Export cover list",
        defaultPath: `ndisc-covers-${stamp}.txt`,
        filters: [{ name: "Text", extensions: ["txt"] }],
      });
      if (typeof dest !== "string") return;
      await writeCoverList(dest, listText);
      setExportMsg(`${listCount.toLocaleString()} line${listCount === 1 ? "" : "s"} written to ${dest}`);
    } catch (e) {
      setExportMsg(`error: ${e}`);
    }
  }

  return (
    <>
      {listCount > 0 && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 flex flex-wrap items-center gap-2 text-[10px]">
          <span className="text-muted">
            {exportMsg ??
              `Export every listed release (${listCount.toLocaleString()}) as a folder list for ncover’s From a list…`}
          </span>
          <button
            onClick={exportList}
            className="ml-auto px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            title="One release folder per line, then artist — title, disk size, published size and kind, tab-separated"
          >
            Export list
          </button>
        </div>
      )}
      {uploads && uploads.uploaded > 0 && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs text-muted">
          {uploads.uploaded.toLocaleString()} release
          {uploads.uploaded === 1 ? " is" : "s are"} now stale — readers keep
          the old cover until you publish them from the Nostr panel.
        </div>
      )}
      {saves && saves.saved > 0 && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs text-muted break-words">
          {saves.saved.toLocaleString()} cover{saves.saved === 1 ? "" : "s"} on disk
          replaced by the published image. The files they replaced are in{" "}
          <span className="font-mono">{saves.attic}</span>.
        </div>
      )}
      {savedFailed.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open>
          <summary className="text-alert cursor-pointer text-xs">
            {savedFailed.length} cover{savedFailed.length === 1 ? "" : "s"} not saved
          </summary>
          <ul className="mt-2 max-h-40 overflow-auto space-y-1 text-[10px]">
            {savedFailed.map((f) => (
              <li key={f.id} className="px-2 py-1 rounded bg-bg/50 text-alert break-words">
                release {f.id}: {f.status}
              </li>
            ))}
          </ul>
        </details>
      )}
      {failed.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open>
          <summary className="text-alert cursor-pointer text-xs">
            {failed.length} cover{failed.length === 1 ? "" : "s"} not uploaded
          </summary>
          <ul className="mt-2 max-h-40 overflow-auto space-y-1 text-[10px]">
            {failed.map((f) => (
              <li key={f.id} className="px-2 py-1 rounded bg-bg/50 text-alert break-words">
                release {f.id}: {f.status}
              </li>
            ))}
          </ul>
        </details>
      )}
      {rows.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open>
          <summary className="cursor-pointer text-xs text-warn">
            {rows.length} cover{rows.length === 1 ? "" : "s"} on disk differ from
            the published image · {larger} shrunk since publishing
          </summary>
          <div className="mt-2 flex flex-wrap items-center gap-1 text-[10px]">
            <span className="text-muted mr-1">Size</span>
            {(
              [
                ["all", "All", rows.length],
                ["diskLarger", "Larger on disk", rows.filter((r) => sizeClass(r) === "diskLarger").length],
                ["blossomLarger", "Larger on Blossom", rows.filter((r) => sizeClass(r) === "blossomLarger").length],
                ["close", "Close", rows.filter((r) => sizeClass(r) === "close").length],
                ["sameSize", "Same size", rows.filter((r) => sizeClass(r) === "sameSize").length],
              ] as const
            ).map(([k, label, n]) => (
              <button
                key={k}
                onClick={() => setSizeF(k)}
                title={
                  k === "diskLarger" || k === "blossomLarger"
                    ? "long side more than 5% larger"
                    : k === "close"
                      ? "long sides within 5%, not identical"
                      : k === "sameSize"
                        ? "identical width and height"
                        : undefined
                }
                className={cn(
                  "px-2 py-0.5 rounded",
                  sizeF === k ? "bg-accent/15 text-accent" : "bg-surface text-muted hover:text-fg",
                )}
              >
                {label} <span className="font-mono">{n}</span>
              </button>
            ))}
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px]">
            <span className="text-muted mr-1">Shape</span>
            {(
              [
                ["all", "All", rows.length],
                ["diskSquare", "Square on disk", rows.filter((r) => isSquare(r.localDims, tol) === true).length],
                ["diskOff", "Not square on disk", rows.filter((r) => isSquare(r.localDims, tol) === false).length],
                ["blossomSquare", "Square on Blossom", rows.filter((r) => isSquare(r.publishedDims, tol) === true).length],
                ["blossomOff", "Not square on Blossom", rows.filter((r) => isSquare(r.publishedDims, tol) === false).length],
              ] as const
            ).map(([k, label, n]) => (
              <button
                key={k}
                onClick={() => setShapeF(k)}
                className={cn(
                  "px-2 py-0.5 rounded",
                  shapeF === k ? "bg-accent/15 text-accent" : "bg-surface text-muted hover:text-fg",
                )}
              >
                {label} <span className="font-mono">{n}</span>
              </button>
            ))}
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-2 text-[10px]">
            <button
              onClick={() =>
                setPicked(new Set(rows.filter((r) => r.shrunk).map((r) => r.id)))
              }
              className="px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            >
              Tick shrunk only
            </button>
            <button
              onClick={() =>
                setPicked((prev) => new Set([...prev, ...shown.map((r) => r.id)]))
              }
              className="px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            >
              Tick shown
            </button>
            <button
              onClick={() => setPicked(new Set())}
              className="px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            >
              Tick none
            </button>
            <span className="ml-auto flex items-center gap-2">
              <button
                onClick={() => onSaveFromBlossom(chosen)}
                disabled={chosen.length === 0}
                className="px-2 py-0.5 rounded bg-accent/15 text-accent
                           hover:bg-accent hover:text-bg font-medium
                           transition-colors disabled:opacity-40
                           disabled:pointer-events-none"
                title="Blossom is right: download the published image over the file on disk (the old file goes to the cover attic)"
              >
                Keep Blossom · save {chosen.length} to disk
              </button>
              <button
                onClick={() => onUpload(chosen)}
                disabled={chosen.length === 0}
                className="px-2 py-0.5 rounded bg-nostr/15 text-nostr
                           hover:bg-nostr hover:text-bg font-medium
                           transition-colors disabled:opacity-40
                           disabled:pointer-events-none"
                title="Disk is right: upload the ticked local covers and mark those releases stale"
              >
                Keep disk · upload {chosen.length}
              </button>
            </span>
          </div>
          {shown.length < rows.length && (
            <p className="mt-2 text-[10px] text-muted">
              Showing {shown.length} of {rows.length}. The buttons act on ticked rows that are shown.
            </p>
          )}
          <ul className="mt-2 max-h-[28rem] overflow-auto space-y-1 text-[10px]">
            {shown.map((r) => (
              <li key={r.id}>
                <div
                  className={rowCls(`differing:${r.id}`)}
                  onClick={() =>
                    onInspect?.({
                      key: `differing:${r.id}`,
                      group: "differing",
                      id: r.id,
                      artist: r.artist,
                      title: r.title,
                      localPath: r.localPath,
                      publishedUrl: r.publishedUrl,
                      localDims: r.localDims,
                      publishedDims: r.publishedDims,
                      localBytes: r.localBytes,
                      note: r.shrunk
                        ? "Shrunk since publishing: the file on disk is a smaller copy of the published image."
                        : r.publishedLarger
                          ? "The published copy is larger. The file on disk may be the poorer one."
                          : "A different picture on disk from the one readers see?",
                      canUpload: true,
                      canSave: true,
                    })
                  }
                >
                  <input
                    type="checkbox"
                    checked={picked.has(r.id)}
                    onChange={() => toggle(r.id)}
                    onClick={(e) => e.stopPropagation()}
                  />
                  <img
                    src={convertFileSrc(r.localPath)}
                    loading="lazy"
                    alt=""
                    className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                    title="On disk"
                  />
                  <img
                    src={r.publishedUrl}
                    loading="lazy"
                    alt=""
                    className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                    title="Published"
                  />
                  <span className="min-w-0">
                    <span className="block text-fg truncate">
                      {r.artist} <span className="text-muted">·</span> {r.title}
                    </span>
                    <span className="block text-muted font-mono">
                      disk {dims(r.localDims)} · published {dims(r.publishedDims)}
                      {r.shrunk
                        ? " · shrunk"
                        : r.publishedLarger
                          ? " · published copy is larger"
                          : " · different picture?"}
                      {done.has(r.id) ? " · failed" : ""}
                    </span>
                  </span>
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}
      {elsewhere.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40" open>
          <summary className="cursor-pointer text-xs text-warn">
            {elsewhere.length} cover{elsewhere.length === 1 ? "" : "s"} published from
            elsewhere{check.primary ? ` (not on ${check.primary})` : ""} · a file is on
            disk
          </summary>
          <p className="mt-1 text-[10px] text-muted">
            Uploading the local file puts the cover on Blossom at the library's size.
            Move covers to Blossom would copy the published image as it is.
          </p>
          <div className="mt-2 flex flex-wrap items-center gap-2 text-[10px]">
            <button
              onClick={() =>
                setPicked((prev) => new Set([...prev, ...elsewhere.map((r) => r.id)]))
              }
              className="px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            >
              Tick all
            </button>
            <button
              onClick={() =>
                setPicked((prev) => {
                  const next = new Set(prev);
                  elsewhere.forEach((r) => next.delete(r.id));
                  return next;
                })
              }
              className="px-2 py-0.5 rounded bg-surface text-muted hover:text-fg"
            >
              Tick none
            </button>
            <button
              onClick={() => onUpload(chosenElsewhere)}
              disabled={chosenElsewhere.length === 0}
              className="ml-auto px-2 py-0.5 rounded bg-nostr/15 text-nostr
                         hover:bg-nostr hover:text-bg font-medium
                         transition-colors disabled:opacity-40
                         disabled:pointer-events-none"
              title="Upload the ticked local covers and mark those releases stale"
            >
              Upload {chosenElsewhere.length} ticked
            </button>
          </div>
          <ul className="mt-2 max-h-[28rem] overflow-auto space-y-1 text-[10px]">
            {elsewhere.map((r) => (
              <li key={r.id}>
                <div
                  className={rowCls(`elsewhere:${r.id}`)}
                  onClick={() =>
                    onInspect?.({
                      key: `elsewhere:${r.id}`,
                      group: "elsewhere",
                      id: r.id,
                      artist: r.artist,
                      title: r.title,
                      localPath: r.localPath,
                      publishedUrl: r.publishedUrl,
                      localDims: r.localDims,
                      publishedDims: r.publishedDims,
                      localBytes: r.localBytes,
                      note: `Published from ${r.host}, not the primary Blossom server${
                        r.samePicture === true ? ", as the same file that is on disk" : ""
                      }. Uploading the file on disk moves it there.`,
                      canUpload: true,
                      canSave: false,
                    })
                  }
                >
                  <input
                    type="checkbox"
                    checked={picked.has(r.id)}
                    onChange={() => toggle(r.id)}
                    onClick={(e) => e.stopPropagation()}
                  />
                  <img
                    src={convertFileSrc(r.localPath)}
                    loading="lazy"
                    alt=""
                    className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                    title="On disk"
                  />
                  <img
                    src={r.publishedUrl}
                    loading="lazy"
                    alt=""
                    className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                    title="Published"
                  />
                  <span className="min-w-0">
                    <span className="block text-fg truncate">
                      {r.artist} <span className="text-muted">·</span> {r.title}
                    </span>
                    <span className="block text-muted font-mono">
                      {r.host} · disk {dims(r.localDims)} · published{" "}
                      {dims(r.publishedDims)}
                      {r.samePicture === true ? " · same file" : ""}
                      {done.has(r.id) ? " · failed" : ""}
                    </span>
                  </span>
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}
      {check.noLocal.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="cursor-pointer text-xs text-warn">
            {check.noLocal.length} published cover{check.noLocal.length === 1 ? "" : "s"}{" "}
            with no file on disk
          </summary>
          <p className="mt-1 text-[10px] text-muted">
            Nothing to upload. Reconcile published covers (Covers on disk) downloads
            each one into its release folder.
          </p>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {check.noLocal.map((r) => (
              <li
                key={r.id}
                className={rowCls(`noLocal:${r.id}`)}
                onClick={() =>
                  onInspect?.({
                    key: `noLocal:${r.id}`,
                    group: "noLocal",
                    id: r.id,
                    artist: r.artist,
                    title: r.title,
                    localPath: null,
                    publishedUrl: r.publishedUrl,
                    localDims: null,
                    publishedDims: r.publishedDims,
                    localBytes: null,
                    note: r.missingPath
                      ? `Published, but the cover file is not at ${r.missingPath}. Reconcile published covers downloads it.`
                      : "Published, with no cover file recorded. Reconcile published covers downloads it.",
                    canUpload: false,
                    canSave: false,
                  })
                }
              >
                <img
                  src={r.publishedUrl}
                  loading="lazy"
                  alt=""
                  className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                  title="Published"
                />
                <span className="min-w-0">
                  <span className="block text-fg truncate">
                    {r.artist} <span className="text-muted">·</span> {r.title}
                  </span>
                  <span className="block text-muted font-mono">
                    {r.host} · published {dims(r.publishedDims)}
                    {flags(r.publishedDims)}
                  </span>
                  <span className="block text-muted truncate" title={r.missingPath ?? undefined}>
                    {r.missingPath ? `not found: ${r.missingPath}` : "no cover file recorded"}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}
      {check.noCover.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="cursor-pointer text-xs text-alert">
            {check.noCover.length} published release{check.noCover.length === 1 ? "" : "s"}{" "}
            with no cover
          </summary>
          {uploadableNoCover.length > 0 && (
            <div className="mt-2 flex items-center gap-2 text-[10px]">
              <span className="text-muted">
                {uploadableNoCover.length} ha{uploadableNoCover.length === 1 ? "s" : "ve"} a
                file on disk that was never published.
              </span>
              <button
                onClick={() => onUpload(uploadableNoCover)}
                className="ml-auto px-2 py-0.5 rounded bg-nostr/15 text-nostr
                           hover:bg-nostr hover:text-bg font-medium transition-colors"
                title="Upload these local covers and mark those releases stale"
              >
                Upload {uploadableNoCover.length}
              </button>
            </div>
          )}
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {check.noCover.map((r) => (
              <li
                key={r.id}
                className={cn(rowCls(`noCover:${r.id}`), "block")}
                onClick={() =>
                  onInspect?.({
                    key: `noCover:${r.id}`,
                    group: "noCover",
                    id: r.id,
                    artist: r.artist,
                    title: r.title,
                    localPath: r.localPath,
                    publishedUrl: null,
                    localDims: null,
                    publishedDims: null,
                    localBytes: null,
                    note: r.localPath
                      ? "Published with no cover, though a file is on disk: uploading it is the fix."
                      : "Published with no cover, and no file on disk either.",
                    canUpload: !!r.localPath && done.get(r.id) !== "ok",
                    canSave: false,
                  })
                }
              >
                <span className="block text-fg truncate">
                  {r.artist} <span className="text-muted">·</span> {r.title}
                </span>
                <span className="block text-muted truncate" title={r.localPath ?? undefined}>
                  {r.localPath
                    ? `${done.get(r.id) === "ok" ? "uploaded" : "on disk"}: ${r.localPath}`
                    : "no file on disk either"}
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}
      {check.quality.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="cursor-pointer text-xs text-warn">
            {check.quality.length} local cover{check.quality.length === 1 ? "" : "s"} outside
            the library’s shape · {check.quality.filter((r) => r.lowRes).length} low-res ·{" "}
            {check.quality.filter((r) => r.overSize).length} over {check.libraryPx} px ·{" "}
            {check.quality.filter((r) => r.notSquare).length} not square
          </summary>
          <p className="mt-1 text-[10px] text-muted">
            Read from each file’s header; nothing is changed. Low-res is a long side
            under {check.lowPx} px (worth a better source); over {check.libraryPx} px
            isn’t optimised for publishing; not square is more than{" "}
            {check.squareTolerancePct}% off. JPEG and PNG are both fine. Resizing and
            cropping are ncover’s job: Export list includes these.
          </p>
          <div className="mt-2 flex flex-wrap items-center gap-1 text-[10px]">
            {(
              [
                ["all", "All", check.quality.length],
                ["low", "Low-res", check.quality.filter((r) => r.lowRes).length],
                ["over", `Over ${check.libraryPx}`, check.quality.filter((r) => r.overSize).length],
                ["shape", "Not square", check.quality.filter((r) => r.notSquare).length],
              ] as const
            ).map(([k, label, n]) => (
              <button
                key={k}
                onClick={() => setQFilter(k)}
                className={cn(
                  "px-2 py-0.5 rounded",
                  qFilter === k ? "bg-accent/15 text-accent" : "bg-surface text-muted hover:text-fg",
                )}
              >
                {label} <span className="font-mono">{n}</span>
              </button>
            ))}
          </div>
          <ul className="mt-2 max-h-[28rem] overflow-auto space-y-1 text-[10px]">
            {check.quality
              .filter((r) =>
                qFilter === "low"
                  ? r.lowRes
                  : qFilter === "over"
                    ? r.overSize
                    : qFilter === "shape"
                      ? r.notSquare
                      : true,
              )
              .map((r) => (
                <li
                  key={r.id}
                  className={rowCls(`quality:${r.id}`)}
                  onClick={() =>
                    onInspect?.({
                      key: `quality:${r.id}`,
                      group: "quality",
                      id: r.id,
                      artist: r.artist,
                      title: r.title,
                      localPath: r.localPath,
                      publishedUrl: null,
                      localDims: r.dims,
                      publishedDims: null,
                      localBytes: r.localBytes,
                      note: `Outside the library's shape: ${qualityKinds(r, check).join(" · ")}. Resizing and cropping are ncover's job; Export list includes it.`,
                      canUpload: false,
                      canSave: false,
                    })
                  }
                >
                  <img
                    src={convertFileSrc(r.localPath)}
                    loading="lazy"
                    alt=""
                    className="w-12 h-12 object-contain bg-surface rounded shrink-0"
                    title={r.localPath}
                  />
                  <span className="min-w-0">
                    <span className="block text-fg truncate">
                      {r.artist} <span className="text-muted">·</span> {r.title}
                    </span>
                    <span className="block text-muted font-mono">
                      {dims(r.dims)} · {r.format} · {(r.localBytes / 1024).toFixed(0)} KB ·{" "}
                      {qualityKinds(r, check).join(" · ")}
                    </span>
                  </span>
                </li>
              ))}
          </ul>
        </details>
      )}
      {check.warnings.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="text-warn cursor-pointer text-xs">
            {check.warnings.length} warning{check.warnings.length === 1 ? "" : "s"}
          </summary>
          <ul className="mt-2 max-h-40 overflow-auto space-y-1 text-[10px]">
            {check.warnings.map((w, i) => (
              <li key={i} className="px-2 py-1 rounded bg-bg/50 text-muted break-words">
                {w}
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

function CoverMigrationDetails({ migration }: { migration: CoverMigration }) {
  const ran = migration.pending.some((p) => p.status !== null);
  const failed = migration.pending.filter(
    (p) => p.status !== null && p.status !== "ok",
  );
  const rows = ran ? failed : migration.pending.slice(0, COVER_MIGRATION_PREVIEW);
  const hidden = ran ? 0 : migration.pending.length - rows.length;

  return (
    <>
      {ran && migration.migrated > 0 && (
        <div className="mt-2 px-3 py-2 rounded-md bg-surface/40 text-xs text-muted">
          {migration.migrated.toLocaleString()} release
          {migration.migrated === 1 ? " is" : "s are"} now stale — readers keep
          the old cover until you publish them from the Nostr panel.
        </div>
      )}
      {rows.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary
            className={cn(
              "cursor-pointer text-xs",
              ran ? "text-alert" : "text-warn",
            )}
          >
            {ran
              ? `${failed.length} cover${failed.length === 1 ? "" : "s"} not moved`
              : `${migration.pending.length} cover${migration.pending.length === 1 ? "" : "s"} not on ${migration.server}`}
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {rows.map((p) => (
              <li key={p.id} className="px-2 py-1 rounded bg-bg/50">
                <div className="text-fg">
                  {p.artist} <span className="text-muted">·</span> {p.title}
                </div>
                <div className="text-muted font-mono break-all">{p.oldUrl}</div>
                {ran && <div className="text-alert break-words">{p.status}</div>}
              </li>
            ))}
            {hidden > 0 && (
              <li className="px-2 py-1 text-muted">
                … and {hidden.toLocaleString()} more
              </li>
            )}
          </ul>
        </details>
      )}
      {migration.warnings.length > 0 && (
        <details className="mt-2 px-3 py-2 rounded-md bg-surface/40">
          <summary className="text-warn cursor-pointer text-xs">
            {migration.warnings.length} warning
            {migration.warnings.length === 1 ? "" : "s"} — covers moved, worth a
            look
          </summary>
          <ul className="mt-2 max-h-64 overflow-auto space-y-1 text-[10px]">
            {migration.warnings.map((w, i) => (
              <li
                key={i}
                className="px-2 py-1 rounded bg-bg/50 text-muted break-words"
              >
                {w}
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

function MaintMenuItem({
  icon,
  label,
  detail,
  count,
  active,
  disabled,
  onClick,
}: MaintMenuItemProps) {
  return (
    <button
      role="menuitem"
      onClick={onClick}
      disabled={disabled}
      // The explanation is a hover, not a second line: the menu outgrew the
      // window once every item carried one.
      title={detail}
      className={cn(
        "group w-full flex items-center gap-2.5 px-3 py-2.5 text-left",
        "border-b border-muted/20 last:border-b-0",
        "hover:bg-surface/60 disabled:opacity-50 disabled:cursor-not-allowed",
      )}
    >
      <span
        className={cn(
          "shrink-0",
          active
            ? "text-accent animate-pulse"
            : "text-muted group-hover:text-fg group-disabled:text-muted",
        )}
      >
        {icon}
      </span>
      <span className="min-w-0 truncate text-fg">{label}</span>
      {count !== undefined && (
        <span className="ml-auto pl-2 font-mono text-[10px] text-muted">
          {count}
        </span>
      )}
    </button>
  );
}
