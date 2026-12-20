/**
 * Pure WebAudio 16 kHz mono PCM16 WAV microphone recorder for offline whisper.cpp STT.
 * Downsamples any system microphone rate (44.1/48 kHz) cleanly to 16 kHz PCM16 with
 * zero MediaRecorder codec ambiguity across Windows WebView2 and macOS WKWebView.
 */

export const TARGET_SAMPLE_RATE = 16_000;
const PCM_RECORDER_PROCESSOR_NAME = 'pcm-recorder-processor';

/** Downsamples a Float32 PCM buffer from `srcRate` to `dstRate` using linear interpolation. */
export function downsampleFloat32(
  input: Float32Array,
  srcRate: number,
  dstRate: number = TARGET_SAMPLE_RATE,
): Float32Array {
  if (srcRate <= 0 || input.length === 0 || Math.abs(srcRate - dstRate) < 1) {
    return input;
  }
  const ratio = srcRate / dstRate;
  const outLength = Math.max(1, Math.round(input.length / ratio));
  const out = new Float32Array(outLength);
  for (let i = 0; i < outLength; i += 1) {
    const srcPos = i * ratio;
    const idx0 = Math.floor(srcPos);
    const idx1 = Math.min(input.length - 1, idx0 + 1);
    const frac = srcPos - idx0;
    out[i] = input[idx0] * (1 - frac) + input[idx1] * frac;
  }
  return out;
}

/** Encodes mono Float32 samples into a standard RIFF/WAVE PCM16 buffer. */
export function encodePcm16Wav(
  samples: Float32Array,
  sampleRate: number = TARGET_SAMPLE_RATE,
): Uint8Array {
  const numSamples = samples.length;
  const dataSize = numSamples * 2;
  const buffer = new ArrayBuffer(44 + dataSize);
  const view = new DataView(buffer);

  const writeStr = (offset: number, str: string) => {
    for (let i = 0; i < str.length; i += 1) {
      view.setUint8(offset + i, str.charCodeAt(i));
    }
  };

  writeStr(0, 'RIFF');
  view.setUint32(4, 36 + dataSize, true);
  writeStr(8, 'WAVE');
  writeStr(12, 'fmt ');
  view.setUint32(16, 16, true); // PCM chunk size
  view.setUint16(20, 1, true); // AudioFormat = PCM
  view.setUint16(22, 1, true); // NumChannels = 1 (mono)
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true); // ByteRate
  view.setUint16(32, 2, true); // BlockAlign
  view.setUint16(34, 16, true); // BitsPerSample
  writeStr(36, 'data');
  view.setUint32(40, dataSize, true);

  let offset = 44;
  for (let i = 0; i < numSamples; i += 1) {
    const clamped = Math.max(-1, Math.min(1, samples[i]));
    view.setInt16(offset, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
    offset += 2;
  }

  return new Uint8Array(buffer);
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export interface ActiveMicRecorder {
  stop: () => Promise<string>;
  cancel: () => void;
}

export async function startMicWavRecorder(): Promise<ActiveMicRecorder> {
  if (
    typeof navigator === 'undefined' ||
    !navigator.mediaDevices ||
    typeof navigator.mediaDevices.getUserMedia !== 'function'
  ) {
    throw new Error('Microphone access is not available in this environment.');
  }

  const stream = await navigator.mediaDevices.getUserMedia({
    audio: {
      channelCount: 1,
      echoCancellation: true,
      noiseSuppression: true,
      autoGainControl: true,
    },
  });

  const AudioCtx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx) {
    stream.getTracks().forEach((t) => {
      t.stop();
    });
    throw new Error('WebAudio AudioContext is unavailable.');
  }

  const ctx = new AudioCtx();
  const WorkletNodeCtor =
    typeof window !== 'undefined' && typeof window.AudioWorkletNode === 'function'
      ? window.AudioWorkletNode
      : undefined;
  if (!ctx.audioWorklet || typeof ctx.audioWorklet.addModule !== 'function' || !WorkletNodeCtor) {
    stream.getTracks().forEach((t) => {
      t.stop();
    });
    void ctx.close().catch(() => {});
    throw new Error('WebAudio AudioWorklet is not supported in this environment.');
  }

  let source: MediaStreamAudioSourceNode | null = null;
  let workletNode: AudioWorkletNode | null = null;
  let muteGain: GainNode | null = null;
  const chunks: Float32Array[] = [];
  let totalFrames = 0;
  let stopped = false;

  const cleanup = () => {
    if (stopped) return;
    stopped = true;
    try {
      if (workletNode) {
        workletNode.port.onmessage = null;
        workletNode.port.postMessage?.('stop');
        workletNode.port.close?.();
      }
    } catch {
      // ignore port cleanup errors
    }
    for (const node of [muteGain, workletNode, source]) {
      try {
        node?.disconnect();
      } catch {
        // ignore disconnect errors
      }
    }
    stream.getTracks().forEach((t) => {
      t.stop();
    });
    void ctx.close().catch(() => {});
  };

  try {
    if (ctx.state === 'suspended') {
      await ctx.resume();
    }
    const workletUrl = new URL('./audioRecorderWorklet.js', import.meta.url).href;
    await ctx.audioWorklet.addModule(workletUrl);

    source = ctx.createMediaStreamSource(stream);
    workletNode = new WorkletNodeCtor(ctx, PCM_RECORDER_PROCESSOR_NAME, {
      numberOfInputs: 1,
      numberOfOutputs: 1,
      channelCount: 1,
      channelCountMode: 'explicit',
      channelInterpretation: 'speakers',
      outputChannelCount: [1],
    });
    // Route through a muted GainNode so WebAudio pumps audio frames without echoing mic to speakers
    muteGain = ctx.createGain();
    muteGain.gain.value = 0;

    workletNode.port.onmessage = (ev: MessageEvent<Float32Array>) => {
      if (stopped) return;
      const data = ev.data;
      if (!(data instanceof Float32Array) || data.length === 0) return;
      chunks.push(data);
      totalFrames += data.length;
    };

    source.connect(workletNode);
    workletNode.connect(muteGain);
    muteGain.connect(ctx.destination);
  } catch (err) {
    cleanup();
    throw err;
  }

  return {
    cancel: () => {
      cleanup();
    },
    stop: async () => {
      const sampleRate = ctx.sampleRate || 48_000;
      cleanup();

      const merged = new Float32Array(totalFrames);
      let cursor = 0;
      for (const c of chunks) {
        merged.set(c, cursor);
        cursor += c.length;
      }

      const pcm16k = downsampleFloat32(merged, sampleRate, TARGET_SAMPLE_RATE);
      const wavBytes = encodePcm16Wav(pcm16k, TARGET_SAMPLE_RATE);
      return bytesToBase64(wavBytes);
    },
  };
}
