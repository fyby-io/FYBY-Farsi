import { useEffect } from 'react';

import { AppShell } from '@/components/layout/AppShell';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

export function App() {
  useEffect(() => {
    void (async () => {
      const savedSettings = await useSettingsStore.getState().hydrate();
      void useSettingsStore.getState().hydrateDiagnostics();
      await Promise.all([
        useModelStore.getState().hydrate(),
        useTtsStore.getState().hydrate(savedSettings ?? undefined),
        useChatStore.getState().hydrate(),
      ]);
    })();
  }, []);

  return <AppShell />;
}

export default App;
