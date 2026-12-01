import { type RefObject, useEffect } from 'react';

const FOCUSABLE_SELECTOR = [
  'a[href]',
  'button:not([disabled])',
  'textarea:not([disabled])',
  'input:not([disabled]):not([type="hidden"])',
  'select:not([disabled])',
  'summary',
  '[tabindex]:not([tabindex="-1"])',
].join(',');

/**
 * Stack of currently open modal containers so nested dialogs (e.g. ConfirmDialog
 * on top of SettingsModal) trap Tab focus exclusively on the topmost layer.
 */
const activeTrapStack: HTMLElement[] = [];

function isElementVisibleForFocus(el: HTMLElement): boolean {
  if (el.hidden) return false;
  if (el.getAttribute('aria-hidden') === 'true') return false;
  if (el.closest('[hidden], [inert]')) return false;
  if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
    const style = window.getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden') return false;
  }
  return true;
}

export function getFocusableElements(container: HTMLElement): HTMLElement[] {
  const candidates = Array.from(
    container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR),
  );
  return candidates.filter((el) => {
    if (el.tabIndex < 0) return false;
    return isElementVisibleForFocus(el);
  });
}

export interface UseModalFocusTrapOptions {
  /** Optional element inside the dialog to receive initial focus when opened. */
  initialFocusRef?: RefObject<HTMLElement | null>;
  /** Restore focus to the trigger element when the dialog closes (default: true). */
  restoreFocus?: boolean;
  /** Keep Tab / Shift+Tab cycling strictly inside the dialog (default: true). */
  trapFocus?: boolean;
}

/**
 * Shared accessibility hook for FYBY dialogs/modals:
 * - Saves trigger focus on open and restores it cleanly on close/unmount
 * - Traps Tab / Shift+Tab within the topmost active modal layer
 * - Moves initial focus inside the dialog if focus isn't already there
 */
export function useModalFocusTrap(
  containerRef: RefObject<HTMLElement | null>,
  isOpen: boolean,
  options: UseModalFocusTrapOptions = {},
): void {
  const { initialFocusRef, restoreFocus = true, trapFocus = true } = options;

  useEffect(() => {
    if (!isOpen || typeof document === 'undefined') return;
    const container = containerRef.current;
    if (!container) return;

    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    activeTrapStack.push(container);

    // Move focus into the dialog cleanly on open
    const focusTarget = initialFocusRef?.current;
    if (focusTarget && container.contains(focusTarget) && isElementVisibleForFocus(focusTarget)) {
      focusTarget.focus();
    } else if (!container.contains(document.activeElement)) {
      const focusables = getFocusableElements(container);
      if (focusables.length > 0) {
        focusables[0].focus();
      } else {
        if (!container.hasAttribute('tabindex')) {
          container.setAttribute('tabindex', '-1');
        }
        container.focus();
      }
    }

    const onKeyDown = (event: KeyboardEvent) => {
      if (!trapFocus || event.key !== 'Tab') return;
      // Yield if another modal (e.g. ConfirmDialog) is stacked above this one
      if (activeTrapStack[activeTrapStack.length - 1] !== container) return;

      const focusables = getFocusableElements(container);
      if (focusables.length === 0) {
        event.preventDefault();
        container.focus();
        return;
      }

      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement as HTMLElement | null;

      if (event.shiftKey) {
        if (!active || active === first || !container.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (!active || active === last || !container.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };

    document.addEventListener('keydown', onKeyDown, true);

    return () => {
      document.removeEventListener('keydown', onKeyDown, true);
      const idx = activeTrapStack.lastIndexOf(container);
      if (idx !== -1) {
        activeTrapStack.splice(idx, 1);
      }

      if (restoreFocus && previouslyFocused && previouslyFocused.isConnected) {
        try {
          previouslyFocused.focus();
        } catch {
          // Ignore focus errors if element is no longer focusable
        }
      }
    };
  }, [containerRef, initialFocusRef, isOpen, restoreFocus, trapFocus]);
}
