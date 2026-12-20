import type { ImgHTMLAttributes } from 'react';
import {
  type ArtworkIconName,
  getArtworkUrl,
  getBrandOptics,
  getUiIconUrl,
  type IconPackId,
  type UiIconName,
} from '@/lib/iconPacks';
import { useSettingsStore } from '@/stores/settingsStore';
import velvetKey from '../../../design/icon-packs/08-plush-kashan/send-key-rtl.webp';
import { PlainGlyph } from './PlainGlyph';

export type { ArtworkIconName, IconPackId, UiIconName };

function symbolSources(name: UiIconName, packId: IconPackId, size: number, fluid = false) {
  if (name !== 'app-mark') return undefined;
  const images = getBrandOptics(packId);
  const full = getArtworkUrl(packId, 'app-mark');
  const width = Math.ceil(size * 1.2432);
  const compact = !fluid && width <= 56;
  const set = compact ? images : [...images, { width: 640, url: full }];
  // A large cached illustration must not override the optically sized mark on a compact control.
  const sources =
    compact &&
    images.map((image, index) => (
      <source
        key={image.width}
        srcSet={image.url}
        media={
          index < images.length - 1 ? `(max-resolution: ${image.width / width}dppx)` : undefined
        }
      />
    ));
  return {
    compact,
    sources,
    image: {
      srcSet: set.map((image) => `${image.url} ${image.width}w`).join(', '),
      sizes: fluid ? '(max-width: 640px) 21vw, (max-width: 767px) 16vw, 105px' : `${width}px`,
    },
  };
}

export interface PackIconProps
  extends Omit<ImgHTMLAttributes<HTMLImageElement>, 'src' | 'width' | 'height'> {
  size?: number;
  packId?: IconPackId;
}

const ROUNDED_CLASSES = {
  none: 'rounded-none',
  md: 'rounded-md',
  lg: 'rounded-lg',
  xl: 'rounded-xl',
  '2xl': 'rounded-2xl',
  full: 'rounded-full',
} as const;

export type PackArtworkRounded = keyof typeof ROUNDED_CLASSES;

export interface PackArtworkProps
  extends Omit<ImgHTMLAttributes<HTMLImageElement>, 'src' | 'width' | 'height'> {
  name: ArtworkIconName;
  size?: number;
  packId?: IconPackId;
  /** Marks artwork that occupies a dedicated icon mount. */
  framed?: boolean;
  /** Semantic alias for `framed` (soft backlit aura/mount behind the cutout). */
  aura?: boolean;
  /** Border radius token (default 'xl'). */
  rounded?: PackArtworkRounded;
}

/**
 * Renders a pack's transparent control artwork. Each image owns its SVG definitions
 * or bitmap, including when the chooser displays several packs at once.
 */
export function PackUiIcon({
  name,
  size = 20,
  packId,
  className = '',
  style,
  alt = '',
  'aria-hidden': ariaHidden,
  ...props
}: PackIconProps & { name: UiIconName }) {
  const activePack = useSettingsStore((s) => s.iconPack);
  const plain = useSettingsStore((s) => s.theme === 'plain');
  if (plain && !packId) {
    return (
      <PlainGlyph
        name={name}
        size={size}
        className={className}
        style={style}
        label={alt || props['aria-label']}
        hidden={ariaHidden}
      />
    );
  }
  const resolvedPack = packId ?? activePack;
  const src = getUiIconUrl(resolvedPack, name);
  const isDecorative = ariaHidden ?? (!alt && !props['aria-label'] ? true : undefined);
  const symbol = symbolSources(name, resolvedPack, size, style?.width === '100%');

  const image = (
    <img
      src={src}
      {...symbol?.image}
      data-glyph={name}
      data-brand-role={name === 'app-mark' ? 'symbol' : undefined}
      width={size}
      height={size}
      alt={alt}
      aria-hidden={isDecorative}
      draggable={false}
      decoding="async"
      style={{ width: size, height: size, ...style }}
      className={`pack-glyph inline-block shrink-0 select-none object-contain ${className}`.trim()}
      {...props}
    />
  );
  return symbol?.compact ? (
    <picture className="contents">
      {symbol.sources}
      {image}
    </picture>
  ) : (
    image
  );
}

