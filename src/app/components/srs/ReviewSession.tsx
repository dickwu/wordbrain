'use client';

import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { Alert, Empty, Input, Radio } from 'antd';
import { Icons } from '@/app/components/shell/Icons';
import type { LearningPromptSnapshot } from '@/app/lib/learning';
import { type SrsRating } from '@/app/lib/srs';
import type {
  CardKind,
  LearningActivity,
  LearningPlanItem,
  LearningSessionPlan,
  PersistedCard,
  RatingPreview,
  PracticeOutcome,
} from '@/app/lib/learning-ipc';

export interface LearningReviewItem extends Omit<
  LearningPlanItem,
  'card_kind' | 'activity' | 'expected_revision' | 'prompt'
> {
  prompt: LearningPromptSnapshot & { cloze_text?: string };
  attempt_id: string;
  card_kind: CardKind | null;
  activity: LearningActivity;
  expected_revision: number | null;
  duration_ms?: number | null;
  card?: PersistedCard | null;
  rating_previews: RatingPreview | null;
  assisted: boolean;
  revealed_before_answer: boolean;
}

export interface LearningSessionViewModel extends Pick<
  LearningSessionPlan,
  'session_id' | 'status' | 'timezone' | 'created_at' | 'updated_at'
> {
  budget_minutes: 5 | 10 | 15;
  completed_budget_count: number;
  budget_task_count: number;
  due_remaining: number;
  budget_completed: boolean;
  due_completed: boolean;
  aggregate?: {
    budget_minutes: 5 | 10 | 15;
    estimated_minutes: number;
    budget_task_count: number;
    completed_budget_count: number;
    due_total: number;
    due_remaining: number;
    overdue_count: number;
    unfinished_count: number;
    again_ready_count: number;
    weak_old_count: number;
    new_available_count: number;
    form_recall_enabled: boolean;
  };
  items: LearningReviewItem[];
}

export interface LearningAttemptSubmit {
  session_id: string;
  item_id: string;
  attempt_id: string;
  operation_id: string;
  word_id: number;
  expected_revision: number | null;
  outcome: PracticeOutcome;
  rating: SrsRating | null;
  answer_text: string;
  duration_ms?: number | null;
  assisted: boolean;
  revealed_before_answer: boolean;
}

const GRADES: ReadonlyArray<{
  k: SrsRating;
  l: string;
  hint: string;
  cls: string;
}> = [
  { k: 'again', l: 'Again', hint: '<1m', cls: 'g-again' },
  { k: 'hard', l: 'Hard', hint: '8m', cls: 'g-hard' },
  { k: 'good', l: 'Good', hint: '2d', cls: 'g-good' },
  { k: 'easy', l: 'Easy', hint: '9d', cls: 'g-easy' },
];

interface ReviewSessionProps {
  /** Open the full word-profile drawer (encounters, practice trail, history). */
  onDrillLemma?: (lemma: string) => void;
  dailySession?: LearningSessionViewModel | null;
  submittingDailyAttempt?: boolean;
  dailyError?: string | null;
  onSubmitDailyAttempt?: (attempt: LearningAttemptSubmit) => void | Promise<void>;
  onSkipDailyItem?: (attempt: LearningAttemptSubmit) => void | Promise<void>;
  onResumeDailySession?: () => void | Promise<void>;
  onPauseDailySession?: () => void | Promise<void>;
  onEnableFormRecall?: (item: LearningReviewItem) => void | Promise<void>;
  onRevealDailyItem?: (
    sessionId: string,
    itemId: string,
    attemptId: string
  ) => void | Promise<void>;
}

/** Renders one item from the shared daily learning session plan. */
export function ReviewSession({
  onDrillLemma,
  dailySession,
  submittingDailyAttempt = false,
  dailyError = null,
  onSubmitDailyAttempt,
  onSkipDailyItem,
  onPauseDailySession,
  onResumeDailySession,
  onEnableFormRecall,
  onRevealDailyItem,
}: ReviewSessionProps = {}) {
  if (dailySession) {
    return (
      <DailyReviewSession
        session={dailySession}
        submitting={submittingDailyAttempt}
        error={dailyError}
        onSubmit={onSubmitDailyAttempt}
        onSkip={onSkipDailyItem}
        onPause={onPauseDailySession}
        onResume={onResumeDailySession}
        onEnableFormRecall={onEnableFormRecall}
        onReveal={onRevealDailyItem}
        onDrillLemma={onDrillLemma}
      />
    );
  }

  return (
    <div className="page" style={{ maxWidth: 760 }}>
      <Empty
        image={Empty.PRESENTED_IMAGE_SIMPLE}
        description="Start or continue a daily learning session to review due work."
      />
    </div>
  );
}

