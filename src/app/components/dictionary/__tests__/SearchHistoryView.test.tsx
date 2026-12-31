import { afterEach, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { SearchHistoryView } from '../SearchHistoryView';
import { recordLookupHistory } from '@/app/lib/lookup-history';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@/app/lib/ipc', () => ({ isTauri: () => true }));

afterEach(() => {
  vi.useRealTimers();
  window.localStorage.clear();
});

it('uses local calendar days across a DST transition even after filtering', async () => {
  vi.setSystemTime(new Date(2026, 2, 9, 0, 10));
  invoke.mockResolvedValueOnce([
    { lemma: 'alpha', lastLookedUpAt: new Date(2026, 2, 9, 0, 5).getTime() },
    { lemma: 'bravo', lastLookedUpAt: new Date(2026, 2, 8, 0, 5).getTime() },
    { lemma: 'charlie', lastLookedUpAt: new Date(2026, 2, 7, 23, 55).getTime() },
  ]);
  render(<SearchHistoryView onSearch={vi.fn()} />);
  await screen.findByText('alpha');
  expect(screen.getByText('bravo').closest('.srch-group')?.textContent).toContain('Yesterday');
  expect(screen.getByText('charlie').closest('.srch-group')?.textContent).toContain('Earlier');
  fireEvent.change(screen.getByPlaceholderText('Filter searches…'), { target: { value: 'bravo' } });
  expect(screen.queryByText('Today')).toBeNull();
  expect(screen.getByText('Yesterday')).toBeDefined();
});

it('labels undated cached words Recent', async () => {
  recordLookupHistory('cached');
  invoke.mockRejectedValueOnce(new Error('offline'));
  render(<SearchHistoryView onSearch={vi.fn()} />);
  await screen.findByText('cached');
  expect(screen.queryByText('Today')).toBeNull();
  expect(screen.getByText('Recent')).toBeDefined();
});
