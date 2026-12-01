import geometry from '@/styles/geometry.css?inline';

export type ArtifactKind = 'html' | 'svg' | 'mermaid';

export interface ArtifactItem {
  id: string;
  title: string;
  kind: ArtifactKind;
  language: string;
  code: string;
}

const HTML_LANGS = new Set(['html', 'htm', 'xhtml']);
const SVG_LANGS = new Set(['svg', 'xml-svg']);
const MERMAID_LANGS = new Set(['mermaid', 'mmd']);

/**
 * Detects whether a fenced code block can be rendered live inside FYBY's
 * sandboxed Interactive Artifacts Split Canvas.
 */
export function detectArtifactKind(language: string, code: string): ArtifactKind | null {
  const lang = (language || '').trim().toLowerCase();
  const trimmed = code.trim();
  if (!trimmed) return null;

  if (MERMAID_LANGS.has(lang)) return 'mermaid';
  if (SVG_LANGS.has(lang)) return 'svg';
  if (HTML_LANGS.has(lang)) {
    if (trimmed.startsWith('<svg') && trimmed.endsWith('</svg>')) {
      return 'svg';
    }
    return 'html';
  }
  if (lang === 'xml' && trimmed.startsWith('<svg') && trimmed.includes('</svg>')) {
    return 'svg';
  }
  return null;
}

export function inferArtifactTitle(
  kind: ArtifactKind,
  code: string,
  locale: 'fa' | 'en',
): string {
  if (kind === 'html') {
    const titleMatch = code.match(/<title[^>]*>([^<]{1,80})<\/title>/i);
    if (titleMatch?.[1]?.trim()) return titleMatch[1].trim();
    const h1Match = code.match(/<h1[^>]*>([^<]{1,80})<\/h1>/i);
    if (h1Match?.[1]?.trim()) return h1Match[1].trim();
    return locale === 'fa' ? 'سند تعاملی HTML' : 'Interactive HTML';
  }
  if (kind === 'svg') {
    const titleMatch = code.match(/<title[^>]*>([^<]{1,80})<\/title>/i);
    if (titleMatch?.[1]?.trim()) return titleMatch[1].trim();
    return locale === 'fa' ? 'گرافیک برداری SVG' : 'Vector Graphic (SVG)';
  }
  const firstLine = code
    .split('\n')
    .map((l) => l.trim())
    .find((l) => l.length > 0 && !l.startsWith('%%'));
  if (firstLine?.toLowerCase().startsWith('sequencediagram')) {
    return locale === 'fa' ? 'نمودار توالی (Mermaid)' : 'Sequence Diagram (Mermaid)';
  }
  return locale === 'fa' ? 'نمودار جریان (Mermaid)' : 'Flowchart (Mermaid)';
}

function escapeXml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

interface FlowNode {
  id: string;
  label: string;
  shape: 'rect' | 'round' | 'diamond' | 'circle';
}

interface FlowEdge {
  from: string;
  to: string;
  label: string;
  dashed: boolean;
}

