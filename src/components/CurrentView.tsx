// `current` — the third top-level view. The feed-note channel (kind:31239):
// author + publish notes that point at releases, and see them live on relays
// matched against the local discography.
//
// The read + trust gate are the SHARED template (lib/feed.ts + hooks/useFeed.tsx)
// that ndisc.view and glmps reuse; authoring/publish is ndisc-only (Rust signer).
// See schema/current-feed-2026-06-23.md / schema/feed.v1.json.

import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Radio,
  ExternalLink,
  Disc3,
  AlertTriangle,
  Plus,
  Pencil,
  Trash2,
  Send,
  Undo2,
  Users,
  Upload,
  CloudUpload,
  Image as ImageIcon,
  X,
  ShieldCheck,
} from "lucide-react";
import { NoArt } from "./NoArt";
import { nip19, type Event as NostrEvent } from "nostr-tools";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  listReleases,
  listFeedDrafts,
  saveFeedDraft,
  deleteFeedDraft,
  migrateFeedImagesToBlossom,
  uploadFeedImage,
  publishFeedNote,
  unpublishFeedNote,
  publishRegistry,
  approveFeedNote,
  revokeApproval,
  type Release,
  type FeedDraft,
} from "../lib/tauri";
import { useScope } from "../lib/collections";
import { releaseIdFromRef, releaseRef, type FeedNote } from "../lib/feed";
import { contributorNotes } from "../lib/curation";
import { useFeed } from "../hooks/useFeed";
import { Section } from "./Section";
import { DB_BUTTON_CLS, SUBTLE_BUTTON_CLS } from "../lib/buttonStyles";

interface Props {
  npub: string | null;
  relays: string[];
  /** Primary first. Empty = no Blossom server, so upload/move are hidden. */
  blossomServers: string[];
  reloadKey: number;
}

// An image is "on Blossom" when it is on the primary server. Anything else —
// nostr.build or any other image host — is a valid choice too; moving is
// optional.
function onPrimary(url: string, servers: string[]): boolean {
  const p = servers[0]?.replace(/\/+$/, "");
  return !!p && url.trim().startsWith(p + "/");
}

const BLANK: FeedDraft = {
  images: [],
  links: [],
  topics: [],
};

