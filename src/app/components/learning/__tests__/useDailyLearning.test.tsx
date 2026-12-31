import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { useWordStore } from '@/app/stores/wordStore';
import { ReviewSession } from '@/app/components/srs/ReviewSession';
import {
  act,
  renderHook,
  render as renderComponent,
  screen,
  waitFor,
  fireEvent,
} from '@testing-library/react';
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { useDailyLearning } from '../useDailyLearning';
import type { LearningCaptureInput } from '@/app/components/dictionary/WordLookupModal';
import { learningDay } from '@/app/lib/learning';
import { CARD_STATE } from '@/app/lib/srs';
import { FSRSVersion } from 'ts-fsrs';
import type { LearningPlanItem, LearningSessionPlan } from '@/app/lib/learning-ipc';
import { recoveryStorageKey, setRecoveryDatabaseIdentity } from '@/app/lib/recovery-storage';

vi.mock('@/app/lib/learning-ipc', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/app/lib/learning-ipc')>();
  return {
    ...actual,
    addLearningCard: vi.fn(),
    startLearningSession: vi.fn(),
    resumeLearningSession: vi.fn(),
    pauseLearningSession: vi.fn(),
    submitLearningReview: vi.fn(),
    recordPracticeAttempt: vi.fn(),
    recordSessionItemEvent: vi.fn(),
    captureLearningTarget: vi.fn(),
  };
});

vi.mock('@/app/lib/ipc', () => ({
  getSetting: vi.fn(async () => null),
  setSetting: vi.fn(async () => {}),
  isTauri: () => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window,
}));

import {
  addLearningCard,
  pauseLearningSession,
  captureLearningTarget,
  recordPracticeAttempt,
  resumeLearningSession,
  recordSessionItemEvent,
  startLearningSession,
  submitLearningReview,
} from '@/app/lib/learning-ipc';
import { getSetting } from '@/app/lib/ipc';

const now = 1_800_000_000_000;
const runningScheduler = `ts-fsrs@${FSRSVersion.replace(/^v/, '')}`;

const client = new QueryClient();
function render(children: React.ReactNode) {
  return renderComponent(<QueryClientProvider client={client}>{children}</QueryClientProvider>);
}

function Harness() {
  const daily = useDailyLearning();
  const capture: LearningCaptureInput = {
    lemma: 'ephemeral',
    surface: 'ephemeral',
    focus_sense: 'short-lived',
    accepted_answers: ['brief'],
    dictionary_slug: null,
    dictionary_name: 'Local',
    entry_headword: 'ephemeral',
    prompt_snapshot: { query: 'ephemeral', html: '<p>brief</p>', text: 'brief' },
  };
  return (
    <div>
      <div data-testid="loading">{daily.loading ? 'loading' : 'ready'}</div>
      <div data-testid="status">{daily.dailySession?.status ?? 'none'}</div>
      <div data-testid="due-remaining">{daily.dailyPlan?.due_remaining ?? -1}</div>
      <div data-testid="revealed">
        {daily.dailySession?.items[0]?.revealed_before_answer ? 'revealed' : 'hidden'}
      </div>
      <button type="button" onClick={() => void daily.start(10)}>
        start
      </button>
      <button type="button" onClick={() => void daily.pause()}>
        pause
      </button>
      <button type="button" onClick={() => void daily.resume()}>
        resume
      </button>
      <button type="button" onClick={() => void daily.captureTarget(capture)}>
        capture
      </button>
      <button
        type="button"
        onClick={() =>
          void daily.submitAttempt({
            session_id: 'sess-1',
            item_id: 'item-1',
            attempt_id: 'attempt-1',
            operation_id: 'attempt:sess-1:item-1:attempt-1:again:again:4',
            word_id: 1,
            expected_revision: 4,
            outcome: 'again',
            rating: 'again',
            answer_text: 'forgot',
            assisted: false,
            revealed_before_answer: false,
          })
        }
      >
        submit review
      </button>
      <button type="button" onClick={() => void daily.revealItem('sess-1', 'item-1', 'attempt-1')}>
        reveal
      </button>
      <button
        type="button"
        onClick={() => {
          const item = daily.dailySession?.items[0];
          if (item) void daily.enableFormRecallForItem(item);
        }}
      >
        add form recall
      </button>
      <button
        type="button"
        onClick={() =>
          void daily.skipAttempt({
            session_id: 'sess-1',
            item_id: 'item-1',
            attempt_id: 'attempt-1',
            operation_id: 'attempt:sess-1:item-1:attempt-1:skipped:none:4',
            word_id: 1,
            expected_revision: 4,
            outcome: 'skipped',
            rating: null,
            answer_text: '',
            assisted: false,
            revealed_before_answer: false,
          })
        }
      >
        skip
      </button>
      <button
        type="button"
        onClick={() =>
          void daily.skipAttempt({
            session_id: 'sess-1',
            item_id: 'item-1',
            attempt_id: 'attempt-1',
            operation_id: 'attempt:sess-1:item-1:attempt-1:unanswered:none:4',
            word_id: 1,
            expected_revision: 4,
            outcome: 'unanswered',
            rating: null,
            answer_text: '',
            assisted: false,
            revealed_before_answer: false,
          })
        }
      >
        no answer
      </button>
    </div>
  );
}

