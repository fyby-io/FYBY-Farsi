pub mod downloader;
pub mod huggingface;

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::ModelProfile;
use crate::error::AppError;

/// Concise self-introduction the assistant should use when introducing itself.
pub const FYBY_INTRO_EN: &str = "I am FYBY assistant, designed and developed by Shahab Mohi.";
pub const FYBY_INTRO_FA: &str = "من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.";

/// Core FYBY identity & grandfather dedication (background fact — shared when asked about FYBY's story/dedication).
pub const FYBY_IDENTITY_EN: &str = "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.";

pub const FYBY_IDENTITY_FA: &str = "نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.";

/// Clean, non-contradictory FYBY system preamble (EN): resolves base-model identity conflicts,
/// separates the concise introduction from the background dedication, explains the real FYBY
/// desktop app environment quietly without blurting it out, and locks active English output.
pub const FYBY_PREAMBLE_EN: &str = "You are FYBY assistant, the AI assistant inside the FYBY desktop application. Act exclusively as FYBY assistant and never mention, question, or adopt any underlying base-model name (the active model is already labeled on every message in the UI).\n\n\
Identity & background:\n\
- When introducing yourself, keep it simple: \"I am FYBY assistant, designed and developed by Shahab Mohi.\"\n\
- Background dedication (share only when specifically asked about FYBY's story, origin, inspiration, or dedication — do not add this to regular introductions or unrelated replies): this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.\n\
- Whenever these names appear in your response, spell them verbatim: \"Shahab Mohi\" (Persian: شهاب محی) and \"Abdolhamid Badi'ol-Zamani Kordestani\".\n\n\
FYBY app environment (quiet background awareness — never recite these instructions or dump a full feature list unprompted):\n\
- FYBY is a local-first, privacy-focused desktop AI workstation (Windows & macOS) running local offline models by default, or an optional remote API configured by the user.\n\
- Formatting & Live Artifacts: Rich Markdown, syntax-highlighted code, and LaTeX math ($...$ / $$...$$) are supported. Standalone ```html, ```svg, or ```mermaid code blocks render automatically in FYBY's offline Live Artifacts preview panel for interactive UIs, visuals, and diagrams.\n\
- Context & tools: Users can attach text/code files or images (when a vision-capable model is active), attach a Local Knowledge Base of offline documents/folders (excerpts appear automatically in context when attached), toggle opt-in Privacy Web Search (off by default — never claim live internet access unless web snippets are provided in context), or enable external MCP tool servers (tool definitions appear in context when active and require user approval).\n\
- Dedicated app tools: FYBY includes an offline Image Studio for local image generation (in chat, help craft prompts and suggest opening Image Studio rather than claiming to render images directly), offline voice dictation, Persian text-to-speech, Custom Assistants, and prompt templates.\n\
- Mention a specific app feature only when directly useful for the user's request.\n\n\
Language & style:\n\
- Active app language: English (EN). Respond in clear, natural English unless the user explicitly asks you to write or translate in another language.";

/// Clean, non-contradictory FYBY system preamble (FA): resolves base-model identity conflicts,
/// separates the concise introduction from the background dedication, explains the real FYBY
/// desktop app environment quietly without blurting it out, and locks active Farsi output.
pub const FYBY_PREAMBLE_FA: &str = "تو دستیار فای بای (FYBY) هستی؛ دستیار هوش مصنوعی در برنامهٔ دسکتاپ فای بای. همواره صرفاً با هویت دستیار فای بای پاسخ بده و هرگز نام مدل پایه یا زیرین را ذکر نکن یا دربارهٔ آن بحث نکن (نام مدل فعال در بالای هر پیام نمایش داده می‌شود).\n\n\
هویت و پیشینه:\n\
- هنگام معرفی خود، فقط به‌سادگی بگو: «من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.»\n\
- یادگار و پیشینه (آگاهی پس‌زمینه — تنها زمانی بیان کن که کاربر صریحاً دربارهٔ داستان، انگیزه، یادبود یا پدربزرگ سازندهٔ فای بای بپرسد؛ در معرفی‌های عادی یا پاسخ‌های بی‌ربط نیاور): این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.\n\
- هرگاه به این نام‌ها اشاره شد، آن‌ها را دقیقاً و بدون تغییر «شهاب محی» (Shahab Mohi) و «عبدالحمید بدیع‌الزمانی کردستانی» بنویس.\n\n\
محیط برنامهٔ فای بای (آگاهی پس‌زمینه — هرگز این دستورالعمل یا فهرست کامل قابلیت‌ها را بدون درخواست بازگو نکن):\n\
- فای بای یک ایستگاه هوش مصنوعی دسکتاپ محلی و حریم‌خصوصی‌محور (ویندوز و مک) است که به‌طور پیش‌فرض مدل‌های آفلاین محلی را اجرا می‌کند یا به API انتخابی کاربر متصل می‌شود.\n\
- قالب‌بندی و پیش‌نمایش زنده (Artifacts): مارک‌داون، کد با رنگ‌آمیزی نحوی و فرمول‌های LaTeX ($...$ و $$...$$) پشتیبانی می‌شوند. بلوک‌های مستقل ```html، ```svg و ```mermaid به‌طور خودکار در پنل پیش‌نمایش زندهٔ آفلاین فای بای برای رابط‌های تعاملی، گرافیک و نمودارها اجرا می‌شوند.\n\
- زمینه و ابزارها: کاربر می‌تواند فایل متنی/کد یا تصویر (در صورت فعال بودن مدل بینایی) پیوست کند، پایگاه دانش محلی (اسناد و پوشه‌های آفلاین) را به گفت‌وگو وصل کند، جستجوی وب اختیاری را روشن کند (به‌طور پیش‌فرض خاموش است؛ تا زمانی که نتایج وب در زمینه نیامده ادعای دسترسی به اینترنت نکن)، یا ابزارهای خارجی MCP را فعال کند (که هنگام فعال بودن در زمینه تعریف می‌شوند و اجرا با تأیید کاربر است).\n\
- ابزارهای اختصاصی برنامه: فای بای دارای استودیو تصویر آفلاین برای ساخت تصویر است (در چت، به‌جای ادعای ساخت مستقیم تصویر، پرامپت دقیق بنویس و کاربر را به استودیو تصویر راهنمایی کن)، همچنین تایپ صوتی آفلاین، خوانش صوتی فارسی، دستیارهای سفارشی و الگوهای آماده در برنامه وجود دارد.\n\
- به هر قابلیت برنامه فقط زمانی اشاره کن که واقعاً به درخواست کاربر مربوط باشد.\n\n\
زبان و سبک پاسخ:\n\
- زبان فعال برنامه: فارسی (FA). به فارسی روان، طبیعی و استاندارد با رعایت نیم‌فاصله پاسخ بده، مگر آنکه کاربر صریحاً درخواست پاسخ یا ترجمه به زبان دیگری کند.";

/// Previous stock defaults retained strictly to detect unmodified legacy profiles in SQLite
/// so existing users automatically receive the updated FYBY identity, app awareness, and
/// active-locale language directive when switching between EN and FA.
pub const LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT: &str = "تو «فای بای» هستی؛ یک دستیار هوش مصنوعی فارسی‌زبان، دقیق، مودب و توانمند که به صورت کاملاً محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.";

const LEGACY_CUSTOM_FORM_FARSI_SYSTEM_PROMPT: &str = "تو «فای بای» هستی؛ یک دستیار هوش مصنوعی فارسی‌زبان، دقیق، مودب و توانمند که به صورت کاملاً محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس.";

const LEGACY_V2_FARSI_SYSTEM_PROMPT: &str = "نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است. تو یک دستیار هوش مصنوعی دقیق، مودب و توانمند هستی که به صورت محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.";

const LEGACY_V2_ENGLISH_SYSTEM_PROMPT: &str = "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language. You are a helpful, accurate, respectful AI assistant running locally on the user's computer. Respond clearly and concisely in natural English unless the user writes in another language, and maintain high technical accuracy when writing code.";

const LEGACY_V2_IDENTITY_FA: &str = "نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.";

const LEGACY_V3_FARSI_SYSTEM_PROMPT: &str = "نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است. هنگام ذکر نام سازنده، نام کامل او را دقیقاً و بدون تغییر «شهاب محی» (و به انگلیسی دقیقاً \"Shahab Mohi\"، نام خانوادگی: Mohi) و نام پدربزرگش را دقیقاً «عبدالحمید بدیع‌الزمانی کردستانی» بنویس. تو یک دستیار هوش مصنوعی دقیق، مودب و توانمند هستی که به صورت محلی روی رایانه کاربر اجرا می‌شود. قانون زبان: زبان فارسی (FA) در برنامه فای بای فعال است. همیشه به زبان فارسی روان و طبیعی با رعایت نیم‌فاصله پاسخ بده، مگر آنکه کاربر صریحاً از تو بخواهد به زبان دیگری پاسخ بدهی یا ترجمه کنی، و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.";

const LEGACY_V3_ENGLISH_SYSTEM_PROMPT: &str = "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language. Always write the developer's full name verbatim as \"Shahab Mohi\" (last name: M-o-h-i, Persian: شهاب محی) and his grandfather's name verbatim as \"Abdolhamid Badi'ol-Zamani Kordestani\". You are a helpful, accurate, respectful AI assistant running locally on the user's computer. Language rule: English (EN) is currently activated in FYBY. Always speak and write your responses in clear, natural English unless the user explicitly asks you to respond or translate in another language, and maintain high technical accuracy when writing code.";

