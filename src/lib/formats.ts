import type { DocumentFormat } from './types';

export interface FormatBadgeInfo {
  label: string;
  tone:
    | 'is-md'
    | 'is-txt'
    | 'is-log'
    | 'is-tabular'
    | 'is-html'
    | 'is-docx'
    | 'is-xlsx'
    | 'is-pptx'
    | 'is-epub'
    | 'is-mobi'
    | 'is-pdf'
    | 'is-cbz';
}

export const SUPPORTED_DOCUMENT_EXTENSIONS = [
  'md',
  'markdown',
  'mdown',
  'mkd',
  'mdx',
  'txt',
  'log',
  'csv',
  'tsv',
  'html',
  'htm',
  'docx',
  'xlsx',
  'pptx',
  'epub',
  'mobi',
  'azw3',
  'pdf',
  'cbz',
] as const;

const SUPPORTED_EXT_SET = new Set<string>(SUPPORTED_DOCUMENT_EXTENSIONS);

function getExtension(fileName?: string | null): string {
  if (!fileName) return '';
  const dot = fileName.lastIndexOf('.');
  if (dot < 0 || dot === fileName.length - 1) return '';
  return fileName.slice(dot + 1).toLowerCase();
}

export function isSupportedDocumentPath(pathPart?: string | null): boolean {
  if (!pathPart) return false;
  const base = pathPart.split(/[\\/]/).pop() ?? '';
  return SUPPORTED_EXT_SET.has(getExtension(base));
}

export function isLogFileName(fileName?: string | null): boolean {
  return getExtension(fileName) === 'log';
}

export function getFormatBadge(
  format: DocumentFormat | null | undefined,
  fileName?: string | null,
): FormatBadgeInfo | null {
  if (!format) return null;
  const ext = getExtension(fileName);
  switch (format) {
    case 'markdown':
      return { label: ext === 'mdx' ? 'MDX' : 'MD', tone: 'is-md' };
    case 'plain-text':
      return ext === 'log' ? { label: 'LOG', tone: 'is-log' } : { label: 'TXT', tone: 'is-txt' };
    case 'tabular':
      return { label: ext === 'tsv' ? 'TSV' : 'CSV', tone: 'is-tabular' };
    case 'html':
      return { label: 'HTML', tone: 'is-html' };
    case 'docx':
      return { label: 'DOCX', tone: 'is-docx' };
    case 'xlsx':
      return { label: 'XLSX', tone: 'is-xlsx' };
    case 'pptx':
      return { label: 'PPTX', tone: 'is-pptx' };
    case 'epub':
      return { label: 'EPUB', tone: 'is-epub' };
    case 'mobi':
      return { label: ext === 'azw3' ? 'AZW3' : 'MOBI', tone: 'is-mobi' };
    case 'pdf':
      return { label: 'PDF', tone: 'is-pdf' };
    case 'cbz':
      return { label: 'CBZ', tone: 'is-cbz' };
  }
}

export function getFormatBadgeLabel(
  format: DocumentFormat | null | undefined,
  fileName?: string | null,
): string | null {
  return getFormatBadge(format, fileName)?.label ?? null;
}
