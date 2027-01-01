import { useEffect, useState, type ReactNode } from "react";
import { Pencil } from "lucide-react";
import { checkReleaseLink, type SourcePreview } from "../lib/tauri";

export const LINK_PLACEHOLDER = "discogs · mb · page";
export const LINK_HELP =
  "A Discogs or MusicBrainz release link sets the ID. A Discogs master, a " +
  "MusicBrainz release group, or the release's page on Bandcamp, Apple Music, " +
  "Spotify or any other https site is added to its links, up to five. Only the " +
  "first link is published.";

// What saving a link would do. The address is shown in full, because it's
// exactly what gets saved, and published when it's the first.
export function SourcePreviewText({ preview }: { preview: SourcePreview }) {
  return (
    <div className="min-w-0 text-xs space-y-0.5">
      <div className="text-fg/90 break-all select-text">
        <span className="text-muted">link · {preview.site} · </span>
        {preview.url}
      </div>
      <div className="text-fg/80">
        {preview.position === 1
          ? "The first link, so it will be published."
          : `Added as link ${preview.position}. Only the first link is published.`}
      </div>
    </div>
  );
}

// The release card's link box. An ID saves straight away. Any other link may be
// published, so its cleaned form is shown first and saved only on Save.
// Mount it with the release's id as its key: a link waiting to be saved must
// never carry over to the next release.
export function LinkBox({
  releaseId,
  value,
  onSave,
  children,
}: {
  releaseId: number | null;
  /** The ID shown: Discogs, else MusicBrainz. */
  value: string | null;
  onSave: (v: string | null) => Promise<void>;
  /** Shown beside the box. */
  children?: ReactNode;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(value ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<SourcePreview | null>(null);

  useEffect(() => {
    if (!editing) setDraft(value ?? "");
  }, [value, editing]);

  function cancel() {
    setDraft(value ?? "");
    setError(null);
    setPending(null);
    setEditing(false);
  }

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  function commit() {
    const next = draft.trim() || null;
    if (next === value) {
      cancel();
      return;
    }
    void run(async () => {
      const preview = await checkReleaseLink(releaseId, next ?? "");
      if (!preview) await onSave(next);
      else if (!preview.unchanged) setPending(preview);
      setEditing(false);
    });
  }

  return (
    <>
      <div className="inline-flex items-center gap-1.5">
        {editing ? (
          <input
            type="text"
            autoFocus
            value={draft}
            disabled={busy}
            aria-label="release link"
            placeholder={LINK_PLACEHOLDER}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
              if (e.key === "Escape") cancel();
            }}
            spellCheck={false}
            className="w-36 h-6 px-1.5 py-0 rounded bg-surface text-fg
                       outline-none border border-accent/50 text-xs
                       placeholder:text-muted/60 disabled:opacity-50"
          />
        ) : (
          <button
            type="button"
            onClick={() => {
              setError(null);
              setPending(null);
              setEditing(true);
            }}
            disabled={busy}
            title={value ? `ID: ${value}\n${LINK_HELP}` : LINK_HELP}
            aria-label="release link"
            className="w-36 h-6 group inline-flex items-center justify-between
                       gap-1.5 px-1.5 py-0 rounded
                       bg-surface/40 hover:bg-surface/70
                       border border-surface/60 hover:border-accent/50
                       transition-colors text-left text-fg/90"
          >
            <span className={`truncate ${value ? "" : "italic text-muted/50"}`}>
              {value ?? LINK_PLACEHOLDER}
            </span>
            <Pencil
              size={10}
              className="shrink-0 text-muted/50 group-hover:text-accent transition-colors"
            />
          </button>
        )}
        {children}
        {error && <span className="text-alert text-[10px]">{error}</span>}
      </div>
      {pending && (
        // Its own line under the row of fields.
        <div
          role="group"
          aria-label="check the link"
          className="order-last basis-full flex items-start gap-2 rounded bg-surface/40 px-2 py-1.5"
        >
          <div className="flex-1 min-w-0">
            <SourcePreviewText preview={pending} />
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                // The cleaned link, so what's saved is what was shown.
                await onSave(pending.url);
                setPending(null);
              })
            }
            className="shrink-0 rounded px-2 py-0.5 text-xs bg-accent/15 text-accent
                       hover:bg-accent/25 transition-colors disabled:opacity-50"
          >
            add link
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={cancel}
            className="shrink-0 rounded px-2 py-0.5 text-xs bg-surface text-fg/80
                       hover:bg-surfaceHover transition-colors disabled:opacity-50"
          >
            cancel
          </button>
        </div>
      )}
    </>
  );
}
