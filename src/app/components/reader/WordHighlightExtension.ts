import { Extension } from '@tiptap/core';
import { Plugin, PluginKey } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { tokenize } from '@/app/lib/tokenizer';

export interface WordHighlightClickPayload {
  lemma: string;
  surface: string;
  state: WordHighlightState;
  from: number;
  to: number;
  /** Client-space coordinates of the clicked span, useful for popover anchors. */
  rect: { x: number; y: number; width: number; height: number };
}

export type WordHighlightState = 'known' | 'learning' | 'unknown';

export interface WordHighlightOptions {
  getState?: (lemma: string, surface: string) => WordHighlightState;
  isKnown?: (lemma: string, surface: string) => boolean;
  onClickUnknown?: (payload: WordHighlightClickPayload) => void;
}

export const wordHighlightPluginKey = new PluginKey<DecorationSet>('wordHighlight');

/** Rebuild-signal: dispatch `tr.setMeta(wordHighlightPluginKey, REBUILD)` after marking known. */
export const WORD_HIGHLIGHT_REBUILD = 'rebuild';

function buildDecorations(
  doc: ProseMirrorNode,
  getState: (lemma: string, surface: string) => WordHighlightState
): DecorationSet {
  const decorations: Decoration[] = [];
  doc.descendants((node, pos) => {
    if (!node.isText || !node.text) return;
    const tokens = tokenize(node.text);
    for (const t of tokens) {
      const state = getState(t.lemma, t.surface);
      if (state === 'known') continue;
      const from = pos + t.start;
      const to = pos + t.end;
      decorations.push(
        Decoration.inline(
          from,
          to,
          {
            class: `wb-word wb-word--${state}`,
            'data-lemma': t.lemma,
            'data-surface': t.surface,
            'data-state': state,
          },
          { lemma: t.lemma, surface: t.surface, state }
        )
      );
    }
  });
  return DecorationSet.create(doc, decorations);
}

export const WordHighlightExtension = Extension.create<WordHighlightOptions>({
  name: 'wordHighlight',

  addOptions() {
    return {
      getState: undefined,
      isKnown: undefined,
      onClickUnknown: undefined,
    };
  },

  addProseMirrorPlugins() {
    const options = this.options;
    const getState = (lemma: string, surface: string): WordHighlightState => {
      if (options.getState) return options.getState(lemma, surface);
      return options.isKnown?.(lemma, surface) ? 'known' : 'unknown';
    };

    return [
      new Plugin<DecorationSet>({
        key: wordHighlightPluginKey,
        state: {
          init(_, { doc }) {
            return buildDecorations(doc, getState);
          },
          apply(tr, old) {
            if (tr.docChanged || tr.getMeta(wordHighlightPluginKey) === WORD_HIGHLIGHT_REBUILD) {
              return buildDecorations(tr.doc, getState);
            }
            return old.map(tr.mapping, tr.doc);
          },
        },
        props: {
          decorations(state) {
            return wordHighlightPluginKey.getState(state) ?? null;
          },
          handleClick(view, _pos, event) {
            const target = event.target as HTMLElement | null;
            if (!target || !target.classList.contains('wb-word')) return false;
            const lemma = target.getAttribute('data-lemma');
            const surface = target.getAttribute('data-surface');
            const state = target.getAttribute('data-state') as WordHighlightState | null;
            if (!lemma || !surface) return false;
            if (!options.onClickUnknown) return false;
            const rect = target.getBoundingClientRect();
            const posAtDom = view.posAtDOM(target, 0);
            options.onClickUnknown({
              lemma,
              surface,
              state: state === 'learning' ? 'learning' : 'unknown',
              from: posAtDom,
              to: posAtDom + surface.length,
              rect: { x: rect.x, y: rect.y, width: rect.width, height: rect.height },
            });
            return true;
          },
        },
      }),
    ];
  },
});
