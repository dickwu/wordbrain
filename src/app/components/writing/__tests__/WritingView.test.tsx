import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Editor } from '@tiptap/react';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { App as AntApp, ConfigProvider } from 'antd';
import type { SubmitWritingInput } from '@/app/lib/ipc';

const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

// jsdom doesn't implement layout — Tiptap's scrollToSelection calls
// coordsAtPos which calls Range.getClientRects. Polyfill them so the editor
// can mount without throwing on `setContent`/`focus()`.
function installLayoutPolyfills() {
  const empty = () => [] as unknown as DOMRectList;
  const rangePrototype = Range.prototype as Range & {
    getClientRects?: () => DOMRectList;
    getBoundingClientRect?: () => DOMRect;
  };
  if (!rangePrototype.getClientRects) {
    rangePrototype.getClientRects = empty;
  }
  if (!rangePrototype.getBoundingClientRect) {
    rangePrototype.getBoundingClientRect = () =>
      ({
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        top: 0,
        left: 0,
        right: 0,
        bottom: 0,
        toJSON: () => ({}),
      }) as DOMRect;
  }
  if (!HTMLElement.prototype.scrollIntoView) {
    HTMLElement.prototype.scrollIntoView = () => {};
  }
}

beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  invokeMock.mockReset();
  installLayoutPolyfills();
});

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  window.localStorage.clear();
  vi.resetModules();
});

async function renderWriting() {
  const { WritingView } = await import('../WritingView');
  return render(
    <ConfigProvider>
      <AntApp>
        <WritingView />
      </AntApp>
    </ConfigProvider>
  );
}

async function activeEditor(lemma: string) {
  return waitFor(() => {
    const node = document.querySelector('.ProseMirror') as HTMLElement & { editor: Editor };
    expect(node?.textContent).toContain(lemma);
    return node.editor;
  });
}

const words = ['trepidation', 'brilliant'].map((lemma, i) => ({
  id: i + 1,
  lemma,
  usageCount: 0,
  level: 0,
  firstSeenAt: 0,
  state: 'learning',
}));

function delayFeedback() {
  let finish!: () => void;
  invokeMock.mockImplementation(
    async (cmd: string, { input } = {} as { input: SubmitWritingInput }) => {
      if (cmd === 'recent_practice_words') return words;
      await new Promise<void>((resolve) => {
        finish = resolve;
      });
      return {
        ...input,
        status: 'completed',
        corrected_text: 'A corrected sentence.',
        new_usage_count: 1,
        diff_spans: [],
        usage_verdict: 'correct',
      };
    }
  );
  return () => finish();
}

