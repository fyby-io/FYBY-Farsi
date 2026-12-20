import DOMPurify from 'dompurify';
import katex from 'katex';
import MarkdownIt from 'markdown-it';
import { createCssVariablesTheme, createHighlighterCore, type HighlighterCore } from 'shiki/core';
import { createJavaScriptRegexEngine } from 'shiki/engine/javascript';
import { detectTextDirection } from './persian';

export type MarkdownSegment =
  | { type: 'prose'; content: string }
  | { type: 'code'; language: string; code: string; closed: boolean };

export type ThinkingSegment =
  { type: 'thinking'; content: string; closed: boolean } | { type: 'answer'; content: string };

export interface RenderProseOptions {
  /** Set false for actively streaming tail paragraphs so partial frames never evict cached completed blocks. */
  cacheable?: boolean;
  /** Allow single-dollar `$...$` inline math (with strict currency guards). Defaults to true. */
  singleDollarMath?: boolean;
}

export interface HighlightCodeOptions {
  /** Set false for unclosed streaming code fences so partial frames never thrash the LRU cache. */
  cacheable?: boolean;
}

// ---------------------------------------------------------------------------
// Bounded LRU Cache (zero dependencies, O(1) Map-order eviction)
// ---------------------------------------------------------------------------

class LruCache<K, V> {
  private readonly map = new Map<K, V>();
  private _hits = 0;
  private _misses = 0;

  constructor(private readonly maxEntries: number) {}

  get(key: K): V | undefined {
    if (!this.map.has(key)) {
      this._misses += 1;
      return undefined;
    }
    const value = this.map.get(key)!;
    // Refresh recency (move to tail)
    this.map.delete(key);
    this.map.set(key, value);
    this._hits += 1;
    return value;
  }

  /** Read without recording a miss (used for cacheable:false lookups). */
  peek(key: K): V | undefined {
    const value = this.map.get(key);
    if (value !== undefined) {
      this._hits += 1;
    }
    return value;
  }

  set(key: K, value: V): void {
    if (this.map.has(key)) {
      this.map.delete(key);
    }
    this.map.set(key, value);
    if (this.map.size > this.maxEntries) {
      const oldestKey = this.map.keys().next().value;
      if (oldestKey !== undefined) {
        this.map.delete(oldestKey);
      }
    }
  }

  has(key: K): boolean {
    return this.map.has(key);
  }

  get size(): number {
    return this.map.size;
  }

  get hits(): number {
    return this._hits;
  }

  get misses(): number {
    return this._misses;
  }

  clear(): void {
    this.map.clear();
    this._hits = 0;
    this._misses = 0;
  }
}

export const PROSE_CACHE_CAPACITY = 200;
export const CODE_CACHE_CAPACITY = 100;

const proseHtmlCache = new LruCache<string, string>(PROSE_CACHE_CAPACITY);
const codeHtmlCache = new LruCache<string, string>(CODE_CACHE_CAPACITY);

export interface MarkdownCacheStats {
  proseSize: number;
  proseHits: number;
  proseMisses: number;
  codeSize: number;
  codeHits: number;
  codeMisses: number;
}

export function getMarkdownCacheStats(): MarkdownCacheStats {
  return {
    proseSize: proseHtmlCache.size,
    proseHits: proseHtmlCache.hits,
    proseMisses: proseHtmlCache.misses,
    codeSize: codeHtmlCache.size,
    codeHits: codeHtmlCache.hits,
    codeMisses: codeHtmlCache.misses,
  };
}

export function clearMarkdownCaches(): void {
  proseHtmlCache.clear();
  codeHtmlCache.clear();
}

// ---------------------------------------------------------------------------
// CommonMark Fence Matching Helpers (supports ```, ````+, ~~~, ~~~~+)
// ---------------------------------------------------------------------------

interface FenceOpenMatch {
  char: '`' | '~';
  length: number;
  language: string;
}

