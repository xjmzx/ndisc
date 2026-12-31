// The scope selector — one app-scoped affordance in the top bar's identity
// group, beside the version chip (SUITE.md § Top-bar grammar). It says which
// catalogue you are looking at, opens a collection, and manages collections:
// create, rename, colour, lock, retire, delete, and file the release list into one.
// See docs/collections-design-2026-11-27.md.

import { Fragment, useEffect, useRef, useState } from "react";
import {
  Archive,
  ArchiveRestore,
  Check,
  ChevronDown,
  FolderInput,
  FolderMinus,
  Layers,
  Lock,
  LockOpen,
  Pencil,
  Plus,
  Trash2,
  X,
} from "lucide-react";
import { ask } from "@tauri-apps/plugin-dialog";
import { cn } from "../lib/cn";
import { useScope } from "../lib/collections";
import { CollectionColor } from "./CollectionColor";
import {
  addToCollection,
  createCollection,
  deleteCollection,
  getStats,
  releaseCollections,
  removeFromCollection,
  updateCollection,
  type Collection,
  type CollectionPatch,
} from "../lib/tauri";

const plural = (n: number, one: string, many = `${one}s`) =>
  `${n.toLocaleString()} ${n === 1 ? one : many}`;

export function CollectionScope({
  listIds,
  onChanged,
}: {
  /** The release list's ids exactly as shown — what filing acts on. Null when
   *  the release list is not on screen (filing happens from Home). */
  listIds: number[] | null;
  /** Memberships changed: lists and counts need re-reading. */
  onChanged: () => void;
}) {
  const { current, collections, openCollection, refresh } = useScope();
  const [open, setOpen] = useState(false);
  const [showRetired, setShowRetired] = useState(false);
  const [renaming, setRenaming] = useState<number | null>(null);
  const [renameText, setRenameText] = useState("");
  const [coloring, setColoring] = useState<number | null>(null);
  const [newName, setNewName] = useState("");
  const [target, setTarget] = useState<number | "">("");
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ text: string; bad?: boolean } | null>(null);
  // The whole catalogue's size, for the "All releases" row (the header's
  // counts are the open collection's, so they can't supply it).
  const [total, setTotal] = useState<number | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  useEffect(() => {
    if (open) {
      setMsg(null);
      void refresh();
      getStats()
        .then((s) => setTotal(s.total))
        .catch(() => setTotal(null));
    } else {
      setRenaming(null);
      setColoring(null);
    }
  }, [open, refresh]);

  const live = collections.filter((c) => !c.retired);
  const retired = collections.filter((c) => c.retired);
  // Filing defaults to the open collection's neighbours: never into itself.
  const targets = live.filter((c) => c.id !== current?.id);
  const targetId: number | "" = target !== "" && targets.some((c) => c.id === target) ? target : targets.length > 0 ? targets[0].id : "";

  async function act(fn: () => Promise<string | void>, changedReleases = false) {
    setBusy(true);
    setMsg(null);
    try {
      const text = await fn();
      await refresh();
      if (changedReleases) onChanged();
      if (text) setMsg({ text });
    } catch (e) {
      setMsg({ text: String(e), bad: true });
    } finally {
      setBusy(false);
    }
  }

  const patch = (c: Collection, p: CollectionPatch) => updateCollection(c.id, p);

  async function toggleLock(c: Collection) {
    if (c.locked) {
      const yes = await ask(
        `Unlock "${c.name}"? Its ${plural(c.count, "release")} can then be published to your relays.`,
        { title: "Unlock collection", kind: "warning", okLabel: "Unlock", cancelLabel: "Cancel" },
      );
      if (!yes) return;
    }
    await act(async () => {
      await patch(c, { locked: !c.locked });
    });
  }

  async function onDelete(c: Collection) {
    const yes = await ask(
      `Delete "${c.name}"? Its ${plural(c.count, "release")} stay in the catalogue; only the collection and its filing go. This can't be undone.`,
      { title: "Delete collection", kind: "warning", okLabel: "Delete", cancelLabel: "Cancel" },
    );
    if (!yes) return;
    await act(async () => {
      await deleteCollection(c.id);
    });
  }

  async function onCreate() {
    const name = newName.trim();
    if (!name) return;
    await act(async () => {
      const c = await createCollection(name);
      setNewName("");
      setTarget(c.id);
      setColoring(c.id);
      return `Created "${c.name}" — locked, so nothing in it publishes until you unlock it.`;
    });
  }

  async function onRename(c: Collection) {
    const name = renameText.trim();
    if (!name || name === c.name) {
      setRenaming(null);
      return;
    }
    await act(async () => {
      await patch(c, { name });
      setRenaming(null);
    });
  }

  async function onFile() {
    if (!listIds || targetId === "") return;
    const into = live.find((c) => c.id === targetId);
    await act(async () => {
      const n = await addToCollection(targetId, listIds);
      const already = listIds.length - n;
      return `Filed ${plural(n, "release")} into "${into?.name}"${already ? ` (${already.toLocaleString()} already there)` : ""}.`;
    }, true);
  }

  async function onUnfile() {
    if (!listIds || !current) return;
    const yes = await ask(
      `Take the ${plural(listIds.length, "release")} shown out of "${current.name}"? The releases themselves are not touched.`,
      { title: "Remove from collection", okLabel: "Remove", cancelLabel: "Cancel" },
    );
    if (!yes) return;
    await act(async () => {
      const n = await removeFromCollection(current.id, listIds);
      return `Removed ${plural(n, "release")} from "${current.name}".`;
    }, true);
  }

  const label = current ? current.name : "All releases";
  const targetCollection = targets.find((c) => c.id === targetId) ?? null;
  const canCreate = !busy && newName.trim() !== "";
  const rowCls = (active: boolean) =>
    cn(
      "group w-full flex items-center gap-2 px-3 py-1.5 text-left",
      "hover:bg-surface/60 transition-colors",
      active ? "bg-surface/50 text-fg" : "text-fg/80",
    );
  const iconBtn =
    "p-1 rounded text-muted hover:text-fg hover:bg-surface transition-colors disabled:opacity-40";

  return (
    <div ref={ref} className="relative hidden md:inline-flex shrink-0 min-w-0">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title={
          current
            ? `Collection: ${current.name} · ${plural(current.count, "release")}${current.locked ? " · publishing locked" : ""} — every view stays inside it`
            : "All releases — open a collection, or manage collections"
        }
        aria-haspopup="dialog"
        aria-expanded={open}
        className={cn(
          "inline-flex items-center gap-1.5 px-2.5 py-2 rounded-md text-xs min-w-0",
          "transition-colors cursor-pointer",
          current
            ? "bg-digital/15 text-digital ring-1 ring-digital/40 hover:bg-digital/25"
            : "bg-surface text-muted hover:text-fg hover:bg-surfaceHover",
        )}
      >
        <Layers size={13} className="shrink-0" />
        <span className="truncate max-w-[11rem]">{label}</span>
        {current?.locked && <Lock size={11} className="shrink-0 opacity-70" />}
        <ChevronDown size={12} className="shrink-0 opacity-60" />
      </button>

      {open && (
        <div
          role="dialog"
          aria-label="Collections"
          className="absolute left-0 top-full mt-2 z-40 w-80 rounded-lg border
                     border-surface/70 bg-panel shadow-xl text-xs"
        >
          {/* Open — the scope list. */}
          <div className="py-1 max-h-80 overflow-y-auto">
            <button
              type="button"
              onClick={() => {
                openCollection(null);
                setOpen(false);
              }}
              className={rowCls(current == null)}
            >
              <Check size={12} className={cn("shrink-0", current ? "opacity-0" : "text-digital")} />
              <span className="flex-1 min-w-0 truncate">All releases</span>
              {total != null && (
                <span className="font-mono tabular-nums text-muted">{total.toLocaleString()}</span>
              )}
            </button>
            {live.map((c) =>
              renaming === c.id ? (
                <form
                  key={c.id}
                  onSubmit={(e) => {
                    e.preventDefault();
                    void onRename(c);
                  }}
                  className="flex items-center gap-1 px-3 py-1"
                >
                  <input
                    autoFocus
                    value={renameText}
                    onChange={(e) => setRenameText(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") {
                        e.stopPropagation();
                        setRenaming(null);
                      }
                    }}
                    className="flex-1 min-w-0 rounded bg-surface px-2 py-1 text-fg outline-none
                               focus:ring-1 focus:ring-digital/60"
                  />
                  <button type="submit" className={iconBtn} title="Save name" disabled={busy}>
                    <Check size={12} />
                  </button>
                  <button type="button" className={iconBtn} title="Cancel" onClick={() => setRenaming(null)}>
                    <X size={12} />
                  </button>
                </form>
              ) : (
                <Fragment key={c.id}>
                <div className={rowCls(current?.id === c.id)}>
                  <button
                    type="button"
                    onClick={() => {
                      openCollection(c.id);
                      setOpen(false);
                    }}
                    title={c.note ?? `Open ${c.name}`}
                    className="flex-1 min-w-0 flex items-center gap-2 text-left cursor-pointer"
                  >
                    <Check
                      size={12}
                      className={cn("shrink-0", current?.id === c.id ? "text-digital" : "opacity-0")}
                    />
                    <span className="flex-1 min-w-0 truncate">{c.name}</span>
                    <span className="font-mono tabular-nums text-muted">{c.count.toLocaleString()}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setColoring(coloring === c.id ? null : c.id)}
                    aria-label={`Colour for ${c.name}`}
                    aria-expanded={coloring === c.id}
                    title={
                      c.color
                        ? `Colour ${c.color}, also on nplay's button. Click to change it.`
                        : "No colour. Click to give it one, also shown on nplay's button."
                    }
                    className={iconBtn}
                  >
                    <span
                      className={cn("block w-3 h-3 rounded-sm", !c.color && "border border-dashed border-muted/60")}
                      style={c.color ? { backgroundColor: c.color } : undefined}
                    />
                  </button>
                  <button
                    type="button"
                    onClick={() => void toggleLock(c)}
                    disabled={busy}
                    title={
                      c.locked
                        ? "Publishing locked — click to unlock"
                        : "Publishing allowed — click to lock"
                    }
                    className={cn(iconBtn, c.locked ? "text-warn" : "text-muted/60")}
                  >
                    {c.locked ? <Lock size={12} /> : <LockOpen size={12} />}
                  </button>
                  <span className="hidden group-hover:inline-flex group-focus-within:inline-flex items-center">
                    <button
                      type="button"
                      onClick={() => {
                        setRenaming(c.id);
                        setRenameText(c.name);
                      }}
                      title="Rename"
                      className={iconBtn}
                    >
                      <Pencil size={12} />
                    </button>
                    <button
                      type="button"
                      onClick={() => void act(async () => void (await patch(c, { retired: true })))}
                      disabled={busy}
                      title="Retire — hide it, keeping its filing; a retired collection can be deleted"
                      className={iconBtn}
                    >
                      <Archive size={12} />
                    </button>
                  </span>
                </div>
                {coloring === c.id && (
                  <CollectionColor
                    name={c.name}
                    color={c.color}
                    taken={live.flatMap((o) => (o.id !== c.id && o.color ? [o.color] : []))}
                    busy={busy}
                    onSave={(color) =>
                      void act(async () => {
                        await patch(c, { color });
                        setColoring(null);
                      })
                    }
                    onCancel={() => setColoring(null)}
                  />
                )}
                </Fragment>
              ),
            )}
            {live.length === 0 && (
              <p className="px-3 py-1.5 text-muted leading-snug">
                {retired.length > 0
                  ? "Every collection is retired. Show and restore one, or name a new one below."
                  : "No collections yet. Name one below, then filter the list and file what it shows."}
              </p>
            )}
            {retired.length > 0 && (
              <>
                <button
                  type="button"
                  onClick={() => setShowRetired((s) => !s)}
                  className="w-full px-3 pt-2 pb-1 text-left text-muted hover:text-fg"
                >
                  {showRetired ? "Hide" : "Show"} retired ({retired.length})
                </button>
                {showRetired &&
                  retired.map((c) => (
                    <div key={c.id} className="flex items-center gap-2 px-3 py-1 text-muted">
                      <Archive size={12} className="shrink-0 opacity-60" />
                      <span className="flex-1 min-w-0 truncate line-through decoration-muted/40">
                        {c.name}
                      </span>
                      <span className="font-mono tabular-nums">{c.count.toLocaleString()}</span>
                      {c.locked && <Lock size={11} className="opacity-60" />}
                      <button
                        type="button"
                        onClick={() => void act(async () => void (await patch(c, { retired: false })))}
                        disabled={busy}
                        title="Restore"
                        className={iconBtn}
                      >
                        <ArchiveRestore size={12} />
                      </button>
                      <button
                        type="button"
                        onClick={() => void onDelete(c)}
                        disabled={busy}
                        title="Delete — the releases are not touched"
                        className={cn(iconBtn, "hover:text-alert")}
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  ))}
              </>
            )}
          </div>

          {/* File — acts on exactly the release list as shown. Not drawn until
              there is a collection: with nowhere to file into, a greyed-out
              picker and button only raise the question of what they do. */}
          {live.length > 0 && (
            <div className="border-t border-surface/70 px-3 py-2.5 space-y-2">
              {listIds == null ? (
                <p className="text-muted leading-snug">
                  Filing works on the release list — open Home, filter it, then file what it shows.
                </p>
              ) : (
                <>
                  {targetCollection ? (
                    <>
                      <div className="text-muted">
                        File the{" "}
                        <span className="font-mono text-fg">{listIds.length.toLocaleString()}</span>{" "}
                        {listIds.length === 1 ? "release" : "releases"} in the list into
                      </div>
                      <div className="flex items-center gap-1.5">
                        <select
                          value={targetId}
                          onChange={(e) => setTarget(Number(e.target.value))}
                          disabled={busy}
                          className="flex-1 min-w-0 rounded bg-surface px-2 py-1 text-fg outline-none
                                     focus:ring-1 focus:ring-digital/60 disabled:opacity-50"
                          aria-label="Collection to file into"
                        >
                          {targets.map((c) => (
                            <option key={c.id} value={c.id}>
                              {c.name}
                            </option>
                          ))}
                        </select>
                        <button
                          type="button"
                          onClick={() => void onFile()}
                          disabled={busy || listIds.length === 0}
                          title={
                            listIds.length === 0
                              ? "The list is empty — nothing to file"
                              : `Add ${plural(listIds.length, "release")} to "${targetCollection.name}"${
                                  targetCollection.locked
                                    ? " — publishing is locked, so they won't publish until you unlock it"
                                    : ""
                                }`
                          }
                          className="inline-flex items-center gap-1 rounded bg-digital/15 text-digital
                                     px-2 py-1 hover:bg-digital/25 transition-colors disabled:opacity-40"
                        >
                          <FolderInput size={12} /> File
                        </button>
                      </div>
                    </>
                  ) : (
                    current && (
                      <p className="text-muted leading-snug">
                        Filing goes into a collection you are not in. To put releases
                        into “{current.name}”, switch to{" "}
                        <span className="text-fg">All releases</span> above, filter
                        the list, then come back here.
                      </p>
                    )
                  )}
                  {current && (
                    <button
                      type="button"
                      onClick={() => void onUnfile()}
                      disabled={busy || listIds.length === 0}
                      title={`Take every release in the list out of "${current.name}" — the releases themselves are not touched`}
                      className="max-w-full inline-flex items-center gap-1 text-muted hover:text-fg
                                 transition-colors disabled:opacity-40"
                    >
                      <FolderMinus size={12} className="shrink-0" />
                      <span className="truncate">
                        Remove {plural(listIds.length, "release")} from “{current.name}”
                      </span>
                    </button>
                  )}
                </>
              )}
            </div>
          )}

          {/* New. */}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void onCreate();
            }}
            className="border-t border-surface/70 px-3 py-2.5 flex items-center gap-1.5"
          >
            <input
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              placeholder="name a new collection"
              aria-label="Name for a new collection"
              // A visible outline, unlike the app's other fields: in this menu
              // a borderless one read as a label or a button.
              className="flex-1 min-w-0 rounded-md bg-bg px-2 py-1 text-fg placeholder:text-muted
                         border border-muted/50 hover:border-muted outline-none
                         focus:border-digital cursor-text transition-colors"
            />
            <button
              type="submit"
              disabled={!canCreate}
              title={
                newName.trim()
                  ? `Create "${newName.trim()}" — it starts empty, with publishing locked`
                  : "Type a name first"
              }
              className={cn(
                iconBtn,
                canCreate && "bg-digital/15 text-digital hover:bg-digital/25 hover:text-digital",
              )}
            >
              <Plus size={14} />
            </button>
          </form>

          {msg && (
            <p
              className={cn(
                "border-t border-surface/70 px-3 py-2 leading-snug",
                msg.bad ? "text-alert" : "text-muted",
              )}
            >
              {msg.text}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

/** One release's filing: a chip per open collection, lit where the release is
 *  filed, click to file or unfile. Reports the locked collections holding it
 *  so the card can say why it won't publish. */
export function ReleaseCollectionChips({
  releaseId,
  onLocks,
  onChanged,
}: {
  releaseId: number;
  onLocks: (lockedBy: string[]) => void;
  onChanged: () => void;
}) {
  const { collections, refresh } = useScope();
  const [filed, setFiled] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    releaseCollections(releaseId)
      .then((ids) => alive && setFiled(new Set(ids)))
      .catch(() => alive && setFiled(new Set()));
    return () => {
      alive = false;
    };
  }, [releaseId, collections]);

  // Retired collections still lock, so they count here even though they get
  // no chip.
  const lockedBy = collections.filter((c) => c.locked && filed.has(c.id)).map((c) => c.name);
  const lockKey = lockedBy.join("\u0000");
  useEffect(() => {
    onLocks(lockedBy);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lockKey]);

  const live = collections.filter((c) => !c.retired);
  if (live.length === 0) return null;

  async function toggle(c: Collection) {
    setBusy(true);
    setErr(null);
    try {
      if (filed.has(c.id)) await removeFromCollection(c.id, [releaseId]);
      else await addToCollection(c.id, [releaseId]);
      await refresh();
      onChanged();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-1.5 text-xs">
      <Layers size={13} className="text-muted shrink-0" aria-label="collections" />
      {live.map((c) => {
        const on = filed.has(c.id);
        return (
          <button
            key={c.id}
            type="button"
            disabled={busy}
            onClick={() => void toggle(c)}
            aria-pressed={on}
            title={
              on
                ? `In ${c.name}${c.locked ? " — publishing locked" : ""}. Click to take it out.`
                : `Not in ${c.name}. Click to file it there${c.locked ? " (locked: it would stop publishing)" : ""}.`
            }
            className={cn(
              "inline-flex items-center gap-1 rounded-full px-2 py-0.5 transition-colors",
              "disabled:opacity-50",
              on
                ? "bg-digital/15 text-digital ring-1 ring-digital/40 hover:bg-digital/25"
                : "bg-surface text-muted hover:text-fg hover:bg-surfaceHover",
            )}
          >
            {c.name}
            {on && c.locked && <Lock size={10} className="opacity-70" />}
          </button>
        );
      })}
      {err && <span className="text-alert">{err}</span>}
    </div>
  );
}
