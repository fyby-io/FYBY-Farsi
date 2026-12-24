export interface ErrorPayload {
  code:
    | 'VRAM_OOM'
    | 'CONTEXT_LENGTH_EXCEEDED'
    | 'INSUFFICIENT_DISK_SPACE'
    | 'STREAM_TIMEOUT'
    | 'SIDECAR_NOT_FOUND'
    | 'SIDECAR_START_FAILED'
    | 'SIDECAR_NOT_RUNNING'
    | 'MODEL_NOT_FOUND'
    | 'INVALID_GGUF'
    | 'DOWNLOAD_FAILED'
    | 'CHECKSUM_MISMATCH'
    | 'CANCELLED'
    | 'TTS_BINARY_NOT_FOUND'
    | 'TTS_VOICE_NOT_INSTALLED'
    | 'TTS_SYNTHESIS_FAILED'
    | 'IMAGE_BINARY_NOT_FOUND'
    | 'IMAGE_MODEL_NOT_INSTALLED'
    | 'IMAGE_GEN_FAILED'
    | 'DATABASE_ERROR'
    | 'PROVIDER_ERROR'
    | 'IO_ERROR'
    | 'INVALID_INPUT';
  message: string;
  messageFa: string;
  recoverable: boolean;
  suggestionFa?: string | null;
  suggestionEn?: string | null;
}

export interface Conversation {
  id: string;
  title: string;
  modelProfileId: string | null;
  systemPromptOverride: string | null;
  activeLeafId: string | null;
  knowledgeCollectionId?: string | null;
  pinned: boolean;
  archived: boolean;
  createdAt: string;
  updatedAt: string;
  messageCount: number;
  starredCount: number;
}

export interface GenerationOverrides {
  defaultSystemPrompt?: string | null;
  temperature?: number | null;
  topP?: number | null;
  repeatPenalty?: number | null;
  maxTokens?: number | null;
}

export interface ImageAttachmentInput {
  fileName: string;
  mimeType: string;
  base64Data: string;
  width?: number | null;
  height?: number | null;
}

export interface MessageAttachment {
  id: string;
  messageId: string;
  kind: 'image' | string;
  mimeType: string;
  fileName: string;
  sizeBytes: number;
  width?: number | null;
  height?: number | null;
  dataUrl?: string | null;
  createdAt: string;
}

export interface SendMessageRequest extends GenerationOverrides {
  conversationId: string;
  content: string;
  images?: ImageAttachmentInput[];
  parentId?: string | null;
  branchFromRoot?: boolean;
  regenerate?: boolean;
  modelProfileId?: string | null;
  remoteProvider?: RemoteProviderConfig | null;
  autoSpeak: boolean;
  ttsVoiceId?: string | null;
  ttsSpeed?: number | null;
  piperBinaryOverride?: string | null;
  enableMcpTools?: boolean;
  allowedMcpServerIds?: string[] | null;
  webSearch?: boolean;
  webSearchConfig?: WebSearchConfig | null;
  locale?: 'fa' | 'en';
  maxImageDimension?: number | null;
}

export interface StorageStats {
  dataDir: string;
  dbBytes: number;
  modelsBytes: number;
  lorasBytes: number;
  ttsBytes: number;
  imageModelsBytes: number;
  imagesBytes: number;
  exportsBytes: number;
  totalBytes: number;
  freeDiskBytes: number;
  partialDownloadBytes: number;
  conversationCount: number;
  messageCount: number;
  starredCount: number;
}

export interface PartialDownloadInfo {
  filename: string;
  path: string;
  bytes: number;
  kind: 'model' | 'tts' | 'cuda' | 'image' | 'other';
}

export interface CleanupPartialDownloadsResult {
  filesRemoved: number;
  bytesFreed: number;
}

export interface ActiveBackgroundWork {
  activeGenerations: number;
  activeDownloads: number;
  activeTts: number;
  activeImageGenerations: number;
  generationIds: string[];
  downloadIds: string[];
}

export interface FullBackupExportResult {
  outputPath: string;
  conversations: number;
  messages: number;
  modelProfiles: number;
  settingsCount: number;
}

export interface FullBackupImportResult {
  conversationsImported: number;
  conversationsSkipped: number;
  messagesImported: number;
  settingsImported: number;
}

