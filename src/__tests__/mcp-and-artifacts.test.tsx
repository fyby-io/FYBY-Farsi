import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ArtifactCanvas } from '@/components/artifacts/ArtifactCanvas';
import { McpApprovalBanner, McpToolsModal } from '@/components/mcp/McpToolsModal';
import {
  buildArtifactSrcDoc,
  detectArtifactKind,
  inferArtifactTitle,
  renderMermaidToSvg,
} from '@/lib/artifactRenderer';
import { useArtifactStore } from '@/stores/artifactStore';
import { useMcpStore } from '@/stores/mcpStore';
import { useSettingsStore } from '@/stores/settingsStore';

function mockDialogProto() {
  if (typeof HTMLDialogElement !== 'undefined') {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function showModal() {
        this.setAttribute('open', '');
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function close() {
        this.removeAttribute('open');
      };
    }
  }
}

describe('Phase 5: Interactive Artifacts Split Canvas & MCP Tool Client', () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    mockDialogProto();
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);
    useArtifactStore.setState({ open: false, artifact: null, viewMode: 'preview' });
    useSettingsStore.setState({ activeModal: null, locale: 'fa', theme: 'dark' });
    useMcpStore.setState({
      servers: [],
      runtimes: {},
      mcpEnabledInChat: false,
      pendingApprovals: [],
      toolLogsByConv: {},
    });
  });

  afterEach(() => {
    act(() => {
      root.unmount();
    });
    host.remove();
    vi.restoreAllMocks();
  });

  it('detects HTML, SVG, and Mermaid artifacts while ignoring plain code blocks', () => {
    expect(detectArtifactKind('html', '<div>سلام</div>')).toBe('html');
    expect(detectArtifactKind('svg', '<svg><circle r="5"/></svg>')).toBe('svg');
    expect(detectArtifactKind('html', '<svg viewBox="0 0 10 10"></svg>')).toBe('svg');
    expect(detectArtifactKind('mermaid', 'flowchart TD\nA-->B')).toBe('mermaid');
    expect(detectArtifactKind('python', 'print("hello")')).toBeNull();
    expect(detectArtifactKind('rust', 'fn main() {}')).toBeNull();
  });

  it('renders Mermaid flowcharts and sequence diagrams to offline zero-CDN SVG', () => {
    const flowSvg = renderMermaidToSvg(
      'flowchart LR\n  A[کاربر] -->|درخواست| B(فای بای)\n  B --> C{ابزار MCP}',
      false,
    );
    expect(flowSvg).toContain('<svg');
    expect(flowSvg).toContain('کاربر');
    expect(flowSvg).toContain('درخواست');
    expect(flowSvg).toContain('ابزار MCP');

    const seqSvg = renderMermaidToSvg(
      'sequenceDiagram\n  participant User\n  participant FYBY\n  User->>FYBY: سلام فارسی',
      true,
    );
    expect(seqSvg).toContain('<svg');
    expect(seqSvg).toContain('سلام فارسی');
    expect(seqSvg).not.toContain('cdn.jsdelivr.net');
  });

  it('opens ArtifactCanvas with strict sandbox="allow-scripts" (no allow-same-origin) and toggles Preview/Code', () => {
    const htmlCode = '<h1>کارت آزمون</h1><p>متن فارسی</p>';
    const title = inferArtifactTitle('html', htmlCode, 'fa');
    expect(title).toBe('کارت آزمون');

    const srcDoc = buildArtifactSrcDoc('html', htmlCode, { theme: 'dark', locale: 'fa' });
    expect(srcDoc).toContain('dir="rtl"');
    expect(srcDoc).toContain('کارت آزمون');
    expect(srcDoc).toContain("default-src 'none'");

    act(() => {
      useArtifactStore.getState().openArtifact({
        title,
        kind: 'html',
        language: 'html',
        code: htmlCode,
      });
      root.render(createElement(ArtifactCanvas));
    });

    const iframe = host.querySelector('iframe');
    expect(iframe).not.toBeNull();
    expect(iframe?.getAttribute('sandbox')).toBe('allow-scripts');
    expect(iframe?.getAttribute('srcdoc')).toContain("default-src 'none'");

    // Switch to Code tab
    const codeTab = Array.from(host.querySelectorAll('button[role="tab"]')).find((b) =>
      b.textContent?.includes('کد'),
    ) as HTMLButtonElement;
    expect(codeTab).toBeDefined();
    act(() => {
      codeTab.click();
    });
    expect(host.querySelector('iframe')).toBeNull();
    expect(host.querySelector('pre code')?.textContent).toContain('کارت آزمون');
  });

  it('imports Claude Desktop mcpServers JSON and handles explicit MCP tool approval card', async () => {
    act(() => {
      useSettingsStore.setState({ activeModal: 'mcp' });
      root.render(createElement(McpToolsModal));
    });

    // Switch to Import JSON tab
    const importTab = host.querySelector('#fyby-mcp-tabs-import') as HTMLButtonElement;
    expect(importTab).not.toBeNull();
    act(() => {
      importTab.click();
    });

    const sampleJson = JSON.stringify({
      mcpServers: {
        docs: { command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem'] },
      },
    });
    await act(async () => {
      const count = await useMcpStore.getState().importJson(sampleJson);
      expect(count).toBe(1);
    });
    expect(useMcpStore.getState().servers.some((s) => s.name === 'docs')).toBe(true);

    // Explicit Tool Approval Card appears and clears upon Deny / Approve
    act(() => {
      useMcpStore.getState().enqueueApproval({
        conversationId: 'conv-1',
        callId: 'call-42',
        serverId: 's1',
        serverName: 'docs',
        toolName: 'write_file',
        argumentsJson: '{"path":"notes.md"}',
      });
      root.render(createElement(McpApprovalBanner, { conversationId: 'conv-1' }));
    });

    const card = host.querySelector('[data-mcp-approval-card]');
    expect(card).not.toBeNull();
    expect(card?.textContent).toContain('write_file');

    const approveBtn = Array.from(host.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('تأیید و اجرا'),
    ) as HTMLButtonElement;
    expect(approveBtn).toBeDefined();
    await act(async () => {
      approveBtn.click();
    });
    expect(useMcpStore.getState().pendingApprovals).toHaveLength(0);
  });
});
