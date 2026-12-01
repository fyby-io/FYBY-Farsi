import './CarpetBackground.css';
import { CarpetPile } from '../materials/CarpetPile';

export type CarpetBackgroundVariant = 'stage' | 'hero' | 'framed' | 'ambient';

export interface CarpetBackgroundProps {
  scene?: 'welcome' | 'conversation';
  pile?: 'woven' | 'silk';
  /** Render the central calligraphic فای بای toranj on the welcome scene. */
  showMedallion?: boolean;
  /**
   * Visual presentation tier:
   * - `stage` (default): full-window responsive Persian carpet background with unobstructed selvedge rails
   * - `hero`: standalone outlined presentation
   * - `framed`: compact framed card carpet
   * - `ambient`: softened atmospheric backdrop
   */
  variant?: CarpetBackgroundVariant;
  /** Optional class names merged onto the root layer. */
  className?: string;
}

/**
 * The original textile field, responsive floral border, and Persian wordmark
 * are independent layers.
 * Fills the nearest positioned container. Set its size on that container.
 */
export function CarpetBackground({
  showMedallion = true,
  variant = 'stage',
  className = '',
  scene = 'welcome',
  pile = 'woven',
}: CarpetBackgroundProps) {
  return (
    <div
      className={`carpet-background carpet-background--${variant}${className ? ` ${className}` : ''}`}
      data-scene={scene}
      data-pile={pile}
      aria-hidden="true"
    >
      <CarpetPile finish={pile} />
      <span className="carpet-background__hem" />
      {scene === 'welcome' && showMedallion && <span className="carpet-background__medallion" />}
    </div>
  );
}
