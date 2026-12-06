import { useEffect, useState } from "react";
import { NoArt } from "./NoArt";

// The 200 × 200 cover square shared by Release detail and Add release, so
// both cards put the cover in the same place at the same size. 200 is half
// the 400 × 400 cover art: pixel-exact on a 2× screen. With no image (or one
// that fails to load) it shows the suite's no-art square — `art` picks which
// one (see NoArt): the quiet outline for a release that has no cover, the
// bracketed frame for the Add release slot.
interface CoverArtProps {
  src: string | null;
  alt: string;
  art?: "blank" | "frame";
}

export function CoverArt({ src, alt, art = "blank" }: CoverArtProps) {
  // Track load failures so a broken URL/path falls back to the placeholder
  // instead of leaving a blank box. Reset when the release changes.
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    setFailed(false);
  }, [src]);

  const showImage = src != null && !failed;

  return (
    <div
      className={
        "shrink-0 w-[200px] h-[200px] flex items-center justify-center " +
        // Only a real cover is rounded. The frame placeholder puts its corner
        // brackets flush with the edge of the square, and `rounded-md` plus
        // `overflow-hidden` would clip the outside of each L into a hook.
        (showImage ? "bg-surface rounded-md overflow-hidden" : "")
      }
    >
      {showImage ? (
        <img
          src={src ?? undefined}
          alt={alt}
          className="w-full h-full object-cover"
          loading="lazy"
          onError={() => setFailed(true)}
        />
      ) : (
        <NoArt art={art} caption={failed ? "cover failed to load" : undefined} />
      )}
    </div>
  );
}
