import { useState } from "react";
import { Check, Shuffle, X } from "lucide-react";
import { cn } from "../lib/cn";
import { HEX_COLOR, firstColor, randomColor } from "../lib/collectionColor";

const iconBtn =
  "p-1 rounded text-muted hover:text-fg hover:bg-surface transition-colors disabled:opacity-40";

/** One collection's colour, edited in place under its row: the current colour
 *  or an offered one, to OK, shuffle or set exactly. Nothing is saved until OK. */
export function CollectionColor({
  name,
  color,
  taken,
  busy,
  onSave,
  onCancel,
}: {
  name: string;
  color: string | null;
  /** The other collections' colours, which an offer keeps away from. */
  taken: string[];
  busy: boolean;
  /** `#rrggbb`, or "" for no colour. */
  onSave: (color: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState(() => color ?? firstColor(name, taken));
  const typed = text.trim();
  const hex = typed.startsWith("#") ? typed : `#${typed}`;
  const ok = HEX_COLOR.test(hex);

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        if (ok && !busy) onSave(hex.toLowerCase());
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
      className="flex items-center gap-1 pl-8 pr-3 py-1"
    >
      <input
        type="color"
        value={ok ? hex.toLowerCase() : "#888888"}
        onChange={(e) => setText(e.target.value)}
        aria-label={`Pick a colour for ${name}`}
        title="Pick an exact colour"
        className="w-6 h-6 shrink-0 rounded bg-surface border border-surface/60 cursor-pointer p-0.5"
      />
      <input
        autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        aria-label={`Colour for ${name}, as hex`}
        aria-invalid={!ok}
        spellCheck={false}
        className={cn(
          "w-20 min-w-0 rounded bg-surface px-2 py-1 font-mono text-fg outline-none focus:ring-1",
          ok ? "focus:ring-digital/60" : "ring-1 ring-alert/60 focus:ring-alert/60",
        )}
      />
      <button
        type="button"
        onClick={() => setText(randomColor(ok ? [...taken, hex] : taken))}
        title="Suggest another colour"
        aria-label="Suggest another colour"
        className={iconBtn}
      >
        <Shuffle size={12} />
      </button>
      <button
        type="submit"
        disabled={!ok || busy}
        title={ok ? "OK: use this colour" : "A colour looks like #1da0c3"}
        className="ml-auto inline-flex items-center gap-1 rounded bg-digital/15 text-digital px-2 py-1
                   hover:bg-digital/25 transition-colors disabled:opacity-40"
      >
        <Check size={12} /> OK
      </button>
      {color && (
        <button
          type="button"
          onClick={() => onSave("")}
          disabled={busy}
          title="Remove this collection's colour"
          className="rounded px-1 py-1 text-muted hover:text-fg hover:bg-surface transition-colors"
        >
          None
        </button>
      )}
      <button type="button" onClick={onCancel} title="Cancel" aria-label="Cancel" className={iconBtn}>
        <X size={12} />
      </button>
    </form>
  );
}
