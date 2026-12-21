use serde::Serialize;
use thiserror::Error;

/// Structured error codes returned to the frontend for localized Persian UX
/// and automated recovery flows (such as VRAM OOM fallback).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    VramOom,
    ContextLengthExceeded,
    InsufficientDiskSpace,
    StreamTimeout,
    SidecarNotFound,
    SidecarStartFailed,
    SidecarNotRunning,
    ModelNotFound,
    InvalidGguf,
    DownloadFailed,
    ChecksumMismatch,
    Cancelled,
    TtsBinaryNotFound,
    TtsVoiceNotInstalled,
    TtsSynthesisFailed,
    ImageBinaryNotFound,
    ImageModelNotInstalled,
    ImageGenFailed,
    DatabaseError,
    ProviderError,
    IoError,
    InvalidInput,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: ErrorCode,
    pub message: String,
    pub message_fa: String,
    pub recoverable: bool,
    pub suggestion_fa: Option<String>,
    pub suggestion_en: Option<String>,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("VRAM out of memory: {detail}")]
    VramOom {
        detail: String,
        suggested_ngl: Option<u32>,
        suggested_ctx: Option<u32>,
    },

    #[error("Context length exceeded: prompt ~{prompt_tokens} tokens exceeds limit {ctx_limit}")]
    ContextLengthExceeded {
        prompt_tokens: usize,
        ctx_limit: usize,
    },

    #[error("Insufficient disk space: required {required_mb} MB, available {available_mb} MB")]
    InsufficientDiskSpace { required_mb: u64, available_mb: u64 },

    #[error("Response stream timed out waiting for tokens")]
    StreamTimeout,

    #[error("Sidecar executable not found: {0}")]
    SidecarNotFound(String),

    #[error("Sidecar failed to start: {0}")]
    SidecarStartFailed(String),

    #[error("No local model is currently loaded")]
    SidecarNotRunning,

    #[error("Model not found: {0}")]
    ModelNotFound(String),

    #[error("Invalid GGUF file: {0}")]
    InvalidGguf(String),

    #[error("Download failed: {0}")]
    DownloadFailed(String),

    #[error("SHA-256 verification failed: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Local TTS binary not found: {0}")]
    TtsBinaryNotFound(String),

    #[error("TTS voice pack not installed: {0}")]
    TtsVoiceNotInstalled(String),

    #[error("TTS synthesis failed: {0}")]
    TtsSynthesisFailed(String),

    #[error("Local image generation binary not found: {0}")]
    ImageBinaryNotFound(String),

    #[error("Image generation model not installed: {0}")]
    ImageModelNotInstalled(String),

    #[error("Image generation failed: {0}")]
    ImageGenFailed(String),

    #[error("Database error: {0}")]
    Database(String),

    #[error("Inference provider error: {0}")]
    Provider(String),

    #[error("I/O error: {0}")]
    Io(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::StorageFull
            || matches!(err.raw_os_error(), Some(112) | Some(28))
        {
            return Self::InsufficientDiskSpace {
                required_mb: 0,
                available_mb: 0,
            };
        }
        Self::Io(err.to_string())
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err.to_string())
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        Self::from_reqwest_error(&err)
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        Self::InvalidInput(err.to_string())
    }
}

/// Decodes common Windows NTSTATUS / Win32 exit codes from sidecar crashes into
/// localized Persian diagnosis and recovery guidance.
pub fn describe_windows_exit_code(code: Option<i32>) -> Option<(&'static str, &'static str)> {
    let raw = code? as u32;
    match raw {
        0xC0000135 => Some((
            "یک فایل DLL ضروری (مانند کتابخانه Visual C++ یا CUDA) در سیستم یافت نشد (0xC0000135).",
            "بسته Microsoft Visual C++ Redistributable 2015-2022 (x64) یا بسته CUDA را نصب کنید، یا موتور را روی Vulkan/CPU بگذارید.",
        )),
        0xC000001D => Some((
            "پردازنده سیستم از دستورالعمل‌های برداری این نسخه موتور پشتیبانی نمی‌کند (0xC000001D / Illegal Instruction).",
            "نسخه سازگار با پردازنده خود (بدون AVX-512) از llama-server.exe را در پوشه bin قرار دهید.",
        )),
        0xC0E90002 | 225 => Some((
            "اجرای فایل موتور توسط Windows Defender یا Smart App Control مسدود شد.",
            "پوشه داده‌های فای بای (%LOCALAPPDATA%\\FYBY) را در استثناهای Windows Security قرار دهید.",
        )),
        5 => Some((
            "دسترسی سیستم به فایل اجرایی موتور رد شد (Access Denied).",
            "آنتی‌ویروس یا مجوزهای پوشه bin/backends را بررسی کنید.",
        )),
        _ => None,
    }
}

