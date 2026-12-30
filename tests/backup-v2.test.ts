import { describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import {
  applySyncBackupSelection, cancelSyncBackupPreview, exportSyncBackup, exportSyncBackupV2,
  importSyncBackup, previewSyncBackup,
} from '../src/lib/api';
import type { BackupSelection } from '../src/lib/types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

describe('portable backup commands', () => {
  it('keeps the existing v1 commands independent of the v2 picker', async () => {
    await exportSyncBackup();
    await importSyncBackup();
    expect(invoke).toHaveBeenCalledWith('export_sync_backup');
    expect(invoke).toHaveBeenCalledWith('import_sync_backup');
  });

  it('passes the selected sections, preview token and row indices without file paths', async () => {
    const selection: BackupSelection = {
      token: 71, sections: ['positions', 'bookTags'],
      documents: [{ index: 2, target: 3, decision: 'keepLocal' }],
    };
    await exportSyncBackupV2(selection.sections);
    await previewSyncBackup();
    await applySyncBackupSelection(selection);
    await cancelSyncBackupPreview(72);
    expect(invoke).toHaveBeenCalledWith('export_sync_backup_v2', { sections: selection.sections });
    expect(invoke).toHaveBeenCalledWith('preview_sync_backup');
    expect(invoke).toHaveBeenCalledWith('apply_sync_backup_selection', { selection });
    expect(invoke).toHaveBeenCalledWith('cancel_sync_backup_preview', { token: 72 });
  });
});
