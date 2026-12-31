import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';

vi.mock('@/app/lib/dict', () => ({
  listRemoteDictionaries: vi.fn(async () => []),
  lookupRemoteDictionary: vi.fn(),
  reportDictionaryMiss: vi.fn(async () => 'recorded'),
}));

vi.mock('@/app/lib/ipc', () => ({
  isTauri: vi.fn(() => true),
  addToSrs: vi.fn(),
  isInSrs: vi.fn(),
  countDueSrs: vi.fn(async () => 0),
  getAllKnownLemmas: vi.fn(async () => []),
  getAllKnownNames: vi.fn(async () => []),
  markKnownIpc: vi.fn(async () => {}),
  markKnownNameIpc: vi.fn(async () => {}),
  unmarkKnownIpc: vi.fn(async () => {}),
}));

import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { isInSrs, markKnownIpc, isTauri } from '@/app/lib/ipc';
import {
  lookupRemoteDictionary,
  listRemoteDictionaries,
  reportDictionaryMiss,
} from '@/app/lib/dict';
import { buildDictionaryFrameSrcDoc, WordLookupModal } from '../WordLookupModal';

// Comfortably longer than the modal's AUTO_SEARCH_DEBOUNCE_MS (450ms) so a
// negative assertion can be sure the debounced lookup would have fired by now.
const AUTO_SEARCH_SETTLE_MS = 700;

function renderModal(initialQuery = 'automatic', extraProps = {}) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <ConfigProvider>
        <AntApp>
          <WordLookupModal visible initialQuery={initialQuery} onClose={() => {}} {...extraProps} />
        </AntApp>
      </ConfigProvider>
    </QueryClientProvider>
  );
}

describe('WordLookupModal SRS controls', () => {
  beforeEach(() => {
    vi.mocked(isTauri).mockReturnValue(true);
    vi.mocked(isInSrs).mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('disables learning writes in browser preview even with a capture callback', async () => {
    vi.mocked(isTauri).mockReturnValue(false);
    const onAddToLearning = vi.fn();
    renderModal('alpha', { onAddToLearning });
    const add = await screen.findByRole('button', { name: /add to learning/i });
    expect(add.hasAttribute('disabled')).toBe(true);
    fireEvent.click(add);
    expect(onAddToLearning).not.toHaveBeenCalled();
    expect(screen.getByText(/saving words requires the desktop app/i)).toBeDefined();
  });

  it('keeps the modal open if marking known fails', async () => {
    vi.mocked(isInSrs).mockResolvedValue(false);
    vi.mocked(markKnownIpc).mockRejectedValueOnce(new Error('write failed'));
    const onClose = vi.fn();
    renderModal('alpha', { onClose });
    fireEvent.click(await screen.findByRole('button', { name: /mark known/i }));
    expect(onClose).not.toHaveBeenCalled();
    await screen.findByText(/write failed/);
    expect(onClose).not.toHaveBeenCalled();
  });

  it('shows Add to SRS when the word is not scheduled', async () => {
    vi.mocked(isInSrs).mockResolvedValue(false);

    renderModal();

    await waitFor(() => expect(isInSrs).toHaveBeenCalledWith('automatic'));
    expect(await screen.findByRole('button', { name: /add to srs/i })).toBeDefined();
  });

  it('hides Add to SRS when the word is already scheduled', async () => {
    vi.mocked(isInSrs).mockResolvedValue(true);

    renderModal();

    await waitFor(() => expect(isInSrs).toHaveBeenCalledWith('automatic'));
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: /add to srs/i })).toBeNull();
    });
  });

  it('captures focus sense, accepted answers, and cached dictionary snapshot when adding to learning', async () => {
    const onAddToLearning = vi.fn();
    vi.mocked(isInSrs).mockResolvedValue(false);
    vi.mocked(lookupRemoteDictionary).mockResolvedValue({
      query: 'ephemeral',
      elapsed_ms: 12,
      entries: [
        {
          dictionary_id: 1,
          dictionary_name: 'Local API',
          headword: 'ephemeral',
          definition_html: '<p>lasting briefly</p>',
          definition_page_html: '<article>lasting briefly</article>',
          definition_text: 'lasting briefly',
          asset_base_url: 'https://dict.example.test/',
          resolved_from: null,
        },
      ],
    });

    renderModal('ephemeral', { autoSearch: true, onAddToLearning });

    await waitFor(() =>
      expect(lookupRemoteDictionary).toHaveBeenCalledWith('ephemeral', expect.anything())
    );
    fireEvent.change(await screen.findByLabelText('Focus sense'), {
      target: { value: 'short-lived' },
    });
    fireEvent.change(screen.getByLabelText('Accepted answers'), {
      target: { value: 'brief, fleeting' },
    });
    fireEvent.click(screen.getByRole('button', { name: /add to learning/i }));

    await waitFor(() =>
      expect(onAddToLearning).toHaveBeenCalledWith(
        expect.objectContaining({
          lemma: 'ephemeral',
          surface: 'ephemeral',
          focus_sense: 'short-lived',
          accepted_answers: ['brief', 'fleeting'],
          dictionary_name: 'Local API',
          entry_headword: 'ephemeral',
          prompt_snapshot: {
            query: 'ephemeral',
            html: '<article>lasting briefly</article>',
            text: 'lasting briefly',
          },
        })
      )
    );
  });

  it('isolates the typed focus and ignores late results when switching words', async () => {
    vi.mocked(isInSrs).mockResolvedValue(false);
    const onAddToLearning = vi.fn();
    let finish!: () => void;
    vi.mocked(lookupRemoteDictionary)
      .mockReset()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = () => resolve({ query: 'run', entries: [], elapsed_ms: 1 });
          })
      );
    renderModal('run', { surface: 'running', autoSearch: true, onAddToLearning });
    fireEvent.change(await screen.findByLabelText('Focus sense'), {
      target: { value: 'move quickly' },
    });
    fireEvent.change(screen.getByLabelText('Accepted answers'), { target: { value: 'jog' } });
    await waitFor(() => expect(finish).toBeDefined());
    fireEvent.change(screen.getByPlaceholderText('Look up a word'), { target: { value: 'walk' } });
    finish();
    const focus = (await screen.findByLabelText('Focus sense')) as HTMLInputElement;
    expect(focus.value).toBe('');
    expect((screen.getByLabelText('Accepted answers') as HTMLInputElement).value).toBe('');
    fireEvent.change(focus, { target: { value: 'go by foot' } });
    fireEvent.click(screen.getByRole('button', { name: /add to learning/i }));
    expect(onAddToLearning).toHaveBeenCalledWith(
      expect.objectContaining({
        lemma: 'walk',
        surface: 'walk',
        focus_sense: 'go by foot',
        accepted_answers: [],
        prompt_snapshot: { query: 'walk', html: null, text: null },
      })
    );
  });

  it('reports existing learning cards without claiming the focus was replaced', async () => {
    const onAddToLearning = vi.fn(async () => ({ already_scheduled: true }));
    vi.mocked(isInSrs).mockResolvedValue(false);
    vi.mocked(lookupRemoteDictionary).mockResolvedValue({
      query: 'resilient',
      elapsed_ms: 12,
      entries: [
        {
          dictionary_id: 1,
          dictionary_name: 'Local API',
          headword: 'resilient',
          definition_html: '<p>able to recover</p>',
          definition_page_html: '<article>able to recover</article>',
          definition_text: 'able to recover',
          asset_base_url: 'https://dict.example.test/',
          resolved_from: null,
        },
      ],
    });

    renderModal('resilient', { autoSearch: true, onAddToLearning });

    fireEvent.change(await screen.findByLabelText('Focus sense'), {
      target: { value: 'able to recover after difficulty' },
    });
    fireEvent.click(screen.getByRole('button', { name: /add to learning/i }));

    expect(
      await screen.findByText(/already in learning; keeping the existing focus/i)
    ).toBeDefined();
  });
});

