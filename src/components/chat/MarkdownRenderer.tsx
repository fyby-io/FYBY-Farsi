import { memo, useEffect, useMemo, useRef, useState } from 'react';

import { CheckIcon, ChevronIcon, CopyIcon, PlayPreviewIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { detectArtifactKind, inferArtifactTitle } from '@/lib/artifactRenderer';
import { getDict } from '@/lib/i18n';
import {
  extractThinkingSegments,
  highlightCodeWithShiki,
  renderProseHtml,
  splitMarkdownSegments,
} from '@/lib/markdown';
import { formatDigits } from '@/lib/persian';
import { useArtifactStore } from '@/stores/artifactStore';
import { useSettingsStore } from '@/stores/settingsStore';

import { useCopyText } from './useCopyText';

const STREAMING_SHIKI_THROTTLE_MS = 300;
const STREAMING_SHIKI_MAX_LINES = 200;

interface ProseSegmentProps {
  content: string;
  cacheable: boolean;
  singleDollarMath: boolean;
}

/**
 * Memoized prose segment so completed paragraphs/blocks above an actively
 * streaming tail never re-render, re-parse, or re-sanitize during token frames.
 * Active streaming tail passes `cacheable: false` to prevent LRU cache thrashing.
 */
const ProseSegment = memo(function ProseSegment({
  content,
  cacheable,
  singleDollarMath,
}: ProseSegmentProps) {
  const html = useMemo(
    () => renderProseHtml(content, { cacheable, singleDollarMath }),
    [content, cacheable, singleDollarMath],
  );
  // biome-ignore lint/security/noDangerouslySetInnerHtml: HTML is sanitized by DOMPurify inside renderProseHtml
  return <div dir="auto" dangerouslySetInnerHTML={{ __html: html }} />;
});

interface ThinkingBlockProps {
  content: string;
  closed: boolean;
  isStreaming: boolean;
}

const ThinkingBlock = memo(function ThinkingBlock({
  content,
  closed,
  isStreaming,
}: ThinkingBlockProps) {
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const dict = getDict(locale);
  const isRtl = locale === 'fa';
  const activelyThinking = !closed && isStreaming;

  // Open while actively streaming thoughts; default collapsed once finished unless user manually toggled
  const [open, setOpen] = useState<boolean>(activelyThinking);
  const userToggledRef = useRef(false);
  const { copy, copied } = useCopyText();

  useEffect(() => {
    if (userToggledRef.current) return;
    setOpen(activelyThinking);
  }, [activelyThinking]);

  const wordCount = useMemo(() => {
    const trimmed = content.trim();
    if (!trimmed) return 0;
    return trimmed.split(/\s+/).length;
  }, [content]);

  return (
    <div
      data-thinking-block=""
      data-thinking-closed={closed ? 'true' : 'false'}
      dir={isRtl ? 'rtl' : 'ltr'}
      className="fyby-thinking-block wool-host"
    >
      <WoolSurface />
      <details
        open={open}
        onToggle={(e) => {
          const nextOpen = (e.currentTarget as HTMLDetailsElement).open;
          if (nextOpen !== open) {
            userToggledRef.current = true;
            setOpen(nextOpen);
          }
        }}
        className="relative"
      >
        <summary dir={isRtl ? 'rtl' : 'ltr'} className="fyby-thinking-summary justify-between">
          <span className="flex min-w-0 items-center gap-2">
            {activelyThinking ? (
              <span
                className="fb-stream-dot h-2 w-2 shrink-0 rounded-full bg-turquoise-bright shadow-[0_0_8px_var(--fb-turquoise-bright)]"
                aria-hidden="true"
              />
            ) : (
              <ChevronIcon
                size={13}
                direction={isRtl ? 'prev' : 'next'}
                className={`shrink-0 transition-transform duration-150 ${
                  open ? (isRtl ? '-rotate-90' : 'rotate-90') : ''
                }`}
              />
            )}
            <span className="truncate">
              {activelyThinking ? dict.thinkingLive : dict.thinkingLabel}
            </span>
            {wordCount > 0 && (
              <span className="fyby-tabular-nums rounded-full border border-border-subtle bg-surface/65 px-2 py-0.2 text-ui-10 font-medium text-ink-muted">
                {formatDigits(wordCount, numerals)} {isRtl ? 'واژه' : 'words'}
              </span>
            )}
          </span>

          {content.trim().length > 0 && closed && (
            <button
              type="button"
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                void copy(content);
              }}
              className="fyby-ghost-btn inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-ui-10-5 font-medium text-ink-muted hover:text-ink-primary"
              title={copied ? dict.copied : dict.copy}
              aria-label={copied ? dict.copied : dict.copy}
            >
              {copied ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
              <span>{copied ? dict.copied : dict.copy}</span>
            </button>
          )}
        </summary>

        <div dir="auto" className="fyby-thinking-content bidi-auto">
          {content || (isRtl ? 'در حال تحلیل مسئله…' : 'Analyzing…')}
        </div>
      </details>
    </div>
  );
});

