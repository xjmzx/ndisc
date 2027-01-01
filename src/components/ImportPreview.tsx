// What importing a Discogs or Apple Music collection would do, before it does
// it: the releases already here, the new ones, those that look like one that is
// here, and the collection all of them are filed into.

import { useEffect, useState } from "react";
import { cn } from "../lib/cn";
import { TickBox } from "./TickBox";
import {
  listCollections,
  type AppleImport,
  type CatalogueMatch,
  type Collection,
  type DiscogsImport,
  type ImportChoice,
  type ScanAppleReport,
  type ScanDiscogsReport,
} from "../lib/tauri";

export type ImportReport =
  | { kind: "discogs"; report: ScanDiscogsReport }
  | { kind: "apple"; report: ScanAppleReport };

/** Where an import files what it brings. */
export interface FileInto {
  /** The collection, by name; empty files nothing. */
  collection: string;
  /** Lock a collection made here. Null until chosen: see `locks`. */
  lock: boolean | null;
}

export interface ImportChoices extends FileInto {
  /** Which part of the export: one of `TAKE`. */
  take: string;
  rows: Record<string, ImportChoice>;
}

const SOURCE = {
  discogs: {
    collection: "Discogs",
    take: ["both", "physical", "digital"],
    similar: "You seem to have these already, as another edition or not linked to Discogs:",
    fresh: "new, added without files",
  },
  apple: {
    collection: "Apple Music",
    take: ["all albums", "full albums only"],
    similar: "You seem to have these already, under a slightly different title or as a record:",
    fresh: "new",
  },
} as const;

export function startChoices(kind: ImportReport["kind"]): ImportChoices {
  return { take: SOURCE[kind].take[0], collection: SOURCE[kind].collection, lock: null, rows: {} };
}

const n = (x: number) => x.toLocaleString();

interface Row {
  /** Null when the export gives nothing to tell it by: then it has no choice. */
  key: string | null;
  artist: string;
  title: string;
  detail: string;
  status: string;
  matches: CatalogueMatch[];
}

function rowsOf({ kind, report }: ImportReport, take: string): Row[] {
  if (kind === "discogs")
    return report.rows
      .filter((r) => take === "both" || r.medium === take)
      .map((r) => ({ ...r, key: r.discogsId == null ? null : String(r.discogsId), detail: r.format || r.medium }));
  return report.rows
    .filter((r) => r.full || take !== "full albums only")
    .map((r) => ({
      ...r,
      detail: r.full ? r.format : `${r.format}, ${n(r.held)} of ${r.trackTotal == null ? "?" : n(r.trackTotal)} tracks`,
    }));
}

/** A new collection is locked, unless that would stop a published release being
 *  republished. */
const locks = (into: FileInto, published: number) => into.lock ?? published === 0;

/** What the choices come to: the counts, and what the import is told. */
export function importPlan(scan: ImportReport, c: ImportChoices) {
  const rows = rowsOf(scan, c.take);
  const of = (s: string) => rows.filter((r) => r.status === s);
  const [have, similar, fresh] = [of("have"), of("similar"), of("new")];
  // For one that looks like yours, using yours is the choice that is undone by
  // unfiling it.
  const choice = (r: Row): ImportChoice => c.rows[r.key ?? ""] ?? (r.status === "similar" ? "have" : "new");
  const chosen = (x: ImportChoice) => [...similar, ...fresh].filter((r) => choice(r) === x);
  const here = [...have, ...chosen("have")].flatMap((r) => r.matches);
  // A release owned twice is two rows of a Discogs export, and one release.
  const adding = new Set(chosen("new").map((r, i) => r.key ?? i)).size;
  const published = new Set(here.filter((m) => m.published).map((m) => m.id)).size;
  const collection = c.collection.trim();
  const filing = collection ? new Set(here.map((m) => m.id)).size : 0;
  // Each import reads the part that is its own.
  const options: DiscogsImport & AppleImport = {
    medium: c.take === "physical" || c.take === "digital" ? c.take : undefined,
    fullOnly: c.take === "full albums only",
    collection: collection || undefined,
    lockNew: locks(c, published),
    choices: Object.fromEntries([...similar, ...fresh].filter((r) => r.key != null).map((r) => [r.key, choice(r)])),
  };
  const releases = (x: number) => `${n(x)} release${x === 1 ? "" : "s"}`;
  const button = !collection
    ? `Add ${releases(adding)}`
    : adding
      ? `Add ${n(adding)}, file ${n(adding + filing)}`
      : `File ${releases(filing)}`;
  return { rows, have, similar, fresh, choice, adding, filing, published, options, button };
}

