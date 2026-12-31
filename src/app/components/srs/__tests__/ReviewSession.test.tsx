import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';
import type { LearningAttemptSubmit, LearningSessionViewModel } from '../ReviewSession';
import { ReviewSession } from '../ReviewSession';
import { CARD_STATE, type SchedulingUpdate } from '@/app/lib/srs';
import { applySrsRating, listDueSrs } from '@/app/lib/ipc';

vi.mock('@/app/lib/ipc', () => ({
  isTauri: () => false,
  listDueSrs: vi.fn(async () => []),
  applySrsRating: vi.fn(),
  materialsForWord: vi.fn(async () => []),
}));

vi.mock('@/app/lib/dict', () => ({
  lookupRemoteDictionary: vi.fn(async () => ({ entries: [] })),
}));

vi.mock('@/app/stores/srsStore', () => ({
  refreshDueCount: vi.fn(async () => {}),
}));

afterEach(() => {
  vi.useRealTimers();
});

function session(overrides: Partial<LearningSessionViewModel> = {}): LearningSessionViewModel {
  const now = Date.now();
  const preview = (minutes: number): SchedulingUpdate => ({
    state: CARD_STATE.review,
    stability: 1,
    difficulty: 5,
    elapsed_days: 0,
    scheduled_days: 0,
    learning_steps: 0,
    reps: 1,
    lapses: 0,
    last_review: now,
    due: now + minutes * 60_000,
  });
  return {
    session_id: 'sess-1',
    status: 'active',
    created_at: 1,
    updated_at: 1,
    timezone: 'America/Winnipeg',
    budget_minutes: 10,
    completed_budget_count: 2,
    budget_task_count: 5,
    due_remaining: 4,
    budget_completed: false,
    due_completed: false,
    items: [
      {
        item_id: 'item-1',
        attempt_id: 'attempt-1',
        word_id: 7,
        lemma: 'ephemeral',
        card_kind: 'meaning_recall',
        activity: 'meaning_recall',
        reason: 'due_review',
        status: 'pending',
        due: Date.now() - 1000,
        estimated_ms: 30_000,
        expected_revision: 4,
        card: {
          word_id: 7,
          lemma: 'ephemeral',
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
          due: now - 1000,
          revision: 4,
          scheduler_version: 'ts-fsrs',
          params_json: '{}',
        },
        prompt: {
          focus_sense: 'short-lived',
          gloss: 'lasting briefly',
          accepted_forms: ['brief', 'fleeting'],
          context: 'The cached sentence stays available offline.',
          prompt_version: 2,
          card_revision: 4,
          part_of_speech: null,
          provenance: 'test',
        },
        rating_previews: {
          again: preview(10),
          hard: preview(60 * 24),
          good: preview(60 * 24 * 4),
          easy: preview(60 * 24 * 9),
        },
        assisted: false,
        revealed_before_answer: false,
      },
    ],
    ...overrides,
  };
}

function renderDaily(props: {
  dailySession?: LearningSessionViewModel | null;
  onSubmitDailyAttempt?: (attempt: LearningAttemptSubmit) => void;
  dailyError?: string | null;
  onSkipDailyItem?: (attempt: LearningAttemptSubmit) => void;
  onPauseDailySession?: () => void;
  onEnableFormRecall?: (item: LearningSessionViewModel['items'][number]) => void;
  onDrillLemma?: (lemma: string) => void;
}) {
  return render(
    <ConfigProvider>
      <AntApp>
        <ReviewSession
          dailySession={'dailySession' in props ? props.dailySession : session()}
          onSubmitDailyAttempt={props.onSubmitDailyAttempt}
          dailyError={props.dailyError}
          onSkipDailyItem={props.onSkipDailyItem}
          onPauseDailySession={props.onPauseDailySession}
          onEnableFormRecall={props.onEnableFormRecall}
          onDrillLemma={props.onDrillLemma}
        />
      </AntApp>
    </ConfigProvider>
  );
}

