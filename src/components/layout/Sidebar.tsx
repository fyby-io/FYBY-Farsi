import { defaultRangeExtractor, useVirtualizer, type Virtualizer } from '@tanstack/react-virtual';
import {
  memo,
  type ReactNode,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';

import { wrapDialogFocus } from '@/components/dialogs/wrapDialogFocus';
import { PackArtwork, PackUiIcon, type UiIconName } from '@/components/icons/PersianIcons';
import { MetalRule } from '@/components/materials/MetalRule';
import { TrayInlay, TraySurface } from '@/components/materials/TraySurface';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { type Dictionary, getDict } from '@/lib/i18n';
import { type DateGroupKey, getDateGroupKey, getDateGroupLabel } from '@/lib/jalali';
import { formatDigits, normalizePersianInput } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { extractErrorPayload } from '@/lib/tauri';
import type { Conversation, SearchHit } from '@/lib/types';
import { useChatStore } from '@/stores/chatStore';
import { useImageGenStore } from '@/stores/imageGenStore';
import { useModelStore } from '@/stores/modelStore';
import { notify } from '@/stores/notificationStore';
import { type ActiveModal, useSettingsStore } from '@/stores/settingsStore';
import { selectStreamingConversationIds, useStreamStore } from '@/stores/streamStore';
import { useTtsStore } from '@/stores/ttsStore';

import './Sidebar.css';
import './sidebar-motion.css';

const GROUP_ORDER: DateGroupKey[] = ['today', 'yesterday', 'last7Days', 'last30Days', 'older'];

const HISTORY_ROW_ESTIMATE_PX = 42;
const HISTORY_HEADER_ESTIMATE_PX = 28;
const HISTORY_SPACED_HEADER_ESTIMATE_PX = 46;
const SEARCH_HIT_ESTIMATE_PX = 64;
const SIDEBAR_INITIAL_RECT = { width: 280, height: 480 };

type SidebarVirtualItem =
  | {
      type: 'header';
      key: string;
      label: string;
      isPinned: boolean;
      spaced: boolean;
    }
  | {
      type: 'conversation';
      key: string;
      conversation: Conversation;
    }
  | {
      type: 'search-hit';
      key: string;
      hit: SearchHit;
    };

function observeSidebarScrollRect(
  instance: Virtualizer<HTMLElement, Element>,
  cb: (rect: { width: number; height: number }) => void,
) {
  const element = instance.scrollElement;
  if (!element) return;

  const emit = () => {
    const rect = element.getBoundingClientRect();
    const width = Math.round(rect.width || element.clientWidth);
    const height = Math.round(rect.height || element.clientHeight);
    if (height > 0) {
      cb({ width: width > 0 ? width : SIDEBAR_INITIAL_RECT.width, height });
    } else {
      cb(SIDEBAR_INITIAL_RECT);
    }
  };

  emit();
  if (typeof ResizeObserver === 'undefined') return;
  const observer = new ResizeObserver(emit);
  observer.observe(element);
  return () => observer.disconnect();
}

function highlightSnippetMatches(snippet: string, query: string): ReactNode {
  const normQuery = normalizePersianInput(query).trim().toLowerCase();
  if (!normQuery || !snippet) return snippet;

  const normSnippet = normalizePersianInput(snippet).toLowerCase();
  const terms = Array.from(new Set(normQuery.split(/\s+/).filter((t) => t.length > 0)));
  if (terms.length === 0) return snippet;

  // Find non-overlapping match spans in the Persian-normalized string (1:1 code-unit mapping)
  const ranges: Array<[number, number]> = [];
  for (const term of terms) {
    let from = 0;
    while (from < normSnippet.length) {
      const idx = normSnippet.indexOf(term, from);
      if (idx === -1) break;
      ranges.push([idx, idx + term.length]);
      from = idx + term.length;
    }
  }
  if (ranges.length === 0) return snippet;

  ranges.sort((a, b) => a[0] - b[0] || b[1] - a[1]);
  const merged: Array<[number, number]> = [];
  for (const [start, end] of ranges) {
    const last = merged[merged.length - 1];
    if (last && start <= last[1]) {
      last[1] = Math.max(last[1], end);
    } else {
      merged.push([start, end]);
    }
  }

  const nodes: ReactNode[] = [];
  let cursor = 0;
  merged.forEach(([start, end]) => {
    if (start > cursor) {
      nodes.push(snippet.slice(cursor, start));
    }
    nodes.push(
      <mark
        key={`m-${start}-${end}`}
        className="rounded-sm bg-gold-glow px-0.5 font-semibold text-gold-bright"
      >
        {snippet.slice(start, end)}
      </mark>,
    );
    cursor = end;
  });
  if (cursor < snippet.length) {
    nodes.push(snippet.slice(cursor));
  }
  return nodes;
}

const ConversationStreamingBadge = memo(function ConversationStreamingBadge({
  streamingTitle,
}: {
  streamingTitle: string;
}) {
  return (
    <span className="rail-stream" role="status" aria-label={streamingTitle} title={streamingTitle}>
      <PackUiIcon name="streaming" size={14} />
    </span>
  );
});

interface SidebarConversationRowProps {
  conversation: Conversation;
  index: number;
  offsetTop: number;
  measureElement: (node: HTMLElement | null) => void;
  isActive: boolean;
  isStreaming: boolean;
  isRenaming: boolean;
  renameDraft: string;
  numerals: 'persian' | 'latin';
  dict: Dictionary;
  renameInputRef: (el: HTMLInputElement | null) => void;
  onOpen: (id: string) => void;
  onTogglePin: (id: string) => void;
  onToggleArchive: (id: string) => void;
  onExport: (id: string) => void;
  onStartRename: (conv: Conversation, editId: string) => void;
  onRenameDraftChange: (value: string) => void;
  onFinishRename: (conv: Conversation) => void;
  onCancelRename: () => void;
  onDelete: (conv: Conversation) => void;
}

export const SidebarConversationRow = memo(function SidebarConversationRow({
  conversation: conv,
  index,
  offsetTop,
  measureElement,
  isActive,
  isStreaming,
  isRenaming,
  renameDraft,
  numerals,
  dict,
  renameInputRef,
  onOpen,
  onTogglePin,
  onToggleArchive,
  onExport,
  onStartRename,
  onRenameDraftChange,
  onFinishRename,
  onCancelRename,
  onDelete,
}: SidebarConversationRowProps) {
  const editId = `fyby-rename-${conv.id}`;
  return (
    <li
      ref={measureElement}
      data-index={index}
      className="rail-history-row fine-stitch"
      data-conversation-id={conv.id}
      data-conv-id={conv.id}
      data-active={isActive ? 'true' : undefined}
      data-pinned={conv.pinned ? 'true' : undefined}
      data-archived={conv.archived ? 'true' : undefined}
      style={{
        position: 'absolute',
        insetBlockStart: 0,
        insetInlineStart: 0,
        width: '100%',
        transform: `translateY(${offsetTop}px)`,
      }}
    >
      {isRenaming ? (
        <form
          className="rail-rename"
          onSubmit={(event) => {
            event.preventDefault();
            onFinishRename(conv);
          }}
        >
          <input
            ref={renameInputRef}
            type="text"
            dir="auto"
            value={renameDraft}
            aria-label={dict.renameChat}
            onFocus={(event) => event.target.select()}
            onChange={(event) => onRenameDraftChange(event.target.value)}
            onKeyDown={(event) => {
              if (isImeComposing(event)) {
                if (event.key === 'Enter') event.preventDefault();
                return;
              }
              if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                onCancelRename();
              }
            }}
          />
          <button type="submit" aria-label={dict.save} title={dict.save}>
            <PackUiIcon name="check" size={17} />
          </button>
          <button
            type="button"
            aria-label={dict.cancel}
            title={dict.cancel}
            onClick={onCancelRename}
          >
            <PackUiIcon name="close" size={15} />
          </button>
        </form>
      ) : (
        <>
          <button
            type="button"
            aria-current={isActive ? 'page' : undefined}
            className="rail-thread"
            title={conv.title}
            onClick={() => onOpen(conv.id)}
          >
            {conv.pinned ? (
              <span
                className="inline-flex shrink-0"
                style={{ color: 'var(--rail-accent)' }}
                aria-hidden="true"
              >
                <PackUiIcon name="pin" size={14} />
              </span>
            ) : (
              <PackUiIcon name="conversations" size={19} />
            )}
            <span className="rail-thread-title" dir="auto">
              {conv.title}
            </span>
            {isStreaming && <ConversationStreamingBadge streamingTitle={dict.streamingStatus} />}
          </button>
          {conv.starredCount > 0 && (
            <span className="rail-stars" title={dict.starredForSft}>
              <PackUiIcon name="favorite" size={13} />
              <span className="sr-only">{dict.starredForSft}: </span>
              {formatDigits(conv.starredCount, numerals)}
            </span>
          )}
          <div className="rail-history-actions">
            <button
              type="button"
              className="!min-w-6"
              aria-label={conv.pinned ? dict.unpinChat : dict.pinChat}
              title={conv.pinned ? dict.unpinChat : dict.pinChat}
              onClick={(event) => {
                event.stopPropagation();
                onTogglePin(conv.id);
              }}
            >
              <PackUiIcon name={conv.pinned ? 'pin' : 'pin-outline'} size={15} />
            </button>
            <button
              type="button"
              className="!min-w-6"
              aria-label={conv.archived ? dict.unarchiveChat : dict.archiveChat}
              title={conv.archived ? dict.unarchiveChat : dict.archiveChat}
              onClick={(event) => {
                event.stopPropagation();
                onToggleArchive(conv.id);
              }}
            >
              <PackUiIcon name={conv.archived ? 'archive-restore' : 'archive'} size={15} />
            </button>
            <button
              type="button"
              className="!min-w-6"
              aria-label={dict.exportMarkdown}
              title={dict.exportMarkdown}
              onClick={(event) => {
                event.stopPropagation();
                onExport(conv.id);
              }}
            >
              <PackUiIcon name="export" size={15} />
            </button>
            <button
              id={editId}
              type="button"
              className="!min-w-6"
              aria-label={dict.renameChat}
              title={dict.renameChat}
              onClick={(event) => {
                event.stopPropagation();
                onStartRename(conv, editId);
              }}
            >
              <PackUiIcon name="edit" size={15} />
            </button>
            <button
              type="button"
              className="!min-w-6"
              aria-label={dict.deleteChat}
              title={dict.deleteChat}
              onClick={(event) => {
                event.stopPropagation();
                onDelete(conv);
              }}
            >
              <PackUiIcon name="trash" size={15} />
            </button>
          </div>
        </>
      )}
    </li>
  );
});

