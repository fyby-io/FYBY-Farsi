import { CloseIcon, RefreshIcon, ShamsehIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';

export function OomRecoveryBanner() {
  const oomAlert = useModelStore((s) => s.oomAlert);
  const recoverFromOom = useModelStore((s) => s.recoverFromOom);
  const clearOomAlert = useModelStore((s) => s.clearOomAlert);
  const loadingModelId = useModelStore((s) => s.loadingModelId);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);

  if (!oomAlert) return null;
  const dict = getDict(locale);
  const fa = locale === 'fa';
  const recoveryHints: string[] = [];
  if (oomAlert.suggestedNgl !== null) {
    recoveryHints.push(`-ngl ${oomAlert.suggestedNgl}`);
  }
  if (oomAlert.suggestedCtx !== null) {
    recoveryHints.push(`ctx ${oomAlert.suggestedCtx}`);
  }

  const suggestion = fa
    ? oomAlert.error.suggestionFa
    : (oomAlert.error.suggestionEn || oomAlert.error.suggestionFa);

  return (
    <div className="mx-auto max-h-[38dvh] w-full max-w-3xl shrink-0 overflow-auto px-2 pt-2 sm:px-4">
      <div
        role="alert"
        className="fyby-danger-card fyby-enter wool-host relative rounded-2xl p-4"
      >
        <WoolSurface />
        <div className="relative flex items-start justify-between gap-3">
          <div className="flex min-w-0 items-start gap-3">
            <div className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-gold-hairline/80 bg-ruby shadow-[var(--fb-shadow-velvet)]">
              <ShamsehIcon size={19} />
            </div>

            <div className="min-w-0 space-y-1.5 text-xs leading-6">
              <div className="flex flex-wrap items-center gap-2">
                <span className="brand-heading text-ui-13 font-bold text-ink-primary">
                  {dict.vramOomTitle}
                </span>
                <span
                  dir="ltr"
                  className="bidi-ltr-isolate rounded-full border border-ruby-bright/45 bg-ruby-soft px-2 py-0.5 font-mono text-ui-10 font-semibold uppercase tracking-wide text-ruby-bright"
                >
                  VRAM OOM
                </span>
                {recoveryHints.length > 0 && (
                  <span
                    dir="ltr"
                    className="bidi-ltr-isolate rounded-full border border-gold-hairline/55 px-2 py-0.5 font-mono text-ui-10 text-gold"
                  >
                    {recoveryHints.join(' · ')}
                  </span>
                )}
              </div>

              <p dir="auto" className="text-ink-primary/90">
                {fa
                  ? oomAlert.error.messageFa
                  : oomAlert.error.message || oomAlert.error.messageFa}
              </p>

              {suggestion && (
                <p
                  dir="auto"
                  className="fyby-inset-well rounded-lg px-2.5 py-1.5 font-medium text-gold"
                >
                  {fa ? formatDigits(suggestion, numerals) : suggestion}
                </p>
              )}

              <div className="flex flex-wrap items-center gap-2 pt-1.5">
                <button
                  type="button"
                  disabled={loadingModelId !== null}
                  onClick={() => void recoverFromOom()}
                  className="fyby-velvet-btn inline-flex items-center gap-2 rounded-xl px-4 py-1.5 text-xs font-semibold"
                >
                  <RefreshIcon size={14} />
                  <span>
                    {loadingModelId
                      ? fa
                        ? 'در حال بارگذاری مجدد…'
                        : 'Reloading…'
                      : dict.vramOomRecoverBtn}
                  </span>
                </button>
              </div>
            </div>
          </div>

          <button
            type="button"
            onClick={clearOomAlert}
            className="fyby-ghost-btn shrink-0 rounded-lg p-1.5 text-ink-secondary"
            aria-label={fa ? 'بستن هشدار حافظه' : 'Dismiss OOM notice'}
          >
            <CloseIcon size={16} />
          </button>
        </div>
      </div>
    </div>
  );
}
