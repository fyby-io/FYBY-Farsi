import { useSettingsStore } from '@/stores/settingsStore';

const persian = (fa: string, _en: string) => fa;
const english = (_fa: string, en: string) => en;

export function useDialogCopy() {
  return useSettingsStore((s) => (s.locale === 'fa' ? persian : english));
}
