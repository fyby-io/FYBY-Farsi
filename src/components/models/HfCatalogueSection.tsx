import { useCallback, useEffect, useRef, useState } from 'react';

import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { PackSelect } from '@/components/dialogs/PackFormControls';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import {
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  DownloadIcon,
  GlobeIcon,
  RefreshIcon,
  SearchIcon,
  SettingsIcon,
  StopIcon,
} from '@/components/icons/PersianIcons';
import { formatBytes, formatDigits, formatEta, formatSpeed } from '@/lib/persian';
import { extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type {
  DownloadProgressEvent,
  ErrorPayload,
  HfGgufFileOption,
  HfModelSummary,
  HfRepoInspection,
  HfSortOption,
  ModelProfile,
  PartialDownloadInfo,
} from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';

export type CatalogueSourceFilter = 'curated' | 'huggingface';
export type GpuFitTier = 'full' | 'partial' | 'cpu';

export const HF_SEARCH_DEBOUNCE_MS = 350;

export function getGpuFitTier(gpuVramMb: number, minVramMb: number): GpuFitTier {
  if (gpuVramMb >= minVramMb) return 'full';
  if (gpuVramMb > 0) return 'partial';
  return 'cpu';
}

const REPO_SEGMENT_RE = /^[A-Za-z0-9._-]{1,128}$/;

function isValidRepoSegment(seg: string): boolean {
  return seg !== '.' && seg !== '..' && REPO_SEGMENT_RE.test(seg);
}

/**
 * Detects whether a search bar string is a direct HuggingFace `owner/repo` identifier
 * or full HuggingFace / configured mirror URL. Returns normalized `owner/repo` or null.
 */
export function detectDirectHfRepoId(input: string, hfMirror?: string): string | null {
  const trimmed = input.trim();
  if (!trimmed || /\s/.test(trimmed)) return null;

  if (/^https?:\/\//i.test(trimmed)) {
    try {
      const parsed = new URL(trimmed);
      const host = parsed.hostname.toLowerCase();
      let mirrorHost: string | null = null;
      if (hfMirror?.trim()) {
        const raw = hfMirror.trim();
        const withScheme = /^https?:\/\//i.test(raw) ? raw : `https://${raw}`;
        try {
          mirrorHost = new URL(withScheme).hostname.toLowerCase();
        } catch {
          mirrorHost = null;
        }
      }
      const isHfHost =
        host === 'huggingface.co' ||
        host === 'www.huggingface.co' ||
        host.endsWith('.huggingface.co') ||
        (mirrorHost !== null && host === mirrorHost);
      if (!isHfHost) return null;

      const segments = parsed.pathname.split('/').filter(Boolean);
      if (segments.length < 2) return null;
      const offset = segments[0].toLowerCase() === 'models' && segments.length >= 3 ? 1 : 0;
      const owner = segments[offset];
      const repo = segments[offset + 1];
      if (owner && repo && isValidRepoSegment(owner) && isValidRepoSegment(repo)) {
        return `${owner}/${repo}`;
      }
      return null;
    } catch {
      return null;
    }
  }

  const cleaned = trimmed.replace(/^\/+|\/+$/g, '');
  const parts = cleaned.split('/');
  if (parts.length !== 2) return null;
  const [owner, repo] = parts;
  if (isValidRepoSegment(owner) && isValidRepoSegment(repo)) {
    return `${owner}/${repo}`;
  }
  return null;
}

export type HfErrorKind = 'gated' | 'not_found' | 'rate_limited' | 'offline' | 'generic';

export function classifyHfError(payload: ErrorPayload): HfErrorKind {
  const text = `${payload.message} ${payload.messageFa}`.toLowerCase();
  if (text.includes('http 401') || text.includes('http 403') || text.includes('401/403')) {
    return 'gated';
  }
  if (text.includes('http 404')) {
    return 'not_found';
  }
  if (text.includes('http 429') || text.includes('rate limit')) {
    return 'rate_limited';
  }
  if (
    text.includes('dns') ||
    text.includes('failed to lookup') ||
    text.includes('connection refused') ||
    text.includes('network') ||
    text.includes('error sending request') ||
    text.includes('timed out') ||
    text.includes('آفلاین')
  ) {
    return 'offline';
  }
  return 'generic';
}

export function buildHfDownloadId(repoId: string, filename: string): string {
  return `hf:${repoId}:${filename}`;
}

export function hfRepoStorageSlug(repoId: string): string {
  return repoId
    .trim()
    .replace(/\//g, '--')
    .replace(/[. ]+$/, '')
    .toLowerCase();
}

function isGenericGgufFilename(lowerName: string): boolean {
  return (
    lowerName.includes('mmproj') ||
    /^model(?:[-._]|$)/.test(lowerName) ||
    /^ggml-model(?:[-._]|$)/.test(lowerName)
  );
}

function findMatchingPartial(
  repoId: string,
  opt: HfGgufFileOption,
  partialDownloads: PartialDownloadInfo[],
): PartialDownloadInfo | undefined {
  const slug = hfRepoStorageSlug(repoId);
  const names = (opt.shards.length > 0 ? opt.shards.map((s) => s.filename) : [opt.filename]).map(
    (n) => n.toLowerCase(),
  );
  return partialDownloads.find((p) => {
    const normPath = p.path.replace(/\\/g, '/').toLowerCase();
    const normFile = p.filename.toLowerCase();
    const nameMatches = names.some((name) => normFile === `${name}.part`);
    if (!nameMatches) return false;
    if (normPath.includes('/hf/')) {
      return normPath.includes(`/hf/${slug}/`);
    }
    return !names.some((name) => isGenericGgufFilename(name));
  });
}

export function isOptionInstalled(
  repoId: string,
  opt: HfGgufFileOption,
  profiles: ModelProfile[],
): boolean {
  const slug = hfRepoStorageSlug(repoId);
  const target = opt.filename.toLowerCase();
  const scopedSuffix = `/hf/${slug}/${target}`;
  const generic = isGenericGgufFilename(target);

  return profiles.some((p) => {
    const rawPath = opt.isMmproj ? p.mmprojPath : p.filePath;
    if (!rawPath) return false;
    const normalized = rawPath.replace(/\\/g, '/').toLowerCase();
    if (normalized.includes('/hf/')) {
      return normalized.endsWith(scopedSuffix);
    }
    if (generic) return false;
    return normalized.endsWith(`/${target}`) || normalized === target;
  });
}

function formatCompactCount(count: number, numerals: 'persian' | 'latin'): string {
  if (count >= 1_000_000) {
    return `${formatDigits((count / 1_000_000).toFixed(1), numerals)}M`;
  }
  if (count >= 1_000) {
    return `${formatDigits((count / 1_000).toFixed(1), numerals)}K`;
  }
  return formatDigits(count, numerals);
}

interface HfErrorBannerProps {
  error: ErrorPayload;
  onRetry?: () => void;
  onOpenHfSettings: () => void;
}

function HfErrorBanner({ error, onRetry, onOpenHfSettings }: HfErrorBannerProps) {
  const copy = useDialogCopy();
  const kind = classifyHfError(error);

  const headline =
    kind === 'gated'
      ? copy(
          'دسترسی به این مخزن محدود است (HTTP 401/403)',
          'Gated or unauthorized repository (HTTP 401/403)',
        )
      : kind === 'not_found'
        ? copy(
            'مخزن یا فایل مورد نظر یافت نشد (HTTP 404)',
            'Repository or file not found (HTTP 404)',
          )
        : kind === 'rate_limited'
          ? copy(
              'محدودیت نرخ درخواست HuggingFace فعال شده است (HTTP 429)',
              'Hugging Face rate limit reached (HTTP 429)',
            )
          : kind === 'offline'
            ? copy(
                'اتصال به HuggingFace برقرار نشد (حالت آفلاین یا خطای شبکه)',
                'Unable to reach Hugging Face (offline or network error)',
              )
            : copy(error.messageFa, error.message);

  const detail =
    kind === 'gated'
      ? copy(
          'برای دسترسی به مدل‌های محدود، توکن HuggingFace (HF Token) را در «تنظیمات ← سخت‌افزار» وارد کرده و شرایط مدل را بپذیرید.',
          'Add your Hugging Face access token (HF Token) in Settings → Hardware and accept the model license on Hugging Face.',
        )
      : kind === 'not_found'
        ? copy(
            'شناسه مخزن (owner/repo) یا نشانی واردشده را بررسی کنید.',
            'Check the owner/repo identifier or URL and try again.',
          )
        : kind === 'rate_limited'
          ? copy(
              'چند لحظه صبر کرده و دوباره تلاش کنید، یا برای سهمیه بالاتر HF Token خود را در تنظیمات وارد نمایید.',
              'Wait a moment and retry, or configure an HF Token in Settings for higher rate limits.',
            )
          : kind === 'offline'
            ? copy(
                'اتصال اینترنت، VPN/پروکسی یا آینه دانلود (HF Mirror) را بررسی کنید. برگزیده‌های فارسی همچنان در دسترس هستند.',
                'Check your internet connection, proxy/VPN, or HF Mirror in Settings. Curated Farsi picks remain available offline.',
              )
            : copy(error.suggestionFa ?? error.messageFa, error.suggestionEn ?? error.message);

  return (
    <div
      role="alert"
      data-hf-error-kind={kind}
      className="fyby-card rounded-2xl border-ruby-bright/50 bg-ruby-soft/20 p-4 text-xs"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="font-bold text-ink-primary">{headline}</div>
          <p className="leading-6 text-ink-secondary">{detail}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {(kind === 'gated' || kind === 'offline' || kind === 'rate_limited') && (
            <button
              type="button"
              onClick={onOpenHfSettings}
              className="fyby-card-interactive inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold text-gold"
            >
              <SettingsIcon size={13} />
              <span>
                {kind === 'gated'
                  ? copy('تنظیم توکن HF', 'Configure HF Token')
                  : copy('تنظیمات توکن و میرور', 'HF Token & Mirror')}
              </span>
            </button>
          )}
          {onRetry && (
            <button
              type="button"
              onClick={onRetry}
              className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-3 py-1.5 text-ui-11 font-semibold text-ink-primary"
            >
              <RefreshIcon size={13} />
              <span>{copy('تلاش مجدد', 'Retry')}</span>
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

interface QuantizationPickerProps {
  repoId: string;
  inspection: HfRepoInspection | null;
  loading: boolean;
  error: ErrorPayload | null;
  gpuVram: number;
  profiles: ModelProfile[];
  downloads: Record<string, DownloadProgressEvent>;
  partialDownloads: PartialDownloadInfo[];
  onRetry: () => void;
  onOpenHfSettings: () => void;
  onViewInstalled: () => void;
}

function QuantizationPicker({
  repoId,
  inspection,
  loading,
  error,
  gpuVram,
  profiles,
  downloads,
  partialDownloads,
  onRetry,
  onOpenHfSettings,
  onViewInstalled,
}: QuantizationPickerProps) {
  const copy = useDialogCopy();
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const downloadHfModel = useModelStore((s) => s.downloadHfModel);
  const cancelDownload = useModelStore((s) => s.cancelDownload);

  const [selectedMmprojRfile, setSelectedMmprojRfile] = useState<string>('');

  const allFiles = inspection?.files ?? [];
  const modelFiles = allFiles.filter((f) => !f.isMmproj);
  const mmprojFiles = allFiles.filter((f) => f.isMmproj);

  if (loading) {
    return (
      <div className="fyby-inset-well mt-3 rounded-xl px-3.5 py-3 text-xs text-ink-secondary">
        {copy('در حال دریافت فهرست فایل‌های GGUF از مخزن…', 'Loading GGUF files from repository…')}
      </div>
    );
  }

  if (error) {
    return (
      <div className="mt-3">
        <HfErrorBanner error={error} onRetry={onRetry} onOpenHfSettings={onOpenHfSettings} />
      </div>
    );
  }

  if (!inspection) return null;

  if (allFiles.length === 0) {
    return (
      <div className="fyby-inset-well mt-3 rounded-xl px-3.5 py-3 text-xs text-ink-secondary">
        {copy(
          'هیچ فایل GGUF در شاخه اصلی (main) این مخزن یافت نشد.',
          'No GGUF files were found on the main branch of this repository.',
        )}
      </div>
    );
  }

  const chosenMmproj = mmprojFiles.find((m) => m.rfilename === selectedMmprojRfile) ?? null;

  const renderFileRow = (opt: HfGgufFileOption) => {
    const dlId = buildHfDownloadId(repoId, opt.filename);
    const dl = downloads[dlId];
    const installed = isOptionInstalled(repoId, opt, profiles);
    const partial = !installed ? findMatchingPartial(repoId, opt, partialDownloads) : undefined;
    const fitTier = getGpuFitTier(gpuVram, opt.minVramMb);
    const minVramGb = Math.max(1, Math.round(opt.minVramMb / 1024));
    const clampedPercent = dl ? Math.min(100, Math.max(0, dl.percent)) : 0;

    return (
      <div
        key={opt.id}
        data-hf-quant-row={opt.quantization}
        className={`fyby-inset-well rounded-xl p-3 transition-colors ${
          dl ? 'ring-1 ring-gold-active/60' : ''
        }`}
      >
        <div className="grid min-w-0 gap-2.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center">
          <div className="min-w-0 space-y-1.5">
            <div className="flex flex-wrap items-center gap-1.5">
              <span
                dir="ltr"
                className="fyby-gold-pill bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
              >
                {opt.quantization}
              </span>
              {opt.isMmproj && (
                <span className="fyby-teal-pill rounded-md px-2 py-0.5 text-ui-10 font-semibold">
                  {copy('پروژکتور بینایی (mmproj)', 'Vision mmproj')}
                </span>
              )}
              {opt.shardCount > 1 && (
                <span className="fyby-tabular-nums rounded-md border border-border-subtle bg-surface/80 px-2 py-0.5 text-ui-10 font-medium text-ink-secondary">
                  {copy(
                    `${formatDigits(opt.shardCount, numerals)} بخش (Split GGUF)`,
                    `${formatDigits(opt.shardCount, numerals)} shards`,
                  )}
                </span>
              )}
              <span className="fyby-tabular-nums rounded-md border border-border-subtle bg-surface/70 px-2 py-0.5 text-ui-10 font-semibold text-ink-primary">
                {formatBytes(opt.sizeBytes, locale, numerals)}
              </span>

              {/* GPU Fit Badge */}
              {!opt.isMmproj &&
                (fitTier === 'full' ? (
                  <span
                    data-gpu-fit="full"
                    className="fyby-teal-pill inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold"
                  >
                    <span className="h-1.5 w-1.5 rounded-full bg-turquoise-bright" />
                    <span>{copy('سازگار کامل با GPU', 'Fits GPU')}</span>
                  </span>
                ) : fitTier === 'partial' ? (
                  <span
                    data-gpu-fit="partial"
                    className="fyby-gold-pill fyby-tabular-nums inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold"
                  >
                    <span className="h-1.5 w-1.5 rounded-full bg-gold-bright" />
                    <span>
                      {copy('بارگذاری جزئی GPU •', 'Partial GPU ·')}{' '}
                      {formatDigits(minVramGb, numerals)} {copy('گیگابایت', 'GB')}
                    </span>
                  </span>
                ) : (
                  <span
                    data-gpu-fit="cpu"
                    className="fyby-tabular-nums inline-flex items-center gap-1 rounded-full border border-border-subtle bg-surface/70 px-2 py-0.5 text-ui-10 font-medium text-ink-secondary"
                  >
                    <span className="h-1.5 w-1.5 rounded-full bg-ink-muted" />
                    <span>
                      {copy('اجرای CPU •', 'CPU ·')} {formatDigits(minVramGb, numerals)}{' '}
                      {copy('گیگابایت', 'GB')}
                    </span>
                  </span>
                ))}

              {partial && !dl && (
                <span
                  data-partial-badge="true"
                  className="fyby-gold-pill fyby-tabular-nums rounded-full px-2 py-0.5 text-ui-10 font-semibold"
                >
                  {copy(
                    `نیمه‌تمام • ${formatBytes(partial.bytes, locale, numerals)}`,
                    `Partial · ${formatBytes(partial.bytes, locale, numerals)}`,
                  )}
                </span>
              )}
            </div>

            <div
              dir="ltr"
              title={opt.rfilename}
              className="bidi-ltr-isolate truncate font-mono text-ui-11 text-ink-secondary rtl:text-right"
            >
              {opt.displayName}
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {installed ? (
              <button
                type="button"
                onClick={onViewInstalled}
                className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
              >
                <CheckIcon size={13} />
                <span>{copy('نصب‌شده', 'Installed')}</span>
              </button>
            ) : dl ? (
              <button
                type="button"
                onClick={() => void cancelDownload(dlId)}
                className="fyby-tabular-nums inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/60 bg-ruby-soft px-3 py-1.5 text-ui-11 font-semibold text-ink-primary hover:bg-ruby hover:text-ink-on-accent"
              >
                <StopIcon size={12} />
                <span>
                  {copy('توقف (', 'Pause (')}
                  {formatDigits(`${dl.percent.toFixed(1)}%`, numerals)})
                </span>
              </button>
            ) : (
              <button
                type="button"
                onClick={() => {
                  if (!desktopActionAvailable()) return;
                  void downloadHfModel({
                    downloadId: dlId,
                    repoId,
                    rfilename: opt.rfilename,
                    displayName: `${repoId.split('/')[1] ?? repoId} (${opt.quantization})`,
                    sizeBytes: opt.sizeBytes,
                    sha256: opt.sha256,
                    shards: opt.shards,
                    mmprojRfilename: !opt.isMmproj ? (chosenMmproj?.rfilename ?? null) : null,
                    mmprojSizeBytes: !opt.isMmproj ? (chosenMmproj?.sizeBytes ?? null) : null,
                    mmprojSha256: !opt.isMmproj ? (chosenMmproj?.sha256 ?? null) : null,
                  });
                }}
                className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-ui-11 font-semibold"
              >
                <DownloadIcon size={13} />
                <span>{partial ? copy('ادامه دانلود', 'Resume') : copy('دانلود', 'Download')}</span>
              </button>
            )}
          </div>
        </div>

        {dl && (
          <div className="mt-2.5 space-y-1.5 border-t border-border-subtle/70 pt-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2 text-ui-10">
              <span className="font-semibold text-turquoise-bright">
                {dl.stage === 'verifying'
                  ? copy('در حال تأیید یکپارچگی فایل (SHA-256)…', 'Verifying checksum (SHA-256)…')
                  : copy('در حال دریافت فایل GGUF…', 'Downloading GGUF…')}
              </span>
              <span className="fyby-tabular-nums font-bold text-gold-bright">
                {formatDigits(`${dl.percent.toFixed(1)}%`, numerals)}
              </span>
            </div>
            <div className="fyby-progress-track h-2 w-full rounded-full">
              <div
                className="fyby-progress-fill h-full rounded-full"
                style={{ width: `${clampedPercent}%` }}
              />
            </div>
            <div className="fyby-tabular-nums flex flex-wrap justify-between gap-2 text-ui-10 text-ink-secondary">
              <span>
                {formatBytes(dl.downloadedBytes, locale, numerals)}
                {dl.totalBytes ? ` / ${formatBytes(dl.totalBytes, locale, numerals)}` : ''}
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
  };

  return (
    <div className="mt-3 space-y-2.5 border-t border-gold-hairline/35 pt-3">
      {mmprojFiles.length > 0 && modelFiles.length > 0 && (
        <div className="fyby-inset-well flex flex-wrap items-center justify-between gap-2 rounded-xl px-3 py-2 text-ui-11">
          <label
            htmlFor={`fyby-mmproj-select-${repoId}`}
            className="font-medium text-ink-secondary"
          >
            {copy(
              'پیوست خودکار پروژکتور بینایی (mmproj) همراه مدل:',
              'Bundle vision projector (mmproj) with download:',
            )}
          </label>
          <PackSelect
            id={`fyby-mmproj-select-${repoId}`}
            value={selectedMmprojRfile}
            onChange={(e) => setSelectedMmprojRfile(e.target.value)}
            className="rounded-lg border border-border-subtle bg-surface px-2.5 py-1 text-ui-11 text-ink-primary outline-none"
          >
            <option value="">{copy('بدون mmproj (فقط متن)', 'None (text only)')}</option>
            {mmprojFiles.map((m) => (
              <option key={m.id} value={m.rfilename}>
                {`${m.filename} (${formatBytes(m.sizeBytes, locale, numerals)})`}
              </option>
            ))}
          </PackSelect>
        </div>
      )}

      <div className="space-y-2">{modelFiles.map(renderFileRow)}</div>

      {mmprojFiles.length > 0 && (
        <div className="space-y-2 pt-1">
          <div className="text-ui-10 font-semibold text-ink-muted">
            {copy(
              'فایل‌های پروژکتور بینایی (mmproj — همراه مدل زبانی پیوست می‌شوند)',
              'Vision projector files (mmproj — bundle with an LLM above)',
            )}
          </div>
          {mmprojFiles.map((opt) => {
            const installed = isOptionInstalled(repoId, opt, profiles);
            return (
              <div
                key={opt.id}
                data-hf-mmproj-row={opt.filename}
                className="fyby-inset-well rounded-xl p-3"
              >
                <div className="grid min-w-0 gap-2.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center">
                  <div className="min-w-0 space-y-1.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span
                        dir="ltr"
                        className="fyby-gold-pill bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
                      >
                        {opt.quantization}
                      </span>
                      <span className="fyby-teal-pill rounded-md px-2 py-0.5 text-ui-10 font-semibold">
                        {copy('پروژکتور بینایی (mmproj)', 'Vision mmproj')}
                      </span>
                      <span className="fyby-tabular-nums rounded-md border border-border-subtle bg-surface/70 px-2 py-0.5 text-ui-10 font-semibold text-ink-primary">
                        {formatBytes(opt.sizeBytes, locale, numerals)}
                      </span>
                    </div>
                    <div
                      dir="ltr"
                      title={opt.rfilename}
                      className="bidi-ltr-isolate truncate font-mono text-ui-11 text-ink-secondary rtl:text-right"
                    >
                      {opt.displayName}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center">
                    {installed ? (
                      <span className="fyby-teal-pill inline-flex items-center gap-1 rounded-xl px-2.5 py-1 text-ui-10 font-semibold">
                        <CheckIcon size={12} />
                        <span>{copy('پیوست‌شده', 'Bundled')}</span>
                      </span>
                    ) : (
                      <span className="rounded-xl border border-border-subtle bg-surface/70 px-2.5 py-1 text-ui-10 font-medium text-ink-muted">
                        {modelFiles.length > 0
                          ? copy('از منوی بالا پیوست کنید', 'Select in bundle menu above')
                          : copy('نیازمند مدل زبانی GGUF', 'Requires an LLM GGUF model')}
                      </span>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export interface HfCatalogueControlsProps {
  sourceFilter: CatalogueSourceFilter;
  onSourceFilterChange: (next: CatalogueSourceFilter) => void;
  gpuVram: number;
  profiles: ModelProfile[];
  downloads: Record<string, DownloadProgressEvent>;
  partialDownloads: PartialDownloadInfo[];
  onOpenHfSettings: () => void;
  onViewInstalled: () => void;
}

export function HfCatalogueSection({
  sourceFilter,
  onSourceFilterChange,
  gpuVram,
  profiles,
  downloads,
  partialDownloads,
  onOpenHfSettings,
  onViewInstalled,
}: HfCatalogueControlsProps) {
  const copy = useDialogCopy();
  const numerals = useSettingsStore((s) => s.numerals);
  const hfMirror = useSettingsStore((s) => s.hfMirror);
  const searchHfModels = useModelStore((s) => s.searchHfModels);
  const inspectHfRepo = useModelStore((s) => s.inspectHfRepo);

  const [queryInput, setQueryInput] = useState('');
  const [sort, setSort] = useState<HfSortOption>('downloads');
  const [searchResults, setSearchResults] = useState<HfModelSummary[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<ErrorPayload | null>(null);
  const [hasSearched, setHasSearched] = useState(false);

  const [directRepoId, setDirectRepoId] = useState<string | null>(null);
  const [expandedRepoId, setExpandedRepoId] = useState<string | null>(null);
  const [inspections, setInspections] = useState<Record<string, HfRepoInspection>>({});
  const [inspectLoadingRepo, setInspectLoadingRepo] = useState<string | null>(null);
  const [inspectErrors, setInspectErrors] = useState<Record<string, ErrorPayload>>({});

  const searchReqIdRef = useRef(0);
  const inspectReqIdRef = useRef<Record<string, number>>({});
  const inFlightInspectRef = useRef<Set<string>>(new Set());

  const runInspect = useCallback(
    async (repoId: string, options?: { force?: boolean }) => {
      if (!isTauriRuntime()) {
        setInspectErrors((prev) => ({
          ...prev,
          [repoId]: {
            code: 'DOWNLOAD_FAILED',
            message: 'Hugging Face inspection is available in the desktop app.',
            messageFa: 'بررسی مخازن HuggingFace در نسخه دسکتاپ فعال است.',
            recoverable: true,
            suggestionFa: null,
            suggestionEn: null,
          },
        }));
        return;
      }

      if (!options?.force && inFlightInspectRef.current.has(repoId)) {
        return;
      }

      const nextId = (inspectReqIdRef.current[repoId] ?? 0) + 1;
      inspectReqIdRef.current[repoId] = nextId;
      inFlightInspectRef.current.add(repoId);
      setInspectLoadingRepo(repoId);
      setInspectErrors((prev) => {
        const next = { ...prev };
        delete next[repoId];
        return next;
      });

      try {
        const result = await inspectHfRepo(repoId);
        if (inspectReqIdRef.current[repoId] !== nextId) return;
        setInspections((prev) => ({ ...prev, [result.repoId]: result, [repoId]: result }));
      } catch (err) {
        if (inspectReqIdRef.current[repoId] !== nextId) return;
        setInspectErrors((prev) => ({ ...prev, [repoId]: extractErrorPayload(err) }));
      } finally {
        if (inspectReqIdRef.current[repoId] === nextId) {
          inFlightInspectRef.current.delete(repoId);
          setInspectLoadingRepo((curr) => (curr === repoId ? null : curr));
        }
      }
    },
    [inspectHfRepo],
  );

  const runSearch = useCallback(
    async (q: string, sortBy: HfSortOption) => {
      const reqId = ++searchReqIdRef.current;
      setSearching(true);
      setSearchError(null);
      setHasSearched(true);

      try {
        const results = await searchHfModels({
          query: q.trim() || null,
          sort: sortBy,
          limit: 20,
        });
        if (searchReqIdRef.current !== reqId) return;
        setSearchResults(results);
      } catch (err) {
        if (searchReqIdRef.current !== reqId) return;
        setSearchError(extractErrorPayload(err));
      } finally {
        if (searchReqIdRef.current === reqId) {
          setSearching(false);
        }
      }
    },
    [searchHfModels],
  );

  const inspectionsRef = useRef(inspections);
  inspectionsRef.current = inspections;
  const onSourceFilterChangeRef = useRef(onSourceFilterChange);
  onSourceFilterChangeRef.current = onSourceFilterChange;

  // Debounced search & immediate direct-repo / URL detection
  useEffect(() => {
    const trimmed = queryInput.trim();
    const detected = detectDirectHfRepoId(trimmed, hfMirror);

    if (detected) {
      // Cancel any in-flight keyword search
      searchReqIdRef.current += 1;
      setSearching(false);
      setSearchError(null);
      setDirectRepoId(detected);
      setExpandedRepoId(detected);
      if (sourceFilter !== 'huggingface') {
        onSourceFilterChangeRef.current('huggingface');
      }
      if (!inspectionsRef.current[detected] && !inFlightInspectRef.current.has(detected)) {
        void runInspect(detected);
      }
      return;
    }

    setDirectRepoId(null);

    if (trimmed.length > 0 && sourceFilter !== 'huggingface') {
      onSourceFilterChangeRef.current('huggingface');
    }

    if (sourceFilter !== 'huggingface' && trimmed.length === 0) {
      return;
    }

    const timer = window.setTimeout(() => {
      void runSearch(trimmed, sort);
    }, HF_SEARCH_DEBOUNCE_MS);

    return () => {
      window.clearTimeout(timer);
    };
  }, [queryInput, sort, sourceFilter, hfMirror, runInspect, runSearch]);

  const handleToggleRepo = (repoId: string) => {
    if (expandedRepoId === repoId) {
      setExpandedRepoId(null);
      return;
    }
    setExpandedRepoId(repoId);
    if (!inspections[repoId]) {
      void runInspect(repoId);
    }
  };

  const handleSubmitImmediate = () => {
    const trimmed = queryInput.trim();
    const detected = detectDirectHfRepoId(trimmed, hfMirror);
    if (detected) {
      setDirectRepoId(detected);
      setExpandedRepoId(detected);
      onSourceFilterChange('huggingface');
      void runInspect(detected, { force: true });
      return;
    }
    onSourceFilterChange('huggingface');
    void runSearch(trimmed, sort);
  };

  const handleClearSearch = () => {
    searchReqIdRef.current += 1;
    setQueryInput('');
    setDirectRepoId(null);
    setSearchError(null);
    setSearching(false);
    onSourceFilterChange('curated');
  };

  return (
    <div className="space-y-3">
      {/* Search Bar & Direct Repo / URL Input */}
      <div className="fyby-card rounded-2xl p-3.5 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="fyby-inset-well flex min-w-0 flex-1 items-center gap-2 rounded-xl px-3 py-2">
            <SearchIcon size={15} className="shrink-0 text-ink-muted" />
            <input
              id="fyby-hf-search-input"
              type="text"
              dir="auto"
              value={queryInput}
              onChange={(e) => setQueryInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  handleSubmitImmediate();
                }
              }}
              placeholder={copy(
                'جستجو در HuggingFace (مثلاً Qwen، Gemma) یا جای‌گذاری owner/repo یا لینک…',
                'Search Hugging Face GGUF models or paste owner/repo or URL…',
              )}
              className="min-w-0 flex-1 bg-transparent text-xs text-ink-primary placeholder:text-ink-muted outline-none"
            />
            {queryInput && (
              <button
                type="button"
                onClick={handleClearSearch}
                aria-label={copy('پاک کردن جستجو', 'Clear search')}
                className="fyby-ghost-btn rounded-lg p-1 text-ink-muted hover:text-ink-primary"
              >
                <CloseIcon size={13} />
              </button>
            )}
          </div>

          {sourceFilter === 'huggingface' && !directRepoId && (
            <PackSelect
              id="fyby-hf-sort-select"
              aria-label={copy('مرتب‌سازی نتایج', 'Sort results')}
              value={sort}
              onChange={(e) => setSort(e.target.value as HfSortOption)}
              className="fyby-inset-well rounded-xl px-3 py-2 text-xs font-medium text-ink-primary outline-none"
            >
              <option value="downloads" className="bg-surface text-ink-primary">
                {copy('پردانلودترین', 'Most downloaded')}
              </option>
              <option value="likes" className="bg-surface text-ink-primary">
                {copy('محبوب‌ترین', 'Most liked')}
              </option>
              <option value="lastModified" className="bg-surface text-ink-primary">
                {copy('جدیدترین', 'Recently updated')}
              </option>
            </PackSelect>
          )}
        </div>

        {/* Filter Pills: Curated Farsi Picks vs HuggingFace Hub */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <fieldset
            className="flex min-w-0 flex-wrap items-center gap-2"
            aria-label={copy('منبع مدل‌ها', 'Model source')}
          >
            <button
              type="button"
              id="fyby-filter-curated"
              aria-pressed={sourceFilter === 'curated'}
              onClick={() => {
                setDirectRepoId(null);
                if (queryInput.trim()) {
                  setQueryInput('');
                }
                onSourceFilterChange('curated');
              }}
              className={`rounded-xl px-3 py-1.5 text-ui-11 font-semibold transition-colors ${
                sourceFilter === 'curated'
                  ? 'fyby-gold-pill ring-1 ring-gold-active/60'
                  : 'fyby-ghost-btn border border-border-subtle text-ink-secondary hover:text-ink-primary'
              }`}
            >
              {copy('برگزیده‌های فارسی (آفلاین)', 'Curated Farsi Picks')}
            </button>
            <button
              type="button"
              id="fyby-filter-huggingface"
              aria-pressed={sourceFilter === 'huggingface'}
              onClick={() => onSourceFilterChange('huggingface')}
              className={`inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold transition-colors ${
                sourceFilter === 'huggingface'
                  ? 'fyby-teal-pill ring-1 ring-turquoise-bright/60'
                  : 'fyby-ghost-btn border border-border-subtle text-ink-secondary hover:text-ink-primary'
              }`}
            >
              <GlobeIcon size={13} />
              <span>{copy('مرورگر HuggingFace Hub', 'Hugging Face Hub')}</span>
            </button>
          </fieldset>

          {hfMirror?.trim() && (
            <span
              dir="ltr"
              className="bidi-ltr-isolate rounded-lg border border-border-subtle bg-inset-well px-2 py-0.5 font-mono text-ui-10 text-ink-muted"
            >
              Mirror: {hfMirror.trim()}
            </span>
          )}
        </div>
      </div>

      {/* HuggingFace Hub Results / Direct Repo Inspector */}
      {sourceFilter === 'huggingface' && (
        <div className="space-y-3">
          {directRepoId ? (
            <div
              data-hf-direct-repo={directRepoId}
              className="fyby-card rounded-2xl border-turquoise-bright/50 p-4"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="fyby-teal-pill rounded-md px-2 py-0.5 text-ui-10 font-semibold">
                      {copy('بازرسی مستقیم مخزن', 'Direct repository')}
                    </span>
                    <span
                      dir="ltr"
                      className="bidi-ltr-isolate font-mono text-sm font-bold text-ink-primary"
                    >
                      {directRepoId}
                    </span>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => void runInspect(directRepoId, { force: true })}
                  className="fyby-ghost-btn inline-flex items-center gap-1 rounded-xl border border-border-subtle px-2.5 py-1.5 text-ui-11 font-medium text-ink-secondary hover:text-ink-primary"
                >
                  <RefreshIcon size={13} />
                  <span>{copy('بروزرسانی فایل‌ها', 'Refresh files')}</span>
                </button>
              </div>

              <QuantizationPicker
                key={directRepoId}
                repoId={directRepoId}
                inspection={inspections[directRepoId] ?? null}
                loading={inspectLoadingRepo === directRepoId}
                error={inspectErrors[directRepoId] ?? null}
                gpuVram={gpuVram}
                profiles={profiles}
                downloads={downloads}
                partialDownloads={partialDownloads}
                onRetry={() => void runInspect(directRepoId, { force: true })}
                onOpenHfSettings={onOpenHfSettings}
                onViewInstalled={onViewInstalled}
              />
            </div>
          ) : searchError ? (
            <HfErrorBanner
              error={searchError}
              onRetry={() => void runSearch(queryInput, sort)}
              onOpenHfSettings={onOpenHfSettings}
            />
          ) : searching && searchResults.length === 0 ? (
            <div className="fyby-card rounded-2xl p-6 text-center text-xs text-ink-secondary">
              {copy(
                'در حال جستجوی مخازن GGUF در HuggingFace…',
                'Searching Hugging Face GGUF repositories…',
              )}
            </div>
          ) : hasSearched && searchResults.length === 0 ? (
            <div className="fyby-card space-y-2 rounded-2xl p-6 text-center">
              <p className="brand-heading text-xs font-bold text-ink-primary">
                {copy(
                  'مخزن GGUF منطبق با جستجوی شما یافت نشد',
                  'No matching GGUF repositories found',
                )}
              </p>
              <p className="text-ui-11 text-ink-secondary">
                {copy(
                  'کلیدواژه دیگری امتحان کنید یا شناسه دقیق مخزن (مانند bartowski/Qwen2.5-7B-Instruct-GGUF) را جای‌گذاری نمایید.',
                  'Try a different keyword or paste an exact owner/repo ID (e.g. bartowski/Qwen2.5-7B-Instruct-GGUF).',
                )}
              </p>
            </div>
          ) : (
            <div className="space-y-2.5">
              {searching && (
                <div className="text-ui-11 text-ink-muted">
                  {copy('در حال بروزرسانی نتایج…', 'Updating results…')}
                </div>
              )}
              {searchResults.map((repo) => {
                const isExpanded = expandedRepoId === repo.repoId;
                return (
                  <div
                    key={repo.repoId}
                    data-hf-repo-card={repo.repoId}
                    className={`fyby-card rounded-2xl p-4 transition-[border-color] ${
                      isExpanded ? 'border-gold-active/70' : ''
                    }`}
                  >
                    <div className="grid min-w-0 gap-3 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center">
                      <div className="min-w-0 space-y-1.5">
                        <div className="flex flex-wrap items-center gap-2">
                          <span
                            dir="ltr"
                            className="bidi-ltr-isolate truncate font-mono text-sm font-bold text-ink-primary"
                          >
                            {repo.repoId}
                          </span>
                          {repo.gated && (
                            <span className="fyby-gold-pill rounded-md px-2 py-0.5 text-ui-10 font-semibold">
                              {copy('محدود (نیاز به توکن)', 'Gated')}
                            </span>
                          )}
                        </div>
                        <div className="fyby-tabular-nums flex flex-wrap items-center gap-2 text-ui-11 text-ink-secondary">
                          <span className="fyby-inset-well rounded-lg px-2 py-0.5">
                            {copy('دانلود:', 'Downloads:')}{' '}
                            <strong className="text-ink-primary">
                              {formatCompactCount(repo.downloads, numerals)}
                            </strong>
                          </span>
                          <span className="fyby-inset-well rounded-lg px-2 py-0.5">
                            {copy('پسند:', 'Likes:')}{' '}
                            <strong className="text-gold">
                              {formatCompactCount(repo.likes, numerals)}
                            </strong>
                          </span>
                          {repo.pipelineTag && (
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate rounded-lg border border-border-subtle bg-surface/70 px-2 py-0.5 font-mono text-ui-10 text-ink-muted"
                            >
                              {repo.pipelineTag}
                            </span>
                          )}
                        </div>
                      </div>

                      <button
                        type="button"
                        aria-expanded={isExpanded}
                        onClick={() => handleToggleRepo(repo.repoId)}
                        className="fyby-card-interactive inline-flex shrink-0 items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold text-ink-primary"
                      >
                        <span>
                          {isExpanded
                            ? copy('بستن فایل‌ها', 'Hide files')
                            : copy('انتخاب کوانتیزه‌سازی', 'Select quantization')}
                        </span>
                        <ChevronIcon
                          size={13}
                          direction={isExpanded ? 'prev' : 'next'}
                          className={
                            isExpanded
                              ? '-rotate-90 transition-transform'
                              : 'rotate-90 transition-transform'
                          }
                        />
                      </button>
                    </div>

                    {isExpanded && (
                      <QuantizationPicker
                        repoId={repo.repoId}
                        inspection={inspections[repo.repoId] ?? null}
                        loading={inspectLoadingRepo === repo.repoId}
                        error={inspectErrors[repo.repoId] ?? null}
                        gpuVram={gpuVram}
                        profiles={profiles}
                        downloads={downloads}
                        partialDownloads={partialDownloads}
                        onRetry={() => void runInspect(repo.repoId, { force: true })}
                        onOpenHfSettings={onOpenHfSettings}
                        onViewInstalled={onViewInstalled}
                      />
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