export function CurrentView({ npub, relays, blossomServers, reloadKey }: Props) {
  const { notes, events, contributors, loading } = useFeed(npub, relays);

  const myHex = useMemo(() => {
    if (!npub) return null;
    try {
      const d = nip19.decode(npub);
      return d.type === "npub" ? (d.data as string) : null;
    } catch {
      return null;
    }
  }, [npub]);

  // Local releases, indexed by id — for the release picker + match column.
  const [byId, setById] = useState<Map<number, Release>>(new Map());
  useEffect(() => {
    let alive = true;
    listReleases()
      .then((rs) => {
        if (!alive) return;
        const m = new Map<number, Release>();
        for (const r of rs) if (r.id != null) m.set(r.id, r);
        setById(m);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  // The open collection narrows the release picker. Matching published notes
  // to releases (byId) stays whole: a note about a release in another
  // collection is still about that release.
  const { scopeId } = useScope();
  const [scopedIds, setScopedIds] = useState<Set<number> | null>(null);
  useEffect(() => {
    if (scopeId == null) {
      setScopedIds(null);
      return;
    }
    let alive = true;
    listReleases(
      undefined, undefined, undefined, undefined, undefined,
      undefined, undefined, undefined, undefined, undefined,
      scopeId,
    )
      .then((rs) => {
        if (alive) setScopedIds(new Set(rs.flatMap((r) => (r.id != null ? [r.id] : []))));
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [scopeId, reloadKey]);

  const releaseOptions = useMemo(
    () =>
      [...byId.values()]
        .filter((r) => !scopedIds || (r.id != null && scopedIds.has(r.id)))
        .sort((a, b) =>
          `${a.artist} ${a.title}`.localeCompare(`${b.artist} ${b.title}`),
        ),
    [byId, scopedIds],
  );

  // Drafts (local authoring) + the compose form (editing != null shows it).
  const [drafts, setDrafts] = useState<FeedDraft[]>([]);
  const [editing, setEditing] = useState<FeedDraft | null>(null);
  const [busy, setBusy] = useState<number | "new" | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  const reloadDrafts = useCallback(() => {
    listFeedDrafts()
      .then(setDrafts)
      .catch((e) => setStatus(String(e)));
  }, []);
  useEffect(() => {
    reloadDrafts();
  }, [reloadDrafts]);

  const onSave = async () => {
    if (!editing) return;
    setBusy(editing.id ?? "new");
    setStatus(null);
    try {
      await saveFeedDraft(editing);
      setEditing(null);
      reloadDrafts();
    } catch (e) {
      setStatus(`save failed — ${e}`);
    } finally {
      setBusy(null);
    }
  };

  const onPublish = async (d: FeedDraft) => {
    if (d.id == null) return;
    if (relays.length === 0) return setStatus("no relays configured");
    setBusy(d.id);
    setStatus(null);
    try {
      const r = await publishFeedNote(d.id, relays);
      setStatus(`published — accepted by ${r.acceptedBy.length} relay(s)`);
      reloadDrafts();
    } catch (e) {
      setStatus(`publish failed — ${e}`);
    } finally {
      setBusy(null);
    }
  };

  const onUnpublish = async (d: FeedDraft) => {
    if (d.id == null) return;
    setBusy(d.id);
    setStatus(null);
    try {
      await unpublishFeedNote(d.id, relays);
      setStatus("unpublished (kind:5 sent)");
      reloadDrafts();
    } catch (e) {
      setStatus(`unpublish failed — ${e}`);
    } finally {
      setBusy(null);
    }
  };

  // Images on other hosts, across all drafts — what "Move to Blossom" would take.
  const offBlossom = useMemo(
    () =>
      blossomServers.length === 0
        ? 0
        : drafts.reduce(
            (n, d) => n + d.images.filter((u) => !onPrimary(u, blossomServers)).length,
            0,
          ),
    [drafts, blossomServers],
  );
  const [moving, setMoving] = useState(false);

  const onMoveImages = async () => {
    const ok = await ask(
      `Copy ${offBlossom} image${offBlossom === 1 ? "" : "s"} from other hosts to ` +
        `${blossomServers[0]} and point the notes at the copies? The originals ` +
        "aren't deleted. Changed notes show as drafts until you republish them.",
      { title: "Move feed images to Blossom", kind: "info" },
    );
    if (!ok) return;
    setMoving(true);
    setStatus(null);
    try {
      const r = await migrateFeedImagesToBlossom(blossomServers);
      const parts = [`moved ${r.migrated} image${r.migrated === 1 ? "" : "s"}`];
      if (r.notes.length)
        parts.push(`${r.notes.length} note${r.notes.length === 1 ? "" : "s"} to republish`);
      if (r.errors.length) parts.push(`${r.errors.length} failed: ${r.errors.join("; ")}`);
      setStatus(parts.join(" · "));
      reloadDrafts();
    } catch (e) {
      setStatus(`move failed — ${e}`);
    } finally {
      setMoving(false);
    }
  };

  const onDelete = async (d: FeedDraft) => {
    if (d.id == null) return;
    setBusy(d.id);
    try {
      await deleteFeedDraft(d.id);
      if (editing?.id === d.id) setEditing(null);
      reloadDrafts();
    } catch (e) {
      setStatus(`delete failed — ${e}`);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      icon={<Radio size={16} />}
      title="Current"
      right={
        <div className="flex items-center gap-2">
          {offBlossom > 0 && (
            <button
              className={SUBTLE_BUTTON_CLS}
              onClick={onMoveImages}
              disabled={moving || !myHex}
              title={`Copy images hosted elsewhere to ${blossomServers[0]}. Optional: images on other hosts work as they are.`}
            >
              <CloudUpload size={12} />
              {moving ? "Moving…" : `Move ${offBlossom} image${offBlossom === 1 ? "" : "s"} to Blossom`}
            </button>
          )}
          <button
            className={DB_BUTTON_CLS}
            onClick={() => {
              setEditing({ ...BLANK });
              setStatus(null);
            }}
            disabled={!myHex}
            title={myHex ? "Compose a feed note" : "Sign in to author notes"}
          >
            <Plus size={12} /> New note
          </button>
        </div>
      }
      className="h-full"
      bodyClassName="min-h-0 overflow-y-auto [scrollbar-gutter:stable] gap-4"
    >
      {status && (
        <p className="text-xs font-mono text-nostr bg-nostr/10 rounded px-2 py-1">
          {status}
        </p>
      )}

      {editing && (
        <Composer
          key={editing.id ?? "new"}
          draft={editing}
          setDraft={setEditing}
          releaseOptions={releaseOptions}
          myHex={myHex}
          blossomServers={blossomServers}
          busy={busy === (editing.id ?? "new")}
          onSave={onSave}
          onCancel={() => setEditing(null)}
        />
      )}

      {/* Drafts — local authoring side */}
      <div className="flex flex-col gap-2">
        <h3 className="text-xs uppercase tracking-wide text-muted">
          Drafts {drafts.length > 0 && `· ${drafts.length}`}
        </h3>
        {drafts.length === 0 ? (
          <p className="text-sm text-muted py-2">
            No drafts. “New note” starts one.
          </p>
        ) : (
          <ul className="flex flex-col gap-2">
            {drafts.map((d) => (
              <DraftRow
                key={d.id}
                draft={d}
                byId={byId}
                busy={busy === d.id}
                onEdit={() => setEditing(d)}
                onPublish={() => onPublish(d)}
                onUnpublish={() => onUnpublish(d)}
                onDelete={() => onDelete(d)}
              />
            ))}
          </ul>
        )}
      </div>

      {/* Curation — owner-only: who may contribute + sign off their notes */}
      {myHex && (
        <Curation
          myHex={myHex}
          relays={relays}
          events={events}
          contributors={contributors}
          byId={byId}
        />
      )}

      {/* Live on relays — the round-trip truth (shared resolveFeed) */}
      <div className="flex flex-col gap-2">
        <h3 className="text-xs uppercase tracking-wide text-muted">
          Live on relays {notes.length > 0 && `· ${notes.length}`}
        </h3>
        {notes.length === 0 ? (
          <p className="text-sm text-muted py-2">
            {loading
              ? "Listening for feed notes…"
              : "Nothing live yet. Publish a draft to see it here."}
          </p>
        ) : (
          <ul className="flex flex-col gap-3">
            {notes.map((n) => (
              <FeedCard key={n.address} note={n} byId={byId} />
            ))}
          </ul>
        )}
      </div>
    </Section>
  );
}

// ── Composer ──────────────────────────────────────────────────────────────

function Composer({
  draft,
  setDraft,
  releaseOptions,
  myHex,
  blossomServers,
  busy,
  onSave,
  onCancel,
}: {
  draft: FeedDraft;
  setDraft: (d: FeedDraft) => void;
  releaseOptions: Release[];
  myHex: string | null;
  blossomServers: string[];
  busy: boolean;
  onSave: () => void;
  onCancel: () => void;
}) {
  const set = (patch: Partial<FeedDraft>) => setDraft({ ...draft, ...patch });
  const pickedId = releaseIdFromRef(draft.releaseRef ?? null);

  // Raw text for the topics field — kept local so an in-progress comma/space
  // survives. Parsed into draft.topics on change; not re-derived from the array
  // (which would strip the trailing separator mid-type). Seeded once per
  // edit-session (the Composer is keyed by draft id, so this remounts).
  const [topicsText, setTopicsText] = useState(draft.topics.join(", "));

  // Image hosting is the user's choice: paste a link from any image host, or
  // upload a local file to Blossom, which adds its address to the list.
  // `imagesKey` remounts the list so it picks up the added line.
  const [imagesKey, setImagesKey] = useState(0);
  const [uploading, setUploading] = useState(false);
  const [uploadErr, setUploadErr] = useState<string | null>(null);
  async function uploadImage() {
    const p = await openDialog({
      multiple: false,
      filters: [{ name: "Image", extensions: ["jpg", "jpeg", "png", "webp", "gif"] }],
      title: "Upload an image to Blossom",
    });
    if (typeof p !== "string") return;
    setUploading(true);
    setUploadErr(null);
    try {
      const url = await uploadFeedImage(p, blossomServers);
      set({ images: [...draft.images, url] });
      setImagesKey((k) => k + 1);
    } catch (e) {
      setUploadErr(String(e));
    } finally {
      setUploading(false);
    }
  }

  return (
    <div className="rounded-lg border border-mauve/30 bg-panel p-3 flex flex-col gap-2">
      <input
        className="bg-surface rounded px-2 py-1.5 text-sm text-fg placeholder:text-muted"
        placeholder="Title (optional)"
        value={draft.title ?? ""}
        onChange={(e) => set({ title: e.target.value })}
      />
      <textarea
        className="bg-surface rounded px-2 py-1.5 text-sm text-fg placeholder:text-muted min-h-[4rem]"
        placeholder="Your words…"
        value={draft.body ?? ""}
        onChange={(e) => set({ body: e.target.value })}
      />

      <label className="text-xs text-muted">References release</label>
      <select
        className="bg-surface rounded px-2 py-1.5 text-sm text-fg appearance-none"
        value={pickedId ?? ""}
        disabled={!myHex}
        onChange={(e) => {
          const id = e.target.value ? parseInt(e.target.value, 10) : null;
          set({
            releaseRef: id != null && myHex ? releaseRef(myHex, id) : null,
          });
        }}
      >
        <option value="">— none (standalone note) —</option>
        {releaseOptions.map((r) => (
          <option key={r.id} value={r.id ?? ""}>
            {r.artist} — {r.title}
            {r.year ? ` (${r.year})` : ""}
          </option>
        ))}
      </select>

      <LineList
        key={imagesKey}
        label="Image URLs (one per line) — paste a link from any image host, or upload to Blossom"
        value={draft.images}
        onChange={(images) => set({ images })}
        action={
          blossomServers.length > 0 ? (
            <button
              className={SUBTLE_BUTTON_CLS}
              onClick={uploadImage}
              disabled={uploading || !myHex}
              title={`Upload a local image to ${blossomServers[0]} and add its address`}
            >
              <Upload size={11} /> {uploading ? "Uploading…" : "Upload to Blossom"}
            </button>
          ) : null
        }
      />
      {uploadErr && <p className="text-[11px] text-alert">{uploadErr}</p>}
      <LineList
        label="Links (one per line)"
        value={draft.links}
        onChange={(links) => set({ links })}
      />
      <input
        className="bg-surface rounded px-2 py-1.5 text-sm text-fg placeholder:text-muted"
        placeholder="Topics, comma-separated (e.g. shoegaze, reissue)"
        value={topicsText}
        onChange={(e) => {
          setTopicsText(e.target.value);
          set({
            topics: e.target.value
              .split(",")
              .map((t) => t.trim().toLowerCase())
              .filter(Boolean),
          });
        }}
      />

      <div className="flex items-center gap-2 pt-1">
        <button
          className="px-3 py-1.5 rounded-md bg-accent text-bg text-xs font-medium hover:opacity-90 disabled:opacity-50 flex items-center gap-1.5"
          onClick={onSave}
          disabled={busy}
        >
          {busy ? "Saving…" : "Save draft"}
        </button>
        <button className={SUBTLE_BUTTON_CLS} onClick={onCancel}>
          Cancel
        </button>
        <span className="ml-auto text-[10px] text-muted font-mono">
          {draft.id ? `editing #${draft.id}` : "new note"}
        </span>
      </div>
    </div>
  );
}

function LineList({
  label,
  value,
  onChange,
  action,
}: {
  label: string;
  value: string[];
  onChange: (v: string[]) => void;
  action?: React.ReactNode;
}) {
  // Raw text held locally so a trailing newline survives while typing; parsed
  // to the array on change rather than re-derived from it. Seeded once (the
  // parent Composer is keyed per draft, so this remounts per edit-session).
  const [text, setText] = useState(value.join("\n"));
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-2">
        <label className="text-xs text-muted">{label}</label>
        {action && <span className="ml-auto">{action}</span>}
      </div>
      <textarea
        className="bg-surface rounded px-2 py-1.5 text-xs font-mono text-fg placeholder:text-muted min-h-[2.5rem]"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          onChange(
            e.target.value
              .split("\n")
              .map((s) => s.trim())
              .filter(Boolean),
          );
        }}
      />
    </div>
  );
}

// ── Draft row ─────────────────────────────────────────────────────────────

function DraftRow({
  draft,
  byId,
  busy,
  onEdit,
  onPublish,
  onUnpublish,
  onDelete,
}: {
  draft: FeedDraft;
  byId: Map<number, Release>;
  busy: boolean;
  onEdit: () => void;
  onPublish: () => void;
  onUnpublish: () => void;
  onDelete: () => void;
}) {
  const published = draft.lastPublishedAt != null;
  return (
    <li className="rounded-lg bg-panel border border-surface/60 p-3 flex flex-col gap-2">
      <div className="flex items-baseline gap-2">
        <span className="text-sm font-semibold text-fg truncate">
          {draft.title || draft.body?.slice(0, 40) || "(untitled note)"}
        </span>
        {draft.images.length > 0 && (
          <span
            className="ml-auto inline-flex items-center gap-1 text-[10px] text-muted shrink-0"
            title={draft.images.join("\n")}
          >
            <ImageIcon size={11} />
            {draft.images.length}
          </span>
        )}
        <span
          className={
            (draft.images.length > 0 ? "" : "ml-auto ") +
            "text-[10px] uppercase tracking-wide font-mono shrink-0 " +
            (published ? "text-nostr" : "text-muted")
          }
        >
          {published ? "published" : "draft"}
        </span>
      </div>
      {draft.body && (
        <p className="text-xs text-fg/70 line-clamp-2">{draft.body}</p>
      )}
      <ReleaseMatch ref_={draft.releaseRef ?? null} byId={byId} />
      <div className="flex items-center gap-1.5 pt-0.5">
        <button className={SUBTLE_BUTTON_CLS} onClick={onEdit} disabled={busy}>
          <Pencil size={11} /> Edit
        </button>
        <button className={DB_BUTTON_CLS} onClick={onPublish} disabled={busy}>
          <Send size={11} /> {published ? "Republish" : "Publish"}
        </button>
        {published && (
          <button
            className={SUBTLE_BUTTON_CLS}
            onClick={onUnpublish}
            disabled={busy}
          >
            <Undo2 size={11} /> Unpublish
          </button>
        )}
        <button
          className={SUBTLE_BUTTON_CLS + " ml-auto"}
          onClick={onDelete}
          disabled={busy}
          title="Delete draft (local)"
        >
          <Trash2 size={11} />
        </button>
      </div>
    </li>
  );
}

// ── Live feed card (shared shape) ───────────────────────────────────────────

function FeedCard({ note, byId }: { note: FeedNote; byId: Map<number, Release> }) {
  const lead = note.images[0];
  return (
    <li className="rounded-lg bg-panel border border-surface/60 p-3 flex gap-3">
      {lead ? (
        <img
          src={lead}
          alt=""
          className="w-20 h-20 rounded object-cover shrink-0 bg-surface"
          loading="lazy"
        />
      ) : (
        <div className="w-20 h-20 rounded shrink-0 overflow-hidden">
          <NoArt />
        </div>
      )}

      <div className="min-w-0 flex-1 flex flex-col gap-1">
        <div className="flex items-baseline gap-2">
          {note.title && (
            <h3 className="text-sm font-semibold text-fg truncate">
              {note.title}
            </h3>
          )}
          <span className="ml-auto text-[10px] uppercase tracking-wide text-mauve font-mono shrink-0">
            {note.provenance}
          </span>
        </div>

        {note.body && (
          <p className="text-sm text-fg/80 whitespace-pre-wrap line-clamp-4">
            {note.body}
          </p>
        )}

        <ReleaseMatch ref_={note.release} byId={byId} />

        {(note.topics.length > 0 || note.links.length > 0) && (
          <div className="flex flex-wrap items-center gap-1.5 mt-0.5">
            {note.topics.map((t) => (
              <span
                key={t}
                className="text-[10px] px-1.5 py-0.5 rounded bg-surface text-accent font-mono"
              >
                {t}
              </span>
            ))}
            {note.links.map((l) => (
              <a
                key={l}
                href={l}
                target="_blank"
                rel="noreferrer"
                className="text-[10px] px-1.5 py-0.5 rounded bg-surface text-digital font-mono inline-flex items-center gap-1 hover:underline max-w-[14rem] truncate"
                title={l}
              >
                <ExternalLink size={10} /> {hostOf(l)}
              </a>
            ))}
          </div>
        )}
      </div>
    </li>
  );
}

// The "matches to" reconciliation: resolve the note's `a` reference against the
// local DB and surface the alignment (matched / not-in-DB / unpublished).
function ReleaseMatch({
  ref_,
  byId,
}: {
  ref_: string | null;
  byId: Map<number, Release>;
}) {
  if (!ref_) {
    return <Tag muted text="standalone — no release referenced" />;
  }
  const id = releaseIdFromRef(ref_);
  const rel = id != null ? byId.get(id) : undefined;
  if (!rel) {
    return (
      <Tag
        warn
        icon={<AlertTriangle size={11} />}
        text={`references a release not in this DB (#${id ?? "?"})`}
      />
    );
  }
  const published = rel.lastPublishedAt != null;
  return (
    <div className="flex items-center gap-1.5 text-xs min-w-0">
      <Disc3 size={12} className={published ? "text-digital" : "text-auburn"} />
      <span className="text-fg/70 truncate">
        {rel.artist} — {rel.title}
        {rel.year ? ` (${rel.year})` : ""}
      </span>
      {!published && <Tag warn text="release not published" />}
    </div>
  );
}

function Tag({
  text,
  icon,
  warn,
  muted,
}: {
  text: string;
  icon?: React.ReactNode;
  warn?: boolean;
  muted?: boolean;
}) {
  return (
    <span
      className={
        "text-[10px] inline-flex items-center gap-1 font-mono " +
        (warn ? "text-auburn" : muted ? "text-muted" : "text-fg/60")
      }
    >
      {icon}
      {text}
    </span>
  );
}

// ── Curation (owner-only) ───────────────────────────────────────────────────

function npubOf(hex: string): string {
  try {
    return nip19.npubEncode(hex);
  } catch {
    return hex;
  }
}
function shortNpub(hex: string): string {
  const n = npubOf(hex);
  return n.startsWith("npub1") ? `${n.slice(0, 12)}…${n.slice(-6)}` : n;
}

function Curation({
  myHex,
  relays,
  events,
  contributors,
  byId,
}: {
  myHex: string;
  relays: string[];
  events: NostrEvent[];
  contributors: string[];
  byId: Map<number, Release>;
}) {
  const [regList, setRegList] = useState<string[]>(contributors);
  const [dirty, setDirty] = useState(false);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);

  // Re-seed from the live registry unless the owner is mid-edit.
  useEffect(() => {
    if (!dirty) setRegList(contributors);
  }, [contributors, dirty]);

  const queue = useMemo(
    () => contributorNotes(events, myHex),
    [events, myHex],
  );

  const addContributor = () => {
    const v = input.trim();
    if (!v) return;
    const ok = v.startsWith("npub1") || /^[0-9a-f]{64}$/i.test(v);
    if (!ok) {
      setStatus("enter an npub1… or 64-char hex pubkey");
      return;
    }
    const hex = v.startsWith("npub1")
      ? (() => {
          try {
            const d = nip19.decode(v);
            return d.type === "npub" ? (d.data as string) : null;
          } catch {
            return null;
          }
        })()
      : v.toLowerCase();
    if (!hex) {
      setStatus("could not decode that npub");
      return;
    }
    if (regList.includes(hex)) {
      setStatus("already in the registry");
      return;
    }
    setRegList([...regList, hex]);
    setDirty(true);
    setInput("");
    setStatus(null);
  };

  const removeContributor = (hex: string) => {
    setRegList(regList.filter((h) => h !== hex));
    setDirty(true);
  };

  const publishReg = async () => {
    setBusy(true);
    setStatus(null);
    try {
      await publishRegistry(regList, relays);
      setDirty(false);
      setStatus(`registry published — ${regList.length} contributor(s)`);
    } catch (e) {
      setStatus(`registry publish failed — ${e}`);
    } finally {
      setBusy(false);
    }
  };

  const approve = async (n: (typeof queue)[number]) => {
    setBusy(true);
    setStatus(null);
    try {
      await approveFeedNote(n.address, n.eventId, n.pubkey, relays);
      setStatus("signed off");
    } catch (e) {
      setStatus(`approve failed — ${e}`);
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (n: (typeof queue)[number]) => {
    if (!n.approvalEventId) return;
    setBusy(true);
    setStatus(null);
    try {
      await revokeApproval(n.approvalEventId, relays);
      setStatus("sign-off revoked");
    } catch (e) {
      setStatus(`revoke failed — ${e}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-2 rounded-lg border border-surface/60 bg-panel p-3">
      <h3 className="text-xs uppercase tracking-wide text-muted flex items-center gap-1.5">
        <Users size={13} /> Curation
      </h3>

      {status && (
        <p className="text-xs font-mono text-nostr bg-nostr/10 rounded px-2 py-1">
          {status}
        </p>
      )}

      {/* Contributor registry editor */}
      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] text-muted">
          Contributors (kind:30000 — who may post to the feed)
        </span>
        {regList.length === 0 ? (
          <p className="text-xs text-muted">
            Owner-only feed — no contributors yet.
          </p>
        ) : (
          <ul className="flex flex-col gap-1">
            {regList.map((hex) => (
              <li
                key={hex}
                className="flex items-center gap-2 text-xs font-mono text-fg/80"
              >
                <span className="truncate" title={npubOf(hex)}>
                  {shortNpub(hex)}
                </span>
                <button
                  className="ml-auto text-muted hover:text-auburn"
                  onClick={() => removeContributor(hex)}
                  title="Remove"
                >
                  <X size={12} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="flex items-center gap-1.5 pt-0.5">
          <input
            className="flex-1 bg-surface rounded px-2 py-1 text-xs font-mono text-fg placeholder:text-muted"
            placeholder="npub1… to add"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && addContributor()}
          />
          <button className={SUBTLE_BUTTON_CLS} onClick={addContributor}>
            <Plus size={11} /> Add
          </button>
          <button
            className={DB_BUTTON_CLS}
            onClick={publishReg}
            disabled={busy || !dirty}
            title={dirty ? "Publish the registry" : "No unsaved changes"}
          >
            <Send size={11} /> Publish registry
          </button>
        </div>
      </div>

      {/* Moderation queue — contributor notes awaiting / holding sign-off */}
      {queue.length > 0 && (
        <div className="flex flex-col gap-1.5 pt-1">
          <span className="text-[11px] text-muted">
            Contributor notes ({queue.length})
          </span>
          <ul className="flex flex-col gap-1.5">
            {queue.map((n) => (
              <li
                key={n.address}
                className="rounded bg-surface/60 p-2 flex flex-col gap-1"
              >
                <div className="flex items-baseline gap-2">
                  <span className="text-xs font-semibold text-fg truncate">
                    {n.title || n.body?.slice(0, 40) || "(untitled)"}
                  </span>
                  <span className="text-[10px] font-mono text-muted shrink-0">
                    {shortNpub(n.pubkey)}
                  </span>
                  <span
                    className={
                      "ml-auto text-[10px] uppercase tracking-wide font-mono shrink-0 " +
                      (n.approved ? "text-digital" : "text-auburn")
                    }
                  >
                    {n.approved ? "signed off" : "pending"}
                  </span>
                </div>
                <ReleaseMatch ref_={n.release} byId={byId} />
                <div className="flex items-center gap-1.5">
                  {n.approved ? (
                    <button
                      className={SUBTLE_BUTTON_CLS}
                      onClick={() => revoke(n)}
                      disabled={busy}
                    >
                      <Undo2 size={11} /> Revoke
                    </button>
                  ) : (
                    <button
                      className={DB_BUTTON_CLS}
                      onClick={() => approve(n)}
                      disabled={busy}
                    >
                      <ShieldCheck size={11} /> Approve
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

function hostOf(url: string): string {
  try {
    return new URL(url).host.replace(/^www\./, "");
  } catch {
    return url;
  }
}