/**
 * Renders an illustrated artwork tile for the active icon pack
 * (or an explicit `packId` override). Intended for roomy hero, header, badge, and card slots
 * where the woven pile, khatam marquetry, woodcut hatching, or brocade stitches can shine.
 */
export function PackArtwork({
  name,
  size = 40,
  packId,
  framed = false,
  aura = false,
  rounded = 'xl',
  className = '',
  style,
  alt = '',
  'aria-hidden': ariaHidden,
  ...props
}: PackArtworkProps) {
  const activePack = useSettingsStore((s) => s.iconPack);
  const plain = useSettingsStore((s) => s.theme === 'plain');
  if (plain && !packId) {
    return (
      <PlainGlyph
        name={name}
        size={size}
        className={className}
        style={style}
        label={alt || props['aria-label']}
        hidden={ariaHidden}
      />
    );
  }
  const resolvedPack = packId ?? activePack;
  const src = getArtworkUrl(resolvedPack, name);
  const symbol = symbolSources(name, resolvedPack, size, style?.width === '100%');
  const Mount = symbol?.compact ? 'picture' : 'span';
  return (
    <Mount
      className={`art-mount ${ROUNDED_CLASSES[rounded]} ${className}`.trim()}
      data-framed={framed || aura || undefined}
      data-aura={aura || undefined}
      style={{ width: size, height: size, ...style }}
    >
      {symbol?.sources}
      <img
        src={src}
        {...symbol?.image}
        data-brand-role={name === 'app-mark' ? 'symbol' : undefined}
        width={size}
        height={size}
        alt={alt}
        aria-hidden={ariaHidden ?? (!alt && !props['aria-label'] ? true : undefined)}
        draggable={false}
        decoding="async"
        {...props}
      />
    </Mount>
  );
}

/**
 * Qalam / calligraphy reed pen — New Chat action.
 */
export function QalamIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="new-chat" size={size} {...props} />;
}

/**
 * Illuminated Ketab / open book — Conversations & History Library.
 */
export function KetabIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="conversations" size={size} {...props} />;
}

/**
 * Persian Astrolabe / Shamseh (شمسه) — Local Models & Hardware.
 */
export function ShamsehIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="models" size={size} {...props} />;
}

/**
 * Persian acoustic wave / voice — Local Farsi TTS & Voice.
 */
export function NeyWaveIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="voice" size={size} {...props} />;
}

/**
 * Girih / mechanical gear — Settings.
 */
export function GirihIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="settings" size={size} {...props} />;
}

/**
 * Alias for `GirihIcon` matching the `settings.svg` control name.
 */
export function SettingsIcon({ size = 20, ...props }: PackIconProps) {
  return <PackUiIcon name="settings" size={size} {...props} />;
}

interface StudioIconProps {
  size?: number;
  className?: string;
  framed?: boolean;
}

function StudioIcon({
  name,
  size = 20,
  className = '',
  framed,
}: StudioIconProps & {
  name: 'image-studio' | 'knowledge';
}) {
  return framed ? (
    <PackArtwork name={name} size={size} className={className} framed rounded="2xl" />
  ) : (
    <PackUiIcon name={name} size={size} className={className} />
  );
}

export function ImageStudioIcon(props: StudioIconProps) {
  return <StudioIcon name="image-studio" {...props} />;
}

export function KnowledgeBookIcon(props: StudioIconProps) {
  return <StudioIcon name="knowledge" {...props} />;
}

/**
 * Subtle Lachak (لچک) Persian corner hairline filigree — used sparingly on
 * welcome screen, modal headers, and brand card corners only.
 */
