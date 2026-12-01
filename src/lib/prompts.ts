import { normalizePersianInput } from '@/lib/persian';

export type PromptCategory =
  | 'writing'
  | 'translation'
  | 'coding'
  | 'analysis'
  | 'custom';

export interface PromptTemplate {
  id: string;
  titleFa: string;
  titleEn: string;
  descriptionFa: string;
  descriptionEn: string;
  category: PromptCategory;
  content: string;
  builtIn: boolean;
  createdAt?: string;
}

export const CUSTOM_PROMPTS_STORAGE_KEY = 'fyby:customPrompts';

export const BUILT_IN_PROMPTS: readonly PromptTemplate[] = [
  {
    id: 'builtin-persian-proofread',
    titleFa: 'ویراستاری حرفه‌ای فارسی',
    titleEn: 'Professional Persian Proofreading',
    descriptionFa: 'اصلاح نگارش، نیم‌فاصله، علائم سجاوندی و روان‌سازی متن فارسی',
    descriptionEn: 'Refine Persian orthography, ZWNJ spacing, punctuation, and flow',
    category: 'writing',
    content:
      'لطفاً متن زیر را از نظر نگارش فارسی، رعایت دقیق نیم‌فاصله‌ها، علائم سجاوندی و روانی جملات به‌صورت حرفه‌ای ویراستاری کن. ابتدا نسخه ویرایش‌شده را ارائه بده و سپس فهرست کوتاهی از مهم‌ترین اصلاحات انجام‌شده بنویس:\n\n',
    builtIn: true,
  },
  {
    id: 'builtin-technical-translate',
    titleFa: 'ترجمه روان تخصصی',
    titleEn: 'Fluent Technical Translation',
    descriptionFa: 'ترجمه دقیق و طبیعی فارسی↔انگلیسی با حفظ اصطلاحات فنی',
    descriptionEn: 'Accurate, natural Persian↔English translation preserving technical terms',
    category: 'translation',
    content:
      'متن زیر را با لحنی روان، طبیعی و دقیق ترجمه کن (اگر انگلیسی است به فارسی معیار و اگر فارسی است به انگلیسی حرفه‌ای). اصطلاحات تخصصی کلیدی را در پرانتز حفظ کن و از ترجمه ماشینی تحت‌اللفظی پرهیز کن:\n\n',
    builtIn: true,
  },
  {
    id: 'builtin-code-explain-optimize',
    titleFa: 'توضیح و بهینه‌سازی کد',
    titleEn: 'Explain & Optimize Code',
    descriptionFa: 'بررسی خطاهای پنهان، پیچیدگی زمانی و بازنویسی تمیز کد',
    descriptionEn: 'Analyze bugs, complexity, and refactor into clean, fast code',
    category: 'coding',
    content:
      'کد زیر را تحلیل کن:\n۱. عملکرد آن را به‌صورت خلاصه و روشن توضیح بده.\n۲. خطاهای احتمالی، حالت‌های مرزی (edge cases) و گلوگاه‌های کارایی را مشخص کن.\n۳. نسخه بهینه‌شده و خواناتر را همراه با دلیل تغییرات ارائه بده:\n\n```\n\n```',
    builtIn: true,
  },
  {
    id: 'builtin-structured-summary',
    titleFa: 'خلاصه‌سازی ساختاریافته',
    titleEn: 'Structured Summary',
    descriptionFa: 'استخراج نکات کلیدی، تصمیم‌ها و اقدامات بعدی به شکل منظم',
    descriptionEn: 'Extract key takeaways, decisions, and action items cleanly',
    category: 'analysis',
    content:
      'متن زیر را به‌صورت ساختاریافته در سه بخش خلاصه کن:\n- **خلاصه اجرایی (۲ تا ۳ جمله)**\n- **نکات کلیدی (به‌صورت بولت‌پوینت)**\n- **اقدامات یا نتیجه‌گیری‌های عملی**\n\n',
    builtIn: true,
  },
  {
    id: 'builtin-formal-email',
    titleFa: 'نگارش ایمیل رسمی',
    titleEn: 'Formal Email Draft',
    descriptionFa: 'تنظیم ایمیل حرفه‌ای و مؤدبانه با موضوع دقیق و ساختار استاندارد',
    descriptionEn: 'Draft a polished, polite formal email with clear subject and CTA',
    category: 'writing',
    content:
      'بر اساس اطلاعات زیر، یک ایمیل رسمی، مؤدبانه و شفاف بنویس (همراه با عنوان/Subject مناسب، سلام رسمی، متن اصلی کوتاه و جمع‌بندی حرفه‌ای):\n- مخاطب:\n- هدف ایمیل:\n- نکات کلیدی:\n',
    builtIn: true,
  },
  {
    id: 'builtin-step-by-step-analysis',
    titleFa: 'تحلیل منطقی گام‌به‌گام',
    titleEn: 'Step-by-Step Logical Analysis',
    descriptionFa: 'شکستن مسئله پیچیده، سنجش گزینه‌ها و ارائه جمع‌بندی مستدل',
    descriptionEn: 'Decompose complex problems, compare trade-offs, and conclude clearly',
    category: 'analysis',
    content:
      'مسئله زیر را گام‌به‌گام و منطقی تحلیل کن:\n۱. تعریف دقیق مسئله و مفروضات\n۲. بررسی گزینه‌های ممکن همراه با مزایا و معایب هرکدام\n۳. پیشنهاد نهایی مستدل و ریسک‌هایی که باید مدیریت شوند:\n\n',
    builtIn: true,
  },
] as const;