const CHOICES: { key: ImportChoice; label: string; title: string }[] = [
  { key: "have", label: "same", title: "It's the one you have: file that one" },
  { key: "new", label: "add", title: "Add it to the catalogue as a new release" },
  { key: "skip", label: "skip", title: "Leave this one out" },
];

export function ImportPreview({
  scan,
  choices,
  onChange,
}: {
  scan: ImportReport;
  choices: ImportChoices;
  onChange: (c: ImportChoices) => void;
}) {
  const plan = importPlan(scan, choices);
  const words = SOURCE[scan.kind];
  const list = (rows: Row[], options: typeof CHOICES) => (
    <ul className="mt-1 max-h-56 overflow-auto space-y-1">
      {rows.map((r, i) => {
        const m = r.matches[0];
        const here = m && `${m.format ?? m.medium}${scan.kind === "discogs" && m.discogsId == null ? ", not linked" : ""}`;
        return (
          <li key={`${r.key}-${i}`} className="flex items-center gap-2 rounded-md bg-surface/40 px-2 py-1.5">
            <div className="min-w-0 flex-1">
              <p className="truncate" title={`${r.artist} — ${r.title}`}>
                {r.artist} — {r.title}
              </p>
              <p
                className="truncate text-[11px] text-muted"
                title={m ? `${r.detail}\nHere: ${m.artist} — ${m.title}, ${here}` : r.detail}
              >
                {r.detail}
                {m && ` · here: ${m.title === r.title ? "" : `${m.title}, `}${here}`}
              </p>
            </div>
            {r.key != null && (
              <Pick
                options={options}
                value={plan.choice(r)}
                onPick={(x) => onChange({ ...choices, rows: { ...choices.rows, [r.key!]: x } })}
              />
            )}
          </li>
        );
      })}
    </ul>
  );

  return (
    <div className="mt-2 space-y-3 text-xs">
      <div>
        <p className="text-fg/80">
          {n(plan.rows.length)} in the export: {n(plan.have.length)} already here, {n(plan.fresh.length)} new
          {plan.similar.length > 0 && `, ${n(plan.similar.length)} to check`}.
        </p>
        {scan.kind === "apple" && <AppleNotes report={scan.report} rows={plan.rows} />}
      </div>

      <Pick
        label="take"
        options={words.take.map((t) => ({ key: t as string, label: t }))}
        value={choices.take}
        onPick={(take) => onChange({ ...choices, take })}
      />

      {plan.similar.length > 0 && (
        <div>
          <p className="text-muted">{words.similar}</p>
          {list(plan.similar, CHOICES)}
        </div>
      )}

      {plan.fresh.length > 0 && (
        // A first import can have hundreds, all wanted: then it starts closed.
        <details open={plan.fresh.length <= 12}>
          <summary className="cursor-pointer text-muted">
            {n(plan.fresh.length)} {words.fresh}:
          </summary>
          {list(plan.fresh, CHOICES.slice(1))}
        </details>
      )}

      <FileIntoField
        value={choices}
        published={plan.published}
        onChange={(into) => onChange({ ...choices, ...into })}
      />
    </div>
  );
}

