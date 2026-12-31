import { expect, it } from 'vitest';
import { chapterUnknownRatio } from '../EpubChapterPicker';
import { useWordStore } from '@/app/stores/wordStore';

it('matches the saved unknown / unique ratio with known and learning words', () => {
  useWordStore.setState({ known: new Set(['apple']), learning: new Set(['book']) });
  expect(chapterUnknownRatio('apple book book chair')).toBe(1 / 3);
});
