'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useWordStore } from '@/app/stores/wordStore';
import type {
  LearningCaptureInput,
  LearningCaptureOutcome,
} from '@/app/components/dictionary/WordLookupModal';
import type { DailyBudgetMinutes, DailyPlanSummary } from '@/app/components/learning/LearningView';
import type {
  LearningAttemptSubmit,
  LearningReviewItem,
  LearningSessionViewModel,
} from '@/app/components/srs/ReviewSession';
import {
  addLearningCard,
  captureLearningTarget,
  pauseLearningSession,
  recordPracticeAttempt,
  recordSessionItemEvent,
  resumeLearningSession,
  startLearningSession,
  submitLearningReview,
  type LearningPlanItem,
  type LearningSessionPlan,
  type PersistedCard,
  type RecordPracticeAttemptInput,
  type SubmitReviewInput,
} from '@/app/lib/learning-ipc';
import {
  buildReviewOperationFingerprint,
  isFsrsEligible,
  DEFAULT_DAILY_NEW_LIMIT,
  DEFAULT_SESSION_MINUTES,
  learningDay,
} from '@/app/lib/learning';
import { getSetting, isTauri } from '@/app/lib/ipc';
import { recoveryStorageKey } from '@/app/lib/recovery-storage';
import { previewSchedule, schedule, SCHEDULER_VERSION } from '@/app/lib/srs';
import { LEARNING_TIMEZONE_KEY, useSettingsStore } from '@/app/stores/settingsStore';

interface UseDailyLearningResult {
  dailyPlan: DailyPlanSummary | null;
  dailySession: LearningSessionViewModel | null;
  loading: boolean;
  error: string | null;
  submitting: boolean;
  start: (budgetMinutes: DailyBudgetMinutes) => Promise<void>;
  resume: () => Promise<boolean>;
  pause: () => Promise<void>;
  submitAttempt: (attempt: LearningAttemptSubmit) => Promise<void>;
  skipAttempt: (attempt: LearningAttemptSubmit) => Promise<void>;
  revealItem: (sessionId: string, itemId: string, attemptId?: string) => Promise<void>;
  captureTarget: (input: LearningCaptureInput) => Promise<LearningCaptureOutcome>;
  enableFormRecallForItem: (item: LearningReviewItem) => Promise<void>;
}

type EnrichedPlanItem = LearningPlanItem & {
  attempt_id?: string;
  card?: PersistedCard | null;
  card_snapshot?: PersistedCard;
  assisted?: boolean;
  revealed_before_answer?: boolean;
};

type EnrichedSessionPlan = LearningSessionPlan & {
  budget_minutes?: DailyBudgetMinutes;
  session_minutes?: DailyBudgetMinutes;
  completed_budget_count?: number;
  budget_task_count?: number;
  due_total?: number;
  due_remaining?: number;
  overdue_count?: number;
  unfinished_count?: number;
  again_ready_count?: number;
  weak_old_count?: number;
  new_available_count?: number;
  form_recall_enabled?: boolean;
};

type PendingSubmission =
  | { kind: 'review'; input: SubmitReviewInput }
  | { kind: 'attempt'; input: RecordPracticeAttemptInput };

const PENDING_SUBMISSION_PREFIX = 'learning:pending:';
const REVEALED_ITEM_PREFIX = 'learning:revealed:';