function parseNodeToken(rawToken: string): FlowNode {
  const token = rawToken.trim();
  const circleMatch = token.match(/^([A-Za-z0-9_.-]+)\s*\(\((.+)\)\)$/);
  if (circleMatch) {
    return {
      id: circleMatch[1],
      label: circleMatch[2].replace(/^["']|["']$/g, '').trim(),
      shape: 'circle',
    };
  }
  const diamondMatch = token.match(/^([A-Za-z0-9_.-]+)\s*\{(.+)\}$/);
  if (diamondMatch) {
    return {
      id: diamondMatch[1],
      label: diamondMatch[2].replace(/^["']|["']$/g, '').trim(),
      shape: 'diamond',
    };
  }
  const roundMatch = token.match(/^([A-Za-z0-9_.-]+)\s*\((.+)\)$/);
  if (roundMatch) {
    return {
      id: roundMatch[1],
      label: roundMatch[2].replace(/^["']|["']$/g, '').trim(),
      shape: 'round',
    };
  }
  const rectMatch = token.match(/^([A-Za-z0-9_.-]+)\s*\[(.+)\]$/);
  if (rectMatch) {
    return {
      id: rectMatch[1],
      label: rectMatch[2].replace(/^["']|["']$/g, '').trim(),
      shape: 'rect',
    };
  }
  const cleanId = token.replace(/[^A-Za-z0-9_.-]/g, '') || 'node';
  return { id: cleanId, label: token, shape: 'rect' };
}

/**
 * Pure-JS zero-CDN SVG renderer for Mermaid flowcharts & sequence diagrams so
 * FYBY stays 100% offline-first without fetching external JS bundles.
 */
export function renderMermaidToSvg(code: string, isLight: boolean): string {
  const lines = code
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !l.startsWith('%%'));

  const bg = isLight ? '#fbf6ec' : '#120e10';
  const nodeFill = isLight ? '#fffdf8' : '#1d1619';
  const nodeStroke = isLight ? '#8a5d2e' : '#e2bc72';
  const accentStroke = isLight ? '#186a76' : '#54c2d0';
  const textFill = isLight ? '#231618' : '#f7efe3';
  const mutedFill = isLight ? '#5f4b44' : '#c6b5a5';
  const edgeFill = isLight ? '#7a512a' : '#d5b26e';

  const header = (lines[0] || '').toLowerCase();

  // 1. Sequence diagram renderer
  if (header.startsWith('sequencediagram')) {
    const participants: string[] = [];
    const ensurePart = (name: string) => {
      const clean = name.trim();
      if (clean && !participants.includes(clean)) participants.push(clean);
    };
    const messages: Array<{ from: string; to: string; text: string; dashed: boolean }> = [];

    for (const line of lines.slice(1)) {
      const partMatch = line.match(/^(?:participant|actor)\s+([^\s]+)(?:\s+as\s+(.+))?$/i);
      if (partMatch) {
        ensurePart(partMatch[2]?.trim() || partMatch[1]);
        continue;
      }
      const msgMatch = line.match(/^([^:-]+?)\s*(--?>>|--?>|->>|->)\s*([^:]+?)\s*:\s*(.+)$/);
      if (msgMatch) {
        const from = msgMatch[1].trim();
        const to = msgMatch[3].trim();
        ensurePart(from);
        ensurePart(to);
        messages.push({
          from,
          to,
          text: msgMatch[4].trim(),
          dashed: msgMatch[2].startsWith('--'),
        });
      }
    }

    if (participants.length === 0) participants.push('User', 'FYBY');
    const colGap = 190;
    const padX = 80;
    const width = Math.max(460, padX * 2 + (participants.length - 1) * colGap + 120);
    const rowGap = 54;
    const height = Math.max(220, 120 + messages.length * rowGap + 50);

    const colX = new Map<string, number>();
    participants.forEach((p, idx) => colX.set(p, padX + 60 + idx * colGap));

    const partsSvg = participants
      .map((p) => {
        const x = colX.get(p) ?? 100;
        return `
          <line x1="${x}" y1="64" x2="${x}" y2="${height - 28}" stroke="${nodeStroke}" stroke-opacity="0.35" stroke-dasharray="5 5" stroke-width="1.5"/>
          <rect x="${x - 66}" y="20" width="132" height="40" rx="10" fill="${nodeFill}" stroke="${nodeStroke}" stroke-width="1.6"/>
          <text x="${x}" y="45" text-anchor="middle" fill="${textFill}" font-size="13" font-weight="600">${escapeXml(p)}</text>
        `;
      })
      .join('');

    const msgsSvg = messages
      .map((m, idx) => {
        const y = 104 + idx * rowGap;
        const x1 = colX.get(m.from) ?? 100;
        const x2 = colX.get(m.to) ?? 280;
        const midX = (x1 + x2) / 2;
        const dash = m.dashed ? 'stroke-dasharray="6 4"' : '';
        return `
          <line x1="${x1}" y1="${y}" x2="${x2}" y2="${y}" stroke="${accentStroke}" stroke-width="1.8" ${dash} marker-end="url(#fyby-arrow)"/>
          <rect x="${midX - Math.min(130, m.text.length * 4 + 14)}" y="${y - 24}" width="${Math.min(260, m.text.length * 8 + 28)}" height="20" rx="6" fill="${bg}"/>
          <text x="${midX}" y="${y - 10}" text-anchor="middle" fill="${textFill}" font-size="12">${escapeXml(m.text)}</text>
        `;
      })
      .join('');

    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="100%" style="max-width:${width}px;height:auto;display:block;margin:auto;font-family:Vazirmatn,system-ui,sans-serif;">
      <defs>
        <marker id="fyby-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
          <path d="M 0 1 L 10 5 L 0 9 z" fill="${accentStroke}" />
        </marker>
      </defs>
      <rect width="${width}" height="${height}" rx="14" fill="${bg}" />
      ${partsSvg}
      ${msgsSvg}
    </svg>`;
  }

  // 2. Flowchart / Graph renderer (`flowchart TD`, `graph LR`, etc.)
  const horizontal = /\b(?:lr|rl)\b/i.test(header);
  const nodes = new Map<string, FlowNode>();
  const edges: FlowEdge[] = [];

  const registerNode = (n: FlowNode) => {
    const prev = nodes.get(n.id);
    if (!prev || (prev.label === prev.id && n.label !== n.id)) {
      nodes.set(n.id, n);
    }
  };

  for (const line of lines.slice(1)) {
    if (/^(?:subgraph|end|style|classDef|class|linkStyle)\b/i.test(line)) continue;
    const edgeMatch = line.match(
      /^(.+?)\s*(-->|-.->|==>|--)\s*(?:\|([^|]+)\|\s*)?(.+)$/,
    );
    if (edgeMatch) {
      const from = parseNodeToken(edgeMatch[1]);
      const to = parseNodeToken(edgeMatch[4]);
      registerNode(from);
      registerNode(to);
      edges.push({
        from: from.id,
        to: to.id,
        label: (edgeMatch[3] || '').trim(),
        dashed: edgeMatch[2] === '-.->',
      });
    } else {
      const single = parseNodeToken(line);
      if (single.id && single.label) registerNode(single);
    }
  }

  const nodeList = Array.from(nodes.values());
  if (nodeList.length === 0) {
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 520 140" width="100%" style="max-width:520px;display:block;margin:auto;font-family:Vazirmatn,system-ui,sans-serif;">
      <rect width="520" height="140" rx="14" fill="${bg}" stroke="${nodeStroke}" stroke-opacity="0.4"/>
      <text x="260" y="74" text-anchor="middle" fill="${mutedFill}" font-size="13">${escapeXml(lines[0] || 'Mermaid Diagram')}</text>
    </svg>`;
  }

  // Topological level assignment (BFS from roots)
  const inDegree = new Map<string, number>();
  const adj = new Map<string, string[]>();
  for (const n of nodeList) {
    inDegree.set(n.id, 0);
    adj.set(n.id, []);
  }
  for (const e of edges) {
    adj.get(e.from)?.push(e.to);
    inDegree.set(e.to, (inDegree.get(e.to) ?? 0) + 1);
  }
  const level = new Map<string, number>();
  const queue = nodeList.filter((n) => (inDegree.get(n.id) ?? 0) === 0).map((n) => n.id);
  if (queue.length === 0) queue.push(nodeList[0].id);
  for (const r of queue) level.set(r, 0);

  let qi = 0;
  while (qi < queue.length) {
    const cur = queue[qi++];
    const curLvl = level.get(cur) ?? 0;
    for (const next of adj.get(cur) ?? []) {
      const nextLvl = curLvl + 1;
      if ((level.get(next) ?? -1) < nextLvl && nextLvl <= nodeList.length) {
        level.set(next, nextLvl);
        queue.push(next);
      }
    }
  }
  for (const n of nodeList) {
    if (!level.has(n.id)) level.set(n.id, 0);
  }

  const layers = new Map<number, FlowNode[]>();
  for (const n of nodeList) {
    const lv = level.get(n.id) ?? 0;
    const arr = layers.get(lv) ?? [];
    arr.push(n);
    layers.set(lv, arr);
  }

  const nodeW = 164;
  const nodeH = 50;
  const gapX = horizontal ? 90 : 48;
  const gapY = horizontal ? 44 : 74;
  const pad = 44;

  const layerKeys = Array.from(layers.keys()).sort((a, b) => a - b);
  const maxPerLayer = Math.max(...layerKeys.map((k) => layers.get(k)?.length ?? 1));

  const pos = new Map<string, { cx: number; cy: number }>();
  const totalWidth = horizontal
    ? pad * 2 + layerKeys.length * nodeW + Math.max(0, layerKeys.length - 1) * gapX
    : Math.max(420, pad * 2 + maxPerLayer * nodeW + Math.max(0, maxPerLayer - 1) * gapX);
  const totalHeight = horizontal
    ? Math.max(240, pad * 2 + maxPerLayer * nodeH + Math.max(0, maxPerLayer - 1) * gapY)
    : pad * 2 + layerKeys.length * nodeH + Math.max(0, layerKeys.length - 1) * gapY;

  layerKeys.forEach((lk, li) => {
    const group = layers.get(lk) ?? [];
    if (horizontal) {
      const cx = pad + nodeW / 2 + li * (nodeW + gapX);
      const groupSpan = group.length * nodeH + Math.max(0, group.length - 1) * gapY;
      const startY = (totalHeight - groupSpan) / 2 + nodeH / 2;
      group.forEach((n, gi) => {
        pos.set(n.id, { cx, cy: startY + gi * (nodeH + gapY) });
      });
    } else {
      const cy = pad + nodeH / 2 + li * (nodeH + gapY);
      const groupSpan = group.length * nodeW + Math.max(0, group.length - 1) * gapX;
      const startX = (totalWidth - groupSpan) / 2 + nodeW / 2;
      group.forEach((n, gi) => {
        pos.set(n.id, { cx: startX + gi * (nodeW + gapX), cy });
      });
    }
  });

  const edgesSvg = edges
    .map((e) => {
      const p1 = pos.get(e.from);
      const p2 = pos.get(e.to);
      if (!p1 || !p2) return '';
      const x1 = horizontal ? p1.cx + nodeW / 2 : p1.cx;
      const y1 = horizontal ? p1.cy : p1.cy + nodeH / 2;
      const x2 = horizontal ? p2.cx - nodeW / 2 - 4 : p2.cx;
      const y2 = horizontal ? p2.cy : p2.cy - nodeH / 2 - 4;
      const mx = (x1 + x2) / 2;
      const my = (y1 + y2) / 2;
      const dash = e.dashed ? 'stroke-dasharray="6 4"' : '';
      const pathD = horizontal
        ? `M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`
        : `M ${x1} ${y1} C ${x1} ${my}, ${x2} ${my}, ${x2} ${y2}`;
      const labelEl = e.label
        ? `<rect x="${mx - Math.min(80, e.label.length * 4 + 10)}" y="${my - 11}" width="${Math.min(160, e.label.length * 8 + 20)}" height="20" rx="6" fill="${bg}" stroke="${edgeFill}" stroke-opacity="0.35"/><text x="${mx}" y="${my + 3}" text-anchor="middle" fill="${mutedFill}" font-size="11">${escapeXml(e.label)}</text>`
        : '';
      return `<path d="${pathD}" fill="none" stroke="${edgeFill}" stroke-width="1.8" ${dash} marker-end="url(#fyby-flow-arrow)"/>${labelEl}`;
    })
    .join('');

  const nodesSvg = nodeList
    .map((n) => {
      const p = pos.get(n.id);
      if (!p) return '';
      const x = p.cx - nodeW / 2;
      const y = p.cy - nodeH / 2;
      const shapeEl =
        n.shape === 'diamond'
          ? `<polygon points="${p.cx},${y - 4} ${x + nodeW + 6},${p.cy} ${p.cx},${y + nodeH + 4} ${x - 6},${p.cy}" fill="${nodeFill}" stroke="${accentStroke}" stroke-width="1.8"/>`
          : n.shape === 'circle'
            ? `<ellipse cx="${p.cx}" cy="${p.cy}" rx="${nodeW / 2 - 6}" ry="${nodeH / 2 + 4}" fill="${nodeFill}" stroke="${accentStroke}" stroke-width="1.8"/>`
            : `<rect x="${x}" y="${y}" width="${nodeW}" height="${nodeH}" rx="${n.shape === 'round' ? 24 : 11}" fill="${nodeFill}" stroke="${nodeStroke}" stroke-width="1.7"/>`;
      const trimmedLabel = n.label.length > 26 ? `${n.label.slice(0, 25)}…` : n.label;
      return `${shapeEl}<text x="${p.cx}" y="${p.cy + 4}" text-anchor="middle" fill="${textFill}" font-size="12.5" font-weight="600">${escapeXml(trimmedLabel)}</text>`;
    })
    .join('');

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${totalWidth} ${totalHeight}" width="100%" style="max-width:${totalWidth}px;height:auto;display:block;margin:auto;font-family:Vazirmatn,system-ui,sans-serif;">
    <defs>
      <marker id="fyby-flow-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
        <path d="M 0 1 L 10 5 L 0 9 z" fill="${edgeFill}" />
      </marker>
    </defs>
    <rect width="${totalWidth}" height="${totalHeight}" rx="14" fill="${bg}" />
    ${edgesSvg}
    ${nodesSvg}
  </svg>`;
}

const ARTIFACT_OFFLINE_CSP_META =
  '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; script-src \'unsafe-inline\'; img-src data: blob:; font-src data:;">';

/**
 * Generates a strictly self-contained zero-network HTML document for `<iframe sandbox="allow-scripts">`.
 */
export function buildArtifactSrcDoc(
  kind: ArtifactKind,
  code: string,
  options: { theme: 'dark' | 'light' | 'plain'; locale: 'fa' | 'en' },
): string {
  const isLight = options.theme === 'light';
  const dir = options.locale === 'fa' ? 'rtl' : 'ltr';
  const colorScheme = isLight ? 'light' : 'dark';
  const pageBg = isLight ? '#fbf6ec' : options.theme === 'plain' ? '#121317' : '#120d0f';
  const textInk = isLight ? '#231618' : '#f7efe3';

  if (kind === 'mermaid') {
    const svg = renderMermaidToSvg(code, isLight);
    return `<!DOCTYPE html><html lang="${options.locale}" dir="${dir}"><head><meta charset="utf-8">${ARTIFACT_OFFLINE_CSP_META}<style>
      *{box-sizing:border-box}html{height:100%;color-scheme:${colorScheme}}body{margin:0;padding:18px;min-height:100%;background:${pageBg};color:${textInk};display:grid;place-items:center;font-family:Vazirmatn,Tahoma,system-ui,sans-serif}
    </style></head><body>${svg}</body></html>`;
  }

  if (kind === 'svg') {
    return `<!DOCTYPE html><html lang="${options.locale}" dir="${dir}"><head><meta charset="utf-8">${ARTIFACT_OFFLINE_CSP_META}<style>
      ${geometry}
      *{box-sizing:border-box}html{height:100%;color-scheme:${colorScheme}}body{margin:0;padding:20px;min-height:100%;background:${pageBg};color:${textInk};display:grid;place-items:center}
      svg{max-width:100%;max-height:calc(100vh - 40px);height:auto;border-radius:var(--fb-radius-card)}
    </style></head><body>${code}</body></html>`;
  }

  // HTML artifact: enforce air-gapped CSP even for full documents while keeping inline JS/CSS functional
  const trimmed = code.trim();
  if (/^<!doctype\s+html/i.test(trimmed) || /^<html[\s>]/i.test(trimmed)) {
    if (/http-equiv\s*=\s*["']content-security-policy["']/i.test(trimmed)) {
      return trimmed;
    }
    if (/<head[\s>]/i.test(trimmed)) {
      return trimmed.replace(/<head([^>]*)>/i, `<head$1>${ARTIFACT_OFFLINE_CSP_META}`);
    }
    return trimmed.replace(/<html([^>]*)>/i, `<html$1><head>${ARTIFACT_OFFLINE_CSP_META}</head>`);
  }
  return `<!DOCTYPE html><html lang="${options.locale}" dir="${dir}"><head><meta charset="utf-8">${ARTIFACT_OFFLINE_CSP_META}<style>
    *{box-sizing:border-box}html{height:100%;color-scheme:${colorScheme}}
    body{margin:0;padding:20px;min-height:100%;background:${pageBg};color:${textInk};font-family:Vazirmatn,Tahoma,system-ui,-apple-system,sans-serif;line-height:1.7}
    button,input,select{font-family:inherit}
  </style></head><body>${trimmed}</body></html>`;
}