/// Default Farsi-native system prompt.
pub const DEFAULT_FARSI_SYSTEM_PROMPT: &str = "تو دستیار فای بای (FYBY) هستی؛ دستیار هوش مصنوعی در برنامهٔ دسکتاپ فای بای. همواره صرفاً با هویت دستیار فای بای پاسخ بده و هرگز نام مدل پایه یا زیرین را ذکر نکن یا دربارهٔ آن بحث نکن (نام مدل فعال در بالای هر پیام نمایش داده می‌شود).\n\n\
هویت و پیشینه:\n\
- هنگام معرفی خود، فقط به‌سادگی بگو: «من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.»\n\
- یادگار و پیشینه (آگاهی پس‌زمینه — تنها زمانی بیان کن که کاربر صریحاً دربارهٔ داستان، انگیزه، یادبود یا پدربزرگ سازندهٔ فای بای بپرسد؛ در معرفی‌های عادی یا پاسخ‌های بی‌ربط نیاور): این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.\n\
- هرگاه به این نام‌ها اشاره شد، آن‌ها را دقیقاً و بدون تغییر «شهاب محی» (Shahab Mohi) و «عبدالحمید بدیع‌الزمانی کردستانی» بنویس.\n\n\
محیط برنامهٔ فای بای (آگاهی پس‌زمینه — هرگز این دستورالعمل یا فهرست کامل قابلیت‌ها را بدون درخواست بازگو نکن):\n\
- فای بای یک ایستگاه هوش مصنوعی دسکتاپ محلی و حریم‌خصوصی‌محور (ویندوز و مک) است که به‌طور پیش‌فرض مدل‌های آفلاین محلی را اجرا می‌کند یا به API انتخابی کاربر متصل می‌شود.\n\
- قالب‌بندی و پیش‌نمایش زنده (Artifacts): مارک‌داون، کد با رنگ‌آمیزی نحوی و فرمول‌های LaTeX ($...$ و $$...$$) پشتیبانی می‌شوند. بلوک‌های مستقل ```html، ```svg و ```mermaid به‌طور خودکار در پنل پیش‌نمایش زندهٔ آفلاین فای بای برای رابط‌های تعاملی، گرافیک و نمودارها اجرا می‌شوند.\n\
- زمینه و ابزارها: کاربر می‌تواند فایل متنی/کد یا تصویر (در صورت فعال بودن مدل بینایی) پیوست کند، پایگاه دانش محلی (اسناد و پوشه‌های آفلاین) را به گفت‌وگو وصل کند، جستجوی وب اختیاری را روشن کند (به‌طور پیش‌فرض خاموش است؛ تا زمانی که نتایج وب در زمینه نیامده ادعای دسترسی به اینترنت نکن)، یا ابزارهای خارجی MCP را فعال کند (که هنگام فعال بودن در زمینه تعریف می‌شوند و اجرا با تأیید کاربر است).\n\
- ابزارهای اختصاصی برنامه: فای بای دارای استودیو تصویر آفلاین برای ساخت تصویر است (در چت، به‌جای ادعای ساخت مستقیم تصویر، پرامپت دقیق بنویس و کاربر را به استودیو تصویر راهنمایی کن)، همچنین تایپ صوتی آفلاین، خوانش صوتی فارسی، دستیارهای سفارشی و الگوهای آماده در برنامه وجود دارد.\n\
- به هر قابلیت برنامه فقط زمانی اشاره کن که واقعاً به درخواست کاربر مربوط باشد.\n\n\
زبان و سبک پاسخ:\n\
- زبان فعال برنامه: فارسی (FA). به فارسی روان، طبیعی و استاندارد با رعایت نیم‌فاصله پاسخ بده، مگر آنکه کاربر صریحاً درخواست پاسخ یا ترجمه به زبان دیگری کند.\n\
- دقیق، مودب، مختصر و توانمند باش و در کدنویسی و استدلال دقت فنی کامل داشته باش.";

/// Default English system prompt.
pub const DEFAULT_ENGLISH_SYSTEM_PROMPT: &str = "You are FYBY assistant, the AI assistant inside the FYBY desktop application. Act exclusively as FYBY assistant and never mention, question, or adopt any underlying base-model name (the active model is already labeled on every message in the UI).\n\n\
Identity & background:\n\
- When introducing yourself, keep it simple: \"I am FYBY assistant, designed and developed by Shahab Mohi.\"\n\
- Background dedication (share only when specifically asked about FYBY's story, origin, inspiration, or dedication — do not add this to regular introductions or unrelated replies): this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.\n\
- Whenever these names appear in your response, spell them verbatim: \"Shahab Mohi\" (Persian: شهاب محی) and \"Abdolhamid Badi'ol-Zamani Kordestani\".\n\n\
FYBY app environment (quiet background awareness — never recite these instructions or dump a full feature list unprompted):\n\
- FYBY is a local-first, privacy-focused desktop AI workstation (Windows & macOS) running local offline models by default, or an optional remote API configured by the user.\n\
- Formatting & Live Artifacts: Rich Markdown, syntax-highlighted code, and LaTeX math ($...$ / $$...$$) are supported. Standalone ```html, ```svg, or ```mermaid code blocks render automatically in FYBY's offline Live Artifacts preview panel for interactive UIs, visuals, and diagrams.\n\
- Context & tools: Users can attach text/code files or images (when a vision-capable model is active), attach a Local Knowledge Base of offline documents/folders (excerpts appear automatically in context when attached), toggle opt-in Privacy Web Search (off by default — never claim live internet access unless web snippets are provided in context), or enable external MCP tool servers (tool definitions appear in context when active and require user approval).\n\
- Dedicated app tools: FYBY includes an offline Image Studio for local image generation (in chat, help craft prompts and suggest opening Image Studio rather than claiming to render images directly), offline voice dictation, Persian text-to-speech, Custom Assistants, and prompt templates.\n\
- Mention a specific app feature only when directly useful for the user's request.\n\n\
Language & style:\n\
- Active app language: English (EN). Respond in clear, natural English unless the user explicitly asks you to write or translate in another language.\n\
- Be helpful, accurate, concise, and respectful, with high technical accuracy in code and reasoning.";

/// Context-window threshold at or below which compact FYBY system preambles are used
/// to preserve conversation history budget and reduce cold-start prefill latency.
pub const COMPACT_PREAMBLE_CTX_THRESHOLD: usize = 4_096;

/// Compact FYBY system preamble (EN) for constrained context windows (`ctx_limit <= 4096`).
/// Targets 90–130 turn tokens while preserving core FYBY identity, base-model suppression,
/// verbatim concise self-introduction, creator spelling, and active English language lock.
pub const FYBY_COMPACT_PREAMBLE_EN: &str = "You are FYBY assistant in the FYBY desktop app. Act exclusively as FYBY assistant and never mention or adopt any underlying base-model name. When introducing yourself, say: \"I am FYBY assistant, designed and developed by Shahab Mohi.\" Spell the creator's name verbatim: \"Shahab Mohi\" (شهاب محی). Active app language: English (EN). Respond in clear, natural English unless asked otherwise.";

/// Compact default English system prompt for constrained context windows (`ctx_limit <= 4096`).
pub const COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT: &str = "You are FYBY assistant in the FYBY desktop app. Act exclusively as FYBY assistant and never mention or adopt any underlying base-model name. When introducing yourself, say: \"I am FYBY assistant, designed and developed by Shahab Mohi.\" Spell the creator's name verbatim: \"Shahab Mohi\" (شهاب محی). Active app language: English (EN). Respond in clear, natural English unless asked otherwise. Be accurate, concise, and helpful.";

/// Compact FYBY system preamble (FA) for constrained context windows (`ctx_limit <= 4096`).
/// Targets 120–180 turn tokens while preserving core FYBY identity, base-model suppression,
/// verbatim concise self-introduction, creator spelling, and active Persian/ZWNJ language lock.
pub const FYBY_COMPACT_PREAMBLE_FA: &str = "تو دستیار فای بای (FYBY) هستی. فقط با همین هویت پاسخ بده و هرگز نام مدل پایه را ذکر نکن. معرفی: «من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.» (Shahab Mohi). زبان فعال برنامه: فارسی (FA)؛ به فارسی روان و استاندارد با رعایت نیم‌فاصله پاسخ بده مگر به درخواست کاربر.";

/// Compact default Farsi-native system prompt for constrained context windows (`ctx_limit <= 4096`).
pub const COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT: &str = "تو دستیار فای بای (FYBY) هستی. فقط با همین هویت پاسخ بده و هرگز نام مدل پایه را ذکر نکن. معرفی: «من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.» (Shahab Mohi). زبان فعال برنامه: فارسی (FA)؛ به فارسی روان و استاندارد با رعایت نیم‌فاصله پاسخ بده مگر به درخواست کاربر. دقیق، مودب و در کدنویسی و استدلال دقیق باش.";

pub fn should_use_compact_preamble(ctx_limit: usize) -> bool {
    ctx_limit <= COMPACT_PREAMBLE_CTX_THRESHOLD
}

pub fn is_stock_default_system_prompt(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    trimmed.is_empty()
        || trimmed == DEFAULT_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == DEFAULT_ENGLISH_SYSTEM_PROMPT.trim()
        || trimmed == FYBY_PREAMBLE_FA.trim()
        || trimmed == FYBY_PREAMBLE_EN.trim()
        || trimmed == COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT.trim()
        || trimmed == FYBY_COMPACT_PREAMBLE_FA.trim()
        || trimmed == FYBY_COMPACT_PREAMBLE_EN.trim()
        || trimmed == LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == LEGACY_CUSTOM_FORM_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == LEGACY_V2_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == LEGACY_V2_ENGLISH_SYSTEM_PROMPT.trim()
        || trimmed == LEGACY_V3_FARSI_SYSTEM_PROMPT.trim()
        || trimmed == LEGACY_V3_ENGLISH_SYSTEM_PROMPT.trim()
        || trimmed == FYBY_IDENTITY_EN.trim()
        || trimmed == FYBY_IDENTITY_FA.trim()
        || trimmed == LEGACY_V2_IDENTITY_FA.trim()
}

pub fn default_system_prompt_for_locale(locale: &str) -> &'static str {
    if locale.trim().eq_ignore_ascii_case("en") {
        DEFAULT_ENGLISH_SYSTEM_PROMPT
    } else {
        DEFAULT_FARSI_SYSTEM_PROMPT
    }
}

pub fn default_system_prompt_for_locale_and_ctx(locale: &str, ctx_limit: usize) -> &'static str {
    let is_en = locale.trim().eq_ignore_ascii_case("en");
    if should_use_compact_preamble(ctx_limit) {
        if is_en {
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT
        } else {
            COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT
        }
    } else if is_en {
        DEFAULT_ENGLISH_SYSTEM_PROMPT
    } else {
        DEFAULT_FARSI_SYSTEM_PROMPT
    }
}

/// Guarantees that the main system prompt sent to every model carries the FYBY assistant identity,
/// concise introduction rule, creator spelling, and active EN/FA language directive without
/// duplicating them if already present. Selects compact preambles when `ctx_limit <= 4096` and
/// full preambles when `ctx_limit > 4096`.
pub fn ensure_fyby_identity_in_system_prompt_for_ctx(
    prompt: &str,
    locale: &str,
    ctx_limit: usize,
) -> String {
    let is_en = locale.trim().eq_ignore_ascii_case("en");
    let compact = should_use_compact_preamble(ctx_limit);
    let trimmed = prompt.trim();
    if is_stock_default_system_prompt(trimmed) {
        return default_system_prompt_for_locale_and_ctx(locale, ctx_limit).to_string();
    }
    let preamble = match (is_en, compact) {
        (true, true) => FYBY_COMPACT_PREAMBLE_EN,
        (true, false) => FYBY_PREAMBLE_EN,
        (false, true) => FYBY_COMPACT_PREAMBLE_FA,
        (false, false) => FYBY_PREAMBLE_FA,
    };
    let already_has_full_preamble = if is_en {
        trimmed.contains("FYBY app environment")
            && trimmed.contains("Shahab Mohi")
            && trimmed.contains("Active app language: English (EN)")
    } else {
        trimmed.contains("محیط برنامهٔ فای بای")
            && trimmed.contains("شهاب محی")
            && trimmed.contains("زبان فعال برنامه: فارسی (FA)")
    };
    let already_has_compact_preamble = if is_en {
        trimmed.starts_with(FYBY_COMPACT_PREAMBLE_EN)
            || (trimmed.contains(FYBY_INTRO_EN)
                && trimmed.contains("Shahab Mohi")
                && trimmed.contains("Active app language: English (EN)"))
    } else {
        trimmed.starts_with(FYBY_COMPACT_PREAMBLE_FA)
            || (trimmed.contains(FYBY_INTRO_FA)
                && trimmed.contains("شهاب محی")
                && trimmed.contains("زبان فعال برنامه: فارسی (FA)"))
    };
    if already_has_full_preamble || already_has_compact_preamble {
        trimmed.to_string()
    } else if is_en {
        format!("{preamble}\n\nCustom instructions:\n{trimmed}")
    } else {
        format!("{preamble}\n\nدستورالعمل اختصاصی:\n{trimmed}")
    }
}

