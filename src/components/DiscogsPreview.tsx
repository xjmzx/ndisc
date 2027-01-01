// What a Discogs collection export would do, before it does it: the releases
// already here, the new ones, those that look like one under another edition,
// and the collection all of them are filed into.

import { useEffect, useState } from "react";
import { cn } from "../lib/cn";
import { TickBox } from "./TickBox";
import {
  listCollections,
  type Collection,
  type DiscogsImport,
  type DiscogsRow,
  type ScanDiscogsReport,
  type DiscogsChoice,
} from "../lib/tauri";

const MEDIA = ["both", "physical", "digital"] as const;

export interface DiscogsChoices {
  medium: (typeof MEDIA)[number];
  /** The collection to file into, by name; empty files nothing. */
  collection: string;
  /** Lock a collection made here. Null until chosen: see `discogsPlan`. */
  lock: boolean | null;
  rows: Record<number, DiscogsChoice>;
}

const n = (x: number) => x.toLocaleString();

/** What the choices come to: the counts, and what the import is told. */
export function discogsPlan(report: ScanDiscogsReport, c: DiscogsChoices) {
  const rows = report.rows.filter((r) => c.medium === "both" || r.medium === c.medium);
  const of = (s: DiscogsRow["status"]) => rows.filter((r) => r.status === s);
  const [similar, fresh] = [of("similar"), of("new")];
  // For one that looks like yours, using yours is the choice that is undone by
  // unfiling it.
  const choice = (r: DiscogsRow): DiscogsChoice =>
    c.rows[r.discogsId ?? 0] ?? (r.status === "similar" ? "have" : "new");
  const chosen = (x: DiscogsChoice) => [...similar, ...fresh].filter((r) => choice(r) === x);
  const here = [...of("have"), ...chosen("have")];
  const isNew = chosen("new");
  // A release owned twice is two rows, and one release.
  const adding = new Set(isNew.map((r, i) => r.discogsId ?? `row ${i}`)).size;
  const hereIds = new Set(here.flatMap((r) => r.matches.map((m) => m.id)));
  const published = new Set(
    here.flatMap((r) => r.matches.filter((m) => m.published).map((m) => m.id)),
  ).size;
  const collection = c.collection.trim();
  const filing = collection ? hereIds.size : 0;
  // A lock also stops a published release being republished.
  const lock = c.lock ?? published === 0;
  const options: DiscogsImport = {
    medium: c.medium === "both" ? undefined : c.medium,
    collection: collection || undefined,
    lockNew: lock,
    choices: Object.fromEntries(
      [...similar, ...fresh].filter((r) => r.discogsId != null).map((r) => [r.discogsId, choice(r)]),
    ),
  };
  const button = collection
    ? adding
      ? `Add ${n(adding)}, file ${n(adding + filing)}`
      : `File ${n(filing)} release${filing === 1 ? "" : "s"}`
    : `Add ${n(adding)} release${adding === 1 ? "" : "s"}`;
  return { have: of("have"), similar, choice, fresh, adding, filing, published, lock, options, button };
}

const CHOICES: { key: DiscogsChoice; label: string; title: string }[] = [
  { key: "have", label: "same", title: "It's the one you have: file that one" },
  { key: "new", label: "add", title: "Add it to the catalogue as a new release" },
  { key: "skip", label: "skip", title: "Leave this row out" },
];

