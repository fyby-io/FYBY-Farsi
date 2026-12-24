// @vitest-environment jsdom
import { isTauri } from '@tauri-apps/api/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@tauri-apps/api/core')>();
  return { ...actual, isTauri: vi.fn(() => false) };
});

import { Composer } from '@/components/chat/Composer';
import { getDict } from '@/lib/i18n';
import { api } from '@/lib/tauri';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';

function createMockFile(name: string, content: string, type: string, sizeOverride?: number): File {
  const file = new File([content], name, { type });
  if (sizeOverride !== undefined) {
    Object.defineProperty(file, 'size', { value: sizeOverride });
  }
  return file;
}

async function flushMicrotasks(ticks = 6): Promise<void> {
  for (let i = 0; i < ticks; i += 1) {
    await Promise.resolve();
    await new Promise((r) => setTimeout(r, 0));
  }
}

describe('Context-Aware PDF & DOCX Chat Attachments', () => {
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
    vi.mocked(isTauri).mockReturnValue(false);
  });

  it('accepts .pdf and .docx in #fyby-attach-input', () => {
    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement | null;
    expect(input).not.toBeNull();
    const accept = input?.getAttribute('accept') ?? '';
    expect(accept).toContain('.pdf');
    expect(accept).toContain('.docx');
    expect(accept).toContain('application/pdf');
    expect(accept).toContain(
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    );
  });

  it('shows loading indicator, attaches short PDF inline, updates context meter, and sends extracted text', async () => {
    let resolveExtract!: (val: Awaited<ReturnType<typeof api.extractChatDocument>>) => void;
    const extractSpy = vi.spyOn(api, 'extractChatDocument').mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveExtract = resolve;
        }),
    );
    const sendSpy = vi.spyOn(useChatStore.getState(), 'sendMessage').mockResolvedValue();

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const meterBefore = container.querySelector('#fyby-context-meter')?.textContent ?? '';
    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const pdfFile = createMockFile('contract.pdf', '%PDF-1.4 short sample', 'application/pdf');

    await act(async () => {
      Object.defineProperty(input, 'files', { value: [pdfFile], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    // Loading indicator is shown while extraction is in-flight
    expect(container.querySelector('[data-extracting-chip="contract.pdf"]')).not.toBeNull();
    expect(extractSpy).toHaveBeenCalledTimes(1);

    // Resolve extraction as inline full-text mode
    await act(async () => {
      resolveExtract({
        mode: 'inline',
        fileName: 'contract.pdf',
        fileKind: 'pdf',
        sizeBytes: 1024,
        charCount: 380,
        lineCount: 12,
        sectionCount: 1,
        estimatedTokens: 160,
        tokenBudget: 1600,
        text: '### Page 1\nThis is the full normalized contract text for immediate inline analysis.',
        collectionId: null,
        documentId: null,
      });
      await flushMicrotasks();
    });

    // Loading chip gone, inline chip present with Full text badge, no unsupportedFileType toast
    expect(container.querySelector('[data-extracting-chip="contract.pdf"]')).toBeNull();
    const chip = container.querySelector('[data-attachment-chip="contract.pdf"]');
    expect(chip).not.toBeNull();
    expect(chip?.querySelector('[data-doc-mode-badge="inline"]')?.textContent).toBe(
      getDict('en').documentModeFullText,
    );

    const notifs = useNotificationStore.getState().history.map((n) => n.message);
    expect(notifs.some((m) => m.includes(getDict('en').unsupportedFileType))).toBe(false);

    // Context meter updated with extracted tokens
    const meterAfter = container.querySelector('#fyby-context-meter')?.textContent ?? '';
    expect(meterAfter).not.toBe(meterBefore);

    // Sending message includes extracted text in payload
    const sendBtn = container.querySelector('#fyby-send-btn') as HTMLButtonElement;
    expect(sendBtn.disabled).toBe(false);
    await act(async () => {
      sendBtn.click();
      await flushMicrotasks();
    });

    expect(sendSpy).toHaveBeenCalledTimes(1);
    const sentPayload = sendSpy.mock.calls[0][0];
    expect(sentPayload).toContain('[Attached File: contract.pdf]');
    expect(sentPayload).toContain('full normalized contract text');
  });

  it('switches oversized DOCX to ephemeral FTS5 retrieval chip and removes FTS5 records on chip removal', async () => {
    vi.mocked(isTauri).mockReturnValue(true);
    vi.spyOn(api, 'extractChatDocument').mockResolvedValue({
      mode: 'retrieval',
      fileName: 'manual-120p.docx',
      fileKind: 'docx',
      sizeBytes: 3_500_000,
      charCount: 180_000,
      lineCount: 4200,
      sectionCount: 95,
      estimatedTokens: 60_000,
      tokenBudget: 2457,
      text: null,
      collectionId: 'eph-col-1',
      documentId: 'eph-doc-1',
    });
    const removeSpy = vi.spyOn(api, 'removeChatDocument').mockResolvedValue();

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const docxFile = createMockFile(
      'manual-120p.docx',
      'PK\x03\x04mock',
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      3_500_000,
    );

    await act(async () => {
      Object.defineProperty(input, 'files', { value: [docxFile], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    const retrievalChip = container.querySelector('[data-retrieval-chip="manual-120p.docx"]');
    expect(retrievalChip).not.toBeNull();
    expect(retrievalChip?.querySelector('[data-doc-mode-badge="retrieval"]')?.textContent).toBe(
      getDict('en').documentModeRetrieval,
    );

    // Click remove button -> invokes removeChatDocument and removes chip
    const removeBtn = retrievalChip?.querySelector(
      'button[aria-label*="manual-120p.docx"]',
    ) as HTMLButtonElement;
    expect(removeBtn).not.toBeNull();

    await act(async () => {
      removeBtn.click();
      await flushMicrotasks();
    });

    expect(removeSpy).toHaveBeenCalledWith('eph-doc-1');
    expect(container.querySelector('[data-retrieval-chip="manual-120p.docx"]')).toBeNull();
  });

  it('displays localized English and Persian errors for >15 MiB, scanned PDFs, and encrypted PDFs', async () => {
    for (const locale of ['en', 'fa'] as const) {
      useSettingsStore.setState({ locale });
      useNotificationStore.setState({ history: [], toasts: [] });
      const dict = getDict(locale);

      const extractSpy = vi
        .spyOn(api, 'extractChatDocument')
        .mockRejectedValueOnce({
          code: 'INVALID_INPUT',
          message: 'PDF_SCANNED_OR_EMPTY: no text',
          messageFa: 'PDF_SCANNED_OR_EMPTY: متن یافت نشد',
          recoverable: true,
        })
        .mockRejectedValueOnce({
          code: 'INVALID_INPUT',
          message: 'PDF_ENCRYPTED: password required',
          messageFa: 'PDF_ENCRYPTED: رمزگذاری‌شده',
          recoverable: true,
        });

      act(() => {
        if (root) root.unmount();
        root = createRoot(container);
        root.render(<Composer />);
      });

      const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
      const hugePdf = createMockFile('huge.pdf', 'x', 'application/pdf', 16 * 1024 * 1024);
      const scannedPdf = createMockFile('scan.pdf', '%PDF-1.4', 'application/pdf');
      const encryptedPdf = createMockFile('locked.pdf', '%PDF-1.4', 'application/pdf');

      await act(async () => {
        Object.defineProperty(input, 'files', {
          value: [hugePdf, scannedPdf, encryptedPdf],
          configurable: true,
        });
        input.dispatchEvent(new Event('change', { bubbles: true }));
        await flushMicrotasks();
      });

      const messages = useNotificationStore.getState().history.map((n) => n.message);
      expect(messages.some((m) => m.includes(dict.documentTooLarge))).toBe(true);
      expect(messages.some((m) => m.includes(dict.pdfScannedError))).toBe(true);
      expect(messages.some((m) => m.includes(dict.pdfEncryptedError))).toBe(true);
      expect(extractSpy).toHaveBeenCalledTimes(2);
      extractSpy.mockRestore();
    }
  });

  it('discards stale inline PDF attachment when active conversation switches mid-extraction', async () => {
    let resolveExtract!: (val: Awaited<ReturnType<typeof api.extractChatDocument>>) => void;
    vi.spyOn(api, 'extractChatDocument').mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveExtract = resolve;
        }),
    );

    useChatStore.setState({ activeConversationId: 'conv-a' });
    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const pdfFile = createMockFile('secret-a.pdf', '%PDF-1.4', 'application/pdf');
    await act(async () => {
      Object.defineProperty(input, 'files', { value: [pdfFile], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    expect(container.querySelector('[data-extracting-chip="secret-a.pdf"]')).not.toBeNull();

    // Switch conversation before extraction finishes
    await act(async () => {
      useChatStore.setState({ activeConversationId: 'conv-b' });
      await flushMicrotasks();
    });

    // Now resolve the stale extraction from conv-a
    await act(async () => {
      resolveExtract({
        mode: 'inline',
        fileName: 'secret-a.pdf',
        fileKind: 'pdf',
        sizeBytes: 512,
        charCount: 100,
        lineCount: 3,
        sectionCount: 1,
        estimatedTokens: 40,
        tokenBudget: 1600,
        text: 'Confidential text from conv-a',
        collectionId: null,
        documentId: null,
      });
      await flushMicrotasks();
    });

    // Must NOT appear in conv-b
    expect(container.querySelector('[data-attachment-chip="secret-a.pdf"]')).toBeNull();
  });

  it('uses remote ctxLimit 16384, forwards cumulative existingInlineTokens, and syncs chatStore ephemeral lifecycle', async () => {
    vi.mocked(isTauri).mockReturnValue(true);
    useSettingsStore.setState({ useRemoteProvider: true });

    const extractSpy = vi
      .spyOn(api, 'extractChatDocument')
      .mockResolvedValueOnce({
        mode: 'inline',
        fileName: 'first.pdf',
        fileKind: 'pdf',
        sizeBytes: 512,
        charCount: 400,
        lineCount: 10,
        sectionCount: 1,
        estimatedTokens: 320,
        tokenBudget: 4915,
        text: 'First PDF text',
        collectionId: null,
        documentId: null,
      })
      .mockResolvedValueOnce({
        mode: 'retrieval',
        fileName: 'second.pdf',
        fileKind: 'pdf',
        sizeBytes: 2048,
        charCount: 20000,
        lineCount: 400,
        sectionCount: 12,
        estimatedTokens: 5000,
        tokenBudget: 4915,
        text: null,
        collectionId: 'eph-col-2',
        documentId: 'eph-doc-2',
      });

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const f1 = createMockFile('first.pdf', '%PDF-1.4', 'application/pdf');
    const f2 = createMockFile('second.pdf', '%PDF-1.4', 'application/pdf');
    await act(async () => {
      Object.defineProperty(input, 'files', { value: [f1, f2], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    expect(extractSpy).toHaveBeenCalledTimes(2);
    expect(extractSpy.mock.calls[0][0].ctxLimit).toBe(16384);
    expect(extractSpy.mock.calls[0][0].existingInlineTokens).toBe(0);
    expect(extractSpy.mock.calls[1][0].ctxLimit).toBe(16384);
    expect(extractSpy.mock.calls[1][0].existingInlineTokens).toBe(320);

    // createNewChat must clear pendingEphemeralDocs & pendingEphemeralCollectionId
    expect(useChatStore.getState().pendingEphemeralDocs.length).toBe(1);
    const removeSpy = vi.spyOn(api, 'removeChatDocument').mockResolvedValue();
    await act(async () => {
      await useChatStore.getState().createNewChat();
    });
    expect(useChatStore.getState().pendingEphemeralDocs).toEqual([]);
    expect(useChatStore.getState().pendingEphemeralCollectionId).toBeNull();
    expect(removeSpy).toHaveBeenCalledWith('eph-doc-2');

    // selectSearchHit & hydrate must load conversation ephemeral docs
    const listEphSpy = vi.spyOn(api, 'listConversationEphemeralDocuments').mockResolvedValue([
      {
        id: 'eph-hit-1',
        collectionId: 'eph-col-hit',
        fileName: 'attached.pdf',
        relativePath: 'attached.pdf',
        sourcePath: 'chat-upload://x/attached.pdf',
        fileKind: 'pdf',
        sizeBytes: 1200,
        charCount: 9000,
        sectionCount: 4,
        contentHash: 'abc',
        modifiedMs: 0,
        indexedAt: '2026-01-01T00:00:00Z',
      },
    ]);
    vi.spyOn(api, 'getConversationMessages').mockResolvedValue([]);
    vi.spyOn(api, 'listConversations').mockResolvedValue([]);
    vi.spyOn(api, 'activeGenerationIds').mockResolvedValue([]);

    await act(async () => {
      await useChatStore.getState().selectSearchHit({
        messageId: 'title-conv-hit',
        conversationId: 'conv-hit',
        conversationTitle: 'Hit Chat',
        role: 'user',
        snippet: 'hit',
        createdAt: '2026-01-01T00:00:00Z',
      });
    });
    expect(listEphSpy).toHaveBeenCalledWith('conv-hit');
    expect(useChatStore.getState().ephemeralDocsByConv['conv-hit']?.[0]?.id).toBe('eph-hit-1');

    listEphSpy.mockClear();
    await act(async () => {
      await useChatStore.getState().hydrate();
    });
    expect(listEphSpy).toHaveBeenCalledWith('conv-hit');
  });

  it('falls back to preview extraction on missing-bridge TypeError in browser mode while rethrowing structured errors and desktop TypeErrors', async () => {
    vi.mocked(isTauri).mockReturnValue(false);

    // 1. Browser preview: engine-agnostic TypeError (no private global name) falls back to preview mode
    const extractSpy = vi
      .spyOn(api, 'extractChatDocument')
      .mockRejectedValueOnce(new TypeError('undefined is not an object'))
      .mockRejectedValueOnce(new TypeError('undefined is not an object'))
      .mockRejectedValueOnce(new Error('unexpected backend error'));

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const input = container.querySelector('#fyby-attach-input') as HTMLInputElement;
    const smallPdf = createMockFile('preview-small.pdf', '%PDF-1.4', 'application/pdf', 1024);
    const largePdf = createMockFile('preview-large.pdf', '%PDF-1.4', 'application/pdf', 200 * 1024);
    const brokenPdf = createMockFile('broken.pdf', '%PDF-1.4', 'application/pdf', 1024);

    await act(async () => {
      Object.defineProperty(input, 'files', {
        value: [smallPdf, largePdf, brokenPdf],
        configurable: true,
      });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    expect(extractSpy).toHaveBeenCalledTimes(3);
    expect(container.querySelector('[data-attachment-chip="preview-small.pdf"]')).not.toBeNull();
    expect(container.querySelector('[data-retrieval-chip="preview-large.pdf"]')).not.toBeNull();
    expect(container.querySelector('[data-attachment-chip="broken.pdf"]')).toBeNull();

    const browserErrors = useNotificationStore.getState().history.map((n) => n.message);
    expect(browserErrors.some((m) => m.includes('broken.pdf'))).toBe(true);

    // 2. Desktop Tauri runtime: TypeError must NOT fall back to preview mode and must notify error
    useNotificationStore.setState({ history: [], toasts: [] });
    vi.mocked(isTauri).mockReturnValue(true);
    extractSpy.mockRejectedValueOnce(new TypeError('desktop bridge type failure'));

    const desktopPdf = createMockFile('desktop-err.pdf', '%PDF-1.4', 'application/pdf', 1024);
    await act(async () => {
      Object.defineProperty(input, 'files', { value: [desktopPdf], configurable: true });
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await flushMicrotasks();
    });

    expect(container.querySelector('[data-attachment-chip="desktop-err.pdf"]')).toBeNull();
    const desktopErrors = useNotificationStore.getState().history.map((n) => n.message);
    expect(desktopErrors.some((m) => m.includes('desktop-err.pdf'))).toBe(true);
  });
});
