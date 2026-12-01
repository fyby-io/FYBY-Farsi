import { create } from 'zustand';

import type { ArtifactItem, ArtifactKind } from '@/lib/artifactRenderer';

export type ArtifactViewMode = 'preview' | 'code';

interface ArtifactState {
  open: boolean;
  artifact: ArtifactItem | null;
  viewMode: ArtifactViewMode;
  openArtifact: (payload: {
    title: string;
    kind: ArtifactKind;
    language: string;
    code: string;
  }) => void;
  closeArtifact: () => void;
  setViewMode: (mode: ArtifactViewMode) => void;
}

export const useArtifactStore = create<ArtifactState>((set) => ({
  open: false,
  artifact: null,
  viewMode: 'preview',

  openArtifact: ({ title, kind, language, code }) =>
    set({
      open: true,
      viewMode: 'preview',
      artifact: {
        id: `art-${Date.now()}`,
        title,
        kind,
        language,
        code,
      },
    }),

  closeArtifact: () => set({ open: false }),

  setViewMode: (viewMode) => set({ viewMode }),
}));
