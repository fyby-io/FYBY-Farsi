// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Composer } from '@/components/chat/Composer';
import { MessageBubble } from '@/components/chat/MessageBubble';
import { KnowledgeModal } from '@/components/knowledge/KnowledgeModal';
import { useChatStore } from '@/stores/chatStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';

describe('Zero-Embedding Local Knowledge Base (Phase 3)', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    container = document.createElement('div');
    document.body.appendChild(container);

    // Mock HTMLDialogElement.showModal/close in jsdom
    HTMLDialogElement.prototype.showModal = vi.fn(function (this: HTMLDialogElement) {
      this.setAttribute('open', '');
    });
    HTMLDialogElement.prototype.close = vi.fn(function (this: HTMLDialogElement) {
      this.removeAttribute('open');
    });

    useSettingsStore.setState({
      locale: 'fa',
      theme: 'dark',
      numerals: 'persian',
      activeModal: null,
    });
    useStreamStore.setState({ streams: {} });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
      draftsByConv: {},
      pendingImages: [],
      pendingKnowledgeCollectionId: null,
      attachmentDataUrls: {},
      errorByConv: {},
      interruptedMessageIds: {},
    });
    useKnowledgeStore.setState({
      collections: [],
      selectedCollectionId: null,
      documentsByCollection: {},
      searchQuery: '',
      searchCollectionFilter: null,
      searchResults: [],
      searching: false,
      loading: false,
      importing: false,
      lastImportSummary: null,
    });
  });

  afterEach(() => {
    if (root) {
      act(() => {
        root?.unmount();
      });
      root = null;
    }
    container.remove();
    vi.restoreAllMocks();
  });

  it('hydrates KnowledgeModal, creates collections, runs Persian search, and attaches to active chat', async () => {
    useSettingsStore.setState({ activeModal: 'knowledge' });

    await act(async () => {
      root = createRoot(container);
      root.render(<KnowledgeModal />);
    });

    // Preview collection hydrated automatically
    const state = useKnowledgeStore.getState();
    expect(state.collections.length).toBeGreaterThanOrEqual(1);
    const firstCol = state.collections[0];
    expect(container.querySelector(`[data-knowledge-col="${firstCol.id}"]`)).not.toBeNull();
    expect(container.querySelector('[data-knowledge-doc="architecture-fa.md"]')).not.toBeNull();

    // Create a custom collection via store
    await act(async () => {
      await useKnowledgeStore.getState().createCollection('پایان‌نامه ارشد');
    });
    expect(useKnowledgeStore.getState().collections.some((c) => c.name === 'پایان‌نامه ارشد')).toBe(
      true,
    );

    // Run Persian instant search
    await act(async () => {
      await useKnowledgeStore.getState().runSearch('كاشان ترنج');
    });
    expect(useKnowledgeStore.getState().searchResults.length).toBeGreaterThan(0);
    expect(useKnowledgeStore.getState().searchResults[0].fileName).toBe('kashan-guide.pdf');

    // Attach first collection while on Welcome screen -> sets pendingKnowledgeCollectionId cleanly
    await act(async () => {
      await useKnowledgeStore.getState().attachCollectionToActiveChat(firstCol.id);
    });
    expect(useChatStore.getState().pendingKnowledgeCollectionId).toBe(firstCol.id);
  });

  it('shows attached Knowledge pill in Composer and renders collapsible local citations in MessageBubble', async () => {
    await act(async () => {
      await useKnowledgeStore.getState().hydrate();
      const firstCol = useKnowledgeStore.getState().collections[0];
      await useKnowledgeStore.getState().attachCollectionToActiveChat(firstCol.id);
    });

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const firstCol = useKnowledgeStore.getState().collections[0];
    const pill = container.querySelector(`[data-knowledge-pill="${firstCol.id}"]`);
    expect(pill).not.toBeNull();
    expect(pill?.textContent).toContain(firstCol.name);

    // Send a message while collection is attached -> assistant reply gets grounded citations
    await act(async () => {
      await useChatStore.getState().sendMessage('معماری بدون امبدینگ FTS5 چطور کار می‌کند؟');
    });

    const convId = useChatStore.getState().activeConversationId!;
    const msgs = useChatStore.getState().messagesByConv[convId] ?? [];
    const assistantMsg = msgs.find((m) => m.role === 'assistant');
    expect(assistantMsg).toBeDefined();
    expect(assistantMsg?.citations?.length).toBeGreaterThan(0);

    // Render assistant bubble and verify collapsible citations drawer
    act(() => {
      root?.render(<MessageBubble message={assistantMsg!} />);
    });

    const citationsDrawer = container.querySelector('[data-knowledge-citations]');
    expect(citationsDrawer).not.toBeNull();
    expect(citationsDrawer?.textContent).toContain('architecture-fa.md');
  });
});
