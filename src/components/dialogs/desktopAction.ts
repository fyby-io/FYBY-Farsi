import { isTauriRuntime } from '@/lib/tauri';
import { useSettingsStore } from '@/stores/settingsStore';

// The web preview exposes the same controls; file and runtime operations belong to Tauri.
export function desktopActionAvailable() {
  if (isTauriRuntime()) return true;
  const { locale, pushToast } = useSettingsStore.getState();
  pushToast(locale === 'en'
    ? 'Open the desktop app to use this action.'
    : 'برای انجام این کار، برنامهٔ دسکتاپ را باز کنید.', 'info');
  return false;
}
