import { CheckIcon, CloseIcon, ToranjIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { useSettingsStore } from '@/stores/settingsStore';

export function ToastStack() {
  const toasts = useSettingsStore((s) => s.toasts);
  const dismiss = useSettingsStore((s) => s.dismissToast);
  const locale = useSettingsStore((s) => s.locale);
  return (
    <div className="studio-toasts">
      {toasts.map((toast) => (
        <div key={toast.id} role={toast.tone === 'error' ? 'alert' : 'status'}
          data-tone={toast.tone} className="fyby-toast-card studio-toast wool-host">
          <WoolSurface />
          {toast.tone === 'success' ? <CheckIcon size={20} /> : <ToranjIcon size={20} />}
          <span>{toast.text}</span>
          <button type="button" onClick={() => dismiss(toast.id)}
            aria-label={locale === 'fa' ? 'بستن اعلان' : 'Dismiss notification'}>
            <CloseIcon size={16} />
          </button>
        </div>
      ))}
    </div>
  );
}
