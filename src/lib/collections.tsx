// The open collection — ndisc's second scope after the database path
// (docs/collections-design-2026-11-27.md § 3). A scope, not a filter: it lives
// above the views, so Home, Stats and Table all stay inside it when you switch
// between them, and the header's headline counts become the collection's.
//
// It always starts at "All releases" ("all is all": nothing is reachable only
// by opening a collection first), and is not remembered between launches.

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { listCollections, type Collection } from "./tauri";

interface Scope {
  /** The open collection's id, or null for all releases. */
  collectionId: number | null;
  /** The same, shaped for the Tauri wrappers (undefined = all). */
  scopeId: number | undefined;
  current: Collection | null;
  /** Every collection, retired ones included (pickers hide those). */
  collections: Collection[];
  openCollection: (id: number | null) => void;
  /** Re-read the collections (names, counts, locks). */
  refresh: () => Promise<void>;
}

export const ScopeContext = createContext<Scope>({
  collectionId: null,
  scopeId: undefined,
  current: null,
  collections: [],
  openCollection: () => {},
  refresh: async () => {},
});

/** The scope's state, owned by App (which needs it for the header's counts)
 *  and handed down through <ScopeContext.Provider value={…}>. */
export function useScopeState(reloadKey: number, dbPath: string | null): Scope {
  const [collectionId, setCollectionId] = useState<number | null>(null);
  const [collections, setCollections] = useState<Collection[]>([]);

  const refresh = useCallback(async () => {
    try {
      setCollections(await listCollections(true));
    } catch {
      setCollections([]);
    }
  }, []);

  // A different database is a different catalogue: back to All.
  useEffect(() => {
    setCollectionId(null);
  }, [dbPath]);

  useEffect(() => {
    if (dbPath) void refresh();
  }, [dbPath, reloadKey, refresh]);

  // A collection retired or deleted while open closes back to All.
  const current = useMemo(
    () =>
      collections.find((c) => c.id === collectionId && !c.retired) ?? null,
    [collections, collectionId],
  );
  useEffect(() => {
    if (collectionId != null && !current) setCollectionId(null);
  }, [collectionId, current]);

  return useMemo<Scope>(
    () => ({
      collectionId,
      scopeId: collectionId ?? undefined,
      current,
      collections,
      openCollection: setCollectionId,
      refresh,
    }),
    [collectionId, current, collections, refresh],
  );
}

export function useScope(): Scope {
  return useContext(ScopeContext);
}
