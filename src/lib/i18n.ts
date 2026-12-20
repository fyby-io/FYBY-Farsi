export type Locale = 'fa' | 'en';

export interface Dictionary {
  // Core existing keys (100% backwards-compatible)
  appName: string;
  appSubtitle: string;
  newChat: string;
  searchPlaceholder: string;
  searchNoResults: string;
  modelsAndHardware: string;
  persianVoice: string;
  imageStudio: string;
  knowledgeBase: string;
  exportDataset: string;
  settings: string;
  noModelLoaded: string;
  loadModelPrompt: string;
  readyLocal: string;
  streamingStatus: string;
  ttsActive: string;
  composerPlaceholder: string;
  send: string;
  stop: string;
  autoSpeak: string;
  readAloud: string;
  copy: string;
  copied: string;
  edit: string;
  save: string;
  cancel: string;
  regenerate: string;
  starForSft: string;
  starredForSft: string;
  editedBadge: string;
  deleteChat: string;
  renameChat: string;
  welcomeGreeting: string;
  welcomeTagline: string;
  starters: { title: string; prompt: string }[];
  vramOomTitle: string;
  vramOomRecoverBtn: string;
  tokensPerSec: string;
  loraActiveBadge: string;
  visionActiveBadge: string;
  offlineBadge: string;

  // Sidebar, pin, archive, export & chat controls
  pinnedSection: string;
  pinChat: string;
  unpinChat: string;
  archiveChat: string;
  unarchiveChat: string;
  activeChatsTab: string;
  archivedChatsTab: string;
  noArchivedChats: string;
  exportMarkdown: string;
  clearChat: string;
  clearChatConfirmTitle: string;
  clearChatConfirmDesc: string;
  chatSettings: string;
  systemPromptOverride: string;
  systemPromptPlaceholder: string;
  resetToDefault: string;
  searching: string;
  searchMatches: string;
  deleteChatConfirmTitle: string;
  deleteChatConfirmDesc: string;
  undo: string;
  chatDeletedUndo: string;

  // Message actions & telemetry
  saveAndResend: string;
  deleteMessage: string;
  deleteMessageConfirmTitle: string;
  deleteMessageConfirmDesc: string;
  jumpToLatest: string;
  streamingBelow: string;
  tokensUnit: string;
  elapsedSeconds: string;

  // Composer, prompt templates, attachments & context meter
  composerPlaceholderCtrlEnter: string;
  promptTemplates: string;
  promptTemplatesSearch: string;
  saveAsTemplate: string;
  templateTitlePlaceholder: string;
  insertTemplate: string;
  noTemplatesMatch: string;
  customTemplateBadge: string;
  attachFile: string;
  dropFilesHere: string;
  removeAttachment: string;
  fileTooLarge: string;
  documentTooLarge: string;
  unsupportedFileType: string;
  extractingDocument: string;
  documentModeFullText: string;
  documentModeRetrieval: string;
  pdfScannedError: string;
  pdfEncryptedError: string;
  documentExtractFailed: string;
  sectionsUnit: string;
  contextUsage: string;
  contextWarning: string;
  charactersUnit: string;
  linesUnit: string;
  recallLastPromptHint: string;

  // Command palette & shortcuts
  commandPalette: string;
  commandPalettePlaceholder: string;
  commandPaletteEmpty: string;
  commandsSection: string;
  conversationsSection: string;
  shortcutsTitle: string;
  shortcutsSubtitle: string;

  // Notification center & actions
  notifications: string;
  notificationsEmpty: string;
  markAllRead: string;
  clearAll: string;
  filterAll: string;
  filterErrors: string;
  filterDownloads: string;
  filterChats: string;
  sendTestNotification: string;
  testNotificationTitle: string;
  testNotificationBody: string;
  replyCompletedTitle: string;
  switchToChat: string;
  retry: string;
  openModels: string;
  openVoices: string;
  recoverVram: string;
  desktopPermission: string;
  permissionGranted: string;
  permissionDenied: string;
  permissionDefault: string;
  requestPermission: string;

