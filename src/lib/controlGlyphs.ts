/** Paths are drawn on a 24-unit grid. Closed solid shapes sit behind the main linework. */
export interface ControlGlyph {
  outline: string;
  detail?: string;
  solid?: string;
}

const pinHead =
  'M12.5 3.2 20.8 11.5 18.6 13.1 17.1 12.5 13.5 16.1 13.4 19 5 10.6 7.9 10.5 11.5 6.9 10.9 5.4Z';
const archiveBox = 'M3.3 4.6H20.7V8.5H3.3ZM5 9V19.7H19V9';
const seal = 'M12 2.8C17.4 2.8 21.2 6.6 21.2 12S17.4 21.2 12 21.2 2.8 17.4 2.8 12 6.6 2.8 12 2.8Z';
const dot = (x: number, y: number, r: number) =>
  `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0Z`;

export const additionalGlyphs = {
  microphone: {
    outline:
      'M8.6 6.1C8.6 1.5 15.4 1.5 15.4 6.1V10.8C15.4 15.4 8.6 15.4 8.6 10.8ZM5.4 11.1A6.6 6.6 0 0 0 18.6 11.1M12 17.9V21M8.4 21H15.6',
  },
  'mcp-plug': {
    outline:
      'M8.6 3V8.1M15.4 3V8.1M5.6 8.6H18.4L17.5 13C17 15.5 14.8 17.1 12 17.1S7 15.5 6.5 13ZM12 17.4V21.3',
  },
  assistant: {
    outline:
      'M9.9 4.6C10.8 9.3 12.8 11.5 17.2 12.8 12.8 14 10.8 16.4 9.9 21 8.9 16.4 7 14 2.7 12.8 7 11.5 8.9 9.3 9.9 4.6Z',
    solid: 'M18.1 2 19.3 5.2 22 6.3 19.3 7.6 18.1 10.6 16.9 7.6 14.2 6.3 16.9 5.2Z',
  },
  globe: {
    outline: seal,
    detail: 'M12 3C6.8 7.3 6.8 16.7 12 21 17.2 16.7 17.2 7.3 12 3ZM3.2 12H20.8',
  },
  preview: {
    outline: 'M4.8 4.6H19.2L21 6.4V17.6L19.2 19.4H4.8L3 17.6V6.4Z',
    solid: 'M9.4 7.9 16.3 12 9.4 16.1Z',
  },
  server: {
    outline: 'M5.4 3.4H18.6L20.5 5.3V18.7L18.6 20.6H5.4L3.5 18.7V5.3ZM3.8 12H20.2',
    solid: dot(7.6, 7.8, 1.2) + dot(7.6, 16.3, 1.2),
    detail: 'M13.7 7.8H16.8M13.7 16.3H16.8',
  },
  bell: {
    outline:
      'M4 16.8C6.2 14.4 6.1 12.3 6.4 9.3 6.7 5.9 9 4.3 12 4.3S17.3 5.9 17.6 9.3C17.9 12.3 17.8 14.4 20 16.8ZM9.5 19.3Q12 22.5 14.5 19.3',
    detail: 'M12 2.4V4',
  },
  success: { outline: seal, detail: 'M7.4 12.1 10.4 15.3 16.9 8.5' },
  warning: {
    outline: 'M11 3.8Q12 2.1 13 3.8L21.1 18.5Q21.9 20.1 20.1 20.1H3.9Q2.1 20.1 2.9 18.5Z',
    detail: 'M12 8.7V12.5',
    solid: dot(12, 16.1, 1.1),
  },
  error: { outline: seal, detail: 'M8.9 8.9 15.1 15.1M15.1 8.9 8.9 15.1' },
  info: { outline: seal, detail: 'M10.5 11.1H12.3V16.7M10.5 16.7H14.5', solid: dot(12, 7.1, 1.15) },
  pin: { outline: 'M8.9 15.1 3.2 20.8', solid: pinHead },
  'pin-outline': { outline: pinHead + 'M8.9 15.1 3.2 20.8' },
  archive: { outline: archiveBox, detail: 'M9.3 12.4H14.7' },
  'archive-restore': { outline: archiveBox, detail: 'M12 17V11.8M9.3 14.2 12 11.5 14.7 14.2' },
  'prompt-template': {
    outline: 'M13.5 19.8H4V3.7H18.6V9.8M15.9 14.8H21.5M18.7 12V17.6',
    detail: 'M7.5 7.8H14.4M7.5 11.6H12.1',
  },
  attachment: {
    outline:
      'M19.9 10.9 11.7 19.1C6.6 24.2-.1 17.5 5 12.4L13.8 3.6C17.2.2 21.9 4.9 18.5 8.3L9.6 17.2C8 18.8 5.8 16.6 7.4 15L15.4 7',
  },
  contrast: { outline: seal, solid: 'M12 3V21C17.3 21 21 17.2 21 12S17.3 3 12 3Z' },
  streaming: { outline: '', solid: dot(4.1, 12, 1.8) + dot(12, 12, 1.8) + dot(19.9, 12, 1.8) },
} satisfies Record<string, ControlGlyph>;

const star = 'M12 2.9 14.6 8.8 21 9.8 16.2 14.4 17.2 21 12 17.9 6.8 21 7.8 14.4 3 9.8 9.4 8.8Z';