describe('ReviewSession daily learning mode', () => {
  it('does not start the legacy SRS IPC path when no shared daily session is loaded', async () => {
    renderDaily({ dailySession: null });

    expect(
      screen.getByText('Start or continue a daily learning session to review due work.')
    ).toBeDefined();
    expect(listDueSrs).not.toHaveBeenCalled();
    expect(applySrsRating).not.toHaveBeenCalled();
  });
  it('hides answer-bearing meaning prompt details until reveal while showing actual interval previews', async () => {
    renderDaily({});

    expect(screen.getByText('ephemeral')).toBeDefined();
    expect(screen.queryByText('lasting briefly')).toBeNull();
    expect(screen.queryByText('short-lived')).toBeNull();
    expect(screen.queryByText('The cached sentence stays available offline.')).toBeNull();
    expect(screen.getByText('10 min')).toBeDefined();
    expect(screen.getByText('4 d')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));

    expect(await screen.findByText('lasting briefly')).toBeDefined();
    expect(screen.getByText('Focus: short-lived')).toBeDefined();
    expect(screen.getByText('The cached sentence stays available offline.')).toBeDefined();
    expect(screen.getByText('accepts brief')).toBeDefined();
    expect(screen.getByText('accepts fleeting')).toBeDefined();
  });

  it('hides the target lemma and full trail before reveal for form recall', async () => {
    renderDaily({
      onDrillLemma: vi.fn(),
      dailySession: session({
        items: [
          {
            ...session().items[0]!,
            card_kind: 'form_recall',
            activity: 'form_recall',
            prompt: {
              ...session().items[0]!.prompt,
              gloss: 'lasting briefly',
              accepted_forms: ['ephemeral'],
            },
          },
        ],
      }),
    });

    expect(screen.getByText('lasting briefly')).toBeDefined();
    expect(screen.queryByText('ephemeral')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Full trail' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));

    expect(await screen.findByText('ephemeral')).toBeDefined();
    expect(screen.getByRole('button', { name: 'Full trail' })).toBeDefined();
  });

  it('resets revealed state when the same item returns as a new attempt', async () => {
    const first = session({
      items: [
        {
          ...session().items[0]!,
          attempt_id: 'attempt-1',
          assisted: true,
          revealed_before_answer: true,
        },
      ],
    });
    const second = session({
      items: [
        {
          ...session().items[0]!,
          attempt_id: 'attempt-2',
          assisted: false,
          revealed_before_answer: false,
        },
      ],
    });
    const rendered = renderDaily({ dailySession: first });

    expect(await screen.findByText('lasting briefly')).toBeDefined();

    rendered.rerender(
      <ConfigProvider>
        <AntApp>
          <ReviewSession dailySession={second} />
        </AntApp>
      </ConfigProvider>
    );

    expect(screen.getByText('ephemeral')).toBeDefined();
    expect(screen.queryByText('lasting briefly')).toBeNull();
  });

  it('keeps elapsed time and input when the reveal is acknowledged', () => {
    vi.useFakeTimers();
    const onSubmitDailyAttempt = vi.fn();
    const plan = session();
    const view = render(
      <ReviewSession dailySession={plan} onSubmitDailyAttempt={onSubmitDailyAttempt} />
    );
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'still here' } });
    act(() => vi.advanceTimersByTime(2500));
    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));
    view.rerender(
      <ReviewSession
        dailySession={{
          ...plan,
          items: [{ ...plan.items[0]!, assisted: true, revealed_before_answer: true }],
        }}
        onSubmitDailyAttempt={onSubmitDailyAttempt}
      />
    );
    expect(screen.getByDisplayValue('still here')).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: /Again/ }));
    expect(onSubmitDailyAttempt).toHaveBeenCalledWith(
      expect.objectContaining({ duration_ms: 2500, answer_text: 'still here' })
    );
  });

  it('does not switch away from an answer when an earlier item becomes due', () => {
    vi.useFakeTimers();
    const item = session().items[0]!;
    const plan = session({
      items: [{ ...item, item_id: 'earlier', lemma: 'earlier', due: Date.now() + 5000 }, item],
    });
    renderDaily({ dailySession: plan });
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'typing' } });
    act(() => vi.advanceTimersByTime(5000));
    expect(screen.getByDisplayValue('typing')).toBeDefined();
    expect(screen.getByText('ephemeral')).toBeDefined();
  });

  it('only allows resuming a paused plan and keeps its draft', () => {
    const onResume = vi.fn();
    const plan = session();
    const view = render(<ReviewSession dailySession={plan} />);
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'typing' } });
    view.rerender(
      <ReviewSession dailySession={{ ...plan, status: 'paused' }} onResumeDailySession={onResume} />
    );
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Show answer' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Resume session' }));
    expect(onResume).toHaveBeenCalledOnce();
    view.rerender(<ReviewSession dailySession={plan} />);
    expect(screen.getByDisplayValue('typing')).toBeDefined();
  });

  it('waits for a buried sibling until the server restores it', () => {
    vi.useFakeTimers();
    const item = session().items[0]!;
    renderDaily({
      dailySession: session({
        items: [{ ...item, status: 'buried', buried_until: Date.now() + 20_000 }],
      }),
    });
    expect(screen.getByText(/Ready in 20s/)).toBeDefined();
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.queryByText('Session finished')).toBeNull();
    expect(screen.queryByRole('textbox')).toBeNull();
  });

  it('waits for a future-due recall item and renders it when ready', async () => {
    vi.useFakeTimers();
    const fixedNow = 1_800_000_000_000;
    vi.setSystemTime(fixedNow);
    try {
      renderDaily({
        dailySession: session({
          items: [
            {
              ...session().items[0]!,
              due: fixedNow + 60_000,
              card: {
                ...session().items[0]!.card!,
                due: fixedNow + 60_000,
              },
            },
          ],
        }),
      });

      expect(screen.getByText('Next review ready soon')).toBeDefined();
      expect(screen.getByText('Ready in 1 min · 4 reviews left in this session')).toBeDefined();
      expect(screen.queryByText('ephemeral')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(60_000);
      });

      expect(screen.getByText('ephemeral')).toBeDefined();
      expect(screen.queryByText('Next review ready soon')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('completes context cloze as non-FSRS evidence while hiding the target before reveal', async () => {
    const onSubmitDailyAttempt = vi.fn();
    renderDaily({
      onSubmitDailyAttempt,
      dailySession: session({
        items: [
          {
            ...session().items[0]!,
            item_id: 'ctx-1',
            attempt_id: 'ctx-attempt-1',
            lemma: 'resilient',
            card_kind: null,
            activity: 'context_cloze',
            reason: 'old_weak',
            expected_revision: null,
            estimated_ms: 60_000,
            prompt: {
              ...session().items[0]!.prompt,
              context: 'A resilient learner recovered after the setback.',
              accepted_forms: ['resilient'],
            },
          },
        ],
      }),
    });

    expect(screen.getByText('Context cloze')).toBeDefined();
    expect(screen.getByText('1 min budget')).toBeDefined();
    expect(screen.getByText('A _____ learner recovered after the setback.')).toBeDefined();
    expect(screen.queryByText('resilient')).toBeNull();
    expect(screen.getByText(/This practice item records evidence only/)).toBeDefined();
    expect(screen.getByRole('button', { name: /Good/ }).hasAttribute('disabled')).toBe(true);

    fireEvent.change(screen.getByPlaceholderText('Type the English word'), {
      target: { value: 'resilient' },
    });
    fireEvent.click(screen.getByLabelText('Independent correct'));
    fireEvent.click(screen.getByRole('button', { name: 'Save result' }));

    await waitFor(() =>
      expect(onSubmitDailyAttempt).toHaveBeenCalledWith(
        expect.objectContaining({
          item_id: 'ctx-1',
          attempt_id: 'ctx-attempt-1',
          outcome: 'correct',
          rating: null,
          answer_text: 'resilient',
          duration_ms: expect.any(Number),
        })
      )
    );
  });

  it('records unanswered context cloze without scheduling a card', async () => {
    const onSkipDailyItem = vi.fn();
    renderDaily({
      onSkipDailyItem,
      dailySession: session({
        items: [
          {
            ...session().items[0]!,
            item_id: 'ctx-1',
            attempt_id: 'ctx-attempt-1',
            lemma: 'resilient',
            card_kind: null,
            activity: 'context_cloze',
            reason: 'old_weak',
            expected_revision: null,
            estimated_ms: 60_000,
            prompt: {
              ...session().items[0]!.prompt,
              context: 'A resilient learner recovered after the setback.',
              accepted_forms: ['resilient'],
            },
          },
        ],
      }),
    });

    fireEvent.click(screen.getByRole('button', { name: 'No answer' }));

    await waitFor(() =>
      expect(onSkipDailyItem).toHaveBeenCalledWith(
        expect.objectContaining({
          item_id: 'ctx-1',
          outcome: 'unanswered',
          rating: null,
          answer_text: '',
          duration_ms: expect.any(Number),
        })
      )
    );
  });

  it('blocks grading when a meaning card is missing its cached answer snapshot', async () => {
    const onSubmitDailyAttempt = vi.fn();
    const onSkipDailyItem = vi.fn();
    renderDaily({
      onSubmitDailyAttempt,
      onSkipDailyItem,
      dailySession: session({
        items: [
          {
            ...session().items[0]!,
            prompt: {
              ...session().items[0]!.prompt,
              focus_sense: null,
              gloss: '',
              accepted_forms: [],
            },
          },
        ],
      }),
    });

    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));

    expect(await screen.findByText('Missing cached answer')).toBeDefined();
    expect(
      screen.getByText(
        'Missing cached answer. Use No answer or Skip until the card snapshot is edited.'
      )
    ).toBeDefined();
    for (const label of ['Again', 'Hard', 'Good', 'Easy']) {
      expect(screen.getByRole('button', { name: new RegExp(label) }).hasAttribute('disabled')).toBe(
        true
      );
    }
    expect(screen.getByLabelText('Independent correct').hasAttribute('disabled')).toBe(true);
    expect(screen.getByLabelText('Incorrect / forgot').hasAttribute('disabled')).toBe(true);
    expect(screen.getByLabelText('Ambiguous').hasAttribute('disabled')).toBe(true);
    expect(screen.getByRole('button', { name: 'Save result' }).hasAttribute('disabled')).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Save result' }));
    expect(onSubmitDailyAttempt).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'No answer' }));
    await waitFor(() =>
      expect(onSkipDailyItem).toHaveBeenCalledWith(
        expect.objectContaining({ outcome: 'unanswered', rating: null })
      )
    );
  });

  it('offers explicit form recall creation only after a meaning card is revealed', async () => {
    const onEnableFormRecall = vi.fn();
    renderDaily({ onEnableFormRecall });

    expect(screen.queryByRole('button', { name: 'Add word form recall' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Add word form recall' }));

    expect(onEnableFormRecall).toHaveBeenCalledWith(
      expect.objectContaining({
        item_id: 'item-1',
        lemma: 'ephemeral',
        activity: 'meaning_recall',
      })
    );
  });

  it('records assisted Again without scheduling or showing intervals', () => {
    const onSubmitDailyAttempt = vi.fn();
    renderDaily({ onSubmitDailyAttempt });
    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));
    fireEvent.click(screen.getByRole('button', { name: /Again/ }));
    expect(onSubmitDailyAttempt).toHaveBeenCalledWith(
      expect.objectContaining({
        outcome: 'again',
        rating: null,
        assisted: true,
        revealed_before_answer: true,
      })
    );
    expect(screen.queryByText('4 d')).toBeNull();
  });

  it('submits assisted reveal as practice evidence without a success rating', async () => {
    const onSubmitDailyAttempt = vi.fn();
    renderDaily({ onSubmitDailyAttempt });

    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));
    fireEvent.click(screen.getByRole('button', { name: /Good/ }));

    await waitFor(() =>
      expect(onSubmitDailyAttempt).toHaveBeenCalledWith(
        expect.objectContaining({
          session_id: 'sess-1',
          item_id: 'item-1',
          attempt_id: 'attempt-1',
          outcome: 'correct',
          rating: null,
          assisted: true,
          revealed_before_answer: true,
        })
      )
    );
  });

  it('records skipped items without grading the card', async () => {
    const onSkipDailyItem = vi.fn();
    renderDaily({ onSkipDailyItem });

    fireEvent.click(screen.getByRole('button', { name: 'Skip' }));

    await waitFor(() =>
      expect(onSkipDailyItem).toHaveBeenCalledWith(
        expect.objectContaining({
          outcome: 'skipped',
          rating: null,
        })
      )
    );
  });

  it('shows daily review errors while the current item remains on screen', () => {
    renderDaily({ dailyError: 'input fingerprint conflict' });

    expect(screen.getByText('Review update failed')).toBeDefined();
    expect(screen.getByText('input fingerprint conflict')).toBeDefined();
    expect(screen.getByText('ephemeral')).toBeDefined();
  });

  it('shows truthful finished copy when skipped due cards remain due', () => {
    renderDaily({
      dailySession: session({
        completed_budget_count: 0,
        budget_task_count: 2,
        due_remaining: 0,
        budget_completed: false,
        due_completed: true,
        items: [
          {
            ...session().items[0]!,
            item_id: 'missing-1',
            attempt_id: 'attempt-missing-1',
            status: 'skipped',
            prompt: {
              ...session().items[0]!.prompt,
              focus_sense: null,
              gloss: '',
              accepted_forms: [],
            },
          },
          {
            ...session().items[0]!,
            item_id: 'missing-2',
            attempt_id: 'attempt-missing-2',
            status: 'skipped',
            prompt: {
              ...session().items[0]!.prompt,
              focus_sense: null,
              gloss: '',
              accepted_forms: [],
            },
          },
        ],
      }),
    });

    expect(screen.getByText('Session finished')).toBeDefined();
    expect(
      screen.getByText('2 of 2 session tasks handled · 0 reviews left in this session')
    ).toBeDefined();
    expect(screen.getByText(/2 skipped reviews may still be due/)).toBeDefined();
    expect(screen.queryByText('0 of 2 budget tasks complete · 0 due left')).toBeNull();
  });
});