describe('WritingView', () => {
  it('routes delayed feedback to its original word without replacing another draft', async () => {
    const finish = delayFeedback();
    await renderWriting();
    await activeEditor('trepidation');
    fireEvent.click(screen.getByText('Submit for grading'));
    fireEvent.click(screen.getByText('Next word'));
    const editor = await activeEditor('brilliant');
    act(() => {
      editor.commands.setContent('A brilliant draft.');
    });
    await act(async () => finish());
    expect(screen.queryByText('Keep mine')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /trepidation/ }));
    fireEvent.click(await screen.findByText('Keep mine'));
    fireEvent.click(screen.getByText('Next word'));
    await activeEditor('A brilliant draft.');
  });

  it('leaves a newer edit intact when feedback for the same word arrives', async () => {
    const finish = delayFeedback();
    const view = await renderWriting();
    const editor = await activeEditor('trepidation');
    fireEvent.click(screen.getByText('Submit for grading'));
    act(() => {
      editor.commands.setContent('A newer draft.');
    });
    await act(async () => finish());
    expect(screen.queryByText('Accept rewrite')).toBeNull();
    view.unmount();
    await renderWriting();
    await activeEditor('A newer draft.');
    expect(screen.queryByText('Retry feedback')).toBeNull();
  });

  it('rejects oversized UTF-8 before freezing and submits the edited sentence', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') return words;
      throw new Error('database offline');
    });
    await renderWriting();
    const editor = await activeEditor('trepidation');
    act(() => {
      editor.commands.setContent('界'.repeat(1334));
    });
    fireEvent.click(screen.getByText('Submit for grading'));
    expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'submit_writing')).toHaveLength(0);
    act(() => {
      editor.commands.setContent('界'.repeat(1333) + '!');
    });
    fireEvent.click(screen.getByText('Submit for grading'));
    await screen.findByText('Retry feedback');
    expect(screen.queryByText('Saved awaiting feedback')).toBeNull();
    act(() => {
      editor.commands.setContent('A shorter sentence.');
    });
    fireEvent.click(screen.getByText('Submit for grading'));
    const inputs = invokeMock.mock.calls
      .filter(([cmd]) => cmd === 'submit_writing')
      .map(([, arg]) => arg.input);
    expect(inputs[1].raw_text).toBe('A shorter sentence.');
    expect(inputs[1].operation_id).not.toBe(inputs[0].operation_id);
  });

  it('reopens pending feedback when the target has left the practice queue', async () => {
    let queue = words;
    invokeMock.mockImplementation(
      async (cmd: string, { input } = {} as { input: SubmitWritingInput }) => {
        if (cmd === 'recent_practice_words') return queue;
        return { ...input, status: 'pending_feedback', material_id: 42, new_usage_count: 1 };
      }
    );
    const view = await renderWriting();
    await activeEditor('trepidation');
    fireEvent.click(screen.getByText('Submit for grading'));
    await screen.findByText('Saved awaiting feedback');
    view.unmount();
    queue = [];
    await renderWriting();
    fireEvent.click(await screen.findByText('Retry feedback'));
    await waitFor(() =>
      expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'submit_writing')).toHaveLength(2)
    );
    const inputs = invokeMock.mock.calls
      .filter(([cmd]) => cmd === 'submit_writing')
      .map(([, arg]) => arg.input);
    expect(inputs[1]).toEqual(inputs[0]);
  });

  it('lists practice words from the IPC and shows practice evidence counts', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'recent_practice_words') {
        return [
          {
            id: 1,
            lemma: 'trepidation',
            usageCount: 0,
            level: 0,
            firstSeenAt: 0,
            state: 'learning',
          },
          {
            id: 2,
            lemma: 'brilliant',
            usageCount: 1,
            level: 1,
            firstSeenAt: 0,
            state: 'learning',
          },
        ];
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderWriting();

    // The lemma appears in the sidebar row, in the target Tag, and as an
    // unknown-word highlight inside the editor's seeded text — match any.
    await waitFor(() => {
      expect(screen.getAllByText('trepidation').length).toBeGreaterThan(0);
    });
    expect(screen.getAllByText('brilliant').length).toBeGreaterThan(0);
    expect(screen.getByText('Practice queue (2)')).toBeDefined();
    expect(screen.getAllByText('0 practice events').length).toBeGreaterThan(0);
    expect(screen.getByText('1 practice event')).toBeDefined();
    expect(screen.queryByText(/lvl|level/i)).toBeNull();
  });

  it('submit_writing fires +1 path and renders the verdict + accept buttons', async () => {
    const feedback = {
      operation_id: 'writing-op-existing',
      attempt_id: 'writing-attempt-existing',
      status: 'completed',
      material_id: 7,
      corrected_text: 'trepidation: I felt great trepidation before the test.',
      diff_spans: [
        { from: 0, to: 12, kind: 'equal', text: 'trepidation: ' },
        { from: 13, to: 18, kind: 'insert', text: 'I felt' },
      ],
      usage_verdict: 'correct',
      usage_explanation: '',
      synonym_spans: [{ from: 25, to: 36, synonyms: ['fear', 'dread', 'worry'] }],
      new_usage_count: 1,
    };
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') {
        return [
          {
            id: 11,
            lemma: 'trepidation',
            usageCount: 0,
            level: 0,
            firstSeenAt: 0,
            state: 'learning',
          },
        ];
      }
      if (cmd === 'submit_writing') {
        const input = (args ?? {})['input'] as SubmitWritingInput;
        expect(input.target_word_id).toBe(11);
        expect(input.raw_text.toLowerCase()).toContain('trepidation');
        expect(input.operation_id).toMatch(/^writing-op-/);
        expect(input.attempt_id).toMatch(/^writing-attempt-/);
        return { ...feedback, operation_id: input.operation_id, attempt_id: input.attempt_id };
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderWriting();
    await waitFor(() => expect(screen.getAllByText('trepidation').length).toBeGreaterThan(0));
    // Wait for the editor to render and seed itself with `${lemma}: ` so the
    // submit handler's `raw.length < 5` guard doesn't short-circuit. Tiptap
    // renders a contenteditable .ProseMirror — its text content is what
    // `editor.getText()` reads.
    await waitFor(() => {
      const editor = document.querySelector('.ProseMirror');
      expect(editor?.textContent ?? '').toContain('trepidation');
    });

    fireEvent.click(screen.getByText(/Submit for grading/i));

    await waitFor(() => {
      const calls = invokeMock.mock.calls.filter((c) => c[0] === 'submit_writing');
      expect(calls.length).toBeGreaterThan(0);
    });
    await waitFor(() => {
      expect(screen.getByText(/Correct usage/i)).toBeDefined();
      expect(screen.getByText(/Accept rewrite/i)).toBeDefined();
    });
  });

  it('keeps the durable usage count after retry feedback returns a stale zero', async () => {
    let submitCount = 0;
    let recentCount = 0;
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') {
        recentCount += 1;
        return [
          {
            id: 31,
            lemma: 'meticulous',
            usageCount: recentCount === 1 ? 0 : 1,
            level: recentCount === 1 ? 0 : 1,
            firstSeenAt: 0,
            state: 'learning',
          },
        ];
      }
      if (cmd === 'submit_writing') {
        submitCount += 1;
        const input = (args ?? {})['input'] as {
          operation_id: string;
          attempt_id: string;
          raw_text: string;
          tiptap_json: string;
        };
        expect(input.raw_text).toContain('meticulous');
        if (submitCount === 1) {
          return { ...input, material_id: 91, status: 'pending_feedback', new_usage_count: 1 };
        }
        return {
          operation_id: input.operation_id,
          attempt_id: input.attempt_id,
          status: 'completed',
          material_id: 91,
          corrected_text: input.raw_text,
          diff_spans: [],
          usage_verdict: 'correct',
          usage_explanation: '',
          synonym_spans: [],
          new_usage_count: 0,
        };
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    const firstRender = await renderWriting();
    await waitFor(() => {
      const editor = document.querySelector('.ProseMirror');
      expect(editor?.textContent ?? '').toContain('meticulous');
    });

    fireEvent.click(screen.getByText(/Submit for grading/i));
    await waitFor(() => expect(screen.getByText(/Saved awaiting feedback/i)).toBeDefined());
    firstRender.unmount();

    await renderWriting();
    await waitFor(() => expect(screen.getAllByText('1 practice event').length).toBeGreaterThan(0));

    const retryButton = await screen.findByRole('button', { name: /Retry feedback/i });
    await waitFor(() => expect(retryButton.hasAttribute('disabled')).toBe(false));
    fireEvent.click(retryButton);

    await waitFor(() => expect(screen.getByText(/Correct usage/i)).toBeDefined());
    expect(invokeMock.mock.calls.filter((c) => c[0] === 'submit_writing')).toHaveLength(2);
    expect(screen.getAllByText('1 practice event').length).toBeGreaterThan(0);
    expect(screen.queryByText('0 practice events')).toBeNull();
  });

  it('saves pending feedback state and retries with the same operation and attempt IDs', async () => {
    let submitCount = 0;
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recent_practice_words') {
        return [
          {
            id: 21,
            lemma: 'resolute',
            usageCount: 3,
            level: 3,
            firstSeenAt: 0,
            state: 'learning',
          },
        ];
      }
      if (cmd === 'submit_writing') {
        submitCount += 1;
        const input = (args ?? {})['input'] as {
          operation_id: string;
          attempt_id: string;
          raw_text: string;
          tiptap_json: string;
        };
        expect(input.operation_id).toMatch(/^writing-op-/);
        expect(input.attempt_id).toMatch(/^writing-attempt-/);
        expect(input.raw_text).toContain('resolute');
        if (submitCount === 1) {
          return { ...input, material_id: 70, status: 'pending_feedback', new_usage_count: 4 };
        }
        return {
          operation_id: input.operation_id,
          attempt_id: input.attempt_id,
          status: 'completed',
          material_id: 70,
          corrected_text: input.raw_text,
          diff_spans: [],
          usage_verdict: 'correct',
          usage_explanation: '',
          synonym_spans: [],
          new_usage_count: 4,
        };
      }
      throw new Error(`unexpected cmd ${cmd}`);
    });

    await renderWriting();
    await waitFor(() => {
      const editor = document.querySelector('.ProseMirror');
      expect(editor?.textContent ?? '').toContain('resolute');
    });

    fireEvent.click(screen.getByText(/Submit for grading/i));

    await waitFor(() => expect(screen.getByText(/Saved awaiting feedback/i)).toBeDefined());
    const firstCall = invokeMock.mock.calls.find((c) => c[0] === 'submit_writing')!;
    const firstInput = (firstCall[1] as { input: { operation_id: string; attempt_id: string } })
      .input;

    const retryButton = await screen.findByRole('button', { name: /Retry feedback/i });
    await waitFor(() => expect(retryButton.hasAttribute('disabled')).toBe(false));
    fireEvent.click(retryButton);

    await waitFor(() => expect(screen.getByText(/Correct usage/i)).toBeDefined());
    const submitCalls = invokeMock.mock.calls.filter((c) => c[0] === 'submit_writing');
    expect(submitCalls.length).toBe(2);
    const secondInput = (
      submitCalls[1]![1] as { input: { operation_id: string; attempt_id: string } }
    ).input;
    expect(secondInput.operation_id).toBe(firstInput.operation_id);
    expect(secondInput.attempt_id).toBe(firstInput.attempt_id);
  });
});
