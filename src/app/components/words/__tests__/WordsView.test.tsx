import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { App as AntApp } from 'antd';
import { WordsView } from '../WordsView';
import { useWordStore } from '@/app/stores/wordStore';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

beforeEach(() => {
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  useWordStore.getState().hydrateFrom(['hidden'], [], ['alpha']);
  invoke
    .mockReset()
    .mockImplementation(async (cmd: string) =>
      cmd === 'list_words'
        ? [{ id: 1, lemma: 'alpha', state: 'learning', usageCount: 0 }]
        : undefined
    );
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AntApp>
        <WordsView />
      </AntApp>
    </QueryClientProvider>
  );
});
afterEach(() => {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
});

describe('WordsView filters', () => {
  it('clears selection immediately when the prefix changes', async () => {
    await screen.findByText('alpha');
    fireEvent.click(screen.getAllByRole('checkbox')[0]);
    expect(screen.getByText('Unmark Selected')).toBeDefined();
    fireEvent.change(screen.getByPlaceholderText('Search by prefix'), { target: { value: 'z' } });
    expect(screen.queryByText('Unmark Selected')).toBeNull();
  });

  it('uses the persisted source for frequency-seeded words', async () => {
    await screen.findByText('alpha');
    fireEvent.mouseDown(screen.getAllByRole('combobox')[0]);
    fireEvent.click(
      await screen.findByText('seed_freq', { selector: '.ant-select-item-option-content' })
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith('list_words', {
        filter: expect.objectContaining({ sources: ['seed_freq'] }),
      })
    );
  });

  it('reports only the number of matches for the applied prefix', async () => {
    await screen.findByText('alpha');
    fireEvent.change(screen.getByPlaceholderText('Search by prefix'), { target: { value: 'al' } });
    expect(screen.queryByText('1 match')).toBeNull();
    await screen.findByText('1 match');
    expect(screen.queryByText('1 of 1')).toBeNull();
  });

  it('checks global known words and confirms converting a visible learning word', async () => {
    await screen.findByText('alpha');
    const input = screen.getByPlaceholderText('Add a word');
    fireEvent.change(input, { target: { value: 'hidden' } });
    fireEvent.click(screen.getByRole('button', { name: /add$/i }));
    await screen.findByText('Already in your known words');
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'mark_known')).toBe(false);
    fireEvent.change(input, { target: { value: 'alpha' } });
    fireEvent.click(screen.getByRole('button', { name: /add$/i }));
    fireEvent.click(await screen.findByText('Mark known'));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith('mark_known', expect.objectContaining({ lemma: 'alpha' }))
    );
  });
});