export function useDailyLearning(): UseDailyLearningResult {
  const queryClient = useQueryClient();
  const [session, setSession] = useState<LearningSessionPlan | null>(null);
  const [loading, setLoading] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async (sessionId?: string | null, sessionTimezone?: string | null) => {
    if (!isTauri()) return null;
    setLoading(true);
    setError(null);
    try {
      const timezone = await resolveLearningTimezone(sessionTimezone);
      const next = await readSession(sessionId ?? null, timezone);
      setSession(next);
      return next;
    } catch (err) {
      setError(String(err));
      return null;
    } finally {
      setLoading(false);
    }
  }, []);

  const resume = useCallback(async () => {
    if (!isTauri()) return false;
    if (session && session.learning_day !== learningDay(Date.now(), session.timezone)) {
      return Boolean(await reload(null, session.timezone));
    }
    if (session?.status === 'paused') {
      setLoading(true);
      setError(null);
      const now = Date.now();
      try {
        const input = {
          operation_id: `resume:${session.session_id}:${now}`,
          input_fingerprint: JSON.stringify({ session_id: session.session_id, now_ms: now }),
          session_id: session.session_id,
          item_id: '__session__',
          event: 'resume' as const,
          occurred_at: now,
        };
        const outcome = await recordSessionItemEvent(input);
        if (outcome.session) {
          setSession(outcome.session);
          return true;
        }
      } catch (err) {
        setError(String(err));
        return false;
      } finally {
        setLoading(false);
      }
    }
    const next = await reload(session?.session_id ?? null, session?.timezone ?? null);
    return Boolean(next);
  }, [reload, session]);

  useEffect(() => {
    void reload(null);
  }, [reload]);

  useEffect(() => {
    if (!session || session.status === 'completed' || !isTauri() || loading || submitting) return;
    const now = Date.now();
    const nextDue = session.items
      .map((item) =>
        item.status === 'buried' ? item.buried_until : item.status === 'pending' ? item.due : null
      )
      .filter((due): due is number => typeof due === 'number' && due > now)
      .sort((a, b) => a - b)[0];
    const delay = nextDue ? Math.min(Math.max(1000, nextDue - now), 60_000) : 60_000;
    let cancelled = false;
    const refresh = async () => {
      try {
        const next = await readSession(session.session_id, session.timezone);
        // A foreground action or a changed session supersedes this poll.
        if (!cancelled) setSession(next);
      } catch (err) {
        if (!cancelled) {
          setError(String(err));
          id = window.setTimeout(refresh, 60_000);
        }
      }
    };
    let id = window.setTimeout(refresh, delay);
    return () => {
      cancelled = true;
      window.clearTimeout(id);
    };
  }, [session, loading, submitting]);

  const start = useCallback(
    async (budgetMinutes: DailyBudgetMinutes) => {
      if (!isTauri()) return;
      setLoading(true);
      setError(null);
      const now = Date.now();
      try {
        const { formRecallEnabled } = useSettingsStore.getState();
        const timezone = await resolveLearningTimezone(session?.timezone ?? null);
        const next = await startLearningSession({
          operation_id: `start:${timezone}:${now}:${budgetMinutes}:${formRecallEnabled ? 'form' : 'meaning'}`,
          timezone,
          now_ms: now,
          learning_day: learningDay(now, timezone),
          session_minutes: budgetMinutes,
          daily_new_limit: DEFAULT_DAILY_NEW_LIMIT,
          form_recall_enabled: formRecallEnabled,
        });
        setSession(next);
      } catch (err) {
        setError(String(err));
      } finally {
        setLoading(false);
      }
    },
    [session?.timezone]
  );

  const pause = useCallback(async () => {
    if (!session) return;
    setLoading(true);
    setError(null);
    const now = Date.now();
    try {
      const input = {
        operation_id: `pause:${session.session_id}:${now}`,
        input_fingerprint: JSON.stringify({ session_id: session.session_id, now_ms: now }),
        session_id: session.session_id,
        now_ms: now,
      };
      setSession(await pauseLearningSession(input));
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  }, [session]);

  const submitAttempt = useCallback(
    async (attempt: LearningAttemptSubmit) => {
      const activeSession = session;
      const item = findItem(activeSession, attempt.item_id);
      if (!activeSession || !item) return;
      const card = extractCard(item);
      const wordId = item.word_id;
      setSubmitting(true);
      setError(null);
      try {
        const cached = readPendingSubmission(attempt.operation_id);
        const submission =
          cached ??
          buildSubmission({
            attempt,
            item,
            card,
            wordId,
            reviewedAt: Date.now(),
            sessionTimezone: activeSession.timezone,
          });
        writePendingSubmission(attempt.operation_id, submission);

        if (submission.kind === 'review') {
          const outcome = await submitLearningReview(submission.input);
          removePendingSubmission(attempt.operation_id);
          clearRevealedItem(attempt.session_id, attempt.item_id);
          if (outcome.status === 'stale_revision') {
            setError('This card changed elsewhere; the session was reloaded.');
            await reload(attempt.session_id);
            return;
          }
          if (outcome.session) {
            setSession(outcome.session);
          } else {
            await reload(attempt.session_id);
          }
          return;
        }

        await recordPracticeAttempt(submission.input);
        removePendingSubmission(attempt.operation_id);
        clearRevealedItem(attempt.session_id, attempt.item_id);
        await reload(attempt.session_id);
      } catch (err) {
        setError(String(err));
      } finally {
        setSubmitting(false);
      }
    },
    [reload, session]
  );

  const skipAttempt = useCallback(
    async (attempt: LearningAttemptSubmit) => {
      await submitAttempt({ ...attempt, rating: null });
    },
    [submitAttempt]
  );

  const captureTarget = useCallback(
    async (input: LearningCaptureInput) => {
      if (!isTauri()) throw new Error('Adding to Learning requires the desktop app.');
      setLoading(true);
      setError(null);
      const now = Date.now();
      try {
        const payload = {
          operation_id: `capture:${input.lemma}:${now}`,
          input_fingerprint: JSON.stringify(input),
          ...input,
          accepted_forms: input.accepted_answers,
          scheduler_version: SCHEDULER_VERSION,
          now_ms: now,
        };
        const outcome = await captureLearningTarget(payload);
        if (outcome.word_state) useWordStore.getState().setState(input.lemma, outcome.word_state);
        void queryClient.invalidateQueries({ queryKey: ['words'] });
        return outcome;
      } catch (err) {
        setError(String(err));
        throw err;
      } finally {
        setLoading(false);
      }
    },
    [queryClient]
  );

  const enableFormRecallForItem = useCallback(
    async (item: LearningReviewItem) => {
      if (!isTauri()) return;
      setLoading(true);
      setError(null);
      const now = Date.now();
      const formCue = item.prompt.gloss?.trim() || item.prompt.focus_sense?.trim();
      if (!formCue) {
        setError('Cannot add form recall until this card has a cached meaning cue.');
        return;
      }
      const prompt = {
        prompt_version: item.prompt.prompt_version,
        card_revision: 0,
        focus_sense: item.prompt.focus_sense,
        gloss: formCue,
        part_of_speech: item.prompt.part_of_speech,
        accepted_forms: [item.lemma],
        context: item.prompt.context,
        provenance: item.prompt.provenance,
      };
      const inputFingerprint = JSON.stringify({
        word_id: item.word_id,
        lemma: item.lemma,
        card_kind: 'form_recall',
        prompt,
      });
      try {
        await addLearningCard({
          scheduler_version: SCHEDULER_VERSION,
          operation_id: `add-form-recall:${item.word_id}:${item.prompt.card_revision}`,
          input_fingerprint: inputFingerprint,
          lemma: item.lemma,
          card_kind: 'form_recall',
          prompt,
          now_ms: now,
        });
        await reload(session?.session_id ?? null, session?.timezone ?? null);
      } catch (err) {
        setError(String(err));
        throw err;
      } finally {
        setLoading(false);
      }
    },
    [reload, session?.session_id, session?.timezone]
  );

  const revealItem = useCallback(async (sessionId: string, itemId: string, attemptId?: string) => {
    const now = Date.now();
    writeRevealedItem(sessionId, itemId);
    setSession((current) => applyLocalReveal(current, sessionId, itemId));
    try {
      const input = {
        operation_id: ['event', sessionId, itemId, attemptId ?? 'current', 'reveal'].join(':'),
        input_fingerprint: JSON.stringify({
          session_id: sessionId,
          item_id: itemId,
          attempt_id: attemptId ?? null,
          event: 'reveal',
          occurred_at: now,
        }),
        session_id: sessionId,
        item_id: itemId,
        event: 'reveal' as const,
        occurred_at: now,
      };
      const outcome = await recordSessionItemEvent(input);
      const revealedSession = outcome.session;
      if (revealedSession) {
        setSession((current) =>
          current?.session_id === sessionId &&
          current.status === 'active' &&
          findItem(current, itemId)?.status === 'pending'
            ? revealedSession
            : current
        );
      }
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const dailySession = useMemo(() => (session ? toSessionViewModel(session) : null), [session]);
  const dailyPlan = useMemo(() => toPlanSummary(dailySession), [dailySession]);

  return {
    dailyPlan,
    dailySession,
    loading,
    error,
    submitting,
    start,
    resume,
    pause,
    submitAttempt,
    skipAttempt,
    revealItem,
    captureTarget,
    enableFormRecallForItem,
  };
}

function readSession(sessionId: string | null, timezone: string) {
  const now = Date.now();
  return resumeLearningSession({
    session_id: sessionId,
    timezone,
    now_ms: now,
    learning_day: learningDay(now, timezone),
  });
}

async function resolveLearningTimezone(sessionTimezone?: string | null): Promise<string> {
  if (sessionTimezone && isValidTimezone(sessionTimezone)) return sessionTimezone;
  if (isTauri()) {
    const raw = await getSetting(LEARNING_TIMEZONE_KEY);
    const parsed = parseStoredString(raw);
    if (parsed && isValidTimezone(parsed)) {
      useSettingsStore.setState({ learningTimezone: parsed });
      return parsed;
    }
  }
  return useSettingsStore.getState().learningTimezone;
}

function parseStoredString(raw: string | null): string | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw);
    return typeof parsed === 'string' ? parsed : null;
  } catch {
    return raw;
  }
}