function sanitizeStoredPrompt(raw: unknown): PromptTemplate | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.id !== 'string' || !obj.id.trim()) return null;
  if (typeof obj.content !== 'string' || !obj.content.trim()) return null;

  const titleFa =
    typeof obj.titleFa === 'string' && obj.titleFa.trim()
      ? obj.titleFa.trim()
      : typeof obj.titleEn === 'string' && obj.titleEn.trim()
        ? obj.titleEn.trim()
        : 'الگوی سفارشی';
  const titleEn =
    typeof obj.titleEn === 'string' && obj.titleEn.trim() ? obj.titleEn.trim() : titleFa;

  const validCategories: PromptCategory[] = [
    'writing',
    'translation',
    'coding',
    'analysis',
    'custom',
  ];
  const category: PromptCategory =
    typeof obj.category === 'string' &&
    validCategories.includes(obj.category as PromptCategory)
      ? (obj.category as PromptCategory)
      : 'custom';

  return {
    id: obj.id,
    titleFa,
    titleEn,
    descriptionFa: typeof obj.descriptionFa === 'string' ? obj.descriptionFa : '',
    descriptionEn: typeof obj.descriptionEn === 'string' ? obj.descriptionEn : '',
    category,
    content: obj.content,
    builtIn: false,
    createdAt: typeof obj.createdAt === 'string' ? obj.createdAt : undefined,
  };
}

export function loadCustomPrompts(): PromptTemplate[] {
  if (typeof localStorage === 'undefined') return [];
  try {
    const raw = localStorage.getItem(CUSTOM_PROMPTS_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const result: PromptTemplate[] = [];
    for (const item of parsed) {
      const clean = sanitizeStoredPrompt(item);
      if (clean) result.push(clean);
    }
    return result;
  } catch {
    return [];
  }
}

export function saveCustomPrompts(prompts: PromptTemplate[]): void {
  if (typeof localStorage === 'undefined') return;
  try {
    const customOnly = prompts.filter((p) => !p.builtIn);
    localStorage.setItem(CUSTOM_PROMPTS_STORAGE_KEY, JSON.stringify(customOnly));
  } catch {
    // ignore storage quota errors
  }
}

export function getAllPrompts(): PromptTemplate[] {
  return [...BUILT_IN_PROMPTS, ...loadCustomPrompts()];
}

export interface AddCustomPromptInput {
  title: string;
  content: string;
  titleEn?: string;
  descriptionFa?: string;
  descriptionEn?: string;
  category?: PromptCategory;
}

export function addCustomPrompt(input: AddCustomPromptInput): PromptTemplate {
  const title = input.title.trim();
  const content = input.content.trim();
  if (!title) {
    throw new Error('Prompt template title cannot be empty');
  }
  if (!content) {
    throw new Error('Prompt template content cannot be empty');
  }

  const created: PromptTemplate = {
    id: `custom-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    titleFa: title,
    titleEn: (input.titleEn ?? title).trim() || title,
    descriptionFa: (input.descriptionFa ?? '').trim(),
    descriptionEn: (input.descriptionEn ?? input.descriptionFa ?? '').trim(),
    category: input.category ?? 'custom',
    content,
    builtIn: false,
    createdAt: new Date().toISOString(),
  };

  const existing = loadCustomPrompts();
  saveCustomPrompts([created, ...existing]);
  return created;
}

export function updateCustomPrompt(
  id: string,
  patch: Partial<
    Pick<
      PromptTemplate,
      'titleFa' | 'titleEn' | 'descriptionFa' | 'descriptionEn' | 'content' | 'category'
    >
  >,
): PromptTemplate | null {
  const existing = loadCustomPrompts();
  let updated: PromptTemplate | null = null;
  const next = existing.map((item) => {
    if (item.id !== id) return item;
    updated = {
      ...item,
      ...patch,
      builtIn: false,
    };
    return updated;
  });
  if (updated) {
    saveCustomPrompts(next);
  }
  return updated;
}

export function deleteCustomPrompt(id: string): PromptTemplate[] {
  const next = loadCustomPrompts().filter((item) => item.id !== id);
  saveCustomPrompts(next);
  return next;
}

/**
 * Searches built-in and custom prompt templates with Persian Kaf/Yeh normalization
 * and case-insensitive matching across titles, descriptions, and content.
 */
export function searchPrompts(
  query: string,
  prompts: readonly PromptTemplate[] = getAllPrompts(),
): PromptTemplate[] {
  const normalized = normalizePersianInput(query).trim().toLowerCase();
  if (!normalized) return [...prompts];

  return prompts.filter((p) => {
    const haystack = normalizePersianInput(
      `${p.titleFa} ${p.titleEn} ${p.descriptionFa} ${p.descriptionEn} ${p.content} ${p.category}`,
    ).toLowerCase();
    return haystack.includes(normalized);
  });
}
