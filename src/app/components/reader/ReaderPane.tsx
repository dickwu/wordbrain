'use client';

import { useEditor, EditorContent, type JSONContent } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  WordHighlightExtension,
  wordHighlightPluginKey,
  WORD_HIGHLIGHT_REBUILD,
  type WordHighlightClickPayload,
} from './WordHighlightExtension';
import { useWordStore, getReaderTokenState } from '@/app/stores/wordStore';
import { recoveryStorageKey } from '@/app/lib/recovery-storage';
import { lemmatize, tokenize } from '@/app/lib/tokenizer';
import { WordLookupModal, normalizeLookupQuery } from '@/app/components/dictionary/WordLookupModal';

interface ReaderPaneProps {
  initialContent?: string;
  materialId?: number | null;
  onRead?: (id: number) => void;
  onSelectionLemma?: (lemma: string | null) => void;
  onRestoreScratch?: (source: string) => void;
  onSaveCopy?: (text: string, doc: JSONContent) => Promise<boolean>;
  placeholder?: string;
  /** Optional hook: called when the word card's "Related docs" button is clicked. */
  onDrillLemma?: (lemma: string) => void;
}

// Keep editor state and undo history separate even for two identical texts.
// An overwritten story may also reuse its material id with different text.
export function ReaderPane(props: ReaderPaneProps) {
  const key = recoveryStorageKey(`reader:${props.materialId ?? 'scratch'}`);
  const source = props.initialContent ?? '';
  const scratch = useMemo(() => {
    const drafts = readDrafts(recoveryStorageKey('reader:scratch'));
    if (props.materialId == null) drafts.delete(source);
    return [...drafts.keys()];
  }, [props.materialId, source]);
  return (
    <>
      {props.onRestoreScratch &&
        scratch.map((text) => (
          <button
            key={text}
            className="btn ghost sm"
            type="button"
            onClick={() => props.onRestoreScratch?.(text)}
          >
            Restore draft · {text.trim().slice(0, 48) || 'Untitled'}
          </button>
        ))}
      <ReaderDocument key={`${key}:${source}`} draftKey={key} {...props} />
    </>
  );
}

// Bucket versions by material, and keep unarchived texts independently
// recoverable. Storage can be full or unavailable in private browsing.
const volatileDrafts = new Map<string, Map<string, JSONContent>>();

function readDrafts(key: string): Map<string, JSONContent> {
  const memory = volatileDrafts.get(key);
  if (memory) return new Map(memory);
  try {
    const rows = JSON.parse(localStorage.getItem(key) ?? '[]');
    return new Map(
      rows.filter(
        ([source, doc]: [string, JSONContent]) => typeof source === 'string' && doc?.type === 'doc'
      )
    );
  } catch {
    return new Map();
  }
}