export type DataSubdir =
  | 'models'
  | 'loras'
  | 'tts'
  | 'whisper'
  | 'stt-models'
  | 'images'
  | 'attachments'
  | 'image-models'
  | 'sd'
  | 'exports'
  | 'bin'
  | 'backends';

export interface Message {
  id: string;
  conversationId: string;
  parentId: string | null;
  role: 'system' | 'user' | 'assistant';
  content: string;
  modelId: string | null;
  starred: boolean;
  edited: boolean;
  tokenCount: number;
  tokensPerSec: number;
  createdAt: string;
  updatedAt: string;
  siblingIds: string[];
  siblingIndex: number;
  attachments?: MessageAttachment[];
  citations?: KnowledgeCitation[];
}

export interface KnowledgeCollection {
  id: string;
  name: string;
  description: string;
  sourceFolder: string | null;
  documentCount: number;
  sectionCount: number;
  totalChars: number;
  createdAt: string;
  updatedAt: string;
}

export interface KnowledgeDocument {
  id: string;
  collectionId: string;
  fileName: string;
  relativePath: string;
  sourcePath: string;
  fileKind: 'pdf' | 'docx' | 'markdown' | 'code' | 'text' | string;
  sizeBytes: number;
  charCount: number;
  sectionCount: number;
  contentHash: string;
  modifiedMs: number;
  indexedAt: string;
}

export interface KnowledgeSearchHit {
  sectionId: string;
  documentId: string;
  collectionId: string;
  fileName: string;
  relativePath: string;
  fileKind: string;
  heading: string;
  excerpt: string;
  ordinal: number;
  rank: number;
}

export interface KnowledgeCitation {
  documentId: string;
  fileName: string;
  relativePath: string;
  heading: string;
  excerpt: string;
  mode: 'full' | 'bm25' | 'outline' | string;
}

export interface KnowledgeImportSummary {
  collection: KnowledgeCollection;
  imported: number;
  updated: number;
  skippedUnchanged: number;
  removedMissing: number;
  failed: string[];
}

export interface ChatDocumentAttachmentResult {
  mode: 'inline' | 'retrieval';
  fileName: string;
  fileKind: 'pdf' | 'docx' | string;
  sizeBytes: number;
  charCount: number;
  lineCount: number;
  sectionCount: number;
  estimatedTokens: number;
  tokenBudget: number;
  text: string | null;
  collectionId: string | null;
  documentId: string | null;
}

export interface EphemeralChatDocument {
  id: string;
  collectionId: string;
  fileName: string;
  fileKind: 'pdf' | 'docx' | string;
  sizeBytes: number;
  charCount: number;
  sectionCount: number;
}

export interface SearchHit {
  messageId: string;
  conversationId: string;
  conversationTitle: string;
  role: string;
  snippet: string;
  createdAt: string;
}

