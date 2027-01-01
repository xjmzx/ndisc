import type { Release } from "./tauri";

// Source platforms recognised from a release's `source` URL. Used to colour the
// source indicator in the batch-edit table and to tint the medium glyph in the
// release list, so a release's origin is discoverable at a glance. Colours are
// brand-ish and deliberately distinct on the dark panel; this list is the
// single place to add a platform or recolour one.
export interface SourcePlatform {
  key: string;
  label: string;
  domain?: string; // matched as a substring of the lowercased source URL; omit for manual-only sources
  color: string;
}

// Named acquisition sources with their own hue. The medium-glyph SHAPE already
// encodes digital-vs-physical (Disc3 vs Circle), so colour is free to answer a
// single question — *which store* — rather than the bucket. A small, curated
// roster (~10 max) is the intent: recognisable stores, not one hue per label.
// Digital stores sit across the spectrum so none collide; the physical
// marketplace stays near-neutral on purpose (a marketplace, not a brand).
export const SOURCE_PLATFORMS: SourcePlatform[] = [
  // Digital stores — a download you own, each recognisable at a glance.
  { key: "bandcamp", label: "Bandcamp", domain: "bandcamp.com", color: "#1da0c3" },
  { key: "boomkat", label: "Boomkat", domain: "boomkat.com", color: "#9d9d64" },
  { key: "bleep", label: "Bleep", domain: "bleep.com", color: "#e05a9c" },
  { key: "warp", label: "Warp", domain: "warp.net", color: "#3f5bf6" },
  { key: "planetmu", label: "Planet Mu", domain: "planet.mu", color: "#a8c94a" },
  // CPU's own shop (Bandcamp-backed; sells downloads and vinyl). White reads
  // well on the dark panel and stands apart from the grey of "no source".
  { key: "cpu", label: "CPU Records", domain: "shop.cpurecords.net", color: "#ffffff" },
  // Streaming/catalogue links (the link box saves these as the source). Not
  // seeded as digital: a link here is a listing, not a download you own — a
  // user's own source settings (e.g. an "Apple Music" label marked digital)
  // still win over these defaults.
  { key: "applemusic", label: "Apple Music", domain: "music.apple.com", color: "#fa2d48" },
  { key: "spotify", label: "Spotify", domain: "open.spotify.com", color: "#1db954" },
  // Physical marketplace. A Discogs *catalogue* link (www.discogs.com) is a
  // release link (discogsId), not an acquisition source, so it never tints.
  // Only Discogs' own shop (newreleases.discogs.com — a purchase) matches by
  // domain; otherwise the grey applies when "Discogs" is the chosen sourceLabel.
  { key: "discogs", label: "Discogs", domain: "newreleases.discogs.com", color: "#5e5c64" },
];

// Custom Bandcamp storefronts on their own domain (label stores that don't use
// a *.bandcamp.com URL). These have no receipt of their own to key off, so they
// need explicit recognition. Add a domain here when a label's own shop is
// Bandcamp-backed.
// (CPU's shop used to be listed here; it is now its own source, CPU Records.)
const BANDCAMP_CUSTOM_DOMAINS: string[] = [];

// The platform a release came from, or null. A source-URL domain match wins.
// Failing that, a release is Bandcamp if it sits on a known custom Bandcamp
// storefront OR carries a Bandcamp purchase receipt (`bandcampId`) — both mark
// a Bandcamp origin without a *.bandcamp.com URL.
export function sourcePlatform(r: Release): SourcePlatform | null {
  const src = (r.source ?? "").toLowerCase();
  for (const p of SOURCE_PLATFORMS) {
    if (p.domain && src.includes(p.domain)) return p;
  }
  const hasReceipt = !!(r.bandcampId ?? "").trim();
  if (hasReceipt || BANDCAMP_CUSTOM_DOMAINS.some((d) => src.includes(d))) {
    return SOURCE_PLATFORMS[0]; // Bandcamp
  }
  return null;
}

// True when the release carries a Bandcamp purchase receipt — used only to
// enrich the source-dot tooltip (a confirmed purchase vs a bare link).
export function hasBandcampReceipt(r: Release): boolean {
  return !!(r.bandcampId ?? "").trim();
}

// --- Acquisition-source metadata --------------------------------------------
// A release's `sourceLabel` is a user-curated category (Bandcamp, a record
// store, …). The vocabulary itself lives in the DB (distinct source_label
// values); this frontend map holds how each named source is *presented* and
// whether it grants a digital copy — keyed by the lowercased name, so a user
// can recolour, flag, or add a store with no schema change. The recognised
// SOURCE_PLATFORMS seed sensible defaults (Bandcamp blue + digital, out of the
// box); a user entry overrides the seed.

const SOURCE_META_KEY = "ndisc.sources"; // { [lowercased name]: SourceMeta }

