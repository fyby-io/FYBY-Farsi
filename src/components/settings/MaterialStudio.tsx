import { useState } from 'react';
import { CheckIcon, PackArtwork, PackUiIcon } from '@/components/icons/PersianIcons';
import { MaterialPreview } from '@/components/materials/MaterialPreview';
import { MetalRule } from '@/components/materials/MetalRule';
import { TraySurface } from '@/components/materials/TraySurface';
import { getTrayFinishLabel, type MaterialSample, type StudioMaterials } from '@/lib/materials';
import { THEME_NAMES } from '@/lib/themes';
import { useSettingsStore } from '@/stores/settingsStore';

import './material-studio.css';

type MaterialGroup = {
  [K in keyof StudioMaterials]: {
    key: K;
    fa: string;
    en: string;
    hintFa?: string;
    hintEn?: string;
    choices: ReadonlyArray<{ value: StudioMaterials[K]; fa: string; en: string }>;
  };
}[keyof StudioMaterials];

const GROUPS = [
  {
    key: 'tray',
    fa: 'روکش نوار کناری',
    en: 'Sidebar surface',
    hintFa: 'در فرش مشکی تیره و در فرش کرم روشن نمایش داده می‌شود.',
    hintEn: 'Adapts to theme — obsidian finishes in Black carpet, light metals in Cream carpet.',
    choices: [
      { value: 'carpet', fa: 'فرش زمینه', en: 'Matching carpet' },
      { value: 'blackened-copper', fa: 'مس سیاه‌قلم', en: 'Damascened copper' },
      { value: 'smoked-chrome', fa: 'آهن نقره‌کوب', en: 'Silver-inlaid iron' },
      { value: 'black-chrome', fa: 'کروم سیاه', en: 'Black chrome' },
    ],
  },
  {
    key: 'pile',
    fa: 'پرز فرش',
    en: 'Carpet pile',
    choices: [
      { value: 'woven', fa: 'پشم طبیعی', en: 'Natural wool' },
      { value: 'silk', fa: 'پشم با نور مایل', en: 'Wool in grazing light' },
    ],
  },
  {
    key: 'detail',
    fa: 'قاب نقش',
    en: 'Ornament mount',
    choices: [
      { value: 'enamel', fa: 'نقش اصلی بی‌قاب', en: 'Unmounted ornament' },
      { value: 'lacquer', fa: 'قاب فلزی تیره', en: 'Dark metal mount' },
    ],
  },
  {
    key: 'trim',
    fa: 'حاشیه و جداکننده',
    en: 'Trim and dividers',
    choices: [
      { value: 'stitched', fa: 'نوار بافتهٔ برجسته', en: 'Raised braid' },
      { value: 'plain', fa: 'کوک ریز', en: 'Fine stitch' },
      { value: 'engraved', fa: 'حکاکی‌شده', en: 'Engraved' },
    ],
  },
  {
    key: 'control',
    fa: 'برجستگی دکمه‌ها',
    en: 'Control relief',
    choices: [
      { value: 'plush', fa: 'لبهٔ پرزدار', en: 'Plush welt' },
      { value: 'flat', fa: 'تخت', en: 'Flat' },
      { value: 'mounted', fa: 'برجسته', en: 'Mounted' },
    ],
  },
] as const satisfies readonly MaterialGroup[];

type CopyUndo = { target: MaterialSample; previous: StudioMaterials; applied: StudioMaterials };

