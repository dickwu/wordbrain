import { invoke } from '@tauri-apps/api/core';
import { recoveryStorageKey } from './recovery-storage';
import { isTauri } from '@/app/lib/ipc';

const WORD_RE = /^[A-Za-z][A-Za-z'’-]*$/;
const storageKey = 'wordbrain.dictionary.lookupHistory.v1';
const historyKey = () => (isTauri() ? recoveryStorageKey(storageKey) : storageKey);
let historyVersion = 0;
const LOOKUP_HISTORY_LIMIT = 20;
const LOOKUP_HISTORY_EVENT = 'wordbrain:lookup-history-changed';

export interface LookupHistoryEntry {
  lemma: string;
  lookupCount: number;
  firstLookedUpAt: number;
  lastLookedUpAt: number;
}

/** True when `value` is a single English word we should hand to the dictionary. */
export function isLookupCandidate(value: string | null | undefined): boolean {
  if (!value) return false;
  return WORD_RE.test(value.trim());
}

/** Normalize raw selection / clipboard text to a canonical lemma surface. Returns
 * an empty string when the input isn't a lookup-able single word. */
export function normalizeLookupQuery(value: string | null | undefined): string {
  if (!value) return '';
  const trimmed = value.trim();
  if (!WORD_RE.test(trimmed)) return '';
  return trimmed.toLowerCase();
}

export function mergeLookupHistory(
  history: string[],
  rawQuery: string,
  limit = LOOKUP_HISTORY_LIMIT
): string[] {
  const query = normalizeLookupQuery(rawQuery);
  if (!query) return sanitizeLookupHistory(history, limit);
  return sanitizeLookupHistory([query, ...history], limit);
}

export function loadLookupHistory(): string[] {
  const storage = getLookupHistoryStorage();
  if (!storage) return [];
  try {
    const raw = storage.getItem(historyKey());
    const parsed = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed) ? sanitizeLookupHistory(parsed) : [];
  } catch {
    return [];
  }
}

export interface LookupHistoryItem {
  lemma: string;
  lastLookedUpAt: number | null;
}

export async function loadLookupHistoryPersisted(): Promise<LookupHistoryItem[]> {
  const cached = () => loadLookupHistory().map((lemma) => ({ lemma, lastLookedUpAt: null }));
  if (!isTauri()) return cached();
  const version = ++historyVersion;
  const key = historyKey();
  try {
    const rows = await invoke<LookupHistoryEntry[]>('list_lookup_history', {
      limit: LOOKUP_HISTORY_LIMIT,
    });
    if (version === historyVersion && key === historyKey()) {
      const history = rows.map((row) => row.lemma);
      saveLookupHistory(history, { notify: false });
      return rows;
    }
  } catch (err) {
    console.warn('[wordbrain] list_lookup_history failed', err);
  }
  return cached();
}

export function recordLookupHistory(rawQuery: string): string[] {
  const next = mergeLookupHistory(loadLookupHistory(), rawQuery);
  saveLookupHistory(next);
  return next;
}

export async function recordLookupHistoryPersisted(rawQuery: string): Promise<string[]> {
  const query = normalizeLookupQuery(rawQuery);
  if (!query) return loadLookupHistory();
  const key = historyKey();
  if (isTauri()) {
    try {
      await invoke<void>('record_lookup_history', { lemma: query });
    } catch (err) {
      console.warn('[wordbrain] record_lookup_history failed', err);
      return loadLookupHistory();
    }
  }
  return key === historyKey() ? recordLookupHistory(query) : loadLookupHistory();
}

export function removeLookupHistoryWord(word: string): string[] {
  const normalized = normalizeLookupQuery(word);
  const next = loadLookupHistory().filter((item) => item !== normalized);
  saveLookupHistory(next);
  return next;
}

export async function removeLookupHistoryWordPersisted(word: string): Promise<string[]> {
  const normalized = normalizeLookupQuery(word);
  if (!normalized) return loadLookupHistory();
  const key = historyKey();
  if (isTauri()) await invoke<void>('remove_lookup_history_word', { lemma: normalized });
  return key === historyKey() ? removeLookupHistoryWord(normalized) : loadLookupHistory();
}

export function clearLookupHistory(): void {
  saveLookupHistory([]);
}

export async function clearLookupHistoryPersisted(): Promise<void> {
  const key = historyKey();
  if (isTauri()) await invoke<void>('clear_lookup_history');
  if (key === historyKey()) clearLookupHistory();
}

export function subscribeLookupHistory(callback: () => void): () => void {
  if (typeof window === 'undefined') return () => {};
  window.addEventListener(LOOKUP_HISTORY_EVENT, callback);
  return () => window.removeEventListener(LOOKUP_HISTORY_EVENT, callback);
}

function sanitizeLookupHistory(items: unknown[], limit = LOOKUP_HISTORY_LIMIT): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  for (const item of items) {
    if (typeof item !== 'string') continue;
    const normalized = normalizeLookupQuery(item);
    if (!normalized || seen.has(normalized)) continue;
    seen.add(normalized);
    out.push(normalized);
    if (out.length >= limit) break;
  }
  return out;
}

function saveLookupHistory(history: string[], opts: { notify?: boolean } = {}) {
  try {
    getLookupHistoryStorage()?.setItem(
      historyKey(),
      JSON.stringify(sanitizeLookupHistory(history))
    );
  } catch {
    // Storage can be disabled in hardened webviews; still notify database readers.
  }
  if (opts.notify !== false) {
    historyVersion++;
    dispatchLookupHistoryChanged();
  }
}

function dispatchLookupHistoryChanged() {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new Event(LOOKUP_HISTORY_EVENT));
  }
}

function getLookupHistoryStorage(): Storage | null {
  if (typeof window === 'undefined') return null;
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}
