import type { FocusEvent } from 'react';

import { CloseIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { type ActiveToast, useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

import { NotificationToneIcon } from './NotificationToneIcon';

interface ToastItemProps {
  toast: ActiveToast;
  locale: 'fa' | 'en';
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onDismiss: (id: string) => void;
  onTriggerAction: (id: string) => void;
}

function ToastItem({
  toast,
  locale,
  onPause,
  onResume,
  onDismiss,
  onTriggerAction,
}: ToastItemProps) {
  const isUrgent = toast.tone === 'error' || toast.tone === 'warning';
  const showCountdown = !toast.sticky && toast.durationMs > 0;

  const handleBlur = (e: FocusEvent<HTMLDivElement>) => {
    const nextFocused = e.relatedTarget as Node | null;
    if (!e.currentTarget.contains(nextFocused)) {
      onResume(toast.id);
    }
  };

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: hover/focus pauses auto-dismiss timer per WCAG 2.2.1
    <div
      role={isUrgent ? 'alert' : 'status'}
      aria-live={isUrgent ? 'assertive' : 'polite'}
      aria-atomic="true"
      data-toast-id={toast.id}
      data-tone={toast.tone}
      data-paused={toast.paused ? 'true' : 'false'}
      onMouseEnter={() => onPause(toast.id)}
      onMouseLeave={() => onResume(toast.id)}
      onFocus={() => onPause(toast.id)}
      onBlur={handleBlur}
      className="fyby-toast-card wool-host pointer-events-auto relative flex flex-col overflow-hidden rounded-popover"
    >
      <WoolSurface />
      <div className="relative z-[1] flex items-start gap-3 px-4 py-3.5">
        <span className="mt-[2px] inline-flex shrink-0 items-center justify-center">
          <NotificationToneIcon tone={toast.tone} surface="toast" />
        </span>

        <div className="min-w-0 flex-1">
          {toast.title && (
            <p className="bidi-auto text-ui-12-5 font-semibold leading-5 text-ink-primary">
              {toast.title}
            </p>
          )}
          <p
            className={`bidi-auto leading-5 ${
              toast.title
                ? 'mt-0.5 text-ui-12 text-ink-secondary'
                : 'text-ui-12-5 font-medium text-ink-primary'
            }`}
          >
            {toast.message}
          </p>

          {toast.suggestion && (
            <p
              data-toast-suggestion=""
              className="bidi-auto mt-1 text-ui-11 leading-[1.125rem] text-ink-muted"
            >
              {toast.suggestion}
            </p>
          )}

          {toast.action && (
            <div className="pt-2">
              <button
                type="button"
                onClick={() => onTriggerAction(toast.id)}
                className="fyby-toast-action inline-flex items-center rounded-md px-2.5 py-1 text-ui-11 font-medium transition-[background-color,border-color,color,transform] duration-150 ease-out active:scale-[0.97]"
              >
                {toast.action.label}
              </button>
            </div>
          )}
        </div>

        <button
          type="button"
          onClick={() => onDismiss(toast.id)}
          aria-label={locale === 'fa' ? 'بستن اعلان' : 'Dismiss notification'}
          className="fyby-toast-dismiss -mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-ink-muted transition-[background-color,color,transform] duration-150 ease-out active:scale-95"
        >
          <CloseIcon size={12} />
        </button>
      </div>

      {/* Non-visual countdown timing sentinel (pauses synchronously on hover/focus) */}
      {showCountdown && (
        <span
          key={`${toast.id}-${toast.timerEpoch}`}
          data-toast-countdown=""
          data-paused={toast.paused ? 'true' : 'false'}
          aria-hidden="true"
          className="pointer-events-none sr-only"
          style={{
            animationName: 'fybyToastCountdown',
            animationDuration: `${toast.durationMs}ms`,
            animationTimingFunction: 'linear',
            animationFillMode: 'forwards',
            animationPlayState: toast.paused ? 'paused' : 'running',
          }}
        />
      )}
    </div>
  );
}

/**
 * Accessible toast stack anchored cleanly with RTL/LTR logical positioning.
 * Supports actionable CTAs and pause-on-hover/focus timing.
 * While the Notification Center is open the stack fades out (staying mounted
 * for live-region continuity) so cards never collide with the popover.
 */
export function ToastViewport() {
  const toasts = useNotificationStore((s) => s.toasts);
  const historyOpen = useNotificationStore((s) => s.historyOpen);
  const pauseToast = useNotificationStore((s) => s.pauseToast);
  const resumeToast = useNotificationStore((s) => s.resumeToast);
  const dismissToast = useNotificationStore((s) => s.dismissToast);
  const triggerAction = useNotificationStore((s) => s.triggerAction);

  const locale = useSettingsStore((s) => s.locale);
  const dir = locale === 'fa' ? 'rtl' : 'ltr';

  return (
    <section
      id="fyby-toast-viewport"
      // biome-ignore lint/a11y/noRedundantRoles: explicit region role preserved for assistive tech compatibility
      role="region"
      aria-label={locale === 'fa' ? 'اعلان‌ها' : 'Notifications'}
      aria-live="polite"
      aria-relevant="additions text"
      data-suppressed={historyOpen ? 'true' : undefined}
      dir={dir}
      className={`pointer-events-none fixed bottom-36 end-5 z-50 flex w-full max-w-[22rem] flex-col gap-2 px-3 transition-[opacity,visibility] duration-200 ease-out sm:px-0 ${
        historyOpen ? 'invisible opacity-0 [&_*]:!pointer-events-none' : 'visible opacity-100'
      }`}
    >
      {toasts.map((toast) => (
        <ToastItem
          key={toast.id}
          toast={toast}
          locale={locale}
          onPause={pauseToast}
          onResume={resumeToast}
          onDismiss={dismissToast}
          onTriggerAction={triggerAction}
        />
      ))}
    </section>
  );
}
