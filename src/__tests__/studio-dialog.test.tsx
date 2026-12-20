import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { StudioDialog } from '@/components/dialogs/StudioDialog';
import { useSettingsStore } from '@/stores/settingsStore';

describe('StudioDialog shared scaffolding props', () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  const origShowModal = HTMLDialogElement.prototype.showModal;
  const origClose = HTMLDialogElement.prototype.close;

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);

    HTMLDialogElement.prototype.showModal = function showModalMock() {
      this.setAttribute('open', '');
    };
    HTMLDialogElement.prototype.close = function closeMock() {
      this.removeAttribute('open');
    };

    useSettingsStore.setState({
      activeModal: 'settings',
      confirmDialog: null,
      commandPaletteOpen: false,
      locale: 'en',
      theme: 'dark',
    });
  });

  afterEach(async () => {
    await act(() => root.unmount());
    host.remove();
    HTMLDialogElement.prototype.showModal = origShowModal;
    HTMLDialogElement.prototype.close = origClose;
    useSettingsStore.setState({
      activeModal: null,
      confirmDialog: null,
      commandPaletteOpen: false,
    });
    vi.unstubAllGlobals();
  });

  it('traps Tab focus on the native dialog when trapFocus is true and deactivates while closing', async () => {
    const onDismiss = vi.fn();

    await act(async () => {
      root.render(
        <StudioDialog titleId="test-dialog-title" width="medium" trapFocus onDismiss={onDismiss}>
          <h2 id="test-dialog-title" tabIndex={-1}>
            Title
          </h2>
          <button type="button" id="first-btn">
            First
          </button>
          <button type="button" id="last-btn">
            Last
          </button>
        </StudioDialog>,
      );
    });

    const first = host.querySelector<HTMLButtonElement>('#first-btn')!;
    const last = host.querySelector<HTMLButtonElement>('#last-btn')!;

    // Tab from last focusable wraps to first
    last.focus();
    const tabForward = new KeyboardEvent('keydown', {
      key: 'Tab',
      bubbles: true,
      cancelable: true,
    });
    document.dispatchEvent(tabForward);
    expect(tabForward.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(first);

    // Shift+Tab from first focusable wraps to last
    const tabBackward = new KeyboardEvent('keydown', {
      key: 'Tab',
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    document.dispatchEvent(tabBackward);
    expect(tabBackward.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(last);

    // Transitioning to closing (activeModal === null) deactivates the focus trap
    await act(async () => {
      useSettingsStore.setState({ activeModal: null });
    });

    last.focus();
    const tabWhileClosing = new KeyboardEvent('keydown', {
      key: 'Tab',
      bubbles: true,
      cancelable: true,
    });
    document.dispatchEvent(tabWhileClosing);
    expect(tabWhileClosing.defaultPrevented).toBe(false);
  });

  it('guards overlay dismiss behind confirmDialog and commandPaletteOpen, running onBeforeDismiss first', async () => {
    const onDismiss = vi.fn();
    let handledBefore = true;
    const onBeforeDismiss = vi.fn(() => handledBefore);

    await act(async () => {
      root.render(
        <StudioDialog
          titleId="test-guard-title"
          width="medium"
          guardOverlayDismiss
          onBeforeDismiss={onBeforeDismiss}
          onDismiss={onDismiss}
        >
          <h2 id="test-guard-title" tabIndex={-1}>
            Title
          </h2>
        </StudioDialog>,
      );
    });

    const dialog = host.querySelector('dialog')!;
    const fireCancel = () => {
      const event = new Event('cancel', { cancelable: true });
      dialog.dispatchEvent(event);
    };

    // onBeforeDismiss runs before confirmDialog/commandPaletteOpen and stops dismiss when returning true
    useSettingsStore.setState({ commandPaletteOpen: true });
    fireCancel();
    expect(onBeforeDismiss).toHaveBeenCalledTimes(1);
    expect(onDismiss).not.toHaveBeenCalled();

    // When onBeforeDismiss returns false, commandPaletteOpen blocks onDismiss
    handledBefore = false;
    fireCancel();
    expect(onBeforeDismiss).toHaveBeenCalledTimes(2);
    expect(onDismiss).not.toHaveBeenCalled();

    // When commandPaletteOpen is cleared but confirmDialog is open, onDismiss is still blocked
    useSettingsStore.setState({
      commandPaletteOpen: false,
      confirmDialog: {
        title: 'Confirm',
        description: 'Sure?',
        confirmLabel: 'OK',
        onConfirm: () => {},
      },
    });
    fireCancel();
    expect(onBeforeDismiss).toHaveBeenCalledTimes(3);
    expect(onDismiss).not.toHaveBeenCalled();

    // When both overlays are cleared, onDismiss is called
    useSettingsStore.setState({ confirmDialog: null });
    fireCancel();
    expect(onBeforeDismiss).toHaveBeenCalledTimes(4);
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it('stops propagation on IME Escape and invokes onEscapeCapture for non-IME Escape when guardImeEscape is true', async () => {
    const onDismiss = vi.fn();
    const onEscapeCapture = vi.fn();
    const bubbleListener = vi.fn();
    window.addEventListener('keydown', bubbleListener);

    try {
      await act(async () => {
        root.render(
          <StudioDialog
            titleId="test-ime-title"
            width="medium"
            guardImeEscape
            onEscapeCapture={onEscapeCapture}
            onDismiss={onDismiss}
          >
            <h2 id="test-ime-title" tabIndex={-1}>
              Title
            </h2>
          </StudioDialog>,
        );
      });

      // IME-composing Escape is stopped in capture phase and does not call onEscapeCapture
      const imeEsc = new KeyboardEvent('keydown', {
        key: 'Escape',
        isComposing: true,
        bubbles: true,
        cancelable: true,
      });
      const stopSpy = vi.spyOn(imeEsc, 'stopPropagation');
      window.dispatchEvent(imeEsc);
      expect(stopSpy).toHaveBeenCalledTimes(1);
      expect(onEscapeCapture).not.toHaveBeenCalled();
      expect(bubbleListener).not.toHaveBeenCalled();

      // Non-IME Escape invokes onEscapeCapture
      const normalEsc = new KeyboardEvent('keydown', {
        key: 'Escape',
        isComposing: false,
        bubbles: true,
        cancelable: true,
      });
      window.dispatchEvent(normalEsc);
      expect(onEscapeCapture).toHaveBeenCalledTimes(1);
      expect(onEscapeCapture).toHaveBeenCalledWith(normalEsc);

      // Non-Escape key does not invoke onEscapeCapture
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      expect(onEscapeCapture).toHaveBeenCalledTimes(1);

      // Deactivates while closing
      await act(async () => {
        useSettingsStore.setState({ activeModal: null });
      });
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      expect(onEscapeCapture).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', bubbleListener);
    }
  });

  it('renders paired LachakCorner ornaments when cornerOrnamentSize is set and omits them by default', async () => {
    const onDismiss = vi.fn();

    await act(async () => {
      root.render(
        <StudioDialog titleId="test-corners-title" width="narrow" onDismiss={onDismiss}>
          <h2 id="test-corners-title" tabIndex={-1}>
            No Corners
          </h2>
        </StudioDialog>,
      );
    });

    expect(host.querySelectorAll('svg.rtl\\:-scale-x-100')).toHaveLength(0);
    expect(host.querySelectorAll('svg.ltr\\:-scale-x-100')).toHaveLength(0);

    // Default props do not block dismiss when commandPaletteOpen is true
    useSettingsStore.setState({ commandPaletteOpen: true });
    host.querySelector('dialog')!.dispatchEvent(new Event('cancel', { cancelable: true }));
    expect(onDismiss).toHaveBeenCalledTimes(1);

    // Re-render with cornerOrnamentSize={32}
    await act(async () => {
      root.render(
        <StudioDialog
          titleId="test-corners-title"
          width="narrow"
          cornerOrnamentSize={32}
          onDismiss={onDismiss}
        >
          <h2 id="test-corners-title" tabIndex={-1}>
            With Corners
          </h2>
        </StudioDialog>,
      );
    });

    const startCorner = host.querySelector<SVGElement>('svg.rtl\\:-scale-x-100');
    const endCorner = host.querySelector<SVGElement>('svg.ltr\\:-scale-x-100');
    expect(startCorner).not.toBeNull();
    expect(endCorner).not.toBeNull();
    expect(startCorner!.getAttribute('width')).toBe('32');
    expect(startCorner!.getAttribute('height')).toBe('32');
    expect(endCorner!.getAttribute('width')).toBe('32');
    expect(endCorner!.getAttribute('height')).toBe('32');
  });
});