// --- change notification -----------------------------------------------------
// `setSourceMeta` writes localStorage, which React cannot observe — so a source
// recolour / digital / physical edit used to update only the panel that made it
// while the release-list glyphs + tooltips (which derive from the same meta via
// isPaired / releaseSourceColor) lagged until their next unrelated render. This
// tiny external store lets every derived view re-render together on a write.
// Subscribe with `useSourceMetaVersion` (hooks/useSourceMeta.ts).
let sourceMetaVer = 0;
const sourceMetaListeners = new Set<() => void>();

export function subscribeSourceMeta(onChange: () => void): () => void {
  sourceMetaListeners.add(onChange);
  return () => {
    sourceMetaListeners.delete(onChange);
  };
}

export function sourceMetaVersion(): number {
  return sourceMetaVer;
}

function notifySourceMetaChanged(): void {
  sourceMetaVer += 1;
  sourceMetaListeners.forEach((cb) => cb());
}

export interface SourceMeta {
  // Swatch/tint colour (full CSS colour, e.g. a hex). Undefined → no colour.
  color?: string;
  // Whether acquiring from this source gives you a digital copy you own (a
  // download store like Bandcamp), i.e. it can be the "digital half" of a
  // pairing. Independent of `physical` — Bandcamp vinyl grants both.
  digital?: boolean;
  // Whether acquiring from this source gives you a physical copy (a record
  // shop, a Discogs marketplace order), i.e. it can be the "physical half" of a
  // pairing. Independent of `digital`.
  physical?: boolean;
}

// Platforms whose acquisition is a download you own (a digital half), as
// opposed to a streaming link. Seeds the `digital` default for these names.
const DIGITAL_SEED_KEYS = new Set(["bandcamp", "boomkat", "bleep", "warp", "planetmu", "cpu"]);

// Platforms whose acquisition is a physical copy (a marketplace/record order).
// Seeds the `physical` flag. It doesn't decide pairing: see
// PHYSICAL_ONLY_SOURCES.
const PHYSICAL_SEED_KEYS = new Set(["discogs", "cpu"]);

// Seed metadata, derived from the recognised platforms so colour is defined in
// exactly one place (SOURCE_PLATFORMS above) and digital/physical from the sets
// above. Keyed by the lowercased LABEL — the same shape sourceMeta looks up by
// name — so multi-word labels ("Planet Mu") resolve, not just single-word keys.
const SEED_META: Record<string, SourceMeta> = Object.fromEntries(
  SOURCE_PLATFORMS.map((p) => [
    p.label.toLowerCase(),
    {
      color: p.color,
      digital: DIGITAL_SEED_KEYS.has(p.key),
      physical: PHYSICAL_SEED_KEYS.has(p.key),
    },
  ]),
);

// Read the user-edited map, tolerating the legacy shape `{ name: colorString }`
// (this key previously stored a bare colour) by lifting a string into { color }.
function userSourceMeta(): Record<string, SourceMeta> {
  try {
    const raw = localStorage.getItem(SOURCE_META_KEY);
    const parsed = raw ? JSON.parse(raw) : {};
    if (!parsed || typeof parsed !== "object") return {};
    const out: Record<string, SourceMeta> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (typeof v === "string") out[k] = { color: v };
      else if (v && typeof v === "object") out[k] = v as SourceMeta;
    }
    return out;
  } catch {
    return {};
  }
}

// A source name ending in "(partial)" means that source only gave part of the
// release. It is the same source, so it shares the source's colour and flags;
// the dot's shape says "partial". Works for any name.
const PARTIAL_SUFFIX = /\s*\(partial\)\s*$/i;

export function sourceIsPartial(name: string | null | undefined): boolean {
  return PARTIAL_SUFFIX.test(name ?? "");
}

// The key a source's metadata and name-based rules are looked up by.
function sourceKey(name: string | null | undefined): string {
  return (name ?? "").replace(PARTIAL_SUFFIX, "").trim().toLowerCase();
}

// Merged metadata for a source name (user over seed), or null when unknown.
function sourceMeta(name: string | null | undefined): SourceMeta | null {
  const key = sourceKey(name);
  if (!key) return null;
  const user = userSourceMeta()[key];
  const seed = SEED_META[key];
  if (!user && !seed) return null;
  return { ...seed, ...user };
}

// Write-through a partial metadata edit for a source name. Persists to
// localStorage; callers re-render to reflect the change (no cross-tab signal).
export function setSourceMeta(
  name: string | null | undefined,
  patch: Partial<SourceMeta>,
): void {
  const key = sourceKey(name);
  if (!key) return;
  const map = userSourceMeta();
  map[key] = { ...map[key], ...patch };
  try {
    localStorage.setItem(SOURCE_META_KEY, JSON.stringify(map));
    // Re-render every view derived from source meta (release-list glyphs,
    // detail panel), not just the caller.
    notifySourceMetaChanged();
  } catch {
    /* storage full / unavailable — colour just won't persist */
  }
}

