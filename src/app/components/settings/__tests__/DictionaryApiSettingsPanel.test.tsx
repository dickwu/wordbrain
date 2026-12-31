import { fireEvent, render, screen } from '@testing-library/react';
import { App } from 'antd';
import { it, expect, vi } from 'vitest';
import { DictionaryApiSettingsPanel } from '../DictionaryApiSettingsPanel';
import { saveDictionaryApiConfig, testDictionaryApiConfig } from '@/app/lib/dict';
vi.mock('@/app/lib/ipc', () => ({ isTauri: () => true }));
vi.mock('@/app/lib/dict', () => ({
  getDictionaryApiConfig: async () => ({
    enabled: false,
    serverUrl: 'https://saved.test',
    hasApiKey: true,
  }),
  saveDictionaryApiConfig: vi.fn(),
  testDictionaryApiConfig: vi.fn(async () => ({ ok: true, message: 'Connected' })),
}));
it('tests the draft without persisting it and explains disabled lookups', async () => {
  render(
    <App>
      <DictionaryApiSettingsPanel />
    </App>
  );
  fireEvent.change(await screen.findByDisplayValue('https://saved.test'), {
    target: { value: 'https://new.test' },
  });
  fireEvent.change(screen.getByPlaceholderText('API key saved'), { target: { value: 'trial' } });
  fireEvent.click(screen.getByRole('button', { name: 'Test' }));
  expect(saveDictionaryApiConfig).not.toHaveBeenCalled();
  expect(testDictionaryApiConfig).toHaveBeenCalledWith({
    serverUrl: 'https://new.test',
    apiKey: 'trial',
  });
  await screen.findByText(/Connected.*disabled/);
});
