import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { splitStableProseBlocks } from '@/components/chat/MarkdownRenderer';
import { MAX_QUEUED_CHUNKS, SentenceAudioQueue } from '@/lib/audioQueue';
import { getDict } from '@/lib/i18n';
import {
  CODE_CACHE_CAPACITY,
  clearMarkdownCaches,
  extractThinkingSegments,
  getLoadedHighlightLanguages,
  getMarkdownCacheStats,
  highlightCode,
  PROSE_CACHE_CAPACITY,
  renderProseHtml,
  splitMarkdownSegments,
  stripMarkdownToPlainText,
  stripThinkingTags,
} from '@/lib/markdown';
import {
  addCustomPrompt,
  BUILT_IN_PROMPTS,
  CUSTOM_PROMPTS_STORAGE_KEY,
  deleteCustomPrompt,
  getAllPrompts,
  loadCustomPrompts,
  searchPrompts,
  updateCustomPrompt,
} from '@/lib/prompts';
import {
  formatShortcutKeys,
  isEditableTarget,
  isImeComposing,
  matchShortcutEvent,
  SHORTCUT_MAP,
  SHORTCUTS,
  type ShortcutDefinition,
  type ShortcutId,
  useGlobalShortcuts,
} from '@/lib/shortcuts';

describe('Markdown reasoning tags, CommonMark fences, KaTeX guards, tables & LRU caches', () => {
  beforeEach(() => {
    clearMarkdownCaches();
  });

  it('extracts <think>/<thought> blocks including streaming unclosed tags while ignoring tags inside code fences and inline code', () => {
    const completed =
      '<think>گام ۱: تحلیل مسئله</think>\nپاسخ نهایی با `<think>مثال درون‌خطی</think>` و:\n```xml\n<thought>inside code fence</thought>\n```';
    const segs = extractThinkingSegments(completed);

    expect(segs).toHaveLength(2);
    expect(segs[0]).toEqual({
      type: 'thinking',
      content: 'گام ۱: تحلیل مسئله',
      closed: true,
    });
    expect(segs[1].type).toBe('answer');
    expect(segs[1].content).toContain('`<think>مثال درون‌خطی</think>`');
    expect(segs[1].content).toContain('<thought>inside code fence</thought>');

    // Streaming unclosed <thought>
    const streaming = '<thought>در حال بررسی مرحله اول...';
    const streamSegs = extractThinkingSegments(streaming);
    expect(streamSegs).toEqual([
      { type: 'thinking', content: 'در حال بررسی مرحله اول...', closed: false },
    ]);

    // stripThinkingTags strips reasoning but preserves code block example
    const stripped = stripThinkingTags(completed);
    expect(stripped).not.toContain('گام ۱: تحلیل مسئله');
    expect(stripped).toContain('<thought>inside code fence</thought>');

    // stripMarkdownToPlainText removes thinking + markdown markers cleanly
    const plain = stripMarkdownToPlainText(
      '<think>hidden</think>\n## عنوان\nمتن **مهم** و [لینک](https://example.com)',
    );
    expect(plain).not.toContain('hidden');
    expect(plain).toContain('عنوان');
    expect(plain).toContain('متن مهم');
    expect(plain).toContain('لینک (https://example.com)');
  });

  it('handles mixed-case tags, opening attributes, dense < characters, CRLF, and unclosed streaming blocks in extractThinkingSegments', () => {
    // Mixed-case tags + opening attributes + trailing CRLF
    const mixed =
      '<THINK mode="deep" data-id="1">بررسی a < b < c و <div>نباید بسته شود</div> و </thought></ThInK>\r\nپاسخ اول\n<Thought lang="fa">گام دوم با x < y</THOUGHT  >\nپاسخ دوم';
    const segs = extractThinkingSegments(mixed);
    expect(segs).toEqual([
      {
        type: 'thinking',
        content: 'بررسی a < b < c و <div>نباید بسته شود</div> و </thought>',
        closed: true,
      },
      { type: 'answer', content: 'پاسخ اول\n' },
      { type: 'thinking', content: 'گام دوم با x < y', closed: true },
      { type: 'answer', content: 'پاسخ دوم' },
    ]);

    // Unclosed empty streaming tag emits an open thinking segment
    expect(extractThinkingSegments('<think>')).toEqual([
      { type: 'thinking', content: '', closed: false },
    ]);

    // Tags inside ~~~ fences and multi-backtick inline code stay in answer
    const fenced =
      'متن با ``<THINK attr="x">inline</THINK>`` و:\n~~~\n<think>inside tilde fence</think>\n~~~\n<think>واقعی</think>\nنهایی';
    const fencedSegs = extractThinkingSegments(fenced);
    expect(fencedSegs).toHaveLength(3);
    expect(fencedSegs[0].type).toBe('answer');
    expect(fencedSegs[0].content).toContain('``<THINK attr="x">inline</THINK>``');
    expect(fencedSegs[0].content).toContain('<think>inside tilde fence</think>');
    expect(fencedSegs[1]).toEqual({ type: 'thinking', content: 'واقعی', closed: true });
    expect(fencedSegs[2]).toEqual({ type: 'answer', content: 'نهایی' });
  });

  it('extracts thinking segments accurately across a 100-frame dense-< stream', () => {
    const frames: string[] = ['<think>\n'];
    const thinkChunk =
      'بررسی شرط a < b < c و <span>x < y</span> در فارسی و نیم\u200cفاصله: ' +
      'a < b; '.repeat(11) +
      'تحلیل ادامه دارد. ';
    for (let f = 0; f < 60; f += 1) {
      frames.push(thinkChunk);
    }
    frames.push('</think>\n');
    const answerChunk =
      'پاسخ نهایی فارسی با نیم\u200cفاصله و کد TypeScript مثل Array<string> و توضیح کامل. ';
    for (let f = 0; f < 38; f += 1) {
      frames.push(answerChunk);
    }

    let acc = '';
    let lastSegs: ReturnType<typeof extractThinkingSegments> = [];
    for (let i = 0; i < frames.length; i += 1) {
      acc += frames[i];
      lastSegs = extractThinkingSegments(acc);
      if (i <= 60) {
        expect(lastSegs).toHaveLength(1);
        expect(lastSegs[0]).toMatchObject({ type: 'thinking', closed: false });
      }
    }

    expect(lastSegs).toHaveLength(2);
    expect(lastSegs[0]).toMatchObject({ type: 'thinking', closed: true });
    expect(lastSegs[0].content).toBe(frames.slice(1, 61).join('').trim());
    expect(lastSegs[1]).toEqual({
      type: 'answer',
      content: frames.slice(62).join(''),
    });
  });

  it('handles CommonMark ~~~ fences and nested 4-backtick fences (attached files)', () => {
    const nested =
      'محتوای فایل پیوست:\n````markdown\n# عنوان\n```rust\nfn main() {}\n```\n````\nبعد از فایل\n~~~python\nprint("hi")\n~~~';
    const segs = splitMarkdownSegments(nested);

    expect(segs).toHaveLength(4);
    expect(segs[0]).toEqual({ type: 'prose', content: 'محتوای فایل پیوست:' });
    expect(segs[1]).toMatchObject({
      type: 'code',
      language: 'markdown',
      closed: true,
    });
    expect(segs[1].type === 'code' && segs[1].code).toContain('```rust');
    expect(segs[2]).toEqual({ type: 'prose', content: 'بعد از فایل' });
    expect(segs[3]).toEqual({
      type: 'code',
      language: 'python',
      code: 'print("hi")',
      closed: true,
    });
  });

  it('guards KaTeX against currency/shell false positives while rendering \\(f(x)\\), multi-backtick spans, and scrollable tables', () => {
    // Currency & shell vars must NOT turn into KaTeX
    const currencyHtml = renderProseHtml(
      'قیمت بین $100-$200 یا ($100,$200) و $100/$200 و مسیر $HOME/$USER و \\$50 تا \\$60 است.',
    );
    expect(currencyHtml).not.toContain('katex');
    expect(currencyHtml).toContain('$100-$200');
    expect(currencyHtml).toContain('$50 تا $60');

    // Nested parentheses inside \(...\) and multi-backtick inline code must work
    const mathHtml = renderProseHtml(
      'تابع \\(f(x) = \\sin(x) + x^2\\) و کد ``const p = `$100` `` و فرمول $E = mc^2$.',
    );
    expect(mathHtml).toContain('katex');
    expect(mathHtml).toContain('const p = `$100`');

    // singleDollarMath: false disables single $ while keeping $$ and \(...\)
    const noSingleDollar = renderProseHtml('Inline $E=mc^2$ vs \\(g(x) = 2x\\)', {
      singleDollarMath: false,
    });
    expect(noSingleDollar).toContain('$E=mc^2$');
    expect(noSingleDollar).toContain('katex');

    // Tables get scrollable .fyby-table-scroll wrapper and dir="auto" cells
    const tableHtml = renderProseHtml('| ستون ۱ | Column 2 |\n| --- | --- |\n| سلام | Hello |');
    expect(tableHtml).toContain('fyby-table-scroll');
    expect(tableHtml).toContain('<th dir="auto">');
    expect(tableHtml).toContain('<td dir="auto">');
  });

  it('skips LRU writes when cacheable is false so streaming tail frames never thrash caches', async () => {
    renderProseHtml('completed-block', { cacheable: true });
    expect(getMarkdownCacheStats().proseSize).toBe(1);

    renderProseHtml('streaming-tail-frame-1', { cacheable: false });
    renderProseHtml('streaming-tail-frame-2', { cacheable: false });
    expect(getMarkdownCacheStats().proseSize).toBe(1);

    await highlightCode('const a = 1;', 'ts', { cacheable: true });
    expect(getMarkdownCacheStats().codeSize).toBe(1);

    await highlightCode('const a = 1;\nconst b = 2;', 'ts', { cacheable: false });
    expect(getMarkdownCacheStats().codeSize).toBe(1);
  });

  it('caches renderProseHtml with bounded 200-entry LRU eviction', () => {
    const sample = 'سلام **دنیا** با فرمول $E = mc^2$';
    const first = renderProseHtml(sample);
    const second = renderProseHtml(sample);

    expect(second).toBe(first);
    let stats = getMarkdownCacheStats();
    expect(stats.proseMisses).toBe(1);
    expect(stats.proseHits).toBe(1);
    expect(stats.proseSize).toBe(1);

    for (let i = 0; i < PROSE_CACHE_CAPACITY + 25; i += 1) {
      renderProseHtml(`پاراگراف آزمایشی شماره ${i}`);
    }

    stats = getMarkdownCacheStats();
    expect(stats.proseSize).toBe(PROSE_CACHE_CAPACITY);

    const missesBefore = stats.proseMisses;
    renderProseHtml(sample);
    expect(getMarkdownCacheStats().proseMisses).toBe(missesBefore + 1);
  });

  it('keeps recently-accessed entries alive under LRU eviction', () => {
    for (let i = 0; i < PROSE_CACHE_CAPACITY; i += 1) {
      renderProseHtml(`entry-${i}`);
    }
    const hitsBefore = getMarkdownCacheStats().proseHits;
    renderProseHtml('entry-0');
    expect(getMarkdownCacheStats().proseHits).toBe(hitsBefore + 1);

    renderProseHtml('entry-new');
    const hitsBeforeTouch = getMarkdownCacheStats().proseHits;
    renderProseHtml('entry-0');
    expect(getMarkdownCacheStats().proseHits).toBe(hitsBeforeTouch + 1);
  });

  it('caches highlightCode results up to 100 entries and loads Shiki grammars lazily on demand', async () => {
    const code = 'fn greet() -> &str { "سلام" }';
    const first = await highlightCode(code, 'rs');
    const second = await highlightCode(code, 'rust');

    expect(first).toBe(second);
    expect(first).toContain('shiki');

    const stats = getMarkdownCacheStats();
    expect(stats.codeMisses).toBe(1);
    expect(stats.codeHits).toBe(1);
    expect(stats.codeSize).toBe(1);

    const loaded = await getLoadedHighlightLanguages();
    expect(loaded).toContain('rust');
    expect(loaded).not.toContain('python');
    expect(loaded).not.toContain('sql');
    expect(loaded).not.toContain('go');
    expect(loaded.length).toBeLessThan(10);

    for (let i = 0; i < CODE_CACHE_CAPACITY + 10; i += 1) {
      await highlightCode(`line_${i}`, 'text');
    }
    expect(getMarkdownCacheStats().codeSize).toBe(CODE_CACHE_CAPACITY);
  });

  it('splits plain paragraphs after lists, blockquotes, and tables into separate cacheable blocks with identical HTML', () => {
    const scenarios = [
      {
        name: 'unordered list followed by plain paragraphs',
        prose: [
          '- مورد اول لیست\n- مورد دوم لیست',
          'پاراگراف اول پس از لیست بدون تورفتگی.',
          'پاراگراف دوم پس از لیست.',
        ].join('\n\n'),
        expectedBlocks: 3,
      },
      {
        name: 'ordered list followed by plain paragraphs',
        prose: ['1. گام اول\n2. گام دوم', 'توضیح پس از لیست شماره‌دار.', 'جمع‌بندی نهایی.'].join(
          '\n\n',
        ),
        expectedBlocks: 3,
      },
      {
        name: 'blockquote followed by plain paragraphs',
        prose: [
          '> نقل‌قول اول درباره معماری سیستم.',
          'پاراگراف معمولی پس از نقل‌قول.',
          'پاراگراف بعدی.',
        ].join('\n\n'),
        expectedBlocks: 3,
      },
      {
        name: 'table followed by plain paragraphs',
        prose: [
          '| ستون ۱ | ستون ۲ |\n| --- | --- |\n| مقدار ۱ | مقدار ۲ |',
          'تحلیل جدول بالا در پاراگراف جداگانه.',
          'نتیجه‌گیری نهایی.',
        ].join('\n\n'),
        expectedBlocks: 3,
      },
    ];

    for (const scenario of scenarios) {
      const blocks = splitStableProseBlocks(scenario.prose);
      expect(blocks, scenario.name).toHaveLength(scenario.expectedBlocks);

      const singlePassHtml = renderProseHtml(scenario.prose, { cacheable: false });
      const splitHtml = blocks
        .map((block) => renderProseHtml(block, { cacheable: false }))
        .join('');
      expect(splitHtml, scenario.name).toBe(singlePassHtml);
    }
  });

  it('preserves loose lists, lazy continuations, indented list paragraphs, multi-paragraph blockquotes, and display math in one block', () => {
    const mergedCases = [
      {
        name: 'loose list',
        prose: '- مورد اول\n\n- مورد دوم\n\n- مورد سوم',
      },
      {
        name: 'loose list with lazy continuation line',
        prose: '- مورد اول\nادامه تنبل خط قبل\n\n- مورد دوم',
      },
      {
        name: 'intro line ending with list item followed by loose list item',
        prose: 'مقدمه:\n- مورد اول\n\n- مورد دوم',
      },
      {
        name: 'plain-text intro + list + lazy continuation followed by indented continuation',
        prose: 'مقدمه:\n- مورد اول\nادامه تنبل خط قبل\n\n  پاراگراف تورفته درون همان مورد.',
      },
      {
        name: 'plain-text intro + list + lazy continuation followed by next list item',
        prose: 'مقدمه:\n- مورد اول\nادامه تنبل خط قبل\n\n- مورد دوم',
      },
      {
        name: 'ordered list item containing blank-line $$ display math followed by next item',
        prose: '1. گام اول:\n$$\na = 1\n\nb = 2\n$$\n\n2. گام دوم',
      },
      {
        name: 'ordered list item containing blank-line \\[ display math followed by next item',
        prose: '1. گام اول:\n\\[\nx = 1\n\ny = 2\n\\]\n\n2. گام دوم',
      },
      {
        name: 'indented list continuation paragraph',
        prose: '- مورد اول\n\n  پاراگراف دوم درون همان مورد لیست.\n\n- مورد دوم',
      },
      {
        name: 'multi-paragraph blockquote',
        prose: '> بند اول نقل‌قول\n\n> بند دوم نقل‌قول',
      },
      {
        name: 'multiline $$ display math with blank line',
        prose: '$$\na = 1\n\nb = 2\n$$',
      },
      {
        name: 'multiline \\[ display math with blank line',
        prose: '\\[\nx = 1\n\ny = 2\n\\]',
      },
      {
        name: 'link reference definitions document',
        prose: 'متن با [لینک مرجع][ref].\n\nپاراگراف دوم.\n\n[ref]: https://example.com',
      },
    ];

    for (const testCase of mergedCases) {
      const blocks = splitStableProseBlocks(testCase.prose);
      expect(blocks, testCase.name).toHaveLength(1);
      expect(
        blocks.map((b) => renderProseHtml(b, { cacheable: false })).join(''),
        testCase.name,
      ).toBe(renderProseHtml(testCase.prose, { cacheable: false }));
    }

    // Plain paragraph after intro+list+lazy continuation or list-with-display-math still splits cleanly
    const lazyListThenParagraph =
      'مقدمه:\n- مورد اول\nادامه تنبل\n\n  پاراگراف تورفته\n\n- مورد دوم\n\nپاراگراف معمولی پس از لیست.';
    const lazyListBlocks = splitStableProseBlocks(lazyListThenParagraph);
    expect(lazyListBlocks).toHaveLength(2);
    expect(lazyListBlocks.map((b) => renderProseHtml(b, { cacheable: false })).join('')).toBe(
      renderProseHtml(lazyListThenParagraph, { cacheable: false }),
    );

    const listWithDollarMathThenParagraph =
      '1. گام اول:\n$$\na = 1\n\nb = 2\n$$\n\n2. گام دوم\n\nپاراگراف معمولی پس از لیست.';
    const listWithDollarMathBlocks = splitStableProseBlocks(listWithDollarMathThenParagraph);
    expect(listWithDollarMathBlocks).toHaveLength(2);
    const listWithDollarMathHtml = listWithDollarMathBlocks
      .map((b) => renderProseHtml(b, { cacheable: false }))
      .join('');
    expect(listWithDollarMathHtml).toBe(
      renderProseHtml(listWithDollarMathThenParagraph, { cacheable: false }),
    );
    expect(listWithDollarMathHtml).not.toContain('<ol start="2">');

    const listWithBracketMathThenParagraph =
      '1. گام اول:\n\\[\nx = 1\n\ny = 2\n\\]\n\n2. گام دوم\n\nپاراگراف معمولی پس از لیست.';
    const listWithBracketMathBlocks = splitStableProseBlocks(listWithBracketMathThenParagraph);
    expect(listWithBracketMathBlocks).toHaveLength(2);
    const listWithBracketMathHtml = listWithBracketMathBlocks
      .map((b) => renderProseHtml(b, { cacheable: false }))
      .join('');
    expect(listWithBracketMathHtml).toBe(
      renderProseHtml(listWithBracketMathThenParagraph, { cacheable: false }),
    );
    expect(listWithBracketMathHtml).not.toContain('<ol start="2">');

    // Plain paragraph after a loose list or display math splits cleanly while matching single-pass HTML
    const looseListThenParagraph =
      '- مورد اول\n\n  ادامه تورفته مورد اول\n\n- مورد دوم\n\nپاراگراف معمولی پس از لیست.';
    const looseBlocks = splitStableProseBlocks(looseListThenParagraph);
    expect(looseBlocks).toHaveLength(2);
    expect(looseBlocks.map((b) => renderProseHtml(b, { cacheable: false })).join('')).toBe(
      renderProseHtml(looseListThenParagraph, { cacheable: false }),
    );

    const mathThenParagraph = '$$\na = 1\n\nb = 2\n$$\n\nپاراگراف پس از فرمول.';
    const mathBlocks = splitStableProseBlocks(mathThenParagraph);
    expect(mathBlocks).toHaveLength(2);
    expect(mathBlocks.map((b) => renderProseHtml(b, { cacheable: false })).join('')).toBe(
      renderProseHtml(mathThenParagraph, { cacheable: false }),
    );
  });

  it('keeps 60-frame streaming after a 2-item list prefix linear instead of latching into one block', () => {
    const listPrefix = '- مورد اول فهرست آغازین\n- مورد دوم فهرست آغازین';
    const paragraphs = Array.from(
      { length: 30 },
      (_, idx) =>
        `پاراگراف شماره ${idx + 1}: این متن برای بررسی پایداری تفکیک بلوک‌های نثر هنگام پخش زنده پاسخ‌های طولانی فارسی نوشته شده است.`,
    );
    const fullText = [listPrefix, ...paragraphs].join('\n\n');

    const totalFrames = 60;
    const renderedCache = new Map<string, string>();
    let splitCharsRendered = 0;
    let latchedCharsRendered = 0;

    for (let frame = 1; frame <= totalFrames; frame += 1) {
      const end = Math.ceil((fullText.length * frame) / totalFrames);
      const partial = fullText.slice(0, end);

      // Baseline latched behavior: entire text rendered uncached on every frame
      latchedCharsRendered += partial.length;

      // Fixed behavior: completed blocks render once and hit memo/cache; only tail renders uncached
      const blocks = splitStableProseBlocks(partial);
      const lastIdx = blocks.length - 1;
      for (let i = 0; i < blocks.length; i += 1) {
        const block = blocks[i];
        const isTail = i === lastIdx;
        if (isTail) {
          splitCharsRendered += block.length;
          renderProseHtml(block, { cacheable: false });
        } else if (!renderedCache.has(block)) {
          splitCharsRendered += block.length;
          renderedCache.set(block, renderProseHtml(block, { cacheable: true }));
        }
      }
    }

    const finalBlocks = splitStableProseBlocks(fullText);
    expect(finalBlocks).toHaveLength(31);
    expect(finalBlocks[0]).toBe(listPrefix);

    // Linear streaming work: total rendered characters should be a small fraction of O(N^2) latched work
    expect(splitCharsRendered).toBeLessThan(latchedCharsRendered / 5);
    expect(splitCharsRendered).toBeLessThan(fullText.length * 3);
  });
});