// Generic source names that stay grey, the same grey as no source at all:
//   • "record store" — any physical shop, and in effect the default: with no
//     stated source, that is where a release most likely came from;
//   • "unknown" — an unnamed / unavailable digital source.
// Forced here, so a stale assigned colour can't show in any view.
const NEUTRAL_SOURCE_NAMES = new Set(["record store", "unknown"]);

export function sourceIsNeutral(name: string | null | undefined): boolean {
  return NEUTRAL_SOURCE_NAMES.has(sourceKey(name));
}

// The colour assigned to an acquisition-source name (case-insensitive), or null
// when unknown or neutral. User overrides win over the seed defaults.
export function sourceColor(name: string | null | undefined): string | null {
  if (sourceIsNeutral(name)) return null;
  return sourceMeta(name)?.color ?? null;
}

// Whether a source name grants a physical copy (a record shop, a Discogs
// marketplace order). Doesn't decide pairing (see hasPhysicalCounterpart).
export function sourceIsPhysical(name: string | null | undefined): boolean {
  return !!sourceMeta(name)?.physical;
}

// Whether a source name grants a digital copy (a download you own). Drives the
// physical+digital pairing (see hasDigitalCounterpart).
export function sourceIsDigital(name: string | null | undefined): boolean {
  return !!sourceMeta(name)?.digital;
}

// The single source of truth for a release's source colour, used by the
// medium-glyph tint. Prefers the user-assigned
// `sourceLabel`; falls back to the platform inferred from the URL/receipt; null
// when neither applies (callers then use the neutral default, e.g. --c-ok).
export function releaseSourceColor(r: Release): string | null {
  // The primary source's colour (the first dot). See releaseSourceDots for all.
  return releaseSourceDots(r)[0]?.color ?? null;
}

/** Every source of a release, in order; the first is the primary. Falls back to
 *  the single `sourceLabel` for a release read before the list existed. */
export function releaseSources(r: Release): string[] {
  const list = (r.sourceLabels ?? []).map((n) => n.trim()).filter(Boolean);
  if (list.length) return list;
  const one = (r.sourceLabel ?? "").trim();
  return one ? [one] : [];
}

/** One dot per source, in order: its name, colour (null = grey) and whether
 *  that source gave only part of the release. With no source chosen, one dot
 *  for the platform the source link points at, or a grey one. */
export function releaseSourceDots(
  r: Release,
): { name: string | null; color: string | null; partial: boolean }[] {
  const names = releaseSources(r);
  if (names.length === 0) {
    const p = sourcePlatform(r);
    return [{ name: p?.label ?? null, color: p?.color ?? null, partial: false }];
  }
  return names.map((name, i) => {
    // A neutral source stays grey even when the link points at a known store.
    let color = sourceIsNeutral(name) ? null : sourceColor(name);
    // The primary keeps the old fallback: an unrecognised name takes the
    // colour of the platform its link points at.
    if (!color && i === 0 && !sourceIsNeutral(name)) color = sourcePlatform(r)?.color ?? null;
    return { name, color, partial: sourceIsPartial(name) };
  });
}

// Display name for a release's acquisition source: the assigned label, else the
// inferred platform's label, else null. Pairs with releaseSourceColor for
// tooltips/aria.
export function releaseSourceName(r: Release): string | null {
  const names = releaseSources(r);
  if (names.length) return names.join(", ");
  return sourcePlatform(r)?.label ?? null;
}

// The "digital half" of a physical+digital pairing. A linked folder answers it
// either way, because it has been looked in:
//   • tracks or videos found → yes (so is a folder not counted yet);
//   • neither found → no, even from a source that gives downloads. The
//     download may never have been made, or be a release of its own (Fah's
//     12" and its album share a catalogue number).
// With no folder, a source flagged as digital (a download you own) counts:
// either the assigned sourceLabel, or the platform inferred from its
// URL/receipt. That is driven entirely by per-source metadata
// (sourceIsDigital), so there is no hard-coded platform here.
export function hasDigitalCounterpart(r: Release): boolean {
  if ((r.filePath ?? "").trim()) {
    return r.trackCount !== 0 || (r.videoCount ?? 0) > 0;
  }
  // Any of its sources giving a download is enough.
  if (releaseSources(r).some((n) => sourceIsDigital(n))) return true;
  const p = sourcePlatform(r);
  return p ? sourceIsDigital(p.label) : false;
}

// Sources that only sell physical copies, so a digital release from one is a
// rip of something you own. Deliberately not the per-source `physical` flag:
// stores like Bandcamp and CPU sell both, and inferring from those would mark
// every download as owned physically.
const PHYSICAL_ONLY_SOURCES = new Set(["record store"]);

