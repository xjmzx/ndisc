import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { genreSlots, type Release } from "../lib/tauri";
import { cn } from "../lib/cn";
import { genreDisplay } from "../lib/genre";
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
  // What you have and where it came from, at every density. The large grid
  // used to title itself with the name alone, which made it the one view with
  // no source information anywhere, tooltip included.
  const { have, source } = sourceSummary(r);
  const label = [name, have, source].join("\n");

  // Cover wall: artwork and the medium dot, nothing else. The medium goes in
  // this corner, not the source — glmps's `xs` and nview's CoverTile both put
  // a bare physical/digital dot here, so a lone dot top-left means the same
  // thing wherever you are in the suite.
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
          <IndicatorChip release={r} layout="grid-xs" />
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
  // Stored in house order by the backend, so they are read straight through.
  const genres = genreSlots(r).filter((g): g is string => !!g);
  return (
    <button
      type="button"
      onClick={() => onSelect(r)}
      title={label}
      className="group block w-full text-left rounded-lg border border-surface bg-panel
                 hover:border-accent/50 transition-colors overflow-hidden"
    >
      <div className="relative aspect-square bg-surface/40 grid place-items-center text-muted/50 text-xs">
        <IndicatorChip release={r} layout={layout} />
        {src ? (
          <img src={src} alt="" loading="lazy" onError={onError} className="w-full h-full object-cover" />
        ) : (
          <span className={cn("font-mono uppercase tracking-widest", sm && "text-[9px]")}>
            {physical ? "physical" : "digital"}
          </span>
        )}
      </div>
      <div className={sm ? "p-2 space-y-0.5" : "p-3 space-y-1"}>
        <GenreDots genres={genres} />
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

// The medium glyph: a ring, filled when the release is physical. 6 × 6 at
// r 2.2, the same drawing the readers use, so the mark is identical across the
// suite and only the token differs (ndisc has its own `medium` colour).
function MediumGlyph({ physical, size }: { physical: boolean; size: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 6 6" aria-hidden="true" className="shrink-0">
      <circle
        cx="3"
        cy="3"
        r="2.2"
        fill={physical ? "currentColor" : "none"}
        stroke="currentColor"
        strokeWidth="1"
      />
    </svg>
  );
}

// The cover overlay, at all three densities: medium glyph, the word where
// there is room for it, then the source dot — on ONE background.
//
// They were two chips side by side, which read as two separate marks about two
// separate things. One background is the house shape now, in ndisc and in the
// readers alike: the medium says what you have, the dot's colour says where it
// came from, and together they are one answer.
//
// The cover wall keeps the background too. Bare marks were the alternative,
// but a hollow ring on a pale cover is close to invisible — which is the whole
// job of the backdrop.
//
// Two deliberate departures from the readers, both of them information ndisc
// has and a reader cannot:
//   • they draw no dot at all when no platform is recognised; ndisc falls back
//     to grey, as its own list row does, because "no source" is worth seeing;
//   • ndisc fades the dot when a source gave only part of the digital copy.
//     `sourceLabel` is local-only and never published, so a reader has no way
//     to know either of these.
function IndicatorChip({
  release: r,
  layout,
}: {
  release: Release;
  layout: Exclude<ReleaseLayout, "list">;
}) {
  const physical = r.medium === "physical";
  const xs = layout === "grid-xs";
  // The cover wall's tiles are about two thirds the width of the small grid's,
  // so the marks step down with them rather than keeping their absolute size.
  const mark = xs ? 5 : 6;
  const color = releaseSourceColor(r);
  const { have, source } = sourceSummary(r);
  return (
    <span
      role="img"
      title={[physical ? "Physical release" : "Digital release", have, source].join("\n")}
      aria-label={[physical ? "physical release" : "digital release", have, source].join(", ")}
      className={cn(
        "absolute z-10 inline-flex items-center rounded border",
        "bg-panel/80 backdrop-blur-sm font-mono uppercase tracking-widest text-[9px]",
        physical ? "border-medium/40 text-medium" : "border-surface text-muted",
        xs ? "top-1 left-1 gap-0.5 px-1 py-0.5" : "top-1.5 left-1.5 gap-1 px-1.5 py-0.5",
      )}
    >
      <MediumGlyph physical={physical} size={mark} />
      {layout === "grid" && (physical ? "physical" : "digital")}
      {/* Its own colour, independent of the chip's medium tint. */}
      <span
        className={cn("inline-flex shrink-0", !color && "text-muted")}
        style={color ? { color } : undefined}
      >
        <Dot
          size={mark}
          shape={digitalCopy(r) === "partial" ? "partial" : "full"}
          className="block"
        />
      </span>
    </span>
  );
}

// Up to five genre dots — the readers' GenreDotChip in ndisc's tokens. One
// pill, one dot per filled slot, coloured by that slug's --c-g-* var. ndisc
// owns this data and was the only one of the four not showing it on a card.
function GenreDots({ genres }: { genres: string[] }) {
  if (genres.length === 0) return null;
  return (
    <span
      className="inline-flex items-center gap-px shrink-0 px-1.5 py-0.5 rounded-full
                 border border-fg/10 bg-black/40"
      title={genres.map(genreDisplay).join(" · ")}
    >
      {genres.map((g) => (
        <span
          key={g}
          aria-hidden="true"
          className="w-2 h-2 rounded-full ring-1 ring-fg/10"
          style={{ backgroundColor: `rgb(var(--c-g-${g}))` }}
        />
      ))}
    </span>
  );
}