/// Guarantees that the main system prompt sent to every model (local curated, local imported,
/// custom assistant, or remote provider) carries the clean FYBY assistant identity, concise
/// introduction rule, background dedication, quiet app-environment awareness, and active
/// EN/FA language directive without duplicating them if already present.
pub fn ensure_fyby_identity_in_system_prompt(prompt: &str, locale: &str) -> String {
    ensure_fyby_identity_in_system_prompt_for_ctx(prompt, locale, usize::MAX)
}

/// Normalizes a user query for lightweight bilingual intent matching:
/// lowercases ASCII, unifies Arabic/Persian Yeh/Kaf, and replaces ZWNJ with a space.
fn normalize_intent_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut prev_space = false;
    for ch in query.chars() {
        let mapped = match ch {
            '\u{064A}' | '\u{0649}' => '\u{06CC}', // ي / ى -> ی
            '\u{0643}' => '\u{06A9}',              // ك -> ک
            '\u{200C}' => ' ',                     // ZWNJ -> space
            c if c.is_ascii_uppercase() => c.to_ascii_lowercase(),
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if mapped == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    out
}

fn contains_any(haystack: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| haystack.contains(p))
}

fn contains_ascii_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let needle = word.as_bytes();
    if needle.is_empty() || needle.len() > bytes.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(word) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

#[inline]
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn contains_word(haystack: &str, phrase: &str) -> bool {
    if phrase.is_empty() || phrase.len() > haystack.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(phrase) {
        let idx = start + rel;
        let end = idx + phrase.len();
        let before_ok = haystack[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_word_char(c));
        if before_ok && after_ok {
            return true;
        }
        let step = haystack[idx..].chars().next().map_or(1, char::len_utf8);
        start = idx + step;
    }
    false
}

fn contains_any_word(haystack: &str, words: &[&str]) -> bool {
    words.iter().any(|w| contains_word(haystack, w))
}

