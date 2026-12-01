import { useEffect, useState } from 'react';

import { PackSelect } from '@/components/dialogs/PackFormControls';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import {
  CheckIcon,
  CloseIcon,
  LachakCorner,
  PlusIcon,
  SparkPersonaIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { useAssistantStore } from '@/stores/assistantStore';
import { useChatStore } from '@/stores/chatStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './AssistantsModal.css';

export function AssistantsModal() {
  const activeModal = useSettingsStore((s) => s.activeModal);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const isEn = locale === 'en';
  const dict = getDict(locale);
  const open = activeModal === 'assistants';
  const present = useDialogPresence(activeModal, 'assistants');

  const assistants = useAssistantStore((s) => s.assistants);
  const activeAssistantId = useAssistantStore((s) => s.activeAssistantId);
  const setActiveAssistantId = useAssistantStore((s) => s.setActiveAssistantId);
  const hydrate = useAssistantStore((s) => s.hydrate);
  const saveAssistant = useAssistantStore((s) => s.saveAssistant);
  const deleteAssistant = useAssistantStore((s) => s.deleteAssistant);

  const collections = useKnowledgeStore((s) => s.collections);
  const activeConversationId = useChatStore((s) => s.activeConversationId);
  const setConversationKnowledgeCollection = useChatStore(
    (s) => s.setConversationKnowledgeCollection,
  );

  const [tab, setTab] = useState<'browse' | 'create'>('browse');
  const [nameFa, setNameFa] = useState('');
  const [nameEn, setNameEn] = useState('');
  const [descFa, setDescFa] = useState('');
  const [systemPrompt, setSystemPrompt] = useState('');
  const [temperature, setTemperature] = useState('0.4');
  const [knowledgeCollectionId, setKnowledgeCollectionId] = useState('');

  useEffect(() => {
    if (open) {
      void hydrate();
      void useKnowledgeStore.getState().hydrate();
    }
  }, [open, hydrate]);

  if (!present) return null;

  const handleDismiss = () => setActiveModal(null);

  const handleActivate = async (id: string | null) => {
    setActiveAssistantId(id);
    if (id) {
      const persona = assistants.find((a) => a.id === id);
      if (persona?.knowledgeCollectionId) {
        await setConversationKnowledgeCollection(
          activeConversationId,
          persona.knowledgeCollectionId,
        );
      }
    }
    setActiveModal(null);
  };

  const handleCreate = async () => {
    if (!nameFa.trim() && !nameEn.trim()) return;
    const tempVal = Number.parseFloat(temperature);
    const created = await saveAssistant({
      name: nameEn.trim() || nameFa.trim(),
      nameFa: nameFa.trim() || nameEn.trim(),
      description: descFa.trim(),
      descriptionFa: descFa.trim(),
      systemPrompt: systemPrompt.trim(),
      temperature: Number.isFinite(tempVal) ? Math.min(2, Math.max(0, tempVal)) : null,
      knowledgeCollectionId: knowledgeCollectionId || null,
    });
    if (created) {
      setNameFa('');
      setNameEn('');
      setDescFa('');
      setSystemPrompt('');
      setKnowledgeCollectionId('');
      setActiveAssistantId(created.id);
      setTab('browse');
    }
  };

  return (
    <StudioDialog
      titleId="fyby-assistants-modal-title"
      width="wide"
      onDismiss={handleDismiss}
    >
      {/* Header */}
      <div className="relative flex items-start justify-between gap-4 border-b border-gold-hairline/40 px-6 py-4">
        <LachakCorner className="pointer-events-none absolute end-1 top-1 opacity-30" />
        <div className="flex min-w-0 items-start gap-3">
          <div className="fyby-inset-well mt-0.5 flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-gold-hairline/70 text-gold">
            <SparkPersonaIcon size={20} />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                tabIndex={-1}
                id="fyby-assistants-modal-title"
                className="text-base font-bold tracking-tight text-ink-primary"
              >
                {isEn ? 'Custom Assistants & Personas' : 'دستیارهای تخصصی و سفارشی'}
              </h2>
              <span className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                {isEn ? 'Bilingual Personas' : 'شخصیت‌های دوزبانه'}
              </span>
            </div>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {isEn
                ? 'Switch between built-in Persian/bilingual personas or craft custom assistants bundling system prompts, temperature, and local document collections.'
                : 'دستیار تخصصی مورد نظر را با یک کلیک فعال کنید یا دستیار اختصاصی خود را همراه با دستورالعمل سیستمی و مجموعه اسناد بسازید.'}
            </p>
          </div>
        </div>

        <button
          type="button"
          id="fyby-assistants-close-btn"
          onClick={handleDismiss}
          aria-label={dict.close}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      {/* Tabs */}
      <DialogTabs
        id="fyby-assistants-tabs"
        label={isEn ? 'Assistant sections' : 'بخش‌های دستیارها'}
        selected={tab}
        onChange={setTab}
        tabs={[
          {
            value: 'browse',
            label: isEn
              ? `Personas (${assistants.length})`
              : `دستیارها (${formatDigits(assistants.length, numerals)})`,
          },
          {
            value: 'create',
            label: isEn ? 'Create Custom Assistant' : 'ساخت دستیار جدید',
          },
        ]}
      />

      {/* Scrollable Body */}
      <div
        id="fyby-assistants-tabs-panel"
        role="tabpanel"
        className="min-h-0 flex-1 overflow-y-auto px-6 py-5"
      >
        {tab === 'browse' ? (
          <div className="space-y-3">
            {/* Reset to default FYBY assistant */}
            <div className="fyby-assistant-card flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="text-ui-13 font-semibold text-ink-primary">
                  {isEn ? 'Default FYBY Assistant' : 'دستیار پیش‌فرض فای بای'}
                </div>
                <div className="text-ui-11-5 text-ink-secondary">
                  {isEn
                    ? 'Uses your global system prompt and default generation parameters.'
                    : 'استفاده از دستورالعمل عمومی و تنظیمات پیش‌فرض برنامه.'}
                </div>
              </div>
              <button
                type="button"
                onClick={() => void handleActivate(null)}
                className={`fyby-assistant-btn ${activeAssistantId === null ? 'is-active' : ''}`}
              >
                {activeAssistantId === null ? (
                  <>
                    <CheckIcon size={13} />
                    <span>{isEn ? 'Active' : 'فعال'}</span>
                  </>
                ) : (
                  <span>{isEn ? 'Use Default' : 'انتخاب پیش‌فرض'}</span>
                )}
              </button>
            </div>

            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              {assistants.map((persona) => {
                const selected = activeAssistantId === persona.id;
                const linkedCol = persona.knowledgeCollectionId
                  ? collections.find((c) => c.id === persona.knowledgeCollectionId)
                  : null;
                return (
                  <div
                    key={persona.id}
                    data-assistant-card={persona.id}
                    data-selected={selected ? 'true' : 'false'}
                    className="fyby-assistant-card flex flex-col justify-between gap-3"
                  >
                    <div className="space-y-1.5">
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-ui-13 font-semibold text-ink-primary">
                              {isEn ? persona.name : persona.nameFa}
                            </span>
                            <span className="fyby-assistant-badge">
                              {persona.isBuiltin
                                ? isEn
                                  ? 'Built-in'
                                  : 'پیش‌فرض'
                                : isEn
                                  ? 'Custom'
                                  : 'سفارشی'}
                            </span>
                          </div>
                          <p className="mt-1 text-ui-11-5 leading-relaxed text-ink-secondary">
                            {isEn
                              ? persona.description || persona.descriptionFa
                              : persona.descriptionFa || persona.description}
                          </p>
                        </div>

                        {!persona.isBuiltin && (
                          <button
                            type="button"
                            onClick={() => void deleteAssistant(persona.id)}
                            className="fyby-assistant-icon-btn"
                            title={isEn ? 'Delete custom assistant' : 'حذف دستیار سفارشی'}
                            aria-label={
                              isEn ? 'Delete custom assistant' : 'حذف دستیار سفارشی'
                            }
                          >
                            <TrashIcon size={13} />
                          </button>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-1.5 text-ui-10-5 text-ink-muted">
                        {persona.temperature !== null && (
                          <span className="fyby-assistant-meta">
                            {isEn ? 'Temp' : 'دما'}:{' '}
                            {formatDigits(persona.temperature.toFixed(2), numerals)}
                          </span>
                        )}
                        {linkedCol && (
                          <span className="fyby-assistant-meta is-teal">
                            {isEn ? 'Docs:' : 'اسناد:'} {linkedCol.name}
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center justify-end">
                      <button
                        type="button"
                        onClick={() => void handleActivate(persona.id)}
                        className={`fyby-assistant-btn ${selected ? 'is-active' : 'is-primary'}`}
                      >
                        {selected ? (
                          <>
                            <CheckIcon size={13} />
                            <span>{isEn ? 'Active' : 'فعال است'}</span>
                          </>
                        ) : (
                          <span>{isEn ? 'Activate' : 'فعال‌سازی'}</span>
                        )}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        ) : (
          <div className="fyby-assistant-card space-y-3">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <label className="space-y-1">
                <span className="text-ui-11 font-medium text-ink-secondary">
                  {isEn ? 'Persian Title' : 'نام فارسی دستیار'}
                </span>
                <input
                  id="fyby-assistant-name-fa"
                  type="text"
                  value={nameFa}
                  onChange={(e) => setNameFa(e.target.value)}
                  placeholder={
                    isEn ? 'e.g. مشاور حقوقی' : 'مثلاً مشاور حقوقی و قراردادها'
                  }
                  className="fyby-assistant-input w-full"
                />
              </label>
              <label className="space-y-1">
                <span className="text-ui-11 font-medium text-ink-secondary">
                  {isEn ? 'English Title (Optional)' : 'نام انگلیسی (اختیاری)'}
                </span>
                <input
                  id="fyby-assistant-name-en"
                  type="text"
                  dir="ltr"
                  value={nameEn}
                  onChange={(e) => setNameEn(e.target.value)}
                  placeholder="e.g. Contract Reviewer"
                  className="fyby-assistant-input w-full"
                />
              </label>
            </div>

            <label className="block space-y-1">
              <span className="text-ui-11 font-medium text-ink-secondary">
                {isEn ? 'Short Description' : 'توضیح کوتاه'}
              </span>
              <input
                type="text"
                value={descFa}
                onChange={(e) => setDescFa(e.target.value)}
                placeholder={
                  isEn
                    ? 'What does this assistant specialize in?'
                    : 'این دستیار در چه حوزه‌ای تخصص دارد؟'
                }
                className="fyby-assistant-input w-full"
              />
            </label>

            <label className="block space-y-1">
              <span className="text-ui-11 font-medium text-ink-secondary">
                {isEn ? 'System Prompt Instructions' : 'دستورالعمل سیستمی (System Prompt)'}
              </span>
              <textarea
                id="fyby-assistant-prompt"
                rows={5}
                value={systemPrompt}
                onChange={(e) => setSystemPrompt(e.target.value)}
                placeholder={
                  isEn
                    ? 'You are a specialized assistant...'
                    : 'تو یک دستیار متخصص در ... هستی. پاسخ‌ها را با دقت، ساختار روشن و فارسی روان بنویس.'
                }
                className="fyby-assistant-input w-full leading-relaxed"
              />
            </label>

            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <label className="space-y-1">
                <span className="text-ui-11 font-medium text-ink-secondary">
                  {isEn ? 'Temperature (0.0 – 2.0)' : 'دما / خلاقیت (۰ تا ۲)'}
                </span>
                <input
                  type="number"
                  dir="ltr"
                  min="0"
                  max="2"
                  step="0.05"
                  value={temperature}
                  onChange={(e) => setTemperature(e.target.value)}
                  className="fyby-assistant-input w-full font-mono"
                />
              </label>

              <label className="space-y-1">
                <span className="text-ui-11 font-medium text-ink-secondary">
                  {isEn
                    ? 'Auto-Attach Local Knowledge Collection'
                    : 'اتصال خودکار مجموعه اسناد محلی'}
                </span>
                <PackSelect
                  value={knowledgeCollectionId}
                  onChange={(e) => setKnowledgeCollectionId(e.target.value)}
                  className="fyby-assistant-input w-full"
                >
                  <option value="">{isEn ? 'None' : 'بدون مجموعه اسناد'}</option>
                  {collections.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </PackSelect>
              </label>
            </div>

            <div className="flex justify-end pt-1">
              <button
                type="button"
                id="fyby-assistant-create-btn"
                disabled={!nameFa.trim() && !nameEn.trim()}
                onClick={() => void handleCreate()}
                className="fyby-assistant-btn is-primary"
              >
                <PlusIcon size={13} />
                <span>{isEn ? 'Create & Activate' : 'ساخت و فعال‌سازی'}</span>
              </button>
            </div>
          </div>
        )}
      </div>
    </StudioDialog>
  );
}
