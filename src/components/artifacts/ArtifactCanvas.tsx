import { useMemo, useRef } from 'react';

import {
  CheckIcon,
  CloseIcon,
  CopyIcon,
  PlayPreviewIcon,
} from '@/components/icons/PersianIcons';
import { useCopyText } from '@/components/chat/useCopyText';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { buildArtifactSrcDoc } from '@/lib/artifactRenderer';
import { isTauriRuntime } from '@/lib/tauri';
import { useArtifactStore } from '@/stores/artifactStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './ArtifactCanvas.css';

export function ArtifactCanvas() {
  const open = useArtifactStore((s) => s.open);
  const artifact = useArtifactStore((s) => s.artifact);
  const viewMode = useArtifactStore((s) => s.viewMode);
  const setViewMode = useArtifactStore((s) => s.setViewMode);
  const closeArtifact = useArtifactStore((s) => s.closeArtifact);

  const theme = useSettingsStore((s) => s.theme);
  const locale = useSettingsStore((s) => s.locale);
  const isEn = locale === 'en';
  const { copy, copied } = useCopyText();
  const iframeRef = useRef<HTMLIFrameElement>(null);

  const srcDoc = useMemo(() => {
    if (!artifact) return '';
    return buildArtifactSrcDoc(artifact.kind, artifact.code, { theme, locale });
  }, [artifact, theme, locale]);

  // In desktop Tauri WebView2/WKWebView, HTML artifacts use `data:text/html` so inline
  // `<script>` runs inside an opaque origin isolated from the parent `script-src 'self'` CSP,
  // while our injected `<meta>` CSP keeps it 100% air-gapped. SVG/Mermaid & browser preview use `srcDoc`.
  const useOpaqueHtmlDataUrl = artifact?.kind === 'html' && isTauriRuntime();
  const iframeSrc = useMemo(() => {
    if (!srcDoc || !useOpaqueHtmlDataUrl) return undefined;
    return `data:text/html;charset=utf-8,${encodeURIComponent(srcDoc)}`;
  }, [srcDoc, useOpaqueHtmlDataUrl]);

  if (!open || !artifact) return null;

  const handleDownload = () => {
    const ext =
      artifact.kind === 'svg'
        ? 'svg'
        : artifact.kind === 'mermaid'
          ? 'mmd'
          : 'html';
    const mime =
      artifact.kind === 'svg'
        ? 'image/svg+xml;charset=utf-8'
        : artifact.kind === 'mermaid'
          ? 'text/plain;charset=utf-8'
          : 'text/html;charset=utf-8';
    const content = artifact.kind === 'html' ? srcDoc : artifact.code;
    const blob = new Blob([content], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `fyby-artifact.${ext}`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  };

  const handlePrint = () => {
    try {
      iframeRef.current?.contentWindow?.print();
    } catch {
      // Sandboxed iframe print may be restricted in some browsers; fallback to download
      handleDownload();
    }
  };

  return (
    <aside
      data-artifact-canvas=""
      data-artifact-kind={artifact.kind}
      dir={isEn ? 'ltr' : 'rtl'}
      className="fyby-artifact-canvas wool-host relative"
      aria-label={isEn ? 'Live Artifact Preview' : 'پیش‌نمایش زنده آرتیفکت'}
    >
      <WoolSurface />
      <header className="fyby-artifact-header relative">
        <div className="flex min-w-0 items-center gap-2">
          <span className="fyby-artifact-badge">
            <PlayPreviewIcon size={12} />
            <span>{artifact.kind.toUpperCase()}</span>
          </span>
          <h3 className="truncate text-ui-13 font-semibold text-ink-primary">
            {artifact.title}
          </h3>
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <div className="fyby-artifact-tabs" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === 'preview'}
              data-active={viewMode === 'preview' ? 'true' : 'false'}
              onClick={() => setViewMode('preview')}
              className="fyby-artifact-tab"
            >
              {isEn ? 'Preview' : 'پیش‌نمایش'}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === 'code'}
              data-active={viewMode === 'code' ? 'true' : 'false'}
              onClick={() => setViewMode('code')}
              className="fyby-artifact-tab"
            >
              {isEn ? 'Code' : 'کد'}
            </button>
          </div>

          <button
            type="button"
            onClick={() => void copy(artifact.code)}
            className="fyby-artifact-action"
            title={isEn ? 'Copy source code' : 'کپی کد منبع'}
          >
            {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
            <span>{copied ? (isEn ? 'Copied' : 'کپی شد') : isEn ? 'Copy' : 'کپی'}</span>
          </button>

          <button
            type="button"
            onClick={handleDownload}
            className="fyby-artifact-action"
            title={isEn ? 'Download file' : 'دانلود فایل'}
          >
            <span>{isEn ? 'Export' : 'دانلود'}</span>
          </button>

          {viewMode === 'preview' && (
            <button
              type="button"
              onClick={handlePrint}
              className="fyby-artifact-action"
              title={isEn ? 'Print / PDF' : 'چاپ / PDF'}
            >
              <span>{isEn ? 'Print' : 'چاپ'}</span>
            </button>
          )}

          <button
            type="button"
            onClick={closeArtifact}
            className="fyby-artifact-close"
            title={isEn ? 'Close canvas (Esc)' : 'بستن پیش‌نمایش (Esc)'}
            aria-label={isEn ? 'Close artifact preview' : 'بستن پیش‌نمایش آرتیفکت'}
          >
            <CloseIcon size={14} />
          </button>
        </div>
      </header>

      <div className="fyby-artifact-body">
        {viewMode === 'preview' ? (
          <iframe
            ref={iframeRef}
            title={artifact.title}
            src={useOpaqueHtmlDataUrl ? iframeSrc : undefined}
            srcDoc={useOpaqueHtmlDataUrl ? undefined : srcDoc}
            sandbox="allow-scripts"
            className="fyby-artifact-iframe"
          />
        ) : (
          <pre dir="ltr" className="fyby-artifact-code bidi-ltr-isolate">
            <code>{artifact.code}</code>
          </pre>
        )}
      </div>

      <footer className="fyby-artifact-footer">
        <span>
          {isEn
            ? 'Sandboxed offline preview · Zero Tauri IPC or network access'
            : 'پیش‌نمایش ایزوله و آفلاین · بدون دسترسی به سیستم یا شبکه'}
        </span>
      </footer>
    </aside>
  );
}