  // Settings tabs & power-user preferences
  settingsTabAppearance: string;
  settingsTabChat: string;
  settingsTabHardware: string;
  settingsTabNotifications: string;
  settingsTabData: string;
  fontSize: string;
  fontSizeSm: string;
  fontSizeMd: string;
  fontSizeLg: string;
  sendKey: string;
  sendKeyEnter: string;
  sendKeyCtrlEnter: string;
  autoScroll: string;
  showTokenMetrics: string;
  confirmBeforeDelete: string;
  defaultSystemPrompt: string;
  generationDefaults: string;
  temperature: string;
  topP: string;
  repeatPenalty: string;
  maxTokens: string;
  maxTokensUnlimited: string;
  autoLoadLastModel: string;
  sidecarLogs: string;
  copyLogs: string;
  refreshLogs: string;
  noLogsYet: string;
  notificationsEnabled: string;
  notifyOnGenerationComplete: string;
  notifyOnDownloadComplete: string;
  notificationSound: string;
  toastDuration: string;
  secondsUnit: string;
  storageStats: string;
  openDataFolder: string;
  exportSettings: string;
  importSettings: string;
  resetAllSettings: string;
  resetSettingsConfirmTitle: string;
  resetSettingsConfirmDesc: string;
  databaseSize: string;
  modelsSize: string;
  voicesSize: string;
  exportsSize: string;
  totalSize: string;
  conversationsCount: string;
  messagesCount: string;
  starredCount: string;

  // Common labels
  confirm: string;
  close: string;
  delete: string;
  refresh: string;
  loading: string;

  // Reasoning / thinking, plain copy & error recovery
  thinkingLabel: string;
  thinkingLive: string;
  copyPlainText: string;
  copiedPlainText: string;
  clipboardFailed: string;
  generationFailed: string;
  generationInterrupted: string;
  retryTurn: string;
  contextTrimmedTitle: string;
  contextTrimmedBody: string;

  // Providers, local engine hardening, storage backups & TTS
  providerPreset: string;
  resolvedEndpoint: string;
  fetchModels: string;
  showApiKey: string;
  hideApiKey: string;
  clearApiKey: string;
  binaryMissing: string;
  binaryReady: string;
  verifiedBackend: string;
  driverOutdatedWarning: string;
  noMmapLabel: string;
  hfTokenLabel: string;
  hfMirrorLabel: string;
  singleDollarMathLabel: string;
  partialDownloads: string;
  cleanPartialDownloads: string;
  cancelDownload: string;
  freeDiskSpace: string;
  backupDatabase: string;
  exportChatHistory: string;
  importChatHistory: string;
  alsoDeleteModelFile: string;
  ttsSynthesizingNext: string;
  pasteInline: string;
  imagePasteNotSupported: string;
  activeWorkCloseWarning: string;
}