function matchOpeningFence(line: string): FenceOpenMatch | null {
  const m = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
  if (!m) return null;
  const marker = m[1];
  const info = m[2] ?? '';
  const char = marker[0] as '`' | '~';
  // CommonMark: backtick fence info strings cannot contain backticks (prevents matching inline ```code```)
  if (char === '`' && info.includes('`')) return null;
  const language = info.trim().split(/\s+/)[0] || 'text';
  return { char, length: marker.length, language };
}

function isClosingFence(line: string, fenceChar: '`' | '~', fenceLen: number): boolean {
  const m = /^ {0,3}(`{3,}|~{3,})[ \t]*\r?$/.exec(line);
  if (!m) return false;
  const marker = m[1];
  return marker[0] === fenceChar && marker.length >= fenceLen;
}

// ---------------------------------------------------------------------------
// Reasoning / Thinking Tag Extraction (<think> / <thought>, fence- & code-safe)
// ---------------------------------------------------------------------------

const OPEN_THINKING_TAG_RE = /<(think|thought)(?:\s[^>]*)?>/iy;
const CLOSE_THINKING_TAG_RE: Record<'think' | 'thought', RegExp> = {
  think: /<\/think\s*>/iy,
  thought: /<\/thought\s*>/iy,
};

/**
 * Extracts `<think>...</think>` and `<thought>...</thought>` reasoning blocks
 * from raw or actively streaming LLM output while ignoring literal tags inside
 * fenced code blocks (CommonMark ```/~~~) and inline code spans.
 */
export function extractThinkingSegments(raw: string): ThinkingSegment[] {
  if (!raw) return [];

  // Fast path: no potential thinking tag at all
  if (!/<\/?think\b|<\/?thought\b/i.test(raw)) {
    return [{ type: 'answer', content: raw }];
  }

  const segments: ThinkingSegment[] = [];
  let mode: 'answer' | 'thinking' = 'answer';
  let activeTag: 'think' | 'thought' | null = null;
  let buf = '';

  // Track fenced code blocks & inline code spans while in 'answer' mode
  let inCodeFence = false;
  let fenceChar: '`' | '~' = '`';
  let fenceLen = 3;
  let inlineBacktickLen = 0;

  const pushBuf = (closed: boolean) => {
    if (!buf) return;
    if (mode === 'thinking') {
      segments.push({ type: 'thinking', content: buf.trim(), closed });
    } else if (buf.length > 0) {
      const prev = segments[segments.length - 1];
      if (prev && prev.type === 'answer') {
        prev.content += buf;
      } else {
        segments.push({ type: 'answer', content: buf });
      }
    }
    buf = '';
  };

  let i = 0;
  const len = raw.length;
  let atLineStart = true;

  while (i < len) {
    // Check CommonMark fences at start of line when outside thinking mode
    if (mode === 'answer' && atLineStart && inlineBacktickLen === 0) {
      const lineEndIdx = raw.indexOf('\n', i);
      const endOfLine = lineEndIdx === -1 ? len : lineEndIdx;
      const line = raw.slice(i, endOfLine);

      if (!inCodeFence) {
        const opened = matchOpeningFence(line);
        if (opened) {
          inCodeFence = true;
          fenceChar = opened.char;
          fenceLen = opened.length;
          buf += raw.slice(i, lineEndIdx === -1 ? len : lineEndIdx + 1);
          i = lineEndIdx === -1 ? len : lineEndIdx + 1;
          atLineStart = true;
          continue;
        }
      } else {
        if (isClosingFence(line, fenceChar, fenceLen)) {
          inCodeFence = false;
        }
        buf += raw.slice(i, lineEndIdx === -1 ? len : lineEndIdx + 1);
        i = lineEndIdx === -1 ? len : lineEndIdx + 1;
        atLineStart = true;
        continue;
      }
    }

    // Track inline code backtick spans when in answer mode outside code fences
    if (mode === 'answer' && !inCodeFence && raw[i] === '`') {
      let run = 0;
      while (i + run < len && raw[i + run] === '`') run += 1;
      buf += raw.slice(i, i + run);
      if (inlineBacktickLen === 0) {
        inlineBacktickLen = run;
      } else if (inlineBacktickLen === run) {
        inlineBacktickLen = 0;
      }
      i += run;
      atLineStart = false;
      continue;
    }

    // Reset unclosed inline code span across blank line boundary
    if (inlineBacktickLen > 0 && raw[i] === '\n' && i + 1 < len && raw[i + 1] === '\n') {
      inlineBacktickLen = 0;
    }

    // Check for opening <think> / <thought> tag when outside code
    if (mode === 'answer' && !inCodeFence && inlineBacktickLen === 0 && raw[i] === '<') {
      OPEN_THINKING_TAG_RE.lastIndex = i;
      const openMatch = OPEN_THINKING_TAG_RE.exec(raw);
      if (openMatch) {
        pushBuf(true);
        mode = 'thinking';
        activeTag = openMatch[1].toLowerCase() as 'think' | 'thought';
        i += openMatch[0].length;
        atLineStart = i < len && raw[i - 1] === '\n';
        continue;
      }
    }

    // Check for matching closing </think> / </thought> tag while in thinking mode
    if (mode === 'thinking' && activeTag && raw[i] === '<' && raw[i + 1] === '/') {
      const closeRe = CLOSE_THINKING_TAG_RE[activeTag];
      closeRe.lastIndex = i;
      const closeMatch = closeRe.exec(raw);
      if (closeMatch) {
        pushBuf(true);
        mode = 'answer';
        activeTag = null;
        i += closeMatch[0].length;
        // Consume up to two immediately trailing newlines after closing tag for clean layout
        if (raw[i] === '\r') i += 1;
        if (raw[i] === '\n') {
          i += 1;
          atLineStart = true;
        } else {
          atLineStart = false;
        }
        continue;
      }
    }

    const ch = raw[i];
    buf += ch;
    atLineStart = ch === '\n';
    i += 1;
  }

  // Flush trailing buffer
  if (mode === 'thinking') {
    // Emit even if empty while actively streaming right after `<think>`
    segments.push({ type: 'thinking', content: buf.trim(), closed: false });
  } else if (buf.length > 0) {
    pushBuf(true);
  }

  return segments.filter((seg) => (seg.type === 'thinking' ? true : seg.content.trim().length > 0));
}

/**
 * Removes `<think>...</think>` and `<thought>...</thought>` reasoning blocks
 * (including unclosed trailing blocks) while preserving literal tags inside code fences/spans.
 */
export function stripThinkingTags(raw: string): string {
  if (!raw) return '';
  if (!/<\/?think\b|<\/?thought\b/i.test(raw)) {
    return raw;
  }
  const segments = extractThinkingSegments(raw);
  return segments
    .filter((s): s is { type: 'answer'; content: string } => s.type === 'answer')
    .map((s) => s.content)
    .join('\n\n')
    .trim();
}

/**
 * Strips thinking blocks and common Markdown syntax for clean "Copy Plain Text"
 * output into Word, Telegram, or email clients.
 */
export function stripMarkdownToPlainText(raw: string): string {
  const withoutThinking = stripThinkingTags(raw);
  const segments = splitMarkdownSegments(withoutThinking);
  const parts: string[] = [];

  for (const seg of segments) {
    if (seg.type === 'code') {
      parts.push(seg.code);
      continue;
    }
    const plain = seg.content
      // Images: ![alt](url) -> alt
      .replace(/!\[([^\]]*)\]\([^)]+\)/g, '$1')
      // Links: [label](url) -> label (url)
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '$1 ($2)')
      // Headings: ### Title -> Title
      .replace(/^ {0,3}#{1,6}[ \t]+/gm, '')
      // Blockquotes: > quote -> quote
      .replace(/^ {0,3}>[ \t]?/gm, '')
      // Horizontal rules
      .replace(/^ {0,3}(?:[-*_][ \t]*){3,}$/gm, '')
      // Inline code backticks
      .replace(/(`+)(?!`)(.+?)(?<!`)\1(?!`)/g, '$2')
      // Bold/italic/strikethrough markers
      .replace(/(\*\*|__)(.*?)\1/g, '$2')
      .replace(/~~(.*?)~~/g, '$1')
      .replace(/(^|[\s(])\*([^*\n]+)\*(?=[\s).,!?:;]|$)/g, '$1$2')
      .replace(/(^|[\s(])_([^_\n]+)_(?=[\s).,!?:;]|$)/g, '$1$2')
      // Unescape common markdown escapes
      .replace(/\\([\\`*_{}[\]()#+\-.!$])/g, '$1');
    parts.push(plain);
  }

  return parts
    .join('\n\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/**
 * Incrementally partitions streaming Markdown into prose and fenced code blocks
 * using CommonMark rules (`~~~`, ` ``` `, 4+ backticks/tildes) so nested fences
 * (e.g. attached files containing code blocks) and unclosed fences render cleanly.
 */
export function splitMarkdownSegments(raw: string): MarkdownSegment[] {
  const segments: MarkdownSegment[] = [];
  const lines = raw.split('\n');
  let proseBuf: string[] = [];
  let inCode = false;
  let fenceChar: '`' | '~' = '`';
  let fenceLen = 3;
  let codeLang = '';
  let codeBuf: string[] = [];

  const flushProse = () => {
    if (proseBuf.length > 0) {
      const text = proseBuf.join('\n');
      if (text.trim().length > 0) {
        segments.push({ type: 'prose', content: text });
      }
      proseBuf = [];
    }
  };

  for (const line of lines) {
    if (!inCode) {
      const opened = matchOpeningFence(line);
      if (opened) {
        flushProse();
        inCode = true;
        fenceChar = opened.char;
        fenceLen = opened.length;
        codeLang = opened.language;
        codeBuf = [];
        continue;
      }
      proseBuf.push(line);
    } else {
      if (isClosingFence(line, fenceChar, fenceLen)) {
        segments.push({
          type: 'code',
          language: codeLang,
          code: codeBuf.join('\n'),
          closed: true,
        });
        inCode = false;
        codeLang = '';
        codeBuf = [];
        continue;
      }
      codeBuf.push(line);
    }
  }

  if (inCode) {
    segments.push({
      type: 'code',
      language: codeLang,
      code: codeBuf.join('\n'),
      closed: false,
    });
  } else {
    flushProse();
  }

  return segments;
}

const md = new MarkdownIt({
  html: false,
  linkify: true,
  breaks: true,
  typographer: false,
});

/** Read the first prose letters, skipping thinking blocks, isolated code, URLs and formulae. */
export function messageReadingDirection(source: string, fallback: 'rtl' | 'ltr'): 'rtl' | 'ltr' {
  const visible =
    stripThinkingTags(source) || source.replace(/<\/?(?:think|thought)\b[^>]*>/gi, '').trim();
  // Most streamed replies begin with ordinary words. Read that stable prefix
  // without parsing the growing reply once more on every token.
  const openingWord = /^ {0,3}(\p{L}[\p{L}\p{M}]*)(?:\s|$)/u.exec(visible);
  if (openingWord) return detectTextDirection(openingWord[1], fallback) ?? fallback;

  return firstProseDirection(md.parse(visible, {})) ?? fallback;
}

function firstProseDirection(tokens: ReturnType<typeof md.parse>, start = 0, parentLevel = -1) {
  for (let i = start; i < tokens.length; i++) {
    const block = tokens[i];
    if (block.level <= parentLevel) break;
    if (block.type !== 'inline' || !block.children) continue;
    let inAutoLink = false;
    for (const token of block.children) {
      if (token.type === 'link_open') inAutoLink = token.info === 'auto';
      if (token.type === 'link_close') inAutoLink = false;
      if (token.type !== 'text' || inAutoLink) continue;
      const text = token.content.replace(
        /@@FYBY_MATH_\d+@@|\$\$[\s\S]*?\$\$|\$(?!\s)[^$\n]+?(?<!\s)\$/g,
        '',
      );
      const direction = detectTextDirection(text, null);
      if (direction) return direction;
    }
  }
  return null;
}

// Enforce dir="auto" on prose & table cells so mixed Persian & English align naturally
for (const ruleName of ['paragraph_open', 'heading_open', 'list_item_open', 'th_open', 'td_open']) {
  const defaultRender =
    md.renderer.rules[ruleName] ||
    ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));
  md.renderer.rules[ruleName] = (tokens, idx, options, env, self) => {
    tokens[idx].attrSet('dir', 'auto');
    return defaultRender(tokens, idx, options, env, self);
  };
}

// The browser skips children with their own dir when resolving dir="auto".
// A quote contains such paragraphs, so give its binding their first prose direction.
md.renderer.rules.blockquote_open = (tokens, idx, options, _env, self) => {
  const direction = firstProseDirection(tokens, idx + 1, tokens[idx].level);
  if (direction) tokens[idx].attrSet('dir', direction);
  return self.renderToken(tokens, idx, options);
};

// Wrap tables in a horizontally scrollable container so wide tables never clip inside bubbles
const defaultTableOpen =
  md.renderer.rules.table_open ||
  ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));
