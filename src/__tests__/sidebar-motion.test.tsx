import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { Sidebar } from '@/components/layout/Sidebar';
import { useSettingsStore } from '@/stores/settingsStore';

it('keeps the closing rail inert and ignores the finish of a reversed exit', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  const reduced = { matches: false, addEventListener: vi.fn(), removeEventListener: vi.fn() };
  vi.stubGlobal('matchMedia', (query: string) =>
    query.includes('reduced-motion') ? reduced : { ...reduced, matches: false },
  );
  const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'animate');
  const finishes: (() => void)[] = [];
  Object.defineProperty(HTMLElement.prototype, 'animate', {
    configurable: true,
    value: () => ({
      playState: 'running',
      cancel: vi.fn(),
      finished: new Promise<void>((resolve) => {
        finishes.push(resolve);
      }),
    }),
  });
  const rootElement = document.createElement('div');
  const root = createRoot(rootElement);
  const initial = useSettingsStore.getState().sidebarOpen;
  const toggle = () => act(() => useSettingsStore.getState().toggleSidebar());
  try {
    useSettingsStore.setState({ sidebarOpen: true });
    await act(() => root.render(<Sidebar />));
    const rail = rootElement.querySelector('#fyby-sidebar');
    expect(rail).toBeTruthy();
    expect(finishes).toHaveLength(0);

    await toggle();
    expect(rootElement.querySelector('#fyby-sidebar')).toBe(rail);
    expect(rail?.hasAttribute('inert')).toBe(true);
    await toggle();
    expect(rail?.hasAttribute('inert')).toBe(false);
    await act(async () => {
      finishes[0]();
      finishes[1]();
    });
    expect(rootElement.querySelector('#fyby-sidebar')).toBe(rail);

    await toggle();
    await act(async () => {
      finishes[2]();
    });
    expect(rootElement.querySelector('#fyby-sidebar')).toBeNull();
    reduced.matches = true;
    await toggle();
    await toggle();
    expect(finishes).toHaveLength(3);
    expect(rootElement.querySelector('#fyby-sidebar')).toBeNull();
  } finally {
    await act(() => root.unmount());
    useSettingsStore.setState({ sidebarOpen: initial });
    if (original) Object.defineProperty(HTMLElement.prototype, 'animate', original);
    else Reflect.deleteProperty(HTMLElement.prototype, 'animate');
    vi.unstubAllGlobals();
  }
});
