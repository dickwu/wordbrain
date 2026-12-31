'use client';

import { EmptyPracticeQueue } from '@/app/components/common/EmptyPracticeQueue';
import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  Alert,
  App as AntApp,
  Button,
  Card,
  Empty,
  Grid,
  Popconfirm,
  Input,
  Space,
  Spin,
  Tag,
  theme,
  Typography,
} from 'antd';
import {
  CheckCircleOutlined,
  CloseCircleOutlined,
  CloseOutlined,
  DeleteOutlined,
  HistoryOutlined,
  ReloadOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons';
import {
  deleteStory,
  generateMcqExplanation,
  generateStory,
  isTauri,
  listStoryHistory,
  loadStory,
  recentPracticeWordsIpc,
  regenerateStory,
  type RecentWordIpc,
  type StoryHistoryItemIpc,
  submitStoryAnswer,
  saveStoryExplanation,
  type StoryMaterialIpc,
} from '@/app/lib/ipc';
import { recoveryStorageKey } from '@/app/lib/recovery-storage';
import { useWordStore } from '@/app/stores/wordStore';
import { lemmatize } from '@/app/lib/tokenizer';
import { WordLookupModal, normalizeLookupQuery } from '@/app/components/dictionary/WordLookupModal';

const { Title, Text, Paragraph } = Typography;
const STORY_REVIEW_STORAGE_PREFIX = 'storyReview:';
const STORY_GENERATION_STORAGE_PREFIX = 'storyGeneration:';

interface BlankState {
  index: number;
  attemptId: string;
  operationId: string;
  picked: string;
  answered: boolean;
  correct: boolean;
  assisted: boolean;
  choicesVisible: boolean;
  explanation: string | null;
  loadingExplanation: boolean;
  savingAnswer: boolean;
  error: string | null;
}

type Phase = 'idle' | 'loading_seed' | 'ready' | 'error';

interface StoryLookup {
  lemma: string;
  surface: string;
}

interface StoryViewProps {
  onLibraryChange?: () => void;
  onDrillLemma?: (lemma: string) => void;
  /** Deep-link: load this saved story on mount (e.g. from a word profile). */
  openStoryId?: number | null;
  /** Called once `openStoryId` has been consumed so the owner can clear it. */
  onOpenStoryConsumed?: () => void;
}

/**
 * Story Review surface. Pulls a handful of practice words from
 * `recent_practice_words(5)`, sends them to the AI via `generate_story`
 * for a coherent paragraph with cloze blanks rendered as inline cloze controls,
 * and persists every answer via `submit_story_answer`. It starts as free cloze;
 * learners can reveal optional choices, which records the answer as assisted.
 *
 * The story is persisted server-side as a `materials` row with
 * `source_kind='ai_story'` so it re-appears in the Library.
 */
export function StoryView({
  onLibraryChange,
  onDrillLemma,
  openStoryId,
  onOpenStoryConsumed,
}: StoryViewProps = {}) {
  const { message } = AntApp.useApp();
  const { token } = theme.useToken();
  const known = useWordStore((s) => s.known);

  const [phase, setPhase] = useState<Phase>('loading_seed');
  const [queueVersion, setQueueVersion] = useState(0);
  const [seed, setSeed] = useState<RecentWordIpc[]>([]);
  const [story, setStory] = useState<StoryMaterialIpc | null>(null);
  const [blanks, setBlanks] = useState<BlankState[]>([]);
  const [history, setHistory] = useState<StoryHistoryItemIpc[]>([]);
  const [selectedWordIds, setSelectedWordIds] = useState<Set<number>>(() => new Set());
  const [seedError, setSeedError] = useState<string | null>(null);
  const [generatingNew, setGeneratingNew] = useState(false);
  const [regenerating, setRegenerating] = useState(false);
  const [loadingStoryId, setLoadingStoryId] = useState<number | null>(null);
  const [deletingStoryId, setDeletingStoryId] = useState<number | null>(null);
  const [lookup, setLookup] = useState<StoryLookup | null>(null);

  const applyStory = useCallback((result: StoryMaterialIpc) => {
    setStory(result);
    setBlanks(makeBlankState(result));
    setPhase('ready');
  }, []);

  const refreshHistory = useCallback(async () => {
    const rows = await listStoryHistory();
    setHistory(rows);
    return rows;
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      setPhase('loading_seed');
      setSeedError(null);
      if (!isTauri()) {
        if (!cancelled) {
          setSeedError('Story Review requires the Tauri shell — run `bun run tauri dev`.');
          setPhase('error');
        }
        return;
      }
      try {
        const [rows, storyHistory] = await Promise.all([
          recentPracticeWordsIpc(5),
          listStoryHistory(),
        ]);
        if (cancelled) return;
        setSeed(rows);
        setSelectedWordIds(new Set(rows.map((row) => row.id)));
        setHistory(storyHistory);
        // A deep-linked story may already be rendered — don't clobber it.
        setPhase((p) => (p === 'ready' ? p : 'idle'));
      } catch (err) {
        if (!cancelled) {
          setSeedError(`Story Review failed to load: ${err}`);
          setPhase('error');
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [queueVersion]);

  const onGenerate = useCallback(async () => {
    if (seed.length === 0) {
      message.warning('Add a word to Learning from the dictionary first.');
      return;
    }
    if (selectedWordIds.size === 0) {
      message.warning('Select at least one word for the story.');
      return;
    }
    setGeneratingNew(true);
    try {
      const wordIds = seed.filter((s) => selectedWordIds.has(s.id)).map((s) => s.id);
      const operationId = getOrCreateStoryGenerationOperation(wordIds);
      const result = await generateStory(wordIds, operationId);
      clearStoryGenerationOperation(wordIds);
      applyStory(result);
      onLibraryChange?.();
      await refreshHistory();
    } catch (err) {
      message.error(`generate_story failed: ${err}`);
      if (!story) setPhase('idle');
    } finally {
      setGeneratingNew(false);
    }
  }, [seed, selectedWordIds, message, story, applyStory, refreshHistory, onLibraryChange]);

  const onToggleWord = useCallback((wordId: number) => {
    setSelectedWordIds((prev) => {
      const next = new Set(prev);
      if (next.has(wordId)) {
        next.delete(wordId);
      } else {
        next.add(wordId);
      }
      return next;
    });
  }, []);

  const onShowGeneratePage = useCallback(() => {
    setSelectedWordIds(new Set(seed.map((s) => s.id)));
    setPhase('idle');
  }, [seed]);

  const onLoadHistory = useCallback(
    async (materialId: number) => {
      setLoadingStoryId(materialId);
      try {
        const result = await loadStory(materialId);
        if (result) {
          applyStory(result);
        } else {
          message.warning('That story is no longer available.');
          await refreshHistory();
        }
      } catch (err) {
        message.error(`load_story failed: ${err}`);
      } finally {
        setLoadingStoryId(null);
      }
    },
    [applyStory, message, refreshHistory]
  );

  // Deep-link consumption: a word-profile "open story" click lands here.
  useEffect(() => {
    if (openStoryId == null) return;
    void onLoadHistory(openStoryId);
    onOpenStoryConsumed?.();
  }, [openStoryId, onLoadHistory, onOpenStoryConsumed]);

  const onDeleteHistory = useCallback(
    async (materialId: number) => {
      setDeletingStoryId(materialId);
      try {
        const deleted = await deleteStory(materialId);
        if (!deleted) {
          message.warning('That story is already gone.');
        } else {
          removeStoryReviewState(materialId);
          onLibraryChange?.();
          message.success('Story deleted.');
        }
        const rows = await refreshHistory();
        if (story?.material_id === materialId) {
          setStory(null);
          setBlanks([]);
          setPhase('idle');
        }
        if (!deleted && rows.length === 0) {
          setPhase('idle');
        }
      } catch (err) {
        message.error(`delete_story failed: ${err}`);
      } finally {
        setDeletingStoryId(null);
      }
    },
    [message, refreshHistory, story, onLibraryChange]
  );

  const onRegenerate = useCallback(async () => {
    if (!story) return;
    setRegenerating(true);
    try {
      const result = await regenerateStory(story.material_id);
      removeStoryReviewState(result.material_id);
      applyStory(result);
      onLibraryChange?.();
      await refreshHistory();
      message.success('Story regenerated and overwritten.');
    } catch (err) {
      message.error(`regenerate_story failed: ${err}`);
    } finally {
      setRegenerating(false);
    }
  }, [story, applyStory, refreshHistory, message, onLibraryChange]);

  const onFreeTextChange = useCallback(
    (blankIdx: number, picked: string) => {
      if (!story) return;
      setBlanks((prev) => {
        const next = prev.map((b, i) => (i === blankIdx ? { ...b, picked, error: null } : b));
        writeStoryReviewState(story, next);
        return next;
      });
    },
    [story]
  );

  const onRevealChoices = useCallback(
    (blankIdx: number) => {
      if (!story) return;
      setBlanks((prev) => {
        const next = prev.map((b, i) =>
          i === blankIdx ? { ...b, choicesVisible: true, assisted: true, error: null } : b
        );
        writeStoryReviewState(story, next);
        return next;
      });
    },
    [story]
  );

  const onRedoBlank = useCallback(
    (blankIdx: number) => {
      if (!story) return;
      setBlanks((prev) => {
        const next = prev.map((b, i) =>
          i === blankIdx
            ? {
                index: b.index,
                attemptId: makeClientId('story-attempt'),
                operationId: makeClientId('story-op'),
                picked: '',
                answered: false,
                correct: false,
                assisted: false,
                choicesVisible: false,
                explanation: null,
                loadingExplanation: false,
                savingAnswer: false,
                error: null,
              }
            : b
        );
        writeStoryReviewState(story, next);
        return next;
      });
    },
    [story]
  );

  const onAnswer = useCallback(
    async (blankIdx: number, pickedOverride?: string) => {
      if (!story) return;
      const blank = story.blanks[blankIdx];
      const state = blanks[blankIdx];
      if (!blank || !state || state.answered || state.savingAnswer) return;

      const picked = (pickedOverride ?? state.picked).trim();
      if (!picked) {
        message.warning('Type an answer or reveal choices first.');
        return;
      }

      const correctText = blank.options[blank.correct_index] ?? '';
      const isCorrect =
        picked.localeCompare(correctText, undefined, { sensitivity: 'accent' }) === 0;

      setBlanks((prev) =>
        prev.map((b, i) => (i === blankIdx ? { ...b, picked, savingAnswer: true, error: null } : b))
      );

      try {
        const outcome = await submitStoryAnswer({
          operation_id: state.operationId,
          attempt_id: state.attemptId,
          material_id: story.material_id,
          word_id: blank.target_word_id,
          blank_index: blank.index,
          picked,
          correct: isCorrect,
          assisted: state.assisted || state.choicesVisible,
          revealed_before_answer: state.choicesVisible,
          explanation: null,
          duration_ms: null,
        });
        onLibraryChange?.();

        setBlanks((prev) => {
          if (prev[blankIdx]?.attemptId !== state.attemptId) return prev;
          const next = prev.map((b, i) =>
            i === blankIdx
              ? {
                  ...b,
                  operationId: outcome.operation_id,
                  attemptId: outcome.attempt_id,
                  picked: outcome.picked,
                  answered: true,
                  correct: outcome.correct,
                  assisted: outcome.assisted,
                  explanation: outcome.explanation,
                  loadingExplanation: !outcome.correct && !outcome.explanation,
                  savingAnswer: false,
                  error: null,
                }
              : b
          );
          writeStoryReviewState(story, next);
          return next;
        });

        if (!outcome.correct && !outcome.explanation) {
          try {
            const knownLemmas = Array.from(known);
            const explanation = await generateMcqExplanation(
              blank.target_word_id,
              outcome.picked,
              correctText,
              knownLemmas
            );
            await saveStoryExplanation(outcome.attempt_id, explanation);
            setBlanks((prev) => {
              if (prev[blankIdx]?.attemptId !== outcome.attempt_id) return prev;
              const next = prev.map((b, i) =>
                i === blankIdx ? { ...b, explanation, loadingExplanation: false, error: null } : b
              );
              writeStoryReviewState(story, next);
              return next;
            });
          } catch (err) {
            message.error(`generate_mcq_explanation failed: ${err}`);
            setBlanks((prev) => {
              if (prev[blankIdx]?.attemptId !== outcome.attempt_id) return prev;
              const next = prev.map((b, i) =>
                i === blankIdx
                  ? {
                      ...b,
                      loadingExplanation: false,
                      error: 'Answer saved. Explanation is still unavailable.',
                    }
                  : b
              );
              writeStoryReviewState(story, next);
              return next;
            });
          }
        }
      } catch (err) {
        message.error(`submit_story_answer failed: ${err}`);
        setBlanks((prev) => {
          if (prev[blankIdx]?.attemptId !== state.attemptId) return prev;
          const next = prev.map((b, i) =>
            i === blankIdx
              ? { ...b, savingAnswer: false, error: 'Answer not saved yet. Try again.' }
              : b
          );
          writeStoryReviewState(story, next);
          return next;
        });
      }
    },
    [story, blanks, known, message, onLibraryChange]
  );

  const storySegments = useMemo(() => {
    if (!story) return [] as Array<{ kind: 'text' | 'blank'; value: string; blankIdx?: number }>;
    return splitOnPlaceholders(story.story_text);
  }, [story]);

  const openSelectedStoryWord = useCallback(() => {
    if (!story) return;
    const surface = window.getSelection?.()?.toString().trim() ?? '';
    const normalized = normalizeLookupQuery(surface);
    if (!normalized) return;
    setLookup({
      lemma: lemmatize(normalized),
      surface,
    });
  }, [story]);

  if (phase === 'loading_seed') {
    return (
      <ViewShell>
        <Spin />
      </ViewShell>
    );
  }

  if (phase === 'error') {
    return (
      <ViewShell>
        <Alert type="warning" message={seedError ?? 'Failed to load practice words'} showIcon />
      </ViewShell>
    );
  }

  if (phase === 'idle') {
    return (
      <ViewShell>
        <StoryLayout
          history={history}
          activeStoryId={story?.material_id ?? null}
          loadingStoryId={loadingStoryId}
          deletingStoryId={deletingStoryId}
          onLoadHistory={onLoadHistory}
          onDeleteHistory={onDeleteHistory}
        >
          <GenerateCard
            seed={seed}
            selectedWordIds={selectedWordIds}
            generating={generatingNew}
            onToggleWord={onToggleWord}
            onGenerate={onGenerate}
            onRefresh={() => setQueueVersion((value) => value + 1)}
          />
        </StoryLayout>
      </ViewShell>
    );
  }

  if (!story) return null;
  return (
    <ViewShell>
      <StoryLayout
        history={history}
        activeStoryId={story.material_id}
        loadingStoryId={loadingStoryId}
        deletingStoryId={deletingStoryId}
        hideHistory={blanks.some((b) => !b.answered)}
        onLoadHistory={onLoadHistory}
        onDeleteHistory={onDeleteHistory}
      >
        <Card>
          <Paragraph
            className="wb-story-lookup-surface"
            onDoubleClick={openSelectedStoryWord}
            style={{ fontSize: 16, lineHeight: 1.8 }}
          >
            {storySegments.map((seg, i) => {
              if (seg.kind === 'text') {
                return <span key={`t-${i}`}>{seg.value}</span>;
              }
              const blankIdx = seg.blankIdx!;
              const blank = story.blanks[blankIdx];
              if (!blank) return null;
              const state = blanks[blankIdx];
              return (
                <ClozeAnswer
                  key={`b-${i}`}
                  blankIndex={blankIdx}
                  blank={blank}
                  state={state}
                  colorSuccess={token.colorSuccess}
                  colorError={token.colorError}
                  onChange={onFreeTextChange}
                  onRevealChoices={onRevealChoices}
                  onAnswer={onAnswer}
                  onRedo={onRedoBlank}
                />
              );
            })}
          </Paragraph>

          {blanks.some((b) => b.answered && !b.correct) && (
            <div style={{ marginTop: 16 }}>
              <Title level={5} style={{ marginBottom: 8 }}>
                Explanations
              </Title>
              {blanks.map((b, i) => {
                if (!b.answered || b.correct) return null;
                const blank = story.blanks[i];
                if (!blank) return null;
                return (
                  <Alert
                    key={`exp-${i}`}
                    type="info"
                    showIcon
                    style={{ marginBottom: 8 }}
                    message={
                      <span>
                        Blank #{i + 1} - correct answer was{' '}
                        <Text strong>{blank.options[blank.correct_index]}</Text>
                      </span>
                    }
                    description={
                      b.loadingExplanation ? (
                        <Spin size="small" />
                      ) : (
                        <Paragraph style={{ marginBottom: 0 }}>{b.explanation}</Paragraph>
                      )
                    }
                  />
                );
              })}
            </div>
          )}

          <Space style={{ marginTop: 16 }} wrap>
            <Button
              onClick={onShowGeneratePage}
              icon={<ThunderboltOutlined />}
              disabled={regenerating}
            >
              Generate new story
            </Button>
            <Button
              onClick={onRegenerate}
              icon={<ReloadOutlined />}
              loading={regenerating}
              disabled={generatingNew}
            >
              Regenerate and overwrite
            </Button>
            <Text type="secondary" style={{ fontSize: 12 }}>
              Story saved to your Library as an AI Story.
            </Text>
          </Space>

          {lookup && (
            <WordLookupModal
              visible={true}
              initialQuery={lookup.lemma}
              surface={lookup.surface}
              autoSearch={true}
              onClose={() => setLookup(null)}
              onShowLinked={onDrillLemma}
            />
          )}
        </Card>
      </StoryLayout>
    </ViewShell>
  );
}

function ClozeAnswer({
  blankIndex,
  blank,
  state,
  colorSuccess,
  colorError,
  onChange,
  onRevealChoices,
  onAnswer,
  onRedo,
}: {
  blankIndex: number;
  blank: StoryMaterialIpc['blanks'][number];
  state: BlankState | undefined;
  colorSuccess: string;
  colorError: string;
  onChange: (blankIdx: number, picked: string) => void;
  onRevealChoices: (blankIdx: number) => void;
  onAnswer: (blankIdx: number, pickedOverride?: string) => void;
  onRedo: (blankIdx: number) => void;
}) {
  const correctText = blank.options[blank.correct_index] ?? '';
  if (!state) return null;
  if (state.answered) {
    return (
      <span style={{ display: 'inline-flex', gap: 4, alignItems: 'center', margin: '0 4px' }}>
        <Tag color={state.correct ? 'success' : 'error'} style={{ marginInlineEnd: 0 }}>
          {state.picked}{' '}
          {state.correct ? (
            <CheckCircleOutlined style={{ color: colorSuccess }} />
          ) : (
            <CloseCircleOutlined style={{ color: colorError }} />
          )}
        </Tag>
        {!state.correct && <Text type="secondary">→ {correctText}</Text>}
        <Button size="small" type="link" onClick={() => onRedo(blankIndex)}>
          Redo
        </Button>
      </span>
    );
  }

  return (
    <span style={{ display: 'inline-flex', gap: 4, alignItems: 'center', margin: '0 4px' }}>
      {state.choicesVisible ? (
        <select
          data-testid="cloze-select"
          aria-label={`Blank ${blankIndex + 1} choices`}
          value={state.picked}
          disabled={state.savingAnswer}
          onChange={(e) => onChange(blankIndex, e.currentTarget.value)}
          style={{ minWidth: 140 }}
        >
          <option value="">choose...</option>
          {blank.options.map((opt) => (
            <option key={opt} value={opt}>
              {opt}
            </option>
          ))}
        </select>
      ) : (
        <Input
          aria-label={`Blank ${blankIndex + 1} answer`}
          value={state.picked}
          disabled={state.savingAnswer}
          onChange={(e) => onChange(blankIndex, e.currentTarget.value)}
          onPressEnter={() => void onAnswer(blankIndex)}
          placeholder="type answer"
          size="small"
          style={{ width: 140 }}
        />
      )}
      <Button size="small" loading={state.savingAnswer} onClick={() => void onAnswer(blankIndex)}>
        Check
      </Button>
      {!state.choicesVisible && (
        <Button size="small" type="link" onClick={() => onRevealChoices(blankIndex)}>
          Show choices
        </Button>
      )}
      {state.error && <Text type="danger">{state.error}</Text>}
    </span>
  );
}

function GenerateCard({
  seed,
  selectedWordIds,
  generating,
  onToggleWord,
  onGenerate,
  onRefresh,
}: {
  seed: RecentWordIpc[];
  selectedWordIds: Set<number>;
  generating: boolean;
  onToggleWord: (wordId: number) => void;
  onGenerate: () => void;
  onRefresh: () => void;
}) {
  if (seed.length === 0) {
    return (
      <Card>
        <EmptyPracticeQueue onRefresh={onRefresh} />
      </Card>
    );
  }

  return (
    <Card>
      <Paragraph>
        Generate a short story (~120-180 words) that practises{' '}
        <strong>{selectedWordIds.size}</strong> selected word{selectedWordIds.size === 1 ? '' : 's'}
        .
      </Paragraph>
      <Space size={[6, 6]} wrap style={{ marginBottom: 16 }}>
        {seed.map((w) => {
          const selected = selectedWordIds.has(w.id);
          return (
            <Tag
              key={w.id}
              role="button"
              tabIndex={0}
              aria-pressed={selected}
              color={selected ? 'blue' : 'default'}
              closable={selected}
              closeIcon={<CloseOutlined aria-label={`Remove ${w.lemma}`} />}
              onClose={(e) => {
                e.preventDefault();
                onToggleWord(w.id);
              }}
              onClick={() => onToggleWord(w.id)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  onToggleWord(w.id);
                }
              }}
              style={{
                cursor: 'pointer',
                opacity: selected ? 1 : 0.58,
                textDecoration: selected ? 'none' : 'line-through',
                userSelect: 'none',
              }}
            >
              {w.lemma} <Text type="secondary">- {practiceCountLabel(w.usageCount)}</Text>
            </Tag>
          );
        })}
      </Space>
      <div>
        <Button
          type="primary"
          icon={<ThunderboltOutlined />}
          loading={generating}
          onClick={onGenerate}
          disabled={selectedWordIds.size === 0}
        >
          {generating ? 'Composing story...' : 'Generate story'}
        </Button>
      </div>
    </Card>
  );
}

function StoryLayout({
  children,
  history,
  activeStoryId,
  loadingStoryId,
  deletingStoryId,
  hideHistory = false,
  onLoadHistory,
  onDeleteHistory,
}: {
  children: React.ReactNode;
  history: StoryHistoryItemIpc[];
  activeStoryId: number | null;
  loadingStoryId: number | null;
  deletingStoryId: number | null;
  hideHistory?: boolean;
  onLoadHistory: (materialId: number) => void;
  onDeleteHistory: (materialId: number) => void;
}) {
  const screens = Grid.useBreakpoint();
  const stacked = !screens.lg;

  return (
    <div
      style={{
        display: 'grid',
        gridTemplateColumns: stacked ? '1fr' : 'minmax(0, 1fr) minmax(240px, 300px)',
        gap: 12,
        alignItems: 'start',
      }}
    >
      <div>{children}</div>
      {!hideHistory && (
        <StoryHistoryPanel
          history={history}
          activeStoryId={activeStoryId}
          loadingStoryId={loadingStoryId}
          deletingStoryId={deletingStoryId}
          onLoadHistory={onLoadHistory}
          onDeleteHistory={onDeleteHistory}
        />
      )}
    </div>
  );
}

function StoryHistoryPanel({
  history,
  activeStoryId,
  loadingStoryId,
  deletingStoryId,
  onLoadHistory,
  onDeleteHistory,
}: {
  history: StoryHistoryItemIpc[];
  activeStoryId: number | null;
  loadingStoryId: number | null;
  deletingStoryId: number | null;
  onLoadHistory: (materialId: number) => void;
  onDeleteHistory: (materialId: number) => void;
}) {
  const { token } = theme.useToken();

  return (
    <aside
      style={{
        border: `1px solid ${token.colorBorderSecondary}`,
        borderRadius: 8,
        background: token.colorBgContainer,
        overflow: 'hidden',
      }}
    >
      <div
        style={{
          padding: '10px 12px',
          borderBottom: `1px solid ${token.colorSplit}`,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 8,
        }}
      >
        <Space size={6}>
          <HistoryOutlined />
          <Text strong>History</Text>
        </Space>
        <Tag>{history.length}</Tag>
      </div>

      {history.length === 0 ? (
        <div style={{ padding: 12 }}>
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="No generated stories yet." />
        </div>
      ) : (
        <div role="list" style={{ maxHeight: 520, overflow: 'auto' }}>
          {history.map((item) => {
            const active = item.material_id === activeStoryId;
            const loading = item.material_id === loadingStoryId;
            const deleting = item.material_id === deletingStoryId;
            return (
              <div
                key={item.material_id}
                role="listitem"
                style={{
                  borderBottom: `1px solid ${token.colorSplit}`,
                  borderLeft: active ? `3px solid ${token.colorPrimary}` : '3px solid transparent',
                  background: active ? token.colorFillSecondary : token.colorBgContainer,
                  display: 'grid',
                  gridTemplateColumns: 'minmax(0, 1fr) 32px',
                  alignItems: 'stretch',
                }}
              >
                <button
                  type="button"
                  onClick={() => onLoadHistory(item.material_id)}
                  disabled={loading || deleting}
                  style={{
                    border: 0,
                    background: 'transparent',
                    color: token.colorText,
                    cursor: loading || deleting ? 'wait' : 'pointer',
                    padding: '10px 12px',
                    textAlign: 'left',
                    minWidth: 0,
                  }}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                    }}
                  >
                    <Text strong ellipsis style={{ maxWidth: 190 }}>
                      {item.title}
                    </Text>
                    {loading ? <Spin size="small" /> : <Tag>{item.blank_count}</Tag>}
                  </div>
                  <Text type="secondary" style={{ display: 'block', fontSize: 12, marginTop: 4 }}>
                    {new Date(item.created_at).toLocaleString()}
                  </Text>
                </button>
                <div
                  style={{
                    padding: '8px 8px 8px 0',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                  }}
                >
                  <Popconfirm
                    title="Delete this story?"
                    description="It will be removed from Story history and Library."
                    okText="Delete"
                    cancelText="Cancel"
                    okType="danger"
                    onConfirm={() => onDeleteHistory(item.material_id)}
                  >
                    <Button
                      type="text"
                      danger
                      size="small"
                      icon={<DeleteOutlined />}
                      aria-label={`Delete ${item.title}`}
                      loading={deleting}
                    />
                  </Popconfirm>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </aside>
  );
}

function ViewShell({ children }: { children: React.ReactNode }) {
  return (
    <div className="page wide">
      <div className="page-header">
        <div>
          <div className="page-eyebrow">Generated · cloze practice</div>
          <h1 className="page-title">
            Story<em>.</em>
          </h1>
          <p className="page-sub">
            Short pieces written around the words you&rsquo;re learning. Pick blanks, get a verdict
            and an AI explanation when you&rsquo;re wrong.
          </p>
        </div>
      </div>
      {children}
    </div>
  );
}

/**
 * Split a story body on `{{N}}` placeholders into alternating text and blank
 * segments. `N` is 1-based in the story text but exposed as 0-based blankIdx
 * so it matches the `story.blanks` array directly.
 */
function splitOnPlaceholders(
  text: string
): Array<{ kind: 'text' | 'blank'; value: string; blankIdx?: number }> {
  const out: Array<{ kind: 'text' | 'blank'; value: string; blankIdx?: number }> = [];
  const re = /\{\{(\d+)\}\}/g;
  let lastEnd = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > lastEnd) {
      out.push({ kind: 'text', value: text.slice(lastEnd, m.index) });
    }
    const oneBased = parseInt(m[1] ?? '0', 10);
    out.push({ kind: 'blank', value: m[0], blankIdx: Math.max(0, oneBased - 1) });
    lastEnd = m.index + m[0].length;
  }
  if (lastEnd < text.length) {
    out.push({ kind: 'text', value: text.slice(lastEnd) });
  }
  return out;
}

function makeBlankState(story: StoryMaterialIpc): BlankState[] {
  const restored = readStoryReviewState(story);
  return story.blanks.map((b, i) => {
    const prev = restored.find((row) => row.index === b.index) ?? restored[i];
    return {
      index: b.index,
      attemptId: prev?.attemptId ?? makeClientId('story-attempt'),
      operationId: prev?.operationId ?? makeClientId('story-op'),
      picked: typeof prev?.picked === 'string' ? prev.picked : '',
      answered: prev?.answered ?? false,
      correct: prev?.correct ?? false,
      assisted: prev?.assisted ?? false,
      choicesVisible: prev?.choicesVisible ?? false,
      explanation: prev?.explanation ?? null,
      loadingExplanation: false,
      savingAnswer: false,
      error: null,
    };
  });
}

function storyGenerationStorageKey(wordIds: number[]): string {
  const normalized = [...new Set(wordIds)].sort((a, b) => a - b).join(',');
  return recoveryStorageKey(`${STORY_GENERATION_STORAGE_PREFIX}${normalized}`);
}

function getOrCreateStoryGenerationOperation(wordIds: number[]): string {
  if (typeof window === 'undefined') return makeClientId('story-generation');
  const key = storyGenerationStorageKey(wordIds);
  const existing = window.localStorage.getItem(key);
  if (existing) return existing;
  const next = makeClientId('story-generation');
  window.localStorage.setItem(key, next);
  return next;
}

function clearStoryGenerationOperation(wordIds: number[]): void {
  if (typeof window === 'undefined') return;
  window.localStorage.removeItem(storyGenerationStorageKey(wordIds));
}

function storyReviewStorageKey(materialId: number): string {
  return recoveryStorageKey(`${STORY_REVIEW_STORAGE_PREFIX}${materialId}`);
}

function storyRevision(story: StoryMaterialIpc): string {
  return JSON.stringify([story.story_text, story.blanks]);
}

function readStoryReviewState(story: StoryMaterialIpc): BlankState[] {
  if (typeof window === 'undefined') return [];
  try {
    const raw = window.localStorage.getItem(storyReviewStorageKey(story.material_id));
    if (!raw) return [];
    const saved = JSON.parse(raw);
    // Older installations stored the rows directly, without a content revision.
    const parsed: Partial<BlankState>[] = Array.isArray(saved)
      ? saved
      : saved.revision === storyRevision(story)
        ? saved.rows
        : [];
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((row) => typeof row.index === 'number')
      .map((row) => ({
        index: row.index!,
        attemptId:
          typeof row.attemptId === 'string' ? row.attemptId : makeClientId('story-attempt'),
        operationId:
          typeof row.operationId === 'string' ? row.operationId : makeClientId('story-op'),
        picked: typeof row.picked === 'string' ? row.picked : '',
        answered: row.answered === true,
        correct: row.correct === true,
        assisted: row.assisted === true,
        choicesVisible: row.choicesVisible === true,
        explanation: typeof row.explanation === 'string' ? row.explanation : null,
        loadingExplanation: false,
        savingAnswer: false,
        error: null,
      }));
  } catch {
    return [];
  }
}

function writeStoryReviewState(story: StoryMaterialIpc, blanks: BlankState[]): void {
  if (typeof window === 'undefined') return;
  const stable = blanks.map((b) => ({
    index: b.index,
    attemptId: b.attemptId,
    operationId: b.operationId,
    picked: b.picked,
    answered: b.answered,
    correct: b.correct,
    assisted: b.assisted,
    choicesVisible: b.choicesVisible,
    explanation: b.explanation,
  }));
  window.localStorage.setItem(
    storyReviewStorageKey(story.material_id),
    JSON.stringify({ revision: storyRevision(story), rows: stable })
  );
}

function removeStoryReviewState(materialId: number): void {
  if (typeof window === 'undefined') return;
  window.localStorage.removeItem(storyReviewStorageKey(materialId));
}

function makeClientId(prefix: string): string {
  const random =
    globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  return `${prefix}-${random}`;
}

function practiceCountLabel(count: number): string {
  const safe = Number.isFinite(count) ? Math.max(0, Math.trunc(count)) : 0;
  return `${safe} practice ${safe === 1 ? 'event' : 'events'}`;
}