const defaultTableClose =
  md.renderer.rules.table_close ||
  ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));

md.renderer.rules.table_open = (tokens, idx, options, env, self) =>
  `<div class="fyby-table-scroll overflow-x-auto">${defaultTableOpen(tokens, idx, options, env, self)}`;

md.renderer.rules.table_close = (tokens, idx, options, env, self) =>
  `${defaultTableClose(tokens, idx, options, env, self)}</div>`;

// Enforce strict LTR isolation on links (URLs) and inline code
const defaultLinkOpen =
  md.renderer.rules.link_open ||
  ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));
md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
  tokens[idx].attrSet('target', '_blank');
  tokens[idx].attrSet('rel', 'noopener noreferrer');
  tokens[idx].attrSet('dir', 'ltr');
  tokens[idx].attrJoin('class', 'bidi-ltr-isolate');
  return defaultLinkOpen(tokens, idx, options, env, self);
};

md.renderer.rules.code_inline = (tokens, idx) => {
  const escaped = md.utils.escapeHtml(tokens[idx].content);
  return `<code dir="ltr" class="bidi-ltr-isolate">${escaped}</code>`;
};

/**
 * Heuristic rejecting common currency amounts and shell variables mistakenly
 * matched by single-dollar `$...$` inline math (e.g. `$100-$200`, `$100/$200`, `$HOME/$USER`).
 */