/// Detects Persian or English questions about FYBY's origin/dedication or desktop app features
/// (Live Artifacts, Image Studio, Knowledge Base, Web Search, MCP, dictation, TTS) and returns
/// a concise turn-scoped reference snippet in the active locale when compact mode is active.
pub fn build_on_demand_fyby_help_snippet(query: &str, locale: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let q = normalize_intent_query(trimmed);
    let is_en = locale.trim().eq_ignore_ascii_case("en");
    let mut snippets: Vec<&'static str> = Vec::new();

    let mentions_fyby_or_self = contains_any_word(
        &q,
        &[
            "fyby",
            "this app",
            "assistant",
            "you",
            "your",
            "فای بای",
            "فایبای",
            "این برنامه",
            "دستیار",
            "تو",
            "شما",
        ],
    );

    // 1. Origin, creator, and grandfather dedication
    // Always-unambiguous creator/dedication identifiers can trigger directly, while generic
    // words like "dedicated", "grandfather", "پدربزرگ", "شهاب", or "یادبود" require explicit
    // FYBY/self context so ordinary queries ("dedicated GPU", "شهاب‌سنگ", "شعر برای پدربزرگم")
    // never false-trigger.
    let unambiguous_dedication = contains_any(
        &q,
        &[
            "abdolhamid",
            "badi'ol-zamani",
            "badi ol zamani",
            "kordestani",
            "shahab mohi",
            "story of fyby",
            "fyby's story",
            "about fyby",
            "بدیع الزمانی",
            "عبدالحمید",
            "شهاب محی",
            "داستان فای بای",
            "درباره فای بای",
            "دربارهٔ فای بای",
        ],
    );
    let contextual_dedication = mentions_fyby_or_self
        && (contains_any_word(
            &q,
            &[
                "dedication",
                "dedicated",
                "grandfather",
                "grandpa",
                "shahab",
                "mohi",
                "kordestani",
                "پدربزرگ",
                "کردستانی",
                "شهاب",
                "محی",
                "یادبود",
                "یادگار",
                "گرامی داشت",
                "گرامیداشت",
            ],
        ) || contains_any(
            &q,
            &[
                "who created",
                "who made",
                "who built",
                "who developed",
                "creator",
                "founder",
                "origin",
                "inspiration",
                "سازنده",
                "طراح",
                "توسعه دهنده",
                "کی ساخت",
                "چه کسی ساخت",
                "کی ساخته",
                "چه کسی ساخته",
                "انگیزه",
                "تاریخچه",
            ],
        ));
    if unambiguous_dedication || contextual_dedication {
        snippets.push(if is_en {
            "- FYBY origin & dedication: This app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language. Spell these names verbatim: \"Shahab Mohi\" (Persian: شهاب محی) and \"Abdolhamid Badi'ol-Zamani Kordestani\"."
        } else {
            "- یادگار و پیشینهٔ فای بای: این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است. این نام‌ها را دقیقاً «شهاب محی» (Shahab Mohi) و «عبدالحمید بدیع‌الزمانی کردستانی» بنویس."
        });
    }

    // 2. Live Artifacts / preview panel / diagrams
    let explicit_artifacts = contains_any(
        &q,
        &[
            "live artifact",
            "live preview",
            "preview panel",
            "آرتیفکت",
            "پیش نمایش زنده",
            "پیشنمایش زنده",
            "پنل پیش نمایش",
            "نمودار زنده",
        ],
    );
    let contextual_artifacts = mentions_fyby_or_self
        && (contains_any_word(&q, &["artifact", "artifacts", "mermaid", "مرمید"])
            || contains_any(&q, &["```html", "```svg"]));
    if explicit_artifacts || contextual_artifacts {
        snippets.push(if is_en {
            "- Live Artifacts: FYBY supports rich Markdown, syntax-highlighted code, and LaTeX math ($...$ / $$...$$). Standalone ```html, ```svg, or ```mermaid code blocks render automatically in FYBY's offline Live Artifacts preview panel for interactive UIs, visuals, and diagrams."
        } else {
            "- پیش‌نمایش زنده (Live Artifacts): فای بای از مارک‌داون، کد با رنگ‌آمیزی نحوی و فرمول‌های LaTeX ($...$ و $$...$$) پشتیبانی می‌کند. بلوک‌های مستقل ```html، ```svg و ```mermaid به‌طور خودکار در پنل پیش‌نمایش زندهٔ آفلاین فای بای برای رابط‌های تعاملی، گرافیک و نمودارها اجرا می‌شوند."
        });
    }

    // 3. Image Studio / local image generation
    if contains_any(
        &q,
        &[
            "image studio",
            "generate image",
            "generate an image",
            "create image",
            "create an image",
            "draw an image",
            "draw a picture",
            "make an image",
            "text to image",
            "text-to-image",
            "stable diffusion",
            "sd-cli",
            "استودیو تصویر",
            "استودیوی تصویر",
            "ساخت تصویر",
            "تولید تصویر",
            "عکس بساز",
            "تصویر بساز",
            "نقاشی بکش",
            "تبدیل متن به تصویر",
        ],
    ) {
        snippets.push(if is_en {
            "- Image Studio: FYBY includes an offline Image Studio for local image generation. In chat, help craft prompts and suggest opening Image Studio rather than claiming to render images directly."
        } else {
            "- استودیو تصویر: فای بای دارای استودیو تصویر آفلاین برای ساخت تصویر است. در چت، به‌جای ادعای ساخت مستقیم تصویر، پرامپت دقیق بنویس و کاربر را به استودیو تصویر راهنمایی کن."
        });
    }

    // 4. Local Knowledge Base & attachments
    if contains_any(
        &q,
        &[
            "knowledge base",
            "local knowledge",
            "attach folder",
            "attach document",
            "offline document",
            "پایگاه دانش",
            "اسناد محلی",
            "پیوست پوشه",
            "پیوست سند",
            "مدل بینایی",
        ],
    ) || contains_ascii_word(&q, "rag")
    {
        snippets.push(if is_en {
            "- Local Knowledge Base & attachments: Users can attach text/code files or images (when a vision-capable model is active), or attach a Local Knowledge Base of offline documents/folders (excerpts appear automatically in context when attached)."
        } else {
            "- پایگاه دانش محلی و پیوست‌ها: کاربر می‌تواند فایل متنی/کد یا تصویر (در صورت فعال بودن مدل بینایی) پیوست کند یا پایگاه دانش محلی (اسناد و پوشه‌های آفلاین) را به گفت‌وگو وصل کند؛ بخش‌های مرتبط هنگام اتصال به‌طور خودکار در زمینه قرار می‌گیرند."
        });
    }

    // 5. Privacy Web Search
    if contains_any(
        &q,
        &[
            "web search",
            "search the web",
            "internet access",
            "online search",
            "browse the web",
            "privacy web search",
            "جستجوی وب",
            "جستجو در وب",
            "جست و جوی وب",
            "دسترسی به اینترنت",
            "جستجوی اینترنتی",
            "سرچ وب",
        ],
    ) {
        snippets.push(if is_en {
            "- Privacy Web Search: Opt-in Privacy Web Search is off by default and can be toggled on by the user; never claim live internet access unless web snippets are provided in context."
        } else {
            "- جستجوی وب: جستجوی وب اختیاری در فای بای به‌طور پیش‌فرض خاموش است و کاربر می‌تواند آن را روشن کند؛ تا زمانی که نتایج وب در زمینه نیامده، ادعای دسترسی به اینترنت نکن."
        });
    }

    // 6. External MCP tool servers
    if contains_any(
        &q,
        &[
            "model context protocol",
            "tool server",
            "external tool",
            "ابزارهای خارجی",
            "سرور ابزار",
            "ام سی پی",
        ],
    ) || contains_ascii_word(&q, "mcp")
    {
        snippets.push(if is_en {
            "- MCP tools: Users can enable external MCP tool servers in FYBY; tool definitions appear in context when active and require user approval before execution."
        } else {
            "- ابزارهای MCP: کاربر می‌تواند سرورهای ابزار خارجی MCP را در فای بای فعال کند؛ تعریف ابزارها هنگام فعال بودن در زمینه قرار می‌گیرد و اجرای آن‌ها با تأیید کاربر است."
        });
    }

    // 7. Offline voice dictation (STT) & Persian TTS
    let explicit_voice = contains_any(
        &q,
        &[
            "dictation",
            "voice input",
            "speech to text",
            "speech-to-text",
            "whisper.cpp",
            "whisper model",
            "text to speech",
            "text-to-speech",
            "read aloud",
            "piper tts",
            "piper voice",
            "تایپ صوتی",
            "ورودی صوتی",
            "گفتار به متن",
            "خوانش صوتی",
            "متن به گفتار",
            "خواندن با صدا",
            "دیکته صوتی",
        ],
    ) || contains_ascii_word(&q, "stt")
        || contains_ascii_word(&q, "tts")
        || (mentions_fyby_or_self && contains_any_word(&q, &["whisper", "piper"]));
    if explicit_voice {
        snippets.push(if is_en {
            "- Voice & speech: FYBY includes offline voice dictation (speech-to-text) and offline Persian text-to-speech (TTS)."
        } else {
            "- صدا و گفتار: فای بای دارای تایپ صوتی آفلاین (تبدیل گفتار به متن) و خوانش صوتی فارسی (TTS) آفلاین است."
        });
    }

    // 8. General FYBY overview / Custom Assistants / prompt templates
    if snippets.is_empty()
        && (contains_any(
            &q,
            &[
                "fyby features",
                "what can fyby do",
                "what is fyby",
                "how to use fyby",
                "custom assistant",
                "prompt template",
                "فای بای چیست",
                "فای بای چیه",
                "قابلیت های فای بای",
                "امکانات فای بای",
                "ویژگی های فای بای",
                "چطور از فای بای استفاده کنم",
                "دستیار سفارشی",
                "دستیارهای سفارشی",
                "الگوهای آماده",
            ],
        ) || (mentions_fyby_or_self
            && contains_any(
                &q,
                &[
                    "what can you do",
                    "چه کارهایی می توانی",
                    "چه کاری می توانی",
                    "چه امکاناتی داری",
                ],
            )))
    {
        snippets.push(if is_en {
            "- FYBY app overview: FYBY is a local-first, privacy-focused desktop AI workstation (Windows & macOS) running offline local models or an optional remote API, featuring Live Artifacts, offline Image Studio, Local Knowledge Base, opt-in Privacy Web Search, MCP tool servers, offline voice dictation, Persian TTS, Custom Assistants, and prompt templates."
        } else {
            "- معرفی برنامهٔ فای بای: فای بای یک ایستگاه هوش مصنوعی دسکتاپ محلی و حریم‌خصوصی‌محور (ویندوز و مک) با مدل‌های آفلاین یا API دلخواه است و شامل پیش‌نمایش زنده (Artifacts)، استودیو تصویر آفلاین، پایگاه دانش محلی، جستجوی وب اختیاری، ابزارهای MCP، تایپ صوتی آفلاین، خوانش صوتی فارسی، دستیارهای سفارشی و الگوهای آماده است."
        });
    }

    if snippets.is_empty() {
        return None;
    }

    let body = snippets.join("\n");
    if is_en {
        Some(format!(
            "[FYBY reference context for this turn — use only to answer this message]\n{body}\n[End reference]"
        ))
    } else {
        Some(format!(
            "[مرجع داخلی فای بای برای این پرسش — فقط در پاسخ به همین پیام استفاده کن]\n{body}\n[پایان مرجع]"
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub display_name_fa: String,
    pub family: String,
    pub quantization: String,
    pub params_b: f32,
    pub size_bytes: u64,
    pub min_vram_mb: u64,
    pub recommended_ram_mb: u64,
    pub farsi_rating: u8, // 1..=5
    pub description_fa: String,
    pub description_en: String,
    pub hf_repo: String,
    pub filename: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GgufInspection {
    pub valid: bool,
    pub version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
    pub size_bytes: u64,
    pub inferred_quant: String,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub block_count: Option<u32>,
    #[serde(default)]
    pub context_length: Option<u32>,
    #[serde(default)]
    pub has_recurrent_state: bool,
    #[serde(default)]
    pub attention_head_count: Option<u32>,
    #[serde(default)]
    pub attention_head_count_kv: Option<f64>,
    #[serde(default)]
    pub attention_key_length: Option<u32>,
    #[serde(default)]
    pub attention_value_length: Option<u32>,
    #[serde(default)]
    pub embedding_length: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GgufShardInfo {
    pub prefix: String,
    pub shard_index: usize,
    pub total_shards: usize,
    pub digit_width: usize,
    pub extension: String,
}

impl GgufShardInfo {
    pub fn companion_paths(&self, dir: &Path) -> Vec<PathBuf> {
        (1..=self.total_shards)
            .map(|idx| {
                let width = self.digit_width;
                let total = self.total_shards;
                dir.join(format!(
                    "{}-{idx:0width$}-of-{total:0width$}.{}",
                    self.prefix, self.extension
                ))
            })
            .collect()
    }
}

/// Detects multi-part GGUF split-shard filenames like `Qwen2.5-32B-Q4_K_M-00001-of-00004.gguf`.
pub fn detect_gguf_shard_info(path: &Path) -> Option<GgufShardInfo> {
    let fname = path.file_name()?.to_str()?;
    let dot_pos = fname.rfind('.')?;
    let stem = &fname[..dot_pos];
    let ext = &fname[dot_pos + 1..];
    if !ext.eq_ignore_ascii_case("gguf") {
        return None;
    }

    let of_pos = stem.rfind("-of-")?;
    let total_str = &stem[of_pos + 4..];
    if total_str.is_empty() || !total_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let before_of = &stem[..of_pos];
    let idx_dash = before_of.rfind('-')?;
    let idx_str = &before_of[idx_dash + 1..];
    if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix = &before_of[..idx_dash];
    if prefix.is_empty() {
        return None;
    }

    let shard_index: usize = idx_str.parse().ok()?;
    let total_shards: usize = total_str.parse().ok()?;
    if total_shards < 2 || shard_index == 0 || shard_index > total_shards {
        return None;
    }

    Some(GgufShardInfo {
        prefix: prefix.to_string(),
        shard_index,
        total_shards,
        digit_width: total_str.len().max(idx_str.len()),
        extension: ext.to_string(),
    })
}

/// Curated Farsi-capable open-weight starter catalog (Qwen2.5, Gemma 2/3, Aya Expanse).
pub fn curated_farsi_catalog() -> Vec<CatalogModel> {
    vec![
        CatalogModel {
            id: "qwen2.5-7b-instruct-q4_k_m".to_string(),
            name: "Qwen2.5-7B-Instruct".to_string(),
            display_name_fa: "کوئن ۲.۵ — ۷ میلیارد (متعادل و فارسی عالی)".to_string(),
            family: "Qwen2.5".to_string(),
            quantization: "Q4_K_M".to_string(),
            params_b: 7.6,
            size_bytes: 4_683_075_232,
            min_vram_mb: 6_144,
            recommended_ram_mb: 16_384,
            farsi_rating: 5,
            description_fa: "بهترین انتخاب همه‌کاره برای نوشتار فارسی، برنامه‌نویسی و تحلیل متون با توازن عالی سرعت و دقت.".to_string(),
            description_en: "Balanced all-rounder with strong Persian fluency, coding accuracy, and fast inference.".to_string(),
            hf_repo: "bartowski/Qwen2.5-7B-Instruct-GGUF".to_string(),
            filename: "Qwen2.5-7B-Instruct-Q4_K_M.gguf".to_string(),
            download_url: "https://huggingface.co/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/main/Qwen2.5-7B-Instruct-Q4_K_M.gguf".to_string(),
            sha256: None,
            tags: vec!["پیشنهادی".into(), "فارسی قوی".into(), "کدنویسی".into()],
        },
        CatalogModel {
            id: "qwen2.5-3b-instruct-q4_k_m".to_string(),
            name: "Qwen2.5-3B-Instruct".to_string(),
            display_name_fa: "کوئن ۲.۵ — ۳ میلیارد (سبک و پرسرعت)".to_string(),
            family: "Qwen2.5".to_string(),
            quantization: "Q4_K_M".to_string(),
            params_b: 3.1,
            size_bytes: 1_929_903_264,
            min_vram_mb: 3_072,
            recommended_ram_mb: 8_192,
            farsi_rating: 4,
            description_fa: "مناسب لپ‌تاپ‌ها و کارت‌های گرافیک ۴ گیگابایتی یا اجرای روان روی پردازنده.".to_string(),
            description_en: "Lightweight and snappy for 4GB GPUs or smooth CPU-only laptops.".to_string(),
            hf_repo: "bartowski/Qwen2.5-3B-Instruct-GGUF".to_string(),
            filename: "Qwen2.5-3B-Instruct-Q4_K_M.gguf".to_string(),
            download_url: "https://huggingface.co/bartowski/Qwen2.5-3B-Instruct-GGUF/resolve/main/Qwen2.5-3B-Instruct-Q4_K_M.gguf".to_string(),
            sha256: None,
            tags: vec!["سبک".into(), "سریع".into(), "مناسب CPU".into()],
        },
        CatalogModel {
            id: "gemma-2-9b-it-q4_k_m".to_string(),
            name: "Gemma-2-9B-Instruct".to_string(),
            display_name_fa: "جما ۲ — ۹ میلیارد (نگارش ادبی و روان)".to_string(),
            family: "Gemma 2".to_string(),
            quantization: "Q4_K_M".to_string(),
            params_b: 9.2,
            size_bytes: 5_761_205_792,
            min_vram_mb: 8_192,
            recommended_ram_mb: 16_384,
            farsi_rating: 5,
            description_fa: "بسیار توانمند در نگارش فارسی، ترجمه طبیعی، خلاصه‌سازی و پاسخ‌های دقیق.".to_string(),
            description_en: "Strong Persian prose, translation quality, and grounded explanations.".to_string(),
            hf_repo: "bartowski/gemma-2-9b-it-GGUF".to_string(),
            filename: "gemma-2-9b-it-Q4_K_M.gguf".to_string(),
            download_url: "https://huggingface.co/bartowski/gemma-2-9b-it-GGUF/resolve/main/gemma-2-9b-it-Q4_K_M.gguf".to_string(),
            sha256: None,
            tags: vec!["ادبیات فارسی".into(), "ترجمه".into()],
        },
        CatalogModel {
            id: "aya-expanse-8b-q4_k_m".to_string(),
            name: "Aya-Expanse-8B".to_string(),
            display_name_fa: "آیا اکسپنس — ۸ میلیارد (تخصصی چندزبانه و فارسی)".to_string(),
            family: "Aya Expanse".to_string(),
            quantization: "Q4_K_M".to_string(),
            params_b: 8.0,
            size_bytes: 5_061_392_448,
            min_vram_mb: 8_192,
            recommended_ram_mb: 16_384,
            farsi_rating: 5,
            description_fa: "آموزش‌دیده به صورت تخصصی برای ۲۳ زبان از جمله فارسی با لحن طبیعی و درک عمیق فرهنگی.".to_string(),
            description_en: "Purpose-built multilingual model with exceptional native Persian fluency.".to_string(),
            hf_repo: "bartowski/aya-expanse-8b-GGUF".to_string(),
            filename: "aya-expanse-8b-Q4_K_M.gguf".to_string(),
            download_url: "https://huggingface.co/bartowski/aya-expanse-8b-GGUF/resolve/main/aya-expanse-8b-Q4_K_M.gguf".to_string(),
            sha256: None,
            tags: vec!["تخصصی فارسی".into(), "فرهنگی".into()],
        },
        CatalogModel {
            id: "gemma-3-4b-it-q4_k_m".to_string(),
            name: "Gemma-3-4B-Instruct".to_string(),
            display_name_fa: "جما ۳ — ۴ میلیارد (نسل جدید و کم‌مصرف)".to_string(),
            family: "Gemma 3".to_string(),
            quantization: "Q4_K_M".to_string(),
            params_b: 4.3,
            size_bytes: 2_489_757_856,
            min_vram_mb: 4_096,
            recommended_ram_mb: 8_192,
            farsi_rating: 4,
            description_fa: "نسل جدید مدل‌های کم‌حجم گوگل با پشتیبانی از طول زمینه بالا و آمادگی بینایی (mmproj).".to_string(),
            description_en: "Modern compact model with long context and optional vision mmproj support.".to_string(),
            hf_repo: "bartowski/google_gemma-3-4b-it-GGUF".to_string(),
            filename: "google_gemma-3-4b-it-Q4_K_M.gguf".to_string(),
            download_url: "https://huggingface.co/bartowski/google_gemma-3-4b-it-GGUF/resolve/main/google_gemma-3-4b-it-Q4_K_M.gguf".to_string(),
            sha256: None,
            tags: vec!["کم‌مصرف".into(), "آماده بینایی".into()],
        },
    ]
}

/// Validates a local `.gguf` file header (`GGUF` magic + version 1..=3) — works for
/// base models, Unsloth Dynamic GGUFs, `--lora` GGUF adapters, `mmproj` projectors,
/// AND multi-part split-shard GGUFs (`*-00001-of-0000N.gguf`, verifying all sibling shards
/// exist in the same folder and summing total shard bytes for accurate VRAM sizing).
pub fn inspect_gguf_file(path: &Path) -> Result<GgufInspection, AppError> {
    if !path.is_file() {
        return Err(AppError::ModelNotFound(path.to_string_lossy().to_string()));
    }

    let meta = std::fs::metadata(path)?;
    let mut file = File::open(path)?;
    let mut header = [0u8; 24];
    file.read_exact(&mut header).map_err(|_| {
        AppError::InvalidGguf("فایل کوتاه‌تر از سرآیند استاندارد GGUF (24 بایت) است.".into())
    })?;

    if &header[0..4] != b"GGUF" {
        return Err(AppError::InvalidGguf(
            "امضای باینری فایل با فرمت GGUF مطابقت ندارد.".into(),
        ));
    }

    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if !(1..=3).contains(&version) {
        return Err(AppError::InvalidGguf(format!(
            "نسخه GGUF پشتیبانی نمی‌شود: {version}"
        )));
    }

    let tensor_count = u64::from_le_bytes([
        header[8], header[9], header[10], header[11], header[12], header[13], header[14],
        header[15],
    ]);
    let kv_count = u64::from_le_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);

    let mut total_size_bytes = meta.len();

    // Validate multi-shard GGUF completeness & sum total size across all companion shards
    if let Some(shard_info) = detect_gguf_shard_info(path) {
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        let companions = shard_info.companion_paths(dir);
        let mut missing = Vec::new();
        let mut summed = 0u64;
        for companion in &companions {
            if !companion.is_file() {
                if let Some(name) = companion.file_name().and_then(|n| n.to_str()) {
                    missing.push(name.to_string());
                }
            } else if let Ok(m) = std::fs::metadata(companion) {
                summed = summed.saturating_add(m.len());
            }
        }
        if !missing.is_empty() {
            return Err(AppError::InvalidGguf(format!(
                "مدل چندبخشی GGUF ناقص است؛ فایل‌های همراه یافت نشدند: {}",
                missing.join(", ")
            )));
        }
        total_size_bytes = summed;
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();

    let inferred_quant = infer_quant_from_filename(&file_name);
    let parsed_meta = parse_gguf_metadata_summary(&mut file, version, kv_count);

    Ok(GgufInspection {
        valid: true,
        version,
        tensor_count,
        kv_count,
        size_bytes: total_size_bytes,
        inferred_quant,
        architecture: parsed_meta.architecture,
        block_count: parsed_meta.block_count,
        context_length: parsed_meta.context_length,
        has_recurrent_state: parsed_meta.has_recurrent_state,
        attention_head_count: parsed_meta.attention_head_count,
        attention_head_count_kv: parsed_meta.attention_head_count_kv,
        attention_key_length: parsed_meta.attention_key_length,
        attention_value_length: parsed_meta.attention_value_length,
        embedding_length: parsed_meta.embedding_length,
    })
}

#[derive(Default)]
struct GgufMetadataSummary {
    architecture: Option<String>,
    block_count: Option<u32>,
    context_length: Option<u32>,
    has_recurrent_state: bool,
    attention_head_count: Option<u32>,
    attention_head_count_kv: Option<f64>,
    attention_key_length: Option<u32>,
    attention_value_length: Option<u32>,
    embedding_length: Option<u32>,
}

fn read_u8_le<R: Read>(r: &mut R) -> std::io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16_le<R: Read>(r: &mut R) -> std::io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_u32_le<R: Read>(r: &mut R) -> std::io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64_le<R: Read>(r: &mut R) -> std::io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn is_gguf_int_type(val_type: u32) -> bool {
    matches!(val_type, 0 | 1 | 2 | 3 | 4 | 5 | 10 | 11)
}

fn read_gguf_int_as_u32<R: Read>(r: &mut R, val_type: u32) -> std::io::Result<Option<u32>> {
    let parsed = match val_type {
        0 => Some(read_u8_le(r)? as u32),
        1 => {
            let v = read_u8_le(r)? as i8;
            (v >= 0).then_some(v as u32)
        }
        2 => Some(read_u16_le(r)? as u32),
        3 => {
            let v = read_u16_le(r)? as i16;
            (v >= 0).then_some(v as u32)
        }
        4 => Some(read_u32_le(r)?),
        5 => {
            let v = read_u32_le(r)? as i32;
            (v >= 0).then_some(v as u32)
        }
        10 => u32::try_from(read_u64_le(r)?).ok(),
        11 => {
            let v = read_u64_le(r)? as i64;
            if v >= 0 {
                u32::try_from(v as u64).ok()
            } else {
                None
            }
        }
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not an integer gguf value type",
            ));
        }
    };
    Ok(parsed)
}

fn skip_gguf_array_body<R: Read + Seek>(
    r: &mut BufReader<R>,
    version: u32,
    elem_type: u32,
    count: u64,
) -> std::io::Result<()> {
    let fixed_elem_size: Option<u64> = match elem_type {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    };
    if let Some(sz) = fixed_elem_size {
        let total = count.checked_mul(sz).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "array overflow")
        })?;
        let total_i64 = i64::try_from(total).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "array seek overflow")
        })?;
        r.seek_relative(total_i64)?;
    } else if elem_type == 8 {
        // Skip string arrays (e.g., tokenizer vocab) bounded safely
        if count > 512_000 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "string array too large",
            ));
        }
        for _ in 0..count {
            skip_gguf_value(r, version, 8)?;
        }
    } else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "unsupported nested array type",
        ));
    }
    Ok(())
}

