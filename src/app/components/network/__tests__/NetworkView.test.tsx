import { useEffect } from 'react';
import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { NetworkView } from '../NetworkView';

const listMaterials = vi.hoisted(() => vi.fn(async () => []));
vi.mock('@/app/lib/ipc', () => ({
  isTauri: () => true,
  listMaterials,
  buildNetwork: async () => ({
    nodes: [{ id: 1, state: 'learning', degree: 0, material_ids: [] }],
    edges: [],
    total_words: 1,
  }),
}));
vi.mock('../ClusterDrillDown', () => ({ ClusterDrillDown: () => null }));
const layouts = vi.fn();
vi.mock('../WordNetworkGraph', () => ({
  WordNetworkGraph({
    nodes,
    edges,
    onLayoutStop,
  }: {
    nodes: unknown[];
    edges: unknown[];
    onLayoutStop: (ms: number) => void;
  }) {
    useEffect(() => {
      layouts();
      onLayoutStop(42);
    }, [nodes, edges, onLayoutStop]);
    return null;
  },
}));

it('reporting layout duration does not schedule a second layout', async () => {
  render(<NetworkView />);
  await screen.findByText('42 ms');
  expect(layouts).toHaveBeenCalledTimes(1);
  expect(listMaterials).toHaveBeenCalledWith(true); // include chapter ids for the material filter
});
