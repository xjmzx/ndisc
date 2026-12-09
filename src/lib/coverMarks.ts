import { invoke } from "@tauri-apps/api/core";
import { genreSlots, listDistinctSources, listReleases, type Release } from "./tauri";
import { digitalCopy, releaseSourceDots, sourcePalette, sourceSummary } from "./source";

// ndisc's cover marks, exported for the rest of the suite (nplay's Home grid).
// Computed here rather than in Rust because the source colours live in this
// webview's local storage, and the rules that combine them (pairing, partial
// copies, neutral sources) are the ones the cover grids already use — so the
// mark another app draws is the mark ndisc draws.

/** One release's mark. Mirrors `CoverMark` in the backend. */
export interface CoverMark {
  dir: string;
  physical: boolean;
  /** Source-dot colour; null draws it grey. */
  color: string | null;
  partial: boolean;
  have: string;
  source: string;
  genres: string[];
  /** One dot per source, in order (version 2); `color`/`partial` are the
   *  first, for readers of version 1. */
  sources: { name: string | null; color: string | null; partial: boolean }[];
}

export function coverMarkOf(r: Release): CoverMark | null {
  const dir = (r.filePath ?? "").trim();
  if (!dir) return null; // the join key: no folder, nothing to match
  const { have, source } = sourceSummary(r);
  const sources = releaseSourceDots(r);
  return {
    dir,
    physical: r.medium === "physical",
    color: sources[0]?.color ?? null,
    partial: digitalCopy(r) === "partial",
    sources,
    have,
    source,
    genres: genreSlots(r).filter((g): g is string => !!g),
  };
}

/** Recompute every mark and write cover-marks.json (only if one changed). */
export async function exportCoverMarks(): Promise<boolean> {
  const releases = await listReleases();
  const marks = releases.map(coverMarkOf).filter((m): m is CoverMark => m !== null);
  return invoke<boolean>("write_cover_marks", { marks });
}

/** Hand the source colours to the backend, which puts them in the published
 *  `acquired` tags. */
export async function syncSourcePalette(): Promise<void> {
  const names = (await listDistinctSources()).map((s) => s.name);
  await invoke("set_source_palette", { palette: sourcePalette(names) });
}
