import { useEffect, useState, useRef } from "react";
import {
  Check,
  Combine,
  CornerLeftUp,
  Copy,
  ExternalLink,
  FileImage,
  FolderOpen,
  FolderPlus,
  ImagePlus,
  ImageDown,
  ImageUp,
  StickyNote,
  Image as ImageIcon,
  Plus,
  ArrowLeftToLine,
  ArrowUpToLine,
  Loader2,
  Pencil,
  RefreshCcw,
  Sparkles,
  ThumbsDown,
  ThumbsUp,
  Trash2,
  Undo2,
  Unlink,
  Upload,
  X,
  Lock,
} from "lucide-react";
import { useReactions } from "../hooks/useReactions";
import { REACTION_DOWN, REACTION_UP, displayCount } from "../lib/rating";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { cn } from "../lib/cn";
import { MergeConfirm, hasLiveEvent } from "./MergeConfirm";
import { DeleteDialog, fmtBytes } from "./DeleteDialog";
import { WriteTagsDialog } from "./WriteTagsDialog";
import { Section } from "./Section";
import { CoverArt } from "./CoverArt";
import { TickBox } from "./TickBox";
import { GenrePicker } from "./GenrePicker";
import { ReleaseCollectionChips } from "./CollectionScope";
import { FeedbackArea, type FeedbackTone } from "./FeedbackArea";
import { CountBadge, LeafDots } from "./LeafIcon";
import { SUBTLE_BUTTON_CLS } from "../lib/buttonStyles";
import { parentOf } from "../lib/labelFamily";
import type { LabelEntry } from "./LabelPanel";
import { coverImageSrc } from "../lib/cover";
import { houseGenreOrder } from "../lib/genre";
import {
  clearReleasePath,
  enrichDiscogsRelease,
  getRelease,
  listReleases,
  restoreRelease,
  forgetMergedPath,
  publishRelease,
  refreshRelease,
  setCoverArtUrl,
  setReleaseNotes,
  setReleaseCatalogNumber,
  removeReleaseLink,
  setFirstReleaseLink,
  setReleaseLink,
  type ReleaseLinkState,
  setReleaseDiscTotal,
  setReleaseCategory,
  setReleaseCountry,
  setReleaseGenres,
  genreSlots,
  GENRE_SLOT_FIELDS,
  setReleaseLabel,
  setReleaseSources,
  MAX_SOURCES,
  setReleasePaired,
  setReleaseType,
  syncCoverToDisk,
  uploadCoverToBlossom,
  setCoverArtPath,
  unpublishRelease,
  updateReleasePath,
  inspectReleasePath,
  listDistinctSources,
  type MergeSummary,
  type RelayError,
  type Release,
  type ResolveSummary,
  type WriteTagsSummary,
} from "../lib/tauri";
import {
  sourceColor,
  sourceIsDigital,
  sourceIsNeutral,
  sourceIsPartial,
  releaseSources,
  ownedMedia,
  setSourceMeta,
  sourceRepeatsId,
} from "../lib/source";
import { useSourceMetaVersion } from "../hooks/useSourceMeta";
import { LinkBox } from "./LinkBox";
import { Dot } from "./SourceDot";

const TYPE_OPTIONS = [
  "music",
  "sample",
  "stem",
  "field-recording",
  "message",
  "other",
];

const CATEGORY_OPTIONS = [
  "album",
  "ep",
  "single",
  "compilation",
  "mix",
  "live",
  "soundtrack",
  "bootleg",
  "miscellaneous",
];

// Placeholder suffixes for the empty genre slots ("+ 2nd", …).

// Compact display form for a NIP-19 naddr: first 26 + last 16 around an ellipsis.
// The full string is still available for selection (DOM has the abbreviated
// text only — Copy/njump.me buttons reference the underlying `lastPublish.naddr`).
function shortenNaddr(s: string): string {
  if (s.length <= 44) return s;
  return `${s.slice(0, 26)}…${s.slice(-16)}`;
}

// All six action buttons in the release detail share the icon-only shape so
// the row can absorb a `flex-1` naddr code element between them on a single
// line.
const ACTION_ICON_BUTTON_CLS =
  "p-2 rounded-md bg-mauve/15 text-mauve " +
  "hover:bg-mauve hover:text-bg transition-colors " +
  "disabled:opacity-40 disabled:cursor-not-allowed " +
  "disabled:hover:bg-mauve/15 disabled:hover:text-mauve";

interface Props {
  release: Release;
  // For a mix that is all here: how many files it is in (one, or one per side).
  mixFiles?: number;
  relays: string[];
  // Ordered Blossom servers (first = primary). Empty hides the cover upload.
  blossomServers: string[];
  onDeleted: () => void;
  onChanged: (updated: Release) => void;
  showUndoToast?: (message: string, undo: () => void | Promise<void>) => void;
  // Extra classes for the card (Home makes it fill the column).
  className?: string;
  // Back to the Add release card (clears the selection).
  onNew?: () => void;
  // The publishing strip's filter ("no genre", …) and its latest error. Both
  // show in this card's feedback area, so all output reads in one place.
  filterNote?: string | null;
  filterTone?: FeedbackTone;
  stripError?: string | null;
  // The label library, for the release's label family (its parent label).
  labels?: LabelEntry[];
  // Open a label in the Labels view.
  onOpenLabel?: (name: string) => void;
}

// Status block at the bottom of the detail panel shows exactly one of:
//   - the publish/unpublish result (with naddr widget on publish)
//   - a one-line info/warn/error from cover edits, refresh, or sync.
// Setting latestOp from any handler replaces whatever was there before.
type LatestOp =
  | { kind: "publish"; naddr: string; eventId: string; acceptedBy: string[]; rejected: RelayError[] }
  | { kind: "unpublish"; eventId: string; acceptedBy: string[]; rejected: RelayError[] }
  | { kind: "info"; text: string }
  | { kind: "warn"; text: string }
  | { kind: "error"; text: string };

