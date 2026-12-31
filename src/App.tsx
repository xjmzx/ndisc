import { useEffect, useMemo, useRef, useState } from "react";
import { exportCoverMarks, syncSourcePalette } from "./lib/coverMarks";
import { useSourceMetaVersion } from "./hooks/useSourceMeta";
import {
  RotateCw,
  FolderOpen,
  FilePlus,
  Lock,
  LogOut,
  LineChart,
  Table2,
  Radio,
  Home,
  Tag,
} from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import {
  ask,
  open as openDialog,
  save as saveDialog,
} from "@tauri-apps/plugin-dialog";
import { SimplePool, nip19 } from "nostr-tools";
import { cn } from "./lib/cn";
import { ReleaseList, type FilterContext } from "./components/ReleaseList";
import { ReleaseDetail } from "./components/ReleaseDetail";
import { AddReleaseForm } from "./components/AddReleaseForm";
import { LabelPanel, type LabelEntry } from "./components/LabelPanel";
import { LabelviewPanel } from "./components/LabelviewPanel";
import { StatsView } from "./components/StatsView";
import { BatchEditView } from "./components/BatchEditView";
import { CurrentView } from "./components/CurrentView";
import { ReviewOverlay } from "./components/ReviewOverlay";
import { VersionChip } from "./components/VersionChip";
import { CollectionScope } from "./components/CollectionScope";
import { ScopeContext, useScopeState } from "./lib/collections";
import { ReviewProvider } from "./lib/review";
import { UndoToast, type UndoToastState } from "./components/UndoToast";
import { clearStaleBundleUrls } from "./lib/labelSeed";
import {
  useLibrary,
  LibraryStats,
  LibraryToolbar,
  LibraryFlowPanel,
  fmtAgo,
} from "./components/LibraryPanel";
import { ToolbarIconButton } from "./components/ToolbarIconButton";
import {
  useDiscogsEnrich,
  EnrichToolbarButton,
  DiscogsEnrichPanel,
} from "./components/DiscogsEnrichPanel";
import {
  NostrPanel,
  describeFilter,
  isFilterActive,
  type ProfileMeta,
} from "./components/NostrPanel";
import { ReactionsProvider } from "./hooks/useReactions";
import {
  LAYOUT_STORAGE_KEY,
  readLayout,
  type ReleaseLayout,
} from "./components/ViewToggle";
import type { FeedbackTone } from "./components/FeedbackArea";
import {
  clearKeypair,
  getNpub,
  getRelease,
  loadLabelsDb,
  saveLabelsDb,
  keyringBackend,
  initDb,
  recountTracks,
  setDbPath as setDbPathCmd,
  wholeMixes,
  type Release,
} from "./lib/tauri";


// Where the labels lived until 0.8.0. Read once per database, by the first
// load_labels, and otherwise left alone as a backup; never written now.
const LABELS_STORAGE_KEY = "ndisc.labels";

