import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';

import type {
  ActiveBackgroundWork,
  AssistantPersona,
  CatalogModel,
  ChatDocumentAttachmentResult,
  ChatStreamEvent,
  CleanupPartialDownloadsResult,
  Conversation,
  CudaDownloadProgress,
  CudaPackSpec,
  CudaPackStatus,
  DataSubdir,
  DownloadHfModelRequest,
  DownloadProgressEvent,
  EnhancePromptResult,
  ErrorPayload,
  ExportDatasetResult,
  FullBackupExportResult,
  FullBackupImportResult,
  GeneratedImageRecord,
  GeneratedImageResult,
  GenerateImageRequest,
  GgufInspection,
  HardwareProfile,
  HfModelSummary,
  HfRepoInspection,
  HfSortOption,
  ImageGenProgressEvent,
  ImageGenRuntimeStatus,
  ImageModelSpec,
  KnowledgeCollection,
  KnowledgeDocument,
  KnowledgeImportSummary,
  KnowledgeSearchHit,
  LocalApiServerStatus,
  McpServerConfig,
  McpServerRuntimeState,
  McpToolCallResult,
  McpToolSpec,
  Message,
  ModelLaunchRecommendation,
  ModelProfile,
  PartialDownloadInfo,
  RemoteProviderConfig,
  RemoteProviderProfile,
  SaveRemoteProviderRequest,
  SearchHit,
  SendMessageRequest,
  SidecarStatus,
  StorageStats,
  SttModelSpec,
  SttRuntimeStatus,
  SttTranscriptionResult,
  TtsAudioChunkEvent,
  TtsRuntimeStatus,
  TtsVoiceSpec,
  WebSearchConfig,
  WebSearchResultItem,
} from './types';

export function isTauriRuntime(): boolean {
  return isTauri();
}

export function extractErrorPayload(err: unknown): ErrorPayload {
  if (err && typeof err === 'object' && 'code' in err && 'messageFa' in err) {
    return err as ErrorPayload;
  }
  const msg = err instanceof Error ? err.message : String(err);
  return {
    code: 'PROVIDER_ERROR',
    message: msg,
    messageFa: msg || 'خطای غیرمنتظره رخ داد.',
    recoverable: true,
    suggestionFa: null,
    suggestionEn: null,
  };
}

// ---------------------------------------------------------------------------
// File Pickers (Native Windows Dialogs via tauri-plugin-dialog)
// ---------------------------------------------------------------------------

export async function pickGgufFile(title: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await openDialog({
    title,
    multiple: false,
    filters: [{ name: 'GGUF Model / Adapter', extensions: ['gguf'] }],
  });
  return typeof result === 'string' ? result : null;
}

export async function pickKnowledgeFiles(title: string): Promise<string[]> {
  if (!isTauriRuntime()) return [];
  const result = await openDialog({
    title,
    multiple: true,
    filters: [
      {
        name: 'Documents & Code (PDF, DOCX, Markdown, Text, Code)',
        extensions: [
          'pdf',
          'docx',
          'md',
          'markdown',
          'txt',
          'json',
          'jsonl',
          'csv',
          'tsv',
          'yaml',
          'yml',
          'toml',
          'xml',
          'html',
          'htm',
          'rs',
          'ts',
          'tsx',
          'js',
          'jsx',
          'py',
          'go',
          'java',
          'c',
          'h',
          'cpp',
          'hpp',
          'cs',
          'sql',
          'sh',
          'ps1',
          'css',
          'log',
        ],
      },
    ],
  });
  if (Array.isArray(result)) {
    return result.filter((p): p is string => typeof p === 'string');
  }
  return typeof result === 'string' ? [result] : [];
}

export async function pickKnowledgeFolder(title: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await openDialog({
    title,
    directory: true,
    multiple: false,
  });
  return typeof result === 'string' ? result : null;
}

export async function pickJsonlSavePath(defaultPath: string): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath;
  const result = await saveDialog({
    title: 'ذخیره دیتاست JSONL برای آموزش مدل',
    defaultPath,
    filters: [{ name: 'JSONL Dataset', extensions: ['jsonl'] }],
  });
  return result ?? null;
}

export async function pickMarkdownSavePath(defaultPath: string): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath;
  const result = await saveDialog({
    title: 'ذخیره گفت‌وگو به صورت Markdown',
    defaultPath,
    filters: [{ name: 'Markdown Document', extensions: ['md'] }],
  });
  return result ?? null;
}

