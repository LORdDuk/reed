import type { HLJSApi, LanguageFn } from 'highlight.js';

type LanguageModule = { default: LanguageFn };

const LANGUAGE_ALIASES: Record<string, string> = {
  rust: 'rust',
  rs: 'rust',
  typescript: 'typescript',
  ts: 'typescript',
  javascript: 'javascript',
  js: 'javascript',
  python: 'python',
  py: 'python',
  bash: 'bash',
  sh: 'bash',
  shell: 'bash',
  powershell: 'powershell',
  ps1: 'powershell',
  json: 'json',
  yaml: 'yaml',
  yml: 'yaml',
  ini: 'ini',
  toml: 'ini',
  xml: 'xml',
  html: 'xml',
  svg: 'xml',
  css: 'css',
  scss: 'scss',
  sql: 'sql',
  c: 'c',
  cpp: 'cpp',
  csharp: 'csharp',
  cs: 'csharp',
  go: 'go',
  java: 'java',
  kotlin: 'kotlin',
  swift: 'swift',
  markdown: 'markdown',
  md: 'markdown',
  diff: 'diff',
  dockerfile: 'dockerfile',
  makefile: 'makefile',
  latex: 'latex',
  tex: 'latex',
  plaintext: 'plaintext',
  txt: 'plaintext',
};

const CANONICAL_ALIAS_LIST: Record<string, readonly string[]> = {
  rust: ['rust', 'rs'],
  typescript: ['typescript', 'ts'],
  javascript: ['javascript', 'js'],
  python: ['python', 'py'],
  bash: ['bash', 'sh', 'shell'],
  powershell: ['powershell', 'ps1'],
  json: ['json'],
  yaml: ['yaml', 'yml'],
  ini: ['ini', 'toml'],
  xml: ['xml', 'html', 'svg'],
  css: ['css'],
  scss: ['scss'],
  sql: ['sql'],
  c: ['c'],
  cpp: ['cpp'],
  csharp: ['csharp', 'cs'],
  go: ['go'],
  java: ['java'],
  kotlin: ['kotlin'],
  swift: ['swift'],
  markdown: ['markdown', 'md'],
  diff: ['diff'],
  dockerfile: ['dockerfile'],
  makefile: ['makefile'],
  latex: ['latex', 'tex'],
  plaintext: ['plaintext', 'txt'],
};

const LANGUAGE_LOADERS: Record<string, () => Promise<LanguageModule>> = {
  rust: () => import('highlight.js/lib/languages/rust'),
  typescript: () => import('highlight.js/lib/languages/typescript'),
  javascript: () => import('highlight.js/lib/languages/javascript'),
  python: () => import('highlight.js/lib/languages/python'),
  bash: () => import('highlight.js/lib/languages/bash'),
  powershell: () => import('highlight.js/lib/languages/powershell'),
  json: () => import('highlight.js/lib/languages/json'),
  yaml: () => import('highlight.js/lib/languages/yaml'),
  ini: () => import('highlight.js/lib/languages/ini'),
  xml: () => import('highlight.js/lib/languages/xml'),
  css: () => import('highlight.js/lib/languages/css'),
  scss: () => import('highlight.js/lib/languages/scss'),
  sql: () => import('highlight.js/lib/languages/sql'),
  c: () => import('highlight.js/lib/languages/c'),
  cpp: () => import('highlight.js/lib/languages/cpp'),
  csharp: () => import('highlight.js/lib/languages/csharp'),
  go: () => import('highlight.js/lib/languages/go'),
  java: () => import('highlight.js/lib/languages/java'),
  kotlin: () => import('highlight.js/lib/languages/kotlin'),
  swift: () => import('highlight.js/lib/languages/swift'),
  markdown: () => import('highlight.js/lib/languages/markdown'),
  diff: () => import('highlight.js/lib/languages/diff'),
  dockerfile: () => import('highlight.js/lib/languages/dockerfile'),
  makefile: () => import('highlight.js/lib/languages/makefile'),
  latex: () => import('highlight.js/lib/languages/latex'),
  plaintext: () => import('highlight.js/lib/languages/plaintext'),
};

let corePromise: Promise<HLJSApi> | null = null;
const languagePromises = new Map<string, Promise<void>>();

function loadHljsCore(): Promise<HLJSApi> {
  if (!corePromise) {
    corePromise = import('highlight.js/lib/core')
      .then((mod) => mod.default)
      .catch((err) => {
        corePromise = null;
        throw err;
      });
  }
  return corePromise;
}

function ensureLanguageRegistered(hljs: HLJSApi, canonicalLang: string): Promise<void> {
  const existing = languagePromises.get(canonicalLang);
  if (existing) {
    return existing;
  }

  const loader = LANGUAGE_LOADERS[canonicalLang];
  if (!loader) {
    return Promise.resolve();
  }

  const pending = loader()
    .then((mod) => {
      const aliases = CANONICAL_ALIAS_LIST[canonicalLang] ?? [canonicalLang];
      for (const name of aliases) {
        if (!hljs.getLanguage(name)) {
          hljs.registerLanguage(name, mod.default);
        }
      }
    })
    .catch((err) => {
      languagePromises.delete(canonicalLang);
      throw err;
    });

  languagePromises.set(canonicalLang, pending);
  return pending;
}

export function resolveCanonicalLanguage(rawLang: string): string | null {
  const normalized = rawLang.trim().toLowerCase();
  if (!normalized) return null;
  return LANGUAGE_ALIASES[normalized] ?? null;
}

export async function loadHighlightJsForLanguages(langs: Iterable<string>): Promise<HLJSApi> {
  const hljs = await loadHljsCore();
  const canonicalTargets = new Set<string>();
  for (const lang of langs) {
    const canonical = resolveCanonicalLanguage(lang);
    if (canonical && LANGUAGE_LOADERS[canonical]) {
      canonicalTargets.add(canonical);
    }
  }
  await Promise.all(
    Array.from(canonicalTargets, (canonical) => ensureLanguageRegistered(hljs, canonical)),
  );
  return hljs;
}
