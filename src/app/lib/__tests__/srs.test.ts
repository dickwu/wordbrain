// Sanity checks on the ts-fsrs wrapper: stability + due both strictly
// advance across three successful reps, and an Again rating rewinds the
// card to a short due interval. Complements the Rust-side AC4 test which
// owns the persistence + graduation path.

import { describe, expect, it } from 'vitest';
import { previewSchedule, schedule, CARD_STATE, RATING_CODE, type PersistedCard } from '../srs';

const DAY_MS = 24 * 60 * 60 * 1000;

function emptyCard(): PersistedCard {
  return {
    word_id: 1,
    lemma: 'ephemeral',
    stability: 0,
    difficulty: 5,
    elapsed_days: 0,
    scheduled_days: 0,
    state: CARD_STATE.new,
    learning_steps: 0,
    reps: 0,
    lapses: 0,
    last_review: null,
    due: 0,
  };
}

describe('srs.schedule', () => {
  it('pushes due forward and raises stability across three Good ratings', () => {
    const t0 = 1_700_000_000_000;
    let card = emptyCard();
    let now = t0;

    const updates: number[] = [];
    let lastStability = 0;
    for (let i = 0; i < 3; i++) {
      const u = schedule(card, 'good', now);
      expect(u.due).toBeGreaterThan(now);
      expect(u.stability).toBeGreaterThanOrEqual(lastStability);
      updates.push(u.due - now);

      lastStability = u.stability;
      now = u.due; // fast-forward to the next due boundary
      card = {
        ...card,
        stability: u.stability,
        difficulty: u.difficulty,
        elapsed_days: u.elapsed_days,
        scheduled_days: u.scheduled_days,
        state: u.state,
        learning_steps: u.learning_steps,
        reps: u.reps,
        lapses: u.lapses,
        last_review: u.last_review,
        due: u.due,
      };
    }

    // Intervals monotonically increasing (FSRS expands intervals on success).
    expect(updates[1]).toBeGreaterThanOrEqual(updates[0]);
    expect(updates[2]).toBeGreaterThanOrEqual(updates[1]);
  });

  it('Again rating shortens the interval vs a Good rating', () => {
    const t0 = 1_700_000_000_000;
    const card = emptyCard();
    const good = schedule(card, 'good', t0);
    const again = schedule(card, 'again', t0);
    expect(again.due - t0).toBeLessThan(good.due - t0);
    // Rating codes are wire-level integers the Rust side expects.
    expect(RATING_CODE.again).toBe(1);
    expect(RATING_CODE.good).toBe(3);
  });

  it('produces integer day counts (Rust schema stores INTEGER)', () => {
    const t0 = 1_700_000_000_000;
    const u = schedule(emptyCard(), 'easy', t0);
    expect(Number.isInteger(u.elapsed_days)).toBe(true);
    expect(Number.isInteger(u.scheduled_days)).toBe(true);
    // Easy should at minimum schedule a day out.
    expect(u.due).toBeGreaterThanOrEqual(t0 + DAY_MS);
  });

  it('preserves ts-fsrs learning state so three Good ratings are 10m, 2d, 11d', () => {
    const t0 = 1_700_000_000_000;
    let card = emptyCard();
    let now = t0;

    const intervals: number[] = [];
    for (let i = 0; i < 3; i++) {
      const u = schedule(card, 'good', now);
      intervals.push(u.due - now);
      card = { ...card, ...u, due: u.due, last_review: u.last_review };
      now = u.due;
    }

    expect(intervals).toEqual([10 * 60 * 1000, 2 * DAY_MS, 11 * DAY_MS]);
    expect(card.state).toBe(CARD_STATE.review);
    expect(card.learning_steps).toBe(0);
    expect(card.reps).toBe(3);
  });

  it('rebaselines legacy imports as a fresh FSRS card on first review', () => {
    const t0 = 1_700_000_000_000;
    const legacy: PersistedCard = {
      ...emptyCard(),
      state: CARD_STATE.new,
      stability: 42,
      difficulty: 9,
      reps: 17,
      lapses: 3,
      last_review: t0 - 30 * DAY_MS,
      due: t0 - DAY_MS,
      revision: 8,
      schedule_epoch: 2,
      legacy_status: 'needs_rebaseline',
    };

    expect(schedule(legacy, 'good', t0)).toEqual(schedule(emptyCard(), 'good', t0));
  });

  it('previews the same four updates that schedule applies', () => {
    const t0 = 1_700_000_000_000;
    const card = emptyCard();
    const preview = previewSchedule(card, t0);

    expect(preview.again).toEqual(schedule(card, 'again', t0));
    expect(preview.hard).toEqual(schedule(card, 'hard', t0));
    expect(preview.good).toEqual(schedule(card, 'good', t0));
    expect(preview.easy).toEqual(schedule(card, 'easy', t0));
  });
});
