/**
 * AudioWorkletProcessor that captures mono Float32 PCM frames on the audio
 * rendering thread and transfers each chunk to the main thread for offline STT.
 */
class PcmRecorderProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this._active = true;
    this.port.onmessage = (event) => {
      if (event.data === 'stop') {
        this._active = false;
      }
    };
  }

  process(inputs) {
    if (!this._active) {
      return false;
    }

    const input = inputs[0];
    const channel = input && input[0];
    if (channel && channel.length > 0) {
      const chunk = new Float32Array(channel.length);
      chunk.set(channel);
      this.port.postMessage(chunk, [chunk.buffer]);
    }

    return true;
  }
}

registerProcessor('pcm-recorder-processor', PcmRecorderProcessor);
