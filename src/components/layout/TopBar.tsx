import { useEffect, useMemo, useRef, useState } from 'react';

import { ComposerTools } from '@/components/chat/ComposerTools';
import {
  CloseIcon,
  DatasetExportIcon,
  GirihIcon,
  NeyWaveIcon,
  SearchIcon,
  ShamsehIcon,
  SidebarToggleIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { ThemeMenu } from '@/components/layout/ThemeMenu';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { NotificationCenter } from '@/components/notifications/NotificationCenter';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import {
  isStockSystemPrompt,
  useSettingsStore,
} from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

export function TopBar() {
  const locale = useSettingsStore((s) => s.locale);
  const theme = useSettingsStore((s) => s.theme);
  const numerals = useSettingsStore((s) => s.numerals);
  const sidebarOpen = useSettingsStore((s) => s.sidebarOpen);
  const primaryGpu = useSettingsStore((s) => s.hardware?.primaryGpu);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const useRemoteProvider = useSettingsStore((s) => s.useRemoteProvider);
  const remoteProvider = useSettingsStore((s) => s.remoteProvider);
  const defaultSystemPrompt = useSettingsStore((s) => s.defaultSystemPrompt);
  const toggleSidebar = useSettingsStore((s) => s.toggleSidebar);
  const setLocale = useSettingsStore((s) => s.setLocale);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const openSettingsTab = useSettingsStore((s) => s.openSettingsTab);
  const toggleCommandPalette = useSettingsStore((s) => s.toggleCommandPalette);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);

  const activeConversationId = useChatStore((s) => s.activeConversationId);
  const activeConversation = useChatStore((s) =>
    s.activeConversationId
      ? (s.conversations.find((c) => c.id === s.activeConversationId) ?? null)
      : null,
  );
  const updateConversationSystemPrompt = useChatStore(
    (s) => s.updateConversationSystemPrompt,
  );
  const exportConversationMarkdown = useChatStore(
    (s) => s.exportConversationMarkdown,
  );
  const clearConversation = useChatStore((s) => s.clearConversation);

  const sidecar = useModelStore((s) => s.sidecar);
  const profiles = useModelStore((s) => s.profiles);
  const loadingModelId = useModelStore((s) => s.loadingModelId);
  const ttsPlaying = useTtsStore((s) => s.playback.isPlaying);

  const [chatSettingsOpen, setChatSettingsOpen] = useState(false);
  const [promptDraft, setPromptDraft] = useState('');
  const [savingPrompt, setSavingPrompt] = useState(false);

  const chatSettingsContainerRef = useRef<HTMLDivElement>(null);
  const chatSettingsBtnRef = useRef<HTMLButtonElement>(null);

  const dict = getDict(locale);
  const fa = locale === 'fa';
  const sidebarLabel = fa
    ? 'نمایش یا پنهان‌کردن نوار کناری (Ctrl+B)'
    : 'Toggle sidebar (Ctrl+B)';

  const isReady = useRemoteProvider || Boolean(sidecar?.running && sidecar.ready);
  const isLoading =
    !useRemoteProvider &&
    Boolean(loadingModelId || (sidecar?.running && !sidecar.ready));
  const hasCustomPrompt = Boolean(activeConversation?.systemPromptOverride?.trim());

  const activeProfile = useMemo(() => {
    const pid = activeConversation?.modelProfileId ?? sidecar?.modelProfileId;
    if (!pid) return null;
    return profiles.find((p) => p.id === pid) ?? null;
  }, [activeConversation?.modelProfileId, profiles, sidecar?.modelProfileId]);

  // Reflect exact backend system-prompt precedence:
  // conv override > custom model profile prompt (!= default) > global settings > built-in Persian default
  const effectivePromptSource = useMemo(() => {
    if (activeConversation?.systemPromptOverride?.trim()) {
      return {
        label: fa ? 'اختصاصی این گفت‌وگو' : 'This chat override',
        tone: 'gold' as const,
      };
    }
    const profPrompt = activeProfile?.systemPrompt?.trim() ?? '';
    if (profPrompt && !isStockSystemPrompt(profPrompt)) {
      return {
        label: fa
          ? `پروفایل مدل (${activeProfile?.displayNameFa ?? activeProfile?.name ?? ''})`
          : `Model profile (${activeProfile?.name ?? ''})`,
        tone: 'teal' as const,
      };
    }
    if (defaultSystemPrompt.trim() && !isStockSystemPrompt(defaultSystemPrompt)) {
      return {
        label: fa ? 'پرامپت پیش‌فرض تنظیمات' : 'Global Settings default',
        tone: 'teal' as const,
      };
    }
    return {
      label: fa ? 'پیش‌فرض فای بای' : 'Built-in FYBY default',
      tone: 'neutral' as const,
    };
  }, [
    activeConversation?.systemPromptOverride,
    activeProfile?.displayNameFa,
    activeProfile?.name,
    activeProfile?.systemPrompt,
    defaultSystemPrompt,
    fa,
  ]);

  // Sync draft when switching conversation or updating override
  useEffect(() => {
    setPromptDraft(activeConversation?.systemPromptOverride ?? '');
  }, [activeConversation?.id, activeConversation?.systemPromptOverride]);

  // Close popover if active conversation clears
  useEffect(() => {
    if (!activeConversation) {
      setChatSettingsOpen(false);
    }
  }, [activeConversation]);

  // Close Chat Settings popover on Escape or outside click
  useEffect(() => {
    if (!chatSettingsOpen) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      if (useSettingsStore.getState().confirmDialog) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setChatSettingsOpen(false);
        chatSettingsBtnRef.current?.focus();
      }
    };

    const handleOutsideClick = (e: Event) => {
      const target = e.target as Node | null;
      if (
        chatSettingsContainerRef.current &&
        target &&
        !chatSettingsContainerRef.current.contains(target)
      ) {
        setChatSettingsOpen(false);
      }
    };

    const outsideEvent =
      typeof window !== 'undefined' && 'PointerEvent' in window
        ? 'pointerdown'
        : 'mousedown';

    window.addEventListener('keydown', handleKeyDown, true);
    document.addEventListener(outsideEvent, handleOutsideClick);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      document.removeEventListener(outsideEvent, handleOutsideClick);
    };
  }, [chatSettingsOpen]);

  const handleSavePrompt = async () => {
    if (!activeConversation) return;
    setSavingPrompt(true);
    try {
      await updateConversationSystemPrompt(
        activeConversation.id,
        promptDraft.trim() || null,
      );
      setChatSettingsOpen(false);
    } finally {
      setSavingPrompt(false);
    }
  };

  const handleResetPrompt = async () => {
    if (!activeConversation) return;
    setSavingPrompt(true);
    try {
      setPromptDraft('');
      await updateConversationSystemPrompt(activeConversation.id, null);
    } finally {
      setSavingPrompt(false);
    }
  };

  const handleExportMarkdown = async () => {
    if (!activeConversation) return;
    setChatSettingsOpen(false);
    await exportConversationMarkdown(activeConversation.id);
  };

  const handleClearMessages = () => {
    if (!activeConversation) return;
    const targetId = activeConversation.id;
    setChatSettingsOpen(false);
    if (confirmBeforeDelete) {
      requestConfirm({
        title: dict.clearChatConfirmTitle,
        description: dict.clearChatConfirmDesc,
        confirmLabel: dict.clearChat,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => clearConversation(targetId),
      });
    } else {
      void clearConversation(targetId);
    }
  };

  const engineStatus = useRemoteProvider
    ? [remoteProvider.label || 'Remote', remoteProvider.defaultModel]
        .filter(Boolean)
        .join(' · ')
    : isLoading
      ? fa
        ? 'بارگذاری مدل…'
        : 'Loading model…'
      : sidecar?.running
        ? sidecar.modelName || dict.readyLocal
        : dict.noModelLoaded;

  const backendBadge = useRemoteProvider
    ? fa
      ? 'سرویس راه دور'
      : 'REMOTE'
    : sidecar?.activeBackendVerified || sidecar?.backend || null;

  return (
    <header className="studio-topbar z-20">
      <div className="topbar-identity">
        <button
          type="button"
          onClick={toggleSidebar}
          aria-expanded={sidebarOpen}
          aria-controls={sidebarOpen ? 'fyby-sidebar' : undefined}
          aria-label={sidebarLabel}
          title={sidebarLabel}
          className="topbar-tool"
        >
          <SidebarToggleIcon size={23} className="sidebar-toggle-glyph" />
        </button>
        <div className="topbar-title">
          <strong dir="auto">{activeConversation?.title || dict.newChat}</strong>
          <button
            type="button"
            id="fyby-engine-status-btn"
            data-engine-mode={useRemoteProvider ? 'remote' : 'local'}
            onClick={() =>
              useRemoteProvider
                ? openSettingsTab('hardware')
                : setActiveModal('models')
            }
            title={
              useRemoteProvider
                ? engineStatus
                : dict.modelsAndHardware
            }
          >
            <i data-ready={isReady} aria-hidden="true" />
            <span>{engineStatus}</span>
            {backendBadge && <small>{backendBadge}</small>}
            {!useRemoteProvider && sidecar?.loraActive && (
              <small>{dict.loraActiveBadge}</small>
            )}
            {!useRemoteProvider && sidecar?.mmprojActive && (
              <small>{dict.visionActiveBadge}</small>
            )}
          </button>
        </div>
      </div>

      <div className="topbar-preferences">
        <ComposerTools />
        {ttsPlaying && (
          <button
            type="button"
            className="topbar-telemetry"
            onClick={() => setActiveModal('voices')}
          >
            <NeyWaveIcon size={16} /> {dict.ttsActive}
          </button>
        )}
        {primaryGpu && (
          <button
            type="button"
            className="topbar-telemetry"
            dir="ltr"
            onClick={() => openSettingsTab('hardware')}
            title={primaryGpu.name}
          >
            {theme === 'plain' && <ShamsehIcon size={14} />}
            {primaryGpu.name}{' '}
            {primaryGpu.vramTotalMb > 0 &&
              formatDigits(
                ` · ${Math.round(primaryGpu.vramTotalMb / 1024)} GB`,
                numerals,
              )}
          </button>
        )}

        {/* Active Conversation Settings / System Prompt & Markdown Export Popover */}
        {activeConversationId && activeConversation && (
          <div
            ref={chatSettingsContainerRef}
            className="relative inline-flex items-center"
          >
            <button
              ref={chatSettingsBtnRef}
              id="fyby-chat-settings-btn"
              type="button"
              onClick={() => {
                setPromptDraft(activeConversation.systemPromptOverride ?? '');
                setChatSettingsOpen((prev) => !prev);
              }}
              aria-label={dict.chatSettings}
              aria-expanded={chatSettingsOpen}
              aria-haspopup="dialog"
              aria-controls={
                chatSettingsOpen ? 'fyby-chat-settings-panel' : undefined
              }
              data-active={chatSettingsOpen ? 'true' : undefined}
              title={dict.chatSettings}
              className="topbar-tool relative"
            >
              <GirihIcon size={18} />
              {hasCustomPrompt && (
                <span
                  aria-label={dict.systemPromptOverride}
                  title={dict.systemPromptOverride}
                  className="pointer-events-none absolute end-1 top-1 h-2 w-2 rounded-full bg-gold-bright shadow-[0_0_8px_var(--fb-gold-bright)]"
                />
              )}
            </button>

            {chatSettingsOpen && (
              <section
                id="fyby-chat-settings-panel"
                role="dialog"
                aria-label={dict.chatSettings}
                dir={fa ? 'rtl' : 'ltr'}
                className="fyby-modal-shell wool-host absolute end-0 top-full z-50 mt-2 flex w-[340px] max-w-[calc(100vw-1.5rem)] flex-col overflow-hidden rounded-2xl text-ink-primary sm:w-[390px]"
              >
                <WoolSurface live />
                {/* Header */}
                <div className="fyby-popover-header relative flex items-center justify-between gap-2 border-b border-border-subtle px-4 py-3">
                  <div className="min-w-0 flex-1">
                    <h2 className="truncate text-xs font-bold text-ink-primary">
                      {dict.chatSettings}
                    </h2>
                    <p className="mt-0.5 truncate text-ui-10-5 text-ink-muted">
                      {activeConversation.title}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      setChatSettingsOpen(false);
                      chatSettingsBtnRef.current?.focus();
                    }}
                    aria-label={dict.close}
                    className="fyby-ghost-btn inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-ink-secondary"
                  >
                    <CloseIcon size={13} />
                  </button>
                </div>

                {/* System Prompt Override Editor + Active Effective Source */}
                <div className="space-y-3 p-4">
                  <div
                    data-effective-prompt-source={effectivePromptSource.tone}
                    className="fyby-inset-well flex flex-wrap items-center justify-between gap-2 rounded-xl px-3 py-2 text-ui-11"
                  >
                    <span className="text-ink-muted">
                      {fa ? 'منبع پرامپت فعال:' : 'Active prompt source:'}
                    </span>
                    <span
                      className={`truncate rounded-full px-2 py-0.5 text-ui-10 font-semibold ${
                        effectivePromptSource.tone === 'gold'
                          ? 'fyby-gold-pill'
                          : effectivePromptSource.tone === 'teal'
                            ? 'fyby-teal-pill'
                            : 'border border-border-subtle bg-surface text-ink-secondary'
                      }`}
                    >
                      {effectivePromptSource.label}
                    </span>
                  </div>

                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <label
                        htmlFor="fyby-chat-system-prompt"
                        className="text-ui-11 font-semibold text-ink-primary"
                      >
                        {dict.systemPromptOverride}
                      </label>
                      {hasCustomPrompt && (
                        <span className="fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                          {fa ? 'فعال' : 'Custom'}
                        </span>
                      )}
                    </div>

                    <textarea
                      id="fyby-chat-system-prompt"
                      dir="auto"
                      rows={4}
                      value={promptDraft}
                      onChange={(e) => setPromptDraft(e.target.value)}
                      placeholder={dict.systemPromptPlaceholder}
                      className="fyby-inset-well w-full resize-y rounded-xl p-2.5 text-xs leading-6 text-ink-primary placeholder:text-ink-muted focus:outline-none focus-visible:outline-none"
                    />
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <button
                      type="button"
                      disabled={
                        savingPrompt || (!hasCustomPrompt && !promptDraft.trim())
                      }
                      onClick={() => void handleResetPrompt()}
                      className="fyby-ghost-btn rounded-lg border border-border-subtle px-2.5 py-1.5 text-ui-11 font-medium text-ink-secondary hover:text-ink-primary disabled:pointer-events-none disabled:opacity-40"
                    >
                      {dict.resetToDefault}
                    </button>

                    <button
                      type="button"
                      disabled={savingPrompt}
                      onClick={() => void handleSavePrompt()}
                      className="fyby-velvet-btn rounded-lg px-3.5 py-1.5 text-ui-11 font-semibold disabled:opacity-50"
                    >
                      {dict.save}
                    </button>
                  </div>
                </div>

                {/* Quick Export & Clear Strip */}
                <div className="fyby-popover-footer relative flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle bg-inset-well/50 px-4 py-2.5">
                  <button
                    type="button"
                    id="fyby-topbar-export-md-btn"
                    onClick={() => void handleExportMarkdown()}
                    className="fyby-card-interactive inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold text-ink-primary"
                  >
                    <DatasetExportIcon size={15} />
                    <span>{dict.exportMarkdown}</span>
                  </button>

                  {activeConversation.messageCount > 0 && (
                    <button
                      type="button"
                      onClick={handleClearMessages}
                      className="fyby-ghost-btn inline-flex items-center gap-1 rounded-xl px-2.5 py-1.5 text-ui-11 font-medium text-ink-secondary hover:bg-ruby-soft hover:text-ink-primary"
                    >
                      <TrashIcon size={14} />
                      <span>{dict.clearChat}</span>
                    </button>
                  )}
                </div>
              </section>
            )}
          </div>
        )}

        {/* Command Palette Quick-Launch Button (Ctrl+K) */}
        <button
          type="button"
          id="fyby-command-palette-btn"
          onClick={toggleCommandPalette}
          aria-label={dict.commandPalette}
          title={`${dict.commandPalette} (Ctrl+K)`}
          className="topbar-tool"
        >
          <SearchIcon size={18} />
        </button>

        {/* Notification Center Bell & Popover */}
        <NotificationCenter />

        {/* Language Toggle */}
        <button
          type="button"
          onClick={() => setLocale(fa ? 'en' : 'fa')}
          aria-label={fa ? 'Switch to English' : 'تغییر زبان به فارسی'}
          title={fa ? 'English' : 'فارسی'}
          className="topbar-language"
        >
          {fa ? 'EN' : 'فارسی'}
        </button>

        {/* Visual Theme Selector Dropdown (Black carpet / Cream carpet / Plain dark) */}
        <ThemeMenu />
      </div>
    </header>
  );
}