describe('SentenceAudioQueue double-speed fix, playbackEpoch stop guard & queue cap', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('plays Piper-synthesized chunks at 1.0x relative rate, applies live speed delta, disconnects onended, and aborts ghost audio on stop()', async () => {
    let resolveDecode!: (buf: unknown) => void;
    const createdSources: Array<{
      playbackRate: { value: number };
      connect: ReturnType<typeof vi.fn>;
      disconnect: ReturnType<typeof vi.fn>;
      start: ReturnType<typeof vi.fn>;
      stop: ReturnType<typeof vi.fn>;
      onended: (() => void) | null;
    }> = [];

    class FakeAudioContext {
      state = 'running';
      destination = {};
      resume = vi.fn().mockResolvedValue(undefined);
      suspend = vi.fn().mockResolvedValue(undefined);
      decodeAudioData = vi.fn(
        () =>
          new Promise((res) => {
            resolveDecode = res;
          }),
      );
      createBufferSource = vi.fn(() => {
        const src = {
          buffer: null,
          playbackRate: { value: 1 },
          connect: vi.fn(),
          disconnect: vi.fn(),
          start: vi.fn(),
          stop: vi.fn(),
          onended: null as (() => void) | null,
        };
        createdSources.push(src);
        return src;
      });
    }

    vi.stubGlobal('AudioContext', FakeAudioContext);

    const queue = new SentenceAudioQueue();
    queue.setPlaybackRate(1.5);
    queue.beginSession('pending-1');
    expect(queue.getState().isSynthesizing).toBe(true);

    // Enqueue non-final chunk synthesized at 1.5x -> must play at 1.0x (no 2.25x chipmunk!)
    queue.enqueue({
      sessionId: 'sess-1',
      sentenceIndex: 0,
      totalSentences: 2,
      sentenceText: 'جمله اول',
      wavBase64: btoa('fakewav'),
      durationMs: 500,
      isFinal: false,
      synthesizedSpeed: 1.5,
    });

    resolveDecode({ duration: 0.5 });
    await Promise.resolve();
    await Promise.resolve();

    expect(createdSources).toHaveLength(1);
    expect(createdSources[0].playbackRate.value).toBe(1);
    expect(createdSources[0].start).toHaveBeenCalledTimes(1);

    // Live speed change to 1.2x adjusts relative rate to 1.2 / 1.5 = 0.8
    queue.setPlaybackRate(1.2);
    expect(createdSources[0].playbackRate.value).toBe(0.8);

    // Trigger onended -> calls disconnect() and enters isSynthesizing while awaiting sentence #2
    createdSources[0].onended?.();
    expect(createdSources[0].disconnect).toHaveBeenCalledTimes(1);
    expect(queue.getState().isSynthesizing).toBe(true);
    expect(queue.getState().streamComplete).toBe(false);

    // Stop called mid-decode must abort ghost playback via playbackEpoch!
    queue.enqueue({
      sessionId: 'sess-1',
      sentenceIndex: 1,
      totalSentences: 2,
      sentenceText: 'جمله دوم',
      wavBase64: btoa('fakewav2'),
      durationMs: 500,
      isFinal: true,
      synthesizedSpeed: 1.2,
    });
    queue.stop();
    resolveDecode({ duration: 0.5 });
    await Promise.resolve();
    await Promise.resolve();

    // No second source should ever be created or started after stop()
    expect(createdSources).toHaveLength(1);
    expect(queue.getState().isPlaying).toBe(false);
    expect(queue.getState().streamComplete).toBe(true);
  });

  it('caps queued chunks at MAX_QUEUED_CHUNKS when paused', () => {
    const queue = new SentenceAudioQueue();
    // Prevent decode from immediately draining by enqueueing while first plays
    class PendingAudioContext {
      state = 'running';
      destination = {};
      resume = vi.fn().mockResolvedValue(undefined);
      decodeAudioData = vi.fn(() => new Promise(() => {}));
      createBufferSource = vi.fn();
    }
    vi.stubGlobal('AudioContext', PendingAudioContext);

    for (let i = 0; i < MAX_QUEUED_CHUNKS + 15; i += 1) {
      queue.enqueue({
        sessionId: 'sess-cap',
        sentenceIndex: i,
        totalSentences: null,
        sentenceText: `جمله ${i}`,
        wavBase64: btoa('wav'),
        durationMs: 200,
        isFinal: false,
      });
    }
    expect(queue.getState().queuedCount).toBeLessThanOrEqual(MAX_QUEUED_CHUNKS);
    queue.stop();
  });
});

