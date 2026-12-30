import type { WorkspaceSearchResponse } from './types';

export function searchLimitNotes(response: WorkspaceSearchResponse): string {
  const reasons = response.truncationReasons ?? [];
  const notes: string[] = [];
  if (reasons.includes('fileLimit')) notes.push('已达到扫描文件数上限');
  if (reasons.includes('byteLimit')) notes.push('已达到本次读取量上限');
  if (reasons.includes('hitLimit')) notes.push('已达到结果上限');
  if (response.truncated && !notes.length) notes.push('本次检索结果不完整');
  if (response.skippedPdfFiles) notes.push(`跳过 ${response.skippedPdfFiles} 个无法提取文本的 PDF`);
  if (response.skippedLargeFiles) notes.push(`跳过 ${response.skippedLargeFiles} 个过大文件`);
  if (response.skippedUnreadableFiles) notes.push(`跳过 ${response.skippedUnreadableFiles} 个读取或解析失败的文件`);
  if (response.skippedUnsupportedFiles) notes.push(`跳过 ${response.skippedUnsupportedFiles} 个不支持正文检索的文件`);
  if (response.partialEpubs?.length) notes.push('部分 EPUB 正文未完整检索');
  if (response.partialRoots?.length) notes.push(`${response.partialRoots.length} 个目录扫描不全`);
  if (response.offlineRoots?.length) notes.push(`${response.offlineRoots.length} 项离线`);
  return notes.join(' · ');
}
