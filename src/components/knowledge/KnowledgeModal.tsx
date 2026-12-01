import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { PackSearchInput, PackSelect } from '@/components/dialogs/PackFormControls';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import {
  CheckIcon,
  CloseIcon,
  FolderIcon,
  KnowledgeBookIcon,
  LachakCorner,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { useChatStore } from '@/stores/chatStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './KnowledgeModal.css';

type KnowledgeTab = 'collections' | 'search';

function formatCompactChars(chars: number, isEn: boolean, numerals: 'persian' | 'latin'): string {
  if (chars >= 1_000_000) {
    const val = (chars / 1_000_000).toFixed(1);
    return isEn ? `${val}M chars` : `${formatDigits(val, numerals)}M نویسه`;
  }
  if (chars >= 1_000) {
    const val = (chars / 1_000).toFixed(1);
    return isEn ? `${val}k chars` : `${formatDigits(val, numerals)}k نویسه`;
  }
  return isEn ? `${chars} chars` : `${formatDigits(chars, numerals)} نویسه`;
}

export function KnowledgeModal() {
  const activeModal = useSettingsStore((s) => s.activeModal);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);

  const present = useDialogPresence(activeModal, 'knowledge');

  const collections = useKnowledgeStore((s) => s.collections);
  const selectedCollectionId = useKnowledgeStore((s) => s.selectedCollectionId);
  const documentsByCollection = useKnowledgeStore((s) => s.documentsByCollection);
  const searchQuery = useKnowledgeStore((s) => s.searchQuery);
  const searchCollectionFilter = useKnowledgeStore((s) => s.searchCollectionFilter);
  const searchResults = useKnowledgeStore((s) => s.searchResults);
  const searching = useKnowledgeStore((s) => s.searching);
  const importing = useKnowledgeStore((s) => s.importing);
  const hydrate = useKnowledgeStore((s) => s.hydrate);
  const selectCollection = useKnowledgeStore((s) => s.selectCollection);
  const createCollection = useKnowledgeStore((s) => s.createCollection);
  const deleteCollection = useKnowledgeStore((s) => s.deleteCollection);
  const importFilesDialog = useKnowledgeStore((s) => s.importFilesDialog);
  const importFolderDialog = useKnowledgeStore((s) => s.importFolderDialog);
  const resyncCollection = useKnowledgeStore((s) => s.resyncCollection);
  const deleteDocument = useKnowledgeStore((s) => s.deleteDocument);
  const setSearchQuery = useKnowledgeStore((s) => s.setSearchQuery);
  const setSearchCollectionFilter = useKnowledgeStore((s) => s.setSearchCollectionFilter);
  const runSearch = useKnowledgeStore((s) => s.runSearch);
  const attachCollectionToActiveChat = useKnowledgeStore(
    (s) => s.attachCollectionToActiveChat,
  );

  const activeConversation = useChatStore((s) =>
    s.activeConversationId
      ? (s.conversations.find((c) => c.id === s.activeConversationId) ?? null)
      : null,
  );
  const pendingKnowledgeCollectionId = useChatStore(
    (s) => s.pendingKnowledgeCollectionId,
  );

  const [tab, setTab] = useState<KnowledgeTab>('collections');
  const [newCollectionName, setNewCollectionName] = useState('');

  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const isOpen = activeModal === 'knowledge';
  const isEn = locale === 'en';
  const dict = getDict(locale);
  const displayNumerals = isEn ? 'latin' : numerals;

  useLayoutEffect(() => {
    dialogRef.current = anchorRef.current?.closest('dialog') ?? null;
  }, [present]);

  useModalFocusTrap(dialogRef, isOpen, { restoreFocus: false });

  useEffect(() => {
    if (!isOpen) return;
    void hydrate();
  }, [hydrate, isOpen]);

  // Debounced live FTS5 BM25 search inside the Search tab
  useEffect(() => {
    if (!isOpen || tab !== 'search') return;
    const timer = window.setTimeout(() => {
      void runSearch(searchQuery, searchCollectionFilter);
    }, 150);
    return () => window.clearTimeout(timer);
  }, [isOpen, runSearch, searchCollectionFilter, searchQuery, tab]);

  if (!present) return null;

  const selectedCollection =
    collections.find((c) => c.id === selectedCollectionId) ?? collections[0] ?? null;
  const selectedDocs = selectedCollection
    ? (documentsByCollection[selectedCollection.id] ?? [])
    : [];
  const attachedCollectionId =
    activeConversation?.knowledgeCollectionId ??
    (activeConversation ? null : pendingKnowledgeCollectionId);
  const isSelectedAttached =
    Boolean(selectedCollection) && attachedCollectionId === selectedCollection?.id;

  const handleDismiss = () => {
    const state = useSettingsStore.getState();
    if (state.confirmDialog || state.commandPaletteOpen) return;
    setActiveModal(null);
  };

  const handleCreateCollection = async () => {
    const trimmed = newCollectionName.trim();
    if (!trimmed) return;
    const created = await createCollection(trimmed);
    if (created) {
      setNewCollectionName('');
    }
  };

  const handleConfirmDeleteCollection = (id: string, name: string) => {
    requestConfirm({
      title: isEn ? 'Delete Knowledge Collection' : 'حذف مجموعه اسناد محلی',
      description: isEn
        ? `Remove "${name}" and its FTS5 search index? Original files on disk are never touched.`
        : `آیا مجموعه «${name}» و نمایه جستجوی آن حذف شود؟ فایل‌های اصلی شما روی دیسک دست‌نخورده باقی می‌مانند.`,
      confirmLabel: dict.delete,
      cancelLabel: dict.cancel,
      tone: 'danger',
      onConfirm: () => deleteCollection(id),
    });
  };

  const tabs: ReadonlyArray<{ value: KnowledgeTab; label: React.ReactNode }> = [
    {
      value: 'collections',
      label: (
        <span className="inline-flex items-center gap-1.5">
          <span>{isEn ? 'Collections & Docs' : 'مجموعه‌ها و اسناد'}</span>
          {collections.length > 0 && (
            <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-1.5 py-0 text-ui-10">
              {formatDigits(collections.length, displayNumerals)}
            </span>
          )}
        </span>
      ),
    },
    {
      value: 'search',
      label: <span>{isEn ? 'Instant Search (BM25)' : 'جستجوی فوری فارسی'}</span>,
    },
  ];

  return (
    <StudioDialog
      titleId="fyby-knowledge-modal-title"
      width="wide"
      onDismiss={handleDismiss}
    >
      <LachakCorner
        className="pointer-events-none absolute start-2.5 top-2.5 text-gold/35 rtl:-scale-x-100"
        size={30}
      />
      <LachakCorner
        className="pointer-events-none absolute end-2.5 top-2.5 text-gold/35 ltr:-scale-x-100"
        size={30}
      />

      {/* Header */}
      <div
        ref={anchorRef}
        className="fyby-dialog-heading relative flex items-start justify-between gap-4 px-6 py-4"
      >
        <div className="flex min-w-0 items-center gap-3.5">
          <KnowledgeBookIcon framed size={46} />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                tabIndex={-1}
                id="fyby-knowledge-modal-title"
                className="text-base font-bold tracking-tight text-ink-primary"
              >
                {isEn ? 'Local Knowledge Base' : 'دانش محلی و اسناد'}
              </h2>
              <span className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                {isEn ? 'Zero-Embedding · FTS5 BM25' : 'بدون امبدینگ · FTS5 BM25'}
              </span>
            </div>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {isEn
                ? 'Index PDF, DOCX, Markdown, and code folders instantaneously — 0 MB VRAM overhead, 100% offline.'
                : 'نمایه‌سازی آنی PDF، DOCX، Markdown و پوشه‌های کد — صفر مصرف VRAM و ۱۰۰٪ آفلاین.'}
            </p>
          </div>
        </div>

        <button
          type="button"
          id="fyby-knowledge-close-btn"
          onClick={handleDismiss}
          aria-label={dict.close}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      {/* Tabs */}
      <DialogTabs
        id="fyby-knowledge-tabs"
        label={isEn ? 'Knowledge sections' : 'بخش‌های دانش محلی'}
        tabs={tabs}
        selected={tab}
        onChange={setTab}
      />

      {/* Scrollable Body */}
      <div
        id="fyby-knowledge-tabs-panel"
        role="tabpanel"
        className="min-h-0 flex-1 overflow-y-auto px-6 py-5"
      >
          {tab === 'collections' ? (
            <div className="space-y-4">
              {/* Top Quick Create / Import Folder Bar */}
              <div className="fyby-knowledge-toolbar">
                <div className="fyby-inset-well flex min-w-[14rem] flex-1 items-center gap-2 rounded-xl px-3 py-1.5">
                  <input
                    id="fyby-knowledge-new-name"
                    type="text"
                    dir="auto"
                    value={newCollectionName}
                    onChange={(e) => setNewCollectionName(e.target.value)}
                    onKeyDown={(e) => {
                      if (isImeComposing(e)) return;
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        void handleCreateCollection();
                      }
                    }}
                    placeholder={
                      isEn
                        ? 'New collection name (e.g. Thesis, Project Docs)…'
                        : 'نام مجموعه جدید (مثلاً: پایان‌نامه، مستندات پروژه)…'
                    }
                    className="w-full bg-transparent px-2.5 py-1.5 text-xs text-ink-primary placeholder:text-ink-muted focus:outline-none"
                  />
                  <button
                    type="button"
                    id="fyby-knowledge-create-btn"
                    disabled={!newCollectionName.trim() || importing}
                    onClick={() => void handleCreateCollection()}
                    className="fyby-knowledge-action-btn shrink-0 disabled:opacity-45"
                  >
                    <PlusIcon size={13} />
                    <span>{isEn ? 'Create' : 'ساختن'}</span>
                  </button>
                </div>

                <button
                  type="button"
                  id="fyby-knowledge-import-folder-btn"
                  disabled={importing}
                  onClick={() => void importFolderDialog(null)}
                  className="fyby-knowledge-action-btn shrink-0 disabled:opacity-45"
                >
                  <FolderIcon size={14} />
                  <span>
                    {importing
                      ? isEn
                        ? 'Indexing…'
                        : 'در حال نمایه‌سازی…'
                      : isEn
                        ? 'Import Local Folder'
                        : 'افزودن پوشه محلی'}
                  </span>
                </button>
              </div>

              {/* Main Split Layout: Collections Rail + Selected Collection Workspace */}
              <div className="fyby-knowledge-split">
                {/* Collections List */}
                <section className="fyby-knowledge-panel space-y-2">
                  <div className="flex items-center justify-between px-0.5">
                    <h3 className="text-xs font-bold text-ink-primary">
                      {isEn ? 'Collections' : 'مجموعه‌های اسناد'}
                    </h3>
                    <span className="fyby-tabular-nums text-ui-10-5 text-ink-muted">
                      {formatDigits(collections.length, displayNumerals)}
                    </span>
                  </div>

                  {collections.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-border-subtle px-3 py-6 text-center text-xs text-ink-muted">
                      {isEn
                        ? 'Create a collection or import a local folder to ground your chats offline.'
                        : 'یک مجموعه بسازید یا یک پوشه محلی انتخاب کنید تا پاسخ‌های مدل مستند به اسناد شما شوند.'}
                    </div>
                  ) : (
                    <div className="space-y-1.5">
                      {collections.map((col) => {
                        const selected = selectedCollection?.id === col.id;
                        const attached = attachedCollectionId === col.id;
                        return (
                          <button
                            key={col.id}
                            type="button"
                            data-knowledge-col={col.id}
                            data-selected={selected ? 'true' : undefined}
                            aria-pressed={selected}
                            onClick={() => void selectCollection(col.id)}
                            className="fyby-knowledge-col-item"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="truncate text-xs font-bold text-ink-primary">
                                {col.name}
                              </span>
                              {attached && (
                                <span className="fyby-teal-pill shrink-0 rounded-full px-1.5 py-0.5 text-ui-9-5 font-bold">
                                  {isEn ? 'Active' : 'متصل'}
                                </span>
                              )}
                            </div>
                            <div className="fyby-tabular-nums mt-1 flex flex-wrap items-center gap-2 text-ui-10-5 text-ink-muted">
                              <span>
                                {formatDigits(col.documentCount, displayNumerals)}{' '}
                                {isEn ? 'docs' : 'سند'}
                              </span>
                              <span>·</span>
                              <span>
                                {formatDigits(col.sectionCount, displayNumerals)}{' '}
                                {isEn ? 'sections' : 'بخش'}
                              </span>
                              <span>·</span>
                              <span>
                                {formatCompactChars(col.totalChars, isEn, displayNumerals)}
                              </span>
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </section>

                {/* Selected Collection Workspace */}
                <section className="fyby-knowledge-panel space-y-3">
                  {!selectedCollection ? (
                    <div className="px-4 py-10 text-center text-xs text-ink-muted">
                      {isEn
                        ? 'Select a collection to inspect indexed documents or attach it to chat.'
                        : 'یک مجموعه را انتخاب کنید تا اسناد نمایه‌شده را ببینید یا به گفت‌وگو متصل کنید.'}
                    </div>
                  ) : (
                    <>
                      {/* Collection Header & Primary Actions */}
                      <div className="flex flex-wrap items-start justify-between gap-4 border-b border-border-subtle pb-3">
                        <div className="min-w-0 flex-1 pe-2">
                          <h3 className="truncate text-sm font-bold text-ink-primary">
                            {selectedCollection.name}
                          </h3>
                          {selectedCollection.sourceFolder && (
                            <p
                              dir="ltr"
                              className="bidi-ltr-isolate mt-0.5 truncate text-start font-mono text-ui-10-5 text-ink-muted"
                              title={selectedCollection.sourceFolder}
                            >
                              {selectedCollection.sourceFolder}
                            </p>
                          )}
                          <p className="fyby-tabular-nums mt-1 text-ui-11 text-ink-secondary">
                            {isEn
                              ? `${selectedCollection.documentCount} files · ${selectedCollection.sectionCount} indexed sections · ${formatCompactChars(selectedCollection.totalChars, true, 'latin')}`
                              : `${formatDigits(selectedCollection.documentCount, displayNumerals)} فایل · ${formatDigits(selectedCollection.sectionCount, displayNumerals)} بخش نمایه‌شده · ${formatCompactChars(selectedCollection.totalChars, false, displayNumerals)}`}
                          </p>
                        </div>

                        <button
                          type="button"
                          id="fyby-knowledge-attach-chat-btn"
                          onClick={() =>
                            void attachCollectionToActiveChat(
                              isSelectedAttached ? null : selectedCollection.id,
                            )
                          }
                          className={`inline-flex shrink-0 items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-bold transition-all ${
                            isSelectedAttached
                              ? 'fyby-knowledge-cta-attached'
                              : 'fyby-knowledge-cta'
                          }`}
                        >
                          {isSelectedAttached ? (
                            <>
                              <CheckIcon size={14} />
                              <span>
                                {isEn ? 'Attached to Chat (Detach)' : 'متصل به گفت‌وگو (قطع اتصال)'}
                              </span>
                            </>
                          ) : (
                            <>
                              <KnowledgeBookIcon size={14} />
                              <span>
                                {isEn ? 'Attach to Active Chat' : 'اتصال به گفت‌وگوی فعلی'}
                              </span>
                            </>
                          )}
                        </button>
                      </div>

                      {/* Collection File Actions */}
                      <div className="flex flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          disabled={importing}
                          title={
                            isEn
                              ? 'Supported: PDF, DOCX, Markdown, Text, Code'
                              : 'فرمت‌های پشتیبانی‌شده: PDF، DOCX، Markdown، متن، کد'
                          }
                          onClick={() => void importFilesDialog(selectedCollection.id)}
                          className="fyby-knowledge-action-btn disabled:opacity-45"
                        >
                          <PlusIcon size={13} />
                          <span>{isEn ? 'Add Files' : 'افزودن فایل'}</span>
                        </button>

                        <button
                          type="button"
                          disabled={importing}
                          onClick={() => void importFolderDialog(selectedCollection.id)}
                          className="fyby-knowledge-action-btn disabled:opacity-45"
                        >
                          <FolderIcon size={13} />
                          <span>{isEn ? 'Link Folder' : 'اتصال پوشه'}</span>
                        </button>

                        {selectedCollection.sourceFolder && (
                          <button
                            type="button"
                            disabled={importing}
                            onClick={() => void resyncCollection(selectedCollection.id)}
                            className="fyby-knowledge-action-btn disabled:opacity-45"
                          >
                            <RefreshIcon size={13} />
                            <span>{isEn ? 'Re-sync' : 'همگام‌سازی'}</span>
                          </button>
                        )}

                        <button
                          type="button"
                          onClick={() =>
                            handleConfirmDeleteCollection(
                              selectedCollection.id,
                              selectedCollection.name,
                            )
                          }
                          className="fyby-knowledge-action-btn ms-auto text-ruby-bright"
                        >
                          <TrashIcon size={13} />
                          <span>{dict.delete}</span>
                        </button>
                      </div>

                      {/* Indexed Documents List */}
                      {selectedDocs.length === 0 ? (
                        <div className="rounded-xl border border-dashed border-border-subtle px-4 py-8 text-center text-xs text-ink-muted">
                          {isEn
                            ? 'No documents indexed yet. Add PDF, DOCX, Markdown, text, or code files above.'
                            : 'هنوز سندی اضافه نشده است. فایل‌های PDF، DOCX، Markdown، متن یا کد را از بالا اضافه کنید.'}
                        </div>
                      ) : (
                        <div className="space-y-1.5">
                          {selectedDocs.map((doc) => (
                            <div
                              key={doc.id}
                              data-knowledge-doc={doc.fileName}
                              className="fyby-knowledge-doc-row"
                            >
                              <span className="fyby-knowledge-kind-badge shrink-0">
                                {doc.fileKind}
                              </span>
                              <div className="min-w-0 flex-1">
                                <div
                                  dir="ltr"
                                  className="bidi-ltr-isolate truncate font-mono text-xs font-semibold text-ink-primary"
                                  title={doc.relativePath}
                                >
                                  {doc.relativePath}
                                </div>
                                <div className="fyby-tabular-nums mt-0.5 text-ui-10-5 text-ink-muted">
                                  {formatDigits(doc.sectionCount, displayNumerals)}{' '}
                                  {isEn ? 'sections' : 'بخش'} ·{' '}
                                  {formatCompactChars(doc.charCount, isEn, displayNumerals)}
                                </div>
                              </div>
                              <button
                                type="button"
                                onClick={() =>
                                  void deleteDocument(selectedCollection.id, doc.id)
                                }
                                aria-label={`${dict.delete}: ${doc.fileName}`}
                                title={dict.delete}
                                className="fyby-ghost-btn inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-ink-muted hover:text-ruby-bright"
                              >
                                <TrashIcon size={13} />
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </>
                  )}
                </section>
              </div>
            </div>
          ) : (
            /* Tab 2: Instant Zero-Embedding Persian FTS5 BM25 Search */
            <div className="space-y-4">
              <div className="fyby-knowledge-toolbar">
                <div className="fyby-inset-well fine-stitch flex min-w-[15rem] flex-1 items-center gap-2 rounded-xl px-3 py-2">
                  <SearchIcon size={15} className="shrink-0 opacity-75" />
                  <PackSearchInput
                    id="fyby-knowledge-search-input"
                    dir="auto"
                    value={searchQuery}
                    onValueChange={setSearchQuery}
                    clearLabel={isEn ? 'Clear search' : 'پاک کردن جستجو'}
                    placeholder={
                      isEn
                        ? 'Search across Persian & English docs (FTS5 BM25, ZWNJ-safe)…'
                        : 'جستجوی آنی فارسی و انگلیسی در تمام اسناد (بدون امبدینگ، سازگار با نیم‌فاصله)…'
                    }
                    className="w-full bg-transparent px-2.5 py-1 text-xs text-ink-primary placeholder:text-ink-muted focus:outline-none"
                  />
                </div>

                <PackSelect
                  aria-label={isEn ? 'Filter by collection' : 'فیلتر بر اساس مجموعه'}
                  value={searchCollectionFilter ?? ''}
                  onChange={(e) =>
                    setSearchCollectionFilter(e.target.value ? e.target.value : null)
                  }
                  className="fyby-inset-well rounded-xl px-3 py-2 text-xs text-ink-primary focus:outline-none"
                >
                  <option value="">
                    {isEn ? 'All Collections' : 'همه مجموعه‌ها'}
                  </option>
                  {collections.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </PackSelect>
              </div>

              {searching ? (
                <div className="py-10 text-center text-xs text-ink-muted">
                  {dict.searching}
                </div>
              ) : !searchQuery.trim() ? (
                <div className="rounded-2xl border border-dashed border-border-subtle px-5 py-10 text-center text-xs text-ink-muted">
                  {isEn
                    ? 'Type any Persian or English phrase to test instant BM25 retrieval across your local documents.'
                    : 'هر عبارت فارسی یا انگلیسی را بنویسید تا بخش‌های مرتبط با سرعت میلی‌ثانیه‌ای از اسناد محلی بازیابی شوند.'}
                </div>
              ) : searchResults.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-border-subtle px-5 py-10 text-center text-xs text-ink-muted">
                  {dict.searchNoResults}
                </div>
              ) : (
                <div className="space-y-2.5">
                  {searchResults.map((hit) => (
                    <article
                      key={hit.sectionId}
                      data-knowledge-hit={hit.sectionId}
                      className="fyby-knowledge-hit-card space-y-1.5"
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="fyby-knowledge-kind-badge">
                          {hit.fileKind}
                        </span>
                        <span
                          dir="ltr"
                          className="bidi-ltr-isolate font-mono text-xs font-bold text-ink-primary"
                        >
                          {hit.relativePath}
                        </span>
                        {hit.heading && (
                          <span className="text-ui-11 font-semibold text-gold">
                            · {hit.heading}
                          </span>
                        )}
                      </div>
                      <p
                        dir="auto"
                        className="text-xs leading-relaxed text-ink-secondary"
                      >
                        {hit.excerpt}
                      </p>
                    </article>
                  ))}
                </div>
              )}
            </div>
          )}
      </div>
    </StudioDialog>
  );
}