function isValidTimezone(timezone: string): boolean {
  if (!timezone.trim()) return false;
  try {
    new Intl.DateTimeFormat('en-CA', { timeZone: timezone }).format(new Date(0));
    return true;
  } catch {
    return false;
  }
}

function toPlanSummary(session: LearningSessionViewModel | null): DailyPlanSummary | null {
  if (!session) return null;
  const pending = session.items.filter(
    (item) => item.status === 'pending' || item.status === 'buried'
  );
  const aggregate =
    session.aggregate ??
    ({
      budget_minutes: session.budget_minutes,
      estimated_minutes: Math.max(1, Math.ceil(sumEstimatedMs(pending) / 60_000)),
      budget_task_count: session.budget_task_count,
      completed_budget_count: session.completed_budget_count,
      due_total: session.items.filter((item) => isDueReason(item.reason)).length,
      due_remaining: session.due_remaining,
      overdue_count: pending.filter((item) => item.reason === 'overdue_review').length,
      unfinished_count: pending.length,
      again_ready_count: pending.filter(
        (item) =>
          item.status === 'pending' &&
          item.reason === 'due_learning' &&
          (item.due === null || item.due <= Date.now())
      ).length,
      weak_old_count: pending.filter((item) => item.reason === 'old_weak').length,
      new_available_count: pending.filter((item) => item.reason === 'new_target').length,
      form_recall_enabled: session.items.some((item) => item.card_kind === 'form_recall'),
    } satisfies NonNullable<LearningSessionViewModel['aggregate']>);
  return {
    session_id: session.session_id,
    status: session.status === 'failed' ? 'empty' : session.status,
    timezone: session.timezone,
    budget_minutes: session.budget_minutes,
    estimated_minutes: aggregate.estimated_minutes,
    budget_task_count: aggregate.budget_task_count,
    completed_budget_count: aggregate.completed_budget_count,
    due_total: aggregate.due_total,
    due_remaining: aggregate.due_remaining,
    overdue_count: aggregate.overdue_count,
    unfinished_count: aggregate.unfinished_count,
    again_ready_count: aggregate.again_ready_count,
    weak_old_count: aggregate.weak_old_count,
    new_available_count: aggregate.new_available_count,
    form_recall_enabled: aggregate.form_recall_enabled,
    last_item_label: pending[0]?.lemma ?? null,
  };
}

