// Thin wrapper around ts-fsrs that makes the scheduling step testable with
// an injected clock. Pure — no Tauri / DOM dependencies — so the
// auto-promotion logic is trivial to unit-test in vitest.

import {
  createEmptyCard,
  FSRSVersion,
  fsrs as buildFsrs,
  Rating,
  State,
  dateDiffInDays,
  type Card,
  type FSRS,
  type FSRSParameters,
  type Grade,
} from 'ts-fsrs';

// Record the installed scheduler package, independent of the version on an older card.
export const SCHEDULER_VERSION = `ts-fsrs@${FSRSVersion.replace(/^v/, '')}`;

export type SrsRating = 'again' | 'hard' | 'good' | 'easy';
export type CardKind = 'meaning_recall' | 'form_recall';
export type SrsCardState =
  typeof State.New | typeof State.Learning | typeof State.Review | typeof State.Relearning;

/** Integer codes the Rust `srs_review_log.rating` column stores. */
export const RATING_CODE: Record<SrsRating, number> = {
  again: 1,
  hard: 2,
  good: 3,
  easy: 4,
};

export const RATING_LABEL: Record<SrsRating, string> = {
  again: 'Again',
  hard: 'Hard',
  good: 'Good',
  easy: 'Easy',
};

export const CARD_STATE = {
  new: State.New,
  learning: State.Learning,
  review: State.Review,
  relearning: State.Relearning,
} as const;

const RATING_ENUM: Record<SrsRating, Grade> = {
  again: Rating.Again as Grade,
  hard: Rating.Hard as Grade,
  good: Rating.Good as Grade,
  easy: Rating.Easy as Grade,
};

/**
 * Card snapshot returned by the Rust `list_due_srs` IPC. `last_review` /
 * `due` are millisecond-epoch integers; `stability` / `difficulty` are
 * floats; everything else is an integer. Matches the Serialize shape of
 * `db::srs::DueCard`.
 */
export interface PersistedCard {
  word_id: number;
  lemma: string;
  card_kind?: CardKind;
  state?: SrsCardState;
  stability: number;
  difficulty: number;
  elapsed_days: number;
  scheduled_days: number;
  learning_steps?: number;
  reps: number;
  lapses: number;
  last_review: number | null;
  due: number;
  revision?: number;
  schedule_epoch?: number;
  scheduler_version?: string;
  params_json?: string | null;
  prompt_json?: string | null;
  enabled?: boolean;
  legacy_status?: string | null;
}

/** Complete ts-fsrs card state that Rust persists for revision-CAS writes. */
export interface SchedulingUpdate {
  state: SrsCardState;
  stability: number;
  difficulty: number;
  elapsed_days: number;
  scheduled_days: number;
  learning_steps: number;
  reps: number;
  lapses: number;
  last_review: number | null;
  /** Epoch-ms of the next due time. */
  due: number;
}

export type RatingPreview = Record<SrsRating, SchedulingUpdate>;

/**
 * Inflate a persisted row into a ts-fsrs `Card`.
 *
 * A freshly-added card (reps=0 in Rust, stability=0 by the add_to_srs
 * defaults) is rehydrated via `createEmptyCard()` so ts-fsrs runs its
 * init-stability branch — it rejects any `stability < S_MIN` on the
 * review path. Only cards that have already been reviewed carry their
 * persisted FSRS memory state forward.
 */
export function cardFromPersisted(row: PersistedCard, referenceMs?: number): Card {
  if (row.reps === 0 || row.legacy_status === 'needs_rebaseline') {
    // Rehydrate a fresh-from-Rust card. ts-fsrs's createEmptyCard() produces
    // state=New + stability=0 which the scheduler will initialise on first
    // review — our persisted stability/difficulty are the add_to_srs
    // placeholders (0 / 5), not meaningful memory state yet.
    const fresh = createEmptyCard(referenceMs ? new Date(referenceMs) : new Date(row.due));
    fresh.state = State.New;
    fresh.learning_steps = 0;
    return fresh;
  }
  const base = createEmptyCard();
  return {
    ...base,
    state: row.state ?? State.Review,
    stability: row.stability,
    difficulty: row.difficulty,
    scheduled_days: row.scheduled_days,
    learning_steps: row.learning_steps ?? 0,
    reps: row.reps,
    lapses: row.lapses,
    last_review: row.last_review ? new Date(row.last_review) : undefined,
    due: new Date(row.due),
  };
}

/**
 * Days elapsed since the previous review, as ts-fsrs v5 stored them on
 * `Card.elapsed_days`: UTC calendar days between the pre-review
 * `last_review` and the review time, or 0 for New cards / cards without a
 * previous review. ts-fsrs v6 removed the field from `Card`, but the Rust
 * schema still persists it, so we recompute it from the pre-review snapshot.
 */
export function elapsedDaysAtReview(preReview: Card, now: Date): number {
  if (preReview.state !== State.New && preReview.last_review) {
    return dateDiffInDays(preReview.last_review, now);
  }
  return 0;
}

/** Flatten a ts-fsrs `Card` back into the serialisable update payload. */
export function updateFromCard(card: Card, elapsedDays: number): SchedulingUpdate {
  return {
    state: card.state,
    stability: card.stability,
    difficulty: card.difficulty,
    elapsed_days: Math.round(elapsedDays),
    scheduled_days: Math.round(card.scheduled_days),
    learning_steps: card.learning_steps,
    reps: card.reps,
    lapses: card.lapses,
    last_review: card.last_review ? card.last_review.getTime() : null,
    due: card.due.getTime(),
  };
}

let _scheduler: FSRS | null = null;
function scheduler(params?: Partial<FSRSParameters>): FSRS {
  if (params) return buildFsrs({ enable_fuzz: false, ...params });
  if (!_scheduler) _scheduler = buildFsrs({ enable_fuzz: false });
  return _scheduler;
}

export function parseSchedulerParams(paramsJson?: string | null): Partial<FSRSParameters> {
  if (!paramsJson) return {};
  const parsed = JSON.parse(paramsJson) as Partial<FSRSParameters>;
  return { enable_fuzz: false, ...parsed };
}

/**
 * Apply a rating to a persisted card snapshot at `nowMs` and return the
 * update payload Rust should write back. Pure — `nowMs` is injected so
 * integration tests can advance a fake clock.
 */
export function schedule(
  persisted: PersistedCard,
  rating: SrsRating,
  nowMs: number
): SchedulingUpdate {
  const card = cardFromPersisted(persisted, nowMs);
  const now = new Date(nowMs);
  const elapsedDays = elapsedDaysAtReview(card, now);
  const result = scheduler(parseSchedulerParams(persisted.params_json)).next(
    card,
    now,
    RATING_ENUM[rating]
  );
  return updateFromCard(result.card, elapsedDays);
}

export function previewSchedule(persisted: PersistedCard, nowMs: number): RatingPreview {
  const card = cardFromPersisted(persisted, nowMs);
  const now = new Date(nowMs);
  const elapsedDays = elapsedDaysAtReview(card, now);
  const preview = scheduler(parseSchedulerParams(persisted.params_json)).repeat(card, now);
  return {
    again: updateFromCard(preview[Rating.Again].card, elapsedDays),
    hard: updateFromCard(preview[Rating.Hard].card, elapsedDays),
    good: updateFromCard(preview[Rating.Good].card, elapsedDays),
    easy: updateFromCard(preview[Rating.Easy].card, elapsedDays),
  };
}
