/// <reference types="vite/client" />
import { additionalGlyphs } from './controlGlyphs';

export type IconPackId =
  | '08-plush-kashan'
  | '07-carpet-toranj'
  | '03-shadow-khatam'
  | '04-carbon-and-cinnabar'
  | '06-midnight-brocade';

export const DEFAULT_ICON_PACK: IconPackId = '08-plush-kashan';

export const ICON_PACK_IDS: readonly IconPackId[] = Object.freeze([
  '08-plush-kashan',
  '07-carpet-toranj',
  '03-shadow-khatam',
  '04-carbon-and-cinnabar',
  '06-midnight-brocade',
] as const);

export const UI_ICON_NAMES = [
  'app-mark',
  'check',
  'chevron-left',
  'chevron-right',
  'close',
  'conversations',
  'copy',
  'download',
  'edit',
  'export',
  'favorite',
  'favorite-outline',
  'folder',
  'models',
  'moon',
  'new-chat',
  'pause',
  'play',
  'plus',
  'regenerate',
  'search',
  'send',
  'settings',
  'sidebar-toggle',
  'stop',
  'sun',
  'trash',
  'voice',
  'image-studio',
  'knowledge',
  ...(Object.keys(additionalGlyphs) as (keyof typeof additionalGlyphs)[]),
] as const;

export type UiIconName = (typeof UI_ICON_NAMES)[number];

export const ARTWORK_ICON_NAMES = [
  'app-mark',
  'new-chat',
  'send',
  'conversations',
  'search',
  'favorite',
  'models',
  'voice',
  'settings',
  'copy',
  'regenerate',
  'export',
  'image-studio',
  'knowledge',
] as const;

export type ArtworkIconName = (typeof ARTWORK_ICON_NAMES)[number];

export interface IconPackSwatches {
  ground: string;
  primary: string;
  secondary: string;
  highlight: string;
  casing: string;
  /** Subtle tactile CSS background gradient for pack showcase trays. */
  trayGradient: string;
  /** Soft radial aura behind floating transparent artwork cutouts. */
  auraGlow: string;
}

export interface IconPackDefinition {
  id: IconPackId;
  studyCode: string;
  isDefault: boolean;
  nameFa: string;
  nameEn: string;
  subtitleFa: string;
  subtitleEn: string;
  materialFa: string;
  materialEn: string;
  swatches: IconPackSwatches;
  ui: Readonly<Record<UiIconName, string>>;
  artwork: Readonly<Record<ArtworkIconName, string>>;
}

const imageUrls = import.meta.glob<string>(
  [
    '../../design/icon-packs/*/ui/*.svg',
    '../../design/icon-packs/*/ui/app-mark.webp',
    '../../design/icon-packs/08-plush-kashan/ui/*.webp',
    '../../design/icon-packs/08-plush-kashan/artwork/*.webp',
    '!../../design/icon-packs/08-plush-kashan/ui/{github,mac,windows}.webp',
    '!../../design/icon-packs/08-plush-kashan/artwork/{github,mac,windows}.webp',
    '../assets/artwork/*/*.webp',
  ],
  {
    eager: true,
    import: 'default',
  },
);

function iconUrls<T extends string>(names: readonly T[], directory: string, extension: string) {
  const map = {} as Record<T, string>;
  for (const name of names) {
    const key = `${directory}/${name}.${name === 'app-mark' ? 'webp' : extension}`;
    const url = imageUrls[key];
    if (!url) throw new Error(`Missing icon asset: ${key}`);
    map[name] = url;
  }
  return Object.freeze(map);
}

function buildUiMap(packId: IconPackId) {
  return iconUrls(
    UI_ICON_NAMES,
    `../../design/icon-packs/${packId}/ui`,
    packId === '08-plush-kashan' ? 'webp' : 'svg',
  );
}

function buildArtworkMap(packId: IconPackId) {
  const root =
    packId === '08-plush-kashan'
      ? `../../design/icon-packs/${packId}/artwork`
      : `../assets/artwork/${packId}`;
  return iconUrls(ARTWORK_ICON_NAMES, root, 'webp');
}

