'use client';

import { useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Alert, Button, Empty, Space } from 'antd';
import { useWordStore } from '@/app/stores/wordStore';
import { isTauri } from '@/app/lib/ipc';
import type { ListWordsFilter, WordState } from '@/app/lib/words/types';
import {
  useBulkUnmarkMutation,
  useMarkKnownMutation,
  useSetNoteMutation,
  useSetStateMutation,
  useUnmarkMutation,
  useWordsQuery,
} from '@/app/lib/words/useWords';
import { useDebouncedValue } from './useDebouncedValue';
import { WordsTable } from './WordsTable';
import { WordsToolbar, type StateFilter } from './WordsToolbar';

interface WordsViewProps {
  onSwitchToReader?: () => void;
  /** Open the full word-profile drawer for a lemma. */
  onDrillLemma?: (lemma: string) => void;
}

export function WordsView({ onSwitchToReader, onDrillLemma }: WordsViewProps) {
  const { message, modal } = AntApp.useApp();
  const [stateFilter, setStateFilter] = useState<StateFilter>('all');
  const [sources, setSources] = useState<string[]>([]);
  const [searchPrefix, setSearchPrefix] = useState('');
  const [selectedLemmas, setSelection] = useState<Set<string>>(new Set());
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const debouncedSearch = useDebouncedValue(searchPrefix, 300);

  const filter = useMemo<ListWordsFilter>(() => {
    const states: WordState[] =
      stateFilter === 'all' ? ['unknown', 'learning', 'known'] : [stateFilter];
    const trimmed = debouncedSearch.trim().toLowerCase();
    return {
      states,
      sources: sources.length > 0 ? sources : undefined,
      searchPrefix: trimmed.length > 0 ? trimmed : undefined,
    };
  }, [stateFilter, sources, debouncedSearch]);

  const { data: rows = [], isFetching, error } = useWordsQuery(filter);

  // Only visible rows can be submitted, including during a refetch or prefix debounce.
  const selection = useMemo(
    () =>
      new Set(
        searchPrefix === debouncedSearch && selectedLemmas.size
          ? rows.filter((row) => selectedLemmas.has(row.lemma)).map((row) => row.lemma)
          : []
      ),
    [rows, selectedLemmas, searchPrefix, debouncedSearch]
  );

  const unmarkMut = useUnmarkMutation();
  const bulkUnmarkMut = useBulkUnmarkMutation();
  const markKnownMut = useMarkKnownMutation();
  const setStateMut = useSetStateMutation();
  const setNoteMut = useSetNoteMutation();

  const hasActiveFilters =
    stateFilter !== 'all' || sources.length > 0 || debouncedSearch.trim().length > 0;

  // Keyboard shortcuts scoped to the Words view.
  const requestBulkUnmark = () => {
    const lemmas = Array.from(selection);
    if (lemmas.length === 0) return;
    modal.confirm({
      title: `Unmark ${lemmas.length} word${lemmas.length === 1 ? '' : 's'}?`,
      content: 'They will need to be marked known again from the reader or by re-seeding.',
      okButtonProps: { danger: true },
      okText: 'Unmark',
      onOk: async () => {
        try {
          await bulkUnmarkMut.mutateAsync(lemmas);
          setSelection(new Set());
          message.success(`Unmarked ${lemmas.length} word${lemmas.length === 1 ? '' : 's'}`);
        } catch (err) {
          message.error(`Bulk unmark failed: ${err}`);
        }
      },
    });
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tgt = e.target as HTMLElement | null;
      const tag = tgt?.tagName;
      const inForm = tag === 'INPUT' || tag === 'TEXTAREA' || (tgt?.isContentEditable ?? false);

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if (e.key === 'Escape' && !inForm) {
        if (selection.size > 0) setSelection(new Set());
        else if (searchPrefix.length > 0) setSearchPrefix('');
        return;
      }
      if ((e.key === 'Delete' || e.key === 'Backspace') && !inForm && selection.size > 0) {
        e.preventDefault();
        requestBulkUnmark();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selection, searchPrefix]);

  const onAdd = async (lemma: string) => {
    try {
      const words = useWordStore.getState();
      if (words.isKnown(lemma)) {
        message.info('Already in your known words');
        return;
      }
      if (words.isLearning(lemma)) {
        const confirmed = await modal.confirm({
          title: `Mark "${lemma}" as known?`,
          content:
            'This word is currently in Learning. It will be marked as known from the manual list.',
          okText: 'Mark known',
        });
        if (!confirmed) return;
      }
      await markKnownMut.mutateAsync({ lemma, source: 'manual_list' });
      message.success(`Added "${lemma}" to known words`);
    } catch (err) {
      message.error(`Add word failed: ${err}`);
    }
  };

  const onUnmark = async (lemma: string) => {
    try {
      await unmarkMut.mutateAsync(lemma);
      setSelection((s) => {
        if (!s.has(lemma)) return s;
        const next = new Set(s);
        next.delete(lemma);
        return next;
      });
    } catch (err) {
      message.error(`Unmark failed: ${err}`);
    }
  };

  const onStateChange = async (lemma: string, state: WordState) => {
    try {
      await setStateMut.mutateAsync({ lemma, state });
    } catch (err) {
      message.error(`State change failed: ${err}`);
    }
  };

  const onNoteSave = async (lemma: string, note: string | null) => {
    try {
      await setNoteMut.mutateAsync({ lemma, note });
    } catch (err) {
      message.error(`Save note failed: ${err}`);
    }
  };

  return (
    <div className="page wide" style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <div className="page-header">
        <div>
          <div className="page-eyebrow">Your vocabulary</div>
          <h1 className="page-title">
            Words<em>.</em>
          </h1>
          <p className="page-sub">
            Browse, search, and edit unknown, learning, and known vocabulary. Reader highlights
            learning words separately from fresh unknown words; the sidebar known count still
            reflects only confirmed known rows.
          </p>
        </div>
      </div>

      {!isTauri() && (
        <Alert
          type="info"
          showIcon
          message="Running in browser dev — word management requires the Tauri shell."
        />
      )}

      {error && (
        <Alert
          type="error"
          showIcon
          message={`Failed to load words: ${(error as Error).message}`}
        />
      )}

      <WordsToolbar
        stateFilter={stateFilter}
        onStateFilterChange={(v) => {
          setStateFilter(v);
          setSelection(new Set());
        }}
        sources={sources}
        onSourcesChange={(v) => {
          setSources(v);
          setSelection(new Set());
        }}
        search={searchPrefix}
        onSearchChange={(prefix) => {
          setSearchPrefix(prefix);
          setSelection(new Set());
        }}
        onAdd={onAdd}
        selectionCount={selection.size}
        onBulkUnmark={requestBulkUnmark}
        filteredCount={
          filter.searchPrefix && searchPrefix === debouncedSearch && !isFetching && !error
            ? rows.length
            : null
        }
        onFocusSearch={(el) => {
          searchInputRef.current = el;
        }}
      />

      {rows.length === 0 && !isFetching ? (
        hasActiveFilters ? (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="No words match your filters" />
        ) : (
          <Empty
            image={Empty.PRESENTED_IMAGE_SIMPLE}
            description={
              <Space orientation="vertical" size={8}>
                <span>No tracked words yet — import or read text to build the vocabulary list</span>
                {onSwitchToReader && (
                  <Button type="primary" onClick={onSwitchToReader}>
                    Open Reader
                  </Button>
                )}
              </Space>
            }
          />
        )
      ) : (
        <WordsTable
          rows={rows}
          loading={isFetching}
          selection={selection}
          onSelectionChange={setSelection}
          onUnmark={onUnmark}
          onStateChange={onStateChange}
          onNoteSave={onNoteSave}
          onDrillLemma={onDrillLemma}
        />
      )}
    </div>
  );
}
