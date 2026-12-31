import { afterEach, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { Editor } from '@tiptap/react';
import { StrictMode } from 'react';
import { ReaderPane } from '../ReaderPane';

afterEach(() => localStorage.clear());

async function getEditor() {
  return waitFor(() => {
    const node = document.querySelector<HTMLElement & { editor: Editor }>('.wb-reader-surface');
    if (!node?.editor) throw new Error('Waiting for Tiptap');
    return node.editor;
  });
}

it('restores edits per material after leaving Reader and discards only the displayed draft', async () => {
  const pane = (id: number) => <ReaderPane initialContent="Original" materialId={id} />;
  const first = render(pane(1));
  const editor = await getEditor();
  act(() => {
    editor.commands.setContent('<p><strong>Revised</strong></p>');
  });
  first.unmount();
  const second = render(pane(2));
  expect((await getEditor()).getText()).toBe('Original');
  second.rerender(pane(1));
  await waitFor(() => expect(screen.getByText('Revised').closest('strong')).not.toBeNull());
  fireEvent.click(screen.getByRole('button', { name: 'Discard edits' }));
  expect((await getEditor()).getText()).toBe('Original');
  second.unmount();
  render(pane(1));
  expect((await getEditor()).getText()).toBe('Original');
});

it('records a displayed material once on entry, even if it is the last material opened', async () => {
  const read = vi.fn();
  const pane = (id: number | null) => (
    <StrictMode>
      <ReaderPane materialId={id} initialContent="Text" onRead={(id) => read(id)} />
    </StrictMode>
  );
  const view = render(pane(null));
  await getEditor();
  expect(read).not.toHaveBeenCalled();
  view.rerender(pane(8));
  await waitFor(() => expect(read).toHaveBeenCalledWith(8));
  view.rerender(pane(8));
  view.rerender(pane(9));
  await waitFor(() => expect(read.mock.calls).toEqual([[8], [9]]));
  view.unmount();
  expect(read).toHaveBeenCalledTimes(2);
});

it('keeps edits made while an older copy is saving', async () => {
  let resolve!: (saved: boolean) => void;
  const save = vi.fn(
    () =>
      new Promise<boolean>((done) => {
        resolve = done;
      })
  );
  render(<ReaderPane initialContent="Initial" onSaveCopy={save} />);
  const editor = await getEditor();
  act(() => {
    editor.commands.setContent('First');
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save a copy' }));
  expect(save).toHaveBeenCalledWith('First', expect.objectContaining({ type: 'doc' }));
  act(() => {
    editor.commands.setContent('Second');
  });
  await act(async () => resolve(true));
  expect(editor.getText()).toBe('Second');
  expect(screen.getByRole('button', { name: 'Discard edits' })).toBeDefined();
});

it('keeps separate scratch documents when browser storage is unavailable', async () => {
  const unavailable = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full');
  });
  try {
    const pane = render(<ReaderPane initialContent="A" />);
    const editor = await getEditor();
    act(() => {
      editor.commands.setContent('Draft');
    });
    pane.rerender(<ReaderPane initialContent="B" />);
    expect((await getEditor()).getText()).toBe('B');
    pane.rerender(<ReaderPane initialContent="A" />);
    expect((await getEditor()).getText()).toBe('Draft');
    fireEvent.click(screen.getByRole('button', { name: 'Discard edits' }));
  } finally {
    unavailable.mockRestore();
  }
});

it('offers a way back to temporary edits after opening a saved article', async () => {
  const restore = vi.fn();
  const pane = render(<ReaderPane initialContent="Scratch text" onRestoreScratch={restore} />);
  const editor = await getEditor();
  act(() => {
    editor.commands.setContent('New draft');
  });
  pane.rerender(<ReaderPane initialContent="Saved" materialId={9} onRestoreScratch={restore} />);
  fireEvent.click(await screen.findByRole('button', { name: /Restore draft.*Scratch text/i }));
  expect(restore).toHaveBeenCalledWith('Scratch text');
  expect(Object.keys(localStorage).some((key) => key.includes('Scratch text'))).toBe(false);
});

it('reports one selected reader lemma and clears it for phrases, outside text and unmount', async () => {
  const selected = vi.fn();
  const pane = render(
    <>
      <div>Outside</div>
      <ReaderPane initialContent="running, fast." onSelectionLemma={selected} />
    </>
  );
  const editor = await getEditor();
  function select(node: Node) {
    const selection = window.getSelection()!;
    const range = document.createRange();
    range.selectNodeContents(node);
    if (node === word) range.setEnd(word, 7);
    selection.removeAllRanges();
    selection.addRange(range);
    fireEvent(document, new Event('selectionchange'));
  }
  const word = document.createTreeWalker(editor.view.dom, NodeFilter.SHOW_TEXT).nextNode()!;
  select(word);
  expect(selected).toHaveBeenLastCalledWith('run');
  select(editor.view.dom);
  expect(selected).toHaveBeenLastCalledWith(null);
  select(word);
  select(screen.getByText('Outside'));
  expect(selected).toHaveBeenLastCalledWith(null);
  select(word);
  pane.unmount();
  expect(selected).toHaveBeenLastCalledWith(null);
});