const LINK_REF_DEF_RE = /^\s*\[[^\]]+\]:\s/m;
const STRUCTURED_CONTINUATION_RE = /^\s*(?:[-*+]|\d+[.)]|>|\|)|^(?: {2,}|\t)/;
const HAS_STRUCTURED_LINE_RE = /^\s*(?:[-*+]|\d+[.)]|>|\|)|^(?: {2,}|\t)/m;

/**
 * Splits a prose segment into stable paragraph blocks separated by blank lines
 * while keeping lists, blockquotes, tables, display math (`$$` / `\[`), and
 * link-reference documents intact so Markdown semantics are 100% preserved.
 */
export function splitStableProseBlocks(prose: string): string[] {
  if (!prose.includes('\n\n')) return [prose];
  if (LINK_REF_DEF_RE.test(prose)) return [prose];

  const rawChunks = prose.split(/\n{2,}/);
  if (rawChunks.length <= 1) return [prose];

  const blocks: string[] = [];
  let inDisplayDollarMath = false;
  let inDisplayBracketMath = false;
  let prevChunkWasStructured = false;

  for (const chunk of rawChunks) {
    if (!chunk.trim()) continue;

    const prevBlock = blocks.length > 0 ? blocks[blocks.length - 1] : null;
    const mergedViaMath = inDisplayDollarMath || inDisplayBracketMath;
    const chunkStartsStructured = STRUCTURED_CONTINUATION_RE.test(chunk);
    const mustMergeWithPrev =
      prevBlock !== null && (mergedViaMath || (prevChunkWasStructured && chunkStartsStructured));

    if (mustMergeWithPrev) {
      blocks[blocks.length - 1] = `${prevBlock}\n\n${chunk}`;
    } else {
      blocks.push(chunk);
    }

    const chunkHasStructured = chunkStartsStructured || HAS_STRUCTURED_LINE_RE.test(chunk);
    prevChunkWasStructured = mergedViaMath
      ? prevChunkWasStructured || chunkHasStructured
      : chunkHasStructured;

    // Track unclosed display math delimiters across blank lines
    const dollarMatches = chunk.match(/\$\$/g);
    if (dollarMatches && dollarMatches.length % 2 === 1) {
      inDisplayDollarMath = !inDisplayDollarMath;
    }
    const openBrackets = (chunk.match(/\\\[/g) ?? []).length;
    const closeBrackets = (chunk.match(/\\\]/g) ?? []).length;
    if (openBrackets > closeBrackets) {
      inDisplayBracketMath = true;
    } else if (closeBrackets >= openBrackets && inDisplayBracketMath) {
      inDisplayBracketMath = false;
    }
  }

  return blocks.length > 0 ? blocks : [prose];
}

interface CodeBlockProps {
  code: string;
  language: string;
  closed: boolean;
}