export function ReleaseDetail({
  release,
  mixFiles,
  relays,
  blossomServers,
  onDeleted,
  onChanged,
  showUndoToast,
  className,
  onNew,
  filterNote = null,
  filterTone = "nostr",
  stripError = null,
  labels = [],
  onOpenLabel,
}: Props) {
  // A sublabel's parent, shown beside the label field (sublabels, 0.10.4).
  const labelParent = release.label ? parentOf(labels, release.label) : null;
  const [publishing, setPublishing] = useState(false);
  const [unpublishing, setUnpublishing] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [syncingCover, setSyncingCover] = useState(false);
  const [enriching, setEnriching] = useState(false);
  const [linkingPath, setLinkingPath] = useState(false);
  const [pickingCover, setPickingCover] = useState(false);
  const [mergeOpen, setMergeOpen] = useState(false);
  const [latestOp, setLatestOp] = useState<LatestOp | null>(null);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [tagsOpen, setTagsOpen] = useState(false);
  // Persistent across non-release-switch ops so the copy/njump.me buttons in
  // the action row stay active after a later cover edit / refresh / sync.
  const [lastPublish, setLastPublish] =
    useState<{ naddr: string; eventId: string } | null>(null);
  const [naddrCopied, setNaddrCopied] = useState(false);
  const [nameCopied, setNameCopied] = useState(false);

  // Reset on release switch. Reseed lastPublish from the DB-persisted naddr
  // when the release has one, so the copy/njump.me buttons stay active across
  // restarts (and on first detail-panel mount of an already-published release).
  // Important: deps only include `release.id` — re-firing on `lastPublishedNaddr`
  // changes would wipe the just-set publish feedback when `onChanged` bubbles
  // the new naddr back through this component as a prop.
  useEffect(() => {
    setLatestOp(null);
    setNaddrCopied(false);
    setLastPublish(
      release.lastPublishedNaddr
        ? { naddr: release.lastPublishedNaddr, eventId: "" }
        : null,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [release.id]);

  // Header copy button: "Artist - Title" as stored (not the uppercase the
  // header shows) — handy for pasting into a store or Discogs search.
  async function copyName(e: { stopPropagation(): void }) {
    e.stopPropagation(); // don't toggle collapse
    try {
      await navigator.clipboard.writeText(`${release.artist} - ${release.title}`);
      setNameCopied(true);
      setTimeout(() => setNameCopied(false), 1500);
    } catch {
      /* ignore */
    }
  }

  async function copyNaddr() {
    if (!lastPublish) return;
    try {
      await navigator.clipboard.writeText(lastPublish.naddr);
      setNaddrCopied(true);
      setTimeout(() => setNaddrCopied(false), 1500);
    } catch {
      /* ignore */
    }
  }

  async function openNjump() {
    if (!lastPublish) return;
    try {
      await openUrl(`https://njump.me/${lastPublish.naddr}`);
    } catch {
      /* ignore */
    }
  }

  async function commitCoverUrl(value: string | null) {
    if (!release.id) return;
    try {
      await setCoverArtUrl(release.id, value);
      applyEdit({ coverArtUrl: value });
      setLatestOp({
        kind: "info",
        text: value ? "cover URL saved" : "cover URL cleared",
      });
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    }
  }

  // Upload the local cover file to Blossom and make it the published cover —
  // the one-step replacement for uploading elsewhere and pasting the URL.
  const [uploadingCover, setUploadingCover] = useState(false);
  async function onUploadCover() {
    if (!release.id || uploadingCover) return;
    setUploadingCover(true);
    try {
      const result = await uploadCoverToBlossom(release.id, blossomServers);
      applyEdit({ coverArtUrl: result.url });
      setLatestOp(
        result.warnings.length > 0
          ? {
              kind: "warn",
              text: `cover uploaded to Blossom — ${result.warnings.join("; ")}`,
            }
          : { kind: "info", text: "cover uploaded to Blossom" },
      );
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setUploadingCover(false);
    }
  }

  // Notes are the release's published content, so an edit goes through
  // applyEdit like any other wire field and leaves the release stale.
  async function commitNotes(value: string | null) {
    if (!release.id) return;
    try {
      await setReleaseNotes(release.id, value);
      applyEdit({ notes: value });
      setLatestOp({
        kind: "info",
        text: value ? "notes saved" : "notes cleared",
      });
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    }
  }

  const coverSrc = coverImageSrc(release);
  // Is the local cover file inside the release's own folder? When it is, the
  // folder button already reveals it and a second button would be noise.
  // Compared with a trailing separator so a sibling folder whose name merely
  // starts the same way ("…/Quique" vs "…/Quique (Redux Edition)") is not
  // mistaken for a parent.
  const coverIsInReleaseFolder = Boolean(
    release.filePath &&
      release.coverArtPath?.startsWith(release.filePath.replace(/\/+$/, "") + "/"),
  );

  // Deleting has two genuinely different intents — "I catalogued this wrong"
  // (keep the music) vs "I don't want this music" — so it opens a dialog with
  // both, rather than a yes/no that can only mean one of them.
  function onDelete() {
    if (!release.id) return;
    setDeleteOpen(true);
  }

  function onDeleteDone(
    mode: "row" | "ignore" | "files",
    summary?: ResolveSummary,
  ) {
    const snapshot = release;
    setDeleteOpen(false);
    onDeleted();
    if (mode === "row" || mode === "ignore") {
      // Both keep the files, so both are undoable. Ignore also wrote a
      // merged_paths marker; its undo forgets that too, else the restored row's
      // folder would stay excluded from rescans.
      showUndoToast?.(
        mode === "ignore"
          ? `Removed "${snapshot.artist} — ${snapshot.title}" (folder now ignored)`
          : `Deleted "${snapshot.artist} — ${snapshot.title}"`,
        async () => {
          try {
            await restoreRelease(snapshot);
            if (mode === "ignore" && snapshot.filePath) {
              await forgetMergedPath(snapshot.filePath);
            }
            onDeleted();
          } catch (e) {
            alert(`Restore failed: ${e}`);
          }
        },
      );
    } else if (summary) {
      // No undo offered — restoring the row would point at files that are now
      // in the Trash. Recovery is a desktop-Trash restore, and saying so is
      // more honest than an Undo that only half works.
      setLatestOp({
        kind: "warn",
        text: `Deleted — moved ${summary.files} files (${fmtBytes(summary.bytes)}) to Trash`,
      });
    }
  }


  // After a merge: re-point the panel to the (possibly enriched) survivor and
  // report what happened. onChanged re-selects by id, so this works whether the
  // panel was showing the survivor or the now-deleted loser.
  async function onMerged(survivorId: number, summary: MergeSummary) {
    setMergeOpen(false);
    const fresh = await getRelease(survivorId).catch(() => null);
    if (fresh) onChanged(fresh);
    const parts = [
      summary.foldedFields.length
        ? `absorbed ${summary.foldedFields.join(", ")}`
        : "no new fields to absorb",
      summary.loserRetracted && "retracted the other release's live event",
      summary.survivorMarkedStale && "marked stale — republish to update relays",
    ].filter(Boolean);
    setLatestOp({ kind: "info", text: `Merged. ${parts.join("; ")}.` });
  }

  // Locked collections holding this release (collections § 5a). The Rust
  // publish refuses it anyway; this only says so before you click.
  const [lockedBy, setLockedBy] = useState<string[]>([]);

  async function onPublish() {
    if (!release.id) return;
    if (relays.length === 0) {
      setLatestOp({
        kind: "error",
        text: "Add at least one relay in the Nostr panel.",
      });
      return;
    }
    setPublishing(true);
    try {
      const result = await publishRelease(release.id, relays);
      setLatestOp({ kind: "publish", ...result });
      if (result.acceptedBy.length > 0) {
        setLastPublish({ naddr: result.naddr, eventId: result.eventId });
        onChanged({
          ...release,
          lastPublishedAt: Math.floor(Date.now() / 1000),
          lastPublishedNaddr: result.naddr,
        });
      }
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setPublishing(false);
    }
  }

  async function onRefresh() {
    if (!release.id) return;
    setRefreshing(true);
    try {
      const result = await refreshRelease(release.id);
      if (result.status === "ok") {
        onChanged({ ...release });
        setLatestOp({
          kind: "info",
          text: `refreshed: ${result.changes.join(", ")}`,
        });
      } else if (result.status === "no_changes") {
        setLatestOp({ kind: "info", text: "no changes — DB already current" });
      } else if (result.status === "missing_path") {
        setLatestOp({ kind: "warn", text: "file path missing on disk" });
      } else if (result.status === "no_audio") {
        setLatestOp({ kind: "warn", text: "no audio files in directory" });
      } else {
        setLatestOp({ kind: "info", text: "release has no file path" });
      }
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setRefreshing(false);
    }
  }

  // After a file-tag write: the backend already re-scanned the folder into the
  // DB row, so re-fetch it to reflect the new album/artist/year/label/discs.
  // Tag edits change the on-wire fields, so publish markers were dropped too.
  async function onTagsWritten(summary: WriteTagsSummary) {
    setTagsOpen(false);
    const fresh =
      release.id != null ? await getRelease(release.id).catch(() => null) : null;
    if (fresh) {
      if (release.lastPublishedAt != null) setLastPublish(null);
      onChanged(fresh);
    }
    const parts = [
      `${summary.filesWritten} file${summary.filesWritten === 1 ? "" : "s"} written`,
    ];
    if (summary.filesUnchanged > 0)
      parts.push(`${summary.filesUnchanged} unchanged`);
    if (summary.filesFailed > 0) parts.push(`${summary.filesFailed} failed`);
    setLatestOp(
      summary.filesFailed > 0
        ? {
            kind: "warn",
            text: `tags: ${parts.join(", ")}${summary.errors.length ? ` — ${summary.errors[0]}` : ""}`,
          }
        : { kind: "info", text: `tags written: ${parts.join(", ")}` },
    );
  }

  // Attach (or re-point) a local folder to this release. Completeness is keyed
  // on file_path, so this is how a Discogs/object-only release you actually own
  // the files for (a Bandcamp download, a ripped CD) starts counting present
  // vs. total. The backend recomputes track_count from the folder, so we re-read
  // the fresh row rather than trusting the stale client copy.
  // The one way to give a release a cover that is not inside its own folder.
  // Everything else — Match local covers, Extract embedded artwork, a refresh,
  // the published-cover download — joins onto file_path, which is no use when
  // the covers live in a directory of their own.
  async function onPickCover() {
    if (!release.id || pickingCover) return;
    let picked: string | null;
    try {
      const result = await openDialog({
        multiple: false,
        title: `Cover image for ${release.artist} — ${release.title}`,
        filters: [
          { name: "Image", extensions: ["jpg", "jpeg", "png", "webp", "gif", "bmp"] },
        ],
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
      return;
    }
    if (!picked) return;
    setPickingCover(true);
    try {
      await setCoverArtPath(release.id, picked);
      const fresh = await getRelease(release.id);
      onChanged(fresh ?? { ...release, coverArtPath: picked });
      setLatestOp({ kind: "info", text: "cover set" });
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setPickingCover(false);
    }
  }

  async function onPickPath() {
    if (!release.id || linkingPath) return;
    let picked: string | null;
    try {
      const result = await openDialog({
        directory: true,
        multiple: false,
        title: `Local folder for ${release.artist} — ${release.title}`,
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
      return;
    }
    if (!picked) return;
    setLinkingPath(true);
    try {
      await updateReleasePath(release.id, picked);
      const fresh = await getRelease(release.id);
      onChanged(fresh ?? { ...release, filePath: picked });
      // Advisory only — the link stands either way; odd layouts are legitimate.
      const notes = await inspectReleasePath(picked, release.id).catch(
        () => [] as string[],
      );
      setLatestOp(
        notes.length
          ? { kind: "warn", text: `folder linked — ${notes.join("; ")}` }
          : { kind: "info", text: "folder linked" },
      );
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setLinkingPath(false);
    }
  }

  // Detach the folder — revert to object-only (completeness falls back to
  // present = total). Reversible via attach, but confirm since it drops the
  // present-count.
  async function onDetachPath() {
    if (!release.id || linkingPath) return;
    const ok = await ask(
      "Unlink the local folder from this release? It reverts to object-only " +
        "(present = total); you can re-attach a folder any time.",
      { title: "Detach folder", kind: "warning" },
    );
    if (!ok) return;
    setLinkingPath(true);
    try {
      await clearReleasePath(release.id);
      const fresh = await getRelease(release.id);
      onChanged(fresh ?? { ...release, filePath: null, trackCount: null });
      setLatestOp({ kind: "info", text: "folder unlinked" });
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setLinkingPath(false);
    }
  }

  async function onSyncCover() {
    if (!release.id) return;
    setSyncingCover(true);
    try {
      const result = await syncCoverToDisk(release.id);
      if (result.status === "ok" && result.written) {
        onChanged({ ...release, coverArtPath: result.written });
        const bytes = result.bytes ?? 0;
        const size =
          bytes / 1024 < 1024
            ? `${Math.round(bytes / 1024)} KB`
            : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
        setLatestOp({
          kind: "info",
          text: `wrote ${size} → ${result.written}`,
        });
      } else if (result.status === "no_url") {
        setLatestOp({ kind: "info", text: "no cover URL to sync" });
      } else if (result.status === "no_path") {
        setLatestOp({ kind: "info", text: "release has no file path" });
      } else if (result.status === "missing_path") {
        setLatestOp({ kind: "warn", text: "file path missing on disk" });
      }
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setSyncingCover(false);
    }
  }

  async function onUnpublish() {
    if (!release.id) return;
    if (relays.length === 0) {
      setLatestOp({
        kind: "error",
        text: "Add at least one relay in the Nostr panel.",
      });
      return;
    }
    const yes = await ask(
      `Send NIP-09 deletion request for "${release.artist} — ${release.title}"?\n\nThis asks every configured relay to remove the published event. Well-behaved relays honour it; some may ignore the request.`,
      { title: "Unpublish from Nostr", kind: "warning" },
    );
    if (!yes) return;
    setUnpublishing(true);
    try {
      const result = await unpublishRelease(release.id, relays);
      setLatestOp({
        kind: "unpublish",
        eventId: result.eventId,
        acceptedBy: result.acceptedBy,
        rejected: result.rejected,
      });
      if (result.acceptedBy.length > 0) {
        setLastPublish(null);
        // Mirror the backend, which marks the row retracted: leaving
        // publishState at "published" kept the Delete dialog blocking trash.
        onChanged({
          ...release,
          lastPublishedAt: null,
          lastPublishedNaddr: null,
          lastPublishedEventId: null,
          publishState: "retracted",
        });
      }
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setUnpublishing(false);
    }
  }

  // Every metadata setter clears the release's publish markers backend-side
  // (mark_unpublished — the edited field is on the wire of the kind:31237
  // event). Mirror that here so the publish badge drops to "not yet published"
  // and the release reads as needing a republish, instead of lying until the
  // next reselect. No-op visually for already-unpublished releases.
  function applyEdit(patch: Partial<Release>) {
    if (release.lastPublishedAt != null) setLastPublish(null);
    onChanged({
      ...release,
      ...patch,
      lastPublishedAt: null,
      lastPublishedNaddr: null,
    });
  }

  async function onChangeType(v: string | null) {
    if (!release.id) return;
    await setReleaseType(release.id, v);
    applyEdit({ releaseType: v });
  }

  async function onChangeCategory(v: string | null) {
    if (!release.id) return;
    await setReleaseCategory(release.id, v);
    applyEdit({ category: v });
  }

  async function onChangeCountry(v: string | null) {
    if (!release.id) return;
    await setReleaseCountry(release.id, v);
    applyEdit({ country: v });
  }

  async function onChangeLabel(v: string | null) {
    if (!release.id) return;
    await setReleaseLabel(release.id, v);
    applyEdit({ label: v });
  }

  // Acquisition source is LOCAL-ONLY provenance — it is not on the kind:31237
  // wire, so re-tagging it must NOT clear publish markers. Deliberately uses a
  // plain onChanged (not applyEdit) so a published release stays published.
  async function onChangeSources(names: string[]) {
    if (!release.id) return;
    const saved = await setReleaseSources(release.id, names);
    // Sources are published now (the `acquired` tags): a published release
    // goes stale, like any other published field.
    applyEdit({ sourceLabels: saved, sourceLabel: saved[0] ?? null });
  }

  // Whether you also have this release in the other medium. Local-only,
  // like the source label — must not clear publish markers.
  async function onChangePaired(v: boolean | null) {
    if (!release.id) return;
    await setReleasePaired(release.id, v);
    onChanged({ ...release, pairedOverride: v });
  }

  // The genre line is the electronic checkbox plus the other genres. Saving
  // applies the house order — electronic, then genres, then combining forms —
  // which the backend applies too. Writes all five slots at
  // once via setReleaseGenres.
  // Save the picker's slug list in house order (electronic → genres →
  // combining forms), padded to the five slots.
  async function saveGenreList(list: string[]) {
    if (!release.id) return;
    const dense = houseGenreOrder(
      GENRE_SLOT_FIELDS.map((_, i) => list[i] ?? null),
    );
    await setReleaseGenres(release.id, dense);
    applyEdit(
      Object.fromEntries(GENRE_SLOT_FIELDS.map((f, i) => [f, dense[i]])),
    );
  }

  async function onChangeCatalogNumber(v: string | null) {
    if (!release.id) return;
    await setReleaseCatalogNumber(release.id, v);
    applyEdit({ catalogNumber: v });
  }

  // Manual disc-count entry — for non-Discogs releases (or as an override).
  // Empty/0 clears; the backend caps at 99. Enrich stays canonical.
  async function onChangeDiscTotal(v: number | null) {
    if (!release.id) return;
    const next = v != null && v > 0 ? Math.min(v, 99) : null;
    await setReleaseDiscTotal(release.id, next);
    applyEdit({ discTotal: next });
  }

  // The one link box: a release link sets an id, anything else joins the
  // release's links. Sorted backend-side (set_release_link); LinkBox shows a
  // link before it's saved, and why one was refused.
  async function onChangeLink(v: string | null) {
    if (!release.id) return;
    applyLinkState(await setReleaseLink(release.id, v ?? ""));
  }

  async function onRemoveLink(url: string) {
    if (!release.id) return;
    const yes = await ask(`Remove this link?\n\n${url}`, {
      title: "Remove link",
      kind: "warning",
    });
    if (!yes) return;
    try {
      applyLinkState(await removeReleaseLink(release.id, url));
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    }
  }

  async function onFirstLink(url: string) {
    if (!release.id) return;
    try {
      applyLinkState(await setFirstReleaseLink(release.id, url));
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    }
  }

  function applyLinkState(next: ReleaseLinkState) {
    const unchanged =
      next.discogsId === (release.discogsId ?? null) &&
      next.musicbrainzReleaseId === (release.musicbrainzReleaseId ?? null) &&
      next.source === (release.source ?? null);
    if (unchanged) {
      // Nothing published changed, so nothing goes stale.
      onChanged({ ...release, moreLinks: next.moreLinks });
      return;
    }
    applyEdit({
      discogsId: next.discogsId,
      musicbrainzReleaseId: next.musicbrainzReleaseId,
      source: next.source,
      moreLinks: next.moreLinks,
    });
  }

  // Pull track + disc counts from Discogs for just this release (vs the batch
  // panel). Needs a discogs_id and a saved token.
  async function onEnrich() {
    if (!release.id || release.discogsId == null || enriching) return;
    setEnriching(true);
    setLatestOp(null);
    try {
      const res = await enrichDiscogsRelease(release.id);
      if (res.status === "no_discogs_id") {
        setLatestOp({ kind: "error", text: "no Discogs id set" });
        return;
      }
      // Backend clears publish state when a published release's track_total
      // changes — mirror that so the chip doesn't read stale.
      const totalChanged =
        res.trackTotal != null && res.trackTotal !== release.trackTotal;
      const cleared = totalChanged && release.lastPublishedAt != null;
      if (cleared) setLastPublish(null);
      onChanged({
        ...release,
        trackTotal: res.trackTotal ?? release.trackTotal,
        discTotal: res.discTotal ?? release.discTotal,
        ...(cleared
          ? { lastPublishedAt: null, lastPublishedNaddr: null }
          : {}),
      });
      setLatestOp({
        kind: "info",
        text: `enriched — ${res.trackTotal ?? "?"} tracks · ${
          res.discTotal ?? "?"
        } disc${res.discTotal === 1 ? "" : "s"}`,
      });
    } catch (e) {
      setLatestOp({ kind: "error", text: String(e) });
    } finally {
      setEnriching(false);
    }
  }

  const primaryFields: [string, unknown][] = [
    ["year", release.year],
    ["medium", release.medium],
    ["format", release.format],
    ["label", release.label],
    ["catalog #", release.catalogNumber],
    ["links", release.source],
    ["file path", release.filePath],
  ];

  return (
    <Section
      title={
        <>
          <span className="text-fg">{release.artist} /</span>{" "}
          <span className="text-accent">{release.title}</span>
          {/* Locked: a collection holding this release blocks publishing.
              Said here, by the name, so it is seen before Publish is tried. */}
          {lockedBy.length > 0 && (
            <span
              title={
                `Publishing locked by ${lockedBy.join(", ")}. ` +
                "It stays in the catalogue and is never published; unlock the collection to publish it."
              }
              className="ml-2 inline-flex items-center gap-1 align-middle px-1.5 py-0.5
                         rounded-full bg-surface text-muted text-[10px] font-normal
                         normal-case tracking-normal"
            >
              <Lock size={9} />
              {lockedBy.join(", ")}
            </span>
          )}
        </>
      }
      right={
        <span className="flex items-center gap-1">
          <button
            type="button"
            onClick={copyName}
            title={nameCopied ? "copied" : "Copy artist - title"}
            aria-label="Copy artist and title"
            className="flex items-center p-1 rounded text-muted hover:text-accent hover:bg-fg/10 transition-colors"
          >
            {nameCopied ? <Check size={14} /> : <Copy size={14} />}
          </button>
          {onNew && (
            <button
              type="button"
              onClick={onNew}
              title="Add a release"
              aria-label="Add a release"
              className="flex items-center p-1 rounded text-muted hover:text-accent hover:bg-fg/10 transition-colors"
            >
              <Plus size={14} />
            </button>
          )}
        </span>
      }
      className={className}
    >
      <div className="flex gap-4 items-stretch">
        <CoverArt
          src={coverSrc}
          alt={`${release.artist} — ${release.title}`}
        />
        {/* Fields on the left, actions top-right — the actions sit on the
            same row as `year` (the first field) and the top of the cover,
            rather than in the Section title row, so long release names get
            the full title width and don't wrap. */}
        <div className="flex-1 min-w-0 flex items-start justify-between gap-3">
          <dl className="grid grid-cols-[max-content_1fr] gap-x-3 gap-y-1.5
                         text-xs min-w-0">
            {primaryFields.map(([label, value]) =>
              label === "medium" && release.medium ? (
                <MediumRow
                  key={label}
                  release={release}
                  onChange={onChangePaired}
                />
              ) : label === "links" ? (
                // One row per link. Only the first is published, so the others
                // can be moved there.
                [release.source ?? null, ...(release.moreLinks ?? [])].map(
                  (url, i) => (
                    <NaRow
                      key={`link-${url ?? i}`}
                      label={i === 0 ? "link" : `link ${i + 1}`}
                      value={toDisplay(url)}
                      onRemove={
                        release.id != null &&
                        !!url?.trim() &&
                        (i > 0 || !sourceRepeatsId(release))
                          ? () => void onRemoveLink(url)
                          : undefined
                      }
                      onFirst={
                        i > 0 && release.id != null && url
                          ? () => void onFirstLink(url)
                          : undefined
                      }
                    />
                  ),
                )
              ) : (
                <NaRow key={label} label={label} value={toDisplay(value)} />
              ),
            )}
            {(release.trackCount != null || release.trackTotal != null) && (
              <>
                <dt className="text-muted">tracks</dt>
                <dd className="text-fg/90 min-w-0 flex items-center">
                  {/* dots are the count — present (solid) over expected (faint);
                      exact figures + missing count on hover. Keyed on file_path
                      (a folder to count), not medium: folder-linked → present
                      vs total; object-only (no folder) → present = total, all
                      solid (you own it; tracks can't be "missing"). Wide pack
                      (maxCols 17) so even the 99-cap stacks in ≤6 rows and grows
                      horizontally instead of towering and pushing panels down. */}
                  <LeafDots
                    n={
                      (release.filePath
                        ? release.trackCount
                        : release.trackTotal) ?? 0
                    }
                    total={release.trackTotal}
                    mixFiles={mixFiles}
                    videos={release.filePath ? release.videoCount : undefined}
                    maxCols={17}
                  />
                </dd>
              </>
            )}
            {/* Discs — always shown so the count is manually editable, not
                only Discogs-enriched. A release you own physically (see the
                medium row) shows a set count as the solid badge; a
                digital-only release, or no count, is a flat muted square of
                the same shape. Backend caps at 99; enrich stays canonical. */}
            <dt className="text-muted">discs</dt>
            <dd className="text-fg/90 min-w-0 flex items-center">
              <DiscCountField
                value={release.discTotal ?? null}
                physical={ownedMedia(release).physical}
                onChange={onChangeDiscTotal}
              />
            </dd>
          </dl>
          <div className="flex items-center gap-3 shrink-0">
            {release.id != null && lastPublish && (
              <ReactionButtons releaseId={release.id} />
            )}
            <button
              onClick={() => setTagsOpen(true)}
              disabled={!release.filePath}
              className={cn(SUBTLE_BUTTON_CLS, "disabled:opacity-40")}
              title={
                release.filePath
                  ? "Edit the metadata tags written into the audio files"
                  : "No folder on disk to edit"
              }
            >
              <Pencil size={12} /> edit tags
            </button>
            <button
              onClick={() => setMergeOpen(true)}
              className={SUBTLE_BUTTON_CLS}
              title="Merge this with another row that's the same release"
            >
              <Combine size={12} /> merge
            </button>
            <button onClick={onDelete} className={SUBTLE_BUTTON_CLS}>
              <Trash2 size={12} /> delete
            </button>
          </div>
        </div>
      </div>

      {deleteOpen && (
        <DeleteDialog
          release={release}
          onCancel={() => setDeleteOpen(false)}
          onDone={onDeleteDone}
        />
      )}

      {mergeOpen && (
        <MergeDialog
          current={release}
          relays={relays}
          onCancel={() => setMergeOpen(false)}
          onMerged={onMerged}
        />
      )}

      {tagsOpen && (
        <WriteTagsDialog
          release={release}
          onCancel={() => setTagsOpen(false)}
          onDone={onTagsWritten}
        />
      )}

      <div className="mt-4 flex items-center gap-4 text-xs">
      <div className="grid grid-cols-[max-content_1fr] gap-x-3 items-center
                      flex-1 min-w-0 max-w-md">
        <span className="text-muted flex items-center" title="cover url">
          <ImageIcon size={14} aria-label="cover url" />
        </span>
        <div className="min-w-0">
          <CoverUrlField
            value={release.coverArtUrl ?? ""}
            onCommit={commitCoverUrl}
            highlight={!coverSrc}
            onUpload={
              blossomServers.length > 0 && release.coverArtPath
                ? onUploadCover
                : undefined
            }
            uploading={uploadingCover}
            onDownload={
              release.filePath && release.coverArtUrl ? onSyncCover : undefined
            }
            downloading={syncingCover}
          />
        </div>
      </div>
        {/* Notes sit on the cover-URL line as a narrow chip, never a row of
            their own: a full-width field here pushed the whole card down,
            which is why it was removed once before. The chip shows the first
            few characters; the editor opens over the layout, not in it. */}
        <div className="flex items-center gap-2 shrink-0">
          <span
            className="text-muted flex items-center"
            title="notes — published with the release"
          >
            <StickyNote size={14} aria-label="notes" />
          </span>
          <NotesField value={release.notes ?? ""} onCommit={commitNotes} />
        </div>
      </div>

      {/* Three fixed rows, mirrored in Add release: type · category · label ·
          source / catalog · country · link · folder / electronic
          + genres. Separate rows (not one wrapping line) so the breaks hold
          at any width and the row spacing is exactly the 8px between them. */}
      <div className="mt-3 space-y-2 text-xs">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <EditableEnum
          value={release.releaseType ?? null}
          options={TYPE_OPTIONS}
          onChange={onChangeType}
          ariaLabel="type"
          placeholder="type"
          width="w-32"
        />
        <EditableEnum
          value={release.category ?? null}
          options={CATEGORY_OPTIONS}
          onChange={onChangeCategory}
          ariaLabel="category"
          placeholder="category"
          width="w-32"
        />
        <EditableText
          value={release.label ?? null}
          onChange={onChangeLabel}
          ariaLabel="label"
          placeholder="label"
          width="w-40"
        />
        {labelParent && (
          <span className="flex items-center gap-1 text-xs min-w-0">
            <CornerLeftUp size={12} className="text-muted shrink-0" aria-hidden="true" />
            <span className="text-muted">part of</span>
            {onOpenLabel ? (
              <button
                type="button"
                onClick={() => onOpenLabel(labelParent)}
                title={`Open ${labelParent} in Labels`}
                className="truncate text-accent hover:underline"
              >
                {labelParent}
              </button>
            ) : (
              <span className="truncate text-fg">{labelParent}</span>
            )}
          </span>
        )}
        {/* Keyed by release: this editor stays open after a commit (for the
            colour/digital controls), and ReleaseDetail is reused across
            selections, so without a key its draft carried to the next release
            and a blur there saved the previous release's source onto it. */}
        <SourceList
          key={release.id ?? "new"}
          values={releaseSources(release)}
          onChange={onChangeSources}
        />
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <EditableText
          value={release.catalogNumber ?? null}
          onChange={onChangeCatalogNumber}
          ariaLabel="catalog"
          placeholder="catalog"
          width="w-28"
        />
        <EditableText
          value={release.country ?? null}
          onChange={onChangeCountry}
          ariaLabel="country"
          placeholder="country"
          width="w-32"
        />
        {/* Link box — a release link sets the id shown (Discogs, else
            MusicBrainz); a master, release group or release page is
            added to its links. Paired with the per-release Discogs enrich. */}
        <LinkBox
          key={`link-${release.id ?? "new"}`}
          releaseId={release.id ?? null}
          value={
            release.discogsId != null
              ? String(release.discogsId)
              : (release.musicbrainzReleaseId ?? null)
          }
          onSave={onChangeLink}
        >
          {release.discogsId != null && (
            <button
              type="button"
              onClick={onEnrich}
              disabled={enriching}
              title="Pull track + disc counts from Discogs for this release"
              className={SUBTLE_BUTTON_CLS}
            >
              {enriching ? (
                <Loader2 size={12} className="animate-spin" />
              ) : (
                <Sparkles size={12} />
              )}
              enrich
            </button>
          )}
        </LinkBox>
        {/* Local folder link — completeness is keyed on file_path, so attaching
            a folder you own the files for (Bandcamp download, ripped CD) turns a
            Discogs/object-only release into a present-vs-total reading. Edit
            re-points it; detach reverts to object-only. */}
        <div className="inline-flex items-center gap-1.5">
          {release.filePath ? (
            <>
              <button
                type="button"
                onClick={onPickPath}
                disabled={linkingPath}
                title={`Linked: ${release.filePath}\nClick to point at a different folder`}
                className={SUBTLE_BUTTON_CLS}
              >
                {linkingPath ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <Pencil size={12} />
                )}
                <span className="font-mono max-w-[11rem] truncate">
                  {release.filePath}
                </span>
              </button>
              <button
                type="button"
                onClick={onDetachPath}
                disabled={linkingPath}
                title="Unlink folder (revert to object-only)"
                className={SUBTLE_BUTTON_CLS}
              >
                <Unlink size={12} />
              </button>
            </>
          ) : (
            <button
              type="button"
              onClick={onPickPath}
              disabled={linkingPath}
              title="Link a local folder you own the files for — enables present-vs-total completeness"
              className={SUBTLE_BUTTON_CLS}
            >
              {linkingPath ? (
                <Loader2 size={12} className="animate-spin" />
              ) : (
                <FolderPlus size={12} />
              )}
              attach folder
            </button>
          )}
        </div>
      </div>
      {/* Genres sit apart from the release's fields: the same faint rule
          and spacing that separate the action bar below. */}
      <div className="!mt-4 pt-3 border-t border-surface/60">
        <GenrePicker
          value={genreSlots(release).filter((g): g is string => !!g)}
          onChange={saveGenreList}
        />
        {/* Filing — local curation, never on the wire, so no stale marking. */}
        {release.id != null && (
          <div className="mt-2">
            <ReleaseCollectionChips
              releaseId={release.id}
              onLocks={setLockedBy}
              onChanged={() => onChanged({ ...release })}
            />
          </div>
        )}
      </div>
      </div>

      <div className="mt-4 pt-3 border-t border-surface/60">
        <div className="flex flex-wrap gap-x-2 gap-y-2 items-center">
          <button
            onClick={onPublish}
            disabled={publishing || unpublishing || relays.length === 0 || lockedBy.length > 0}
            className={ACTION_ICON_BUTTON_CLS}
            title={
              lockedBy.length > 0
                ? `Publishing locked by ${lockedBy.join(", ")} — unlock the collection to publish`
                : relays.length === 0
                ? "Add a relay in the Nostr panel first"
                : publishing
                  ? "publishing…"
                  : "Publish this release as a kind:31237 event"
            }
            aria-label="Publish"
          >
            <Upload size={14} />
          </button>
          <button
            onClick={onUnpublish}
            disabled={publishing || unpublishing || relays.length === 0}
            className={ACTION_ICON_BUTTON_CLS}
            title={
              unpublishing
                ? "unpublishing…"
                : "Send NIP-09 deletion request for the published event"
            }
            aria-label="Unpublish"
          >
            <Undo2 size={14} />
          </button>
          {release.filePath && (
            <button
              onClick={onRefresh}
              disabled={refreshing}
              className={ACTION_ICON_BUTTON_CLS}
              title={
                refreshing
                  ? "refreshing…"
                  : "Re-read tags + cover from the release's local directory"
              }
              aria-label="Refresh from disk"
            >
              <RefreshCcw size={14} />
            </button>
          )}
          {release.filePath && (
            <button
              onClick={() => revealItemInDir(release.filePath!)}
              className={ACTION_ICON_BUTTON_CLS}
              title="Show this release in the file manager"
              aria-label="Open in file manager"
            >
              <FolderOpen size={14} />
            </button>
          )}
          {release.id && (
            <button
              onClick={onPickCover}
              disabled={pickingCover}
              className={ACTION_ICON_BUTTON_CLS}
              title={
                pickingCover
                  ? "choosing…"
                  : release.coverArtPath
                    ? "Choose a different cover image for this release"
                    : "Choose a cover image for this release"
              }
              aria-label="Choose a cover image"
            >
              <ImagePlus size={14} />
            </button>
          )}
          {/* The cover is not always inside the release folder: a library we do
              not own, or one on removable media, keeps its covers in a tree of
              their own (ndisc covers, machine notes). Only offer this when the
              folder button above would not already land on it. */}
          {release.coverArtPath && !coverIsInReleaseFolder && (
            <button
              onClick={() => revealItemInDir(release.coverArtPath!)}
              className={ACTION_ICON_BUTTON_CLS}
              title="Show this release's cover file in the file manager"
              aria-label="Open the cover in the file manager"
            >
              <FileImage size={14} />
            </button>
          )}
          <code
            className="px-2 py-1 rounded bg-surface text-fg/80
                       text-[10px] font-mono select-text"
            title={lastPublish?.naddr ?? "not yet published"}
          >
            {lastPublish ? (
              shortenNaddr(lastPublish.naddr)
            ) : (
              <span className="italic text-muted/50">not yet published</span>
            )}
          </code>
          <button
            onClick={copyNaddr}
            disabled={!lastPublish}
            className={ACTION_ICON_BUTTON_CLS}
            title={
              lastPublish
                ? naddrCopied
                  ? "copied"
                  : "Copy naddr to clipboard"
                : "Publish first to get a shareable naddr"
            }
            aria-label="Copy naddr"
          >
            {naddrCopied ? <Check size={14} /> : <Copy size={14} />}
          </button>
          <button
            onClick={openNjump}
            disabled={!lastPublish}
            className={ACTION_ICON_BUTTON_CLS}
            title={
              lastPublish
                ? "View on njump.me"
                : "Publish first to view on njump.me"
            }
            aria-label="View on njump.me"
          >
            <ExternalLink size={14} />
          </button>
        </div>

        <FeedbackArea
          tone={latestOp ? opTone(latestOp) : "idle"}
          filterNote={filterNote}
          filterTone={filterTone}
          stripError={stripError}
        >
          {latestOp && <OpFeedback op={latestOp} />}
        </FeedbackArea>
      </div>
    </Section>
  );
}

// A publish that some relays refused is a warning; one that none accepted is
// a failure. Everything that went through is the nostr purple.
function opTone(op: LatestOp): FeedbackTone {
  if (op.kind === "publish" || op.kind === "unpublish") {
    if (op.rejected.length === 0) return "nostr";
    return op.acceptedBy.length === 0 ? "alert" : "warn";
  }
  if (op.kind === "error") return "alert";
  if (op.kind === "warn") return "warn";
  return "nostr";
}

function OpFeedback({ op }: { op: LatestOp }) {
  if (op.kind === "publish" || op.kind === "unpublish") {
    const total = op.acceptedBy.length + op.rejected.length;
    const isPublish = op.kind === "publish";
    return (
      <div className="text-xs space-y-1">
        {!isPublish && (
          <div className="text-muted">
            deletion request id{" "}
            <span
              className="font-mono text-fg/60 select-text"
              title={op.eventId}
            >
              {op.eventId.slice(0, 16)}…
            </span>
          </div>
        )}
        {op.acceptedBy.length > 0 && (
          <div className="text-nostr">
            {isPublish ? "" : "delete request "}
            accepted by {op.acceptedBy.length} of {total}:{" "}
            <span className="font-mono">{op.acceptedBy.join(", ")}</span>
          </div>
        )}
        {op.rejected.length > 0 && (
          <details>
            <summary
              className={`${op.acceptedBy.length === 0 ? "text-alert" : "text-warn"} cursor-pointer`}
            >
              {op.rejected.length} relay
              {op.rejected.length === 1 ? "" : "s"} rejected
            </summary>
            <ul className="mt-1 font-mono text-[10px] text-alert/90 space-y-0.5">
              {op.rejected.map((r, i) => (
                <li key={i} className="break-all">
                  {r.relay} — {r.error}
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>
    );
  }
  const toneCls =
    op.kind === "error"
      ? "text-alert"
      : op.kind === "warn"
        ? "text-warn"
        : "text-nostr";
  return <div className={`text-xs ${toneCls}`}>{op.text}</div>;
}

function toDisplay(v: unknown): string | null {
  if (v == null) return null;
  const s = String(v).trim();
  return s.length === 0 ? null : s;
}

function NaRow({
  label,
  value,
  onRemove,
  onFirst,
}: {
  label: string;
  value: string | null;
  onRemove?: () => void;
  /** Move this link to the front. */
  onFirst?: () => void;
}) {
  const isUrl =
    value !== null &&
    (value.startsWith("http://") || value.startsWith("https://"));
  return (
    <>
      <dt className="text-muted">{label}</dt>
      <dd
        className={cn("text-fg/90 min-w-0", onRemove && "flex items-center gap-1.5")}
        title={value ?? undefined}
      >
        {value === null ? (
          <span className="italic text-muted/40">n/a</span>
        ) : isUrl ? (
          <button
            onClick={() => openUrl(value)}
            className="inline-flex items-center gap-1 max-w-full min-w-3
                       text-mauve hover:text-accent hover:underline
                       transition-colors text-left"
          >
            <span className="truncate select-text">{value}</span>
            <ExternalLink size={10} className="shrink-0" />
          </button>
        ) : (
          <span className="block truncate select-text">{value}</span>
        )}
        {onFirst && (
          <button
            type="button"
            onClick={onFirst}
            title="Put this link first. Only the first link is published."
            aria-label={`Put ${label} first`}
            className="shrink-0 text-muted hover:text-accent transition-colors"
          >
            <ArrowUpToLine size={12} />
          </button>
        )}
        {onRemove && (
          <button
            type="button"
            onClick={onRemove}
            title={`Remove this ${label}`}
            aria-label={`Remove this ${label}`}
            className="shrink-0 text-muted hover:text-alert transition-colors"
          >
            <X size={12} />
          </button>
        )}
      </dd>
    </>
  );
}

// Inline editable disc count. A physical release with a count → the solid
// count badge. Otherwise (digital-only, or no count yet) → a flat muted square
// of the same shape, holding the count in muted text when there is one: a
// digital album can still come in disc folders, but it isn't a disc you own. Either is a click target that
// opens a tiny number input (Enter / blur commits, Escape reverts, empty
// clears). Kept inline to match the dl's compact tracks/discs rhythm.
function DiscCountField({
  value,
  physical,
  onChange,
}: {
  value: number | null;
  physical: boolean;
  onChange: (v: number | null) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");

  function begin() {
    setDraft(value != null ? String(value) : "");
    setEditing(true);
  }
  function commit() {
    const trimmed = draft.trim();
    const parsed = trimmed === "" ? null : parseInt(trimmed, 10);
    const next = parsed != null && Number.isFinite(parsed) && parsed > 0
      ? parsed
      : null;
    setEditing(false);
    if (next !== value) onChange(next);
  }

  if (editing) {
    return (
      <input
        type="number"
        min={1}
        max={99}
        autoFocus
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit();
          else if (e.key === "Escape") setEditing(false);
        }}
        placeholder="#"
        aria-label="disc count"
        className="w-12 px-1.5 py-0.5 rounded bg-surface text-fg text-xs
                   tabular-nums outline-none border border-transparent
                   focus:border-accent/50 [appearance:textfield]
                   [&::-webkit-inner-spin-button]:appearance-none"
      />
    );
  }

  return (
    <button
      type="button"
      onClick={begin}
      title={
        value != null
          ? `${value} disc${value === 1 ? "" : "s"} — click to edit`
          : "Set disc count"
      }
      aria-label={value != null ? `${value} discs — edit` : "Set disc count"}
      className="inline-flex items-center rounded hover:bg-surface
                 transition-colors p-0.5"
    >
      {value != null && physical ? (
        <CountBadge
          value={value}
          title={`${value} disc${value === 1 ? "" : "s"}`}
          shapeClassName="rounded-[3px]"
          // Neutral-dot token — grey in mono, green in the colour themes.
          colorClassName="bg-medium text-bg"
          size={17}
        />
      ) : (
        <span
          className="inline-grid place-items-center rounded-[3px] bg-surface
                     text-muted/70 text-[10px] font-bold leading-none
                     tabular-nums"
          style={{ width: 17, height: 17 }}
        >
          {value ?? ""}
        </span>
      )}
    </button>
  );
}

interface EditableEnumProps {
  value: string | null;
  // Flat option list OR grouped via <optgroup> — exactly one is provided.
  options?: string[];
  groups?: { label: string; options: string[] }[];
  onChange: (v: string | null) => Promise<void> | void;
  ariaLabel?: string;
  displayFn?: (s: string) => string;
  placeholder?: string;
  width?: string;
}

function EditableEnum({
  value,
  options,
  groups,
  onChange,
  ariaLabel,
  displayFn,
  placeholder = "n/a",
  width = "",
}: EditableEnumProps) {
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function commit(v: string) {
    setSaving(true);
    setError(null);
    try {
      await onChange(v === "" ? null : v);
      setEditing(false);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  if (editing) {
    return (
      <select
        autoFocus
        value={value ?? ""}
        disabled={saving}
        aria-label={ariaLabel}
        onChange={(e) => commit(e.target.value)}
        onBlur={() => setEditing(false)}
        onKeyDown={(e) => {
          if (e.key === "Escape") setEditing(false);
        }}
        className={`${width} h-6 px-1.5 py-0 rounded bg-surface text-fg
                    outline-none border border-accent/50 text-xs
                    cursor-pointer disabled:opacity-50 appearance-none`}
      >
        <option value="">{placeholder}</option>
        {groups
          ? groups.map((g) => (
              <optgroup key={g.label} label={g.label}>
                {g.options.map((o) => (
                  <option key={o} value={o}>
                    {displayFn ? displayFn(o) : o}
                  </option>
                ))}
              </optgroup>
            ))
          : (options ?? []).map((o) => (
              <option key={o} value={o}>
                {displayFn ? displayFn(o) : o}
              </option>
            ))}
      </select>
    );
  }

  const shown = value ? (displayFn ? displayFn(value) : value) : null;
  return (
    <>
      <button
        onClick={() => setEditing(true)}
        title={value ? `${placeholder}: ${value}` : `Set ${placeholder}`}
        aria-label={ariaLabel}
        className={`${width} h-6 group inline-flex items-center justify-between
                    gap-1.5 px-1.5 py-0 rounded
                    bg-surface/40 hover:bg-surface/70
                    border border-surface/60 hover:border-accent/50
                    transition-colors text-left text-fg/90`}
      >
        <span className="truncate">
          {shown ?? (
            <span className="italic text-muted/50">{placeholder}</span>
          )}
        </span>
        <Pencil
          size={10}
          className="shrink-0 text-muted/50 group-hover:text-accent transition-colors"
        />
      </button>
      {error && (
        <span className="ml-2 text-alert text-[10px]">{error}</span>
      )}
    </>
  );
}

interface EditableTextProps {
  value: string | null;
  onChange: (v: string | null) => Promise<void> | void;
  ariaLabel?: string;
  placeholder?: string;
  width?: string;
}

function EditableText({
  value,
  onChange,
  ariaLabel,
  placeholder = "n/a",
  width = "w-24",
}: EditableTextProps) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(value ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!editing) setDraft(value ?? "");
  }, [value, editing]);

  async function commit() {
    const trimmed = draft.trim();
    const next = trimmed.length === 0 ? null : trimmed;
    if ((value ?? null) === next) {
      setEditing(false);
      return;
    }
    setSaving(true);
    setError(null);
    try {
      await onChange(next);
      setEditing(false);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  if (editing) {
    return (
      <>
      <input
        type="text"
        autoFocus
        value={draft}
        disabled={saving}
        aria-label={ariaLabel}
        placeholder={placeholder}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          if (e.key === "Escape") {
            setDraft(value ?? "");
            setError(null);
            setEditing(false);
          }
        }}
        spellCheck={false}
        className={`${width} h-6 px-1.5 py-0 rounded bg-surface text-fg
                    outline-none border border-accent/50 text-xs
                    placeholder:text-muted/60 disabled:opacity-50`}
      />
      {error && (
        <span className="ml-2 text-alert text-[10px]">{error}</span>
      )}
      </>
    );
  }

  return (
    <>
      <button
        onClick={() => setEditing(true)}
        title={value ? `${placeholder}: ${value}` : `Set ${placeholder}`}
        aria-label={ariaLabel}
        className={`${width} h-6 group inline-flex items-center justify-between
                    gap-1.5 px-1.5 py-0 rounded
                    bg-surface/40 hover:bg-surface/70
                    border border-surface/60 hover:border-accent/50
                    transition-colors text-left text-fg/90`}
      >
        <span
          className={`truncate ${value ? "" : "italic text-muted/50"}`}
        >
          {value ?? placeholder}
        </span>
        <Pencil
          size={10}
          className="shrink-0 text-muted/50 group-hover:text-accent transition-colors"
        />
      </button>
      {error && (
        <span className="ml-2 text-alert text-[10px]">{error}</span>
      )}
    </>
  );
}


interface EditableSourceProps {
  value: string | null;
  onChange: (v: string | null) => Promise<void> | void;
  /** Open in the editing state (a new, empty source being added). */
  autoEdit?: boolean;
  /** Editing ended with nothing typed and nothing there before: drop the slot. */
  onCancel?: () => void;
}

/** Every source of a release, in order (docs/multi-source-design-2026-12-09.md):
 *  one editor each, a "+" to add one (up to MAX_SOURCES), and an arrow that
 *  moves a source to the front, which makes it the primary. Clearing a
 *  source's name removes it. */
function SourceList({
  values,
  onChange,
}: {
  values: string[];
  onChange: (names: string[]) => Promise<void>;
}) {
  const [adding, setAdding] = useState(false);
  const replaceAt = (i: number, v: string | null) => {
    if (i >= values.length) return onChange(v ? [...values, v] : values); // the empty slot
    return onChange(v ? values.map((x, j) => (j === i ? v : x)) : values.filter((_, j) => j !== i));
  };
  const toFront = (i: number) => onChange([values[i], ...values.filter((_, j) => j !== i)]);
  const slots = values.length === 0 && !adding ? [null] : values;
  return (
    <span className="inline-flex flex-wrap items-center gap-1.5">
      {slots.map((v, i) => (
        <span key={i} className="group/src inline-flex items-center gap-0.5">
          <EditableSource value={v} onChange={(next) => replaceAt(i, next)} />
          {i > 0 && (
            <button
              type="button"
              onClick={() => toFront(i)}
              title="Make this the primary source (first)"
              aria-label={`Make ${v} the primary source`}
              className="opacity-0 group-hover/src:opacity-100 text-muted hover:text-accent transition-opacity"
            >
              <ArrowLeftToLine size={11} />
            </button>
          )}
        </span>
      ))}
      {adding && (
        <EditableSource
          value={null}
          autoEdit
          onChange={async (next) => {
            setAdding(false);
            if (next) await onChange([...values, next]);
          }}
          onCancel={() => setAdding(false)}
        />
      )}
      {!adding && values.length > 0 && values.length < MAX_SOURCES && (
        <button
          type="button"
          onClick={() => setAdding(true)}
          title={`Add another source (up to ${MAX_SOURCES})`}
          aria-label="Add a source"
          className="h-6 px-1 rounded text-muted hover:text-accent hover:bg-surface/60"
        >
          <Plus size={12} />
        </button>
      )}
    </span>
  );
}

// Acquisition-source editor: assign WHERE/how a release was obtained. The name
// is a free-text category (pick an existing one from the datalist or type a new
// store — the vocabulary is just the set of names in use). Per-name presentation
// lives in localStorage: a colour (the swatch, and the list's source-
// dot tint) and a "digital" flag marking the source as a download you own —
// which lets a physical release from it count as a physical+digital pairing.
// The medium row: what you have of this release, as two labels lit when you
// have it. The release's own medium (the one it publishes as) is fixed; the
// other is a per-release choice that overrides the default in isPaired. Local
// only, so it never marks the release stale.
function MediumRow({
  release,
  onChange,
}: {
  release: Release;
  onChange: (value: boolean) => void | Promise<void>;
}) {
  // A physical release's default depends on its source's "gives downloads".
  useSourceMetaVersion();
  const owned = ownedMedia(release);
  const chip = (on: boolean) =>
    cn(
      "rounded px-1.5 leading-[1.125rem] transition-colors",
      on ? "bg-fg/15 text-fg" : "bg-surface/50 text-muted/60",
    );
  return (
    <>
      <dt className="text-muted">medium</dt>
      <dd className="min-w-0 flex items-center gap-1.5">
        {(["digital", "physical"] as const).map((m) => {
          const on = owned[m];
          if (m === release.medium) {
            return (
              <span
                key={m}
                className={cn(chip(true), "cursor-default")}
                title="This release's main medium, and what it publishes as"
              >
                {m}
              </span>
            );
          }
          return (
            <button
              key={m}
              type="button"
              aria-pressed={on}
              onClick={() => void onChange(!on)}
              title={
                (on
                  ? `You also have a ${m} copy. Click if you don't.`
                  : `No ${m} copy. Click if you have one.`) +
                (release.pairedOverride == null
                  ? " (Default for this release.)"
                  : " (Set by you.)") +
                " Not published."
              }
              className={cn(chip(on), "cursor-pointer hover:bg-fg/25 hover:text-fg")}
            >
              {m}
            </button>
          );
        })}
      </dd>
    </>
  );
}

function EditableSource({ value, onChange, autoEdit = false, onCancel }: EditableSourceProps) {
  const [editing, setEditing] = useState(autoEdit);
  const [draft, setDraft] = useState(value ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [options, setOptions] = useState<string[]>([]);
  // Bumped after a localStorage meta write so sourceColor/sourceIsDigital
  // (which read storage on each call) re-read on the next render.
  const [, setBump] = useState(0);

  useEffect(() => {
    if (!editing) setDraft(value ?? "");
  }, [value, editing]);

  // Lazy-load the existing source names for the datalist when editing starts.
  useEffect(() => {
    if (!editing || options.length) return;
    let live = true;
    listDistinctSources()
      .then((rows) => live && setOptions(rows.map((r) => r.name)))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [editing, options.length]);

  const swatch = sourceColor(value);

  async function commitName() {
    const trimmed = draft.trim();
    const next = trimmed.length === 0 ? null : trimmed;
    if ((value ?? null) === next) {
      if (next === null) onCancel?.();
      return;
    }
    setSaving(true);
    setError(null);
    try {
      await onChange(next);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  if (!editing) {
    return (
      <>
        <button
          onClick={() => setEditing(true)}
          title={value ? `source: ${value}` : "Set acquisition source"}
          aria-label="acquisition source"
          className="w-44 h-6 group inline-flex items-center gap-1.5 px-1.5 py-0
                     rounded bg-surface/40 hover:bg-surface/70 border
                     border-surface/60 hover:border-accent/50 transition-colors
                     text-left text-fg/90"
        >
          {/* Same shapes and grey as the list's source dot. */}
          <Dot
            size={12}
            shape={sourceIsPartial(value) ? "partial" : "full"}
            className={cn("shrink-0", !swatch && "text-muted")}
            style={swatch ? { color: swatch } : undefined}
          />
          <span
            className={`flex-1 truncate ${value ? "" : "italic text-muted/50"}`}
          >
            {value ?? "source"}
          </span>
          <Pencil
            size={10}
            className="shrink-0 text-muted/50 group-hover:text-accent transition-colors"
          />
        </button>
        {error && <span className="ml-2 text-alert text-[10px]">{error}</span>}
      </>
    );
  }

  return (
    <span className="inline-flex items-center gap-1.5">
      <input
        type="text"
        autoFocus
        list="acq-source-names"
        value={draft}
        disabled={saving}
        aria-label="acquisition source name"
        placeholder="source"
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commitName}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          if (e.key === "Escape") {
            setDraft(value ?? "");
            setEditing(false);
            if (value == null) onCancel?.();
          }
        }}
        spellCheck={false}
        /* w-44, matching the resting button so the field doesn't resize when
           you click it — and wide enough for the longest source name. WebKit
           sizes the <datalist> popup to the input and clips option text with
           NO ellipsis, so at w-32 "Apple Music (partial)" rendered as a second
           "Apple Music" and read as a duplicate entry. */
        className="w-44 h-6 px-1.5 py-0 rounded bg-surface text-fg outline-none
                   border border-accent/50 text-xs placeholder:text-muted/60
                   disabled:opacity-50"
      />
      <datalist id="acq-source-names">
        {options.map((o) => (
          <option key={o} value={o} />
        ))}
      </datalist>
      {/* Colour + digital/physical flags apply to the SOURCE name (shared by
          every release from it), so they only make sense once a name is
          committed. A source can be both (e.g. Bandcamp vinyl → download too). */}
      {value && (
        <>
          {!sourceIsNeutral(value) && (
          <input
            type="color"
            aria-label="source colour"
            title="Source colour (tints the source dot in the list)"
            value={swatch ?? "#888888"}
            onChange={(e) => {
              setSourceMeta(value, { color: e.target.value });
              setBump((n) => n + 1);
            }}
            className="w-6 h-6 rounded bg-surface border border-surface/60
                       cursor-pointer p-0.5"
          />
          )}
          <label
            title={`Every release from ${value} comes with a download you own, so its physical releases count as digital too. A setting for the whole source; for one release, use digital in the medium row instead.`}
            className="h-6 inline-flex items-center gap-1.5 px-1 text-[10px]
                       text-fg/80 cursor-pointer select-none"
          >
            <TickBox
              checked={sourceIsDigital(value)}
              onChange={(checked) => {
                setSourceMeta(value, { digital: checked });
                setBump((n) => n + 1);
              }}
            />
            gives downloads
          </label>
          <button
            type="button"
            onClick={() => setEditing(false)}
            title="Done"
            className="text-[10px] text-muted hover:text-accent px-1"
          >
            done
          </button>
        </>
      )}
    </span>
  );
}

// Merge entry from the detail panel: search for the counterpart row, then hand
// the pair to the shared MergeConfirm diagram. (The diagram, fold preview, and
// commit live in MergeConfirm so the duplicates review reuses them.)
function MergeDialog({
  current,
  relays,
  onCancel,
  onMerged,
}: {
  current: Release;
  relays: string[];
  onCancel: () => void;
  onMerged: (survivorId: number, summary: MergeSummary) => void;
}) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Release[]>([]);
  const [target, setTarget] = useState<Release | null>(null);

  useEffect(() => {
    if (target) return;
    let live = true;
    const q = query.trim();
    listReleases(q.length ? q : undefined)
      .then(
        (rs) =>
          live &&
          setResults(rs.filter((r) => r.id !== current.id).slice(0, 30)),
      )
      .catch(() => live && setResults([]));
    return () => {
      live = false;
    };
  }, [query, target, current.id]);

  return (
    <div
      className="absolute inset-0 z-30 flex items-start justify-center p-4
                 bg-bg/70 backdrop-blur-sm"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-lg mt-6 rounded-lg border border-surface/70
                   bg-panel shadow-xl p-4 text-xs"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between mb-2">
          <h3 className="text-sm font-medium text-fg inline-flex items-center gap-1.5">
            <Combine size={14} /> Merge release
          </h3>
          <button
            onClick={onCancel}
            className="text-muted hover:text-fg"
            aria-label="Close"
          >
            <X size={14} />
          </button>
        </div>

        <div className="mb-3 text-muted">
          Fold another row that is the same release into{" "}
          <span className="text-fg">
            {current.artist} — {current.title}
          </span>
          .
        </div>

        {!target ? (
          <>
            <input
              autoFocus
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="search for the duplicate…"
              spellCheck={false}
              className="w-full h-8 px-2 rounded bg-surface text-fg outline-none
                         border border-accent/40 mb-2"
            />
            <div className="max-h-64 overflow-y-auto divide-y divide-surface/40">
              {results.length === 0 ? (
                <div className="py-3 text-muted">no matches</div>
              ) : (
                results.map((r) => (
                  <button
                    key={r.id}
                    onClick={() => setTarget(r)}
                    className="w-full text-left py-1.5 px-1 hover:bg-surface/60
                               flex items-center gap-2"
                  >
                    <span
                      className={cn(
                        "w-2 h-2 rounded-full shrink-0",
                        hasLiveEvent(r) ? "bg-mauve" : "bg-muted/40",
                      )}
                    />
                    <span className="flex-1 truncate text-fg/90">
                      {r.artist} — {r.title}
                    </span>
                    <span className="text-muted shrink-0">
                      {[r.year, r.medium].filter(Boolean).join(" · ")}
                    </span>
                  </button>
                ))
              )}
            </div>
          </>
        ) : (
          <MergeConfirm
            a={current}
            b={target}
            relays={relays}
            cancelLabel="← pick another"
            onCancel={() => setTarget(null)}
            onMerged={onMerged}
          />
        )}
      </div>
    </div>
  );
}

interface CoverUrlFieldProps {
  value: string;
  onCommit: (v: string | null) => Promise<void> | void;
  highlight?: boolean;
  // Present only when there is a local cover file and a Blossom server to
  // send it to; absent, the button is not drawn.
  onUpload?: () => void;
  uploading?: boolean;
  // The other direction: fetch the published cover and write it into the
  // release folder. Both arrows live here, beside the URL they act on, rather
  // than in the row of release actions — there the download sat between two
  // other image buttons and was easy to hit by accident, and it writes a file
  // the moment it is pressed.
  onDownload?: () => void;
  downloading?: boolean;
}

function CoverUrlField({
  value,
  onCommit,
  highlight,
  onUpload,
  uploading = false,
  onDownload,
  downloading = false,
}: CoverUrlFieldProps) {
  const [draft, setDraft] = useState(value);
  const [saving, setSaving] = useState(false);

  // Sync local draft when the upstream value changes (e.g. switching releases).
  useEffect(() => {
    setDraft(value);
  }, [value]);

  async function maybeCommit() {
    const trimmed = draft.trim();
    const next = trimmed.length === 0 ? null : trimmed;
    if ((value || null) === next) return;
    setSaving(true);
    try {
      await onCommit(next);
    } finally {
      setSaving(false);
    }
  }

  async function clear() {
    setDraft("");
    setSaving(true);
    try {
      await onCommit(null);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="flex items-center gap-1.5">
      <input
        type="text"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={maybeCommit}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          if (e.key === "Escape") {
            setDraft(value);
            (e.target as HTMLInputElement).blur();
          }
        }}
        placeholder="https://…/cover.jpg"
        disabled={saving}
        className={
          "flex-1 min-w-0 px-2 py-1 rounded bg-surface/40 text-fg " +
          "outline-none border focus:border-accent/50 text-[10px] " +
          "font-mono placeholder:text-muted/60 disabled:opacity-50 " +
          (highlight && !draft.trim()
            ? "border-mauve/50"
            : "border-surface/60")
        }
        spellCheck={false}
      />
      {onUpload && (
        <button
          onClick={onUpload}
          disabled={saving || uploading}
          className={
            "p-1 rounded hover:bg-surface text-muted hover:text-nostr " +
            "disabled:opacity-50 " +
            (uploading ? "animate-pulse" : "")
          }
          title="Upload the local cover file to Blossom and use it as the cover URL"
        >
          <ImageUp size={11} />
        </button>
      )}
      {onDownload && (
        <button
          onClick={onDownload}
          disabled={saving || downloading}
          className={
            "p-1 rounded hover:bg-surface text-muted hover:text-nostr " +
            "disabled:opacity-50 " +
            (downloading ? "animate-pulse" : "")
          }
          title="Download this cover URL and save it into the release folder"
        >
          <ImageDown size={11} />
        </button>
      )}
      {value && (
        <button
          onClick={clear}
          disabled={saving}
          className="p-1 rounded hover:bg-surface text-muted
                     hover:text-alert disabled:opacity-50"
          title="Clear cover URL"
        >
          <Trash2 size={11} />
        </button>
      )}
    </div>
  );
}

// The release's note, as a narrow chip: the first few characters and an
// ellipsis, enough to see that a note exists and roughly what it says. Clicking
// opens an editor that floats over the card (absolute), so reading or editing a
// long note never moves anything. Commits on blur or Ctrl+Enter; Escape puts
// the stored text back. Plain Enter is a newline — notes can be several lines.
function NotesField({
  value,
  onCommit,
}: {
  value: string;
  onCommit: (v: string | null) => Promise<void> | void;
}) {
  const [draft, setDraft] = useState(value);
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  // Closing the editor unmounts the focused textarea, which can raise a second
  // blur; this makes sure one edit is finished once.
  const open = useRef(false);

  useEffect(() => {
    setDraft(value);
  }, [value]);

  async function finish(commit: boolean) {
    if (!open.current) return;
    open.current = false;
    setEditing(false);
    const trimmed = draft.trim();
    const next = trimmed.length === 0 ? null : trimmed;
    if (!commit || (value.trim() || null) === next) {
      setDraft(value);
      return;
    }
    setSaving(true);
    try {
      await onCommit(next);
    } finally {
      setSaving(false);
    }
  }

  const preview = value.trim().split("\n")[0];
  return (
    <span className="relative block w-56">
      <button
        type="button"
        onClick={() => {
          open.current = true;
          setEditing(true);
        }}
        disabled={saving}
        title={value.trim() ? value : "Add a note — published with the release"}
        className={
          "block w-full px-2 py-1 rounded bg-surface/40 border border-surface/60 " +
          "hover:border-accent/50 text-left text-[10px] truncate " +
          "disabled:opacity-50 " +
          (preview ? "text-fg" : "text-muted/60")
        }
      >
        {preview || "notes"}
      </button>
      {editing && (
        <textarea
          autoFocus
          value={draft}
          rows={Math.min(8, Math.max(3, draft.split("\n").length + 1))}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => finish(true)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) finish(true);
            if (e.key === "Escape") {
              e.stopPropagation();
              finish(false);
            }
          }}
          placeholder="notes — published with the release"
          className="absolute z-20 top-0 right-0 w-80 px-2 py-1 rounded bg-panel
                     text-fg outline-none border border-accent/50 shadow-xl
                     text-[11px] leading-snug placeholder:text-muted/60
                     resize-none"
          spellCheck={false}
        />
      )}
    </span>
  );
}

// Compact thumbs-up/down with count + own-reaction highlight. Shown in
// the ReleaseDetail header when the user is signed in; gracefully
// degrades to disabled+muted buttons otherwise. Reactions live on the
// release's replaceable address (kind:31237:pubkey:disco-vault:id) so
// ndisc.view and other web clients aggregate them identically.
function ReactionButtons({ releaseId }: { releaseId: number }) {
  const { forRelease, react, unreact, canReact, busy } = useReactions();
  const agg = forRelease(releaseId);
  const isBusy = busy === releaseId;
  const myUp = agg.mine != null;

  async function onUp() {
    if (!canReact || isBusy) return;
    if (myUp) await unreact(releaseId);
    else await react(releaseId, REACTION_UP);
  }
  async function onDown() {
    if (!canReact || isBusy) return;
    if (myUp) await unreact(releaseId);
    await react(releaseId, REACTION_DOWN);
  }

  return (
    <div className="inline-flex items-center gap-1 text-[11px]">
      <button
        onClick={onUp}
        disabled={!canReact || isBusy}
        title={
          !canReact
            ? "load a Nostr identity to react"
            : myUp
              ? "remove your reaction"
              : "upvote"
        }
        className={
          "inline-flex items-center gap-1 px-2 py-0.5 rounded " +
          "disabled:opacity-40 disabled:cursor-not-allowed " +
          (myUp
            ? "bg-nostr/15 text-nostr"
            : "text-muted hover:text-fg hover:bg-surface/40")
        }
      >
        {isBusy ? (
          <Loader2 size={11} className="animate-spin" />
        ) : (
          <ThumbsUp size={11} />
        )}
        {displayCount(agg.up)}
      </button>
      <button
        onClick={onDown}
        disabled={!canReact || isBusy}
        title={!canReact ? "load a Nostr identity to react" : "downvote"}
        className={
          "inline-flex items-center gap-1 px-2 py-0.5 rounded " +
          "disabled:opacity-40 disabled:cursor-not-allowed " +
          "text-muted hover:text-alert hover:bg-surface/40"
        }
      >
        <ThumbsDown size={11} />
        {displayCount(agg.down)}
      </button>
    </div>
  );
}

