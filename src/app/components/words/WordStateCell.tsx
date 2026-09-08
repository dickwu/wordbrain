'use client';

import { Select, Tag } from 'antd';
import type { WordRecord, WordState } from '@/app/lib/words/types';

interface WordStateCellProps {
  record: WordRecord;
  onChange: (lemma: string, state: WordState) => void;
}

const options = [
  { value: 'unknown', label: 'Unknown' },
  { value: 'known', label: 'Known' },
  { value: 'learning', label: 'Learning' },
];

export function WordStateCell({ record, onChange }: WordStateCellProps) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
      {record.state === 'unknown' && <Tag>unknown</Tag>}
      <Select<WordState>
        value={record.state}
        options={options}
        onChange={(v) => onChange(record.lemma, v)}
        size="small"
        style={{ width: 118 }}
      />
    </div>
  );
}