function toSessionViewModel(session: LearningSessionPlan): LearningSessionViewModel {
  const aggregate = readAggregate(session);
  return {
    session_id: session.session_id,
    status: session.status,
    timezone: session.timezone,
    created_at: session.created_at,
    updated_at: session.updated_at,
    budget_minutes: aggregate.budget_minutes,
    completed_budget_count: aggregate.completed_budget_count,
    budget_task_count: aggregate.budget_task_count,
    due_remaining: aggregate.due_remaining,
    budget_completed: aggregate.completed_budget_count >= aggregate.budget_task_count,
    due_completed: aggregate.due_remaining === 0,
    aggregate,
    items: session.items.map((item) => toReviewItem(item, session.session_id)),
  };
}

function toReviewItem(item: LearningPlanItem, sessionId: string): LearningReviewItem {
  const enriched = item as EnrichedPlanItem;
  const card = extractCard(item);
  const preview =
    card && isRecallActivity(item.activity) ? previewSchedule(card, Date.now()) : null;
  const prompt = item.prompt;

  return {
    ...item,
    prompt:
      'answer_snapshot' in prompt
        ? {
            accepted_forms: prompt.answer_snapshot.accepted_forms,
            focus_sense:
              typeof prompt.answer_snapshot.focus_sense === 'string'
                ? prompt.answer_snapshot.focus_sense
                : (prompt.answer_snapshot.focus_sense?.gloss ?? null),
            gloss: prompt.answer_snapshot.gloss,
            prompt_version: prompt.answer_snapshot.prompt_version ?? 1,
            card_revision: card?.revision ?? 0,
            part_of_speech: null,
            context: null,
            provenance: prompt.source,
            cloze_text: [prompt.cloze_text, prompt.focus_gloss].filter(Boolean).join(' '),
          }
        : prompt,
    attempt_id: enriched.attempt_id ?? `attempt:${item.item_id}`,
    card_kind: item.card_kind,
    activity: item.activity,
    expected_revision: item.expected_revision,
    rating_previews: preview,
    ...(card ? { card } : {}),
    assisted: Boolean(enriched.assisted) || wasRevealedItem(sessionId, item.item_id),
    revealed_before_answer:
      Boolean(enriched.revealed_before_answer) || wasRevealedItem(sessionId, item.item_id),
  };
}

