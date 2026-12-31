import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Mock @tauri-apps/api/core so we can drive get_setting / set_setting from tests.
const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

// Force isTauri() → true by planting the runtime marker on window before ipc.ts
// captures it. The flag is a simple presence check so any value works.
beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  invokeMock.mockReset();
});

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  vi.resetModules();
});

describe('settingsStore', () => {
  it('defaults autoUpdateEnabled to true before hydrate resolves', async () => {
    const mod = await import('../settingsStore');
    const state = mod.useSettingsStore.getState();
    expect(state.autoUpdateEnabled).toBe(true);
    expect(state.loading).toBe(true);
  });

  it('hydrate() reads get_setting via IPC and updates the store', async () => {
    invokeMock.mockImplementation(async (cmd: string, args: { key: string }) => {
      if (cmd === 'get_setting' && args.key === 'phase9.auto_update_enabled') {
        return JSON.stringify(false);
      }
      if (cmd === 'get_setting' && args.key === 'learning.policy.session_minutes') {
        return JSON.stringify(15);
      }
      if (cmd === 'get_setting' && args.key === 'learning.policy.form_recall_enabled') {
        return JSON.stringify(true);
      }
      return null;
    });

    const mod = await import('../settingsStore');
    await mod.useSettingsStore.getState().hydrate();

    expect(invokeMock).toHaveBeenCalledWith('get_setting', {
      key: 'phase9.auto_update_enabled',
    });
    expect(mod.useSettingsStore.getState().autoUpdateEnabled).toBe(false);
    expect(mod.useSettingsStore.getState().dailyLearningBudgetMinutes).toBe(15);
    expect(mod.useSettingsStore.getState().formRecallEnabled).toBe(true);
    expect(mod.useSettingsStore.getState().loading).toBe(false);
  });

  it('setAutoUpdate(v) writes the new value through set_setting', async () => {
    invokeMock.mockResolvedValue(null);

    const mod = await import('../settingsStore');
    await mod.useSettingsStore.getState().setAutoUpdate(false);

    expect(mod.useSettingsStore.getState().autoUpdateEnabled).toBe(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'phase9.auto_update_enabled',
      value: JSON.stringify(false),
    });
  });

  it('persists daily learning policy values through shared settings keys', async () => {
    invokeMock.mockResolvedValue(null);

    const mod = await import('../settingsStore');
    await mod.useSettingsStore.getState().setDailyLearningBudgetMinutes(5);
    await mod.useSettingsStore.getState().setFormRecallEnabled(true);

    expect(mod.useSettingsStore.getState().dailyLearningBudgetMinutes).toBe(5);
    expect(mod.useSettingsStore.getState().formRecallEnabled).toBe(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'learning.policy.session_minutes',
      value: JSON.stringify(5),
    });
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'learning.policy.form_recall_enabled',
      value: JSON.stringify(true),
    });
  });

  it('hydrate() treats a missing key (null) as the default (true)', async () => {
    invokeMock.mockResolvedValue(null);

    const mod = await import('../settingsStore');
    // Force the store into the "off" state first so we can see hydrate leave it
    // alone when the persisted value is absent.
    mod.useSettingsStore.setState({ autoUpdateEnabled: true, loading: true });
    await mod.useSettingsStore.getState().hydrate();

    expect(mod.useSettingsStore.getState().autoUpdateEnabled).toBe(true);
    expect(mod.useSettingsStore.getState().loading).toBe(false);
  });
});

it('propagates failed writes and retains the last saved preferences', async () => {
  invokeMock.mockRejectedValue(new Error('disk full'));
  const { useSettingsStore } = await import('../settingsStore');
  const state = useSettingsStore.getState();
  await expect(state.setAutoUpdate(false)).rejects.toThrow('disk full');
  await expect(state.setAiProvider('ollama')).rejects.toThrow('disk full');
  await expect(state.setAiModel('openai', 'new')).rejects.toThrow('disk full');
  expect(useSettingsStore.getState()).toEqual(state);
});