function isLikelyCurrencyOrShellExpr(expr: string): boolean {
  const trimmed = expr.trim();
  if (!trimmed) return true;
  // Pure number or number with commas/decimals/currency suffixes (e.g. "100", "1,250.50", "50 USD")
  if (/^\d[\d,.\s]*(?:USD|EUR|GBP|IRR|تومان|ریال|دلار)?$/i.test(trimmed)) {
    return true;
  }
  // Range or ratio between currency amounts: "100 -", "100/", "100,"
  if (/^\d[\d,.]*\s*[-–—/,]\s*$/.test(trimmed)) {
    return true;
  }
  // Currency phrase like "100 to", "100 تا", "50 و"
  if (/^\d[\d,.]*\s+(?:to|and|or|تا|و|یا)\b/i.test(trimmed)) {
    return true;
  }
  // Shell path like "$HOME/$USER" -> expr is "HOME/"
  if (/^[A-Z_][A-Z0-9_]*\/$/i.test(trimmed)) {
    return true;
  }
  return false;
}

/**
 * Renders a prose segment with KaTeX math (`$$...$$`, `$...$`, `\[...\]`, `\(...\)`)
 * and bidi-safe sanitized HTML. Backed by a bounded 200-entry LRU cache so completed
 * paragraphs & equations never re-run markdown-it + KaTeX + DOMPurify on later frames.
 * Pass `{ cacheable: false }` on actively streaming tail blocks to prevent LRU thrashing.
 */
