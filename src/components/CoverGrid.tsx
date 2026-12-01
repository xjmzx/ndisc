import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import type { Release } from "../lib/tauri";
import { cn } from "../lib/cn";
import { digitalCopy, releaseSourceColor, sourceSummary } from "../lib/source";
import { Dot } from "./SourceDot";
import type { GridSort, ReleaseLayout } from "./ViewToggle";
import { YearCell, YearGrid } from "./YearCell";

// Home's cover grid: glmps's three grid densities (`grid` / `grid-sm` /
// `grid-xs`) over the list's own filtered `items`, so search and every filter
// apply unchanged. Paging is nview's: 60 tiles, then 60 more each time the
// sentinel nears the bottom of the scroll box.
//
// Sorting by year happens here, on a copy: the list, its index rail and
// `visibleIds` all keep the query's artist order.
const PAGE_SIZE = 60;

const COLS: Record<Exclude<ReleaseLayout, "list">, string> = {
  grid: "[--gap:0.75rem] grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 2xl:grid-cols-5",
  "grid-sm":
    "[--gap:0.5rem] grid-cols-3 sm:grid-cols-4 md:grid-cols-5 lg:grid-cols-6 2xl:grid-cols-8",
  "grid-xs":
    "[--gap:0.375rem] grid-cols-4 sm:grid-cols-6 md:grid-cols-8 lg:grid-cols-10 2xl:grid-cols-12",
};

const yearOf = (r: Release): number | null => r.year || null;

const collator = new Intl.Collator(undefined, { sensitivity: "base" });

// Newest year first and no year last; within a year, by artist then title.
// nplay's Home sorts the same way.
function byYear(a: Release, b: Release): number {
  return (
    (yearOf(b) ?? 0) - (yearOf(a) ?? 0) ||
    collator.compare(a.artist, b.artist) ||
    collator.compare(a.title, b.title)
  );
}

export function CoverGrid({
  items: listItems,
  layout,
  sort,
  onSelect,
}: {
  items: Release[];
  layout: Exclude<ReleaseLayout, "list">;
  sort: GridSort;
  onSelect: (r: Release) => void;
}) {
  const items = useMemo(
    () => (sort === "year" ? [...listItems].sort(byYear) : listItems),
    [listItems, sort],
  );
  // Over every release, not just the tiles paged in so far.
  const yearCounts = useMemo(() => {
    const n = new Map<number | null, number>();
    for (const r of items) n.set(yearOf(r), (n.get(yearOf(r)) ?? 0) + 1);
    return n;
  }, [items]);
  // An object, so every reset and every load is a new value, even when the
  // count ends up the same. A reset and a load can land in one update (120 to
  // 60 and back to 120), and the observer below must still restart after it:
  // it only reports a change, so one left watching a sentinel that stays in
  // range would never load again.
  const [page, setPage] = useState({ shown: PAGE_SIZE });
  const boxRef = useRef<HTMLDivElement>(null);
  const sentinelRef = useRef<HTMLDivElement>(null);

  // A new result set (search, filter, reload, sort) starts again at the top.
  useEffect(() => {
    setPage({ shown: PAGE_SIZE });
    boxRef.current?.scrollTo({ top: 0 });
  }, [items]);

  const paged = items.slice(0, page.shown);
  const hasMore = items.length > paged.length;

  useEffect(() => {
    const el = sentinelRef.current;
    if (!hasMore || !el) return;
    const io = new IntersectionObserver(
      (entries) => {
        if (entries[0]?.isIntersecting)
          setPage((p) => ({ shown: p.shown + PAGE_SIZE }));
      },
      { root: boxRef.current, rootMargin: "400px 0px" },
    );
    io.observe(el);
    return () => io.disconnect();
    // Re-key on page so a sentinel still in view keeps filling.
  }, [hasMore, page]);

  return (
    <div
      ref={boxRef}
      className="h-full overflow-auto rounded-md bg-bg/50 p-2 [scrollbar-gutter:stable]"
    >
      {items.length === 0 ? (
        <p className="px-1 py-3 text-muted text-xs">No releases match.</p>
      ) : (
        <YearGrid className={COLS[layout]}>
          {paged.map((r, i) => {
            const year = yearOf(r);
            const starts =
              sort === "year" && (i === 0 || yearOf(paged[i - 1]) !== year);
            return (
              <YearCell
                key={r.id ?? `${r.artist}-${r.title}`}
                label={starts ? { year, count: yearCounts.get(year) ?? 0 } : undefined}
              >
                <Tile release={r} layout={layout} onSelect={onSelect} />
              </YearCell>
            );
          })}
        </YearGrid>
      )}
      {hasMore ? (
        <div ref={sentinelRef} className="py-4 text-center font-mono text-[10px] text-muted tabular-nums">
          {paged.length.toLocaleString()} / {items.length.toLocaleString()}
        </div>
      ) : (
        paged.length > 0 && (
          <div className="py-4 text-center font-mono text-[10px] text-muted tabular-nums">
            that’s everything · {items.length.toLocaleString()}{" "}
            {items.length === 1 ? "release" : "releases"}
          </div>
        )
      )}
    </div>
  );
}