function DailyReviewSession({
  session,
  submitting,
  error,
  onSubmit,
  onSkip,
  onPause,
  onResume,
  onEnableFormRecall,
  onReveal,
  onDrillLemma,
}: {
  session: LearningSessionViewModel;
  submitting: boolean;
  error: string | null;
  onSubmit?: (attempt: LearningAttemptSubmit) => void | Promise<void>;
  onSkip?: (attempt: LearningAttemptSubmit) => void | Promise<void>;
  onResume?: () => void | Promise<void>;
  onPause?: () => void | Promise<void>;
  onEnableFormRecall?: (item: LearningReviewItem) => void | Promise<void>;
  onReveal?: (sessionId: string, itemId: string, attemptId: string) => void | Promise<void>;
  onDrillLemma?: (lemma: string) => void;
}) {
  const [localReveal, setLocalReveal] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [answerText, setAnswerText] = useState('');
  const [startedAt, setStartedAt] = useState(() => Date.now());
  const [manualOutcome, setManualOutcome] = useState<'correct' | 'incorrect' | 'ambiguous' | null>(
    null
  );
  const [nowMs, setNowMs] = useState(() => Date.now());
  const pendingItems = useMemo(
    () => session.items.filter((item) => item.status === 'pending'),
    [session.items]
  );
  // A newly due or unburied sibling must not replace the question being answered.
  const current =
    pendingItems.find((item) => item.item_id === selectedId && isReadyForReview(item, nowMs)) ??
    pendingItems.find((item) => isReadyForReview(item, nowMs)) ??
    null;
  const revealed = localReveal || Boolean(current?.revealed_before_answer);
  const assisted = revealed || Boolean(current?.assisted);
  const nextReadyAt = session.items.reduce<number | null>((earliest, item) => {
    const readyAt =
      item.status === 'buried'
        ? Math.max(item.buried_until ?? nowMs, item.due ?? 0)
        : item.status === 'pending' && !isReadyForReview(item, nowMs)
          ? item.due
          : null;
    return readyAt === null ? earliest : Math.min(earliest ?? readyAt, readyAt);
  }, null);

  useEffect(() => {
    setNowMs(Date.now());
  }, [session.session_id, session.updated_at, session.items]);

  useEffect(() => {
    if (nextReadyAt === null || nextReadyAt <= nowMs) return;
    const delay = Math.min(Math.max(0, nextReadyAt - nowMs), 60_000);
    const id = window.setTimeout(() => setNowMs(Date.now()), delay);
    return () => window.clearTimeout(id);
  }, [nextReadyAt, nowMs]);

  // Reset before the new question can receive its first keystroke or reveal.
  useLayoutEffect(() => {
    setSelectedId(current?.item_id ?? null);
    setLocalReveal(false);
    setAnswerText('');
    setStartedAt(Date.now());
    setManualOutcome(null);
  }, [session.session_id, current?.item_id, current?.attempt_id]);

  const baseAttempt = useCallback(
    (outcome: PracticeOutcome, rating: SrsRating | null): LearningAttemptSubmit | null => {
      if (!current) return null;
      return {
        session_id: session.session_id,
        item_id: current.item_id,
        attempt_id: current.attempt_id,
        operation_id: [
          'attempt',
          session.session_id,
          current.item_id,
          current.attempt_id,
          outcome,
          rating ?? 'none',
          current.expected_revision,
        ].join(':'),
        word_id: current.word_id,
        expected_revision: current.expected_revision,
        outcome,
        rating,
        answer_text: answerText.trim(),
        duration_ms: Math.max(0, Date.now() - startedAt),
        assisted,
        revealed_before_answer: revealed,
      };
    },
    [answerText, assisted, current, revealed, session.session_id, startedAt]
  );

  const submitRating = (rating: SrsRating) => {
    const outcome: PracticeOutcome = assisted && rating !== 'again' ? 'correct' : rating;
    const attempt = baseAttempt(outcome, assisted || revealed ? null : rating);
    if (attempt) void onSubmit?.(attempt);
  };

  const submitManual = () => {
    if (!manualOutcome || !current) return;
    const rating: SrsRating | null =
      manualOutcome === 'correct' && isRecallActivity(current.activity) && !assisted && !revealed
        ? 'good'
        : null;
    const outcome: PracticeOutcome =
      manualOutcome === 'correct'
        ? rating
          ? 'good'
          : 'correct'
        : manualOutcome === 'incorrect'
          ? 'again'
          : 'ambiguous';
    const attempt = baseAttempt(outcome, rating);
    if (attempt) void onSubmit?.(attempt);
  };

  const skip = () => {
    const attempt = baseAttempt('skipped', null);
    if (attempt) void (onSkip ?? onSubmit)?.(attempt);
  };

  const noAnswer = () => {
    const attempt = baseAttempt('unanswered', null);
    if (attempt) void (onSkip ?? onSubmit)?.(attempt);
  };

  if (session.status === 'paused') {
    return (
      <div className="page" style={{ maxWidth: 760 }}>
        <div className="card" style={{ padding: 40, textAlign: 'center' }}>
          <h1 className="page-title">Session paused</h1>
          {error && <Alert type="error" title="Resume failed" description={error} />}
          <button
            type="button"
            className="btn primary sm"
            disabled={submitting || !onResume}
            onClick={() => void onResume?.()}
          >
            Resume session
          </button>
        </div>
      </div>
    );
  }

  if (!current) {
    const waitingForDue = nextReadyAt !== null;
    const handledCount = countHandledItems(session.items);
    const skipped = session.items.filter(
      (item) =>
        item.status === 'skipped' && isRecallActivity(item.activity) && item.reason !== 'new_target'
    ).length;
    return (
      <div className="page" style={{ maxWidth: 760 }}>
        {error && (
          <Alert
            type="error"
            showIcon
            title="Review update failed"
            description={error}
            style={{ marginBottom: 16 }}
          />
        )}
        <div className="card" style={{ padding: 40, textAlign: 'center' }}>
          {waitingForDue ? (
            <Icons.Clock size={36} stroke="var(--review-line)" sw={2} />
          ) : (
            <Icons.Check size={36} stroke="var(--review-line)" sw={2} />
          )}
          <div className="serif" style={{ fontSize: 28, marginTop: 12, color: 'var(--ink)' }}>
            {waitingForDue ? 'Next review ready soon' : 'Session finished'}
          </div>
          <div className="serif" style={{ color: 'var(--ink-3)', marginTop: 6 }}>
            {waitingForDue
              ? nextReadyAt > nowMs
                ? `Ready in ${formatWait(nextReadyAt - nowMs)}`
                : 'Checking availability…'
              : `${handledCount} of ${session.budget_task_count} session tasks handled`}{' '}
            · {session.due_remaining} reviews left in this session
            {skipped > 0 && (
              <div>
                {skipped} skipped review{skipped === 1 ? '' : 's'} may still be due.
              </div>
            )}
          </div>
          {onPause && waitingForDue && (
            <button
              type="button"
              className="btn ghost sm"
              style={{ marginTop: 16 }}
              onClick={() => void onPause()}
            >
              Pause
            </button>
          )}
        </div>
      </div>
    );
  }

  const isFormRecall = current.activity === 'form_recall';
  const isContextCloze = current.activity === 'context_cloze';
  const hasCachedAnswer = hasCachedAnswerSnapshot(current);
  const canIndependentSuccess = !assisted && !revealed && hasCachedAnswer;
  const canSubmitFsrs =
    hasCachedAnswer &&
    isRecallActivity(current.activity) &&
    Boolean(current.card && current.rating_previews);
  const focusSense = current.prompt.focus_sense?.trim() || 'selected sense';
  const answer = isFormRecall
    ? cachedFormAnswer(current)
    : isContextCloze
      ? current.lemma
      : cachedMeaningAnswer(current);
  const promptText = isFormRecall
    ? current.prompt.gloss?.trim() || current.prompt.focus_sense?.trim() || 'Recall the word form'
    : isContextCloze
      ? current.prompt.cloze_text || clozeContext(current.prompt.context, current.lemma)
      : current.lemma;

  return (
    <div className="page" style={{ maxWidth: 760 }}>
      <div className="page-header">
        <div>
          <div className="page-eyebrow">
            Daily plan · {session.timezone} · {session.budget_minutes} min
          </div>
          <h1 className="page-title">
            Review<em>.</em>
          </h1>
          <p className="page-sub">
            {session.completed_budget_count} of {session.budget_task_count} budget tasks complete;{' '}
            {session.due_remaining} reviews left in this session.
          </p>
        </div>
        <div className="row gap-12">
          {onEnableFormRecall &&
            revealed &&
            current.activity === 'meaning_recall' &&
            hasFormRecallCue(current) && (
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => void onEnableFormRecall(current)}
              >
                Add word form recall
              </button>
            )}
          {onPause && (
            <button type="button" className="btn ghost sm" onClick={() => void onPause()}>
              Pause
            </button>
          )}
        </div>
      </div>

      {error && (
        <Alert
          type="error"
          showIcon
          title="Review update failed"
          description={error}
          style={{ marginBottom: 16 }}
        />
      )}

      <div className="card flashcard">
        <div className="fc-meta">
          <span className="chip">
            {isFormRecall
              ? 'Word form recall'
              : isContextCloze
                ? 'Context cloze'
                : 'Meaning recall'}
          </span>
          {!isContextCloze && <span className="chip">rev {current.prompt.card_revision}</span>}
          {current.due && current.due <= nowMs && <span className="chip">due now</span>}
          <span className="chip">{formatDuration(current.estimated_ms)} budget</span>
          {current.prompt.prompt_version > 1 && (
            <span className="chip">prompt v{current.prompt.prompt_version}</span>
          )}
        </div>
        <div className="fc-word">{promptText}</div>
        {revealed && current.prompt.context && (
          <div className="serif fc-ctx-sentence" style={{ marginBottom: 12 }}>
            {current.prompt.context}
          </div>
        )}
        <Input.TextArea
          value={answerText}
          onChange={(event) => setAnswerText(event.target.value)}
          autoSize={{ minRows: 2, maxRows: 4 }}
          placeholder={
            isFormRecall || isContextCloze
              ? 'Type the English word'
              : 'Recall the meaning before reveal'
          }
        />
        <div className="fc-answer-tools">
          <button
            type="button"
            className="btn ghost sm"
            onClick={() => {
              setLocalReveal(true);
              setManualOutcome(null);
              void onReveal?.(session.session_id, current.item_id, current.attempt_id);
            }}
          >
            Show answer
          </button>
          <button type="button" className="btn ghost sm" disabled={submitting} onClick={noAnswer}>
            No answer
          </button>
          <button type="button" className="btn ghost sm" disabled={submitting} onClick={skip}>
            Skip
          </button>
        </div>
        {revealed && (
          <div className="fc-answer">
            <div className="lv-section-title">Cached answer snapshot</div>
            {hasCachedAnswer && answer ? (
              <>
                <div className="serif" style={{ marginTop: 6, color: 'var(--ink)' }}>
                  {answer}
                </div>
                <div className="lv-chips" style={{ marginTop: 8 }}>
                  {current.prompt.focus_sense?.trim() && (
                    <span className="chip">Focus: {focusSense}</span>
                  )}
                  {current.prompt.accepted_forms.filter(Boolean).map((acceptedAnswer) => (
                    <span key={acceptedAnswer} className="chip">
                      accepts {acceptedAnswer}
                    </span>
                  ))}
                </div>
              </>
            ) : (
              <Alert
                type="warning"
                showIcon
                title="Missing cached answer"
                description="Edit this card snapshot before grading it as recalled."
                style={{ marginTop: 8 }}
              />
            )}
          </div>
        )}
        <div className="fc-self-check">
          <Radio.Group
            value={manualOutcome}
            onChange={(event) => setManualOutcome(event.target.value)}
            options={[
              { label: 'Independent correct', value: 'correct', disabled: !canIndependentSuccess },
              { label: 'Incorrect / forgot', value: 'incorrect', disabled: !hasCachedAnswer },
              { label: 'Ambiguous', value: 'ambiguous', disabled: !hasCachedAnswer },
            ]}
          />
          <button
            type="button"
            className="btn primary sm"
            disabled={!manualOutcome || submitting}
            onClick={submitManual}
          >
            Save result
          </button>
        </div>
        <div className="fc-grades">
          {GRADES.map((g) => (
            <button
              key={g.k}
              type="button"
              className={'grade ' + g.cls}
              disabled={submitting || !canSubmitFsrs}
              onClick={() => submitRating(g.k)}
            >
              <div className="g-l">{g.l}</div>
              <div className="g-h mono">
                {assisted || revealed || isContextCloze
                  ? 'practice only'
                  : current.rating_previews
                    ? formatPreview(current.rating_previews[g.k].due)
                    : 'sync'}
              </div>
            </button>
          ))}
        </div>
        {!canSubmitFsrs && (
          <div className="small dim" style={{ marginTop: 10 }}>
            {isRecallActivity(current.activity)
              ? hasCachedAnswer
                ? 'Waiting for the persisted card snapshot before this item can change its schedule.'
                : 'Missing cached answer. Use No answer or Skip until the card snapshot is edited.'
              : 'This practice item records evidence only and does not change the card schedule.'}
          </div>
        )}
        {assisted && (
          <div className="small dim" style={{ marginTop: 10 }}>
            Assisted answers are saved as practice evidence and do not count as independent success.
          </div>
        )}
        {onDrillLemma && revealed && (
          <button
            type="button"
            className="btn ghost sm"
            style={{ marginTop: 12 }}
            onClick={() => onDrillLemma(current.lemma)}
          >
            Full trail
          </button>
        )}
      </div>

      <style>{`
        .lv-section-title {
          font-size: 11px; letter-spacing: 0.08em; text-transform: uppercase;
          color: var(--ink-3);
        }
        .lv-chips { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
        .fc-answer-tools { display: flex; gap: 8px; flex-wrap: wrap; margin-top: 12px; }
        .fc-self-check {
          display: flex; justify-content: space-between; align-items: center; gap: 12px;
          flex-wrap: wrap; margin-top: 18px; padding-top: 14px; border-top: 1px solid var(--rule-soft);
        }
      `}</style>
    </div>
  );
}