const CodeBlock = memo(function CodeBlock({ code, language, closed }: CodeBlockProps) {
  const locale = useSettingsStore((s) => s.locale);
  const dict = getDict(locale);
  const [highlightedHtml, setHighlightedHtml] = useState<string | null>(null);
  const { copy, copied } = useCopyText();

  const lineCount = useMemo(() => {
    if (!code) return 0;
    let count = 1;
    for (let i = 0; i < code.length; i += 1) {
      if (code.charCodeAt(i) === 10) count += 1;
    }
    return count;
  }, [code]);

  // Skip Shiki on huge (>200-line) unclosed streaming blocks to keep UI at 60fps; highlight once closed
  const skipStreamingShiki = !closed && lineCount > STREAMING_SHIKI_MAX_LINES;

  useEffect(() => {
    if (skipStreamingShiki) {
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(
      () => {
        void highlightCodeWithShiki(code, language, { cacheable: closed }).then((html) => {
          if (!cancelled) setHighlightedHtml(html);
        });
      },
      closed ? 0 : STREAMING_SHIKI_THROTTLE_MS,
    );
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [code, language, closed, skipStreamingShiki]);

  const artifactKind = useMemo(() => detectArtifactKind(language, code), [language, code]);

  return (
    <div className="fyby-code-card" dir="ltr">
      {/* Inlaid Metallic Obsidian Header Bar (matches dark carpet, cream carpet & plain dark) */}
      <div className="fyby-code-card-header">
        <div className="flex items-center gap-2.5">
          <span className="inline-flex items-center gap-1.5 rounded-md border border-gold/30 bg-inset-well/85 px-2 py-0.5 font-mono text-ui-10-5 font-semibold uppercase tracking-wider text-gold-bright">
            {!closed && (
              <span
                className="fb-stream-dot h-1.5 w-1.5 rounded-full bg-turquoise-bright"
                aria-hidden="true"
              />
            )}
            <span>{language || 'text'}</span>
          </span>
        </div>

        <div className="flex items-center gap-1.5">
          {artifactKind && (
            <button
              type="button"
              data-artifact-preview-btn=""
              onClick={() => {
                useArtifactStore.getState().openArtifact({
                  title: inferArtifactTitle(artifactKind, code, locale),
                  kind: artifactKind,
                  language: language || artifactKind,
                  code,
                });
              }}
              dir={locale === 'fa' ? 'rtl' : 'ltr'}
              className="inline-flex items-center gap-1.5 rounded-lg border border-turquoise-bright/45 bg-turquoise/30 px-2.5 py-1 text-ui-11 font-semibold text-turquoise-bright transition-colors duration-150 hover:border-turquoise-bright/80 hover:bg-turquoise/55 hover:text-ink-primary active:scale-[0.97]"
              title={
                locale === 'fa'
                  ? 'باز کردن پیش‌نمایش زنده در پنل کناری'
                  : 'Open live preview in side canvas'
              }
            >
              <PlayPreviewIcon size={13} />
              <span>{locale === 'fa' ? 'پیش‌نمایش زنده' : 'Live Preview'}</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => void copy(code)}
            dir={locale === 'fa' ? 'rtl' : 'ltr'}
            className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-ui-11 font-medium transition-colors duration-150 active:scale-[0.97] ${
              copied
                ? 'border-turquoise-bright/50 bg-turquoise/35 text-turquoise-bright'
                : 'border-gold/25 bg-inset-well/80 text-ink-secondary hover:border-gold/50 hover:bg-surface-hover hover:text-ink-primary'
            }`}
            aria-label={copied ? dict.copied : dict.copy}
          >
            {copied ? (
              <>
                <CheckIcon size={14} />
                <span>{dict.copied}</span>
              </>
            ) : (
              <>
                <CopyIcon size={14} />
                <span>{dict.copy}</span>
              </>
            )}
          </button>
        </div>
      </div>

      {highlightedHtml && !skipStreamingShiki ? (
        <div
          dir="ltr"
          style={{ direction: 'ltr', textAlign: 'left', unicodeBidi: 'isolate' }}
          className="bidi-ltr-isolate"
          // biome-ignore lint/security/noDangerouslySetInnerHtml: HTML is generated from escaped code by Shiki
          dangerouslySetInnerHTML={{ __html: highlightedHtml }}
        />
      ) : (
        <pre
          dir="ltr"
          style={{ direction: 'ltr', textAlign: 'left', unicodeBidi: 'isolate' }}
          className="bidi-ltr-isolate text-ink-primary"
        >
          <code dir="ltr" style={{ direction: 'ltr', unicodeBidi: 'embed' }}>
            {code}
          </code>
        </pre>
      )}
    </div>
  );
});

type RenderUnit =
  | { kind: 'thinking'; key: string; content: string; closed: boolean }
  | { kind: 'prose'; key: string; content: string }
  | {
      kind: 'code';
      key: string;
      code: string;
      language: string;
      closed: boolean;
    };

interface MarkdownRendererProps {
  content: string;
  isStreaming?: boolean;
}

export const MarkdownRenderer = memo(function MarkdownRenderer({
  content,
  isStreaming = false,
}: MarkdownRendererProps) {
  const singleDollarMath = useSettingsStore((s) => s.singleDollarMath);

  const units = useMemo<RenderUnit[]>(() => {
    const thinkingAndAnswer = extractThinkingSegments(content);
    const out: RenderUnit[] = [];

    thinkingAndAnswer.forEach((part, partIdx) => {
      if (part.type === 'thinking') {
        out.push({
          kind: 'thinking',
          key: `think-${partIdx}`,
          content: part.content,
          closed: part.closed,
        });
        return;
      }

      const segments = splitMarkdownSegments(part.content);
      segments.forEach((seg, segIdx) => {
        if (seg.type === 'code') {
          out.push({
            kind: 'code',
            key: `code-${partIdx}-${segIdx}`,
            code: seg.code,
            language: seg.language,
            closed: seg.closed,
          });
        } else {
          const blocks = splitStableProseBlocks(seg.content);
          blocks.forEach((block, blockIdx) => {
            out.push({
              kind: 'prose',
              key: `prose-${partIdx}-${segIdx}-${blockIdx}`,
              content: block,
            });
          });
        }
      });
    });

    return out;
  }, [content]);

  const lastUnitIndex = units.length - 1;

  return (
    <div className="fyby-prose">
      {units.map((unit, idx) => {
        const isStreamingTail = isStreaming && idx === lastUnitIndex;
        if (unit.kind === 'thinking') {
          return (
            <ThinkingBlock
              key={unit.key}
              content={unit.content}
              closed={unit.closed}
              isStreaming={isStreaming}
            />
          );
        }
        if (unit.kind === 'code') {
          return (
            <CodeBlock
              key={unit.key}
              code={unit.code}
              language={unit.language}
              closed={unit.closed}
            />
          );
        }
        return (
          <ProseSegment
            key={unit.key}
            content={unit.content}
            cacheable={!isStreamingTail}
            singleDollarMath={singleDollarMath}
          />
        );
      })}
      {isStreaming && (
        <span
          className="fb-stream-dot ms-1 inline-block h-2.5 w-2.5 rounded-full bg-turquoise-bright align-middle"
          aria-hidden="true"
        />
      )}
    </div>
  );
});
