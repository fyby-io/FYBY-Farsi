import { create } from 'zustand';

import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type {
  McpServerConfig,
  McpServerRuntimeState,
  McpToolSpec,
} from '@/lib/types';

import { notify, notifyErrorPayload } from './notificationStore';
import { useSettingsStore } from './settingsStore';

export interface PendingToolApproval {
  conversationId: string;
  callId: string;
  serverId: string;
  serverName: string;
  toolName: string;
  argumentsJson: string;
  createdAt: number;
}

export interface ToolCallLogEntry {
  callId: string;
  conversationId: string;
  serverName: string;
  toolName: string;
  approved: boolean;
  isError: boolean;
  output: string;
  timestamp: number;
}

const PREVIEW_MCP_SERVERS: McpServerConfig[] = [
  {
    id: 'preview-mcp-fs',
    name: 'Local Workspace (Preview)',
    transport: 'stdio',
    command: 'npx',
    args: ['-y', '@modelcontextprotocol/server-filesystem', '~/Documents'],
    env: {},
    url: null,
    headers: {},
    enabled: true,
    autoApproveReadOnly: false,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
  },
];

const PREVIEW_MCP_TOOLS: McpToolSpec[] = [
  {
    serverId: 'preview-mcp-fs',
    serverName: 'Local Workspace (Preview)',
    name: 'read_text_file',
    qualifiedName: 'local_workspace_preview__read_text_file',
    description: 'Read a UTF-8 file from the allowed local directory.',
    inputSchema: { type: 'object', properties: { path: { type: 'string' } } },
    readOnlyHint: true,
  },
  {
    serverId: 'preview-mcp-fs',
    serverName: 'Local Workspace (Preview)',
    name: 'list_directory',
    qualifiedName: 'local_workspace_preview__list_directory',
    description: 'List files and folders inside an allowed workspace directory.',
    inputSchema: { type: 'object', properties: { path: { type: 'string' } } },
    readOnlyHint: true,
  },
];

interface McpState {
  servers: McpServerConfig[];
  runtimes: Record<string, McpServerRuntimeState>;
  mcpEnabledInChat: boolean;
  busyServerIds: Record<string, boolean>;
  loading: boolean;
  pendingApprovals: PendingToolApproval[];
  toolLogsByConv: Record<string, ToolCallLogEntry[]>;

  hydrate: () => Promise<void>;
  setMcpEnabledInChat: (enabled: boolean) => void;
  saveServer: (payload: {
    id?: string | null;
    name: string;
    transport: 'stdio' | 'http';
    command?: string | null;
    args?: string[];
    env?: Record<string, string>;
    url?: string | null;
    headers?: Record<string, string>;
    enabled?: boolean;
    autoApproveReadOnly?: boolean;
  }) => Promise<McpServerConfig | null>;
  deleteServer: (id: string) => Promise<void>;
  importJson: (rawJson: string) => Promise<number>;
  connectServer: (serverId: string) => Promise<boolean>;
  disconnectServer: (serverId: string) => Promise<void>;
  enqueueApproval: (approval: Omit<PendingToolApproval, 'createdAt'>) => void;
  respondApproval: (callId: string, approved: boolean) => Promise<void>;
  clearApprovalsForConversation: (conversationId: string) => void;
  recordToolResult: (entry: Omit<ToolCallLogEntry, 'timestamp'>) => void;
  connectedToolsCount: () => number;
}