function ReaderDocument({
  draftKey: key,
  materialId,
  onRead,
  onSelectionLemma,
  onSaveCopy,
  initialContent = '',
  placeholder = 'Paste or type English text here — unknown words will be highlighted as you go.',
  onDrillLemma,
}: ReaderPaneProps & { draftKey: string }) {
  const [lookup, setLookup] = useState<WordHighlightClickPayload | null>(null);
  const [drafts] = useState(() => readDrafts(key));
  const [draft] = useState(() => drafts.get(initialContent));
  const [dirty, setDirty] = useState(!!draft);
  const [saving, setSaving] = useState(false);
  const [temporary, setTemporary] = useState(volatileDrafts.has(key));
  const recorded = useRef(false);
  const storeDraft = (doc: JSONContent | null) => {
    setDirty(!!doc);
    if (doc) drafts.set(initialContent, doc);
    else drafts.delete(initialContent);
    try {
      if (drafts.size) localStorage.setItem(key, JSON.stringify([...drafts]));
      else localStorage.removeItem(key);
      volatileDrafts.delete(key);
      setTemporary(false);
    } catch {
      volatileDrafts.set(key, drafts);
      setTemporary(true);
    }
  };
  const version = useWordStore((s) => s.version);
  const paintBudgetRef = useRef<number>(0);

  const editor = useEditor({
    extensions: [
      StarterKit,
      Placeholder.configure({ placeholder }),
      WordHighlightExtension.configure({
        getState: getReaderTokenState,
        onClickUnknown: setLookup,
      }),
    ],
    content: draft ?? initialContent,
    immediatelyRender: false,
    editorProps: {
      attributes: {
        class: 'wb-reader-surface',
      },
    },
    onUpdate: ({ editor: instance }) => {
      storeDraft(instance.getJSON());
    },
  });

  useEffect(() => {
    if (!editor || !onSelectionLemma) return;
    const surface = editor.view.dom;
    const updateSelection = () => {
      const selection = window.getSelection();
      if (
        !selection ||
        selection.isCollapsed ||
        !surface.contains(selection.anchorNode) ||
        !surface.contains(selection.focusNode)
      ) {
        onSelectionLemma(null);
        return;
      }
      const tokens = tokenize(selection.toString());
      onSelectionLemma(tokens.length === 1 ? tokens[0].lemma : null);
    };
    document.addEventListener('selectionchange', updateSelection);
    return () => {
      document.removeEventListener('selectionchange', updateSelection);
      onSelectionLemma(null);
    };
  }, [editor, onSelectionLemma]);

  // Record on display, while IPC is still available. Imports which never
  // mount Reader do not count. React's effect replay must not double-count.
  useEffect(() => {
    if (!editor || materialId == null || !onRead || recorded.current) return;
    recorded.current = true;
    onRead(materialId);
  }, [editor, materialId, onRead]);

  function discard() {
    editor?.commands.setContent(initialContent, { emitUpdate: false });
    storeDraft(null);
  }

  async function saveCopy() {
    if (!editor || !onSaveCopy || saving) return;
    const doc = editor.state.doc;
    setSaving(true);
    try {
      const saved = await onSaveCopy(editor.getText(), editor.getJSON());
      if (saved && !editor.isDestroyed && editor.state.doc === doc) discard();
    } finally {
      setSaving(false);
    }
  }

  // Rebuild decorations whenever the known-set changes (mark-known mutations bump version).
  useEffect(() => {
    if (!editor) return;
    const start = performance.now();
    editor.view.dispatch(editor.state.tr.setMeta(wordHighlightPluginKey, WORD_HIGHLIGHT_REBUILD));
    paintBudgetRef.current = performance.now() - start;
  }, [editor, version]);

  // Log the initial paint time for the AC performance check.
  useEffect(() => {
    if (!editor) return;
    const t = performance.now();
    const handler = () => {
      const elapsed = performance.now() - t;
      paintBudgetRef.current = elapsed;
      if (elapsed > 500) {
        console.warn(`[wordbrain] highlight paint took ${elapsed.toFixed(1)} ms (budget 500 ms)`);
      }
    };
    editor.on('update', handler);
    return () => {
      editor.off('update', handler);
    };
  }, [editor]);

  const openSelectedWord = () => {
    const surface = window.getSelection?.()?.toString().trim() ?? '';
    const normalized = normalizeLookupQuery(surface);
    if (!normalized) return;
    setLookup({
      lemma: lemmatize(normalized),
      surface,
      state: getReaderTokenState(lemmatize(normalized), surface),
      from: 0,
      to: 0,
      rect: { x: 0, y: 0, width: 0, height: 0 },
    });
  };

  return (
    <div className="wb-reader-shell" onDoubleClick={openSelectedWord}>
      {dirty && (
        <div className="wb-reader-dirty" aria-live="polite">
          {temporary ? 'Draft kept for this session only' : 'Local draft'}
          {onSaveCopy && (
            <button
              type="button"
              className="btn ghost sm"
              disabled={saving || !editor || editor.isEmpty}
              onClick={() => void saveCopy()}
            >
              Save a copy
            </button>
          )}
          <button type="button" className="btn ghost sm" disabled={saving} onClick={discard}>
            Discard edits
          </button>
        </div>
      )}
      <EditorContent editor={editor} className="wb-reader-prose" />
      {lookup && editor && (
        <WordLookupModal
          visible={true}
          initialQuery={lookup.lemma}
          surface={lookup.surface}
          autoSearch={true}
          onClose={() => setLookup(null)}
          onShowLinked={onDrillLemma}
        />
      )}
      <style>{`
        .wb-reader-shell { position: relative; }
        .wb-reader-dirty {
          position: sticky;
          top: 0;
          z-index: 2;
          float: right;
          margin: 0 0 8px 12px;
          border: 1px solid var(--rule);
          border-radius: 999px;
          background: var(--paper-2);
          color: var(--ink-2);
          font-family: var(--sans);
          font-size: 11px;
          padding: 3px 8px;
        }
        .wb-reader-prose .ProseMirror,
        .wb-reader-prose .wb-reader-surface {
          font-family: var(--serif);
          font-size: 19px;
          line-height: 1.65;
          color: var(--ink);
          min-height: 360px;
          padding: 8px 0;
          outline: none;
          text-wrap: pretty;
          hanging-punctuation: first last;
        }
        .wb-reader-prose .ProseMirror p { margin: 0 0 1.2em; }
        .wb-reader-prose .ProseMirror p.is-editor-empty:first-child::before {
          color: var(--ink-4);
          font-style: italic;
          content: attr(data-placeholder);
          float: left;
          height: 0;
          pointer-events: none;
        }
      `}</style>
    </div>
  );
}
