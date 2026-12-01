import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { SwitchField } from '@/components/brand/SwitchField';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import {
  CheckIcon,
  CloseIcon,
  DatasetExportIcon,
  FolderIcon,
  LachakCorner,
  PackArtwork,
  StarIcon,
} from '@/components/icons/PersianIcons';
import { formatDigits } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { api, extractErrorPayload, isTauriRuntime, pickJsonlSavePath } from '@/lib/tauri';
import type { ExportDatasetResult } from '@/lib/types';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { useChatStore } from '@/stores/chatStore';
import { getDefaultSystemPrompt, useSettingsStore } from '@/stores/settingsStore';

export function DatasetExportModal() {
  const copy = useDialogCopy();
  const activeModal = useSettingsStore((s) => s.activeModal);
  const present = useDialogPresence(activeModal, 'export');
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const pushToast = useSettingsStore((s) => s.pushToast);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const defaultSystemPrompt = useSettingsStore((s) => s.defaultSystemPrompt);
  const conversations = useChatStore((s) => s.conversations);

  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const editedPath = useRef(false);

  const [format, setFormat] = useState<'share_gpt' | 'chat_ml'>('share_gpt');
  const [starredOnly, setStarredOnly] = useState(true);
  const [outputPath, setOutputPath] = useState('');
  const [exporting, setExporting] = useState(false);
  const [result, setResult] = useState<ExportDatasetResult | null>(null);

  const isOpen = activeModal === 'export';

  useLayoutEffect(() => {
    dialogRef.current = anchorRef.current?.closest('dialog') ?? null;
  }, [present]);

  useModalFocusTrap(dialogRef, isOpen, { restoreFocus: false });

  // Guard Escape during IME composition so dismissing an IME popup never closes the dialog
  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && isImeComposing(e)) {
        e.stopPropagation();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [isOpen]);

  const starredConversations = conversations.filter((c) => c.starredCount > 0).length;
  const totalStarredTurns = conversations.reduce((acc, c) => acc + c.starredCount, 0);

  useEffect(() => {
    if (!isOpen) {
      editedPath.current = false;
      return;
    }
    setResult(null);
    if (editedPath.current) return;
    let cancelled = false;
    if (isTauriRuntime()) {
      void api
        .defaultExportPath(format)
        .then((path) => {
          if (!cancelled && !editedPath.current) setOutputPath(path);
        })
        .catch(() => {});
    } else {
      setOutputPath(`fyby_sft_${format}.jsonl`);
    }
    return () => {
      cancelled = true;
    };
  }, [isOpen, format]);

  if (!present) return null;

  const handleDismiss = () => {
    const state = useSettingsStore.getState();
    if (state.confirmDialog || state.commandPaletteOpen) return;
    setActiveModal(null);
  };

  const handleBrowse = async () => {
    if (!desktopActionAvailable()) return;
    const picked = await pickJsonlSavePath(outputPath || `fyby_sft_${format}.jsonl`);
    if (picked) {
      editedPath.current = true;
      setOutputPath(picked);
    }
  };

  const handleExport = async () => {
    if (!isTauriRuntime()) {
      pushToast(
        copy(
          'خروجی گرفتن به فایل JSONL در برنامه دسکتاپ فعال است.',
          'File export is available in the desktop app.',
        ),
        'info',
      );
      return;
    }
    setExporting(true);
    try {
      const res = await api.exportFinetuneDataset({
        format,
        starredOnly,
        outputPath,
        defaultSystemPrompt: defaultSystemPrompt.trim() || getDefaultSystemPrompt(locale),
      });
      setResult(res);
      pushToast(
        copy(
          `${formatDigits(res.conversationsExported, numerals)} گفت‌وگو ذخیره شد.`,
          `Saved ${formatDigits(res.conversationsExported, numerals)} conversations to JSONL.`,
        ),
        'success',
      );
    } catch (err) {
      const error = extractErrorPayload(err);
      pushToast(copy(error.messageFa, error.message), 'error');
    } finally {
      setExporting(false);
    }
  };

  const exportableConversations = starredOnly
    ? starredConversations
    : conversations.length;

  return (
    <StudioDialog
      titleId="fyby-export-modal-title"
      width="narrow"
      onDismiss={handleDismiss}
    >
      <LachakCorner
        className="pointer-events-none absolute start-2.5 top-2.5 text-gold/35 rtl:-scale-x-100"
        size={30}
      />
      <LachakCorner
        className="pointer-events-none absolute end-2.5 top-2.5 text-gold/35 ltr:-scale-x-100"
        size={30}
      />

      {/* Modal Header */}
      <div
        ref={anchorRef}
        className="fyby-dialog-heading relative flex items-start justify-between gap-4 px-6 py-4.5"
      >
        <div className="flex min-w-0 items-center gap-3.5">
          <PackArtwork name="export" size={48} framed rounded="2xl" />
          <div className="min-w-0">
            <h2
              tabIndex={-1}
              id="fyby-export-modal-title"
              className="text-base font-bold tracking-tight text-ink-primary"
            >
              {copy('خروجی داده‌های آموزشی', 'Export training data')}
            </h2>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {copy(
                'گفت‌وگوهای خود را در قالب JSONL ذخیره کنید.',
                'Save your conversations as a JSONL training dataset.',
              )}
            </p>
          </div>
        </div>

        <button
          type="button"
          onClick={() => setActiveModal(null)}
          aria-label={copy('بستن پنجره خروجی دیتاست', 'Close data export')}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      <div className="fyby-gold-rule" />

      {/* Modal Body */}
      <div className="flex-1 space-y-4.5 overflow-y-auto bg-canvas/40 p-6 text-xs">
        {/* Curated SFT Telemetry Cards */}
        <div className="export-totals grid grid-cols-2 gap-3">
          <div className="fyby-card rounded-2xl border-gold-hairline/70 p-4">
            <div className="flex items-center gap-1.5 text-ink-secondary">
              <StarIcon size={15} filled />
              <span className="font-medium">
                {copy('پیام‌های نشان‌دار SFT', 'Starred responses')}
              </span>
            </div>
            <div className="fyby-tabular-nums mt-2 text-2xl font-bold text-gold-bright">
              {formatDigits(totalStarredTurns, numerals)}
            </div>
            <div className="mt-1 text-ui-10 text-ink-muted">
              {copy('آماده برای آموزش مدل فارسی', 'Ready for training')}
            </div>
          </div>

          <div className="fyby-card rounded-2xl p-4">
            <div className="flex items-center justify-between gap-2 text-ink-secondary">
              <span className="font-medium">
                {copy('گفت‌وگوهای آماده خروجی', 'Conversations to export')}
              </span>
              <span className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                {starredOnly ? copy('ستاره‌دار', 'Starred') : copy('همه', 'All')}
              </span>
            </div>
            <div className="fyby-tabular-nums mt-2 text-2xl font-bold text-ink-primary">
              {formatDigits(exportableConversations, numerals)}
            </div>
            <div className="fyby-tabular-nums mt-1 text-ui-10 text-ink-muted">
              {copy('از مجموع', 'of')} {formatDigits(conversations.length, numerals)}{' '}
              {copy('گفت‌وگو', 'conversations')}
            </div>
          </div>
        </div>

        {/* Format Selector */}
        <div className="space-y-2.5">
          <div className="flex items-center gap-2.5">
            <h3 className="font-bold text-gold">
              {copy('قالب خروجی JSONL', 'JSONL format')}
            </h3>
            <div className="fyby-gold-rule-start" />
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <button
              type="button"
              aria-pressed={format === 'share_gpt'}
              data-active={format === 'share_gpt' ? 'true' : undefined}
              onClick={() => setFormat('share_gpt')}
              className="fyby-card-interactive rounded-2xl p-3.5 text-start"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-bold text-gold">
                  <span className="brand-heading">ShareGPT JSONL</span>
                </span>
                {format === 'share_gpt' && (
                  <span className="fyby-gold-pill inline-flex h-5 w-5 items-center justify-center rounded-full">
                    <CheckIcon size={12} />
                  </span>
                )}
              </div>
              <p className="mt-1 text-ui-11 leading-5 text-ink-secondary">
                {copy(
                  'استاندارد پیش‌فرض Unsloth و Axolotl',
                  'Used by Unsloth and Axolotl',
                )}
              </p>
              <div
                dir="ltr"
                className="fyby-inset-well bidi-ltr-isolate mt-2 inline-block rounded-lg px-2 py-0.5 font-mono text-ui-10 text-ink-muted"
              >
                from: human / gpt
              </div>
            </button>

            <button
              type="button"
              aria-pressed={format === 'chat_ml'}
              data-active={format === 'chat_ml' ? 'true' : undefined}
              onClick={() => setFormat('chat_ml')}
              className="fyby-card-interactive rounded-2xl p-3.5 text-start"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-bold text-gold">
                  <span className="brand-heading">ChatML / OpenAI JSONL</span>
                </span>
                {format === 'chat_ml' && (
                  <span className="fyby-gold-pill inline-flex h-5 w-5 items-center justify-center rounded-full">
                    <CheckIcon size={12} />
                  </span>
                )}
              </div>
              <p className="mt-1 text-ui-11 leading-5 text-ink-secondary">
                {copy(
                  'سازگار با Qwen، TRL و OpenAI SFT',
                  'Compatible with Qwen, TRL and OpenAI SFT',
                )}
              </p>
              <div
                dir="ltr"
                className="fyby-inset-well bidi-ltr-isolate mt-2 inline-block rounded-lg px-2 py-0.5 font-mono text-ui-10 text-ink-muted"
              >
                role: user / assistant
              </div>
            </button>
          </div>
        </div>

        {/* Starred-Only Filter Switch */}
        <SwitchField
          className="fyby-inset-well gap-4 rounded-2xl px-4 py-3"
          label={copy(
            'فقط گفت‌وگوهای دارای پاسخ ستاره‌دار',
            'Only conversations with starred responses',
          )}
          description={copy(
            'برای تضمین کیفیت بالای دیتاست آموزش مدل اختصاصی شما',
            'Include the conversations you selected for training.',
          )}
          checked={starredOnly}
          onCheckedChange={setStarredOnly}
        />

        {/* Output Path */}
        <div>
          <label
            htmlFor="fyby-export-output-path"
            className="mb-1.5 block font-semibold text-ink-primary"
          >
            {copy('مسیر فایل خروجی', 'Output file')}
          </label>
          <div className="flex gap-2">
            <input
              id="fyby-export-output-path"
              type="text"
              dir="ltr"
              value={outputPath}
              onChange={(e) => {
                editedPath.current = true;
                setOutputPath(e.target.value);
              }}
              className="fyby-inset-well bidi-ltr-isolate flex-1 rounded-xl px-3.5 py-2.5 font-mono text-ui-11 text-ink-primary focus:outline-none"
            />
            <button
              type="button"
              onClick={() => void handleBrowse()}
              className="fyby-card-interactive inline-flex shrink-0 items-center gap-1.5 rounded-xl px-3.5 py-2 font-semibold text-ink-primary"
            >
              <FolderIcon size={15} />
              <span>{copy('انتخاب', 'Browse')}</span>
            </button>
          </div>
        </div>

        {/* Export Confirmation Banner */}
        {result && (
          <div
            data-active="true"
            role="status"
            className="fyby-teal-pill fyby-enter flex items-start gap-2.5 rounded-2xl p-3.5"
          >
            <span className="mt-0.5 inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-turquoise/30">
              <CheckIcon size={13} />
            </span>
            <div className="min-w-0 flex-1 space-y-1">
              <div className="fyby-tabular-nums font-semibold">
                {copy('خروجی ذخیره شد.', 'Dataset saved.')}{' '}
                {formatDigits(result.conversationsExported, numerals)}{' '}
                {copy('گفت‌وگو و', 'conversations ·')}{' '}
                {formatDigits(result.turnsExported, numerals)} {copy('پیام.', 'messages')}
              </div>
              {result.outputPath && (
                <div
                  dir="ltr"
                  className="bidi-ltr-isolate truncate font-mono text-ui-10 opacity-85"
                >
                  {result.outputPath}
                </div>
              )}
            </div>
          </div>
        )}
      </div>

      <div className="fyby-gold-rule" />

      {/* Footer */}
      <div className="flex items-center justify-end gap-2.5 bg-chrome/70 px-6 py-3.5 text-xs">
        <button
          type="button"
          onClick={() => setActiveModal(null)}
          className="fyby-ghost-btn rounded-xl border border-border-subtle px-4 py-2 font-medium text-ink-secondary"
        >
          {copy('بستن', 'Close')}
        </button>
        <button
          type="button"
          disabled={exporting || !outputPath.trim() || exportableConversations === 0}
          onClick={() => void handleExport()}
          className="fyby-velvet-btn inline-flex items-center gap-2 rounded-xl px-5 py-2 font-semibold"
        >
          <DatasetExportIcon size={15} />
          <span>
            {exporting
              ? copy('در حال ایجاد JSONL…', 'Creating JSONL…')
              : copy('ذخیره دیتاست آموزشی', 'Export dataset')}
          </span>
        </button>
      </div>
    </StudioDialog>
  );
}
