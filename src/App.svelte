<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    ackCloseEvent,
    bootstrapSession,
    cancelGracefulExit,
    checkForUpdates,
    closeWorkspaceRoot,
    confirmRelativeMarkdown,
    createAnnotation,
    deleteAnnotation,
    exportAnnotationsMarkdown,
    exportAuthorizedPdf,
    finalizeExit,
    hideToTray,
    installAvailableUpdate,
    listAnnotations,
    openAuthorizedTarget,
    openRecentFile,
    openRelativeMarkdown,
    openSampleWorkspace,
    openExternalUrl,
    pickPdfExportTarget,
    pickWorkspaceFile,
    pickWorkspaceFolder,
    readDocumentSection,
    readMarkdownFile,
    refreshActiveDocument,
    refreshActiveWorkspace,
    removeRecentFile,
    renameScopedFile,
    resetUpdateExitGuard,
    revealInExplorer,
    saveAnnotationsMarkdown,
    saveReadingPosition,
    setAutoCheckUpdates,
    setCloseBehavior,
    setRawHtmlPolicy,
    setReaderPreferences,
    setTheme,
    showMainWindow,
    trashScopedFile,
    updateAnnotation,
  } from './lib/api';
  import CloseConfirmDialog from './lib/components/CloseConfirmDialog.svelte';
  import ContextMenu, { type ContextMenuItem } from './lib/components/ContextMenu.svelte';
  import ExportPdfDialog, { type ExportPdfSettings } from './lib/components/ExportPdfDialog.svelte';
  import FileTree, { type SidebarContextTarget } from './lib/components/FileTree.svelte';
  import FindBar from './lib/components/FindBar.svelte';
  import MarkdownView from './lib/components/MarkdownView.svelte';
  import QuickSwitcher from './lib/components/QuickSwitcher.svelte';
  import RenameDialog from './lib/components/RenameDialog.svelte';
  import ShortcutsDialog from './lib/components/ShortcutsDialog.svelte';
  import TocSidebar from './lib/components/TocSidebar.svelte';
  import Toolbar from './lib/components/Toolbar.svelte';
  import UpdateDialog, { type UpdateDialogPhase } from './lib/components/UpdateDialog.svelte';
  import WorkspaceSearchModal from './lib/components/WorkspaceSearchModal.svelte';
  import { copyTextToClipboard } from './lib/clipboard';
  import { buildReaderFontStack, DEFAULT_READER_PREFERENCES } from './lib/typography';
  import { extractExternalUrlLabel } from './lib/urlSafety';
  import {
    checkpointToReadingPosition,
    NavigationHistory,
    type HistoryCheckpoint,
  } from './lib/navigationHistory';
  import {
    closeWindow,
    getWindowMaximized,
    minimizeWindow,
    subscribeCloseRequested,
    subscribeDragDrop,
    subscribeExitFlush,
    subscribeHideToTray,
    subscribeOpenAuthorizedTarget,
    subscribeUpdateProgress,
    subscribeWindowResized,
    subscribeWorkspaceChanged,
    toggleMaximizeWindow,
  } from './lib/window';
  import type {
    Annotation,
    AnnotationAnchor,
    CloseBehavior,
    FileMutationResponse,
    HighlightColor,
    InstallKind,
    LightboxMedia,
    PendingRelativePrompt,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingPosition,
    RecentEntry,
    RenderedDocument,
    SearchHit,
    ThemeMode,
    TocItem,
    UpdateAvailableInfo,
    UpdateProgressEvent,
    WorkspaceChangedEvent,
    WorkspaceSnapshot,
  } from './lib/types';

  const TOC_BREAKPOINT = 1120;
  const FILES_BREAKPOINT = 920;

  let loading = $state(true);
  let busyLabel = $state<string | null>(null);
  let dialogPending = $state(false);
  let errorMessage = $state<string | null>(null);
  let pendingRelativePrompt = $state<PendingRelativePrompt | null>(null);

  let theme = $state<ThemeMode>('system');
  let preferences = $state<ReaderPreferences>({ ...DEFAULT_READER_PREFERENCES });
  let exportPdfOpen = $state(false);
  let printingPdf = $state(false);
  let closeBehavior = $state<CloseBehavior>('ask');
  let rawHtmlPolicy = $state<RawHtmlPolicy>('omit');
  let autoCheckUpdates = $state(true);
  let appVersion = $state('0.0.0');
  let installKind = $state<InstallKind>('dev');
  let updateDialogOpen = $state(false);
  let updateDialogPhase = $state<UpdateDialogPhase>('idle');
  let availableUpdate = $state<UpdateAvailableInfo | null>(null);
  let updateProgress = $state<UpdateProgressEvent | null>(null);
  let updateErrorMessage = $state<string | null>(null);
  let updateBannerDismissed = $state(false);
  let checkingUpdate = $state(false);
  let activeUpdateInstallToken: number | null = null;
  let updateInstallerLaunched = $state(false);
  let updateUnlockTimer: ReturnType<typeof setTimeout> | null = null;
  let quickSwitcherOpen = $state(false);
  let shortcutsOpen = $state(false);
  let workspaceSearchOpen = $state(false);
  let workspaceSearchInitialQuery = $state('');
  let workspaceSearchRootFilter = $state<string | null>(null);
  let rightTab = $state<'toc' | 'annotations'>('toc');
  let documentAnnotations = $state<Annotation[]>([]);
  let activeAnnotationId = $state<string | null>(null);
  let orphanedAnnotationIds = $state<Set<string>>(new Set());
  let annotationExportBusy = $state(false);
  let annotationDocSeq = 0;
  let loadedAnnotationKey: string | null = null;
  let annotationOpChain: Promise<void> = Promise.resolve();
  let pendingSearchJump = $state<{
    path: string;
    line: number;
    sectionIndex: number | null;
    query: string;
    caseSensitive: boolean;
  } | null>(null);
  let pendingAnnotationJump = $state<{
    path: string;
    id: string;
    sectionIndex: number | null;
  } | null>(null);
  let pdfExternallyChanged = $state(false);
  let findBarRef = $state<FindBar | null>(null);
  let findOpen = $state(false);
  let findQuery = $state('');
  let findCaseSensitive = $state(false);
  let findMatchCount = $state(0);
  let findActiveIndex = $state(-1);
  let findSearching = $state(false);
  let findRunToken = 0;
  let findStepToken = 0;
  let historyNavPending = false;
  let findDebounceTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingFindScroll = true;
  let syncPillTimer: ReturnType<typeof setTimeout> | null = null;
  let treeRefreshSeq = 0;
  let docRefreshSeq = 0;
  const navHistory = new NavigationHistory();
  let canGoBack = $state(false);
  let canGoForward = $state(false);
  let trayAvailable = $state(true);
  let dragActive = $state(false);
  let closeDialogOpen = $state(false);
  let closePending = $state(false);
  let closeSaveError = $state<string | null>(null);
  let fileTreeRef = $state<FileTree | null>(null);
  let contextMenu = $state<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
  let renameTarget = $state<{ path: string; name: string } | null>(null);
  let renameBusy = $state(false);
  let renameError = $state<string | null>(null);
  let toastNotice = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let workspace = $state<WorkspaceSnapshot | null>(null);
  let workspaces = $state<WorkspaceSnapshot[]>([]);
  let activeDocument = $state<RenderedDocument | null>(null);
  let initialPosition = $state<ReadingPosition | null>(null);
  let recentFiles = $state<RecentEntry[]>([]);
  let samplesAvailable = $state(false);

  let viewportWidth = $state(typeof window !== 'undefined' ? window.innerWidth : 1280);
  let showFiles = $state(typeof window !== 'undefined' ? window.innerWidth >= FILES_BREAKPOINT : true);
  let showToc = $state(typeof window !== 'undefined' ? window.innerWidth >= TOC_BREAKPOINT : true);
  let focusMode = $state(false);
  let preFocusFiles = true;
  let preFocusToc = true;

  let activeHeadingId = $state<string | null>(null);
  let progress = $state(0);
  let isMaximized = $state(false);

  type PdfViewComponent = typeof import('./lib/components/PdfView.svelte').default;
  type PdfViewHandle = {
    captureCurrentPosition: () => ReadingPosition | null;
    jumpToPage: (pageNumber: number) => void;
    jumpToCheckpoint: (pageNumber: number, pageOffsetRatio: number | null) => void;
    jumpToOutline: (item: TocItem) => void;
    runFind: (
      query: string,
      caseSensitive: boolean,
      shouldScroll?: boolean,
    ) => Promise<{ total: number; current: number }>;
    stepFind: (delta: 1 | -1) => Promise<{ total: number; current: number }>;
    clearFind: () => void;
  };

  let markdownView = $state<MarkdownView | null>(null);
  let PdfViewComp = $state<PdfViewComponent | null>(null);
  let pdfView = $state<PdfViewHandle | null>(null);
  let pdfLoadFailed = $state(false);
  let pdfToc = $state<TocItem[] | null>(null);
  let sessionEpoch = 0;
  let requestSeq = 0;
  let prefsSeq = 0;
  let prefsSaveChain: Promise<void> = Promise.resolve();
  let themeSeq = 0;
  let themeSaveChain: Promise<void> = Promise.resolve();
  let closeBehaviorSeq = 0;
  let closeBehaviorSaveChain: Promise<void> = Promise.resolve();
  let rawHtmlSeq = 0;
  let rawHtmlSaveChain: Promise<void> = Promise.resolve();
  let autoCheckSeq = 0;
  let autoCheckSaveChain: Promise<void> = Promise.resolve();
  let lastCommittedRawHtmlPolicy: RawHtmlPolicy = 'omit';
  let queuedNativeExit: { generation: number | null } | null = null;
  let pendingJumpTarget = $state<{ id: string; token: number } | null>(null);
  let pendingJumpSeq = 0;
  let consumedLaunchToken: number | null = null;

  const filesOverlayMode = $derived(viewportWidth < FILES_BREAKPOINT);
  const tocOverlayMode = $derived(viewportWidth < TOC_BREAKPOINT);
  const hasActiveDrawer = $derived(
    (showFiles && filesOverlayMode) || (showToc && tocOverlayMode && !!activeDocument),
  );

  $effect(() => {
    globalThis.document.documentElement.setAttribute('data-theme', theme);
  });

  $effect(() => {
    const rootStyle = globalThis.document.documentElement.style;
    rootStyle.setProperty('--reader-font-size', `${preferences.fontSize}px`);
    rootStyle.setProperty('--reader-line-height', String(preferences.lineHeight));
    rootStyle.setProperty('--reader-max-width', `${preferences.contentWidth}px`);
    rootStyle.setProperty('--reader-paragraph-spacing', `${preferences.paragraphSpacing ?? 1.05}em`);
    rootStyle.setProperty(
      '--reader-font-family',
      buildReaderFontStack(preferences.fontFamily ?? 'system', preferences.customFontFamily ?? ''),
    );
  });

  const typographyKey = $derived(
    `${preferences.fontSize}|${preferences.lineHeight}|${preferences.contentWidth}|${preferences.paragraphSpacing ?? 1.05}|${preferences.fontFamily ?? 'system'}|${preferences.customFontFamily ?? ''}|${preferences.readingLayout ?? 'scroll'}`,
  );

  $effect(() => {
    const isPdf = activeDocument?.format === 'pdf';
    if (!isPdf) {
      pdfToc = null;
      return;
    }
    pdfToc = null;
    if (PdfViewComp || pdfLoadFailed) return;
    void import('./lib/components/PdfView.svelte')
      .then((mod) => {
        PdfViewComp = mod.default;
      })
      .catch((err) => {
        pdfLoadFailed = true;
        errorMessage = err instanceof Error ? err.message : String(err);
      });
  });

  async function flushPendingPreferenceSaves(timeoutMs = 1000): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      await Promise.race([
        Promise.allSettled([
          themeSaveChain,
          prefsSaveChain,
          closeBehaviorSaveChain,
          rawHtmlSaveChain,
          autoCheckSaveChain,
        ]),
        new Promise<void>((resolve) => {
          timer = setTimeout(resolve, timeoutMs);
        }),
      ]);
    } finally {
      if (timer) {
        clearTimeout(timer);
      }
    }
  }

  async function flushCurrentPosition(): Promise<string | null> {
    const path = activeDocument?.path;
    const pos =
      activeDocument?.format === 'pdf'
        ? pdfView?.captureCurrentPosition()
        : markdownView?.captureCurrentPosition();
    if (!path || !pos) return null;
    try {
      await saveReadingPosition(path, pos, true);
      return null;
    } catch (err) {
      return err instanceof Error ? err.message : String(err);
    }
  }

  onMount(() => {
    let active = true;
    let prevWidth = window.innerWidth;

    const onResize = () => {
      const nextWidth = window.innerWidth;
      viewportWidth = nextWidth;

      if (prevWidth >= TOC_BREAKPOINT && nextWidth < TOC_BREAKPOINT) {
        showToc = false;
      } else if (prevWidth < TOC_BREAKPOINT && nextWidth >= TOC_BREAKPOINT && !focusMode) {
        showToc = true;
      }

      if (prevWidth >= FILES_BREAKPOINT && nextWidth < FILES_BREAKPOINT) {
        showFiles = false;
      } else if (prevWidth < FILES_BREAKPOINT && nextWidth >= FILES_BREAKPOINT && !focusMode) {
        showFiles = true;
      }

      prevWidth = nextWidth;
    };

    const onKeyDown = (event: KeyboardEvent) => {
      const modalOpen =
        closeDialogOpen ||
        contextMenu !== null ||
        globalThis.document.querySelector('[role="dialog"][aria-modal="true"]') !== null;
      if (modalOpen) return;

      const target = event.target as HTMLElement | null;
      const isEditingInput =
        target !== null &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);

      if ((event.ctrlKey || event.metaKey) && !event.altKey) {
        if (printingPdf) {
          return;
        }
        const lower = event.key.toLowerCase();
        if (lower === 'o') {
          event.preventDefault();
          if (event.shiftKey) {
            void handleOpenFolder();
          } else {
            void handleOpenFile();
          }
          return;
        }
        if (lower === 'b' && !event.shiftKey) {
          event.preventDefault();
          handleToggleFiles();
          return;
        }
        if (lower === 'f' && !event.shiftKey) {
          event.preventDefault();
          handleOpenFindBar();
          return;
        }
        if (lower === 'f' && event.shiftKey) {
          event.preventDefault();
          handleOpenWorkspaceSearch();
          return;
        }
        if (lower === 'a' && event.shiftKey) {
          event.preventDefault();
          handleToggleAnnotationsTab();
          return;
        }
        if (lower === 'p' && !event.shiftKey) {
          event.preventDefault();
          contextMenu = null;
          quickSwitcherOpen = true;
          return;
        }
        if (lower === 'p' && event.shiftKey) {
          event.preventDefault();
          handleOpenExportPdf();
          return;
        }
        if ((event.key === '/' || event.key === '?') && !event.shiftKey) {
          event.preventDefault();
          contextMenu = null;
          shortcutsOpen = true;
          return;
        }
      }

      if (event.altKey && !event.ctrlKey && !event.metaKey && !isEditingInput) {
        if (event.key === 'ArrowLeft') {
          event.preventDefault();
          void navigateHistory('back');
          return;
        }
        if (event.key === 'ArrowRight') {
          event.preventDefault();
          void navigateHistory('forward');
          return;
        }
      }

      if (event.key === 'F3' && findOpen && findQuery) {
        event.preventDefault();
        void handleStepFind(event.shiftKey ? -1 : 1);
        return;
      }

      if (event.key !== 'Escape' || event.defaultPrevented) return;
      if (findOpen) {
        handleCloseFindBar();
        return;
      }
      if (pendingRelativePrompt) {
        pendingRelativePrompt = null;
        return;
      }
      if (hasActiveDrawer) {
        closeAllDrawers();
        return;
      }
      if (focusMode) {
        toggleFocusMode();
      }
    };

    const onMouseUp = (event: MouseEvent) => {
      const modalOpen =
        closeDialogOpen ||
        contextMenu !== null ||
        globalThis.document.querySelector('[role="dialog"][aria-modal="true"]') !== null;
      if (modalOpen) return;
      if (event.button === 3) {
        event.preventDefault();
        void navigateHistory('back');
      } else if (event.button === 4) {
        event.preventDefault();
        void navigateHistory('forward');
      }
    };

    const onBeforeUnload = () => {
      void flushCurrentPosition();
    };

    let unlistenWindowResize: (() => void) | null = null;
    let unlistenCloseRequested: (() => void) | null = null;
    let unlistenExitFlush: (() => void) | null = null;
    let unlistenHideToTray: (() => void) | null = null;
    let unlistenOpenAuthorized: (() => void) | null = null;
    let unlistenDragDrop: (() => void) | null = null;
    let unlistenUpdateProgress: (() => void) | null = null;
    let unlistenWorkspaceChanged: (() => void) | null = null;
    let autoUpdateTimer: ReturnType<typeof setTimeout> | null = null;
    let queuedAuthorizedToken: number | null = null;
    consumedLaunchToken = null;

    const refreshMaximized = async () => {
      const next = await getWindowMaximized();
      if (active) {
        isMaximized = next;
      }
    };
    void refreshMaximized();

    window.addEventListener('resize', onResize);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('mouseup', onMouseUp);
    window.addEventListener('beforeunload', onBeforeUnload);

    (async () => {
      try {
        const [
          windowResizeUnlisten,
          closeReqUnlisten,
          exitFlushUnlisten,
          hideToTrayUnlisten,
          openAuthorizedUnlisten,
          dragDropUnlisten,
          updateProgressUnlisten,
          workspaceChangedUnlisten,
        ] = await Promise.all([
          subscribeWindowResized(() => {
            void refreshMaximized();
          }),
          subscribeCloseRequested(() => {
            void ackCloseEvent().catch(() => {});
            if (!active || closePending || closeDialogOpen) return;
            contextMenu = null;
            closeSaveError = null;
            closeDialogOpen = true;
          }),
          subscribeExitFlush((generation) => {
            if (!active) return;
            if (closePending) {
              queuedNativeExit = { generation };
              return;
            }
            void performExit(false, {
              cancelNativeExitOnFail: true,
              exitGeneration: generation,
            });
          }),
          subscribeHideToTray(() => {
            void ackCloseEvent().catch(() => {});
            if (!active) return;
            void performHideToTray(false);
          }),
          subscribeOpenAuthorizedTarget((token) => {
            if (!active || token === consumedLaunchToken) return;
            if (loading) {
              queuedAuthorizedToken = token;
              return;
            }
            void loadAuthorizedTarget(token);
          }),
          subscribeDragDrop((isActive) => {
            if (active) {
              dragActive = isActive;
            }
          }),
          subscribeUpdateProgress((ev) => {
            if (!active || activeUpdateInstallToken === null) return;
            if (ev.token !== undefined && ev.token !== activeUpdateInstallToken) return;
            updateProgress = ev;
            updateDialogPhase = ev.phase;
          }),
          subscribeWorkspaceChanged((ev) => {
            if (!active) return;
            void handleWorkspaceChanged(ev);
          }),
        ]);

        if (!active) {
          windowResizeUnlisten();
          closeReqUnlisten();
          exitFlushUnlisten();
          hideToTrayUnlisten();
          openAuthorizedUnlisten();
          dragDropUnlisten();
          updateProgressUnlisten();
          workspaceChangedUnlisten();
          return;
        }

        unlistenWindowResize = windowResizeUnlisten;
        unlistenCloseRequested = closeReqUnlisten;
        unlistenExitFlush = exitFlushUnlisten;
        unlistenHideToTray = hideToTrayUnlisten;
        unlistenOpenAuthorized = openAuthorizedUnlisten;
        unlistenDragDrop = dragDropUnlisten;
        unlistenUpdateProgress = updateProgressUnlisten;
        unlistenWorkspaceChanged = workspaceChangedUnlisten;

        const payload = await bootstrapSession();
        if (!active) return;
        sessionEpoch = payload.sessionEpoch;
        requestSeq = 1;
        theme = payload.theme;
        preferences = payload.preferences;
        closeBehavior = payload.closeBehavior;
        rawHtmlPolicy = payload.rawHtmlPolicy;
        autoCheckUpdates = payload.autoCheckUpdates;
        appVersion = payload.appVersion;
        installKind = payload.installKind;
        lastCommittedRawHtmlPolicy = payload.rawHtmlPolicy;
        trayAvailable = payload.trayAvailable;
        workspace = payload.workspace;
        workspaces = payload.workspaces;
        activeDocument = payload.activeDocument;
        initialPosition = payload.activePosition;
        recentFiles = payload.recentFiles;
        samplesAvailable = payload.samplesAvailable;
        consumedLaunchToken = payload.consumedLaunchToken ?? null;
        if (payload.bootstrapError) {
          errorMessage = payload.bootstrapError;
        }
        if (payload.autoCheckUpdates) {
          autoUpdateTimer = setTimeout(() => {
            if (active && autoCheckUpdates && !checkingUpdate) {
              void runUpdateCheck(true);
            }
          }, 4000);
        }
      } catch (err) {
        if (!active) return;
        errorMessage = err instanceof Error ? err.message : String(err);
      } finally {
        if (active) {
          loading = false;
          if (queuedAuthorizedToken !== null) {
            const pendingToken = queuedAuthorizedToken;
            queuedAuthorizedToken = null;
            if (pendingToken !== consumedLaunchToken) {
              void loadAuthorizedTarget(pendingToken);
            }
          }
        }
      }
    })();

    return () => {
      active = false;
      pendingJumpTarget = null;
      unlistenWindowResize?.();
      unlistenCloseRequested?.();
      unlistenExitFlush?.();
      unlistenHideToTray?.();
      unlistenOpenAuthorized?.();
      unlistenDragDrop?.();
      unlistenUpdateProgress?.();
      unlistenWorkspaceChanged?.();
      if (autoUpdateTimer) {
        clearTimeout(autoUpdateTimer);
        autoUpdateTimer = null;
      }
      if (findDebounceTimer) {
        clearTimeout(findDebounceTimer);
        findDebounceTimer = null;
      }
      if (syncPillTimer) {
        clearTimeout(syncPillTimer);
        syncPillTimer = null;
      }
      if (toastTimer) {
        clearTimeout(toastTimer);
        toastTimer = null;
      }
      if (updateUnlockTimer) {
        clearTimeout(updateUnlockTimer);
        updateUnlockTimer = null;
      }
      window.removeEventListener('resize', onResize);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('mouseup', onMouseUp);
      window.removeEventListener('beforeunload', onBeforeUnload);
    };
  });

  function clearPendingJumps() {
    pendingSearchJump = null;
    pendingAnnotationJump = null;
  }

  $effect(() => {
    const docPath = activeDocument?.path ?? null;
    const isPdf = activeDocument?.format === 'pdf';
    const nextKey = docPath ? `${docPath.replace(/\\/g, '/').toLowerCase()}|${isPdf ? 'pdf' : 'doc'}` : null;
    if (nextKey === loadedAnnotationKey) {
      return;
    }
    loadedAnnotationKey = nextKey;
    const myDocSeq = ++annotationDocSeq;
    documentAnnotations = [];
    activeAnnotationId = null;
    orphanedAnnotationIds = new Set();
    if (!docPath || isPdf) {
      return;
    }
    annotationOpChain = annotationOpChain.then(async () => {
      if (myDocSeq !== annotationDocSeq) return;
      try {
        const items = await listAnnotations(docPath);
        if (myDocSeq !== annotationDocSeq) return;
        documentAnnotations = items;
      } catch {
        if (myDocSeq !== annotationDocSeq) return;
        documentAnnotations = [];
      }
    });
  });

  function handleOpenExportPdf() {
    if (loading || printingPdf || !activeDocument || activeDocument.format === 'pdf') return;
    contextMenu = null;
    quickSwitcherOpen = false;
    shortcutsOpen = false;
    exportPdfOpen = true;
  }

  async function waitTwoFrames(): Promise<void> {
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    });
  }

  async function handleExportPdf(settings: ExportPdfSettings) {
    if (!activeDocument || activeDocument.format === 'pdf' || printingPdf) return;
    const exportDoc = activeDocument;
    const docTitle = exportDoc.title || exportDoc.fileName || 'document';
    let token: number | null = null;
    try {
      dialogPending = true;
      token = await pickPdfExportTarget(docTitle);
    } catch (err) {
      exportPdfOpen = false;
      errorMessage = err instanceof Error ? err.message : String(err);
      return;
    } finally {
      dialogPending = false;
    }
    if (token === null) return;
    if (activeDocument !== exportDoc) {
      exportPdfOpen = false;
      errorMessage = '当前文档已变更，请重新选择导出位置。';
      return;
    }

    exportPdfOpen = false;
    printingPdf = true;
    const rootEl = globalThis.document.documentElement;
    const prevPrintTheme = rootEl.getAttribute('data-print-theme');
    const prevPrintBg = rootEl.getAttribute('data-print-backgrounds');
    let switchedMermaid = false;
    try {
      rootEl.setAttribute('data-print-theme', settings.printTheme);
      rootEl.setAttribute('data-print-backgrounds', settings.includeBackgrounds ? 'true' : 'false');
      if (markdownView) {
        switchedMermaid = await markdownView.preparePrintMermaid(settings.printTheme);
      }
      await tick();
      await waitTwoFrames();
      const savedPath = await exportAuthorizedPdf({
        token,
        paperSize: settings.paperSize,
        orientation: settings.orientation,
        includeBackgrounds: settings.includeBackgrounds,
      });
      showToast(`已导出 PDF：${fileBaseName(savedPath)}`);
    } catch (err) {
      errorMessage = `导出 PDF 失败：${err instanceof Error ? err.message : String(err)}`;
    } finally {
      if (prevPrintTheme === null) {
        rootEl.removeAttribute('data-print-theme');
      } else {
        rootEl.setAttribute('data-print-theme', prevPrintTheme);
      }
      if (prevPrintBg === null) {
        rootEl.removeAttribute('data-print-backgrounds');
      } else {
        rootEl.setAttribute('data-print-backgrounds', prevPrintBg);
      }
      if (switchedMermaid && markdownView && activeDocument === exportDoc) {
        await markdownView.restorePrintMermaid(theme).catch(() => {});
      }
      printingPdf = false;
    }
  }

  async function handleSystemPrint(settings: ExportPdfSettings) {
    if (!activeDocument || activeDocument.format === 'pdf' || printingPdf) return;
    const exportDoc = activeDocument;
    exportPdfOpen = false;
    printingPdf = true;
    const rootEl = globalThis.document.documentElement;
    const prevPrintTheme = rootEl.getAttribute('data-print-theme');
    const prevPrintBg = rootEl.getAttribute('data-print-backgrounds');
    let switchedMermaid = false;
    let restored = false;
    let fallbackTimer: ReturnType<typeof setTimeout> | null = null;

    const cleanup = () => {
      if (restored) return;
      restored = true;
      if (fallbackTimer) {
        clearTimeout(fallbackTimer);
        fallbackTimer = null;
      }
      window.removeEventListener('afterprint', cleanup);
      if (prevPrintTheme === null) {
        rootEl.removeAttribute('data-print-theme');
      } else {
        rootEl.setAttribute('data-print-theme', prevPrintTheme);
      }
      if (prevPrintBg === null) {
        rootEl.removeAttribute('data-print-backgrounds');
      } else {
        rootEl.setAttribute('data-print-backgrounds', prevPrintBg);
      }
      if (switchedMermaid && markdownView && activeDocument === exportDoc) {
        void markdownView.restorePrintMermaid(theme).catch(() => {});
      }
      printingPdf = false;
    };

    try {
      rootEl.setAttribute('data-print-theme', settings.printTheme);
      rootEl.setAttribute('data-print-backgrounds', settings.includeBackgrounds ? 'true' : 'false');
      if (markdownView) {
        switchedMermaid = await markdownView.preparePrintMermaid(settings.printTheme);
      }
      await tick();
      await waitTwoFrames();
      window.addEventListener('afterprint', cleanup, { once: true });
      fallbackTimer = setTimeout(cleanup, 60_000);
      window.print();
    } catch (err) {
      cleanup();
      errorMessage = `调用系统打印失败：${err instanceof Error ? err.message : String(err)}`;
    }
  }

  function handleOpenWorkspaceSearch(initialQuery = '', rootFilter: string | null = null) {
    if (loading) return;
    contextMenu = null;
    quickSwitcherOpen = false;
    workspaceSearchInitialQuery = initialQuery;
    workspaceSearchRootFilter = rootFilter;
    workspaceSearchOpen = true;
  }

  function handleToggleAnnotationsTab() {
    if (loading || !activeDocument) return;
    if (focusMode) {
      focusMode = false;
    }
    if (showToc && rightTab === 'annotations') {
      showToc = false;
    } else {
      rightTab = 'annotations';
      showToc = true;
      if (filesOverlayMode) showFiles = false;
    }
  }

  function applyPendingSearchJumpIfReady() {
    const pending = pendingSearchJump;
    if (!pending || !activeDocument?.path || !samePathCI(pending.path, activeDocument.path)) {
      return;
    }
    if (
      activeDocument.section &&
      pending.sectionIndex != null &&
      pending.sectionIndex !== activeDocument.section.index
    ) {
      return;
    }
    if (!markdownView) return;
    pendingSearchJump = null;
    const res = markdownView.jumpToSearchHit(pending.line, pending.query, pending.caseSensitive);
    if (res.total > 0) {
      findOpen = true;
      findQuery = pending.query;
      findCaseSensitive = pending.caseSensitive;
      findMatchCount = res.total;
      findActiveIndex = res.current;
      findSearching = false;
    } else {
      findOpen = false;
      findMatchCount = 0;
      findActiveIndex = -1;
      findSearching = false;
      showToast(`已定位到第 ${pending.line} 行`);
    }
  }

  function applyPendingAnnotationJumpIfReady() {
    const pending = pendingAnnotationJump;
    if (!pending || !activeDocument?.path || !samePathCI(pending.path, activeDocument.path)) {
      return;
    }
    if (
      activeDocument.section &&
      pending.sectionIndex != null &&
      pending.sectionIndex !== activeDocument.section.index
    ) {
      return;
    }
    if (!markdownView) return;
    pendingAnnotationJump = null;
    activeAnnotationId = pending.id;
    const found = markdownView.jumpToAnnotation(pending.id);
    if (!found) {
      showToast('原文可能已变更，暂无法在当前页定位');
    }
  }

  async function handleSelectSearchHit(hit: SearchHit, query: string, caseSensitive: boolean) {
    if (loading) return;
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;

    const targetJump = {
      path: hit.path,
      line: hit.line,
      sectionIndex: hit.sectionIndex ?? null,
      query,
      caseSensitive,
    };

    if (activeDocument?.path && samePathCI(activeDocument.path, hit.path)) {
      const sameSection =
        !activeDocument.section ||
        hit.sectionIndex == null ||
        hit.sectionIndex === activeDocument.section.index;
      if (sameSection && markdownView) {
        requestSeq += 1;
        busyLabel = null;
        const res = markdownView.jumpToSearchHit(hit.line, query, caseSensitive);
        if (res.total > 0) {
          findOpen = true;
          findQuery = query;
          findCaseSensitive = caseSensitive;
          findMatchCount = res.total;
          findActiveIndex = res.current;
          findSearching = false;
        } else {
          findOpen = false;
          findMatchCount = 0;
          findActiveIndex = -1;
          findSearching = false;
          showToast(`已定位到第 ${hit.line} 行`);
        }
        if (filesOverlayMode) showFiles = false;
        return;
      }
      if (hit.sectionIndex != null) {
        pendingSearchJump = targetJump;
        await handleSelectSection(hit.sectionIndex, null, false, true);
        if (filesOverlayMode) showFiles = false;
        return;
      }
    }

    clearFindStateOnly();
    pendingSearchJump = targetJump;
    const seq = ++requestSeq;
    busyLabel = '正在跳转到搜索结果...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) {
        clearPendingJumps();
        return;
      }
      const res = await readMarkdownFile(hit.path, sessionEpoch, seq);
      if (seq !== requestSeq) {
        clearPendingJumps();
        return;
      }
      workspace = res.workspace;
      if (
        res.document.section &&
        hit.sectionIndex != null &&
        res.document.section.index !== hit.sectionIndex
      ) {
        const secRes = await readDocumentSection(
          res.document.path ?? hit.path,
          hit.sectionIndex,
          sessionEpoch,
          seq,
        );
        if (seq !== requestSeq) {
          clearPendingJumps();
          return;
        }
        workspace = secRes.workspace;
        activeDocument = secRes.document;
        initialPosition = secRes.position;
        recentFiles = secRes.recentFiles;
      } else {
        activeDocument = res.document;
        initialPosition = res.position;
        recentFiles = res.recentFiles;
      }
      if (filesOverlayMode) showFiles = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      pendingSearchJump = null;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function handleCreateAnnotation(
    anchor: AnnotationAnchor,
    color: HighlightColor,
    note: string,
  ): Promise<Annotation | null> {
    const docPath = activeDocument?.path;
    if (!docPath || activeDocument?.format === 'pdf') return Promise.resolve(null);
    const myDocSeq = annotationDocSeq;
    const opPromise = annotationOpChain.then(async (): Promise<Annotation | null> => {
      try {
        const created = await createAnnotation(docPath, anchor, color, note);
        if (samePathCI(activeDocument?.path, docPath) && myDocSeq === annotationDocSeq) {
          documentAnnotations = [...documentAnnotations, created].sort(
            (a, b) =>
              (a.anchor.sectionIndex ?? 0) - (b.anchor.sectionIndex ?? 0) ||
              a.anchor.sourceLine - b.anchor.sourceLine ||
              a.createdAt - b.createdAt,
          );
          activeAnnotationId = created.id;
        }
        showToast(note.trim() ? '已保存批注' : '已添加高亮');
        return created;
      } catch (err) {
        errorMessage = err instanceof Error ? err.message : String(err);
        return null;
      }
    });
    annotationOpChain = opPromise.then(() => undefined, () => undefined);
    return opPromise;
  }

  async function handleUpdateAnnotation(
    id: string,
    color: HighlightColor | null,
    note: string | null,
  ) {
    const docPath = activeDocument?.path;
    if (!docPath) return;
    const myDocSeq = annotationDocSeq;
    const opPromise = annotationOpChain.then(async () => {
      try {
        const updated = await updateAnnotation(docPath, id, color, note);
        if (samePathCI(activeDocument?.path, docPath) && myDocSeq === annotationDocSeq) {
          documentAnnotations = documentAnnotations.map((item) =>
            item.id === id ? updated : item,
          );
        }
      } catch (err) {
        errorMessage = err instanceof Error ? err.message : String(err);
      }
    });
    annotationOpChain = opPromise;
    await opPromise;
  }

  async function handleDeleteAnnotation(id: string) {
    const docPath = activeDocument?.path;
    if (!docPath) return;
    const myDocSeq = annotationDocSeq;
    const opPromise = annotationOpChain.then(async () => {
      try {
        await deleteAnnotation(docPath, id);
        if (samePathCI(activeDocument?.path, docPath) && myDocSeq === annotationDocSeq) {
          documentAnnotations = documentAnnotations.filter((item) => item.id !== id);
          if (activeAnnotationId === id) {
            activeAnnotationId = null;
          }
        }
        showToast('已删除批注');
      } catch (err) {
        errorMessage = err instanceof Error ? err.message : String(err);
      }
    });
    annotationOpChain = opPromise;
    await opPromise;
  }

  async function handleJumpToAnnotation(ann: Annotation) {
    if (!activeDocument?.path) return;
    clearPendingJumps();
    activeAnnotationId = ann.id;
    if (
      activeDocument.section &&
      ann.anchor.sectionIndex != null &&
      ann.anchor.sectionIndex !== activeDocument.section.index
    ) {
      pendingAnnotationJump = {
        path: activeDocument.path,
        id: ann.id,
        sectionIndex: ann.anchor.sectionIndex,
      };
      if (tocOverlayMode) {
        showToc = false;
      }
      await handleSelectSection(ann.anchor.sectionIndex, null, true, true);
      return;
    }
    const found = markdownView?.jumpToAnnotation(ann.id) ?? false;
    if (!found) {
      showToast('原文可能已变更，暂无法在当前页定位');
    }
    if (tocOverlayMode) {
      showToc = false;
    }
  }

  async function handleCopyAnnotationsMarkdown() {
    const docPath = activeDocument?.path;
    if (!docPath || annotationExportBusy) return;
    annotationExportBusy = true;
    try {
      const md = await exportAnnotationsMarkdown(docPath, activeDocument?.title ?? null);
      const ok = await copyTextToClipboard(md);
      showToast(ok ? '已复制批注 Markdown' : '复制失败');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      annotationExportBusy = false;
    }
  }

  async function handleSaveAnnotationsMarkdown() {
    const docPath = activeDocument?.path;
    if (!docPath || annotationExportBusy) return;
    annotationExportBusy = true;
    try {
      const savedPath = await saveAnnotationsMarkdown(docPath, activeDocument?.title ?? null);
      if (savedPath) {
        showToast(`已导出批注到 ${fileBaseName(savedPath)}`);
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      annotationExportBusy = false;
    }
  }

  function syncHistoryFlags() {
    canGoBack = navHistory.canGoBack();
    canGoForward = navHistory.canGoForward();
  }

  function captureHistoryCheckpoint(): HistoryCheckpoint | null {
    if (!activeDocument?.path) return null;
    const pos =
      activeDocument.format === 'pdf'
        ? pdfView?.captureCurrentPosition()
        : markdownView?.captureCurrentPosition();
    return {
      path: activeDocument.path,
      sectionIndex: pos?.sectionIndex ?? activeDocument.section?.index ?? null,
      headingId: pos?.activeHeadingId ?? activeHeadingId,
      scrollTop: pos?.scrollTop ?? 0,
      scrollRatio: pos?.scrollRatio ?? progress,
      pageOffsetRatio: pos?.pageOffsetRatio ?? null,
    };
  }

  function recordCurrentCheckpoint() {
    const cp = captureHistoryCheckpoint();
    if (!cp) return;
    navHistory.push(cp);
    syncHistoryFlags();
  }

  function clearFindStateOnly() {
    findRunToken += 1;
    findStepToken += 1;
    if (findDebounceTimer) {
      clearTimeout(findDebounceTimer);
      findDebounceTimer = null;
    }
    findMatchCount = 0;
    findActiveIndex = -1;
    findSearching = false;
    markdownView?.clearFind();
    pdfView?.clearFind();
  }

  function handleOpenFindBar() {
    if (!activeDocument) return;
    if (findOpen) {
      findBarRef?.focusInput();
      return;
    }
    findOpen = true;
    if (findQuery) {
      void executeFind(findQuery, findCaseSensitive);
    }
  }

  function handleCloseFindBar() {
    findOpen = false;
    clearFindStateOnly();
  }

  async function executeFind(query: string, caseSensitive: boolean, shouldScroll = true) {
    const token = ++findRunToken;
    findStepToken += 1;
    pendingFindScroll = shouldScroll;
    if (!activeDocument || !query) {
      findMatchCount = 0;
      findActiveIndex = -1;
      findSearching = false;
      markdownView?.clearFind();
      pdfView?.clearFind();
      return;
    }
    if (activeDocument.format === 'pdf') {
      if (!pdfView) return;
      findSearching = true;
      const res = await pdfView.runFind(query, caseSensitive, shouldScroll);
      if (token !== findRunToken) return;
      findSearching = false;
      findMatchCount = res.total;
      findActiveIndex = res.current;
    } else if (markdownView) {
      findSearching = false;
      const res = markdownView.runFind(query, caseSensitive, shouldScroll);
      if (token !== findRunToken) return;
      findMatchCount = res.total;
      findActiveIndex = res.current;
    }
  }

  function handleFindQueryChange(value: string) {
    findQuery = value;
    if (findDebounceTimer) {
      clearTimeout(findDebounceTimer);
      findDebounceTimer = null;
    }
    if (!value) {
      void executeFind('', findCaseSensitive);
      return;
    }
    findDebounceTimer = setTimeout(() => {
      findDebounceTimer = null;
      void executeFind(findQuery, findCaseSensitive, true);
    }, 120);
  }

  function handleToggleFindCase() {
    findCaseSensitive = !findCaseSensitive;
    if (findDebounceTimer) {
      clearTimeout(findDebounceTimer);
      findDebounceTimer = null;
    }
    if (findQuery) {
      void executeFind(findQuery, findCaseSensitive, true);
    }
  }

  async function handleStepFind(delta: 1 | -1) {
    if (!activeDocument || !findQuery) return;
    if (findDebounceTimer) {
      clearTimeout(findDebounceTimer);
      findDebounceTimer = null;
      await executeFind(findQuery, findCaseSensitive, true);
      return;
    }
    const token = findRunToken;
    const myStep = ++findStepToken;
    if (activeDocument.format === 'pdf') {
      if (!pdfView) return;
      const res = await pdfView.stepFind(delta);
      if (token !== findRunToken || myStep !== findStepToken) return;
      findMatchCount = res.total;
      findActiveIndex = res.current;
    } else if (markdownView) {
      const res = markdownView.stepFind(delta);
      if (token !== findRunToken || myStep !== findStepToken) return;
      findMatchCount = res.total;
      findActiveIndex = res.current;
    }
  }

  function showSyncedPill() {
    showToast('已同步外部更改');
  }

  async function handleWorkspaceChanged(ev: WorkspaceChangedEvent) {
    if (loading) return;
    const epochAtStart = sessionEpoch;
    const navSeqAtStart = requestSeq;
    if (ev.treeChanged && workspaces.length > 0) {
      const myTreeSeq = ++treeRefreshSeq;
      try {
        const refreshed = await refreshActiveWorkspace(sessionEpoch, navSeqAtStart);
        if (
          epochAtStart === sessionEpoch &&
          myTreeSeq === treeRefreshSeq &&
          navSeqAtStart === requestSeq
        ) {
          workspaces = refreshed.workspaces;
          workspace = refreshed.workspace;
        }
      } catch {
        // Ignore transient watcher refresh errors
      }
    }
    if (!ev.activeDocumentChanged || !activeDocument?.path) return;
    if (busyLabel || printingPdf) return;

    if (activeDocument.format === 'pdf') {
      pdfExternallyChanged = true;
      return;
    }

    const curPath = activeDocument.path;
    const curSection = activeDocument.section?.index ?? null;
    const savedPos = markdownView?.captureCurrentPosition() ?? null;
    const myDocSeq = ++docRefreshSeq;
    try {
      const refreshedDoc = await refreshActiveDocument(curPath, curSection, sessionEpoch, navSeqAtStart);
      if (
        epochAtStart !== sessionEpoch ||
        navSeqAtStart !== requestSeq ||
        myDocSeq !== docRefreshSeq ||
        activeDocument?.path !== curPath
      ) {
        return;
      }
      pdfExternallyChanged = false;
      pendingFindScroll = false;
      activeDocument = refreshedDoc;
      initialPosition = savedPos;
      showSyncedPill();
    } catch (err) {
      if (
        epochAtStart === sessionEpoch &&
        navSeqAtStart === requestSeq &&
        myDocSeq === docRefreshSeq &&
        activeDocument?.path === curPath
      ) {
        const msg = err instanceof Error ? err.message : String(err);
        if (/not found|no active workspace/i.test(msg)) {
          showToast('当前文档已在外部移动或删除');
        }
      }
    }
  }

  async function handleReloadPdf() {
    if (loading || printingPdf || !activeDocument?.path || activeDocument.format !== 'pdf') return;
    errorMessage = null;
    const curPath = activeDocument.path;
    const savedPos = pdfView?.captureCurrentPosition() ?? null;
    const seq = ++requestSeq;
    busyLabel = '正在重新加载 PDF...';
    try {
      const refreshedDoc = await refreshActiveDocument(curPath, null, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      pdfExternallyChanged = false;
      activeDocument = refreshedDoc;
      initialPosition = savedPos;
      pendingFindScroll = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function navigateHistory(direction: 'back' | 'forward') {
    if (loading || printingPdf || historyNavPending) return;
    const prevHistory = navHistory.snapshot();
    const current = captureHistoryCheckpoint();
    const target =
      direction === 'back' ? navHistory.goBack(current) : navHistory.goForward(current);
    syncHistoryFlags();
    if (!target) return;

    errorMessage = null;
    pendingRelativePrompt = null;
    clearPendingJumps();
    clearFindStateOnly();
    pdfExternallyChanged = false;

    const targetPos = checkpointToReadingPosition(target);
    if (activeDocument?.path && samePathCI(activeDocument.path, target.path)) {
      if (activeDocument.format === 'pdf') {
        requestSeq += 1;
        busyLabel = null;
        if (target.sectionIndex != null) {
          pdfView?.jumpToCheckpoint(target.sectionIndex + 1, target.pageOffsetRatio ?? null);
        }
        return;
      }
      const sameSection =
        !activeDocument.section ||
        target.sectionIndex == null ||
        target.sectionIndex === activeDocument.section.index;
      if (sameSection) {
        requestSeq += 1;
        busyLabel = null;
        markdownView?.restoreScrollToCheckpoint(targetPos);
        return;
      }
      if (target.sectionIndex != null) {
        historyNavPending = true;
        try {
          const ok = await handleSelectSection(
            target.sectionIndex,
            target.headingId,
            false,
            false,
            'start',
            targetPos,
          );
          if (!ok) {
            navHistory.restore(prevHistory);
            syncHistoryFlags();
          }
        } finally {
          historyNavPending = false;
        }
      }
      return;
    }

    historyNavPending = true;
    const seq = ++requestSeq;
    busyLabel = '正在返回历史位置...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openRecentFile(target.path, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      workspace = res.workspace;
      workspaces = res.workspaces;
      if (
        res.document?.section &&
        target.sectionIndex != null &&
        res.document.section.index !== target.sectionIndex
      ) {
        const secRes = await readDocumentSection(
          res.document.path ?? target.path,
          target.sectionIndex,
          sessionEpoch,
          seq,
        );
        if (seq !== requestSeq) return;
        workspace = secRes.workspace;
        activeDocument = secRes.document;
        initialPosition = targetPos;
        recentFiles = secRes.recentFiles;
      } else {
        activeDocument = res.document;
        initialPosition = targetPos;
        recentFiles = res.recentFiles;
      }
    } catch (err) {
      if (seq !== requestSeq) return;
      navHistory.restore(prevHistory);
      syncHistoryFlags();
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      historyNavPending = false;
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function closeAllDrawers() {
    if (filesOverlayMode) showFiles = false;
    if (tocOverlayMode) showToc = false;
  }

  function toggleFocusMode() {
    if (loading) return;
    if (!focusMode) {
      preFocusFiles = showFiles;
      preFocusToc = showToc;
      showFiles = false;
      showToc = false;
      focusMode = true;
    } else {
      focusMode = false;
      showFiles = viewportWidth >= FILES_BREAKPOINT ? preFocusFiles : false;
      showToc = viewportWidth >= TOC_BREAKPOINT ? preFocusToc : false;
    }
  }

  function handleToggleFiles() {
    if (loading) return;
    if (focusMode && !showFiles) {
      focusMode = false;
    }
    showFiles = !showFiles;
    if (showFiles && tocOverlayMode) {
      showToc = false;
    }
  }

  function handleToggleToc() {
    if (loading) return;
    if (focusMode) {
      focusMode = false;
    }
    if (showToc && rightTab === 'toc') {
      showToc = false;
    } else {
      rightTab = 'toc';
      showToc = true;
      if (filesOverlayMode) {
        showFiles = false;
      }
    }
  }

  async function handleOpenFile() {
    if (loading || printingPdf || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    try {
      const token = await pickWorkspaceFile();
      if (token === null) return;
      await loadAuthorizedTarget(token);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleOpenFolder() {
    if (loading || printingPdf || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    try {
      const token = await pickWorkspaceFolder();
      if (token === null) return;
      await loadAuthorizedTarget(token);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function loadAuthorizedTarget(token: number) {
    recordCurrentCheckpoint();
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在打开工作区...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openAuthorizedTarget(token, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleOpenSamples() {
    if (loading || printingPdf) return;
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在加载示例...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openSampleWorkspace(sessionEpoch, seq);
      if (seq !== requestSeq) return;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleSelectFile(path: string) {
    if (loading || printingPdf) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (activeDocument?.path && activeDocument.path === path) {
      if (filesOverlayMode) showFiles = false;
      return;
    }
    recordCurrentCheckpoint();
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在切换文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await readMarkdownFile(path, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleSelectRecent(path: string) {
    if (loading || printingPdf) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (activeDocument?.path && activeDocument.path === path) {
      if (filesOverlayMode) showFiles = false;
      return;
    }
    recordCurrentCheckpoint();
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在切换历史文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openRecentFile(path, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function showToast(message: string) {
    toastNotice = message;
    if (toastTimer) {
      clearTimeout(toastTimer);
    }
    toastTimer = setTimeout(() => {
      toastTimer = null;
      toastNotice = null;
    }, 2200);
  }

  function applyFileMutation(res: FileMutationResponse, allowActiveSwap = true) {
    workspaces = res.workspaces;
    recentFiles = res.recentFiles;
    if (allowActiveSwap) {
      workspace = res.workspace;
      if (res.activeChanged) {
        clearFindStateOnly();
        clearPendingJumps();
        pdfExternallyChanged = false;
        pendingRelativePrompt = null;
        pendingJumpTarget = null;
        activeDocument = res.document;
        initialPosition = res.position;
        if (!res.document) {
          handleCloseFindBar();
        }
      }
    }
  }

  async function handleCopyText(text: string, label = '已复制到剪贴板') {
    const ok = await copyTextToClipboard(text);
    if (ok) {
      showToast(label);
    } else {
      errorMessage = '复制失败，请检查剪贴板权限。';
    }
  }

  async function handleRevealInExplorer(path: string, openDir = false) {
    try {
      await revealInExplorer(path, openDir);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleCloseWorkspaceRoot(rootPath: string) {
    if (loading || printingPdf) return;
    errorMessage = null;
    const seq = ++requestSeq;
    try {
      await flushCurrentPosition();
      const res = await closeWorkspaceRoot(
        rootPath,
        activeDocument?.path ?? null,
        sessionEpoch,
        seq,
      );
      navHistory.removeUnderRoot(rootPath);
      syncHistoryFlags();
      applyFileMutation(res, seq === requestSeq);
      showToast('已从侧栏移除（原文件未删除）');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleRemoveRecent(path: string) {
    try {
      recentFiles = await removeRecentFile(path);
      showToast('已从最近阅读记录移除');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  function handleOpenRename(path: string, currentName: string) {
    contextMenu = null;
    renameError = null;
    renameTarget = { path, name: currentName };
  }

  async function handleConfirmRename(newName: string) {
    if (!renameTarget || renameBusy) return;
    const target = renameTarget;
    renameBusy = true;
    renameError = null;
    const seq = ++requestSeq;
    try {
      if (samePathCI(target.path, activeDocument?.path)) {
        await flushCurrentPosition();
      }
      const res = await renameScopedFile(
        target.path,
        newName,
        activeDocument?.path ?? null,
        sessionEpoch,
        seq,
      );
      const nextPath = res.renamedPath ?? res.document?.path ?? null;
      if (nextPath) {
        navHistory.renamePath(target.path, nextPath);
        syncHistoryFlags();
      }
      // Always apply completed disk mutations & close the rename dialog!
      applyFileMutation(res, seq === requestSeq);
      renameTarget = null;
      showToast(`已重命名为 ${newName}`);
    } catch (err) {
      renameError = err instanceof Error ? err.message : String(err);
    } finally {
      renameBusy = false;
    }
  }

  async function handleTrashFile(path: string) {
    if (loading || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    const seq = ++requestSeq;
    try {
      const res = await trashScopedFile(
        path,
        activeDocument?.path ?? null,
        sessionEpoch,
        seq,
      );
      if (!res) return;
      navHistory.removePath(path);
      syncHistoryFlags();
      applyFileMutation(res, seq === requestSeq);
      showToast('已移入系统回收站');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleRefreshAllWorkspaces() {
    if (loading || workspaces.length === 0) return;
    const epochAtStart = sessionEpoch;
    const navSeqAtStart = requestSeq;
    const myTreeSeq = ++treeRefreshSeq;
    try {
      const refreshed = await refreshActiveWorkspace(sessionEpoch, navSeqAtStart);
      if (
        epochAtStart === sessionEpoch &&
        myTreeSeq === treeRefreshSeq &&
        navSeqAtStart === requestSeq
      ) {
        workspaces = refreshed.workspaces;
        workspace = refreshed.workspace;
        showToast('已刷新工作区');
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleReloadActiveDocument() {
    if (loading || renameBusy || printingPdf || !activeDocument?.path) return;
    errorMessage = null;
    const curPath = activeDocument.path;
    const curSection = activeDocument.section?.index ?? null;
    const savedPos =
      activeDocument.format === 'pdf'
        ? pdfView?.captureCurrentPosition() ?? null
        : markdownView?.captureCurrentPosition() ?? null;
    const seq = ++requestSeq;
    busyLabel = '正在重新加载文档...';
    try {
      const refreshed = await refreshActiveDocument(curPath, curSection, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      pdfExternallyChanged = false;
      pendingFindScroll = false;
      activeDocument = refreshed;
      initialPosition = savedPos;
      if (refreshed.format !== 'pdf') {
        showToast('已重新加载文档');
      }
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function fileBaseName(path: string): string {
    const parts = path.replace(/\\/g, '/').split('/').filter(Boolean);
    return parts[parts.length - 1] ?? path;
  }

  function samePathCI(a: string | null | undefined, b: string | null | undefined): boolean {
    if (!a || !b) return false;
    return a.replace(/\\/g, '/').toLowerCase() === b.replace(/\\/g, '/').toLowerCase();
  }

  function handleSidebarContextMenu(event: MouseEvent, target: SidebarContextTarget) {
    const items: ContextMenuItem[] = [];

    if (target.kind === 'folder-file') {
      const { node } = target;
      const isCurrent = samePathCI(node.path, activeDocument?.path);
      if (!isCurrent) {
        items.push({
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void handleSelectFile(node.path),
        });
      }
      items.push(
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void handleRevealInExplorer(node.path, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void handleCopyText(node.path, '已复制文件路径'),
        },
        {
          type: 'action',
          id: 'copy-name',
          label: '复制文件名',
          onSelect: () => void handleCopyText(node.name, '已复制文件名'),
        },
        { type: 'separator', id: 'sep-edit' },
        {
          type: 'action',
          id: 'rename',
          label: '重命名…',
          onSelect: () => handleOpenRename(node.path, node.name),
        },
        { type: 'separator', id: 'sep-danger' },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void handleTrashFile(node.path),
        },
      );
    } else if (target.kind === 'workspace-file') {
      const { workspace: ws, name } = target;
      const isCurrent = samePathCI(ws.rootPath, activeDocument?.path);
      if (!isCurrent) {
        items.push({
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void handleSelectFile(ws.rootPath),
        });
      }
      items.push(
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void handleRevealInExplorer(ws.rootPath, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void handleCopyText(ws.rootPath, '已复制文件路径'),
        },
        {
          type: 'action',
          id: 'copy-name',
          label: '复制文件名',
          onSelect: () => void handleCopyText(name, '已复制文件名'),
        },
        { type: 'separator', id: 'sep-edit' },
        {
          type: 'action',
          id: 'rename',
          label: '重命名…',
          onSelect: () => handleOpenRename(ws.rootPath, name),
        },
        {
          type: 'action',
          id: 'remove-shelf',
          label: '从侧栏移除',
          onSelect: () => void handleCloseWorkspaceRoot(ws.rootPath),
        },
        { type: 'separator', id: 'sep-danger' },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void handleTrashFile(ws.rootPath),
        },
      );
    } else if (target.kind === 'workspace-folder') {
      const { workspace: ws, collapsed } = target;
      items.push(
        {
          type: 'action',
          id: 'toggle',
          label: collapsed ? '展开文件夹' : '折叠文件夹',
          onSelect: () => fileTreeRef?.toggleDir(ws.rootPath),
        },
        {
          type: 'action',
          id: 'search-folder',
          label: '在此文件夹中搜索…',
          shortcut: 'Ctrl+Shift+F',
          onSelect: () => handleOpenWorkspaceSearch('', ws.rootPath),
        },
        {
          type: 'action',
          id: 'refresh',
          label: '刷新目录',
          onSelect: () => void handleRefreshAllWorkspaces(),
        },
        {
          type: 'action',
          id: 'reveal-dir',
          label: '在资源管理器中打开',
          onSelect: () => void handleRevealInExplorer(ws.rootPath, true),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件夹路径',
          onSelect: () => void handleCopyText(ws.rootPath, '已复制文件夹路径'),
        },
        { type: 'separator', id: 'sep-rm' },
        {
          type: 'action',
          id: 'remove-shelf',
          label: '从侧栏移除',
          onSelect: () => void handleCloseWorkspaceRoot(ws.rootPath),
        },
      );
    } else if (target.kind === 'sub-dir') {
      const { node, collapsed } = target;
      items.push(
        {
          type: 'action',
          id: 'toggle',
          label: collapsed ? '展开文件夹' : '折叠文件夹',
          onSelect: () => fileTreeRef?.toggleDir(node.path),
        },
        {
          type: 'action',
          id: 'search-subfolder',
          label: '在此文件夹中搜索…',
          shortcut: 'Ctrl+Shift+F',
          onSelect: () => handleOpenWorkspaceSearch('', node.path),
        },
        {
          type: 'action',
          id: 'reveal-dir',
          label: '在资源管理器中打开',
          onSelect: () => void handleRevealInExplorer(node.path, true),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件夹路径',
          onSelect: () => void handleCopyText(node.path, '已复制文件夹路径'),
        },
      );
    } else if (target.kind === 'recent') {
      const { entry } = target;
      items.push(
        {
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void handleSelectRecent(entry.path),
        },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void handleRevealInExplorer(entry.path, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void handleCopyText(entry.path, '已复制文件路径'),
        },
        { type: 'separator', id: 'sep-rm' },
        {
          type: 'action',
          id: 'remove-recent',
          label: '从最近记录移除',
          onSelect: () => void handleRemoveRecent(entry.path),
        },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void handleTrashFile(entry.path),
        },
      );
    } else {
      items.push(
        {
          type: 'action',
          id: 'open-file',
          label: '打开文件…',
          shortcut: 'Ctrl+O',
          onSelect: () => void handleOpenFile(),
        },
        {
          type: 'action',
          id: 'open-folder',
          label: '打开文件夹…',
          shortcut: 'Ctrl+Shift+O',
          onSelect: () => void handleOpenFolder(),
        },
      );
      if (workspaces.length > 0) {
        items.push(
          { type: 'separator', id: 'sep-ref' },
          {
            type: 'action',
            id: 'refresh-all',
            label: '刷新全部工作区',
            onSelect: () => void handleRefreshAllWorkspaces(),
          },
        );
      }
    }

    contextMenu = { x: event.clientX, y: event.clientY, items };
  }

  function handleReaderContextMenu(
    event: MouseEvent,
    info: { selectionText: string; linkUrl: string | null; imageMedia: LightboxMedia | null },
  ) {
    const docPath = activeDocument?.path ?? null;
    const items: ContextMenuItem[] = [];

    if (info.selectionText) {
      if (activeDocument?.format !== 'pdf' && activeDocument?.path) {
        const preCapturedAnchor = markdownView?.extractCurrentSelectionAnchor() ?? null;
        const sel = window.getSelection();
        const preCapturedRect =
          sel && !sel.isCollapsed && sel.rangeCount > 0
            ? sel.getRangeAt(0).getBoundingClientRect()
            : new DOMRect(event.clientX, event.clientY, 0, 0);
        if (preCapturedAnchor) {
          items.push(
            {
              type: 'action',
              id: 'highlight-selection',
              label: '高亮选中文本',
              onSelect: () => void handleCreateAnnotation(preCapturedAnchor, 'yellow', ''),
            },
            {
              type: 'action',
              id: 'annotate-selection',
              label: '添加批注…',
              onSelect: () =>
                markdownView?.openNoteComposerForSelection(preCapturedAnchor, preCapturedRect),
            },
          );
        }
      }
      items.push(
        {
          type: 'action',
          id: 'copy-selection',
          label: '复制选中文本',
          shortcut: 'Ctrl+C',
          onSelect: () => void handleCopyText(info.selectionText, '已复制选中文本'),
        },
        {
          type: 'action',
          id: 'find-selection',
          label: '在文内查找选中内容',
          onSelect: () => {
            if (findDebounceTimer) {
              clearTimeout(findDebounceTimer);
              findDebounceTimer = null;
            }
            const cleanQuery = info.selectionText.replace(/\s+/g, ' ').trim().slice(0, 80);
            if (!cleanQuery) return;
            findOpen = true;
            findQuery = cleanQuery;
            void tick().then(() => void executeFind(findQuery, findCaseSensitive, true));
          },
        },
        {
          type: 'action',
          id: 'search-ws-selection',
          label: '在工作区中搜索选中内容…',
          shortcut: 'Ctrl+Shift+F',
          onSelect: () => {
            const cleanQuery = info.selectionText.replace(/\s+/g, ' ').trim().slice(0, 80);
            handleOpenWorkspaceSearch(cleanQuery, null);
          },
        },
        { type: 'separator', id: 'sep-sel' },
      );
    }

    if (info.linkUrl) {
      const link = info.linkUrl;
      const hostLabel = extractExternalUrlLabel(link);
      items.push(
        {
          type: 'action',
          id: 'open-link',
          label: `在浏览器中打开 (${hostLabel})`,
          onSelect: () => void handleOpenExternalUrl(link),
        },
        {
          type: 'action',
          id: 'copy-link',
          label: '复制链接地址',
          onSelect: () => void handleCopyText(link, '已复制链接地址'),
        },
        { type: 'separator', id: 'sep-link' },
      );
    }

    if (info.imageMedia) {
      const media = info.imageMedia;
      items.push(
        {
          type: 'action',
          id: 'view-image',
          label: '查看大图',
          onSelect: () => markdownView?.openImageLightbox(media),
        },
        { type: 'separator', id: 'sep-img' },
      );
    }

    items.push(
      {
        type: 'action',
        id: 'find',
        label: '文内查找…',
        shortcut: 'Ctrl+F',
        onSelect: () => handleOpenFindBar(),
      },
      {
        type: 'action',
        id: 'reload-doc',
        label: '重新加载文档',
        disabled: !docPath,
        onSelect: () => void handleReloadActiveDocument(),
      },
      {
        type: 'action',
        id: 'focus-mode',
        label: focusMode ? '退出专注模式' : '进入专注模式',
        onSelect: () => toggleFocusMode(),
      },
      {
        type: 'action',
        id: 'export-pdf',
        label: '导出为 PDF / 打印…',
        shortcut: 'Ctrl+Shift+P',
        disabled: !docPath || activeDocument?.format === 'pdf',
        onSelect: () => handleOpenExportPdf(),
      },
    );

    if (docPath) {
      const name = activeDocument?.fileName ?? fileBaseName(docPath);
      items.push(
        { type: 'separator', id: 'sep-file' },
        {
          type: 'action',
          id: 'reveal',
          label: '在资源管理器中显示',
          onSelect: () => void handleRevealInExplorer(docPath, false),
        },
        {
          type: 'action',
          id: 'copy-path',
          label: '复制文件路径',
          onSelect: () => void handleCopyText(docPath, '已复制文件路径'),
        },
        {
          type: 'action',
          id: 'rename',
          label: '重命名当前文件…',
          onSelect: () => handleOpenRename(docPath, name),
        },
        { type: 'separator', id: 'sep-danger' },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void handleTrashFile(docPath),
        },
      );
    }

    contextMenu = { x: event.clientX, y: event.clientY, items };
  }

  function handleChangeTheme(nextTheme: ThemeMode) {
    if (loading || printingPdf) return;
    theme = nextTheme;
    const seq = ++themeSeq;
    themeSaveChain = themeSaveChain.then(async () => {
      if (seq !== themeSeq) return;
      try {
        const saved = await setTheme(nextTheme);
        if (seq === themeSeq) {
          theme = saved;
        }
      } catch (err) {
        if (seq === themeSeq) {
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function handleChangePreferences(nextPreferences: ReaderPreferences) {
    if (loading || printingPdf) return;
    preferences = nextPreferences;
    const seq = ++prefsSeq;
    prefsSaveChain = prefsSaveChain.then(async () => {
      if (seq !== prefsSeq) return;
      try {
        const saved = await setReaderPreferences(nextPreferences);
        if (seq === prefsSeq) {
          preferences = saved;
        }
      } catch (err) {
        if (seq === prefsSeq) {
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function handleChangeCloseBehavior(nextBehavior: CloseBehavior) {
    if (loading) return;
    if (nextBehavior === 'minimize-to-tray' && !trayAvailable) {
      errorMessage = '系统托盘当前不可用，无法设置为缩小至托盘。';
      return;
    }
    closeBehavior = nextBehavior;
    const seq = ++closeBehaviorSeq;
    closeBehaviorSaveChain = closeBehaviorSaveChain.then(async () => {
      if (seq !== closeBehaviorSeq) return;
      try {
        const saved = await setCloseBehavior(nextBehavior);
        if (seq === closeBehaviorSeq) {
          closeBehavior = saved;
        }
      } catch (err) {
        if (seq === closeBehaviorSeq) {
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function handleChangeRawHtmlPolicy(nextPolicy: RawHtmlPolicy) {
    if (loading) return;
    rawHtmlPolicy = nextPolicy;
    const seq = ++rawHtmlSeq;
    rawHtmlSaveChain = rawHtmlSaveChain.then(async () => {
      if (seq !== rawHtmlSeq) return;
      try {
        const saved = await setRawHtmlPolicy(nextPolicy);
        lastCommittedRawHtmlPolicy = saved;
        if (seq !== rawHtmlSeq) return;
        rawHtmlPolicy = saved;

        const curPath = activeDocument?.path;
        if (
          activeDocument?.format === 'markdown' &&
          curPath &&
          activeDocument.dialect.rawHtmlPolicy !== saved
        ) {
          const savedPos = markdownView?.captureCurrentPosition() ?? null;
          const navSeq = requestSeq;
          const myDocSeq = ++docRefreshSeq;
          busyLabel = '正在重新渲染文档...';
          try {
            const refreshed = await refreshActiveDocument(curPath, null, sessionEpoch, navSeq);
            if (
              seq !== rawHtmlSeq ||
              navSeq !== requestSeq ||
              myDocSeq !== docRefreshSeq ||
              activeDocument?.format !== 'markdown' ||
              activeDocument.path !== curPath
            ) {
              return;
            }
            pendingFindScroll = false;
            activeDocument = refreshed;
            initialPosition = savedPos;
          } finally {
            if (navSeq === requestSeq && myDocSeq === docRefreshSeq) busyLabel = null;
          }
        }
      } catch (err) {
        if (seq === rawHtmlSeq) {
          rawHtmlPolicy = lastCommittedRawHtmlPolicy;
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function handleChangeAutoCheckUpdates(nextEnabled: boolean) {
    if (loading) return;
    autoCheckUpdates = nextEnabled;
    const seq = ++autoCheckSeq;
    autoCheckSaveChain = autoCheckSaveChain.then(async () => {
      if (seq !== autoCheckSeq) return;
      try {
        const saved = await setAutoCheckUpdates(nextEnabled);
        if (seq === autoCheckSeq) {
          autoCheckUpdates = saved;
        }
      } catch (err) {
        if (seq === autoCheckSeq) {
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function isUpdateTransferring(): boolean {
    return updateDialogPhase === 'downloading' || updateDialogPhase === 'installing';
  }

  async function runUpdateCheck(silent: boolean) {
    if (isUpdateTransferring()) {
      return;
    }
    if (checkingUpdate) return;
    checkingUpdate = true;
    if (!silent) {
      updateErrorMessage = null;
      updateProgress = null;
      updateDialogPhase = 'checking';
      updateDialogOpen = true;
    }
    try {
      const res = await checkForUpdates();
      if (isUpdateTransferring()) {
        return;
      }
      if (res.status === 'available') {
        const { status: _status, ...info } = res;
        availableUpdate = info;
        updateBannerDismissed = false;
        if (!silent || updateDialogOpen) {
          updateDialogPhase = 'available';
        }
      } else {
        availableUpdate = null;
        if (!silent || updateDialogOpen) {
          updateDialogPhase = 'up-to-date';
        }
      }
    } catch (err) {
      if (isUpdateTransferring()) {
        return;
      }
      if (!silent || updateDialogOpen) {
        updateErrorMessage = err instanceof Error ? err.message : String(err);
        updateDialogPhase = 'error';
      }
    } finally {
      checkingUpdate = false;
    }
  }

  function handleOpenUpdateDialog(forceCheck = true) {
    if (updateDialogPhase === 'downloading' || updateDialogPhase === 'installing') {
      updateDialogOpen = true;
      return;
    }
    if (!forceCheck && availableUpdate) {
      updateErrorMessage = null;
      updateProgress = null;
      updateDialogPhase = 'available';
      updateDialogOpen = true;
      return;
    }
    void runUpdateCheck(false);
  }

  async function handleInstallUpdate() {
    if (!availableUpdate || !availableUpdate.canAutoInstall) return;
    if (updateDialogPhase === 'downloading' || updateDialogPhase === 'installing') return;
    const token = availableUpdate.token;
    activeUpdateInstallToken = token;
    updateInstallerLaunched = false;
    if (updateUnlockTimer) {
      clearTimeout(updateUnlockTimer);
      updateUnlockTimer = null;
    }
    updateErrorMessage = null;
    updateProgress = { token, phase: 'downloading', downloadedBytes: 0, totalBytes: null };
    updateDialogPhase = 'downloading';
    try {
      await flushPendingPreferenceSaves();
      await flushCurrentPosition();
      await installAvailableUpdate(token);
      updateUnlockTimer = setTimeout(() => {
        updateUnlockTimer = null;
        if (activeUpdateInstallToken === token && updateDialogPhase === 'installing') {
          updateInstallerLaunched = true;
        }
      }, 2000);
    } catch (err) {
      if (activeUpdateInstallToken === token) {
        activeUpdateInstallToken = null;
        updateInstallerLaunched = false;
        updateErrorMessage = err instanceof Error ? err.message : String(err);
        updateDialogPhase = 'error';
        updateProgress = null;
      }
    }
  }

  async function handleOpenExternalUrl(url: string) {
    try {
      await openExternalUrl(url);
    } catch (err) {
      errorMessage = `无法打开外部链接：${err instanceof Error ? err.message : String(err)}`;
    }
  }

  function handleRequestClose() {
    if (closePending || closeDialogOpen) return;
    contextMenu = null;
    closeSaveError = null;
    if (closeBehavior === 'minimize-to-tray' && trayAvailable) {
      void performHideToTray(false);
    } else if (closeBehavior === 'exit' || (closeBehavior === 'minimize-to-tray' && !trayAvailable)) {
      void performExit(false);
    } else {
      closeDialogOpen = true;
    }
  }

  async function performHideToTray(remember: boolean) {
    if (closePending) return;
    closePending = true;
    try {
      await flushPendingPreferenceSaves();
      const flushErr = await flushCurrentPosition();
      if (flushErr) {
        await showMainWindow().catch(() => {});
        closeSaveError = flushErr;
        closeDialogOpen = true;
        errorMessage = `保存阅读进度失败，已取消隐藏至托盘：${flushErr}`;
        return;
      }
      closeSaveError = null;
      if (remember) {
        const saved = await setCloseBehavior('minimize-to-tray');
        closeBehavior = saved;
      }
      if (queuedNativeExit !== null) {
        return;
      }
      await hideToTray();
      closeDialogOpen = false;
    } catch (err) {
      closeDialogOpen = false;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      closePending = false;
      if (queuedNativeExit !== null) {
        const nextExit = queuedNativeExit;
        queuedNativeExit = null;
        void performExit(false, {
          cancelNativeExitOnFail: true,
          exitGeneration: nextExit.generation,
        });
      }
    }
  }

  async function performExit(
    remember: boolean,
    options?: {
      force?: boolean;
      cancelNativeExitOnFail?: boolean;
      exitGeneration?: number | null;
    },
  ) {
    if (closePending) {
      if (options?.exitGeneration !== undefined) {
        queuedNativeExit = { generation: options.exitGeneration };
      }
      return;
    }
    closePending = true;
    try {
      if (!options?.force) {
        await flushPendingPreferenceSaves();
        const flushErr = await flushCurrentPosition();
        if (flushErr) {
          if (options?.cancelNativeExitOnFail) {
            await cancelGracefulExit().catch(() => {});
          }
          closeSaveError = flushErr;
          closeDialogOpen = true;
          return;
        }
      }
      closeSaveError = null;
      if (remember) {
        try {
          closeBehavior = await setCloseBehavior('exit');
        } catch {
          // Never block an explicit exit if persisting the preference fails
        }
      }
      closeDialogOpen = false;
      try {
        const exited = await finalizeExit(options?.exitGeneration ?? null);
        if (!exited && options?.exitGeneration != null) {
          errorMessage =
            '保存阅读进度耗时较长，本次自动退出已超时取消（进度已保存），可再次点击退出。';
        }
      } catch {
        await closeWindow();
      }
    } finally {
      closePending = false;
      if (queuedNativeExit !== null) {
        const nextExit = queuedNativeExit;
        queuedNativeExit = null;
        void performExit(false, {
          cancelNativeExitOnFail: true,
          exitGeneration: nextExit.generation,
        });
      }
    }
  }

  function handlePositionChange(path: string, position: ReadingPosition) {
    void saveReadingPosition(path, position).catch(() => {
      // Background scroll persistence should not disrupt reading
    });
  }

  async function handleOpenRelativeFile(relativeHref: string) {
    if (loading || !activeDocument?.path) return;
    const docPath = activeDocument.path;
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在打开引用文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openRelativeMarkdown(
        docPath,
        relativeHref,
        sessionEpoch,
        seq,
      );
      if (seq !== requestSeq) return;
      if (res.status === 'requires-confirmation') {
        pendingRelativePrompt = res;
        return;
      }
      pendingJumpTarget = res.fragment
        ? { id: res.fragment, token: ++pendingJumpSeq }
        : null;
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleConfirmRelativeLink(openFolder: boolean) {
    if (loading || dialogPending || !pendingRelativePrompt) return;
    const prompt = pendingRelativePrompt;
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    dialogPending = true;
    const seq = ++requestSeq;
    busyLabel = openFolder ? '正在打开所在文件夹...' : '正在切换文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await confirmRelativeMarkdown(prompt.token, openFolder, sessionEpoch, seq);
      if (seq !== requestSeq || !res) return;
      pendingJumpTarget = res.fragment
        ? { id: res.fragment, token: ++pendingJumpSeq }
        : null;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleSelectSection(
    sectionIndex: number,
    targetHeadingId?: string | null,
    recordHistory = true,
    preservePendingJump = false,
    edge: 'start' | 'end' = 'start',
    overridePosition: ReadingPosition | null = null,
  ): Promise<boolean> {
    if (loading || printingPdf || !activeDocument?.path) return false;
    if (recordHistory) {
      recordCurrentCheckpoint();
    }
    if (!preservePendingJump) {
      clearPendingJumps();
    }
    clearFindStateOnly();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    const docPath = activeDocument.path;
    const seq = ++requestSeq;
    busyLabel = '正在加载章节...';
    try {
      const res = await readDocumentSection(docPath, sectionIndex, sessionEpoch, seq);
      if (seq !== requestSeq) return false;
      pendingJumpTarget = targetHeadingId
        ? { id: targetHeadingId, token: ++pendingJumpSeq }
        : null;
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition =
        overridePosition !== null
          ? overridePosition
          : !targetHeadingId && edge === 'end'
            ? {
                scrollTop: 0,
                scrollRatio: 1,
                activeHeadingId: null,
                sectionIndex: res.document.section?.index ?? sectionIndex,
                updatedAt: Math.floor(Date.now() / 1000),
              }
            : res.position;
      recentFiles = res.recentFiles;
      return true;
    } catch (err) {
      if (seq !== requestSeq) return false;
      clearPendingJumps();
      errorMessage = err instanceof Error ? err.message : String(err);
      return false;
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function handleJumpHeading(item: TocItem) {
    if (loading || printingPdf) return;
    clearPendingJumps();
    recordCurrentCheckpoint();
    if (activeDocument?.format === 'pdf') {
      pdfView?.jumpToOutline(item);
    } else if (
      item.sectionIndex != null &&
      activeDocument?.section &&
      item.sectionIndex !== activeDocument.section.index
    ) {
      void handleSelectSection(item.sectionIndex, item.id);
    } else {
      markdownView?.jumpToHeading(item.id);
    }
    if (tocOverlayMode) {
      showToc = false;
    }
  }

  async function handleToggleMaximize() {
    isMaximized = await toggleMaximizeWindow();
  }
</script>

<div class="app-shell" class:maximized={isMaximized}>
  <Toolbar
    title={activeDocument?.title ?? workspace?.displayName ?? '留白 · Reed'}
    hasDocument={activeDocument !== null}
    activeDocumentIsPdf={activeDocument?.format === 'pdf'}
    hasWorkspaces={workspaces.length > 0}
    annotationCount={documentAnnotations.length}
    {rightTab}
    {progress}
    {theme}
    {preferences}
    {closeBehavior}
    {rawHtmlPolicy}
    {autoCheckUpdates}
    {appVersion}
    updateAvailableVersion={availableUpdate?.latestVersion ?? null}
    {checkingUpdate}
    {trayAvailable}
    {showFiles}
    {showToc}
    showCompactOpen={!showFiles || filesOverlayMode}
    {canGoBack}
    {canGoForward}
    {focusMode}
    {samplesAvailable}
    {busyLabel}
    {dialogPending}
    disabled={loading || printingPdf}
    {isMaximized}
    onOpenFile={handleOpenFile}
    onOpenFolder={handleOpenFolder}
    onOpenSamples={handleOpenSamples}
    onToggleFiles={handleToggleFiles}
    onToggleToc={handleToggleToc}
    onToggleFocusMode={toggleFocusMode}
    onGoBack={() => void navigateHistory('back')}
    onGoForward={() => void navigateHistory('forward')}
    onOpenFind={handleOpenFindBar}
    onOpenWorkspaceSearch={() => handleOpenWorkspaceSearch()}
    onToggleAnnotations={handleToggleAnnotationsTab}
    onOpenExportPdf={handleOpenExportPdf}
    onOpenShortcuts={() => (shortcutsOpen = true)}
    onChangeTheme={handleChangeTheme}
    onChangePreferences={handleChangePreferences}
    onChangeCloseBehavior={handleChangeCloseBehavior}
    onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
    onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
    onCheckUpdates={() => handleOpenUpdateDialog(true)}
    onMinimize={() => void minimizeWindow()}
    onToggleMaximize={() => void handleToggleMaximize()}
    onCloseWindow={handleRequestClose}
  />

  <div class="workspace-body">
    {#if showFiles && filesOverlayMode}
      <button
        type="button"
        class="drawer-backdrop files-backdrop"
        onclick={closeAllDrawers}
        aria-label="关闭文件栏抽屉"
      ></button>
    {/if}

    {#if showFiles}
      <FileTree
        bind:this={fileTreeRef}
        {workspaces}
        activeWorkspaceRoot={workspace?.rootPath ?? null}
        activeFilePath={activeDocument?.path ?? null}
        {recentFiles}
        {samplesAvailable}
        {theme}
        {preferences}
        {closeBehavior}
        {rawHtmlPolicy}
        {autoCheckUpdates}
        {appVersion}
        updateAvailableVersion={availableUpdate?.latestVersion ?? null}
        {checkingUpdate}
        {trayAvailable}
        {dialogPending}
        disabled={loading || printingPdf}
        overlay={filesOverlayMode}
        onClose={() => (showFiles = false)}
        onSelectFile={handleSelectFile}
        onSelectRecent={handleSelectRecent}
        onCloseWorkspaceRoot={(rootPath) => void handleCloseWorkspaceRoot(rootPath)}
        onNodeContextMenu={handleSidebarContextMenu}
        onOpenFile={handleOpenFile}
        onOpenFolder={handleOpenFolder}
        onOpenSamples={handleOpenSamples}
        onChangeTheme={handleChangeTheme}
        onChangePreferences={handleChangePreferences}
        onChangeCloseBehavior={handleChangeCloseBehavior}
        onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
        onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
        onCheckUpdates={() => handleOpenUpdateDialog(true)}
        onOpenShortcuts={() => (shortcutsOpen = true)}
      />
    {/if}

    <div
      class="reading-canvas"
      class:no-left-rail={!showFiles || filesOverlayMode}
      class:focus-mode={focusMode}
    >
      {#if dragActive}
        <div class="drop-overlay" aria-live="polite">
          <div class="drop-card">
            <span class="drop-title">松开以打开文档或文件夹</span>
            <span class="drop-sub">支持 Markdown · TXT · EPUB · PDF</span>
          </div>
        </div>
      {/if}

      {#if availableUpdate && !updateBannerDismissed && !updateDialogOpen}
        <div class="scope-prompt update-banner" role="status" aria-label="发现新版本">
          <div class="scope-prompt-text">
            发现新版本 <strong>v{availableUpdate.latestVersion}</strong>（当前 v{availableUpdate.currentVersion}）
          </div>
          <div class="scope-prompt-actions">
            <button
              type="button"
              class="scope-primary"
              onclick={() => handleOpenUpdateDialog(false)}
            >
              查看更新
            </button>
            <button
              type="button"
              class="scope-cancel"
              onclick={() => (updateBannerDismissed = true)}
            >
              稍后
            </button>
          </div>
        </div>
      {/if}

      {#if pdfExternallyChanged && activeDocument?.format === 'pdf'}
        <div class="scope-prompt" role="status" aria-label="PDF 文件已在外部更新">
          <div class="scope-prompt-text">当前 PDF 文件已在外部更新</div>
          <div class="scope-prompt-actions">
            <button type="button" class="scope-primary" onclick={() => void handleReloadPdf()}>
              重新加载
            </button>
            <button
              type="button"
              class="scope-cancel"
              onclick={() => (pdfExternallyChanged = false)}
            >
              忽略
            </button>
          </div>
        </div>
      {/if}

      <FindBar
        bind:this={findBarRef}
        open={findOpen}
        query={findQuery}
        caseSensitive={findCaseSensitive}
        matchCount={findMatchCount}
        activeMatchIndex={findActiveIndex}
        searching={findSearching}
        onQueryChange={handleFindQueryChange}
        onToggleCase={handleToggleFindCase}
        onNext={() => void handleStepFind(1)}
        onPrev={() => void handleStepFind(-1)}
        onClose={handleCloseFindBar}
      />

      {#if pendingRelativePrompt}
        <div class="scope-prompt" role="region" aria-label="确认切换阅读范围">
          <div class="scope-prompt-text">
            {#if pendingRelativePrompt.singleFileMode}
              当前处于单文件模式（默认仅允许读取当前文件）。是否打开相邻文档「{pendingRelativePrompt.targetFileName}」？
            {:else}
              文档「{pendingRelativePrompt.targetFileName}」位于当前已打开文件夹之外。是否授权并切换过去？
            {/if}
          </div>
          <div class="scope-prompt-actions">
            <button
              type="button"
              class="scope-primary"
              onclick={() => handleConfirmRelativeLink(true)}
            >
              打开所在文件夹（{pendingRelativePrompt.suggestedFolderName}）
            </button>
            <button
              type="button"
              class="scope-secondary"
              onclick={() => handleConfirmRelativeLink(false)}
            >
              仅以单文件打开
            </button>
            <button
              type="button"
              class="scope-cancel"
              onclick={() => (pendingRelativePrompt = null)}
            >
              取消
            </button>
          </div>
        </div>
      {/if}

      {#if errorMessage}
        <div class="error-banner" role="alert">
          <span>{errorMessage}</span>
          <button type="button" onclick={() => (errorMessage = null)}>关闭</button>
        </div>
      {/if}

      {#if loading}
        <div class="loading-pane">正在加载文档...</div>
      {:else}
        <div class="canvas-body">
          {#if showToc && tocOverlayMode && activeDocument}
            <button
              type="button"
              class="drawer-backdrop toc-backdrop"
              onclick={closeAllDrawers}
              aria-label="关闭目录抽屉"
            ></button>
          {/if}

          {#if activeDocument?.format === 'pdf'}
            {#if PdfViewComp}
              <PdfViewComp
                bind:this={pdfView}
                document={activeDocument}
                {initialPosition}
                {focusMode}
                busy={busyLabel !== null}
                onPositionChange={handlePositionChange}
                onActiveHeadingChange={(id) => (activeHeadingId = id)}
                onProgressChange={(ratio) => (progress = ratio)}
                onOutlineLoaded={(items) => (pdfToc = items)}
                onDocumentReady={() => {
                  if (findOpen && findQuery) {
                    void executeFind(findQuery, findCaseSensitive, pendingFindScroll);
                  }
                }}
                onReaderContextMenu={handleReaderContextMenu}
              />
            {:else if pdfLoadFailed}
              <div class="loading-pane pdf-engine-error" role="alert">
                <span>PDF 渲染引擎加载失败，请检查内置资源后重试。</span>
                <button
                  type="button"
                  class="retry-engine-btn"
                  onclick={() => {
                    pdfLoadFailed = false;
                    errorMessage = null;
                  }}
                >
                  重试加载
                </button>
              </div>
            {:else}
              <div class="loading-pane">正在加载 PDF 引擎...</div>
            {/if}
          {:else}
            <MarkdownView
              bind:this={markdownView}
              document={activeDocument}
              {initialPosition}
              {pendingJumpTarget}
              annotations={documentAnnotations}
              {activeAnnotationId}
              {theme}
              readingLayout={preferences.readingLayout ?? 'scroll'}
              contentWidth={preferences.contentWidth}
              {typographyKey}
              printing={printingPdf}
              {focusMode}
              busy={busyLabel !== null}
              onPendingJumpHandled={(token) => {
                if (pendingJumpTarget?.token === token) {
                  pendingJumpTarget = null;
                }
              }}
              onPositionChange={handlePositionChange}
              onActiveHeadingChange={(id) => (activeHeadingId = id)}
              onProgressChange={(ratio) => (progress = ratio)}
              onOpenFile={handleOpenFile}
              onOpenFolder={handleOpenFolder}
              onOpenRelativeFile={handleOpenRelativeFile}
              onOpenExternalUrl={handleOpenExternalUrl}
              onSelectSection={(idx, headingId, edge) =>
                void handleSelectSection(idx, headingId, true, false, edge ?? 'start')}
              onCreateAnnotation={handleCreateAnnotation}
              onUpdateAnnotation={(id, color, note) => void handleUpdateAnnotation(id, color, note)}
              onDeleteAnnotation={(id) => void handleDeleteAnnotation(id)}
              onSelectAnnotation={(id) => {
                activeAnnotationId = id;
              }}
              onOrphanedAnnotationsChange={(set) => {
                orphanedAnnotationIds = set;
              }}
              onRenderReady={() => {
                if (pendingSearchJump) {
                  applyPendingSearchJumpIfReady();
                } else if (pendingAnnotationJump) {
                  applyPendingAnnotationJumpIfReady();
                } else if (findOpen && findQuery) {
                  void executeFind(findQuery, findCaseSensitive, pendingFindScroll);
                }
              }}
              onReaderContextMenu={handleReaderContextMenu}
            />
          {/if}

          {#if showToc && activeDocument}
            <TocSidebar
              toc={activeDocument.format === 'pdf' ? (pdfToc ?? []) : activeDocument.toc}
              {activeHeadingId}
              activeSectionIndex={activeDocument.format === 'pdf'
                ? null
                : (activeDocument.section?.index ?? null)}
              activeTab={rightTab}
              documentPath={activeDocument.path}
              documentFormat={activeDocument.format}
              annotations={documentAnnotations}
              {activeAnnotationId}
              {orphanedAnnotationIds}
              exportBusy={annotationExportBusy}
              overlay={tocOverlayMode}
              onClose={() => (showToc = false)}
              onChangeTab={(tab) => (rightTab = tab)}
              onJump={handleJumpHeading}
              onJumpAnnotation={(ann) => void handleJumpToAnnotation(ann)}
              onUpdateAnnotation={(id, color, note) => void handleUpdateAnnotation(id, color, note)}
              onDeleteAnnotation={(id) => void handleDeleteAnnotation(id)}
              onCopyAnnotationsMarkdown={() => void handleCopyAnnotationsMarkdown()}
              onSaveAnnotationsMarkdown={() => void handleSaveAnnotationsMarkdown()}
            />
          {/if}
        </div>
      {/if}
    </div>
  </div>

  <CloseConfirmDialog
    open={closeDialogOpen}
    {trayAvailable}
    busy={closePending}
    saveError={closeSaveError}
    onMinimizeToTray={(remember) => void performHideToTray(remember)}
    onExit={(remember, force) => void performExit(remember, { force })}
    onCancel={() => {
      if (!closePending) {
        closeDialogOpen = false;
        closeSaveError = null;
      }
    }}
  />

  <UpdateDialog
    open={updateDialogOpen}
    phase={updateDialogPhase}
    currentVersion={appVersion}
    {availableUpdate}
    progress={updateProgress}
    errorMessage={updateErrorMessage}
    allowCloseWhileInstalling={updateInstallerLaunched}
    onRecheck={() => void runUpdateCheck(false)}
    onInstall={() => void handleInstallUpdate()}
    onOpenRelease={(url) => void handleOpenExternalUrl(url)}
    onClose={() => {
      if (
        updateDialogPhase !== 'downloading' &&
        (updateDialogPhase !== 'installing' || updateInstallerLaunched)
      ) {
        if (updateInstallerLaunched) {
          activeUpdateInstallToken = null;
          updateInstallerLaunched = false;
          updateDialogPhase = 'available';
          updateProgress = null;
          void resetUpdateExitGuard().catch(() => {});
        }
        updateDialogOpen = false;
      }
    }}
  />

  <QuickSwitcher
    open={quickSwitcherOpen}
    {workspaces}
    {recentFiles}
    activeFilePath={activeDocument?.path ?? null}
    onSelectWorkspaceFile={(path) => void handleSelectFile(path)}
    onSelectRecent={(path) => void handleSelectRecent(path)}
    onClose={() => (quickSwitcherOpen = false)}
  />

  <WorkspaceSearchModal
    open={workspaceSearchOpen}
    {workspaces}
    initialQuery={workspaceSearchInitialQuery}
    initialRootFilter={workspaceSearchRootFilter}
    onSelectHit={(hit, query, caseSensitive) =>
      void handleSelectSearchHit(hit, query, caseSensitive)}
    onClose={() => (workspaceSearchOpen = false)}
  />

  <ShortcutsDialog open={shortcutsOpen} onClose={() => (shortcutsOpen = false)} />

  <ExportPdfDialog
    open={exportPdfOpen}
    docTitle={activeDocument?.title ?? activeDocument?.fileName ?? 'document'}
    sectionInfo={activeDocument?.section ?? null}
    busy={printingPdf || dialogPending}
    onExportPdf={(settings) => void handleExportPdf(settings)}
    onSystemPrint={(settings) => void handleSystemPrint(settings)}
    onClose={() => {
      if (!printingPdf && !dialogPending) {
        exportPdfOpen = false;
      }
    }}
  />

  <RenameDialog
    open={renameTarget !== null}
    filePath={renameTarget?.path ?? null}
    currentName={renameTarget?.name ?? ''}
    busy={renameBusy}
    errorMessage={renameError}
    onConfirm={(newName) => void handleConfirmRename(newName)}
    onCancel={() => {
      if (!renameBusy) {
        renameTarget = null;
        renameError = null;
      }
    }}
  />

  <ContextMenu
    open={contextMenu !== null}
    x={contextMenu?.x ?? 0}
    y={contextMenu?.y ?? 0}
    items={contextMenu?.items ?? []}
    onClose={() => (contextMenu = null)}
  />

  {#if toastNotice}
    <div class="toast-notice" role="status" aria-live="polite">{toastNotice}</div>
  {/if}
</div>

<style>
  .app-shell {
    height: 100vh;
    width: 100vw;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-app);
    border: 1px solid var(--border-window);
  }

  .app-shell.maximized {
    border: none;
  }

  .workspace-body {
    flex: 1;
    min-height: 0;
    display: flex;
    position: relative;
  }

  .reading-canvas {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-paper);
    border: 1px solid var(--border-canvas);
    border-radius: var(--radius-canvas);
    margin: 0 8px 8px 0;
    box-shadow: var(--shadow-canvas);
    transition: margin 0.16s ease;
  }

  .reading-canvas.no-left-rail {
    margin-left: 8px;
  }

  .app-shell.maximized .reading-canvas {
    margin-bottom: 6px;
    margin-right: 6px;
  }

  .canvas-body {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    position: relative;
  }

  .drawer-backdrop {
    position: absolute;
    inset: 0;
    z-index: 35;
    border: none;
    padding: 0;
    margin: 0;
    background: rgba(15, 23, 42, 0.35);
    cursor: pointer;
  }

  .files-backdrop {
    z-index: 45;
  }

  @media (max-width: 900px) {
    .reading-canvas,
    .reading-canvas.no-left-rail {
      margin: 0 6px 6px 6px;
    }
  }

  .scope-prompt {
    padding: 8px 14px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    font-size: 12.5px;
    color: var(--text-primary);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
  }

  .scope-prompt-text {
    color: var(--text-secondary);
  }

  .scope-prompt-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .scope-prompt-actions button {
    height: 27px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    font-size: 12px;
    cursor: pointer;
    transition: background-color 0.14s ease, border-color 0.14s ease;
  }

  .scope-primary {
    background: var(--bg-active);
    color: var(--text-accent);
    border: 1px solid color-mix(in srgb, var(--text-accent) 40%, var(--border-subtle));
    font-weight: 500;
  }

  .scope-primary:hover {
    background: color-mix(in srgb, var(--bg-active) 80%, var(--text-accent) 12%);
  }

  .scope-secondary {
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
  }

  .scope-secondary:hover {
    background: var(--bg-hover);
  }

  .scope-cancel {
    background: transparent;
    color: var(--text-muted);
    border: 1px solid transparent;
  }

  .scope-cancel:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .error-banner {
    padding: 8px 14px;
    background: #9f2d2d;
    color: #ffffff;
    font-size: 13px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .error-banner button {
    background: rgba(255, 255, 255, 0.16);
    border: 1px solid rgba(255, 255, 255, 0.35);
    color: #ffffff;
    border-radius: 4px;
    padding: 2px 8px;
    cursor: pointer;
  }

  .loading-pane {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 14px;
    color: var(--text-secondary);
  }

  .pdf-engine-error {
    flex-direction: column;
    gap: 12px;
  }

  .retry-engine-btn {
    height: 30px;
    padding: 0 14px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: 12.5px;
    cursor: pointer;
  }

  .retry-engine-btn:hover {
    background: var(--bg-hover);
  }

  .drop-overlay {
    position: absolute;
    inset: 10px;
    z-index: 80;
    border-radius: var(--radius-canvas);
    border: 2px dashed color-mix(in srgb, var(--text-accent) 60%, var(--border-strong));
    background: color-mix(in srgb, var(--bg-paper) 88%, var(--bg-active));
    display: flex;
    align-items: center;
    justify-content: center;
    pointer-events: none;
  }

  .drop-card {
    padding: 18px 28px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
  }

  .drop-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .drop-sub {
    font-size: 12px;
    color: var(--text-muted);
  }

  .toast-notice {
    position: fixed;
    left: 50%;
    bottom: 22px;
    transform: translateX(-50%);
    z-index: 250;
    padding: 7px 14px;
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover, 0 10px 28px rgba(0, 0, 0, 0.16));
    font-size: 12.5px;
    pointer-events: none;
  }
</style>
