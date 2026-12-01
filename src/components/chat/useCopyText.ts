import { useEffect, useRef, useState } from 'react';

import { useSettingsStore } from '@/stores/settingsStore';

export function useCopyText() {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      window.clearTimeout(timer.current);
      setCopied(true);
      timer.current = window.setTimeout(() => setCopied(false), 1600);
    } catch {
      const { locale, pushToast } = useSettingsStore.getState();
      pushToast(locale === 'fa' ? 'کپی انجام نشد. متن را انتخاب و کپی کنید.'
        : 'Clipboard unavailable. Select the text and copy it.', 'error');
    }
  };
  return { copy, copied };
}
