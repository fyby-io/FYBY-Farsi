import { useEffect, useState } from 'react';

import { PackCheckbox, PackSelect } from '@/components/dialogs/PackFormControls';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import {
  CheckIcon,
  CloseIcon,
  LachakCorner,
  McpPlugIcon,
  PlusIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { useMcpStore } from '@/stores/mcpStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './McpToolsModal.css';

const SAMPLE_MCP_JSON = `{
  "mcpServers": {
    "filesystem": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/Documents"]
    },
    "remote-docs": {
      "url": "http://127.0.0.1:8787/mcp"
    }
  }
}`;

export function McpToolsModal() {
  const activeModal = useSettingsStore((s) => s.activeModal);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const isEn = locale === 'en';
  const dict = getDict(locale);
  const open = activeModal === 'mcp';
  const present = useDialogPresence(activeModal, 'mcp');

  const servers = useMcpStore((s) => s.servers);
  const runtimes = useMcpStore((s) => s.runtimes);
  const busyServerIds = useMcpStore((s) => s.busyServerIds);
  const mcpEnabledInChat = useMcpStore((s) => s.mcpEnabledInChat);
  const setMcpEnabledInChat = useMcpStore((s) => s.setMcpEnabledInChat);
  const hydrate = useMcpStore((s) => s.hydrate);
  const saveServer = useMcpStore((s) => s.saveServer);
  const deleteServer = useMcpStore((s) => s.deleteServer);
  const importJson = useMcpStore((s) => s.importJson);
  const connectServer = useMcpStore((s) => s.connectServer);
  const disconnectServer = useMcpStore((s) => s.disconnectServer);

  const [tab, setTab] = useState<'servers' | 'import'>('servers');
  const [name, setName] = useState('');
  const [transport, setTransport] = useState<'stdio' | 'http'>('stdio');
  const [command, setCommand] = useState('npx');
  const [argsText, setArgsText] = useState('');
  const [url, setUrl] = useState('');
  const [autoApproveReadOnly, setAutoApproveReadOnly] = useState(false);
  const [rawJson, setRawJson] = useState('');

  useEffect(() => {
    if (open) {
      void hydrate();
    }
  }, [open, hydrate]);

  if (!present) return null;

  const connectedToolsTotal = Object.values(runtimes).reduce(
    (sum, rt) => sum + (rt.connected ? rt.tools.length : 0),
    0,
  );

  const handleDismiss = () => setActiveModal(null);

  const handleAddServer = async () => {
    if (!name.trim()) return;
    const args = argsText
      .split(/\s+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const saved = await saveServer({
      name: name.trim(),
      transport,
      command: transport === 'stdio' ? command.trim() : null,
      args: transport === 'stdio' ? args : [],
      url: transport === 'http' ? url.trim() : null,
      autoApproveReadOnly,
    });
    if (saved) {
      setName('');
      setArgsText('');
      setUrl('');
    }
  };

  const handleImport = async () => {
    if (!rawJson.trim()) return;
    const count = await importJson(rawJson);
    if (count > 0) {
      setRawJson('');
      setTab('servers');
    }
  };

  return (
    <StudioDialog
      titleId="fyby-mcp-modal-title"
      width="wide"
      onDismiss={handleDismiss}
    >
      {/* Header */}
      <div className="relative flex items-start justify-between gap-4 border-b border-gold-hairline/40 px-6 py-4">
        <LachakCorner className="pointer-events-none absolute end-1 top-1 opacity-30" />
        <div className="flex min-w-0 items-start gap-3">
          <div className="fyby-inset-well mt-0.5 flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-gold-hairline/70 text-gold">
            <McpPlugIcon size={20} />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                tabIndex={-1}
                id="fyby-mcp-modal-title"
                className="text-base font-bold tracking-tight text-ink-primary"
              >
                {isEn ? 'MCP Tool Servers' : 'ابزارهای MCP (Model Context Protocol)'}
              </h2>
              <span className="fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                stdio · Streamable HTTP
              </span>
            </div>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {isEn
                ? 'Connect local stdio or Streamable HTTP MCP servers. Every tool call requires explicit approval unless read-only auto-approve is enabled.'
                : 'اتصال به سرورهای ابزار MCP (محلی یا HTTP). اجرای هر ابزار تنها با تأیید صریح شما انجام می‌شود.'}
            </p>
          </div>
        </div>

        <button
          type="button"
          id="fyby-mcp-close-btn"
          onClick={handleDismiss}
          aria-label={dict.close}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      {/* Tabs */}
      <DialogTabs
        id="fyby-mcp-tabs"
        label={isEn ? 'MCP tool sections' : 'بخش‌های ابزار MCP'}
        selected={tab}
        onChange={setTab}
        tabs={[
          {
            value: 'servers',
            label: isEn
              ? `Servers & Tools (${connectedToolsTotal})`
              : `سرورها و ابزارها (${formatDigits(connectedToolsTotal, numerals)})`,
          },
          {
            value: 'import',
            label: isEn
              ? 'Import mcpServers JSON'
              : 'ورود JSON (سازگار با Claude / Codex)',
          },
        ]}
      />

      {/* Scrollable Body */}
      <div
        id="fyby-mcp-tabs-panel"
        role="tabpanel"
        className="min-h-0 flex-1 overflow-y-auto px-6 py-5"
      >
        <div className="space-y-4">
          {tab === 'servers' ? (
            <>
              {/* Master toggle for sending connected MCP tools to LLM */}
              <div className="fyby-mcp-card flex flex-wrap items-center justify-between gap-3">
                <div className="min-w-0 flex-1">
                  <div className="text-ui-13 font-semibold text-ink-primary">
                    {isEn
                      ? 'Enable MCP tools in chat'
                      : 'فعال‌سازی ابزارهای MCP در گفت‌وگو'}
                  </div>
                  <div className="mt-0.5 text-ui-11-5 text-ink-secondary">
                    {isEn
                      ? 'When enabled, connected tools are exposed to your model with a mandatory confirmation card before execution.'
                      : 'در صورت فعال بودن، ابزارهای متصل در اختیار مدل قرار می‌گیرند و پیش از اجرا کارت تأیید برای شما نمایش داده می‌شود.'}
                  </div>
                </div>
                <button
                  type="button"
                  id="fyby-mcp-chat-toggle"
                  role="switch"
                  aria-checked={mcpEnabledInChat}
                  onClick={() => setMcpEnabledInChat(!mcpEnabledInChat)}
                  className={`fyby-mcp-toggle ${mcpEnabledInChat ? 'is-on' : ''}`}
                >
                  {mcpEnabledInChat
                    ? isEn
                      ? 'Active in Chat'
                      : 'فعال در چت'
                    : isEn
                      ? 'Disabled'
                      : 'غیرفعال'}
                </button>
              </div>

              {/* Configured servers list */}
              <div className="space-y-2.5">
                <h4 className="text-ui-12 font-semibold text-ink-secondary">
                  {isEn
                    ? `Configured Servers (${servers.length})`
                    : `سرورهای پیکربندی‌شده (${formatDigits(servers.length, numerals)})`}
                </h4>

                {servers.length === 0 ? (
                  <div className="fyby-mcp-card text-center text-ui-12 text-ink-muted">
                    {isEn
                      ? 'No MCP servers yet. Add one below or paste a Claude Desktop mcpServers JSON.'
                      : 'هنوز سرور MCP اضافه نشده است. از فرم پایین اضافه کنید یا فایل JSON وارد نمایید.'}
                  </div>
                ) : (
                  servers.map((srv) => {
                    const rt = runtimes[srv.id];
                    const connected = Boolean(rt?.connected);
                    const busy = Boolean(busyServerIds[srv.id]);
                    const tools = rt?.tools ?? [];

                    return (
                      <div key={srv.id} className="fyby-mcp-card space-y-2.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span
                                className={`h-2 w-2 shrink-0 rounded-full ${
                                  connected
                                    ? 'bg-turquoise-bright shadow-[0_0_8px_var(--fb-turquoise-bright)]'
                                    : 'bg-ink-muted/50'
                                }`}
                              />
                              <span className="truncate text-ui-13 font-semibold text-ink-primary">
                                {srv.name}
                              </span>
                              <span className="fyby-mcp-pill">
                                {srv.transport.toUpperCase()}
                              </span>
                              {srv.autoApproveReadOnly && (
                                <span className="fyby-mcp-pill is-teal">
                                  {isEn ? 'Auto-read' : 'تأیید خودکار خواندنی'}
                                </span>
                              )}
                            </div>
                            <div
                              dir="ltr"
                              className="mt-1 truncate font-mono text-ui-11 text-ink-muted"
                            >
                              {srv.transport === 'http'
                                ? srv.url
                                : `${srv.command ?? ''} ${srv.args.join(' ')}`.trim()}
                            </div>
                            {rt?.lastError && !connected && (
                              <div className="mt-1 text-ui-11 text-ruby-bright">
                                {rt.lastError}
                              </div>
                            )}
                          </div>

                          <div className="flex shrink-0 items-center gap-1.5">
                            <button
                              type="button"
                              disabled={busy}
                              onClick={() =>
                                connected
                                  ? void disconnectServer(srv.id)
                                  : void connectServer(srv.id)
                              }
                              className={`fyby-mcp-btn ${connected ? 'is-connected' : 'is-primary'}`}
                            >
                              {busy
                                ? isEn
                                  ? 'Working…'
                                  : 'در حال اتصال…'
                                : connected
                                  ? isEn
                                    ? 'Disconnect'
                                    : 'قطع اتصال'
                                  : isEn
                                    ? 'Connect'
                                    : 'اتصال'}
                            </button>
                            <button
                              type="button"
                              onClick={() => void deleteServer(srv.id)}
                              className="fyby-mcp-btn is-danger"
                              title={isEn ? 'Delete server' : 'حذف سرور'}
                              aria-label={isEn ? 'Delete server' : 'حذف سرور'}
                            >
                              <TrashIcon size={13} />
                            </button>
                          </div>
                        </div>

                        {connected && tools.length > 0 && (
                          <div className="flex flex-wrap gap-1.5 pt-1">
                            {tools.map((tool) => (
                              <span
                                key={tool.qualifiedName}
                                className="fyby-mcp-tool-chip"
                                title={tool.description}
                              >
                                <code dir="ltr">{tool.name}</code>
                                {tool.readOnlyHint && (
                                  <span className="text-ui-9-5 opacity-75">
                                    {isEn ? 'RO' : 'خواندنی'}
                                  </span>
                                )}
                              </span>
                            ))}
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
              </div>

              {/* Add new MCP server form */}
              <div className="fyby-mcp-card space-y-3">
                <div className="flex items-center gap-2 text-ui-12-5 font-semibold text-ink-primary">
                  <PlusIcon size={14} />
                  <span>{isEn ? 'Add MCP Server' : 'افزودن سرور MCP جدید'}</span>
                </div>

                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <label className="space-y-1">
                    <span className="text-ui-11 font-medium text-ink-secondary">
                      {isEn ? 'Server Name' : 'نام سرور'}
                    </span>
                    <input
                      type="text"
                      value={name}
                      onChange={(e) => setName(e.target.value)}
                      placeholder={isEn ? 'e.g. Local Files' : 'مثلاً فایل‌های محلی'}
                      className="fyby-mcp-input w-full"
                    />
                  </label>

                  <label className="space-y-1">
                    <span className="text-ui-11 font-medium text-ink-secondary">
                      {isEn ? 'Transport Protocol' : 'پروتکل اتصال'}
                    </span>
                    <PackSelect
                      value={transport}
                      onChange={(e) =>
                        setTransport(e.target.value === 'http' ? 'http' : 'stdio')
                      }
                      className="fyby-mcp-input w-full"
                    >
                      <option value="stdio">stdio (Local Process)</option>
                      <option value="http">Streamable HTTP (URL)</option>
                    </PackSelect>
                  </label>
                </div>

                {transport === 'stdio' ? (
                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                    <label className="space-y-1">
                      <span className="text-ui-11 font-medium text-ink-secondary">
                        {isEn ? 'Command' : 'دستور اجرایی'}
                      </span>
                      <input
                        type="text"
                        dir="ltr"
                        value={command}
                        onChange={(e) => setCommand(e.target.value)}
                        placeholder="npx / uvx / python"
                        className="fyby-mcp-input w-full font-mono text-ui-12"
                      />
                    </label>
                    <label className="space-y-1 sm:col-span-2">
                      <span className="text-ui-11 font-medium text-ink-secondary">
                        {isEn ? 'Arguments (space-separated)' : 'آرگومان‌ها (با فاصله)'}
                      </span>
                      <input
                        type="text"
                        dir="ltr"
                        value={argsText}
                        onChange={(e) => setArgsText(e.target.value)}
                        placeholder="-y @modelcontextprotocol/server-filesystem C:/Docs"
                        className="fyby-mcp-input w-full font-mono text-ui-12"
                      />
                    </label>
                  </div>
                ) : (
                  <label className="block space-y-1">
                    <span className="text-ui-11 font-medium text-ink-secondary">
                      {isEn ? 'MCP HTTP Endpoint URL' : 'نشانی سرور Streamable HTTP'}
                    </span>
                    <input
                      type="url"
                      dir="ltr"
                      value={url}
                      onChange={(e) => setUrl(e.target.value)}
                      placeholder="http://127.0.0.1:8787/mcp"
                      className="fyby-mcp-input w-full font-mono text-ui-12"
                    />
                  </label>
                )}

                <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                  <label className="flex cursor-pointer items-center gap-2 text-ui-11-5 text-ink-secondary">
                    <PackCheckbox
                      checked={autoApproveReadOnly}
                      onChange={(e) => setAutoApproveReadOnly(e.target.checked)}
                    />
                    <span>
                      {isEn
                        ? 'Auto-approve read-only tools (write/mutate tools still ask)'
                        : 'تأیید خودکار ابزارهای فقط-خواندنی (ابزارهای تغییر همچنان اجازه می‌گیرند)'}
                    </span>
                  </label>

                  <button
                    type="button"
                    disabled={
                      !name.trim() ||
                      (transport === 'stdio' ? !command.trim() : !url.trim())
                    }
                    onClick={() => void handleAddServer()}
                    className="fyby-mcp-btn is-primary"
                  >
                    <PlusIcon size={13} />
                    <span>{isEn ? 'Save Server' : 'ذخیره سرور'}</span>
                  </button>
                </div>
              </div>
            </>
          ) : (
            <div className="fyby-mcp-card space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="text-ui-12-5 font-semibold text-ink-primary">
                  {isEn
                    ? 'Paste Claude Desktop / Codex mcpServers JSON'
                    : 'ورود یک‌مرحله‌ای تنظیمات mcpServers (سازگار با Claude Desktop و Codex)'}
                </div>
                <button
                  type="button"
                  onClick={() => setRawJson(SAMPLE_MCP_JSON)}
                  className="fyby-mcp-btn"
                >
                  {isEn ? 'Load Example' : 'درج نمونه آماده'}
                </button>
              </div>

              <textarea
                id="fyby-mcp-import-textarea"
                dir="ltr"
                rows={10}
                value={rawJson}
                onChange={(e) => setRawJson(e.target.value)}
                placeholder={SAMPLE_MCP_JSON}
                className="fyby-mcp-input w-full font-mono text-ui-12 leading-relaxed"
              />

              <div className="flex justify-end">
                <button
                  type="button"
                  id="fyby-mcp-import-submit"
                  disabled={!rawJson.trim()}
                  onClick={() => void handleImport()}
                  className="fyby-mcp-btn is-primary"
                >
                  <CheckIcon size={13} />
                  <span>{isEn ? 'Import Servers' : 'ورود سرورها'}</span>
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </StudioDialog>
  );
}

/**
 * Explicit Human-in-the-Loop MCP Tool Approval Card shown above the Composer
 * whenever a model requests calling an external MCP tool.
 */
export function McpApprovalBanner({ conversationId }: { conversationId: string | null }) {
  const pendingApprovals = useMcpStore((s) => s.pendingApprovals);
  const respondApproval = useMcpStore((s) => s.respondApproval);
  const locale = useSettingsStore((s) => s.locale);
  const isEn = locale === 'en';

  const matching = pendingApprovals.filter(
    (item) => !conversationId || item.conversationId === conversationId,
  );
  if (matching.length === 0) return null;

  return (
    <div className="mb-2 space-y-2" data-mcp-approval-stack="">
      {matching.map((req) => (
        <div
          key={req.callId}
          data-mcp-approval-card=""
          className="fyby-mcp-approval-card wool-host relative"
        >
          <WoolSurface />
          <div className="relative flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-ui-12-5 font-semibold text-ink-primary">
              <McpPlugIcon size={15} className="text-gold-bright" />
              <span>
                {isEn ? 'Approve MCP Tool Execution?' : 'تأیید اجرای ابزار MCP'}
              </span>
              <span className="fyby-mcp-pill is-teal" dir="ltr">
                {req.serverName} · {req.toolName}
              </span>
            </div>

            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => void respondApproval(req.callId, false)}
                className="fyby-mcp-btn is-danger"
              >
                <CloseIcon size={12} />
                <span>{isEn ? 'Deny' : 'رد کردن'}</span>
              </button>
              <button
                type="button"
                onClick={() => void respondApproval(req.callId, true)}
                className="fyby-mcp-btn is-primary"
              >
                <CheckIcon size={12} />
                <span>{isEn ? 'Approve & Run' : 'تأیید و اجرا'}</span>
              </button>
            </div>
          </div>

          <pre
            dir="ltr"
            className="mt-2 max-h-28 overflow-auto rounded-lg bg-black/35 p-2 font-mono text-ui-11 text-ink-secondary"
          >
            {req.argumentsJson}
          </pre>
        </div>
      ))}
    </div>
  );
}
