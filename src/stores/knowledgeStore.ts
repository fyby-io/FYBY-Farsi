import { create } from 'zustand';

import { normalizePersianInput } from '@/lib/persian';
import {
  api,
  extractErrorPayload,
  isTauriRuntime,
  pickKnowledgeFiles,
  pickKnowledgeFolder,
} from '@/lib/tauri';
import type {
  KnowledgeCitation,
  KnowledgeCollection,
  KnowledgeDocument,
  KnowledgeImportSummary,
  KnowledgeSearchHit,
} from '@/lib/types';
import { useChatStore } from '@/stores/chatStore';
import { notify } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

interface PreviewDocEntry {
  doc: KnowledgeDocument;
  sections: { id: string; ordinal: number; heading: string; content: string }[];
}

const PREVIEW_COLLECTION_ID = 'preview-col-farsi-docs';
const PREVIEW_COLLECTIONS: KnowledgeCollection[] = [
  {
    id: PREVIEW_COLLECTION_ID,
    name: 'مستندات معماری فای بای',
    description: 'نمونه مجموعه آفلاین بدون امبدینگ (جستجوی فوری FTS5 BM25)',
    sourceFolder: 'F:/Docs/FYBY-Architecture',
    documentCount: 2,
    sectionCount: 4,
    totalChars: 1240,
    createdAt: new Date(Date.now() - 86_400_000).toISOString(),
    updatedAt: new Date().toISOString(),
  },
];

const PREVIEW_DOCS: Record<string, PreviewDocEntry[]> = {
  [PREVIEW_COLLECTION_ID]: [
    {
      doc: {
        id: 'preview-doc-1',
        collectionId: PREVIEW_COLLECTION_ID,
        fileName: 'architecture-fa.md',
        relativePath: 'docs/architecture-fa.md',
        sourcePath: 'F:/Docs/FYBY-Architecture/docs/architecture-fa.md',
        fileKind: 'markdown',
        sizeBytes: 3420,
        charCount: 780,
        sectionCount: 2,
        contentHash: 'preview-hash-1',
        modifiedMs: Date.now() - 3600_000,
        indexedAt: new Date().toISOString(),
      },
      sections: [
        {
          id: 'preview-sec-1',
          ordinal: 0,
          heading: 'معماری بدون امبدینگ > جستجوی FTS5 فارسی',
          content:
            'فای بای به‌جای مدل‌های سنگین امبدینگ و پایگاه داده برداری، از موتور بومی SQLite FTS5 با نرمال‌سازی فارسی (حفظ نیم‌فاصله، یکسان‌سازی ک/ی عربی و حذف اعراب) و رتبه‌بندی BM25 استفاده می‌کند تا بدون مصرف VRAM پاسخ‌های مستند ارائه دهد.',
        },
        {
          id: 'preview-sec-2',
          ordinal: 1,
          heading: 'معماری بدون امبدینگ > خوانش مستقیم مجموعه‌های کوچک',
          content:
            'اگر حجم کل اسناد یک مجموعه در ۳۰٪ پنجره بافت مدل جا بگیرد، تمام متن اسناد به‌صورت کامل و بدون تکه‌تکه‌کردن کور به مدل تحویل داده می‌شود تا هیچ نکته‌ای از دست نرود.',
        },
      ],
    },
    {
      doc: {
        id: 'preview-doc-2',
        collectionId: PREVIEW_COLLECTION_ID,
        fileName: 'kashan-guide.pdf',
        relativePath: 'guides/kashan-guide.pdf',
        sourcePath: 'F:/Docs/FYBY-Architecture/guides/kashan-guide.pdf',
        fileKind: 'pdf',
        sizeBytes: 184_320,
        charCount: 460,
        sectionCount: 2,
        contentHash: 'preview-hash-2',
        modifiedMs: Date.now() - 7200_000,
        indexedAt: new Date().toISOString(),
      },
      sections: [
        {
          id: 'preview-sec-3',
          ordinal: 0,
          heading: 'Page 1',
          content:
            'طراحی بصری فای بای از قالی اصیل کاشان، ترنج لاجوردی و فیروزه‌ای، و بافت پشم گبه دست‌بافت الهام گرفته است و در سه پوسته فرش مشکی، فرش کرم و تیره ساده ارائه می‌شود.',
        },
        {
          id: 'preview-sec-4',
          ordinal: 1,
          heading: 'Page 2',
          content:
            'استودیو تصویر محلی با موتور مستقل stable-diffusion.cpp و مدل Z-Image-Turbo روی کارت‌های NVIDIA/AMD (Vulkan) و Apple Silicon (Metal) اجرا می‌شود.',
        },
      ],
    },
  ],
};