/// Extracts a concise provider error message from JSON responses like
/// `{"error": {"message": "..."}}` or `{"message": "..."}`.
pub fn extract_provider_error_detail(body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message").or_else(|| e.as_str().map(|_| e)))
            .and_then(|m| m.as_str())
        {
            return msg.trim().to_string();
        }
        if let Some(msg) = val.get("message").and_then(|m| m.as_str()) {
            return msg.trim().to_string();
        }
    }
    body.trim().chars().take(320).collect()
}

/// Detects context-window overflow payloads across llama.cpp, OpenAI, Ollama, and Anthropic.
pub fn detect_context_exceeded(body: &str) -> Option<(usize, usize)> {
    let lower = body.to_ascii_lowercase();
    let is_ctx_err = lower.contains("exceed_context_size_error")
        || lower.contains("context_length_exceeded")
        || lower.contains("maximum context length")
        || lower.contains("exceeds the available context size")
        || lower.contains("prompt is too long")
        || (lower.contains("n_ctx") && (lower.contains("exceed") || lower.contains("too large")));
    if !is_ctx_err {
        return None;
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        let err_obj = val.get("error").unwrap_or(&val);
        let prompt_tokens = err_obj
            .get("n_prompt_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let ctx_limit = err_obj.get("n_ctx").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        return Some((prompt_tokens, ctx_limit));
    }

    Some((0, 0))
}

impl AppError {
    pub fn from_reqwest_error(err: &reqwest::Error) -> Self {
        if err.is_timeout() {
            return Self::StreamTimeout;
        }
        let raw = err.to_string();
        if err.is_connect() {
            return Self::Provider(format!("CONNECTION_REFUSED: {raw}"));
        }
        Self::Provider(raw)
    }

    pub fn from_http_status(status: u16, body: &str) -> Self {
        if let Some((prompt_tokens, ctx_limit)) = detect_context_exceeded(body) {
            return Self::ContextLengthExceeded {
                prompt_tokens,
                ctx_limit,
            };
        }
        let detail = extract_provider_error_detail(body);
        if detail.is_empty() {
            Self::Provider(format!("HTTP {status}"))
        } else {
            Self::Provider(format!("HTTP {status}: {detail}"))
        }
    }

    pub fn to_payload(&self) -> ErrorPayload {
        match self {
            AppError::VramOom {
                detail,
                suggested_ngl,
                suggested_ctx,
            } => {
                let (suggestion_fa, suggestion_en) = match (suggested_ngl, suggested_ctx) {
                    (Some(ngl), Some(ctx)) => (
                        Some(format!(
                            "پیشنهاد بازیابی خودکار: کاهش لایه‌های گرافیکی به {ngl}، طول زمینه به {ctx} و فعال‌سازی فشرده‌سازی حافظه KV (q8_0)."
                        )),
                        Some(format!(
                            "Auto-recovery suggestion: lower GPU layers to {ngl}, set context to {ctx}, and enable q8_0 KV cache compression."
                        )),
                    ),
                    (Some(ngl), None) => (
                        Some(format!(
                            "پیشنهاد بازیابی خودکار: کاهش لایه‌های گرافیکی (-ngl) به {ngl} یا انتخاب مدل سبک‌تر (Q4_K_M)."
                        )),
                        Some(format!(
                            "Auto-recovery suggestion: reduce GPU layers (-ngl) to {ngl} or choose a lighter Q4_K_M quantization."
                        )),
                    ),
                    _ => (
                        Some(
                            "پیشنهاد: کاهش لایه‌های گرافیکی (-ngl)، فعال‌سازی KV Cache q8_0 یا استفاده از نسخه Q4_K_M مدل."
                                .to_string(),
                        ),
                        Some(
                            "Suggestion: reduce GPU layers (-ngl), enable q8_0 KV cache, or use a lighter Q4_K_M model."
                                .to_string(),
                        ),
                    ),
                };
                ErrorPayload {
                    code: ErrorCode::VramOom,
                    message: format!("VRAM out of memory: {detail}"),
                    message_fa: "حافظه کارت گرافیک (VRAM) برای این مدل و طول زمینه کافی نیست."
                        .to_string(),
                    recoverable: true,
                    suggestion_fa,
                    suggestion_en,
                }
            }
            AppError::ContextLengthExceeded {
                prompt_tokens,
                ctx_limit,
            } => {
                let detail_fa = if *prompt_tokens > 0 && *ctx_limit > 0 {
                    format!(
                        "طول گفت‌وگو (حدود {prompt_tokens} توکن) از سقف پنجره زمینه مدل ({ctx_limit} توکن) بیشتر شده است."
                    )
                } else {
                    "طول پیام یا تاریخچه گفت‌وگو از سقف پنجره زمینه (Context Window) مدل فراتر رفته است."
                        .to_string()
                };
                ErrorPayload {
                    code: ErrorCode::ContextLengthExceeded,
                    message: self.to_string(),
                    message_fa: detail_fa,
                    recoverable: true,
                    suggestion_fa: Some(
                        "یک گفت‌وگوی جدید باز کنید، فایل پیوست را کوتاه‌تر کنید، یا طول زمینه (ctx_size) مدل را در مدیریت مدل‌ها افزایش دهید."
                            .to_string(),
                    ),
                    suggestion_en: Some(
                        "Start a new chat, shorten the attached file, or raise the model context window (ctx_size) in Models & Hardware."
                            .to_string(),
                    ),
                }
            }
            AppError::InsufficientDiskSpace {
                required_mb,
                available_mb,
            } => {
                let msg_fa = if *required_mb > 0 {
                    format!(
                        "فضای آزاد دیسک کافی نیست (نیاز: حدود {required_mb} مگابایت، موجود: {available_mb} مگابایت)."
                    )
                } else {
                    "فضای آزاد دیسک سیستم پر شده است و امکان نوشتن فایل وجود ندارد.".to_string()
                };
                ErrorPayload {
                    code: ErrorCode::InsufficientDiskSpace,
                    message: self.to_string(),
                    message_fa: msg_fa,
                    recoverable: true,
                    suggestion_fa: Some(
                        "در بخش «تنظیمات ← داده‌ها و پشتیبان‌گیری» دانلودهای ناتمام را پاک کنید یا فضای دیسک را آزاد نمایید."
                            .to_string(),
                    ),
                    suggestion_en: Some(
                        "Clean up partial downloads under Settings → Data & Backup or free up disk space."
                            .to_string(),
                    ),
                }
            }
            AppError::StreamTimeout => ErrorPayload {
                code: ErrorCode::StreamTimeout,
                message: self.to_string(),
                message_fa: "زمان انتظار برای دریافت پاسخ از موتور هوش مصنوعی به پایان رسید."
                    .to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "اتصال اینترنت/پروکسی، سلامت سرور راه دور یا وضعیت بارگذاری مدل محلی را بررسی کرده و دوباره تلاش کنید."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "Check your network/proxy connection, remote server health, or local model load state and try again."
                        .to_string(),
                ),
            },
            AppError::SidecarNotFound(path) => ErrorPayload {
                code: ErrorCode::SidecarNotFound,
                message: format!("llama-server binary not found ({path})"),
                message_fa: "فایل اجرایی موتور محلی (llama-server.exe) یافت نشد.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "فایل llama-server.exe را در پوشه bin برنامه قرار دهید یا از تنظیمات، مسیر موتور محلی را مشخص کنید."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "Place llama-server in the app's bin directory or set the local engine binary path in Settings."
                        .to_string(),
                ),
            },
            AppError::SidecarStartFailed(msg) => {
                let lower = msg.to_ascii_lowercase();
                let (message_fa, suggestion_fa, suggestion_en) =
                    if lower.contains("0xc0000135") || lower.contains("-1073741515") {
                        (
                            "اجرای موتور محلی به دلیل نبود فایل DLL (مانند Visual C++ یا CUDA) ناموفق بود."
                                .to_string(),
                            Some(
                                "بسته Microsoft Visual C++ Redistributable (x64) یا CUDA Pack را نصب کنید، یا در تنظیمات سخت‌افزار بک‌اند Vulkan/CPU را انتخاب کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Install Microsoft Visual C++ Redistributable (x64) or the CUDA Pack, or switch the backend to Vulkan/CPU in Settings."
                                    .to_string(),
                            ),
                        )
                    } else if lower.contains("0xc000001d") || lower.contains("-1073741795") {
                        (
                            "فایل اجرایی موتور با مجموعه دستورالعمل‌های پردازنده شما سازگار نیست."
                                .to_string(),
                            Some(
                                "نسخه استانداردتر llama-server.exe (سازگار با CPU شما) را جایگزین کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Replace llama-server with a build matching your CPU instruction set (without AVX-512)."
                                    .to_string(),
                            ),
                        )
                    } else if lower.contains("0xc0e90002")
                        || lower.contains("os error 225")
                        || lower.contains("os error 5")
                        || lower.contains("defender")
                    {
                        (
                            "اجرای موتور محلی توسط سیستم امنیتی ویندوز (Defender / مجوز دسترسی) مسدود شد."
                                .to_string(),
                            Some(
                                "پوشه داده‌های فای بای را در استثناهای Windows Security اضافه کرده و دوباره امتحان کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Add the FYBY data folder (%LOCALAPPDATA%\\FYBY) to Windows Security exclusions and retry."
                                    .to_string(),
                            ),
                        )
                    } else {
                        (
                            format!("اجرای موتور محلی با خطا مواجه شد: {msg}"),
                            Some(
                                "تنظیمات کارت گرافیک (Vulkan/CUDA/CPU)، گزارش‌های موتور در تنظیمات و سلامت فایل مدل GGUF را بررسی کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Check GPU backend settings (Vulkan/CUDA/CPU), engine logs in Settings, and GGUF file integrity."
                                    .to_string(),
                            ),
                        )
                    };
                ErrorPayload {
                    code: ErrorCode::SidecarStartFailed,
                    message: msg.clone(),
                    message_fa,
                    recoverable: true,
                    suggestion_fa,
                    suggestion_en,
                }
            }
            AppError::SidecarNotRunning => ErrorPayload {
                code: ErrorCode::SidecarNotRunning,
                message: "No model is loaded in the local engine".to_string(),
                message_fa: "هنوز مدلی بارگذاری نشده است.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "از بخش «مدیریت مدل‌ها» یک مدل فارسی دانلود یا بارگذاری کنید.".to_string(),
                ),
                suggestion_en: Some(
                    "Download or load a local model from Models & Hardware.".to_string(),
                ),
            },
            AppError::ModelNotFound(id) => ErrorPayload {
                code: ErrorCode::ModelNotFound,
                message: format!("Model not found: {id}"),
                message_fa: "فایل مدل انتخاب‌شده در حافظه سیستم یافت نشد.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "بررسی کنید فایل GGUF جابه‌جا یا حذف نشده باشد.".to_string(),
                ),
                suggestion_en: Some(
                    "Verify that the GGUF file has not been moved or deleted.".to_string(),
                ),
            },
            AppError::InvalidGguf(reason) => ErrorPayload {
                code: ErrorCode::InvalidGguf,
                message: format!("Invalid GGUF file: {reason}"),
                message_fa: "فایل انتخاب‌شده یک فایل معتبر با فرمت GGUF نیست.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "فایل‌های خروجی استاندارد llama.cpp یا Unsloth با پسوند .gguf را انتخاب کنید (و از وجود همه بخش‌های split-GGUF مطمئن شوید)."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "Select a valid llama.cpp or Unsloth .gguf file (and ensure all split-GGUF shards are present)."
                        .to_string(),
                ),
            },
            AppError::DownloadFailed(reason) => {
                let lower = reason.to_ascii_lowercase();
                let is_hf_error = lower.contains("huggingface")
                    || lower.contains("hf_token")
                    || lower.contains("hf token")
                    || lower.contains("hf-mirror");

                let (message_fa, suggestion_fa, suggestion_en) = if lower.contains("http 401")
                    || lower.contains("http 403")
                {
                    if is_hf_error {
                        (
                            "دسترسی به این مخزن یا فایل در HuggingFace محدود است (HTTP 401/403)."
                                .to_string(),
                            Some(
                                "در «تنظیمات ← سخت‌افزار» توکن دسترسی HuggingFace (HF Token) را وارد کرده و شرایط مدل را در سایت HuggingFace بپذیرید."
                                    .to_string(),
                            ),
                            Some(
                                "Enter your Hugging Face access token (HF Token) in Settings → Hardware and ensure you have accepted the model's license."
                                    .to_string(),
                            ),
                        )
                    } else {
                        (
                            "دسترسی به فایل دانلودشده مجاز نیست (HTTP 401/403).".to_string(),
                            Some(
                                "مجوز دسترسی یا توکن احراز هویت سرور دانلود را بررسی کرده و دوباره تلاش کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Verify access permissions or credentials for the download source and try again."
                                    .to_string(),
                            ),
                        )
                    }
                } else if lower.contains("http 404") {
                    if is_hf_error {
                        (
                            "مخزن یا فایل مورد نظر در HuggingFace یافت نشد (HTTP 404)."
                                .to_string(),
                            Some(
                                "شناسه مخزن (owner/repo)، نشانی واردشده یا نام فایل GGUF را بررسی کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Verify the repository identifier (owner/repo), URL, or GGUF filename."
                                    .to_string(),
                            ),
                        )
                    } else {
                        (
                            "فایل مورد نظر در سرور دانلود یافت نشد (HTTP 404).".to_string(),
                            Some(
                                "نشانی دانلود یا دسترس‌پذیری نسخه در سرور منبع را بررسی کرده و دوباره تلاش کنید."
                                    .to_string(),
                            ),
                            Some(
                                "The requested release or file was not found on the download server (HTTP 404)."
                                    .to_string(),
                            ),
                        )
                    }
                } else if lower.contains("http 429") || lower.contains("rate limit") {
                    if is_hf_error {
                        (
                            "محدودیت نرخ درخواست HuggingFace فعال شده است (HTTP 429).".to_string(),
                            Some(
                                "چند ثانیه صبر کرده و دوباره تلاش کنید، یا برای سهمیه بالاتر توکن HuggingFace خود را در تنظیمات وارد نمایید."
                                    .to_string(),
                            ),
                            Some(
                                "Wait a moment and retry, or add a Hugging Face token in Settings for higher rate limits."
                                    .to_string(),
                            ),
                        )
                    } else {
                        (
                            "محدودیت نرخ درخواست سرور دانلود فعال شده است (HTTP 429)."
                                .to_string(),
                            Some(
                                "چند لحظه صبر کرده و دوباره تلاش کنید."
                                    .to_string(),
                            ),
                            Some(
                                "The download server rate-limited this request (HTTP 429). Wait a moment and retry."
                                    .to_string(),
                            ),
                        )
                    }
                } else if lower.contains("dns error")
                    || lower.contains("failed to lookup")
                    || lower.contains("no such host")
                    || lower.contains("connection refused")
                    || lower.contains("error sending request")
                    || lower.contains("network is unreachable")
                    || lower.contains("timed out")
                {
                    if is_hf_error {
                        (
                            "ارتباط با سرور HuggingFace برقرار نشد (حالت آفلاین یا خطای شبکه)."
                                .to_string(),
                            Some(
                                "اتصال اینترنت، تنظیمات VPN/پروکسی یا آینه دانلود (HF Mirror) را در «تنظیمات ← سخت‌افزار» بررسی کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Check your internet connection, proxy/VPN, or configure a Hugging Face Mirror in Settings → Hardware."
                                    .to_string(),
                            ),
                        )
                    } else {
                        (
                            "ارتباط با سرور دانلود برقرار نشد (حالت آفلاین یا خطای شبکه)."
                                .to_string(),
                            Some(
                                "اتصال اینترنت و تنظیمات VPN یا پروکسی را بررسی کرده و روی «ادامه دانلود» کلیک کنید."
                                    .to_string(),
                            ),
                            Some(
                                "Unable to reach the download server (offline or network error). Check your internet/proxy and retry."
                                    .to_string(),
                            ),
                        )
                    }
                } else {
                    (
                        "دانلود فایل متوقف شد یا با خطای شبکه مواجه گردید.".to_string(),
                        Some(
                            "اتصال اینترنت را بررسی کرده و روی «ادامه دانلود» کلیک کنید؛ پیشرفت قبلی ذخیره شده است."
                                .to_string(),
                        ),
                        Some(
                            "Check your internet connection and click Resume Download; previous progress is saved."
                                .to_string(),
                        ),
                    )
                };
                ErrorPayload {
                    code: ErrorCode::DownloadFailed,
                    message: format!("Download failed: {reason}"),
                    message_fa,
                    recoverable: true,
                    suggestion_fa,
                    suggestion_en,
                }
            }
            AppError::ChecksumMismatch { expected, actual } => ErrorPayload {
                code: ErrorCode::ChecksumMismatch,
                message: format!("SHA-256 mismatch (expected {expected}, got {actual})"),
                message_fa: "تأیید امنیتی SHA-256 فایل دانلودشده ناموفق بود.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "فایل ممکن است ناقص یا دستکاری شده باشد. لطفاً دوباره دانلود کنید."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "The downloaded file may be incomplete or corrupted. Please try downloading again."
                        .to_string(),
                ),
            },
            AppError::Cancelled => ErrorPayload {
                code: ErrorCode::Cancelled,
                message: "Operation cancelled".to_string(),
                message_fa: "عملیات توسط کاربر متوقف شد.".to_string(),
                recoverable: true,
                suggestion_fa: None,
                suggestion_en: None,
            },
            AppError::TtsBinaryNotFound(bin) => ErrorPayload {
                code: ErrorCode::TtsBinaryNotFound,
                message: format!("TTS engine binary not found: {bin}"),
                message_fa: "موتور گفتار فارسی (Piper / Sherpa-ONNX) نصب نشده است.".to_string(),
                recoverable: true,
                suggestion_fa: Some(format!(
                    "فایل {bin} را در پوشه bin قرار دهید یا از بخش «صداهای فارسی» تنظیم کنید."
                )),
                suggestion_en: Some(format!(
                    "Place {bin} in the bin folder or configure it under Persian Voices."
                )),
            },
            AppError::TtsVoiceNotInstalled(voice) => ErrorPayload {
                code: ErrorCode::TtsVoiceNotInstalled,
                message: format!("TTS voice not installed: {voice}"),
                message_fa: "بسته صدای فارسی انتخاب‌شده هنوز دانلود نشده است.".to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "از پنجره «مدیریت صداهای فارسی» صدای مانا یا امیر را دانلود کنید.".to_string(),
                ),
                suggestion_en: Some(
                    "Download a Persian voice pack (Mana or Amir) from Persian Voices.".to_string(),
                ),
            },
            AppError::TtsSynthesisFailed(err) => ErrorPayload {
                code: ErrorCode::TtsSynthesisFailed,
                message: format!("TTS synthesis failed: {err}"),
                message_fa: "تبدیل متن به گفتار فارسی با خطا مواجه شد.".to_string(),
                recoverable: true,
                suggestion_fa: None,
                suggestion_en: None,
            },
            AppError::ImageBinaryNotFound(bin) => ErrorPayload {
                code: ErrorCode::ImageBinaryNotFound,
                message: format!("Image engine binary not found: {bin}"),
                message_fa: "موتور تولید تصویر آفلاین (stable-diffusion.cpp / sd-cli) نصب نشده است."
                    .to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "از تب «مدل و موتور» در استودیو تصویر روی دکمه نصب خودکار موتور کلیک کنید یا مسیر sd-cli را در تنظیمات وارد نمایید."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "Install the bundled image engine from Image Studio → Model & Engine or set the sd-cli path in Settings."
                        .to_string(),
                ),
            },
            AppError::ImageModelNotInstalled(model) => ErrorPayload {
                code: ErrorCode::ImageModelNotInstalled,
                message: format!("Image model not installed: {model}"),
                message_fa: "بسته مدل تولید تصویر (Z-Image-Turbo) هنوز دانلود نشده است."
                    .to_string(),
                recoverable: true,
                suggestion_fa: Some(
                    "در تب «مدل و موتور» نسخه پیشنهادی Z-Image-Turbo را با یک کلیک دانلود کنید."
                        .to_string(),
                ),
                suggestion_en: Some(
                    "Download Z-Image-Turbo with one click in Image Studio → Model & Engine."
                        .to_string(),
                ),
            },
            AppError::ImageGenFailed(err) => {
                let lower = err.to_ascii_lowercase();
                let (message_fa, suggestion_fa, suggestion_en) = if lower.contains("out of memory")
                    || lower.contains("vram")
                    || lower.contains("bad_alloc")
                    || lower.contains("vk_error_out_of_device_memory")
                    || lower.contains("cudaerrormemoryallocation")
                {
                    (
                        "حافظه کارت گرافیک (VRAM) هنگام تولید تصویر پر شد.".to_string(),
                        Some(
                            "گزینه «توقف موقت مدل چت برای آزادسازی VRAM» و «حالت حافظه بهینه (CPU Offload + VAE Tiling)» را فعال کرده یا ابعاد ۷۶۸×۷۶۸ / مدل Q3_K را انتخاب کنید."
                                .to_string(),
                        ),
                        Some(
                            "Enable 'Pause chat model to free VRAM' and 'Low-VRAM mode (CPU Offload + VAE Tiling)', or try 768×768 / Q3_K."
                                .to_string(),
                        ),
                    )
                } else {
                    (
                        format!("تولید تصویر با خطا مواجه شد: {err}"),
                        Some(
                            "سلامت فایل‌های مدل Z-Image-Turbo و تنظیمات کارت گرافیک را در تب «مدل و موتور» بررسی کنید."
                                .to_string(),
                        ),
                        Some(
                            "Verify Z-Image-Turbo model files and GPU settings in Image Studio → Model & Engine."
                                .to_string(),
                        ),
                    )
                };
                ErrorPayload {
                    code: ErrorCode::ImageGenFailed,
                    message: format!("Image generation failed: {err}"),
                    message_fa,
                    recoverable: true,
                    suggestion_fa,
                    suggestion_en,
                }
            }
            AppError::Database(err) => ErrorPayload {
                code: ErrorCode::DatabaseError,
                message: err.clone(),
                message_fa: "خطا در ذخیره‌سازی یا خواندن پایگاه داده محلی.".to_string(),
                recoverable: false,
                suggestion_fa: None,
                suggestion_en: None,
            },
            AppError::Provider(err) => {
                let lower = err.to_ascii_lowercase();
                let (message_fa, suggestion_fa, suggestion_en) = if lower.contains("http 401")
                    || lower.contains("http 403")
                    || lower.contains("invalid_api_key")
                    || lower.contains("authentication")
                {
                    (
                        "احراز هویت با سرویس‌دهنده ناموفق بود (کلید API نامعتبر یا فاقد دسترسی)."
                            .to_string(),
                        Some(
                            "کلید API و دسترسی مدل را در «تنظیمات ← سخت‌افزار و سرور راه دور» بررسی کنید."
                                .to_string(),
                        ),
                        Some(
                            "Verify your API key and model permissions in Settings → Hardware & Remote Server."
                                .to_string(),
                        ),
                    )
                } else if lower.contains("http 404") || lower.contains("model_not_found") {
                    (
                        "آدرس Endpoint یا نام مدل انتخاب‌شده روی سرور یافت نشد (HTTP 404)."
                            .to_string(),
                        Some(
                            "نشانی پایه سرور (بدون /v1 تکراری) و نام دقیق مدل را در تنظیمات بررسی یا از لیست مدل‌ها انتخاب کنید."
                                .to_string(),
                        ),
                        Some(
                            "Check the base URL (without duplicate /v1) and exact model ID in Settings."
                                .to_string(),
                        ),
                    )
                } else if lower.contains("http 429") || lower.contains("rate_limit") {
                    (
                        "محدودیت نرخ درخواست (Rate Limit) یا اتمام سهمیه سرور رخ داد (HTTP 429)."
                            .to_string(),
                        Some(
                            "چند ثانیه صبر کرده و دوباره تلاش کنید، یا سهمیه/اعتبار حساب API را بررسی نمایید."
                                .to_string(),
                        ),
                        Some(
                            "Wait a few seconds and retry, or check your API quota/billing."
                                .to_string(),
                        ),
                    )
                } else if lower.contains("http 529")
                    || lower.contains("overloaded")
                    || lower.contains("http 503")
                    || lower.contains("http 502")
                    || lower.contains("http 500")
                {
                    (
                        "سرور هوش مصنوعی موقتاً شلوغ یا با خطای داخلی مواجه است.".to_string(),
                        Some(
                            "چند لحظه بعد روی دکمه تلاش مجدد کلیک کنید.".to_string(),
                        ),
                        Some(
                            "The inference server is temporarily busy or returned an error. Retry in a moment."
                                .to_string(),
                        ),
                    )
                } else if lower.contains("connection_refused")
                    || lower.contains("connection refused")
                    || lower.contains("10061")
                    || lower.contains("actively refused")
                {
                    (
                        "اتصال به سرور هوش مصنوعی برقرار نشد (پورت پاسخ نمی‌دهد).".to_string(),
                        Some(
                            "بررسی کنید سرویس محلی (مانند Ollama / LM Studio) در حال اجراست یا نشانی و پورت درست وارد شده است."
                                .to_string(),
                        ),
                        Some(
                            "Ensure your server (e.g., Ollama / LM Studio) is running and the host/port is correct."
                                .to_string(),
                        ),
                    )
                } else if lower.contains("dns error")
                    || lower.contains("failed to lookup")
                    || lower.contains("no such host")
                {
                    (
                        "نشانی دامنه سرور هوش مصنوعی قابل شناسایی نیست (خطای DNS).".to_string(),
                        Some(
                            "اتصال اینترنت، تنظیمات VPN/پروکسی و املای آدرس سرور را بررسی کنید."
                                .to_string(),
                        ),
                        Some(
                            "Check your internet connection, VPN/proxy settings, and server hostname spelling."
                                .to_string(),
                        ),
                    )
                } else {
                    (
                        format!("خطای ارتباط با موتور هوش مصنوعی: {err}"),
                        Some(
                            "جزئیات اتصال و تنظیمات سرور/مدل را بررسی کرده و دوباره تلاش کنید."
                                .to_string(),
                        ),
                        Some(
                            "Check connection details and server/model settings, then try again."
                                .to_string(),
                        ),
                    )
                };

                ErrorPayload {
                    code: ErrorCode::ProviderError,
                    message: err.clone(),
                    message_fa,
                    recoverable: true,
                    suggestion_fa,
                    suggestion_en,
                }
            }
            AppError::Io(err) => ErrorPayload {
                code: ErrorCode::IoError,
                message: err.clone(),
                message_fa: format!("خطای خواندن یا نوشتن فایل: {err}"),
                recoverable: true,
                suggestion_fa: None,
                suggestion_en: None,
            },
            AppError::InvalidInput(err) => ErrorPayload {
                code: ErrorCode::InvalidInput,
                message: err.clone(),
                message_fa: format!("ورودی نامعتبر: {err}"),
                recoverable: true,
                suggestion_fa: None,
                suggestion_en: None,
            },
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_payload().serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_failed_payload_scopes_huggingface_wording_to_hf_errors() {
        let gh_404 = AppError::DownloadFailed(
            "HTTP 404 — فایل cudart-llama-bin-win-cu12.4-x64.zip در نشانی مورد نظر یافت نشد."
                .into(),
        )
        .to_payload();
        assert!(!gh_404.message_fa.contains("HuggingFace"));
        assert!(!gh_404
            .suggestion_en
            .as_deref()
            .unwrap_or("")
            .contains("Hugging Face"));

        let gh_dns = AppError::DownloadFailed(
            "error sending request for url (https://github.com/...)".into(),
        )
        .to_payload();
        assert!(!gh_dns.message_fa.contains("HuggingFace"));
        assert!(!gh_dns
            .suggestion_en
            .as_deref()
            .unwrap_or("")
            .contains("Hugging Face"));

        let hf_404 = AppError::DownloadFailed(
            "HTTP 404 — مخزن یا فایل owner/repo در HuggingFace یافت نشد.".into(),
        )
        .to_payload();
        assert!(hf_404.message_fa.contains("HuggingFace"));

        let hf_dns = AppError::DownloadFailed(
            "HuggingFace Hub request failed: dns error: failed to lookup address".into(),
        )
        .to_payload();
        assert!(hf_dns.message_fa.contains("HuggingFace"));
        assert!(hf_dns
            .suggestion_en
            .as_deref()
            .unwrap_or("")
            .contains("Hugging Face"));
    }

    #[test]
    fn tts_binary_not_found_interpolates_platform_binary_name() {
        let mac_payload = AppError::TtsBinaryNotFound("piper".into()).to_payload();
        assert_eq!(mac_payload.message, "TTS engine binary not found: piper");
        let suggestion_fa = mac_payload
            .suggestion_fa
            .as_deref()
            .expect("suggestion_fa should be present");
        let suggestion_en = mac_payload
            .suggestion_en
            .as_deref()
            .expect("suggestion_en should be present");
        assert!(suggestion_fa.contains("piper"));
        assert!(!suggestion_fa.contains("piper.exe"));
        assert!(suggestion_en.contains("piper"));
        assert!(!suggestion_en.contains("piper.exe"));

        let win_payload = AppError::TtsBinaryNotFound("piper.exe".into()).to_payload();
        assert!(win_payload
            .suggestion_fa
            .as_deref()
            .unwrap_or("")
            .contains("piper.exe"));
        assert!(win_payload
            .suggestion_en
            .as_deref()
            .unwrap_or("")
            .contains("piper.exe"));
    }
}