export async function pickSqliteBackupSavePath(defaultPath: string): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath;
  const result = await saveDialog({
    title: 'ذخیره نسخه پشتیبان پایگاه داده SQLite',
    defaultPath,
    filters: [{ name: 'SQLite Database', extensions: ['db', 'sqlite'] }],
  });
  return result ?? null;
}

export async function pickBackupJsonSavePath(defaultPath: string): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath;
  const result = await saveDialog({
    title: 'ذخیره پشتیبان کامل گفت‌وگوها (JSON)',
    defaultPath,
    filters: [{ name: 'FYBY Backup JSON', extensions: ['json'] }],
  });
  return result ?? null;
}

export async function pickBackupJsonOpenPath(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await openDialog({
    title: 'انتخاب فایل پشتیبان کامل فای بای (JSON)',
    multiple: false,
    filters: [{ name: 'FYBY Backup JSON', extensions: ['json'] }],
  });
  return typeof result === 'string' ? result : null;
}

export async function pickImageModelFile(title: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await openDialog({
    title,
    multiple: false,
    filters: [
      {
        name: 'Diffusion / VAE / Encoder Model',
        extensions: ['gguf', 'safetensors', 'ckpt', 'pt'],
      },
    ],
  });
  return typeof result === 'string' ? result : null;
}

export async function pickPngSavePath(defaultPath: string): Promise<string | null> {
  if (!isTauriRuntime()) return defaultPath;
  const result = await saveDialog({
    title: 'ذخیره تصویر PNG',
    defaultPath,
    filters: [{ name: 'PNG Image', extensions: ['png'] }],
  });
  return result ?? null;
}

// ---------------------------------------------------------------------------
// Chat, Branching, FTS5 Search & Streaming
// ---------------------------------------------------------------------------