export const useMcpStore = create<McpState>((set, get) => ({
  servers: [],
  runtimes: {},
  mcpEnabledInChat: false,
  busyServerIds: {},
  loading: false,
  pendingApprovals: [],
  toolLogsByConv: {},

  hydrate: async () => {
    set({ loading: true });
    if (!isTauriRuntime()) {
      set({
        loading: false,
        servers: PREVIEW_MCP_SERVERS,
        runtimes: {
          'preview-mcp-fs': {
            serverId: 'preview-mcp-fs',
            connected: true,
            tools: PREVIEW_MCP_TOOLS,
            lastError: null,
          },
        },
      });
      return;
    }
    try {
      const [servers, runtimeList] = await api.listMcpServers();
      const runtimes: Record<string, McpServerRuntimeState> = {};
      for (const rt of runtimeList) {
        runtimes[rt.serverId] = rt;
      }
      set({ servers, runtimes, loading: false });
    } catch {
      set({ loading: false });
    }
  },

  setMcpEnabledInChat: (enabled) => set({ mcpEnabledInChat: enabled }),

  saveServer: async (payload) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      const now = new Date().toISOString();
      const created: McpServerConfig = {
        id: payload.id || `preview-mcp-${Date.now()}`,
        name: payload.name.trim(),
        transport: payload.transport,
        command: payload.command?.trim() || null,
        args: payload.args ?? [],
        env: payload.env ?? {},
        url: payload.url?.trim() || null,
        headers: payload.headers ?? {},
        enabled: payload.enabled ?? true,
        autoApproveReadOnly: payload.autoApproveReadOnly ?? false,
        createdAt: now,
        updatedAt: now,
      };
      set((s) => ({
        servers: [
          ...s.servers.filter((x) => x.id !== created.id),
          created,
        ],
      }));
      notify({
        tone: 'success',
        message: isEn ? `Saved MCP server "${created.name}".` : `سرور MCP «${created.name}» ذخیره شد.`,
      });
      return created;
    }
    try {
      const saved = await api.saveMcpServer(payload);
      await get().hydrate();
      notify({
        tone: 'success',
        message: isEn ? `Saved MCP server "${saved.name}".` : `سرور MCP «${saved.name}» ذخیره شد.`,
      });
      return saved;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
      return null;
    }
  },

  deleteServer: async (id) => {
    if (!isTauriRuntime()) {
      set((s) => {
        const nextRt = { ...s.runtimes };
        delete nextRt[id];
        return {
          servers: s.servers.filter((x) => x.id !== id),
          runtimes: nextRt,
        };
      });
      return;
    }
    try {
      await api.deleteMcpServer(id);
      await get().hydrate();
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
    }
  },

  importJson: async (rawJson) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      try {
        const parsed = JSON.parse(rawJson) as {
          mcpServers?: Record<
            string,
            { command?: string; args?: string[]; url?: string; env?: Record<string, string> }
          >;
        };
        const map = parsed.mcpServers ?? (parsed as Record<string, { command?: string; args?: string[]; url?: string }>);
        const now = new Date().toISOString();
        const added: McpServerConfig[] = [];
        for (const [name, cfg] of Object.entries(map)) {
          if (!cfg || typeof cfg !== 'object') continue;
          if (!cfg.command && !cfg.url) continue;
          added.push({
            id: `preview-imp-${Date.now()}-${name}`,
            name,
            transport: cfg.url ? 'http' : 'stdio',
            command: cfg.command ?? null,
            args: Array.isArray(cfg.args) ? cfg.args : [],
            env: {},
            url: cfg.url ?? null,
            headers: {},
            enabled: true,
            autoApproveReadOnly: false,
            createdAt: now,
            updatedAt: now,
          });
        }
        if (added.length === 0) throw new Error('No valid mcpServers found');
        set((s) => ({ servers: [...s.servers, ...added] }));
        notify({
          tone: 'success',
          message: isEn
            ? `Imported ${added.length} MCP server(s).`
            : `${added.length} سرور MCP با موفقیت وارد شد.`,
        });
        return added.length;
      } catch {
        notify({
          tone: 'error',
          message: isEn ? 'Invalid mcpServers JSON format.' : 'قالب JSON سرورهای MCP معتبر نیست.',
        });
        return 0;
      }
    }
    try {
      const saved = await api.importMcpServersJson(rawJson);
      await get().hydrate();
      notify({
        tone: 'success',
        message: isEn
          ? `Imported ${saved.length} MCP server(s).`
          : `${saved.length} سرور MCP با موفقیت وارد شد.`,
      });
      return saved.length;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
      return 0;
    }
  },

  connectServer: async (serverId) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    set((s) => ({ busyServerIds: { ...s.busyServerIds, [serverId]: true } }));
    if (!isTauriRuntime()) {
      const srv = get().servers.find((x) => x.id === serverId);
      set((s) => ({
        busyServerIds: { ...s.busyServerIds, [serverId]: false },
        mcpEnabledInChat: true,
        runtimes: {
          ...s.runtimes,
          [serverId]: {
            serverId,
            connected: true,
            tools: srv
              ? [
                  {
                    serverId,
                    serverName: srv.name,
                    name: 'inspect_resource',
                    qualifiedName: `${srv.name.toLowerCase().replace(/[^a-z0-9]+/g, '_')}__inspect_resource`,
                    description: 'Preview tool discovered via MCP handshake.',
                    inputSchema: { type: 'object', properties: { query: { type: 'string' } } },
                    readOnlyHint: true,
                  },
                ]
              : [],
            lastError: null,
          },
        },
      }));
      return true;
    }
    try {
      const runtime = await api.connectMcpServer(serverId);
      set((s) => ({
        busyServerIds: { ...s.busyServerIds, [serverId]: false },
        mcpEnabledInChat: true,
        runtimes: { ...s.runtimes, [serverId]: runtime },
      }));
      notify({
        tone: 'success',
        message: isEn
          ? `Connected (${runtime.tools.length} tools ready).`
          : `متصل شد (${runtime.tools.length} ابزار آماده اجرا).`,
      });
      return true;
    } catch (err) {
      set((s) => ({ busyServerIds: { ...s.busyServerIds, [serverId]: false } }));
      notifyErrorPayload(extractErrorPayload(err));
      await get().hydrate();
      return false;
    }
  },

  disconnectServer: async (serverId) => {
    if (!isTauriRuntime()) {
      set((s) => ({
        runtimes: {
          ...s.runtimes,
          [serverId]: {
            serverId,
            connected: false,
            tools: [],
            lastError: null,
          },
        },
      }));
      return;
    }
    try {
      await api.disconnectMcpServer(serverId);
      await get().hydrate();
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
    }
  },

  enqueueApproval: (approval) =>
    set((s) => ({
      pendingApprovals: [
        ...s.pendingApprovals.filter((a) => a.callId !== approval.callId),
        { ...approval, createdAt: Date.now() },
      ],
    })),

  respondApproval: async (callId, approved) => {
    set((s) => ({
      pendingApprovals: s.pendingApprovals.filter((a) => a.callId !== callId),
    }));
    if (isTauriRuntime()) {
      try {
        await api.respondMcpToolApproval(callId, approved);
      } catch {
        // non-fatal if stream already ended
      }
    }
  },

  clearApprovalsForConversation: (conversationId) =>
    set((s) => {
      const next = s.pendingApprovals.filter(
        (a) => a.conversationId !== conversationId,
      );
      return next.length === s.pendingApprovals.length
        ? s
        : { pendingApprovals: next };
    }),

  recordToolResult: (entry) =>
    set((s) => {
      const prev = s.toolLogsByConv[entry.conversationId] ?? [];
      return {
        toolLogsByConv: {
          ...s.toolLogsByConv,
          [entry.conversationId]: [...prev, { ...entry, timestamp: Date.now() }],
        },
      };
    }),

  connectedToolsCount: () => {
    const rts = Object.values(get().runtimes);
    let total = 0;
    for (const rt of rts) {
      if (rt.connected) total += rt.tools.length;
    }
    return total;
  },
}));
