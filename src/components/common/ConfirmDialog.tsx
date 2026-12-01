import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { CloseIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { isImeComposing } from '@/lib/shortcuts';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { useSettingsStore } from '@/stores/settingsStore';

export function ConfirmDialog() {
  const dialog = useSettingsStore((s) => s.confirmDialog);
  const closeConfirm = useSettingsStore((s) => s.closeConfirm);
  const locale = useSettingsStore((s) => s.locale);

  const [busy, setBusy] = useState(false);
  const nativeDialogRef = useRef<HTMLDialogElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const confirmBtnRef = useRef<HTMLButtonElement>(null);
  const cancelBtnRef = useRef<HTMLButtonElement>(null);
  const mountedRef = useRef(true);

  // Promote ConfirmDialog into the browser top layer so it natively stacks above any open StudioDialog
  useLayoutEffect(() => {
    if (!dialog) return;
    const el = nativeDialogRef.current;
    if (!el) return;
    if (typeof el.showModal === 'function' && !el.open) {
      try {
        el.showModal();
      } catch {
        // Ignore if already open or unsupported in jsdom
      }
    }
    return () => {
      if (typeof el.close === 'function' && el.open) {
        try {
          el.close();
        } catch {
          // Ignore close errors during unmount
        }
      }
    };
  }, [dialog]);

  useModalFocusTrap(panelRef, Boolean(dialog), { initialFocusRef: panelRef });

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (!dialog) {
      setBusy(false);
    }
  }, [dialog]);

  const handleConfirm = useCallback(async () => {
    if (!dialog || busy) return;
    const current = dialog;
    setBusy(true);
    try {
      await current.onConfirm();
    } finally {
      if (mountedRef.current) {
        setBusy(false);
      }
      if (useSettingsStore.getState().confirmDialog === current) {
        closeConfirm();
      }
    }
  }, [busy, closeConfirm, dialog]);

  useEffect(() => {
    if (!dialog) return;

    const onKeyDown = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopImmediatePropagation();
        if (!busy) {
          closeConfirm();
        }
        return;
      }

      if (e.key === 'Enter') {
        // Respect explicit keyboard focus on the Cancel button
        if (document.activeElement === cancelBtnRef.current) {
          return;
        }
        e.preventDefault();
        e.stopImmediatePropagation();
        if (!busy) {
          void handleConfirm();
        }
      }
    };

    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [busy, closeConfirm, dialog, handleConfirm]);

  if (!dialog) return null;

  const isEn = locale === 'en';
  const isDanger = dialog.tone === 'danger';
  const cancelLabel = dialog.cancelLabel ?? (isEn ? 'Cancel' : 'انصراف');

  return (
    <dialog
      ref={nativeDialogRef}
      id="fyby-confirm-dialog-backdrop"
      aria-labelledby="fyby-confirm-dialog-title"
      aria-describedby="fyby-confirm-dialog-desc"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) {
          closeConfirm();
        }
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) {
          closeConfirm();
        }
      }}
      className="fyby-modal-backdrop fixed inset-0 z-[60] m-0 flex h-dvh w-dvw max-h-none max-w-none items-center justify-center border-0 p-4 text-ink-primary backdrop:bg-transparent"
    >
      <div
        ref={panelRef}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="fyby-confirm-dialog-title"
        aria-describedby="fyby-confirm-dialog-desc"
        aria-busy={busy || undefined}
        className="fyby-modal-shell wool-host relative flex w-full max-w-md flex-col overflow-hidden rounded-2xl focus:outline-none"
      >
        <WoolSurface />

        {/* Header */}
        <div className="relative z-10 flex items-start justify-between gap-3 border-b border-gold-hairline/40 px-5 py-4">
          <div className="min-w-0 flex-1">
            <h2
              id="fyby-confirm-dialog-title"
              className="brand-heading text-sm font-extrabold leading-6 text-gold"
            >
              {dialog.title}
            </h2>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={() => closeConfirm()}
            aria-label={isEn ? 'Close confirmation' : 'بستن پنجره تأیید'}
            className="fyby-ghost-btn shrink-0 rounded-lg p-1.5 text-ink-secondary disabled:opacity-40"
          >
            <CloseIcon size={16} />
          </button>
        </div>

        {/* Body */}
        <div className="relative z-10 px-5 py-4">
          <p
            id="fyby-confirm-dialog-desc"
            className="text-xs leading-6 text-ink-secondary"
          >
            {dialog.description}
          </p>
        </div>

        <div className="fyby-gold-rule relative z-10 mx-5 w-auto opacity-65" aria-hidden="true" />

        {/* Footer Actions */}
        <div className="relative z-10 flex items-center justify-end gap-2.5 px-5 py-3.5">
          <button
            ref={cancelBtnRef}
            type="button"
            disabled={busy}
            onClick={() => closeConfirm()}
            className="fyby-ghost-btn rounded-xl border border-border-subtle px-4 py-2 text-xs font-semibold text-ink-secondary hover:text-ink-primary disabled:opacity-40"
          >
            {cancelLabel}
          </button>
          <button
            ref={confirmBtnRef}
            type="button"
            disabled={busy}
            onClick={() => void handleConfirm()}
            className={`${
              isDanger ? 'fyby-velvet-btn' : 'fyby-teal-btn'
            } inline-flex items-center gap-2 rounded-xl px-4 py-2 text-xs font-semibold`}
          >
            {busy && (
              <span
                aria-hidden="true"
                className="fb-stream-dot h-2 w-2 rounded-full bg-current"
              />
            )}
            <span>
              {busy
                ? isEn
                  ? 'Working…'
                  : 'در حال انجام…'
                : dialog.confirmLabel}
            </span>
          </button>
        </div>
      </div>
    </dialog>
  );
}
