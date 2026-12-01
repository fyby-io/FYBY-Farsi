import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { PackCheckbox } from '@/components/dialogs/PackFormControls';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import {
  CheckIcon,
  CloseIcon,
  CopyIcon,
  DownloadIcon,
  EditIcon,
  LachakCorner,
  PackArtwork,
  PlusIcon,
  RefreshIcon,
  ShamsehIcon,
  StarIcon,
  StopIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import { formatBytes, formatDigits, formatEta, formatSpeed } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { isTauriRuntime } from '@/lib/tauri';
import type { ModelProfile } from '@/lib/types';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';

import { CustomProfileForm } from './CustomProfileForm';

type TabKey = 'installed' | 'catalog' | 'custom';
type GpuFitTier = 'full' | 'partial' | 'cpu';

function getBackendBadgeMeta(backend: string): { label: string; pillClass: string } {
  const normalized = backend.trim().toLowerCase();
  switch (normalized) {
    case 'metal':
      return { label: 'METAL', pillClass: 'fyby-teal-pill' };
    case 'cuda':
      return { label: 'CUDA', pillClass: 'fyby-teal-pill' };
    case 'vulkan':
      return { label: 'VULKAN', pillClass: 'fyby-teal-pill' };
    case 'cpu':
      return { label: 'CPU', pillClass: 'fyby-gold-pill' };
    default:
      return { label: normalized.toUpperCase() || 'CPU', pillClass: 'fyby-teal-pill' };
  }
}

function getGpuFitTier(gpuVramMb: number, minVramMb: number): GpuFitTier {
  if (gpuVramMb >= minVramMb) return 'full';
  if (gpuVramMb > 0) return 'partial';
  return 'cpu';
}

export function ModelManagerModal() {
  const copy = useDialogCopy();
  const activeModal = useSettingsStore((s) => s.activeModal);
  const present = useDialogPresence(activeModal, 'models');
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const openSettingsTab = useSettingsStore((s) => s.openSettingsTab);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const hardware = useSettingsStore((s) => s.hardware);

  const catalog = useModelStore((s) => s.catalog);
  const profiles = useModelStore((s) => s.profiles);
  const sidecar = useModelStore((s) => s.sidecar);
  const loadingModelId = useModelStore((s) => s.loadingModelId);
  const downloads = useModelStore((s) => s.downloads);
  const partialDownloads = useModelStore((s) => s.partialDownloads);
  const refreshSidecar = useModelStore((s) => s.refreshSidecar);
  const refreshPartialDownloads = useModelStore((s) => s.refreshPartialDownloads);
  const cleanupPartialDownloads = useModelStore((s) => s.cleanupPartialDownloads);
  const downloadCatalogModel = useModelStore((s) => s.downloadCatalogModel);
  const cancelDownload = useModelStore((s) => s.cancelDownload);
  const loadModel = useModelStore((s) => s.loadModel);
  const stopModel = useModelStore((s) => s.stopModel);
  const deleteProfile = useModelStore((s) => s.deleteProfile);

  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const deleteDialogRef = useRef<HTMLDivElement>(null);

  const [tab, setTab] = useState<TabKey>('installed');
  const [editingProfile, setEditingProfile] = useState<ModelProfile | null>(null);
  const [logsExpanded, setLogsExpanded] = useState(false);
  const [logsCopied, setLogsCopied] = useState(false);
  const [cleaningPartials, setCleaningPartials] = useState(false);

  // Safe delete dialog with explicit "Also delete GGUF file from disk" option
  const [deleteTarget, setDeleteTarget] = useState<ModelProfile | null>(null);
  const [deleteDiskFile, setDeleteDiskFile] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const isOpen = activeModal === 'models';
  const dict = getDict(locale);
  const isEn = locale === 'en';

  useLayoutEffect(() => {
    dialogRef.current = anchorRef.current?.closest('dialog') ?? null;
  }, [present]);

  useModalFocusTrap(dialogRef, isOpen, { restoreFocus: false });
  useModalFocusTrap(deleteDialogRef, isOpen && deleteTarget !== null);

  // Refresh sidecar status & partial .part downloads whenever the modal opens
  useEffect(() => {
    if (!isOpen || !isTauriRuntime()) return;
    void refreshSidecar();
    void refreshPartialDownloads();
  }, [isOpen, refreshPartialDownloads, refreshSidecar]);

  // Intercept Escape for nested sub-views (delete dialog / editingProfile) & IME guard
  useEffect(() => {
    if (!isOpen) return;

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (isImeComposing(e)) {
        e.stopPropagation();
        return;
      }
      if (useSettingsStore.getState().confirmDialog) return;
      if (deleteTarget) {
        e.preventDefault();
        e.stopPropagation();
        if (!deleting) {
          setDeleteTarget(null);
          setDeleteDiskFile(false);
        }
        return;
      }
      if (editingProfile) {
        e.preventDefault();
        e.stopPropagation();
        setEditingProfile(null);
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [deleteTarget, deleting, editingProfile, isOpen]);

  const closeModal = () => {
    setEditingProfile(null);
    setDeleteTarget(null);
    setDeleteDiskFile(false);
    setActiveModal(null);
  };

  const handleDismiss = () => {
    const state = useSettingsStore.getState();
    if (state.confirmDialog || state.commandPaletteOpen) return;
    if (deleteTarget) {
      if (!deleting) {
        setDeleteTarget(null);
        setDeleteDiskFile(false);
      }
      return;
    }
    if (editingProfile) {
      setEditingProfile(null);
      return;
    }
    closeModal();
  };

  if (!present) return null;

  const isMac = hardware?.os === 'macos';
  const isAppleGpu = hardware?.primaryGpu?.vendor === 'apple';
  const llamaBinName = isMac ? 'llama-server' : 'llama-server.exe';
  const sidecarScriptName = isMac
    ? 'scripts/fetch-sidecars.sh'
    : 'scripts/fetch-sidecars.ps1';
  const gpuVram = hardware?.primaryGpu?.vramTotalMb ?? 0;
  const gpuVramGb = gpuVram > 0 ? (gpuVram / 1024).toFixed(1) : null;
  const ramGb = hardware ? Math.round(hardware.ramTotalMb / 1024) : null;
  const recentLogs = sidecar?.recentLogs ?? [];
  const showActiveBanner = Boolean(sidecar?.running || recentLogs.length > 0);
  const isDesktop = isTauriRuntime();
  const binaryFound = sidecar?.binaryFound ?? false;
  const verifiedBackend = sidecar?.activeBackendVerified || sidecar?.backend || null;
  const recommendedBackendBadge = hardware
    ? getBackendBadgeMeta(hardware.recommendedBackend)
    : null;
  const verifiedBackendBadge = verifiedBackend
    ? getBackendBadgeMeta(verifiedBackend)
    : null;

  const totalPartialBytes = partialDownloads.reduce((sum, item) => sum + item.bytes, 0);
  const hasActiveDownloads = Object.keys(downloads).length > 0;
  const stalePartials = partialDownloads.filter(
    (p) => !Object.values(downloads).some((d) => p.filename.startsWith(d.filename)),
  );

  const handleCopyLogs = () => {
    if (recentLogs.length === 0) return;
    void navigator.clipboard.writeText(recentLogs.join('\n')).then(() => {
      setLogsCopied(true);
      window.setTimeout(() => setLogsCopied(false), 1800);
    });
  };

  const handleOpenDeleteDialog = (profile: ModelProfile) => {
    setDeleteTarget(profile);
    setDeleteDiskFile(false);
  };

  const handleConfirmDelete = async () => {
    if (!deleteTarget || deleting) return;
    setDeleting(true);
    try {
      await deleteProfile(deleteTarget.id, deleteDiskFile);
      setDeleteTarget(null);
      setDeleteDiskFile(false);
    } finally {
      setDeleting(false);
    }
  };

  const handleCleanupPartials = () => {
    const run = async () => {
      setCleaningPartials(true);
      try {
        await cleanupPartialDownloads(null);
      } finally {
        setCleaningPartials(false);
      }
    };

    if (confirmBeforeDelete && stalePartials.length > 0) {
      requestConfirm({
        title: copy(
          'پاک‌سازی دانلودهای نیمه‌تمام (.part)؟',
          'Clean Incomplete Downloads (.part)?',
        ),
        description: copy(
          `این کار ${formatBytes(totalPartialBytes, locale, numerals)} از فایل‌های نیمه‌تمام دانلود را حذف می‌کند. مدل‌های کامل دست‌نخورده می‌مانند.`,
          `This deletes ${formatBytes(totalPartialBytes, locale, numerals)} of paused/incomplete download fragments. Completed models are untouched.`,
        ),
        confirmLabel: copy('پاک‌سازی فایل‌ها', 'Clean Files'),
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: run,
      });
    } else {
      void run();
    }
  };

  return (
    <StudioDialog
      titleId="fyby-models-modal-title"
      width="wide"
      onDismiss={handleDismiss}
    >
      <LachakCorner
        className="pointer-events-none absolute start-2.5 top-2.5 text-gold/35 rtl:-scale-x-100"
        size={32}
      />
      <LachakCorner
        className="pointer-events-none absolute end-2.5 top-2.5 text-gold/35 ltr:-scale-x-100"
        size={32}
      />

      {/* Modal Header */}
      <div
        ref={anchorRef}
        className="fyby-dialog-heading relative flex items-start justify-between gap-4 px-6 py-4.5"
      >
        <div className="flex min-w-0 items-center gap-3.5">
          <PackArtwork name="models" size={48} framed rounded="2xl" />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                tabIndex={-1}
                id="fyby-models-modal-title"
                className="text-base font-bold tracking-tight text-ink-primary"
              >
                {copy('کتابخانهٔ مدل‌ها', 'Model library')}
              </h2>
              {sidecar?.running && (
                <span
                  className="fyby-teal-pill inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-10 font-semibold"
                  data-active="true"
                >
                  <span className="fb-stream-dot h-1.5 w-1.5 rounded-full bg-turquoise-bright" />
                  <span>{copy('موتور فعال', 'Engine running')}</span>
                </span>
              )}
            </div>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {(locale === 'fa' && hardware?.defaultRecommendation.summaryFa) ||
                (isMac
                  ? copy(
                      'اجرای ایزوله llama-server روی 127.0.0.1 با پشتیبانی Apple Metal و CPU',
                      'Run a local GGUF model with Apple Metal or CPU.',
                    )
                  : copy(
                      'اجرای ایزوله llama-server.exe روی 127.0.0.1 با پشتیبانی Vulkan و CUDA',
                      'Run a local GGUF model with Vulkan, CUDA or CPU.',
                    ))}
            </p>

            {/* Hardware Telemetry Strip */}
            {hardware && recommendedBackendBadge && (
              <div className="mt-2 flex flex-wrap items-center gap-1.5 text-ui-10">
                <span
                  className={`${recommendedBackendBadge.pillClass} rounded-lg px-2 py-0.5 font-semibold`}
                >
                  {copy('بک‌اند پیشنهادی:', 'Recommended backend')}{' '}
                  <span dir="ltr" className="bidi-ltr-isolate font-mono">
                    {recommendedBackendBadge.label}
                  </span>
                </span>
                {hardware.primaryGpu && gpuVramGb ? (
                  <span className="fyby-gold-pill fyby-tabular-nums rounded-lg px-2 py-0.5 font-medium">
                    <bdi dir="ltr" className="font-mono">
                      {hardware.primaryGpu.name}
                    </bdi>{' '}
                    •{' '}
                    {isAppleGpu
                      ? copy(
                          `${formatDigits(gpuVramGb, numerals)} گیگابایت حافظه یکپارچه`,
                          `${formatDigits(gpuVramGb, numerals)} GB Unified`,
                        )
                      : copy(
                          `${formatDigits(gpuVramGb, numerals)} گیگابایت VRAM`,
                          `${formatDigits(gpuVramGb, numerals)} GB VRAM`,
                        )}
                  </span>
                ) : (
                  <span className="fyby-inset-well fyby-tabular-nums rounded-lg px-2 py-0.5 text-ink-secondary">
                    {copy('بدون GPU مجزا •', 'No dedicated GPU ·')}{' '}
                    {ramGb
                      ? copy(
                          `${formatDigits(ramGb, numerals)} گیگابایت رم`,
                          `${formatDigits(ramGb, numerals)} GB RAM`,
                        )
                      : copy('حالت CPU', 'CPU mode')}
                  </span>
                )}
              </div>
            )}
          </div>
        </div>

        <button
          type="button"
          onClick={closeModal}
          aria-label={copy('بستن پنجره مدیریت مدل‌ها', 'Close model library')}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      <div className="fyby-gold-rule" />

      <DialogTabs<TabKey>
        id="fyby-model-tabs"
        label={copy('بخش‌های کتابخانهٔ مدل', 'Model library sections')}
        selected={editingProfile ? 'custom' : tab}
        onChange={(value) => {
          setEditingProfile(null);
          setTab(value);
        }}
        tabs={[
          {
            value: 'installed',
            label: (
              <>
                <ShamsehIcon size={16} />
                {copy('نصب‌شده', 'Installed')}{' '}
                <span>{formatDigits(profiles.length, numerals)}</span>
              </>
            ),
          },
          {
            value: 'catalog',
            label: (
              <>
                <DownloadIcon size={16} />
                {copy('فهرست مدل‌ها', 'Catalogue')}
              </>
            ),
          },
          {
            value: 'custom',
            label: (
              <>
                <PlusIcon size={16} />
                {copy('پروفایل سفارشی', 'Custom profile')}
              </>
            ),
          },
        ]}
      />

      <div
        key={editingProfile?.id ?? tab}
        role="tabpanel"
        id="fyby-model-tabs-panel"
        aria-labelledby={`fyby-model-tabs-${editingProfile ? 'custom' : tab}`}
        tabIndex={0}
        className="flex-1 overflow-y-auto bg-canvas/40 p-6"
      >
        {editingProfile ? (
          <div className="fyby-enter space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex flex-wrap items-center gap-2.5">
                <span className="fyby-gold-pill rounded-lg px-2.5 py-1 text-ui-11 font-semibold">
                  {copy('ویرایش پروفایل', 'Edit profile')}
                </span>
                <h3 className="text-sm font-bold text-ink-primary">
                  {copy(editingProfile.displayNameFa, editingProfile.name)}
                </h3>
              </div>
              <button
                type="button"
                onClick={() => setEditingProfile(null)}
                className="fyby-ghost-btn rounded-xl border border-gold-hairline/60 px-3 py-1.5 text-xs font-semibold text-gold"
              >
                {copy('بازگشت به فهرست', 'Back to list')}
              </button>
            </div>
            <CustomProfileForm
              existing={editingProfile}
              onDone={() => setEditingProfile(null)}
            />
          </div>
        ) : tab === 'custom' ? (
          <div className="fyby-enter">
            <CustomProfileForm
              onDone={() => {
                setTab('installed');
              }}
            />
          </div>
        ) : tab === 'installed' ? (
          <div className="fyby-enter space-y-3.5">
            {/* Local Engine Binary Readiness Banner */}
            {isDesktop && sidecar && (
              <div
                id="fyby-llama-binary-status"
                className={`fyby-card rounded-2xl p-4 text-xs ${
                  binaryFound ? 'border-turquoise-bright/45' : 'border-gold-active/70'
                }`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2.5">
                  <div className="flex min-w-0 items-center gap-2.5">
                    <span
                      className={`h-2.5 w-2.5 shrink-0 rounded-full ${
                        binaryFound
                          ? 'bg-turquoise-bright shadow-[0_0_8px_var(--fb-turquoise-glow)]'
                          : 'bg-gold-bright'
                      }`}
                    />
                    <span className="font-bold text-ink-primary">
                      {binaryFound
                        ? isEn
                          ? `${llamaBinName} engine detected`
                          : `موتور اجرایی ${llamaBinName} آماده است`
                        : isEn
                          ? `${llamaBinName} binary not found`
                          : `فایل اجرایی ${llamaBinName} یافت نشد`}
                    </span>
                    <span
                      className={
                        binaryFound
                          ? 'fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold'
                          : 'fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold'
                      }
                    >
                      {binaryFound
                        ? isEn
                          ? 'Ready'
                          : 'آماده'
                        : isEn
                          ? 'Setup Needed'
                          : 'نیاز به نصب'}
                    </span>
                  </div>

                  {!binaryFound ? (
                    <button
                      type="button"
                      onClick={() => openSettingsTab('hardware')}
                      className="fyby-card-interactive rounded-xl px-3 py-1.5 text-ui-11 font-semibold text-gold"
                    >
                      {isEn ? 'Configure Binary Path' : 'تنظیم مسیر در سخت‌افزار'}
                    </button>
                  ) : (
                    sidecar.binaryPath && (
                      <span
                        dir="ltr"
                        title={sidecar.binaryPath}
                        className="fyby-inset-well bidi-ltr-isolate max-w-[260px] truncate rounded-lg px-2.5 py-1 font-mono text-ui-10 text-ink-secondary"
                      >
                        {sidecar.binaryPath}
                      </span>
                    )
                  )}
                </div>

                {!binaryFound && (
                  <p className="fyby-inset-well mt-2.5 rounded-xl px-3 py-2 text-ui-11 leading-6 text-ink-secondary">
                    {isEn ? (
                      <>
                        Run{' '}
                        <code
                          dir="ltr"
                          className="bidi-ltr-isolate font-mono text-gold-bright"
                        >
                          {sidecarScriptName}
                        </code>{' '}
                        or point to your local{' '}
                        <code
                          dir="ltr"
                          className="bidi-ltr-isolate font-mono text-gold-bright"
                        >
                          {llamaBinName}
                        </code>{' '}
                        in Settings → Hardware before loading GGUF models.
                      </>
                    ) : (
                      <>
                        پیش از بارگذاری مدل‌های GGUF، اسکریپت{' '}
                        <code
                          dir="ltr"
                          className="bidi-ltr-isolate font-mono text-gold-bright"
                        >
                          {sidecarScriptName}
                        </code>{' '}
                        را اجرا کنید یا مسیر{' '}
                        <code
                          dir="ltr"
                          className="bidi-ltr-isolate font-mono text-gold-bright"
                        >
                          {llamaBinName}
                        </code>{' '}
                        را در «تنظیمات ← سخت‌افزار» مشخص نمایید.
                      </>
                    )}
                  </p>
                )}
              </div>
            )}

            {/* Active Running Model Status Banner + Collapsible Live Sidecar Logs Drawer */}
            {showActiveBanner && (
              <div className="fyby-card rounded-2xl border-turquoise-bright/55 p-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex min-w-0 flex-wrap items-center gap-2.5 text-xs">
                    <span
                      className={`h-2.5 w-2.5 shrink-0 rounded-full ${
                        sidecar?.running && sidecar.ready
                          ? 'bg-turquoise-bright shadow-[0_0_8px_var(--fb-turquoise-bright)]'
                          : 'fb-stream-dot bg-gold-bright'
                      }`}
                    />
                    <span className="font-bold text-ink-primary">
                      {sidecar?.running
                        ? sidecar.modelName ?? dict.readyLocal
                        : dict.sidecarLogs}
                    </span>
                    {verifiedBackendBadge && (
                      <span
                        dir="ltr"
                        className={`bidi-ltr-isolate ${verifiedBackendBadge.pillClass} inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-ui-10 font-semibold uppercase`}
                      >
                        {verifiedBackendBadge.label}
                        {sidecar?.activeBackendVerified && (
                          <CheckIcon size={12} alt={copy('تأییدشده', 'Verified')} />
                        )}
                      </span>
                    )}
                    {sidecar?.port && (
                      <span
                        dir="ltr"
                        className="bidi-ltr-isolate rounded-full border border-border-subtle bg-inset-well px-2 py-0.5 font-mono text-ui-10 text-ink-muted"
                      >
                        127.0.0.1:{sidecar.port}
                      </span>
                    )}
                  </div>

                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      id="fyby-model-logs-toggle"
                      aria-expanded={logsExpanded}
                      aria-controls="fyby-model-logs-drawer"
                      onClick={() => {
                        const next = !logsExpanded;
                        setLogsExpanded(next);
                        if (next) void refreshSidecar();
                      }}
                      className="fyby-card-interactive inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold text-ink-primary"
                    >
                      <span>{dict.sidecarLogs}</span>
                      <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-1.5 py-0.5 text-ui-10">
                        {formatDigits(recentLogs.length, numerals)}
                      </span>
                    </button>

                    {sidecar?.running && (
                      <button
                        type="button"
                        onClick={() => void stopModel()}
                        className="inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/60 bg-ruby-soft px-3 py-1.5 text-ui-11 font-semibold text-ink-primary hover:bg-ruby hover:text-ink-on-accent"
                      >
                        <StopIcon size={13} />
                        <span>{dict.stop}</span>
                      </button>
                    )}
                  </div>
                </div>

                {logsExpanded && (
                  <div
                    id="fyby-model-logs-drawer"
                    className="mt-3 space-y-2 border-t border-gold-hairline/35 pt-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-ui-11 font-medium text-ink-secondary">
                        {dict.sidecarLogs}
                      </span>
                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => void refreshSidecar()}
                          className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary hover:text-ink-primary"
                        >
                          <RefreshIcon size={13} />
                          <span>{dict.refreshLogs}</span>
                        </button>
                        <button
                          type="button"
                          disabled={recentLogs.length === 0}
                          onClick={handleCopyLogs}
                          className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary hover:text-ink-primary disabled:opacity-40"
                        >
                          {logsCopied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
                          <span>{logsCopied ? dict.copied : dict.copyLogs}</span>
                        </button>
                      </div>
                    </div>

                    <div className="fyby-inset-well max-h-48 overflow-auto rounded-xl p-3">
                      {recentLogs.length === 0 ? (
                        <p className="text-xs text-ink-muted">{dict.noLogsYet}</p>
                      ) : (
                        <pre
                          dir="ltr"
                          className="bidi-ltr-isolate whitespace-pre-wrap break-all font-mono text-ui-11 leading-5 text-ink-secondary"
                        >
                          {recentLogs.join('\n')}
                        </pre>
                      )}
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* Partial Download (.part) Cleanup Awareness Banner */}
            {stalePartials.length > 0 && !hasActiveDownloads && (
              <div
                id="fyby-models-partial-downloads-banner"
                className="fyby-card flex flex-wrap items-center justify-between gap-3 rounded-2xl border-gold-hairline/70 p-3.5 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <div className="font-semibold text-ink-primary">
                    {dict.partialDownloads}
                  </div>
                  <p className="fyby-tabular-nums mt-0.5 text-ui-11 text-ink-secondary">
                    {isEn
                      ? `${formatDigits(stalePartials.length, numerals)} resumable partial file(s) (${formatBytes(totalPartialBytes, locale, numerals)}). Resume from Catalogue or clean to free disk space.`
                      : `${formatDigits(stalePartials.length, numerals)} فایل نیمه‌تمام قابل ادامه (${formatBytes(totalPartialBytes, locale, numerals)}). می‌توانید از تب فهرست مدل‌ها ادامه دهید یا برای آزادسازی فضا پاک کنید.`}
                  </p>
                </div>
                <button
                  type="button"
                  disabled={cleaningPartials}
                  onClick={handleCleanupPartials}
                  className="fyby-ghost-btn inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-gold-hairline/60 px-3 py-1.5 text-ui-11 font-semibold text-ink-primary hover:bg-ruby-soft"
                >
                  <TrashIcon size={13} />
                  <span>
                    {cleaningPartials
                      ? copy('در حال پاک‌سازی…', 'Cleaning…')
                      : dict.cleanPartialDownloads}
                  </span>
                </button>
              </div>
            )}

            {profiles.length === 0 ? (
              <div className="fyby-card relative overflow-hidden rounded-2xl border-dashed border-gold-hairline p-10 text-center">
                <PackArtwork
                  name="models"
                  size={64}
                  framed
                  rounded="2xl"
                  className="mx-auto mb-4"
                />
                <p className="brand-heading text-sm font-bold text-ink-primary">
                  {copy(
                    'هنوز مدلی روی سیستم ثبت نشده است',
                    'Your model library is empty',
                  )}
                </p>
                <p className="mx-auto mt-1.5 max-w-md text-xs leading-6 text-ink-secondary">
                  {copy(
                    'از کاتالوگ پیشنهادی فارسی یک مدل بهینه دانلود کنید یا فایل GGUF محلی و آداپتور LoRA خود را معرفی نمایید.',
                    'Download a model from the Persian catalogue or add a GGUF file from your computer.',
                  )}
                </p>
                <div className="mt-5 flex flex-wrap justify-center gap-2.5">
                  <button
                    type="button"
                    onClick={() => setTab('catalog')}
                    className="fyby-velvet-btn inline-flex items-center gap-2 rounded-xl px-4.5 py-2.5 text-xs font-semibold"
                  >
                    <DownloadIcon size={15} />
                    <span>{copy('مشاهده کاتالوگ فارسی', 'Browse catalogue')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setTab('custom')}
                    className="fyby-card-interactive inline-flex items-center gap-2 rounded-xl px-4.5 py-2.5 text-xs font-semibold text-ink-primary"
                  >
                    <PlusIcon size={14} />
                    <span>{copy('افزودن فایل GGUF محلی', 'Add a GGUF file')}</span>
                  </button>
                </div>
              </div>
            ) : (
              profiles.map((profile) => {
                const isActive =
                  sidecar?.running && sidecar.modelProfileId === profile.id;
                const isLoading = loadingModelId === profile.id;

                return (
                  <div
                    key={profile.id}
                    className={`fyby-card relative overflow-hidden rounded-2xl p-4.5 transition-[border-color,box-shadow] duration-200 ${
                      isActive
                        ? 'border-turquoise-bright/70 ring-1 ring-turquoise-bright/20'
                        : ''
                    }`}
                  >
                    {isActive && (
                      <div
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-x-10 top-0 h-[2px] bg-gradient-to-r from-transparent via-turquoise-bright to-transparent opacity-85"
                      />
                    )}

                    <div className="grid min-w-0 gap-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-start">
                      <div className="min-w-0 flex-1">
                        {/* Title & Primary Badges */}
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="brand-heading text-sm font-bold text-ink-primary">
                            {copy(profile.displayNameFa, profile.name)}
                          </span>

                          {isActive && (
                            <span
                              data-active="true"
                              className="fyby-teal-pill inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-10 font-semibold"
                            >
                              <span className="fb-stream-dot h-1.5 w-1.5 rounded-full bg-turquoise-bright" />
                              <span>
                                {copy('در حال اجرا', 'Running')}
                                {verifiedBackend
                                  ? ` (${verifiedBackend.toUpperCase()})`
                                  : ''}
                              </span>
                            </span>
                          )}

                          <span
                            dir="ltr"
                            className="fyby-gold-pill bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
                          >
                            {profile.quantization}
                          </span>

                          <span className="fyby-tabular-nums rounded-md border border-border-subtle bg-inset-well px-2 py-0.5 text-ui-10 font-medium text-ink-secondary">
                            {formatBytes(profile.sizeBytes, locale, numerals)}
                          </span>

                          {profile.loraPath && (
                            <span className="fyby-gold-pill fyby-tabular-nums rounded-md px-2 py-0.5 text-ui-10 font-medium">
                              LoRA ({formatDigits(profile.loraScale.toFixed(1), numerals)})
                            </span>
                          )}

                          {profile.mmprojPath && (
                            <span className="fyby-teal-pill rounded-md px-2 py-0.5 text-ui-10 font-medium">
                              Vision mmproj
                            </span>
                          )}
                        </div>

                        {/* Recessed file path well */}
                        <div className="fyby-inset-well mt-2.5 rounded-xl px-3 py-1.5">
                          <div
                            dir="ltr"
                            className="bidi-ltr-isolate truncate font-mono text-ui-11 text-ink-secondary"
                            title={profile.filePath}
                          >
                            {profile.filePath}
                          </div>
                        </div>

                        {/* Telemetry chips */}
                        <div className="mt-2.5 flex flex-wrap items-center gap-2 text-ui-11">
                          <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-ink-secondary">
                            <span className="text-ink-muted">
                              {copy('زمینه:', 'Context')}
                            </span>
                            <span className="font-semibold text-ink-primary">
                              {formatDigits(profile.ctxSize, numerals)}
                            </span>
                          </span>
                          <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-ink-secondary">
                            <span className="text-ink-muted">GPU Layers:</span>
                            <span className="font-semibold text-gold">
                              {formatDigits(profile.nGpuLayers, numerals)}
                            </span>
                          </span>
                          <span className="fyby-inset-well inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-ink-secondary">
                            <span className="text-ink-muted">KV:</span>
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate font-mono font-semibold text-turquoise-bright"
                            >
                              {profile.kvCacheType}
                            </span>
                          </span>
                        </div>
                      </div>

                      <div className="flex min-w-0 flex-wrap items-center gap-2">
                        {isActive ? (
                          <button
                            type="button"
                            onClick={() => void stopModel()}
                            className="inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/60 bg-ruby-soft px-3.5 py-2 text-xs font-semibold text-ink-primary transition-[transform,background-color,border-color,color] duration-150 hover:border-gold-hairline hover:bg-ruby hover:text-ink-on-accent active:scale-[0.98]"
                          >
                            <StopIcon size={13} />
                            <span>
                              {copy('توقف و آزادسازی VRAM', 'Stop & release VRAM')}
                            </span>
                          </button>
                        ) : (
                          <button
                            type="button"
                            disabled={loadingModelId !== null}
                            onClick={() => {
                              if (desktopActionAvailable()) void loadModel(profile.id);
                            }}
                            className="fyby-velvet-btn rounded-xl px-4 py-2 text-xs font-semibold"
                          >
                            {isLoading
                              ? copy('در حال بارگذاری…', 'Loading…')
                              : copy('بارگذاری مدل', 'Load model')}
                          </button>
                        )}

                        <button
                          type="button"
                          onClick={() => setEditingProfile(profile)}
                          aria-label={copy(
                            'ویرایش پروفایل، LoRA و System Prompt',
                            'Edit profile, adapter and system prompt',
                          )}
                          title={copy(
                            'ویرایش پروفایل، LoRA و System Prompt',
                            'Edit profile, adapter and system prompt',
                          )}
                          className="fyby-ghost-btn rounded-xl border border-border-subtle p-2 text-ink-secondary hover:border-gold-hairline"
                        >
                          <EditIcon size={15} />
                        </button>

                        <button
                          type="button"
                          onClick={() => handleOpenDeleteDialog(profile)}
                          aria-label={copy('حذف از فهرست', 'Remove profile')}
                          title={copy('حذف از فهرست', 'Remove profile')}
                          className="fyby-ghost-btn rounded-xl border border-border-subtle p-2 text-ink-muted hover:border-ruby-bright/50 hover:bg-ruby-soft"
                        >
                          <TrashIcon size={15} />
                        </button>
                      </div>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        ) : (
          <div className="fyby-enter space-y-3.5">
            {stalePartials.length > 0 && !hasActiveDownloads && (
              <div className="fyby-card flex flex-wrap items-center justify-between gap-3 rounded-2xl border-gold-hairline/70 p-3.5 text-xs">
                <div className="min-w-0 flex-1 text-ui-11 text-ink-secondary">
                  {isEn
                    ? `${formatDigits(stalePartials.length, numerals)} partial download(s) (${formatBytes(totalPartialBytes, locale, numerals)}) saved on disk and ready to resume.`
                    : `${formatDigits(stalePartials.length, numerals)} فایل دانلود نیمه‌تمام (${formatBytes(totalPartialBytes, locale, numerals)}) روی دیسک ذخیره شده و آماده ادامه است.`}
                </div>
                <button
                  type="button"
                  disabled={cleaningPartials}
                  onClick={handleCleanupPartials}
                  className="fyby-ghost-btn inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-gold-hairline/60 px-3 py-1.5 text-ui-11 font-semibold text-ink-primary hover:bg-ruby-soft"
                >
                  <TrashIcon size={13} />
                  <span>{dict.cleanPartialDownloads}</span>
                </button>
              </div>
            )}

            {catalog.length === 0 && (
              <div className="fyby-card space-y-3 rounded-2xl p-5 text-center">
                <p className="brand-heading font-semibold text-ink-primary">
                  {copy(
                    'فهرست مدل‌ها در دسترس نیست.',
                    'The model catalogue is unavailable.',
                  )}
                </p>
                <button
                  type="button"
                  className="fyby-velvet-btn rounded-xl px-4 py-2 text-sm"
                  onClick={() => setTab('custom')}
                >
                  {copy('افزودن فایل GGUF', 'Add a GGUF file')}
                </button>
              </div>
            )}

            {catalog.map((item) => {
              const dl = downloads[item.id];
              const alreadyInstalled = profiles.some((p) => p.catalogId === item.id);
              const partialFile = !alreadyInstalled
                ? partialDownloads.find(
                    (p) =>
                      p.filename === `${item.filename}.part` ||
                      p.filename.startsWith(item.filename),
                  )
                : undefined;
              const fitTier = getGpuFitTier(gpuVram, item.minVramMb);
              const minVramGb = Math.max(1, Math.round(item.minVramMb / 1024));
              const recRamGb = Math.max(1, Math.round(item.recommendedRamMb / 1024));
              const clampedPercent = dl ? Math.min(100, Math.max(0, dl.percent)) : 0;

              return (
                <div
                  key={item.id}
                  className={`fyby-card relative overflow-hidden rounded-2xl p-4.5 transition-[border-color,box-shadow] duration-200 ${
                    alreadyInstalled
                      ? 'border-turquoise-bright/50'
                      : dl
                        ? 'border-gold-active/70'
                        : ''
                  }`}
                >
                  <div className="grid min-w-0 gap-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-start">
                    <div className="min-w-0 flex-1">
                      {/* Title & Primary Badges */}
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="brand-heading text-sm font-bold text-ink-primary">
                          {copy(item.displayNameFa, item.name)}
                        </span>
                        <span
                          dir="ltr"
                          className="fyby-gold-pill bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
                        >
                          {item.quantization}
                        </span>

                        {partialFile && !dl && (
                          <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-2.5 py-0.5 text-ui-10 font-semibold">
                            {isEn
                              ? `Partial saved • ${formatBytes(partialFile.bytes, locale, numerals)}`
                              : `نیمه‌تمام ذخیره شده • ${formatBytes(partialFile.bytes, locale, numerals)}`}
                          </span>
                        )}

                        {/* 3-Tier GPU Fit Badge */}
                        {fitTier === 'full' ? (
                          <span className="fyby-teal-pill inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-10 font-semibold">
                            <span className="h-1.5 w-1.5 rounded-full bg-turquoise-bright" />
                            <span>
                              {copy('سازگار کامل با GPU شما', 'Fits your GPU')}
                            </span>
                          </span>
                        ) : fitTier === 'partial' ? (
                          <span className="fyby-gold-pill fyby-tabular-nums inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-10 font-semibold">
                            <span className="h-1.5 w-1.5 rounded-full bg-gold-bright" />
                            <span>
                              {copy(
                                'بارگذاری جزئی GPU • نیاز',
                                'Partial GPU offload · needs',
                              )}{' '}
                              {formatDigits(minVramGb, numerals)}{' '}
                              {copy('گیگابایت VRAM', 'GB VRAM')}
                            </span>
                          </span>
                        ) : (
                          <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-10 font-medium text-ink-secondary">
                            <span className="h-1.5 w-1.5 rounded-full bg-ink-muted" />
                            <span>
                              {copy(
                                'اجرای CPU • پیشنهاد VRAM:',
                                'CPU inference · recommended VRAM',
                              )}{' '}
                              {formatDigits(minVramGb, numerals)}{' '}
                              {copy('گیگابایت', 'GB')}
                            </span>
                          </span>
                        )}
                      </div>

                      <p className="mt-2 text-xs leading-6 text-ink-secondary">
                        {locale === 'fa' ? item.descriptionFa : item.descriptionEn}
                      </p>

                      {/* Telemetry & Tags Row */}
                      <div className="mt-3 flex flex-wrap items-center gap-2 text-ui-11">
                        <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-ink-secondary">
                          <span className="text-ink-muted">{copy('حجم:', 'Size')}</span>
                          <span className="font-semibold text-ink-primary">
                            {formatBytes(item.sizeBytes, locale, numerals)}
                          </span>
                        </span>
                        <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-ink-secondary">
                          <span className="text-ink-muted">
                            {copy('حداقل VRAM:', 'Minimum VRAM')}
                          </span>
                          <span className="font-semibold text-gold">
                            {formatDigits(minVramGb, numerals)}{' '}
                            {copy('گیگابایت', 'GB')}
                          </span>
                        </span>
                        <span className="fyby-inset-well fyby-tabular-nums inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-ink-secondary">
                          <span className="text-ink-muted">
                            {copy('رم پیشنهادی:', 'Recommended RAM')}
                          </span>
                          <span className="font-semibold text-ink-primary">
                            {formatDigits(recRamGb, numerals)}{' '}
                            {copy('گیگابایت', 'GB')}
                          </span>
                        </span>
                        {item.farsiRating > 0 && (
                          <span className="fyby-gold-pill fyby-tabular-nums inline-flex items-center gap-1 rounded-lg px-2 py-1 text-ui-10 font-semibold">
                            <StarIcon size={12} filled />
                            <span>
                              {copy('فارسی', 'Persian')}{' '}
                              {formatDigits(item.farsiRating, numerals)}/
                              {formatDigits(5, numerals)}
                            </span>
                          </span>
                        )}
                      </div>

                      <div className="mt-2.5 flex flex-wrap gap-1.5">
                        {item.tags.map((tag) => (
                          <span
                            key={tag}
                            className="rounded-lg border border-border-subtle bg-surface/80 px-2.5 py-0.5 text-ui-10 font-medium text-ink-secondary"
                          >
                            {tag}
                          </span>
                        ))}
                      </div>
                    </div>

                    {/* Catalog Action Button */}
                    <div className="flex min-w-0 flex-wrap items-center gap-2">
                      {alreadyInstalled ? (
                        <button
                          type="button"
                          onClick={() => setTab('installed')}
                          className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold"
                        >
                          <CheckIcon size={14} />
                          <span>
                            {copy('نصب‌شده — مشاهده', 'View installed model')}
                          </span>
                        </button>
                      ) : dl ? (
                        <button
                          type="button"
                          onClick={() => void cancelDownload(item.id)}
                          className="fyby-tabular-nums inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/60 bg-ruby-soft px-3.5 py-2 text-xs font-semibold text-ink-primary transition-[transform,background-color,border-color,color] duration-150 hover:border-gold-hairline hover:bg-ruby hover:text-ink-on-accent active:scale-[0.98]"
                        >
                          <StopIcon size={13} />
                          <span>
                            {copy('توقف موقت (', 'Pause (')}
                            {formatDigits(`${dl.percent.toFixed(1)}%`, numerals)})
                          </span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          onClick={() => {
                            if (desktopActionAvailable()) {
                              void downloadCatalogModel(item.id);
                            }
                          }}
                          className="fyby-velvet-btn inline-flex items-center gap-2 rounded-xl px-4 py-2 text-xs font-semibold"
                        >
                          <DownloadIcon size={15} />
                          <span>
                            {partialFile
                              ? copy('ادامه دانلود', 'Resume download')
                              : copy(
                                  'دانلود از HuggingFace',
                                  'Download from Hugging Face',
                                )}
                          </span>
                        </button>
                      )}
                    </div>
                  </div>

                  {/* Sleek Gradient Download Progress Track */}
                  {dl && (
                    <div className="fyby-inset-well mt-4 space-y-2 rounded-xl p-3">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-ui-11">
                        <span className="font-semibold text-turquoise-bright">
                          {dl.stage === 'verifying'
                            ? copy(
                                'در حال تأیید یکپارچگی فایل (SHA-256)…',
                                'Verifying file checksum (SHA-256)…',
                              )
                            : copy('در حال دریافت فایل GGUF…', 'Downloading GGUF…')}
                        </span>
                        <span className="fyby-tabular-nums font-bold text-gold-bright">
                          {formatDigits(`${dl.percent.toFixed(1)}%`, numerals)}
                        </span>
                      </div>
                      <div className="fyby-progress-track h-2.5 w-full rounded-full">
                        <div
                          className="fyby-progress-fill h-full rounded-full"
                          style={{ width: `${clampedPercent}%` }}
                        />
                      </div>
                      <div className="fyby-tabular-nums flex flex-wrap justify-between gap-2 text-ui-11 text-ink-secondary">
                        <span>
                          {formatBytes(dl.downloadedBytes, locale, numerals)}
                          {dl.totalBytes
                            ? ` / ${formatBytes(dl.totalBytes, locale, numerals)}`
                            : ''}
                        </span>
                        <span>
                          {formatSpeed(dl.speedBytesPerSec, locale, numerals)}
                          {dl.etaSeconds
                            ? ` • ${copy('زمان باقی‌مانده', 'remaining')} ${formatEta(dl.etaSeconds, locale, numerals)}`
                            : ''}
                        </span>
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Delete Model Profile Dialog with Optional Disk File Cleanup (inside top-layer StudioDialog) */}
      {deleteTarget && (
        <div
          id="fyby-delete-model-dialog-backdrop"
          className="fyby-modal-backdrop fixed inset-0 z-[60] flex items-center justify-center p-4"
          onClick={(e) => {
            if (e.target === e.currentTarget && !deleting) {
              setDeleteTarget(null);
              setDeleteDiskFile(false);
            }
          }}
        >
          <div
            ref={deleteDialogRef}
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="fyby-delete-model-title"
            className="fyby-modal-shell wool-host relative flex w-full max-w-md flex-col overflow-hidden rounded-2xl"
          >
            <WoolSurface />
            <div className="relative z-10 flex items-start justify-between gap-3 border-b border-gold-hairline/40 px-5 py-4">
              <h3
                id="fyby-delete-model-title"
                className="brand-heading text-sm font-bold text-gold"
              >
                {isEn ? 'Delete Model Profile' : 'حذف پروفایل مدل'}
              </h3>
              <button
                type="button"
                disabled={deleting}
                onClick={() => {
                  setDeleteTarget(null);
                  setDeleteDiskFile(false);
                }}
                aria-label={dict.close}
                className="fyby-ghost-btn rounded-lg p-1.5 text-ink-secondary disabled:opacity-40"
              >
                <CloseIcon size={15} />
              </button>
            </div>

            <div className="relative z-10 space-y-3.5 px-5 py-4 text-xs">
              <p className="leading-6 text-ink-secondary">
                {isEn
                  ? `Remove “${deleteTarget.name || deleteTarget.displayNameFa}” from your installed models list?`
                  : `آیا می‌خواهید مدل «${deleteTarget.displayNameFa}» را از فهرست مدل‌های ثبت‌شده حذف کنید؟`}
              </p>

              <label className="fyby-inset-well flex cursor-pointer items-start gap-2.5 rounded-xl p-3">
                <PackCheckbox
                  id="fyby-delete-model-disk-checkbox"
                  checked={deleteDiskFile}
                  disabled={deleting}
                  onChange={(e) => setDeleteDiskFile(e.target.checked)}
                  className="mt-0.5"
                />
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="font-semibold text-ink-primary">
                    {isEn
                      ? `Also delete GGUF file from disk (reclaim ${formatBytes(deleteTarget.sizeBytes, locale, numerals)})`
                      : `فایل GGUF را نیز از روی دیسک پاک کن (آزادسازی ${formatBytes(deleteTarget.sizeBytes, locale, numerals)})`}
                  </div>
                  <div
                    dir="ltr"
                    title={deleteTarget.filePath}
                    className="bidi-ltr-isolate truncate font-mono text-ui-10 text-ink-muted"
                  >
                    {deleteTarget.filePath}
                  </div>
                </div>
              </label>
            </div>

            <div className="relative z-10 flex items-center justify-end gap-2.5 border-t border-border-subtle px-5 py-3.5 text-xs">
              <button
                type="button"
                disabled={deleting}
                onClick={() => {
                  setDeleteTarget(null);
                  setDeleteDiskFile(false);
                }}
                className="fyby-ghost-btn rounded-xl border border-border-subtle px-4 py-2 font-semibold text-ink-secondary hover:text-ink-primary disabled:opacity-40"
              >
                {dict.cancel}
              </button>
              <button
                type="button"
                id="fyby-confirm-delete-model-btn"
                disabled={deleting}
                onClick={() => void handleConfirmDelete()}
                className="fyby-velvet-btn inline-flex items-center gap-2 rounded-xl px-4 py-2 font-semibold disabled:opacity-50"
              >
                <TrashIcon size={14} />
                <span>
                  {deleting
                    ? isEn
                      ? 'Deleting…'
                      : 'در حال حذف…'
                    : deleteDiskFile
                      ? isEn
                        ? 'Delete Profile & File'
                        : 'حذف پروفایل و فایل'
                      : dict.delete}
                </span>
              </button>
            </div>
          </div>
        </div>
      )}
    </StudioDialog>
  );
}