function buildSubmission({
  attempt,
  item,
  card,
  wordId,
  reviewedAt,
  sessionTimezone,
}: {
  attempt: LearningAttemptSubmit;
  item: LearningPlanItem;
  card: PersistedCard | null;
  wordId: number;
  reviewedAt: number;
  sessionTimezone: string;
}): PendingSubmission {
  const result = {
    activity: item.activity,
    outcome: attempt.outcome,
    assisted: attempt.assisted,
    revealedBeforeAnswer: attempt.revealed_before_answer,
  };
  if (
    isFsrsEligible(result) &&
    attempt.rating === result.outcome &&
    card &&
    item.card_kind &&
    typeof attempt.expected_revision === 'number'
  ) {
    const update = schedule(card, attempt.rating, reviewedAt);
    const input: SubmitReviewInput = {
      operation_id: attempt.operation_id,
      input_fingerprint: buildReviewOperationFingerprint({
        session_id: attempt.session_id,
        item_id: attempt.item_id,
        word_id: wordId,
        card_kind: item.card_kind,
        rating: attempt.rating,
        expected_revision: attempt.expected_revision,
        update,
        reviewed_at: reviewedAt,
        scheduler_version: SCHEDULER_VERSION,
      }),
      session_id: attempt.session_id,
      item_id: attempt.item_id,
      attempt_id: attempt.attempt_id,
      word_id: wordId,
      card_kind: item.card_kind,
      activity: result.activity,
      rating: attempt.rating,
      expected_revision: attempt.expected_revision,
      update,
      reviewed_at: reviewedAt,
      scheduler_version: SCHEDULER_VERSION,
      params_json: card.params_json ?? '{}',
      timezone: sessionTimezone,
      learning_day: learningDay(reviewedAt, sessionTimezone),
      duration_ms: attempt.duration_ms ?? null,
      answer: attempt.answer_text || null,
    };
    return { kind: 'review', input };
  }

  return {
    kind: 'attempt',
    input: {
      operation_id: attempt.operation_id,
      input_fingerprint: JSON.stringify({
        session_id: attempt.session_id,
        item_id: attempt.item_id,
        word_id: wordId,
        outcome: attempt.outcome,
        assisted: attempt.assisted,
        revealed_before_answer: attempt.revealed_before_answer,
        occurred_at: reviewedAt,
      }),
      session_id: attempt.session_id,
      item_id: attempt.item_id,
      attempt_id: attempt.attempt_id,
      word_id: wordId,
      card_kind: item.card_kind,
      activity: item.activity,
      outcome: attempt.outcome,
      assisted: attempt.assisted,
      revealed_before_answer: attempt.revealed_before_answer,
      answer: attempt.answer_text || null,
      feedback_source: attempt.assisted ? 'assisted_reveal' : 'self',
      feedback_json: null,
      occurred_at: reviewedAt,
      duration_ms: attempt.duration_ms ?? null,
      material_id: null,
    },
  };
}

function isRecallActivity(
  activity: LearningPlanItem['activity']
): activity is 'meaning_recall' | 'form_recall' {
  return activity === 'meaning_recall' || activity === 'form_recall';
}

