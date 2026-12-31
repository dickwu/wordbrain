import type { CardKind, PersistedCard, SchedulingUpdate, SrsRating } from './srs';

export const LEARNING_POLICY_VERSION = 'wordbrain-memory-v1';
export const DEFAULT_SESSION_MINUTES = 10;
export const DEFAULT_DAILY_NEW_LIMIT = 5;
export const SIBLING_BURY_MS = 30 * 60 * 1000;

export type LearningActivity =
  'meaning_recall' | 'form_recall' | 'context_cloze' | 'story_mcq' | 'writing';

export type LearningItemReason =
  'due_learning' | 'overdue_review' | 'due_review' | 'old_weak' | 'new_target' | 'optional_output';

export type LearningItemStatus =
  'pending' | 'buried' | 'completed' | 'skipped' | 'stale_revision' | 'failed';

export type PracticeOutcome =
  | 'again'
  | 'hard'
  | 'good'
  | 'easy'
  | 'correct'
  | 'incorrect'
  | 'ambiguous'
  | 'unassessed'
  | 'skipped'
  | 'unanswered'
  | 'system_failure';

export interface LearningPromptSnapshot {
  prompt_version: number;
  card_revision: number;
  focus_sense: string | null;
  gloss: string | null;
  part_of_speech: string | null;
  accepted_forms: string[];
  context: string | null;
  provenance: string | null;
}

export interface ContextClozePrompt {
  kind: 'context_cloze';
  mode: 'sentence_cloze' | 'focus_gloss';
  source: string;
  target_hidden: boolean;
  cloze_text: string;
  focus_gloss?: string | null;
  answer_snapshot: {
    accepted_forms: string[];
    gloss: string | null;
    prompt_version: number | null;
    focus_sense: string | { gloss?: string } | null;
  };
}

export interface LearningPlanItem {
  item_id: string;
  word_id: number;
  lemma: string;
  card_kind: CardKind | null;
  activity: LearningActivity;
  reason: LearningItemReason;
  expected_revision: number | null;
  due: number | null;
  estimated_ms: number;
  prompt: LearningPromptSnapshot | ContextClozePrompt;
  status: LearningItemStatus;
  buried_until?: number | null;
  attempt_id?: string;
  card_snapshot?: PersistedCard | null;
  card?: PersistedCard | null;
  assisted?: boolean;
  revealed_before_answer?: boolean;
  revealed_at?: number | null;
}

export interface LearningSessionPlan {
  session_id: string;
  policy_version: string;
  timezone: string;
  learning_day: string;
  status: 'active' | 'paused' | 'completed' | 'failed';
  created_at: number;
  updated_at: number;
  items: LearningPlanItem[];
  due_total: number;
  due_remaining: number;
  budget_task_count: number;
  completed_budget_count: number;
  session_minutes: number;
  daily_new_limit: number;
}

export interface CandidateCard extends PersistedCard {
  joined_learning_at?: number | null;
  last_practiced_at?: number | null;
  last_attempt_outcome?: PracticeOutcome | null;
  prompt: LearningPromptSnapshot;
}

export interface CandidatePolicyInput {
  due: CandidateCard[];
  oldWeak: CandidateCard[];
  newTargets: CandidateCard[];
  nowMs: number;
  sessionMinutes?: number;
  dailyNewRemaining?: number;
  medianDurationsMs?: Partial<Record<LearningActivity, number>>;
}

export function operationId(): string {
  return crypto.randomUUID();
}

export function learningDay(nowMs: number, timezone: string): string {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone: timezone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  }).formatToParts(new Date(nowMs));
  const year = parts.find((p) => p.type === 'year')?.value;
  const month = parts.find((p) => p.type === 'month')?.value;
  const day = parts.find((p) => p.type === 'day')?.value;
  if (!year || !month || !day) throw new Error(`invalid timezone: ${timezone}`);
  return `${year}-${month}-${day}`;
}

export function isFsrsEligible(input: {
  activity: LearningActivity;
  outcome: PracticeOutcome;
  assisted?: boolean;
  revealedBeforeAnswer?: boolean;
}): input is {
  activity: 'meaning_recall' | 'form_recall';
  outcome: SrsRating;
  assisted?: boolean;
  revealedBeforeAnswer?: boolean;
} {
  return (
    (input.activity === 'meaning_recall' || input.activity === 'form_recall') &&
    (input.outcome === 'again' ||
      input.outcome === 'hard' ||
      input.outcome === 'good' ||
      input.outcome === 'easy') &&
    !input.assisted &&
    !input.revealedBeforeAnswer
  );
}

/** @deprecated Historical policy fixture. Rust owns sibling burial and restoration. */
export function shouldBurySibling(input: {
  current: { word_id: number; card_kind: CardKind | null };
  completed: Array<{
    word_id: number;
    card_kind: CardKind | null;
    revealed_at?: number | null;
    completed_at: number;
  }>;
  nowMs: number;
}): boolean {
  return input.completed.some((item) => {
    if (item.word_id !== input.current.word_id) return false;
    if (item.card_kind === input.current.card_kind) return false;
    const influenceAt = item.revealed_at ?? item.completed_at;
    return input.nowMs - influenceAt < SIBLING_BURY_MS;
  });
}

