import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { LibraryView } from '../LibraryView';

const book = {
  id: 1,
  title: 'Book',
  source_kind: 'epub',
  parent_material_id: null,
  total_tokens: 50,
  unique_tokens: 40,
  unknown_count: 1,
};
const chapter = {
  ...book,
  id: 2,
  title: 'First chapter',
  source_kind: 'epub_chapter',
  parent_material_id: 1,
};
vi.mock('@/app/lib/ipc', () => ({
  isTauri: () => true,
  listMaterials: async (includeChildren: boolean) => (includeChildren ? [book, chapter] : [book]),
  recommendNext: async () => [{ id: 2, unknown_ratio: 0.025 }],
}));

it('opens the recommended chapter directly while keeping one book on the shelf', async () => {
  const open = vi.fn();
  render(<LibraryView onOpen={open} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Open reader' }));
  expect(open).toHaveBeenCalledWith(chapter);
  expect(screen.getByText(/1 material\b/)).toBeDefined();
});
