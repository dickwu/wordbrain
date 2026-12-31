import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';

const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

// Replace AntD's <Select> with a native <select> so jsdom can drive it
// without simulating the AntD virtual dropdown (which never opens in jsdom).
// The native element fires `change` events with `e.target.value`, which
// matches the contract our `onAnswer` callback consumes via `(v) =>`.
vi.mock('antd', async () => {
  const actual = (await vi.importActual('antd')) as Record<string, unknown>;
  type SelectOpt = { value: string; label: string };
  type SelectProps = {
    value?: string;
    disabled?: boolean;
    placeholder?: string;
    options: SelectOpt[];
    onChange?: (value: string) => void;
  };
  const NativeSelect = ({ value, disabled, placeholder, options, onChange }: SelectProps) => (
    <select
      data-testid="cloze-select"
      value={value ?? ''}
      disabled={disabled}
      aria-label={placeholder}
      onChange={(e) => onChange?.((e.target as HTMLSelectElement).value)}
    >
      <option value="">{placeholder ?? ''}</option>
      {options.map((opt) => (
        <option key={opt.value} value={opt.value}>
          {opt.label}
        </option>
      ))}
    </select>
  );
  return { ...actual, Select: NativeSelect };
});

beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  invokeMock.mockReset();
});

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  window.localStorage.clear();
  vi.resetModules();
});

async function renderStory(onLibraryChange?: () => void) {
  const { StoryView } = await import('../StoryView');
  return render(
    <ConfigProvider>
      <AntApp>
        <StoryView onLibraryChange={onLibraryChange} />
      </AntApp>
    </ConfigProvider>
  );
}

