import { useSettingsStore } from '@/stores/settingsStore';
import photo from '../../assets/carpet/gabbeh-albedo.webp';
import relief from '../../assets/carpet/gabbeh-relief.webp';
import { MaterialCanvas } from './MaterialCanvas';
import wool from './wool.frag?raw';

const textures = [
  { uniform: 'u_photo', url: photo },
  { uniform: 'u_relief', url: relief },
] as const;

const natural = '#define NATURAL_LIGHT\n' + wool;

const undyed = {
  woven: '#define UNDYED_WOOL\n' + natural,
  silk: '#define UNDYED_WOOL\n' + wool,
};

export function CarpetPile({ finish }: { finish: 'woven' | 'silk' }) {
  const light = useSettingsStore((state) => state.theme === 'light');
  const fragment = light ? undyed[finish] : finish === 'woven' ? natural : wool;
  return (
    <MaterialCanvas className="carpet-background__pile" fragment={fragment} textures={textures} />
  );
}