export const ICON_PACKS = Object.freeze<Record<IconPackId, IconPackDefinition>>({
  '08-plush-kashan': {
    id: '08-plush-kashan',
    studyCode: '08',
    isDefault: true,
    nameFa: 'کاشان مخملی',
    nameEn: 'Plush Kashan',
    subtitleFa: 'مخمل لاکی فرش، گل‌های مرجانی و نوار زرین',
    subtitleEn: 'Crimson carpet velvet, coral flowers and gold braid',
    materialFa: 'گلدوزی برجستهٔ مرجانی بر مخمل لاکی همرنگ زمینهٔ نشان فای بای، با لبه‌های زردوزی‌شده',
    materialEn:
      'Raised coral embroidery on crimson velvet matched to the FYBY wordmark, finished with gold thread.',
    swatches: {
      ground: '#13080a',
      primary: '#3b0407',
      secondary: '#bc695a',
      highlight: '#dbb17b',
      casing: '#2e0204',
      trayGradient:
        'radial-gradient(ellipse 85% 95% at 50% 35%, rgba(92, 12, 18, 0.58) 0%, rgba(59, 4, 7, 0.42) 58%, rgba(19, 8, 10, 0.90) 100%)',
      auraGlow: 'rgba(219, 177, 123, 0.28)',
    },
    ui: buildUiMap('08-plush-kashan'),
    artwork: buildArtworkMap('08-plush-kashan'),
  },
  '07-carpet-toranj': {
    id: '07-carpet-toranj',
    studyCode: '07',
    isDefault: false,
    nameFa: 'ترنج فرش',
    nameEn: 'Carpet Toranj',
    subtitleFa: 'مخمل لاکی، نوار فیروزه‌ای و گلابتون طلایی',
    subtitleEn: 'Burgundy pile, petrol teal & antique gold',
    materialFa:
      'الهام‌گرفته از ترنج فرش اصلی: زمینه مخمل لاکی، نوارهای گل‌دار فیروزه‌ای-نفتی، رزهای روناسی و دوخت طلایی کهنه',
    materialEn:
      'Reference carpet burgundy velvet field, dark petrol-teal floral bands, madder roses, and antique-gold silk thread',
    swatches: {
      ground: '#090707',
      primary: '#6C252A',
      secondary: '#27686B',
      highlight: '#E6BA78',
      casing: '#321916',
      trayGradient:
        'radial-gradient(ellipse 85% 95% at 50% 35%, rgba(122, 22, 37, 0.52) 0%, rgba(28, 72, 78, 0.28) 58%, rgba(18, 10, 12, 0.86) 100%)',
      auraGlow: 'rgba(230, 186, 120, 0.28)',
    },
    ui: buildUiMap('07-carpet-toranj'),
    artwork: buildArtworkMap('07-carpet-toranj'),
  },
  '03-shadow-khatam': {
    id: '03-shadow-khatam',
    studyCode: '03',
    isDefault: false,
    nameFa: 'خاتمِ سایه',
    nameEn: 'Shadow Khatam',
    subtitleFa: 'معرق آبنوس و گردو، مثلث‌های عاج و رزوود',
    subtitleEn: 'Ebony & walnut marquetry, ivory & rosewood',
    materialFa:
      'خاتم‌کاری دست‌ساز با مثلث‌های آبنوس، چوب گردو، رزوود تیره، عاج کهنه و رگه‌های ظریف برنجی',
    materialEn:
      'Hand-cut dark Persian khatam-kari marquetry of ebony, walnut, dark rosewood, aged ivory triangles, and fine brass',
    swatches: {
      ground: '#0A0807',
      primary: '#4C3026',
      secondary: '#8F4F37',
      highlight: '#E4CCA7',
      casing: '#241510',
      trayGradient:
        'radial-gradient(ellipse 85% 95% at 50% 35%, rgba(114, 62, 41, 0.46) 0%, rgba(56, 35, 26, 0.42) 58%, rgba(20, 13, 10, 0.88) 100%)',
      auraGlow: 'rgba(228, 204, 167, 0.26)',
    },
    ui: buildUiMap('03-shadow-khatam'),
    artwork: buildArtworkMap('03-shadow-khatam'),
  },
  '04-carbon-and-cinnabar': {
    id: '04-carbon-and-cinnabar',
    studyCode: '04',
    isDefault: false,
    nameFa: 'زغال و شنگرف',
    nameEn: 'Carbon & Cinnabar',
    subtitleFa: 'باسمه چوبی شنگرفی و کرم روی کاغذ سیاه‌آلبالویی',
    subtitleEn: 'Cinnabar & cream woodcuts on plum-black paper',
    materialFa:
      'باسمه چوبی اصیل با سطوح شنگرفی تند، کرم کاغذی و بافت قلم‌زده روی زمینه سیاه‌آلبالویی',
    materialEn:
      'Flat limited-edition Persian woodcut prints in deep cinnabar red and warm parchment cream on plum-black paper',
    swatches: {
      ground: '#11090B',
      primary: '#9C3028',
      secondary: '#BF4733',
      highlight: '#F3DCB3',
      casing: '#331C1D',
      trayGradient:
        'radial-gradient(ellipse 85% 95% at 50% 35%, rgba(156, 48, 40, 0.44) 0%, rgba(62, 24, 29, 0.45) 58%, rgba(24, 12, 16, 0.88) 100%)',
      auraGlow: 'rgba(243, 220, 179, 0.26)',
    },
    ui: buildUiMap('04-carbon-and-cinnabar'),
    artwork: buildArtworkMap('04-carbon-and-cinnabar'),
  },
  '06-midnight-brocade': {
    id: '06-midnight-brocade',
    studyCode: '06',
    isDefault: false,
    nameFa: 'زربفت نیمه‌شب',
    nameEn: 'Midnight Brocade',
    subtitleFa: 'مخمل تمشکی، ابریشم گل‌بهی و نقوش سرو',
    subtitleEn: 'Blackberry velvet, rose silk & cypress stitch',
    materialFa:
      'گلدوزی برجسته با ابریشم گل‌بهی و نقره‌ای-ارغوانی روی مخمل تمشکی تیره با نقوش سرو ایرانی',
    materialEn:
      'Hand-embroidered damson and blackberry velvet with dusty-rose silk strands and Persian cypress accents',
    swatches: {
      ground: '#0C070D',
      primary: '#573043',
      secondary: '#A66986',
      highlight: '#E4BDC9',
      casing: '#271521',
      trayGradient:
        'radial-gradient(ellipse 85% 95% at 50% 35%, rgba(108, 48, 82, 0.48) 0%, rgba(52, 24, 44, 0.44) 58%, rgba(18, 9, 19, 0.88) 100%)',
      auraGlow: 'rgba(228, 189, 201, 0.28)',
    },
    ui: buildUiMap('06-midnight-brocade'),
    artwork: buildArtworkMap('06-midnight-brocade'),
  },
});