describe('Prompt templates library & custom CRUD persistence', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('exposes 6 curated Persian + English built-in templates', () => {
    expect(BUILT_IN_PROMPTS.length).toBeGreaterThanOrEqual(6);
    for (const tpl of BUILT_IN_PROMPTS) {
      expect(tpl.builtIn).toBe(true);
      expect(tpl.titleFa.length).toBeGreaterThan(2);
      expect(tpl.titleEn.length).toBeGreaterThan(2);
      expect(tpl.content.length).toBeGreaterThan(10);
    }
  });

  it('supports adding, updating, deleting, and searching custom templates in localStorage', () => {
    const added = addCustomPrompt({
      title: 'بازنویسی آکادمیک فارسی',
      titleEn: 'Academic Persian Rewrite',
      content: 'متن زیر را با لحن علمی و دانشگاهی بازنویسی کن:\n\n',
      category: 'writing',
    });

    expect(added.builtIn).toBe(false);
    expect(loadCustomPrompts()).toHaveLength(1);
    expect(localStorage.getItem(CUSTOM_PROMPTS_STORAGE_KEY)).toContain('بازنویسی آکادمیک فارسی');
    expect(getAllPrompts()).toHaveLength(BUILT_IN_PROMPTS.length + 1);

    const persianMatches = searchPrompts('ويراستاري');
    expect(persianMatches.some((p) => p.id === 'builtin-persian-proofread')).toBe(true);

    const customMatches = searchPrompts('آكادمیك');
    expect(customMatches.some((p) => p.id === added.id)).toBe(true);

    const updated = updateCustomPrompt(added.id, { titleFa: 'نگارش مقاله علمی' });
    expect(updated?.titleFa).toBe('نگارش مقاله علمی');
    expect(loadCustomPrompts()[0].titleFa).toBe('نگارش مقاله علمی');

    const remaining = deleteCustomPrompt(added.id);
    expect(remaining).toHaveLength(0);
    expect(loadCustomPrompts()).toHaveLength(0);
  });
});