describe('WordLookupModal auto-search', () => {
  beforeEach(() => {
    vi.mocked(isInSrs).mockResolvedValue(false);
    vi.mocked(lookupRemoteDictionary).mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('fires the lookup automatically a beat after the user types', async () => {
    renderModal('', { autoSearch: false });

    fireEvent.change(screen.getByPlaceholderText('Look up a word'), {
      target: { value: 'serendipity' },
    });

    await waitFor(
      () => expect(lookupRemoteDictionary).toHaveBeenCalledWith('serendipity', expect.anything()),
      { timeout: 2000 }
    );
    expect(lookupRemoteDictionary).toHaveBeenCalledTimes(1);
  });

  it('does not repeat an immediate manual search after the debounce period', async () => {
    renderModal('');
    const input = screen.getByPlaceholderText('Look up a word');
    fireEvent.change(input, { target: { value: 'alpha' } });
    fireEvent.keyDown(input, { key: 'Enter', code: 'Enter', keyCode: 13 });
    await waitFor(() => expect(lookupRemoteDictionary).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, AUTO_SEARCH_SETTLE_MS));
    expect(lookupRemoteDictionary).toHaveBeenCalledTimes(1);
  });

  it('refreshes for the selected dictionary', async () => {
    vi.mocked(listRemoteDictionaries).mockResolvedValueOnce([
      { slug: 'test', name: 'Test dictionary', indexUid: 'test', entryCount: 1, updatedAtMs: 0 },
    ]);
    renderModal('alpha');
    fireEvent.mouseDown(screen.getByRole('combobox'));
    fireEvent.click(await screen.findByText('Test dictionary'));
    await waitFor(() =>
      expect(lookupRemoteDictionary).toHaveBeenCalledWith(
        'alpha',
        expect.objectContaining({ dictionarySlug: 'test' })
      )
    );
  });

  it('shows dictionary list errors before empty configuration hints', async () => {
    vi.mocked(listRemoteDictionaries).mockRejectedValueOnce(new Error('list unavailable'));
    renderModal('alpha');
    await screen.findByText(/list unavailable/);
    expect(screen.queryByText('No API dictionaries configured')).toBeNull();
  });

  it('does not auto-search the initial query when autoSearch is off', async () => {
    renderModal('automatic');

    // Let the isInSrs effect settle, then give the debounce window time to (not) fire.
    await waitFor(() => expect(isInSrs).toHaveBeenCalledWith('automatic'));
    await new Promise((resolve) => setTimeout(resolve, AUTO_SEARCH_SETTLE_MS));

    expect(lookupRemoteDictionary).not.toHaveBeenCalled();
  });
});

describe('WordLookupModal manual dictionary reports', () => {
  beforeEach(() => {
    vi.mocked(isTauri).mockReturnValue(true);
    vi.mocked(isInSrs).mockResolvedValue(false);
    vi.mocked(lookupRemoteDictionary).mockReset();
    vi.mocked(reportDictionaryMiss).mockClear();
    vi.mocked(listRemoteDictionaries).mockResolvedValueOnce([
      { slug: 'oald', name: 'Oxford', indexUid: 'oald', entryCount: 1, updatedAtMs: 0 },
    ]);
  });

  afterEach(() => {
    cleanup();
  });

  it('shows Report missing word for an empty lookup and sends only on submit', async () => {
    vi.mocked(lookupRemoteDictionary).mockResolvedValue({
      query: 'zzmissing',
      entries: [],
      elapsed_ms: 1,
    });
    renderModal('zzmissing', { autoSearch: true });

    const button = await screen.findByRole('button', { name: /report missing word/i });
    expect(screen.queryByRole('button', { name: /report a problem/i })).toBeNull();
    expect(reportDictionaryMiss).not.toHaveBeenCalled();

    fireEvent.mouseDown(screen.getByRole('combobox'));
    fireEvent.click(await screen.findByText('Oxford'));
    await waitFor(() =>
      expect(lookupRemoteDictionary).toHaveBeenCalledWith(
        'zzmissing',
        expect.objectContaining({ dictionarySlug: 'oald' })
      )
    );
    await waitFor(() => expect(button.isConnected).toBe(false));

    fireEvent.click(await screen.findByRole('button', { name: /report missing word/i }));
    fireEvent.change(await screen.findByLabelText('Word you meant'), {
      target: { value: 'missing' },
    });
    expect(reportDictionaryMiss).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));

    await waitFor(() => expect(reportDictionaryMiss).toHaveBeenCalledTimes(1));
    expect(reportDictionaryMiss).toHaveBeenCalledWith(
      expect.objectContaining({
        query: 'zzmissing',
        dictionary: 'oald',
        kind: 'not_found',
        expected: 'missing',
        returned: [],
      })
    );
  });

  it('keeps the wrong result and display problem options when entries exist', async () => {
    vi.mocked(lookupRemoteDictionary).mockResolvedValue({
      query: 'recieve',
      elapsed_ms: 1,
      entries: [
        {
          lookup_key: 'relieve',
          dictionary_slug: 'oald',
          dictionary_id: 1,
          dictionary_name: 'Oxford',
          headword: 'relieve',
          definition_html: '<p>relieve</p>',
          definition_page_html: '<article>relieve</article>',
          definition_text: 'relieve',
          asset_base_url: 'https://dict.example.test/',
          resolved_from: null,
        },
      ],
    });
    renderModal('recieve', { autoSearch: true });

    fireEvent.click(await screen.findByRole('button', { name: /report a problem/i }));
    expect(await screen.findByRole('radio', { name: /wrong result/i })).toBeDefined();
    expect(screen.getByRole('radio', { name: /display problem/i })).toBeDefined();
    expect(screen.queryByRole('button', { name: /report missing word/i })).toBeNull();
    expect(reportDictionaryMiss).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('radio', { name: /display problem/i }));
    fireEvent.click(screen.getByRole('button', { name: /send report/i }));
    await waitFor(() =>
      expect(reportDictionaryMiss).toHaveBeenCalledWith(
        expect.objectContaining({
          query: 'recieve',
          dictionary: 'oald',
          kind: 'bad_render',
          returned: ['relieve'],
        })
      )
    );
  });
});

describe('buildDictionaryFrameSrcDoc', () => {
  it('injects a dictionary API base URL before linked resources', () => {
    const html =
      '<!doctype html><html><head><link rel="stylesheet" href="/static/dict.css"></head><body></body></html>';

    expect(buildDictionaryFrameSrcDoc(html, 'https://dict.example.test')).toContain(
      '<head><base href="https://dict.example.test/"><link'
    );
  });

  it('wraps fragments so relative resources do not resolve against the packaged app', () => {
    expect(
      buildDictionaryFrameSrcDoc('<img src="audio/speaker.svg">', 'https://dict.example.test/api')
    ).toBe(
      '<!doctype html><html><head><base href="https://dict.example.test/api/"></head><body><img src="audio/speaker.svg"></body></html>'
    );
  });

  it('keeps API-provided base tags intact', () => {
    const html =
      '<html><head><base href="https://cdn.example.test/"><link href="dict.css"></head></html>';

    expect(buildDictionaryFrameSrcDoc(html, 'https://dict.example.test')).toBe(html);
  });
});