describe('StoryView', () => {
  it('opens the dictionary from an empty queue and reloads enrolled words on close', async () => {
    const { QueryClient, QueryClientProvider } = await import('@tanstack/react-query');
    const { StoryView } = await import('../StoryView');
    let enrolled = false;
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words' && enrolled)
        return [{ id: 1, lemma: 'alpha', usageCount: 0, state: 'learning' }];
      return [];
    });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <AntApp>
          <StoryView />
        </AntApp>
      </QueryClientProvider>
    );
    fireEvent.click(await screen.findByRole('button', { name: 'Add a learning target' }));
    expect(invokeMock).toHaveBeenCalledWith('recent_practice_words', { limit: 5 });
    await screen.findByPlaceholderText('Look up a word');
    enrolled = true;
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(await screen.findByText('alpha')).toBeDefined();
  });

  it('seeds from recent_practice_words and shows Generate button', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
          { id: 2, lemma: 'bravo', usageCount: 1, level: 1, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') return [];
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();

    await waitFor(() => {
      expect(screen.getByText(/Generate story/i)).toBeDefined();
    });
    expect(screen.getByText('alpha')).toBeDefined();
    expect(screen.getByText('bravo')).toBeDefined();
  });

  it('clicking Generate renders free cloze first and persists answers through submit_story_answer', async () => {
    const story = {
      material_id: 42,
      story_text: 'The {{1}} pondered the {{2}}.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
        {
          index: 1,
          target_word_id: 2,
          options: ['bravo', 'beach', 'birch', 'bench'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
          { id: 2, lemma: 'bravo', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') return [];
      if (cmd === 'generate_story') return story;
      if (cmd === 'submit_story_answer') {
        const input = (args ?? {})['input'] as Record<string, unknown>;
        return {
          operation_id: input.operation_id,
          attempt_id: input.attempt_id,
          material_id: input.material_id,
          word_id: input.word_id,
          blank_index: input.blank_index,
          picked: input.picked,
          correct: input.correct,
          assisted: input.assisted,
          explanation: null,
          new_usage_count: 1,
        };
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    const onLibraryChange = vi.fn();
    await renderStory(onLibraryChange);
    fireEvent.click(await screen.findByText(/Generate story/i));

    await waitFor(() => {
      const call = firstGenerateStoryCall();
      expect(call?.[1]).toMatchObject({ wordIds: [1, 2] });
      expect((call![1] as { operationId: string }).operationId).toMatch(/^story-generation-/);
    });

    // Wait for the generated story prose so we know the selects are mounted.
    await waitFor(() => expect(screen.getByText(/pondered/)).toBeDefined());

    expect(screen.queryAllByTestId('cloze-select').length).toBe(0);
    const inputs = screen.getAllByLabelText(/Blank .* answer/i);
    expect(inputs.length).toBe(2);

    onLibraryChange.mockClear();
    fireEvent.change(inputs[0]!, { target: { value: 'alpha' } });
    fireEvent.click(screen.getAllByText('Check')[0]!);

    await waitFor(() => {
      const calls = invokeMock.mock.calls.filter((c) => c[0] === 'submit_story_answer');
      expect(calls.length).toBe(1);
      expect(onLibraryChange).toHaveBeenCalledTimes(1);
      expect(calls[0]![1]).toMatchObject({
        input: {
          material_id: 42,
          word_id: 1,
          blank_index: 0,
          picked: 'alpha',
          correct: true,
          assisted: false,
          revealed_before_answer: false,
        },
      });
    });
  });

  it('does not leak generated target words through history titles before answering', async () => {
    const story = {
      material_id: 88,
      story_text: 'The {{1}} waited quietly.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };
    let historyCalls = 0;

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') {
        historyCalls += 1;
        return historyCalls > 1
          ? [
              {
                material_id: 88,
                title: 'AI Story · alpha +0',
                created_at: 1_700_000_000_088,
                read_at: null,
                blank_count: 1,
              },
            ]
          : [];
      }
      if (cmd === 'generate_story') return story;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    fireEvent.click(await screen.findByText(/Generate story/i));

    await waitFor(() => expect(screen.getByText(/waited quietly/)).toBeDefined());
    expect(screen.getByLabelText(/Blank 1 answer/i)).toBeDefined();
    expect(screen.queryByText('AI Story · alpha +0')).toBeNull();
    expect(screen.queryByText('alpha')).toBeNull();
  });

  it('wrong answer triggers explanation IPC and renders the explanation block', async () => {
    const story = {
      material_id: 99,
      story_text: 'A {{1}} appeared.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 5,
          options: ['phantom', 'pebble', 'pillow', 'pencil'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') {
        return [
          {
            id: 5,
            lemma: 'phantom',
            usageCount: 0,
            level: 0,
            firstSeenAt: 0,
            state: 'learning',
          },
        ];
      }
      if (cmd === 'list_story_history') return [];
      if (cmd === 'generate_story') return story;
      if (cmd === 'submit_story_answer') {
        const input = (args ?? {})['input'] as Record<string, unknown>;
        return {
          operation_id: input.operation_id,
          attempt_id: input.attempt_id,
          material_id: input.material_id,
          word_id: input.word_id,
          blank_index: input.blank_index,
          picked: input.picked,
          correct: input.correct,
          assisted: input.assisted,
          explanation: null,
          new_usage_count: 1,
        };
      }
      if (cmd === 'generate_mcq_explanation') return 'A pebble is a small stone, not a ghost.';
      if (cmd === 'save_story_explanation') return true;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    fireEvent.click(await screen.findByText(/Generate story/i));

    await waitFor(() => expect(screen.getByText(/appeared/)).toBeDefined());

    fireEvent.click(screen.getByText('Show choices'));
    const select = screen.getByTestId('cloze-select');
    fireEvent.change(select, { target: { value: 'pebble' } });
    fireEvent.click(screen.getByText('Check'));

    await waitFor(() => {
      const calls = invokeMock.mock.calls.filter((c) => c[0] === 'submit_story_answer');
      expect(calls[0]![1]).toMatchObject({
        input: {
          word_id: 5,
          picked: 'pebble',
          correct: false,
          assisted: true,
          revealed_before_answer: true,
        },
      });
    });
    await waitFor(() => {
      const calls = invokeMock.mock.calls.filter((c) => c[0] === 'generate_mcq_explanation');
      expect(calls.length).toBe(1);
    });
    await waitFor(() => {
      expect(invokeMock.mock.calls.some((c) => c[0] === 'save_story_explanation')).toBe(true);
      expect(screen.getByText(/pebble is a small stone/i)).toBeDefined();
    });
  });

  it('shows the generate picker by default even when story history exists', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 42,
            title: 'Latest Story',
            created_at: 1_700_000_000_000,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();

    await waitFor(() => expect(screen.getByText(/Generate story/i)).toBeDefined());
    expect(screen.getByText('alpha')).toBeDefined();
    expect(screen.getByText('Latest Story')).toBeDefined();
    expect(screen.queryByText(/latest/)).toBeNull();
    expect(invokeMock).not.toHaveBeenCalledWith('load_story', { materialId: 42 });
  });

  it('uses clicked tags to exclude words from new generation', async () => {
    const story = {
      material_id: 42,
      story_text: 'The {{1}} pondered.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
          { id: 2, lemma: 'bravo', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') return [];
      if (cmd === 'generate_story') return story;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    await screen.findByText(/Generate story/i);

    const bravoTag = screen.getByText('bravo').closest('[role="button"]');
    expect(bravoTag).toBeTruthy();
    fireEvent.click(bravoTag!);
    fireEvent.click(screen.getByRole('button', { name: /Generate story/i }));

    await waitFor(() => {
      const call = firstGenerateStoryCall();
      expect(call?.[1]).toMatchObject({ wordIds: [1] });
      expect((call![1] as { operationId: string }).operationId).toMatch(/^story-generation-/);
    });
  });

  it('uses the remove affordance to exclude a word from new generation', async () => {
    const story = {
      material_id: 42,
      story_text: 'The {{1}} pondered.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
          { id: 2, lemma: 'bravo', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') return [];
      if (cmd === 'generate_story') return story;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    await screen.findByText(/Generate story/i);

    fireEvent.click(screen.getByLabelText('Remove bravo'));
    fireEvent.click(screen.getByRole('button', { name: /Generate story/i }));

    await waitFor(() => {
      const call = firstGenerateStoryCall();
      expect(call?.[1]).toMatchObject({ wordIds: [1] });
      expect((call![1] as { operationId: string }).operationId).toMatch(/^story-generation-/);
    });
  });

  it('reuses the same story generation operation after a failed response and clears it on success', async () => {
    const story = {
      material_id: 77,
      story_text: 'The {{1}} returned.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };
    let generationAttempts = 0;

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 1, lemma: 'alpha', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') return [];
      if (cmd === 'generate_story') {
        generationAttempts += 1;
        if (generationAttempts === 1) {
          throw new Error('lost response');
        }
        return story;
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    const firstRender = await renderStory();
    fireEvent.click(await screen.findByText(/Generate story/i));

    await waitFor(() => {
      expect(generationAttempts).toBe(1);
      expect(window.localStorage.getItem('wordbrain:recovery:preview:storyGeneration:1')).toMatch(
        /^story-generation-/
      );
    });
    firstRender.unmount();

    await renderStory();
    fireEvent.click(await screen.findByRole('button', { name: /Generate story/i }));
    await waitFor(() => expect(generationAttempts).toBe(2), { timeout: 3000 });
    await waitFor(() => expect(screen.getByText(/returned/)).toBeDefined(), { timeout: 3000 });

    const calls = invokeMock.mock.calls.filter((c) => c[0] === 'generate_story');
    expect(calls.length).toBe(2);
    expect((calls[0]![1] as { operationId: string }).operationId).toBe(
      (calls[1]![1] as { operationId: string }).operationId
    );
    expect(window.localStorage.getItem('wordbrain:recovery:preview:storyGeneration:1')).toBeNull();
  });

  it('loads a clicked history story', async () => {
    const latest = {
      material_id: 2,
      story_text: 'New {{1}} story.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 2,
          options: ['bravo', 'beach', 'birch', 'bench'],
          correct_index: 0,
        },
      ],
    };
    const older = {
      material_id: 1,
      story_text: 'Old {{1}} story.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') return [];
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 2,
            title: 'New Story',
            created_at: 1_700_000_000_002,
            read_at: null,
            blank_count: 1,
          },
          {
            material_id: 1,
            title: 'Old Story',
            created_at: 1_700_000_000_001,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      if (cmd === 'load_story') return args?.materialId === 1 ? older : latest;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    await waitFor(() => expect(screen.getByText('New Story')).toBeDefined());
    expect(screen.getByText(/No practice words/i)).toBeDefined();

    const oldButton = screen.getByText('Old Story').closest('button');
    expect(oldButton).toBeTruthy();
    fireEvent.click(oldButton!);

    await waitFor(() => expect(screen.getByText(/Old/)).toBeDefined());
    expect(screen.getByLabelText(/Blank 1 answer/i)).toBeDefined();
    expect(invokeMock).toHaveBeenCalledWith('load_story', { materialId: 1 });
  });

  it('regenerates and overwrites the loaded history row', async () => {
    const original = {
      material_id: 7,
      story_text: 'Original {{1}} story.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 7,
          options: ['delta', 'door', 'dawn', 'desk'],
          correct_index: 0,
        },
      ],
    };
    const replacement = {
      material_id: 7,
      story_text: 'Replacement {{1}} story.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 7,
          options: ['delta', 'door', 'dawn', 'desk'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') return [];
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 7,
            title: 'Original Story',
            created_at: 1_700_000_000_007,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      if (cmd === 'load_story') return original;
      if (cmd === 'regenerate_story') return replacement;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    await waitFor(() => expect(screen.getByText('Original Story')).toBeDefined());

    const originalButton = screen.getByText('Original Story').closest('button');
    expect(originalButton).toBeTruthy();
    fireEvent.click(originalButton!);
    await waitFor(() => expect(screen.getByText(/Original/)).toBeDefined());
    expect(screen.getByLabelText(/Blank 1 answer/i)).toBeDefined();

    fireEvent.change(screen.getByLabelText(/Blank 1 answer/i), { target: { value: 'door' } });
    fireEvent.click(screen.getByText('Show choices'));
    fireEvent.click(screen.getByText(/Regenerate and overwrite/i));

    await waitFor(() => expect(screen.getByText(/Replacement/)).toBeDefined());
    expect(invokeMock).toHaveBeenCalledWith('regenerate_story', { materialId: 7 });
    expect((screen.getByLabelText(/Blank 1 answer/i) as HTMLInputElement).value).toBe('');
    expect(window.localStorage.getItem('wordbrain:recovery:preview:storyReview:7')).toBeNull();

    // The history mock still returns the old content under the same material ID.
    fireEvent.change(screen.getByLabelText(/Blank 1 answer/i), { target: { value: 'dawn' } });
    fireEvent.click(screen.getByText('Generate new story'));
    fireEvent.click((await screen.findByText('Original Story')).closest('button')!);
    expect(((await screen.findByLabelText(/Blank 1 answer/i)) as HTMLInputElement).value).toBe('');
  });

  it('Generate new story returns from review to the word picker', async () => {
    const loaded = {
      material_id: 8,
      story_text: 'Loaded {{1}} story.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 8,
          options: ['echo', 'edge', 'elm', 'east'],
          correct_index: 0,
        },
      ],
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          { id: 8, lemma: 'echo', usageCount: 0, level: 0, firstSeenAt: 0, state: 'learning' },
        ];
      }
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 8,
            title: 'Loaded Story',
            created_at: 1_700_000_000_008,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      if (cmd === 'load_story') return loaded;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    const loadedButton = await screen.findByText('Loaded Story');
    fireEvent.click(loadedButton.closest('button')!);
    await waitFor(() => expect(screen.getByText(/Loaded/)).toBeDefined());
    expect(screen.getByLabelText(/Blank 1 answer/i)).toBeDefined();

    fireEvent.click(screen.getByText(/Generate new story/i));

    await waitFor(() => expect(screen.getByText(/Generate story/i)).toBeDefined());
    expect(screen.getByText('echo')).toBeDefined();
  });

  it('clears restored story answer state after confirmed delete', async () => {
    window.localStorage.setItem(
      'wordbrain:recovery:preview:storyReview:55',
      JSON.stringify([{ index: 0, attemptId: 'a', operationId: 'o', picked: 'alpha' }])
    );

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') return [];
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 55,
            title: 'Disposable Story',
            created_at: 1_700_000_000_055,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      if (cmd === 'delete_story') return true;
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    await screen.findByText('Disposable Story');
    fireEvent.click(screen.getByLabelText('Delete Disposable Story'));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('delete_story', { materialId: 55 });
      expect(window.localStorage.getItem('wordbrain:recovery:preview:storyReview:55')).toBeNull();
    });
  });

  it('restores saved story answers on history reopen and redo creates a new attempt id', async () => {
    const story = {
      material_id: 123,
      story_text: 'The {{1}} returned.',
      tiptap_json: '{}',
      blanks: [
        {
          index: 0,
          target_word_id: 1,
          options: ['alpha', 'apex', 'amber', 'angle'],
          correct_index: 0,
        },
      ],
    };
    window.localStorage.setItem(
      'wordbrain:recovery:preview:storyReview:123',
      JSON.stringify([
        {
          index: 0,
          attemptId: 'story-attempt-old',
          operationId: 'story-op-old',
          picked: 'apex',
          answered: true,
          correct: false,
          assisted: true,
          choicesVisible: true,
          explanation: 'Stored explanation',
        },
      ])
    );

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') return [];
      if (cmd === 'list_story_history') {
        return [
          {
            material_id: 123,
            title: 'Saved Story',
            created_at: 1_700_000_000_123,
            read_at: null,
            blank_count: 1,
          },
        ];
      }
      if (cmd === 'load_story') return story;
      if (cmd === 'submit_story_answer') {
        const input = (args ?? {})['input'] as Record<string, unknown>;
        return {
          operation_id: input.operation_id,
          attempt_id: input.attempt_id,
          material_id: input.material_id,
          word_id: input.word_id,
          blank_index: input.blank_index,
          picked: input.picked,
          correct: input.correct,
          assisted: input.assisted,
          explanation: null,
          new_usage_count: 2,
        };
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderStory();
    fireEvent.click((await screen.findByText('Saved Story')).closest('button')!);
    await waitFor(() => expect(screen.getByText('Stored explanation')).toBeDefined());

    fireEvent.click(screen.getByText('Redo'));
    fireEvent.change(screen.getByLabelText(/Blank 1 answer/i), { target: { value: 'alpha' } });
    fireEvent.click(screen.getByText('Check'));

    await waitFor(() => {
      const call = invokeMock.mock.calls.find((c) => c[0] === 'submit_story_answer');
      expect(call?.[1]).toMatchObject({ input: { picked: 'alpha', correct: true } });
      const input = (call![1] as { input: { attempt_id: string; operation_id: string } }).input;
      expect(input.attempt_id).not.toBe('story-attempt-old');
      expect(input.operation_id).not.toBe('story-op-old');
    });
  });
});

function firstGenerateStoryCall() {
  return invokeMock.mock.calls.find((c) => c[0] === 'generate_story');
}
