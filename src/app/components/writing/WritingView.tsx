'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Alert, Button, Empty, Space, Tag, Typography, theme } from 'antd';
import { useEditor, EditorContent, type Editor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import {
  WordHighlightExtension,
  wordHighlightPluginKey,
  WORD_HIGHLIGHT_REBUILD,
  type WordHighlightClickPayload,
} from '@/app/components/reader/WordHighlightExtension';
import { useWordStore, getReaderTokenState } from '@/app/stores/wordStore';
import { lemmatize } from '@/app/lib/tokenizer';
import { WordLookupModal, normalizeLookupQuery } from '@/app/components/dictionary/WordLookupModal';
import {
  isTauri,
  recentPracticeWordsIpc,
  submitWriting,
  type WritingFeedbackIpc,
} from '@/app/lib/ipc';
import { useUsageStore } from '@/app/stores/usageStore';
import { recoveryStorageKey } from '@/app/lib/recovery-storage';
import { SynonymSpanExtension } from './SynonymSpanExtension';
import { WritingFeedbackPanel } from './WritingFeedbackPanel';
import { diffWords } from './diff';

const { Text } = Typography;

const WINDOW_DAYS_DEFAULT = 14;
const SIDEBAR_LIMIT = 50;
const WRITING_DRAFT_STORAGE_PREFIX = 'writingDraft:';

interface FrozenWritingSubmission {
  operationId: string;
  attemptId: string;
  rawText: string;
  tiptapJson: string;
}

interface WritingDraftState {
  wordId: number;
  lemma: string;
  rawText: string;
  tiptapJson: string;
  updatedAt: number;
  pending?: FrozenWritingSubmission | null;
  feedback?: WritingFeedbackIpc | null;
}

interface WritingTarget {
  id: number;
  lemma: string;
  usageCount: number | null;
  recovered?: boolean;
}

// Retry must stay reachable even if usage changed the sort order or the word
// left the learning set. Only inspect drafts belonging to this database.
function recoverTargets(queue: WritingTarget[]): WritingTarget[] {
  const recovered: WritingTarget[] = [];
  const prefix = recoveryStorageKey(WRITING_DRAFT_STORAGE_PREFIX);
  try {
    for (const key of Object.keys(window.localStorage)) {
      if (!key.startsWith(prefix)) continue;
      const id = Number(key.slice(prefix.length));
      if (!Number.isSafeInteger(id) || queue.some((row) => row.id === id)) continue;
      const draft = readWritingDraft(id);
      if (!draft?.lemma || (!draft.pending && !draft.feedback)) continue;
      recovered.push({
        id,
        lemma: draft.lemma,
        usageCount: draft.feedback?.new_usage_count ?? null,
        recovered: true,
      });
    }
  } catch {
    // Keep the normal practice queue available if storage access is disabled.
  }
  return [...recovered, ...queue];
}

interface WritingViewProps {
  /** Optional override of the recent-words window (default 14d). */
  windowDays?: number;
}

export function WritingView({ windowDays = WINDOW_DAYS_DEFAULT }: WritingViewProps) {
  const { message } = AntApp.useApp();
  const { token } = theme.useToken();
  const [recent, setRecent] = useState<WritingTarget[]>([]);
  const [loading, setLoading] = useState(false);
  const [activeIdx, setActiveIdx] = useState<number>(0);
  const [submitting, setSubmitting] = useState(false);
  const [feedback, setFeedback] = useState<WritingFeedbackIpc | null>(null);
  const [pendingSubmission, setPendingSubmission] = useState<FrozenWritingSubmission | null>(null);
  const [wordLookup, setWordLookup] = useState<WordHighlightClickPayload | null>(null);
  const activeWordRef = useRef<WritingTarget | null>(null);
  const version = useWordStore((s) => s.version);

  const fetchRecent = useCallback(async () => {
    if (!isTauri()) {
      setRecent([]);
      return;
    }
    setLoading(true);
    try {
      const rows = recoverTargets(await recentPracticeWordsIpc(windowDays, SIDEBAR_LIMIT));
      setRecent(rows);
      setActiveIdx((idx) => (idx >= rows.length ? 0 : idx));
    } catch (err) {
      setRecent(recoverTargets([]));
      setActiveIdx(0);
      message.error(`Practice words failed: ${err}`);
    } finally {
      setLoading(false);
    }
  }, [windowDays, message]);

  useEffect(() => {
    void fetchRecent();
  }, [fetchRecent]);

  const activeWord = recent[activeIdx] ?? null;
  useEffect(() => {
    activeWordRef.current = activeWord;
  }, [activeWord]);

  // Tiptap editor — same WordHighlight setup as ReaderPane so unknowns light
  // up live, plus our synonym span extension parses `[a, b, c]` brackets.
  const editor = useEditor({
    extensions: [
      StarterKit,
      Placeholder.configure({
        placeholder: 'Write a sentence using the highlighted target word — submit when ready.',
      }),
      WordHighlightExtension.configure({
        getState: getReaderTokenState,
        onClickUnknown: (payload) => setWordLookup(payload),
      }),
      SynonymSpanExtension.configure({
        onClickSynonym: (payload) =>
          setWordLookup({
            lemma: payload.lemma,
            surface: payload.lemma,
            state: getReaderTokenState(payload.lemma, payload.lemma),
            from: payload.from,
            to: payload.to,
            rect: payload.rect,
          }),
      }),
    ],
    content: '',
    immediatelyRender: false,
    editorProps: {
      attributes: { class: 'wb-reader-surface' },
    },
  });

  // Whenever active word IDENTITY changes, seed the editor with `"{word}: "`
  // and focus the cursor at the end so the user can type immediately. Keying
  // off `activeWord.id` keeps a `recent` refetch (which produces a new row
  // object with the same id) from clobbering an in-flight feedback panel.
  const activeWordId = activeWord?.id ?? null;
  const activeWordLemma = activeWord?.lemma ?? '';
  useEffect(() => {
    if (!editor || activeWordId === null) return;
    const saved = readWritingDraft(activeWordId);
    const seed = `${activeWordLemma}: `;
    setEditorContent(editor, saved?.tiptapJson, saved?.rawText ?? seed);
    editor.commands.focus('end');
    // Older builds could freeze a rejected, oversized submission or leave
    // an earlier submission attached to a newer edit.
    const pending = saved?.pending;
    const valid = pending && pending.tiptapJson === saved.tiptapJson && !tooLong(pending.rawText);
    setPendingSubmission(valid ? pending : null);
    setFeedback(
      saved?.feedback?.status === 'completed' ||
        (valid && saved?.feedback && saved.feedback.material_id > 0)
        ? saved.feedback
        : null
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editor, activeWordId]);

  useEffect(() => {
    if (!editor) return;
    const persist = () => {
      const word = activeWordRef.current;
      if (!word) return;
      // An edit starts a new draft. Only unchanged submissions can retry
      // their original operation or accept its rewrite.
      setPendingSubmission(null);
      setFeedback(null);
      writeWritingDraft(word.id, {
        wordId: word.id,
        lemma: word.lemma,
        rawText: editor.getText(),
        tiptapJson: JSON.stringify(editor.getJSON()),
        updatedAt: Date.now(),
      });
    };
    editor.on('update', persist);
    return () => {
      editor.off('update', persist);
    };
  }, [editor]);

  // Rebuild WordHighlight decorations whenever the known-set changes.
  useEffect(() => {
    if (!editor) return;
    editor.view.dispatch(editor.state.tr.setMeta(wordHighlightPluginKey, WORD_HIGHLIGHT_REBUILD));
  }, [editor, version]);

  const onSubmit = useCallback(async () => {
    if (!editor || !activeWord) return;
    const currentRaw = editor.getText().trim();
    const frozen = pendingSubmission ?? {
      operationId: makeClientId('writing-op'),
      attemptId: makeClientId('writing-attempt'),
      rawText: currentRaw,
      tiptapJson: JSON.stringify(editor.getJSON()),
    };
    const raw = frozen.rawText.trim();
    if (raw.length < 5) {
      message.warning('Write at least one full sentence first.');
      return;
    }
    if (tooLong(raw)) {
      message.warning('Shorten your sentence to 4,000 UTF-8 bytes or fewer.');
      return;
    }
    const draft: WritingDraftState = {
      wordId: activeWord.id,
      lemma: activeWord.lemma,
      rawText: frozen.rawText,
      tiptapJson: frozen.tiptapJson,
      updatedAt: Date.now(),
      pending: frozen,
      feedback: feedback?.operation_id === frozen.operationId ? feedback : null,
    };
    writeWritingDraft(activeWord.id, draft);
    setPendingSubmission(frozen);
    setFeedback(draft.feedback ?? null);

    if (!isTauri()) {
      const corrected = raw;
      const out: WritingFeedbackIpc = {
        operation_id: frozen.operationId,
        attempt_id: frozen.attemptId,
        status: 'completed',
        material_id: -1,
        corrected_text: corrected,
        diff_spans: diffWords(raw, corrected).map((d) => ({
          from: 0,
          to: 0,
          kind: d.op,
          text: d.text,
        })),
        usage_verdict: 'ambiguous',
        usage_explanation: '(dev mode — Tauri shell required for AI grading)',
        synonym_spans: [],
        new_usage_count: (activeWord.usageCount ?? 0) + 1,
      };
      setPendingSubmission(null);
      setFeedback(out);
      writeWritingDraft(activeWord.id, {
        ...draft,
        pending: null,
        feedback: out,
        updatedAt: Date.now(),
      });
      return;
    }
    setSubmitting(true);
    try {
      const out = await submitWriting({
        target_word_id: activeWord.id,
        raw_text: frozen.rawText,
        tiptap_json: frozen.tiptapJson,
        operation_id: frozen.operationId,
        attempt_id: frozen.attemptId,
      });
      if (out.operation_id !== frozen.operationId || out.attempt_id !== frozen.attemptId) {
        throw new Error('Feedback does not match this submission.');
      }
      const saved = readWritingDraft(activeWord.id);
      if (saved?.pending?.operationId === frozen.operationId) {
        const pending = out.status === 'pending_feedback' ? frozen : null;
        writeWritingDraft(activeWord.id, {
          ...saved,
          pending,
          feedback: out,
          updatedAt: Date.now(),
        });
        if (activeWordRef.current?.id === activeWord.id) {
          setPendingSubmission(pending);
          setFeedback(out);
        }
      }
      if (out.status === 'completed') {
        const confirmedUsageCount = Math.max(activeWord.usageCount ?? 0, out.new_usage_count);
        useUsageStore.getState().setUsage(activeWord.id, confirmedUsageCount);
        setRecent((rows) =>
          rows.map((row) =>
            row.id === activeWord.id
              ? {
                  ...row,
                  usageCount: Math.max(row.usageCount ?? 0, confirmedUsageCount),
                }
              : row
          )
        );
      }
    } catch (err) {
      message.error(`Writing submit failed for ${activeWord.lemma}: ${err}`);
    } finally {
      setSubmitting(false);
    }
  }, [editor, activeWord, pendingSubmission, feedback, message]);

  const finishFeedback = (accept: boolean) => {
    if (!editor || !activeWord || feedback?.status !== 'completed') return;
    const saved = readWritingDraft(activeWord.id);
    if (
      saved?.feedback?.operation_id !== feedback.operation_id ||
      saved.tiptapJson !== JSON.stringify(editor.getJSON())
    )
      return;
    if (accept) {
      editor.commands.setContent(feedback.corrected_text, { emitUpdate: false });
      editor.commands.focus('end');
    }
    clearWritingDraft(activeWord.id);
    setPendingSubmission(null);
    setFeedback(null);
  };

  const openSelectedWord = () => {
    const surface = window.getSelection?.()?.toString().trim() ?? '';
    const normalized = normalizeLookupQuery(surface);
    if (!normalized) return;
    setWordLookup({
      lemma: lemmatize(normalized),
      surface,
      state: getReaderTokenState(lemmatize(normalized), surface),
      from: 0,
      to: 0,
      rect: { x: 0, y: 0, width: 0, height: 0 },
    });
  };

  const sidebar = useMemo(
    () => (
      <div
        style={{
          width: 240,
          minWidth: 240,
          borderRight: `1px solid ${token.colorBorderSecondary}`,
          paddingRight: 12,
          overflowY: 'auto',
          maxHeight: '70vh',
        }}
      >
        <Text type="secondary" style={{ fontSize: 12 }}>
          Practice queue ({recent.length})
        </Text>
        {recent.length === 0 && !loading ? (
          <Empty
            image={Empty.PRESENTED_IMAGE_SIMPLE}
            description="No practice words available"
            style={{ marginTop: 12 }}
          />
        ) : (
          <div style={{ marginTop: 8, display: 'flex', flexDirection: 'column', gap: 4 }}>
            {recent.map((row, i) => (
              <SidebarRow
                key={row.id}
                row={row}
                active={i === activeIdx}
                onClick={() => setActiveIdx(i)}
              />
            ))}
          </div>
        )}
      </div>
    ),
    [recent, loading, activeIdx, token]
  );

  return (
    <div className="page wide" style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <div className="page-header">
        <div>
          <div className="page-eyebrow">Practice · in your own words</div>
          <h1 className="page-title">
            Writing<em>.</em>
          </h1>
          <p className="page-sub">
            Pick a practice word, write one sentence using it, get word-usage feedback.
          </p>
        </div>
      </div>

      {!isTauri() && (
        <Alert
          type="info"
          showIcon
          message="Running in browser dev — submit will short-circuit to a stubbed feedback panel."
        />
      )}

      <div style={{ display: 'flex', gap: 16 }}>
        {sidebar}

        <div style={{ flex: 1, minWidth: 0 }}>
          {activeWord ? (
            <>
              <Space size={8} style={{ marginBottom: 8 }}>
                <Text strong>Target:</Text>
                <Tag color="blue">{activeWord.lemma}</Tag>
                {activeWord.usageCount !== null && (
                  <Tag>{practiceCountLabel(activeWord.usageCount)}</Tag>
                )}
              </Space>
              <div style={{ position: 'relative' }} onDoubleClick={openSelectedWord}>
                <EditorContent
                  editor={editor}
                  style={{
                    minHeight: 220,
                    padding: 16,
                    border: `1px solid ${token.colorBorder}`,
                    borderRadius: 8,
                    background: token.colorBgContainer,
                    color: token.colorText,
                    lineHeight: 1.7,
                    fontSize: 15,
                  }}
                />
                {wordLookup && editor && (
                  <WordLookupModal
                    visible={true}
                    initialQuery={wordLookup.lemma}
                    surface={wordLookup.surface}
                    autoSearch={true}
                    onClose={() => setWordLookup(null)}
                  />
                )}
              </div>
              <Space style={{ marginTop: 12 }}>
                <Button
                  type="primary"
                  loading={submitting}
                  onClick={onSubmit}
                  disabled={!activeWord}
                >
                  {pendingSubmission ? 'Retry feedback' : 'Submit for grading'}
                </Button>
                <Button onClick={() => setActiveIdx((i) => Math.min(i + 1, recent.length - 1))}>
                  Next word
                </Button>
              </Space>
              {pendingSubmission && !feedback && !submitting && (
                <Alert
                  type="warning"
                  showIcon
                  style={{ marginTop: 12 }}
                  title="Submission not confirmed"
                  description="Your draft is saved locally. Retry unchanged or edit to start a new submission."
                />
              )}
              {feedback?.status === 'pending_feedback' && (
                <Alert
                  type="warning"
                  showIcon
                  style={{ marginTop: 12 }}
                  title="Saved awaiting feedback"
                  description="Your original sentence is saved. Retry unchanged or edit to start a new submission."
                />
              )}
              {feedback?.status === 'completed' && (
                <WritingFeedbackPanel
                  feedback={feedback}
                  onAcceptRewrite={() => finishFeedback(true)}
                  onKeepMine={() => finishFeedback(false)}
                />
              )}
            </>
          ) : (
            <Empty description="Add a word to learning to begin writing practice." />
          )}
        </div>
      </div>
    </div>
  );
}

function tooLong(text: string): boolean {
  return new TextEncoder().encode(text.trim()).length > 4000;
}

function writingDraftKey(wordId: number): string {
  return recoveryStorageKey(`${WRITING_DRAFT_STORAGE_PREFIX}${wordId}`);
}

function readWritingDraft(wordId: number): WritingDraftState | null {
  if (typeof window === 'undefined') return null;
  try {
    const raw = window.localStorage.getItem(writingDraftKey(wordId));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as WritingDraftState;
    if (parsed?.wordId !== wordId || typeof parsed.rawText !== 'string') return null;
    return parsed;
  } catch {
    return null;
  }
}

function writeWritingDraft(wordId: number, draft: WritingDraftState): void {
  if (typeof window === 'undefined') return;
  window.localStorage.setItem(writingDraftKey(wordId), JSON.stringify(draft));
}

function clearWritingDraft(wordId: number): void {
  if (typeof window === 'undefined') return;
  window.localStorage.removeItem(writingDraftKey(wordId));
}

function setEditorContent(
  editor: Editor,
  tiptapJson: string | undefined,
  fallbackText: string
): void {
  if (tiptapJson) {
    try {
      editor.commands.setContent(JSON.parse(tiptapJson), { emitUpdate: false });
      return;
    } catch {
      // Fall back to text below.
    }
  }
  editor.commands.setContent(fallbackText, { emitUpdate: false });
}

function makeClientId(prefix: string): string {
  const random =
    globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  return `${prefix}-${random}`;
}

function SidebarRow({
  row,
  active,
  onClick,
}: {
  row: WritingTarget;
  active: boolean;
  onClick: () => void;
}) {
  const { token } = theme.useToken();
  return (
    <div
      onClick={onClick}
      role="button"
      tabIndex={0}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onClick();
        }
      }}
      style={{
        padding: '6px 8px',
        borderRadius: 6,
        cursor: 'pointer',
        background: active ? token.controlItemBgActive : 'transparent',
        display: 'flex',
        justifyContent: 'space-between',
        alignItems: 'center',
        gap: 8,
        color: active ? token.colorPrimary : token.colorText,
      }}
    >
      <span style={{ fontWeight: active ? 600 : 400 }}>{row.lemma}</span>
      <Tag style={{ marginRight: 0 }}>
        {row.recovered || row.usageCount === null
          ? 'Recovered'
          : practiceCountLabel(row.usageCount)}
      </Tag>
    </div>
  );
}

function practiceCountLabel(count: number): string {
  const safe = Number.isFinite(count) ? Math.max(0, Math.trunc(count)) : 0;
  return `${safe} practice ${safe === 1 ? 'event' : 'events'}`;
}

export default WritingView;
