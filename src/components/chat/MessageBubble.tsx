import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';

import {
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  CopyIcon,
  EditIcon,
  ImageStudioIcon,
  KnowledgeBookIcon,
  NeyWaveIcon,
  PackArtwork,
  RefreshIcon,
  SendIcon,
  StarIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import { formatTimeOnly } from '@/lib/jalali';
import { stripMarkdownToPlainText, stripThinkingTags } from '@/lib/markdown';
import { formatDigits } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import type { Message, MessageAttachment } from '@/lib/types';
import { pinLightboxAttachment, unpinLightboxAttachment, useChatStore } from '@/stores/chatStore';
import { notify } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { selectActiveMessageStream, useStreamStore } from '@/stores/streamStore';
import { useTtsStore } from '@/stores/ttsStore';

import { MarkdownRenderer } from './MarkdownRenderer';

interface MessageBubbleProps {
  message: Message;
  isHighlighted?: boolean;
}

export const AttachmentThumb = memo(function AttachmentThumb({
  att,
  isEn,
  onZoom,
}: {
  att: MessageAttachment;
  isEn: boolean;
  onZoom: (id: string, src: string, name: string) => void;
}) {
  const cachedDataUrl = useChatStore((s) => s.attachmentDataUrls[att.id]);
  const ensureAttachmentDataUrl = useChatStore((s) => s.ensureAttachmentDataUrl);
  const src = att.dataUrl || cachedDataUrl;
  const requestedIdRef = useRef<string | null>(null);
  const loadedIdRef = useRef<string | null>(src ? att.id : null);

  const requestAttachmentLoad = useCallback(() => {
    if (requestedIdRef.current === att.id) {
      return;
    }
    requestedIdRef.current = att.id;
    void ensureAttachmentDataUrl(att.id).then((resolved) => {
      if (!resolved && requestedIdRef.current === att.id) {
        requestedIdRef.current = null;
      }
    });
  }, [att.id, ensureAttachmentDataUrl]);

  useEffect(() => {
    if (att.dataUrl || cachedDataUrl) {
      loadedIdRef.current = att.id;
      requestedIdRef.current = null;
      return;
    }
    // If this attachment was already loaded and later evicted by the LRU cache while
    // mounted, clear the request guard without auto-refetching in a loop so clicking the
    // blank placeholder can cleanly retry on demand.
    if (loadedIdRef.current === att.id) {
      requestedIdRef.current = null;
      return;
    }
    requestAttachmentLoad();
  }, [att.dataUrl, att.id, cachedDataUrl, requestAttachmentLoad]);

  return (
    <button
      type="button"
      onClick={() => {
        if (src) {
          onZoom(att.id, src, att.fileName);
          return;
        }
        requestAttachmentLoad();
      }}
      title={att.fileName}
      aria-label={
        isEn ? `Preview attached image ${att.fileName}` : `بزرگ‌نمایی تصویر پیوست‌شده ${att.fileName}`
      }
      data-attachment-thumb={att.id}
      className="group relative overflow-hidden rounded-xl border border-gold-hairline/45 bg-inset-well/65 p-0 text-start transition-colors hover:border-gold"
    >
      {src ? (
        <img
          src={src}
          alt={att.fileName}
          loading="lazy"
          className="block max-h-48 max-w-[240px] object-cover transition-transform duration-200 group-hover:scale-[1.02]"
        />
      ) : (
        <div className="flex h-28 w-36 items-center justify-center text-ink-muted">
          <ImageStudioIcon size={24} className="opacity-55" />
        </div>
      )}
    </button>
  );
});

function MessageAttachmentsStrip({
  attachments,
  isEn,
}: {
  attachments: MessageAttachment[];
  isEn: boolean;
}) {
  const [zoomed, setZoomed] = useState<{ id: string; src: string; name: string } | null>(null);

  const handleZoom = useCallback((id: string, src: string, name: string) => {
    setZoomed({ id, src, name });
  }, []);

  useEffect(() => {
    const id = zoomed?.id;
    if (!id) return;
    pinLightboxAttachment(id);
    return () => {
      unpinLightboxAttachment(id);
    };
  }, [zoomed?.id]);

  useEffect(() => {
    if (!zoomed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setZoomed(null);
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [zoomed]);

  const images = attachments.filter((a) => a.kind === 'image');
  if (images.length === 0) return null;

  return (
    <>
      <div data-message-attachments="" className="mb-2.5 flex flex-wrap items-start gap-2">
        {images.map((att) => (
          <AttachmentThumb key={att.id} att={att} isEn={isEn} onZoom={handleZoom} />
        ))}
      </div>

      {zoomed &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            data-attachment-lightbox=""
            role="dialog"
            aria-modal="true"
            aria-label={zoomed.name}
            onClick={(e) => {
              if (e.target === e.currentTarget) setZoomed(null);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                e.preventDefault();
                setZoomed(null);
              }
            }}
            className="fixed inset-0 z-[90] flex flex-col items-center justify-center gap-3 bg-lightbox-scrim/85 p-6 backdrop-blur-sm"
          >
            <img
              src={zoomed.src}
              alt={zoomed.name}
              className="max-h-[82vh] max-w-[92vw] rounded-2xl border border-lightbox-trim/45 object-contain shadow-2xl"
            />
            <div className="flex max-w-full items-center gap-2.5 rounded-xl border border-lightbox-trim/45 bg-lightbox-panel/95 px-3.5 py-1.5 text-xs text-lightbox-ink shadow-xl">
              <span dir="ltr" className="bidi-ltr-isolate min-w-0 max-w-xs truncate font-mono">
                {zoomed.name}
              </span>
              <button
                type="button"
                onClick={() => setZoomed(null)}
                aria-label={isEn ? 'Close preview' : 'بستن پیش‌نمایش'}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-lightbox-muted transition-colors hover:bg-lightbox-ink/10 hover:text-lightbox-ink"
              >
                <CloseIcon size={14} />
              </button>
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}

export const MessageBubble = memo(function MessageBubble({
  message,
  isHighlighted = false,
}: MessageBubbleProps) {
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const showTokenMetrics = useSettingsStore((s) => s.showTokenMetrics);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);
  const dict = getDict(locale);
  const fa = locale === 'fa';
  const uiDirection = fa ? 'rtl' : 'ltr';

  // Narrow selector: returns null for all non-streaming bubbles (zero re-renders during streaming)
  const liveStream = useStreamStore(selectActiveMessageStream(message.conversationId, message.id));

  const isStreamingThis = liveStream !== null;
  const displayContent = isStreamingThis ? liveStream.text : message.content;

  // Narrow error & interrupted-partial subscriptions for this message
  const inlineError = useChatStore((s) => {
    const err = s.errorByConv[message.conversationId];
    return err && err.failedMessageId === message.id ? err : null;
  });
  const isInterrupted = useChatStore((s) => Boolean(s.interruptedMessageIds[message.id]));
  const retryFailedTurn = useChatStore((s) => s.retryFailedTurn);
  const clearConversationError = useChatStore((s) => s.clearConversationError);

  // Lightweight elapsed-time ticker active ONLY while this bubble is streaming
  const [nowTick, setNowTick] = useState<number>(() => Date.now());
  useEffect(() => {
    if (!isStreamingThis) return;
    setNowTick(Date.now());
    const id = window.setInterval(() => {
      setNowTick(Date.now());
    }, 250);
    return () => window.clearInterval(id);
  }, [isStreamingThis]);

  const activeTtsMsgId = useTtsStore((s) => s.activeMessageId);
  const ttsPlaying = useTtsStore((s) => s.playback.isPlaying);
  const speakMessage = useTtsStore((s) => s.speakMessage);
  const isSpeakingThis = activeTtsMsgId === message.id && ttsPlaying;

  const toggleStar = useChatStore((s) => s.toggleStar);
  const editMessage = useChatStore((s) => s.editMessage);
  const editAndResendUserMessage = useChatStore((s) => s.editAndResendUserMessage);
  const deleteMessage = useChatStore((s) => s.deleteMessage);
  const switchBranch = useChatStore((s) => s.switchBranch);
  const regenerateReply = useChatStore((s) => s.regenerateReply);

  const [copiedMode, setCopiedMode] = useState<null | 'markdown' | 'plain'>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(message.content);
  const editTextareaRef = useCallback((el: HTMLTextAreaElement | null) => {
    el?.focus();
  }, []);

  const isUser = message.role === 'user';
  const hasBranches = message.siblingIds.length > 1;
  const showInterruptedBadge =
    !isStreamingThis && (isInterrupted || Boolean(inlineError?.partialSaved));
  const readLabel = isSpeakingThis ? dict.stop : dict.readAloud;

  const liveElapsedSec =
    isStreamingThis && liveStream ? Math.max(0.1, (nowTick - liveStream.startedAt) / 1000) : 0;

  const writeClipboardWithFeedback = (payload: string, mode: 'markdown' | 'plain') => {
    void navigator.clipboard
      .writeText(payload)
      .then(() => {
        setCopiedMode(mode);
        window.setTimeout(() => {
          setCopiedMode((cur) => (cur === mode ? null : cur));
        }, 1600);
      })
      .catch(() => {
        notify({
          message: dict.clipboardFailed,
          tone: 'warning',
          category: 'system',
          dedupeKey: 'clipboard-err',
        });
      });
  };

  // Default Copy strips <think>/<thought> blocks cleanly so chain-of-thought never pollutes clipboard
  const handleCopy = () => {
    const cleaned = isUser ? displayContent : stripThinkingTags(displayContent) || displayContent;
    writeClipboardWithFeedback(cleaned, 'markdown');
  };

  // Secondary "Copy Plain Text" removes Markdown formatting & thinking tags for Word/Telegram/Email
  const handleCopyPlainText = () => {
    const plainText = stripMarkdownToPlainText(displayContent) || displayContent;
    writeClipboardWithFeedback(plainText, 'plain');
  };

  const startEditing = () => {
    setDraft(message.content);
    setEditing(true);
  };

  const handleSaveEdit = async () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    await editMessage(message.id, trimmed);
    setEditing(false);
  };

  const handleSaveAndResend = async () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    setEditing(false);
    await editAndResendUserMessage(message.id, trimmed);
  };

  const handleDeleteMessage = () => {
    if (confirmBeforeDelete) {
      requestConfirm({
        title: dict.deleteMessageConfirmTitle,
        description: dict.deleteMessageConfirmDesc,
        confirmLabel: dict.delete,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => deleteMessage(message.id),
      });
    } else {
      void deleteMessage(message.id);
    }
  };

  const branch = (offset: number) => {
    const id = message.siblingIds[message.siblingIndex + offset];
    if (id) void switchBranch(message.conversationId, id);
  };

  return (
    <article
      className={`transcript-entry${isHighlighted ? ' fyby-search-hit-pulse' : ''}`}
      data-message-id={message.id}
      data-message-role={message.role}
      data-role={message.role}
      data-highlighted={isHighlighted ? 'true' : undefined}
      dir={uiDirection}
    >
      <div
        className={isUser ? 'fyby-user-bubble' : 'fyby-assistant-bubble'}
        data-editing={editing || undefined}
        data-starred={message.starred || undefined}
      >
        <div className="message-byline">
          {!isUser && (
            <PackArtwork name="app-mark" size={20} className="message-avatar" rounded="none" />
          )}
          <div className="message-credit">
            <strong dir={uiDirection}>{isUser ? (fa ? 'شما' : 'You') : dict.appName}</strong>
            {!isUser && message.modelId && (
              <bdi className="model-credit" dir="ltr">
                {message.modelId}
              </bdi>
            )}
            {isStreamingThis && (
              <small dir={uiDirection} role="status">
                {dict.streamingStatus}
              </small>
            )}
            {showInterruptedBadge && (
              <small
                dir={uiDirection}
                data-interrupted-badge="true"
                style={{ color: 'var(--fb-ruby)' }}
              >
                {dict.generationInterrupted}
              </small>
            )}
          </div>
          <div className="message-time" dir={uiDirection}>
            {!isUser && showTokenMetrics && isStreamingThis && liveStream && (
              <span data-telemetry="live" className="fyby-tabular-nums">
                {liveStream.estTokensPerSec > 0 &&
                  `${formatDigits(liveStream.estTokensPerSec.toFixed(1), numerals)} ${dict.tokensPerSec} · `}
                {formatDigits(`${liveElapsedSec.toFixed(1)} ${dict.elapsedSeconds}`, numerals)}
              </span>
            )}
            {!isUser &&
              showTokenMetrics &&
              !isStreamingThis &&
              (message.tokensPerSec > 0 || message.tokenCount > 0) && (
                <span data-telemetry="completed" className="fyby-tabular-nums">
                  {message.tokensPerSec > 0 &&
                    `${formatDigits(message.tokensPerSec.toFixed(1), numerals)} ${dict.tokensPerSec}`}
                  {message.tokensPerSec > 0 && message.tokenCount > 0 && ' · '}
                  {message.tokenCount > 0 &&
                    formatDigits(`${message.tokenCount} ${dict.tokensUnit}`, numerals)}
                </span>
              )}
            <span className="fyby-tabular-nums">{formatTimeOnly(message.createdAt, numerals)}</span>
            {message.edited && <small>{dict.editedBadge}</small>}
          </div>
        </div>

        {editing ? (
          <div className="transcript-editor">
            <textarea
              ref={editTextareaRef}
              dir="auto"
              aria-label={dict.edit}
              rows={isUser ? 3 : 6}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === 'Escape') {
                  e.preventDefault();
                  e.stopPropagation();
                  setEditing(false);
                  return;
                }
                if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  if (isUser && e.shiftKey) {
                    void handleSaveAndResend();
                  } else {
                    void handleSaveEdit();
                  }
                }
              }}
            />
            <div className="message-actions" dir={uiDirection}>
              <button type="button" onClick={() => setEditing(false)}>
                {dict.cancel}
              </button>
              <button
                type="button"
                disabled={!draft.trim()}
                title={`${dict.save} (Ctrl+Enter)`}
                onClick={() => void handleSaveEdit()}
              >
                {dict.save}
              </button>
              {isUser && (
                <button
                  type="button"
                  disabled={!draft.trim()}
                  title={`${dict.saveAndResend} (Ctrl+Shift+Enter)`}
                  onClick={() => void handleSaveAndResend()}
                >
                  <SendIcon size={13} className="send-glyph" />
                  <span>{dict.saveAndResend}</span>
                </button>
              )}
            </div>
          </div>
        ) : isUser ? (
          <>
            {message.attachments && message.attachments.length > 0 && (
              <MessageAttachmentsStrip attachments={message.attachments} isEn={!fa} />
            )}
            {displayContent.trim().length > 0 && (
              <div dir="auto" className="message-user-text bidi-auto">
                {displayContent}
              </div>
            )}
          </>
        ) : (
          <>
            <MarkdownRenderer content={displayContent} isStreaming={isStreamingThis} />
            {!isStreamingThis && message.citations && message.citations.length > 0 && (
              <div
                data-knowledge-citations=""
                dir={uiDirection}
                className="fyby-thinking-block wool-host mt-3"
              >
                <WoolSurface />
                <details className="relative">
                  <summary className="fyby-thinking-summary">
                    <KnowledgeBookIcon size={14} className="shrink-0 text-gold" />
                    <span>
                      {message.citations.some((c) => c.mode === 'web')
                        ? fa
                          ? `منابع وب و اسناد استفاده‌شده (${formatDigits(message.citations.length, numerals)})`
                          : `Grounded Web & Local Sources (${message.citations.length})`
                        : fa
                          ? `منابع محلی استفاده‌شده (${formatDigits(message.citations.length, numerals)})`
                          : `Grounded Local Sources (${message.citations.length})`}
                    </span>
                    <span className="fyby-teal-pill ms-auto rounded-full px-2 py-0.5 text-ui-9-5 font-semibold">
                      {message.citations.every((c) => c.mode === 'web')
                        ? fa
                          ? 'جستجوی وب'
                          : 'Web Search'
                        : message.citations[0]?.mode === 'full'
                          ? fa
                            ? 'خوانش کامل'
                            : 'Full Read'
                          : message.citations[0]?.mode === 'outline'
                            ? fa
                              ? 'فهرست اسناد'
                              : 'Outline'
                            : 'FTS5 BM25'}
                    </span>
                  </summary>
                  <div className="fyby-thinking-content space-y-2">
                    {message.citations.map((cite, idx) => (
                      <div
                        // biome-ignore lint/suspicious/noArrayIndexKey: citations may share documentId and heading across chunks
                        key={`${cite.documentId}-${cite.heading}-${idx}`}
                        data-citation-mode={cite.mode}
                        className="rounded-lg border border-border-subtle/75 px-2.5 py-1.5 text-ui-11"
                      >
                        <div className="flex flex-wrap items-center gap-1.5 font-semibold text-ink-primary">
                          {cite.mode === 'web' && /^https?:\/\//i.test(cite.relativePath) ? (
                            <a
                              href={cite.relativePath}
                              target="_blank"
                              rel="noopener noreferrer"
                              dir="ltr"
                              className="bidi-ltr-isolate font-mono text-ui-10-5 text-turquoise-bright underline-offset-2 hover:underline"
                            >
                              {cite.fileName || cite.relativePath}
                            </a>
                          ) : (
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate font-mono text-ui-10-5 text-gold"
                            >
                              {cite.relativePath || cite.fileName}
                            </span>
                          )}
                          {cite.heading && (
                            <span className="text-ink-secondary">· {cite.heading}</span>
                          )}
                        </div>
                        {cite.excerpt && (
                          <p dir="auto" className="mt-1 text-ui-11 leading-relaxed text-ink-muted">
                            {cite.excerpt}
                          </p>
                        )}
                      </div>
                    ))}
                  </div>
                </details>
              </div>
            )}
            {inlineError && !isStreamingThis && (
              <div
                role="alert"
                data-inline-error-card=""
                dir={uiDirection}
                className="fyby-danger-card wool-host relative mt-3 flex flex-wrap items-start justify-between gap-3 rounded-xl p-3 text-xs"
              >
                <WoolSurface />
                <div className="relative min-w-0 flex-1 space-y-1">
                  <p dir="auto" className="font-semibold text-ink-primary">
                    {fa
                      ? inlineError.error.messageFa
                      : inlineError.error.message || inlineError.error.messageFa}
                  </p>
                  {(fa
                    ? inlineError.error.suggestionFa
                    : inlineError.error.suggestionEn || inlineError.error.suggestionFa) && (
                    <p dir="auto" className="text-ui-11 leading-5 text-ink-secondary">
                      {fa
                        ? inlineError.error.suggestionFa
                        : inlineError.error.suggestionEn || inlineError.error.suggestionFa}
                    </p>
                  )}
                </div>
                <div className="relative flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => void retryFailedTurn(message.conversationId)}
                    className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-ui-11 font-semibold"
                  >
                    <RefreshIcon size={13} />
                    <span>{dict.retry}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => clearConversationError(message.conversationId)}
                    aria-label={dict.close}
                    className="fyby-ghost-btn inline-flex h-7 w-7 items-center justify-center rounded-lg text-ink-secondary"
                  >
                    <CloseIcon size={12} />
                  </button>
                </div>
              </div>
            )}
          </>
        )}

        {!editing && !isStreamingThis && (
          <div className="message-actions" dir={uiDirection}>
            {!isUser && (
              <button
                type="button"
                onClick={() =>
                  void speakMessage(message.id, stripThinkingTags(displayContent) || displayContent)
                }
                aria-pressed={isSpeakingThis}
                aria-label={readLabel}
                title={readLabel}
              >
                <NeyWaveIcon size={18} />
                <span className="action-label">{readLabel}</span>
              </button>
            )}
            <button
              type="button"
              onClick={handleCopy}
              aria-label={copiedMode === 'markdown' ? dict.copied : dict.copy}
              title={copiedMode === 'markdown' ? dict.copied : dict.copy}
            >
              {copiedMode === 'markdown' ? <CheckIcon size={17} /> : <CopyIcon size={17} />}
              {!isUser && (
                <span className="action-label">
                  {copiedMode === 'markdown' ? dict.copied : dict.copy}
                </span>
              )}
            </button>
            {!isUser && (
              <button
                type="button"
                onClick={handleCopyPlainText}
                aria-label={copiedMode === 'plain' ? dict.copiedPlainText : dict.copyPlainText}
                title={
                  fa ? 'کپی متن ساده (بدون علائم Markdown)' : 'Copy Plain Text (no Markdown syntax)'
                }
              >
                {copiedMode === 'plain' && <CheckIcon size={14} />}
                <span className="action-label">
                  {copiedMode === 'plain' ? dict.copied : fa ? 'متن ساده' : 'Plain text'}
                </span>
              </button>
            )}
            {!isUser && (
              <button
                type="button"
                onClick={() => void toggleStar(message.id, !message.starred)}
                aria-pressed={message.starred}
                title={message.starred ? dict.starredForSft : dict.starForSft}
                aria-label={message.starred ? dict.starredForSft : dict.starForSft}
              >
                <StarIcon size={18} filled={message.starred} />
              </button>
            )}
            <button type="button" onClick={startEditing} aria-label={dict.edit} title={dict.edit}>
              <EditIcon size={17} />
            </button>
            {!isUser && message.parentId && (
              <button
                type="button"
                onClick={() => void regenerateReply(message.parentId!)}
                aria-label={dict.regenerate}
                title={dict.regenerate}
              >
                <RefreshIcon size={18} />
              </button>
            )}
            <button
              type="button"
              onClick={handleDeleteMessage}
              aria-label={dict.deleteMessage}
              title={dict.deleteMessage}
            >
              <TrashIcon size={16} />
            </button>
            {hasBranches && (
              <div className="message-branches">
                <button
                  type="button"
                  disabled={message.siblingIndex === 0}
                  onClick={() => branch(-1)}
                  aria-label={fa ? 'شاخه قبلی' : 'Previous branch'}
                >
                  <ChevronIcon direction={fa ? 'next' : 'prev'} size={15} />
                </button>
                <bdi dir="ltr">
                  {formatDigits(
                    `${message.siblingIndex + 1}/${message.siblingIds.length}`,
                    numerals,
                  )}
                </bdi>
                <button
                  type="button"
                  disabled={message.siblingIndex >= message.siblingIds.length - 1}
                  onClick={() => branch(1)}
                  aria-label={fa ? 'شاخه بعدی' : 'Next branch'}
                >
                  <ChevronIcon direction={fa ? 'prev' : 'next'} size={15} />
                </button>
              </div>
            )}
          </div>
        )}
      </div>
    </article>
  );
});
