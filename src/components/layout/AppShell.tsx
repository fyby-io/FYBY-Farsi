import { useEffect, useRef } from 'react';

import { ArtifactCanvas } from '@/components/artifacts/ArtifactCanvas';
import { AssistantsModal } from '@/components/assistants/AssistantsModal';
import { CarpetBackground } from '@/components/brand/CarpetBackground';
import { Composer } from '@/components/chat/Composer';
import { MessageTimeline } from '@/components/chat/MessageTimeline';
import { OomRecoveryBanner } from '@/components/chat/OomRecoveryBanner';
import { WelcomeScreen } from '@/components/chat/WelcomeScreen';
import { CommandPalette } from '@/components/common/CommandPalette';
import { ConfirmDialog } from '@/components/common/ConfirmDialog';
import { ImageStudioModal } from '@/components/imagegen/ImageStudioModal';
import { KnowledgeModal } from '@/components/knowledge/KnowledgeModal';
import { McpToolsModal } from '@/components/mcp/McpToolsModal';
import { DatasetExportModal } from '@/components/models/DatasetExportModal';
import { ModelManagerModal } from '@/components/models/ModelManagerModal';
import { ToastViewport } from '@/components/notifications/ToastViewport';
import { SettingsModal } from '@/components/settings/SettingsModal';
import { TtsControlBar } from '@/components/tts/TtsControlBar';
import { VoiceManagerModal } from '@/components/tts/VoiceManagerModal';
import { useGlobalShortcuts } from '@/lib/shortcuts';
import { api, isTauriRuntime } from '@/lib/tauri';
import type { Message } from '@/lib/types';
import { useArtifactStore } from '@/stores/artifactStore';
import { useAssistantStore } from '@/stores/assistantStore';
import { useChatStore } from '@/stores/chatStore';
import { useImageGenStore } from '@/stores/imageGenStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useMcpStore } from '@/stores/mcpStore';
import { useModelStore } from '@/stores/modelStore';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';
import { useSttStore } from '@/stores/sttStore';
import { useTtsStore } from '@/stores/ttsStore';

import { Sidebar } from './Sidebar';
import { TopBar } from './TopBar';
import './AppShell.css';
import '@/components/materials/textile-surfaces.css';
import '@/components/materials/on-cloth.css';
import '@/components/materials/stitches.css';
import '@/components/materials/stitched-controls.css';
import '@/components/materials/plush-optics.css';
import '@/components/brand/headings.css';
import '@/components/brand/cream-system.css';
import '@/components/brand/plain-system.css';
import '@/components/brand/control-geometry.css';
import '@/components/brand/interface-motion.css';
import '@/components/brand/plain-welcome.css';
import '@/components/brand/plain-dialogs.css';

const EMPTY_MESSAGES: Message[] = [];

function focusElementById(id: string, selectAll = false): void {
  if (typeof document === 'undefined') return;
  const focusNow = (): boolean => {
    const el = document.getElementById(id) as HTMLInputElement | HTMLTextAreaElement | null;
    if (!el) return false;
    el.focus();
    if (selectAll && typeof el.select === 'function') {
      el.select();
    }
    return true;
  };
  if (!focusNow()) {
    window.setTimeout(() => {
      focusNow();
    }, 0);
  }
}

function getFrontendActiveWorkCounts(): { streams: number; downloads: number } {
  const streams = Object.keys(useStreamStore.getState().streams).length;
  const imgState = useImageGenStore.getState();
  const sttState = useSttStore.getState();
  const imageRuns = imgState.isGenerating ? 1 : 0;
  const modelDownloads = Object.keys(useModelStore.getState().downloads).length;
  const voiceDownloads = Object.keys(useTtsStore.getState().voiceDownloads).length;
  const sttDownloads =
    Object.keys(sttState.modelDownloads).length + (sttState.engineDownload !== null ? 1 : 0);
  const imageDownloads =
    Object.keys(imgState.modelDownloads).length + (imgState.engineDownload !== null ? 1 : 0);
  const cudaDownloading = useSettingsStore.getState().cudaDownloadProgress !== null ? 1 : 0;
  return {
    streams: streams + imageRuns,
    downloads: modelDownloads + voiceDownloads + sttDownloads + imageDownloads + cudaDownloading,
  };
}

