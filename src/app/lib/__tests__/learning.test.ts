import { describe, expect, it } from 'vitest';
import {
  buildLearningPlan,
  isFsrsEligible,
  learningDay,
  shouldBurySibling,
  type CandidateCard,
  type LearningPromptSnapshot,
} from '../learning';
import { CARD_STATE } from '../srs';

const DAY_MS = 24 * 60 * 60 * 1000;

const prompt: LearningPromptSnapshot = {
  prompt_version: 1,
  card_revision: 1,
  focus_sense: 'briefly existing',
  gloss: 'lasting for a very short time',
  part_of_speech: 'adj',
  accepted_forms: ['ephemeral'],
  context: 'An ephemeral signal crossed the screen.',
  provenance: 'test',
};

function card(id: number, due: number, overrides: Partial<CandidateCard> = {}): CandidateCard {
  return {
    word_id: id,
    lemma: `word-${id}`,
    card_kind: 'meaning_recall',
    state: CARD_STATE.review,
    stability: 1,
    difficulty: 5,
    elapsed_days: 0,
    scheduled_days: 0,
    learning_steps: 0,
    reps: 1,
    lapses: 0,
    last_review: null,
    due,
    revision: 1,
    prompt,
    ...overrides,
  };
}

describe('learning policy', () => {
  it('interleaves old weak words after each five due cards with a max of two slots', () => {
    const now = 1_700_000_000_000;
    const due = Array.from({ length: 12 }, (_, i) => card(i + 1, now - (12 - i) * 1000));
    const oldWeak = [
      card(100, now, {
        last_practiced_at: now - 90 * DAY_MS,
        joined_learning_at: now - 120 * DAY_MS,
      }),
      card(101, now, { last_practiced_at: null, joined_learning_at: now - 80 * DAY_MS }),
      card(102, now, {
        last_practiced_at: now - 60 * DAY_MS,
        joined_learning_at: now - 70 * DAY_MS,
      }),
    ];

    const plan = buildLearningPlan({
      due,
      oldWeak,
      newTargets: [],
      nowMs: now,
      sessionMinutes: 15,
      dailyNewRemaining: 0,
    });

    const reasons = plan.map((item) => item.reason);
    expect(reasons.filter((reason) => reason === 'old_weak')).toHaveLength(2);
    expect(reasons[5]).toBe('old_weak');
    expect(reasons[11]).toBe('old_weak');
    expect(plan.filter((item) => item.reason === 'old_weak').map((item) => item.word_id)).toEqual([
      101, 100,
    ]);
  });

  it('uses remaining daily new quota without auto-adding extras', () => {
    const now = 1_700_000_000_000;
    const plan = buildLearningPlan({
      due: [],
      oldWeak: [],
      newTargets: [card(1, now), card(2, now), card(3, now)],
      nowMs: now,
      sessionMinutes: 10,
      dailyNewRemaining: 2,
    });

    expect(plan.map((item) => item.word_id)).toEqual([1, 2]);
    expect(plan.every((item) => item.reason === 'new_target')).toBe(true);
  });

  it('keeps the learning day anchored to the supplied timezone', () => {
    const lateUtc = Date.UTC(2026, 8, 5, 4, 30, 0);
    expect(learningDay(lateUtc, 'America/Winnipeg')).toBe('2026-09-04');
    expect(learningDay(lateUtc, 'UTC')).toBe('2026-09-05');
  });

  it('buries same-session sibling cards for thirty minutes', () => {
    const now = 1_700_000_000_000;
    expect(
      shouldBurySibling({
        current: { word_id: 1, card_kind: 'form_recall' },
        completed: [
          {
            word_id: 1,
            card_kind: 'meaning_recall',
            revealed_at: now - 10 * 60 * 1000,
            completed_at: now - 9 * 60 * 1000,
          },
        ],
        nowMs: now,
      })
    ).toBe(true);

    expect(
      shouldBurySibling({
        current: { word_id: 1, card_kind: 'form_recall' },
        completed: [
          {
            word_id: 1,
            card_kind: 'meaning_recall',
            revealed_at: now - 31 * 60 * 1000,
            completed_at: now - 30 * 60 * 1000,
          },
        ],
        nowMs: now,
      })
    ).toBe(false);
  });

  it('allows only independent recall ratings to advance FSRS', () => {
    expect(
      isFsrsEligible({
        activity: 'meaning_recall',
        outcome: 'good',
        assisted: false,
        revealedBeforeAnswer: false,
      })
    ).toBe(true);
    expect(
      isFsrsEligible({
        activity: 'story_mcq',
        outcome: 'correct',
        assisted: false,
        revealedBeforeAnswer: false,
      })
    ).toBe(false);
    expect(
      isFsrsEligible({
        activity: 'form_recall',
        outcome: 'easy',
        assisted: true,
        revealedBeforeAnswer: false,
      })
    ).toBe(false);
  });
});