export function DiscogsPreview({
  report,
  choices,
  onChange,
}: {
  report: ScanDiscogsReport;
  choices: DiscogsChoices;
  onChange: (c: DiscogsChoices) => void;
}) {
  const [collections, setCollections] = useState<Collection[]>([]);
  useEffect(() => {
    listCollections()
      .then(setCollections)
      .catch(() => setCollections([]));
  }, []);
  const plan = discogsPlan(report, choices);
  const pick = (r: DiscogsRow, x: DiscogsChoice) =>
    r.discogsId != null && onChange({ ...choices, rows: { ...choices.rows, [r.discogsId]: x } });
  const name = choices.collection.trim().toLowerCase();
  const existing = collections.find((c) => c.name.trim().toLowerCase() === name);

  return (
    <div className="mt-2 space-y-3 text-xs">
      <p className="text-fg/80">
        {n(report.totalRows)} in the export: {n(plan.have.length)} already here, {n(plan.fresh.length)} new
        {plan.similar.length > 0 && `, ${n(plan.similar.length)} to check`}.
      </p>

      <Pick
        label="take"
        options={MEDIA.map((m) => ({ key: m, label: m }))}
        value={choices.medium}
        onPick={(medium) => onChange({ ...choices, medium })}
      />

      {plan.similar.length > 0 && (
        <div>
          <p className="text-muted">You seem to have these already, as another edition or not linked to Discogs:</p>
          <ul className="mt-1 max-h-56 overflow-auto space-y-1">
            {plan.similar.map((r, i) => {
              const m = r.matches[0];
              return (
                <li key={`${r.discogsId}-${i}`} className="flex items-center gap-2 rounded-md bg-surface/40 px-2 py-1.5">
                  <div className="min-w-0 flex-1">
                    <p className="truncate" title={`${r.artist} — ${r.title}`}>
                      {r.artist} — {r.title}
                    </p>
                    <p className="truncate text-[11px] text-muted" title={`${r.format}\nHere: ${m.artist} — ${m.title}, ${m.format ?? m.medium}`}>
                      {r.format || r.medium} · here: {m.format ?? m.medium}
                      {m.discogsId == null && ", not linked"}
                    </p>
                  </div>
                  <Pick
                    options={CHOICES}
                    value={plan.choice(r)}
                    onPick={(x) => pick(r, x)}
                  />
                </li>
              );
            })}
          </ul>
        </div>
      )}

      {plan.fresh.length > 0 && (
        // A first import can have hundreds, all wanted: then it starts closed.
        <details open={plan.fresh.length <= 12}>
          <summary className="cursor-pointer text-muted">{n(plan.fresh.length)} new, added without files:</summary>
          <ul className="mt-1 max-h-56 overflow-auto space-y-1">
            {plan.fresh.map((r, i) => (
              <li key={`${r.discogsId}-${i}`} className="flex items-center gap-2 rounded-md bg-surface/40 px-2 py-1.5">
                <div className="min-w-0 flex-1">
                  <p className="truncate" title={`${r.artist} — ${r.title}`}>
                    {r.artist} — {r.title}
                  </p>
                  <p className="truncate text-[11px] text-muted" title={r.format}>
                    {r.format || r.medium}
                  </p>
                </div>
                {r.discogsId != null && (
                  <Pick options={CHOICES.filter((c) => c.key !== "have")} value={plan.choice(r)} onPick={(x) => pick(r, x)} />
                )}
              </li>
            ))}
          </ul>
        </details>
      )}

      <div className="space-y-1.5">
        <label className="flex items-center gap-2">
          <span className="text-muted">file into</span>
          <input
            value={choices.collection}
            onChange={(e) => onChange({ ...choices, collection: e.target.value })}
            list="discogs-collections"
            placeholder="no collection"
            className="min-w-0 flex-1 rounded-md bg-surface px-2 py-1 text-fg placeholder:text-muted outline-none
                       focus-visible:ring-1 focus-visible:ring-accent/60"
          />
          <datalist id="discogs-collections">
            {collections.map((c) => (
              <option key={c.id} value={c.name} />
            ))}
          </datalist>
        </label>
        {existing ? (
          existing.locked && (
            <p className="text-warn">
              {existing.name} is locked, so what is filed there can't be published
              {plan.published > 0 && ` or republished (${n(plan.published)} already are)`}.
            </p>
          )
        ) : name ? (
          <label className="flex items-start gap-2 cursor-pointer select-none text-fg/80">
            <TickBox
              checked={plan.lock}
              onChange={(lock) => onChange({ ...choices, lock })}
              ariaLabel="Lock the new collection"
            />
            <span>
              New collection, locked against publishing
              {plan.published > 0 && (
                <span className={cn("block", plan.lock ? "text-warn" : "text-muted")}>
                  {n(plan.published)} of these are published; a lock would stop you republishing them.
                </span>
              )}
            </span>
          </label>
        ) : null}
      </div>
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