export const api = {
  listConversations: (includeArchived = false) =>
    invoke<Conversation[]>('list_conversations', { includeArchived }),

  createConversation: (params?: {
    title?: string;
    modelProfileId?: string | null;
    systemPromptOverride?: string | null;
  }) =>
    invoke<Conversation>('create_conversation', {
      title: params?.title ?? null,
      modelProfileId: params?.modelProfileId ?? null,
      systemPromptOverride: params?.systemPromptOverride ?? null,
    }),

  renameConversation: (conversationId: string, title: string) =>
    invoke<void>('rename_conversation', { conversationId, title }),

  pinConversation: (conversationId: string, pinned: boolean) =>
    invoke<void>('pin_conversation', { conversationId, pinned }),

  archiveConversation: (conversationId: string, archived: boolean) =>
    invoke<void>('archive_conversation', { conversationId, archived }),

  updateConversationSettings: (
    conversationId: string,
    systemPromptOverride: string | null,
    modelProfileId?: string | null,
  ) =>
    invoke<Conversation>('update_conversation_settings', {
      conversationId,
      systemPromptOverride,
      modelProfileId: modelProfileId ?? null,
    }),

  deleteConversation: (conversationId: string) =>
    invoke<void>('delete_conversation', { conversationId }),

  clearConversationMessages: (conversationId: string) =>
    invoke<void>('clear_conversation_messages', { conversationId }),

  exportConversationMarkdown: (conversationId: string, outputPath: string) =>
    invoke<string>('export_conversation_markdown', { conversationId, outputPath }),

  getConversationMessages: (conversationId: string) =>
    invoke<Message[]>('get_conversation_messages', { conversationId }),

  switchMessageBranch: (conversationId: string, targetMessageId: string) =>
    invoke<Message[]>('switch_message_branch', { conversationId, targetMessageId }),

  toggleStarMessage: (messageId: string, starred: boolean) =>
    invoke<void>('toggle_star_message', { messageId, starred }),

  editMessageContent: (messageId: string, content: string) =>
    invoke<Message>('edit_message_content', { messageId, content }),

  deleteMessage: (messageId: string) => invoke<void>('delete_message', { messageId }),

  readMessageAttachmentDataUrl: (attachmentId: string) =>
    invoke<string>('read_message_attachment_data_url', { attachmentId }),

  searchMessages: (query: string, limit = 30) =>
    invoke<SearchHit[]>('search_messages', { query, limit }),

  sendMessageStream: (request: SendMessageRequest, onEvent: (ev: ChatStreamEvent) => void) => {
    const channel = new Channel<ChatStreamEvent>();
    channel.onmessage = onEvent;
    return invoke<string>('send_message_stream', { request, onEvent: channel });
  },

  cancelGeneration: (conversationId: string) =>
    invoke<boolean>('cancel_generation', { conversationId }),

  activeGenerationIds: () => invoke<string[]>('active_generation_ids'),

  // Hardware & CUDA DLL Pack
  probeSystemHardware: () => invoke<HardwareProfile>('probe_system_hardware'),

  recommendModelLaunch: (modelSizeMb: number, paramsB: number) =>
    invoke<ModelLaunchRecommendation>('recommend_model_launch', { modelSizeMb, paramsB }),

  getCudaPackStatus: () => invoke<CudaPackStatus>('get_cuda_pack_status'),

  downloadCudaPack: (spec: CudaPackSpec | null, onProgress: (ev: CudaDownloadProgress) => void) => {
    const channel = new Channel<CudaDownloadProgress>();
    channel.onmessage = onProgress;
    return invoke<CudaPackStatus>('download_cuda_pack', { spec, onProgress: channel });
  },

  removeCudaPack: () => invoke<CudaPackStatus>('remove_cuda_pack'),

  // Models, Custom GGUF + LoRA, Sidecar & SFT Export
  getModelCatalog: () => invoke<CatalogModel[]>('get_model_catalog'),

  listModelProfiles: () => invoke<ModelProfile[]>('list_model_profiles'),

  inspectLocalGguf: (filePath: string) =>
    invoke<GgufInspection>('inspect_local_gguf', { filePath }),

  importCustomModel: (request: {
    filePath: string;
    displayNameFa?: string;
    name?: string;
    paramsB?: number;
    systemPrompt?: string;
    chatTemplate?: string | null;
    loraPath?: string | null;
    loraScale?: number;
    mmprojPath?: string | null;
    ctxSize?: number;
    nGpuLayers?: number;
    flashAttn?: boolean;
    kvCacheType?: string;
    temperature?: number;
    topP?: number;
    repeatPenalty?: number;
  }) => invoke<ModelProfile>('import_custom_model', { request }),

  saveModelProfile: (profile: ModelProfile) =>
    invoke<ModelProfile>('save_model_profile', { profile }),

  deleteModelProfile: (profileId: string, deleteFile = false) =>
    invoke<void>('delete_model_profile', { profileId, deleteFile }),

  downloadCatalogModel: (
    catalogId: string,
    onProgress: (ev: DownloadProgressEvent) => void,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<ModelProfile>('download_catalog_model', {
      catalogId,
      onProgress: channel,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    });
  },

  searchHfModels: (options?: {
    query?: string | null;
    sort?: HfSortOption | null;
    limit?: number | null;
    hfToken?: string | null;
    hfMirror?: string | null;
  }) =>
    invoke<HfModelSummary[]>('search_hf_models', {
      query: options?.query ?? null,
      sort: options?.sort ?? null,
      limit: options?.limit ?? null,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    }),

  inspectHfRepo: (
    repoInput: string,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) =>
    invoke<HfRepoInspection>('inspect_hf_repo', {
      repoInput,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    }),

  downloadHfModel: (
    request: DownloadHfModelRequest,
    onProgress: (ev: DownloadProgressEvent) => void,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<ModelProfile>('download_hf_model', {
      request,
      onProgress: channel,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    });
  },

  cancelDownload: (downloadId: string) => invoke<boolean>('cancel_download', { downloadId }),

  listPartialDownloads: () => invoke<PartialDownloadInfo[]>('list_partial_downloads'),

  cleanupPartialDownloads: (filename?: string | null) =>
    invoke<CleanupPartialDownloadsResult>('cleanup_partial_downloads', {
      filename: filename ?? null,
    }),

  loadLocalModel: (request: {
    profileId: string;
    backendOverride?: string | null;
    nGpuLayersOverride?: number | null;
    ctxSizeOverride?: number | null;
    kvCacheTypeOverride?: string | null;
    enableEmbeddings?: boolean;
    binaryOverride?: string | null;
    noMmap?: boolean;
    gpuDeviceIndex?: number | null;
  }) => invoke<SidecarStatus>('load_local_model', { request }),

  recoverFromVramOom: (
    profileId: string,
    overrideNgl?: number | null,
    overrideCtx?: number | null,
    backendOverride?: string | null,
    binaryOverride?: string | null,
    noMmap?: boolean | null,
    gpuDeviceIndex?: number | null,
  ) =>
    invoke<SidecarStatus>('recover_from_vram_oom', {
      profileId,
      overrideNgl: overrideNgl ?? null,
      overrideCtx: overrideCtx ?? null,
      backendOverride: backendOverride ?? null,
      binaryOverride: binaryOverride ?? null,
      noMmap: noMmap ?? null,
      gpuDeviceIndex: gpuDeviceIndex ?? null,
    }),

  stopLocalModel: () => invoke<SidecarStatus>('stop_local_model'),

  getSidecarStatus: (binaryOverride?: string | null) =>
    invoke<SidecarStatus>('get_sidecar_status', binaryOverride ? { binaryOverride } : {}),

  exportFinetuneDataset: (request: {
    format: 'share_gpt' | 'chat_ml';
    starredOnly: boolean;
    outputPath: string;
    defaultSystemPrompt?: string | null;
  }) => invoke<ExportDatasetResult>('export_finetune_dataset', { request }),

  defaultExportPath: (format: string) => invoke<string>('default_export_path', { format }),

  // Local Persian TTS
  getTtsStatus: (binaryOverride?: string | null) =>
    invoke<TtsRuntimeStatus>('get_tts_status', { binaryOverride: binaryOverride ?? null }),

  downloadTtsVoice: (
    voiceId: string,
    onProgress: (ev: DownloadProgressEvent) => void,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<TtsVoiceSpec>('download_tts_voice', {
      voiceId,
      onProgress: channel,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    });
  },

  removeTtsVoice: (voiceId: string) => invoke<void>('remove_tts_voice', { voiceId }),

  speakTextStream: (
    request: {
      text: string;
      voiceId: string;
      speed?: number;
      announceCodeBlocks?: boolean;
      binaryOverride?: string | null;
    },
    onAudio: (chunk: TtsAudioChunkEvent) => void,
  ) => {
    const channel = new Channel<TtsAudioChunkEvent>();
    channel.onmessage = onAudio;
    return invoke<string>('speak_text_stream', { request, onAudio: channel });
  },

  stopTts: (sessionId?: string | null) =>
    invoke<void>('stop_tts', { sessionId: sessionId ?? null }),

  // Offline Persian & Bilingual Speech-to-Text (whisper.cpp)
  getSttStatus: (binaryOverride?: string | null) =>
    invoke<SttRuntimeStatus>('get_stt_status', {
      binaryOverride: binaryOverride ?? null,
    }),

  installWhisperEngine: (onProgress: (ev: DownloadProgressEvent) => void) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<SttRuntimeStatus>('install_whisper_engine', {
      onProgress: channel,
    });
  },

  downloadSttModel: (
    modelId: string,
    onProgress: (ev: DownloadProgressEvent) => void,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<SttModelSpec>('download_stt_model', {
      modelId,
      onProgress: channel,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    });
  },

  removeSttModel: (modelId: string) => invoke<void>('remove_stt_model', { modelId }),

  transcribeAudioWav: (request: {
    wavBase64: string;
    modelId?: string | null;
    language?: string | null;
    binaryOverride?: string | null;
  }) =>
    invoke<SttTranscriptionResult>('transcribe_audio_wav', {
      wavBase64: request.wavBase64,
      modelId: request.modelId ?? null,
      language: request.language ?? null,
      binaryOverride: request.binaryOverride ?? null,
    }),

  // Offline Image Generation Studio (stable-diffusion.cpp / Z-Image-Turbo)
  getImageGenStatus: (binaryOverride?: string | null) =>
    invoke<ImageGenRuntimeStatus>('get_image_gen_status', {
      binaryOverride: binaryOverride ?? null,
    }),

  installImageEngine: (onProgress: (ev: DownloadProgressEvent) => void) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<ImageGenRuntimeStatus>('install_image_engine', {
      onProgress: channel,
    });
  },

  downloadImageModel: (
    modelId: string,
    onProgress: (ev: DownloadProgressEvent) => void,
    options?: { hfToken?: string | null; hfMirror?: string | null },
  ) => {
    const channel = new Channel<DownloadProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<ImageModelSpec>('download_image_model', {
      modelId,
      onProgress: channel,
      hfToken: options?.hfToken ?? null,
      hfMirror: options?.hfMirror ?? null,
    });
  },

  removeImageModel: (modelId: string) => invoke<void>('remove_image_model', { modelId }),

  generateImage: (
    request: GenerateImageRequest,
    onProgress: (ev: ImageGenProgressEvent) => void,
  ) => {
    const channel = new Channel<ImageGenProgressEvent>();
    channel.onmessage = onProgress;
    return invoke<GeneratedImageResult>('generate_image', {
      request,
      onProgress: channel,
    });
  },

  cancelImageGeneration: (jobId?: string | null) =>
    invoke<boolean>('cancel_image_generation', { jobId: jobId ?? null }),

  listGeneratedImages: (limit = 100) =>
    invoke<GeneratedImageRecord[]>('list_generated_images', { limit }),

  readGeneratedImageDataUrl: (imageId: string) =>
    invoke<string>('read_generated_image_data_url', { imageId }),

  deleteGeneratedImage: (imageId: string) => invoke<void>('delete_generated_image', { imageId }),

  exportGeneratedImage: (imageId: string, outputPath: string) =>
    invoke<string>('export_generated_image', { imageId, outputPath }),

  enhanceImagePrompt: (
    prompt: string,
    options?: {
      styleHint?: string | null;
      remoteProvider?: RemoteProviderConfig | null;
    },
  ) =>
    invoke<EnhancePromptResult>('enhance_image_prompt', {
      prompt,
      styleHint: options?.styleHint ?? null,
      remoteProvider: options?.remoteProvider ?? null,
    }),

  // Zero-Embedding Local Document & Folder Knowledge Base (Persian FTS5 BM25)
  listKnowledgeCollections: () => invoke<KnowledgeCollection[]>('list_knowledge_collections'),

  createKnowledgeCollection: (
    name: string,
    description?: string | null,
    sourceFolder?: string | null,
  ) =>
    invoke<KnowledgeCollection>('create_knowledge_collection', {
      name,
      description: description ?? null,
      sourceFolder: sourceFolder ?? null,
    }),

  renameKnowledgeCollection: (id: string, name: string, description?: string | null) =>
    invoke<KnowledgeCollection>('rename_knowledge_collection', {
      id,
      name,
      description: description ?? null,
    }),

  deleteKnowledgeCollection: (id: string) => invoke<void>('delete_knowledge_collection', { id }),

  listKnowledgeDocuments: (collectionId: string) =>
    invoke<KnowledgeDocument[]>('list_knowledge_documents', { collectionId }),

  deleteKnowledgeDocument: (documentId: string) =>
    invoke<void>('delete_knowledge_document', { documentId }),

  importKnowledgeFiles: (collectionId: string, filePaths: string[]) =>
    invoke<KnowledgeImportSummary>('import_knowledge_files', {
      collectionId,
      filePaths,
    }),

  importKnowledgeFolder: (
    folderPath: string,
    collectionId?: string | null,
    collectionName?: string | null,
  ) =>
    invoke<KnowledgeImportSummary>('import_knowledge_folder', {
      folderPath,
      collectionId: collectionId ?? null,
      collectionName: collectionName ?? null,
    }),

  resyncKnowledgeCollection: (collectionId: string) =>
    invoke<KnowledgeImportSummary>('resync_knowledge_collection', {
      collectionId,
    }),

  searchKnowledge: (query: string, collectionId?: string | null, limit = 20) =>
    invoke<KnowledgeSearchHit[]>('search_knowledge', {
      query,
      collectionId: collectionId ?? null,
      limit,
    }),

  setConversationKnowledgeCollection: (conversationId: string, collectionId: string | null) =>
    invoke<Conversation>('set_conversation_knowledge_collection', {
      conversationId,
      collectionId,
    }),

  extractChatDocument: (params: {
    fileName: string;
    bytesBase64: string;
    conversationId?: string | null;
    ephemeralCollectionId?: string | null;
    ctxLimit?: number | null;
    existingInlineTokens?: number | null;
  }) =>
    invoke<ChatDocumentAttachmentResult>('extract_chat_document', {
      fileName: params.fileName,
      bytesBase64: params.bytesBase64,
      conversationId: params.conversationId ?? null,
      ephemeralCollectionId: params.ephemeralCollectionId ?? null,
      ctxLimit: params.ctxLimit ?? null,
      existingInlineTokens: params.existingInlineTokens ?? null,
    }),

  removeChatDocument: (documentId: string) => invoke<void>('remove_chat_document', { documentId }),

  listConversationEphemeralDocuments: (conversationId: string) =>
    invoke<KnowledgeDocument[]>('list_conversation_ephemeral_documents', {
      conversationId,
    }),

  bindEphemeralKnowledgeCollection: (collectionId: string, conversationId: string) =>
    invoke<void>('bind_ephemeral_knowledge_collection', {
      collectionId,
      conversationId,
    }),

  // Model Context Protocol (MCP) Tool Servers & Explicit User Approval
  listMcpServers: () => invoke<[McpServerConfig[], McpServerRuntimeState[]]>('list_mcp_servers'),

  saveMcpServer: (request: {
    id?: string | null;
    name: string;
    transport: 'stdio' | 'http' | string;
    command?: string | null;
    args?: string[];
    env?: Record<string, string>;
    url?: string | null;
    headers?: Record<string, string>;
    enabled?: boolean;
    autoApproveReadOnly?: boolean;
  }) => invoke<McpServerConfig>('save_mcp_server', { request }),

  deleteMcpServer: (id: string) => invoke<void>('delete_mcp_server', { id }),

  importMcpServersJson: (rawJson: string) =>
    invoke<McpServerConfig[]>('import_mcp_servers_json', { rawJson }),

  connectMcpServer: (serverId: string) =>
    invoke<McpServerRuntimeState>('connect_mcp_server', { serverId }),

  disconnectMcpServer: (serverId: string) => invoke<void>('disconnect_mcp_server', { serverId }),

  listConnectedMcpTools: () => invoke<McpToolSpec[]>('list_connected_mcp_tools'),

  callMcpTool: (serverId: string, toolName: string, args: Record<string, unknown>) =>
    invoke<McpToolCallResult>('call_mcp_tool', {
      serverId,
      toolName,
      arguments: args,
    }),

  respondMcpToolApproval: (callId: string, approved: boolean) =>
    invoke<boolean>('respond_mcp_tool_approval', { callId, approved }),

  // Custom Assistants, Local OpenAI-Compatible API Server & Privacy Web Search
  listAssistants: () => invoke<AssistantPersona[]>('list_assistants'),

  saveAssistant: (request: {
    id?: string | null;
    name: string;
    nameFa: string;
    description?: string;
    descriptionFa?: string;
    icon?: string;
    systemPrompt?: string;
    modelProfileId?: string | null;
    temperature?: number | null;
    topP?: number | null;
    knowledgeCollectionId?: string | null;
    allowedMcpServers?: string[];
  }) => invoke<AssistantPersona>('save_assistant', { request }),

  deleteAssistant: (id: string) => invoke<void>('delete_assistant', { id }),

  getLocalApiStatus: () => invoke<LocalApiServerStatus>('get_local_api_status'),

  startLocalApiServer: (port?: number | null, apiKey?: string | null) =>
    invoke<LocalApiServerStatus>('start_local_api_server', {
      port: port ?? null,
      apiKey: apiKey ?? null,
    }),

  stopLocalApiServer: () => invoke<LocalApiServerStatus>('stop_local_api_server'),

  runWebSearch: (query: string, config?: WebSearchConfig | null) =>
    invoke<WebSearchResultItem[]>('run_web_search', {
      query,
      config: config ?? null,
    }),

  // Settings & Remote Provider
  getAllSettings: () => invoke<Record<string, unknown>>('get_all_settings'),

  setSetting: (key: string, value: unknown) => invoke<void>('set_setting', { key, value }),

  getAppDataDir: () => invoke<string>('get_app_data_dir'),

  getStorageStats: () => invoke<StorageStats>('get_storage_stats'),

  openDataDir: (subdir?: DataSubdir | null) =>
    invoke<string>('open_data_dir', { subdir: subdir ?? null }),

  resetAllSettings: () => invoke<void>('reset_all_settings'),

  backupDatabase: (outputPath: string) => invoke<string>('backup_database', { outputPath }),

  exportFullBackupJson: (outputPath: string) =>
    invoke<FullBackupExportResult>('export_full_backup_json', { outputPath }),

  importFullBackupJson: (inputPath: string) =>
    invoke<FullBackupImportResult>('import_full_backup_json', { inputPath }),

  getActiveBackgroundWork: () => invoke<ActiveBackgroundWork>('get_active_background_work'),

  listRemoteProviders: () => invoke<RemoteProviderProfile[]>('list_remote_providers'),

  saveRemoteProvider: (request: SaveRemoteProviderRequest) =>
    invoke<RemoteProviderProfile>('save_remote_provider', { request }),

  deleteRemoteProvider: (id: string) => invoke<void>('delete_remote_provider', { id }),

  testRemoteProvider: (config: RemoteProviderConfig) =>
    invoke<[{ ok: boolean; providerId: string; detail: string }, { id: string }[]]>(
      'test_remote_provider',
      { config },
    ),
};
