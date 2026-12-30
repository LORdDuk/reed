import { tick } from 'svelte';
import { applySyncBackupSelection, exportSyncBackupV2 } from '../api';
import type { NavigationHistory } from '../navigationHistory';
import { sameDocumentPath } from '../pathKey';
import type { createPositionSync } from './positionSync.svelte';
import type {
  ReadingStats, BackupImportSummary, BackupPreview, BackupPreviewRow, BackupSection, BackupSelection,
} from '../types';

export const sectionLabels: Record<BackupSection, string> = {
  preferences: '主题与排版',
  annotations: '批注',
  bookmarks: '书签',
  bookTags: '标签',
  bookMetadata: '自定义书目',
  favorites: '收藏',
  positions: '阅读进度',
  readingStats: '阅读统计',
};
export const allSections = Object.keys(sectionLabels) as BackupSection[];
export const matchLabels: Record<BackupPreviewRow['kind'], string> = {
  exact: '完全匹配',
  revised: '版本待核对',
  relocated: '位置已变',
  ambiguous: '多个匹配',
  unknown: '未找到原书',
};

export type Choice = 'skip' | 'keepLocal' | 'useBackup';
export type Choices = Partial<Record<number, Choice>>;
export type Remapped = Partial<Record<number, BackupPreviewRow>>;

export function bookName(path: string) {
  return path.split(/[\\/]/).pop() || path;
}

/** Evaluate only enabled sections. A manual mapping never inherits automatic consent. */
export function planRestore(
  preview: BackupPreview, sections: BackupSection[], choices: Choices, remapped: Remapped,
) {
  const enabled = new Set(sections);
  const documents: BackupSelection['documents'] = [];
  const totals = { added: 0, merged: 0, conflicting: 0, skipped: 0 };
  const used = new Set<number>();
  let duplicate = false;
  let statsRows = 0;
  let skippedStats = 0;
  const rows = preview.documents.map((original) => {
    const { index } = original;
    const row = remapped[index] ?? original;
    const manual = row.target !== original.target;
    const parts = row.parts.filter((key) => enabled.has(key));
    const conflicts = row.target === null ? [] : row.conflicts.filter((key) => enabled.has(key));
    const canReplace = conflicts.some((key) => key !== 'annotations');
    const blocked = !!row.issue && parts.includes('annotations');
    const eligible = row.target !== null && parts.length > 0 && !blocked;
    const automatic = !manual && row.kind === 'exact' && !row.issue && !conflicts.length;
    const choice = choices[index] ?? (automatic ? 'automatic' : 'skip');
    const selected = eligible && choice !== 'skip';
    if (parts.includes('readingStats')) {
      statsRows++;
      if (!selected) skippedStats++;
    }
    if (selected && row.target !== null) {
      if (used.has(row.target)) duplicate = true;
      used.add(row.target);
      documents.push({
        index, target: row.target,
        decision: choice === 'useBackup' && !canReplace ? 'keepLocal' : choice,
      });
      if (conflicts.length) totals.conflicting++;
      else if (row.existingParts.some((key) => enabled.has(key))) totals.merged++;
      else totals.added++;
    } else {
      totals.skipped++;
    }
    const needsReview = parts.length > 0 && (!eligible || !automatic);
    return { row, parts, conflicts, canReplace, blocked, eligible, manual, selected, choice, needsReview };
  });
  // A stats-only backup may have daily totals without any per-book records.
  const global = enabled.has('preferences') || (enabled.has('readingStats') && statsRows === 0);
  const globals: string[] = [];
  if (enabled.has('preferences')) globals.push(sectionLabels.preferences);
  if (enabled.has('readingStats') && skippedStats === 0) globals.push(sectionLabels.readingStats);
  const selection: BackupSelection = { token: preview.token, sections, documents };
  return {
    rows, selection, totals, used, duplicate, globals, partialStats: skippedStats > 0,
    canApply: !duplicate && (documents.length > 0 || global),
  };
}

export function restoreSummary(result: BackupImportSummary, globals: string[]) {
  const parts: string[] = [];
  if (globals.length) parts.push('已恢复' + globals.join('和'));
  if (result.restoredDocuments) parts.push(`恢复 ${result.restoredDocuments} 本`);
  const added = result.mergedAnnotations - result.conflictCopies;
  if (added) parts.push(`新增 ${added} 条批注`);
  if (result.conflictCopies) parts.push(`保留 ${result.conflictCopies} 条冲突副本`);
  if (result.skippedAnnotations) parts.push(`跳过 ${result.skippedAnnotations} 条重复或无效批注`);
  if (result.unmatchedDocuments) parts.push(`跳过 ${result.unmatchedDocuments} 本`);
  return parts.join('，') + '。';
}

export async function exportBackup(sections: BackupSection[], failure: string | null) {
  const result = await exportSyncBackupV2([...sections]);
  if (!result) return '';
  let receipt = `已导出 ${sections.length} 项数据，涉及 ${result.documentCount} 本书、${result.annotationCount} 条批注。`;
  if (failure && sections.includes('positions')) {
    receipt += '仅包含上次成功保存的进度。' + failure;
  }
  if (result.unavailableFolders && sections.includes('annotations')) {
    receipt += `${result.unavailableFolders} 个文件夹离线，其中的便携批注未包含在内，请重新连接后再导出。`;
  }
  return receipt;
}

export async function importBackup(selection: BackupSelection, globals: string[]) {
  const result = await applySyncBackupSelection(selection);
  return { result, receipt: restoreSummary(result, globals) };
}

interface RestoreHost {
  positions: Pick<ReturnType<typeof createPositionSync>, 'restore'>;
  history: Pick<NavigationHistory, 'removePath'>;
  clearFinished(paths: string[]): void;
  syncHistory(): void;
  readonly path: string | null | undefined;
  readonly inLibrary: boolean;
  reloadRecords(): void;
  discardPage(): void;
  reopen(path: string): Promise<boolean>;
  showLibrary(): void;
}

/** Apply the committed snapshot before letting an old chapter produce any more writes. */
export async function refreshChangedReader(
  changed: string[],
  progress: Record<string, number> | undefined,
  host: RestoreHost,
  stats?: ReadingStats,
) {
  host.positions.restore(changed, progress, stats);
  for (const path of changed) host.history.removePath(path);
  host.clearFinished(changed);
  host.syncHistory();
  const path = host.path;
  if (!path || !changed.some((p) => sameDocumentPath(p, path))) {
    host.reloadRecords();
    return;
  }
  host.discardPage();
  await tick();
  if (!host.inLibrary && !(await host.reopen(path))) host.showLibrary();
}
