import { useEffect } from 'react';

import { AppShell } from '@/components/layout/AppShell';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

export function App() {
  useEffect(() => {
    void (async () => {
      await useSettingsStore.getState().hydrate();
      await Promise.all([
        useModelStore.getState().hydrate(),
        useTtsStore.getState().hydrate(),
        useChatStore.getState().hydrate(),
      ]);
    })();
  }, []);

  return <AppShell />;
}

export default App;
