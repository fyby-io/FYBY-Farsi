import type { AriaAttributes, CSSProperties } from 'react';
import plainLogo from '@/assets/brand/fyby-plain-logo.png';
import { type ControlGlyph, plainGlyphs } from '@/lib/controlGlyphs';
import { getBrandOptics, type UiIconName } from '@/lib/iconPacks';

interface PlainGlyphProps {
  name: UiIconName;
  size: number;
  className?: string;
  style?: CSSProperties;
  label?: string;
  hidden?: AriaAttributes['aria-hidden'];
}

export function PlainGlyph({ name, size, className = '', style, label, hidden }: PlainGlyphProps) {
  const classes = `plain-glyph ${className}`.trim();
  const decorative = hidden ?? !label;
  if (name === 'app-mark') {
    const images = getBrandOptics('plain');
    const compact = size <= 56;
    const set = compact ? images : [...images, { url: plainLogo, width: 640 }];
    return (
      <img
        src={compact ? images[images.length - 1].url : plainLogo}
        srcSet={set.map(({ url, width }) => `${url} ${width}w`).join(', ')}
        sizes={`${size}px`}
        width={size}
        height={size}
        alt={label || ''}
        aria-hidden={decorative}
        draggable={false}
        decoding="async"
        data-brand-role="symbol"
        className={`${classes} plain-symbol-img select-none object-contain`.trim()}
        style={{
          position: 'static',
          inset: 'auto',
          marginInline: 0,
          width: size,
          height: size,
          ...style,
        }}
      />
    );
  }
  const { outline, detail, solid }: ControlGlyph = plainGlyphs[name];
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      className={classes}
      style={style}
      data-glyph={name}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      focusable="false"
      role={label ? 'img' : undefined}
      aria-hidden={decorative}
      aria-label={label || undefined}
    >
      {solid && <path d={solid} fill="currentColor" stroke="none" />}
      {outline && <path d={outline} />}
      {detail && <path d={detail} />}
    </svg>
  );
}
