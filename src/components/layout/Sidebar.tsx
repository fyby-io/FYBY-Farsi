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
import { getDict } from '@/lib/i18n';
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
import { selectIsConversationStreaming, useStreamStore } from '@/stores/streamStore';
import { useTtsStore } from '@/stores/ttsStore';

import './Sidebar.css';
import './sidebar-motion.css';

const GROUP_ORDER: DateGroupKey[] = ['today', 'yesterday', 'last7Days', 'last30Days', 'older'];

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
  conversationId,
  streamingTitle,
}: {
  conversationId: string;
  streamingTitle: string;
}) {
  const isStreaming = useStreamStore(selectIsConversationStreaming(conversationId));
  if (!isStreaming) return null;
  return (
    <span className="rail-stream" role="status" aria-label={streamingTitle} title={streamingTitle}>
      <PackUiIcon name="streaming" size={14} />
    </span>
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

  const [compact, setCompact] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const desktopOpen = useRef(sidebarOpen);
  const drawerRef = useRef<HTMLDialogElement>(null);
  const railRef = useRef<HTMLElement>(null);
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

  if (!sidebarOpen && !retained) return null;

  const closeDrawer = () => {
    if (compact) useSettingsStore.setState({ sidebarOpen: false });
  };
  const showError = (reason: unknown) => {
    const error = extractErrorPayload(reason);
    notify({
      message: fa ? error.messageFa : error.message,
      tone: 'error',
      category: 'system',
    });
  };
  const openChat = (id: string) => {
    closeDrawer();
    void selectConversation(id).catch(showError);
    if (searchQuery) void setSearchQuery('');
  };
  const openSearchHit = (hit: SearchHit) => {
    closeDrawer();
    void selectSearchHit(hit).catch(showError);
    void setSearchQuery('');
  };
  const finishRename = async (conv: Conversation) => {
    const title = renameDraft.trim();
    try {
      if (title && title !== conv.title) await renameConversation(conv.id, title);
      setRenamingId(null);
    } catch (reason) {
      showError(reason);
    }
  };
  const handleDeleteClick = (conv: Conversation) => {
    if (confirmBeforeDelete) {
      requestConfirm({
        title: dict.deleteChatConfirmTitle,
        description: fa
          ? `آیا مطمئن هستید که می‌خواهید گفت‌وگوی «${conv.title}» و تمام پیام‌های آن را حذف کنید؟`
          : `Are you sure you want to permanently delete “${conv.title}” and all its messages?`,
        confirmLabel: dict.delete,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => deleteConversation(conv.id, { immediate: true }),
      });
    } else {
      softDeleteConversation(conv.id);
    }
  };

  const hitConvIds = new Set(searchHits.map((hit) => hit.conversationId));
  const titleMatches = query
    ? conversations.filter(
        (conv) =>
          !hitConvIds.has(conv.id) &&
          normalizePersianInput(conv.title).toLocaleLowerCase().includes(query),
      )
    : [];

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

  const historyRow = (conv: Conversation) => {
    const active = conv.id === activeId;
    const editId = `fyby-rename-${conv.id}`;
    return (
      <li
        key={conv.id}
        className="rail-history-row fine-stitch"
        data-conversation-id={conv.id}
        data-conv-id={conv.id}
        data-active={active ? 'true' : undefined}
        data-pinned={conv.pinned ? 'true' : undefined}
        data-archived={conv.archived ? 'true' : undefined}
      >
        {renamingId === conv.id ? (
          <form
            className="rail-rename"
            onSubmit={(event) => {
              event.preventDefault();
              void finishRename(conv);
            }}
          >
            <input
              ref={renameInputRef}
              type="text"
              dir="auto"
              value={renameDraft}
              aria-label={dict.renameChat}
              onFocus={(event) => event.target.select()}
              onChange={(event) => setRenameDraft(event.target.value)}
              onKeyDown={(event) => {
                if (isImeComposing(event)) {
                  if (event.key === 'Enter') event.preventDefault();
                  return;
                }
                if (event.key === 'Escape') {
                  event.preventDefault();
                  event.stopPropagation();
                  setRenamingId(null);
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
              onClick={() => setRenamingId(null)}
            >
              <PackUiIcon name="close" size={15} />
            </button>
          </form>
        ) : (
          <>
            <button
              type="button"
              aria-current={active ? 'page' : undefined}
              className="rail-thread"
              title={conv.title}
              onClick={() => openChat(conv.id)}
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
              <ConversationStreamingBadge
                conversationId={conv.id}
                streamingTitle={dict.streamingStatus}
              />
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
                  void togglePinConversation(conv.id).catch(showError);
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
                  void toggleArchiveConversation(conv.id).catch(showError);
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
                  void exportConversationMarkdown(conv.id).catch(showError);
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
                  renameTrigger.current = editId;
                  setRenamingId(conv.id);
                  setRenameDraft(conv.title);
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
                  handleDeleteClick(conv);
                }}
              >
                <PackUiIcon name="trash" size={15} />
              </button>
            </div>
          </>
        )}
      </li>
    );
  };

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
          {query ? (
            <>
              {titleMatches.length > 0 && <ul>{titleMatches.map(historyRow)}</ul>}
              {searchHits.length > 0 && (
                <ul>
                  {searchHits.map((hit) => (
                    <li key={hit.messageId}>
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
                  ))}
                </ul>
              )}
              {titleMatches.length === 0 && searchHits.length === 0 && (
                <p className="rail-empty" role="status">
                  {isSearching ? dict.searching : dict.searchNoResults}
                </p>
              )}
            </>
          ) : hasVisibleConversations ? (
            <>
              {pinnedConversations.length > 0 && (
                <div className="rail-history-group" data-section="pinned">
                  <h2 className="flex items-center gap-1.5">
                    <PackUiIcon name="pin" size={11} />
                    <span>{dict.pinnedSection}</span>
                  </h2>
                  <ul>{pinnedConversations.map(historyRow)}</ul>
                </div>
              )}
              {groups.map((group) => (
                <div className="rail-history-group" key={group.key}>
                  <h2>{group.label}</h2>
                  <ul>{group.items.map(historyRow)}</ul>
                </div>
              ))}
            </>
          ) : (
            <p className="rail-empty">
              {showArchived
                ? dict.noArchivedChats
                : fa
                  ? 'هنوز گفت‌وگویی ندارید'
                  : 'No conversations yet'}
            </p>
          )}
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
