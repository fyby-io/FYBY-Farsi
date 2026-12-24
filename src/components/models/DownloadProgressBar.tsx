import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import { formatBytes, formatDigits, formatEta, formatSpeed } from '@/lib/persian';
import type { DownloadProgressEvent } from '@/lib/types';
import { useSettingsStore } from '@/stores/settingsStore';

export interface DownloadProgressBarProps {
  progress: DownloadProgressEvent;
  variant?: 'compact' | 'comfortable';
}

export function DownloadProgressBar({
  progress,
  variant = 'comfortable',
}: DownloadProgressBarProps) {
  const copy = useDialogCopy();
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);

  const clampedPercent = Math.min(100, Math.max(0, progress.percent));
  const isCompact = variant === 'compact';

  const containerClass = isCompact
    ? 'mt-2.5 space-y-1.5 border-t border-border-subtle/70 pt-2.5'
    : 'fyby-inset-well mt-4 space-y-2 rounded-xl p-3';
  const textClass = isCompact ? 'text-ui-10' : 'text-ui-11';
  const trackHeightClass = isCompact ? 'h-2' : 'h-2.5';

  return (
    <div className={containerClass}>
      <div className={`flex flex-wrap items-center justify-between gap-2 ${textClass}`}>
        <span className="font-semibold text-turquoise-bright">
          {progress.stage === 'verifying'
            ? copy('در حال تأیید یکپارچگی فایل (SHA-256)…', 'Verifying file checksum (SHA-256)…')
            : copy('در حال دریافت فایل GGUF…', 'Downloading GGUF…')}
        </span>
        <span className="fyby-tabular-nums font-bold text-gold-bright">
          {formatDigits(`${progress.percent.toFixed(1)}%`, numerals)}
        </span>
      </div>
      <div className={`fyby-progress-track ${trackHeightClass} w-full rounded-full`}>
        <div
          className="fyby-progress-fill h-full rounded-full"
          style={{ width: `${clampedPercent}%` }}
        />
      </div>
      <div
        className={`fyby-tabular-nums flex flex-wrap justify-between gap-2 ${textClass} text-ink-secondary`}
      >
        <span>
          {formatBytes(progress.downloadedBytes, locale, numerals)}
          {progress.totalBytes ? ` / ${formatBytes(progress.totalBytes, locale, numerals)}` : ''}
        </span>
        <span>
          {formatSpeed(progress.speedBytesPerSec, locale, numerals)}
          {progress.etaSeconds
            ? ` • ${copy('زمان باقی‌مانده', 'remaining')} ${formatEta(progress.etaSeconds, locale, numerals)}`
            : ''}
        </span>
      </div>
    </div>
  );
}
