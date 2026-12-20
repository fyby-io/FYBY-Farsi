import { describe, expect, it } from 'vitest';

import { messageReadingDirection, renderProseHtml, splitMarkdownSegments } from '@/lib/markdown';
import {
  formatBytes,
  normalizePersianInput,
  toLatinDigits,
  toPersianDigits,
  ZWNJ,
} from '@/lib/persian';

describe('Persian orthography & numeral utilities', () => {
  it('preserves ZWNJ while normalizing Arabic Kaf and Yeh', () => {
    const raw = `كتاب${ZWNJ}هاي خوبي مي${ZWNJ}نويسم`;
    const normalized = normalizePersianInput(raw);
    expect(normalized).toBe(`کتاب${ZWNJ}های خوبی می${ZWNJ}نویسم`);
    expect(normalized.includes(ZWNJ)).toBe(true);
  });

  it('converts between Persian and Latin numerals cleanly', () => {
    expect(toPersianDigits('2025/03/21')).toBe('۲۰۲۵/۰۳/۲۱');
    expect(toLatinDigits('۱۴۰۴-۰۱-۰۱')).toBe('1404-01-01');
    expect(formatBytes(4_683_075_232, 'fa', 'persian')).toContain('گیگابایت');
  });
});

describe('Incremental streaming Markdown & Bidi isolation', () => {
  it('anchors message chrome to prose across locales, skipping neutral and Markdown prefaces', () => {
    const preface = ['۱۲۳، 456 … 👩🏽‍💻', '', '```ts', 'const label = "test";', '```', ''].join(
      '\n',
    );
    expect(messageReadingDirection(preface + '\n`getName()` **سلام** دوست من', 'ltr')).toBe('rtl');
    expect(messageReadingDirection(preface + '\n`نام` **Écoutez** ici.', 'rtl')).toBe('ltr');
    expect(messageReadingDirection('https://example.org\n\nسلام!', 'ltr')).toBe('rtl');
    expect(messageReadingDirection('~~~sh\necho سلام\n~~~\n\n۱۲۳، …', 'ltr')).toBe('ltr');
    expect(messageReadingDirection('123 …\n\n```js\nconst x = 1', 'rtl')).toBe('rtl');
  });

  it('handles unclosed code fences cleanly during live token streaming', () => {
    const partial = 'این یک مثال است:\n```rust\nfn main() {\n    println!("سلام");';
    const segments = splitMarkdownSegments(partial);
    expect(segments).toHaveLength(2);
    expect(segments[0]).toEqual({ type: 'prose', content: 'این یک مثال است:' });
    expect(segments[1]).toMatchObject({
      type: 'code',
      language: 'rust',
      closed: false,
    });
  });

  it('places a quotation’s stitched edge on the side of its own prose', () => {
    const html = renderProseHtml(
      'English intro\n\n> `const x` ۱۲۳ متن فارسی\n>\n> > Nested English quote\n\nمتن\n\n> $x$ **English** quotation',
    );
    const quotes = new DOMParser()
      .parseFromString(html, 'text/html')
      .querySelectorAll('blockquote');
    expect(Array.from(quotes, (quote) => quote.dir)).toEqual(['rtl', 'ltr', 'ltr']);
  });

  it('applies dir="auto" to prose and dir="ltr" isolation to inline code, URLs, and KaTeX', () => {
    const md = 'متن فارسی با `const x = 1404;` و لینک https://example.com و فرمول $E = mc^2$';
    const html = renderProseHtml(md);

    expect(html).toContain('dir="auto"');
    expect(html).toContain('<code dir="ltr" class="bidi-ltr-isolate">const x = 1404;</code>');
    expect(html).toContain('href="https://example.com"');
    expect(html).toContain('katex');
    // Code & math numerals must remain ASCII 0-9
    expect(html).toContain('1404');
  });

  it('highlights Rust code using fine-grained pure-JS Shiki engine', async () => {
    const { highlightCodeWithShiki } = await import('@/lib/markdown');
    const html = await highlightCodeWithShiki('fn main() { let x = 42; }', 'rs');
    expect(html).toContain('--shiki-plain:var(--code-rug-');
    expect(html).toContain('--shiki-light:');
    expect(html).toContain('main');
  });
});