/** @deprecated Historical policy fixture only. Start sessions through startLearningSession. */
export function buildLearningPlan(input: CandidatePolicyInput): LearningPlanItem[] {
  const budgetMs = (input.sessionMinutes ?? DEFAULT_SESSION_MINUTES) * 60 * 1000;
  const dailyNewRemaining = Math.max(0, input.dailyNewRemaining ?? 0);
  const durations = {
    meaning_recall: 30_000,
    form_recall: 30_000,
    context_cloze: 60_000,
    story_mcq: 60_000,
    writing: 120_000,
    ...input.medianDurationsMs,
  };
  let remaining = budgetMs;
  let newUsed = 0;

  const due = [...input.due].sort(compareDueCandidate);
  const oldWeak = [...input.oldWeak].sort(compareOldWeakCandidate);
  const newTargets = [...input.newTargets].sort(compareNewTargetCandidate);
  const out: LearningPlanItem[] = [];

  const oldWeakSlots = Math.min(2, Math.floor(due.length / 5), oldWeak.length);
  let dueSinceWeak = 0;
  while (due.length > 0 || oldWeakSlots > countReason(out, 'old_weak')) {
    if (
      oldWeakSlots > countReason(out, 'old_weak') &&
      dueSinceWeak >= 5 &&
      oldWeak.length > 0 &&
      append(oldWeak.shift()!, 'old_weak', 'context_cloze', durations.context_cloze)
    ) {
      dueSinceWeak = 0;
      continue;
    }
    const next = due.shift();
    if (!next) break;
    if (
      append(next, reasonForDue(next, input.nowMs), activityForCard(next), durations.meaning_recall)
    ) {
      dueSinceWeak += 1;
    }
  }

  for (const weak of oldWeak) {
    if (countReason(out, 'old_weak') >= oldWeakSlots) break;
    append(weak, 'old_weak', 'context_cloze', durations.context_cloze);
  }

  for (const target of newTargets) {
    if (newUsed >= dailyNewRemaining) break;
    if (append(target, 'new_target', activityForCard(target), durations.meaning_recall)) {
      newUsed += 1;
    }
  }

  return out;

  function append(
    card: CandidateCard,
    reason: LearningItemReason,
    activity: LearningActivity,
    estimatedMs: number
  ) {
    if (out.length > 0 && remaining < estimatedMs && reason === 'new_target') return false;
    remaining -= estimatedMs;
    out.push({
      item_id: `${card.word_id}:${card.card_kind ?? 'practice'}:${reason}:${card.revision ?? 0}`,
      word_id: card.word_id,
      lemma: card.lemma,
      card_kind: card.card_kind ?? null,
      activity,
      reason,
      expected_revision: card.revision ?? null,
      due: card.due ?? null,
      estimated_ms: estimatedMs,
      prompt: card.prompt,
      status: 'pending',
    });
    return true;
  }
}

export function buildReviewOperationFingerprint(input: {
  session_id: string;
  item_id: string;
  word_id: number;
  card_kind: CardKind;
  rating: SrsRating;
  expected_revision: number;
  update: SchedulingUpdate;
  reviewed_at: number;
  scheduler_version: string;
}): string {
  return JSON.stringify({
    session_id: input.session_id,
    item_id: input.item_id,
    word_id: input.word_id,
    card_kind: input.card_kind,
    rating: input.rating,
    expected_revision: input.expected_revision,
    update: input.update,
    reviewed_at: input.reviewed_at,
    scheduler_version: input.scheduler_version,
  });
}

function countReason(items: LearningPlanItem[], reason: LearningItemReason): number {
  return items.filter((item) => item.reason === reason).length;
}

function reasonForDue(card: CandidateCard, nowMs: number): LearningItemReason {
  if (card.state === 1 || card.state === 3) return 'due_learning';
  return card.due < nowMs ? 'overdue_review' : 'due_review';
}

function activityForCard(card: CandidateCard): LearningActivity {
  return card.card_kind === 'form_recall' ? 'form_recall' : 'meaning_recall';
}

function compareDueCandidate(a: CandidateCard, b: CandidateCard): number {
  return (
    a.due - b.due || a.word_id - b.word_id || (a.card_kind ?? '').localeCompare(b.card_kind ?? '')
  );
}

function compareOldWeakCandidate(a: CandidateCard, b: CandidateCard): number {
  const aLast = a.last_practiced_at ?? Number.NEGATIVE_INFINITY;
  const bLast = b.last_practiced_at ?? Number.NEGATIVE_INFINITY;
  return (
    aLast - bLast ||
    (a.joined_learning_at ?? 0) - (b.joined_learning_at ?? 0) ||
    a.word_id - b.word_id
  );
}

function compareNewTargetCandidate(a: CandidateCard, b: CandidateCard): number {
  return (a.joined_learning_at ?? 0) - (b.joined_learning_at ?? 0) || a.word_id - b.word_id;
}
