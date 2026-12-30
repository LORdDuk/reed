import type { ContextMenuItem, SidebarContextTarget } from '../menuTypes';
import type { LibraryBookItem } from '../types';
import { sameDocumentPath as samePathCI } from '../pathKey';

interface ShelfActions {
  showMenu: (event: MouseEvent, items: ContextMenuItem[]) => void;
  selectFolder: (path: string) => void;
  toggleFolder: (path: string) => void;
  activePath: () => string | null | undefined;
  isFavorite: (path: string) => boolean;
  hasFavorites: () => boolean;
  hasWorkspaces: () => boolean;
  hasRecent: () => boolean;
  hasSamples: () => boolean;
  isGuidePath: (path: string) => boolean;
  isBookPathInShelf: (path: string) => boolean;
  handleOpenBookFromLibrary: (item: LibraryBookItem) => void;
  handleOpenExternalEditor: (path: string) => void;
  handleToggleFavorite: (path: string, title?: string) => void;
  handleOpenTagEditor: (item: LibraryBookItem) => void;
  handleOpenMetaEditor: (item: LibraryBookItem) => void;
  handleAddToShelf: (path: string) => void;
  handleResetReadingProgress: (path: string) => void;
  handleRevealInExplorer: (path: string, directory: boolean) => void;
  handleCopyText: (text: string, message: string) => void;
  handleOpenRename: (path: string, name: string) => void;
  handleRemoveRecent: (path: string, noteInFolder?: boolean) => void;
  handleCloseWorkspaceRoot: (path: string) => void;
  handleRemoveLibraryItem: (path: string) => void;
  handleClearRecentFiles: () => void;
  handleTrashFile: (path: string) => void;
  handleRefreshAllWorkspaces: () => void;
  handleOpenFile: () => void;
  handleOpenFolder: () => void;
  handleOpenSamples: () => void;
  handlePruneMissingRecent: () => void;
  handleClearLibrary: () => void;
  handleSelectFile: (path: string) => void;
  handleOpenInSplit: (path: string) => void;
  handleOpenWorkspaceSearch: (query: string, folder: string) => void;
  handleSelectFavorite: (path: string) => void;
  handleSelectRecent: (path: string) => void;
}