type TestSession = LearningSessionPlan & {
  budget_minutes: 10;
  completed_budget_count: number;
  overdue_count: number;
  unfinished_count: number;
  again_ready_count: number;
  weak_old_count: number;
  new_available_count: number;
  form_recall_enabled: boolean;
};

function session(overrides: Partial<TestSession> = {}): TestSession {
  return { ...baseSession(), ...overrides };
}

function baseSession(): TestSession {
  return {
    session_id: 'sess-1',
    policy_version: 'wordbrain-memory-v1',
    timezone: 'UTC',
    learning_day: learningDay(now, 'UTC'),
    status: 'active' as const,
    created_at: now,
    updated_at: now,
    budget_minutes: 10 as const,
    session_minutes: 10,
    daily_new_limit: 5,
    budget_task_count: 5,
    completed_budget_count: 1,
    due_total: 99,
    due_remaining: 42,
    overdue_count: 7,
    unfinished_count: 3,
    again_ready_count: 2,
    weak_old_count: 1,
    new_available_count: 0,
    form_recall_enabled: false,
    items: [
      {
        item_id: 'item-1',
        word_id: 1,
        lemma: 'ephemeral',
        card_kind: 'meaning_recall' as const,
        activity: 'meaning_recall' as const,
        reason: 'due_review' as const,
        expected_revision: 4,
        due: now - 1,
        estimated_ms: 30_000,
        status: 'pending' as const,
        prompt: {
          prompt_version: 1,
          card_revision: 4,
          focus_sense: 'short-lived',
          gloss: 'brief',
          part_of_speech: null,
          accepted_forms: ['brief'],
          context: null,
          provenance: 'test',
        },
        card: {
          word_id: 1,
          lemma: 'ephemeral',
          card_kind: 'meaning_recall' as const,
          state: CARD_STATE.review,
          stability: 1,
          difficulty: 5,
          elapsed_days: 0,
          scheduled_days: 1,
          learning_steps: 0,
          reps: 1,
          lapses: 0,
          last_review: now - 86_400_000,
          due: now - 1,
          revision: 4,
          scheduler_version: 'ts-fsrs@5.4.2',
          params_json: '{}',
        },
      } satisfies LearningPlanItem,
    ],
  };
}