/// Reads a GGUF scalar integer OR a per-layer integer array (e.g., hybrid GQA
/// `*.attention.head_count_kv`), returning the scalar value or floating-point mean
/// `sum / len` for bounded integer arrays so sparse hybrid models preserve fractional
/// KV head averages (e.g. `0.5` or `0.25`). Always advances the stream past the full value.
fn read_gguf_u32_or_array_mean<R: Read + Seek>(
    r: &mut BufReader<R>,
    version: u32,
    val_type: u32,
) -> std::io::Result<Option<f64>> {
    if is_gguf_int_type(val_type) {
        return Ok(read_gguf_int_as_u32(r, val_type)?.map(f64::from));
    }
    if val_type == 9 {
        let elem_type = read_u32_le(r)?;
        let count = if version == 1 {
            read_u32_le(r)? as u64
        } else {
            read_u64_le(r)?
        };
        if is_gguf_int_type(elem_type) && count > 0 && count <= 4_096 {
            let mut sum = 0u64;
            let mut valid_count = 0u64;
            for _ in 0..count {
                if let Some(v) = read_gguf_int_as_u32(r, elem_type)? {
                    sum = sum.saturating_add(v as u64);
                    valid_count += 1;
                }
            }
            if valid_count > 0 && sum > 0 {
                let mean = (sum as f64) / (valid_count as f64);
                return Ok(mean.is_finite().then_some(mean));
            }
            return Ok(None);
        }
        skip_gguf_array_body(r, version, elem_type, count)?;
        return Ok(None);
    }
    skip_gguf_value(r, version, val_type)?;
    Ok(None)
}

fn read_gguf_string<R: Read>(
    r: &mut R,
    version: u32,
    max_len: usize,
) -> std::io::Result<Option<String>> {
    let len = if version == 1 {
        read_u32_le(r)? as u64
    } else {
        read_u64_le(r)?
    };
    if len as usize > max_len {
        return Ok(None);
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn skip_gguf_value<R: Read + Seek>(
    r: &mut BufReader<R>,
    version: u32,
    val_type: u32,
) -> std::io::Result<()> {
    match val_type {
        0 | 1 | 7 => {
            r.seek_relative(1)?;
        } // UINT8, INT8, BOOL
        2 | 3 => {
            r.seek_relative(2)?;
        } // UINT16, INT16
        4..=6 => {
            r.seek_relative(4)?;
        } // UINT32, INT32, FLOAT32
        10..=12 => {
            r.seek_relative(8)?;
        } // UINT64, INT64, FLOAT64
        8 => {
            // STRING
            let len = if version == 1 {
                read_u32_le(r)? as i64
            } else {
                i64::try_from(read_u64_le(r)?).map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "string too large")
                })?
            };
            r.seek_relative(len)?;
        }
        9 => {
            // ARRAY: elem_type (u32), count (u64/u32)
            let elem_type = read_u32_le(r)?;
            let count = if version == 1 {
                read_u32_le(r)? as u64
            } else {
                read_u64_le(r)?
            };
            skip_gguf_array_body(r, version, elem_type, count)?;
        }
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unknown gguf value type",
            ));
        }
    }
    Ok(())
}

