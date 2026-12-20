import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

import { MessageTimeline } from '@/components/chat/MessageTimeline';

const virtualizer = vi.hoisted(() => ({
  scrollToEnd: vi.fn(),
  getVirtualItems: () => [],
  getTotalSize: () => 1000,
}));
vi.mock('@tanstack/react-virtual', () => ({ useVirtualizer: () => virtualizer }));

it('follows late layout and viewport changes while preserving an intentional scroll away', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  let resized = () => {};
  const observed: Element[] = [];
  const disconnect = vi.fn();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resized = callback;
      }
      observe(node: Element) {
        observed.push(node);
      }
      disconnect = disconnect;
    },
  );
  const host = document.createElement('div');
  const root = createRoot(host);
  try {
    await act(() => root.render(<MessageTimeline conversationId="thread" messages={[]} />));
    const scroll = host.querySelector<HTMLDivElement>('.transcript-scroll')!;
    expect(observed).toEqual([scroll.firstElementChild, scroll]);
    let contentHeight = 1000;
    let viewportHeight = 400;
    Object.defineProperties(scroll, {
      clientHeight: { get: () => viewportHeight },
      scrollHeight: { get: () => contentHeight },
    });
    virtualizer.scrollToEnd.mockImplementation(() => {
      scroll.scrollTop = contentHeight - viewportHeight;
    });
    scroll.scrollTop = 600;

    // A virtual measurement can decrease scrollTop before the extent grows.
    scroll.scrollTop = 570;
    await act(() => scroll.dispatchEvent(new Event('scroll')));
    contentHeight += 104;
    resized();
    expect(scroll.scrollTop).toBe(704);

    await act(() => {
      scroll.dispatchEvent(new WheelEvent('wheel', { bubbles: true, deltaY: -200 }));
      scroll.scrollTop = 504;
      scroll.dispatchEvent(new Event('scroll'));
    });
    contentHeight += 600;
    resized();
    expect(scroll.scrollTop).toBe(504);
    const latest = host.querySelector('button')!;
    await act(() => latest.click());
    expect(scroll.scrollTop).toBe(1304);
    viewportHeight -= 80;
    resized();
    expect(scroll.scrollTop).toBe(1384);
  } finally {
    await act(() => root.unmount());
    expect(disconnect).toHaveBeenCalled();
    vi.unstubAllGlobals();
  }
});
