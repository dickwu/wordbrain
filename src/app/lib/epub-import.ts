import type { EpubChapter, MaterialSummary, SaveMaterialOutput } from '@/app/lib/ipc';
import { listChildMaterials, saveMaterial, type SaveMaterialInput } from '@/app/lib/ipc';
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

export interface EpubImportResult {
  bookId: number;
  savedChapters: MaterialSummary[];
  pickerChapters: EpubChapter[];
  failedChapters: EpubChapterImportFailure[];
}

interface EpubImportDeps {
  saveMaterial?: (input: SaveMaterialInput) => Promise<SaveMaterialOutput>;
  listChildMaterials?: (bookId: number) => Promise<MaterialSummary[]>;
}

export async function saveEpubWithChapters(
  payload: EpubImportPayload,
  deps: EpubImportDeps = {}
): Promise<EpubImportResult> {
  const save = deps.saveMaterial ?? saveMaterial;
  const listChildren = deps.listChildMaterials ?? listChildMaterials;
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

  const successfulChapters: EpubChapter[] = [];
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
      await save(chapterInput);
      successfulChapters.push(chapter);
    } catch (err) {
      failedChapters.push({
        index: chapter.index,
        title: chapter.title,
        error: String(err),
      });
    }
  }

  const savedChapters = await listChildren(bookOut.material_id).catch(() => []);
  const savedIndexes = new Set(
    savedChapters
      .map((chapter) => chapter.chapter_index)
      .filter((index): index is number => index !== null)
  );
  const pickerChapters =
    savedIndexes.size > 0
      ? successfulChapters.filter((chapter) => savedIndexes.has(chapter.index))
      : successfulChapters;

  return {
    bookId: bookOut.material_id,
    savedChapters,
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
