import type { StudioMaterials } from '@/lib/materials';
import './materials.css';

interface TraySurfaceProps {
  finish: StudioMaterials['tray'];
  /** Retained for caller compatibility; metal finishes render as static zero-shimmer surfaces. */
  live?: boolean;
}

export function TraySurface({ finish }: TraySurfaceProps) {
  if (finish === 'carpet') return null;
  return <div className="tray-surface" data-finish={finish} aria-hidden="true" />;
}

export function TrayInlay({ finish }: { finish: StudioMaterials['tray'] }) {
  if (finish === 'carpet') return null;
  return <div className="tray-inlay" data-finish={finish} aria-hidden="true" />;
}
