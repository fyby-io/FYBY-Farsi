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
  startMicWavRecorder,
} from '@/lib/audioRecorder';
import { useChatStore } from '@/stores/chatStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';
import { useSttStore } from '@/stores/sttStore';

describe('Offline Persian & Bilingual Voice Input (Phase 4 — whisper.cpp STT)', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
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

describe('startMicWavRecorder (AudioWorkletNode)', () => {
  const originalMediaDevices = navigator.mediaDevices;
  const originalAudioContext = window.AudioContext;
  const originalAudioWorkletNode = window.AudioWorkletNode;

  afterEach(() => {
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      writable: true,
      value: originalMediaDevices,
    });
    Object.defineProperty(window, 'AudioContext', {
      configurable: true,
      writable: true,
      value: originalAudioContext,
    });
    Object.defineProperty(window, 'AudioWorkletNode', {
      configurable: true,
      writable: true,
      value: originalAudioWorkletNode,
    });
    vi.restoreAllMocks();
  });

  function setupMockAudioEnv(options?: {
    hasAudioWorklet?: boolean;
    hasAudioWorkletNode?: boolean;
    addModuleImpl?: (url: string | URL) => Promise<void>;
    workletConnectImpl?: () => void;
    sampleRate?: number;
  }) {
    const {
      hasAudioWorklet = true,
      hasAudioWorkletNode = true,
      addModuleImpl = async () => {},
      workletConnectImpl,
      sampleRate = 48_000,
    } = options ?? {};

    const trackStop = vi.fn();
    const mockStream = {
      getTracks: () => [{ stop: trackStop }],
    } as unknown as MediaStream;

    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      writable: true,
      value: {
        getUserMedia: vi.fn().mockResolvedValue(mockStream),
      },
    });

    const sourceConnect = vi.fn();
    const sourceDisconnect = vi.fn();
    const mockSource = {
      connect: sourceConnect,
      disconnect: sourceDisconnect,
    };

    const gainConnect = vi.fn();
    const gainDisconnect = vi.fn();
    const mockGain = {
      gain: { value: 1 },
      connect: gainConnect,
      disconnect: gainDisconnect,
    };

    const mockDestination = { kind: 'destination' };
    const addModule = vi.fn(addModuleImpl);
    const resume = vi.fn().mockResolvedValue(undefined);
    const close = vi.fn().mockResolvedValue(undefined);

    const mockCtx = {
      state: 'suspended',
      sampleRate,
      destination: mockDestination,
      audioWorklet: hasAudioWorklet ? { addModule } : undefined,
      resume,
      close,
      createMediaStreamSource: vi.fn(() => mockSource),
      createGain: vi.fn(() => mockGain),
    };

    function mockAudioContextCtor() {
      return mockCtx;
    }
    const MockAudioContext = vi.fn(mockAudioContextCtor);
    Object.defineProperty(window, 'AudioContext', {
      configurable: true,
      writable: true,
      value: MockAudioContext,
    });

    const workletConnect = vi.fn(workletConnectImpl);
    const workletDisconnect = vi.fn();
    const portPostMessage = vi.fn();
    const portClose = vi.fn();
    const mockPort: {
      onmessage: ((ev: MessageEvent<Float32Array>) => void) | null;
      postMessage: ReturnType<typeof vi.fn>;
      close: ReturnType<typeof vi.fn>;
    } = {
      onmessage: null,
      postMessage: portPostMessage,
      close: portClose,
    };

    const mockWorkletNode = {
      port: mockPort,
      connect: workletConnect,
      disconnect: workletDisconnect,
    };

    function mockAudioWorkletNodeCtor() {
      return mockWorkletNode;
    }
    const MockAudioWorkletNode = vi.fn(mockAudioWorkletNodeCtor);
    Object.defineProperty(window, 'AudioWorkletNode', {
      configurable: true,
      writable: true,
      value: hasAudioWorkletNode ? MockAudioWorkletNode : undefined,
    });

    return {
      trackStop,
      mockStream,
      mockCtx,
      addModule,
      resume,
      close,
      sourceConnect,
      sourceDisconnect,
      gainConnect,
      gainDisconnect,
      mockGain,
      mockDestination,
      workletConnect,
      workletDisconnect,
      mockPort,
      portPostMessage,
      portClose,
      MockAudioWorkletNode,
      mockWorkletNode,
    };
  }

  it('loads the static worklet module, wires AudioWorkletNode, collects chunks, and encodes WAV on stop()', async () => {
    const env = setupMockAudioEnv({ sampleRate: 48_000 });

    const recorder = await startMicWavRecorder();

    expect(env.resume).toHaveBeenCalledTimes(1);
    expect(env.addModule).toHaveBeenCalledTimes(1);
    const moduleUrl = String(env.addModule.mock.calls[0][0]);
    expect(moduleUrl).toContain('audioRecorderWorklet.js');
    expect(moduleUrl.startsWith('data:')).toBe(false);
    expect(moduleUrl.startsWith('blob:')).toBe(false);

    expect(env.MockAudioWorkletNode).toHaveBeenCalledWith(env.mockCtx, 'pcm-recorder-processor', {
      numberOfInputs: 1,
      numberOfOutputs: 1,
      channelCount: 1,
      channelCountMode: 'explicit',
      channelInterpretation: 'speakers',
      outputChannelCount: [1],
    });
    expect(env.mockGain.gain.value).toBe(0);
    expect(env.sourceConnect).toHaveBeenCalledWith(env.mockWorkletNode);
    expect(env.workletConnect).toHaveBeenCalledWith(env.mockGain);
    expect(env.gainConnect).toHaveBeenCalledWith(env.mockDestination);

    // Emit two 240-sample chunks at 48kHz (480 samples = 10ms -> 160 samples at 16kHz)
    const chunk1 = new Float32Array(240).fill(0.25);
    const chunk2 = new Float32Array(240).fill(-0.25);
    env.mockPort.onmessage?.({ data: chunk1 } as MessageEvent<Float32Array>);
    env.mockPort.onmessage?.({ data: chunk2 } as MessageEvent<Float32Array>);

    const base64Wav = await recorder.stop();

    // Verify RIFF/WAVE header and exact expected 16kHz PCM16 byte size
    const binary = atob(base64Wav);
    const bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
    expect(String.fromCharCode(...bytes.slice(0, 4))).toBe('RIFF');
    expect(String.fromCharCode(...bytes.slice(8, 12))).toBe('WAVE');
    expect(bytes.byteLength).toBe(44 + 160 * 2);

    // Verify full resource cleanup on stop()
    expect(env.mockPort.onmessage).toBeNull();
    expect(env.portPostMessage).toHaveBeenCalledWith('stop');
    expect(env.portClose).toHaveBeenCalledTimes(1);
    expect(env.gainDisconnect).toHaveBeenCalledTimes(1);
    expect(env.workletDisconnect).toHaveBeenCalledTimes(1);
    expect(env.sourceDisconnect).toHaveBeenCalledTimes(1);
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('disconnects nodes, clears port handler, stops tracks, and closes AudioContext on cancel()', async () => {
    const env = setupMockAudioEnv();

    const recorder = await startMicWavRecorder();
    expect(env.mockPort.onmessage).not.toBeNull();

    recorder.cancel();

    expect(env.mockPort.onmessage).toBeNull();
    expect(env.portPostMessage).toHaveBeenCalledWith('stop');
    expect(env.portClose).toHaveBeenCalledTimes(1);
    expect(env.gainDisconnect).toHaveBeenCalledTimes(1);
    expect(env.workletDisconnect).toHaveBeenCalledTimes(1);
    expect(env.sourceDisconnect).toHaveBeenCalledTimes(1);
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('throws a descriptive error and stops media tracks when ctx.audioWorklet is unavailable', async () => {
    const env = setupMockAudioEnv({ hasAudioWorklet: false });

    await expect(startMicWavRecorder()).rejects.toThrow(/AudioWorklet/i);
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('throws a descriptive error and stops media tracks when AudioWorkletNode is unavailable', async () => {
    const env = setupMockAudioEnv({ hasAudioWorkletNode: false });

    await expect(startMicWavRecorder()).rejects.toThrow(/AudioWorklet/i);
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('stops media tracks and closes AudioContext when addModule rejects', async () => {
    const env = setupMockAudioEnv({
      addModuleImpl: async () => {
        throw new Error('Failed to load worklet module');
      },
    });

    await expect(startMicWavRecorder()).rejects.toThrow('Failed to load worklet module');
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('tears down nodes, port, media tracks, and AudioContext when graph connect() throws', async () => {
    const env = setupMockAudioEnv({
      workletConnectImpl: () => {
        throw new Error('Audio graph connect failed');
      },
    });

    await expect(startMicWavRecorder()).rejects.toThrow('Audio graph connect failed');
    expect(env.mockPort.onmessage).toBeNull();
    expect(env.portPostMessage).toHaveBeenCalledWith('stop');
    expect(env.portClose).toHaveBeenCalledTimes(1);
    expect(env.gainDisconnect).toHaveBeenCalledTimes(1);
    expect(env.workletDisconnect).toHaveBeenCalledTimes(1);
    expect(env.sourceDisconnect).toHaveBeenCalledTimes(1);
    expect(env.trackStop).toHaveBeenCalledTimes(1);
    expect(env.close).toHaveBeenCalledTimes(1);
  });

  it('registers PcmRecorderProcessor and posts copied mono Float32Array chunks until stopped', async () => {
    const posted: Array<{ data: Float32Array; transfer: Transferable[] }> = [];
    const mockPort: {
      onmessage: ((ev: MessageEvent<unknown>) => void) | null;
      postMessage: (data: Float32Array, transfer: Transferable[]) => void;
    } = {
      onmessage: null,
      postMessage: (data, transfer) => {
        posted.push({ data, transfer });
      },
    };

    class MockAudioWorkletProcessor {
      port = mockPort;
    }

    let registeredName = '';
    let RegisteredCtor:
      | (new () => {
          port: typeof mockPort;
          process: (inputs: Float32Array[][]) => boolean;
        })
      | null = null;

    const g = globalThis as unknown as {
      AudioWorkletProcessor?: unknown;
      registerProcessor?: (name: string, ctor: unknown) => void;
    };
    const prevProcessor = g.AudioWorkletProcessor;
    const prevRegister = g.registerProcessor;

    try {
      g.AudioWorkletProcessor = MockAudioWorkletProcessor;
      g.registerProcessor = (name: string, ctor: unknown) => {
        registeredName = name;
        RegisteredCtor = ctor as typeof RegisteredCtor;
      };

      // @ts-expect-error -- plain JS AudioWorklet module has no TypeScript declaration
      await import('../lib/audioRecorderWorklet.js');

      expect(registeredName).toBe('pcm-recorder-processor');
      expect(RegisteredCtor).not.toBeNull();

      const processor = new RegisteredCtor!();
      const inputChannel = new Float32Array([0.1, -0.2, 0.3, -0.4]);
      const keepAlive = processor.process([[inputChannel]]);

      expect(keepAlive).toBe(true);
      expect(posted).toHaveLength(1);
      expect(posted[0].data).toBeInstanceOf(Float32Array);
      expect(posted[0].data).not.toBe(inputChannel);
      expect(Array.from(posted[0].data)).toEqual(Array.from(inputChannel));
      expect(posted[0].transfer).toEqual([posted[0].data.buffer]);

      // Stopping via port message terminates processing cleanly
      mockPort.onmessage?.({ data: 'stop' } as MessageEvent<unknown>);
      expect(processor.process([[inputChannel]])).toBe(false);
      expect(posted).toHaveLength(1);
    } finally {
      g.AudioWorkletProcessor = prevProcessor;
      g.registerProcessor = prevRegister;
    }
  });
});
