import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { LachakCorner } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { ToastViewport } from '@/components/notifications/ToastViewport';
import { isImeComposing } from '@/lib/shortcuts';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { type ActiveModal, useSettingsStore } from '@/stores/settingsStore';
import { wrapDialogFocus } from './wrapDialogFocus';

import './studio-dialog.css';

// Keep only a closing dialog in the top layer for its short exit. Switching
// directly to another dialog releases the old focus trap in the same render.
const EXIT_MS = 100;
export function useDialogPresence(active: ActiveModal, name: NonNullable<ActiveModal>) {
  const [lastOpen, setLastOpen] = useState(active === name);
  useLayoutEffect(() => {
    if (active === name) {
      setLastOpen(true);
      return;
    }
    if (!lastOpen || active !== null) {
      setLastOpen(false);
      return;
    }
    const preference = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    if (!preference || preference.matches) {
      setLastOpen(false);
      return;
    }
    const finish = () => setLastOpen(false);
    const timer = window.setTimeout(finish, EXIT_MS);
    preference.addEventListener('change', finish);
    return () => {
      window.clearTimeout(timer);
      preference.removeEventListener('change', finish);
    };
  }, [active, name, lastOpen]);
  return active === name || (active === null && lastOpen);
}

interface StudioDialogProps {
  titleId: string;
  width: 'wide' | 'medium' | 'narrow';
  onDismiss: () => void;
  trapFocus?: boolean;
  guardOverlayDismiss?: boolean;
  onBeforeDismiss?: () => boolean;
  guardImeEscape?: boolean;
  onEscapeCapture?: (event: KeyboardEvent) => void;
  cornerOrnamentSize?: number;
  children: ReactNode;
}

export function StudioDialog({
  titleId,
  width,
  onDismiss,
  trapFocus,
  guardOverlayDismiss,
  onBeforeDismiss,
  guardImeEscape,
  onEscapeCapture,
  cornerOrnamentSize,
  children,
}: StudioDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressedOutside = useRef(false);
  const closing = useSettingsStore((s) => s.activeModal === null);
  const onEscapeCaptureRef = useRef(onEscapeCapture);
  onEscapeCaptureRef.current = onEscapeCapture;

  useModalFocusTrap(ref, Boolean(trapFocus) && !closing, { restoreFocus: false });

  useEffect(() => {
    if (!guardImeEscape || closing) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      if (isImeComposing(event)) {
        event.stopPropagation();
        return;
      }
      onEscapeCaptureRef.current?.(event);
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [guardImeEscape, closing]);

  useLayoutEffect(() => {
    const dialog = ref.current!;
    const opener = document.activeElement;
    dialog.showModal();
    document.getElementById(titleId)?.focus({ preventScroll: true });
    return () => {
      dialog.close();
      if (opener instanceof HTMLElement && opener !== document.body && opener.isConnected) {
        opener.focus({ preventScroll: true });
      } else {
        // Mobile launchers disappear with the drawer. Return to its persistent toggle.
        document
          .querySelector<HTMLElement>('.topbar-tool[aria-expanded]')
          ?.focus({ preventScroll: true });
      }
    };
  }, [titleId]);

  const handleDismiss = () => {
    if (guardOverlayDismiss) {
      if (onBeforeDismiss?.()) return;
      const state = useSettingsStore.getState();
      if (state.confirmDialog || state.commandPaletteOpen) return;
    }
    onDismiss();
  };

  const outside = (event: React.PointerEvent<HTMLDialogElement>) => {
    if (event.target !== event.currentTarget) return false;
    const rect = event.currentTarget.getBoundingClientRect();
    return (
      event.clientX < rect.left ||
      event.clientX > rect.right ||
      event.clientY < rect.top ||
      event.clientY > rect.bottom
    );
  };

  return (
    <dialog
      ref={ref}
      className="fyby-modal-shell fyby-dialog wool-host"
      data-width={width}
      data-closing={closing || undefined}
      style={{ '--dialog-exit': `${EXIT_MS}ms` } as React.CSSProperties}
      aria-labelledby={titleId}
      onKeyDown={wrapDialogFocus}
      onCancel={(event) => {
        event.preventDefault();
        handleDismiss();
      }}
      onPointerDown={(event) => {
        pressedOutside.current = outside(event);
      }}
      onPointerUp={(event) => {
        if (pressedOutside.current && outside(event)) handleDismiss();
        pressedOutside.current = false;
      }}
    >
      <WoolSurface live />
      {cornerOrnamentSize !== undefined && (
        <>
          <LachakCorner
            className="pointer-events-none absolute start-2.5 top-2.5 text-gold/35 rtl:-scale-x-100"
            size={cornerOrnamentSize}
          />
          <LachakCorner
            className="pointer-events-none absolute end-2.5 top-2.5 text-gold/35 ltr:-scale-x-100"
            size={cornerOrnamentSize}
          />
        </>
      )}
      {children}
      {!closing && <ToastViewport />}
    </dialog>
  );
}
