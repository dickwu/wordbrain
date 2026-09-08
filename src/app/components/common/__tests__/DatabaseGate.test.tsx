import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useEffect } from 'react';
import { DatabaseGate } from '../DatabaseGate';
import { recoveryStorageKey, setRecoveryDatabaseIdentity } from '@/app/lib/recovery-storage';

const ipc = vi.hoisted(() => ({ isTauri: vi.fn(() => true), waitForDatabase: vi.fn() }));
vi.mock('@/app/lib/ipc', () => ipc);
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
  ipc.isTauri.mockReturnValue(true);
  setRecoveryDatabaseIdentity('preview');
});

it('defers child effects until database initialization finishes', async () => {
  let finish!: (identity: string) => void;
  ipc.waitForDatabase.mockReturnValue(
    new Promise<string>((resolve) => {
      finish = resolve;
    })
  );
  const command = vi.fn();
  function Child() {
    useEffect(command, []);
    return <div>Learning ready</div>;
  }
  render(
    <DatabaseGate>
      <Child />
    </DatabaseGate>
  );
  expect(screen.getByRole('status').textContent).toContain('Preparing');
  expect(command).not.toHaveBeenCalled();
  await act(async () => finish('database-a'));
  expect(screen.getByText('Learning ready')).toBeTruthy();
  expect(command).toHaveBeenCalledOnce();
  expect(recoveryStorageKey('draft')).toBe('wordbrain:recovery:database-a:draft');
});

it('keeps recoverable drafts isolated when a different database is opened', () => {
  setRecoveryDatabaseIdentity('database-a');
  const firstKey = recoveryStorageKey('writing:1');
  localStorage.setItem(firstKey, 'original sentence');
  setRecoveryDatabaseIdentity('database-b');
  expect(localStorage.getItem(recoveryStorageKey('writing:1'))).toBeNull();
  setRecoveryDatabaseIdentity('database-a');
  expect(localStorage.getItem(recoveryStorageKey('writing:1'))).toBe('original sentence');
  localStorage.removeItem(firstKey);
});

it('shows initialization failure without mounting learning', async () => {
  ipc.waitForDatabase.mockRejectedValue(new Error('Migration validation failed'));
  render(
    <DatabaseGate>
      <div>Learning ready</div>
    </DatabaseGate>
  );
  expect((await screen.findByRole('alert')).textContent).toContain('Migration validation failed');
  expect(screen.queryByText('Learning ready')).toBeNull();
});

it('keeps the browser preview available without native IPC', () => {
  ipc.isTauri.mockReturnValue(false);
  render(
    <DatabaseGate>
      <div>Preview</div>
    </DatabaseGate>
  );
  expect(screen.getByText('Preview')).toBeTruthy();
  expect(ipc.waitForDatabase).not.toHaveBeenCalled();
});