export interface ModelProfile {
  id: string;
  name: string;
  displayNameFa: string;
  filePath: string;
  catalogId: string | null;
  sizeBytes: number;
  quantization: string;
  architecture: string;
  paramsB: number;
  systemPrompt: string;
  chatTemplate: string | null;
  temperature: number;
  topP: number;
  repeatPenalty: number;
  ctxSize: number;
  nGpuLayers: number;
  flashAttn: boolean;
  kvCacheType: string;
  mmprojPath: string | null;
  loraPath: string | null;
  loraScale: number;
  isCustom: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface CatalogModel {
  id: string;
  name: string;
  displayNameFa: string;
  family: string;
  quantization: string;
  paramsB: number;
  sizeBytes: number;
  minVramMb: number;
  recommendedRamMb: number;
  farsiRating: number;
  descriptionFa: string;
  descriptionEn: string;
  hfRepo: string;
  filename: string;
  downloadUrl: string;
  sha256: string | null;
  tags: string[];
}

export type HfSortOption = 'downloads' | 'likes' | 'lastModified';

export interface HfModelSummary {
  repoId: string;
  author: string;
  name: string;
  downloads: number;
  likes: number;
  lastModified: string | null;
  gated: boolean;
  private: boolean;
  tags: string[];
  pipelineTag: string | null;
}

export interface HfGgufShardSpec {
  rfilename: string;
  filename: string;
  sizeBytes: number;
  sha256: string | null;
}

export interface HfGgufFileOption {
  id: string;
  filename: string;
  rfilename: string;
  displayName: string;
  quantization: string;
  sizeBytes: number;
  minVramMb: number;
  isMmproj: boolean;
  shardCount: number;
  shards: HfGgufShardSpec[];
  sha256: string | null;
}

export interface HfRepoInspection {
  repoId: string;
  files: HfGgufFileOption[];
}

export interface DownloadHfModelRequest {
  downloadId: string;
  repoId: string;
  rfilename: string;
  displayName?: string | null;
  sizeBytes?: number | null;
  sha256?: string | null;
  shards?: HfGgufShardSpec[];
  mmprojRfilename?: string | null;
  mmprojSizeBytes?: number | null;
  mmprojSha256?: string | null;
}

export interface GgufInspection {
  valid: boolean;
  version: number;
  tensorCount: number;
  kvCount: number;
  sizeBytes: number;
  inferredQuant: string;
  architecture?: string | null;
  blockCount?: number | null;
  contextLength?: number | null;
  hasRecurrentState?: boolean;
  attentionHeadCount?: number | null;
  attentionHeadCountKv?: number | null;
  attentionKeyLength?: number | null;
  attentionValueLength?: number | null;
  embeddingLength?: number | null;
}

export type InferenceBackend = 'cuda' | 'vulkan' | 'metal' | 'cpu';

export type BackendPreference = 'auto' | InferenceBackend;

export interface GpuAdapterInfo {
  name: string;
  vendor: 'nvidia' | 'amd' | 'intel' | 'apple' | 'unknown';
  vramTotalMb: number;
  vramFreeMb: number | null;
  driverVersion: string | null;
  cudaCapable: boolean;
  computeCapability: string | null;
  pciVendorId: number | null;
  source: string;
}

export interface ModelLaunchRecommendation {
  recommendedQuant: string;
  nGpuLayers: number;
  ctxSize: number;
  flashAttn: boolean;
  kvCacheType: string;
  threads: number;
  estimatedVramMb: number;
  fitStatus: 'full_gpu' | 'partial_offload' | 'cpu_only';
  summaryFa: string;
}

export interface HardwareProfile {
  os: string;
  arch: string;
  cpuName: string;
  cpuCoresPhysical: number;
  cpuCoresLogical: number;
  cpuCoresPerformance?: number | null;
  ramTotalMb: number;
  ramAvailableMb: number;
  gpus: GpuAdapterInfo[];
  primaryGpu: GpuAdapterInfo | null;
  recommendedBackend: InferenceBackend;
  nvidiaDetected: boolean;
  cudaPackInstalled: boolean;
  cudaPackDir: string;
  defaultRecommendation: ModelLaunchRecommendation;
}

export interface CudaPackSpec {
  id: string;
  label: string;
  cudaVersion: string;
  llamaCppRelease: string;
  downloadUrl: string;
  sha256: string | null;
  approxSizeMb: number;
}

export interface InstalledCudaManifest {
  packId: string;
  cudaVersion: string;
  llamaCppRelease: string;
  sha256Verified: string;
  installedAt: string;
}

export interface CudaPackStatus {
  installed: boolean;
  installDir: string;
  manifest: InstalledCudaManifest | null;
  availablePack: CudaPackSpec;
  dllFiles: string[];
}

export interface CudaDownloadProgress {
  stage: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number;
}

export interface SidecarStatus {
  running: boolean;
  ready: boolean;
  pid: number | null;
  port: number | null;
  backend: string | null;
  activeBackendVerified: string | null;
  binaryFound: boolean;
  binaryPath: string | null;
  modelProfileId: string | null;
  modelName: string | null;
  nGpuLayers: number | null;
  ctxSize: number | null;
  kvCacheType: string | null;
  loraActive: boolean;
  mmprojActive: boolean;
  lastError: string | null;
  oomDetected: boolean;
  suggestedOomNgl: number | null;
  suggestedOomCtx: number | null;
  autoAdjustedNoteFa?: string | null;
  autoAdjustedNoteEn?: string | null;
  recentLogs: string[];
}

export interface DownloadProgressEvent {
  downloadId: string;
  filename: string;
  stage: 'downloading' | 'verifying' | 'completed' | 'cancelled';
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number;
  speedBytesPerSec: number;
  etaSeconds: number | null;
}

export interface TtsVoiceSpec {
  id: string;
  nameFa: string;
  nameEn: string;
  genderFa: string;
  quality: string;
  engine: string;
  descriptionFa: string;
  approxSizeMb: number;
  sampleRate: number;
  onnxFilename: string;
  configFilename: string;
  onnxUrl: string;
  configUrl: string;
  onnxSha256: string | null;
  installed: boolean;
  localOnnxPath: string | null;
}

export interface TtsRuntimeStatus {
  binaryFound: boolean;
  binaryPath: string | null;
  engineName: string;
  ttsDir: string;
  voices: TtsVoiceSpec[];
}

export interface TtsAudioChunkEvent {
  sessionId: string;
  sentenceIndex: number;
  totalSentences: number | null;
  sentenceText: string;
  wavBase64: string;
  sampleRate: number;
  durationMs: number;
  isFinal: boolean;
}

export interface RemoteProviderConfig {
  id: string;
  label: string;
  baseUrl: string;
  apiKey: string | null;
  defaultModel: string;
  format: 'open_ai_compatible' | 'anthropic_messages';
}

export interface RemoteProviderProfile extends RemoteProviderConfig {
  presetId?: string | null;
  createdAt?: string;
  updatedAt?: string;
}

export interface SaveRemoteProviderRequest {
  id?: string | null;
  label: string;
  presetId?: string | null;
  baseUrl: string;
  apiKey?: string | null;
  defaultModel?: string;
  format: 'open_ai_compatible' | 'anthropic_messages';
}

export interface ExportDatasetResult {
  outputPath: string;
  conversationsExported: number;
  turnsExported: number;
  format: 'share_gpt' | 'chat_ml';
}

export interface ImageEnginePackSpec {
  id: string;
  releaseTag: string;
  backend: 'vulkan' | 'metal' | 'cpu' | string;
  labelEn: string;
  labelFa: string;
  downloadUrl: string;
  approxSizeMb: number;
}

export interface ImageModelSpec {
  id: string;
  name: string;
  displayNameFa: string;
  family: string;
  quantization: string;
  license: string;
  descriptionFa: string;
  descriptionEn: string;
  diffusionFilename: string;
  diffusionUrl: string;
  diffusionBytes: number;
  textEncoderFilename: string;
  textEncoderUrl: string;
  textEncoderBytes: number;
  vaeFilename: string;
  vaeUrl: string;
  vaeBytes: number;
  totalBytes: number;
  remainingDownloadBytes: number;
  minVramMb: number;
  recommendedVramMb: number;
  defaultSteps: number;
  defaultCfgScale: number;
  defaultWidth: number;
  defaultHeight: number;
  recommended: boolean;
  diffusionInstalled: boolean;
  sharedComponentsInstalled: boolean;
  installed: boolean;
  localDiffusionPath: string | null;
  localTextEncoderPath: string | null;
  localVaePath: string | null;
}

export interface ImageGenOptimizationPlan {
  backend: 'metal' | 'vulkan' | 'cuda' | 'cpu' | string;
  recommendedModelId: string;
  diffusionFa: boolean;
  offloadToCpu: boolean;
  clipOnCpu: boolean;
  vaeTiling: boolean;
  autoUnloadLlm: boolean;
  threads: number;
  defaultWidth: number;
  defaultHeight: number;
  summaryFa: string;
  summaryEn: string;
}

export interface ImageGenRuntimeStatus {
  binaryFound: boolean;
  binaryPath: string | null;
  engineName: string;
  engineRelease: string | null;
  engineBackend: string;
  sdDir: string;
  imageModelsDir: string;
  imagesDir: string;
  enginePack: ImageEnginePackSpec | null;
  optimization: ImageGenOptimizationPlan;
  models: ImageModelSpec[];
}

export interface ImageGenProgressEvent {
  jobId: string;
  stage:
    | 'unloading_llm'
    | 'loading'
    | 'encoding'
    | 'sampling'
    | 'decoding'
    | 'saving'
    | 'completed'
    | 'cancelled'
    | string;
  currentStep: number;
  totalSteps: number;
  percent: number;
  messageFa: string;
  messageEn: string;
  unloadedLlmForVram: boolean;
}

export interface GenerateImageRequest {
  prompt: string;
  enhancedPrompt?: string | null;
  negativePrompt?: string | null;
  stylePreset?: string | null;
  modelId: string;
  width: number;
  height: number;
  steps: number;
  cfgScale: number;
  seed: number;
  offloadToCpu?: boolean | null;
  clipOnCpu?: boolean | null;
  vaeTiling?: boolean | null;
  diffusionFa?: boolean | null;
  autoUnloadLlm?: boolean | null;
  binaryOverride?: string | null;
  customDiffusionPath?: string | null;
  customVaePath?: string | null;
  customLlmPath?: string | null;
}

export interface GeneratedImageRecord {
  id: string;
  prompt: string;
  enhancedPrompt: string | null;
  negativePrompt: string;
  stylePreset: string;
  modelId: string;
  width: number;
  height: number;
  steps: number;
  cfgScale: number;
  seed: number;
  generationMs: number;
  filePath: string;
  fileSizeBytes: number;
  createdAt: string;
}

export interface GeneratedImageResult {
  record: GeneratedImageRecord;
  dataUrl: string;
  unloadedLlmForVram: boolean;
}

export interface EnhancePromptResult {
  enhancedPrompt: string;
  providerLabel: string;
}

export interface SttModelSpec {
  id: string;
  name: string;
  displayNameFa: string;
  filename: string;
  downloadUrl: string;
  approxSizeBytes: number;
  persianQuality: number;
  descriptionFa: string;
  descriptionEn: string;
  recommended: boolean;
  installed: boolean;
  filePath: string | null;
}

export interface SttRuntimeStatus {
  binaryFound: boolean;
  binaryPath: string | null;
  canAutoInstallEngine: boolean;
  modelsDir: string;
  whisperDir: string;
  models: SttModelSpec[];
}

export interface SttTranscriptionResult {
  text: string;
  language: string;
  modelId: string;
  elapsedMs: number;
}

export interface McpServerConfig {
  id: string;
  name: string;
  transport: 'stdio' | 'http' | string;
  command: string | null;
  args: string[];
  env: Record<string, string>;
  url: string | null;
  headers: Record<string, string>;
  enabled: boolean;
  autoApproveReadOnly: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface McpToolSpec {
  serverId: string;
  serverName: string;
  name: string;
  qualifiedName: string;
  description: string;
  inputSchema: Record<string, unknown>;
  readOnlyHint: boolean;
}

export interface McpServerRuntimeState {
  serverId: string;
  connected: boolean;
  tools: McpToolSpec[];
  lastError: string | null;
}

export interface McpToolCallResult {
  serverId: string;
  toolName: string;
  isError: boolean;
  contentText: string;
}

export interface AssistantPersona {
  id: string;
  name: string;
  nameFa: string;
  description: string;
  descriptionFa: string;
  icon: string;
  systemPrompt: string;
  modelProfileId: string | null;
  temperature: number | null;
  topP: number | null;
  knowledgeCollectionId: string | null;
  allowedMcpServers: string[];
  isBuiltin: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface LocalApiServerStatus {
  running: boolean;
  host: string;
  port: number;
  baseUrl: string;
  apiKey: string;
  activeModelName: string | null;
}

export interface WebSearchConfig {
  provider: 'duckduckgo' | 'searxng' | 'brave' | 'tavily' | string;
  searxngUrl?: string | null;
  apiKey?: string | null;
  maxResults?: number;
}

export interface WebSearchResultItem {
  title: string;
  url: string;
  snippet: string;
  domain: string;
}

export type ChatStreamEvent =
  | {
      type: 'started';
      conversationId: string;
      userMessage: Message | null;
      assistantMessage: Message;
    }
  | {
      type: 'delta';
      conversationId: string;
      messageId: string;
      text: string;
    }
  | {
      type: 'ttsAudio';
      conversationId: string;
      chunk: TtsAudioChunkEvent;
    }
  | {
      type: 'contextTrimmed';
      conversationId: string;
      droppedMessages: number;
      estimatedTokens: number;
      ctxLimit: number;
    }
  | {
      type: 'toolApprovalRequired';
      conversationId: string;
      callId: string;
      serverId: string;
      serverName: string;
      toolName: string;
      argumentsJson: string;
    }
  | {
      type: 'toolCallResult';
      conversationId: string;
      callId: string;
      serverName: string;
      toolName: string;
      approved: boolean;
      isError: boolean;
      output: string;
    }
  | {
      type: 'completed';
      conversationId: string;
      message: Message;
      cancelled: boolean;
    }
  | {
      type: 'error';
      conversationId: string;
      messageId: string | null;
      partialContent?: string | null;
      error: ErrorPayload;
    };
