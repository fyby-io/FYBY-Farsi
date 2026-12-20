import { useId, useRef } from 'react';
import { NeyWaveIcon, PackUiIcon, ShamsehIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

export function ComposerTools() {
  const id = useId();
  const popup = useRef<HTMLDivElement>(null);
  const locale = useSettingsStore((s) => s.locale);
  const remote = useSettingsStore((s) => s.useRemoteProvider);
  const provider = useSettingsStore((s) => s.remoteProvider);
  const open = useSettingsStore((s) => s.setActiveModal);
  const sidecar = useModelStore((s) => s.sidecar);
  const autoSpeak = useTtsStore((s) => s.autoSpeak);
  const setAutoSpeak = useTtsStore((s) => s.setAutoSpeak);
  const dict = getDict(locale);
  const title = locale === 'fa' ? 'ابزارهای نوشتن و خواندن' : 'Writing and voice tools';
  const model = remote
    ? [provider.label, provider.defaultModel].filter(Boolean).join(' · ')
    : sidecar?.running
      ? sidecar.modelName || dict.readyLocal
      : dict.noModelLoaded;
  return (
    <>
      <button
        type="button"
        className="topbar-tool composer-tools-trigger"
        popoverTarget={id}
        aria-label={title}
        title={title}
      >
        <PackUiIcon name="edit" size={21} />
      </button>
      <div
        ref={popup}
        id={id}
        popover="auto"
        className="writing-tools surface-instrument wool-host"
      >
        <WoolSurface />
        <button
          type="button"
          className="composer-model"
          onClick={() => {
            popup.current?.hidePopover();
            open('models');
          }}
        >
          <ShamsehIcon size={21} />
          <span>{model}</span>
          {!remote && sidecar?.loraActive && <small>LoRA</small>}
          {!remote && sidecar?.mmprojActive && <small>{dict.visionActiveBadge}</small>}
        </button>
        <button
          className="composer-voice"
          type="button"
          aria-pressed={autoSpeak}
          onClick={() => setAutoSpeak(!autoSpeak)}
        >
          <NeyWaveIcon size={21} />
          <span>{dict.autoSpeak}</span>
        </button>
      </div>
    </>
  );
}