function isRecallActivity(
  activity: LearningActivity
): activity is 'meaning_recall' | 'form_recall' {
  return activity === 'meaning_recall' || activity === 'form_recall';
}

function isReadyForReview(item: LearningReviewItem, nowMs: number): boolean {
  return !isRecallActivity(item.activity) || item.due === null || item.due <= nowMs;
}

function countHandledItems(items: LearningReviewItem[]): number {
  return items.filter(
    (item) => item.status !== 'pending' && item.status !== 'buried' && item.status !== 'failed'
  ).length;
}

function hasCachedAnswerSnapshot(item: LearningReviewItem): boolean {
  if (item.activity === 'meaning_recall') {
    return Boolean(
      item.prompt.gloss?.trim() ||
      item.prompt.focus_sense?.trim() ||
      item.prompt.accepted_forms.some((answer) => answer.trim())
    );
  }
  if (item.activity === 'form_recall') {
    return hasFormRecallCue(item) && item.prompt.accepted_forms.some((answer) => answer.trim());
  }
  return true;
}

function hasFormRecallCue(item: LearningReviewItem): boolean {
  return Boolean(item.prompt.gloss?.trim() || item.prompt.focus_sense?.trim());
}

function cachedMeaningAnswer(item: LearningReviewItem): string | null {
  return (
    item.prompt.gloss?.trim() ||
    item.prompt.focus_sense?.trim() ||
    item.prompt.accepted_forms.find((answer) => answer.trim())?.trim() ||
    null
  );
}

function cachedFormAnswer(item: LearningReviewItem): string | null {
  return item.prompt.accepted_forms.find((answer) => answer.trim())?.trim() || null;
}

function clozeContext(context: string | null, lemma: string): string {
  if (!context) return 'Fill the blank from context.';
  const escaped = lemma.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return context.replace(new RegExp(escaped, 'gi'), '_____');
}

function formatDuration(ms: number): string {
  const minutes = Math.max(1, Math.ceil(ms / 60_000));
  return `${minutes} min`;
}

function formatWait(ms: number): string {
  const seconds = Math.max(0, Math.ceil(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  return `${Math.ceil(seconds / 60)} min`;
}

function formatPreview(dueMs: number): string {
  const delta = Math.max(0, dueMs - Date.now());
  const minutes = Math.round(delta / 60_000);
  if (minutes < 60) return `${Math.max(1, minutes)} min`;
  const hours = Math.round(minutes / 60);
  if (hours < 36) return `${hours} h`;
  return `${Math.round(hours / 24)} d`;
}