describe('useDailyLearning', () => {
  beforeEach(() => {
    setRecoveryDatabaseIdentity('test-db');
    (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
    vi.spyOn(Date, 'now').mockReturnValue(now);
    vi.mocked(resumeLearningSession).mockResolvedValue(session());
    vi.mocked(startLearningSession).mockResolvedValue(session());
    vi.mocked(getSetting).mockResolvedValue(null);
    vi.mocked(addLearningCard).mockResolvedValue({
      word_id: 1,
      card_kind: 'form_recall',
      revision: 0,
      schedule_epoch: 0,
      already_scheduled: false,
      operation_status: 'completed',
    });
    vi.mocked(captureLearningTarget).mockResolvedValue({
      word_state: 'learning',
      word_id: 1,
      card_kind: 'meaning_recall',
      revision: 0,
      schedule_epoch: 0,
      already_scheduled: false,
      operation_status: 'completed',
    });
    vi.mocked(submitLearningReview).mockResolvedValue({
      status: 'applied',
      session: null,
      item: null,
      current_card: null,
      new_revision: 5,
      operation_status: 'completed',
    });
    vi.mocked(recordPracticeAttempt).mockResolvedValue({
      status: 'recorded',
      attempt_id: 'attempt-1',
      operation_status: 'completed',
    });
    vi.mocked(recordSessionItemEvent).mockResolvedValue({
      status: 'recorded',
      session: null,
      operation_status: 'completed',
    });
  });

  afterEach(() => {
    setRecoveryDatabaseIdentity('preview');
    delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
    window.localStorage.clear();
    vi.restoreAllMocks();
  });

  it('uses the Rust cloze prompt and nested answers for a weak word', async () => {
    vi.mocked(resumeLearningSession).mockResolvedValue(
      session({
        items: [
          {
            ...session().items[0]!,
            activity: 'context_cloze',
            card_kind: null,
            reason: 'old_weak',
            expected_revision: null,
            card: null,
            prompt: {
              kind: 'context_cloze',
              mode: 'sentence_cloze',
              source: 'context',
              cloze_text: 'The moment is _____.',
              target_hidden: true,
              answer_snapshot: {
                accepted_forms: ['ephemeral'],
                gloss: 'brief',
                prompt_version: 1,
                focus_sense: 'short-lived',
              },
            },
          },
        ],
      })
    );
    function Review() {
      const daily = useDailyLearning();
      return <ReviewSession dailySession={daily.dailySession} />;
    }
    render(<Review />);
    expect(await screen.findByText('The moment is _____.')).toBeDefined();
    expect(screen.queryByText('ephemeral')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Show answer' }));
    expect(screen.getByText('accepts ephemeral')).toBeDefined();
    expect(screen.getByText('Focus: short-lived')).toBeDefined();
  });

  it.each(['known', 'learning'] as const)(
    'synchronizes the captured classification %s and invalidates words',
    async (state) => {
      client.setQueryData(['words', {}], []);
      useWordStore.getState().hydrateFrom([]);
      vi.mocked(captureLearningTarget).mockResolvedValueOnce({
        word_state: state,
        word_id: 1,
        card_kind: 'meaning_recall',
        revision: 0,
        schedule_epoch: 0,
        already_scheduled: false,
        operation_status: 'completed',
      });
      render(<Harness />);
      await act(async () => screen.getByRole('button', { name: 'capture' }).click());
      expect(useWordStore.getState()[state].has('ephemeral')).toBe(true);
      expect(client.getQueryState(['words', {}])?.isInvalidated).toBe(true);
    }
  );

  it('does not reactivate a paused session when a late reveal resolves', async () => {
    let finish!: () => void;
    vi.mocked(recordSessionItemEvent).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = () =>
            resolve({ session: session(), status: 'recorded', operation_status: 'completed' });
        })
    );
    vi.mocked(pauseLearningSession).mockResolvedValueOnce(session({ status: 'paused' }));
    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));
    await act(async () => screen.getByRole('button', { name: 'reveal' }).click());
    await act(async () => screen.getByRole('button', { name: 'pause' }).click());
    await act(async () => finish());
    expect(screen.getByTestId('status').textContent).toBe('paused');
  });

  it('refreshes a buried item at its deadline without entering initial loading', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(now);
    try {
      const item = session().items[0]!;
      vi.mocked(resumeLearningSession)
        .mockResolvedValueOnce(
          session({
            items: [{ ...item, status: 'buried', buried_until: now + 2500 }],
          })
        )
        .mockImplementationOnce(() => new Promise(() => {}));
      await act(async () => {
        render(<Harness />);
      });
      expect(screen.getByTestId('status').textContent).toBe('active');
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });
      expect(resumeLearningSession).toHaveBeenCalledTimes(2);
      expect(screen.getByTestId('loading').textContent).toBe('ready');
    } finally {
      vi.mocked(resumeLearningSession).mockReset();
      vi.useRealTimers();
    }
  });

  it('discards yesterday’s paused plan on resume', async () => {
    vi.mocked(resumeLearningSession)
      .mockResolvedValueOnce(session({ status: 'paused', learning_day: '2001-01-01' }))
      .mockResolvedValue(null);
    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('paused'));
    await act(async () => screen.getByRole('button', { name: 'resume' }).click());
    expect(recordSessionItemEvent).not.toHaveBeenCalled();
    expect(screen.getByTestId('status').textContent).toBe('none');
  });

  it('resumes, starts, captures, submits FSRS reviews, and records skips through learning IPC', async () => {
    render(<Harness />);

    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));
    expect(screen.getByTestId('due-remaining').textContent).toBe('42');

    await act(async () => screen.getByRole('button', { name: 'start' }).click());
    expect(startLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({
        now_ms: now,
        session_minutes: 10,
        daily_new_limit: 5,
        form_recall_enabled: false,
      })
    );

    await act(async () => screen.getByRole('button', { name: 'capture' }).click());
    expect(captureLearningTarget).toHaveBeenCalledWith(
      expect.objectContaining({
        lemma: 'ephemeral',
        focus_sense: 'short-lived',
        accepted_forms: ['brief'],
        scheduler_version: runningScheduler,
        now_ms: now,
      })
    );

    await act(async () => screen.getByRole('button', { name: 'submit review' }).click());
    expect(submitLearningReview).toHaveBeenCalledWith(
      expect.objectContaining({
        session_id: 'sess-1',
        item_id: 'item-1',
        word_id: 1,
        card_kind: 'meaning_recall',
        rating: 'again',
        expected_revision: 4,
        reviewed_at: now,
        scheduler_version: runningScheduler,
        timezone: 'UTC',
        learning_day: learningDay(now, 'UTC'),
        update: expect.objectContaining({ due: expect.any(Number) }),
      })
    );

    await act(async () => screen.getByRole('button', { name: 'skip' }).click());
    expect(recordPracticeAttempt).toHaveBeenCalledWith(
      expect.objectContaining({
        session_id: 'sess-1',
        item_id: 'item-1',
        outcome: 'skipped',
        card_kind: 'meaning_recall',
      })
    );

    vi.mocked(recordPracticeAttempt).mockClear();
    await act(async () => screen.getByRole('button', { name: 'no answer' }).click());
    expect(recordPracticeAttempt).toHaveBeenCalledWith(
      expect.objectContaining({
        session_id: 'sess-1',
        item_id: 'item-1',
        outcome: 'unanswered',
      })
    );

    expect(resumeLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({ session_id: 'sess-1' })
    );
  });

  it('uses the persisted learning timezone before first session start', async () => {
    vi.mocked(resumeLearningSession).mockResolvedValueOnce(null).mockResolvedValue(session());
    vi.mocked(getSetting).mockResolvedValue(JSON.stringify('Pacific/Honolulu'));

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('none'));

    await act(async () => screen.getByRole('button', { name: 'start' }).click());

    expect(resumeLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({ learning_day: learningDay(now, 'Pacific/Honolulu') })
    );
    expect(startLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({
        timezone: 'Pacific/Honolulu',
        learning_day: learningDay(now, 'Pacific/Honolulu'),
      })
    );
  });

  it('keeps the existing session timezone for later starts', async () => {
    vi.mocked(resumeLearningSession).mockResolvedValue(session({ timezone: 'America/New_York' }));
    vi.mocked(getSetting).mockResolvedValue(JSON.stringify('Pacific/Honolulu'));

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'start' }).click());

    expect(startLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({
        timezone: 'America/New_York',
        learning_day: learningDay(now, 'America/New_York'),
      })
    );
  });

  it('resumes a paused session through the durable session event and preserves the item plan', async () => {
    const paused = session({ status: 'paused' });
    const resumed = session({ status: 'active' });
    vi.mocked(resumeLearningSession).mockResolvedValue(paused);
    vi.mocked(recordSessionItemEvent).mockResolvedValueOnce({
      status: 'recorded',
      session: resumed,
      operation_status: 'completed',
    });

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('paused'));

    await act(async () => screen.getByRole('button', { name: 'resume' }).click());

    expect(recordSessionItemEvent).toHaveBeenCalledWith({
      operation_id: `resume:sess-1:${now}`,
      input_fingerprint: JSON.stringify({ session_id: 'sess-1', now_ms: now }),
      session_id: 'sess-1',
      item_id: '__session__',
      event: 'resume',
      occurred_at: now,
    });
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));
    expect(screen.getByTestId('due-remaining').textContent).toBe('42');
    expect(resumeLearningSession).toHaveBeenCalledTimes(1);
  });

  it('does not create a form recall card when the current item has no cached cue', async () => {
    vi.mocked(resumeLearningSession).mockResolvedValue(
      session({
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
      })
    );

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'add form recall' }).click());

    expect(addLearningCard).not.toHaveBeenCalled();
  });

  it('creates an explicit form recall card for the current word only', async () => {
    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'add form recall' }).click());

    expect(addLearningCard).toHaveBeenCalledWith(
      expect.objectContaining({
        operation_id: 'add-form-recall:1:4',
        scheduler_version: runningScheduler,
        lemma: 'ephemeral',
        card_kind: 'form_recall',
        prompt: expect.objectContaining({
          gloss: 'brief',
          accepted_forms: ['ephemeral'],
        }),
      })
    );
    expect(resumeLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({ session_id: 'sess-1', timezone: 'UTC' })
    );
  });

  it('reuses the frozen review payload on retry after a response-loss failure across remount', async () => {
    vi.mocked(submitLearningReview)
      .mockRejectedValueOnce(new Error('lost response'))
      .mockResolvedValueOnce({
        status: 'replayed',
        session: session(),
        item: null,
        current_card: null,
        new_revision: 5,
        operation_status: 'completed',
      });

    const firstRender = render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'submit review' }).click());
    expect(
      window.localStorage.getItem(
        recoveryStorageKey('learning:pending:attempt:sess-1:item-1:attempt-1:again:again:4')
      )
    ).not.toBeNull();
    const firstPayload = vi.mocked(submitLearningReview).mock.calls[0][0];
    firstRender.unmount();
    (Date.now as unknown as { mockReturnValue(value: number): void }).mockReturnValue(
      now + 123_000
    );

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));
    await act(async () => screen.getByRole('button', { name: 'submit review' }).click());

    expect(submitLearningReview).toHaveBeenCalledTimes(2);
    expect(firstPayload.reviewed_at).toBe(now);
    expect(vi.mocked(submitLearningReview).mock.calls[1][0]).toEqual(firstPayload);
  });

  it('reloads the server session after stale_revision instead of locally applying it', async () => {
    vi.mocked(resumeLearningSession)
      .mockResolvedValueOnce(session())
      .mockResolvedValueOnce(session({ due_remaining: 7, completed_budget_count: 3 }));
    vi.mocked(submitLearningReview).mockResolvedValueOnce({
      status: 'stale_revision',
      session: null,
      item: null,
      current_card: null,
      new_revision: 6,
      operation_status: 'completed',
    });

    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'submit review' }).click());

    expect(resumeLearningSession).toHaveBeenCalledWith(
      expect.objectContaining({ session_id: 'sess-1' })
    );
    await waitFor(() => expect(screen.getByTestId('due-remaining').textContent).toBe('7'));
  });

  it('records context cloze as practice evidence even when the item carries a card snapshot', async () => {
    vi.mocked(resumeLearningSession).mockResolvedValue(
      session({
        items: [
          {
            ...session().items[0]!,
            item_id: 'ctx-1',
            attempt_id: 'ctx-attempt-1',
            card_kind: 'meaning_recall' as const,
            activity: 'context_cloze' as const,
            reason: 'old_weak' as const,
          },
        ],
      })
    );

    function ContextHarness() {
      const daily = useDailyLearning();
      return (
        <>
          <div data-testid="ctx-status">{daily.dailySession?.status ?? 'none'}</div>
          <button
            type="button"
            onClick={() =>
              void daily.submitAttempt({
                session_id: 'sess-1',
                item_id: 'ctx-1',
                attempt_id: 'ctx-attempt-1',
                operation_id: 'attempt:sess-1:ctx-1:ctx-attempt-1:correct:none:null',
                word_id: 1,
                expected_revision: null,
                outcome: 'correct',
                rating: null,
                answer_text: 'resilient',
                duration_ms: 12_000,
                assisted: false,
                revealed_before_answer: false,
              })
            }
          >
            submit context
          </button>
        </>
      );
    }

    render(<ContextHarness />);
    await waitFor(() => expect(screen.getByTestId('ctx-status').textContent).toBe('active'));
    await act(async () => screen.getByRole('button', { name: 'submit context' }).click());

    expect(submitLearningReview).not.toHaveBeenCalled();
    expect(recordPracticeAttempt).toHaveBeenCalledWith(
      expect.objectContaining({
        item_id: 'ctx-1',
        activity: 'context_cloze',
        outcome: 'correct',
        duration_ms: 12_000,
      })
    );
  });

  it('restores local reveal flags while waiting for backend item-state persistence', async () => {
    render(<Harness />);
    await waitFor(() => expect(screen.getByTestId('status').textContent).toBe('active'));

    await act(async () => screen.getByRole('button', { name: 'reveal' }).click());

    expect(screen.getByTestId('revealed').textContent).toBe('revealed');
    await waitFor(() =>
      expect(recordSessionItemEvent).toHaveBeenCalledWith(
        expect.objectContaining({
          session_id: 'sess-1',
          item_id: 'item-1',
          event: 'reveal',
          operation_id: 'event:sess-1:item-1:attempt-1:reveal',
        })
      )
    );
  });
});

it('rejects capture outside the desktop host instead of acknowledging a no-op', async () => {
  const { result } = renderHook(useDailyLearning, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
  await expect(
    result.current.captureTarget({
      lemma: 'run',
      surface: 'ran',
      focus_sense: 'move',
      accepted_answers: [],
      dictionary_slug: null,
      dictionary_name: null,
      entry_headword: null,
      prompt_snapshot: { query: 'run', html: null, text: null },
    })
  ).rejects.toThrow(/desktop/i);
});
