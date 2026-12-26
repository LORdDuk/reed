import { describe, expect, it } from 'vitest';
import {
  getFormatBadge,
  getFormatBadgeLabel,
  isLogFileName,
  isSupportedDocumentPath,
} from '../src/lib/formats';

describe('formats helpers', () => {
  it('distinguishes MD/MDX, TXT/LOG, CSV/TSV, HTML, EPUB, and PDF badges', () => {
    expect(getFormatBadge('markdown', 'guide.md')).toEqual({ label: 'MD', tone: 'is-md' });
    expect(getFormatBadge('markdown', 'post.MDX')).toEqual({ label: 'MDX', tone: 'is-md' });
    expect(getFormatBadge('plain-text', 'story.txt')).toEqual({ label: 'TXT', tone: 'is-txt' });
    expect(getFormatBadge('plain-text', 'server.LOG')).toEqual({ label: 'LOG', tone: 'is-log' });
    expect(getFormatBadge('tabular', 'sales.csv')).toEqual({ label: 'CSV', tone: 'is-tabular' });
    expect(getFormatBadge('tabular', 'data.TSV')).toEqual({ label: 'TSV', tone: 'is-tabular' });
    expect(getFormatBadge('html', 'article.htm')).toEqual({ label: 'HTML', tone: 'is-html' });
    expect(getFormatBadge('docx', 'spec.DOCX')).toEqual({ label: 'DOCX', tone: 'is-docx' });
    expect(getFormatBadge('xlsx', 'report.XLSX')).toEqual({ label: 'XLSX', tone: 'is-xlsx' });
    expect(getFormatBadge('pptx', 'deck.PPTX')).toEqual({ label: 'PPTX', tone: 'is-pptx' });
    expect(getFormatBadge('epub', 'book.epub')).toEqual({ label: 'EPUB', tone: 'is-epub' });
    expect(getFormatBadge('mobi', 'novel.mobi')).toEqual({ label: 'MOBI', tone: 'is-mobi' });
    expect(getFormatBadge('mobi', 'novel.AZW3')).toEqual({ label: 'AZW3', tone: 'is-mobi' });
    expect(getFormatBadge('pdf', 'paper.pdf')).toEqual({ label: 'PDF', tone: 'is-pdf' });
    expect(getFormatBadge('cbz', 'manga.cbz')).toEqual({ label: 'CBZ', tone: 'is-cbz' });
    expect(getFormatBadge(null, 'unknown.bin')).toBeNull();
  });

  it('detects log file names and formats labels safely', () => {
    expect(isLogFileName('app.log')).toBe(true);
    expect(isLogFileName('APP.LOG')).toBe(true);
    expect(isLogFileName('notes.txt')).toBe(false);
    expect(isLogFileName(null)).toBe(false);
    expect(getFormatBadgeLabel('tabular', 'items.tsv')).toBe('TSV');
    expect(getFormatBadgeLabel('html')).toBe('HTML');
  });

  it('recognizes all supported document extensions for relative links', () => {
    for (const p of [
      './guide.md',
      'post.MDX',
      'notes.txt',
      'logs/app.log',
      'data.csv',
      'data.TSV',
      'page.html',
      'page.HTM',
      'spec.docx',
      'spec.DOCX',
      'report.xlsx',
      'report.XLSX',
      'deck.pptx',
      'deck.PPTX',
      'book.epub',
      'novel.mobi',
      'novel.AZW3',
      'paper.pdf',
      'manga.cbz',
      'vol1/ch1.CBZ',
    ]) {
      expect(isSupportedDocumentPath(p)).toBe(true);
    }
    for (const p of ['./run.exe', 'script.js', 'photo.png', 'noext', '']) {
      expect(isSupportedDocumentPath(p)).toBe(false);
    }
  });
});
