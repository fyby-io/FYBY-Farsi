import { act, Profiler } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Sidebar } from '@/components/layout/Sidebar';
import type { Conversation } from '@/lib/types';
import { useChatStore } from '@/stores/chatStore';
import { useSettingsStore } from '@/stores/settingsStore';
import {
  selectStreamingConversationIds,
  setStreamBatchingMode,
  useStreamStore,
} from '@/stores/streamStore';

let selectorEvalCount = 0;

vi.mock('@/stores/streamStore', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/stores/streamStore')>();
  return {
    ...actual,
    selectStreamingConversationIds: (
      state: Parameters<typeof actual.selectStreamingConversationIds>[0],
    ) => {
      selectorEvalCount += 1;
      return actual.selectStreamingConversationIds(state);
    },
  };
});

function makeConversations(count: number): Conversation[] {
  const now = Date.now();
  const list: Conversation[] = [];
  for (let i = 0; i < count; i += 1) {
    const dayOffset = i < 5 ? 0 : i < 30 ? 1 : i < 150 ? 4 : i < 400 ? 15 : 60;
    const ts = new Date(now - dayOffset * 86_400_000 - i * 1000).toISOString();
    list.push({
      id: `conv-${i}`,
      title: i % 2 === 0 ? `گفت‌وگوی شماره ${i}` : `Conversation number ${i}`,
      createdAt: ts,
      updatedAt: ts,
      modelProfileId: null,
      systemPromptOverride: null,
      activeLeafId: null,
      messageCount: 4,
      starredCount: i % 10 === 0 ? 2 : 0,
      pinned: i < 2,
      archived: false,
    });
  }
  return list;
}