// Accessors read current shelf state at menu-open time, never a mount-time snapshot.
export function createShelfMenus(actions: ShelfActions) {
  function handleLibraryBookContextMenu(
    event: MouseEvent,
    item: LibraryBookItem,
    inRecent: boolean,
    activeTab: 'all' | 'favorites' | 'recent' | 'folders' = 'all',
  ) {
    const inMountedFolder = item.source === 'workspace' && item.workspaceKind === 'folder';
    const inWorkspace = item.source === 'workspace';
    const isGuide = actions.isGuidePath(item.path);
    const inShelf = actions.isBookPathInShelf(item.path);
    const items: ContextMenuItem[] = [
      {
        type: 'action',
        id: 'lib-open',
        label: '打开阅读',
        onSelect: () => void actions.handleOpenBookFromLibrary(item),
      },
      {
        type: 'action',
        id: 'lib-open-external',
        label: '在外部编辑器中打开',
        onSelect: () => void actions.handleOpenExternalEditor(item.path),
      },
      {
        type: 'action',
        id: 'lib-toggle-fav',
        label: item.isFavorite ? '取消收藏' : '收藏书籍',
        onSelect: () => void actions.handleToggleFavorite(item.path, item.title),
      },
      {
        type: 'action',
        id: 'lib-manage-tags',
        label: '管理标签…',
        onSelect: () => actions.handleOpenTagEditor(item),
      },
      {
        type: 'action',
        id: 'lib-edit-meta',
        label: '编辑元信息…',
        onSelect: () => actions.handleOpenMetaEditor(item),
      },
    ];
    if (!inShelf && !isGuide) {
      items.push({
        type: 'action',
        id: 'lib-add-shelf',
        label: '加入书架',
        onSelect: () => void actions.handleAddToShelf(item.path),
      });
    }
    if (item.progress > 0) {
      items.push({
        type: 'action',
        id: 'lib-reset-progress',
        label: '重置阅读进度',
        onSelect: () => void actions.handleResetReadingProgress(item.path),
      });
    }
    items.push(
      { type: 'separator', id: 'lib-sep-file' },
      {
        type: 'action',
        id: 'lib-reveal',
        label: '在文件管理器中显示',
        onSelect: () => void actions.handleRevealInExplorer(item.path, false),
      },
      {
        type: 'action',
        id: 'lib-copy-path',
        label: '复制文件路径',
        onSelect: () => void actions.handleCopyText(item.path, '已复制文件路径'),
      },
    );
    if (inWorkspace && !isGuide) {
      items.push({
        type: 'action',
        id: 'lib-rename',
        label: '重命名…',
        onSelect: () => actions.handleOpenRename(item.path, item.fileName),
      });
    }
    items.push({ type: 'separator', id: 'lib-sep-remove' });
    if (inMountedFolder) {
      if (inRecent) {
        items.push({
          type: 'action',
          id: 'lib-remove-recent',
          label: '从浏览记录移出',
          onSelect: () => void actions.handleRemoveRecent(item.path, activeTab !== 'recent'),
        });
      }
      if (item.workspaceRoot) {
        items.push({
          type: 'action',
          id: 'lib-remove-folder',
          label: '移出所属文件夹',
          onSelect: () => void actions.handleCloseWorkspaceRoot(item.workspaceRoot!),
        });
      }
    } else {
      if (inShelf && item.workspaceKind === 'single-file') {
        items.push({
          type: 'action',
          id: 'lib-remove-item',
          label: '从书架移出',
          onSelect: () => void actions.handleRemoveLibraryItem(item.path),
        });
      }
      if (inRecent) {
        items.push({
          type: 'action',
          id: 'lib-remove-recent',
          label: '从浏览记录移出',
          onSelect: () => void actions.handleRemoveRecent(item.path, activeTab !== 'recent'),
        });
      }
    }
    if (activeTab === 'recent' && actions.hasRecent()) {
      items.push({
        type: 'action',
        id: 'lib-clear-recent',
        label: '清空浏览记录',
        danger: true,
        onSelect: () => void actions.handleClearRecentFiles(),
      });
    }
    if (inWorkspace && !isGuide) {
      items.push(
        { type: 'separator', id: 'lib-sep-danger' },
        {
          type: 'action',
          id: 'lib-trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void actions.handleTrashFile(item.path),
        },
      );
    }
    actions.showMenu(event, items);
  }

  function handleLibraryFolderContextMenu(
    event: MouseEvent,
    folder: { path: string; name: string },
  ) {
    const items: ContextMenuItem[] = [
      {
        type: 'action',
        id: 'lib-folder-enter',
        label: '进入文件夹',
        onSelect: () => {
          actions.selectFolder(folder.path);
        },
      },
      {
        type: 'action',
        id: 'lib-folder-refresh',
        label: '刷新文件夹',
        onSelect: () => void actions.handleRefreshAllWorkspaces(),
      },
      {
        type: 'action',
        id: 'lib-folder-reveal',
        label: '在文件管理器中打开',
        onSelect: () => void actions.handleRevealInExplorer(folder.path, true),
      },
      {
        type: 'action',
        id: 'lib-folder-copy-path',
        label: '复制文件夹路径',
        onSelect: () => void actions.handleCopyText(folder.path, '已复制文件夹路径'),
      },
      { type: 'separator', id: 'lib-folder-sep' },
      {
        type: 'action',
        id: 'lib-folder-remove',
        label: '从书架移出',
        onSelect: () => void actions.handleCloseWorkspaceRoot(folder.path),
      },
    ];
    actions.showMenu(event, items);
  }

  function handleLibraryBackgroundContextMenu(
    event: MouseEvent,
    ctx: {
      viewMode: 'grid' | 'list';
      toggleViewMode: () => void;
      isWelcomeScreen: boolean;
      activeTab: 'all' | 'favorites' | 'recent' | 'folders';
    },
  ) {
    const items: ContextMenuItem[] = [
      {
        type: 'action',
        id: 'lib-bg-open-file',
        label: '打开文件…',
        shortcut: 'Ctrl+O',
        onSelect: () => void actions.handleOpenFile(),
      },
      {
        type: 'action',
        id: 'lib-bg-open-folder',
        label: '打开文件夹…',
        shortcut: 'Ctrl+Shift+O',
        onSelect: () => void actions.handleOpenFolder(),
      },
    ];
    if (actions.hasSamples()) {
      items.push({
        type: 'action',
        id: 'lib-bg-open-guide',
        label: '打开使用指南',
        onSelect: () => void actions.handleOpenSamples(),
      });
    }
    if (actions.hasWorkspaces() || !ctx.isWelcomeScreen) {
      items.push({ type: 'separator', id: 'lib-bg-sep-view' });
      if (actions.hasWorkspaces()) {
        items.push({
          type: 'action',
          id: 'lib-bg-refresh',
          label: '刷新书架',
          onSelect: () => void actions.handleRefreshAllWorkspaces(),
        });
      }
      if (!ctx.isWelcomeScreen) {
        items.push({
          type: 'action',
          id: 'lib-bg-toggle-view',
          label: ctx.viewMode === 'grid' ? '切换为列表视图' : '切换为封面网格',
          onSelect: () => ctx.toggleViewMode(),
        });
      }
    }
    if (actions.hasRecent() || actions.hasWorkspaces() || actions.hasFavorites()) {
      items.push({ type: 'separator', id: 'lib-bg-sep-clean' });
      if (actions.hasRecent()) {
        items.push(
          {
            type: 'action',
            id: 'lib-bg-prune-recent',
            label: '清理失效记录',
            onSelect: () => void actions.handlePruneMissingRecent(),
          },
          {
            type: 'action',
            id: 'lib-bg-clear-recent',
            label: '清空浏览记录',
            danger: true,
            onSelect: () => void actions.handleClearRecentFiles(),
          },
        );
      }
      items.push({
        type: 'action',
        id: 'lib-bg-clear-library',
        label: '清空书架…',
        danger: true,
        onSelect: () => void actions.handleClearLibrary(),
      });
    }
    actions.showMenu(event, items);
  }

  function handleSidebarContextMenu(event: MouseEvent, target: SidebarContextTarget) {
    const items: ContextMenuItem[] = [];

    if (target.kind === 'folder-file') {
      const { node } = target;
      const isCurrent = samePathCI(node.path, actions.activePath());
      const isFav = actions.isFavorite(node.path);
      if (!isCurrent) {
        items.push({
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void actions.handleSelectFile(node.path),
        });
      }
      items.push(
        {
          type: 'action',
          id: 'open-split',
          label: '在右侧分屏打开',
          onSelect: () => void actions.handleOpenInSplit(node.path),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void actions.handleToggleFavorite(node.path),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void actions.handleOpenExternalEditor(node.path),
        },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void actions.handleRevealInExplorer(node.path, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void actions.handleCopyText(node.path, '已复制文件路径'),
        },
        {
          type: 'action',
          id: 'copy-name',
          label: '复制文件名',
          onSelect: () => void actions.handleCopyText(node.name, '已复制文件名'),
        },
        { type: 'separator', id: 'sep-edit' },
        {
          type: 'action',
          id: 'rename',
          label: '重命名…',
          onSelect: () => actions.handleOpenRename(node.path, node.name),
        },
        { type: 'separator', id: 'sep-danger' },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void actions.handleTrashFile(node.path),
        },
      );
    } else if (target.kind === 'workspace-file') {
      const { workspace: ws, name } = target;
      const isCurrent = samePathCI(ws.rootPath, actions.activePath());
      const isFav = actions.isFavorite(ws.rootPath);
      if (!isCurrent) {
        items.push({
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void actions.handleSelectFile(ws.rootPath),
        });
      }
      items.push(
        {
          type: 'action',
          id: 'open-split',
          label: '在右侧分屏打开',
          onSelect: () => void actions.handleOpenInSplit(ws.rootPath),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void actions.handleToggleFavorite(ws.rootPath, name),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void actions.handleOpenExternalEditor(ws.rootPath),
        },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void actions.handleRevealInExplorer(ws.rootPath, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void actions.handleCopyText(ws.rootPath, '已复制文件路径'),
        },
        {
          type: 'action',
          id: 'copy-name',
          label: '复制文件名',
          onSelect: () => void actions.handleCopyText(name, '已复制文件名'),
        },
        { type: 'separator', id: 'sep-edit' },
        {
          type: 'action',
          id: 'rename',
          label: '重命名…',
          onSelect: () => actions.handleOpenRename(ws.rootPath, name),
        },
        {
          type: 'action',
          id: 'remove-shelf',
          label: '从侧栏移除',
          onSelect: () => void actions.handleCloseWorkspaceRoot(ws.rootPath),
        },
        { type: 'separator', id: 'sep-danger' },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void actions.handleTrashFile(ws.rootPath),
        },
      );
    } else if (target.kind === 'workspace-folder') {
      const { workspace: ws, collapsed } = target;
      items.push(
        {
          type: 'action',
          id: 'toggle',
          label: collapsed ? '展开文件夹' : '折叠文件夹',
          onSelect: () => actions.toggleFolder(ws.rootPath),
        },
        {
          type: 'action',
          id: 'search-folder',
          label: '在此文件夹中搜索…',
          shortcut: 'Ctrl+Shift+F',
          onSelect: () => actions.handleOpenWorkspaceSearch('', ws.rootPath),
        },
        {
          type: 'action',
          id: 'refresh',
          label: '刷新目录',
          onSelect: () => void actions.handleRefreshAllWorkspaces(),
        },
        {
          type: 'action',
          id: 'reveal-dir',
          label: '在资源管理器中打开',
          onSelect: () => void actions.handleRevealInExplorer(ws.rootPath, true),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件夹路径',
          onSelect: () => void actions.handleCopyText(ws.rootPath, '已复制文件夹路径'),
        },
        { type: 'separator', id: 'sep-rm' },
        {
          type: 'action',
          id: 'remove-shelf',
          label: '从侧栏移除',
          onSelect: () => void actions.handleCloseWorkspaceRoot(ws.rootPath),
        },
      );
    } else if (target.kind === 'sub-dir') {
      const { node, collapsed } = target;
      items.push(
        {
          type: 'action',
          id: 'toggle',
          label: collapsed ? '展开文件夹' : '折叠文件夹',
          onSelect: () => actions.toggleFolder(node.path),
        },
        {
          type: 'action',
          id: 'search-subfolder',
          label: '在此文件夹中搜索…',
          shortcut: 'Ctrl+Shift+F',
          onSelect: () => actions.handleOpenWorkspaceSearch('', node.path),
        },
        {
          type: 'action',
          id: 'reveal-dir',
          label: '在资源管理器中打开',
          onSelect: () => void actions.handleRevealInExplorer(node.path, true),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件夹路径',
          onSelect: () => void actions.handleCopyText(node.path, '已复制文件夹路径'),
        },
      );
    } else if (target.kind === 'favorite') {
      const { entry } = target;
      items.push(
        {
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void actions.handleSelectFavorite(entry.path),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void actions.handleOpenExternalEditor(entry.path),
        },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void actions.handleRevealInExplorer(entry.path, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void actions.handleCopyText(entry.path, '已复制文件路径'),
        },
        { type: 'separator', id: 'sep-rm' },
        {
          type: 'action',
          id: 'unfav',
          label: '取消收藏',
          onSelect: () => void actions.handleToggleFavorite(entry.path),
        },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void actions.handleTrashFile(entry.path),
        },
      );
    } else if (target.kind === 'recent') {
      const { entry } = target;
      const isFav = actions.isFavorite(entry.path);
      items.push(
        {
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void actions.handleSelectRecent(entry.path),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void actions.handleToggleFavorite(entry.path, entry.title),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void actions.handleOpenExternalEditor(entry.path),
        },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void actions.handleRevealInExplorer(entry.path, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void actions.handleCopyText(entry.path, '已复制文件路径'),
        },
        { type: 'separator', id: 'sep-rm' },
        {
          type: 'action',
          id: 'remove-recent',
          label: '从最近记录移除',
          onSelect: () => void actions.handleRemoveRecent(entry.path),
        },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void actions.handleTrashFile(entry.path),
        },
      );
    } else {
      items.push(
        {
          type: 'action',
          id: 'open-file',
          label: '打开文件…',
          shortcut: 'Ctrl+O',
          onSelect: () => void actions.handleOpenFile(),
        },
        {
          type: 'action',
          id: 'open-folder',
          label: '打开文件夹…',
          shortcut: 'Ctrl+Shift+O',
          onSelect: () => void actions.handleOpenFolder(),
        },
      );
      if (actions.hasWorkspaces()) {
        items.push(
          { type: 'separator', id: 'sep-ref' },
          {
            type: 'action',
            id: 'refresh-all',
            label: '刷新全部工作区',
            onSelect: () => void actions.handleRefreshAllWorkspaces(),
          },
        );
      }
    }

    actions.showMenu(event, items);
  }

  return {
    handleLibraryBookContextMenu, handleLibraryFolderContextMenu,
    handleLibraryBackgroundContextMenu, handleSidebarContextMenu,
  };
}