/** Monochrome companions for the original illustrated controls in Plain dark. */
export const plainGlyphs = {
  ...additionalGlyphs,
  'image-studio': {
    outline: 'M4 4.7H20V16H4ZM3 16.6H21M8.7 17.3 6 21.6M15.3 17.3 18 21.6M11.9 2.2V4.5',
    solid: 'M5 14.9 9.2 9.4 12.8 13.5 15.3 11.7 19 14.9Z' + dot(15.5, 8.2, 1.4),
  },
  knowledge: {
    outline:
      'M3.9 7.3 9.2 2.9 21 4.7 16.7 9.4ZM3.9 7.3V11.6L16.7 13.7 21 9.4V4.7M16.7 9.5V13.3M3.6 12.3 2.5 13.4V18.1L15.7 20.4 21.1 16.2V12.8M2.7 13.5 15.6 15.6 20.9 11.6M15.7 15.7V20',
    solid: 'M7.1 8.3 9.7 8.7V15L8.5 13.8 7.1 14.7Z',
  },
  check: { outline: 'M3.6 12.3 9.2 17.6 20.5 6.4' },
  'chevron-left': { outline: 'M15.9 4.4 8.3 12 15.9 19.6' },
  'chevron-right': { outline: 'M8.1 4.4 15.7 12 8.1 19.6' },
  close: { outline: 'M5.2 5.2 18.8 18.8M18.8 5.2 5.2 18.8' },
  conversations: {
    outline:
      'M5.8 4.1H18.2Q21 4.1 21 7V14.1Q21 17 18.2 17H10L4.5 20.5V16.7Q3 16.1 3 14V7Q3 4.1 5.8 4.1Z',
    detail: 'M7 8.6H16.9M7 12.2H13.3',
  },
  copy: { outline: 'M8.4 7.6H18.9L20.2 8.9V20.4H8.4ZM4 16.1V3.5H15.9' },
  download: { outline: 'M12 2.8V14.6M7.3 10.4 12 15.1 16.7 10.4M3.8 15.4V20.5H20.2V15.4' },
  edit: {
    outline: 'M4 15.6 15.8 3.8Q16.7 2.9 17.6 3.8L20.2 6.4Q21.1 7.3 20.2 8.2L8.5 19.9 3 21Z',
    detail: 'M13.9 5.9 18.1 10.1',
  },
  export: { outline: 'M11 3.3H4.4V20.7H16V16.5M10.2 11.5H21M17.3 7.6 21.3 11.5 17.3 15.4' },
  favorite: { outline: star, solid: star },
  'favorite-outline': { outline: star },
  folder: {
    outline:
      'M3 6Q3 4.5 4.5 4.5H9.3L11.8 7.1H19.6Q21 7.1 21 8.6V17.8Q21 19.4 19.4 19.4H4.6Q3 19.4 3 17.8ZM3.4 9.9H20.5',
  },
  models: {
    outline:
      'M6.3 5.6H17.7L18.6 6.5V17.5L17.7 18.4H6.3L5.4 17.5V6.5ZM9 2.5V5M15 2.5V5M9 19V21.5M15 19V21.5M2.4 9H5M19 9H21.6M2.4 15H5M19 15H21.6',
    solid: 'M12 8.4 15.6 12 12 15.6 8.4 12Z',
  },
  moon: { outline: 'M18.7 16A8.9 8.9 0 0 1 8.1 3.8a9 9 0 1 0 12 11.8Z' },
  'new-chat': {
    outline: 'M3 20.8 4.1 15.2 15.6 3.7 20.2 8.3 8.9 19.6ZM12.7 6.6 17.3 11.2',
    detail: 'M13.4 20.4H21',
  },
  pause: { outline: '', solid: 'M5.6 4H9.7V20H5.6ZM14.3 4H18.4V20H14.3Z' },
  play: { outline: 'M6.2 3.6 20 12 6.2 20.4Z' },
  plus: { outline: 'M12 3.8V20.2M3.8 12H20.2' },
  regenerate: { outline: 'M19.8 9.4A8.2 8.2 0 1 0 18.7 17.5M20.2 3.9V9.8H14.3' },
  search: { outline: 'M17.1 10.4A6.8 6.8 0 1 1 3.5 10.4a6.8 6.8 0 0 1 13.6 0ZM15.4 15.5 21 21' },
  send: { outline: 'M3 3.8 21 11.9 3 20.2 6.6 12Z', detail: 'M6.8 12H15.1' },
  settings: {
    outline:
      'M10 3H14L14.8 5.7 17.1 6.8 19.9 6.3 21.4 9.6 19.4 11.6 19.2 14.1 20.6 16.4 18 19.1 15.3 18.4 13.8 21H10.2L8.7 18.4 6 19.1 3.4 16.4 4.8 14.1 4.6 11.6 2.6 9.6 4.1 6.3 6.9 6.8 9.2 5.7Z',
    detail: 'M15.2 12a3.2 3.2 0 1 1-6.4 0 3.2 3.2 0 0 1 6.4 0Z',
  },
  'sidebar-toggle': {
    outline: 'M4.8 4.5H19.2L21 6.2V17.8L19.2 19.5H4.8L3 17.8V6.2ZM9 5V19',
    detail: 'M5.6 8.3H6.5',
  },
  stop: { outline: '', solid: 'M6 4.7H18L19.3 6V18L18 19.3H6L4.7 18V6Z' },
  sun: {
    outline:
      'M16.4 12a4.4 4.4 0 1 1-8.8 0 4.4 4.4 0 0 1 8.8 0ZM12 2V4.4M12 19.6V22M2 12H4.4M19.6 12H22M5 5 6.7 6.7M17.3 17.3 19 19M5 19 6.7 17.3M17.3 6.7 19 5',
  },
  trash: {
    outline: 'M3.3 6.9H20.7M9 6.7V3.6H15V6.7M5.6 7.3 6.7 20.5H17.3L18.4 7.3',
    detail: 'M10 10.8V17M14 10.8V17',
  },
  voice: { outline: 'M3.2 10.5V13.5M7.6 7V17M12 3V21M16.4 6V18M20.8 10V14' },
} satisfies Record<string, ControlGlyph>;