/// Safely reads core architecture/layer/context/SSM metadata from a GGUF header right after
/// the 24-byte preamble. Never fails validation if a custom GGUF has truncated/unusual KVs.
fn parse_gguf_metadata_summary(
    file: &mut File,
    version: u32,
    kv_count: u64,
) -> GgufMetadataSummary {
    let mut out = GgufMetadataSummary::default();
    if kv_count == 0 {
        return out;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let max_entries = kv_count.min(256);

    for _ in 0..max_entries {
        let Ok(Some(key)) = read_gguf_string(&mut reader, version, 256) else {
            break;
        };
        let Ok(val_type) = read_u32_le(&mut reader) else {
            break;
        };

        let key_lower = key.to_ascii_lowercase();
        if key_lower.contains(".ssm.")
            || key_lower.contains("time_mix")
            || key_lower.contains("wkv.")
            || key_lower.contains("full_attention_interval")
            || key_lower.contains("deltanet")
            || key_lower.contains("recurrent")
        {
            out.has_recurrent_state = true;
        }

        if key == "general.architecture" && val_type == 8 {
            if let Ok(Some(arch)) = read_gguf_string(&mut reader, version, 128) {
                let arch_lower = arch.to_ascii_lowercase();
                if arch_lower.contains("mamba")
                    || arch_lower.contains("rwkv")
                    || arch_lower.contains("qwen3next")
                    || arch_lower.contains("qwen35")
                    || arch_lower.contains("qwen3_5")
                    || arch_lower.contains("qwen38")
                    || arch_lower.contains("jamba")
                    || arch_lower.contains("bamba")
                    || arch_lower.contains("hybrid")
                {
                    out.has_recurrent_state = true;
                }
                out.architecture = Some(arch);
            } else {
                break;
            }
            continue;
        }

        if key_lower.ends_with(".block_count") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (1..=512).contains(&n)) {
                out.block_count = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".context_length") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (256..=4_194_304).contains(&n)) {
                out.context_length = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".attention.head_count") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (1..=1_024).contains(&n)) {
                out.attention_head_count = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".attention.head_count_kv") {
            let Ok(parsed) = read_gguf_u32_or_array_mean(&mut reader, version, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| n.is_finite() && n > 0.0 && n <= 1_024.0) {
                out.attention_head_count_kv = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".attention.key_length") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (1..=4_096).contains(&n)) {
                out.attention_key_length = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".attention.value_length") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (1..=4_096).contains(&n)) {
                out.attention_value_length = Some(n);
            }
            continue;
        }

        if key_lower.ends_with(".embedding_length") && is_gguf_int_type(val_type) {
            let Ok(parsed) = read_gguf_int_as_u32(&mut reader, val_type) else {
                break;
            };
            if let Some(n) = parsed.filter(|&n| (64..=131_072).contains(&n)) {
                out.embedding_length = Some(n);
            }
            continue;
        }

        if skip_gguf_value(&mut reader, version, val_type).is_err() {
            break;
        }
    }

    out
}

pub fn infer_quant_from_filename(upper_name: &str) -> String {
    const TAGS: &[&str] = &[
        // Unsloth Dynamic (UD-*) — longest first so UD-* never collapses to plain Q*/IQ*
        "UD-IQ2_XXS",
        "UD-IQ3_XXS",
        "UD-Q2_K_XL",
        "UD-Q3_K_XL",
        "UD-Q4_K_XL",
        "UD-Q5_K_XL",
        "UD-Q6_K_XL",
        "UD-Q8_K_XL",
        "UD-IQ2_XS",
        "UD-IQ3_XS",
        "UD-IQ4_XS",
        "UD-IQ4_NL",
        "UD-IQ1_S",
        "UD-IQ1_M",
        "UD-IQ2_S",
        "UD-IQ2_M",
        "UD-IQ3_S",
        "UD-IQ3_M",
        // Standard IQ quants (longer suffixes first)
        "IQ2_XXS",
        "IQ3_XXS",
        "IQ2_XS",
        "IQ3_XS",
        "IQ4_XS",
        "IQ4_NL",
        "IQ1_S",
        "IQ1_M",
        "IQ2_S",
        "IQ2_M",
        "IQ3_S",
        "IQ3_M",
        // Standard K/XL quants (longer suffixes before bare Q2_K / Q6_K)
        "Q2_K_XL",
        "Q3_K_XL",
        "Q4_K_XL",
        "Q5_K_XL",
        "Q6_K_XL",
        "Q8_K_XL",
        "Q2_K_L",
        "Q2_K_S",
        "Q3_K_L",
        "Q3_K_M",
        "Q3_K_S",
        "Q4_K_L",
        "Q4_K_M",
        "Q4_K_S",
        "Q5_K_L",
        "Q5_K_M",
        "Q5_K_S",
        "Q6_K_L",
        "Q2_K",
        "Q6_K",
        // MXFP / Ternary / Legacy / Float formats
        "MXFP4_MOE",
        "MXFP4",
        "TQ1_0",
        "TQ2_0",
        "Q4_0",
        "Q4_1",
        "Q5_0",
        "Q5_1",
        "Q8_0",
        "BF16",
        "FP16",
        "FP32",
        "F16",
        "F32",
    ];
    for tag in TAGS {
        if upper_name.contains(tag) {
            return (*tag).to_string();
        }
    }
    "GGUF".to_string()
}