function normalizePreviewSearch(input: string): string {
  return normalizePersianInput(input)
    .replace(/[\u064B-\u065F\u0670\u0640]/g, '')
    .replace(/\u200C/g, ' ')
    .toLowerCase();
}

export function previewSearchKnowledge(
  collectionId: string | null,
  rawQuery: string,
  previewDocsMap: Record<string, PreviewDocEntry[]>,
): KnowledgeSearchHit[] {
  const q = normalizePreviewSearch(rawQuery).trim();
  if (!q) return [];
  const terms = q.split(/\s+/).filter((t) => t.length >= 2);
  if (terms.length === 0) return [];

  const targetCollections = collectionId
    ? [collectionId]
    : Object.keys(previewDocsMap);
  const hits: KnowledgeSearchHit[] = [];

  for (const cid of targetCollections) {
    const entries = previewDocsMap[cid] ?? [];
    for (const entry of entries) {
      for (const sec of entry.sections) {
        const hay = normalizePreviewSearch(
          `${entry.doc.fileName} ${entry.doc.relativePath} ${sec.heading} ${sec.content}`,
        );
        const score = terms.reduce(
          (acc, term) => acc + (hay.includes(term) ? 1 : 0),
          0,
        );
        if (score > 0) {
          hits.push({
            sectionId: sec.id,
            documentId: entry.doc.id,
            collectionId: cid,
            fileName: entry.doc.fileName,
            relativePath: entry.doc.relativePath,
            fileKind: entry.doc.fileKind,
            heading: sec.heading,
            excerpt:
              sec.content.length > 180
                ? `${sec.content.slice(0, 180).trimEnd()}…`
                : sec.content,
            ordinal: sec.ordinal,
            rank: -score,
          });
        }
      }
    }
  }

  return hits.sort((a, b) => a.rank - b.rank).slice(0, 20);
}

export function previewBuildCitations(
  collectionId: string,
  prompt: string,
): KnowledgeCitation[] {
  const state = useKnowledgeStore.getState();
  const hits = previewSearchKnowledge(collectionId, prompt, state._previewDocs);
  if (hits.length > 0) {
    return hits.slice(0, 3).map((h) => ({
      documentId: h.documentId,
      fileName: h.fileName,
      relativePath: h.relativePath,
      heading: h.heading,
      excerpt: h.excerpt,
      mode: 'bm25',
    }));
  }
  const entries = state._previewDocs[collectionId] ?? [];
  return entries.slice(0, 3).map((e) => ({
    documentId: e.doc.id,
    fileName: e.doc.fileName,
    relativePath: e.doc.relativePath,
    heading: e.sections[0]?.heading ?? 'Overview',
    excerpt: (e.sections[0]?.content ?? '').slice(0, 160),
    mode: 'full',
  }));
}

interface KnowledgeState {
  collections: KnowledgeCollection[];
  selectedCollectionId: string | null;
  documentsByCollection: Record<string, KnowledgeDocument[]>;
  searchQuery: string;
  searchCollectionFilter: string | null;
  searchResults: KnowledgeSearchHit[];
  searching: boolean;
  loading: boolean;
  importing: boolean;
  lastImportSummary: KnowledgeImportSummary | null;
  _previewDocs: Record<string, PreviewDocEntry[]>;

  hydrate: () => Promise<void>;
  selectCollection: (id: string | null) => Promise<void>;
  loadDocuments: (collectionId: string) => Promise<void>;
  createCollection: (name: string, description?: string) => Promise<KnowledgeCollection | null>;
  deleteCollection: (id: string) => Promise<void>;
  importFilesDialog: (collectionId: string) => Promise<KnowledgeImportSummary | null>;
  importFolderDialog: (collectionId?: string | null) => Promise<KnowledgeImportSummary | null>;
  resyncCollection: (collectionId: string) => Promise<KnowledgeImportSummary | null>;
  deleteDocument: (collectionId: string, documentId: string) => Promise<void>;
  setSearchQuery: (query: string) => void;
  setSearchCollectionFilter: (collectionId: string | null) => void;
  runSearch: (query?: string, collectionId?: string | null) => Promise<void>;
  attachCollectionToActiveChat: (collectionId: string | null) => Promise<void>;
}