export const ICON_PACK_LIST = Object.freeze(
  ICON_PACK_IDS.map((id) => {
    const pack = ICON_PACKS[id];
    Object.freeze(pack.swatches);
    return Object.freeze(pack);
  }),
);

export function isIconPackId(value: unknown): value is IconPackId {
  return typeof value === 'string' && (ICON_PACK_IDS as readonly string[]).includes(value);
}

export function getIconPack(packId: IconPackId = DEFAULT_ICON_PACK): IconPackDefinition {
  return ICON_PACKS[packId] ?? ICON_PACKS[DEFAULT_ICON_PACK];
}

export function getUiIconUrl(packId: IconPackId, name: UiIconName): string {
  return getIconPack(packId).ui[name];
}

export function getArtworkUrl(packId: IconPackId, name: ArtworkIconName): string {
  return getIconPack(packId).artwork[name];
}

const opticalUrls = import.meta.glob<string>('../assets/brand/*/*.webp', {
  eager: true,
  import: 'default',
});
const touchIcons = import.meta.glob<string>('../../design/icon-packs/*/launcher/128x128@2x.png', {
  eager: true,
  import: 'default',
});

export function getTouchIcon(packId: IconPackId) {
  return touchIcons[`../../design/icon-packs/${packId}/launcher/128x128@2x.png`];
}

export function getBrandOptics(packId: IconPackId | 'plain') {
  return [32, 56, 96, 160].map((width) => {
    const url =
      width === 96 && packId !== 'plain'
        ? getUiIconUrl(packId, 'app-mark')
        : opticalUrls[`../assets/brand/${packId}/${width}.webp`];
    if (!url) throw new Error(`Missing ${width}px FYBY mark for ${packId}`);
    return { width, url };
  });
}