export function renderProseHtml(markdownProse: string, options?: RenderProseOptions): string {
  const cacheable = options?.cacheable ?? true;
  const singleDollarMath = options?.singleDollarMath ?? true;
  const cacheKey = singleDollarMath ? markdownProse : `\0noSingleDollar\0${markdownProse}`;

  if (cacheable) {
    const cached = proseHtmlCache.get(cacheKey);
    if (cached !== undefined) {
      return cached;
    }
  } else {
    const peeked = proseHtmlCache.peek(cacheKey);
    if (peeked !== undefined) {
      return peeked;
    }
  }

  const mathPlaceholders: string[] = [];

  const renderMath = (expr: string, displayMode: boolean): string => {
    try {
      const rendered = katex.renderToString(expr.trim(), {
        displayMode,
        throwOnError: false,
        strict: false,
      });
      const idx = mathPlaceholders.length;
      mathPlaceholders.push(`<span dir="ltr" class="bidi-ltr-isolate">${rendered}</span>`);
      return `@@FYBY_MATH_${idx}@@`;
    } catch {
      return expr;
    }
  };

  // Protect multi-backtick AND single-backtick inline code spans before math matching
  const codeSpans: string[] = [];
  let protectedText = markdownProse.replace(/(`+)(?!`)(.+?)(?<!`)\1(?!`)/gs, (match) => {
    const idx = codeSpans.length;
    codeSpans.push(match);
    return `@@FYBY_CODE_${idx}@@`;
  });

  // Display math: $$ ... $$ and \[ ... \]
  protectedText = protectedText.replace(/(?<!\\)\$\$([\s\S]+?)(?<!\\)\$\$/g, (_, expr: string) =>
    renderMath(expr, true),
  );
  protectedText = protectedText.replace(/\\\[([\s\S]+?)\\\]/g, (_, expr: string) =>
    renderMath(expr, true),
  );

  // Inline math: \(...\) — allows nested parentheses like \(f(x) = \sin(x)\)
  protectedText = protectedText.replace(/\\\((.+?)\\\)/g, (_, expr: string) =>
    renderMath(expr, false),
  );

  // Inline math: $...$ with strict currency & shell-variable guards
  if (singleDollarMath) {
    protectedText = protectedText.replace(
      /(?<![\\$A-Za-z0-9])\$(?!\s)([^$\n]+?)(?<!\s)\$(?![$A-Za-z0-9])/g,
      (fullMatch, expr: string) => {
        if (isLikelyCurrencyOrShellExpr(expr)) {
          return fullMatch;
        }
        return renderMath(expr, false);
      },
    );
  }

  // Unescape explicit \$ outside code spans so users can write literal currency cleanly
  protectedText = protectedText.replace(/\\\$/g, '$');

  // Restore inline code spans
  protectedText = protectedText.replace(
    /@@FYBY_CODE_(\d+)@@/g,
    (_, idx: string) => codeSpans[Number(idx)] ?? '',
  );

  let html = md.render(protectedText);

  // Restore rendered KaTeX math
  html = html.replace(
    /@@FYBY_MATH_(\d+)@@/g,
    (_, idx: string) => mathPlaceholders[Number(idx)] ?? '',
  );

  const sanitized = DOMPurify.sanitize(html, {
    ADD_ATTR: ['dir', 'target', 'rel', 'style', 'aria-hidden'],
    ADD_TAGS: [
      'math',
      'semantics',
      'mrow',
      'mi',
      'mo',
      'mn',
      'msup',
      'msub',
      'mfrac',
      'annotation',
    ],
  });

  if (cacheable) {
    proseHtmlCache.set(cacheKey, sanitized);
  }
  return sanitized;
}