export function MaterialStudio({ visible }: { visible: boolean }) {
  const apply = useSettingsStore((s) => s.setMaterials);
  const packId = useSettingsStore((s) => s.iconPack);
  const locale = useSettingsStore((s) => s.locale);
  const fa = locale === 'fa';
  const theme = useSettingsStore((s) => s.theme);
  const setTheme = useSettingsStore((s) => s.setTheme);
  const { active, samples } = useSettingsStore((s) => s.materialStudy);
  const switchSample = useSettingsStore((s) => s.selectMaterialSample);
  const replaceSample = useSettingsStore((s) => s.replaceMaterialSample);
  const swapSamples = useSettingsStore((s) => s.swapMaterialSamples);
  const [comparing, setComparing] = useState(false);
  const [undo, setUndo] = useState<CopyUndo | null>(null);
  const [notice, setNotice] = useState('');
  if (!visible) return null;

  const choiceLabel = <K extends keyof StudioMaterials>(
    key: K,
    choice: { value: StudioMaterials[K]; fa: string; en: string },
  ) => {
    if (key === 'tray') {
      return getTrayFinishLabel(choice.value as StudioMaterials['tray'], theme, locale);
    }
    return fa ? choice.fa : choice.en;
  };

  const materials = samples[active];
  const other = active === 'A' ? 'B' : 'A';
  const identical = GROUPS.every(({ key }) => samples.A[key] === samples.B[key]);
  const canUndo = undo && undo.target === other && samples[undo.target] === undo.applied;
  const copy = () => {
    if (canUndo) {
      replaceSample(undo.target, undo.previous);
      setUndo(null);
      setNotice(fa ? 'کپی واگردانی شد.' : 'Copy undone.');
    } else {
      setUndo({ target: other, previous: samples[other], applied: materials });
      replaceSample(other, materials);
      setNotice(
        fa ? `نمونهٔ ${active} در ${other} کپی شد.` : `Copied sample ${active} to ${other}.`,
      );
    }
  };
  const swap = () => {
    swapSamples();
    setUndo(null);
    setNotice(fa ? 'تنظیمات دو نمونه جابه‌جا شد.' : 'Swapped the two compositions.');
  };
  const displayed: readonly MaterialSample[] = comparing ? ['A', 'B'] : [active];

  return (
    <section
      id="fyby-settings-tabs-panel"
      role="tabpanel"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: scrollable tabpanel needs keyboard focus for scrolling
      tabIndex={0}
      aria-labelledby="fyby-settings-tabs-materials"
      className="material-studio"
      data-comparing={comparing}
    >
      <header className="material-studio-title">
        <div>
          <h3>{fa ? 'کارگاه متریال' : 'Material studio'}</h3>
          <p>
            {fa
              ? 'تغییرات روی نمونهٔ فعال و گفت‌وگوی شما اعمال می‌شود.'
              : 'Edits apply to the active sample and your chat.'}
          </p>
        </div>
        <div className="material-studio-toolbar">
          {/* biome-ignore lint/a11y/useSemanticElements: preserve div role="group" for .material-theme-switch flex layout across WebKit */}
          <div
            role="group"
            aria-label={fa ? 'پوستهٔ فرش برای پیش‌نمایش' : 'Carpet theme preview'}
            className="material-theme-switch"
          >
            {(['dark', 'light'] as const).map((mode) => (
              <button
                key={mode}
                type="button"
                data-material-theme={mode}
                aria-pressed={theme === mode}
                onClick={() => setTheme(mode)}
              >
                <span className="material-theme-dot" data-sample={mode} aria-hidden="true" />
                <span>{THEME_NAMES[mode][locale]}</span>
              </button>
            ))}
          </div>
          {/* biome-ignore lint/a11y/useSemanticElements: preserve div role="group" for .material-samples flex layout across WebKit */}
          <div
            role="group"
            aria-label={fa ? 'نمونهٔ فعال' : 'Active sample'}
            className="material-samples"
          >
            {(['A', 'B'] as const).map((sample) => (
              <button
                key={sample}
                type="button"
                data-material-sample={sample}
                aria-label={fa ? `اعمال نمونهٔ ${sample}` : `Apply sample ${sample}`}
                aria-pressed={active === sample}
                onClick={() => switchSample(sample)}
              >
                <bdi>{sample}</bdi>
              </button>
            ))}
          </div>
          <button
            className="material-compare-toggle"
            type="button"
            data-material-compare
            aria-controls="fyby-material-scenes"
            aria-pressed={comparing}
            onClick={() => setComparing(!comparing)}
          >
            {fa ? 'مقایسهٔ A و B' : 'Compare A & B'}
          </button>
        </div>
      </header>
      <div className="material-studio-workbench">
        <div className="material-studio-preview">
          <div id="fyby-material-scenes" className="material-studio-scenes">
            {displayed.map((sample) => (
              <figure key={sample} data-preview-sample={sample} data-applied={active === sample}>
                <figcaption>
                  <span>
                    {fa ? 'نمونهٔ ' : 'Sample '}
                    <bdi>{sample}</bdi>
                  </span>
                  {active === sample ? (
                    <strong>{fa ? 'فعال' : 'In use'}</strong>
                  ) : (
                    <button
                      type="button"
                      className="material-apply-preview"
                      onClick={() => switchSample(sample)}
                    >
                      {fa ? 'اعمال نمونه' : 'Apply sample'}
                    </button>
                  )}
                  <span className="sr-only">
                    {GROUPS.map((group) => {
                      const choice = group.choices.find(
                        (option) => option.value === samples[sample][group.key],
                      );
                      return choice ? choiceLabel(group.key, choice as never) : '';
                    }).join(fa ? '، ' : ', ')}
                  </span>
                </figcaption>
                <div className="material-studio-scene">
                  <MaterialPreview materials={samples[sample]} />
                </div>
              </figure>
            ))}
          </div>
          <div className="material-transfer">
            <button
              type="button"
              data-material-copy
              disabled={identical && !canUndo}
              onClick={copy}
            >
              {canUndo ? (
                fa ? (
                  'واگردانی کپی'
                ) : (
                  'Undo copy'
                )
              ) : (
                <>
                  {fa ? 'کپی ' : 'Copy '}
                  <bdi>{active}</bdi>
                  {fa ? ' در ' : ' to '}
                  <bdi>{other}</bdi>
                </>
              )}
            </button>
            <button type="button" data-material-swap disabled={identical} onClick={swap}>
              {fa ? 'جابه‌جایی A و B' : 'Swap A & B'}
            </button>
          </div>
          <span className="sr-only" role="status">
            {notice}
          </span>
        </div>
        <div className="material-studio-controls">
          {GROUPS.map((group) => (
            <fieldset key={group.key}>
              <legend>{fa ? group.fa : group.en}</legend>
              {'hintEn' in group && group.hintEn && (
                <p className="material-group-hint">{fa ? group.hintFa : group.hintEn}</p>
              )}
              <div className="material-studio-options" data-material-axis={group.key}>
                {group.choices.map((choice) => (
                  <label key={choice.value}>
                    <input
                      type="radio"
                      name={`material-${group.key}`}
                      value={choice.value}
                      checked={materials[group.key] === choice.value}
                      onChange={() => apply({ [group.key]: choice.value })}
                    />
                    <span
                      className="material-swatch"
                      data-swatch={choice.value}
                      data-pile={choice.value === 'carpet' ? materials.pile : undefined}
                      data-detail-finish={group.key === 'detail' ? choice.value : undefined}
                      data-trim-finish={group.key === 'trim' ? choice.value : undefined}
                      data-control-finish={group.key === 'control' ? choice.value : undefined}
                      aria-hidden="true"
                    >
                      {group.key === 'tray' && choice.value !== 'carpet' && (
                        <TraySurface
                          finish={choice.value as StudioMaterials['tray']}
                          live={false}
                        />
                      )}
                      {group.key === 'detail' && (
                        <PackArtwork name="settings" packId={packId} size={42} framed />
                      )}
                      {group.key === 'trim' && <MetalRule />}
                      {group.key === 'control' && (
                        <span className="material-control preview-control">
                          <PackUiIcon name="voice" packId={packId} size={32} />
                        </span>
                      )}
                    </span>
                    <span className="material-option-name">
                      {choiceLabel(group.key, choice as never)}
                    </span>
                    <span className="material-selected" aria-hidden="true">
                      <CheckIcon size={14} />
                    </span>
                  </label>
                ))}
              </div>
            </fieldset>
          ))}
        </div>
      </div>
    </section>
  );
}
