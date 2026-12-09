import { useId, type CSSProperties } from "react";
import { cn } from "../lib/cn";

// The flat shapes the app's state dots are drawn from. Unstroked fills, each
// filling the whole box, so `size` is the size you see and dots of one size
// always share a centre line. No outlines: at these sizes a stroke is about a
// pixel wide and reads as blur (and lucide's, drawn in a translucent colour,
// overlapped its own fill and made a brighter rim).
//
//   full     a solid disc (also the publish dot)
//   partial  the source only gave part of the release: fades left to right
//
// Colour is the source's. Having the release physically is not drawn here: a
// mark in the dot's centre was tried and dropped as distracting and unclear.
// The list says it with a text label after the format, and the release card
// with its medium row.
export type DotShape = "full" | "partial";

// The partial fade as [offset, opacity]. A curve, not a straight line: close to
// 100% on the left, a steep drop through the middle, then a faint tail. A
// straight fade looked like a darker whole dot, worst in grey and olive. The
// tail stops short of 0 so the dot keeps its round edge.
const FADE: [number, number][] = [
  [0, 1],
  [0.25, 0.97],
  [0.4, 0.8],
  [0.5, 0.5],
  [0.6, 0.28],
  [0.75, 0.15],
  [1, 0.1],
];

export function Dot({
  shape = "full",
  size,
  className,
  style,
}: {
  shape?: DotShape;
  size: number;
  className?: string;
  style?: CSSProperties;
}) {
  // Gradients are found by id across the whole page, so each dot needs its own.
  // Only letters and digits are safe inside url(#…).
  const fadeId = `dot-fade-${useId().replace(/\W/g, "")}`;
  const fill = shape === "partial" ? `url(#${fadeId})` : "currentColor";
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      aria-hidden="true"
      className={className}
      style={style}
    >
      {shape === "partial" && (
        <defs>
          <linearGradient id={fadeId}>
            {FADE.map(([offset, opacity]) => (
              <stop
                key={offset}
                offset={offset}
                stopColor="currentColor"
                stopOpacity={opacity}
              />
            ))}
          </linearGradient>
        </defs>
      )}
      <circle cx={12} cy={12} r={12} style={{ fill }} />
    </svg>
  );
}

/** One dot per source of a release, in order (docs/multi-source-design-
 *  2026-12-09.md): each in its source's colour or grey, faded when that source
 *  gave only part of the release. `max` caps the dots drawn; past it a small
 *  "+n" says how many more. */
export function SourceDots({
  dots,
  size,
  max = 5,
  className,
}: {
  dots: { name: string | null; color: string | null; partial: boolean }[];
  size: number;
  max?: number;
  className?: string;
}) {
  const shown = dots.slice(0, max);
  const more = dots.length - shown.length;
  return (
    <span className={cn("inline-flex items-center shrink-0", className)} style={{ gap: Math.max(1, size / 4) }}>
      {shown.map((d, i) => (
        <span
          key={`${d.name ?? ""}-${i}`}
          className={cn("inline-flex shrink-0", !d.color && "text-muted")}
          style={d.color ? { color: d.color } : undefined}
        >
          <Dot size={size} shape={d.partial ? "partial" : "full"} className="block" />
        </span>
      ))}
      {more > 0 && (
        <span className="text-muted leading-none" style={{ fontSize: Math.max(7, size + 1) }}>
          +{more}
        </span>
      )}
    </span>
  );
}
