import { describe, expect, it, vi } from 'vitest';
import { saveEpubWithChapters } from '../epub-import';
import type { EpubChapter, MaterialSummary, SaveMaterialInput, SaveMaterialOutput } from '../ipc';

const chapters: EpubChapter[] = [
  { index: 0, title: 'One', raw_text: 'alpha beta', tiptap_json: '{}', word_count: 2 },
  { index: 1, title: 'Two', raw_text: 'gamma delta', tiptap_json: '{}', word_count: 2 },
  { index: 2, title: 'Three', raw_text: 'epsilon zeta', tiptap_json: '{}', word_count: 2 },
];

function output(id: number): SaveMaterialOutput {
  return { material_id: id, unknown_count_at_import: 1, total_tokens: 2, unique_tokens: 2 };
}

describe('saveEpubWithChapters', () => {
  it('keeps successful chapters identifiable when a later chapter save fails', async () => {
    const savedInputs: SaveMaterialInput[] = [];
    const saveMaterial = vi.fn(async (input: SaveMaterialInput) => {
      savedInputs.push(input);
      if (input.source_kind === 'epub') return output(100);
      if (input.chapter_index === 1) throw new Error('chapter write failed');
      return output(200 + (input.chapter_index ?? 0));
    });
    const listChildMaterials = vi.fn(async (): Promise<MaterialSummary[]> => [
      chapterSummary(201, 0, 'One'),
      chapterSummary(203, 2, 'Three'),
    ]);

    const result = await saveEpubWithChapters(
      { suggestedTitle: 'Book', originPath: '/tmp/book.epub', chapters },
      { saveMaterial, listChildMaterials }
    );

    expect(result.bookId).toBe(100);
    expect(result.pickerChapters.map((chapter) => chapter.title)).toEqual(['One', 'Three']);
    expect(result.savedChapters.map((chapter) => chapter.title)).toEqual(['One', 'Three']);
    expect(result.failedChapters).toEqual([
      { index: 1, title: 'Two', error: 'Error: chapter write failed' },
    ]);
    expect(savedInputs.filter((input) => input.source_kind === 'epub_chapter')).toHaveLength(3);
  });
});

function chapterSummary(id: number, chapterIndex: number, title: string): MaterialSummary {
  return {
    id,
    title,
    source_kind: 'epub_chapter',
    total_tokens: 2,
    unique_tokens: 2,
    unknown_count: 1,
    unknown_count_at_import: 1,
    created_at: 0,
    read_at: null,
    parent_material_id: 100,
    chapter_index: chapterIndex,
  };
}
