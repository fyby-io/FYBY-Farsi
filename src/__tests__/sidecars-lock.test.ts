import { describe, expect, it } from 'vitest';
import sidecarsLock from '../../scripts/sidecars.lock.json';

type LockEntry = {
  release?: string;
  commit?: string;
  url: string;
  sha256: string;
  notes?: string;
};

type LockManifest = {
  schemaVersion: number;
  targets: Record<string, Record<string, LockEntry>>;
};

describe('scripts/sidecars.lock.json manifest', () => {
  it('defines pinned URLs and lowercase 64-char SHA-256 digests for all 13 macOS and Windows sidecar archives', () => {
    const manifest = sidecarsLock as LockManifest;
    expect(manifest.schemaVersion).toBe(1);

    const expectedEntries: Record<string, string[]> = {
      'macos-arm64': ['llama', 'piper1-gpl', 'whisper', 'sd', 'sd-ggml'],
      'macos-x64': ['llama', 'piper', 'piper-phonemize', 'whisper'],
      'windows-x64': ['llama', 'piper', 'whisper', 'sd'],
    };

    expect(Object.keys(manifest.targets).sort()).toEqual(Object.keys(expectedEntries).sort());

    let totalEntries = 0;
    for (const [target, keys] of Object.entries(expectedEntries)) {
      const targetEntries = manifest.targets[target];
      expect(Object.keys(targetEntries).sort()).toEqual([...keys].sort());
      for (const key of keys) {
        const entry = targetEntries[key];
        totalEntries += 1;
        expect(entry.release || entry.commit).toBeTruthy();
        expect(entry.url).toMatch(/^https:\/\/github\.com\//);
        expect(entry.sha256).toMatch(/^[0-9a-f]{64}$/);
      }
    }
    expect(totalEntries).toBe(13);
    expect(manifest.targets['macos-arm64'].whisper.url).toContain(
      'ggml-org/whisper.cpp/archive/refs/tags/v1.9.6.tar.gz',
    );
    expect(manifest.targets['macos-x64'].whisper.url).toContain(
      'ggml-org/whisper.cpp/archive/refs/tags/v1.9.6.tar.gz',
    );
    expect(manifest.targets['windows-x64'].whisper.url).toContain(
      'ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip',
    );
    expect(manifest.targets['macos-arm64'].sd.url).toContain(
      'leejet/stable-diffusion.cpp/archive/',
    );
    expect(manifest.targets['macos-arm64'].sd.url).not.toContain('macOS-26');
    expect(manifest.targets['macos-arm64']['sd-ggml'].url).toContain('leejet/ggml/archive/');
  });
});