const FA: Dictionary = {
  appName: 'فای بای',
  appSubtitle: 'ایستگاه هوش مصنوعی فارسی و آفلاین',
  newChat: 'گفت‌وگوی جدید',
  searchPlaceholder: 'جستجو در تمام گفت‌وگوها…',
  searchNoResults: 'نتیجه‌ای یافت نشد.',
  modelsAndHardware: 'مدل‌ها و سخت‌افزار',
  persianVoice: 'گفتار فارسی (TTS)',
  imageStudio: 'استودیو تصویر',
  knowledgeBase: 'دانش محلی',
  exportDataset: 'خروجی دیتاست آموزش',
  settings: 'تنظیمات',
  noModelLoaded: 'مدلی بارگذاری نشده',
  loadModelPrompt: 'انتخاب یا دانلود مدل فارسی',
  readyLocal: 'آماده (آفلاین)',
  streamingStatus: 'در حال نگارش…',
  ttsActive: 'در حال خوانش فارسی',
  composerPlaceholder: 'به فای بای پیام دهید…',
  send: 'ارسال',
  stop: 'توقف',
  autoSpeak: 'خوانش خودکار',
  readAloud: 'خوانش با صدای فارسی',
  copy: 'کپی',
  copied: 'کپی شد',
  edit: 'ویرایش',
  save: 'ذخیره',
  cancel: 'انصراف',
  regenerate: 'پاسخ مجدد',
  starForSft: 'نشان‌دار برای آموزش (SFT)',
  starredForSft: 'ذخیره‌شده برای دیتاست SFT',
  editedBadge: 'ویرایش‌شده',
  deleteChat: 'حذف گفت‌وگو',
  renameChat: 'تغییر عنوان',
  welcomeGreeting: 'فای بای',
  welcomeTagline: 'دستیار هوشمند آفلاین فارسی — امن، سریع و آماده برای مدل‌های اختصاصی شما',
  starters: [
    {
      title: 'نگارش و ویرایش فارسی',
      prompt: 'یک ایمیل رسمی و محترمانه به زبان فارسی برای معرفی پروژه هوش مصنوعی محلی ما بنویس.',
    },
    {
      title: 'کدنویسی دوزبانه',
      prompt:
        'یک تابع بهینه در Rust برای خواندن فایل‌های JSONL و پالایش متن فارسی با حفظ نیم‌فاصله بنویس.',
    },
    {
      title: 'تحلیل و خلاصه‌سازی',
      prompt:
        'مزایای اجرای مدل‌های زبانی محلی با فرمت GGUF و آداپتور LoRA نسبت به سرویس‌های ابری چیست؟',
    },
    {
      title: 'ریاضی و فرمول‌نویسی',
      prompt:
        'مکانیزم توجه (Scaled Dot-Product Attention) را به زبان ساده فارسی همراه با فرمول ریاضی توضیح بده.',
    },
  ],
  vramOomTitle: 'کمبود حافظه گرافیکی (VRAM OOM)',
  vramOomRecoverBtn: 'بازیابی خودکار (کاهش لایه‌های GPU + KV q8_0)',
  tokensPerSec: 'توکن/ثانیه',
  loraActiveBadge: 'LoRA فعال',
  visionActiveBadge: 'بینایی (mmproj)',
  offlineBadge: '۱۰۰٪ محلی',

  // Sidebar, pin, archive, export & chat controls
  pinnedSection: 'سنجاق‌شده‌ها',
  pinChat: 'سنجاق کردن',
  unpinChat: 'برداشتن سنجاق',
  archiveChat: 'بایگانی کردن',
  unarchiveChat: 'بازگردانی از بایگانی',
  activeChatsTab: 'فعال',
  archivedChatsTab: 'بایگانی‌شده',
  noArchivedChats: 'هیچ گفت‌وگوی بایگانی‌شده‌ای وجود ندارد.',
  exportMarkdown: 'خروجی Markdown',
  clearChat: 'پاک کردن پیام‌ها',
  clearChatConfirmTitle: 'پاک کردن تمام پیام‌های گفت‌وگو',
  clearChatConfirmDesc: 'تمام پیام‌های این گفت‌وگو حذف می‌شوند و قابل بازگردانی نیستند. ادامه می‌دهید؟',
  chatSettings: 'تنظیمات این گفت‌وگو',
  systemPromptOverride: 'پرامپت سیستمی اختصاصی این گفت‌وگو',
  systemPromptPlaceholder: 'دستورالعمل اختصاصی برای رفتار مدل در این گفت‌وگو… (خالی = پیش‌فرض)',
  resetToDefault: 'بازگشت به پیش‌فرض',
  searching: 'در حال جستجو…',
  searchMatches: 'نتیجه',
  deleteChatConfirmTitle: 'حذف گفت‌وگو',
  deleteChatConfirmDesc: 'آیا مطمئن هستید که می‌خواهید این گفت‌وگو و تمام پیام‌های آن را حذف کنید؟',
  undo: 'واگرد',
  chatDeletedUndo: 'گفت‌وگو حذف شد.',

  // Message actions & telemetry
  saveAndResend: 'ذخیره و ارسال مجدد (شاخه جدید)',
  deleteMessage: 'حذف پیام',
  deleteMessageConfirmTitle: 'حذف پیام',
  deleteMessageConfirmDesc: 'این پیام از تاریخچه گفت‌وگو حذف خواهد شد. ادامه می‌دهید؟',
  jumpToLatest: 'آخرین پیام',
  streamingBelow: 'پاسخ جدید در حال نگارش است',
  tokensUnit: 'توکن',
  elapsedSeconds: 'ثانیه',

  // Composer, prompt templates, attachments & context meter
  composerPlaceholderCtrlEnter: 'پیام خود را بنویسید… (Ctrl+Enter برای ارسال، Enter برای خط جدید)',
  promptTemplates: 'الگوهای آماده پرامپت',
  promptTemplatesSearch: 'جستجو در الگوهای فارسی و انگلیسی…',
  saveAsTemplate: 'ذخیره متن فعلی به‌عنوان الگو',
  templateTitlePlaceholder: 'عنوان الگوی سفارشی…',
  insertTemplate: 'درج الگو',
  noTemplatesMatch: 'الگویی با این عبارت یافت نشد.',
  customTemplateBadge: 'سفارشی',
  attachFile: 'پیوست تصویر، PDF، DOCX، فایل متنی یا کد',
  dropFilesHere: 'تصویر، PDF، DOCX، فایل متنی یا کد را اینجا رها کنید',
  removeAttachment: 'حذف پیوست',
  fileTooLarge: 'حجم فایل بیشتر از حد مجاز است (حداکثر ۵۱۲ کیلوبایت).',
  documentTooLarge: 'حجم فایل PDF یا DOCX بیش از حد مجاز ۱۵ مگابایت است.',
  unsupportedFileType:
    'فقط تصاویر (PNG/JPEG/WebP/GIF)، اسناد (PDF/DOCX) و فایل‌های متنی، کد، Markdown، JSON و CSV پشتیبانی می‌شوند.',
  extractingDocument: 'در حال استخراج متن سند…',
  documentModeFullText: 'متن کامل',
  documentModeRetrieval: 'بازیابی هوشمند FTS5',
  pdfScannedError:
    'متن قابل خواندنی در این PDF یافت نشد. اگر این فایل اسکن تصویری است، تصاویر صفحات آن را برای مدل بینایی پیوست کنید.',
  pdfEncryptedError: 'این فایل PDF رمزگذاری‌شده است و امکان استخراج متن آن وجود ندارد.',
  documentExtractFailed: 'استخراج متن سند ناموفق بود. ممکن است فایل خراب یا نامعتبر باشد.',
  sectionsUnit: 'بخش',
  contextUsage: 'مصرف پنجره بافت',
  contextWarning: 'نزدیک به سقف حافظه بافت مدل!',
  charactersUnit: 'نویسه',
  linesUnit: 'خط',
  recallLastPromptHint: 'کلید ↑ در کادر خالی برای فراخوانی آخرین پیام',

  // Command palette & shortcuts
  commandPalette: 'پالت فرمان',
  commandPalettePlaceholder: 'جستجوی فرمان یا گفت‌وگو… (مثلاً: مدل، تم، گفت‌وگوی جدید)',
  commandPaletteEmpty: 'موردی یافت نشد.',
  commandsSection: 'فرمان‌های سریع',
  conversationsSection: 'گفت‌وگوها',
  shortcutsTitle: 'کلیدهای میانبر صفحه‌کلید',
  shortcutsSubtitle: 'میانبرها در چیدمان فارسی و انگلیسی صفحه‌کلید عمل می‌کنند.',

  // Notification center & actions
  notifications: 'اعلان‌ها',
  notificationsEmpty: 'هیچ اعلانی ثبت نشده است.',
  markAllRead: 'علامت‌گذاری همه به‌عنوان خوانده‌شده',
  clearAll: 'پاک کردن همه',
  filterAll: 'همه',
  filterErrors: 'خطاها',
  filterDownloads: 'دانلود و مدل‌ها',
  filterChats: 'گفت‌وگوها',
  sendTestNotification: 'ارسال اعلان آزمایشی',
  testNotificationTitle: 'اعلان آزمایشی فای بای',
  testNotificationBody: 'سامانه اعلان‌ها و زنگ صوتی به‌درستی فعال است.',
  replyCompletedTitle: 'پاسخ آماده شد',
  switchToChat: 'رفتن به گفت‌وگو',
  retry: 'تلاش مجدد',
  openModels: 'باز کردن مدل‌ها',
  openVoices: 'تنظیمات صدا',
  recoverVram: 'بازیابی VRAM',
  desktopPermission: 'مجوز اعلان دسکتاپ',
  permissionGranted: 'فعال',
  permissionDenied: 'مسدود شده',
  permissionDefault: 'درخواست نشده',
  requestPermission: 'درخواست مجوز',

  // Settings tabs & power-user preferences
  settingsTabAppearance: 'ظاهر و زبان',
  settingsTabChat: 'گفت‌وگو و تولید',
  settingsTabHardware: 'سخت‌افزار و موتور',
  settingsTabNotifications: 'اعلان‌ها و صدا',
  settingsTabData: 'داده و میانبرها',
  fontSize: 'اندازه قلم',
  fontSizeSm: 'کوچک',
  fontSizeMd: 'متوسط',
  fontSizeLg: 'بزرگ',
  sendKey: 'کلید ارسال پیام',
  sendKeyEnter: 'Enter (خط جدید: Shift+Enter)',
  sendKeyCtrlEnter: 'Ctrl+Enter (خط جدید: Enter)',
  autoScroll: 'پیمایش خودکار هنگام نگارش پاسخ',
  showTokenMetrics: 'نمایش سرعت و آمار توکن‌ها',
  confirmBeforeDelete: 'تأیید پیش از حذف گفت‌وگو و پیام',
  defaultSystemPrompt: 'پرامپت سیستمی پیش‌فرض',
  generationDefaults: 'تنظیمات پیش‌فرض تولید پاسخ',
  temperature: 'دما (Temperature)',
  topP: 'نمونه‌برداری Top-P',
  repeatPenalty: 'جریمه تکرار',
  maxTokens: 'حداکثر توکن خروجی',
  maxTokensUnlimited: 'نامحدود (پیشنهادی)',
  autoLoadLastModel: 'بارگذاری خودکار آخرین مدل هنگام شروع برنامه',
  sidecarLogs: 'گزارش زنده موتور محلی (Sidecar Logs)',
  copyLogs: 'کپی گزارش‌ها',
  refreshLogs: 'بروزرسانی',
  noLogsYet: 'هنوز گزارشی از موتور محلی ثبت نشده است.',
  notificationsEnabled: 'فعال بودن سامانه اعلان‌ها',
  notifyOnGenerationComplete: 'اعلان هنگام اتمام پاسخ در پس‌زمینه',
  notifyOnDownloadComplete: 'اعلان هنگام اتمام دانلود مدل یا صدا',
  notificationSound: 'پخش زنگ صوتی ملایم اعلان',
  toastDuration: 'مدت نمایش اعلان‌های شناور',
  secondsUnit: 'ثانیه',
  storageStats: 'فضای ذخیره‌سازی محلی',
  openDataFolder: 'باز کردن پوشه داده‌ها',
  exportSettings: 'خروجی JSON تنظیمات',
  importSettings: 'ورود JSON تنظیمات',
  resetAllSettings: 'بازنشانی تمام تنظیمات',
  resetSettingsConfirmTitle: 'بازنشانی تمام تنظیمات به پیش‌فرض',
  resetSettingsConfirmDesc:
    'تمام تنظیمات ظاهری، تولید پاسخ و اعلان‌ها به حالت پیش‌فرض برمی‌گردند (گفت‌وگوها و مدل‌ها حفظ می‌شوند).',
  databaseSize: 'پایگاه داده گفت‌وگوها',
  modelsSize: 'مدل‌های محلی',
  voicesSize: 'بسته‌های صدای فارسی',
  exportsSize: 'فایل‌های خروجی',
  totalSize: 'مجموع فضا',
  conversationsCount: 'تعداد گفت‌وگوها',
  messagesCount: 'تعداد پیام‌ها',
  starredCount: 'نشان‌دارهای SFT',

  // Common labels
  confirm: 'تأیید',
  close: 'بستن',
  delete: 'حذف',
  refresh: 'بروزرسانی',
  loading: 'در حال بارگذاری…',

  // Reasoning / thinking, plain copy & error recovery
  thinkingLabel: 'فرآیند استدلال مدل',
  thinkingLive: 'در حال تفکر…',
  copyPlainText: 'کپی متن ساده',
  copiedPlainText: 'متن ساده کپی شد',
  clipboardFailed: 'دسترسی به کلیپ‌بورد با خطا مواجه شد.',
  generationFailed: 'تولید پاسخ متوقف یا با خطا مواجه شد',
  generationInterrupted: 'پاسخ ناتمام (متوقف‌شده)',
  retryTurn: 'تلاش مجدد',
  contextTrimmedTitle: 'فشرده‌سازی خودکار تاریخچه گفت‌وگو',
  contextTrimmedBody: 'برای جلوگیری از سرریز پنجره بافت، چند پیام قدیمی‌تر از درخواست مدل حذف شدند.',

  // Providers, local engine hardening, storage backups & TTS
  providerPreset: 'پیش‌تنظیم سرویس‌دهنده',
  resolvedEndpoint: 'نشانی نهایی درخواست',
  fetchModels: 'دریافت فهرست مدل‌ها',
  showApiKey: 'نمایش کلید API',
  hideApiKey: 'مخفی کردن کلید API',
  clearApiKey: 'حذف کلید API',
  binaryMissing: 'فایل اجرایی موتور یافت نشد',
  binaryReady: 'موتور محلی آماده است',
  verifiedBackend: 'شتاب‌دهنده تأییدشده',
  driverOutdatedWarning:
    'نسخه درایور NVIDIA قدیمی‌تر از 550.54 است؛ برای CUDA 12.4 درایور را بروزرسانی کنید.',
  noMmapLabel: 'غیرفعال کردن mmap (مناسب برای درایوهای خارجی یا کند)',
  hfTokenLabel: 'توکن دسترسی Hugging Face (اختیاری برای مدل‌های محدود)',
  hfMirrorLabel: 'آینه دانلود Hugging Face (اختیاری)',
  singleDollarMathLabel: 'فرمول ریاضی درون‌خطی با یک علامت دلار ($...$)',
  partialDownloads: 'فایل‌های دانلود نیمه‌تمام (.part)',
  cleanPartialDownloads: 'پاک‌سازی دانلودهای نیمه‌تمام',
  cancelDownload: 'لغو دانلود',
  freeDiskSpace: 'فضای خالی دیسک',
  backupDatabase: 'پشتیبان‌گیری آنی پایگاه داده',
  exportChatHistory: 'خروجی JSON کل تاریخچه گفت‌وگوها',
  importChatHistory: 'ورود JSON تاریخچه گفت‌وگوها',
  alsoDeleteModelFile: 'فایل GGUF مدل نیز از روی دیسک حذف شود',
  ttsSynthesizingNext: 'در حال ساخت صدای جمله بعدی…',
  pasteInline: 'درج مستقیم در کادر پیام',
  imagePasteNotSupported:
    'چسباندن تصویر در حال حاضر پشتیبانی نمی‌شود؛ لطفاً فایل متنی یا کد پیوست کنید.',
  activeWorkCloseWarning:
    'پاسخ یا دانلود فعال در حال انجام است. مطمئن هستید می‌خواهید برنامه را ببندید؟',
};

