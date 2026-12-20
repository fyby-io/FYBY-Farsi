import { useVirtualizer } from '@tanstack/react-virtual';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { ChevronIcon, CloseIcon, RefreshIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import type { Message } from '@/lib/types';
import { useChatStore } from '@/stores/chatStore';
import { useSettingsStore } from '@/stores/settingsStore';
import {
  selectActiveStreamMessageId,
  selectIsConversationStreaming,
  useStreamStore,
} from '@/stores/streamStore';

import './transcript.css';
import { MessageBubble } from './MessageBubble';

interface MessageTimelineProps {
  conversationId: string;
  messages: Message[];
}

export function MessageTimeline({ conversationId, messages }: MessageTimelineProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const extentRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const isProgrammaticScrollRef = useRef(false);
  const programmaticTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const userScrollIntentUntilRef = useRef(0);
  const touchY = useRef(0);
  const streamingObserverRef = useRef<ResizeObserver | null>(null);
  const observedStreamingRowRef = useRef<HTMLElement | null>(null);

  const [showJumpToBottom, setShowJumpToBottom] = useState(false);

  const locale = useSettingsStore((s) => s.locale);
  const autoScroll = useSettingsStore((s) => s.autoScroll);
  const dict = getDict(locale);

  const highlightedMessageId = useChatStore((s) => s.highlightedMessageId);
  const convError = useChatStore((s) => s.errorByConv[conversationId] ?? null);
  const retryFailedTurn = useChatStore((s) => s.retryFailedTurn);
  const clearConversationError = useChatStore((s) => s.clearConversationError);

  // Narrow selectors: ONLY re-renders when streaming starts/stops or active message ID changes — NEVER per token!
  const isStreaming = useStreamStore(selectIsConversationStreaming(conversationId));
  const activeStreamMessageId = useStreamStore(selectActiveStreamMessageId(conversationId));

  const autoScrollRef = useRef(autoScroll);
  autoScrollRef.current = autoScroll;

  const virtualizer = useVirtualizer({
    count: messages.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 190,
    overscan: 6,
    anchorTo: 'end',
    followOnAppend: autoScroll,
    scrollEndThreshold: 2,
    paddingStart: 18,
    paddingEnd: 26,
    getItemKey: (index) => messages[index]?.id ?? index,
  });

  // Prevent scroll jumps when unmeasured items above the viewport or async Shiki blocks resize
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = (item, _delta, instance) =>
    item.start < (instance.scrollOffset ?? 0);

  const markProgrammaticScroll = useCallback((durationMs = 160) => {
    isProgrammaticScrollRef.current = true;
    if (programmaticTimerRef.current !== null) {
      clearTimeout(programmaticTimerRef.current);
    }
    programmaticTimerRef.current = setTimeout(() => {
      isProgrammaticScrollRef.current = false;
      programmaticTimerRef.current = null;
    }, durationMs);
  }, []);

  const markUserScrollIntent = useCallback(() => {
    userScrollIntentUntilRef.current = Date.now() + 450;
    isProgrammaticScrollRef.current = false;
  }, []);

  const followBottom = useCallback(() => {
    const viewport = scrollRef.current;
    if (!viewport) return;
    const distanceFromBottom = viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop;
    if (autoScrollRef.current && stickToBottomRef.current && distanceFromBottom > 2) {
      markProgrammaticScroll(120);
      virtualizer.scrollToEnd();
    }
  }, [markProgrammaticScroll, virtualizer]);

  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const hasUserIntent = Date.now() <= userScrollIntentUntilRef.current;

    // Never detach stickiness from programmatic frames or measurement adjustments
    if (distanceFromBottom <= 2) {
      stickToBottomRef.current = true;
    } else if (!isProgrammaticScrollRef.current && (hasUserIntent || el.matches(':active'))) {
      stickToBottomRef.current = false;
    }

    const shouldShow = !stickToBottomRef.current && distanceFromBottom > 2;
    setShowJumpToBottom((prev) => (prev === shouldShow ? prev : shouldShow));
  }, []);

  const scrollToBottom = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    stickToBottomRef.current = true;
    userScrollIntentUntilRef.current = 0;
    setShowJumpToBottom(false);
    // Keep programmatic guard active across smooth-scroll frames so onScroll never resets stickToBottomRef
    markProgrammaticScroll(550);
    virtualizer.scrollToEnd({
      behavior: window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
    });
  }, [markProgrammaticScroll, virtualizer]);

  // Follow late layout, async Markdown/Shiki, font and viewport changes while pinned to bottom
  // biome-ignore lint/correctness/useExhaustiveDependencies: conversationId intentionally re-pins scroll on conversation switch
  useLayoutEffect(() => {
    const viewport = scrollRef.current;
    const extent = extentRef.current;
    if (!viewport || !extent) return;

    if (!highlightedMessageId) {
      stickToBottomRef.current = true;
      setShowJumpToBottom(false);
      if (autoScrollRef.current) {
        markProgrammaticScroll(120);
        virtualizer.scrollToEnd();
      }
    }

    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(followBottom);
    observer.observe(extent);
    observer.observe(viewport);
    return () => observer.disconnect();
  }, [conversationId, followBottom, highlightedMessageId, markProgrammaticScroll, virtualizer]);

  // Jump directly to & center-align highlighted search hit message
  useEffect(() => {
    if (!highlightedMessageId) return;
    const targetIndex = messages.findIndex((m) => m.id === highlightedMessageId);
    if (targetIndex < 0) return;

    stickToBottomRef.current = false;
    markProgrammaticScroll(300);
    try {
      virtualizer.scrollToIndex(targetIndex, { align: 'center' });
    } catch {
      // ignore if scroll element isn't measured yet in headless/jsdom
    }
  }, [highlightedMessageId, markProgrammaticScroll, messages, virtualizer]);

  // Zero-re-render ResizeObserver observing dynamically mounted streaming row
  // biome-ignore lint/correctness/useExhaustiveDependencies: activeStreamMessageId intentionally re-binds observer when streaming target changes
  useEffect(() => {
    if (!isStreaming) {
      streamingObserverRef.current?.disconnect();
      streamingObserverRef.current = null;
      return;
    }

    followBottom();

    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(followBottom);
    streamingObserverRef.current = observer;

    if (observedStreamingRowRef.current) {
      observer.observe(observedStreamingRowRef.current);
    }

    return () => {
      observer.disconnect();
      if (streamingObserverRef.current === observer) {
        streamingObserverRef.current = null;
      }
    };
  }, [isStreaming, activeStreamMessageId, followBottom]);

  // Callback ref attaching both virtualizer measurement and streaming ResizeObserver without effect races
  const bindStreamingRowRef = useCallback(
    (node: HTMLDivElement | null) => {
      virtualizer.measureElement(node);
      const prev = observedStreamingRowRef.current;
      if (prev && prev !== node) {
        streamingObserverRef.current?.unobserve(prev);
      }
      observedStreamingRowRef.current = node;
      if (node) {
        streamingObserverRef.current?.observe(node);
      }
    },
    [virtualizer],
  );

  // Clean up programmatic timer on unmount
  useEffect(() => {
    return () => {
      if (programmaticTimerRef.current !== null) {
        clearTimeout(programmaticTimerRef.current);
      }
    };
  }, []);

  // Show standalone inline error card when the failed turn has no preserved assistant bubble
  const showStandaloneErrorBanner = Boolean(
    convError &&
      (!convError.failedMessageId || !messages.some((m) => m.id === convError.failedMessageId)),
  );

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      {/* biome-ignore lint/a11y/noStaticElementInteractions: scrollable transcript container tracks user scroll intent */}
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        onWheel={(e) => {
          if (e.deltaY < 0 && e.currentTarget.scrollTop > 0) {
            stickToBottomRef.current = false;
          }
          markUserScrollIntent();
        }}
        onTouchStart={(e) => {
          touchY.current = e.touches[0].clientY;
        }}
        onTouchMove={(e) => {
          const y = e.touches[0].clientY;
          if (y > touchY.current && e.currentTarget.scrollTop > 0) {
            stickToBottomRef.current = false;
          }
          touchY.current = y;
          markUserScrollIntent();
        }}
        onKeyDown={(e) => {
          if (
            e.currentTarget.scrollTop > 0 &&
            (['ArrowUp', 'PageUp', 'Home'].includes(e.key) || (e.key === ' ' && e.shiftKey))
          ) {
            stickToBottomRef.current = false;
            markUserScrollIntent();
          }
        }}
        onPointerDown={(e) => {
          // Clicking scrollbar track or dragging thumb counts as explicit user scroll intent
          const el = scrollRef.current;
          if (!el) return;
          const rect = el.getBoundingClientRect();
          const nearEdge = e.clientX >= rect.right - 20 || e.clientX <= rect.left + 20;
          if (nearEdge) markUserScrollIntent();
        }}
        className="transcript-scroll fyby-no-scroll-anchor"
        style={{ paddingBlock: 0, overflowAnchor: 'none' }}
      >
        <div
          ref={extentRef}
          className="relative mx-auto w-full"
          style={{ height: virtualizer.getTotalSize() }}
        >
          {virtualizer.getVirtualItems().map((vRow) => {
            const msg = messages[vRow.index];
            if (!msg) return null;
            const isStreamingRow = isStreaming && activeStreamMessageId === msg.id;
            const isHighlighted = highlightedMessageId === msg.id;

            return (
              <div
                key={vRow.key}
                data-index={vRow.index}
                data-streaming-row={isStreamingRow ? 'true' : undefined}
                ref={isStreamingRow ? bindStreamingRowRef : virtualizer.measureElement}
                style={{
                  position: 'absolute',
                  insetBlockStart: 0,
                  insetInlineStart: 0,
                  width: '100%',
                  transform: `translateY(${vRow.start}px)`,
                }}
              >
                <MessageBubble message={msg} isHighlighted={isHighlighted} />
              </div>
            );
          })}
        </div>

        {/* Inline Error & 1-Click Retry Banner for Failed Turns without a Preserved Assistant Bubble */}
        {showStandaloneErrorBanner && convError && (
          <div
            role="alert"
            data-inline-error-banner=""
            className="mx-auto mt-2 max-w-3xl px-2 sm:px-4"
          >
            <div className="fyby-danger-card wool-host relative flex flex-wrap items-start justify-between gap-3 rounded-2xl border border-ruby-bright/65 p-4 text-xs">
              <WoolSurface />
              <div className="relative min-w-0 flex-1 space-y-1">
                <p dir="auto" className="font-semibold text-ink-primary">
                  {locale === 'fa'
                    ? convError.error.messageFa
                    : convError.error.message || convError.error.messageFa}
                </p>
                {(locale === 'fa'
                  ? convError.error.suggestionFa
                  : convError.error.suggestionEn || convError.error.suggestionFa) && (
                  <p dir="auto" className="text-ui-11 leading-5 text-ink-secondary">
                    {locale === 'fa'
                      ? convError.error.suggestionFa
                      : convError.error.suggestionEn || convError.error.suggestionFa}
                  </p>
                )}
              </div>
              <div className="relative flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => void retryFailedTurn(conversationId)}
                  className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
                >
                  <RefreshIcon size={13} />
                  <span>{dict.retry}</span>
                </button>
                <button
                  type="button"
                  onClick={() => clearConversationError(conversationId)}
                  aria-label={dict.close}
                  className="fyby-ghost-btn inline-flex h-7 w-7 items-center justify-center rounded-lg text-ink-secondary"
                >
                  <CloseIcon size={13} />
                </button>
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Floating Scroll-to-Latest Pill */}
      {showJumpToBottom && (
        <div className="pointer-events-none absolute inset-x-0 bottom-3 z-20 flex justify-center">
          <button
            id="fyby-jump-to-latest-btn"
            type="button"
            onClick={scrollToBottom}
            aria-label={
              isStreaming
                ? `${dict.jumpToLatest} — ${dict.streamingBelow}`
                : locale === 'fa'
                  ? 'پرش به آخرین پیام'
                  : 'Jump to latest message'
            }
            className="jump-latest wool-host fyby-enter pointer-events-auto relative inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium text-ink-primary"
          >
            <WoolSurface />
            {isStreaming && (
              <span
                className="fb-stream-dot h-2 w-2 shrink-0 rounded-full bg-turquoise-bright"
                aria-hidden="true"
              />
            )}
            <ChevronIcon size={13} direction="next" className="rotate-90" />
            <span>{isStreaming ? dict.streamingBelow : dict.jumpToLatest}</span>
          </button>
        </div>
      )}
    </div>
  );
}