export function Sidebar() {
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const sidebarOpen = useSettingsStore((s) => s.sidebarOpen);
  const plain = useSettingsStore((s) => s.theme === 'plain');
  const { tray, pile } = useSettingsStore((s) => s.materials);
  const activeModal = useSettingsStore((s) => s.activeModal);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);

  const conversations = useChatStore((s) => s.conversations);
  const activeId = useChatStore((s) => s.activeConversationId);
  const showArchived = useChatStore((s) => s.showArchived);
  const createNewChat = useChatStore((s) => s.createNewChat);
  const selectConversation = useChatStore((s) => s.selectConversation);
  const selectSearchHit = useChatStore((s) => s.selectSearchHit);
  const renameConversation = useChatStore((s) => s.renameConversation);
  const togglePinConversation = useChatStore((s) => s.togglePinConversation);
  const toggleArchiveConversation = useChatStore((s) => s.toggleArchiveConversation);
  const setShowArchived = useChatStore((s) => s.setShowArchived);
  const exportConversationMarkdown = useChatStore((s) => s.exportConversationMarkdown);
  const deleteConversation = useChatStore((s) => s.deleteConversation);
  const softDeleteConversation = useChatStore((s) => s.softDeleteConversation);
  const searchQuery = useChatStore((s) => s.searchQuery);
  const searchHits = useChatStore((s) => s.searchHits);
  const isSearching = useChatStore((s) => s.isSearching);
  const setSearchQuery = useChatStore((s) => s.setSearchQuery);

  const sidecar = useModelStore((s) => s.sidecar);
  const ttsPlaying = useTtsStore((s) => s.playback.isPlaying);
  const imageGenerating = useImageGenStore((s) => s.isGenerating);
  const streamingIds = useStreamStore(selectStreamingConversationIds);

  const [compact, setCompact] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const desktopOpen = useRef(sidebarOpen);
  const drawerRef = useRef<HTMLDialogElement>(null);
  const railRef = useRef<HTMLElement>(null);
  const historyScrollRef = useRef<HTMLElement>(null);
  const railAnimation = useRef<Animation | null>(null);
  const previous = useRef({ compact, open: sidebarOpen });
  const [retained, setRetained] = useState(sidebarOpen);
  const searchRef = useRef<HTMLInputElement>(null);
  const backdropPressed = useRef(false);
  const renameTrigger = useRef<string | null>(null);
  const renameInputRef = useCallback((el: HTMLInputElement | null) => {
    el?.focus();
  }, []);

  const fa = locale === 'fa';
  const dict = getDict(locale);
  const query = normalizePersianInput(searchQuery.trim()).toLocaleLowerCase();

  const compactRef = useRef(compact);
  compactRef.current = compact;
  const renameDraftRef = useRef(renameDraft);
  renameDraftRef.current = renameDraft;
  const faRef = useRef(fa);
  faRef.current = fa;
  const dictRef = useRef(dict);
  dictRef.current = dict;
  const confirmBeforeDeleteRef = useRef(confirmBeforeDelete);
  confirmBeforeDeleteRef.current = confirmBeforeDelete;

  useLayoutEffect(() => {
    const media = window.matchMedia?.(
      '(width < 60rem), (max-height: 560px) and (max-width: 1024px)',
    );
    if (!media) return;
    setCompact(media.matches);
    if (media.matches) useSettingsStore.setState({ sidebarOpen: false });
    const change = (event: MediaQueryListEvent) => {
      if (event.matches) {
        desktopOpen.current = useSettingsStore.getState().sidebarOpen;
        if (railRef.current?.contains(document.activeElement)) {
          document
            .querySelector<HTMLElement>('.topbar-tool[aria-expanded]')
            ?.focus({ preventScroll: true });
        }
      } else if (drawerRef.current?.open) {
        drawerRef.current.close();
      }
      setCompact(event.matches);
      useSettingsStore.setState({
        sidebarOpen: !event.matches && desktopOpen.current,
      });
    };
    media.addEventListener('change', change);
    return () => media.removeEventListener('change', change);
  }, []);

  useLayoutEffect(() => {
    const was = previous.current;
    previous.current = { compact, open: sidebarOpen };
    const rail = railRef.current;
    const drawer = drawerRef.current;
    const preference = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    const changed = was.compact === compact && was.open !== sidebarOpen;
    let current = true;

    if (compact && drawer) {
      if (sidebarOpen && !drawer.open) drawer.showModal();
      if (!sidebarOpen && drawer.open) drawer.close();
    }

    const settle = () => {
      // Leave the closed endpoint painted until React removes the rail.
      if (sidebarOpen || railAnimation.current?.playState !== 'finished') {
        railAnimation.current?.cancel();
      }
      railAnimation.current = null;
      setRetained(sidebarOpen);
    };
    if (!changed || !rail || !preference || preference.matches || !rail.animate) {
      settle();
      return;
    }

    if (sidebarOpen) setRetained(true);
    let pending: Animation[];
    if (compact && drawer) {
      // close() restores native focus immediately. CSS keeps the dismissing
      // shell in the top layer for the discrete display/overlay transition.
      getComputedStyle(drawer).translate;
      pending = drawer.getAnimations();
    } else {
      const css = getComputedStyle(rail);
      const ongoing = railAnimation.current;
      const interrupted = ongoing && (ongoing.playState === 'running' || ongoing.pending);
      const sampled = {
        translate: css.translate,
        opacity: css.opacity,
        marginInlineEnd: css.marginInlineEnd,
      };
      ongoing?.cancel();
      const width = rail.getBoundingClientRect().width;
      const startMargin = parseFloat(css.marginInlineStart) || 0;
      const gap = parseFloat(getComputedStyle(rail.parentElement!).columnGap) || 0;
      const direction = css.direction === 'rtl' ? 1 : -1;
      const distance = width + startMargin + gap;
      const open = {
        translate: '0px',
        opacity: '1',
        marginInlineEnd: css.marginInlineEnd,
      };
      const closed = {
        translate: `${direction * distance}px`,
        opacity: '0',
        marginInlineEnd: `${-distance}px`,
      };
      const from = interrupted ? sampled : sidebarOpen ? closed : open;
      const to = sidebarOpen ? open : closed;
      const remaining = Math.min(
        1,
        Math.abs(parseFloat(to.marginInlineEnd) - parseFloat(from.marginInlineEnd)) /
          Math.max(1, distance),
      );
      const motion = rail.animate([from, to], {
        duration: Math.max(40, (sidebarOpen ? 300 : 240) * Math.sqrt(remaining)),
        easing: sidebarOpen ? 'cubic-bezier(.19,.83,.23,1)' : 'cubic-bezier(.42,0,.22,1)',
        fill: 'both',
      });
      railAnimation.current = motion;
      pending = [motion];
    }
    void Promise.allSettled(pending.map((animation) => animation.finished)).then(() => {
      if (current) settle();
    });
    const reduce = () => {
      if (preference.matches) settle();
    };
    preference.addEventListener('change', reduce);
    return () => {
      current = false;
      preference.removeEventListener('change', reduce);
    };
  }, [compact, sidebarOpen]);

  useLayoutEffect(() => () => railAnimation.current?.cancel(), []);

  useLayoutEffect(() => {
    if (renamingId !== null || !renameTrigger.current) return;
    document.getElementById(renameTrigger.current)?.focus({ preventScroll: true });
    renameTrigger.current = null;
  }, [renamingId]);

  const { activeCount, archivedCount } = useMemo(() => {
    let active = 0;
    let archived = 0;
    for (const c of conversations) {
      if (c.archived) archived += 1;
      else active += 1;
    }
    return { activeCount: active, archivedCount: archived };
  }, [conversations]);

  const { pinnedConversations, groups } = useMemo(() => {
    const visible = conversations.filter((c) => (showArchived ? c.archived : !c.archived));
    const pinned: Conversation[] = [];
    const buckets = new Map<DateGroupKey, Conversation[]>();
    const now = new Date();
    for (const conv of visible) {
      if (conv.pinned) {
        pinned.push(conv);
        continue;
      }
      const group = getDateGroupKey(conv.updatedAt, now);
      const items = buckets.get(group);
      if (items) items.push(conv);
      else buckets.set(group, [conv]);
    }
    const dated = GROUP_ORDER.filter((key) => buckets.has(key)).map((key) => ({
      key,
      label: getDateGroupLabel(key, locale, numerals),
      items: buckets.get(key)!,
    }));
    return { pinnedConversations: pinned, groups: dated };
  }, [conversations, locale, numerals, showArchived]);

  const titleMatches = useMemo(() => {
    if (!query) return [];
    const hitConvIds = new Set(searchHits.map((hit) => hit.conversationId));
    return conversations.filter(
      (conv) =>
        !hitConvIds.has(conv.id) &&
        normalizePersianInput(conv.title).toLocaleLowerCase().includes(query),
    );
  }, [conversations, query, searchHits]);

  const historyItems = useMemo<SidebarVirtualItem[]>(() => {
    const items: SidebarVirtualItem[] = [];
    if (pinnedConversations.length > 0) {
      items.push({
        type: 'header',
        key: 'header-pinned',
        label: dict.pinnedSection,
        isPinned: true,
        spaced: false,
      });
      for (const conv of pinnedConversations) {
        items.push({ type: 'conversation', key: conv.id, conversation: conv });
      }
    }
    for (const group of groups) {
      items.push({
        type: 'header',
        key: `header-${group.key}`,
        label: group.label,
        isPinned: false,
        spaced: items.length > 0,
      });
      for (const conv of group.items) {
        items.push({ type: 'conversation', key: conv.id, conversation: conv });
      }
    }
    return items;
  }, [dict.pinnedSection, groups, pinnedConversations]);

  const virtualItems = useMemo<SidebarVirtualItem[]>(() => {
    if (!query) return historyItems;
    const items: SidebarVirtualItem[] = [];
    for (const conv of titleMatches) {
      items.push({ type: 'conversation', key: conv.id, conversation: conv });
    }
    for (const hit of searchHits) {
      items.push({ type: 'search-hit', key: `hit-${hit.messageId}`, hit });
    }
    return items;
  }, [historyItems, query, searchHits, titleMatches]);

  const isSidebarMounted = sidebarOpen || retained;

  const renamingIndex = useMemo(() => {
    if (!renamingId) return -1;
    return virtualItems.findIndex(
      (item) => item.type === 'conversation' && item.conversation.id === renamingId,
    );
  }, [renamingId, virtualItems]);

  useLayoutEffect(() => {
    if (renamingId && renamingIndex === -1) {
      setRenamingId(null);
    }
  }, [renamingId, renamingIndex]);

  const virtualizer = useVirtualizer({
    count: isSidebarMounted ? virtualItems.length : 0,
    getScrollElement: () => historyScrollRef.current,
    estimateSize: (index) => {
      const item = virtualItems[index];
      if (!item) return HISTORY_ROW_ESTIMATE_PX;
      if (item.type === 'header') {
        return item.spaced ? HISTORY_SPACED_HEADER_ESTIMATE_PX : HISTORY_HEADER_ESTIMATE_PX;
      }
      if (item.type === 'search-hit') return SEARCH_HIT_ESTIMATE_PX;
      return HISTORY_ROW_ESTIMATE_PX;
    },
    overscan: 6,
    rangeExtractor: (range) => {
      const next = defaultRangeExtractor(range);
      if (renamingIndex >= 0 && renamingIndex < range.count && !next.includes(renamingIndex)) {
        return [...next, renamingIndex].sort((a, b) => a - b);
      }
      return next;
    },
    getItemKey: (index) => virtualItems[index]?.key ?? index,
    initialRect: SIDEBAR_INITIAL_RECT,
    observeElementRect: observeSidebarScrollRect,
    measureElement: (el, _entry, instance) => {
      const height = el.getBoundingClientRect().height;
      if (height > 0) return height;
      const idx = Number(el.getAttribute('data-index'));
      return Number.isFinite(idx) ? instance.options.estimateSize(idx) : HISTORY_ROW_ESTIMATE_PX;
    },
  });

  // biome-ignore lint/correctness/useExhaustiveDependencies: re-measure scroll viewport when switching between desktop rail and compact drawer
  useLayoutEffect(() => {
    if (sidebarOpen) {
      virtualizer.measure();
    }
  }, [compact, sidebarOpen, virtualizer]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: reset scroll offset when query or archive tab changes
  useLayoutEffect(() => {
    if (historyScrollRef.current) {
      virtualizer.scrollToOffset(0);
    }
  }, [query, showArchived, virtualizer]);

  const measureElement = useCallback(
    (node: HTMLElement | null) => {
      virtualizer.measureElement(node);
    },
    [virtualizer],
  );

  const closeDrawer = useCallback(() => {
    if (compactRef.current) useSettingsStore.setState({ sidebarOpen: false });
  }, []);

  const showError = useCallback((reason: unknown) => {
    const error = extractErrorPayload(reason);
    notify({
      message: faRef.current ? error.messageFa : error.message,
      tone: 'error',
      category: 'system',
    });
  }, []);

  const openChat = useCallback(
    (id: string) => {
      closeDrawer();
      void selectConversation(id).catch(showError);
      if (useChatStore.getState().searchQuery) void setSearchQuery('');
    },
    [closeDrawer, selectConversation, setSearchQuery, showError],
  );

  const openSearchHit = useCallback(
    (hit: SearchHit) => {
      closeDrawer();
      void selectSearchHit(hit).catch(showError);
      void setSearchQuery('');
    },
    [closeDrawer, selectSearchHit, setSearchQuery, showError],
  );

  const handleTogglePin = useCallback(
    (id: string) => {
      void togglePinConversation(id).catch(showError);
    },
    [showError, togglePinConversation],
  );

  const handleToggleArchive = useCallback(
    (id: string) => {
      void toggleArchiveConversation(id).catch(showError);
    },
    [showError, toggleArchiveConversation],
  );

  const handleExportMarkdown = useCallback(
    (id: string) => {
      void exportConversationMarkdown(id).catch(showError);
    },
    [exportConversationMarkdown, showError],
  );

  const handleStartRename = useCallback((conv: Conversation, editId: string) => {
    renameTrigger.current = editId;
    setRenamingId(conv.id);
    setRenameDraft(conv.title);
  }, []);

  const handleCancelRename = useCallback(() => {
    setRenamingId(null);
  }, []);

  const finishRename = useCallback(
    async (conv: Conversation) => {
      const title = renameDraftRef.current.trim();
      try {
        if (title && title !== conv.title) await renameConversation(conv.id, title);
        setRenamingId(null);
      } catch (reason) {
        showError(reason);
      }
    },
    [renameConversation, showError],
  );

  const handleFinishRename = useCallback(
    (conv: Conversation) => {
      void finishRename(conv);
    },
    [finishRename],
  );

  const handleDeleteClick = useCallback(
    (conv: Conversation) => {
      if (confirmBeforeDeleteRef.current) {
        const currentDict = dictRef.current;
        requestConfirm({
          title: currentDict.deleteChatConfirmTitle,
          description: faRef.current
            ? `آیا مطمئن هستید که می‌خواهید گفت‌وگوی «${conv.title}» و تمام پیام‌های آن را حذف کنید؟`
            : `Are you sure you want to permanently delete “${conv.title}” and all its messages?`,
          confirmLabel: currentDict.delete,
          cancelLabel: currentDict.cancel,
          tone: 'danger',
          onConfirm: () => deleteConversation(conv.id, { immediate: true }),
        });
      } else {
        softDeleteConversation(conv.id);
      }
    },
    [deleteConversation, requestConfirm, softDeleteConversation],
  );

  if (!isSidebarMounted) return null;

  const tools: {
    modal: NonNullable<ActiveModal>;
    label: string;
    icon: UiIconName;
    status?: string;
  }[] = [
    {
      modal: 'models',
      label: dict.modelsAndHardware,
      icon: 'models',
      status: sidecar?.running && sidecar.ready ? dict.readyLocal : undefined,
    },
    {
      modal: 'imagegen',
      label: dict.imageStudio,
      icon: 'image-studio',
      status: imageGenerating ? dict.streamingStatus : undefined,
    },
    {
      modal: 'knowledge',
      label: dict.knowledgeBase,
      icon: 'knowledge',
    },
    {
      modal: 'voices',
      label: dict.persianVoice,
      icon: 'voice',
      status: ttsPlaying ? dict.ttsActive : undefined,
    },
    { modal: 'export', label: dict.exportDataset, icon: 'export' },
    { modal: 'settings', label: dict.settings, icon: 'settings' },
  ];

  const hasVisibleConversations = pinnedConversations.length > 0 || groups.length > 0;

  const sidebar = (
    <aside
      ref={railRef}
      inert={!sidebarOpen}
      id="fyby-sidebar"
      className="fyby-sidebar-shell conversation-rail"
      data-tray-finish={plain ? undefined : tray}
      aria-label={fa ? 'گفت‌وگوها و ابزارها' : 'Conversations and tools'}
    >
      {!plain &&
        (tray === 'carpet' ? (
          compact && <WoolSurface pile={pile} live />
        ) : (
          <TraySurface finish={tray} />
        ))}
      <div className="rail-flow">
        <header className="rail-heading">
          {plain ? (
            <PackUiIcon name="app-mark" size={36} />
          ) : (
            <PackArtwork name="app-mark" size={39} framed />
          )}
          <div className="rail-brand">
            <span lang="fa">فای بای</span>
            <bdi dir="ltr">FYBY FARSI</bdi>
          </div>
          {compact && (
            <button
              type="button"
              className="rail-close"
              aria-label={fa ? 'بستن نوار کناری' : 'Close sidebar'}
              onClick={closeDrawer}
            >
              <PackUiIcon name="close" size={18} />
            </button>
          )}
        </header>

        <button
          type="button"
          id="fyby-new-chat-btn"
          className="rail-link rail-new"
          title={`${dict.newChat} (Ctrl+N)`}
          onClick={() => {
            closeDrawer();
            void createNewChat().catch(showError);
          }}
        >
          <PackUiIcon name="new-chat" size={29} />
          <span>{dict.newChat}</span>
        </button>

        {/* biome-ignore lint/a11y/useSemanticElements: keep div role="search" to avoid React/jsdom unrecognized <search> warning */}
        <div role="search" className="rail-search fine-stitch">
          <PackUiIcon name="search" size={22} />
          <input
            ref={searchRef}
            id="fyby-sidebar-search"
            type="search"
            dir={query ? 'auto' : fa ? 'rtl' : 'ltr'}
            value={searchQuery}
            placeholder={dict.searchPlaceholder}
            aria-label={dict.searchPlaceholder}
            onChange={(event) => void setSearchQuery(event.target.value)}
            onKeyDown={(event) => {
              if (isImeComposing(event)) return;
              if (event.key === 'Escape' && searchQuery) {
                event.preventDefault();
                event.stopPropagation();
                void setSearchQuery('');
              }
            }}
          />
          {isSearching ? (
            <>
              <span
                aria-hidden="true"
                title={dict.searching}
                className="fb-stream-dot mx-1.5 h-2 w-2 shrink-0 rounded-full bg-gold-bright"
              />
              <span className="sr-only">{dict.searching}</span>
            </>
          ) : searchQuery ? (
            <button
              type="button"
              aria-label={fa ? 'پاک‌کردن جستجو' : 'Clear search'}
              onClick={() => {
                void setSearchQuery('');
                searchRef.current?.focus();
              }}
            >
              <PackUiIcon name="close" size={14} />
            </button>
          ) : null}
        </div>

        {/* Active / Archived filter toggle (hidden while searching) */}
        {!query ? (
          <div
            role="tablist"
            aria-label={fa ? 'فیلتر گفت‌وگوها' : 'Conversation filter'}
            className="mb-1.5 flex flex-none items-center gap-3 px-1 text-ui-11-5"
          >
            <button
              type="button"
              id="fyby-filter-active-chats"
              role="tab"
              aria-selected={!showArchived}
              data-active={!showArchived ? 'true' : undefined}
              onClick={() => void setShowArchived(false)}
              className="inline-flex items-center gap-1 py-0.5 font-semibold"
              style={{
                color: !showArchived ? 'var(--rail-accent)' : 'var(--rail-muted)',
                textDecoration: !showArchived ? 'underline' : 'none',
                textUnderlineOffset: '0.28em',
              }}
            >
              <span>{dict.activeChatsTab}</span>
              <span className="fyby-tabular-nums text-ui-10-5 opacity-80">
                ({formatDigits(activeCount, numerals)})
              </span>
            </button>
            <button
              type="button"
              id="fyby-filter-archived-chats"
              role="tab"
              aria-selected={showArchived}
              data-active={showArchived ? 'true' : undefined}
              onClick={() => void setShowArchived(true)}
              className="inline-flex items-center gap-1 py-0.5 font-semibold"
              style={{
                color: showArchived ? 'var(--rail-accent)' : 'var(--rail-muted)',
                textDecoration: showArchived ? 'underline' : 'none',
                textUnderlineOffset: '0.28em',
              }}
            >
              <span>{dict.archivedChatsTab}</span>
              <span className="fyby-tabular-nums text-ui-10-5 opacity-80">
                ({formatDigits(archivedCount, numerals)})
              </span>
            </button>
          </div>
        ) : (
          <div
            className="mb-1 flex flex-none items-center justify-between px-1 text-ui-11"
            style={{ color: 'var(--rail-muted)' }}
          >
            <span className="fyby-tabular-nums">
              {isSearching
                ? dict.searching
                : `${formatDigits(searchHits.length + titleMatches.length, numerals)} ${dict.searchMatches}`}
            </span>
          </div>
        )}

        <section
          ref={historyScrollRef}
          className="rail-history"
          aria-label={
            query
              ? fa
                ? 'نتایج جستجو'
                : 'Search results'
              : fa
                ? 'تاریخچهٔ گفت‌وگو'
                : 'Conversation history'
          }
        >
          {virtualItems.length > 0 ? (
            <ul
              style={{
                position: 'relative',
                height: virtualizer.getTotalSize(),
                width: '100%',
              }}
            >
              {virtualizer.getVirtualItems().map((vRow) => {
                const item = virtualItems[vRow.index];
                if (!item) return null;

                if (item.type === 'header') {
                  return (
                    <li
                      key={vRow.key}
                      data-index={vRow.index}
                      ref={measureElement}
                      style={{
                        position: 'absolute',
                        insetBlockStart: 0,
                        insetInlineStart: 0,
                        width: '100%',
                        transform: `translateY(${vRow.start}px)`,
                      }}
                    >
                      <div
                        className="rail-history-group"
                        data-section={item.isPinned ? 'pinned' : undefined}
                        data-spaced={item.spaced ? 'true' : undefined}
                      >
                        {item.isPinned ? (
                          <h2 className="flex items-center gap-1.5">
                            <PackUiIcon name="pin" size={11} />
                            <span>{item.label}</span>
                          </h2>
                        ) : (
                          <h2>{item.label}</h2>
                        )}
                      </div>
                    </li>
                  );
                }

                if (item.type === 'search-hit') {
                  const { hit } = item;
                  return (
                    <li
                      key={vRow.key}
                      data-index={vRow.index}
                      ref={measureElement}
                      style={{
                        position: 'absolute',
                        insetBlockStart: 0,
                        insetInlineStart: 0,
                        width: '100%',
                        transform: `translateY(${vRow.start}px)`,
                      }}
                    >
                      <button
                        type="button"
                        className="rail-result fine-stitch"
                        data-search-hit={hit.messageId}
                        onClick={() => openSearchHit(hit)}
                      >
                        <span dir="auto">
                          {highlightSnippetMatches(hit.conversationTitle, searchQuery)}
                        </span>
                        <small dir="auto" className="bidi-auto">
                          {highlightSnippetMatches(hit.snippet, searchQuery)}
                        </small>
                      </button>
                    </li>
                  );
                }

                const conv = item.conversation;
                const isRenaming = renamingId === conv.id;
                return (
                  <SidebarConversationRow
                    key={vRow.key}
                    conversation={conv}
                    index={vRow.index}
                    offsetTop={vRow.start}
                    measureElement={measureElement}
                    isActive={conv.id === activeId}
                    isStreaming={streamingIds.has(conv.id)}
                    isRenaming={isRenaming}
                    renameDraft={isRenaming ? renameDraft : ''}
                    numerals={numerals}
                    dict={dict}
                    renameInputRef={renameInputRef}
                    onOpen={openChat}
                    onTogglePin={handleTogglePin}
                    onToggleArchive={handleToggleArchive}
                    onExport={handleExportMarkdown}
                    onStartRename={handleStartRename}
                    onRenameDraftChange={setRenameDraft}
                    onFinishRename={handleFinishRename}
                    onCancelRename={handleCancelRename}
                    onDelete={handleDeleteClick}
                  />
                );
              })}
            </ul>
          ) : query ? (
            <p className="rail-empty" role="status">
              {isSearching ? dict.searching : dict.searchNoResults}
            </p>
          ) : !hasVisibleConversations ? (
            <p className="rail-empty">
              {showArchived
                ? dict.noArchivedChats
                : fa
                  ? 'هنوز گفت‌وگویی ندارید'
                  : 'No conversations yet'}
            </p>
          ) : null}
        </section>

        {!plain && (tray === 'carpet' ? <MetalRule /> : <TrayInlay finish={tray} />)}
        <nav className="rail-tools" aria-label={fa ? 'ابزارها و تنظیمات' : 'Tools and settings'}>
          {tools.map((tool) => (
            <button
              type="button"
              key={tool.modal}
              id={`nav-${tool.modal}-btn`}
              className="rail-link"
              aria-description={tool.status}
              aria-haspopup="dialog"
              aria-expanded={activeModal === tool.modal}
              onClick={() => {
                closeDrawer();
                setActiveModal(tool.modal);
              }}
            >
              <PackUiIcon name={tool.icon} size={27} />
              <span>{tool.label}</span>
            </button>
          ))}
        </nav>
      </div>
    </aside>
  );

  if (!compact) return sidebar;

  return (
    <dialog
      ref={drawerRef}
      onKeyDown={wrapDialogFocus}
      className="conversation-drawer"
      aria-label={fa ? 'گفت‌وگوها' : 'Conversations'}
      onCancel={(event) => {
        event.preventDefault();
        closeDrawer();
      }}
      onPointerDown={(event) => {
        backdropPressed.current = event.target === event.currentTarget;
      }}
      onPointerUp={(event) => {
        if (backdropPressed.current && event.target === event.currentTarget) {
          closeDrawer();
        }
        backdropPressed.current = false;
      }}
    >
      {sidebar}
    </dialog>
  );
}
