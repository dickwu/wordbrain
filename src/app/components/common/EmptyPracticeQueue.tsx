'use client';

import { useState } from 'react';
import { Button, Empty } from 'antd';
import { WordLookupModal } from '@/app/components/dictionary/WordLookupModal';

export function EmptyPracticeQueue({ onRefresh }: { onRefresh: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <Empty
      image={Empty.PRESENTED_IMAGE_SIMPLE}
      description="No practice words yet. Add a word to Learning from the dictionary."
    >
      <Button onClick={() => setOpen(true)}>Add a learning target</Button>
      {open && (
        <WordLookupModal
          visible
          initialQuery=""
          onClose={() => {
            setOpen(false);
            onRefresh();
          }}
        />
      )}
    </Empty>
  );
}
