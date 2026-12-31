import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';

const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

import { funnelSegments } from '../LearningView';
import type { DailyPlanSummary } from '../LearningView';

const STATS_FIXTURE = {
  unknown_count: 40,
  learning_count: 10,
  known_count: 50,
  known_by_source: [{ source: 'seed_freq', count: 45 }],
  due_now: 3,
  new_available_count: 2,
  scheduled_total: 12,
  reviews_by_day: Array.from({ length: 14 }, (_, i) => ({
    day_start_ms: i * 86_400_000,
    reviews: i === 13 ? 5 : 0,
  })),
  reviews_today: 5,
  new_words_last_7d: 7,
  lookups_total: 21,
  documents_total: 4,
  stories_total: 2,
  writing_total: 1,
};

beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd: string) => {
    if (cmd === 'learning_stats') return STATS_FIXTURE;
    if (cmd === 'recommend_next') {
      return [
        {
          id: 9,
          title: 'The Reef Essay',
          total_tokens: 900,
          unique_tokens: 300,
          unknown_count: 11,
          unknown_ratio: 0.036,
          score: 0.001,
          created_at: 0,
        },
      ];
    }
    if (cmd === 'get_setting') return null;
    if (cmd === 'set_setting') return null;
    if (cmd === 'recent_practice_words') {
      return [
        { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        { id: 2, lemma: 'bravo', usageCount: 2, level: 2, firstSeenAt: 0, state: 'learning' },
      ];
    }
    throw new Error(`unexpected cmd ${cmd}`);
  });
});

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  vi.resetModules();
});

async function renderHub(overrides?: {
  onNavigate?: (v: string) => void;
  onOpenMaterial?: (id: number) => void;
  onDrillLemma?: (l: string) => void;
  dailyPlan?: DailyPlanSummary;
  onStartDailySession?: (budget: number) => void;
  onContinueDailySession?: () => void;
  onPauseDailySession?: () => void;
  onToggleFormRecall?: (enabled: boolean) => void;
}) {
  const { LearningView } = await import('../LearningView');
  const onNavigate = overrides?.onNavigate ?? vi.fn();
  const onOpenMaterial = overrides?.onOpenMaterial ?? vi.fn();
  const onDrillLemma = overrides?.onDrillLemma ?? vi.fn();
  const utils = render(
    <ConfigProvider>
      <AntApp>
        <LearningView
          onNavigate={onNavigate as never}
          onOpenMaterial={onOpenMaterial}
          onDrillLemma={onDrillLemma}
          dailyPlan={overrides?.dailyPlan}
          onStartDailySession={overrides?.onStartDailySession as never}
          onContinueDailySession={overrides?.onContinueDailySession}
          onPauseDailySession={overrides?.onPauseDailySession}
          onToggleFormRecall={overrides?.onToggleFormRecall}
        />
      </AntApp>
    </ConfigProvider>
  );
  await waitFor(() => expect(screen.getByText('Due now')).toBeDefined());
  return { ...utils, onNavigate, onOpenMaterial, onDrillLemma };
}

describe('funnelSegments', () => {
  it('splits counts into percentages that sum to 100', () => {
    const segs = funnelSegments({ unknown_count: 40, learning_count: 10, known_count: 50 });
    expect(segs.map((s) => s.key)).toEqual(['unknown', 'learning', 'known']);
    expect(segs.map((s) => s.pct)).toEqual([40, 10, 50]);
    expect(segs.reduce((a, s) => a + s.pct, 0)).toBeCloseTo(100);
  });

  it('handles an empty vocabulary without dividing by zero', () => {
    const segs = funnelSegments({ unknown_count: 0, learning_count: 0, known_count: 0 });
    expect(segs.every((s) => s.pct === 0)).toBe(true);
  });
});