function loadStoredLabels(): LabelEntry[] {
  try {
    const raw = localStorage.getItem(LABELS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const valid = parsed.filter(
      (e): e is LabelEntry =>
        e &&
        typeof e === "object" &&
        typeof e.name === "string" &&
        typeof e.imageUrl === "string" &&
        (e.siteUrl === undefined || typeof e.siteUrl === "string"),
    );
    return clearStaleBundleUrls(valid);
  } catch {
    return [];
  }
}

const THEME_STORAGE_KEY = "ndisc.theme";
// Collapse the release-detail / add-release card to its header strip so the
// Nostr + Label panels grow up to fill the right column. Shared suite gesture
// (cf. ndisc.smpl / ndisc.tree flank collapse). Persisted.
/** Monochrome is the default: chrome greyscale, meaning keeps its colour. */
type Theme = "fizx" | "upleb" | "mono";

function loadTheme(): Theme {
  try {
    // Default = mono. An existing choice is respected; only a fresh install
    // lands here.
    const v = localStorage.getItem(THEME_STORAGE_KEY);
    return v === "upleb" || v === "fizx" ? v : "mono";
  } catch {
    return "fizx";
  }
}

const DB_FILTERS = [{ name: "SQLite", extensions: ["db", "sqlite"] }];

// relay.nfunc.xyz is the suite's only default relay since relay.fizx.uk went
// with the fizx box (2026-11-05).
const DEFAULT_RELAYS = ["wss://relay.nfunc.xyz"];

// Minimum relays required for ndisc to publish/read meaningfully. If the
// saved relay list ever falls below this on startup (user cleared it,
// persisted state corrupted), top up from DEFAULT_RELAYS so even a totally
// empty saved state recovers to something functional on next launch.
// The public pair that used to sit here (nos.lol + primal) does not keep the
// catalogue: on 2026-10-02 both held nothing older than two days for this key.
const MIN_RELAYS = 1;
const RELAY_FALLBACKS = DEFAULT_RELAYS.slice(-MIN_RELAYS);

function ensureMinRelays(relays: string[]): string[] {
  if (relays.length >= MIN_RELAYS) return relays;
  const out = [...relays];
  for (const r of RELAY_FALLBACKS) {
    if (out.length >= MIN_RELAYS) break;
    if (!out.includes(r)) out.push(r);
  }
  return out;
}

const RELAYS_STORAGE_KEY = "ndisc.relays";
// Blossom servers that hold cover images, in order: the first is the primary
// (the URL a release publishes), the rest are mirrors. Empty by default — a
// Blossom server only accepts uploads from keys it knows, so there is no
// sensible shared default the way there is for a relay.
const BLOSSOM_STORAGE_KEY = "ndisc.blossomServers";
const LEGACY_RELAYS_STORAGE_KEY = "disco-vault.relays";

// One-shot relay migration for saved lists. Each retired relay is replaced by
// relay.nfunc.xyz, keeping its position, and duplicates are dropped:
// - relay.fizx.uk: the host is gone (2026-11-05), so it fails at DNS;
// - relay.damus.io: rate-limits batch publish (an older swap sent it to fizx).
// Idempotent: once rewritten nothing matches. The saved list is re-persisted
// by the effect that writes RELAYS_STORAGE_KEY.
const RETIRED_RELAYS = ["wss://relay.fizx.uk", "wss://relay.damus.io"];
function migrateRetiredRelays(relays: string[]): string[] {
  const replacement = "wss://relay.nfunc.xyz";
  const bare = (r: string) => r.trim().replace(/\/+$/, "");
  const out: string[] = [];
  for (const r of relays) {
    const next = RETIRED_RELAYS.includes(bare(r)) ? replacement : r;
    if (!out.some((o) => bare(o) === bare(next))) out.push(next);
  }
  return out;
}

export default function App() {
  const [selected, setSelected] = useState<Release | null>(null);
  // The publishing strip's current error, shown with its filter line in the
  // feedback area of whichever Home card is open.
  const [stripError, setStripError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  // Keep cover-marks.json (for nplay's Home grid) in step with the catalogue:
  // after every reload and every source-colour edit, once things settle.
  // Best-effort; the file is only rewritten when a mark changed.
  const sourceMetaVersion = useSourceMetaVersion();
  useEffect(() => {
    const t = window.setTimeout(() => {
      exportCoverMarks().catch(() => {});
      // The colours the published `acquired` tags carry.
      syncSourcePalette().catch(() => {});
    }, 1500);
    return () => window.clearTimeout(t);
  }, [reloadKey, sourceMetaVersion]);
  const [dbPath, setDbPath] = useState<string | null>(null);
  const [dbError, setDbError] = useState<string | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [npub, setNpub] = useState<string | null>(null);
  // Which store this build actually compiled in — reported by Rust so the
  // footer cannot name a keychain that is not there.
  const [keyringStore, setKeyringStore] = useState<string>("…");
  const [profile, setProfile] = useState<ProfileMeta | null>(null);
  // The label library, from the database (load_labels). Empty until the
  // database is open; `labelsReady` keeps an early edit from saving over it.
  const [labels, setLabelsState] = useState<LabelEntry[]>([]);
  const labelsReady = useRef(false);
  const [theme, setTheme] = useState<Theme>(loadTheme);

  // Apply + persist the colour theme: fizx.uk (default) or upleb.uk.
  useEffect(() => {
    const root = document.documentElement.classList;
    root.toggle("theme-upleb", theme === "upleb");
    root.toggle("theme-mono", theme === "mono");
    try {
      localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      /* ignore */
    }
  }, [theme]);

  function setLabels(next: LabelEntry[]) {
    setLabelsState(next);
    if (!labelsReady.current) return;
    saveLabelsDb(next).catch((e) => setDbError(`Labels not saved: ${e}`));
  }

  // Read the labels from the open database: at start, and after switching
  // database. The first read of a database takes the old localStorage list
  // in (load_labels does that once). The one-shot URL clean-up
  // (clearStaleBundleUrls) is applied and saved if it changed anything. No
  // first-run seeding: a fresh install starts with no labels.
  async function loadLabelsFromDb() {
    labelsReady.current = false;
    try {
      const r = await loadLabelsDb(loadStoredLabels());
      const loaded: LabelEntry[] = r.labels.map((l) => ({
        name: l.name,
        imageUrl: l.imageUrl,
        ...(l.siteUrl ? { siteUrl: l.siteUrl } : {}),
        ...(l.artFile ? { artFile: l.artFile } : {}),
        ...(l.parent ? { parent: l.parent } : {}),
      }));
      const cleaned = clearStaleBundleUrls(loaded);
      setLabelsState(cleaned);
      labelsReady.current = true;
      if (cleaned !== loaded) await saveLabelsDb(cleaned);
    } catch (e) {
      setDbError(`Labels not loaded: ${e}`);
    }
  }

  // Wipe every stored label after a confirm. The branded carousel cards
  // aren't stored labels, so the panel still has something to show.
  async function clearAllLabels() {
    const n = labels.length;
    if (n === 0) return;
    const yes = await ask(
      `Remove all ${n} label${n === 1 ? "" : "s"}? This can't be undone.`,
      {
        title: "Clear labels",
        kind: "warning",
        okLabel: "Remove all",
        cancelLabel: "Cancel",
      },
    );
    if (yes) setLabels([]);
  }

  // Lifted Label-form state so Labelview can prefill it from a different panel.
  const [labelFormOpen, setLabelFormOpen] = useState(false);
  const [labelFormName, setLabelFormName] = useState("");
  const [labelFormUrl, setLabelFormUrl] = useState("");
  const [labelFormSite, setLabelFormSite] = useState("");

  function promptAddLabel(
    name: string,
    existingUrl: string,
    existingSite: string,
  ) {
    setLabelFormName(name);
    setLabelFormUrl(existingUrl);
    setLabelFormSite(existingSite);
    setLabelFormOpen(true);
  }

  // From a release: show a label (e.g. a sublabel's parent) in the Labels view.
  function openLabelInLabels(name: string) {
    const k = name.trim().toLowerCase();
    const entry = labels.find((l) => l.name.trim().toLowerCase() === k);
    promptAddLabel(entry?.name ?? name, entry?.imageUrl ?? "", entry?.siteUrl ?? "");
    setView("labels");
  }

  // Undo toast — generic, used by destructive actions like delete-release.
  const [toast, setToast] = useState<UndoToastState | null>(null);
  function showUndoToast(message: string, undo: () => void | Promise<void>) {
    setToast({ key: Date.now(), message, undo });
  }
  const [relays, setRelays] = useState<string[]>(() => {
    // Read current key first, fall back to the legacy key, then to defaults.
    for (const key of [RELAYS_STORAGE_KEY, LEGACY_RELAYS_STORAGE_KEY]) {
      try {
        const raw = localStorage.getItem(key);
        if (!raw) continue;
        const parsed = JSON.parse(raw);
        if (
          Array.isArray(parsed) &&
          parsed.every((s) => typeof s === "string")
        ) {
          // Migrate the legacy key to the new one and drop it.
          if (key === LEGACY_RELAYS_STORAGE_KEY) {
            try {
              localStorage.setItem(RELAYS_STORAGE_KEY, raw);
              localStorage.removeItem(LEGACY_RELAYS_STORAGE_KEY);
            } catch {
              /* ignore */
            }
          }
          return ensureMinRelays(migrateRetiredRelays(parsed));
        }
      } catch {
        /* try next key */
      }
    }
    return DEFAULT_RELAYS;
  });

  const [blossomServers, setBlossomServers] = useState<string[]>(() => {
    try {
      const parsed = JSON.parse(localStorage.getItem(BLOSSOM_STORAGE_KEY) ?? "[]");
      if (Array.isArray(parsed) && parsed.every((s) => typeof s === "string")) {
        return parsed;
      }
    } catch {
      /* fall through to none */
    }
    return [];
  });

  // Label art that "Mirror covers" should copy along with the covers.
  const labelImageUrls = useMemo(
    () => labels.map((l) => l.imageUrl).filter((u) => u.startsWith("http")),
    [labels],
  );

  const [filterContext, setFilterContext] = useState<FilterContext>({
    query: "",
    medium: null,
    publishStateFilter: null,
    labelFilter: null,
    genreFilter: null,
    videoFilter: null,
    coverLinkFilter: null,
    sourceFilter: null,
    sourceLinkFilter: null,
    collection: null,
    count: 0,
    visibleIds: [],
  });
  // The filter line in the feedback area matches the list's publish-state
  // dots: stale amber, retracted red; anything else the strip's purple.
  const filterTone: FeedbackTone =
    filterContext.publishStateFilter === "stale"
      ? "warn"
      : filterContext.publishStateFilter === "retracted"
        ? "alert"
        : "nostr";

  // Top-level view switch. Stats replaces the 3-panel library grid; the top
  // nav (title, library stats chip, toolbar) persists across views. Phase 3
  // wires the LineChart toolbar button to flip this state.
  const [view, setView] = useState<
    "library" | "stats" | "table" | "labels" | "current"
  >("library");
  // Home layout: the list + editor, or one of three full-width cover grids.
  // Remembered between launches.
  const [layout, setLayoutState] = useState<ReleaseLayout>(readLayout);
  const setLayout = (l: ReleaseLayout) => {
    setLayoutState(l);
    try {
      localStorage.setItem(LAYOUT_STORAGE_KEY, l);
    } catch {
      /* not remembered, still applied */
    }
  };
  const gridLayout = layout !== "list";
  // Relays & servers window — opened from the publishing strip on Home or the
  // release list's ⋮ menu.
  const [relaysOpen, setRelaysOpen] = useState(false);

  useEffect(() => {
    initDb()
      .then((p) => {
        setDbPath(p);
        void loadLabelsFromDb();
      })
      .catch((e) => setDbError(String(e)));
    getVersion()
      .then(setAppVersion)
      .catch(() => setAppVersion(null));
    getNpub()
      .then((p) => setNpub(p ?? null))
      .catch(() => setNpub(null));
    keyringBackend()
      .then(setKeyringStore)
      .catch(() => setKeyringStore("unknown"));
  }, []);

  useEffect(() => {
    if (!npub || relays.length === 0) return;
    let cancelled = false;
    (async () => {
      try {
        const decoded = nip19.decode(npub);
        if (decoded.type !== "npub") return;
        const hex = decoded.data as string;
        const pool = new SimplePool();
        const event = await pool.get(relays, { kinds: [0], authors: [hex] });
        pool.close(relays);
        if (cancelled || !event) return;
        try {
          setProfile(JSON.parse(event.content) as ProfileMeta);
        } catch {
          /* malformed metadata, ignore */
        }
      } catch {
        /* best-effort fetch, ignore */
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [npub, relays]);

  // Re-read from the keychain rather than trusting what the write returned.
  // A keyring build with no backend for the platform accepts the write, reports
  // success and stores nothing — which is what let the footer say "nsec stored
  // in keychain" on macOS while every command needing the key answered "no
  // Nostr identity stored". get_npub goes through load_nsec, so a value from it
  // has survived a round trip; `next` has not.
  async function onIdentityChanged(next: string | null) {
    if (!next) {
      setNpub(null);
      setProfile(null);
      return;
    }
    const stored = await getNpub().catch(() => null);
    setNpub(stored ?? null);
    if (!stored) setProfile(null);
  }

  async function onForgetIdentity() {
    const ok = await ask(
      "Forget Nostr identity? The nsec will be deleted from the OS keychain.",
      { title: "Forget identity", kind: "warning" },
    );
    if (!ok) return;
    try {
      await clearKeypair();
      onIdentityChanged(null);
    } catch (e) {
      console.error("clearKeypair failed", e);
    }
  }

  useEffect(() => {
    try {
      localStorage.setItem(RELAYS_STORAGE_KEY, JSON.stringify(relays));
    } catch {
      /* ignore */
    }
  }, [relays]);

  useEffect(() => {
    try {
      localStorage.setItem(BLOSSOM_STORAGE_KEY, JSON.stringify(blossomServers));
    } catch {
      /* ignore */
    }
  }, [blossomServers]);

  function reload() {
    setReloadKey((k) => k + 1);
    setSelected(null);
  }

  // Mixes held in one file, or one per side, for the track dots in the list and the detail card.
  // Re-read from the folders with the list; a failure just means no marks.
  const [mixes, setMixes] = useState<Record<number, number>>({});
  useEffect(() => {
    let alive = true;
    wholeMixes()
      .then((m) => {
        if (alive) setMixes(m);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  // One-time leaf-count backfill — fill track_count from each folder-backed
  // release that hasn't been counted yet, then refresh so the leaf meters
  // appear. Cheap on later launches (only unknown counts are walked).
  useEffect(() => {
    recountTracks()
      .then((n) => {
        if (n > 0) reload();
      })
      .catch(() => {
        /* unreadable folders / no DB yet — leave counts as-is, retry next launch */
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Library stats + import/export controller. Its toolbar + stat chips live
  // in the header; the import flow renders transiently in the left column.
  // The open collection — a scope above the views (lib/collections.tsx).
  const scope = useScopeState(reloadKey, dbPath);
  const lib = useLibrary(reloadKey, reload, scope.scopeId);
  const enrich = useDiscogsEnrich(reload);

  function handleReleaseChanged(updated: Release) {
    setSelected(updated);
    setReloadKey((k) => k + 1);
  }

  // Selecting a release ends any label-editing session, so the LABEL panel
  // follows the release instead of staying on the picked label.
  // Clicking the release that's already selected deselects it — back to the
  // Add release card.
  function selectRelease(release: Release) {
    if (selected?.id === release.id) {
      setSelected(null);
      return;
    }
    setSelected(release);
    setLabelFormOpen(false);
  }

  async function switchDbTo(newPath: string) {
    setDbError(null);
    try {
      const updated = await setDbPathCmd(newPath);
      setDbPath(updated);
      await loadLabelsFromDb();
      reload();
    } catch (e) {
      setDbError(String(e));
    }
  }

  async function onOpenDb() {
    const picked = await openDialog({
      multiple: false,
      filters: DB_FILTERS,
      title: "Open database",
    });
    if (typeof picked === "string") await switchDbTo(picked);
  }

  async function onNewDb() {
    const picked = await saveDialog({
      filters: DB_FILTERS,
      title: "Create new database",
      defaultPath: "discography.db",
    });
    if (typeof picked === "string") await switchDbTo(picked);
  }

  return (
    <ReactionsProvider npub={npub}>
    <ReviewProvider labels={labels} blossomServers={blossomServers}>
    <ScopeContext.Provider value={scope}>
    <div className="min-h-screen lg:h-screen lg:overflow-hidden flex flex-col
                    pt-6 px-6 pb-2 max-w-[1500px] mx-auto">
      {/* Suite top-bar grammar (SUITE.md § Top-bar grammar): rounded panel
          card, three-column grid [identity | focal module | controls].
          Columns are `auto | minmax(0,1fr) | auto`, NOT `1fr auto 1fr`: the
          identity + controls zones must always show in full, so they are
          content-sized, and the centre stats bar is the flexible track that
          yields (and clips its least-important trailing stats) when the header
          is tighter than all three zones want. A symmetric `1fr auto 1fr`
          splits slack evenly and starves the heavy controls zone, which then
          overflows leftward over the centre. */}
      <header className="mb-4 shrink-0 rounded-lg bg-panel shadow-md px-4 py-3
                         grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-4">
        {/* LEFT — identity: theme-cycling wordmark + version chip. */}
        <div className="flex items-center gap-3 shrink-0 min-w-0">
          <button
            type="button"
            onClick={() => setTheme((t) => (t === "fizx" ? "upleb" : t === "upleb" ? "mono" : "fizx"))}
            title={
              theme === "fizx"
                ? "Theme: fizx.uk — click to switch to upleb.uk"
                : theme === "upleb"
                  ? "Theme: upleb.uk — click to switch to monochrome"
                  : "Theme: monochrome — click to switch to fizx.uk"
            }
            aria-label="Switch colour theme"
            className="text-2xl font-bold text-accent tracking-tight
                       leading-none shrink-0 cursor-pointer transition-opacity
                       hover:opacity-70"
          >
            <span className="text-accent">n</span><span className="text-mauve">disc</span>
          </button>
          {/* Version chip — belongs in the header left group per the suite
              grammar (the footer carries stack + machine values only). The
              three-column grid gives the centre stats their own track, so the
              chip no longer competes with them for a squeezed flex row the way
              it did before. */}
          {/* Shows major.minor.patch (suffix in the tooltip) and carries the
              notify-only update check — see components/VersionChip.tsx. */}
          {appVersion && <VersionChip version={appVersion} />}
          {/* The one app-scoped affordance the identity group may carry: which
              collection you are in. A scope, so it sits above the views. */}
          {dbPath && (
            <CollectionScope
              listIds={view === "library" ? filterContext.visibleIds : null}
              onChanged={() => setReloadKey((k) => k + 1)}
            />
          )}
        </div>

        {/* CENTRE — the focal module: library stats readout. `min-w-0` lets the
            auto track shrink under a tight header, and `overflow-hidden` keeps
            the inline-flex stat bar clipped INSIDE its track rather than
            spilling over the right controls (the grid centre lost the old
            flex-1 centre's squeeze-absorbing behaviour). `justify-start` clips
            from the right — the least-important trailing stats — instead of
            eating into the leading Total/Physical counts. */}
        <div className="hidden lg:flex items-center justify-start min-w-0 overflow-hidden">
          <LibraryStats stats={lib.stats} summary={lib.summary} />
        </div>

        {/* RIGHT — controls: app-work (library | db) | view-switch (always
            last). Pinned to the right of the 1fr track. */}
        <div className="flex items-center gap-2 shrink-0 min-w-0 justify-self-end">
          {/* library group — import local / discogs, enrich, export markdown */}
          <LibraryToolbar lib={lib} />
          <EnrichToolbarButton enrich={enrich} />

          {/* db group — auburn, set apart from the mauve library/nostr groups */}
          <span className="w-px h-6 bg-surface shrink-0" aria-hidden="true" />
          {dbError ? (
            <span className="text-alert font-mono text-xs break-all max-w-xs truncate">
              {dbError}
            </span>
          ) : dbPath ? (
            <div className="inline-flex items-center gap-1">
              <ToolbarIconButton tone="auburn" title="Refresh" onClick={reload}>
                <RotateCw size={14} />
              </ToolbarIconButton>
              <ToolbarIconButton
                tone="auburn"
                title="Open existing database…"
                onClick={onOpenDb}
              >
                <FolderOpen size={14} />
              </ToolbarIconButton>
              <ToolbarIconButton
                tone="auburn"
                title="Create new database…"
                onClick={onNewDb}
              >
                <FilePlus size={14} />
              </ToolbarIconButton>
            </div>
          ) : (
            <span className="text-xs text-muted">initialising…</span>
          )}

          {/* Nostr identity lives in the footer only (2026-11-17) — it was
              crowding the controls zone at narrow widths. */}

          {/* view-switch group — digital (cyan) cluster, distinct from
              mauve/auburn. Home/discography first, then the alt views; the
              active view is always lit so there's a clear way back. */}
          <span className="w-px h-6 bg-surface shrink-0" aria-hidden="true" />
          <ToolbarIconButton
            tone="digital"
            pressed={view === "library"}
            title={
              view === "library"
                ? "Discography (current view)"
                : "Home — back to discography"
            }
            onClick={() => setView("library")}
          >
            <Home size={14} />
          </ToolbarIconButton>
          <ToolbarIconButton
            tone="digital"
            pressed={view === "stats"}
            title="Library stats"
            onClick={() => setView("stats")}
          >
            <LineChart size={14} />
          </ToolbarIconButton>
          <ToolbarIconButton
            tone="digital"
            pressed={view === "table"}
            title="Batch-edit metadata table"
            onClick={() => setView("table")}
          >
            <Table2 size={14} />
          </ToolbarIconButton>
          <ToolbarIconButton
            tone="digital"
            pressed={view === "labels"}
            title="Labels — the label list and label art"
            onClick={() => setView("labels")}
          >
            <Tag size={14} />
          </ToolbarIconButton>
          <ToolbarIconButton
            tone="digital"
            pressed={view === "current"}
            title="Current — the feed-note channel"
            onClick={() => setView("current")}
          >
            <Radio size={14} />
          </ToolbarIconButton>
        </div>
      </header>

      {view === "library" ? (
        <div
          className={cn(
            "grid grid-cols-1 gap-2 items-stretch lg:flex-1 lg:min-h-0",
            // A cover grid takes the whole width; the editor column returns
            // with the list layout.
            !gridLayout && "lg:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)]",
          )}
        >
          <div className="flex flex-col gap-2 min-w-0 lg:min-h-0">
            {lib.active && <LibraryFlowPanel lib={lib} />}
            {enrich.active && <DiscogsEnrichPanel enrich={enrich} />}
            <ReleaseList
              mixes={mixes}
              reloadKey={reloadKey}
              onLibraryChanged={() => setReloadKey((k) => k + 1)}
              selected={selected}
              onSelect={selectRelease}
              onFilterChange={setFilterContext}
              relays={relays}
              blossomServers={blossomServers}
              labelImageUrls={labelImageUrls}
              layout={layout}
              onLayoutChange={setLayout}
            />
          </div>
          {!gridLayout && (
          <div
            className={cn(
              "flex flex-col gap-2 lg:min-h-0 lg:overflow-y-auto [scrollbar-gutter:stable]",
              // The card grows to fill the column, so the publishing strip
              // sits at the bottom, level with the release list. A card taller
              // than the window just makes the column scroll.
            )}
          >
            {selected ? (
              <ReleaseDetail
                release={selected}
                mixFiles={selected.id != null ? mixes[selected.id] : undefined}
                relays={relays}
                blossomServers={blossomServers}
                onDeleted={reload}
                onChanged={handleReleaseChanged}
                showUndoToast={showUndoToast}
                className="lg:flex-1 lg:shrink-0"
                onNew={() => setSelected(null)}
                filterNote={
                  isFilterActive(filterContext)
                    ? describeFilter(filterContext)
                    : null
                }
                filterTone={filterTone}
                stripError={stripError}
                labels={labels}
                onOpenLabel={openLabelInLabels}
              />
            ) : (
              <AddReleaseForm
                onAdded={reload}
                className="lg:flex-1 lg:shrink-0"
                filterNote={
                  isFilterActive(filterContext)
                    ? describeFilter(filterContext)
                    : null
                }
                filterTone={filterTone}
                stripError={stripError}
              />
            )}
            {/* Publishing strip, one row: it acts on the release list's
                current filter, so it stays on Home beside the list. Relays and
                Blossom servers open in their own window from here. */}
            <div>
              <NostrPanel
                relays={relays}
                setRelays={setRelays}
                blossomServers={blossomServers}
                setBlossomServers={setBlossomServers}
                filterContext={filterContext}
                npub={npub}
                onIdentityChanged={onIdentityChanged}
                keyringStore={keyringStore}
                relaysOpen={relaysOpen}
                setRelaysOpen={setRelaysOpen}
                onFeedback={setStripError}
              />
            </div>
          </div>
          )}
        </div>
      ) : view === "stats" ? (
        <div className="lg:flex-1 lg:min-h-0 lg:overflow-y-auto [scrollbar-gutter:stable]">
          <StatsView reloadKey={reloadKey} />
        </div>
      ) : view === "labels" ? (
        // The label list takes three fifths: two columns of names need the
        // width more than the label editor (a square image over three fields).
        <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]
                        gap-2 items-stretch lg:flex-1 lg:min-h-0">
              <LabelviewPanel
                labels={labels}
                setLabels={setLabels}
                reloadKey={reloadKey}
                onPick={promptAddLabel}
                blossomServers={blossomServers}
                fill
              />
              <LabelPanel
                labels={labels}
                setLabels={setLabels}
                selected={selected}
                onClearAll={clearAllLabels}
                relays={relays}
                blossomServers={blossomServers}
                formOpen={labelFormOpen}
                setFormOpen={setLabelFormOpen}
                formName={labelFormName}
                setFormName={setLabelFormName}
                formUrl={labelFormUrl}
                setFormUrl={setLabelFormUrl}
                formSite={labelFormSite}
                setFormSite={setLabelFormSite}
                roomy
                onRenamed={reload}
              />
        </div>
      ) : view === "table" ? (
        <div className="lg:flex-1 lg:min-h-0">
          <BatchEditView reloadKey={reloadKey} relays={relays} />
        </div>
      ) : (
        <div className="lg:flex-1 lg:min-h-0">
          <CurrentView
            npub={npub}
            relays={relays}
            blossomServers={blossomServers}
            reloadKey={reloadKey}
          />
        </div>
      )}

      {/* Three columns: version + stack left, identity centred, db path right —
          justify-between buffers each from the next.

          ONE colour rule across the whole footer, so it reads as a single
          quiet band rather than four competing tones: prose and labels are
          `muted` (inherited from the footer), and every machine value —
          version, npub, db path — is `font-mono text-mauve`. Nothing here uses
          text-fg or a slashed opacity; if it is a value it is mono-mauve, and
          if it is not, it is muted. */}
      <footer className="mt-4 shrink-0 flex flex-wrap items-center justify-between
                          gap-x-8 gap-y-1 text-xs text-muted">
        <span className="inline-flex items-center gap-2 min-w-0">
          {/* Version moved to the header chip (suite top-bar grammar); the
              footer now carries only the stack line + machine values. */}
          <span className="truncate">
            stack: Tauri 2 · React · TypeScript · Tailwind · SQLite
          </span>
        </span>
        {/* Nostr identity — the only place it shows (moved out of the header
            2026-11-17). NIP-05 when the profile has one, else the display
            name; then the short npub; then where the nsec lives; then forget.
            The display name is dropped when a NIP-05 exists — it usually
            repeats the NIP-05's local part. */}
        {npub && (
          <span className="inline-flex items-center gap-2 min-w-0">
            {profile?.nip05 ? (
              <span
                className="font-mono text-mauve truncate max-w-[16rem]"
                title={`NIP-05: ${profile.nip05}`}
              >
                {profile.nip05}
              </span>
            ) : (profile?.display_name || profile?.name) ? (
              <span className="truncate">
                {profile?.display_name || profile?.name}
              </span>
            ) : null}
            <span className="font-mono text-mauve shrink-0" title={npub}>
              {npub.slice(0, 12)}…{npub.slice(-6)}
            </span>
            <span
              className="inline-flex items-center gap-1 shrink-0"
              title={`nsec stored in ${keyringStore}`}
            >
              <Lock size={11} />
              <span>{keyringStore}</span>
            </span>
            <button
              type="button"
              onClick={onForgetIdentity}
              title="Forget identity — deletes the nsec from the OS keychain"
              aria-label="Forget identity"
              className="shrink-0 p-1 -my-1 rounded text-muted transition-colors
                         hover:text-mauve hover:bg-surface cursor-pointer"
            >
              <LogOut size={12} />
            </button>
          </span>
        )}
        {(dbPath || lib.summary?.lastScannedAt != null) && (
          <span className="inline-flex items-center gap-1.5 min-w-0">
            {dbPath && (
              <>
                <span className="shrink-0">db</span>
                <span
                  className="font-mono text-mauve truncate max-w-[40rem]"
                  title={dbPath}
                >
                  {dbPath}
                </span>
              </>
            )}
            {lib.summary?.lastScannedAt != null && (
              <span
                className="shrink-0"
                title="last time the library folder was scanned for changes"
              >
                · scanned{" "}
                <span className="font-mono text-mauve">
                  {fmtAgo(lib.summary.lastScannedAt)}
                </span>
              </span>
            )}
          </span>
        )}
      </footer>

      <UndoToast toast={toast} onDismiss={() => setToast(null)} />
      <ReviewOverlay
        labels={labels}
        setLabels={setLabels}
        onPickLabel={(name, url, site) => {
          setView("labels");
          promptAddLabel(name, url, site);
        }}
        onOpenRelease={async (id) => {
          const r = await getRelease(id);
          if (!r) return;
          setView("library");
          setSelected(r);
          setLabelFormOpen(false);
        }}
      />
    </div>
    </ScopeContext.Provider>
    </ReviewProvider>
    </ReactionsProvider>
  );
}

