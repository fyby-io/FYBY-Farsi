import { CarpetBackground } from '@/components/brand/CarpetBackground';
import { ComposerSendIcon, PackArtwork, PackUiIcon } from '@/components/icons/PersianIcons';
import type { StudioMaterials } from '@/lib/materials';
import { useSettingsStore } from '@/stores/settingsStore';
import { MetalRule } from './MetalRule';
import { TrayInlay, TraySurface } from './TraySurface';

export function MaterialPreview({ materials }: { materials: StudioMaterials }) {
  const packId = useSettingsStore((s) => s.iconPack);
  const fa = useSettingsStore((s) => s.locale === 'fa');
  return (
    <div
      className="material-preview"
      data-detail-finish={materials.detail}
      data-trim-finish={materials.trim}
      data-control-finish={materials.control}
      aria-hidden="true"
    >
      <CarpetBackground scene="conversation" pile={materials.pile} showMedallion={false} />
      <div className="preview-tray" data-tray-finish={materials.tray}>
        <TraySurface finish={materials.tray} />
        <PackArtwork name="app-mark" packId={packId} size={48} framed />
        <span lang="fa">فای بای</span>
        <PackUiIcon name="new-chat" packId={packId} size={30} />
        <TrayInlay finish={materials.tray} />
      </div>
      <div className="preview-transcript">
        <div className="preview-byline">
          <PackArtwork name="app-mark" packId={packId} size={20} rounded="none" />
          <b>FYBY</b>
        </div>
        <p>{fa ? 'از کجا شروع کنیم؟' : 'Where shall we begin?'}</p>
        <div className="preview-actions">
          <span className="material-control preview-control">
            <PackUiIcon name="voice" packId={packId} size={27} />
          </span>
          <span className="material-control preview-control">
            <PackUiIcon name="favorite-outline" packId={packId} size={25} />
          </span>
        </div>
        <MetalRule />
        <div className="preview-compose">
          <span>{fa ? 'پیامی بنویسید…' : 'Write a message…'}</span>
          <ComposerSendIcon size={26} />
        </div>
      </div>
    </div>
  );
}
