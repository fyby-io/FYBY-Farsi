import { Component, type ErrorInfo, type ReactNode } from 'react';

interface ErrorBoundaryProps {
  children: ReactNode;
}

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
  componentStack: string;
  copied: boolean;
  detailsOpen: boolean;
}

function detectSafeLocale(): 'fa' | 'en' {
  try {
    if (typeof document !== 'undefined' && document.documentElement.lang === 'en') {
      return 'en';
    }
    if (typeof localStorage !== 'undefined') {
      const stored = localStorage.getItem('fyby:locale');
      if (stored && JSON.parse(stored) === 'en') {
        return 'en';
      }
    }
  } catch {
    // Default to Farsi on read error
  }
  return 'fa';
}

function clearUiLocalStorageKeys(): void {
  if (typeof localStorage === 'undefined') return;
  try {
    const keysToRemove: string[] = [];
    for (let i = 0; i < localStorage.length; i += 1) {
      const k = localStorage.key(i);
      if (k && k.startsWith('fyby:')) {
        keysToRemove.push(k);
      }
    }
    for (const key of keysToRemove) {
      localStorage.removeItem(key);
    }
  } catch {
    // ignore
  }
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  override state: ErrorBoundaryState = {
    hasError: false,
    error: null,
    componentStack: '',
    copied: false,
    detailsOpen: false,
  };

  static getDerivedStateFromError(error: Error): Partial<ErrorBoundaryState> {
    return {
      hasError: true,
      error,
    };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    this.setState({
      componentStack: info.componentStack ?? '',
    });
    if (typeof console !== 'undefined' && typeof console.error === 'function') {
      console.error('[FYBY ErrorBoundary]', error, info.componentStack);
    }
  }

  private handleReload = () => {
    if (typeof window !== 'undefined') {
      window.location.reload();
    }
  };

  private handleResetBoundary = () => {
    this.setState({
      hasError: false,
      error: null,
      componentStack: '',
      copied: false,
      detailsOpen: false,
    });
  };

  private handleResetUiPrefs = () => {
    clearUiLocalStorageKeys();
    if (typeof window !== 'undefined') {
      window.location.reload();
    }
  };

  private handleCopyDetails = async () => {
    const { error, componentStack } = this.state;
    const report = [
      'FYBY UI Crash Report',
      `Time: ${new Date().toISOString()}`,
      `Error: ${error?.name ?? 'Error'}: ${error?.message ?? 'Unknown error'}`,
      error?.stack ? `\nStack:\n${error.stack}` : '',
      componentStack ? `\nComponent Stack:${componentStack}` : '',
    ]
      .filter(Boolean)
      .join('\n');

    try {
      await navigator.clipboard.writeText(report);
      this.setState({ copied: true });
      setTimeout(() => {
        this.setState({ copied: false });
      }, 2200);
    } catch {
      // Clipboard may be unavailable
    }
  };

  override render(): ReactNode {
    if (!this.state.hasError) {
      return this.props.children;
    }

    const locale = detectSafeLocale();
    const isEn = locale === 'en';
    const { error, componentStack, copied, detailsOpen } = this.state;

    return (
      <div
        dir={isEn ? 'ltr' : 'rtl'}
        role="alert"
        className="flex min-h-dvh w-full items-center justify-center bg-canvas-deep p-6 text-ink-primary"
      >
        <div className="fyby-modal-shell flex w-full max-w-xl flex-col overflow-hidden rounded-3xl">
          <div className="fyby-velvet-band px-6 py-5">
            <h1 className="fyby-gilded-text text-lg font-extrabold">
              {isEn
                ? 'FYBY Encountered an Unexpected UI Error'
                : 'خطای غیرمنتظره در رابط کاربری فای بای'}
            </h1>
            <p className="mt-1.5 text-xs leading-6 text-ink-secondary">
              {isEn
                ? 'Your local SQLite conversations and downloaded GGUF models are safe. Reload the interface or copy the error details below.'
                : 'گفت‌وگوهای محلی SQLite و مدل‌های دانلودشده شما کاملاً امن هستند. می‌توانید برنامه را دوباره بارگذاری کنید یا جزئیات خطا را کپی نمایید.'}
            </p>
          </div>

          <div className="space-y-4 px-6 py-5 text-xs">
            <div className="fyby-inset-well rounded-xl p-3.5">
              <div className="text-ui-11 font-semibold text-gold">
                {isEn ? 'Error Summary' : 'خلاصه خطا'}
              </div>
              <p
                dir="ltr"
                className="bidi-ltr-isolate mt-1 break-words font-mono text-ui-11 text-ink-primary"
              >
                {error?.message || (isEn ? 'Unknown render error' : 'خطای ناشناخته در رندر')}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2.5">
              <button
                type="button"
                onClick={this.handleReload}
                className="fyby-velvet-btn rounded-xl px-4 py-2 text-xs font-semibold"
              >
                {isEn ? 'Reload App' : 'بارگذاری مجدد برنامه'}
              </button>

              <button
                type="button"
                onClick={this.handleResetBoundary}
                className="fyby-teal-btn rounded-xl px-4 py-2 text-xs font-semibold"
              >
                {isEn ? 'Try Recovering View' : 'تلاش مجدد بدون ریفرش'}
              </button>

              <button
                type="button"
                onClick={() => void this.handleCopyDetails()}
                className="fyby-ghost-btn rounded-xl border border-border-subtle px-3.5 py-2 text-xs font-semibold text-ink-primary"
              >
                {copied
                  ? isEn
                    ? 'Copied!'
                    : 'کپی شد!'
                  : isEn
                    ? 'Copy Error Details'
                    : 'کپی جزئیات خطا'}
              </button>

              <button
                type="button"
                onClick={this.handleResetUiPrefs}
                className="fyby-ghost-btn rounded-xl border border-ruby-bright/55 px-3.5 py-2 text-xs font-medium text-ink-secondary hover:bg-ruby-soft hover:text-ink-primary"
              >
                {isEn ? 'Reset UI State' : 'بازنشانی حالت رابط کاربری'}
              </button>
            </div>

            <div>
              <button
                type="button"
                aria-expanded={detailsOpen}
                onClick={() => this.setState((s) => ({ detailsOpen: !s.detailsOpen }))}
                className="text-ui-11 font-semibold text-gold underline-offset-4 hover:underline"
              >
                {detailsOpen
                  ? isEn
                    ? 'Hide technical details'
                    : 'پنهان‌کردن جزئیات فنی'
                  : isEn
                    ? 'Show technical details'
                    : 'نمایش جزئیات فنی'}
              </button>

              {detailsOpen && (
                <pre
                  dir="ltr"
                  className="fyby-inset-well bidi-ltr-isolate mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-xl p-3 font-mono text-ui-10-5 leading-5 text-ink-secondary"
                >
                  {[error?.stack, componentStack].filter(Boolean).join('\n')}
                </pre>
              )}
            </div>
          </div>
        </div>
      </div>
    );
  }
}