function AppleNotes({ report, rows }: { report: ScanAppleReport; rows: Row[] }) {
  const count = (s: string) => rows.filter((r) => r.status === s).length;
  const [folder, repeat, removed] = [count("folder"), count("repeat"), count("removed")];
  const offDisk = report.withPath - report.pathOnDisk;
  const notes = [
    report.skippedTracks > 0 && `${n(report.skippedTracks)} videos or tracks without an album`,
    folder > 0 && `${n(folder)} sharing a folder with another album`,
    repeat > 0 && `${n(repeat)} repeating another album, with no folder`,
    removed > 0 && `${n(removed)} whose folder you removed`,
  ].filter(Boolean);
  return (
    <p className="mt-1 text-[11px] text-muted">
      {n(report.tracks)} tracks.
      {notes.length > 0 && ` Left out: ${notes.join(", ")}.`}
      {offDisk > 0 && ` ${n(offDisk)} album folder${offDisk === 1 ? " isn't" : "s aren't"} on disk at the moment.`}
    </p>
  );
}

/** The collection an import files into, and the lock of one it makes. */
export function FileIntoField({
  value,
  published,
  onChange,
}: {
  value: FileInto;
  /** How many of the releases to file are published already. */
  published: number;
  onChange: (v: FileInto) => void;
}) {
  const [collections, setCollections] = useState<Collection[]>([]);
  useEffect(() => {
    listCollections()
      .then(setCollections)
      .catch(() => setCollections([]));
  }, []);
  const { collection, lock } = value;
  const name = collection.trim().toLowerCase();
  const existing = collections.find((c) => c.name.trim().toLowerCase() === name);
  const locked = locks(value, published);

  return (
    <div className="space-y-1.5 text-xs">
      <label className="flex items-center gap-2">
        <span className="text-muted">file into</span>
        <input
          value={collection}
          onChange={(e) => onChange({ collection: e.target.value, lock })}
          list="import-collections"
          placeholder="no collection"
          className="min-w-0 flex-1 rounded-md bg-surface px-2 py-1 text-fg placeholder:text-muted outline-none
                     focus-visible:ring-1 focus-visible:ring-accent/60"
        />
        <datalist id="import-collections">
          {collections.map((c) => (
            <option key={c.id} value={c.name} />
          ))}
        </datalist>
      </label>
      {existing ? (
        existing.locked && (
          <p className="text-warn">
            {existing.name} is locked, so what is filed there can't be published
            {published > 0 && ` or republished (${n(published)} already are)`}.
          </p>
        )
      ) : name ? (
        <label className="flex items-start gap-2 cursor-pointer select-none text-fg/80">
          <TickBox
            checked={locked}
            onChange={(v) => onChange({ collection, lock: v })}
            ariaLabel="Lock the new collection"
          />
          <span>
            New collection, locked against publishing
            <span className={cn("block", published > 0 && locked ? "text-warn" : "text-muted")}>
              {published > 0
                ? `${n(published)} of these are published; a lock would stop you republishing them.`
                : "You can unlock it later from the collections menu."}
            </span>
          </span>
        </label>
      ) : null}
    </div>
  );
}

function Pick<K extends string>({
  label,
  options,
  value,
  onPick,
}: {
  label?: string;
  options: readonly { key: K; label: string; title?: string }[];
  value: K;
  onPick: (k: K) => void;
}) {
  return (
    <div className="flex shrink-0 items-center gap-2">
      {label && <span className="text-muted">{label}</span>}
      <div className="flex overflow-hidden rounded-md border border-surface">
        {options.map((o) => (
          <button
            key={o.key}
            type="button"
            title={o.title}
            aria-pressed={value === o.key}
            onClick={() => onPick(o.key)}
            className={cn(
              "px-2 py-1 transition-colors",
              value === o.key ? "bg-accent text-bg font-semibold" : "bg-surface text-fg hover:bg-surfaceHover",
            )}
          >
            {o.label}
          </button>
        ))}
      </div>
    </div>
  );
}