// Local file first (no network), then the published URL.
function useCover(r: Release): [string | null, () => void] {
  const local = r.coverArtPath?.trim() ? convertFileSrc(r.coverArtPath.trim()) : null;
  const web = r.coverArtUrl?.trim() || null;
  const [src, setSrc] = useState<string | null>(local ?? web);
  useEffect(() => setSrc(local ?? web), [local, web]);
  const onError = () => setSrc((s) => (s === local && web ? web : null));
  return [src, onError];
}

function Tile({
  release: r,
  layout,
  onSelect,
}: {
  release: Release;
  layout: Exclude<ReleaseLayout, "list">;
  onSelect: (r: Release) => void;
}) {
  const [src, onError] = useCover(r);
  const physical = r.medium === "physical";
  const name = `${r.artist} – ${r.title}`;
  // The large grid spells out the medium. The smaller two have no room for
  // the word, so their chip shows the source, and the tooltip says the rest.
  const { have, source } = sourceSummary(r);
  const label = layout === "grid" ? name : [name, have, source].join("\n");

  // Cover wall: artwork and the source chip, nothing else.
  if (layout === "grid-xs") {
    return (
      <button
        type="button"
        onClick={() => onSelect(r)}
        title={label}
        className="group block w-full rounded-md border border-surface bg-panel
                   hover:border-accent/50 transition-colors overflow-hidden"
      >
        <div className="relative aspect-square bg-surface/40 grid place-items-center text-muted/50">
          <SourceChip release={r} size={7} className="top-1 left-1 p-[3px]" />
          {src ? (
            <img src={src} alt="" loading="lazy" onError={onError} className="w-full h-full object-cover" />
          ) : (
            <span className="font-mono text-[8px] uppercase tracking-widest">
              {physical ? "phys" : "digi"}
            </span>
          )}
        </div>
      </button>
    );
  }

  const sm = layout === "grid-sm";
  const facets = [r.year, r.format, r.label, r.country].filter(Boolean).join(" · ");
  return (
    <button
      type="button"
      onClick={() => onSelect(r)}
      title={label}
      className="group block w-full text-left rounded-lg border border-surface bg-panel
                 hover:border-accent/50 transition-colors overflow-hidden"
    >
      <div className="relative aspect-square bg-surface/40 grid place-items-center text-muted/50 text-xs">
        {sm ? (
          <SourceChip release={r} size={8} className="top-1.5 left-1.5 p-1" />
        ) : (
          <span
            className={cn(
              "absolute top-1.5 left-1.5 z-10 inline-flex items-center gap-1 rounded border",
              "bg-panel/80 backdrop-blur-sm font-mono uppercase tracking-widest",
              "text-[9px] px-1.5 py-0.5",
              physical ? "border-medium/40 text-medium" : "border-surface text-muted",
            )}
          >
            <svg width="6" height="6" viewBox="0 0 6 6" aria-hidden="true" className="shrink-0">
              <circle
                cx="3"
                cy="3"
                r="2.2"
                fill={physical ? "currentColor" : "none"}
                stroke="currentColor"
                strokeWidth="1"
              />
            </svg>
            {physical ? "physical" : "digital"}
          </span>
        )}
        {src ? (
          <img src={src} alt="" loading="lazy" onError={onError} className="w-full h-full object-cover" />
        ) : (
          <span className={cn("font-mono uppercase tracking-widest", sm && "text-[9px]")}>
            {physical ? "physical" : "digital"}
          </span>
        )}
      </div>
      <div className={sm ? "p-2 space-y-0.5" : "p-3 space-y-1"}>
        <div className="uppercase tracking-wider text-accent/70 truncate text-[10px]">{r.artist}</div>
        <div
          className={cn(
            "font-medium text-fg group-hover:text-accent transition-colors",
            sm ? "text-[10px] leading-tight line-clamp-1" : "text-sm leading-snug line-clamp-2",
          )}
        >
          {r.title}
        </div>
        {facets && (
          <div className={cn("text-muted truncate", sm ? "text-[10px]" : "text-[11px]")}>{facets}</div>
        )}
      </div>
    </button>
  );
}

// The small grids' source mark: the list's source dot (same colour, same
// partial fade, grey without a source colour) on a flat dark chip, so it reads
// on any artwork.
function SourceChip({
  release: r,
  size,
  className,
}: {
  release: Release;
  size: number;
  className?: string;
}) {
  const color = releaseSourceColor(r);
  return (
    <span
      aria-hidden="true"
      className={cn(
        "absolute z-10 rounded bg-panel/85",
        !color && "text-muted",
        className,
      )}
      style={color ? { color } : undefined}
    >
      <Dot
        size={size}
        shape={digitalCopy(r) === "partial" ? "partial" : "full"}
        className="block"
      />
    </span>
  );
}
