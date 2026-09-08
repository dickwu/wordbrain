import { afterEach, describe, expect, it, vi } from 'vitest';
import { waitFor } from '@testing-library/react';

const invokeMock = vi.fn();

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  vi.resetModules();
  invokeMock.mockReset();
});

describe('wordStore reader state', () => {
  it('classifies known names, learning lemmas and unknown lemmas separately', async () => {
    const mod = await import('../wordStore');
    mod.useWordStore.setState({
      known: new Set<string>(['alpha']),
      learning: new Set<string>(['bravo']),
      knownNames: new Set<string>(['mia']),
      hydrated: true,
      version: 0,
    });

    expect(mod.getReaderTokenState('alpha', 'alpha')).toBe('known');
    expect(mod.getReaderTokenState('mia', 'Mia')).toBe('known');
    expect(mod.getReaderTokenState('bravo', 'bravo')).toBe('learning');
    expect(mod.getReaderTokenState('charlie', 'charlie')).toBe('unknown');
  });

  it('rolls back an optimistic manual mark when mark_known IPC fails', async () => {
    (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
    invokeMock.mockRejectedValueOnce(new Error('boom'));

    const mod = await import('../wordStore');
    mod.useWordStore.setState({
      known: new Set<string>(),
      learning: new Set<string>(['alpha']),
      knownNames: new Set<string>(),
      hydrated: true,
      version: 0,
    });

    mod.useWordStore.getState().markKnown('alpha');
    expect(mod.useWordStore.getState().known.has('alpha')).toBe(true);
    expect(mod.useWordStore.getState().learning.has('alpha')).toBe(false);

    await waitFor(() => {
      expect(mod.useWordStore.getState().known.has('alpha')).toBe(false);
      expect(mod.useWordStore.getState().learning.has('alpha')).toBe(true);
    });
  });
});
