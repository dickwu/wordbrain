import type { EpubChapter, SaveMaterialOutput } from '@/app/lib/ipc';
import { saveMaterial, type SaveMaterialInput } from '@/app/lib/ipc';
import { buildMaterialInput } from '@/app/lib/material-builder';

export interface EpubImportPayload {
  suggestedTitle: string;
  originPath: string | null;
  chapters: EpubChapter[];
}

export interface EpubChapterImportFailure {
  index: number;
  title: string;
  error: string;
}

export type SavedEpubChapter = EpubChapter & { materialId: number };

export interface EpubImportResult {
  bookId: number;
  pickerChapters: SavedEpubChapter[];
  failedChapters: EpubChapterImportFailure[];
}

interface EpubImportDeps {
  saveMaterial?: (input: SaveMaterialInput) => Promise<SaveMaterialOutput>;
}

export async function saveEpubWithChapters(
  payload: EpubImportPayload,
  deps: EpubImportDeps = {}
): Promise<EpubImportResult> {
  const save = deps.saveMaterial ?? saveMaterial;
  const { chapters, suggestedTitle, originPath } = payload;
  const aggregateRaw = chapters.map((c) => c.raw_text).join('\n\n');
  const bookInput = buildMaterialInput({
    title: suggestedTitle,
    raw: aggregateRaw,
    sourceKind: 'epub',
    originPath,
    tiptapJson: {
      type: 'doc',
      content: [
        {
          type: 'paragraph',
          content: [
            {
              type: 'text',
              text: `${suggestedTitle} — ${chapters.length} chapters. Open a chapter from the picker.`,
            },
          ],
        },
      ],
    },
  });
  const bookOut = await save(bookInput);

  const pickerChapters: SavedEpubChapter[] = [];
  const failedChapters: EpubChapterImportFailure[] = [];
  for (const chapter of chapters) {
    try {
      const tiptapJson = safeParseTiptap(chapter.tiptap_json) ?? {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'text', text: chapter.raw_text }] }],
      };
      const chapterInput = buildMaterialInput({
        title: chapter.title,
        raw: chapter.raw_text,
        sourceKind: 'epub_chapter',
        originPath,
        tiptapJson,
      });
      chapterInput.parent_material_id = bookOut.material_id;
      chapterInput.chapter_index = chapter.index;
      const saved = await save(chapterInput);
      pickerChapters.push({ ...chapter, materialId: saved.material_id });
    } catch (err) {
      failedChapters.push({
        index: chapter.index,
        title: chapter.title,
        error: String(err),
      });
    }
  }

  return {
    bookId: bookOut.material_id,
    pickerChapters,
    failedChapters,
  };
}

function safeParseTiptap(raw: string): unknown | null {
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}