// The "physical half" of a pairing, for a digital release: do you also own it
// physically? Only where it came from can say so. A Discogs link can't: it
// identifies the release, and most digital purchases have one. Otherwise
// physical is a per-release choice (`pairedOverride`, see isPaired).
export function hasPhysicalCounterpart(r: Release): boolean {
  return releaseSources(r).some((n) => PHYSICAL_ONLY_SOURCES.has(sourceKey(n)));
}

// A release is "paired" — lit for both in the card's medium row — when it exists
// in BOTH physical and digital form: a physical row with a digital half, or a
// digital row with a physical half.
export function isPaired(r: Release): boolean {
  // A deliberate per-release override wins over any inference (either direction).
  if (r.pairedOverride != null) return r.pairedOverride;
  if (r.medium === "physical") return hasDigitalCounterpart(r);
  if (r.medium === "digital") return hasPhysicalCounterpart(r);
  return false;
}

// What you have of a release, in each form: its own medium, plus the other one
// when it is paired. Drives the medium row on the release card.
export function ownedMedia(r: Release): { digital: boolean; physical: boolean } {
  const paired = isPaired(r);
  return {
    digital: r.medium === "digital" || (r.medium === "physical" && paired),
    physical: r.medium === "physical" || (r.medium === "digital" && paired),
  };
}

// The digital copy: whole, partial (the source only gave part of it), or none
// (physical only). Track counts don't come into it: the track dots show missing
// tracks, and an incomplete rip still counts as whole here. The source dot
// draws partial; none is only in its tooltip.
export function digitalCopy(r: Release): "full" | "partial" | "none" {
  if (!ownedMedia(r).digital) return "none";
  // Partial only when every source that could give the digital copy gave part
  // of it: a whole Bandcamp download beats a partial Apple Music one. Record
  // shops and neutral sources say nothing about the download, so they don't
  // count either way.
  const digitalSources = releaseSources(r).filter(
    (n) => !PHYSICAL_ONLY_SOURCES.has(sourceKey(n)) && !sourceIsNeutral(n),
  );
  return digitalSources.length > 0 && digitalSources.every(sourceIsPartial) ? "partial" : "full";
}

// What a release's source mark says in words: what you have, then where it came
// from. Shared by the list's source dot and the small cover grids' chip.
export function sourceSummary(r: Release): { have: string; source: string } {
  const copy = digitalCopy(r);
  const name = releaseSourceName(r);
  return {
    have:
      copy === "none"
        ? "Physical only"
        : [
            copy === "partial" ? "Partial digital copy" : "Digital copy",
            ownedMedia(r).physical ? "physical copy" : null,
          ]
            .filter(Boolean)
            .join(" + "),
    source: name
      ? `${releaseSources(r).length > 1 ? "Sources" : "Source"}: ${name}`
      : "No source set",
  };
}

// True when the source link only repeats the release's own id, which ndisc
// fills in itself. That isn't a real source, so there's nothing to remove.
// Mirrors `source_repeats_id` in the backend, which has the final say.
export function sourceRepeatsId(r: Release): boolean {
  const src = (r.source ?? "").trim();
  const discogs = src.match(
    /^https?:\/\/(?:www\.)?discogs\.com\/(?:[^/?#]+\/)*release\/(\d+)/i,
  );
  if (discogs) return r.discogsId != null && Number(discogs[1]) === r.discogsId;
  const mb = src.match(
    /^https?:\/\/(?:[^/?#]+\.)?musicbrainz\.org\/release\/([0-9a-f-]{36})/i,
  );
  return !!mb && mb[1].toLowerCase() === r.musicbrainzReleaseId;
}

// Every real link, in order. Mirrors `LinkState::links` in the backend.
export function releaseLinks(r: Release): string[] {
  const first = r.source?.trim() && !sourceRepeatsId(r) ? [r.source] : [];
  return [...first, ...(r.moreLinks ?? [])];
}

export function isHttpUrl(s: string | null | undefined): boolean {
  return !!s && (s.startsWith("http://") || s.startsWith("https://"));
}

/** The source colours to publish, as the backend wants them: name key
 *  ("(partial)" off, lower-cased) → "#rrggbb", for the given names plus every
 *  seeded platform. A name that draws grey (neutral, or no colour) is left out.
 *  The `acquired` tags on the wire carry these (docs/multi-source-design). */
export function sourcePalette(names: string[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const n of [...names, ...SOURCE_PLATFORMS.map((p) => p.label)]) {
    const key = sourceKey(n);
    const c = sourceColor(n);
    if (key && c && /^#[0-9a-f]{6}$/i.test(c)) out[key] = c.toLowerCase();
  }
  return out;
}
