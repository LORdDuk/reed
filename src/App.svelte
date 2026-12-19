<script lang="ts">
  import { onMount } from 'svelte';
  import {
    ackCloseEvent,
    bootstrapSession,
    cancelGracefulExit,
    checkForUpdates,
    confirmRelativeMarkdown,
    finalizeExit,
    hideToTray,
    installAvailableUpdate,
    openAuthorizedTarget,
    openRecentFile,
    openRelativeMarkdown,
    openSampleWorkspace,
    openExternalUrl,
    pickWorkspaceFile,
    pickWorkspaceFolder,
    readDocumentSection,
    readMarkdownFile,
    saveReadingPosition,
    setAutoCheckUpdates,
    setCloseBehavior,
    setRawHtmlPolicy,
    setReaderPreferences,
    setTheme,
    showMainWindow,
  } from './lib/api';
  import CloseConfirmDialog from './lib/components/CloseConfirmDialog.svelte';
  import FileTree from './lib/components/FileTree.svelte';
  import MarkdownView from './lib/components/MarkdownView.svelte';
  import TocSidebar from './lib/components/TocSidebar.svelte';
  import Toolbar from './lib/components/Toolbar.svelte';
  import UpdateDialog, { type UpdateDialogPhase } from './lib/components/UpdateDialog.svelte';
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
    toggleMaximizeWindow,
  } from './lib/window';
  import type {
    CloseBehavior,
    InstallKind,
    PendingRelativePrompt,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingPosition,
    RecentEntry,
    RenderedDocument,
    ThemeMode,
    TocItem,
    UpdateAvailableInfo,
    UpdateProgressEvent,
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
  let preferences = $state<ReaderPreferences>({
    fontSize: 16,
    lineHeight: 1.85,
    contentWidth: 760,
  });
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
  let trayAvailable = $state(true);
  let dragActive = $state(false);
  let closeDialogOpen = $state(false);
  let closePending = $state(false);
  let closeSaveError = $state<string | null>(null);
  let workspace = $state<WorkspaceSnapshot | null>(null);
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
    jumpToOutline: (item: TocItem) => void;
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
  });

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
        globalThis.document.querySelector('[role="dialog"][aria-modal="true"]') !== null;
      if (modalOpen) return;

      if ((event.ctrlKey || event.metaKey) && !event.altKey) {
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
      }

      if (event.key !== 'Escape' || event.defaultPrevented) return;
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
        ] = await Promise.all([
          subscribeWindowResized(() => {
            void refreshMaximized();
          }),
          subscribeCloseRequested(() => {
            void ackCloseEvent().catch(() => {});
            if (!active || closePending || closeDialogOpen) return;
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
            if (!active) return;
            updateProgress = ev;
            updateDialogPhase = ev.phase;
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
          return;
        }

        unlistenWindowResize = windowResizeUnlisten;
        unlistenCloseRequested = closeReqUnlisten;
        unlistenExitFlush = exitFlushUnlisten;
        unlistenHideToTray = hideToTrayUnlisten;
        unlistenOpenAuthorized = openAuthorizedUnlisten;
        unlistenDragDrop = dragDropUnlisten;
        unlistenUpdateProgress = updateProgressUnlisten;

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
      if (autoUpdateTimer) {
        clearTimeout(autoUpdateTimer);
        autoUpdateTimer = null;
      }
      window.removeEventListener('resize', onResize);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('beforeunload', onBeforeUnload);
    };
  });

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
    if (focusMode && !showToc) {
      focusMode = false;
    }
    showToc = !showToc;
    if (showToc && filesOverlayMode) {
      showFiles = false;
    }
  }

  async function handleOpenFile() {
    if (loading || dialogPending) return;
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
    if (loading || dialogPending) return;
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
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    const seq = ++requestSeq;
    busyLabel = '正在打开工作区...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openAuthorizedTarget(token, sessionEpoch, seq);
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

  async function handleOpenSamples() {
    if (loading) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    const seq = ++requestSeq;
    busyLabel = '正在加载示例...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openSampleWorkspace(sessionEpoch, seq);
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

  async function handleSelectFile(path: string) {
    if (loading) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (activeDocument?.path && activeDocument.path === path) {
      if (filesOverlayMode) showFiles = false;
      return;
    }
    pendingJumpTarget = null;
    const seq = ++requestSeq;
    busyLabel = '正在切换文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await readMarkdownFile(path, sessionEpoch, seq);
      if (seq !== requestSeq) return;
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
    if (loading) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (activeDocument?.path && activeDocument.path === path) {
      if (filesOverlayMode) showFiles = false;
      return;
    }
    pendingJumpTarget = null;
    const seq = ++requestSeq;
    busyLabel = '正在切换历史文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openRecentFile(path, sessionEpoch, seq);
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

  function handleChangeTheme(nextTheme: ThemeMode) {
    if (loading) return;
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
    if (loading) return;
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
    const navSeqAtStart = requestSeq;
    rawHtmlSaveChain = rawHtmlSaveChain.then(async () => {
      if (seq !== rawHtmlSeq) return;
      try {
        const saved = await setRawHtmlPolicy(nextPolicy);
        lastCommittedRawHtmlPolicy = saved;
        if (seq !== rawHtmlSeq) return;
        rawHtmlPolicy = saved;

        const curPath = activeDocument?.path;
        if (
          requestSeq === navSeqAtStart &&
          activeDocument?.format === 'markdown' &&
          curPath
        ) {
          const navSeq = ++requestSeq;
          busyLabel = '正在重新渲染文档...';
          try {
            await flushCurrentPosition();
            if (
              seq !== rawHtmlSeq ||
              navSeq !== requestSeq ||
              activeDocument?.format !== 'markdown' ||
              activeDocument.path !== curPath
            ) {
              return;
            }
            const res = await readMarkdownFile(curPath, sessionEpoch, navSeq);
            if (navSeq === requestSeq) {
              activeDocument = res.document;
              initialPosition = res.position;
              recentFiles = res.recentFiles;
            }
          } finally {
            if (navSeq === requestSeq) busyLabel = null;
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

  async function runUpdateCheck(silent: boolean) {
    if (updateDialogPhase === 'downloading' || updateDialogPhase === 'installing') {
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
    updateErrorMessage = null;
    updateProgress = { phase: 'downloading', downloadedBytes: 0, totalBytes: null };
    updateDialogPhase = 'downloading';
    try {
      await flushPendingPreferenceSaves();
      await flushCurrentPosition();
      await installAvailableUpdate(token);
    } catch (err) {
      updateErrorMessage = err instanceof Error ? err.message : String(err);
      updateDialogPhase = 'error';
      updateProgress = null;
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
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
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
    if (loading || !pendingRelativePrompt) return;
    const prompt = pendingRelativePrompt;
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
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

  async function handleSelectSection(sectionIndex: number, targetHeadingId?: string | null) {
    if (loading || !activeDocument?.path) return;
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    const docPath = activeDocument.path;
    const seq = ++requestSeq;
    busyLabel = '正在加载章节...';
    try {
      const res = await readDocumentSection(docPath, sectionIndex, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      pendingJumpTarget = targetHeadingId
        ? { id: targetHeadingId, token: ++pendingJumpSeq }
        : null;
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

  function handleJumpHeading(item: TocItem) {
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
    {focusMode}
    {samplesAvailable}
    {busyLabel}
    {dialogPending}
    disabled={loading}
    {isMaximized}
    onOpenFile={handleOpenFile}
    onOpenFolder={handleOpenFolder}
    onOpenSamples={handleOpenSamples}
    onToggleFiles={handleToggleFiles}
    onToggleToc={handleToggleToc}
    onToggleFocusMode={toggleFocusMode}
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
        {workspace}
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
        disabled={loading}
        overlay={filesOverlayMode}
        onClose={() => (showFiles = false)}
        onSelectFile={handleSelectFile}
        onSelectRecent={handleSelectRecent}
        onOpenFile={handleOpenFile}
        onOpenFolder={handleOpenFolder}
        onOpenSamples={handleOpenSamples}
        onChangeTheme={handleChangeTheme}
        onChangePreferences={handleChangePreferences}
        onChangeCloseBehavior={handleChangeCloseBehavior}
        onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
        onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
        onCheckUpdates={() => handleOpenUpdateDialog(true)}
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
              {theme}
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
              onSelectSection={(idx, headingId) => void handleSelectSection(idx, headingId)}
            />
          {/if}

          {#if showToc && activeDocument}
            <TocSidebar
              toc={activeDocument.format === 'pdf' ? (pdfToc ?? []) : activeDocument.toc}
              {activeHeadingId}
              activeSectionIndex={activeDocument.format === 'pdf'
                ? null
                : (activeDocument.section?.index ?? null)}
              overlay={tocOverlayMode}
              onClose={() => (showToc = false)}
              onJump={handleJumpHeading}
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
    onRecheck={() => void runUpdateCheck(false)}
    onInstall={() => void handleInstallUpdate()}
    onOpenRelease={(url) => void handleOpenExternalUrl(url)}
    onClose={() => {
      if (updateDialogPhase !== 'downloading' && updateDialogPhase !== 'installing') {
        updateDialogOpen = false;
      }
    }}
  />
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
</style>
