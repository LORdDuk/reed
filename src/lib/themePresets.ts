import type { CustomThemeColors, PaperPreset } from './types';

export interface PaperThemePresetOption {
  id: PaperPreset;
  label: string;
  swatchBg: string;
  swatchPaper: string;
  swatchAccent: string;
}

export const DEFAULT_CUSTOM_THEME_COLORS: Required<CustomThemeColors> = {
  bgApp: '#EAE5DA',
  bgPaper: '#FCFBF7',
  textPrimary: '#24221D',
  textAccent: '#233E38',
};

export const PAPER_THEME_PRESETS: PaperThemePresetOption[] = [
  {
    id: 'default',
    label: '默认',
    swatchBg: '#EAE5DA',
    swatchPaper: '#FCFBF7',
    swatchAccent: '#233E38',
  },
  {
    id: 'xuanzhi',
    label: '宣纸',
    swatchBg: '#E6DFD0',
    swatchPaper: '#F8F4EA',
    swatchAccent: '#7C4F28',
  },
  {
    id: 'eyecare',
    label: '墨绿护眼',
    swatchBg: '#D4E0D3',
    swatchPaper: '#EBF2E8',
    swatchAccent: '#2F6A4A',
  },
  {
    id: 'parchment',
    label: '羊皮纸',
    swatchBg: '#DCCAA4',
    swatchPaper: '#F3E8CE',
    swatchAccent: '#8C4B1F',
  },
  {
    id: 'oled',
    label: '夜间纯黑',
    swatchBg: '#000000',
    swatchPaper: '#0A0B0D',
    swatchAccent: '#7DA8DC',
  },
  {
    id: 'custom',
    label: '自定义',
    swatchBg: '#EAE5DA',
    swatchPaper: '#FCFBF7',
    swatchAccent: '#233E38',
  },
];

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

const CUSTOM_CSS_VARS = [
  '--bg-app',
  '--bg-sidebar',
  '--bg-paper',
  '--bg-panel',
  '--text-primary',
  '--text-accent',
] as const;

export function sanitizeHexColor(raw: string | null | undefined): string | null {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!HEX_COLOR_RE.test(trimmed)) return null;
  return trimmed.toLowerCase();
}

export function applyPaperTheme(
  root: HTMLElement,
  preset?: PaperPreset | null,
  custom?: CustomThemeColors | null,
): void {
  const effective: PaperPreset =
    preset && PAPER_THEME_PRESETS.some((p) => p.id === preset) ? preset : 'default';

  if (effective === 'default') {
    root.removeAttribute('data-paper-preset');
  } else {
    root.setAttribute('data-paper-preset', effective);
  }

  for (const name of CUSTOM_CSS_VARS) {
    root.style.removeProperty(name);
  }

  if (effective !== 'custom') return;

  const bgApp = sanitizeHexColor(custom?.bgApp);
  const bgPaper = sanitizeHexColor(custom?.bgPaper);
  const textPrimary = sanitizeHexColor(custom?.textPrimary);
  const textAccent = sanitizeHexColor(custom?.textAccent);

  if (bgApp) {
    root.style.setProperty('--bg-app', bgApp);
    root.style.setProperty('--bg-sidebar', bgApp);
  }
  if (bgPaper) {
    root.style.setProperty('--bg-paper', bgPaper);
    root.style.setProperty('--bg-panel', bgPaper);
  }
  if (textPrimary) {
    root.style.setProperty('--text-primary', textPrimary);
  }
  if (textAccent) {
    root.style.setProperty('--text-accent', textAccent);
  }
}
