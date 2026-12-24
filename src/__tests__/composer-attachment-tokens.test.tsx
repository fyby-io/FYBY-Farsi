// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { estimateTokenCountSpy } = vi.hoisted(() => ({
  estimateTokenCountSpy: vi.fn<(text: string) => number>(),
}));

vi.mock('@/stores/streamStore', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/stores/streamStore')>();
  estimateTokenCountSpy.mockImplementation(actual.estimateTokenCount);
  return {
    ...actual,
    estimateTokenCount: (text: string) => estimateTokenCountSpy(text),
  };
});

import { Composer } from '@/components/chat/Composer';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';

function createTextFile(name: string, content: string): File {
  const file = new File([content], name, { type: 'text/plain' });
  if (typeof file.text !== 'function') {
    Object.defineProperty(file, 'text', {
      value: () => Promise.resolve(content),
    });
  }
  return file;
}

async function flushMicrotasks(ticks = 6): Promise<void> {
  for (let i = 0; i < ticks; i += 1) {
    await Promise.resolve();
    await new Promise((r) => setTimeout(r, 0));
  }
}

function setTextareaValue(textarea: HTMLTextAreaElement, value: string): void {
  const valueSetter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set;
  valueSetter?.call(textarea, value);
  textarea.dispatchEvent(new Event('input', { bubbles: true }));
}

describe('Composer attachment token memoization', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    container = document.createElement('div');
    document.body.appendChild(container);

    useSettingsStore.setState({
      locale: 'en',
      theme: 'dark',
      numerals: 'latin',
      useRemoteProvider: false,
      activeModal: null,
    });
    useModelStore.setState({
      sidecar: null,
      profiles: [],
    });
    useStreamStore.setState({ streams: {} });
    useNotificationStore.setState({ history: [], toasts: [] });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
      draftsByConv: {},
      pendingImages: [],
      pendingKnowledgeCollectionId: null,
      ephemeralDocsByConv: {},
      pendingEphemeralDocs: [],
      pendingEphemeralCollectionId: null,
      attachmentDataUrls: {},
      errorByConv: {},
      interruptedMessageIds: {},
    });
    estimateTokenCountSpy.mockClear();
  });

  afterEach(() => {
    if (root) {
      act(() => {
        root?.unmount();
      });
      root = null;
    }
    container.remove();
    vi.restoreAllMocks();
  });

  it('does not rescan attachmentPayload on keystrokes when a large inline text file is attached', async () => {
    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const textarea = container.querySelector('#fyby-composer-input') as HTMLTextAreaElement;
    expect(input).not.toBeNull();
    expect(textarea).not.toBeNull();

    const largeContent = `ATTACHMENT_MARKER_${'سلام دنیا hello world '.repeat(5000)}`;
    const largeFile = createTextFile('large-notes.txt', largeContent);

    await act(async () => {
      Object.defineProperty(input, 'files', { value: [largeFile], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    expect(container.querySelector('[data-attachment-chip="large-notes.txt"]')).not.toBeNull();
    expect(
      estimateTokenCountSpy.mock.calls.some(([arg]) =>
        arg.includes('[Attached File: large-notes.txt]'),
      ),
    ).toBe(true);

    estimateTokenCountSpy.mockClear();

    for (const draft of ['H', 'He', 'Hel', 'Hell', 'Hello', 'Hello world']) {
      await act(async () => {
        setTextareaValue(textarea, draft);
        await flushMicrotasks(2);
      });
    }

    const scannedArgs = estimateTokenCountSpy.mock.calls.map(([arg]) => arg);
    expect(scannedArgs).toContain('Hello world');
    expect(scannedArgs.some((arg) => arg.includes('ATTACHMENT_MARKER_'))).toBe(false);
    expect(scannedArgs.some((arg) => arg.includes('[Attached File: large-notes.txt]'))).toBe(false);
    expect(scannedArgs.every((arg) => arg.length <= 'Hello world'.length)).toBe(true);
  });

  it('contributes 0 draft text tokens for whitespace-only drafts with attachments and resets after send', async () => {
    const sendSpy = vi.spyOn(useChatStore.getState(), 'sendMessage').mockResolvedValue();

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const meterBaseline = container.querySelector('#fyby-context-meter')?.textContent ?? '';
    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const textarea = container.querySelector('#fyby-composer-input') as HTMLTextAreaElement;

    const textFile = createTextFile('notes.txt', 'Attached content '.repeat(200));

    await act(async () => {
      Object.defineProperty(input, 'files', { value: [textFile], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    const meterWithAttachment = container.querySelector('#fyby-context-meter')?.textContent ?? '';
    expect(meterWithAttachment).not.toBe(meterBaseline);

    estimateTokenCountSpy.mockClear();

    await act(async () => {
      setTextareaValue(textarea, '   \n\t  ');
      await flushMicrotasks(2);
    });

    expect(estimateTokenCountSpy).not.toHaveBeenCalled();
    expect(container.querySelector('#fyby-context-meter')?.textContent ?? '').toBe(
      meterWithAttachment,
    );

    const sendBtn = container.querySelector('#fyby-send-btn') as HTMLButtonElement;
    await act(async () => {
      sendBtn.click();
      await flushMicrotasks();
    });

    expect(sendSpy).toHaveBeenCalledTimes(1);
    expect(container.querySelector('[data-attachment-chip="notes.txt"]')).toBeNull();
    expect(container.querySelector('#fyby-context-meter')?.textContent ?? '').toBe(meterBaseline);
  });
});
