import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';
import { WordsTable } from '../WordsTable';
import { practiceCountFromUsage, type WordRecord } from '@/app/lib/words/types';

function rec(overrides: Partial<WordRecord>): WordRecord {
  return {
    id: 1,
    lemma: 'alpha',
    state: 'learning',
    stateSource: 'manual',
    freqRank: 100,
    exposureCount: 0,
    usageCount: 0,
    markedKnownAt: null,
    userNote: null,
    materialCount: 0,
    ...overrides,
  };
}

function renderTable(rows: WordRecord[]) {
  return render(
    <ConfigProvider>
      <AntApp>
        <WordsTable
          rows={rows}
          loading={false}
          selection={new Set()}
          onSelectionChange={() => {}}
          onUnmark={() => {}}
          onStateChange={() => {}}
          onNoteSave={() => {}}
        />
      </AntApp>
    </ConfigProvider>
  );
}

describe('practiceCountFromUsage', () => {
  it('preserves actual practice counts without a mastery cap', () => {
    expect(practiceCountFromUsage(25)).toBe(25);
    expect(practiceCountFromUsage(10)).toBe(10);
    expect(practiceCountFromUsage(11)).toBe(11);
  });
  it('floors negatives + non-finite to 0', () => {
    expect(practiceCountFromUsage(-1)).toBe(0);
    expect(practiceCountFromUsage(NaN)).toBe(0);
    expect(practiceCountFromUsage(Infinity)).toBe(0);
  });
  it('floors fractional counts to whole persisted evidence', () => {
    expect(practiceCountFromUsage(3.8)).toBe(3);
  });
});

describe('WordsTable practice-count column', () => {
  it('renders a Practice count header', () => {
    renderTable([rec({ usageCount: 3 })]);
    expect(screen.getByText('Practice count')).toBeDefined();
  });

  it('renders the actual practice count as evidence without a mastery cap', () => {
    renderTable([
      rec({ id: 1, lemma: 'alpha', usageCount: 0 }),
      rec({ id: 2, lemma: 'bravo', usageCount: 1 }),
      rec({ id: 3, lemma: 'charlie', usageCount: 25 }),
    ]);
    expect(screen.getByLabelText('0 practice uses')).toBeDefined();
    expect(screen.getByLabelText('1 practice use')).toBeDefined();
    expect(screen.getByLabelText('25 practice uses')).toBeDefined();
    expect(screen.getByText('0 uses')).toBeDefined();
    expect(screen.getByText('1 use')).toBeDefined();
    expect(screen.getByText('25 uses')).toBeDefined();
  });
});