// ---------------------------------------------------------------------------
// On-Demand Shiki Highlighter (Pure JS Engine, Zero WASM, Lazy Language Loads)
// ---------------------------------------------------------------------------

type ShikiLanguageInput = Parameters<HighlighterCore['loadLanguage']>[0];

let highlighterPromise: Promise<HighlighterCore> | null = null;
const inFlightLangLoads = new Map<string, Promise<boolean>>();

const LANG_ALIASES: Record<string, string> = {
  ts: 'typescript',
  js: 'javascript',
  rs: 'rust',
  py: 'python',
  sh: 'bash',
  shell: 'bash',
  zsh: 'bash',
  ps1: 'powershell',
  pwsh: 'powershell',
  yml: 'yaml',
  md: 'markdown',
  'c++': 'cpp',
  cxx: 'cpp',
  cc: 'cpp',
  golang: 'go',
  jsonc: 'json',
};

const LAZY_LANG_LOADERS: Record<string, () => ShikiLanguageInput> = {
  typescript: () => import('shiki/langs/typescript.mjs'),
  javascript: () => import('shiki/langs/javascript.mjs'),
  tsx: () => import('shiki/langs/tsx.mjs'),
  jsx: () => import('shiki/langs/jsx.mjs'),
  rust: () => import('shiki/langs/rust.mjs'),
  python: () => import('shiki/langs/python.mjs'),
  json: () => import('shiki/langs/json.mjs'),
  bash: () => import('shiki/langs/bash.mjs'),
  powershell: () => import('shiki/langs/powershell.mjs'),
  sql: () => import('shiki/langs/sql.mjs'),
  html: () => import('shiki/langs/html.mjs'),
  css: () => import('shiki/langs/css.mjs'),
  yaml: () => import('shiki/langs/yaml.mjs'),
  toml: () => import('shiki/langs/toml.mjs'),
  markdown: () => import('shiki/langs/markdown.mjs'),
  cpp: () => import('shiki/langs/cpp.mjs'),
  c: () => import('shiki/langs/c.mjs'),
  go: () => import('shiki/langs/go.mjs'),
};

