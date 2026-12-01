import { type FormEvent, type KeyboardEvent as ReactKeyboardEvent, useState } from 'react';

import { PackSelect, PackSummary } from '@/components/dialogs/PackFormControls';
import { SwitchField } from '@/components/brand/SwitchField';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import { CheckIcon, FolderIcon, RefreshIcon } from '@/components/icons/PersianIcons';
import { formatDigits } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { api, isTauriRuntime, pickGgufFile } from '@/lib/tauri';
import type { GgufInspection, ModelProfile } from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import {
  isStockSystemPrompt,
  useSettingsStore,
} from '@/stores/settingsStore';

interface CustomProfileFormProps {
  existing?: ModelProfile | null;
  onDone: () => void;
}

const NGL_PRESETS = [
  { labelFa: 'فقط CPU (۰)', labelEn: 'CPU only (0)', value: 0 },
  { labelFa: 'نیمی (۲۰)', labelEn: '20 layers', value: 20 },
  { labelFa: 'خودکار / حداکثر (۹۹۹)', labelEn: 'Auto-Fit / Max (999)', value: 999 },
] as const;

export function CustomProfileForm({ existing, onDone }: CustomProfileFormProps) {
  const copy = useDialogCopy();
  const importCustomModel = useModelStore((s) => s.importCustomModel);
  const saveProfile = useModelStore((s) => s.saveProfile);
  const numerals = useSettingsStore((s) => s.numerals);

  const [filePath, setFilePath] = useState(existing?.filePath ?? '');
  const [displayNameFa, setDisplayNameFa] = useState(existing?.displayNameFa ?? '');
  const [name, setName] = useState(existing?.name ?? '');
  const [loraPath, setLoraPath] = useState(existing?.loraPath ?? '');
  const [loraScale, setLoraScale] = useState(existing?.loraScale ?? 1.0);
  const [mmprojPath, setMmprojPath] = useState(existing?.mmprojPath ?? '');
  const [systemPrompt, setSystemPrompt] = useState(
    existing?.systemPrompt && !isStockSystemPrompt(existing.systemPrompt)
      ? existing.systemPrompt
      : '',
  );
  const [chatTemplate, setChatTemplate] = useState(existing?.chatTemplate ?? '');
  const [autoHardwareFit, setAutoHardwareFit] = useState<boolean>(!existing);
  const [ctxSize, setCtxSize] = useState(existing?.ctxSize ?? 4096);
  const [nGpuLayers, setNGpuLayers] = useState(existing?.nGpuLayers ?? 999);
  const [kvCacheType, setKvCacheType] = useState(existing?.kvCacheType ?? 'q8_0');
  const [flashAttn, setFlashAttn] = useState(existing?.flashAttn ?? true);
  const [temperature, setTemperature] = useState(existing?.temperature ?? 0.7);
  const [topP, setTopP] = useState(existing?.topP ?? 0.9);
  const [repeatPenalty, setRepeatPenalty] = useState(existing?.repeatPenalty ?? 1.1);
  const [saving, setSaving] = useState(false);
  const [touchedPath, setTouchedPath] = useState(false);
  const [ggufMeta, setGgufMeta] = useState<GgufInspection | null>(null);

  const trimmedPath = filePath.trim();
  const isPathMissing = touchedPath && !trimmedPath;
  const hasNonGgufExt = Boolean(
    trimmedPath && !trimmedPath.toLowerCase().endsWith('.gguf'),
  );
  const isValidGgufPath = Boolean(
    trimmedPath && trimmedPath.toLowerCase().endsWith('.gguf'),
  );

  const inspectPickedGguf = (pickedPath: string) => {
    if (!isTauriRuntime() || !pickedPath.toLowerCase().endsWith('.gguf')) {
      setGgufMeta(null);
      return;
    }
    void api
      .inspectLocalGguf(pickedPath)
      .then((info) => setGgufMeta(info))
      .catch(() => setGgufMeta(null));
  };

  const handleBrowse = async (
    title: string,
    setter: (path: string) => void,
    inferName?: boolean,
  ) => {
    if (!desktopActionAvailable()) return;
    const picked = await pickGgufFile(title);
    if (picked) {
      setter(picked);
      if (inferName) {
        setTouchedPath(true);
        inspectPickedGguf(picked);
        if (!displayNameFa) {
          const base = picked.split(/[\\/]/).pop()?.replace(/\.gguf$/i, '') ?? '';
          setDisplayNameFa(base);
          setName(base);
        }
      }
    }
  };

  const handleFormKeyDown = (e: ReactKeyboardEvent<HTMLFormElement>) => {
    if (e.key === 'Enter' && isImeComposing(e)) {
      e.preventDefault();
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setTouchedPath(true);
    if (!trimmedPath || !desktopActionAvailable()) return;
    setSaving(true);
    try {
      if (existing) {
        const saved = await saveProfile({
          ...existing,
          filePath: trimmedPath,
          displayNameFa: displayNameFa.trim() || existing.displayNameFa,
          name: name.trim() || existing.name,
          loraPath: loraPath.trim() || null,
          loraScale,
          mmprojPath: mmprojPath.trim() || null,
          systemPrompt,
          chatTemplate: chatTemplate.trim() || null,
          ctxSize,
          nGpuLayers,
          kvCacheType,
          flashAttn,
          temperature,
          topP,
          repeatPenalty,
        });
        if (saved) onDone();
      } else {
        const created = await importCustomModel({
          filePath: trimmedPath,
          displayNameFa: displayNameFa.trim() || undefined,
          name: name.trim() || undefined,
          loraPath: loraPath.trim() || null,
          loraScale,
          mmprojPath: mmprojPath.trim() || null,
          systemPrompt,
          chatTemplate: chatTemplate.trim() || null,
          ctxSize: autoHardwareFit ? undefined : ctxSize,
          nGpuLayers: autoHardwareFit ? undefined : nGpuLayers,
          kvCacheType: autoHardwareFit ? undefined : kvCacheType,
          flashAttn: autoHardwareFit ? undefined : flashAttn,
          temperature,
          topP,
          repeatPenalty,
        });
        if (created) onDone();
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      onSubmit={(e) => void handleSubmit(e)}
      onKeyDown={handleFormKeyDown}
      className="space-y-4 text-xs"
    >
      {/* Section 1: Base GGUF Model & Identity */}
      <section className="fyby-card space-y-3.5 rounded-2xl p-4.5">
        <div className="flex items-center gap-2.5">
          <h4 className="text-xs font-bold text-gold">
            {copy('فایل مدل پایه و هویت (Base GGUF)', 'Model file and name')}
          </h4>
          <div className="fyby-gold-rule-start" />
        </div>

        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <div className="sm:col-span-2">
            <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
              <label htmlFor="fyby-gguf-path" className="font-medium text-ink-primary">
                {copy(
                  'مسیر فایل مدل پایه (.gguf — شامل خروجی Unsloth Dynamic GGUF)',
                  'Base GGUF file',
                )}
              </label>
              {isValidGgufPath && (
                <span className="fyby-teal-pill inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                  <CheckIcon size={11} />
                  <span>{copy('مسیر GGUF معتبر', 'GGUF path entered')}</span>
                </span>
              )}
            </div>

            <div className="flex gap-2">
              <input
                id="fyby-gguf-path"
                type="text"
                dir="ltr"
                required
                aria-invalid={isPathMissing}
                aria-describedby={
                  isPathMissing || hasNonGgufExt ? 'fyby-profile-path-feedback' : undefined
                }
                value={filePath}
                onBlur={() => setTouchedPath(true)}
                onChange={(e) => setFilePath(e.target.value)}
                placeholder="C:\Models\my-farsi-model-Q4_K_M.gguf"
                className={`fyby-inset-well bidi-ltr-isolate flex-1 rounded-xl px-3.5 py-2.5 font-mono text-xs text-ink-primary placeholder:text-ink-muted/70 focus:outline-none ${
                  isPathMissing
                    ? 'border-ruby-bright'
                    : hasNonGgufExt
                      ? 'border-gold-active'
                      : ''
                }`}
              />
              <button
                type="button"
                onClick={() =>
                  void handleBrowse(
                    copy('انتخاب فایل GGUF مدل پایه', 'Choose a base GGUF model'),
                    setFilePath,
                    true,
                  )
                }
                className="fyby-card-interactive inline-flex shrink-0 items-center gap-1.5 rounded-xl px-3.5 py-2 font-semibold text-ink-primary"
              >
                <FolderIcon size={15} />
                <span>{copy('انتخاب', 'Browse')}</span>
              </button>
            </div>

            {isPathMissing && (
              <p
                id="fyby-profile-path-feedback"
                role="status"
                className="mt-1.5 text-ui-11 font-medium text-ruby-bright"
              >
                {copy(
                  'وارد کردن مسیر فایل مدل (.gguf) الزامی است.',
                  'Enter the path to a GGUF model.',
                )}
              </p>
            )}
            {!isPathMissing && hasNonGgufExt && (
              <p
                id="fyby-profile-path-feedback"
                role="status"
                className="mt-1.5 text-ui-11 text-gold"
              >
                {copy('توجه: پسوند این فایل', 'The filename does not end in')}{' '}
                <code dir="ltr" className="bidi-ltr-isolate font-mono">
                  .gguf
                </code>{' '}
                {copy(
                  'نیست؛ مطمئن شوید فایل مدل سازگار با llama.cpp انتخاب شده باشد.',
                  '. Check that it is a llama.cpp-compatible model.',
                )}
              </p>
            )}
            {ggufMeta && (
              <div
                data-gguf-inspection=""
                dir="ltr"
                className="fyby-inset-well bidi-ltr-isolate mt-2 flex flex-wrap items-center gap-2 rounded-xl px-3 py-1.5 font-mono text-ui-10-5 text-ink-secondary"
              >
                <span className="font-semibold text-gold">{ggufMeta.inferredQuant}</span>
                <span>· {(ggufMeta.sizeBytes / (1024 * 1024 * 1024)).toFixed(2)} GB</span>
                {ggufMeta.architecture && <span>· {ggufMeta.architecture}</span>}
                {ggufMeta.blockCount && <span>· {ggufMeta.blockCount} layers</span>}
                {ggufMeta.contextLength && (
                  <span>· max ctx {ggufMeta.contextLength.toLocaleString()}</span>
                )}
                {ggufMeta.hasRecurrentState && (
                  <span className="fyby-teal-pill rounded-full px-1.5 py-0.5 text-ui-9-5 font-semibold">
                    Hybrid SSM / rs cache
                  </span>
                )}
              </div>
            )}
          </div>

          <div>
            <label
              htmlFor="fyby-model-name-fa"
              className="mb-1.5 block font-medium text-ink-primary"
            >
              {copy('نام نمایشی (فارسی)', 'Display name (Persian)')}
            </label>
            <input
              id="fyby-model-name-fa"
              type="text"
              dir="auto"
              value={displayNameFa}
              onChange={(e) => setDisplayNameFa(e.target.value)}
              placeholder={copy('مثلاً: مدل فاین‌تیون فارسی من', 'My Persian fine-tune')}
              className="fyby-inset-well w-full rounded-xl px-3.5 py-2.5 text-ink-primary placeholder:text-ink-muted/70 focus:outline-none"
            />
          </div>

          <div>
            <label
              htmlFor="fyby-model-slug"
              className="mb-1.5 block font-medium text-ink-primary"
            >
              {copy('شناسه مدل (لاتین)', 'Model ID (Latin)')}
            </label>
            <input
              id="fyby-model-slug"
              type="text"
              dir="ltr"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="fyby-farsi-7b"
              className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3.5 py-2.5 font-mono text-ink-primary placeholder:text-ink-muted/70 focus:outline-none"
            />
          </div>
        </div>
      </section>

      {/* Section 2: Optional LoRA Adapter & Vision mmproj */}
      <details
        open={Boolean(existing?.loraPath || existing?.mmprojPath)}
        className="fyby-card space-y-3.5 rounded-2xl border-gold-hairline/80 p-4.5"
      >
        <PackSummary className="cursor-pointer py-1 font-bold text-gold">
          {copy(
            'آداپتور LoRA اختصاصی و بینایی mmproj (اختیاری)',
            'Adapters and vision',
          )}
        </PackSummary>

        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-3">
          <div className="sm:col-span-2">
            <label htmlFor="fyby-lora-path" className="mb-1.5 block text-ink-secondary">
              {copy('فایل آداپتور LoRA (.gguf)', 'LoRA adapter (.gguf)')}
            </label>
            <div className="flex gap-2">
              <input
                id="fyby-lora-path"
                type="text"
                dir="ltr"
                value={loraPath}
                onChange={(e) => setLoraPath(e.target.value)}
                placeholder="C:\LoRAs\persian-style-lora.gguf"
                className="fyby-inset-well bidi-ltr-isolate flex-1 rounded-xl px-3.5 py-2 font-mono text-ui-11 text-ink-primary placeholder:text-ink-muted/70 focus:outline-none"
              />
              <button
                type="button"
                aria-label={copy('انتخاب فایل آداپتور LoRA', 'Choose a LoRA adapter')}
                onClick={() =>
                  void handleBrowse(
                    copy('انتخاب آداپتور LoRA GGUF', 'Choose a GGUF adapter'),
                    setLoraPath,
                  )
                }
                className="fyby-card-interactive shrink-0 rounded-xl px-3 py-2"
              >
                <FolderIcon size={14} />
              </button>
            </div>
          </div>

          <div>
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <label htmlFor="fyby-lora-scale" className="text-ink-secondary">
                {copy('ضریب اثر LoRA', 'LoRA scale')}
              </label>
              <span
                dir="ltr"
                className="fyby-gold-pill fyby-tabular-nums bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
              >
                {formatDigits(loraScale.toFixed(2), numerals)}
              </span>
            </div>
            <div className="fyby-inset-well flex items-center rounded-xl px-3 py-2.5">
              <input
                id="fyby-lora-scale"
                type="range"
                min={0.1}
                max={2.0}
                step={0.05}
                value={loraScale}
                onChange={(e) => setLoraScale(Number(e.target.value))}
                className="w-full"
              />
            </div>
          </div>

          <div className="sm:col-span-3">
            <label htmlFor="fyby-mmproj-path" className="mb-1.5 block text-ink-secondary">
              {copy('پروژکتور بینایی mmproj (.gguf — اختیاری)', 'Vision projector (.gguf)')}
            </label>
            <div className="flex gap-2">
              <input
                id="fyby-mmproj-path"
                type="text"
                dir="ltr"
                value={mmprojPath}
                onChange={(e) => setMmprojPath(e.target.value)}
                placeholder="C:\Models\mmproj-model-f16.gguf"
                className="fyby-inset-well bidi-ltr-isolate flex-1 rounded-xl px-3.5 py-2 font-mono text-ui-11 text-ink-primary placeholder:text-ink-muted/70 focus:outline-none"
              />
              <button
                type="button"
                aria-label={copy('انتخاب فایل mmproj بینایی', 'Choose a vision projector')}
                onClick={() =>
                  void handleBrowse(
                    copy('انتخاب فایل mmproj بینایی', 'Choose a vision projector'),
                    setMmprojPath,
                  )
                }
                className="fyby-card-interactive shrink-0 rounded-xl px-3 py-2"
              >
                <FolderIcon size={14} />
              </button>
            </div>
          </div>
        </div>
      </details>

      {/* Section 3: System Prompt & Chat Template */}
      <details
        open={Boolean(existing)}
        className="fyby-card space-y-3.5 rounded-2xl p-4.5"
      >
        <PackSummary className="cursor-pointer py-1 font-bold text-gold">
          {copy(
            'دستور سیستمی و قالب گفتگو (System Prompt & Template)',
            'System prompt and chat template',
          )}
        </PackSummary>

        <div>
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <label
              htmlFor="fyby-system-prompt"
              className="font-medium text-ink-primary"
            >
              {copy(
                'دستور سیستمی (System Prompt — در حالت پیش‌فرض از زبان فعال برنامه پیروی می‌کند)',
                'System prompt (default follows active EN/FA language)',
              )}
            </label>
            {systemPrompt.trim().length > 0 && (
              <button
                type="button"
                onClick={() => setSystemPrompt('')}
                className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-ui-11 text-gold"
              >
                <RefreshIcon size={12} />
                <span>{copy('بازنشانی پیش‌فرض', 'Restore default')}</span>
              </button>
            )}
          </div>
          <textarea
            id="fyby-system-prompt"
            dir="auto"
            rows={3}
            value={systemPrompt}
            onChange={(e) => setSystemPrompt(e.target.value)}
            placeholder={copy(
              'دستورالعمل اختصاصی این مدل… (خالی = پرامپت داخلی فارسی/انگلیسی فای بای)',
              'Optional model-specific instructions… (leave blank for FYBY’s built-in EN/FA system prompt)',
            )}
            className="fyby-inset-well w-full rounded-xl p-3 leading-6 text-ink-primary placeholder:text-ink-muted/80 focus:outline-none"
          />
        </div>

        <div>
          <label
            htmlFor="fyby-chat-template"
            className="mb-1.5 block font-medium text-ink-primary"
          >
            {copy(
              'قالب گفتگو (ChatML / Jinja Override — خالی برای تشخیص خودکار از GGUF)',
              'Chat template (leave blank to use the GGUF template)',
            )}
          </label>
          <input
            id="fyby-chat-template"
            type="text"
            dir="ltr"
            value={chatTemplate}
            onChange={(e) => setChatTemplate(e.target.value)}
            placeholder="chatml | gemma | llama3 | custom jinja..."
            className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3.5 py-2.5 font-mono text-xs text-ink-primary placeholder:text-ink-muted/70 focus:outline-none"
          />
        </div>
      </details>

      {/* Section 4: Hardware & Sampling Overrides */}
      <details open className="fyby-card space-y-3.5 rounded-2xl p-4.5">
        <PackSummary className="cursor-pointer py-1 font-bold text-gold">
          {copy(
            'تنظیمات سخت‌افزار و نمونه‌برداری (Inference & Sampling)',
            'Hardware and sampling',
          )}
        </PackSummary>

        {!existing && (
          <SwitchField
            className="fyby-inset-well gap-3 rounded-xl px-3.5 py-2.5"
            label={copy(
              'تنظیم هوشمند و خودکار حافظه کارت گرافیک (پیشنهادی)',
              'Auto-fit GPU VRAM & context (Recommended)',
            )}
            description={copy(
              'بر اساس VRAM آزاد، تعداد لایه‌های واقعی GGUF و کش‌های ترکیبی (مانند Qwen3.8 rs cache) بهترین تنظیم را بدون خطای کمبود حافظه محاسبه می‌کند.',
              'Inspects GGUF layers, hybrid rs cache, and free VRAM to pick safe GPU offload & KV cache settings automatically.',
            )}
            checked={autoHardwareFit}
            onCheckedChange={setAutoHardwareFit}
          />
        )}

        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          {(!autoHardwareFit || Boolean(existing)) && (
            <>
              <div>
                <label htmlFor="fyby-ctx-size" className="mb-1.5 block text-ink-secondary">
                  {copy('طول زمینه (Context Length)', 'Context length')}
                </label>
                <PackSelect
                  id="fyby-ctx-size"
                  value={ctxSize}
                  onChange={(e) => setCtxSize(Number(e.target.value))}
                  className="fyby-inset-well fyby-tabular-nums w-full rounded-xl px-3.5 py-2.5 text-ink-primary focus:outline-none"
                >
                  {[2048, 4096, 8192, 16384, 32768].map((v) => (
                    <option key={v} value={v}>
                      {formatDigits(v, numerals)} {copy('توکن', 'tokens')}
                    </option>
                  ))}
                </PackSelect>
              </div>

              <div>
                <div className="mb-1.5 flex items-center justify-between gap-2">
                  <label htmlFor="fyby-ngl" className="text-ink-secondary">
                    {copy('لایه‌های گرافیکی (-ngl)', 'GPU layers (-ngl)')}
                  </label>
                  <div className="flex items-center gap-1">
                    {NGL_PRESETS.map((preset) => (
                      <button
                        key={preset.value}
                        type="button"
                        aria-pressed={nGpuLayers === preset.value}
                        onClick={() => setNGpuLayers(preset.value)}
                        className={`rounded-md border px-1.5 py-0.5 text-ui-10 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.96] ${
                          nGpuLayers === preset.value
                            ? 'border-gold-active bg-gold-glow font-semibold text-gold-bright'
                            : 'border-border-subtle bg-inset-well text-ink-muted hover:text-ink-primary'
                        }`}
                      >
                        {copy(preset.labelFa, preset.labelEn)}
                      </button>
                    ))}
                  </div>
                </div>
                <input
                  id="fyby-ngl"
                  type="number"
                  min={0}
                  max={999}
                  value={nGpuLayers}
                  onChange={(e) => setNGpuLayers(Number(e.target.value))}
                  className="fyby-inset-well fyby-tabular-nums w-full rounded-xl px-3.5 py-2.5 text-ink-primary focus:outline-none"
                />
              </div>

              <div>
                <label htmlFor="fyby-kv-cache" className="mb-1.5 block text-ink-secondary">
                  {copy('فشرده‌سازی حافظه KV Cache', 'KV cache precision')}
                </label>
                <PackSelect
                  id="fyby-kv-cache"
                  value={kvCacheType}
                  onChange={(e) => setKvCacheType(e.target.value)}
                  className="fyby-inset-well w-full rounded-xl px-3.5 py-2.5 text-ink-primary focus:outline-none"
                >
                  <option value="q8_0">
                    {copy('q8_0 (پیشنهادی — مصرف VRAM کمتر)', 'q8_0 (recommended)')}
                  </option>
                  <option value="f16">
                    {copy('f16 (دقت کامل)', 'f16 (full precision)')}
                  </option>
                  <option value="q4_0">
                    {copy('q4_0 (فوق‌فشرده برای VRAM محدود)', 'q4_0 (lower VRAM)')}
                  </option>
                </PackSelect>
              </div>

              <SwitchField
                className="fyby-inset-well gap-3 rounded-xl px-3.5 py-2.5"
                label={copy('فعال‌سازی FlashAttention', 'Enable Flash Attention')}
                description={copy(
                  'کاهش چشمگیر مصرف حافظه در متن‌های طولانی',
                  'Reduces memory use for long contexts',
                )}
                checked={flashAttn}
                onCheckedChange={setFlashAttn}
              />
            </>
          )}

          <div>
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <label htmlFor="fyby-temp" className="text-ink-secondary">
                {copy('دما / خلاقیت (Temperature)', 'Temperature')}
              </label>
              <span
                dir="ltr"
                className="fyby-gold-pill fyby-tabular-nums bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
              >
                {formatDigits(temperature.toFixed(2), numerals)}
              </span>
            </div>
            <div className="fyby-inset-well flex items-center rounded-xl px-3 py-2.5">
              <input
                id="fyby-temp"
                type="range"
                min={0}
                max={1.5}
                step={0.05}
                value={temperature}
                onChange={(e) => setTemperature(Number(e.target.value))}
                className="w-full"
              />
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label htmlFor="fyby-top-p" className="mb-1.5 block text-ink-secondary">
                Top-P ({formatDigits(topP.toFixed(2), numerals)})
              </label>
              <input
                id="fyby-top-p"
                type="number"
                min={0.1}
                max={1}
                step={0.05}
                value={topP}
                onChange={(e) => setTopP(Number(e.target.value))}
                className="fyby-inset-well fyby-tabular-nums w-full rounded-xl px-3 py-2 text-ink-primary focus:outline-none"
              />
            </div>
            <div>
              <label
                htmlFor="fyby-repeat-penalty"
                className="mb-1.5 block text-ink-secondary"
              >
                Repeat Penalty
              </label>
              <input
                id="fyby-repeat-penalty"
                type="number"
                min={1.0}
                max={1.6}
                step={0.05}
                value={repeatPenalty}
                onChange={(e) => setRepeatPenalty(Number(e.target.value))}
                className="fyby-inset-well fyby-tabular-nums w-full rounded-xl px-3 py-2 text-ink-primary focus:outline-none"
              />
            </div>
          </div>
        </div>
      </details>

      <div className="fyby-gold-rule" />

      <div className="flex items-center justify-end gap-2.5 pt-1">
        <button
          type="button"
          onClick={onDone}
          className="fyby-ghost-btn rounded-xl border border-border-subtle px-4 py-2 font-medium text-ink-secondary"
        >
          {copy('انصراف', 'Cancel')}
        </button>
        <button
          type="submit"
          disabled={saving || !trimmedPath}
          className="fyby-velvet-btn rounded-xl px-5 py-2 font-semibold"
        >
          {saving
            ? copy('در حال بررسی GGUF…', 'Checking GGUF…')
            : existing
              ? copy('ذخیره پروفایل', 'Save profile')
              : copy('ثبت مدل اختصاصی', 'Add model')}
        </button>
      </div>
    </form>
  );
}
