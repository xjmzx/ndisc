import type { CSSProperties, ReactNode } from "react";
import { cn } from "../lib/cn";

// A year-ordered cover grid where the years follow on from each other instead
// of each starting a row. Vendored: identical in ndisc and nplay.
//
// Each cell spans two of the grid's rows, a label line over the cover, and
// takes both heights from the grid (subgrid). So a row where a year starts
// grows by one label line with its covers still level, and any other row's
// label line is empty and takes no height. The grid has no row gap of its own,
// or it would open between label and cover: the space is padding on each cell.

/** The grid. `className` sets its columns, and its spacing as `[--gap:…]`. */
export function YearGrid({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    // The clip ends a year's line at the edge of the row.
    <ul className={cn("grid gap-x-[var(--gap)] overflow-x-clip", className)}>
      {children}
    </ul>
  );
}

export function YearCell({
  label,
  children,
}: {
  /** Set on a year's first cover only. A null year reads "No year". */
  label?: { year: number | null; count: number };
  children: ReactNode;
}) {
  return (
    <li className="grid row-span-2 grid-rows-subgrid grid-cols-[minmax(0,1fr)] min-w-0 pb-[var(--gap)]">
      {label && (
        <div
          className="row-start-1 flex items-center gap-1.5 pt-0.5 pb-1
                     leading-tight whitespace-nowrap tabular-nums"
          title={`${label.year ?? "No year"}: ${label.count.toLocaleString()} ${
            label.count === 1 ? "release" : "releases"
          }`}
        >
          <span className="pl-0.5 text-xs font-semibold text-accent">
            {label.year ?? "No year"}
          </span>
          <span className="rounded bg-fg/20 px-1 py-px text-[10px] text-fg">
            {label.count.toLocaleString()}
          </span>
          {/* A faint line over the year's covers on this row. The negative
              margin lets it grow past its own cell by one cell and gap (100%
              is the cell's width) for each of the year's other covers. So it
              stops where the next year starts, or is clipped at the row's end. */}
          <span
            aria-hidden="true"
            className="flex-1 h-px bg-fg/10 pointer-events-none
                       mr-[calc(var(--others)*-1*(100%+var(--gap)))]"
            style={{ "--others": label.count - 1 } as CSSProperties}
          />
        </div>
      )}
      <div className="row-start-2 min-w-0">{children}</div>
    </li>
  );
}
