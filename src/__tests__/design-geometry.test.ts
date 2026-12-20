import { expect, it } from 'vitest';

import geometry from '@/styles/geometry.css?raw';

it('uses shared radius, type and color tokens in app components', () => {
  const styles = import.meta.glob<string>(['../components/**/*.css', '../styles/theme.css'], {
    eager: true,
    query: '?raw',
    import: 'default',
  });
  const components = import.meta.glob<string>('../components/**/*.tsx', {
    eager: true,
    query: '?raw',
    import: 'default',
  });
  for (const [file, css] of Object.entries(styles)) {
    for (const [, value] of css.matchAll(/\bborder(?:-[\w-]+)?-radius:\s*([^;}]+)/g)) {
      expect(value.trim(), file).toMatch(/^(?:0|inherit)$|var\(--/);
    }
    for (const [, token] of css.matchAll(/var\((--fb-radius-[\w-]+)/g)) {
      expect(geometry, `${file} references ${token}`).toContain(`${token}:`);
    }
  }
  for (const [file, source] of Object.entries(components)) {
    expect(source.match(/\brounded(?:-[\w]+)?-\[\d/), file).toBeNull();
    expect(source.match(/\btext-\[[\d.]+(?:px|rem)\]/), file).toBeNull();
    expect(source.match(/\b(?:bg|border|text)-\[#[0-9A-Fa-f]+\]/), file).toBeNull();
  }
});