export const useKnowledgeStore = create<KnowledgeState>((set, get) => ({
  collections: [],
  selectedCollectionId: null,
  documentsByCollection: {},
  searchQuery: '',
  searchCollectionFilter: null,
  searchResults: [],
  searching: false,
  loading: false,
  importing: false,
  lastImportSummary: null,
  _previewDocs: PREVIEW_DOCS,

  hydrate: async () => {
    if (!isTauriRuntime()) {
      set((s) => {
        if (s.collections.length > 0) return s;
        const docsMap: Record<string, KnowledgeDocument[]> = {};
        for (const [cid, entries] of Object.entries(s._previewDocs)) {
          docsMap[cid] = entries.map((e) => e.doc);
        }
        return {
          collections: PREVIEW_COLLECTIONS,
          selectedCollectionId: PREVIEW_COLLECTIONS[0]?.id ?? null,
          documentsByCollection: docsMap,
        };
      });
      return;
    }

    set({ loading: true });
    try {
      const collections = await api.listKnowledgeCollections();
      const currentSelected = get().selectedCollectionId;
      const nextSelected =
        currentSelected && collections.some((c) => c.id === currentSelected)
          ? currentSelected
          : collections[0]?.id ?? null;

      set({
        collections,
        selectedCollectionId: nextSelected,
        loading: false,
      });
      if (nextSelected) {
        await get().loadDocuments(nextSelected);
      }
    } catch (err) {
      set({ loading: false });
      const payload = extractErrorPayload(err);
      notify({
        message: payload.messageFa,
        tone: 'error',
        category: 'system',
        dedupeKey: 'knowledge-hydrate-err',
      });
    }
  },

  selectCollection: async (id) => {
    set({ selectedCollectionId: id });
    if (id) {
      await get().loadDocuments(id);
    }
  },

  loadDocuments: async (collectionId) => {
    if (!isTauriRuntime()) {
      const entries = get()._previewDocs[collectionId] ?? [];
      set((s) => ({
        documentsByCollection: {
          ...s.documentsByCollection,
          [collectionId]: entries.map((e) => e.doc),
        },
      }));
      return;
    }

    try {
      const docs = await api.listKnowledgeDocuments(collectionId);
      set((s) => ({
        documentsByCollection: {
          ...s.documentsByCollection,
          [collectionId]: docs,
        },
      }));
    } catch (err) {
      const payload = extractErrorPayload(err);
      notify({
        message: payload.messageFa,
        tone: 'error',
        category: 'system',
      });
    }
  },

  createCollection: async (name, description = '') => {
    const trimmed = name.trim();
    if (!trimmed) return null;
    const isEn = useSettingsStore.getState().locale === 'en';

    if (!isTauriRuntime()) {
      const now = new Date().toISOString();
      const created: KnowledgeCollection = {
        id: `preview-col-${Date.now()}`,
        name: trimmed,
        description: description.trim(),
        sourceFolder: null,
        documentCount: 0,
        sectionCount: 0,
        totalChars: 0,
        createdAt: now,
        updatedAt: now,
      };
      set((s) => ({
        collections: [created, ...s.collections],
        selectedCollectionId: created.id,
        documentsByCollection: { ...s.documentsByCollection, [created.id]: [] },
        _previewDocs: { ...s._previewDocs, [created.id]: [] },
      }));
      notify({
        message: isEn
          ? `Created knowledge collection "${trimmed}".`
          : `مجموعه اسناد «${trimmed}» ساخته شد.`,
        tone: 'success',
        category: 'system',
      });
      return created;
    }

    try {
      const created = await api.createKnowledgeCollection(trimmed, description);
      set((s) => ({
        collections: [created, ...s.collections],
        selectedCollectionId: created.id,
        documentsByCollection: { ...s.documentsByCollection, [created.id]: [] },
      }));
      notify({
        message: isEn
          ? `Created knowledge collection "${trimmed}".`
          : `مجموعه اسناد «${trimmed}» ساخته شد.`,
        tone: 'success',
        category: 'system',
      });
      return created;
    } catch (err) {
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
      return null;
    }
  },

  deleteCollection: async (id) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (isTauriRuntime()) {
      try {
        await api.deleteKnowledgeCollection(id);
      } catch (err) {
        const payload = extractErrorPayload(err);
        notify({ message: payload.messageFa, tone: 'error', category: 'system' });
        return;
      }
    }

    set((s) => {
      const nextCols = s.collections.filter((c) => c.id !== id);
      const nextDocs = { ...s.documentsByCollection };
      delete nextDocs[id];
      const nextPreview = { ...s._previewDocs };
      delete nextPreview[id];
      const nextSelected =
        s.selectedCollectionId === id ? (nextCols[0]?.id ?? null) : s.selectedCollectionId;
      return {
        collections: nextCols,
        selectedCollectionId: nextSelected,
        documentsByCollection: nextDocs,
        _previewDocs: nextPreview,
        searchCollectionFilter:
          s.searchCollectionFilter === id ? null : s.searchCollectionFilter,
      };
    });

    // Detach locally in chatStore if any conversation or pending welcome draft referenced this deleted collection
    useChatStore.setState((cs) => ({
      pendingKnowledgeCollectionId:
        cs.pendingKnowledgeCollectionId === id ? null : cs.pendingKnowledgeCollectionId,
      conversations: cs.conversations.map((c) =>
        c.knowledgeCollectionId === id ? { ...c, knowledgeCollectionId: null } : c,
      ),
    }));

    notify({
      message: isEn ? 'Knowledge collection deleted.' : 'مجموعه اسناد حذف شد.',
      tone: 'info',
      category: 'system',
    });
  },

  importFilesDialog: async (collectionId) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Local PDF/DOCX/folder indexing runs in the FYBY desktop app.'
          : 'افزودن فایل‌های PDF، DOCX و پوشه محلی در نسخه دسکتاپ فای بای اجرا می‌شود.',
        tone: 'info',
        category: 'system',
        dedupeKey: 'knowledge-preview-import',
      });
      return null;
    }

    const paths = await pickKnowledgeFiles(
      isEn
        ? 'Select documents to index (PDF, DOCX, Markdown, Text, Code)'
        : 'انتخاب اسناد محلی برای نمایه‌سازی (PDF، DOCX، Markdown، متن، کد)',
    );
    if (paths.length === 0) return null;

    set({ importing: true });
    try {
      const summary = await api.importKnowledgeFiles(collectionId, paths);
      set((s) => ({
        importing: false,
        lastImportSummary: summary,
        collections: s.collections.map((c) =>
          c.id === summary.collection.id ? summary.collection : c,
        ),
      }));
      await get().loadDocuments(collectionId);

      const added = summary.imported + summary.updated;
      notify({
        message: isEn
          ? `Indexed ${added} document(s)${summary.failed.length > 0 ? ` (${summary.failed.length} skipped)` : ''}.`
          : `${added} سند با موفقیت نمایه‌سازی شد${summary.failed.length > 0 ? ` (${summary.failed.length} مورد خطا داشت)` : ''}.`,
        tone: summary.failed.length > 0 && added === 0 ? 'warning' : 'success',
        category: 'system',
      });
      return summary;
    } catch (err) {
      set({ importing: false });
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
      return null;
    }
  },

  importFolderDialog: async (collectionId = null) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Local folder scanning runs in the FYBY desktop app.'
          : 'اسکن و همگام‌سازی پوشه محلی در نسخه دسکتاپ فای بای اجرا می‌شود.',
        tone: 'info',
        category: 'system',
        dedupeKey: 'knowledge-preview-folder',
      });
      return null;
    }

    const folder = await pickKnowledgeFolder(
      isEn
        ? 'Select a local folder to index (zero-embedding FTS5)'
        : 'انتخاب پوشه محلی برای نمایه‌سازی فوری اسناد',
    );
    if (!folder) return null;

    set({ importing: true });
    try {
      const summary = await api.importKnowledgeFolder(folder, collectionId, null);
      set((s) => {
        const exists = s.collections.some((c) => c.id === summary.collection.id);
        const nextCols = exists
          ? s.collections.map((c) =>
              c.id === summary.collection.id ? summary.collection : c,
            )
          : [summary.collection, ...s.collections];
        return {
          importing: false,
          lastImportSummary: summary,
          collections: nextCols,
          selectedCollectionId: summary.collection.id,
        };
      });
      await get().loadDocuments(summary.collection.id);

      notify({
        message: isEn
          ? `Folder indexed: ${summary.imported} new, ${summary.updated} updated, ${summary.skippedUnchanged} unchanged.`
          : `پوشه نمایه‌سازی شد: ${summary.imported} جدید، ${summary.updated} به‌روزرسانی، ${summary.skippedUnchanged} بدون تغییر.`,
        tone: 'success',
        category: 'system',
      });
      return summary;
    } catch (err) {
      set({ importing: false });
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
      return null;
    }
  },

  resyncCollection: async (collectionId) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Preview collection is already up to date.'
          : 'مجموعه پیش‌نمایش به‌روز است.',
        tone: 'info',
        category: 'system',
      });
      return null;
    }

    set({ importing: true });
    try {
      const summary = await api.resyncKnowledgeCollection(collectionId);
      set((s) => ({
        importing: false,
        lastImportSummary: summary,
        collections: s.collections.map((c) =>
          c.id === summary.collection.id ? summary.collection : c,
        ),
      }));
      await get().loadDocuments(collectionId);

      notify({
        message: isEn
          ? `Synced folder: ${summary.imported} added, ${summary.updated} updated, ${summary.removedMissing} removed.`
          : `همگام‌سازی انجام شد: ${summary.imported} افزوده، ${summary.updated} به‌روزرسانی، ${summary.removedMissing} حذف.`,
        tone: 'success',
        category: 'system',
      });
      return summary;
    } catch (err) {
      set({ importing: false });
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
      return null;
    }
  },

  deleteDocument: async (collectionId, documentId) => {
    if (isTauriRuntime()) {
      try {
        await api.deleteKnowledgeDocument(documentId);
        await get().hydrate();
        await get().loadDocuments(collectionId);
      } catch (err) {
        const payload = extractErrorPayload(err);
        notify({ message: payload.messageFa, tone: 'error', category: 'system' });
      }
      return;
    }

    set((s) => {
      const remainingEntries = (s._previewDocs[collectionId] ?? []).filter(
        (e) => e.doc.id !== documentId,
      );
      const docs = remainingEntries.map((e) => e.doc);
      return {
        _previewDocs: { ...s._previewDocs, [collectionId]: remainingEntries },
        documentsByCollection: { ...s.documentsByCollection, [collectionId]: docs },
        collections: s.collections.map((c) =>
          c.id === collectionId
            ? {
                ...c,
                documentCount: docs.length,
                sectionCount: docs.reduce((acc, d) => acc + d.sectionCount, 0),
                totalChars: docs.reduce((acc, d) => acc + d.charCount, 0),
              }
            : c,
        ),
      };
    });
  },

  setSearchQuery: (query) => set({ searchQuery: query }),

  setSearchCollectionFilter: (collectionId) =>
    set({ searchCollectionFilter: collectionId }),

  runSearch: async (queryOverride, collectionOverride) => {
    const query = (queryOverride ?? get().searchQuery).trim();
    const filterCol =
      collectionOverride !== undefined
        ? collectionOverride
        : get().searchCollectionFilter;

    if (!query) {
      set({ searchResults: [], searching: false });
      return;
    }

    if (!isTauriRuntime()) {
      const hits = previewSearchKnowledge(filterCol, query, get()._previewDocs);
      set({ searchResults: hits, searching: false });
      return;
    }

    set({ searching: true });
    try {
      const hits = await api.searchKnowledge(query, filterCol, 25);
      set({ searchResults: hits, searching: false });
    } catch (err) {
      set({ searching: false });
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
    }
  },

  attachCollectionToActiveChat: async (collectionId) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    const convId = useChatStore.getState().activeConversationId;
    await useChatStore.getState().setConversationKnowledgeCollection(convId, collectionId);
    const col = collectionId
      ? get().collections.find((c) => c.id === collectionId)
      : null;
    notify({
      message: col
        ? isEn
          ? `Attached "${col.name}" to the active chat.`
          : `مجموعه «${col.name}» به گفت‌وگوی فعلی متصل شد.`
        : isEn
          ? 'Detached local knowledge collection from this chat.'
          : 'اتصال مجموعه اسناد از این گفت‌وگو قطع شد.',
      tone: 'success',
      category: 'chat',
      dedupeKey: 'knowledge-chat-attach',
    });
  },
}));
