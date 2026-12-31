// A colour to offer for a collection. Only ever an offer: the user OKs it,
// shuffles for another, or sets their own (components/CollectionColor.tsx).

import { sourceColor } from "./source";

export const HEX_COLOR = /^#[0-9a-f]{6}$/i;

/** What nplay's buttons use to say "folder not found" (`--c-warn`, the same in
 *  every theme). */
const AMBER = "#fbbf24";
/** nplay's button with no colour. */
const PLAIN = "#f0f0f3";
/** OKLab distance at which two buttons are easy to tell apart. */
const APART = 0.14;

type Lab = [number, number, number];

function oklab(hex: string): Lab {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [n >> 16, (n >> 8) & 255, n & 255].map((v) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
  ];
}

const distance = (a: Lab, b: Lab) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);

function hslHex(h: number, s: number, l: number): string {
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    const v = l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(v * 255).toString(16).padStart(2, "0");
  };
  return `#${f(0)}${f(8)}${f(4)}`;
}

/**
 * A random colour, readable on the dark panel and apart from the ones in
 * `taken`, from amber and from an uncoloured button. With many collections no
 * colour may be far enough from all of them, so it is then the furthest found.
 */
export function randomColor(taken: string[]): string {
  const avoid = [...taken.filter((c) => HEX_COLOR.test(c)), AMBER, PLAIN].map(oklab);
  let best = "";
  let bestGap = -1;
  for (let i = 0; i < 80; i++) {
    const hex = hslHex(Math.random() * 360, 0.45 + Math.random() * 0.4, 0.45 + Math.random() * 0.25);
    const lab = oklab(hex);
    if (lab[0] < 0.55) continue; // too dark for the panel
    const gap = Math.min(...avoid.map((a) => distance(a, lab)));
    if (gap >= APART) return hex;
    if (gap > bestGap) [best, bestGap] = [hex, gap];
  }
  return best || "#8ab4f8";
}

/** The first offer: the source's own colour when the collection is named after
 *  one (so it matches the dots on the covers), otherwise a random one. */
export function firstColor(name: string, taken: string[]): string {
  const known = sourceColor(name);
  return known && HEX_COLOR.test(known) ? known : randomColor(taken);
}
