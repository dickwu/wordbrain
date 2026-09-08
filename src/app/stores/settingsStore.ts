import { create } from 'zustand';
import { getSetting, setSetting, isTauri } from '@/app/lib/ipc';
import {
  DEFAULT_AI_MODEL,
  DEFAULT_AI_PROVIDER,
  isAiProvider,
  normalizeAiModel,
  normalizeAiModels,
} from '@/app/lib/ai-models';
import type { AiProvider } from '@/app/lib/dict';

const AUTO_UPDATE_KEY = 'phase9.auto_update_enabled';
const AI_PROVIDER_KEY = 'ai.default_provider';
const AI_MODELS_KEY = 'ai.default_models';
export const LEARNING_DAILY_BUDGET_MINUTES_KEY = 'learning.policy.session_minutes';
export const LEARNING_FORM_RECALL_ENABLED_KEY = 'learning.policy.form_recall_enabled';
export const LEARNING_TIMEZONE_KEY = 'learning.policy.timezone';

export type DailyLearningBudgetMinutes = 5 | 10 | 15;

interface SettingsState {
  /** True while the store is still reading persisted values from IPC. */
  loading: boolean;
  /** When true, UpdateChecker schedules the startup + 30-min silent checks.
   * Manual checks (clicking the status-bar version button) always work
   * regardless of this flag. */
  autoUpdateEnabled: boolean;
  setAutoUpdate: (v: boolean) => Promise<void>;
  aiProvider: AiProvider;
  aiModels: Record<AiProvider, string>;
  dailyLearningBudgetMinutes: DailyLearningBudgetMinutes;
  setDailyLearningBudgetMinutes: (minutes: DailyLearningBudgetMinutes) => Promise<void>;
  formRecallEnabled: boolean;
  setFormRecallEnabled: (enabled: boolean) => Promise<void>;
  learningTimezone: string;
  setLearningTimezone: (timezone: string) => Promise<void>;
  setAiProvider: (provider: AiProvider) => Promise<void>;
  setAiModel: (provider: AiProvider, model: string) => Promise<void>;
  /** Read the persisted values from SQLite via IPC. Safe to call multiple times. */
  hydrate: () => Promise<void>;
}

