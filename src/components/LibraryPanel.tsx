import { useEffect, useState } from "react";
import { cn } from "../lib/cn";
import {
  CircleDashed,
  Disc,
  FileDown,
  FileMusic,
  Film,
  FolderInput,
  HardDrive,
  Library,
  Music,
  Play,
  RotateCcw,
  Unlink,
  Users,
  X,
  type LucideIcon,
} from "lucide-react";
import {
  open as openDialog,
  save as saveDialog,
} from "@tauri-apps/plugin-dialog";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Section } from "./Section";
import { ToolbarIconButton } from "./ToolbarIconButton";
import { TickBox } from "./TickBox";
import {
  exportMarkdown,
  getLibrarySummary,
  getStats,
  importDirectory,
  importAppleXml,
  importDiscogsCsv,
  scanAppleXml,
  scanDirectory,
  scanDiscogsCsv,
  type ImportProgress,
  type ScanAppleReport,
  type ImportSummary,
  type LibrarySummary,
  type ScanDiscogsReport,
  type ScanReport,
  type Stats,
} from "../lib/tauri";

type Phase = "idle" | "scanning" | "ready" | "importing" | "done";
type MediumFilter = "both" | "physical" | "digital";

type ScanResult =
  | { kind: "folder"; report: ScanReport }
  | { kind: "discogs"; report: ScanDiscogsReport }
  | { kind: "apple"; report: ScanAppleReport };

// The library import/export state, lifted out of the old LIBRARY panel so its
// stats and action buttons can live in the header toolbar. The multi-step
// import flow renders in a transient panel (LibraryFlowPanel) that only
// appears while `active` is true.
export interface LibraryController {
  stats: Stats | null;
  summary: LibrarySummary | null;
  phase: Phase;
  active: boolean;
  pickedPath: string | null;
  scan: ScanResult | null;
  progress: ImportProgress | null;
  last: ImportSummary | null;
  error: string | null;
  exportMsg: string | null;
  exporting: boolean;
  mediumFilter: MediumFilter;
  setMediumFilter: (m: MediumFilter) => void;
  // Apple import: only albums with every track bought.
  fullOnly: boolean;
  setFullOnly: (v: boolean) => void;
  pickFolder: () => Promise<void>;
  pickDiscogsCsv: () => Promise<void>;
  pickAppleXml: () => Promise<void>;
  runImport: () => Promise<void>;
  exportMarkdownFile: () => Promise<void>;
  reset: () => void;
}