describe('LearningView hub', () => {
  it('renders today stats, funnel counts and trail totals from learning_stats', async () => {
    await renderHub();
    expect(screen.getByText('3')).toBeDefined(); // due now
    expect(screen.getByText('2 new among due cards · 12 scheduled')).toBeDefined();
    expect(screen.getByText(/unknown · 40/)).toBeDefined();
    expect(screen.getByText(/learning · 10/)).toBeDefined();
    expect(screen.getByText(/known · 50/)).toBeDefined();
    expect(screen.getByText('100 words tracked')).toBeDefined();
    expect(screen.getByText('21 dictionary lookups')).toBeDefined();
  });

  it('starts a review from the due card', async () => {
    const { onNavigate } = await renderHub();
    fireEvent.click(screen.getByText('Start review'));
    expect(onNavigate).toHaveBeenCalledWith('review');
  });

  it('opens the recommended next read in the reader', async () => {
    const { onOpenMaterial } = await renderHub();
    fireEvent.click(screen.getByText('The Reef Essay'));
    expect(onOpenMaterial).toHaveBeenCalledWith(9);
  });

  it('drills a practice word into its profile', async () => {
    const { onDrillLemma } = await renderHub();
    fireEvent.click(screen.getByText('alpha'));
    expect(onDrillLemma).toHaveBeenCalledWith('alpha');
  });

  it('starts a daily session with the selected budget and separates due left from budget done', async () => {
    const onStartDailySession = vi.fn();
    await renderHub({
      onStartDailySession,
      dailyPlan: {
        session_id: null,
        status: 'new',
        timezone: 'America/Winnipeg',
        budget_minutes: 10,
        estimated_minutes: 10,
        budget_task_count: 8,
        completed_budget_count: 0,
        due_total: 19,
        due_remaining: 19,
        overdue_count: 4,
        unfinished_count: 0,
        again_ready_count: 2,
        weak_old_count: 1,
        new_available_count: 3,
        form_recall_enabled: false,
      },
    });

    fireEvent.click(screen.getByText('15 min'));
    fireEvent.click(screen.getByRole('button', { name: 'Start today' }));

    expect(screen.getByText('0 budget done')).toBeDefined();
    expect(screen.getByText('19 reviews left in this session')).toBeDefined();
    expect(screen.getByText('3 new in this session')).toBeDefined();
    expect(screen.getByText('2 Again ready')).toBeDefined();
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('set_setting', {
        key: 'learning.policy.session_minutes',
        value: JSON.stringify(15),
      })
    );
    expect(onStartDailySession).toHaveBeenCalledWith(15);
  });

  it('offers resume without a second pause for a paused session', async () => {
    const onContinueDailySession = vi.fn();
    const onPauseDailySession = vi.fn();
    await renderHub({
      onContinueDailySession,
      onPauseDailySession,
      dailyPlan: {
        session_id: 'sess-1',
        status: 'paused',
        timezone: 'America/Winnipeg',
        budget_minutes: 5,
        estimated_minutes: 3,
        budget_task_count: 5,
        completed_budget_count: 3,
        due_total: 8,
        due_remaining: 5,
        overdue_count: 1,
        unfinished_count: 2,
        again_ready_count: 1,
        weak_old_count: 0,
        new_available_count: 0,
        form_recall_enabled: true,
        last_item_label: 'ephemeral',
      },
    });

    fireEvent.click(screen.getByRole('button', { name: 'Resume session' }));
    expect(screen.queryByRole('button', { name: 'Pause' })).toBeNull();

    expect(screen.getByText('Continue: ephemeral')).toBeDefined();
    expect(onContinueDailySession).toHaveBeenCalled();
    expect(onPauseDailySession).not.toHaveBeenCalled();
  });

  it('persists the opt-in form recall toggle through shared settings', async () => {
    const onToggleFormRecall = vi.fn();
    await renderHub({
      onToggleFormRecall,
      dailyPlan: {
        session_id: null,
        status: 'new',
        timezone: 'America/Winnipeg',
        budget_minutes: 10,
        estimated_minutes: 10,
        budget_task_count: 8,
        completed_budget_count: 0,
        due_total: 19,
        due_remaining: 19,
        overdue_count: 4,
        unfinished_count: 0,
        again_ready_count: 2,
        weak_old_count: 1,
        new_available_count: 3,
        form_recall_enabled: false,
      },
    });

    fireEvent.click(screen.getAllByRole('switch')[0]);

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('set_setting', {
        key: 'learning.policy.form_recall_enabled',
        value: JSON.stringify(true),
      })
    );
    expect(onToggleFormRecall).toHaveBeenCalledWith(true);
  });
});