function readAggregate(session: LearningSessionPlan) {
  const enriched = session as EnrichedSessionPlan;
  const completedBudgetCount =
    enriched.completed_budget_count ??
    session.items.filter((item) => item.status === 'completed').length;
  const budgetTaskCount = enriched.budget_task_count ?? Math.max(1, session.items.length);
  const pending = session.items.filter(
    (item) => item.status === 'pending' || item.status === 'buried'
  );
  return {
    budget_minutes:
      enriched.budget_minutes ??
      enriched.session_minutes ??
      clampBudget(Math.ceil(sumEstimatedMs(session.items) / 60_000)),
    estimated_minutes: Math.max(1, Math.ceil(sumEstimatedMs(pending) / 60_000)),
    budget_task_count: budgetTaskCount,
    completed_budget_count: completedBudgetCount,
    due_total:
      enriched.due_total ?? session.items.filter((item) => isDueReason(item.reason)).length,
    due_remaining:
      enriched.due_remaining ?? pending.filter((item) => isDueReason(item.reason)).length,
    overdue_count:
      enriched.overdue_count ?? pending.filter((item) => item.reason === 'overdue_review').length,
    unfinished_count: enriched.unfinished_count ?? pending.length,
    again_ready_count:
      enriched.again_ready_count ??
      pending.filter(
        (item) =>
          item.status === 'pending' &&
          item.reason === 'due_learning' &&
          (item.due === null || item.due <= Date.now())
      ).length,
    weak_old_count:
      enriched.weak_old_count ?? pending.filter((item) => item.reason === 'old_weak').length,
    new_available_count:
      enriched.new_available_count ?? pending.filter((item) => item.reason === 'new_target').length,
    form_recall_enabled:
      enriched.form_recall_enabled ??
      session.items.some((item) => item.card_kind === 'form_recall'),
  };
}

function extractCard(item: LearningPlanItem): PersistedCard | null {
  const enriched = item as EnrichedPlanItem;
  if (enriched.card) return enriched.card;
  if (enriched.card_snapshot) return enriched.card_snapshot;
  return null;
}

function applyLocalReveal(
  session: LearningSessionPlan | null,
  sessionId: string,
  itemId: string
): LearningSessionPlan | null {
  if (!session) return session;
  if (session.session_id !== sessionId) return session;
  return {
    ...session,
    updated_at: Date.now(),
    items: session.items.map((item) =>
      item.item_id === itemId ? { ...item, assisted: true, revealed_before_answer: true } : item
    ),
  };
}

function findItem(session: LearningSessionPlan | null, itemId: string): LearningPlanItem | null {
  return session?.items.find((item) => item.item_id === itemId) ?? null;
}

function sumEstimatedMs(items: Array<Pick<LearningPlanItem, 'estimated_ms'>>): number {
  return items.reduce((sum, item) => sum + item.estimated_ms, 0);
}

function isDueReason(reason: LearningPlanItem['reason']): boolean {
  return reason === 'due_learning' || reason === 'overdue_review' || reason === 'due_review';
}

function clampBudget(minutes: number): DailyBudgetMinutes {
  if (minutes <= 5) return 5;
  if (minutes <= DEFAULT_SESSION_MINUTES) return 10;
  return 15;
}

function pendingSubmissionKey(operationId: string): string {
  return recoveryStorageKey(`${PENDING_SUBMISSION_PREFIX}${operationId}`);
}

function readPendingSubmission(operationId: string): PendingSubmission | null {
  if (typeof localStorage === 'undefined') return null;
  const raw = localStorage.getItem(pendingSubmissionKey(operationId));
  if (!raw) return null;
  try {
    return JSON.parse(raw) as PendingSubmission;
  } catch {
    return null;
  }
}

function writePendingSubmission(operationId: string, submission: PendingSubmission): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.setItem(pendingSubmissionKey(operationId), JSON.stringify(submission));
}

function removePendingSubmission(operationId: string): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.removeItem(pendingSubmissionKey(operationId));
}

function revealedItemKey(sessionId: string, itemId: string): string {
  return recoveryStorageKey(`${REVEALED_ITEM_PREFIX}${sessionId}:${itemId}`);
}

function writeRevealedItem(sessionId: string, itemId: string): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.setItem(revealedItemKey(sessionId, itemId), '1');
}

function clearRevealedItem(sessionId: string, itemId: string): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.removeItem(revealedItemKey(sessionId, itemId));
}

function wasRevealedItem(sessionId: string, itemId: string): boolean {
  if (typeof localStorage === 'undefined') return false;
  return localStorage.getItem(revealedItemKey(sessionId, itemId)) === '1';
}
