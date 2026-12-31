import { App } from 'antd';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { FirstLaunchWizard, needsFirstLaunchWizard } from '../FirstLaunchWizard';
import { seedKnownFromFrequency, setSetting } from '@/app/lib/ipc';
import { hydrateFromDb } from '@/app/stores/wordStore';

const values = new Map<string, string>();
vi.mock('@/app/lib/ipc', () => ({
  isTauri: () => true,
  frequencyPreview: async () => [],
  seedKnownFromFrequency: vi.fn(async () => 3000),
  getSetting: async (key: string) => values.get(key) ?? null,
  setSetting: vi.fn(async (key: string, value: unknown) => {
    values.set(key, JSON.stringify(value));
  }),
}));
vi.mock('@/app/stores/wordStore', () => ({ hydrateFromDb: vi.fn() }));

beforeEach(() => {
  values.clear();
  vi.clearAllMocks();
});
function openWizard() {
  const finish = vi.fn(hydrateFromDb);
  render(
    <App>
      <FirstLaunchWizard open onFinish={finish} />
    </App>
  );
  return finish;
}
it('hydrates once through the parent after seeding', async () => {
  const finish = openWizard();
  fireEvent.click(screen.getByRole('button', { name: /Seed .* words/ }));
  await waitFor(() => expect(finish).toHaveBeenCalledOnce());
  expect(hydrateFromDb).toHaveBeenCalledOnce();
});
it('only permanent skip suppresses the next launch and never seeds words', async () => {
  const finish = openWizard();
  fireEvent.click(screen.getByRole('button', { name: 'Later' }));
  expect(await needsFirstLaunchWizard()).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Skip permanently' }));
  await waitFor(() => expect(finish).toHaveBeenCalledTimes(2));
  expect(await needsFirstLaunchWizard()).toBe(false);
  expect(seedKnownFromFrequency).not.toHaveBeenCalled();
  expect(setSetting).toHaveBeenCalledOnce();
});
it('keeps the wizard open when saving the decision fails', async () => {
  vi.mocked(setSetting).mockRejectedValueOnce(new Error('disk full'));
  const finish = openWizard();
  fireEvent.click(screen.getByRole('button', { name: 'Skip permanently' }));
  await screen.findByText(/disk full/);
  expect(finish).not.toHaveBeenCalled();
});