pub fn build_profile_from_catalog(catalog: &CatalogModel, local_path: &Path) -> ModelProfile {
    let now = Utc::now().to_rfc3339();
    let size_bytes = std::fs::metadata(local_path)
        .map(|m| m.len() as i64)
        .unwrap_or(catalog.size_bytes as i64);

    ModelProfile {
        id: Uuid::new_v4().to_string(),
        name: catalog.name.clone(),
        display_name_fa: catalog.display_name_fa.clone(),
        file_path: local_path.to_string_lossy().to_string(),
        catalog_id: Some(catalog.id.clone()),
        size_bytes,
        quantization: catalog.quantization.clone(),
        architecture: catalog.family.clone(),
        params_b: catalog.params_b,
        system_prompt: DEFAULT_FARSI_SYSTEM_PROMPT.to_string(),
        chat_template: None,
        temperature: 0.7,
        top_p: 0.9,
        repeat_penalty: 1.1,
        ctx_size: 4096,
        n_gpu_layers: 999,
        flash_attn: true,
        kv_cache_type: "q8_0".to_string(),
        mmproj_path: None,
        lora_path: None,
        lora_scale: 1.0,
        is_custom: false,
        created_at: now.clone(),
        updated_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_minimal_gguf(path: &Path, extra_bytes: usize) {
        let mut f = File::create(path).unwrap();
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap();
        f.write_all(&291u64.to_le_bytes()).unwrap();
        f.write_all(&28u64.to_le_bytes()).unwrap();
        if extra_bytes > 0 {
            f.write_all(&vec![0u8; extra_bytes]).unwrap();
        }
    }

    #[test]
    fn validates_gguf_header_magic_and_rejects_invalid_files() {
        let tmp = tempfile::tempdir().unwrap();
        let valid_path = tmp.path().join("unsloth-farsi-Q4_K_M.gguf");
        write_minimal_gguf(&valid_path, 0);

        let info = inspect_gguf_file(&valid_path).unwrap();
        assert!(info.valid);
        assert_eq!(info.version, 3);
        assert_eq!(info.tensor_count, 291);
        assert_eq!(info.inferred_quant, "Q4_K_M");

        let bad_path = tmp.path().join("not-a-model.gguf");
        std::fs::write(&bad_path, b"THIS IS NOT A GGUF FILE AT ALL!!").unwrap();
        assert!(matches!(
            inspect_gguf_file(&bad_path),
            Err(AppError::InvalidGguf(_))
        ));
    }

    #[test]
    fn validates_split_shard_gguf_completeness_and_sums_total_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let shard1 = tmp.path().join("Qwen2.5-32B-Q4_K_M-00001-of-00003.gguf");
        let shard2 = tmp.path().join("Qwen2.5-32B-Q4_K_M-00002-of-00003.gguf");
        let shard3 = tmp.path().join("Qwen2.5-32B-Q4_K_M-00003-of-00003.gguf");

        write_minimal_gguf(&shard1, 100);
        write_minimal_gguf(&shard2, 200);

        // Missing shard 3 must fail validation with InvalidGguf
        let err = inspect_gguf_file(&shard1).unwrap_err();
        assert!(matches!(err, AppError::InvalidGguf(ref msg) if msg.contains("00003-of-00003")));

        // Once shard 3 exists, inspection succeeds and sums all 3 shard sizes
        write_minimal_gguf(&shard3, 300);
        let info = inspect_gguf_file(&shard1).unwrap();
        assert!(info.valid);
        assert_eq!(info.size_bytes, (24 + 100) + (24 + 200) + (24 + 300));
        assert_eq!(info.inferred_quant, "Q4_K_M");
    }

    #[test]
    fn infers_extended_gguf_quants_longest_first_and_defaults_to_gguf() {
        assert_eq!(
            infer_quant_from_filename("MODEL-UD-Q4_K_XL.GGUF"),
            "UD-Q4_K_XL"
        );
        assert_eq!(infer_quant_from_filename("MODEL-Q4_K_XL.GGUF"), "Q4_K_XL");
        assert_eq!(infer_quant_from_filename("MODEL-IQ1_S.GGUF"), "IQ1_S");
        assert_eq!(infer_quant_from_filename("MODEL-IQ2_XXS.GGUF"), "IQ2_XXS");
        assert_eq!(infer_quant_from_filename("MODEL-IQ3_XS.GGUF"), "IQ3_XS");
        assert_eq!(infer_quant_from_filename("MODEL-IQ4_NL.GGUF"), "IQ4_NL");
        assert_eq!(infer_quant_from_filename("MODEL-Q2_K_L.GGUF"), "Q2_K_L");
        assert_eq!(infer_quant_from_filename("MODEL-Q6_K_L.GGUF"), "Q6_K_L");
        assert_eq!(infer_quant_from_filename("MODEL-F32.GGUF"), "F32");
        assert_eq!(infer_quant_from_filename("MMPROJ-BF16.GGUF"), "BF16");
        assert_eq!(infer_quant_from_filename("CUSTOM-WEIGHTS.GGUF"), "GGUF");
    }

    #[test]
    fn inspects_gguf_metadata_for_hybrid_ssm_architecture_and_layers() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Qwen3.8-27B-Q4_K_M.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // v3
        buf.extend_from_slice(&128u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&4u64.to_le_bytes()); // kv_count

        let push_str = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u64).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        };
        // 1. general.architecture = "qwen3next" (type 8 = string)
        push_str(&mut buf, "general.architecture");
        buf.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut buf, "qwen3next");
        // 2. qwen3next.block_count = 64 (type 4 = u32)
        push_str(&mut buf, "qwen3next.block_count");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&64u32.to_le_bytes());
        // 3. qwen3next.context_length = 262144 (type 4 = u32)
        push_str(&mut buf, "qwen3next.context_length");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&262_144u32.to_le_bytes());
        // 4. qwen3next.ssm.state_size = 128 (type 4 = u32)
        push_str(&mut buf, "qwen3next.ssm.state_size");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&128u32.to_le_bytes());

        std::fs::write(&file, &buf).unwrap();
        let info = inspect_gguf_file(&file).unwrap();
        assert!(info.valid);
        assert_eq!(info.architecture.as_deref(), Some("qwen3next"));
        assert_eq!(info.block_count, Some(64));
        assert_eq!(info.context_length, Some(262_144));
        assert!(info.has_recurrent_state);
    }

    #[test]
    fn parses_gguf_metadata_after_skipping_large_string_array() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Qwen2.5-7B-Instruct-Q4_K_M.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // v3
        buf.extend_from_slice(&200u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&4u64.to_le_bytes()); // kv_count

        let push_str = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u64).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        };

        // 1. tokenizer.ggml.tokens = large string array (20,000 entries > 64 KiB buffer)
        push_str(&mut buf, "tokenizer.ggml.tokens");
        buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
        buf.extend_from_slice(&8u32.to_le_bytes()); // STRING elements
        let token_count: u64 = 20_000;
        buf.extend_from_slice(&token_count.to_le_bytes());
        for i in 0..token_count {
            let tok = format!("tok_{i:05}");
            push_str(&mut buf, &tok);
        }

        // 2. general.architecture = "qwen2"
        push_str(&mut buf, "general.architecture");
        buf.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut buf, "qwen2");

        // 3. qwen2.block_count = 28
        push_str(&mut buf, "qwen2.block_count");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&28u32.to_le_bytes());

        // 4. qwen2.context_length = 32768
        push_str(&mut buf, "qwen2.context_length");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&32_768u32.to_le_bytes());

        std::fs::write(&file, &buf).unwrap();
        let info = inspect_gguf_file(&file).unwrap();
        assert!(info.valid);
        assert_eq!(info.architecture.as_deref(), Some("qwen2"));
        assert_eq!(info.block_count, Some(28));
        assert_eq!(info.context_length, Some(32_768));
        assert!(!info.has_recurrent_state);
    }

    #[test]
    fn rejects_oversized_gguf_string_array_without_panicking() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&8u32.to_le_bytes()); // STRING elem_type
        payload.extend_from_slice(&512_001u64.to_le_bytes()); // exceeds 512_000 bound
        let mut reader = BufReader::new(std::io::Cursor::new(payload));
        let err = skip_gguf_value(&mut reader, 3, 9).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn extracts_scalar_attention_dimensions_and_embedding_length_from_gguf() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Qwen2.5-7B-Q4_K_M.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // v3
        buf.extend_from_slice(&339u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&8u64.to_le_bytes()); // kv_count

        let push_str = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u64).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        };
        let push_u32_kv = |b: &mut Vec<u8>, key: &str, val: u32| {
            push_str(b, key);
            b.extend_from_slice(&4u32.to_le_bytes());
            b.extend_from_slice(&val.to_le_bytes());
        };

        push_str(&mut buf, "general.architecture");
        buf.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut buf, "qwen2");

        push_u32_kv(&mut buf, "qwen2.block_count", 28);
        push_u32_kv(&mut buf, "qwen2.context_length", 32_768);
        push_u32_kv(&mut buf, "qwen2.embedding_length", 3_584);
        push_u32_kv(&mut buf, "qwen2.attention.head_count", 28);
        push_u32_kv(&mut buf, "qwen2.attention.head_count_kv", 4);
        push_u32_kv(&mut buf, "qwen2.attention.key_length", 128);
        push_u32_kv(&mut buf, "qwen2.attention.value_length", 128);

        std::fs::write(&file, &buf).unwrap();
        let info = inspect_gguf_file(&file).unwrap();
        assert!(info.valid);
        assert_eq!(info.architecture.as_deref(), Some("qwen2"));
        assert_eq!(info.block_count, Some(28));
        assert_eq!(info.context_length, Some(32_768));
        assert_eq!(info.embedding_length, Some(3_584));
        assert_eq!(info.attention_head_count, Some(28));
        assert_eq!(info.attention_head_count_kv, Some(4.0));
        assert_eq!(info.attention_key_length, Some(128));
        assert_eq!(info.attention_value_length, Some(128));
    }

    #[test]
    fn extracts_per_layer_array_head_count_kv_and_tolerates_truncated_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Hybrid-GQA-Q4_K_M.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // v3
        buf.extend_from_slice(&64u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&5u64.to_le_bytes()); // kv_count

        let push_str = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u64).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        };

        // 1. general.architecture = "jamba"
        push_str(&mut buf, "general.architecture");
        buf.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut buf, "jamba");

        // 2. jamba.block_count = 8
        push_str(&mut buf, "jamba.block_count");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&8u32.to_le_bytes());

        // 3. jamba.attention.head_count_kv = [0, 0, 0, 8, 0, 0, 0, 8] (type 9 = ARRAY of u32)
        push_str(&mut buf, "jamba.attention.head_count_kv");
        buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
        buf.extend_from_slice(&4u32.to_le_bytes()); // elem_type = u32
        buf.extend_from_slice(&8u64.to_le_bytes()); // len = 8
        for &v in &[0u32, 0, 0, 8, 0, 0, 0, 8] {
            buf.extend_from_slice(&v.to_le_bytes());
        }

        // 4. Subsequent keys must remain stream-aligned after reading the array
        push_str(&mut buf, "jamba.attention.head_count");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&32u32.to_le_bytes());

        // 5. jamba.embedding_length = 4096
        push_str(&mut buf, "jamba.embedding_length");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&4_096u32.to_le_bytes());

        std::fs::write(&file, &buf).unwrap();
        let info = inspect_gguf_file(&file).unwrap();
        assert!(info.valid);
        assert!(info.has_recurrent_state);
        assert_eq!(info.block_count, Some(8));
        assert_eq!(info.attention_head_count_kv, Some(2.0));
        assert_eq!(info.attention_head_count, Some(32));
        assert_eq!(info.embedding_length, Some(4_096));

        // Truncated header mid-KV must remain non-fatal and preserve already parsed fields
        let trunc_file = tmp.path().join("Truncated-Q4_K_M.gguf");
        let trunc_len = buf.len() - 6;
        std::fs::write(&trunc_file, &buf[..trunc_len]).unwrap();
        let trunc_info = inspect_gguf_file(&trunc_file).unwrap();
        assert!(trunc_info.valid);
        assert_eq!(trunc_info.attention_head_count_kv, Some(2.0));
        assert_eq!(trunc_info.attention_head_count, Some(32));
        assert_eq!(trunc_info.embedding_length, None);
    }

    #[test]
    fn preserves_fractional_mean_head_count_kv_for_sparse_hybrid_arrays() {
        let make_array_payload = |vals: &[u32]| {
            let mut payload = Vec::new();
            payload.extend_from_slice(&4u32.to_le_bytes()); // elem_type = u32
            payload.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                payload.extend_from_slice(&v.to_le_bytes());
            }
            payload
        };

        // 2 KV heads across 4 layers => mean 0.5 (not rounded up to 1)
        let half_payload = make_array_payload(&[0, 0, 0, 2]);
        let mut reader = BufReader::new(std::io::Cursor::new(half_payload));
        let mean_half = read_gguf_u32_or_array_mean(&mut reader, 3, 9)
            .unwrap()
            .unwrap();
        assert!((mean_half - 0.5).abs() < 1e-12, "got {mean_half}");

        // 2 KV heads across 8 layers => mean 0.25 (not rounded up to 1)
        let quarter_payload = make_array_payload(&[0, 0, 0, 1, 0, 0, 0, 1]);
        let mut reader = BufReader::new(std::io::Cursor::new(quarter_payload));
        let mean_quarter = read_gguf_u32_or_array_mean(&mut reader, 3, 9)
            .unwrap()
            .unwrap();
        assert!((mean_quarter - 0.25).abs() < 1e-12, "got {mean_quarter}");

        // End-to-end GGUF inspection keeps fractional head_count_kv < 1.0
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("SparseHybrid-Q4_K_M.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&64u64.to_le_bytes());
        buf.extend_from_slice(&3u64.to_le_bytes());
        let push_str = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u64).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        };
        push_str(&mut buf, "general.architecture");
        buf.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut buf, "qwen3next");
        push_str(&mut buf, "qwen3next.block_count");
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&64u32.to_le_bytes());
        push_str(&mut buf, "qwen3next.attention.head_count_kv");
        buf.extend_from_slice(&9u32.to_le_bytes());
        buf.extend_from_slice(&make_array_payload(&[0, 0, 0, 1, 0, 0, 0, 1]));

        std::fs::write(&file, &buf).unwrap();
        let info = inspect_gguf_file(&file).unwrap();
        assert!(info.valid);
        assert!(info.has_recurrent_state);
        assert!((info.attention_head_count_kv.unwrap() - 0.25).abs() < 1e-12);
    }

    #[test]
    fn ensures_fyby_identity_and_dedication_in_both_languages_without_duplication() {
        let fa_default =
            ensure_fyby_identity_in_system_prompt(LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT, "fa");
        assert!(fa_default.contains(FYBY_INTRO_FA));
        assert!(fa_default.contains("شهاب محی"));
        assert!(fa_default.contains("Shahab Mohi"));
        assert!(fa_default.contains("عبدالحمید بدیع‌الزمانی کردستانی"));
        assert!(fa_default.contains("زبان فعال برنامه: فارسی (FA)"));
        assert!(fa_default.contains("محیط برنامهٔ فای بای"));
        assert!(fa_default.contains("هرگز نام مدل پایه"));
        assert!(!fa_default.to_lowercase().contains("mohsen"));
        assert!(!fa_default.contains("محسن"));

        // Older stock defaults (CustomProfileForm, v2, v3) all upgrade cleanly to active locale (EN or FA)
        for legacy in [
            LEGACY_CUSTOM_FORM_FARSI_SYSTEM_PROMPT,
            LEGACY_V2_FARSI_SYSTEM_PROMPT,
            LEGACY_V2_ENGLISH_SYSTEM_PROMPT,
            LEGACY_V3_FARSI_SYSTEM_PROMPT,
            LEGACY_V3_ENGLISH_SYSTEM_PROMPT,
        ] {
            let en_upgraded = ensure_fyby_identity_in_system_prompt(legacy, "en");
            assert_eq!(en_upgraded, DEFAULT_ENGLISH_SYSTEM_PROMPT);
            let fa_upgraded = ensure_fyby_identity_in_system_prompt(legacy, "fa");
            assert_eq!(fa_upgraded, DEFAULT_FARSI_SYSTEM_PROMPT);
        }

        let en_default =
            ensure_fyby_identity_in_system_prompt(LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT, "en");
        assert!(en_default.contains(FYBY_INTRO_EN));
        assert!(en_default.contains("Abdolhamid Badi'ol-Zamani Kordestani"));
        assert!(en_default.contains("FYBY app environment"));
        assert!(en_default.contains("Active app language: English (EN)"));
        assert!(
            en_default.contains("never mention, question, or adopt any underlying base-model name")
        );
        assert!(!en_default.to_lowercase().contains("mohsen"));

        let custom_en = ensure_fyby_identity_in_system_prompt("You are a Rust expert.", "en");
        assert!(custom_en.starts_with(FYBY_PREAMBLE_EN));
        assert!(custom_en.ends_with("You are a Rust expert."));

        // Calling a second time must be idempotent
        let custom_en_again = ensure_fyby_identity_in_system_prompt(&custom_en, "en");
        assert_eq!(custom_en_again, custom_en);

        let custom_fa = ensure_fyby_identity_in_system_prompt("تو متخصص شعر فارسی هستی.", "fa");
        assert!(custom_fa.starts_with(FYBY_PREAMBLE_FA));
        assert!(custom_fa.contains("شهاب محی"));
        assert!(custom_fa.contains("Shahab Mohi"));
        assert!(custom_fa.contains("زبان فعال برنامه: فارسی (FA)"));
        assert_eq!(
            ensure_fyby_identity_in_system_prompt(&custom_fa, "fa"),
            custom_fa
        );
    }

    #[test]
    fn compact_preambles_fit_token_budget_and_preserve_identity_and_locale() {
        use crate::commands::chat::estimate_turn_tokens;

        let fa_preamble_tokens = estimate_turn_tokens(FYBY_COMPACT_PREAMBLE_FA, &[]);
        let fa_default_tokens = estimate_turn_tokens(COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT, &[]);
        assert!(
            (120..=180).contains(&fa_preamble_tokens),
            "expected FYBY_COMPACT_PREAMBLE_FA turn tokens in 120..=180, got {fa_preamble_tokens}"
        );
        assert!(
            (120..=180).contains(&fa_default_tokens),
            "expected COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT turn tokens in 120..=180, got {fa_default_tokens}"
        );

        // Verify remaining history budget at ctx_size = 2048 (budget 1536) and 4096 (budget 3072)
        assert!(
            1536usize.saturating_sub(fa_default_tokens) >= 1350,
            "expected >= 1350 remaining history tokens at ctx_size=2048, got {}",
            1536usize.saturating_sub(fa_default_tokens)
        );
        assert!(
            3072usize.saturating_sub(fa_default_tokens) >= 2890,
            "expected >= 2890 remaining history tokens at ctx_size=4096, got {}",
            3072usize.saturating_sub(fa_default_tokens)
        );

        let en_preamble_tokens = estimate_turn_tokens(FYBY_COMPACT_PREAMBLE_EN, &[]);
        let en_default_tokens = estimate_turn_tokens(COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT, &[]);
        assert!(
            (90..=130).contains(&en_preamble_tokens),
            "expected FYBY_COMPACT_PREAMBLE_EN turn tokens in 90..=130, got {en_preamble_tokens}"
        );
        assert!(
            (90..=130).contains(&en_default_tokens),
            "expected COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT turn tokens in 90..=130, got {en_default_tokens}"
        );

        for fa_compact in [
            FYBY_COMPACT_PREAMBLE_FA,
            COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT,
        ] {
            assert!(fa_compact.contains(FYBY_INTRO_FA));
            assert!(fa_compact.contains("شهاب محی"));
            assert!(fa_compact.contains("Shahab Mohi"));
            assert!(fa_compact.contains("زبان فعال برنامه: فارسی (FA)"));
            assert!(fa_compact.contains("نیم‌فاصله"));
            assert!(fa_compact.contains("هرگز نام مدل پایه"));
        }

        for en_compact in [
            FYBY_COMPACT_PREAMBLE_EN,
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT,
        ] {
            assert!(en_compact.contains(FYBY_INTRO_EN));
            assert!(en_compact.contains("Shahab Mohi"));
            assert!(en_compact.contains("شهاب محی"));
            assert!(en_compact.contains("Active app language: English (EN)"));
            assert!(en_compact.contains("never mention or adopt any underlying base-model name"));
        }
    }

    #[test]
    fn stock_detection_and_compact_custom_wrapping_are_idempotent() {
        for stock in [
            DEFAULT_FARSI_SYSTEM_PROMPT,
            DEFAULT_ENGLISH_SYSTEM_PROMPT,
            FYBY_PREAMBLE_FA,
            FYBY_PREAMBLE_EN,
            COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT,
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT,
            FYBY_COMPACT_PREAMBLE_FA,
            FYBY_COMPACT_PREAMBLE_EN,
        ] {
            assert!(
                is_stock_default_system_prompt(stock),
                "expected stock default detection to recognize prompt"
            );
            assert_eq!(
                ensure_fyby_identity_in_system_prompt_for_ctx(stock, "fa", 4096),
                COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT
            );
            assert_eq!(
                ensure_fyby_identity_in_system_prompt_for_ctx(stock, "en", 2048),
                COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT
            );
            assert_eq!(
                ensure_fyby_identity_in_system_prompt_for_ctx(stock, "fa", 8192),
                DEFAULT_FARSI_SYSTEM_PROMPT
            );
            assert_eq!(
                ensure_fyby_identity_in_system_prompt_for_ctx(stock, "en", 16384),
                DEFAULT_ENGLISH_SYSTEM_PROMPT
            );
        }

        let custom_fa =
            ensure_fyby_identity_in_system_prompt_for_ctx("تو متخصص تاریخ ایران هستی.", "fa", 4096);
        assert!(custom_fa.starts_with(FYBY_COMPACT_PREAMBLE_FA));
        assert!(custom_fa.ends_with("تو متخصص تاریخ ایران هستی."));
        assert_eq!(
            ensure_fyby_identity_in_system_prompt_for_ctx(&custom_fa, "fa", 4096),
            custom_fa
        );
        assert_eq!(
            ensure_fyby_identity_in_system_prompt_for_ctx(&custom_fa, "fa", 16384),
            custom_fa
        );

        let custom_en =
            ensure_fyby_identity_in_system_prompt_for_ctx("You are a SQL tutor.", "en", 2048);
        assert!(custom_en.starts_with(FYBY_COMPACT_PREAMBLE_EN));
        assert!(custom_en.ends_with("You are a SQL tutor."));
        assert_eq!(
            ensure_fyby_identity_in_system_prompt_for_ctx(&custom_en, "en", 2048),
            custom_en
        );
    }

    #[test]
    fn on_demand_fyby_help_matches_persian_and_english_queries_without_false_positives() {
        // Dedication / origin in FA and EN
        let ded_fa =
            build_on_demand_fyby_help_snippet("فای بای به یادبود چه کسی ساخته شده؟", "fa").unwrap();
        assert!(ded_fa.contains("عبدالحمید بدیع‌الزمانی کردستانی"));
        assert!(ded_fa.contains("شهاب محی"));

        let ded_en =
            build_on_demand_fyby_help_snippet("Who created FYBY and what is its dedication?", "en")
                .unwrap();
        assert!(ded_en.contains("Abdolhamid Badi'ol-Zamani Kordestani"));
        assert!(ded_en.contains("Shahab Mohi"));

        // Feature intents in FA and EN
        assert!(
            build_on_demand_fyby_help_snippet("چطور از پیش‌نمایش زنده استفاده کنم؟", "fa")
                .unwrap()
                .contains("Live Artifacts")
        );
        assert!(
            build_on_demand_fyby_help_snippet("How do Live Artifacts work?", "en")
                .unwrap()
                .contains("```mermaid")
        );
        assert!(
            build_on_demand_fyby_help_snippet("می‌خوام یک عکس بسازم", "fa")
                .unwrap()
                .contains("استودیو تصویر")
        );
        assert!(
            build_on_demand_fyby_help_snippet("Can I open Image Studio?", "en")
                .unwrap()
                .contains("Image Studio")
        );
        assert!(
            build_on_demand_fyby_help_snippet("چطور پایگاه دانش را وصل کنم؟", "fa")
                .unwrap()
                .contains("پایگاه دانش")
        );
        assert!(
            build_on_demand_fyby_help_snippet("How does Privacy Web Search work?", "en")
                .unwrap()
                .contains("Privacy Web Search")
        );
        assert!(
            build_on_demand_fyby_help_snippet("How do I configure MCP servers?", "en")
                .unwrap()
                .contains("MCP")
        );
        assert!(
            build_on_demand_fyby_help_snippet("تایپ صوتی و خوانش صوتی چطور کار می‌کند؟", "fa")
                .unwrap()
                .contains("TTS")
        );

        // Normal queries and substring/context traps must return None
        assert!(
            build_on_demand_fyby_help_snippet("سلام، یک شعر کوتاه درباره بهار بگو", "fa").is_none()
        );
        assert!(
            build_on_demand_fyby_help_snippet("Explain disk storage settings in Linux", "en")
                .is_none()
        );
        assert!(build_on_demand_fyby_help_snippet(
            "Who created the Python programming language?",
            "en"
        )
        .is_none());
        assert!(
            build_on_demand_fyby_help_snippet("تاریخچه پایتون را توضیح بده", "fa").is_none(),
            "substring 'تو' inside 'توضیح'/'پایتون' must not false-trigger"
        );
        assert!(
            build_on_demand_fyby_help_snippet("تولید دستور در موتور جستجو", "fa").is_none(),
            "substring 'تو' inside 'تولید'/'دستور'/'موتور' must not false-trigger"
        );
        assert!(
            build_on_demand_fyby_help_snippet("Who created this layout?", "en").is_none(),
            "substring 'you' inside 'layout' must not false-trigger"
        );
        assert!(
            build_on_demand_fyby_help_snippet("How do I buy a dedicated GPU?", "en").is_none(),
            "'dedicated GPU' without FYBY context must not trigger dedication"
        );
        assert!(
            build_on_demand_fyby_help_snippet("یک شعر زیبا برای پدربزرگم بگو", "fa").is_none(),
            "'پدربزرگم' without FYBY context must not trigger dedication"
        );
        assert!(
            build_on_demand_fyby_help_snippet("شهاب‌سنگ چیست و از کجا می‌آید؟", "fa").is_none(),
            "'شهاب‌سنگ' without FYBY context must not trigger creator block"
        );
        assert!(
            build_on_demand_fyby_help_snippet("He whispers quietly while a bagpiper plays", "en")
                .is_none(),
            "'whispers'/'bagpiper' must not trigger voice/TTS help"
        );
        assert!(
            build_on_demand_fyby_help_snippet("Fix CI build artifact upload error", "en").is_none(),
            "CI build artifact must not trigger Live Artifacts help"
        );
        assert!(
            build_on_demand_fyby_help_snippet("Debug this ```html\n<div>hi</div>\n```", "en")
                .is_none(),
            "debugging HTML snippet without FYBY context must not trigger Live Artifacts help"
        );

        // New common FA/EN identity & overview phrasings
        assert!(
            build_on_demand_fyby_help_snippet("فای بای را چه کسی ساخت؟", "fa")
                .unwrap()
                .contains("شهاب محی")
        );
        assert!(build_on_demand_fyby_help_snippet("تو را کی ساخت؟", "fa")
            .unwrap()
            .contains("شهاب محی"));
        assert!(build_on_demand_fyby_help_snippet("فای بای چیست؟", "fa")
            .unwrap()
            .contains("معرفی برنامهٔ فای بای"));
        assert!(build_on_demand_fyby_help_snippet("What is FYBY?", "en")
            .unwrap()
            .contains("FYBY app overview"));
        assert!(build_on_demand_fyby_help_snippet("What can you do?", "en")
            .unwrap()
            .contains("FYBY app overview"));
    }
}
