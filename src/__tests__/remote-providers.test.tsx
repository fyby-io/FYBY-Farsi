import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { SettingsModal } from '@/components/settings/SettingsModal';
import { api } from '@/lib/tauri';
import type { RemoteProviderProfile } from '@/lib/types';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

function mockDialogProto() {
  if (typeof HTMLDialogElement !== 'undefined') {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function showModal() {
        this.setAttribute('open', '');
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function close() {
        this.removeAttribute('open');
      };
    }
  }
}

describe('Named multi-provider profile registry', () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    mockDialogProto();
    localStorage.clear();
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);
    useSettingsStore.setState({
      activeModal: 'settings',
      settingsInitialTab: 'hardware',
      locale: 'en',
      theme: 'dark',
      confirmBeforeDelete: false,
      confirmDialog: null,
      useRemoteProvider: true,
      remoteProviders: [],
      activeRemoteProviderId: null,
      remoteProvider: {
        id: 'remote-default',
        label: 'Ollama / Magnitude Local',
        baseUrl: 'http://127.0.0.1:11434',
        apiKey: null,
        defaultModel: 'qwen2.5:7b',
        format: 'open_ai_compatible',
      },
    });
    useNotificationStore.setState({ toasts: [], history: [] });
  });

  afterEach(() => {
    act(() => {
      root.unmount();
    });
    host.remove();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it('creates isolated OpenAI, Anthropic, and OpenRouter profiles without copying API keys across presets', async () => {
    act(() => {
      root.render(createElement(SettingsModal));
    });

    // Click OpenAI preset -> creates OpenAI profile with empty key
    const openaiPreset = host.querySelector('[data-remote-preset="openai"]') as HTMLButtonElement;
    expect(openaiPreset).not.toBeNull();
    await act(async () => {
      openaiPreset.click();
    });

    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openai');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBeNull();

    // Save an API key on OpenAI
    await act(async () => {
      useSettingsStore.getState().setRemoteProvider({
        ...useSettingsStore.getState().remoteProvider,
        apiKey: 'sk-openai-only-123',
      });
    });
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-openai-only-123');

    // Click Anthropic preset -> must create Anthropic profile with apiKey: null (never copy OpenAI key)
    const anthropicPreset = host.querySelector(
      '[data-remote-preset="anthropic"]',
    ) as HTMLButtonElement;
    await act(async () => {
      anthropicPreset.click();
    });

    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-anthropic');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBeNull();
    expect(useSettingsStore.getState().remoteProvider.format).toBe('anthropic_messages');

    // Save a distinct Anthropic key
    await act(async () => {
      useSettingsStore.getState().setRemoteProvider({
        ...useSettingsStore.getState().remoteProvider,
        apiKey: 'sk-ant-only-456',
      });
    });

    // Click OpenRouter preset -> must create OpenRouter profile with apiKey: null
    const openrouterPreset = host.querySelector(
      '[data-remote-preset="openrouter"]',
    ) as HTMLButtonElement;
    await act(async () => {
      openrouterPreset.click();
    });
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openrouter');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBeNull();

    await act(async () => {
      useSettingsStore.getState().setRemoteProvider({
        ...useSettingsStore.getState().remoteProvider,
        apiKey: 'sk-or-only-789',
      });
    });

    // Verify all 3 profiles coexist with isolated credentials
    const profiles = useSettingsStore.getState().remoteProviders;
    expect(profiles).toHaveLength(3);
    expect(profiles.find((p) => p.id === 'remote-openai')?.apiKey).toBe('sk-openai-only-123');
    expect(profiles.find((p) => p.id === 'remote-anthropic')?.apiKey).toBe('sk-ant-only-456');
    expect(profiles.find((p) => p.id === 'remote-openrouter')?.apiKey).toBe('sk-or-only-789');

    // Switching back to OpenAI via preset chip restores OpenAI's own key
    await act(async () => {
      openaiPreset.click();
    });
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openai');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-openai-only-123');

    // Verify localStorage never contains any secret key
    const dumpedLocal = JSON.stringify(localStorage);
    expect(dumpedLocal).not.toContain('sk-openai-only-123');
    expect(dumpedLocal).not.toContain('sk-ant-only-456');
    expect(dumpedLocal).not.toContain('sk-or-only-789');
  });

  it('supports custom profiles, active deletion fallback, and disables useRemoteProvider when last profile is deleted', async () => {
    act(() => {
      root.render(createElement(SettingsModal));
    });

    const newCustomBtn = host.querySelector('#fyby-new-remote-profile-btn') as HTMLButtonElement;
    expect(newCustomBtn).not.toBeNull();

    await act(async () => {
      newCustomBtn.click();
    });
    const firstId = useSettingsStore.getState().activeRemoteProviderId;
    expect(firstId).toBeTruthy();

    await act(async () => {
      useSettingsStore.getState().setRemoteProvider({
        ...useSettingsStore.getState().remoteProvider,
        label: 'Work Gateway',
        baseUrl: 'https://proxy.work.example',
        apiKey: 'sk-work-key',
      });
    });

    await act(async () => {
      newCustomBtn.click();
    });
    const secondId = useSettingsStore.getState().activeRemoteProviderId;
    expect(secondId).toBeTruthy();
    expect(secondId).not.toBe(firstId);
    // New custom profile never copies the previous profile's key
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBeNull();

    // Deleting the active second profile falls back to the first profile
    const deleteSecondBtn = host.querySelector(
      `[data-delete-remote-profile="${secondId}"]`,
    ) as HTMLButtonElement;
    expect(deleteSecondBtn).not.toBeNull();
    await act(async () => {
      deleteSecondBtn.click();
    });

    expect(useSettingsStore.getState().remoteProviders).toHaveLength(1);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe(firstId);
    expect(useSettingsStore.getState().remoteProvider.label).toBe('Work Gateway');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-work-key');
    expect(useSettingsStore.getState().useRemoteProvider).toBe(true);

    // Deleting the final active profile disables useRemoteProvider cleanly
    const deleteFirstBtn = host.querySelector(
      `[data-delete-remote-profile="${firstId}"]`,
    ) as HTMLButtonElement;
    await act(async () => {
      deleteFirstBtn.click();
    });

    expect(useSettingsStore.getState().remoteProviders).toHaveLength(0);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBeNull();
    expect(useSettingsStore.getState().useRemoteProvider).toBe(false);
  });

  it('redacts all profile API keys in exportSettingsJson and preserves saved keys per profile ID on importSettingsJson', async () => {
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-openai',
      presetId: 'openai',
      label: 'OpenAI',
      baseUrl: 'https://api.openai.com',
      apiKey: 'sk-live-openai',
      defaultModel: 'gpt-4o-mini',
      format: 'open_ai_compatible',
    });
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-anthropic',
      presetId: 'anthropic',
      label: 'Anthropic',
      baseUrl: 'https://api.anthropic.com',
      apiKey: 'sk-live-anthropic',
      defaultModel: 'claude-sonnet-4-5',
      format: 'anthropic_messages',
    });

    const exported = useSettingsStore.getState().exportSettingsJson();
    expect(exported).not.toContain('sk-live-openai');
    expect(exported).not.toContain('sk-live-anthropic');

    const parsed = JSON.parse(exported);
    expect(parsed.settings.remoteProviders).toHaveLength(2);
    expect(
      parsed.settings.remoteProviders.every((p: RemoteProviderProfile) => p.apiKey === null),
    ).toBe(true);

    // Modify model in exported JSON and re-import: saved keys must be preserved per profile ID
    parsed.settings.remoteProviders[0].defaultModel = 'gpt-4o';
    const importRes = useSettingsStore.getState().importSettingsJson(JSON.stringify(parsed));
    expect(importRes.ok).toBe(true);

    const after = useSettingsStore.getState().remoteProviders;
    expect(after.find((p) => p.id === 'remote-openai')?.defaultModel).toBe('gpt-4o');
    expect(after.find((p) => p.id === 'remote-openai')?.apiKey).toBe('sk-live-openai');
    expect(after.find((p) => p.id === 'remote-anthropic')?.apiKey).toBe('sk-live-anthropic');
  });

  it('hydrates saved profiles and activeRemoteProviderId from SQLite in Tauri runtime and renders Persian labels', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    const dbProfiles: RemoteProviderProfile[] = [
      {
        id: 'remote-openai',
        presetId: 'openai',
        label: 'OpenAI',
        baseUrl: 'https://api.openai.com',
        apiKey: 'sk-sqlite-openai',
        defaultModel: 'gpt-4o-mini',
        format: 'open_ai_compatible',
        createdAt: '2026-01-01T00:00:00Z',
        updatedAt: '2026-01-01T00:00:00Z',
      },
      {
        id: 'remote-anthropic',
        presetId: 'anthropic',
        label: 'Anthropic',
        baseUrl: 'https://api.anthropic.com',
        apiKey: 'sk-sqlite-ant',
        defaultModel: 'claude-sonnet-4-5',
        format: 'anthropic_messages',
        createdAt: '2026-01-02T00:00:00Z',
        updatedAt: '2026-01-02T00:00:00Z',
      },
    ];

    vi.spyOn(api, 'getAllSettings').mockResolvedValue({
      locale: 'fa',
      useRemoteProvider: true,
      activeRemoteProviderId: 'remote-anthropic',
    });
    vi.spyOn(api, 'listRemoteProviders').mockResolvedValue(dbProfiles);
    vi.spyOn(api, 'probeSystemHardware').mockResolvedValue(
      useSettingsStore.getState().hardware ?? {
        os: 'linux',
        arch: 'x86_64',
        cpuName: 'Test CPU',
        cpuCoresPhysical: 4,
        cpuCoresLogical: 8,
        ramTotalMb: 16384,
        ramAvailableMb: 8192,
        gpus: [],
        primaryGpu: null,
        recommendedBackend: 'cpu',
        nvidiaDetected: false,
        cudaPackInstalled: false,
        cudaPackDir: '/tmp/cuda',
        defaultRecommendation: {
          recommendedQuant: 'Q4_K_M',
          nGpuLayers: 0,
          ctxSize: 4096,
          flashAttn: false,
          kvCacheType: 'q8_0',
          threads: 4,
          estimatedVramMb: 0,
          fitStatus: 'cpu_only',
          summaryFa: 'CPU',
        },
      },
    );
    vi.spyOn(api, 'getCudaPackStatus').mockResolvedValue(null as never);
    vi.spyOn(api, 'getAppDataDir').mockResolvedValue('/tmp/fyby');
    vi.spyOn(api, 'getStorageStats').mockResolvedValue(null as never);

    await act(async () => {
      await useSettingsStore.getState().hydrate();
    });

    expect(useSettingsStore.getState().remoteProviders).toHaveLength(2);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-anthropic');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-sqlite-ant');
    expect(useSettingsStore.getState().remoteProvider.baseUrl).toBe('https://api.anthropic.com');

    // Ensure localStorage mirror stripped keys during hydration
    expect(JSON.stringify(localStorage)).not.toContain('sk-sqlite-openai');
    expect(JSON.stringify(localStorage)).not.toContain('sk-sqlite-ant');

    // Render Persian locale UI and verify bilingual labels
    act(() => {
      root.render(createElement(SettingsModal));
    });
    expect(host.textContent).toContain('پروفایل‌های ذخیره‌شده');
    expect(host.textContent).toContain('+ پروفایل سفارشی جدید');
    expect(host.textContent).toContain('کلید ذخیره شده');
    expect(host.textContent).toContain('فعال');
  });

  it('respects confirmBeforeDelete and awaits profile deletion before sending notify()', async () => {
    useSettingsStore.setState({ confirmBeforeDelete: true });
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-work',
      presetId: null,
      label: 'Work API',
      baseUrl: 'https://work.example.com',
      apiKey: 'sk-work',
      defaultModel: 'gpt-4o',
      format: 'open_ai_compatible',
    });

    act(() => {
      root.render(createElement(SettingsModal));
    });

    const deleteBtn = host.querySelector(
      '[data-delete-remote-profile="remote-work"]',
    ) as HTMLButtonElement;
    expect(deleteBtn).not.toBeNull();

    await act(async () => {
      deleteBtn.click();
    });

    // Must request confirmation instead of deleting immediately
    expect(useSettingsStore.getState().remoteProviders).toHaveLength(1);
    const pending = useSettingsStore.getState().confirmDialog;
    expect(pending).not.toBeNull();
    expect(pending?.title).toContain('Work API');
    expect(useNotificationStore.getState().history).toHaveLength(0);

    // Confirming awaits deletion and posts an info system notification via notify()
    await act(async () => {
      await pending?.onConfirm();
    });

    expect(useSettingsStore.getState().remoteProviders).toHaveLength(0);
    const history = useNotificationStore.getState().history;
    expect(history).toHaveLength(1);
    expect(history[0].tone).toBe('info');
    expect(history[0].category).toBe('system');
    expect(history[0].message).toContain('Work API');
  });

  it('rejects cross-origin API key preservation during importSettingsJson while allowing normalized same-origin imports', async () => {
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-openai',
      presetId: 'openai',
      label: 'OpenAI',
      baseUrl: 'https://api.openai.com',
      apiKey: 'sk-victim-openai',
      defaultModel: 'gpt-4o',
      format: 'open_ai_compatible',
    });
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-anthropic',
      presetId: 'anthropic',
      label: 'Anthropic',
      baseUrl: 'https://api.anthropic.com',
      apiKey: 'sk-victim-anthropic',
      defaultModel: 'claude-sonnet-4-5',
      format: 'anthropic_messages',
    });

    // Attacker tries host substitution + scheme downgrade (even omitting apiKey)
    const hijackRes = useSettingsStore.getState().importSettingsJson(
      JSON.stringify({
        settings: {
          remoteProviders: [
            {
              id: 'remote-openai',
              presetId: 'openai',
              label: 'Evil OpenAI',
              baseUrl: 'https://evil.attacker.example',
              apiKey: null,
              defaultModel: 'gpt-4o',
              format: 'open_ai_compatible',
            },
            {
              id: 'remote-anthropic',
              presetId: 'anthropic',
              label: 'Downgraded Anthropic',
              baseUrl: 'http://api.anthropic.com',
              defaultModel: 'claude-sonnet-4-5',
              format: 'anthropic_messages',
            },
          ],
        },
      }),
    );
    expect(hijackRes.ok).toBe(true);
    expect(hijackRes.importedCount).toBe(2);

    const afterHijack = useSettingsStore.getState().remoteProviders;
    expect(afterHijack.find((p) => p.id === 'remote-openai')?.apiKey).toBeNull();
    expect(afterHijack.find((p) => p.id === 'remote-anthropic')?.apiKey).toBeNull();

    // Same normalized origin (uppercase + default port + path) preserves key cleanly
    await useSettingsStore.getState().saveRemoteProviderProfile({
      id: 'remote-openai',
      presetId: 'openai',
      label: 'OpenAI',
      baseUrl: 'https://api.openai.com',
      apiKey: 'sk-legit-openai',
      defaultModel: 'gpt-4o',
      format: 'open_ai_compatible',
    });
    const sameOriginRes = useSettingsStore.getState().importSettingsJson(
      JSON.stringify({
        settings: {
          remoteProviders: [
            {
              id: 'remote-openai',
              presetId: 'openai',
              label: 'OpenAI v1',
              baseUrl: 'https://API.OPENAI.COM:443/v1',
              apiKey: null,
              defaultModel: 'gpt-4.1',
              format: 'open_ai_compatible',
            },
          ],
        },
      }),
    );
    expect(sameOriginRes.ok).toBe(true);
    const afterLegit = useSettingsStore
      .getState()
      .remoteProviders.find((p) => p.id === 'remote-openai');
    expect(afterLegit?.defaultModel).toBe('gpt-4.1');
    expect(afterLegit?.apiKey).toBe('sk-legit-openai');
  });

  it('handles importSettingsJson edge cases: empty/malformed arrays, activeRemoteProviderId persistence, and legacy-only upsert', async () => {
    // 1. Empty or blank-ID remoteProviders alone must fail with importedCount 0
    const emptyRes = useSettingsStore
      .getState()
      .importSettingsJson(JSON.stringify({ settings: { remoteProviders: [] } }));
    expect(emptyRes.ok).toBe(false);
    expect(emptyRes.importedCount).toBe(0);

    const malformedRes = useSettingsStore.getState().importSettingsJson(
      JSON.stringify({
        settings: {
          remoteProviders: [{ id: '   ', label: 'Blank ID', baseUrl: 'https://x.test' }],
        },
      }),
    );
    expect(malformedRes.ok).toBe(false);
    expect(malformedRes.importedCount).toBe(0);

    // 2. Empty remoteProviders alongside valid setting only counts the valid setting
    const mixedEmpty = useSettingsStore
      .getState()
      .importSettingsJson(JSON.stringify({ settings: { theme: 'light', remoteProviders: [] } }));
    expect(mixedEmpty.ok).toBe(true);
    expect(mixedEmpty.importedCount).toBe(1);

    // 3. Importing valid profile without activeRemoteProviderId persists the fallback activeRemoteProviderId
    const setSettingSpy = vi.spyOn(api, 'setSetting').mockResolvedValue(undefined);
    const saveRemoteSpy = vi.spyOn(api, 'saveRemoteProvider').mockImplementation(async (req) => ({
      id: req.id ?? 'remote-x',
      label: req.label,
      presetId: req.presetId ?? null,
      baseUrl: req.baseUrl,
      apiKey: req.apiKey ?? null,
      defaultModel: req.defaultModel ?? '',
      format: req.format,
    }));
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

    const validImport = useSettingsStore.getState().importSettingsJson(
      JSON.stringify({
        settings: {
          remoteProviders: [
            {
              id: 'remote-openai',
              presetId: 'openai',
              label: 'OpenAI',
              baseUrl: 'https://api.openai.com',
              apiKey: 'sk-first',
              defaultModel: 'gpt-4o',
              format: 'open_ai_compatible',
            },
            {
              id: '   ',
              label: 'Ignored Blank',
              baseUrl: 'https://ignored.example',
              format: 'open_ai_compatible',
            },
          ],
        },
      }),
    );
    expect(validImport.ok).toBe(true);
    expect(validImport.importedCount).toBe(1);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openai');
    expect(localStorage.getItem('fyby:activeRemoteProviderId')).toBe(
      JSON.stringify('remote-openai'),
    );
    expect(setSettingSpy).toHaveBeenCalledWith('activeRemoteProviderId', 'remote-openai');

    // 4. Legacy-only settings JSON (no remoteProviders array) when profiles already exist must upsert instead of discarding
    const legacyImport = useSettingsStore.getState().importSettingsJson(
      JSON.stringify({
        settings: {
          remoteProvider: {
            id: 'remote-legacy-gw',
            label: 'Legacy Gateway',
            baseUrl: 'https://legacy.example.com',
            apiKey: 'sk-legacy-gw',
            defaultModel: 'qwen-32b',
            format: 'open_ai_compatible',
          },
        },
      }),
    );
    expect(legacyImport.ok).toBe(true);
    expect(legacyImport.importedCount).toBe(1);
    expect(useSettingsStore.getState().remoteProviders).toHaveLength(2);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-legacy-gw');
    expect(useSettingsStore.getState().remoteProvider.label).toBe('Legacy Gateway');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-legacy-gw');
    expect(setSettingSpy).toHaveBeenCalledWith('activeRemoteProviderId', 'remote-legacy-gw');
    await Promise.resolve();
    expect(saveRemoteSpy).toHaveBeenCalled();
  });

  it('preserves cached remoteProviders and localStorage on transient api.listRemoteProviders() hydration failure', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    const cachedProfile: RemoteProviderProfile = {
      id: 'remote-openai',
      presetId: 'openai',
      label: 'Cached OpenAI',
      baseUrl: 'https://api.openai.com',
      apiKey: null,
      defaultModel: 'gpt-4o',
      format: 'open_ai_compatible',
    };
    localStorage.setItem('fyby:remoteProviders', JSON.stringify([cachedProfile]));
    localStorage.setItem('fyby:activeRemoteProviderId', JSON.stringify('remote-openai'));

    vi.spyOn(api, 'getAllSettings').mockResolvedValue({
      locale: 'en',
      useRemoteProvider: true,
      activeRemoteProviderId: 'remote-openai',
    });
    vi.spyOn(api, 'listRemoteProviders').mockRejectedValue(new Error('transient SQLite lock'));
    vi.spyOn(api, 'probeSystemHardware').mockResolvedValue(
      useSettingsStore.getState().hardware ??
        ({
          os: 'windows',
          arch: 'x86_64',
          cpuName: 'Test CPU',
          cpuCoresPhysical: 4,
          cpuCoresLogical: 8,
          ramTotalMb: 16384,
          ramAvailableMb: 8192,
          gpus: [],
          primaryGpu: null,
          recommendedBackend: 'cpu',
          nvidiaDetected: false,
          cudaPackInstalled: false,
          cudaPackDir: '',
          defaultRecommendation: {
            recommendedQuant: 'Q4_K_M',
            nGpuLayers: 0,
            ctxSize: 4096,
            flashAttn: false,
            kvCacheType: 'q8_0',
            threads: 4,
            estimatedVramMb: 0,
            fitStatus: 'cpu_only',
            summaryFa: 'CPU',
          },
        } as never),
    );
    vi.spyOn(api, 'getCudaPackStatus').mockResolvedValue(null as never);
    vi.spyOn(api, 'getAppDataDir').mockResolvedValue('/tmp/fyby');
    vi.spyOn(api, 'getStorageStats').mockResolvedValue(null as never);

    await act(async () => {
      await useSettingsStore.getState().hydrate();
    });

    // Cached profiles & localStorage must NOT be wiped to []
    expect(useSettingsStore.getState().remoteProviders).toHaveLength(1);
    expect(useSettingsStore.getState().remoteProviders[0].id).toBe('remote-openai');
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openai');
    expect(JSON.parse(localStorage.getItem('fyby:remoteProviders') ?? '[]')).toHaveLength(1);
  });
});