export function useLibrary(
  reloadKey: number,
  onImported: () => void,
  /** The open collection: the header's counts and the export narrow to it. */
  scopeId?: number,
): LibraryController {
  // --- Stats ----------------------------------------------------------------
  const [stats, setStats] = useState<Stats | null>(null);
  const [summary, setSummary] = useState<LibrarySummary | null>(null);
  useEffect(() => {
    getStats(scopeId)
      .then(setStats)
      .catch(() => setStats(null));
    // Richer readout (tracks/incomplete/videos/orphaned + last-scanned) for
    // the header. Refetched on every reloadKey bump, so a reconcile that ends
    // with reload() immediately updates the "last scanned" line.
    getLibrarySummary(scopeId)
      .then(setSummary)
      .catch(() => setSummary(null));
  }, [reloadKey, scopeId]);

  // --- Import ---------------------------------------------------------------
  const [phase, setPhase] = useState<Phase>("idle");
  const [pickedPath, setPickedPath] = useState<string | null>(null);
  const [scan, setScan] = useState<ScanResult | null>(null);
  const [progress, setProgress] = useState<ImportProgress | null>(null);
  const [last, setLast] = useState<ImportSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Discogs-only: which media to import from the CSV.
  const [mediumFilter, setMediumFilter] = useState<MediumFilter>("both");
  const [fullOnly, setFullOnly] = useState(false);

  // --- Export ---------------------------------------------------------------
  const [exporting, setExporting] = useState(false);
  const [exportMsg, setExportMsg] = useState<string | null>(null);

  // The export result is a one-liner — clear it (and let the transient panel
  // unmount) a few seconds after it lands.
  useEffect(() => {
    if (!exportMsg) return;
    const t = window.setTimeout(() => setExportMsg(null), 6000);
    return () => window.clearTimeout(t);
  }, [exportMsg]);

  function reset() {
    setPhase("idle");
    setPickedPath(null);
    setScan(null);
    setProgress(null);
    setLast(null);
    setError(null);
    setExportMsg(null);
    setMediumFilter("both");
    setFullOnly(false);
  }

  async function exportMarkdownFile() {
    setExportMsg(null);
    const stamp = new Date().toISOString().slice(0, 10).replace(/-/g, "");
    let picked: string | null;
    try {
      const result = await saveDialog({
        title: "Export library as markdown",
        defaultPath: `ndisc-${stamp}.md`,
        filters: [{ name: "Markdown", extensions: ["md"] }],
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setExportMsg(`error: ${e}`);
      return;
    }
    if (!picked) return;
    setExporting(true);
    try {
      const count = await exportMarkdown(picked, { collectionId: scopeId });
      setExportMsg(`exported ${count} release${count === 1 ? "" : "s"}`);
    } catch (e) {
      setExportMsg(`error: ${e}`);
    } finally {
      setExporting(false);
    }
  }

  async function pickFolder() {
    setError(null);
    let picked: string | null;
    try {
      const result = await openDialog({
        directory: true,
        multiple: false,
        title: "Select your music library folder",
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setError(String(e));
      return;
    }
    if (!picked) return;
    setPickedPath(picked);
    setLast(null);
    setProgress(null);
    setPhase("scanning");
    try {
      const report = await scanDirectory(picked);
      setScan({ kind: "folder", report });
      setPhase("ready");
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  async function pickDiscogsCsv() {
    setError(null);
    let picked: string | null;
    try {
      const result = await openDialog({
        multiple: false,
        title: "Select your Discogs collection CSV export",
        filters: [{ name: "Discogs CSV", extensions: ["csv"] }],
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setError(String(e));
      return;
    }
    if (!picked) return;
    setPickedPath(picked);
    setLast(null);
    setProgress(null);
    setPhase("scanning");
    try {
      const report = await scanDiscogsCsv(picked);
      setScan({ kind: "discogs", report });
      setPhase("ready");
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  async function pickAppleXml() {
    setError(null);
    let picked: string | null;
    try {
      const result = await openDialog({
        multiple: false,
        title: "Select your Apple Music library XML (File → Library → Export Library)",
        filters: [{ name: "Apple Music library XML", extensions: ["xml"] }],
      });
      picked = typeof result === "string" ? result : null;
    } catch (e) {
      setError(String(e));
      return;
    }
    if (!picked) return;
    setPickedPath(picked);
    setLast(null);
    setProgress(null);
    setPhase("scanning");
    try {
      const report = await scanAppleXml(picked);
      setScan({ kind: "apple", report });
      setPhase("ready");
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  async function runImport() {
    if (!pickedPath || !scan) return;
    setError(null);
    setLast(null);
    setPhase("importing");

    const totalGuess =
      scan.kind === "folder"
        ? scan.report.totalDirs
        : scan.kind === "apple"
          ? scan.report.albums
          : scan.report.totalRows;
    setProgress({ current: 0, total: totalGuess, currentDir: "" });

    const unlisteners: UnlistenFn[] = [];
    try {
      unlisteners.push(
        await listen<number>("import:started", (e) => {
          setProgress((p) => ({
            current: p?.current ?? 0,
            total: e.payload,
            currentDir: p?.currentDir ?? "",
          }));
        }),
      );
      unlisteners.push(
        await listen<ImportProgress>("import:progress", (e) => {
          setProgress(e.payload);
        }),
      );

      const summary =
        scan.kind === "folder"
          ? await importDirectory(pickedPath)
          : scan.kind === "apple"
            ? await importAppleXml(pickedPath, fullOnly)
            : await importDiscogsCsv(
              pickedPath,
              mediumFilter === "both" ? undefined : mediumFilter,
            );
      setLast(summary);
      setPhase("done");
      onImported();
    } catch (e) {
      setError(String(e));
      setPhase("ready");
    } finally {
      unlisteners.forEach((f) => f());
    }
  }

  const active = phase !== "idle" || exportMsg != null || error != null;

  return {
    stats,
    summary,
    phase,
    active,
    pickedPath,
    scan,
    progress,
    last,
    error,
    exportMsg,
    exporting,
    mediumFilter,
    setMediumFilter,
    fullOnly,
    setFullOnly,
    pickFolder,
    pickDiscogsCsv,
    pickAppleXml,
    runImport,
    exportMarkdownFile,
    reset,
  };
}

// --- Header pieces ----------------------------------------------------------

// The four headline counts, shown as chips in the header. Values keep the
// accent colour.
// Compact "N ago" for the last-scanned marker. Anything under a minute reads
// "just now"; days cap the resolution (a stale library is stale enough).
export function fmtAgo(unixSeconds: number): string {
  const secs = Math.max(0, Math.floor(Date.now() / 1000 - unixSeconds));
  if (secs < 60) return "just now";
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ago`;
}

export function LibraryStats({
  stats,
  summary,
}: {
  stats: Stats | null;
  summary?: LibrarySummary | null;
}) {
  if (!stats) return null;
  // One background across every stat (a segmented bar), not eight separate
  // pills: adjacent pills each paid a doubled padding boundary plus a gap
  // between them, which is where the horizontal space was going. Segments are
  // divided by a hairline instead, and each value reserves a fixed width (`w`
  // ch, right-aligned) so a count growing from 9 to 9,999 never reflows the bar
  // — the endpoints stay put beside the title and the import button.
  // Icons instead of word-labels reclaim the most width; the full name lives in
  // the segment's tooltip. A 2px divider in the page-bg colour (not a faint
  // hairline) makes the grooves between segments actually read.
  return (
    <div
      className="inline-flex items-stretch rounded-md bg-surface text-xs
                 overflow-hidden divide-x-2 divide-bg"
    >
      <Stat icon={Library} label="Total" value={stats.total} w={5} />
      <Stat icon={Disc} label="Physical" value={stats.physical} w={5} />
      <Stat icon={HardDrive} label="Digital" value={stats.digital} w={5} />
      <Stat icon={Users} label="Artists" value={stats.uniqueArtists} w={5} />
      {/* Library-summary counts share the same shell — same kind of fact (a
          count of the library), so they read as one bar. "scanned N ago" is NOT
          here: it moved to the footer, being passive status rather than a count,
          and the first thing to truncate. */}
      {summary && (
        <>
          <Stat icon={Music} label="Tracks" value={summary.tracks} w={6} />
          {summary.videos > 0 && (
            <Stat icon={Film} label="Video" value={summary.videos} w={3} />
          )}
          {summary.incomplete > 0 && (
            <Stat
              icon={CircleDashed}
              label="Incomplete"
              value={summary.incomplete}
              w={3}
            />
          )}
          {summary.orphaned > 0 && (
            // Amber for a handful; red once it hits double digits — a single
            // comparison, no percentage tier (a ratio is more complexity than
            // a personal library of stable size warrants).
            <Stat
              icon={Unlink}
              label="Orphaned"
              value={summary.orphaned}
              w={2}
              tone={summary.orphaned >= 10 ? "alert" : "warn"}
            />
          )}
        </>
      )}
    </div>
  );
}

function Stat({
  icon: Icon,
  label,
  value,
  w,
  tone = "accent",
}: {
  icon: LucideIcon;
  /** Full name — shown on hover, since the face is now icon-only. */
  label: string;
  value: number;
  /** Reserved value width in `ch`, sized to the stat's realistic max, so the
   *  segment doesn't resize as the number grows. */
  w: number;
  // `warn` (amber) / `alert` (red) for counts that mean something is wrong —
  // same shell, so the bar still reads as one family.
  tone?: "accent" | "warn" | "alert";
}) {
  const color =
    tone === "alert" ? "text-alert" : tone === "warn" ? "text-warn" : "text-accent";
  return (
    <span
      title={`${label}: ${value.toLocaleString()}`}
      className="flex items-center gap-1.5 px-2 py-1.5 whitespace-nowrap"
    >
      <Icon
        size={13}
        className={cn("shrink-0", tone === "accent" ? "text-muted" : color)}
      />
      <span
        className={cn("font-mono tabular-nums text-right", color)}
        style={{ minWidth: `${w}ch` }}
      >
        {value.toLocaleString()}
      </span>
    </span>
  );
}

// The library action group for the header toolbar.
export function LibraryToolbar({ lib }: { lib: LibraryController }) {
  return (
    <div className="inline-flex items-center gap-1">
      <ToolbarIconButton
        title="Import a local music folder"
        onClick={lib.pickFolder}
      >
        <FolderInput size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        title="Import a Discogs collection CSV"
        onClick={lib.pickDiscogsCsv}
      >
        <Disc size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        title="Import an Apple Music library XML"
        onClick={lib.pickAppleXml}
      >
        <FileMusic size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        title={lib.exporting ? "exporting…" : "Export library as markdown"}
        onClick={lib.exportMarkdownFile}
        disabled={lib.exporting}
      >
        <FileDown size={14} />
      </ToolbarIconButton>
    </div>
  );
}

// --- Transient flow panel ---------------------------------------------------

// Shown in the left column only while an import is mid-flight (or an export
// result / error is pending). Hosts the scan → confirm → progress → done flow.
export function LibraryFlowPanel({ lib }: { lib: LibraryController }) {
  const { phase, pickedPath, scan, progress, last, error, exportMsg } = lib;

  // How many rows the Import button will actually take in, given the Discogs
  // medium filter.
  const discogsImportCount =
    scan?.kind === "discogs"
      ? lib.mediumFilter === "physical"
        ? scan.report.physical
        : lib.mediumFilter === "digital"
          ? scan.report.digital
          : scan.report.totalRows
      : 0;

  // Apple: new albums only, narrowed to complete ones when asked.
  const appleImportCount =
    scan?.kind === "apple"
      ? scan.report.newFull + (lib.fullOnly ? 0 : scan.report.newPartial)
      : 0;
  const importCount =
    scan?.kind === "folder"
      ? scan.report.totalDirs
      : scan?.kind === "apple"
        ? appleImportCount
        : discogsImportCount;

  return (
    <Section
      title="Library"
      icon={<Library size={16} />}
      right={
        phase !== "importing" ? (
          <button
            type="button"
            onClick={lib.reset}
            title="Dismiss"
            aria-label="Dismiss"
            className="text-muted hover:text-alert transition-colors p-1
                       rounded-md hover:bg-surface"
          >
            <X size={14} />
          </button>
        ) : undefined
      }
    >
      {phase === "idle" && (exportMsg || error) && (
        <div className="text-xs">
          {exportMsg && (
            <div
              className={
                exportMsg.startsWith("error") ? "text-alert" : "text-ok"
              }
            >
              {exportMsg}
            </div>
          )}
          {error && <div className="text-alert">{error}</div>}
        </div>
      )}

      {phase === "scanning" && (
        <div className="text-xs text-muted">
          scanning <span className="font-mono text-fg/80">{pickedPath}</span>…
        </div>
      )}

      {phase === "ready" && scan && (
        <>
          <div className="text-[10px] font-mono text-muted break-all">
            {pickedPath}
          </div>
          {scan.kind === "folder" ? (
            <div className="mt-2 grid grid-cols-3 gap-2 text-xs">
              <ScanStat label="folders" value={scan.report.totalDirs.toLocaleString()} />
              <ScanStat label="files" value={scan.report.totalFiles.toLocaleString()} />
              <ScanStat label="size" value={formatBytes(scan.report.totalBytes)} />
            </div>
          ) : scan.kind === "apple" ? (
            <>
              <div className="mt-2 grid grid-cols-4 gap-2 text-xs">
                <ScanStat label="albums" value={scan.report.albums.toLocaleString()} />
                <ScanStat label="in catalogue" value={scan.report.existing.toLocaleString()} tone="muted" />
                <ScanStat label="new full" value={scan.report.newFull.toLocaleString()} tone="ok" />
                <ScanStat label="new partial" value={scan.report.newPartial.toLocaleString()} tone="ok" />
              </div>
              <div className="mt-1 text-[10px] text-muted">
                {scan.report.tracks.toLocaleString()} tracks
                {scan.report.skippedTracks > 0 &&
                  ` · ${scan.report.skippedTracks.toLocaleString()} videos or tracks without an album left out`}
                {" · "}
                {scan.report.withPath.toLocaleString()} of{" "}
                {scan.report.albums.toLocaleString()} carry a file path
                {scan.report.withPath > scan.report.pathOnDisk &&
                  ` · ${(scan.report.withPath - scan.report.pathOnDisk).toLocaleString()} of those folders are not on disk`}
                {scan.report.existing > 0 &&
                  ` · ${scan.report.existing.toLocaleString()} already in the catalogue`}
                {scan.report.folderTaken > 0 &&
                  ` · ${scan.report.folderTaken.toLocaleString()} ${
                    scan.report.folderTaken === 1 ? "shares" : "share"
                  } a folder with an album taken first`}
                {scan.report.duplicate > 0 &&
                  ` · ${scan.report.duplicate.toLocaleString()} with no folder ${
                    scan.report.duplicate === 1 ? "repeats" : "repeat"
                  } another album`}
              </div>
              <label className="mt-2 inline-flex items-center gap-2 text-xs text-fg/80 cursor-pointer select-none">
                <TickBox
                  checked={lib.fullOnly}
                  onChange={lib.setFullOnly}
                  ariaLabel="Full albums only"
                />
                Full albums only
              </label>
            </>
          ) : (
            <>
              <div className="mt-2 grid grid-cols-4 gap-2 text-xs">
                <ScanStat label="rows" value={scan.report.totalRows.toLocaleString()} />
                <ScanStat label="physical" value={scan.report.physical.toLocaleString()} tone="ok" />
                <ScanStat label="digital" value={scan.report.digital.toLocaleString()} tone="ok" />
                <ScanStat label="w/ cond" value={scan.report.withCondition.toLocaleString()} tone="muted" />
              </div>
              <div className="mt-2 flex items-center gap-2">
                <span className="text-[10px] uppercase tracking-wide text-muted">
                  import
                </span>
                <div className="flex rounded-md overflow-hidden border border-surface">
                  {(["both", "physical", "digital"] as const).map((m) => (
                    <button
                      key={m}
                      onClick={() => lib.setMediumFilter(m)}
                      className={
                        "px-2.5 py-1 text-xs capitalize transition-colors " +
                        (lib.mediumFilter === m
                          ? "bg-accent text-bg font-semibold"
                          : "bg-surface text-fg hover:bg-surfaceHover")
                      }
                    >
                      {m}
                    </button>
                  ))}
                </div>
              </div>
            </>
          )}
          <div className="mt-3 flex gap-2">
            <button
              onClick={lib.runImport}
              disabled={scan.kind !== "folder" && importCount === 0}
              className="px-4 py-2 rounded-md bg-accent text-bg font-semibold
                         hover:opacity-90 disabled:opacity-50
                         disabled:cursor-not-allowed flex items-center gap-2
                         text-xs"
            >
              <Play size={14} /> Import{" "}
              {importCount.toLocaleString()}{" "}
              {scan.kind === "discogs" ? "rows" : "releases"}
            </button>
            <button
              onClick={lib.reset}
              className="px-3 py-2 rounded-md bg-surface hover:bg-surfaceHover
                         text-fg flex items-center gap-1.5 text-xs"
            >
              <RotateCcw size={12} /> cancel
            </button>
          </div>
          {error && <div className="mt-2 text-alert text-xs">{error}</div>}
        </>
      )}

      {phase === "importing" && progress && (
        <>
          <div className="text-[10px] font-mono text-muted break-all">
            {pickedPath}
          </div>
          <ProgressBar current={progress.current} total={progress.total || 1} />
          <div className="mt-1 flex justify-between text-[10px] text-muted">
            <span className="font-mono">
              {progress.current.toLocaleString()} /{" "}
              {progress.total.toLocaleString()}
            </span>
            <span className="font-mono">
              {pct(progress.current, progress.total || 1)}%
            </span>
          </div>
          <div className="mt-1 text-[10px] font-mono text-fg/70 truncate">
            {progress.currentDir}
          </div>
        </>
      )}

      {phase === "done" && last && (
        <>
          <div className="text-[10px] font-mono text-muted break-all">
            {pickedPath}
          </div>
          <div
            className={cn(
              "mt-2 grid gap-2 text-xs",
              last.ignored > 0 ? "grid-cols-4" : "grid-cols-3",
            )}
          >
            <ScanStat label="scanned" value={last.scanned.toLocaleString()} />
            <ScanStat label="imported" value={last.imported.toLocaleString()} tone="ok" />
            <ScanStat label="skipped" value={last.skipped.toLocaleString()} tone="muted" />
            {last.ignored > 0 && (
              <ScanStat label="ignored" value={last.ignored.toLocaleString()} tone="muted" />
            )}
          </div>
          {last.errors.length > 0 && (
            <details className="mt-2">
              <summary className="text-warn cursor-pointer text-xs">
                {last.errors.length} warning
                {last.errors.length === 1 ? "" : "s"}
              </summary>
              <ul className="mt-1 max-h-32 overflow-auto font-mono text-[10px]
                             text-alert/90 space-y-0.5">
                {last.errors.map((err, i) => (
                  <li key={i} className="break-all">
                    {err}
                  </li>
                ))}
              </ul>
            </details>
          )}
          <button
            onClick={lib.reset}
            className="mt-3 px-3 py-1.5 rounded-md bg-surface hover:bg-surfaceHover
                       text-fg flex items-center gap-1.5 text-xs"
          >
            <FolderInput size={12} /> import another source
          </button>
        </>
      )}
    </Section>
  );
}

function ProgressBar({ current, total }: { current: number; total: number }) {
  const ratio = total > 0 ? Math.min(1, current / total) : 0;
  return (
    <div className="mt-2 h-2 rounded-full bg-surface overflow-hidden">
      <div
        className="h-full bg-accent transition-[width] duration-150"
        style={{ width: `${ratio * 100}%` }}
      />
    </div>
  );
}

function ScanStat({
  label,
  value,
  tone,
}: {
  label: string;
  value: string;
  tone?: "ok" | "muted";
}) {
  const valueCls =
    tone === "ok" ? "text-ok" : tone === "muted" ? "text-muted" : "text-fg";
  return (
    <div className="rounded-md bg-surface/50 px-2 py-1.5">
      <div className="text-[10px] uppercase tracking-wide text-muted">
        {label}
      </div>
      <div className={`font-mono text-sm ${valueCls}`}>{value}</div>
    </div>
  );
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : v >= 10 ? 1 : 2)} ${units[i]}`;
}

function pct(current: number, total: number): string {
  if (total <= 0) return "0";
  return ((current / total) * 100).toFixed(current === total ? 0 : 1);
}
