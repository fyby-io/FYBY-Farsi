// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Composer } from '@/components/chat/Composer';
import { VoiceManagerModal } from '@/components/tts/VoiceManagerModal';
import {
  bytesToBase64,
  downsampleFloat32,
  encodePcm16Wav,
} from '@/lib/audioRecorder';
import { useChatStore } from '@/stores/chatStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';
import { useSttStore } from '@/stores/sttStore';

describe('Offline Persian & Bilingual Voice Input (Phase 4 — whisper.cpp STT)', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement('div');
    document.body.appendChild(container);

    HTMLDialogElement.prototype.showModal = vi.fn(function (this: HTMLDialogElement) {
      this.setAttribute('open', '');
    });
    HTMLDialogElement.prototype.close = vi.fn(function (this: HTMLDialogElement) {
      this.removeAttribute('open');
    });

    useSettingsStore.setState({
      locale: 'fa',
      theme: 'dark',
      numerals: 'persian',
      activeModal: null,
    });
    useStreamStore.setState({ streams: {} });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
      draftsByConv: {},
      pendingImages: [],
      pendingKnowledgeCollectionId: null,
      attachmentDataUrls: {},
      errorByConv: {},
      interruptedMessageIds: {},
    });
    useSttStore.setState({
      status: null,
      selectedModelId: 'whisper-large-v3-turbo-q5_0',
      language: 'fa',
      recording: false,
      transcribing: false,
      elapsedSec: 0,
      engineDownload: null,
      modelDownloads: {},
    });
  });

  afterEach(() => {
    useSttStore.getState().cancelRecording();
    if (root) {
      act(() => {
        root?.unmount();
      });
      root = null;
    }
    container.remove();
    vi.restoreAllMocks();
  });

  it('downsamples 48kHz audio to 16kHz and encodes a valid RIFF/WAVE PCM16 payload', () => {
    const src48k = new Float32Array(480); // 10ms at 48kHz
    for (let i = 0; i < src48k.length; i += 1) {
      src48k[i] = Math.sin((2 * Math.PI * 440 * i) / 48000);
    }
    const dst16k = downsampleFloat32(src48k, 48_000, 16_000);
    expect(dst16k.length).toBe(160);

    const wav = encodePcm16Wav(dst16k, 16_000);
    expect(wav.byteLength).toBe(44 + 160 * 2);
    expect(String.fromCharCode(...wav.slice(0, 4))).toBe('RIFF');
    expect(String.fromCharCode(...wav.slice(8, 12))).toBe('WAVE');
    const b64 = bytesToBase64(wav);
    expect(b64.startsWith('UklGR')).toBe(true); // Base64 for "RIFF"
  });

  it('toggles Composer voice recording bar and inserts transcribed Persian text into draft', async () => {
    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const micBtn = container.querySelector('#fyby-mic-btn') as HTMLButtonElement | null;
    expect(micBtn).not.toBeNull();

    // Start recording in preview mode
    await act(async () => {
      micBtn?.click();
    });
    expect(useSttStore.getState().recording).toBe(true);
    expect(container.querySelector('[data-stt-recording-bar]')).not.toBeNull();

    // Stop & transcribe -> inserts Persian text into Composer textarea
    const finishBtn = container.querySelector('#fyby-stt-finish-btn') as HTMLButtonElement | null;
    expect(finishBtn).not.toBeNull();
    await act(async () => {
      finishBtn?.click();
      await new Promise((r) => setTimeout(r, 240));
    });

    expect(useSttStore.getState().recording).toBe(false);
    const textarea = container.querySelector('#fyby-composer-input') as HTMLTextAreaElement | null;
    expect(textarea?.value).toContain('فای بای');
  });

  it('renders unified VoiceManagerModal with Speech-to-Text (whisper.cpp) tab and models', async () => {
    useSettingsStore.setState({ activeModal: 'voices' });

    await act(async () => {
      root = createRoot(container);
      root.render(<VoiceManagerModal />);
    });

    const sttTabBtn = Array.from(container.querySelectorAll('[role="tab"]')).find((b) =>
      b.textContent?.includes('شنیدار'),
    ) as HTMLButtonElement | undefined;
    expect(sttTabBtn).toBeDefined();

    await act(async () => {
      sttTabBtn?.click();
    });

    expect(container.textContent).toContain('ویسپر لارج ۳ توربو');
    expect(container.querySelector('[data-stt-lang="fa"]')).not.toBeNull();
  });
});
