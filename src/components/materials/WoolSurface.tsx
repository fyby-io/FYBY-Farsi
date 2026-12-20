import type { StudioMaterials } from '@/lib/materials';
import { useSettingsStore } from '@/stores/settingsStore';
import { CarpetPile } from './CarpetPile';
import '../brand/CarpetBackground.css';

/** An opaque piece of the same cloth as the writing field, without its floral frame.
 * Small overlays use the neutral-light bake and allocate no additional GPU context. */
export function WoolSurface({
  pile,
  live = false,
}: {
  pile?: StudioMaterials['pile'];
  live?: boolean;
}) {
  const activePile = useSettingsStore((s) => s.materials.pile);
  const plain = useSettingsStore((s) => s.theme === 'plain');
  if (plain) return null;
  const finish = pile ?? activePile;
  return (
    <div aria-hidden="true" className="wool-surface" data-pile={finish}>
      {live && <CarpetPile finish={finish} />}
    </div>
  );
}