describe('Sidebar virtualization and hoisted stream subscriptions', () => {
  const prevChat = useChatStore.getState();
  const prevSettings = useSettingsStore.getState();

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    selectorEvalCount = 0;
    setStreamBatchingMode('sync');
    useSettingsStore.setState({
      sidebarOpen: true,
      activeModal: null,
      locale: 'fa',
      numerals: 'persian',
      confirmBeforeDelete: false,
    });
    useStreamStore.setState({ streams: {}, streamingIds: new Set() });
  });

  afterEach(() => {
    useChatStore.setState(prevChat, true);
    useSettingsStore.setState(prevSettings, true);
    useStreamStore.setState({ streams: {}, streamingIds: new Set() });
    setStreamBatchingMode('auto');
    vi.unstubAllGlobals();
  });

  it('mounts a bounded number of .rail-history-row elements and DOM nodes at N=1,000', async () => {
    const conversations = makeConversations(1000);
    useChatStore.setState({
      conversations,
      activeConversationId: 'conv-0',
      showArchived: false,
      searchQuery: '',
      searchHits: [],
      isSearching: false,
    });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    try {
      await act(() => {
        root.render(<Sidebar />);
      });

      const sidebar = host.querySelector('#fyby-sidebar');
      expect(sidebar).not.toBeNull();

      const rows = host.querySelectorAll('.rail-history-row');
      expect(rows.length).toBeGreaterThan(0);
      expect(rows.length).toBeLessThan(40);

      const historySection = host.querySelector('.rail-history');
      expect(historySection).not.toBeNull();
      const historyDomNodes = historySection?.querySelectorAll('*').length ?? 0;
      expect(historyDomNodes).toBeLessThan(500);

      // Verify required attributes and selectors are preserved
      const pinnedSection = host.querySelector('[data-section="pinned"]');
      expect(pinnedSection).not.toBeNull();

      const activeRow = host.querySelector('.rail-history-row[data-conversation-id="conv-0"]');
      expect(activeRow).not.toBeNull();
      expect(activeRow?.classList.contains('fine-stitch')).toBe(true);
      expect(activeRow?.getAttribute('data-conv-id')).toBe('conv-0');
      expect(activeRow?.getAttribute('data-active')).toBe('true');
      expect(activeRow?.getAttribute('data-pinned')).toBe('true');
      expect(activeRow?.querySelector('.rail-thread')?.getAttribute('aria-current')).toBe('page');
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });

  it('evaluates at most one sidebar streaming selector per flush and triggers zero re-renders across 60 flushes', async () => {
    const conversations = makeConversations(1000);
    useChatStore.setState({
      conversations,
      activeConversationId: 'conv-0',
      showArchived: false,
      searchQuery: '',
      searchHits: [],
      isSearching: false,
    });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    let profilerCommits = 0;

    try {
      await act(() => {
        root.render(
          <Profiler
            id="sidebar"
            onRender={() => {
              profilerCommits += 1;
            }}
          >
            <Sidebar />
          </Profiler>,
        );
      });

      // Start streaming on conv-0: badge appears on conv-0 only
      await act(() => {
        useStreamStore.getState().startStream('conv-0', 'msg-1');
      });

      const activeRow = host.querySelector('[data-conversation-id="conv-0"]');
      expect(activeRow?.querySelector('.rail-stream')).not.toBeNull();
      expect(host.querySelectorAll('.rail-stream')).toHaveLength(1);

      const initialStreamingSet = selectStreamingConversationIds(useStreamStore.getState());
      selectorEvalCount = 0;
      profilerCommits = 0;

      // 60 token flushes while active stream set is unchanged
      await act(() => {
        for (let i = 0; i < 60; i += 1) {
          useStreamStore.getState().appendDelta('conv-0', 'msg-1', 'ت');
          useStreamStore.getState().flushStream('conv-0');
        }
      });

      // Selector reference stays strictly identical during token flushes
      expect(selectStreamingConversationIds(useStreamStore.getState())).toBe(initialStreamingSet);
      // At most 1 sidebar streaming selector evaluation per flush (+1 for our direct assertion above)
      expect(selectorEvalCount).toBeLessThanOrEqual(61);
      // Zero Sidebar / SidebarConversationRow re-renders during 60 flushes
      expect(profilerCommits).toBe(0);

      // Finish stream: badge disappears
      await act(() => {
        useStreamStore.getState().finishStream('conv-0');
      });
      expect(host.querySelectorAll('.rail-stream')).toHaveLength(0);
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });

  it('virtualizes search title matches and preserves inline rename focus restoration in RTL and LTR', async () => {
    const conversations = makeConversations(300);
    useChatStore.setState({
      conversations,
      activeConversationId: 'conv-0',
      showArchived: false,
      searchQuery: '',
      searchHits: [],
      isSearching: false,
    });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    try {
      await act(() => {
        root.render(<Sidebar />);
      });

      // Inline rename focus restoration to #fyby-rename-conv-0
      const renameBtn = host.querySelector<HTMLButtonElement>('#fyby-rename-conv-0');
      expect(renameBtn).not.toBeNull();
      await act(() => {
        renameBtn?.click();
      });

      const renameInput = host.querySelector<HTMLInputElement>('.rail-rename input');
      expect(renameInput).not.toBeNull();
      expect(document.activeElement).toBe(renameInput);

      // Escape cancels rename and restores focus to #fyby-rename-conv-0
      await act(() => {
        renameInput?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      });
      expect(host.querySelector('.rail-rename')).toBeNull();
      expect(document.activeElement?.id).toBe('fyby-rename-conv-0');

      // Search filtering in LTR (English) virtualizes 150 title matches
      await act(() => {
        useSettingsStore.setState({ locale: 'en', numerals: 'latin' });
        useChatStore.setState({ searchQuery: 'Conversation' });
      });

      const searchRows = host.querySelectorAll('.rail-history-row');
      expect(searchRows.length).toBeGreaterThan(0);
      expect(searchRows.length).toBeLessThan(40);
      expect(host.textContent).toContain('150');
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });

  it('keeps the active inline rename row pinned and focused when scrolled past overscan and resets virtual scroll on query change', async () => {
    const conversations = makeConversations(300);
    useChatStore.setState({
      conversations,
      activeConversationId: 'conv-0',
      showArchived: false,
      searchQuery: '',
      searchHits: [],
      isSearching: false,
    });

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    try {
      await act(() => {
        root.render(<Sidebar />);
      });

      const historyEl = host.querySelector<HTMLElement>('.rail-history');
      expect(historyEl).not.toBeNull();
      // Mock scrollTo so virtualizer.scrollToOffset(0) updates scrollTop in jsdom
      if (historyEl) {
        historyEl.scrollTo = ((arg1: ScrollToOptions | number, arg2?: number) => {
          if (typeof arg1 === 'object' && arg1 !== null) {
            historyEl.scrollTop = arg1.top ?? 0;
          } else {
            historyEl.scrollTop = arg2 ?? 0;
          }
        }) as typeof historyEl.scrollTo;
      }

      // Start inline rename on conv-0
      const renameBtn = host.querySelector<HTMLButtonElement>('#fyby-rename-conv-0');
      expect(renameBtn).not.toBeNull();
      await act(() => {
        renameBtn?.click();
      });

      const renameInput = host.querySelector<HTMLInputElement>('.rail-rename input');
      expect(renameInput).not.toBeNull();
      expect(document.activeElement).toBe(renameInput);

      // Scroll far past overscan window (3000px down, ~70+ rows away)
      await act(() => {
        if (historyEl) {
          historyEl.scrollTop = 3000;
          historyEl.dispatchEvent(new Event('scroll'));
        }
      });

      // Other top rows (e.g. conv-1) unmounted, while renaming row conv-0 stays pinned & focused!
      expect(host.querySelector('[data-conversation-id="conv-1"]')).toBeNull();
      const pinnedInput = host.querySelector<HTMLInputElement>(
        '[data-conversation-id="conv-0"] .rail-rename input',
      );
      expect(pinnedInput).toBe(renameInput);
      expect(document.activeElement).toBe(renameInput);

      // Escape still cancels rename cleanly while scrolled down
      await act(() => {
        pinnedInput?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      });
      expect(host.querySelector('.rail-rename')).toBeNull();
      // Once rename finishes, conv-0 is no longer pinned outside the viewport
      expect(host.querySelector('[data-conversation-id="conv-0"]')).toBeNull();

      // Changing query calls virtualizer.scrollToOffset(0), snapping both scrollTop and rendered slice back to top
      await act(() => {
        useChatStore.setState({ searchQuery: 'Conversation' });
      });
      expect(historyEl?.scrollTop).toBe(0);
      expect(host.querySelectorAll('.rail-history-row').length).toBeGreaterThan(0);
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });
});