describe('Global keyboard shortcuts registry, IME guard & input-focus guard', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('detects IME composition across isComposing and keyCode === 229', () => {
    expect(isImeComposing({ isComposing: true })).toBe(true);
    expect(isImeComposing({ keyCode: 229 })).toBe(true);
    expect(isImeComposing({ nativeEvent: { keyCode: 229 } })).toBe(true);
    expect(isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false);
  });

  it('matches all 13 registered shortcuts accurately and formats keycaps', () => {
    expect(SHORTCUTS).toHaveLength(13);
    expect(formatShortcutKeys(SHORTCUT_MAP.commandPalette)).toBe('Ctrl+K');
    expect(formatShortcutKeys(SHORTCUT_MAP.openModels)).toBe('Ctrl+Shift+M');
    expect(formatShortcutKeys(SHORTCUT_MAP.openImageStudio)).toBe('Ctrl+Shift+I');
    expect(formatShortcutKeys(SHORTCUT_MAP.openKnowledge)).toBe('Ctrl+Shift+K');
    expect(formatShortcutKeys(SHORTCUT_MAP.openMcpTools)).toBe('Ctrl+Shift+T');
    expect(formatShortcutKeys(SHORTCUT_MAP.openAssistants)).toBe('Ctrl+Shift+A');

    const cases: Array<[Parameters<typeof matchShortcutEvent>[0], ShortcutId]> = [
      [
        { key: 'k', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        'commandPalette',
      ],
      [{ key: 'n', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false }, 'newChat'],
      [
        { key: 'b', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        'toggleSidebar',
      ],
      [{ key: ',', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false }, 'openSettings'],
      [{ key: 'M', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false }, 'openModels'],
      [{ key: 'V', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false }, 'openVoices'],
      [
        { key: 'I', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false },
        'openImageStudio',
      ],
      [{ key: 'K', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false }, 'openKnowledge'],
      [{ key: 'T', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false }, 'openMcpTools'],
      [
        { key: 'A', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false },
        'openAssistants',
      ],
      [{ key: 'f', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false }, 'focusSearch'],
      [
        { key: '/', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        'openShortcuts',
      ],
      [{ key: 'Escape', ctrlKey: false, metaKey: false, shiftKey: false, altKey: false }, 'escape'],
    ];

    for (const [ev, expectedId] of cases) {
      expect(matchShortcutEvent(ev)?.id).toBe(expectedId);
    }
  });

  it('matches Ctrl shortcuts even on Persian keyboard layout via event.code fallback', () => {
    const matched = matchShortcutEvent({
      key: 'ن',
      code: 'KeyK',
      ctrlKey: true,
      metaKey: false,
      shiftKey: false,
      altKey: false,
    });
    expect(matched?.id).toBe('commandPalette');
  });

  it('blocks non-Ctrl shortcuts inside inputs/textareas while allowing Ctrl+K and Escape everywhere', () => {
    const textarea = document.createElement('textarea');
    expect(isEditableTarget(textarea)).toBe(true);
    expect(isEditableTarget(document.createElement('div'))).toBe(false);

    const customNonCtrlDefs: ShortcutDefinition[] = [
      {
        id: 'focusSearch',
        category: 'navigation',
        key: '/',
        code: 'Slash',
        ctrlOrMeta: false,
        shift: false,
        alt: false,
        allowInInput: false,
        keys: ['/'],
        labelFa: 'جستجو',
        labelEn: 'Search',
        descriptionFa: '',
        descriptionEn: '',
      },
    ];

    expect(
      matchShortcutEvent(
        {
          key: '/',
          code: 'Slash',
          ctrlKey: false,
          metaKey: false,
          shiftKey: false,
          altKey: false,
          target: textarea,
        },
        customNonCtrlDefs,
      ),
    ).toBeNull();

    expect(
      matchShortcutEvent(
        {
          key: '/',
          code: 'Slash',
          ctrlKey: false,
          metaKey: false,
          shiftKey: false,
          altKey: false,
          target: document.body,
        },
        customNonCtrlDefs,
      )?.id,
    ).toBe('focusSearch');

    expect(
      matchShortcutEvent({
        key: 'k',
        code: 'KeyK',
        ctrlKey: true,
        metaKey: false,
        shiftKey: false,
        altKey: false,
        target: textarea,
      })?.id,
    ).toBe('commandPalette');

    expect(
      matchShortcutEvent({
        key: 'Escape',
        code: 'Escape',
        ctrlKey: false,
        metaKey: false,
        shiftKey: false,
        altKey: false,
        target: textarea,
      })?.id,
    ).toBe('escape');
  });

  it('wires useGlobalShortcuts React hook, calls preventDefault, ignores IME 229, and cleans up on unmount', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const onPalette = vi.fn();
    const onEscape = vi.fn();

    const host = document.createElement('div');
    const root = createRoot(host);
    try {
      await act(() => root.render(createElement(GlobalShortcutsHarness, { onPalette, onEscape })));

      const ev = new KeyboardEvent('keydown', {
        key: 'k',
        code: 'KeyK',
        ctrlKey: true,
        cancelable: true,
      });
      window.dispatchEvent(ev);
      expect(onPalette).toHaveBeenCalledTimes(1);
      expect(ev.defaultPrevented).toBe(true);

      // Legacy Windows WebView2 IME keyCode 229 must not trigger shortcut
      const imeEv = new KeyboardEvent('keydown', {
        key: 'k',
        code: 'KeyK',
        ctrlKey: true,
        keyCode: 229,
        cancelable: true,
      });
      window.dispatchEvent(imeEv);
      expect(onPalette).toHaveBeenCalledTimes(1);

      const preventedEsc = new KeyboardEvent('keydown', {
        key: 'Escape',
        cancelable: true,
      });
      preventedEsc.preventDefault();
      window.dispatchEvent(preventedEsc);
      expect(onEscape).not.toHaveBeenCalled();

      await act(() => root.unmount());
      window.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, cancelable: true }),
      );
      expect(onPalette).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

function GlobalShortcutsHarness({
  onPalette,
  onEscape,
}: {
  onPalette: () => void;
  onEscape: () => void;
}) {
  useGlobalShortcuts({
    commandPalette: onPalette,
    escape: onEscape,
  });
  return null;
}

describe('Farsi & English i18n dictionary parity', () => {
  it('maintains identical non-empty keys in FA and EN dictionaries', () => {
    const fa = getDict('fa');
    const en = getDict('en');
    const faKeys = Object.keys(fa).sort();
    const enKeys = Object.keys(en).sort();

    expect(faKeys).toEqual(enKeys);
    for (const key of faKeys) {
      const k = key as keyof typeof fa;
      if (typeof fa[k] === 'string') {
        expect((fa[k] as string).trim().length).toBeGreaterThan(0);
        expect((en[k] as string).trim().length).toBeGreaterThan(0);
      }
    }
  });
});
