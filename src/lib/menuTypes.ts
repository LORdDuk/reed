import type { DocumentFormat, FavoriteEntry, RecentEntry, WorkspaceNode, WorkspaceSnapshot } from './types';

export type ContextMenuItem =
  | {
      type: 'action';
      id: string;
      label: string;
      shortcut?: string;
      danger?: boolean;
      disabled?: boolean;
      onSelect: () => void;
    }
  | {
      type: 'separator';
      id: string;
    };

export type SidebarContextTarget =
  | { kind: 'workspace-folder'; workspace: WorkspaceSnapshot; collapsed: boolean }
  | { kind: 'workspace-file'; workspace: WorkspaceSnapshot; name: string; format?: DocumentFormat }
  | { kind: 'sub-dir'; node: WorkspaceNode; collapsed: boolean }
  | { kind: 'folder-file'; node: WorkspaceNode; workspace: WorkspaceSnapshot }
  | { kind: 'favorite'; entry: FavoriteEntry }
  | { kind: 'recent'; entry: RecentEntry }
  | { kind: 'empty' };
