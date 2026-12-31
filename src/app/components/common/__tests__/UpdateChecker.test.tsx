import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { UpdateChecker } from '../UpdateChecker';
const { confirm, check, relaunch } = vi.hoisted(() => ({
  confirm: vi.fn(),
  check: vi.fn(),
  relaunch: vi.fn(),
}));
vi.mock('antd', async (original) => ({
  ...(await original<typeof import('antd')>()),
  App: {
    useApp: () => ({
      modal: { confirm },
      message: { loading: vi.fn(), success: vi.fn(), error: vi.fn() },
    }),
  },
}));
vi.mock('@tauri-apps/plugin-updater', () => ({ check }));
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch }));
vi.mock('@tauri-apps/api/app', () => ({ getVersion: async () => '1.0' }));
vi.mock('@/app/lib/ipc', () => ({ isTauri: () => true }));
it('allows retrying installation, then retries only restart if relaunch fails', async () => {
  const install = vi.fn().mockRejectedValueOnce('offline').mockResolvedValue(undefined);
  check.mockResolvedValue({ version: '2', downloadAndInstall: install });
  relaunch.mockRejectedValueOnce('busy').mockResolvedValue(undefined);
  render(<UpdateChecker />);
  const button = screen.getByRole('button');
  for (const count of [1, 2]) {
    fireEvent.click(button);
    await waitFor(() => expect(confirm).toHaveBeenCalledTimes(count));
    await act(async () => confirm.mock.lastCall![0].onOk());
  }
  fireEvent.click(screen.getByRole('button', { name: /restart/i }));
  await waitFor(() => expect(relaunch).toHaveBeenCalledTimes(2));
  expect(install).toHaveBeenCalledTimes(2);
  expect(check).toHaveBeenCalledTimes(2);
});
