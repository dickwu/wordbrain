// Cache server-confirmed counts from queue, word list and submission responses.
import { create } from 'zustand';

interface UsageState {
  /** word_id → server-confirmed usage_count */
  byId: Map<number, number>;
  /** Bumped on every mutation so consumers can subscribe for invalidations. */
  version: number;
  setUsage: (wordId: number, usageCount: number) => void;
  setMany: (entries: Iterable<[number, number]>) => void;
  getUsage: (wordId: number) => number | undefined;
  reset: () => void;
}

export const useUsageStore = create<UsageState>((set, get) => ({
  byId: new Map(),
  version: 0,
  setUsage: (wordId, usageCount) => {
    set((s) => {
      const prev = s.byId.get(wordId);
      if (prev === usageCount) return s;
      const next = new Map(s.byId);
      next.set(wordId, usageCount);
      return { byId: next, version: s.version + 1 };
    });
  },
  setMany: (entries) => {
    set((s) => {
      const next = new Map(s.byId);
      let changed = false;
      for (const [id, count] of entries) {
        if (next.get(id) !== count) {
          next.set(id, count);
          changed = true;
        }
      }
      if (!changed) return s;
      return { byId: next, version: s.version + 1 };
    });
  },
  getUsage: (wordId) => get().byId.get(wordId),
  reset: () => set({ byId: new Map(), version: 0 }),
}));