const EN: Dictionary = {
  appName: 'FYBY',
  appSubtitle: 'Offline Farsi-First AI Station',
  newChat: 'New Chat',
  searchPlaceholder: 'Search all conversations…',
  searchNoResults: 'No matching messages.',
  modelsAndHardware: 'Models & Hardware',
  persianVoice: 'Persian Voice (TTS)',
  imageStudio: 'Image Studio',
  knowledgeBase: 'Local Knowledge',
  exportDataset: 'Export SFT Dataset',
  settings: 'Settings',
  noModelLoaded: 'No Model Loaded',
  loadModelPrompt: 'Select or download a model',
  readyLocal: 'Ready (Offline)',
  streamingStatus: 'Generating…',
  ttsActive: 'Speaking Farsi',
  composerPlaceholder: 'Message FYBY…',
  send: 'Send',
  stop: 'Stop',
  autoSpeak: 'Auto-Speak',
  readAloud: 'Read Aloud (Farsi)',
  copy: 'Copy',
  copied: 'Copied',
  edit: 'Edit',
  save: 'Save',
  cancel: 'Cancel',
  regenerate: 'Regenerate',
  starForSft: 'Star for Fine-Tuning (SFT)',
  starredForSft: 'Curated for SFT Dataset',
  editedBadge: 'Edited',
  deleteChat: 'Delete chat',
  renameChat: 'Rename',
  welcomeGreeting: 'فای بای',
  welcomeTagline: 'Offline Farsi-first local AI station — private, fast, and LoRA-ready',
  starters: [
    {
      title: 'Persian writing',
      prompt: 'یک ایمیل رسمی و محترمانه به زبان فارسی برای معرفی پروژه هوش مصنوعی محلی ما بنویس.',
    },
    {
      title: 'Bilingual code',
      prompt:
        'Write an idiomatic Rust function that normalizes Persian text while preserving ZWNJ (U+200C).',
    },
    {
      title: 'Models & adapters',
      prompt: 'Explain how KV cache quantization (q8_0) and LoRA adapters work in llama.cpp.',
    },
    {
      title: 'Math & LaTeX',
      prompt: 'Explain Scaled Dot-Product Attention clearly with its LaTeX formula.',
    },
  ],
  vramOomTitle: 'GPU Memory Exhausted (VRAM OOM)',
  vramOomRecoverBtn: 'Auto-Recover (Lower GPU Layers + KV q8_0)',
  tokensPerSec: 'tok/s',
  loraActiveBadge: 'LoRA Active',
  visionActiveBadge: 'Vision (mmproj)',
  offlineBadge: '100% Local',

  // Sidebar, pin, archive, export & chat controls
  pinnedSection: 'Pinned',
  pinChat: 'Pin chat',
  unpinChat: 'Unpin chat',
  archiveChat: 'Archive chat',
  unarchiveChat: 'Restore from archive',
  activeChatsTab: 'Active',
  archivedChatsTab: 'Archived',
  noArchivedChats: 'No archived conversations yet.',
  exportMarkdown: 'Export Markdown',
  clearChat: 'Clear messages',
  clearChatConfirmTitle: 'Clear conversation messages',
  clearChatConfirmDesc: 'All messages in this conversation will be permanently removed. Continue?',
  chatSettings: 'Chat Settings',
  systemPromptOverride: 'Per-chat System Prompt Override',
  systemPromptPlaceholder: 'Custom instructions for this conversation… (empty = use default)',
  resetToDefault: 'Reset to default',
  searching: 'Searching…',
  searchMatches: 'matches',
  deleteChatConfirmTitle: 'Delete Conversation',
  deleteChatConfirmDesc:
    'Are you sure you want to permanently delete this conversation and all its messages?',
  undo: 'Undo',
  chatDeletedUndo: 'Conversation deleted.',

  // Message actions & telemetry
  saveAndResend: 'Save & Resend (New Branch)',
  deleteMessage: 'Delete message',
  deleteMessageConfirmTitle: 'Delete Message',
  deleteMessageConfirmDesc: 'This message will be removed from the conversation history. Continue?',
  jumpToLatest: 'Latest',
  streamingBelow: 'New tokens streaming below',
  tokensUnit: 'tokens',
  elapsedSeconds: 's',

  // Composer, prompt templates, attachments & context meter
  composerPlaceholderCtrlEnter: 'Write a message… (Ctrl+Enter to send, Enter for newline)',
  promptTemplates: 'Prompt Templates',
  promptTemplatesSearch: 'Search Persian & English templates…',
  saveAsTemplate: 'Save current text as template',
  templateTitlePlaceholder: 'Custom template title…',
  insertTemplate: 'Insert template',
  noTemplatesMatch: 'No templates match your search.',
  customTemplateBadge: 'Custom',
  attachFile: 'Attach image, PDF, DOCX, text, or code file',
  dropFilesHere: 'Drop images, PDF, DOCX, text, or code files here',
  removeAttachment: 'Remove attachment',
  fileTooLarge: 'File exceeds the 512 KB limit for local context attachments.',
  documentTooLarge: 'PDF or DOCX file exceeds the 15 MB limit.',
  unsupportedFileType:
    'Only images (PNG/JPEG/WebP/GIF), documents (PDF/DOCX), and text, code, Markdown, JSON, and CSV files are supported.',
  extractingDocument: 'Extracting document text…',
  documentModeFullText: 'Full text',
  documentModeRetrieval: 'FTS5 Retrieval',
  pdfScannedError:
    'No readable text layer found in this PDF. If it is a scanned image-only PDF, attach page images for vision models instead.',
  pdfEncryptedError: 'This PDF is encrypted or password-protected and cannot be read.',
  documentExtractFailed:
    'Failed to extract document text. The file may be corrupted or unsupported.',
  sectionsUnit: 'sections',
  contextUsage: 'Context window usage',
  contextWarning: 'Approaching model context limit!',
  charactersUnit: 'chars',
  linesUnit: 'lines',
  recallLastPromptHint: 'Press ↑ in empty composer to recall your last prompt',

  // Command palette & shortcuts
  commandPalette: 'Command Palette',
  commandPalettePlaceholder: 'Search commands or conversations… (e.g. models, theme, new chat)',
  commandPaletteEmpty: 'No matching commands or chats.',
  commandsSection: 'Quick Commands',
  conversationsSection: 'Conversations',
  shortcutsTitle: 'Keyboard Shortcuts',
  shortcutsSubtitle: 'Shortcuts work seamlessly on both Persian and English keyboard layouts.',

  // Notification center & actions
  notifications: 'Notifications',
  notificationsEmpty: 'No notifications yet.',
  markAllRead: 'Mark all read',
  clearAll: 'Clear all',
  filterAll: 'All',
  filterErrors: 'Errors',
  filterDownloads: 'Downloads & Models',
  filterChats: 'Chats',
  sendTestNotification: 'Send Test Notification',
  testNotificationTitle: 'FYBY Test Notification',
  testNotificationBody: 'Notifications and gentle audio chimes are working properly.',
  replyCompletedTitle: 'Reply completed',
  switchToChat: 'Switch to chat',
  retry: 'Retry',
  openModels: 'Open Models',
  openVoices: 'Open Voices',
  recoverVram: 'Recover VRAM',
  desktopPermission: 'Desktop Notification Permission',
  permissionGranted: 'Granted',
  permissionDenied: 'Denied',
  permissionDefault: 'Not requested',
  requestPermission: 'Request Permission',

  // Settings tabs & power-user preferences
  settingsTabAppearance: 'Appearance & Locale',
  settingsTabChat: 'Chat & Generation',
  settingsTabHardware: 'Hardware & Engine',
  settingsTabNotifications: 'Notifications & Sound',
  settingsTabData: 'Data & Shortcuts',
  fontSize: 'Font Size',
  fontSizeSm: 'Small',
  fontSizeMd: 'Medium',
  fontSizeLg: 'Large',
  sendKey: 'Send Shortcut',
  sendKeyEnter: 'Enter (newline: Shift+Enter)',
  sendKeyCtrlEnter: 'Ctrl+Enter (newline: Enter)',
  autoScroll: 'Auto-scroll while streaming',
  showTokenMetrics: 'Show token count & tok/s metrics',
  confirmBeforeDelete: 'Confirm before deleting chats & messages',
  defaultSystemPrompt: 'Default System Prompt',
  generationDefaults: 'Default Sampling Parameters',
  temperature: 'Temperature',
  topP: 'Top-P',
  repeatPenalty: 'Repeat Penalty',
  maxTokens: 'Max Output Tokens',
  maxTokensUnlimited: 'Unlimited (Recommended)',
  autoLoadLastModel: 'Auto-load last used model on startup',
  sidecarLogs: 'Live Engine Diagnostics (Sidecar Logs)',
  copyLogs: 'Copy Logs',
  refreshLogs: 'Refresh',
  noLogsYet: 'No engine logs recorded yet.',
  notificationsEnabled: 'Enable Notifications',
  notifyOnGenerationComplete: 'Notify when background reply completes',
  notifyOnDownloadComplete: 'Notify when model/voice download completes',
  notificationSound: 'Play subtle chime sound',
  toastDuration: 'Toast Display Duration',
  secondsUnit: 's',
  storageStats: 'Local Storage Usage',
  openDataFolder: 'Open Data Folder',
  exportSettings: 'Export Settings JSON',
  importSettings: 'Import Settings JSON',
  resetAllSettings: 'Reset All Settings',
  resetSettingsConfirmTitle: 'Reset all settings to defaults',
  resetSettingsConfirmDesc:
    'Appearance, generation, and notification preferences will be reset (your chats and models stay safe).',
  databaseSize: 'Conversations DB',
  modelsSize: 'Local Models',
  voicesSize: 'Persian Voices',
  exportsSize: 'Exports',
  totalSize: 'Total Disk Usage',
  conversationsCount: 'Conversations',
  messagesCount: 'Messages',
  starredCount: 'Starred (SFT)',

  // Common labels
  confirm: 'Confirm',
  close: 'Close',
  delete: 'Delete',
  refresh: 'Refresh',
  loading: 'Loading…',

  // Reasoning / thinking, plain copy & error recovery
  thinkingLabel: 'Model reasoning',
  thinkingLive: 'Thinking…',
  copyPlainText: 'Copy plain text',
  copiedPlainText: 'Plain text copied',
  clipboardFailed: 'Failed to copy to clipboard.',
  generationFailed: 'Response generation failed',
  generationInterrupted: 'Interrupted (partial reply)',
  retryTurn: 'Retry',
  contextTrimmedTitle: 'Conversation history trimmed',
  contextTrimmedBody: 'Older turns were omitted to stay within the model context window.',

  // Providers, local engine hardening, storage backups & TTS
  providerPreset: 'Provider Preset',
  resolvedEndpoint: 'Resolved Endpoint',
  fetchModels: 'Fetch Models',
  showApiKey: 'Show API key',
  hideApiKey: 'Hide API key',
  clearApiKey: 'Clear API key',
  binaryMissing: 'Engine binary missing',
  binaryReady: 'Local engine ready',
  verifiedBackend: 'Verified backend',
  driverOutdatedWarning: 'NVIDIA driver is older than 550.54; update driver for CUDA 12.4.',
  noMmapLabel: 'Disable mmap (--no-mmap, for slow or external drives)',
  hfTokenLabel: 'Hugging Face Access Token (optional, for gated models)',
  hfMirrorLabel: 'Hugging Face Mirror Base URL (optional)',
  singleDollarMathLabel: 'Enable single-dollar ($...$) inline math',
  partialDownloads: 'Incomplete Downloads (.part)',
  cleanPartialDownloads: 'Clean Incomplete Downloads',
  cancelDownload: 'Cancel Download',
  freeDiskSpace: 'Free Disk Space',
  backupDatabase: 'Hot SQLite Backup',
  exportChatHistory: 'Export Full Chat History (JSON)',
  importChatHistory: 'Import Chat History (JSON)',
  alsoDeleteModelFile: 'Also delete GGUF model file from disk',
  ttsSynthesizingNext: 'Synthesizing next sentence…',
  pasteInline: 'Paste inline',
  imagePasteNotSupported: 'Image paste is not supported yet; please attach a text or code file.',
  activeWorkCloseWarning:
    'Active generation or download in progress. Are you sure you want to close?',
};

export function getDict(locale: Locale): Dictionary {
  return locale === 'fa' ? FA : EN;
}