export const useSettingsStore = create<SettingsState>((set, get) => ({
  loading: true,
  autoUpdateEnabled: true,
  aiProvider: DEFAULT_AI_PROVIDER,
  aiModels: DEFAULT_AI_MODEL,
  dailyLearningBudgetMinutes: 10,
  formRecallEnabled: false,
  learningTimezone: defaultLearningTimezone(),
  setAutoUpdate: async (v) => {
    set({ autoUpdateEnabled: v });
    if (isTauri()) {
      try {
        await setSetting(AUTO_UPDATE_KEY, v);
      } catch (err) {
        console.error('[wordbrain] persist auto-update setting failed', err);
      }
    }
  },
  setDailyLearningBudgetMinutes: async (minutes) => {
    const prev = get().dailyLearningBudgetMinutes;
    set({ dailyLearningBudgetMinutes: minutes });
    if (isTauri()) {
      try {
        await setSetting(LEARNING_DAILY_BUDGET_MINUTES_KEY, minutes);
      } catch (err) {
        set({ dailyLearningBudgetMinutes: prev });
        console.error('[wordbrain] persist daily learning budget failed', err);
        throw err;
      }
    }
  },
  setFormRecallEnabled: async (enabled) => {
    const prev = get().formRecallEnabled;
    set({ formRecallEnabled: enabled });
    if (isTauri()) {
      try {
        await setSetting(LEARNING_FORM_RECALL_ENABLED_KEY, enabled);
      } catch (err) {
        set({ formRecallEnabled: prev });
        console.error('[wordbrain] persist form recall policy failed', err);
        throw err;
      }
    }
  },
  setLearningTimezone: async (timezone) => {
    if (!isValidLearningTimezone(timezone)) {
      throw new Error(`Invalid learning timezone: ${timezone}`);
    }
    const prev = get().learningTimezone;
    set({ learningTimezone: timezone });
    if (isTauri()) {
      try {
        await setSetting(LEARNING_TIMEZONE_KEY, timezone);
      } catch (err) {
        set({ learningTimezone: prev });
        console.error('[wordbrain] persist learning timezone failed', err);
        throw err;
      }
    }
  },
  setAiProvider: async (provider) => {
    set({ aiProvider: provider });
    if (isTauri()) {
      try {
        await setSetting(AI_PROVIDER_KEY, provider);
      } catch (err) {
        console.error('[wordbrain] persist AI provider setting failed', err);
      }
    }
  },
  setAiModel: async (provider, model) => {
    const next = {
      ...get().aiModels,
      [provider]: normalizeAiModel(provider, model),
    };
    set({ aiModels: next });
    if (isTauri()) {
      try {
        await setSetting(AI_MODELS_KEY, next);
      } catch (err) {
        console.error('[wordbrain] persist AI model setting failed', err);
      }
    }
  },
  hydrate: async () => {
    if (!isTauri()) {
      set({ loading: false });
      return;
    }
    try {
      const [autoRaw, providerRaw, modelsRaw, budgetRaw, formRecallRaw, timezoneRaw] =
        await Promise.all([
          getSetting(AUTO_UPDATE_KEY),
          getSetting(AI_PROVIDER_KEY),
          getSetting(AI_MODELS_KEY),
          getSetting(LEARNING_DAILY_BUDGET_MINUTES_KEY),
          getSetting(LEARNING_FORM_RECALL_ENABLED_KEY),
          getSetting(LEARNING_TIMEZONE_KEY),
        ]);
      const next: Partial<SettingsState> = { loading: false };
      if (autoRaw !== null && autoRaw !== undefined) {
        const parsed = JSON.parse(autoRaw);
        if (typeof parsed === 'boolean') next.autoUpdateEnabled = parsed;
      }
      if (providerRaw !== null && providerRaw !== undefined) {
        const parsed = JSON.parse(providerRaw);
        if (isAiProvider(parsed)) next.aiProvider = parsed;
      }
      if (modelsRaw !== null && modelsRaw !== undefined) {
        next.aiModels = normalizeAiModels(JSON.parse(modelsRaw));
      }
      if (budgetRaw !== null && budgetRaw !== undefined) {
        const parsed = JSON.parse(budgetRaw);
        if (isDailyLearningBudgetMinutes(parsed)) next.dailyLearningBudgetMinutes = parsed;
      }
      if (formRecallRaw !== null && formRecallRaw !== undefined) {
        const parsed = JSON.parse(formRecallRaw);
        if (typeof parsed === 'boolean') next.formRecallEnabled = parsed;
      }
      if (timezoneRaw !== null && timezoneRaw !== undefined) {
        const parsed = JSON.parse(timezoneRaw);
        if (typeof parsed === 'string' && isValidLearningTimezone(parsed)) {
          next.learningTimezone = parsed;
        }
      } else {
        await setSetting(LEARNING_TIMEZONE_KEY, get().learningTimezone);
      }
      set(next);
    } catch (err) {
      console.warn('[wordbrain] settings hydrate skipped', err);
      set({ loading: false });
    }
  },
}));

function isDailyLearningBudgetMinutes(value: unknown): value is DailyLearningBudgetMinutes {
  return value === 5 || value === 10 || value === 15;
}

function defaultLearningTimezone(): string {
  const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  return isValidLearningTimezone(timezone) ? timezone : 'UTC';
}

function isValidLearningTimezone(timezone: string): boolean {
  if (!timezone.trim()) return false;
  try {
    new Intl.DateTimeFormat('en-CA', { timeZone: timezone }).format(new Date(0));
    return true;
  } catch {
    return false;
  }
}
