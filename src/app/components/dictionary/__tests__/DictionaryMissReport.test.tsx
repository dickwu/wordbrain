import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';

vi.mock('@/app/lib/dict', () => ({
  reportDictionaryMiss: vi.fn(async () => 'recorded'),
}));

import { reportDictionaryMiss } from '@/app/lib/dict';
import { DictionaryMissReport } from '../DictionaryMissReport';

function renderControl(props: Partial<React.ComponentProps<typeof DictionaryMissReport>> = {}) {
  return render(
    <ConfigProvider>
      <AntApp>
        <DictionaryMissReport
          query="recieve"
          dictionarySlug="oald"
          returned={['relieve']}
          {...props}
        />
      </AntApp>
    </ConfigProvider>
  );
}

async function openControl() {
  fireEvent.click(screen.getByRole('button', { name: /report a problem/i }));
  await screen.findByRole('button', { name: /send report/i });
}

describe('DictionaryMissReport', () => {
  beforeEach(() => {
    vi.mocked(reportDictionaryMiss).mockReset();
    vi.mocked(reportDictionaryMiss).mockResolvedValue('recorded');
  });

  afterEach(() => {
    cleanup();
  });

  it('reports a wrong result with the word the user meant', async () => {
    renderControl();
    await openControl();
    fireEvent.change(screen.getByLabelText('Word you meant'), { target: { value: 'receive' } });
    fireEvent.change(screen.getByLabelText('Report note'), { target: { value: 'Only relieve' } });
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));

    await waitFor(() =>
      expect(reportDictionaryMiss).toHaveBeenCalledWith({
        query: 'recieve',
        dictionary: 'oald',
        kind: 'wrong_result',
        expected: 'receive',
        note: 'Only relieve',
        returned: ['relieve'],
      })
    );
    await screen.findByText(/problem was reported/i);
  });

  it('reports a display problem as bad_render without an expected word', async () => {
    renderControl({ dictionarySlug: null, returned: [] });
    await openControl();
    fireEvent.click(screen.getByRole('radio', { name: /display problem/i }));
    expect(screen.queryByLabelText('Word you meant')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));

    await waitFor(() =>
      expect(reportDictionaryMiss).toHaveBeenCalledWith(
        expect.objectContaining({ kind: 'bad_render', dictionary: null, returned: [] })
      )
    );
  });

  it('shows a failure message when the report cannot be sent', async () => {
    vi.mocked(reportDictionaryMiss).mockRejectedValueOnce(new Error('HTTP 500'));
    renderControl();
    await openControl();
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));
    expect(await screen.findByText(/could not send the report/i)).toBeDefined();
  });

  it('tells the user when the dictionary API is not configured', async () => {
    vi.mocked(reportDictionaryMiss).mockResolvedValueOnce('skipped');
    renderControl();
    await openControl();
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));
    expect(await screen.findByText(/not configured/i)).toBeDefined();
  });
  it('reports a missing word only after the user submits', async () => {
    renderControl({ query: 'zzmissing', returned: [], missing: true });
    expect(screen.queryByRole('button', { name: /report a problem/i })).toBeNull();
    expect(reportDictionaryMiss).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: /report missing word/i }));
    await screen.findByRole('button', { name: /send report/i });
    expect(screen.queryByRole('radio', { name: /wrong result/i })).toBeNull();
    expect(screen.queryByRole('radio', { name: /display problem/i })).toBeNull();
    expect(reportDictionaryMiss).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText('Word you meant'), {
      target: { value: 'missing' },
    });
    fireEvent.change(screen.getByLabelText('Report note'), {
      target: { value: 'Could not find it' },
    });
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));

    await waitFor(() =>
      expect(reportDictionaryMiss).toHaveBeenCalledWith({
        query: 'zzmissing',
        dictionary: 'oald',
        kind: 'not_found',
        expected: 'missing',
        note: 'Could not find it',
        returned: [],
      })
    );
    expect(await screen.findByText(/problem was reported/i)).toBeDefined();
  });

  it('does not report a missing word when the user cancels', async () => {
    renderControl({ returned: [], missing: true });
    fireEvent.click(screen.getByRole('button', { name: /report missing word/i }));
    fireEvent.click(await screen.findByRole('button', { name: /cancel/i }));
    expect(reportDictionaryMiss).not.toHaveBeenCalled();
  });

  it('allows reporting a missing word across all dictionaries without optional details', async () => {
    renderControl({ query: 'zzmissing', dictionarySlug: null, returned: [], missing: true });
    fireEvent.click(screen.getByRole('button', { name: /report missing word/i }));
    fireEvent.click(await screen.findByRole('button', { name: /send report/i }));
    await waitFor(() =>
      expect(reportDictionaryMiss).toHaveBeenCalledWith({
        query: 'zzmissing',
        dictionary: null,
        kind: 'not_found',
        expected: '',
        note: '',
        returned: [],
      })
    );
  });
});