export function AppShell() {
  const activeConversationId = useChatStore((s) => s.activeConversationId);
  // Narrow selector: only re-renders AppShell when the active conversation's message list changes
  const activeMessages = useChatStore((s) =>
    s.activeConversationId
      ? (s.messagesByConv[s.activeConversationId] ?? EMPTY_MESSAGES)
      : EMPTY_MESSAGES,
  );

  const activeModal = useSettingsStore((s) => s.activeModal);
  const artifactOpen = useArtifactStore((s) => s.open);
  const plain = useSettingsStore((s) => s.theme === 'plain');
  const pile = useSettingsStore((s) => s.materials.pile);
  const settingsHydrated = useSettingsStore((s) => s.settingsHydrated);
  const autoLoadLastModel = useSettingsStore((s) => s.autoLoadLastModel);
  const lastLoadedModelProfileId = useSettingsStore((s) => s.lastLoadedModelProfileId);
  const modelStoreHydrated = useModelStore((s) => s.hydrated);

  const hasMessages = activeMessages.length > 0;
  const autoLoadAttemptedRef = useRef(false);
  const allowWindowCloseRef = useRef(false);

  // Hydrate Knowledge collections, MCP servers & Custom Assistants on mount
  useEffect(() => {
    void useKnowledgeStore.getState().hydrate();
    void useMcpStore.getState().hydrate();
    void useAssistantStore.getState().hydrate();
  }, []);

  // Trigger saved model auto-load once after both settings and model store hydration complete
  useEffect(() => {
    if (autoLoadAttemptedRef.current) return;
    if (
      !settingsHydrated ||
      !modelStoreHydrated ||
      !autoLoadLastModel ||
      !lastLoadedModelProfileId
    ) {
      return;
    }
    autoLoadAttemptedRef.current = true;
    void useModelStore.getState().autoLoadSavedModel();
  }, [settingsHydrated, modelStoreHydrated, autoLoadLastModel, lastLoadedModelProfileId]);

  // Guard against accidentally closing window while streams or multi-GB downloads are active
  useEffect(() => {
    if (typeof window === 'undefined') return;

    const desktop = isTauriRuntime();
    const handleBeforeUnload = (event: BeforeUnloadEvent) => {
      if (allowWindowCloseRef.current) return;
      const { streams, downloads } = getFrontendActiveWorkCounts();
      if (streams > 0 || downloads > 0) {
        event.preventDefault();
        event.returnValue = '';
      }
    };

    // In Tauri desktop, onCloseRequested owns the close guard so WebView2 never
    // stacks a secondary native beforeunload prompt or blocks window.destroy().
    if (!desktop) {
      window.addEventListener('beforeunload', handleBeforeUnload);
    }

    let unlistenClose: (() => void) | null = null;
    let disposed = false;

    if (desktop) {
      void import('@tauri-apps/api/window')
        .then(async ({ getCurrentWindow }) => {
          if (disposed) return;
          const appWindow = getCurrentWindow();
          const unlisten = await appWindow.onCloseRequested(async (event) => {
            if (allowWindowCloseRef.current) return;

            const flushPendingSettingsBeforeClose = async () => {
              await Promise.race([
                useSettingsStore
                  .getState()
                  .flushRemoteProviderSave()
                  .catch(() => {}),
                new Promise<void>((resolve) => window.setTimeout(resolve, 1500)),
              ]);
            };

            const fe = getFrontendActiveWorkCounts();
            const be = await Promise.race([
              api.getActiveBackgroundWork().catch(() => null),
              new Promise<null>((resolve) => window.setTimeout(() => resolve(null), 600)),
            ]);
            const totalStreams = Math.max(
              fe.streams,
              (be?.activeGenerations ?? 0) + (be?.activeImageGenerations ?? 0),
            );
            const totalDownloads = Math.max(fe.downloads, be?.activeDownloads ?? 0);

            if (totalStreams === 0 && totalDownloads === 0) {
              await flushPendingSettingsBeforeClose();
              allowWindowCloseRef.current = true;
              return;
            }

            event.preventDefault();
            const settings = useSettingsStore.getState();
            const isEn = settings.locale === 'en';
            const parts: string[] = [];
            if (totalDownloads > 0) {
              parts.push(
                isEn ? `${totalDownloads} active download(s)` : `${totalDownloads} دانلود فعال`,
              );
            }
            if (totalStreams > 0) {
              parts.push(
                isEn ? `${totalStreams} running response(s)` : `${totalStreams} پاسخ در حال نگارش`,
              );
            }

            settings.requestConfirm({
              title: isEn
                ? 'Active background tasks running'
                : 'عملیات فعال در پس‌زمینه در حال اجراست',
              description: isEn
                ? `Closing FYBY now will interrupt ${parts.join(' and ')}. Are you sure you want to exit?`
                : `بستن برنامه اکنون باعث توقف ${parts.join(' و ')} می‌شود. آیا مطمئن هستید که می‌خواهید خارج شوید؟`,
              confirmLabel: isEn ? 'Exit anyway' : 'خروج از برنامه',
              cancelLabel: isEn ? 'Keep running' : 'ادامه کار',
              tone: 'danger',
              onConfirm: async () => {
                await flushPendingSettingsBeforeClose();
                allowWindowCloseRef.current = true;
                try {
                  await appWindow.destroy();
                } catch {
                  await appWindow.close();
                }
              },
            });
          });
          if (disposed) {
            unlisten();
            return;
          }
          unlistenClose = unlisten;
        })
        .catch(() => {
          // Ignore window event hook errors in non-desktop environments
        });
    }

    return () => {
      disposed = true;
      if (!desktop) {
        window.removeEventListener('beforeunload', handleBeforeUnload);
      }
      if (unlistenClose) unlistenClose();
    };
  }, []);

  useGlobalShortcuts({
    commandPalette: () => {
      const settings = useSettingsStore.getState();
      useNotificationStore.getState().setHistoryOpen(false);
      if (!settings.commandPaletteOpen && settings.activeModal !== null) {
        settings.setActiveModal(null);
      }
      settings.toggleCommandPalette();
    },
    newChat: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      settings.setActiveModal(null);
      useNotificationStore.getState().setHistoryOpen(false);
      void useChatStore.getState().createNewChat();
      focusElementById('fyby-composer-input');
    },
    toggleSidebar: () => {
      useSettingsStore.getState().toggleSidebar();
    },
    openSettings: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.openSettingsTab('appearance');
    },
    openModels: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('models');
    },
    openVoices: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('voices');
    },
    openImageStudio: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('imagegen');
    },
    openKnowledge: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('knowledge');
    },
    openMcpTools: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('mcp');
    },
    openAssistants: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.setActiveModal('assistants');
    },
    focusSearch: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      settings.setActiveModal(null);
      useNotificationStore.getState().setHistoryOpen(false);
      if (!settings.sidebarOpen) {
        settings.setSidebarOpen(true);
      }
      focusElementById('fyby-sidebar-search', true);
    },
    openShortcuts: () => {
      const settings = useSettingsStore.getState();
      settings.setCommandPaletteOpen(false);
      useNotificationStore.getState().setHistoryOpen(false);
      settings.openSettingsTab('data');
    },
    // Centralized layered Escape priority: ConfirmDialog > CommandPalette > NotificationCenter > Active Modal > Artifact Canvas > Stop Stream
    escape: () => {
      const settings = useSettingsStore.getState();
      if (settings.confirmDialog) {
        settings.closeConfirm();
        return;
      }
      if (settings.commandPaletteOpen) {
        settings.setCommandPaletteOpen(false);
        return;
      }
      const notif = useNotificationStore.getState();
      if (notif.historyOpen) {
        notif.setHistoryOpen(false);
        return;
      }
      if (settings.activeModal !== null) {
        settings.setActiveModal(null);
        return;
      }
      const artifact = useArtifactStore.getState();
      if (artifact.open) {
        artifact.closeArtifact();
        return;
      }
      const activeConvId = useChatStore.getState().activeConversationId;
      if (activeConvId && useStreamStore.getState().isStreaming(activeConvId)) {
        void useChatStore.getState().cancelGeneration(activeConvId);
      }
    },
  });

  return (
    <div
      className="fyby-app-shell"
      data-scene={hasMessages ? 'conversation' : 'welcome'}
      data-artifact-open={artifactOpen ? 'true' : undefined}
    >
      {!plain && (
        <CarpetBackground
          scene={hasMessages ? 'conversation' : 'welcome'}
          pile={pile}
          showMedallion={false}
        />
      )}
      <Sidebar />

      <main className="relative z-0 flex min-h-0 min-w-0 flex-1 flex-col">
        <TopBar />
        <OomRecoveryBanner />
        {activeConversationId && hasMessages ? (
          <MessageTimeline
            key={activeConversationId}
            conversationId={activeConversationId}
            messages={activeMessages}
          />
        ) : (
          <WelcomeScreen />
        )}
        <TtsControlBar />
        <Composer />
      </main>

      {/* Live Sandboxed Interactive Artifacts Split Canvas */}
      <ArtifactCanvas />

      {/* Modals & Power-User Overlays */}
      <ModelManagerModal />
      <VoiceManagerModal />
      <ImageStudioModal />
      <KnowledgeModal />
      <McpToolsModal />
      <AssistantsModal />
      <DatasetExportModal />
      <SettingsModal />
      <CommandPalette />
      <ConfirmDialog />

      {/* Accessible Actionable Toast Viewport (handed off to StudioDialog top layer when a modal is open) */}
      {activeModal === null && <ToastViewport />}
    </div>
  );
}
