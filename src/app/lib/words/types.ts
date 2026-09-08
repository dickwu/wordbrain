export type WordState = 'known' | 'learning' | 'unknown';

export interface WordRecord {
  id: number;
  lemma: string;
  state: WordState;
  stateSource: string | null;
  freqRank: number | null;
  exposureCount: number;
  /** Learning-loop counter; mirrors `words.usage_count` on the Rust side. */
  usageCount: number;
  // Backend now_ms() returns ms since epoch; keep the raw number and let the UI format.
  markedKnownAt: number | null;
  userNote: string | null;
  materialCount: number;
}

/** Normalize persisted practice evidence before rendering it as a count. */
export function practiceCountFromUsage(usageCount: number): number {
  if (typeof usageCount !== 'number' || !Number.isFinite(usageCount) || usageCount <= 0) {
    return 0;
  }
  return Math.floor(usageCount);
}

export interface ListWordsFilter {
  states?: WordState[];
  sources?: string[];
  searchPrefix?: string;
}

export type WordSortKey = 'lemma' | 'markedKnownAt' | 'exposureCount' | 'freqRank';