export function LachakCorner({ className, size = 44 }: { className?: string; size?: number }) {
  const plain = useSettingsStore((s) => s.theme === 'plain');
  if (plain) return null;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 48 48"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.1"
      className={className}
      aria-hidden="true"
    >
      <path d="M2 46V12C2 6.5 6.5 2 12 2H46" opacity="0.55" />
      <path d="M7 38V14C7 10.1 10.1 7 14 7H38" opacity="0.32" />
      <path d="M12 12L17 14.5L14.5 17L12 12Z" fill="currentColor" stroke="none" opacity="0.5" />
      <circle cx="12" cy="12" r="1.3" fill="currentColor" stroke="none" opacity="0.7" />
    </svg>
  );
}

/* Pack-driven UI controls */

export function SearchIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="search" size={size} {...props} />;
}

export function SendIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="send" size={size} {...props} />;
}

/** Both the composer and its Material Studio preview show the same send key. */
export function ComposerSendIcon({ size = 34 }: { size?: number }) {
  const velvet = useSettingsStore((s) => s.theme !== 'plain' && s.iconPack === '08-plush-kashan');
  if (velvet) return <img className="composer-send-key" src={velvetKey} alt="" draggable={false} />;
  return <SendIcon size={size} className="send-glyph" />;
}

export function StopIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="stop" size={size} {...props} />;
}

export function StarIcon({
  size = 16,
  filled = false,
  ...props
}: PackIconProps & { filled?: boolean }) {
  return <PackUiIcon name={filled ? 'favorite' : 'favorite-outline'} size={size} {...props} />;
}

export function CopyIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="copy" size={size} {...props} />;
}

export function CheckIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="check" size={size} {...props} />;
}

export function EditIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="edit" size={size} {...props} />;
}

export function RefreshIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="regenerate" size={size} {...props} />;
}

export function TrashIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="trash" size={size} {...props} />;
}

export function DownloadIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="download" size={size} {...props} />;
}

export function DatasetExportIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="export" size={size} {...props} />;
}

export function PlayIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="play" size={size} {...props} />;
}

export function PauseIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="pause" size={size} {...props} />;
}

export function CloseIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="close" size={size} {...props} />;
}

export function SidebarToggleIcon({ size = 18, ...props }: PackIconProps) {
  return <PackUiIcon name="sidebar-toggle" size={size} {...props} />;
}

export function SunIcon({ size = 17, ...props }: PackIconProps) {
  return <PackUiIcon name="sun" size={size} {...props} />;
}

export function MoonIcon({ size = 17, ...props }: PackIconProps) {
  return <PackUiIcon name="moon" size={size} {...props} />;
}

export function ChevronLeftIcon({ size = 15, ...props }: PackIconProps) {
  return <PackUiIcon name="chevron-left" size={size} {...props} />;
}

export function ChevronRightIcon({ size = 15, ...props }: PackIconProps) {
  return <PackUiIcon name="chevron-right" size={size} {...props} />;
}

export function ChevronIcon({
  size = 15,
  direction = 'next',
  ...props
}: PackIconProps & { direction?: 'prev' | 'next' }) {
  return (
    <PackUiIcon
      name={direction === 'next' ? 'chevron-right' : 'chevron-left'}
      size={size}
      {...props}
    />
  );
}

export function FolderIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="folder" size={size} {...props} />;
}

export function MicIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="microphone" size={size} {...props} />;
}

export function PlusIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="plus" size={size} {...props} />;
}

export function McpPlugIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="mcp-plug" size={size} {...props} />;
}

export function SparkPersonaIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="assistant" size={size} {...props} />;
}

export function GlobeIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="globe" size={size} {...props} />;
}

export function PlayPreviewIcon({ size = 14, ...props }: PackIconProps) {
  return <PackUiIcon name="preview" size={size} {...props} />;
}

export function ServerApiIcon({ size = 16, ...props }: PackIconProps) {
  return <PackUiIcon name="server" size={size} {...props} />;
}