export function normalizeCodeLang(raw: string): string {
  const lower = raw.trim().toLowerCase();
  return LANG_ALIASES[lower] ?? lower;
}

async function getHighlighter(): Promise<HighlighterCore> {
  if (!highlighterPromise) {
    highlighterPromise = createHighlighterCore({
      themes: [
        createCssVariablesTheme({
          name: 'fyby-carpet',
          variablePrefix: '--code-rug-',
          fontStyle: false,
        }),
        import('shiki/themes/github-dark-high-contrast.mjs'),
        import('shiki/themes/github-light-high-contrast.mjs'),
      ],
      langs: [],
      engine: createJavaScriptRegexEngine(),
    });
  }
  return highlighterPromise;
}

/**
 * Loads a Shiki language grammar lazily on first use, deduplicating concurrent
 * requests for the same language. Returns true if the grammar is ready.
 */
async function ensureLanguageLoaded(hl: HighlighterCore, lang: string): Promise<boolean> {
  if (!lang || lang === 'text' || lang === 'plaintext') return false;
  if (hl.getLoadedLanguages().includes(lang)) return true;

  const loader = LAZY_LANG_LOADERS[lang];
  if (!loader) return false;

  let pending = inFlightLangLoads.get(lang);
  if (!pending) {
    pending = hl
      .loadLanguage(loader())
      .then(() => true)
      .catch(() => false)
      .finally(() => {
        inFlightLangLoads.delete(lang);
      });
    inFlightLangLoads.set(lang, pending);
  }
  return pending;
}

export async function getLoadedHighlightLanguages(): Promise<string[]> {
  if (!highlighterPromise) return [];
  const hl = await highlighterPromise;
  return hl.getLoadedLanguages();
}

export async function highlightCodeWithShiki(
  code: string,
  rawLanguage: string,
  options?: HighlightCodeOptions,
): Promise<string> {
  const cacheable = options?.cacheable ?? true;
  const lang = normalizeCodeLang(rawLanguage);
  const cacheKey = `${lang}\0${code}`;

  if (cacheable) {
    const cached = codeHtmlCache.get(cacheKey);
    if (cached !== undefined) {
      return cached;
    }
  } else {
    const peeked = codeHtmlCache.peek(cacheKey);
    if (peeked !== undefined) {
      return peeked;
    }
  }

  try {
    const hl = await getHighlighter();
    const isLoaded = await ensureLanguageLoaded(hl, lang);
    const targetLang = isLoaded ? lang : 'text';
    const html = hl.codeToHtml(code, {
      lang: targetLang,
      themes: {
        dark: 'github-dark-high-contrast',
        light: 'github-light-high-contrast',
        plain: 'fyby-carpet',
      },
      defaultColor: 'dark',
    });
    if (cacheable) {
      codeHtmlCache.set(cacheKey, html);
    }
    return html;
  } catch {
    const escaped = code.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    return `<pre><code>${escaped}</code></pre>`;
  }
}

/** Convenience alias matching the shorter name */
export const highlightCode = highlightCodeWithShiki;
