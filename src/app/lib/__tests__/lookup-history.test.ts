import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { setRecoveryDatabaseIdentity } from '../recovery-storage';
import {
  clearLookupHistoryPersisted,
  loadLookupHistory,
  loadLookupHistoryPersisted,
  recordLookupHistory,
  removeLookupHistoryWordPersisted,
  subscribeLookupHistory,
} from '../lookup-history';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('../ipc', () => ({ isTauri: () => true }));

beforeEach(() => {
  invoke.mockReset();
  setRecoveryDatabaseIdentity('one');
  recordLookupHistory('alpha');
});
afterEach(() => {
  setRecoveryDatabaseIdentity('preview');
  window.localStorage.clear();
});

it('treats an empty database result as authoritative and scopes fallback to the database', async () => {
  setRecoveryDatabaseIdentity('two');
  expect(loadLookupHistory()).toEqual([]);
  setRecoveryDatabaseIdentity('one');
  invoke.mockResolvedValueOnce([]);
  expect(await loadLookupHistoryPersisted()).toEqual([]);
  expect(loadLookupHistory()).toEqual([]);
});

it('publishes a clear once, after success, ignoring an earlier delayed read', async () => {
  let finish!: (rows: unknown[]) => void;
  invoke.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      })
  );
  const reading = loadLookupHistoryPersisted();
  const changed = vi.fn();
  const unsubscribe = subscribeLookupHistory(changed);
  try {
    const clearing = clearLookupHistoryPersisted();
    expect(changed).not.toHaveBeenCalled();
    await clearing;
    expect(changed).toHaveBeenCalledTimes(1);
    finish([{ lemma: 'alpha' }]);
    expect(await reading).toEqual([]);
    expect(loadLookupHistory()).toEqual([]);
  } finally {
    unsubscribe();
  }
});

it('preserves the cache and surfaces failed deletes', async () => {
  invoke.mockRejectedValue(new Error('offline'));
  await expect(clearLookupHistoryPersisted()).rejects.toThrow('offline');
  await expect(removeLookupHistoryWordPersisted('alpha')).rejects.toThrow('offline');
  expect(loadLookupHistory()).toEqual(['alpha']);
});
