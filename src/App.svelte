<script module lang="ts">
  /** Backend cancels superseded backlink scans with this STALE error. */
  export function isStaleBacklinksError(err: unknown): boolean {
    const msg = err instanceof Error ? err.message : String(err ?? '');
    return /superseded by a newer navigation request|stale|过期|过时|已取消/i.test(msg);
  }
</script>

<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import type { MobilePdfAction, MobilePdfControls } from './lib/components/PdfView.svelte';
  import { normalizePathKey as normalizeProgressKey, sameDocumentPath as samePathCI } from './lib/pathKey';
  import { buildReadingStatsBookTitles } from './lib/bookCatalog';
  import type { ShelfScrollPositions } from './lib/shelfWindow.svelte';
  import {
    keepOnlyOpenTab,
    loadInitialOpenTabs,
    persistOpenTabs,
    removeOpenTab,
    upsertOpenTab,
  } from './lib/tabSession';
  import type { BookCustomMeta, OpenTargetMode } from './lib/types';
  import {
    ackCloseEvent,
    addBookmark,
    addToShelf,
    batchRemoveLibraryItems,
    batchUpdateBookTags,
    bootstrapSession,
    cancelGracefulExit,
    checkForUpdates,
    clearDictionary,
    clearLibraryRecords,
    clearRecentFiles,
    clearSecondaryDocument,
    closeWorkspaceRoot,
    confirmRelativeMarkdown,
    createAnnotation,
    deleteAnnotation,
    deleteBookmark,
    exportAnnotationsMarkdown,
    exportAuthorizedPdf,
    exportExtractedPdfPages,
    exportSyncBackup,
    finalizeExit,
    getDictionaryInfo,
    hideToTray,
    importSyncBackup,
    installAvailableUpdate,
    listAnnotations,
    listBacklinks,
    listBookmarks,
    listSystemFonts,
    lookupDictionary,
    openAuthorizedTarget,
    openFavoriteFile,
    openInExternalEditor,
    openRecentFile,
    openRelativeMarkdown,
    openSampleWorkspace,
    openExternalUrl,
    openWikilink,
    previewWikilink,
    pickDictionaryFile,
    pickPdfExportTarget,
    pickPdfExtractTarget,
    pickWorkspaceFile,
    pickWorkspaceFolder,
    pruneMissingRecentFiles,
    readDocumentSection,
    readMarkdownFile,
    readSecondaryDocument,
    recordReadingTime,
    refreshActiveDocument,
    refreshActiveWorkspace,
    removeLibraryItem,
    removeRecentFile,
    renameScopedFile,
    resetReadingPosition,
    resetUpdateExitGuard,
    resetWindowBounds,
    resetWindowMode,
    revealInExplorer,
    saveAnnotationsMarkdown,
    saveExportedMedia,
    saveReadingPosition,
    setAnnotationStorage,
    setAutoCheckUpdates,
    setBookTags,
    setBookMetadata,
    setCloseBehavior,
    setRawHtmlPolicy,
    setReaderPreferences,
    setRememberWindowBounds,
    setTheme,
    setWindowMode,
    showMainWindow,
    toggleFavoriteFile,
    trashScopedFile,
    updateAnnotation,
  } from './lib/api';
  import AppSettingsModal from './lib/components/AppSettingsModal.svelte';
  import BorderlessHoverBar from './lib/components/BorderlessHoverBar.svelte';
  import CloseConfirmDialog from './lib/components/CloseConfirmDialog.svelte';
  import ContextMenu, { type ContextMenuItem } from './lib/components/ContextMenu.svelte';
  import DictionaryPopover, {
    clampDictPopoverPosition,
    type DictPopoverAnchorRect,
  } from './lib/components/DictionaryPopover.svelte';
  import ExternalLinkBar from './lib/components/ExternalLinkBar.svelte';
  import ExportPdfDialog, { type ExportPdfSettings } from './lib/components/ExportPdfDialog.svelte';
  import FileTree, { type SidebarContextTarget } from './lib/components/FileTree.svelte';
  import FindBar from './lib/components/FindBar.svelte';
  import GlobalAnnotationsModal from './lib/components/GlobalAnnotationsModal.svelte';
  import LibraryHome from './lib/components/LibraryHome.svelte';
  import OfflineShelfNotice from './lib/components/OfflineShelfNotice.svelte';
  import LockedDragHandle from './lib/components/LockedDragHandle.svelte';
  import MarkdownView from './lib/components/MarkdownView.svelte';
  import MobileActionSheet, {
    type MobileActionSheetItem,
  } from './lib/components/MobileActionSheet.svelte';
  import MobileBottomNav, {
    type MobileHomeTab,
  } from './lib/components/MobileBottomNav.svelte';
  import MobileChrome, { type MobileSheetKind } from './lib/components/MobileChrome.svelte';
  import MobileKnowledgePanel from './lib/components/MobileKnowledgePanel.svelte';
  import MobileReaderSettingsSheet from './lib/components/MobileReaderSettingsSheet.svelte';
  import MobileLibraryView from './lib/mobile/MobileLibraryView.svelte';
  import { isManagedMobileCopy, loadMobileFinished, mobileShelfProgress, saveMobileFinished } from './lib/mobile/mobileLibraryModel';
  import MobileSettingsView from './lib/mobile/MobileSettingsView.svelte';
  import PdfExtractDialog from './lib/components/PdfExtractDialog.svelte';
  import QuickSwitcher from './lib/components/QuickSwitcher.svelte';
  import ReadingStatsModal from './lib/components/ReadingStatsModal.svelte';
  import RenameDialog from './lib/components/RenameDialog.svelte';
  import ShortcutsDialog from './lib/components/ShortcutsDialog.svelte';
  import TabBar from './lib/components/TabBar.svelte';
  import TagEditorModal from './lib/components/TagEditorModal.svelte';
  import BookMetaModal from './lib/components/BookMetaModal.svelte';
  import TocSidebar from './lib/components/TocSidebar.svelte';
  import Toolbar from './lib/components/Toolbar.svelte';
  import TtsFloatingBar from './lib/components/TtsFloatingBar.svelte';
  import UpdateDialog, { type UpdateDialogPhase } from './lib/components/UpdateDialog.svelte';
  import WikilinkPreviewPopover from './lib/components/WikilinkPreviewPopover.svelte';
  import WorkspaceSearchModal from './lib/components/WorkspaceSearchModal.svelte';
  import { copyTextToClipboard } from './lib/clipboard';
  import { getFormatBadgeLabel } from './lib/formats';
  import { exportMermaidToPngBase64, exportSvgDocument } from './lib/enhancers/mermaid';
  import {
    androidConsumePendingIntents,
    androidExitApp,
    androidSetKeepScreenOn,
    androidSetScreenBrightness,
    androidSetSystemBars,
    androidSetVolumeKeyPaging,
    importIncomingContentUris,
    listenAndroidBack,
    listenAndroidIntent,
    listenAndroidVolumeKey,
    resolveAndroidSystemBarStyle,
  } from './lib/androidBridge';
  import {
    detectMobileMode,
    loadMobileReaderPrefs,
    saveMobileReaderPrefs,
    type MobileReaderPrefs,
  } from './lib/platform';
  import { getLocalDateKey } from './lib/readingStats';
  import { applyPaperTheme } from './lib/themePresets';
  import { createTtsController, type TtsController, type TtsState, type TtsVoiceOption } from './lib/tts';
  import {
    buildReaderFontStack,
    buildUiFontScale,
    buildUiFontStack,
    DEFAULT_READER_PREFERENCES,
    DEFAULT_UI_FONT_SIZE,
  } from './lib/typography';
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
    subscribeWindowModeChanged,
    subscribeWindowResized,
    subscribeWorkspaceChanged,
    toggleMaximizeWindow,
  } from './lib/window';
  import {
    DEFAULT_WINDOW_MODE,
    clampBackgroundOpacity,
    clampFullOpacity,
    hasActiveWindowMode,
    resolveEffectiveMobileMode,
    sanitizeWindowModeSnapshot,
    shouldEnableLowBgTextHalo,
  } from './lib/windowMode';
  import type {
    Annotation,
    AnnotationAnchor,
    AnnotationStorageMode,
    BacklinkEntry,
    BookmarkEntry,
    CloseBehavior,
    DictionaryEntry,
    DictionaryInfo,
    DictionaryLookupResponse,
    DocumentSectionInfo,
    FavoriteEntry,
    FileMutationResponse,
    HighlightColor,
    InstallKind,
    LibraryBookItem,
    LightboxMedia,
    OpenDocumentTab,
    PdfExtractPagePayload,
    PendingRelativePrompt,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingPosition,
    ReadingStats,
    RecentEntry,
    RenderedDocument,
    RightSidebarTab,
    SearchHit,
    ThemeMode,
    TocItem,
    UpdateAvailableInfo,
    UpdateProgressEvent,
    ViewStage,
    WikilinkPreview,
    WindowModePatch,
    WindowModeSnapshot,
    WorkspaceChangedEvent,
    WorkspaceSnapshot,
    WorkspaceNode,
    RefreshWorkspacesResponse,
    ShelfTarget,
  } from './lib/types';

  const TOC_BREAKPOINT = 1120;
  const FILES_BREAKPOINT = 920;
  const SIDEBAR_WIDTH_KEY = 'reed:sidebar-width';
  const DEFAULT_SIDEBAR_WIDTH = 244;
  const MIN_SIDEBAR_WIDTH = 196;
  const MAX_SIDEBAR_WIDTH = 420;
  const SPLIT_RATIO_KEY = 'reed:split-ratio';
  const SPLIT_BREAKPOINT = 900;

  function loadInitialSplitRatio(): number {
    try {
      const raw = window.localStorage.getItem(SPLIT_RATIO_KEY);
      if (!raw) return 0.5;
      const parsed = Number.parseFloat(raw);
      if (Number.isFinite(parsed)) {
        return Math.min(0.7, Math.max(0.3, parsed));
      }
    } catch {
      // Ignore storage errors
    }
    return 0.5;
  }

  function loadInitialSidebarWidth(): number {
    try {
      const raw = window.localStorage.getItem(SIDEBAR_WIDTH_KEY);
      if (!raw) return DEFAULT_SIDEBAR_WIDTH;
      const parsed = Number.parseInt(raw, 10);
      if (Number.isFinite(parsed)) {
        return Math.min(MAX_SIDEBAR_WIDTH, Math.max(MIN_SIDEBAR_WIDTH, parsed));
      }
    } catch {
      // Ignore storage errors
    }
    return DEFAULT_SIDEBAR_WIDTH;
  }

  let loading = $state(true);
  let viewStage = $state<ViewStage>('library');
  let readingProgress = $state<Record<string, number>>({});
  let appSettingsOpen = $state(false);
  let librarySelectedFolder = $state<string | null>(null);
  let busyLabel = $state<string | null>(null);
  let dialogPending = $state(false);
  let reconnectPrompt = $state<{ before: string; after: string; resolve: (allow: boolean) => void } | null>(null);
  let errorMessage = $state<string | null>(null);
  let positionSaveError = $state<string | null>(null);
  let retryingPositions = $state(false);
  let pendingRelativePrompt = $state<PendingRelativePrompt | null>(null);

  let theme = $state<ThemeMode>('system');
  let preferences = $state<ReaderPreferences>({ ...DEFAULT_READER_PREFERENCES });
  let windowMode = $state<WindowModeSnapshot>({ ...DEFAULT_WINDOW_MODE });
  let windowLockBanner = $state<string | null>(null);
  let windowLockBannerTimer: ReturnType<typeof setTimeout> | null = null;
  let windowModeSaveChain: Promise<void> = Promise.resolve();
  let windowModeSeq = 0;
  let exportPdfOpen = $state(false);
  let printingPdf = $state(false);
  let closeBehavior = $state<CloseBehavior>('ask');
  let rawHtmlPolicy = $state<RawHtmlPolicy>('omit');
  let annotationStorage = $state<AnnotationStorageMode>('app-data');
  let backupBusy = $state(false);
  let autoCheckUpdates = $state(true);
  let rememberWindowBounds = $state(true);
  let appVersion = $state('0.0.0');
  let installKind = $state<InstallKind>('dev');
  let hostIsMobile = $state(false);
  let mobileLibraryRoot = $state<string>();
  const shelfScrollPositions: ShelfScrollPositions = new Map();
  let mobileChromeVisible = $state(true);
  let mobileBottomHeight = $state(0);
  let mobileSheet = $state<MobileSheetKind>(null);
  let mobileHomeTab = $state<MobileHomeTab>('shelf');
  let knowledgeQuery = $state('');
  let knowledgeScope = $state<'notes' | 'text'>('notes');
  let mobilePrefs = $state<MobileReaderPrefs>(loadMobileReaderPrefs());
  let mobileActionTarget = $state<{ item: LibraryBookItem; inRecent: boolean } | null>(null);
  let mobileFinished = $state.raw<ReadonlySet<string>>(new Set());
  const mobileProgress = $derived(mobileShelfProgress(readingProgress, mobileFinished));
  let mobileLibraryViewRef = $state<MobileLibraryView | null>(null);
  let mobileBatchSelecting = $state(false);
  let lastAndroidBackPressAt = 0;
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
  let globalAnnotationsOpen = $state(false);
  let readingStatsOpen = $state(false);

  const readingStatsBookTitles = $derived.by(() =>
    buildReadingStatsBookTitles(recentFiles, bookMetadata),
  );

  let openTabs = $state<OpenDocumentTab[]>(loadInitialOpenTabs());

  $effect(() => {
    const doc = activeDocument;
    if (!doc?.path || isGuidePath(doc.path)) return;
    const entry: OpenDocumentTab = {
      path: doc.path,
      title: doc.title || doc.fileName || doc.path,
      fileName: doc.fileName || doc.path,
      format: doc.format,
    };
    // Only a document change should register a tab. Closing A mutates openTabs
    // while A is still displayed until the asynchronous switch to B finishes.
    const next = untrack(() => upsertOpenTab(openTabs, entry));
    if (next) {
      openTabs = next;
      persistOpenTabs(next);
    }
  });

  async function handleSelectTab(path: string) {
    if (loading || printingPdf || !path) return;
    if (canReuseDocument(path)) return;
    const inFav = favoriteFiles.some((f) => samePathCI(f.path, path));
    const inRecent = recentFiles.some((r) => samePathCI(r.path, path));
    await openFromSwitcher(inFav ? 'favorite' : inRecent ? 'recent' : 'workspace', path);
  }

  async function handleCloseTab(path: string) {
    if (loading || printingPdf) return;
    const previous = openTabs;
    const result = removeOpenTab(previous, path, activeDocument?.path);
    if (!result.changed) return;
    openTabs = result.tabs;
    persistOpenTabs(result.tabs);
    if (result.nextActivePath) {
      await handleSelectTab(result.nextActivePath);
      // A failed read leaves the old document on screen. Restore its tab too.
      if (samePathCI(activeDocument?.path, path)) {
        openTabs = previous;
        persistOpenTabs(previous);
      }
    }
  }

  function handleCloseOtherTabs(keepPath: string) {
    const kept = keepOnlyOpenTab(openTabs, keepPath);
    openTabs = kept;
    persistOpenTabs(kept);
  }

  // v1.7.0: Wikilink hover preview popover
  let wikilinkPreviewOpen = $state(false);
  let wikilinkPreviewTarget = $state<string | null>(null);
  let wikilinkPreviewData = $state<WikilinkPreview | null>(null);
  let wikilinkPreviewLoading = $state(false);
  let wikilinkPreviewError = $state<string | null>(null);
  let wikilinkPreviewRect = $state<DOMRect | null>(null);
  let wikilinkPreviewShowTimer: ReturnType<typeof setTimeout> | null = null;
  let wikilinkPreviewHideTimer: ReturnType<typeof setTimeout> | null = null;
  let wikilinkPreviewSeq = 0;
  const wikilinkPreviewCache = new Map<string, WikilinkPreview>();

  function clearWikilinkPreviewTimers() {
    if (wikilinkPreviewShowTimer !== null) {
      clearTimeout(wikilinkPreviewShowTimer);
      wikilinkPreviewShowTimer = null;
    }
    if (wikilinkPreviewHideTimer !== null) {
      clearTimeout(wikilinkPreviewHideTimer);
      wikilinkPreviewHideTimer = null;
    }
  }

  function closeWikilinkPreview() {
    clearWikilinkPreviewTimers();
    wikilinkPreviewSeq += 1;
    wikilinkPreviewOpen = false;
    wikilinkPreviewTarget = null;
    wikilinkPreviewData = null;
    wikilinkPreviewLoading = false;
    wikilinkPreviewError = null;
    wikilinkPreviewRect = null;
  }

  function handleHoverWikilink(target: string, rect: DOMRect) {
    if (mobileMode || !activeDocument?.path || !target.trim()) return;
    if (wikilinkPreviewHideTimer !== null) {
      clearTimeout(wikilinkPreviewHideTimer);
      wikilinkPreviewHideTimer = null;
    }
    if (wikilinkPreviewShowTimer !== null) {
      clearTimeout(wikilinkPreviewShowTimer);
      wikilinkPreviewShowTimer = null;
    }
    const basePath = activeDocument.path;
    const cacheKey = `${normalizeProgressKey(basePath)}||${target.trim()}`;
    wikilinkPreviewShowTimer = setTimeout(() => {
      wikilinkPreviewShowTimer = null;
      wikilinkPreviewTarget = target;
      wikilinkPreviewRect = rect;
      wikilinkPreviewOpen = true;
      const seq = ++wikilinkPreviewSeq;
      const cached = wikilinkPreviewCache.get(cacheKey);
      if (cached) {
        wikilinkPreviewData = cached;
        wikilinkPreviewLoading = false;
        wikilinkPreviewError = null;
        return;
      }
      wikilinkPreviewData = null;
      wikilinkPreviewLoading = true;
      wikilinkPreviewError = null;
      void previewWikilink(basePath, target)
        .then((res) => {
          if (seq !== wikilinkPreviewSeq) return;
          wikilinkPreviewCache.set(cacheKey, res);
          wikilinkPreviewData = res;
          wikilinkPreviewLoading = false;
        })
        .catch((err) => {
          if (seq !== wikilinkPreviewSeq) return;
          wikilinkPreviewLoading = false;
          wikilinkPreviewError = err instanceof Error ? err.message : String(err);
        });
    }, 280);
  }

  function scheduleCloseWikilinkPreview() {
    if (wikilinkPreviewShowTimer !== null) {
      clearTimeout(wikilinkPreviewShowTimer);
      wikilinkPreviewShowTimer = null;
    }
    if (wikilinkPreviewHideTimer !== null) {
      clearTimeout(wikilinkPreviewHideTimer);
    }
    wikilinkPreviewHideTimer = setTimeout(() => {
      closeWikilinkPreview();
    }, 180);
  }

  function cancelCloseWikilinkPreview() {
    if (wikilinkPreviewHideTimer !== null) {
      clearTimeout(wikilinkPreviewHideTimer);
      wikilinkPreviewHideTimer = null;
    }
  }

  let wikilinkCacheDocRef: RenderedDocument | null = null;
  $effect(() => {
    const current = activeDocument;
    if (current === wikilinkCacheDocRef) return;
    wikilinkCacheDocRef = current;
    wikilinkPreviewCache.clear();
    closeWikilinkPreview();
  });
  let workspaceSearchInitialQuery = $state('');
  let workspaceSearchRootFilter = $state<string | null>(null);
  let rightTab = $state<RightSidebarTab>('toc');
  let documentAnnotations = $state<Annotation[]>([]);
  let documentBookmarks = $state<BookmarkEntry[]>([]);
  let bookmarkDocSeq = 0;
  let loadedBookmarkKey: string | null = null;
  let bookTags = $state<Record<string, string[]>>({});
  let bookMetadata = $state<Record<string, BookCustomMeta>>({});
  let readingStats = $state<ReadingStats>({
    totalSeconds: 0,
    dailySeconds: {},
    documentSeconds: {},
  });
  let systemFonts = $state<string[]>([]);
  let systemFontsLoaded = false;
  let tagEditorTarget = $state<{ path: string; title: string; tags: string[] } | null>(null);
  let tagEditorBusy = $state(false);
  let metaEditorTarget = $state<{ path: string; title: string; meta: BookCustomMeta } | null>(null);
  let metaEditorBusy = $state(false);
  let autoScrollActive = $state(false);
  let autoScrollSpeed = $state(loadInitialAutoScrollSpeed());
  let autoScrollRaf: number | null = null;
  let autoScrollLastTs = 0;
  let autoScrollAccum = 0;
  let readingTickAccum = 0;
  let readingTickPath: string | null = null;
  let readingStatsSeq = 0;
  let ttsController: TtsController | null = null;
  let ttsVoices = $state<TtsVoiceOption[]>([]);
  let ttsState = $state<TtsState>({
    supported: false,
    speaking: false,
    paused: false,
    rate: 1.0,
    voiceURI: '',
    currentIndex: 0,
    totalBlocks: 0,
  });
  let activeAnnotationId = $state<string | null>(null);
  let orphanedAnnotationIds = $state<Set<string>>(new Set());
  let annotationExportBusy = $state(false);
  let annotationDocSeq = 0;
  let loadedAnnotationKey: string | null = null;
  let annotationsLoadedKey = $state<string | null>(null);
  let annotationOpChain: Promise<void> = Promise.resolve();
  let pdfCurrentPage = $state(1);
  let splitOpen = $state(false);
  let secondaryDocument = $state.raw<RenderedDocument | null>(null);
  let secondaryInitialPosition = $state<ReadingPosition | null>(null);
  let secondaryLoading = $state(false);
  let secondaryPendingPath: string | null = null;
  let splitRatio = $state(loadInitialSplitRatio());
  let resizingSplit = $state(false);
  let splitResizeStartX = 0;
  let splitResizeStartRatio = 0.5;
  let splitRequestSeq = 0;
  let splitCanvasBodyEl = $state<HTMLDivElement | null>(null);
  let splitViewRef = $state<MarkdownView | null>(null);
  let mobileSentinelActive = false;
  let ignoringNextPopState = false;
  let ignoringPopStateTimer: ReturnType<typeof setTimeout> | null = null;
  let lastMobileLayerCount = 0;

  function clearIgnorePopStateTimer() {
    if (ignoringPopStateTimer !== null) {
      clearTimeout(ignoringPopStateTimer);
      ignoringPopStateTimer = null;
    }
  }

  function markIgnoreNextPopState() {
    ignoringNextPopState = true;
    clearIgnorePopStateTimer();
    ignoringPopStateTimer = setTimeout(() => {
      ignoringNextPopState = false;
      ignoringPopStateTimer = null;
    }, 400);
  }
  let pendingSearchJump = $state<{
    path: string;
    line: number;
    sectionIndex: number | null;
    page: number | null;
    query: string;
    caseSensitive: boolean;
  } | null>(null);
  let pendingAnnotationJump = $state<{
    path: string;
    id: string;
    sectionIndex: number | null;
    page?: number | null;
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
  let unavailableTargets = $state<ShelfTarget[]>([]);
  let refreshingShelf = $state(false);
  // Raw state keeps the externally produced document objects un-proxied so identity
  // comparisons (e.g. MarkdownView's `renderReadyForDoc === doc`, export snapshot checks)
  // stay reliable. Documents are always replaced wholesale, never mutated in place.
  let activeDocument = $state.raw<RenderedDocument | null>(null);
  let initialPosition = $state<ReadingPosition | null>(null);
  let favoriteFiles = $state<FavoriteEntry[]>([]);
  let recentFiles = $state<RecentEntry[]>([]);
  let sidebarWidth = $state(loadInitialSidebarWidth());
  let resizingSidebar = $state(false);
  let sidebarResizeStartX = 0;
  let sidebarResizeStartW = DEFAULT_SIDEBAR_WIDTH;
  let samplesAvailable = $state(false);

  const activeIsFavorite = $derived(
    activeDocument?.path
      ? favoriteFiles.some((item) => samePathCI(item.path, activeDocument?.path))
      : false,
  );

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
    getCurrentPage: () => number;
    getTotalPages: () => number;
    getMobileControls: () => MobilePdfControls;
    runMobileAction: (action: MobilePdfAction) => void;
    stepPage?: (delta: 1 | -1) => void;
    extractSelectionPageAnchor: () => AnnotationAnchor | null;
    jumpToPage: (pageNumber: number) => void;
    jumpToAnnotation?: (annotationId: string) => boolean;
    jumpToCheckpoint: (pageNumber: number, pageOffsetRatio: number | null) => void;
    jumpToOutline: (item: TocItem) => void;
    scrollByPixels?: (dy: number) => boolean;
    runFind: (
      query: string,
      caseSensitive: boolean,
      shouldScroll?: boolean,
    ) => Promise<{ total: number; current: number }>;
    stepFind: (delta: 1 | -1) => Promise<{ total: number; current: number }>;
    clearFind: () => void;
    renderPagesForExtract: (
      pageNumbers: number[],
      scale: number,
      onProgress: (done: number, total: number) => void,
      isCancelled: () => boolean,
    ) => Promise<PdfExtractPagePayload[]>;
  };

  let markdownView = $state<MarkdownView | null>(null);
  let PdfViewComp = $state<PdfViewComponent | null>(null);
  let pdfView = $state<PdfViewHandle | null>(null);
  let pdfLoadFailed = $state(false);
  let pdfLoadPromise: Promise<void> | null = null;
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
  let annotationStorageSeq = 0;
  let annotationStorageSaveChain: Promise<void> = Promise.resolve();
  let lastCommittedAnnotationStorage: AnnotationStorageMode = 'app-data';
  let autoCheckSeq = 0;
  let autoCheckSaveChain: Promise<void> = Promise.resolve();
  let lastCommittedRawHtmlPolicy: RawHtmlPolicy = 'omit';
  let queuedNativeExit: { generation: number | null } | null = null;
  let pendingJumpTarget = $state<{
    id?: string | null;
    line?: number | null;
    blockId?: string | null;
    token: number;
  } | null>(null);
  let pendingJumpSeq = 0;
  let consumedLaunchToken: number | null = null;
  let androidViewSeq = 0;
  let androidStageSeq = 0;
  let androidShareQueue = Promise.resolve();
  let queuedAuthorizedTarget: { token: number; mode: OpenTargetMode } | null = null;

  // v1.5.0: Backlinks, LOG Tail, PDF Extract, Offline Dictionary
  let documentBacklinks = $state<BacklinkEntry[]>([]);
  let backlinksLoading = $state(false);
  let backlinksSeq = 0;
  let loadedBacklinksKey: string | null = null;
  let logTailEnabled = $state(false);
  let logTailPaused = $state(false);
  let logTailPrevDocKey: string | null = null;
  let pdfExtractOpen = $state(false);
  let pdfExtractBusy = $state(false);
  let pdfExtractProgress = $state<{ done: number; total: number } | null>(null);
  let pdfExtractError = $state<string | null>(null);
  let pdfExtractCancelled = false;
  let pdfExtractRunSeq = 0;
  let pdfExtractPickPending = $state(false);
  let pdfExtractContext = $state<{ currentPage: number; totalPages: number }>({
    currentPage: 1,
    totalPages: 1,
  });
  let dictionaryInfo = $state<DictionaryInfo | null>(null);
  let dictInfoSeq = 0;
  let pendingExternalUrl = $state<string | null>(null);
  let dictLookupSeq = 0;
  let lastDictPopoverSize: { width: number; height: number } | null = null;
  let dictionaryPopover = $state<{
    open: boolean;
    x: number;
    y: number;
    query: string;
    loading: boolean;
    response: DictionaryLookupResponse | null;
    error: string | null;
    anchor: AnnotationAnchor | null;
    anchorRect: DictPopoverAnchorRect | null;
    docPath: string | null;
  }>({
    open: false,
    x: 24,
    y: 72,
    query: '',
    loading: false,
    response: null,
    error: null,
    anchor: null,
    anchorRect: null,
    docPath: null,
  });

  const filesOverlayMode = $derived(viewportWidth < FILES_BREAKPOINT);
  const tocOverlayMode = $derived(viewportWidth < TOC_BREAKPOINT);
  const mobileMode = $derived(
    resolveEffectiveMobileMode(
      hostIsMobile,
      windowMode.borderless,
      detectMobileMode(false, viewportWidth),
    ),
  );
  const hasActiveDrawer = $derived(
    !windowMode.borderless &&
      ((showFiles && filesOverlayMode) || (showToc && tocOverlayMode && !!activeDocument)),
  );
  const isLibraryStage = $derived(!windowMode.borderless && viewStage === 'library');

  const mobileShelfCount = $derived.by(() => {
    let count = 0;
    const walk = (nodes: { isDir: boolean; children: typeof nodes }[]) => {
      for (const n of nodes) {
        if (n.isDir) walk(n.children);
        else count += 1;
      }
    };
    for (const ws of workspaces) {
      walk(ws.tree);
    }
    return count;
  });

  const anyOverlayModalOpen = $derived(
    reconnectPrompt !== null ||
      mobileActionTarget !== null ||
      appSettingsOpen ||
      globalAnnotationsOpen ||
      readingStatsOpen ||
      workspaceSearchOpen ||
      quickSwitcherOpen ||
      shortcutsOpen ||
      metaEditorTarget !== null ||
      tagEditorTarget !== null ||
      renameTarget !== null ||
      closeDialogOpen ||
      updateDialogOpen ||
      exportPdfOpen ||
      pdfExtractOpen,
  );

  function handleChangeMobilePrefs(next: MobileReaderPrefs) {
    mobilePrefs = next;
    saveMobileReaderPrefs(next);
  }

  let prefersDark = $state(false);
  $effect(() => {
    if (!mobileMode || typeof window.matchMedia !== 'function') return;
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const sync = () => { prefersDark = media.matches; };
    sync();
    media.addEventListener('change', sync);
    return () => media.removeEventListener('change', sync);
  });

  $effect(() => {
    if (!hostIsMobile) return;
    const immersive =
      !isLibraryStage &&
      mobilePrefs.immersiveReading &&
      !mobileChromeVisible &&
      mobileSheet === null &&
      !findOpen &&
      !dictionaryPopover.open &&
      !anyOverlayModalOpen;
    void androidSetSystemBars(
      resolveAndroidSystemBarStyle(
        theme,
        preferences.paperPreset,
        preferences.customThemeColors,
        immersive,
        prefersDark,
      ),
    );
  });

  $effect(() => {
    if (!hostIsMobile) return;
    void androidSetKeepScreenOn(!isLibraryStage && mobilePrefs.keepScreenOn);
  });

  $effect(() => {
    if (!hostIsMobile) return;
    void androidSetScreenBrightness(isLibraryStage ? null : mobilePrefs.screenBrightness);
  });

  $effect(() => {
    if (!hostIsMobile) return;
    void androidSetVolumeKeyPaging(
      !isLibraryStage &&
        mobilePrefs.volumeKeyPaging &&
        !ttsState.speaking &&
        !anyOverlayModalOpen &&
        mobileSheet === null &&
        !findOpen &&
        !dictionaryPopover.open,
    );
  });

  $effect(() => {
    globalThis.document.documentElement.setAttribute('data-theme', theme);
    applyPaperTheme(
      globalThis.document.documentElement,
      preferences.paperPreset,
      preferences.customThemeColors,
    );
  });

  $effect(() => {
    const root = globalThis.document.documentElement;
    const style = root.style;
    if (mobileMode) {
      root.setAttribute('data-transparency', 'off');
      root.setAttribute('data-low-bg-opacity', 'false');
      root.setAttribute('data-text-halo', 'false');
      root.setAttribute('data-borderless', 'false');
      root.setAttribute('data-window-locked', 'false');
      return;
    }
    root.setAttribute('data-transparency', windowMode.transparencyMode);
    style.setProperty('--reed-bg-opacity', `${windowMode.backgroundOpacity}%`);
    style.setProperty('--reed-full-opacity', String(windowMode.fullOpacity / 100));
    root.setAttribute(
      'data-low-bg-opacity',
      shouldEnableLowBgTextHalo(windowMode) ? 'true' : 'false',
    );
    root.setAttribute('data-text-halo', windowMode.textHalo ? 'true' : 'false');
    root.setAttribute('data-borderless', windowMode.borderless ? 'true' : 'false');
    root.setAttribute('data-window-locked', windowMode.windowLocked ? 'true' : 'false');
  });

  $effect(() => {
    const rootStyle = globalThis.document.documentElement.style;
    const rootEl = globalThis.document.documentElement;
    rootStyle.setProperty('--reader-font-size', `${preferences.fontSize}px`);
    rootStyle.setProperty('--reader-line-height', String(preferences.lineHeight));
    rootStyle.setProperty('--reader-max-width', `${preferences.contentWidth}px`);
    rootStyle.setProperty('--reader-paragraph-spacing', `${preferences.paragraphSpacing ?? 1.05}em`);
    rootStyle.setProperty(
      '--reader-font-family',
      buildReaderFontStack(preferences.fontFamily ?? 'system', preferences.customFontFamily ?? ''),
    );
    rootStyle.setProperty(
      '--ui-font-family',
      buildUiFontStack(
        preferences.uiFontFamily ?? 'system',
        preferences.customUiFontFamily ?? '',
      ),
    );
    rootStyle.setProperty(
      '--ui-font-scale',
      String(buildUiFontScale(preferences.uiFontSize ?? DEFAULT_UI_FONT_SIZE)),
    );
    rootEl.setAttribute('data-paragraph-indent', preferences.paragraphIndent ? 'true' : 'false');
    rootEl.setAttribute('data-cjk-spacing', preferences.cjkSpacing ? 'true' : 'false');
  });

  const typographyKey = $derived(
    `${preferences.fontSize}|${preferences.lineHeight}|${preferences.contentWidth}|${preferences.paragraphSpacing ?? 1.05}|${preferences.fontFamily ?? 'system'}|${preferences.customFontFamily ?? ''}|${preferences.readingLayout ?? 'scroll'}|${preferences.paragraphIndent ? '1' : '0'}|${preferences.cjkSpacing ? '1' : '0'}|${preferences.chineseVariant ?? 'original'}`,
  );

  function loadInitialAutoScrollSpeed(): number {
    try {
      const raw = Number(window.localStorage.getItem('reed:auto-scroll-speed'));
      if (Number.isFinite(raw) && raw >= 1 && raw <= 10) return Math.round(raw);
    } catch {
      // Ignore storage errors
    }
    return 3;
  }

  function handleChangeAutoScrollSpeed(speed: number) {
    const clamped = Math.min(10, Math.max(1, Math.round(speed)));
    autoScrollSpeed = clamped;
    try {
      window.localStorage.setItem('reed:auto-scroll-speed', String(clamped));
    } catch {
      // Ignore storage errors
    }
  }

  function stopAutoScroll() {
    autoScrollActive = false;
    autoScrollAccum = 0;
    autoScrollLastTs = 0;
    if (autoScrollRaf !== null) {
      cancelAnimationFrame(autoScrollRaf);
      autoScrollRaf = null;
    }
  }

  function toggleAutoScroll() {
    if (isLibraryStage || !activeDocument) return;
    if (activeDocument.format !== 'pdf' && (preferences.readingLayout ?? 'scroll') !== 'scroll') {
      showToast('自动滚屏仅在滚动模式下可用');
      return;
    }
    if (autoScrollActive) {
      stopAutoScroll();
    } else {
      autoScrollActive = true;
      autoScrollAccum = 0;
      autoScrollLastTs = 0;
    }
  }

  function flushReadingTimeDelta(targetPath?: string | null): Promise<void> {
    const pathToFlush = targetPath ?? readingTickPath;
    const secs = Math.floor(readingTickAccum);
    if (!pathToFlush || secs <= 0) {
      readingTickAccum = 0;
      return Promise.resolve();
    }
    readingTickAccum = 0;
    const dateKey = getLocalDateKey();
    const reqSeq = ++readingStatsSeq;
    return recordReadingTime(pathToFlush, dateKey, secs)
      .then((updated) => {
        if (reqSeq === readingStatsSeq) {
          readingStats = updated;
        }
      })
      .catch(() => {
        // Ignore transient reading stats errors
      });
  }

  async function ensureSystemFontsLoaded() {
    if (systemFontsLoaded) return;
    systemFontsLoaded = true;
    try {
      systemFonts = await listSystemFonts();
    } catch {
      systemFontsLoaded = false;
    }
  }

  let ttsUsesAndroidNative = false;

  function ensureTtsController(): TtsController {
    if (!ttsController || (hostIsMobile && !ttsUsesAndroidNative)) {
      ttsController?.destroy();
      ttsUsesAndroidNative = hostIsMobile;
      ttsController = createTtsController(
        (next) => {
          ttsState = next;
        },
        { preferAndroidNative: hostIsMobile },
      );
      ttsVoices = ttsController.getVoices();
      if (hostIsMobile) {
        void ttsController.refreshVoices().then((v) => {
          ttsVoices = v;
        });
      }
    }
    return ttsController;
  }

  function handleToggleTts() {
    if (isLibraryStage || !activeDocument || activeDocument.format === 'pdf') return;
    const ctrl = ensureTtsController();
    ttsVoices = ctrl.getVoices();
    if (ttsState.speaking || ttsState.paused) {
      ctrl.stop();
      return;
    }
    const article = markdownView?.getArticleElement();
    if (!article) return;
    stopAutoScroll();
    const ok = ctrl.start(article, 0);
    if (!ok) {
      showToast(ttsState.supported ? '当前文档没有可朗读正文' : '当前系统不支持本地语音朗读');
    }
  }

  $effect(() => {
    if (!autoScrollActive || isLibraryStage || !activeDocument) {
      if (autoScrollRaf !== null) {
        cancelAnimationFrame(autoScrollRaf);
        autoScrollRaf = null;
      }
      return;
    }
    if (activeDocument.format !== 'pdf' && (preferences.readingLayout ?? 'scroll') !== 'scroll') {
      stopAutoScroll();
      return;
    }
    const step = (ts: number) => {
      if (!autoScrollActive) return;
      if (autoScrollLastTs === 0) {
        autoScrollLastTs = ts;
      }
      const dt = Math.min(0.2, Math.max(0, (ts - autoScrollLastTs) / 1000));
      autoScrollLastTs = ts;
      const pxPerSec = 15 + (autoScrollSpeed - 1) * 18;
      autoScrollAccum += pxPerSec * dt;
      if (autoScrollAccum >= 1) {
        const dy = Math.floor(autoScrollAccum);
        autoScrollAccum -= dy;
        const canContinue =
          activeDocument?.format === 'pdf'
            ? (pdfView?.scrollByPixels?.(dy) ?? false)
            : (markdownView?.scrollByPixels?.(dy) ?? false);
        if (!canContinue) {
          stopAutoScroll();
          return;
        }
      }
      autoScrollRaf = requestAnimationFrame(step);
    };
    autoScrollRaf = requestAnimationFrame(step);
    return () => {
      if (autoScrollRaf !== null) {
        cancelAnimationFrame(autoScrollRaf);
        autoScrollRaf = null;
      }
    };
  });

  $effect(() => {
    if (isLibraryStage || !activeDocument?.path) {
      if (readingTickPath && readingTickAccum > 0) {
        flushReadingTimeDelta(readingTickPath);
      }
      readingTickPath = null;
      return;
    }
    const currentPath = activeDocument.path;
    if (readingTickPath && !samePathCI(readingTickPath, currentPath)) {
      flushReadingTimeDelta(readingTickPath);
    }
    readingTickPath = currentPath;
    const timer = setInterval(() => {
      if (globalThis.document.hidden || isLibraryStage || !activeDocument?.path) return;
      readingTickAccum += 5;
      if (readingTickAccum >= 30) {
        flushReadingTimeDelta(currentPath);
      }
    }, 5_000);
    return () => {
      clearInterval(timer);
      void flushReadingTimeDelta(currentPath);
    };
  });

  const allExistingBookTags = $derived.by(() => {
    const s = new Set<string>();
    for (const tags of Object.values(bookTags)) {
      for (const t of tags) {
        if (t.trim()) s.add(t.trim());
      }
    }
    return Array.from(s).sort((a, b) => a.localeCompare(b, 'zh-CN'));
  });

  const defaultBookmarkLabel = $derived.by(() => {
    if (!activeDocument) return '书签';
    const pct = Math.round(Math.min(1, Math.max(0, progress)) * 100);
    if (activeDocument.format === 'pdf') {
      return `第 ${pdfCurrentPage} 页 (${pct}%)`;
    }
    const heading = activeHeadingId
      ? activeDocument.toc.find((t) => t.id === activeHeadingId)?.title
      : null;
    if (heading) return heading.slice(0, 40);
    if (activeDocument.section) {
      return `${activeDocument.section.title || `第 ${activeDocument.section.index + 1} 节`} (${pct}%)`.slice(0, 40);
    }
    return `${activeDocument.title} (${pct}%)`.slice(0, 40);
  });

  $effect(() => {
    if (activeDocument?.format !== 'pdf') {
      pdfToc = null;
    }
  });

  $effect(() => {
    const isPdf = activeDocument?.format === 'pdf';
    const needsPdf = isPdf || (splitOpen && secondaryDocument?.format === 'pdf');
    if (!needsPdf) {
      return;
    }
    if (PdfViewComp || pdfLoadFailed || pdfLoadPromise) return;
    pdfLoadPromise = import('./lib/components/PdfView.svelte')
      .then((mod) => {
        PdfViewComp = mod.default;
      })
      .catch((err) => {
        pdfLoadFailed = true;
        errorMessage = err instanceof Error ? err.message : String(err);
      })
      .finally(() => {
        pdfLoadPromise = null;
      });
  });

  async function flushPendingPreferenceSaves(timeoutMs = 1000): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      await Promise.race([
        Promise.allSettled([
          themeSaveChain,
          prefsSaveChain,
          windowModeSaveChain,
          closeBehaviorSaveChain,
          rawHtmlSaveChain,
          annotationStorageSaveChain,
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

  function updateReadingProgress(
    path: string,
    scrollRatio: number,
    section?: DocumentSectionInfo | null,
  ) {
    const clamped = Number.isFinite(scrollRatio) ? Math.min(1, Math.max(0, scrollRatio)) : 0;
    const overall =
      section && section.total > 1
        ? Math.min(1, Math.max(0, (section.index + clamped) / section.total))
        : clamped;
    const key = normalizeProgressKey(path);
    readingProgress = { ...readingProgress, [key]: overall };
  }

  // Only the most recent attempt for a document may change its retry state.
  // The host also orders commits, including explicit progress resets.
  const positionAttempts = new Map<string, object>();
  const failedPositions = new Map<string, { path: string; position: ReadingPosition; message: string }>();

  function refreshPositionError() {
    const first = failedPositions.values().next().value;
    positionSaveError = first
      ? `${failedPositions.size} 篇阅读进度未保存（${first.path.split(/[\\/]/).pop()}）：${first.message}`
      : null;
  }

  async function persistPosition(path: string, position: ReadingPosition, flush: boolean) {
    const key = normalizeProgressKey(path);
    const attempt = {};
    positionAttempts.set(key, attempt);
    failedPositions.delete(key);
    try {
      await saveReadingPosition(path, position, flush);
    } catch (err) {
      if (positionAttempts.get(key) === attempt) {
        const message = err instanceof Error ? err.message : String(err);
        failedPositions.set(key, { path, position, message });
      }
    } finally {
      if (positionAttempts.get(key) === attempt) {
        positionAttempts.delete(key);
        refreshPositionError();
      }
    }
  }

  async function retryFailedPositions() {
    if (retryingPositions) return;
    retryingPositions = true;
    try {
      await Promise.all([...failedPositions.values()].map((entry) =>
        persistPosition(entry.path, entry.position, true),
      ));
    } finally {
      retryingPositions = false;
    }
  }

  async function flushCurrentPosition(): Promise<string | null> {
    const path = activeDocument?.path;
    const section = activeDocument?.section ?? null;
    const pos =
      activeDocument?.format === 'pdf'
        ? pdfView?.captureCurrentPosition()
        : markdownView?.captureCurrentPosition();
    const writes: Promise<void>[] = [flushReadingTimeDelta()];
    if (path && pos) {
      initialPosition = pos;
      updateReadingProgress(path, pos.scrollRatio, section);
      writes.push(persistPosition(path, pos, true));
    }
    if (failedPositions.size) writes.push(retryFailedPositions());
    await Promise.all(writes);
    return positionSaveError;
  }

  onMount(() => {
    let active = true;
    let prevWidth = window.innerWidth;

    const onResize = () => {
      const nextWidth = window.innerWidth;
      viewportWidth = nextWidth;

      if (prevWidth >= TOC_BREAKPOINT && nextWidth < TOC_BREAKPOINT) {
        showToc = false;
      } else if (
        prevWidth < TOC_BREAKPOINT &&
        nextWidth >= TOC_BREAKPOINT &&
        !focusMode &&
        !windowMode.borderless
      ) {
        showToc = true;
      }

      if (prevWidth >= FILES_BREAKPOINT && nextWidth < FILES_BREAKPOINT) {
        showFiles = false;
      } else if (
        prevWidth < FILES_BREAKPOINT &&
        nextWidth >= FILES_BREAKPOINT &&
        !focusMode &&
        !windowMode.borderless
      ) {
        showFiles = true;
      }

      if (resizingSplit) resizingSplit = false;
      if (resizingSidebar) resizingSidebar = false;

      repositionDictionaryPopover();
      prevWidth = nextWidth;
    };

    const onKeyDown = (event: KeyboardEvent) => {
      const modalOpen =
        reconnectPrompt !== null ||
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
            if (!mobileMode) void handleOpenFolder();
          } else {
            void handleOpenFile();
          }
          return;
        }
        if (lower === 'b' && !event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          handleToggleFiles();
          return;
        }
        if (lower === 'b' && event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          if (activeDocument?.path) {
            if (focusMode) focusMode = false;
            rightTab = 'bookmarks';
            showToc = true;
            if (filesOverlayMode) showFiles = false;
            void handleAddBookmark();
          }
          return;
        }
        if (lower === 'f' && !event.shiftKey) {
          if (isLibraryStage) return;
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
          if (isLibraryStage) return;
          event.preventDefault();
          handleToggleAnnotationsTab();
          return;
        }
        if (lower === 'd' && event.shiftKey) {
          if (isLibraryStage || mobileMode) return;
          const sel = window.getSelection()?.toString().trim() ?? '';
          event.preventDefault();
          const rangeRect =
            window.getSelection()?.rangeCount
              ? window.getSelection()!.getRangeAt(0).getBoundingClientRect()
              : new DOMRect(window.innerWidth / 2 - 170, 96, 0, 0);
          const lookupAnchor =
            activeDocument?.format === 'pdf'
              ? (pdfView?.extractSelectionPageAnchor() ?? null)
              : (markdownView?.extractCurrentSelectionAnchor() ?? null);
          void openDictionaryLookup(sel, rangeRect, lookupAnchor);
          return;
        }
        if (lower === 'd' && !event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          if (activeDocument?.path) {
            void handleToggleFavorite(activeDocument.path, activeDocument.title);
          }
          return;
        }
        if (lower === 'e' && !event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          if (activeDocument?.path) {
            void handleOpenExternalEditor(activeDocument.path);
          }
          return;
        }
        if (lower === 'p' && !event.shiftKey) {
          event.preventDefault();
          contextMenu = null;
          quickSwitcherOpen = true;
          return;
        }
        if (lower === 'p' && event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          if (!mobileMode) handleOpenExportPdf();
          return;
        }
        if ((event.code === 'Backslash' || event.key === '\\') && !event.shiftKey) {
          if (isLibraryStage) return;
          event.preventDefault();
          if (!mobileMode) void handleToggleSplit();
          return;
        }
        if ((event.key === '/' || event.key === '?') && !event.shiftKey) {
          event.preventDefault();
          contextMenu = null;
          shortcutsOpen = true;
          return;
        }
      }

      if (
        event.key === 'F1' &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        !event.shiftKey &&
        !isEditingInput
      ) {
        event.preventDefault();
        contextMenu = null;
        shortcutsOpen = true;
        return;
      }

      if (event.altKey && !event.ctrlKey && !event.metaKey && !isEditingInput) {
        if (
          event.key === 'Home' &&
          !mobileMode &&
          viewStage === 'reader' &&
          !windowMode.windowLocked
        ) {
          event.preventDefault();
          void handleGoHome();
          return;
        }
        if (event.key === 'ArrowLeft') {
          if (isLibraryStage) return;
          event.preventDefault();
          void navigateHistory('back');
          return;
        }
        if (event.key === 'ArrowRight') {
          if (isLibraryStage) return;
          event.preventDefault();
          void navigateHistory('forward');
          return;
        }
        if (!mobileMode) {
          const lower = event.key.toLowerCase();
          if (lower === 'b' && !event.shiftKey) {
            if (isLibraryStage) return;
            event.preventDefault();
            if (!windowMode.windowLocked) {
              handleCommitWindowMode({ borderless: !windowMode.borderless });
            }
            return;
          }
          if (lower === 't' && !event.shiftKey) {
            event.preventDefault();
            handleCommitWindowMode({ alwaysOnTop: !windowMode.alwaysOnTop });
            return;
          }
          if (lower === 's' && !event.shiftKey) {
            if (isLibraryStage) return;
            event.preventDefault();
            toggleAutoScroll();
            return;
          }
        }
      }

      if (event.ctrlKey && event.altKey && !event.metaKey && !mobileMode) {
        const lower = event.key.toLowerCase();
        if (lower === 'l' && !windowMode.globalHotkeyActive) {
          if (isLibraryStage && !activeDocument) return;
          event.preventDefault();
          handleCommitWindowMode({ windowLocked: !windowMode.windowLocked });
          return;
        }
        if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
          const delta = event.key === 'ArrowUp' ? 5 : -5;
          if (windowMode.transparencyMode === 'background') {
            event.preventDefault();
            const next = clampBackgroundOpacity(windowMode.backgroundOpacity + delta);
            handleCommitWindowMode({ backgroundOpacity: next }, true);
            return;
          }
          if (windowMode.transparencyMode === 'full') {
            event.preventDefault();
            const next = clampFullOpacity(windowMode.fullOpacity + delta);
            handleCommitWindowMode({ fullOpacity: next }, true);
            return;
          }
        }
      }

      if (event.key === 'F3' && !isLibraryStage && findOpen && findQuery) {
        event.preventDefault();
        void handleStepFind(event.shiftKey ? -1 : 1);
        return;
      }

      if (event.key !== 'Escape' || event.defaultPrevented) return;
      if (pendingRelativePrompt) {
        pendingRelativePrompt = null;
        return;
      }
      if (isLibraryStage) return;
      if (findOpen) {
        handleCloseFindBar();
        return;
      }
      if (hasActiveDrawer) {
        closeAllDrawers();
        return;
      }
      if (windowMode.borderless && !windowMode.windowLocked) {
        handleCommitWindowMode({ borderless: false });
        return;
      }
      if (focusMode) {
        toggleFocusMode();
      }
    };

    const onMouseUp = (event: MouseEvent) => {
      const modalOpen =
        reconnectPrompt !== null ||
        closeDialogOpen ||
        contextMenu !== null ||
        globalThis.document.querySelector('[role="dialog"][aria-modal="true"]') !== null;
      if (modalOpen || isLibraryStage) return;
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
    const onVisibilityChange = () => {
      if (document.visibilityState === 'hidden') void flushCurrentPosition();
    };

    const onPopState = () => {
      if (ignoringNextPopState) {
        ignoringNextPopState = false;
        clearIgnorePopStateTimer();
        return;
      }
      if (!mobileMode) {
        mobileSentinelActive = false;
        return;
      }
      // Back should dismiss the top transient layer first. The dictionary is a
      // fixed popover over the reader, so include it in the mobile history stack
      // instead of allowing Back to skip it and navigate away from the document.
      if (dictionaryPopover.open) {
        closeDictionaryPopover();
      } else if (mobileSheet !== null) {
        mobileSheet = null;
      } else if (findOpen) {
        handleCloseFindBar();
      } else if (mobileChromeVisible && activeDocument) {
        mobileChromeVisible = false;
      } else if (isLibraryStage && mobileLibraryViewRef?.dismissTransientUi()) {
        // Dismissed a home-stage transient sheet, search bar, or batch mode.
      }
      const remainingLayers =
        (mobileSheet !== null ? 1 : 0) +
        (findOpen ? 1 : 0) +
        (dictionaryPopover.open ? 1 : 0);
      if (remainingLayers > 0) {
        try {
          window.history.pushState({ reedMobileLayer: true }, '');
          mobileSentinelActive = true;
        } catch {
          mobileSentinelActive = false;
        }
      } else {
        mobileSentinelActive = false;
      }
      lastMobileLayerCount = remainingLayers;
    };

    let unlistenWindowResize: (() => void) | null = null;
    let unlistenCloseRequested: (() => void) | null = null;
    let unlistenExitFlush: (() => void) | null = null;
    let unlistenHideToTray: (() => void) | null = null;
    let unlistenOpenAuthorized: (() => void) | null = null;
    let unlistenDragDrop: (() => void) | null = null;
    let unlistenUpdateProgress: (() => void) | null = null;
    let unlistenWindowModeChanged: (() => void) | null = null;
    let unlistenWorkspaceChanged: (() => void) | null = null;
    let unlistenAndroidBack: (() => void) | null = null;
    let unlistenAndroidIntent: (() => void) | null = null;
    let unlistenAndroidVolumeKey: (() => void) | null = null;
    let autoUpdateTimer: ReturnType<typeof setTimeout> | null = null;
    consumedLaunchToken = null;

    let maximizedSeq = 0;
    const refreshMaximized = async () => {
      const reqSeq = ++maximizedSeq;
      const next = await getWindowMaximized();
      if (active && reqSeq === maximizedSeq) {
        isMaximized = next;
      }
    };
    void refreshMaximized();

    window.addEventListener('resize', onResize);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('mouseup', onMouseUp);
    window.addEventListener('beforeunload', onBeforeUnload);
    document.addEventListener('visibilitychange', onVisibilityChange);
    window.addEventListener('popstate', onPopState);

    const onVoicesChanged = () => {
      if (ttsController) {
        ttsVoices = ttsController.getVoices();
      }
    };
    const canListenVoices =
      typeof window !== 'undefined' && typeof window.speechSynthesis?.addEventListener === 'function';
    if (canListenVoices) {
      window.speechSynthesis.addEventListener('voiceschanged', onVoicesChanged);
    }

    const registerSubscription = (
      promise: Promise<() => void>,
      assign: (fn: () => void) => void,
    ) => {
      void promise
        .then((fn) => {
          if (!active) {
            fn();
            return;
          }
          assign(fn);
        })
        .catch((err) => {
          console.warn('[reed] event subscription failed:', err);
        });
    };

    registerSubscription(
      subscribeWindowResized(() => {
        void refreshMaximized();
      }),
      (fn) => {
        unlistenWindowResize = fn;
      },
    );
    registerSubscription(
      subscribeCloseRequested(() => {
        void ackCloseEvent().catch(() => {});
        if (!active || closePending || closeDialogOpen) return;
        contextMenu = null;
        closeSaveError = null;
        closeDialogOpen = true;
      }),
      (fn) => {
        unlistenCloseRequested = fn;
      },
    );
    registerSubscription(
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
      (fn) => {
        unlistenExitFlush = fn;
      },
    );
    registerSubscription(
      subscribeHideToTray(() => {
        void ackCloseEvent().catch(() => {});
        if (!active) return;
        void performHideToTray(false);
      }),
      (fn) => {
        unlistenHideToTray = fn;
      },
    );
    registerSubscription(
      subscribeOpenAuthorizedTarget((token) => {
        if (!active || token === consumedLaunchToken) return;
        void loadAuthorizedTarget(token, viewStage === 'library' ? 'import' : 'browse');
      }),
      (fn) => {
        unlistenOpenAuthorized = fn;
      },
    );
    registerSubscription(
      subscribeDragDrop((isActive) => {
        if (active) {
          dragActive = isActive;
        }
      }),
      (fn) => {
        unlistenDragDrop = fn;
      },
    );
    registerSubscription(
      subscribeUpdateProgress((ev) => {
        if (!active || activeUpdateInstallToken === null) return;
        if (ev.token !== undefined && ev.token !== activeUpdateInstallToken) return;
        updateProgress = ev;
        updateDialogPhase = ev.phase;
      }),
      (fn) => {
        unlistenUpdateProgress = fn;
      },
    );
    registerSubscription(
      subscribeWindowModeChanged((nextMode) => {
        if (!active) return;
        applyIncomingWindowMode(nextMode);
      }),
      (fn) => {
        unlistenWindowModeChanged = fn;
      },
    );
    registerSubscription(
      subscribeWorkspaceChanged((ev) => {
        if (!active) return;
        void handleWorkspaceChanged(ev);
      }),
      (fn) => {
        unlistenWorkspaceChanged = fn;
      },
    );

    (async () => {
      try {
        const payload = await bootstrapSession();
        if (!active) return;
        sessionEpoch = payload.sessionEpoch;
        requestSeq = 1;
        theme = payload.theme;
        preferences = payload.preferences;
        windowMode = sanitizeWindowModeSnapshot(payload.windowMode);
        closeBehavior = payload.closeBehavior;
        rawHtmlPolicy = payload.rawHtmlPolicy;
        annotationStorage = payload.annotationStorage ?? 'app-data';
        lastCommittedAnnotationStorage = annotationStorage;
        autoCheckUpdates = payload.autoCheckUpdates;
        rememberWindowBounds = payload.rememberWindowBounds ?? true;
        dictionaryInfo = payload.dictionaryInfo ?? null;
        // v1.5.0: bootstrap no longer blocks on loading the offline dictionary.
        // The host resolves it on a background thread; fetch it without blocking startup.
        void syncDictionaryInfo();
        appVersion = payload.appVersion;
        installKind = payload.installKind;
        hostIsMobile = payload.isMobile === true;
        mobileLibraryRoot = payload.mobileLibraryRoot;
        mobileFinished = loadMobileFinished(payload);
        lastCommittedRawHtmlPolicy = payload.rawHtmlPolicy;
        trayAvailable = payload.trayAvailable;
        workspace = payload.workspace;
        workspaces = payload.workspaces;
        unavailableTargets = payload.unavailableTargets ?? [];
        activeDocument = payload.activeDocument;
        initialPosition = payload.activePosition;
        favoriteFiles = payload.favoriteFiles ?? [];
        recentFiles = payload.recentFiles;
        bookTags = payload.bookTags ?? {};
        bookMetadata = payload.bookMetadata ?? {};
        readingStatsSeq += 1;
        readingStats = payload.readingStats ?? {
          totalSeconds: 0,
          dailySeconds: {},
          documentSeconds: {},
        };
        documentBookmarks = payload.activeBookmarks ?? [];
        const ctrl = ensureTtsController();
        ttsState = ctrl.getState();
        ttsVoices = ctrl.getVoices();
        const normalizedProgress: Record<string, number> = {};
        for (const [key, value] of Object.entries(payload.readingProgress ?? {})) {
          if (typeof value === 'number' && Number.isFinite(value)) {
            normalizedProgress[normalizeProgressKey(key)] = Math.min(1, Math.max(0, value));
          }
        }
        readingProgress = normalizedProgress;
        if (payload.activeDocument?.path && payload.activePosition) {
          updateReadingProgress(
            payload.activeDocument.path,
            payload.activePosition.scrollRatio,
            payload.activeDocument.section ?? null,
          );
        }
        samplesAvailable = payload.samplesAvailable;
        consumedLaunchToken = payload.consumedLaunchToken ?? null;
        // Android starts on the shelf. Explicit VIEW intents open their own book below.
        const restoreNarrowDesktop = !hostIsMobile && detectMobileMode(false, viewportWidth);
        viewStage = payload.activeDocument && (consumedLaunchToken !== null || restoreNarrowDesktop)
          ? 'reader'
          : 'library';
        if (payload.isMobile === true) {
          const startupViewSeq = androidViewSeq;
          unlistenAndroidBack = await listenAndroidBack(() => {
            void handleAndroidHardwareBack();
          });
          unlistenAndroidIntent = await listenAndroidIntent((intentPayload) => {
            void handleAndroidIncomingUris(intentPayload.uris, intentPayload.action);
          });
          unlistenAndroidVolumeKey = await listenAndroidVolumeKey((direction) => {
            handleAndroidVolumeKey(direction);
          });
          void androidConsumePendingIntents().then((pending) => {
            if (active && pending.uris.length > 0 &&
              (pending.action !== 'view' || startupViewSeq === androidViewSeq)) {
              void handleAndroidIncomingUris(pending.uris, pending.action);
            }
          });
        }
        if (payload.bootstrapError) {
          errorMessage = payload.bootstrapError;
        }
        if (payload.autoCheckUpdates) {
          autoUpdateTimer = setTimeout(() => {
            if (active && autoCheckUpdates && !checkingUpdate) {
              void runUpdateCheck('silent');
            }
          }, 4000);
        }
      } catch (err) {
        if (!active) return;
        errorMessage = err instanceof Error ? err.message : String(err);
      } finally {
        if (active) {
          loading = false;
          drainQueuedAuthorizedTarget();
        }
      }
    })();

    return () => {
      active = false;
      finishReconnect(false);
      androidViewSeq++;
      pendingJumpTarget = null;
      unlistenWindowResize?.();
      unlistenCloseRequested?.();
      unlistenExitFlush?.();
      unlistenHideToTray?.();
      unlistenOpenAuthorized?.();
      unlistenDragDrop?.();
      unlistenUpdateProgress?.();
      unlistenWindowModeChanged?.();
      unlistenWorkspaceChanged?.();
      unlistenAndroidBack?.();
      unlistenAndroidIntent?.();
      unlistenAndroidVolumeKey?.();
      if (windowLockBannerTimer) {
        clearTimeout(windowLockBannerTimer);
        windowLockBannerTimer = null;
      }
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
      clearIgnorePopStateTimer();
      window.removeEventListener('beforeunload', onBeforeUnload);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      window.removeEventListener('popstate', onPopState);
      if (canListenVoices) {
        window.speechSynthesis.removeEventListener('voiceschanged', onVoicesChanged);
      }
      stopAutoScroll();
      ttsController?.destroy();
    };
  });

  function clearPendingJumps() {
    pendingSearchJump = null;
    pendingAnnotationJump = null;
  }

  $effect(() => {
    const docPath = activeDocument?.path ?? null;
    const isPdf = activeDocument?.format === 'pdf';
    const nextKey = docPath ? `${normalizeProgressKey(docPath)}|${isPdf ? 'pdf' : 'doc'}` : null;
    if (nextKey === loadedAnnotationKey) {
      return;
    }
    loadedAnnotationKey = nextKey;
    annotationsLoadedKey = null;
    const myDocSeq = ++annotationDocSeq;
    documentAnnotations = [];
    activeAnnotationId = null;
    orphanedAnnotationIds = new Set();
    pdfCurrentPage = 1;
    if (!docPath) {
      return;
    }
    annotationOpChain = annotationOpChain.then(async () => {
      if (myDocSeq !== annotationDocSeq) return;
      try {
        const items = await listAnnotations(docPath);
        if (myDocSeq !== annotationDocSeq) return;
        documentAnnotations = items;
      } catch (err) {
        if (myDocSeq !== annotationDocSeq) return;
        errorMessage = `批注加载失败：${err instanceof Error ? err.message : String(err)}`;
        documentAnnotations = [];
      } finally {
        if (myDocSeq === annotationDocSeq) {
          annotationsLoadedKey = nextKey;
          if (pendingAnnotationJump) {
            applyPendingAnnotationJumpIfReady();
          }
        }
      }
    });
  });

  $effect(() => {
    const docPath = activeDocument?.path ?? null;
    const nextKey = docPath ? normalizeProgressKey(docPath) : null;
    if (nextKey === loadedBookmarkKey) return;
    loadedBookmarkKey = nextKey;
    stopAutoScroll();
    ttsController?.stop();
    const mySeq = ++bookmarkDocSeq;
    documentBookmarks = [];
    if (!docPath) return;
    void listBookmarks(docPath)
      .then((items) => {
        if (mySeq !== bookmarkDocSeq) return;
        documentBookmarks = items;
      })
      .catch(() => {
        if (mySeq !== bookmarkDocSeq) return;
        documentBookmarks = [];
      });
  });

  async function refreshBacklinks(docPath: string | null) {
    const mySeq = ++backlinksSeq;
    // Clear synchronously with the key update so the previous document's backlinks
    // never flash under the newly opened document while the scan is in flight.
    documentBacklinks = [];
    if (!docPath) {
      backlinksLoading = false;
      return;
    }
    backlinksLoading = true;
    try {
      const res = await listBacklinks(docPath, sessionEpoch);
      if (mySeq !== backlinksSeq) return;
      documentBacklinks = res.items ?? [];
    } catch (err) {
      if (mySeq !== backlinksSeq) return;
      // The backend cancels superseded scans with a STALE error: stay silent and
      // never let an outdated/failed scan overwrite the newer request's state.
      if (isStaleBacklinksError(err)) return;
      documentBacklinks = [];
    } finally {
      if (mySeq === backlinksSeq) backlinksLoading = false;
    }
  }

  $effect(() => {
    const docPath = activeDocument?.path ?? null;
    const nextKey = docPath ? normalizeProgressKey(docPath) : null;
    if (nextKey !== logTailPrevDocKey) {
      logTailPrevDocKey = nextKey;
      logTailEnabled = false;
      logTailPaused = false;
      pendingExternalUrl = null;
      closeDictionaryPopover();
      if (pdfExtractOpen || pdfExtractBusy || pdfExtractPickPending) {
        cancelPdfExtraction(true);
      }
    }
    if (nextKey === loadedBacklinksKey) return;
    loadedBacklinksKey = nextKey;
    void refreshBacklinks(docPath);
  });

  // Any document swap (open/close/section change/in-place refresh) invalidates the
  // dictionary popover: its anchor belongs to the previous document instance.
  let overlayDocRef: RenderedDocument | null = null;
  $effect(() => {
    const current = activeDocument;
    if (current === overlayDocRef) return;
    overlayDocRef = current;
    closeDictionaryPopover();
  });

  async function handleOpenWikilinkFrom(basePath: string | null | undefined, wikilinkTarget: string) {
    if (loading || !basePath) return;
    const docPath = basePath;
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在跳转双链...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await openWikilink(docPath, wikilinkTarget, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      if (res.status === 'requires-confirmation') {
        pendingRelativePrompt = res;
        return;
      }
      pendingJumpTarget =
        res.fragment || res.blockId
          ? { id: res.fragment, blockId: res.blockId ?? null, token: ++pendingJumpSeq }
          : null;
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
    } catch (err) {
      if (seq !== requestSeq) return;
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function handleOpenWikilink(wikilinkTarget: string) {
    return handleOpenWikilinkFrom(activeDocument?.path, wikilinkTarget);
  }

  // Secondary pane wikilinks resolve against the secondary document's own path and
  // open in the primary pane, matching the main pane's resolution/validation flow
  // instead of falling through to "restricted link" handling.
  function handleOpenSecondaryWikilink(wikilinkTarget: string) {
    if (secondaryLoading || !secondaryDocument?.path || secondaryDocument.format === 'pdf') return;
    return handleOpenWikilinkFrom(secondaryDocument.path, wikilinkTarget);
  }

  async function handleOpenBacklink(entry: BacklinkEntry) {
    if (loading || !entry.sourcePath) return;
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在打开反向引用文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return;
      const res = await readMarkdownFile(entry.sourcePath, sessionEpoch, seq);
      if (seq !== requestSeq) return;
      pendingJumpTarget = { line: entry.line, token: ++pendingJumpSeq };
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
      if (tocOverlayMode) showToc = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleToggleLogTail() {
    const doc = activeDocument;
    const docPath = doc?.path;
    if (!docPath) return;
    if (logTailEnabled) {
      logTailEnabled = false;
      logTailPaused = false;
      return;
    }
    logTailEnabled = true;
    logTailPaused = false;
    let ok = true;
    if (doc.section && doc.section.index + 1 < doc.section.total) {
      try {
        ok = await handleSelectSection(doc.section.total - 1, null, false, false, 'end');
      } catch {
        ok = false;
      }
    }
    // Tail may have been turned off while the last section was loading.
    if (!ok || !logTailEnabled || !samePathCI(activeDocument?.path, docPath)) {
      logTailEnabled = false;
      logTailPaused = false;
      return;
    }
    await tick();
    if (!logTailEnabled || !samePathCI(activeDocument?.path, docPath)) {
      logTailEnabled = false;
      logTailPaused = false;
      return;
    }
    markdownView?.scrollToBottom();
  }

  async function handleResumeLogTail() {
    const doc = activeDocument;
    const docPath = doc?.path;
    logTailPaused = false;
    let ok = true;
    if (doc?.section && doc.section.index + 1 < doc.section.total) {
      try {
        ok = await handleSelectSection(doc.section.total - 1, null, false, false, 'end');
      } catch {
        ok = false;
      }
    }
    if (!ok || !logTailEnabled || !docPath || !samePathCI(activeDocument?.path, docPath)) {
      logTailEnabled = false;
      logTailPaused = false;
      return;
    }
    await tick();
    if (!logTailEnabled || !samePathCI(activeDocument?.path, docPath)) {
      logTailEnabled = false;
      logTailPaused = false;
      return;
    }
    markdownView?.scrollToBottom();
  }

  async function syncDictionaryInfo(): Promise<void> {
    const mySeq = ++dictInfoSeq;
    try {
      const info = await getDictionaryInfo();
      if (mySeq !== dictInfoSeq) return;
      dictionaryInfo = info ?? null;
    } catch {
      // Older hosts / test mocks may not expose `get_dictionary_info`; keep whatever
      // bootstrap supplied rather than surfacing a startup error.
    }
  }

  function closeDictionaryPopover() {
    if (
      !dictionaryPopover.open &&
      !dictionaryPopover.loading &&
      dictionaryPopover.response === null &&
      dictionaryPopover.error === null &&
      dictionaryPopover.anchor === null &&
      dictionaryPopover.docPath === null &&
      dictionaryPopover.anchorRect === null
    ) {
      return;
    }
    dictLookupSeq += 1;
    dictionaryPopover.open = false;
    dictionaryPopover.loading = false;
    dictionaryPopover.response = null;
    dictionaryPopover.error = null;
    dictionaryPopover.anchor = null;
    dictionaryPopover.anchorRect = null;
    dictionaryPopover.docPath = null;
    dictionaryPopover.query = '';
    lastDictPopoverSize = null;
  }

  function cancelPdfExtraction(closeDialog = false) {
    pdfExtractCancelled = true;
    pdfExtractRunSeq += 1;
    pdfExtractBusy = false;
    pdfExtractProgress = null;
    if (closeDialog) pdfExtractOpen = false;
  }

  function handleRequestExternalUrl(url: string | null | undefined) {
    if (dialogPending || !url) return;
    pendingExternalUrl = url;
  }

  function clampDictPopoverPos(
    rect: DictPopoverAnchorRect,
    size?: { width: number; height: number } | null,
  ): { x: number; y: number } {
    return clampDictPopoverPosition(
      rect,
      { width: window.innerWidth || 0, height: window.innerHeight || 0 },
      size,
    );
  }

  function repositionDictionaryPopover(size?: { width: number; height: number } | null) {
    if (size && size.width > 0 && size.height > 0) {
      lastDictPopoverSize = { width: size.width, height: size.height };
    }
    if (!dictionaryPopover.open || !dictionaryPopover.anchorRect) return;
    const pos = clampDictPopoverPos(dictionaryPopover.anchorRect, lastDictPopoverSize);
    if (
      Math.abs(pos.x - dictionaryPopover.x) > 0.5 ||
      Math.abs(pos.y - dictionaryPopover.y) > 0.5
    ) {
      dictionaryPopover.x = pos.x;
      dictionaryPopover.y = pos.y;
    }
  }

  async function runDictionaryQuery(term: string) {
    if (dialogPending) return;
    const mySeq = ++dictLookupSeq;
    dictionaryPopover.query = term;
    dictionaryPopover.loading = true;
    dictionaryPopover.error = null;
    try {
      const res = await lookupDictionary(term);
      if (mySeq !== dictLookupSeq) return;
      dictionaryPopover.response = res;
    } catch (err) {
      if (mySeq !== dictLookupSeq) return;
      dictionaryPopover.error = err instanceof Error ? err.message : String(err);
    } finally {
      if (mySeq === dictLookupSeq) dictionaryPopover.loading = false;
    }
  }

  async function openDictionaryLookup(
    term: string,
    rect: DOMRect,
    anchor: AnnotationAnchor | null = null,
  ) {
    if (dialogPending) return;
    const clean = term.trim();
    const anchorRect: DictPopoverAnchorRect = {
      left: rect.left,
      top: rect.top,
      bottom: rect.bottom,
      width: rect.width,
      height: rect.height,
    };
    lastDictPopoverSize = null;
    const pos = clampDictPopoverPos(anchorRect, null);
    dictionaryPopover = {
      open: true,
      x: pos.x,
      y: pos.y,
      query: clean,
      loading: Boolean(clean),
      response: null,
      error: null,
      anchor,
      anchorRect,
      docPath: activeDocument?.path ?? null,
    };
    await runDictionaryQuery(clean);
  }

  async function handlePickDictionary() {
    if (dialogPending) return;
    const mySeq = ++dictInfoSeq;
    try {
      const picked = await pickDictionaryFile();
      if (mySeq !== dictInfoSeq) return;
      if (!picked) {
        void syncDictionaryInfo();
        return;
      }
      dictionaryInfo = picked;
      showToast(`已导入离线词典：${picked.name}（${picked.entryCount.toLocaleString()} 词条）`);
      if (dictionaryPopover.open && !dialogPending) {
        await runDictionaryQuery(dictionaryPopover.query);
      }
    } catch (err) {
      if (mySeq !== dictInfoSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleClearDictionary() {
    if (dialogPending) return;
    const mySeq = ++dictInfoSeq;
    try {
      await clearDictionary();
      if (mySeq !== dictInfoSeq) return;
      dictionaryInfo = null;
      showToast('已移除离线词典配置');
    } catch (err) {
      if (mySeq !== dictInfoSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleExtractPdfPages(params: { pages: number[]; label: string; scale: number }) {
    if (!pdfView || !activeDocument?.path || pdfExtractBusy || pdfExtractPickPending || dialogPending) {
      return;
    }
    const docPath = activeDocument.path;
    const docTitle = activeDocument.title;
    const myRun = ++pdfExtractRunSeq;
    pdfExtractError = null;
    pdfExtractCancelled = false;
    pdfExtractPickPending = true;
    dialogPending = true;
    let token: number | null = null;
    try {
      // Native save dialog: keep both `dialogPending` and the dialog-local pick lock
      // engaged for its entire lifetime so no other entry point can re-enter.
      token = await pickPdfExtractTarget(docTitle, params.label);
    } catch (err) {
      if (myRun === pdfExtractRunSeq && !pdfExtractCancelled) {
        pdfExtractError = err instanceof Error ? err.message : String(err);
      }
      return;
    } finally {
      pdfExtractPickPending = false;
      dialogPending = false;
    }
    if (token === null) return;
    // Cancelled or superseded while the native save dialog was open.
    if (pdfExtractCancelled || myRun !== pdfExtractRunSeq) return;
    if (!activeDocument?.path || activeDocument.path !== docPath) return;
    if (!pdfView) return;
    const view = pdfView;
    pdfExtractBusy = true;
    pdfExtractProgress = { done: 0, total: params.pages.length };
    try {
      const rendered = await view.renderPagesForExtract(
        params.pages,
        params.scale,
        (done, total) => {
          if (myRun === pdfExtractRunSeq && !pdfExtractCancelled) {
            pdfExtractProgress = { done, total };
          }
        },
        () => pdfExtractCancelled || myRun !== pdfExtractRunSeq,
      );
      if (pdfExtractCancelled || myRun !== pdfExtractRunSeq) return;
      if (!activeDocument?.path || activeDocument.path !== docPath) return;
      const savedPath = await exportExtractedPdfPages(token, rendered);
      if (pdfExtractCancelled || myRun !== pdfExtractRunSeq) return;
      pdfExtractOpen = false;
      const fileName = savedPath.split(/[\\/]/).pop() ?? savedPath;
      showToast(`已提取 ${params.pages.length} 页至 ${fileName}`);
    } catch (err) {
      if (!pdfExtractCancelled && myRun === pdfExtractRunSeq) {
        pdfExtractError = err instanceof Error ? err.message : String(err);
      }
    } finally {
      if (myRun === pdfExtractRunSeq) {
        pdfExtractBusy = false;
        pdfExtractProgress = null;
      }
    }
  }

  async function handleAddBookmark(customLabel?: string) {
    if (!activeDocument?.path) return;
    const docPath = activeDocument.path;
    const pos =
      activeDocument.format === 'pdf'
        ? pdfView?.captureCurrentPosition()
        : markdownView?.captureCurrentPosition();
    const label = (customLabel?.trim() || defaultBookmarkLabel).slice(0, 80);
    try {
      const updated = await addBookmark(docPath, {
        label,
        scrollTop: pos?.scrollTop ?? 0,
        scrollRatio: pos?.scrollRatio ?? progress,
        sectionIndex: activeDocument.format === 'pdf' ? pdfCurrentPage - 1 : (pos?.sectionIndex ?? activeDocument.section?.index ?? null),
        headingId: pos?.activeHeadingId ?? activeHeadingId ?? null,
        pageNumber: activeDocument.format === 'pdf' ? pdfCurrentPage : null,
        pageOffsetRatio: pos?.pageOffsetRatio ?? null,
      });
      if (samePathCI(activeDocument?.path, docPath)) {
        documentBookmarks = updated;
      }
      showToast('已添加书签');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  let lastTtsContextKey: string | null = null;
  $effect(() => {
    const key = isLibraryStage
      ? 'library'
      : `${activeDocument?.section?.index ?? -1}|${preferences.chineseVariant ?? 'original'}`;
    if (lastTtsContextKey !== null && key !== lastTtsContextKey) {
      ttsController?.stop();
    }
    lastTtsContextKey = key;
  });

  function handleJumpBookmark(bm: BookmarkEntry) {
    if (!activeDocument) return;
    if (activeDocument.format === 'pdf') {
      pdfView?.jumpToCheckpoint(bm.pageNumber ?? 1, bm.pageOffsetRatio ?? null);
      return;
    }
    const checkpoint: ReadingPosition = {
      scrollTop: bm.scrollTop,
      scrollRatio: bm.scrollRatio,
      activeHeadingId: bm.headingId ?? null,
      sectionIndex: bm.sectionIndex ?? null,
      pageOffsetRatio: bm.pageOffsetRatio ?? null,
      updatedAt: bm.createdAt,
    };
    const hasScrollOffset = bm.scrollTop > 0 || bm.scrollRatio > 0;
    if (
      activeDocument.section &&
      bm.sectionIndex != null &&
      bm.sectionIndex !== activeDocument.section.index
    ) {
      void handleSelectSection(
        bm.sectionIndex,
        hasScrollOffset ? null : (bm.headingId ?? null),
        true,
        false,
        'start',
        hasScrollOffset ? checkpoint : null,
      );
      return;
    }
    if (!hasScrollOffset && bm.headingId) {
      markdownView?.jumpToHeading(bm.headingId);
      return;
    }
    markdownView?.restoreScrollToCheckpoint(checkpoint);
  }

  async function handleDeleteBookmark(id: string) {
    if (!activeDocument?.path) return;
    const docPath = activeDocument.path;
    try {
      const updated = await deleteBookmark(docPath, id);
      if (samePathCI(activeDocument?.path, docPath)) {
        documentBookmarks = updated;
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  function handleOpenTagEditor(item: LibraryBookItem) {
    const key = normalizeProgressKey(item.path);
    const current = bookTags[key] ?? bookTags[item.path] ?? item.tags ?? [];
    tagEditorTarget = { path: item.path, title: item.title, tags: [...current] };
  }

  async function handleSaveBookTags(tags: string[]) {
    if (!tagEditorTarget || tagEditorBusy) return;
    tagEditorBusy = true;
    const target = tagEditorTarget;
    try {
      bookTags = await setBookTags(target.path, tags);
      tagEditorTarget = null;
      showToast('标签已更新');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      tagEditorBusy = false;
    }
  }

  function handleOpenMetaEditor(item: LibraryBookItem) {
    const key = normalizeProgressKey(item.path);
    const current = bookMetadata[key] ?? bookMetadata[item.path] ?? {};
    metaEditorTarget = { path: item.path, title: item.title, meta: { ...current } };
  }

  async function handleSaveBookMetadata(meta: BookCustomMeta) {
    if (!metaEditorTarget || metaEditorBusy) return;
    metaEditorBusy = true;
    const target = metaEditorTarget;
    try {
      bookMetadata = await setBookMetadata(target.path, meta);
      metaEditorTarget = null;
      showToast('元信息已更新');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      metaEditorBusy = false;
    }
  }

  async function handleBatchUpdateTags(paths: string[], addTags: string[], removeTags: string[]) {
    if (loading || printingPdf || paths.length === 0) return;
    errorMessage = null;
    try {
      bookTags = await batchUpdateBookTags(paths, addTags, removeTags);
      showToast('批量标签已更新');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleBatchRemoveLibraryItems(paths: string[]) {
    if (loading || printingPdf || paths.length === 0) return;
    errorMessage = null;
    const seq = ++requestSeq;
    try {
      const active = activeDocument?.path ?? null;
      if (active && paths.some((p) => samePathCI(p, active))) {
        await flushCurrentPosition();
      }
      const res = await batchRemoveLibraryItems(paths, active, sessionEpoch, seq);
      clearMobileFinishedPaths(paths);
      for (const p of paths) navHistory.removePath(p);
      syncHistoryFlags();
      const tagTarget = tagEditorTarget;
      if (tagTarget && paths.some((p) => samePathCI(tagTarget.path, p))) {
        tagEditorTarget = null;
      }
      const metaTarget = metaEditorTarget;
      if (metaTarget && paths.some((p) => samePathCI(metaTarget.path, p))) {
        metaEditorTarget = null;
      }
      const secPath = secondaryDocument?.path ?? null;
      if (
        splitOpen &&
        (paths.some((p) => samePathCI(p, secPath)) ||
          (secondaryPendingPath !== null && paths.some((p) => samePathCI(p, secondaryPendingPath))))
      ) {
        handleCloseSplit();
      }
      applyFileMutation(res, seq === requestSeq);
      showToast(`已移出 ${paths.length} 项（原文件未删除）`);
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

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
      drainQueuedAuthorizedTarget();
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
      drainQueuedAuthorizedTarget();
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
    if (annotationsLoadedKey !== loadedAnnotationKey) return;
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
      page: hit.page ?? (hit.format === 'pdf' && hit.sectionIndex != null ? hit.sectionIndex + 1 : null),
      query,
      caseSensitive,
    };

    if (hit.format === 'pdf') {
      const targetPage = targetJump.page ?? 1;
      if (activeDocument?.path && samePathCI(activeDocument.path, hit.path) && pdfView) {
        requestSeq += 1;
        busyLabel = null;
        pdfView.jumpToPage(targetPage);
        findOpen = true;
        findQuery = query;
        findCaseSensitive = caseSensitive;
        pendingFindScroll = true;
        void executeFind(query, caseSensitive, true);
        if (filesOverlayMode) showFiles = false;
        enterReaderStage(viewStage === 'library');
        return;
      }
    }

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
        enterReaderStage(viewStage === 'library');
        return;
      }
      if (viewStage === 'reader' && hit.sectionIndex != null && hit.format !== 'pdf') {
        pendingSearchJump = targetJump;
        await handleSelectSection(hit.sectionIndex, null, false, true);
        if (filesOverlayMode) showFiles = false;
        enterReaderStage();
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
      enterReaderStage(viewStage === 'library');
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
    if (!docPath) return Promise.resolve(null);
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

  $effect(() => {
    const layerCount = mobileMode
      ? (mobileSheet !== null ? 1 : 0) +
        (findOpen ? 1 : 0) +
        (dictionaryPopover.open ? 1 : 0)
      : 0;
    if (mobileMode) {
      if (layerCount > 0 && !mobileSentinelActive) {
        try {
          window.history.pushState({ reedMobileLayer: true }, '');
          mobileSentinelActive = true;
        } catch {
          mobileSentinelActive = false;
        }
      } else if (layerCount === 0 && lastMobileLayerCount > 0 && mobileSentinelActive) {
        mobileSentinelActive = false;
        markIgnoreNextPopState();
        try {
          window.history.back();
        } catch {
          ignoringNextPopState = false;
          clearIgnorePopStateTimer();
        }
      }
    } else {
      if (mobileSheet !== null) {
        mobileSheet = null;
      }
      if (mobileSentinelActive) {
        mobileSentinelActive = false;
        markIgnoreNextPopState();
        try {
          window.history.back();
        } catch {
          ignoringNextPopState = false;
          clearIgnorePopStateTimer();
        }
      }
    }
    if (!activeDocument && (mobileSheet === 'toc' || mobileSheet === 'annotations')) {
      mobileSheet = null;
    }
    lastMobileLayerCount = layerCount;
  });

  async function handleCreatePdfPageNote(
    page: number,
    color: HighlightColor,
    note: string,
  ): Promise<boolean> {
    if (!activeDocument?.path || activeDocument.format !== 'pdf') return false;
    const clampedPage = Math.max(1, Math.round(page));
    const anchor: AnnotationAnchor = {
      exact: `第 ${clampedPage} 页`,
      prefix: '',
      suffix: '',
      sourceLine: clampedPage,
      sectionIndex: clampedPage - 1,
      headingId: `pdf-page-${clampedPage}`,
      headingTitle: `第 ${clampedPage} 页`,
    };
    const created = await handleCreateAnnotation(anchor, color, note);
    return created !== null;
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
    if (activeDocument.format === 'pdf') {
      const page = Math.max(1, ann.anchor.sourceLine || (ann.anchor.sectionIndex ?? 0) + 1);
      if (!pdfView?.jumpToAnnotation?.(ann.id)) {
        pdfView?.jumpToPage(page);
      }
      if (tocOverlayMode) {
        showToc = false;
      }
      return;
    }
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

  async function handleJumpToGlobalAnnotation(docPath: string, ann: Annotation) {
    globalAnnotationsOpen = false;
    if (loading || !docPath) return;

    // On the home screen the last document may still be active but its view is unmounted.
    // Use the normal open + pending anchor path until the reader is ready.
    if (viewStage === 'reader' && activeDocument?.path && samePathCI(activeDocument.path, docPath)) {
      if (filesOverlayMode) showFiles = false;
      await handleJumpToAnnotation(ann);
      return;
    }

    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();

    const isPdf = docPath.toLowerCase().endsWith('.pdf');
    activeAnnotationId = ann.id;
    pendingAnnotationJump = {
      path: docPath,
      id: ann.id,
      sectionIndex: ann.anchor.sectionIndex ?? null,
      page: isPdf ? Math.max(1, ann.anchor.sourceLine || (ann.anchor.sectionIndex ?? 0) + 1) : null,
    };

    const seq = ++requestSeq;
    busyLabel = '正在跳转到批注...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) {
        clearPendingJumps();
        return;
      }
      const res = await readMarkdownFile(docPath, sessionEpoch, seq);
      if (seq !== requestSeq) {
        clearPendingJumps();
        return;
      }
      workspace = res.workspace;
      if (
        !isPdf &&
        res.document.section &&
        ann.anchor.sectionIndex != null &&
        res.document.section.index !== ann.anchor.sectionIndex
      ) {
        const secRes = await readDocumentSection(
          res.document.path ?? docPath,
          ann.anchor.sectionIndex,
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
      enterReaderStage(viewStage === 'library');
    } catch (err) {
      if (seq !== requestSeq) return;
      pendingAnnotationJump = null;
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === requestSeq) busyLabel = null;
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

  // Keep an offline page readable, but never reopen its cached body as a fresh file.
  const staleDocuments = new WeakSet<RenderedDocument>();
  const offlineDocuments = new WeakSet<RenderedDocument>();

  function finishReconnect(allow: boolean) {
    const pending = reconnectPrompt;
    reconnectPrompt = null;
    pending?.resolve(allow);
  }

  function showReconnectDialog(node: HTMLDialogElement) {
    node.showModal();
    return { destroy: () => node.close() };
  }

  // Check a changed book before binding records previously saved at the same path.
  async function allowReopen(next: RenderedDocument | null, position: ReadingPosition | null, seq: number) {
    if (seq !== requestSeq) return false;
    const previous = activeDocument;
    if (!previous?.path || !next?.path || !samePathCI(previous.path, next.path) ||
        !staleDocuments.has(previous)) return true;
    const changed = previous.format !== next.format || previous.title !== next.title ||
      previous.html !== next.html || previous.fileSizeBytes !== next.fileSizeBytes ||
      next.format === 'pdf' || next.format === 'cbz';
    const hasPosition = position && (position.scrollTop > 0 || position.scrollRatio > 0 ||
      position.activeHeadingId || position.sectionIndex || position.pageOffsetRatio);
    if (changed && (hasPosition || documentAnnotations.length || documentBookmarks.length)) {
      finishReconnect(false);
      const allowed = await new Promise<boolean>((resolve) => {
        reconnectPrompt = { before: previous.title, after: next.title, resolve };
      });
      if (!allowed || seq !== requestSeq || previous !== activeDocument) return false;
    }
    // Reload sidecars even when both versions have the same path.
    loadedAnnotationKey = null;
    loadedBookmarkKey = null;
    return true;
  }

  function openFailure(path: string, err: unknown) {
    const message = err instanceof Error ? err.message : String(err);
    if (!activeDocument?.path || !samePathCI(activeDocument.path, path) || !staleDocuments.has(activeDocument)) {
      return message;
    }
    return viewStage === 'reader'
      ? `重新读取失败，当前显示的是缓存内容。${message}`
      : `重新读取失败，未打开旧缓存。${message}`;
  }

  function canReuseDocument(path: string): boolean {
    return !!activeDocument?.path && !staleDocuments.has(activeDocument) && samePathCI(activeDocument.path, path);
  }

  function replaceShelf(roots: WorkspaceSnapshot[], progress?: Record<string, number>) {
    if (activeDocument?.path) {
      const previous = shelfFile(workspaces, activeDocument.path);
      const next = shelfFile(roots, activeDocument.path);
      if (previous && !next) offlineDocuments.add(activeDocument);
      if (!!previous !== !!next || previous?.modifiedAt !== next?.modifiedAt) {
        staleDocuments.add(activeDocument);
      }
    }
    workspaces = roots;
    // A newer position may have been captured while the host scanned the folder.
    if (progress) readingProgress = { ...progress, ...readingProgress };
  }

  function applyShelfRefresh(refreshed: RefreshWorkspacesResponse) {
    replaceShelf(refreshed.workspaces, refreshed.readingProgress);
    unavailableTargets = refreshed.unavailableTargets ?? [];
    workspace = refreshed.workspace;
  }

  async function handleWorkspaceChanged(ev: WorkspaceChangedEvent) {
    if (loading) return;
    const epochAtStart = sessionEpoch;
    const navSeqAtStart = requestSeq;
    if (ev.activeDocumentChanged && activeDocument) staleDocuments.add(activeDocument);
    if (ev.treeChanged || ev.activeDocumentChanged) {
      wikilinkPreviewCache.clear();
    }
    if (ev.treeChanged && workspaces.length > 0) {
      const myTreeSeq = ++treeRefreshSeq;
      try {
        const refreshed = await refreshActiveWorkspace(sessionEpoch, navSeqAtStart, true);
        if (
          epochAtStart === sessionEpoch &&
          myTreeSeq === treeRefreshSeq &&
          navSeqAtStart === requestSeq
        ) {
          applyShelfRefresh(refreshed);
          if (activeDocument?.path) {
            void refreshBacklinks(activeDocument.path);
          }
        }
      } catch {
        // Ignore transient watcher refresh errors
      }
    }
    const secMatchesActive = Boolean(
      ev.activeDocumentChanged &&
        secondaryDocument?.path &&
        samePathCI(activeDocument?.path, secondaryDocument.path),
    );
    if (
      (ev.treeChanged || secMatchesActive) &&
      splitOpen &&
      secondaryDocument?.path &&
      secondaryDocument.format !== 'pdf' &&
      !secondaryLoading &&
      !printingPdf
    ) {
      const secPath = secondaryDocument.path;
      const secSection = secondaryDocument.section?.index ?? null;
      const savedSecPos = splitViewRef?.captureCurrentPosition() ?? null;
      const mySplitSeq = ++splitRequestSeq;
      void readSecondaryDocument(secPath, secSection, sessionEpoch)
        .then((refreshedSec) => {
          if (
            epochAtStart === sessionEpoch &&
            mySplitSeq === splitRequestSeq &&
            splitOpen &&
            samePathCI(secondaryDocument?.path, secPath)
          ) {
            secondaryInitialPosition = savedSecPos;
            secondaryDocument = refreshedSec;
          }
        })
        .catch((err) => {
          const msg = err instanceof Error ? err.message : String(err);
          if (
            epochAtStart === sessionEpoch &&
            mySplitSeq === splitRequestSeq &&
            (msg.includes('不存在') || msg.includes('NotFound'))
          ) {
            handleCloseSplit();
            showToast('右侧分屏文档已移走或删除，已自动关闭分屏');
          }
        });
    }
    if (!ev.activeDocumentChanged || !activeDocument?.path) return;
    if (busyLabel || printingPdf || reconnectPrompt) return;

    if (activeDocument.format === 'pdf') {
      pdfExternallyChanged = true;
      return;
    }

    const curPath = activeDocument.path;
    const curSection = activeDocument.section?.index ?? null;
    const shouldTailEnd = logTailEnabled && !logTailPaused;
    const savedPos = markdownView?.captureCurrentPosition() ?? initialPosition;
    const myDocSeq = ++docRefreshSeq;
    try {
      const refreshedDoc = await refreshActiveDocument(
        curPath,
        curSection,
        sessionEpoch,
        navSeqAtStart,
        shouldTailEnd,
      );
      if (
        epochAtStart !== sessionEpoch ||
        navSeqAtStart !== requestSeq ||
        myDocSeq !== docRefreshSeq ||
        activeDocument?.path !== curPath
      ) {
        return;
      }
      if (offlineDocuments.has(activeDocument)) {
        // A background reconnect must not switch books or interrupt the shelf.
        if (viewStage === 'library' || !(await allowReopen(refreshedDoc, savedPos, navSeqAtStart))) return;
        if (myDocSeq !== docRefreshSeq || navSeqAtStart !== requestSeq) return;
      }
      pdfExternallyChanged = false;
      pendingFindScroll = false;
      activeDocument = refreshedDoc;
      initialPosition = shouldTailEnd ? null : savedPos;
      if (shouldTailEnd) {
        await tick();
        // `scrollToBottom` records the tail intent against this exact document, so
        // the still-running render pipeline scrolls to the end after it settles
        // (instead of racing with `restoreScrollPosition(null)` and resetting to top).
        markdownView?.scrollToBottom();
      }
      showSyncedPill();
    } catch (err) {
      if (
        epochAtStart === sessionEpoch &&
        navSeqAtStart === requestSeq &&
        myDocSeq === docRefreshSeq &&
        activeDocument?.path === curPath
      ) {
        offlineDocuments.add(activeDocument);
        if (viewStage === 'reader') errorMessage = openFailure(curPath, err);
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
      if (!(await allowReopen(refreshedDoc, savedPos, seq)) || seq !== requestSeq) return;
      pdfExternallyChanged = false;
      activeDocument = refreshedDoc;
      initialPosition = savedPos;
      pendingFindScroll = false;
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = openFailure(curPath, err);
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
      await loadAuthorizedTarget(token, 'browse');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleImportFiles() {
    if (loading || printingPdf || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    try {
      const token = await pickWorkspaceFile('import');
      if (token === null) return;
      await loadAuthorizedTarget(token, 'import');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleOpenFolder() {
    await handleImportFolder();
  }

  async function handleImportFolder() {
    if (loading || printingPdf || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    try {
      const token = await pickWorkspaceFolder();
      if (token === null) return;
      await loadAuthorizedTarget(token, 'import');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  function drainQueuedAuthorizedTarget() {
    if (queuedAuthorizedTarget === null || loading || printingPdf) return;
    const { token, mode } = queuedAuthorizedTarget;
    queuedAuthorizedTarget = null;
    if (token !== consumedLaunchToken) {
      void loadAuthorizedTarget(token, mode);
    }
  }

  async function loadAuthorizedTarget(token: number, mode: OpenTargetMode = 'browse') {
    if (loading || printingPdf) {
      queuedAuthorizedTarget = { token, mode };
      return;
    }
    recordCurrentCheckpoint();
    errorMessage = null;
    pendingRelativePrompt = null;
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    const view = hostIsMobile && mode === 'browse' ? androidViewSeq : null;
    const isCurrent = () => seq === requestSeq && (view === null || view === androidViewSeq);
    busyLabel = '正在打开工作区...';
    try {
      await flushCurrentPosition();
      if (!isCurrent()) return;
      const res = await openAuthorizedTarget(token, sessionEpoch, seq, mode);
      if (!isCurrent()) return;
      if (mode === 'import') {
        const counts = res.shelfImport;
        replaceShelf(res.workspaces, counts?.readingProgress);
        recentFiles = res.recentFiles;
        if (counts?.unavailableTargets) unavailableTargets = counts.unavailableTargets;
        if (!counts) {
          showToast('已导入书架');
        } else {
          const result = `已选 ${counts.requested} 项，新增 ${counts.added} 项，已包含 ${counts.covered} 项`;
          if (counts.failed) errorMessage = `${result}，失败 ${counts.failed} 项。请检查文件格式和读取权限。`;
          else showToast(result);
        }
        return;
      }
      const explicit = res.openedFileExplicitly || res.workspace.kind === 'single-file';
      if (explicit && !res.document) {
        errorMessage = '未能打开目标文档，请检查文件是否可读。';
        return;
      }
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (explicit) {
        enterReaderStage(viewStage === 'library');
        if (mobileMode) mobileChromeVisible = true;
      } else if (viewStage === 'library') {
        librarySelectedFolder = null;
        showToast(`已添加文件夹「${res.workspace.displayName}」`);
      } else if (filesOverlayMode) {
        showFiles = false;
      }
    } catch (err) {
      if (!isCurrent()) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq && busyLabel === '正在打开工作区...') busyLabel = null;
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
    busyLabel = '正在打开使用指南...';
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
      if (res.openedFileExplicitly || res.workspace.kind === 'single-file' || res.document !== null) {
        enterReaderStage(viewStage === 'library');
      } else if (viewStage === 'library') {
        showToast('已加载使用指南');
      } else if (filesOverlayMode) {
        showFiles = false;
      }
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function enterReaderStage(fromLibrary = false) {
    // An explicit selection also wins when the shelf can reuse the cached page.
    androidViewSeq++;
    viewStage = 'reader';
    if (fromLibrary && !mobileMode) {
      showFiles = false;
    }
  }

  async function handleGoHome() {
    if (loading || printingPdf) return;
    androidViewSeq++;
    stopAutoScroll();
    ttsController?.stop();
    await flushCurrentPosition();
    if (!mobileMode && windowMode.borderless && !windowMode.windowLocked) {
      handleCommitWindowMode({ borderless: false });
    }
    librarySelectedFolder = null;
    handleCloseFindBar();
    contextMenu = null;
    pendingRelativePrompt = null;
    // Transient overlays belong to the reader view: dismiss them when leaving it.
    closeDictionaryPopover();
    pendingExternalUrl = null;
    if (pdfExtractOpen || pdfExtractBusy || pdfExtractPickPending) {
      cancelPdfExtraction(true);
    }
    viewStage = 'library';
    mobileSheet = null;
    mobileChromeVisible = true;
    mobileBatchSelecting = false;
  }

  function handleAndroidIncomingUris(uris: string[], action?: string | null) {
    if (!uris.length) return;
    if (action === 'view' && uris.length === 1) {
      finishReconnect(false);
      // Assign priority at receipt, before the provider starts copying the document.
      const view = ++androidViewSeq;
      const navigation = requestSeq;
      return stageAndroidUris(uris, 'browse', () => view === androidViewSeq && navigation === requestSeq);
    }
    // Independent shares are additive. Do not let two imports cancel one another.
    androidShareQueue = androidShareQueue.then(() => stageAndroidUris(uris, 'import'));
    return androidShareQueue;
  }

  async function stageAndroidUris(uris: string[], mode: OpenTargetMode, current = () => true) {
    const job = ++androidStageSeq;
    const label = '正在导入文档...';
    busyLabel = label;
    try {
      const token = await importIncomingContentUris(uris, mode);
      if (!current()) return;
      if (token !== null) {
        await loadAuthorizedTarget(token, mode);
      } else {
        errorMessage = '未能读取外部文档，请检查文件和读取权限。';
      }
    } catch (err) {
      if (current()) errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      if (job === androidStageSeq && busyLabel === label) busyLabel = null;
    }
  }

  async function handleAndroidHardwareBack() {
    if (reconnectPrompt) {
      finishReconnect(false);
      return;
    }
    if (closeDialogOpen) {
      if (!closePending) {
        closeDialogOpen = false;
        closeSaveError = null;
      }
      return;
    }
    if (updateDialogOpen) {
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
      return;
    }
    if (exportPdfOpen) {
      if (!printingPdf && !dialogPending) {
        exportPdfOpen = false;
      }
      return;
    }
    if (pdfExtractOpen) {
      if (pdfExtractPickPending) {
        return;
      }
      if (pdfExtractBusy) {
        cancelPdfExtraction(false);
        return;
      }
      pdfExtractOpen = false;
      return;
    }
    if (mobileActionTarget) {
      mobileActionTarget = null;
      return;
    }
    if (metaEditorTarget) {
      metaEditorTarget = null;
      return;
    }
    if (tagEditorTarget) {
      tagEditorTarget = null;
      return;
    }
    if (renameTarget) {
      renameTarget = null;
      return;
    }
    if (shortcutsOpen) {
      shortcutsOpen = false;
      return;
    }
    if (workspaceSearchOpen) {
      workspaceSearchOpen = false;
      return;
    }
    if (globalAnnotationsOpen) {
      globalAnnotationsOpen = false;
      return;
    }
    if (readingStatsOpen) {
      readingStatsOpen = false;
      return;
    }
    if (appSettingsOpen) {
      appSettingsOpen = false;
      return;
    }
    if (quickSwitcherOpen) {
      quickSwitcherOpen = false;
      return;
    }
    if (dictionaryPopover.open) {
      closeDictionaryPopover();
      return;
    }
    if (mobileSheet !== null) {
      mobileSheet = null;
      return;
    }
    if (findOpen) {
      handleCloseFindBar();
      return;
    }
    if (viewStage === 'reader') {
      mobileSheet = null;
      mobileChromeVisible = true;
      await handleGoHome();
      return;
    }
    if (viewStage === 'library' && (mobileHomeTab === 'shelf' || mobileHomeTab === 'recent')) {
      if (mobileLibraryViewRef?.dismissTransientUi()) {
        return;
      }
    }
    if (viewStage === 'library' && mobileHomeTab !== 'shelf') {
      mobileBatchSelecting = false;
      mobileHomeTab = 'shelf';
      return;
    }
    const now = Date.now();
    if (now - lastAndroidBackPressAt < 2000) {
      void androidExitApp();
    } else {
      lastAndroidBackPressAt = now;
      showToast('再按一次返回键退出留白');
    }
  }

  function handleAndroidVolumeKey(direction: 'up' | 'down') {
    if (
      isLibraryStage ||
      !activeDocument ||
      anyOverlayModalOpen ||
      mobileSheet !== null ||
      findOpen ||
      dictionaryPopover.open
    ) {
      return;
    }
    const delta: 1 | -1 = direction === 'down' ? 1 : -1;
    if (activeDocument.format === 'pdf') {
      pdfView?.stepPage?.(delta);
    } else if (
      (activeDocument.format === 'cbz' && mobilePrefs.cbzReadingMode !== 'vertical-strip') ||
      (preferences.readingLayout ?? 'scroll') !== 'scroll'
    ) {
      markdownView?.turnPage(delta);
    } else {
      markdownView?.scrollByPixels(delta * Math.round((window.innerHeight || 600) * 0.78));
    }
  }

  const mobileIsDarkTheme = $derived(
    !resolveAndroidSystemBarStyle(
      theme,
      preferences.paperPreset,
      preferences.customThemeColors,
      false,
      prefersDark,
    ).darkIcons,
  );

  const mobilePdf = $derived(
    mobileMode && activeDocument?.format === 'pdf'
      ? { page: pdfCurrentPage, total: pdfView?.getTotalPages() ?? 0, controls: pdfView?.getMobileControls() }
      : null,
  );

  const mobileHasSections = $derived(
    activeDocument?.format === 'pdf' || (activeDocument?.section?.total ?? 0) > 1,
  );

  const mobileCanPrevSection = $derived(
    activeDocument?.format === 'pdf'
      ? pdfCurrentPage > 1
      : Boolean(activeDocument?.section && activeDocument.section.index > 0),
  );

  const mobileCanNextSection = $derived(
    activeDocument?.format === 'pdf'
      ? pdfCurrentPage < (mobilePdf?.total ?? 0)
      : Boolean(
          activeDocument?.section &&
            activeDocument.section.index + 1 < activeDocument.section.total,
        ),
  );

  function handleMobileToggleDayNight() {
    if (mobileIsDarkTheme) {
      if (preferences.paperPreset === 'oled' || preferences.paperPreset === 'custom') {
        handleChangePreferences({ ...preferences, paperPreset: 'default' });
      }
      handleChangeTheme('light');
    } else {
      if (
        preferences.paperPreset === 'xuanzhi' ||
        preferences.paperPreset === 'eyecare' ||
        preferences.paperPreset === 'parchment' ||
        preferences.paperPreset === 'custom'
      ) {
        handleChangePreferences({ ...preferences, paperPreset: 'default' });
      }
      handleChangeTheme('dark');
    }
  }

  function handleMobileStepSection(delta: -1 | 1) {
    if (!activeDocument) return;
    if (activeDocument.format === 'pdf') {
      pdfView?.stepPage?.(delta);
      return;
    }
    const sec = activeDocument.section;
    if (!sec) return;
    const target = sec.index + delta;
    if (target >= 0 && target < sec.total) {
      void handleSelectSection(target);
    }
  }

  function handleMobileSeekProgress(ratio: number) {
    if (!activeDocument) return;
    const safe = Math.min(1, Math.max(0, Number.isFinite(ratio) ? ratio : 0));
    progress = safe;
    markdownView?.seekToProgress(safe);
  }

  function updateMobileFinished(key: string, finished: boolean, renamedTo?: string) {
    if (mobileFinished.has(key) === finished) return;
    const next = new Set(mobileFinished);
    if (finished) next.add(key);
    else next.delete(key);
    if (renamedTo) next.add(renamedTo);
    mobileFinished = next;
    if (!saveMobileFinished(next)) showToast('无法保存读完标记，本次使用期间有效');
  }

  function clearMobileFinishedPaths(paths: string[]) {
    let next: Set<string> | null = null;
    for (const path of paths) {
      const key = normalizeProgressKey(path);
      if (mobileFinished.has(key)) {
        next ??= new Set(mobileFinished);
        next.delete(key);
      }
    }
    if (!next) return;
    mobileFinished = next;
    if (!saveMobileFinished(next)) showToast('无法保存读完标记，本次使用期间有效');
  }

  const mobileActionSheetItems = $derived.by((): MobileActionSheetItem[] => {
    const target = mobileActionTarget;
    if (!target) return [];
    const { item, inRecent } = target;
    const isGuide = isGuidePath(item.path);
    const inShelf = isBookPathInShelf(item.path);
    const inWorkspace = item.source === 'workspace';
    const items: MobileActionSheetItem[] = [
      {
        id: 'mob-open',
        label: '打开阅读',
        onSelect: () => void handleOpenBookFromLibrary(item),
      },
      {
        id: 'mob-fav',
        label: item.isFavorite ? '取消收藏' : '收藏书籍',
        onSelect: () => void handleToggleFavorite(item.path, item.title),
      },
      {
        id: 'mob-tags',
        label: '管理标签',
        onSelect: () => handleOpenTagEditor(item),
      },
      {
        id: 'mob-meta',
        label: '编辑元信息',
        onSelect: () => handleOpenMetaEditor(item),
      },
    ];
    if (!inShelf && !isGuide) {
      items.push({
        id: 'mob-add-shelf',
        label: '加入书架',
        onSelect: () => void handleAddToShelf(item.path),
      });
    }
    const key = normalizeProgressKey(item.path);
    const marked = mobileFinished.has(key);
    if (marked || item.progress < 1) {
      items.splice(2, 0, {
        id: 'mob-finished',
        label: marked ? '取消读完标记' : '标记为已读完',
        onSelect: () => updateMobileFinished(key, !marked),
      });
    }
    if ((readingProgress[key] ?? 0) > 0) {
      items.push({
        id: 'mob-reset-progress',
        label: '重置阅读进度',
        onSelect: () => void handleResetReadingProgress(item.path),
      });
    }
    if (inRecent) {
      items.push({
        id: 'mob-remove-recent',
        label: '从最近阅读移除',
        onSelect: () => void handleRemoveRecent(item.path),
      });
    }
    if (inWorkspace && !isGuide && (!hostIsMobile || isManagedMobileCopy(item, mobileLibraryRoot))) {
      items.push({
        id: 'mob-remove-file',
        label: hostIsMobile ? '移除本地副本…' : '移入回收站…',
        danger: true,
        onSelect: () => void handleTrashFile(item.path),
      });
    }
    return items;
  });

  async function handleOpenBookFromLibrary(item: LibraryBookItem) {
    if (loading || printingPdf) return;
    if (canReuseDocument(item.path)) {
      errorMessage = null;
      enterReaderStage(true);
      return;
    }
    let ok = false;
    if (item.source === 'favorite') {
      ok = await handleSelectFavorite(item.path);
    } else if (item.source === 'recent') {
      ok = await handleSelectRecent(item.path);
    } else {
      ok = await handleSelectFile(item.path);
    }
    if (ok && activeDocument?.path && samePathCI(activeDocument.path, item.path)) {
      enterReaderStage(true);
    }
  }

  async function openFromSwitcher(kind: 'workspace' | 'favorite' | 'recent', path: string) {
    const fromLibrary = viewStage === 'library';
    let ok = false;
    if (kind === 'favorite') {
      ok = await handleSelectFavorite(path);
    } else if (kind === 'recent') {
      ok = await handleSelectRecent(path);
    } else {
      ok = await handleSelectFile(path);
    }
    if (ok && activeDocument?.path && samePathCI(activeDocument.path, path)) {
      enterReaderStage(fromLibrary);
    }
  }

  async function handleSelectFile(path: string): Promise<boolean> {
    if (loading || printingPdf) return false;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (canReuseDocument(path)) {
      if (filesOverlayMode) showFiles = false;
      return true;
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
      if (seq !== requestSeq) return false;
      const res = await readMarkdownFile(path, sessionEpoch, seq);
      if (!(await allowReopen(res.document, res.position, seq)) || seq !== requestSeq) return false;
      workspace = res.workspace;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
      return true;
    } catch (err) {
      if (seq !== requestSeq) return false;
      errorMessage = openFailure(path, err);
      return false;
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleSelectRecent(path: string): Promise<boolean> {
    if (loading || printingPdf) return false;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (canReuseDocument(path)) {
      if (filesOverlayMode) showFiles = false;
      return true;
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
      if (seq !== requestSeq) return false;
      const res = await openRecentFile(path, sessionEpoch, seq);
      if (!(await allowReopen(res.document, res.position, seq)) || seq !== requestSeq) return false;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
      return true;
    } catch (err) {
      if (seq !== requestSeq) return false;
      errorMessage = openFailure(path, err);
      return false;
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleSelectFavorite(path: string): Promise<boolean> {
    if (loading || printingPdf) return false;
    errorMessage = null;
    pendingRelativePrompt = null;
    if (canReuseDocument(path)) {
      if (filesOverlayMode) showFiles = false;
      return true;
    }
    recordCurrentCheckpoint();
    pendingJumpTarget = null;
    clearPendingJumps();
    pdfExternallyChanged = false;
    clearFindStateOnly();
    const seq = ++requestSeq;
    busyLabel = '正在打开收藏文档...';
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq) return false;
      const res = await openFavoriteFile(path, sessionEpoch, seq);
      if (!(await allowReopen(res.document, res.position, seq)) || seq !== requestSeq) return false;
      workspace = res.workspace;
      workspaces = res.workspaces;
      activeDocument = res.document;
      initialPosition = res.position;
      recentFiles = res.recentFiles;
      if (filesOverlayMode) showFiles = false;
      return true;
    } catch (err) {
      if (seq !== requestSeq) return false;
      errorMessage = openFailure(path, err);
      return false;
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  async function handleToggleFavorite(path: string, title?: string) {
    try {
      const res = await toggleFavoriteFile(path, title ?? null);
      favoriteFiles = res.favoriteFiles;
      showToast(res.isFavorite ? '已添加到收藏' : '已取消收藏');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleOpenExternalEditor(path: string) {
    try {
      await openInExternalEditor(path);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleExportMermaid(format: 'svg' | 'png', svgHtml: string, source: string) {
    if (dialogPending) return;
    dialogPending = true;
    try {
      const baseTitle = activeDocument?.title ?? 'mermaid-diagram';
      const defaultName = `${baseTitle}-diagram.${format}`;
      const payload =
        format === 'svg'
          ? exportSvgDocument(svgHtml, theme)
          : await exportMermaidToPngBase64(svgHtml, source, theme);
      const saved = await saveExportedMedia(format, payload, defaultName);
      if (saved) {
        showToast(`已导出 ${format.toUpperCase()} 图表`);
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  function persistSidebarWidth(width: number) {
    try {
      window.localStorage.setItem(SIDEBAR_WIDTH_KEY, String(width));
    } catch {
      // Ignore storage errors
    }
  }

  function handleSidebarResizeStart(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    resizingSidebar = true;
    sidebarResizeStartX = event.clientX;
    sidebarResizeStartW = sidebarWidth;
    (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  }

  function handleSidebarResizeMove(event: PointerEvent) {
    if (!resizingSidebar) return;
    const next = Math.round(sidebarResizeStartW + (event.clientX - sidebarResizeStartX));
    sidebarWidth = Math.min(MAX_SIDEBAR_WIDTH, Math.max(MIN_SIDEBAR_WIDTH, next));
  }

  function handleSidebarResizeEnd(event: PointerEvent) {
    if (!resizingSidebar) return;
    resizingSidebar = false;
    (event.currentTarget as HTMLElement | null)?.releasePointerCapture?.(event.pointerId);
    persistSidebarWidth(sidebarWidth);
  }

  function handleSidebarResizeKeyDown(event: KeyboardEvent) {
    const step = event.shiftKey ? 24 : 12;
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      sidebarWidth = Math.max(MIN_SIDEBAR_WIDTH, sidebarWidth - step);
      persistSidebarWidth(sidebarWidth);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      sidebarWidth = Math.min(MAX_SIDEBAR_WIDTH, sidebarWidth + step);
      persistSidebarWidth(sidebarWidth);
    } else if (event.key === 'Home') {
      event.preventDefault();
      sidebarWidth = MIN_SIDEBAR_WIDTH;
      persistSidebarWidth(sidebarWidth);
    } else if (event.key === 'End') {
      event.preventDefault();
      sidebarWidth = MAX_SIDEBAR_WIDTH;
      persistSidebarWidth(sidebarWidth);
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
    favoriteFiles = res.favoriteFiles ?? favoriteFiles;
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
      if (librarySelectedFolder && samePathCI(librarySelectedFolder, rootPath)) {
        librarySelectedFolder = null;
      }
      const secTargetPath = secondaryDocument?.path ?? secondaryPendingPath;
      if (secTargetPath) {
        const normRoot = normalizeProgressKey(rootPath).replace(/\/+$/, '');
        const normSec = normalizeProgressKey(secTargetPath);
        if (normSec === normRoot || normSec.startsWith(`${normRoot}/`)) {
          handleCloseSplit();
        }
      }
      applyFileMutation(res, seq === requestSeq);
      unavailableTargets = unavailableTargets.filter((target) => !samePathCI(target.path, rootPath));
      showToast(hostIsMobile ? '已移出书架，原文件和本地副本均已保留' : '已从侧栏移除（原文件未删除）');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleRemoveRecent(path: string, noteInFolder = false) {
    try {
      recentFiles = await removeRecentFile(path);
      showToast(
        noteInFolder
          ? '已从「最近」移出（该文件仍属于已打开的文件夹）'
          : '已从最近阅读记录移除',
      );
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleBatchRemoveRecent(paths: string[]) {
    if (paths.length === 0) return;
    errorMessage = null;
    try {
      let latest = recentFiles;
      for (const path of paths) {
        latest = await removeRecentFile(path);
      }
      recentFiles = latest;
      showToast(`已移出 ${paths.length} 条浏览记录`);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleAddToShelf(path: string) {
    if (loading || printingPdf) return;
    errorMessage = null;
    const seq = ++requestSeq;
    try {
      const res = await addToShelf(path, sessionEpoch, seq);
      if (!res) return;
      applyFileMutation(res, seq === requestSeq);
      unavailableTargets = unavailableTargets.filter((target) => !samePathCI(target.path, path));
      showToast('已加入书架');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleRemoveLibraryItem(path: string) {
    if (loading || printingPdf) return;
    errorMessage = null;
    const seq = ++requestSeq;
    try {
      if (samePathCI(path, activeDocument?.path)) {
        await flushCurrentPosition();
      }
      const res = await removeLibraryItem(
        path,
        activeDocument?.path ?? null,
        sessionEpoch,
        seq,
      );
      navHistory.removePath(path);
      syncHistoryFlags();
      if (tagEditorTarget && samePathCI(tagEditorTarget.path, path)) {
        tagEditorTarget = null;
      }
      if (metaEditorTarget && samePathCI(metaEditorTarget.path, path)) {
        metaEditorTarget = null;
      }
      if (
        splitOpen &&
        (samePathCI(path, secondaryDocument?.path) || samePathCI(path, secondaryPendingPath))
      ) {
        handleCloseSplit();
      }
      applyFileMutation(res, seq === requestSeq);
      showToast('已从书架移出（原文件未删除）');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleClearRecentFiles() {
    try {
      const res = await clearRecentFiles();
      recentFiles = res.recentFiles;
      showToast(
        res.removedCount > 0
          ? `已清空 ${res.removedCount} 条最近阅读记录`
          : '最近阅读记录已为空',
      );
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleClearLibrary() {
    if (loading || printingPdf || dialogPending) return;
    errorMessage = null;
    dialogPending = true;
    const seq = ++requestSeq;
    try {
      const res = await clearLibraryRecords(sessionEpoch, seq);
      if (!res) return;
      navHistory.clear();
      syncHistoryFlags();
      librarySelectedFolder = null;
      tagEditorTarget = null;
      if (splitOpen) {
        handleCloseSplit();
      }
      applyFileMutation(res, seq === requestSeq);
      unavailableTargets = [];
      showToast('已清空书架（原文件未删除）');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleResetReadingProgress(path: string) {
    try {
      await resetReadingPosition(path);
      const key = normalizeProgressKey(path);
      positionAttempts.delete(key);
      failedPositions.delete(key);
      refreshPositionError();
      updateMobileFinished(key, false);
      if (key in readingProgress) {
        const nextMap = { ...readingProgress };
        delete nextMap[key];
        readingProgress = nextMap;
      }
      if (samePathCI(activeDocument?.path, path)) {
        initialPosition = null;
        // The cached document contains the old chapter's HTML, not just its scroll offset.
        activeDocument = null;
        clearPendingJumps();
        pendingJumpTarget = null;
        navHistory.removePath(path);
        syncHistoryFlags();
      }
      showToast('已重置阅读进度');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handlePruneMissingRecent() {
    try {
      const res = await pruneMissingRecentFiles();
      recentFiles = res.recentFiles;
      showToast(
        res.removedCount > 0
          ? `已清理 ${res.removedCount} 条失效记录`
          : '最近阅读记录均有效，无需清理',
      );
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
        const oldKey = normalizeProgressKey(target.path);
        const newKey = normalizeProgressKey(nextPath);
        if (oldKey !== newKey) updateMobileFinished(oldKey, false, newKey);
        if (oldKey !== newKey && oldKey in readingProgress) {
          const nextMap = { ...readingProgress };
          nextMap[newKey] = nextMap[oldKey];
          delete nextMap[oldKey];
          readingProgress = nextMap;
        }
        if (oldKey !== newKey && oldKey in bookTags) {
          const nextTags = { ...bookTags };
          nextTags[newKey] = nextTags[oldKey];
          delete nextTags[oldKey];
          bookTags = nextTags;
        }
        if (oldKey !== newKey && oldKey in bookMetadata) {
          const nextMeta = { ...bookMetadata };
          nextMeta[newKey] = nextMeta[oldKey];
          delete nextMeta[oldKey];
          bookMetadata = nextMeta;
        }
        if (metaEditorTarget && samePathCI(metaEditorTarget.path, target.path)) {
          metaEditorTarget = { ...metaEditorTarget, path: nextPath };
        }
        if (openTabs.some((tab) => samePathCI(tab.path, target.path))) {
          openTabs = openTabs
            .filter((tab) => samePathCI(tab.path, target.path) || !samePathCI(tab.path, nextPath))
            .map((tab) => samePathCI(tab.path, target.path)
              ? { ...tab, path: nextPath, fileName: newName, title: tab.title === tab.fileName ? newName : tab.title }
              : tab);
          persistOpenTabs(openTabs);
        }
        navHistory.renamePath(target.path, nextPath);
        syncHistoryFlags();
        if (
          samePathCI(target.path, secondaryDocument?.path) ||
          samePathCI(target.path, secondaryPendingPath)
        ) {
          const secIdx = secondaryDocument?.section?.index ?? null;
          if (viewportWidth >= SPLIT_BREAKPOINT && splitOpen) {
            void handleOpenInSplit(nextPath, secIdx);
          } else {
            secondaryPendingPath = null;
            if (splitOpen) {
              const secSeq = ++splitRequestSeq;
              void readSecondaryDocument(nextPath, secIdx, sessionEpoch)
                .then((doc) => {
                  if (secSeq === splitRequestSeq && splitOpen) {
                    secondaryInitialPosition = null;
                    secondaryDocument = doc;
                  }
                })
                .catch(() => {
                  if (secSeq === splitRequestSeq) handleCloseSplit();
                });
            }
          }
        }
      }
      // Always apply completed disk mutations & close the rename dialog!
      applyFileMutation(res, seq === requestSeq);
      renameTarget = null;
      if (res.warning) errorMessage = res.warning;
      else showToast(`已重命名为 ${newName}`);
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
      openTabs = openTabs.filter((tab) => !samePathCI(tab.path, path));
      persistOpenTabs(openTabs);
      const trashedKey = normalizeProgressKey(path);
      updateMobileFinished(trashedKey, false);
      if (trashedKey in readingProgress) {
        const nextMap = { ...readingProgress };
        delete nextMap[trashedKey];
        readingProgress = nextMap;
      }
      if (trashedKey in bookTags) {
        const nextTags = { ...bookTags };
        delete nextTags[trashedKey];
        bookTags = nextTags;
      }
      if (trashedKey in bookMetadata) {
        const nextMeta = { ...bookMetadata };
        delete nextMeta[trashedKey];
        bookMetadata = nextMeta;
      }
      if (tagEditorTarget && samePathCI(tagEditorTarget.path, path)) {
        tagEditorTarget = null;
      }
      if (metaEditorTarget && samePathCI(metaEditorTarget.path, path)) {
        metaEditorTarget = null;
      }
      navHistory.removePath(path);
      syncHistoryFlags();
      if (
        splitOpen &&
        (samePathCI(path, secondaryDocument?.path) || samePathCI(path, secondaryPendingPath))
      ) {
        handleCloseSplit();
      }
      applyFileMutation(res, seq === requestSeq);
      showToast(hostIsMobile ? '已移除本地副本' : '已移入系统回收站');
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      dialogPending = false;
    }
  }

  async function handleRefreshAllWorkspaces() {
    if (loading || refreshingShelf || (!workspaces.length && !unavailableTargets.length)) return;
    refreshingShelf = true;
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
        applyShelfRefresh(refreshed);
        showToast(unavailableTargets.length ? `仍有 ${unavailableTargets.length} 项暂时不可用` : '已刷新工作区');
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      refreshingShelf = false;
    }
  }

  async function handleReloadActiveDocument() {
    if (loading || renameBusy || printingPdf || !activeDocument?.path) return;
    wikilinkPreviewCache.clear();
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
      if (!(await allowReopen(refreshed, savedPos, seq)) || seq !== requestSeq) return;
      pdfExternallyChanged = false;
      pendingFindScroll = false;
      activeDocument = refreshed;
      initialPosition = savedPos;
      if (refreshed.format !== 'pdf') {
        showToast('已重新加载文档');
      }
    } catch (err) {
      if (seq !== requestSeq) return;
      errorMessage = openFailure(curPath, err);
    } finally {
      if (seq === requestSeq) busyLabel = null;
    }
  }

  function fileBaseName(path: string): string {
    const parts = path.replace(/\\/g, '/').split('/').filter(Boolean);
    return parts[parts.length - 1] ?? path;
  }

  function isGuidePath(p: string): boolean {
    return normalizeProgressKey(p).endsWith('/samples/welcome.md');
  }

  function isBundledGuidePath(p: string): boolean {
    return isGuidePath(p);
  }

  function shelfFile(roots: WorkspaceSnapshot[], path: string): WorkspaceNode | undefined {
    const key = normalizeProgressKey(path);
    function find(nodes: WorkspaceNode[]): WorkspaceNode | undefined {
      for (const node of nodes) {
        if (node.isDir) {
          const child = find(node.children);
          if (child) return child;
        } else if (normalizeProgressKey(node.path) === key) return node;
      }
    }
    for (const root of roots) {
      const match = find(root.tree);
      if (match) return match;
    }
  }

  function isBookPathInShelf(path: string): boolean {
    return !!shelfFile(workspaces, path);
  }

  const activeDocumentPath = $derived(activeDocument?.path ?? null);

  const isActiveDocInShelf = $derived(
    activeDocumentPath ? isBookPathInShelf(activeDocumentPath) : false,
  );

  function handleLibraryBookContextMenu(
    event: MouseEvent,
    item: LibraryBookItem,
    inRecent: boolean,
    activeTab: 'all' | 'favorites' | 'recent' | 'folders' = 'all',
  ) {
    const inMountedFolder = item.source === 'workspace' && item.workspaceKind === 'folder';
    const inWorkspace = item.source === 'workspace';
    const isGuide = isGuidePath(item.path);
    const inShelf = isBookPathInShelf(item.path);
    const items: ContextMenuItem[] = [
      {
        type: 'action',
        id: 'lib-open',
        label: '打开阅读',
        onSelect: () => void handleOpenBookFromLibrary(item),
      },
      {
        type: 'action',
        id: 'lib-open-external',
        label: '在外部编辑器中打开',
        onSelect: () => void handleOpenExternalEditor(item.path),
      },
      {
        type: 'action',
        id: 'lib-toggle-fav',
        label: item.isFavorite ? '取消收藏' : '收藏书籍',
        onSelect: () => void handleToggleFavorite(item.path, item.title),
      },
      {
        type: 'action',
        id: 'lib-manage-tags',
        label: '管理标签…',
        onSelect: () => handleOpenTagEditor(item),
      },
      {
        type: 'action',
        id: 'lib-edit-meta',
        label: '编辑元信息…',
        onSelect: () => handleOpenMetaEditor(item),
      },
    ];
    if (!inShelf && !isGuide) {
      items.push({
        type: 'action',
        id: 'lib-add-shelf',
        label: '加入书架',
        onSelect: () => void handleAddToShelf(item.path),
      });
    }
    if (item.progress > 0) {
      items.push({
        type: 'action',
        id: 'lib-reset-progress',
        label: '重置阅读进度',
        onSelect: () => void handleResetReadingProgress(item.path),
      });
    }
    items.push(
      { type: 'separator', id: 'lib-sep-file' },
      {
        type: 'action',
        id: 'lib-reveal',
        label: '在文件管理器中显示',
        onSelect: () => void handleRevealInExplorer(item.path, false),
      },
      {
        type: 'action',
        id: 'lib-copy-path',
        label: '复制文件路径',
        onSelect: () => void handleCopyText(item.path, '已复制文件路径'),
      },
    );
    if (inWorkspace && !isGuide) {
      items.push({
        type: 'action',
        id: 'lib-rename',
        label: '重命名…',
        onSelect: () => handleOpenRename(item.path, item.fileName),
      });
    }
    items.push({ type: 'separator', id: 'lib-sep-remove' });
    if (inMountedFolder) {
      if (inRecent) {
        items.push({
          type: 'action',
          id: 'lib-remove-recent',
          label: '从浏览记录移出',
          onSelect: () => void handleRemoveRecent(item.path, activeTab !== 'recent'),
        });
      }
      if (item.workspaceRoot) {
        items.push({
          type: 'action',
          id: 'lib-remove-folder',
          label: '移出所属文件夹',
          onSelect: () => void handleCloseWorkspaceRoot(item.workspaceRoot!),
        });
      }
    } else {
      if (inShelf && item.workspaceKind === 'single-file') {
        items.push({
          type: 'action',
          id: 'lib-remove-item',
          label: '从书架移出',
          onSelect: () => void handleRemoveLibraryItem(item.path),
        });
      }
      if (inRecent) {
        items.push({
          type: 'action',
          id: 'lib-remove-recent',
          label: '从浏览记录移出',
          onSelect: () => void handleRemoveRecent(item.path, activeTab !== 'recent'),
        });
      }
    }
    if (activeTab === 'recent' && recentFiles.length > 0) {
      items.push({
        type: 'action',
        id: 'lib-clear-recent',
        label: '清空浏览记录',
        danger: true,
        onSelect: () => void handleClearRecentFiles(),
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
          onSelect: () => void handleTrashFile(item.path),
        },
      );
    }
    contextMenu = { x: event.clientX, y: event.clientY, items };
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
          librarySelectedFolder = folder.path;
        },
      },
      {
        type: 'action',
        id: 'lib-folder-refresh',
        label: '刷新文件夹',
        onSelect: () => void handleRefreshAllWorkspaces(),
      },
      {
        type: 'action',
        id: 'lib-folder-reveal',
        label: '在文件管理器中打开',
        onSelect: () => void handleRevealInExplorer(folder.path, true),
      },
      {
        type: 'action',
        id: 'lib-folder-copy-path',
        label: '复制文件夹路径',
        onSelect: () => void handleCopyText(folder.path, '已复制文件夹路径'),
      },
      { type: 'separator', id: 'lib-folder-sep' },
      {
        type: 'action',
        id: 'lib-folder-remove',
        label: '从书架移出',
        onSelect: () => void handleCloseWorkspaceRoot(folder.path),
      },
    ];
    contextMenu = { x: event.clientX, y: event.clientY, items };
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
        onSelect: () => void handleOpenFile(),
      },
      {
        type: 'action',
        id: 'lib-bg-open-folder',
        label: '打开文件夹…',
        shortcut: 'Ctrl+Shift+O',
        onSelect: () => void handleOpenFolder(),
      },
    ];
    if (samplesAvailable) {
      items.push({
        type: 'action',
        id: 'lib-bg-open-guide',
        label: '打开使用指南',
        onSelect: () => void handleOpenSamples(),
      });
    }
    if (workspaces.length > 0 || !ctx.isWelcomeScreen) {
      items.push({ type: 'separator', id: 'lib-bg-sep-view' });
      if (workspaces.length > 0) {
        items.push({
          type: 'action',
          id: 'lib-bg-refresh',
          label: '刷新书架',
          onSelect: () => void handleRefreshAllWorkspaces(),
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
    if (recentFiles.length > 0 || workspaces.length > 0 || favoriteFiles.length > 0) {
      items.push({ type: 'separator', id: 'lib-bg-sep-clean' });
      if (recentFiles.length > 0) {
        items.push(
          {
            type: 'action',
            id: 'lib-bg-prune-recent',
            label: '清理失效记录',
            onSelect: () => void handlePruneMissingRecent(),
          },
          {
            type: 'action',
            id: 'lib-bg-clear-recent',
            label: '清空浏览记录',
            danger: true,
            onSelect: () => void handleClearRecentFiles(),
          },
        );
      }
      items.push({
        type: 'action',
        id: 'lib-bg-clear-library',
        label: '清空书架…',
        danger: true,
        onSelect: () => void handleClearLibrary(),
      });
    }
    contextMenu = { x: event.clientX, y: event.clientY, items };
  }

  function handleSidebarContextMenu(event: MouseEvent, target: SidebarContextTarget) {
    const items: ContextMenuItem[] = [];

    if (target.kind === 'folder-file') {
      const { node } = target;
      const isCurrent = samePathCI(node.path, activeDocument?.path);
      const isFav = favoriteFiles.some((item) => samePathCI(item.path, node.path));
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
          id: 'open-split',
          label: '在右侧分屏打开',
          onSelect: () => void handleOpenInSplit(node.path),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void handleToggleFavorite(node.path),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void handleOpenExternalEditor(node.path),
        },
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
      const isFav = favoriteFiles.some((item) => samePathCI(item.path, ws.rootPath));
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
          id: 'open-split',
          label: '在右侧分屏打开',
          onSelect: () => void handleOpenInSplit(ws.rootPath),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void handleToggleFavorite(ws.rootPath, name),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void handleOpenExternalEditor(ws.rootPath),
        },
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
    } else if (target.kind === 'favorite') {
      const { entry } = target;
      items.push(
        {
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void handleSelectFavorite(entry.path),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void handleOpenExternalEditor(entry.path),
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
          id: 'unfav',
          label: '取消收藏',
          onSelect: () => void handleToggleFavorite(entry.path),
        },
        {
          type: 'action',
          id: 'trash',
          label: '移入回收站…',
          danger: true,
          onSelect: () => void handleTrashFile(entry.path),
        },
      );
    } else if (target.kind === 'recent') {
      const { entry } = target;
      const isFav = favoriteFiles.some((item) => samePathCI(item.path, entry.path));
      items.push(
        {
          type: 'action',
          id: 'open',
          label: '打开阅读',
          onSelect: () => void handleSelectRecent(entry.path),
        },
        {
          type: 'action',
          id: 'toggle-fav',
          label: isFav ? '取消收藏' : '收藏文档',
          onSelect: () => void handleToggleFavorite(entry.path, entry.title),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          onSelect: () => void handleOpenExternalEditor(entry.path),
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
      // Capture the selection anchor before any menu interaction can collapse the
      // selection; both annotation actions and dictionary lookup reuse it so
      // "存为批注" lands on the right text.
      const selectionAnchor: AnnotationAnchor | null =
        activeDocument?.format === 'pdf'
          ? activeDocument?.path
            ? (pdfView?.extractSelectionPageAnchor() ?? null)
            : null
          : activeDocument?.path
            ? (markdownView?.extractCurrentSelectionAnchor() ?? null)
            : null;
      if (activeDocument?.format === 'pdf' && activeDocument?.path) {
        const preCapturedAnchor = pdfView?.extractSelectionPageAnchor() ?? null;
        if (preCapturedAnchor) {
          items.push({
            type: 'action',
            id: 'pdf-highlight-selection',
            label: '摘录选中文本为批注',
            onSelect: () => void handleCreateAnnotation(preCapturedAnchor, 'yellow', ''),
          });
        }
      } else if (activeDocument?.path) {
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
          id: 'lookup-dict-selection',
          label: '离线查词…',
          shortcut: 'Ctrl+Shift+D',
          onSelect: () => {
            const cleanWord = info.selectionText.replace(/\s+/g, ' ').trim().slice(0, 80);
            if (!cleanWord) return;
            void openDictionaryLookup(
              cleanWord,
              new DOMRect(event.clientX, event.clientY, 0, 0),
              selectionAnchor,
            );
          },
        },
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

    if (activeDocument?.format === 'pdf' && activeDocument?.path) {
      const targetPage = pdfCurrentPage;
      items.push({
        type: 'action',
        id: 'pdf-page-note',
        label: `为第 ${targetPage} 页添加批注…`,
        onSelect: () => {
          if (mobileMode) {
            mobileSheet = 'annotations';
          } else {
            if (focusMode) focusMode = false;
            rightTab = 'annotations';
            showToc = true;
            if (filesOverlayMode) showFiles = false;
          }
        },
      });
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
      ...(!mobileMode
        ? [
            { type: 'separator' as const, id: 'sep-winmode' },
            {
              type: 'action' as const,
              id: 'toggle-borderless',
              label: windowMode.borderless ? '退出无边框模式' : '进入无边框模式',
              shortcut: 'Alt+B',
              disabled: windowMode.windowLocked,
              onSelect: () => handleCommitWindowMode({ borderless: !windowMode.borderless }),
            },
            {
              type: 'action' as const,
              id: 'cycle-transparency',
              label:
                windowMode.transparencyMode === 'off'
                  ? '透明模式：切换为背景透明'
                  : windowMode.transparencyMode === 'background'
                    ? '透明模式：切换为全部透明'
                    : '透明模式：关闭透明',
              onSelect: () => {
                const nextMode =
                  windowMode.transparencyMode === 'off'
                    ? 'background'
                    : windowMode.transparencyMode === 'background'
                      ? 'full'
                      : 'off';
                handleCommitWindowMode({ transparencyMode: nextMode });
              },
            },
            {
              type: 'action' as const,
              id: 'toggle-topmost',
              label: windowMode.alwaysOnTop ? '取消窗口置顶' : '窗口置顶',
              shortcut: 'Alt+T',
              onSelect: () => handleCommitWindowMode({ alwaysOnTop: !windowMode.alwaysOnTop }),
            },
            {
              type: 'action' as const,
              id: 'enter-window-lock',
              label: '锁定窗口（无边框防误触）',
              shortcut: 'Ctrl+Alt+L',
              onSelect: () => handleCommitWindowMode({ windowLocked: true }),
            },
          ]
        : []),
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
          id: 'toggle-fav',
          label: activeIsFavorite ? '取消收藏当前文档' : '收藏当前文档',
          shortcut: 'Ctrl+D',
          onSelect: () => void handleToggleFavorite(docPath, activeDocument?.title),
        },
        {
          type: 'action',
          id: 'open-external-editor',
          label: '在外部编辑器中打开',
          shortcut: 'Ctrl+E',
          onSelect: () => void handleOpenExternalEditor(docPath),
        },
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
          const savedPos = markdownView?.captureCurrentPosition() ?? initialPosition;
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
        if (
          splitOpen &&
          secondaryDocument?.format === 'markdown' &&
          secondaryDocument.path &&
          secondaryDocument.dialect.rawHtmlPolicy !== saved
        ) {
          const secPath = secondaryDocument.path;
          const secSeq = ++splitRequestSeq;
          secondaryLoading = true;
          try {
            const refreshedSec = await readSecondaryDocument(secPath, null, sessionEpoch);
            if (secSeq === splitRequestSeq && splitOpen && samePathCI(secondaryDocument?.path, secPath)) {
              secondaryDocument = refreshedSec;
            }
          } catch {
            // Leave existing secondary doc on transient error
          } finally {
            if (secSeq === splitRequestSeq) secondaryLoading = false;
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

  function handleChangeAnnotationStorage(nextMode: AnnotationStorageMode) {
    if (loading || backupBusy) return;
    annotationStorage = nextMode;
    const seq = ++annotationStorageSeq;
    annotationStorageSaveChain = annotationStorageSaveChain.then(async () => {
      if (seq !== annotationStorageSeq) return;
      try {
        const saved = await setAnnotationStorage(nextMode);
        lastCommittedAnnotationStorage = saved;
        if (seq !== annotationStorageSeq) return;
        annotationStorage = saved;
        showToast(
          saved === 'workspace-portable'
            ? '已切换为工作区 .reed/annotations/ 便携存储'
            : '已切换为应用目录批注存储',
        );
        // Reload current document annotations serially via annotationOpChain
        const docPath = activeDocument?.path;
        if (docPath) {
          const expectedDocSeq = annotationDocSeq;
          const reload = annotationOpChain.then(async () => {
            if (expectedDocSeq !== annotationDocSeq || !samePathCI(activeDocument?.path, docPath)) {
              return;
            }
            loadedAnnotationKey = `${normalizeProgressKey(docPath)}|${activeDocument?.format === 'pdf' ? 'pdf' : 'doc'}`;
            try {
              const items = await listAnnotations(docPath);
              if (expectedDocSeq === annotationDocSeq && samePathCI(activeDocument?.path, docPath)) {
                documentAnnotations = items;
                activeAnnotationId = null;
                orphanedAnnotationIds = new Set();
              }
            } catch (err) {
              if (expectedDocSeq === annotationDocSeq) {
                errorMessage = `重新加载批注失败：${err instanceof Error ? err.message : String(err)}`;
              }
            }
          });
          annotationOpChain = reload.then(() => undefined, () => undefined);
          await reload;
        }
      } catch (err) {
        if (seq === annotationStorageSeq) {
          annotationStorage = lastCommittedAnnotationStorage;
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  async function handleExportBackup() {
    if (loading || backupBusy || dialogPending) return;
    errorMessage = null;
    backupBusy = true;
    dialogPending = true;
    try {
      await flushPendingPreferenceSaves();
      await annotationStorageSaveChain;
      await annotationOpChain;
      const summary = await exportSyncBackup();
      if (summary) {
        const complete = `已导出备份：${summary.documentCount} 篇文档 · ${summary.annotationCount} 条批注`;
        if (summary.unavailableFolders) {
          errorMessage = `${complete}。${summary.unavailableFolders} 个文件夹暂时不可用，其中的便携批注未包含在内，请重新连接后再导出。`;
        } else {
          showToast(complete);
        }
      }
    } catch (err) {
      errorMessage = `导出备份失败：${err instanceof Error ? err.message : String(err)}`;
    } finally {
      backupBusy = false;
      dialogPending = false;
    }
  }

  async function handleImportBackup() {
    if (loading || backupBusy || dialogPending) return;
    errorMessage = null;
    backupBusy = true;
    dialogPending = true;
    try {
      await flushPendingPreferenceSaves();
      await annotationStorageSaveChain;
      await annotationOpChain;
      const summary = await importSyncBackup();
      if (!summary) return;
      themeSeq += 1;
      prefsSeq += 1;
      theme = summary.theme;
      preferences = summary.preferences;
      const parts = [
        `已恢复 ${summary.restoredDocuments} 篇，新增 ${summary.mergedAnnotations - summary.conflictCopies} 条批注`,
      ];
      if (summary.conflictCopies) parts.push(`保留 ${summary.conflictCopies} 条冲突副本`);
      if (summary.skippedAnnotations) parts.push(`跳过重复或无效批注 ${summary.skippedAnnotations} 条`);
      if (summary.unmatchedDocuments) parts.push(`${summary.unmatchedDocuments} 篇未能唯一匹配，未写入`);
      if (summary.unmatchedDocuments || summary.conflictCopies) {
        errorMessage = parts.join('，');
      } else {
        showToast(parts.join('，'));
      }
      const docPath = activeDocument?.path;
      if (docPath) {
        const expectedDocSeq = annotationDocSeq;
        const reload = annotationOpChain.then(async () => {
          if (expectedDocSeq !== annotationDocSeq || !samePathCI(activeDocument?.path, docPath)) {
            return;
          }
          try {
            const items = await listAnnotations(docPath);
            if (expectedDocSeq === annotationDocSeq && samePathCI(activeDocument?.path, docPath)) {
              documentAnnotations = items;
              activeAnnotationId = null;
              orphanedAnnotationIds = new Set();
            }
          } catch (err) {
            if (expectedDocSeq === annotationDocSeq) {
              errorMessage = `刷新批注失败：${err instanceof Error ? err.message : String(err)}`;
            }
          }
        });
        annotationOpChain = reload.then(() => undefined, () => undefined);
        await reload;
      }
    } catch (err) {
      errorMessage = `导入备份失败：${err instanceof Error ? err.message : String(err)}`;
    } finally {
      backupBusy = false;
      dialogPending = false;
    }
  }

  function persistSplitRatio(ratio: number) {
    try {
      window.localStorage.setItem(SPLIT_RATIO_KEY, ratio.toFixed(4));
    } catch {
      // Ignore storage errors
    }
  }

  function handleSplitResizeStart(event: PointerEvent) {
    if (event.button !== 0 || !splitCanvasBodyEl) return;
    event.preventDefault();
    resizingSplit = true;
    splitResizeStartX = event.clientX;
    splitResizeStartRatio = splitRatio;
    (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  }

  function handleSplitResizeMove(event: PointerEvent) {
    if (!resizingSplit || !splitCanvasBodyEl) return;
    const totalW = splitCanvasBodyEl.getBoundingClientRect().width;
    const dockedTocW =
      !mobileMode && showToc && !tocOverlayMode && activeDocument ? 224 : 0;
    const width = Math.max(120, totalW - dockedTocW);
    if (width <= 120) return;
    const deltaRatio = (event.clientX - splitResizeStartX) / width;
    splitRatio = Math.min(0.7, Math.max(0.3, splitResizeStartRatio + deltaRatio));
  }

  function handleSplitResizeEnd(event: PointerEvent) {
    if (!resizingSplit) return;
    resizingSplit = false;
    (event.currentTarget as HTMLElement | null)?.releasePointerCapture?.(event.pointerId);
    persistSplitRatio(splitRatio);
  }

  function handleSplitResizeKeyDown(event: KeyboardEvent) {
    const step = event.shiftKey ? 0.08 : 0.04;
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      splitRatio = Math.max(0.3, splitRatio - step);
      persistSplitRatio(splitRatio);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      splitRatio = Math.min(0.7, splitRatio + step);
      persistSplitRatio(splitRatio);
    } else if (event.key === 'Home') {
      event.preventDefault();
      splitRatio = 0.3;
      persistSplitRatio(splitRatio);
    } else if (event.key === 'End') {
      event.preventDefault();
      splitRatio = 0.7;
      persistSplitRatio(splitRatio);
    }
  }

  async function handleOpenInSplit(path: string, sectionIndex?: number | null) {
    if (loading || printingPdf) return;
    if (viewportWidth < SPLIT_BREAKPOINT) {
      showToast('当前窗口较窄（< 900px），请拉宽窗口后使用分屏对照');
      return;
    }
    const seq = ++splitRequestSeq;
    splitOpen = true;
    secondaryLoading = true;
    secondaryPendingPath = path;
    try {
      const doc = await readSecondaryDocument(path, sectionIndex ?? null, sessionEpoch);
      if (seq !== splitRequestSeq) return;
      secondaryInitialPosition = null;
      secondaryDocument = doc;
      if (tocOverlayMode) showToc = false;
    } catch (err) {
      if (seq !== splitRequestSeq) return;
      errorMessage = `打开分屏文档失败：${err instanceof Error ? err.message : String(err)}`;
      if (!secondaryDocument) {
        splitOpen = false;
      }
    } finally {
      if (seq === splitRequestSeq) {
        secondaryLoading = false;
        secondaryPendingPath = null;
      }
    }
  }

  async function handleToggleSplit() {
    if (loading || printingPdf) return;
    if (splitOpen) {
      handleCloseSplit();
      return;
    }
    if (!activeDocument?.path) {
      showToast('请先打开一篇文档后再开启分屏对照');
      return;
    }
    await handleOpenInSplit(activeDocument.path, activeDocument.section?.index ?? null);
  }

  async function handleSecondarySelectSection(sectionIndex: number) {
    if (!secondaryDocument?.path || secondaryLoading) return;
    await handleOpenInSplit(secondaryDocument.path, sectionIndex);
  }

  async function handleSwapSplitPanes() {
    if (
      !activeDocument?.path ||
      !secondaryDocument?.path ||
      loading ||
      secondaryLoading ||
      printingPdf
    ) {
      return;
    }
    const oldPrimaryPath = activeDocument.path;
    const oldPrimarySection = activeDocument.section?.index ?? null;
    const oldSecondaryPath = secondaryDocument.path;
    const oldSecondarySection = secondaryDocument.section?.index ?? null;
    if (samePathCI(oldPrimaryPath, oldSecondaryPath) && oldPrimarySection === oldSecondarySection) {
      return;
    }
    recordCurrentCheckpoint();
    clearFindStateOnly();
    clearPendingJumps();
    pendingJumpTarget = null;
    pendingRelativePrompt = null;
    pdfExternallyChanged = false;
    const seq = ++requestSeq;
    const secSeq = ++splitRequestSeq;
    busyLabel = '正在交换分屏...';
    secondaryLoading = true;
    secondaryPendingPath = oldPrimaryPath;
    try {
      await flushCurrentPosition();
      if (seq !== requestSeq || secSeq !== splitRequestSeq || !splitOpen) return;
      const primaryRes = await readMarkdownFile(oldSecondaryPath, sessionEpoch, seq);
      if (seq !== requestSeq || secSeq !== splitRequestSeq || !splitOpen) return;
      if (
        primaryRes.document.section &&
        oldSecondarySection != null &&
        primaryRes.document.section.index !== oldSecondarySection
      ) {
        const secRes = await readDocumentSection(
          primaryRes.document.path ?? oldSecondaryPath,
          oldSecondarySection,
          sessionEpoch,
          seq,
        );
        if (seq !== requestSeq || secSeq !== splitRequestSeq || !splitOpen) return;
        workspace = secRes.workspace;
        activeDocument = secRes.document;
        initialPosition = secRes.position;
        recentFiles = secRes.recentFiles;
      } else {
        workspace = primaryRes.workspace;
        activeDocument = primaryRes.document;
        initialPosition = primaryRes.position;
        recentFiles = primaryRes.recentFiles;
      }
      const nextSecondary = await readSecondaryDocument(oldPrimaryPath, oldPrimarySection, sessionEpoch);
      if (seq !== requestSeq || secSeq !== splitRequestSeq || !splitOpen) return;
      secondaryInitialPosition = null;
      secondaryDocument = nextSecondary;
    } catch (err) {
      if (seq === requestSeq && secSeq === splitRequestSeq) {
        errorMessage = `交换分屏失败：${err instanceof Error ? err.message : String(err)}`;
      }
    } finally {
      if (seq === requestSeq) busyLabel = null;
      if (secSeq === splitRequestSeq) {
        secondaryLoading = false;
        secondaryPendingPath = null;
      }
    }
  }

  function handleCloseSplit() {
    splitRequestSeq += 1;
    splitOpen = false;
    secondaryInitialPosition = null;
    secondaryDocument = null;
    secondaryLoading = false;
    secondaryPendingPath = null;
    resizingSplit = false;
    void clearSecondaryDocument().catch(() => {});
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

  async function handleChangeRememberWindowBounds(enabled: boolean) {
    try {
      rememberWindowBounds = await setRememberWindowBounds(enabled);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function handleResetWindowBounds() {
    try {
      await resetWindowBounds();
      showToast('已恢复默认窗口大小');
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    }
  }

  function isUpdateTransferring(): boolean {
    return updateDialogPhase === 'downloading' || updateDialogPhase === 'installing';
  }

  async function runUpdateCheck(mode: 'silent' | 'dialog' | 'inline-settings' | 'inline-toast') {
    if (isUpdateTransferring()) {
      return;
    }
    if (checkingUpdate) return;
    checkingUpdate = true;
    if (mode === 'dialog') {
      updateErrorMessage = null;
      updateProgress = null;
      updateDialogPhase = 'checking';
      updateDialogOpen = true;
    } else if (mode === 'inline-settings') {
      updateErrorMessage = null;
      updateProgress = null;
      updateDialogPhase = 'checking';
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
        if (mode !== 'silent' || updateDialogOpen || appSettingsOpen) {
          updateDialogPhase = 'available';
        }
        if (mode === 'inline-toast' && !appSettingsOpen) {
          updateDialogOpen = true;
        }
      } else {
        availableUpdate = null;
        if (mode !== 'silent' || updateDialogOpen || appSettingsOpen) {
          updateDialogPhase = 'up-to-date';
        }
        if (mode === 'inline-toast') {
          showToast(`当前已是最新版本 v${appVersion}`);
        }
      }
    } catch (err) {
      if (isUpdateTransferring()) {
        return;
      }
      const msg = err instanceof Error ? err.message : String(err);
      if (mode !== 'silent' || updateDialogOpen || appSettingsOpen) {
        updateErrorMessage = msg;
        updateDialogPhase = 'error';
      }
      if (mode === 'inline-toast') {
        showToast(`检查更新失败：${msg}`);
      }
    } finally {
      checkingUpdate = false;
    }
  }

  function handleSecondaryCheckUpdates() {
    if (isUpdateTransferring() || availableUpdate) {
      handleOpenUpdateDialog(false);
      return;
    }
    void runUpdateCheck('inline-toast');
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
    void runUpdateCheck('dialog');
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
      if (activeUpdateInstallToken === token) {
        updateDialogPhase = 'installing';
      }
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
    if (dialogPending) return;
    try {
      await openExternalUrl(url);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes('移动端')) {
        const copied = await copyTextToClipboard(url);
        showToast(copied ? '移动端暂不支持直跳，已复制链接地址' : msg);
      } else {
        errorMessage = `无法打开外部链接：${msg}`;
      }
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
    const section = samePathCI(activeDocument?.path, path)
      ? (activeDocument?.section ?? null)
      : null;
    const key = normalizeProgressKey(path);
    const prev = readingProgress[key] ?? 0;
    updateReadingProgress(path, position.scrollRatio, section);
    const updated = readingProgress[key] ?? 0;
    if (mobileFinished.has(key) && updated < 0.95 && updated < prev - 0.02) {
      updateMobileFinished(key, false);
    }
    void persistPosition(path, position, false);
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
      pendingJumpTarget =
        res.fragment || res.blockId
          ? { id: res.fragment, blockId: res.blockId ?? null, token: ++pendingJumpSeq }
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

  function showWindowLockBanner(message: string) {
    windowLockBanner = message;
    if (windowLockBannerTimer) {
      clearTimeout(windowLockBannerTimer);
    }
    windowLockBannerTimer = setTimeout(() => {
      windowLockBannerTimer = null;
      windowLockBanner = null;
    }, 3400);
  }

  function applyIncomingWindowMode(nextMode: WindowModeSnapshot) {
    const wasLocked = windowMode.windowLocked;
    windowModeSeq += 1;
    windowMode = nextMode;
    if (!wasLocked && nextMode.windowLocked) {
      showWindowLockBanner(
        nextMode.globalHotkeyActive
          ? '窗口已锁定 · 按 Ctrl+Alt+L 或右键托盘图标解锁'
          : '窗口已锁定 · 请右键托盘图标选择「解锁窗口」',
      );
    } else if (wasLocked && !nextMode.windowLocked) {
      windowLockBanner = null;
      if (windowLockBannerTimer) {
        clearTimeout(windowLockBannerTimer);
        windowLockBannerTimer = null;
      }
      showToast('已解除窗口锁定');
    }
  }

  function handlePreviewWindowMode(patch: WindowModePatch) {
    windowModeSeq += 1;
    windowMode = sanitizeWindowModeSnapshot({ ...windowMode, ...patch });
  }

  function handleCommitWindowMode(patch: WindowModePatch, persistRelaxed = false) {
    if (mobileMode) return;
    const prev = windowMode;
    const optimistic = sanitizeWindowModeSnapshot({ ...prev, ...patch });
    const enteringLock = !prev.windowLocked && optimistic.windowLocked;
    const exitingLock = prev.windowLocked && !optimistic.windowLocked;
    if (enteringLock) {
      optimistic.borderless = true;
    }
    windowMode = optimistic;
    if (enteringLock) {
      showWindowLockBanner(
        optimistic.globalHotkeyActive
          ? '窗口已锁定 · 按 Ctrl+Alt+L 或右键托盘图标解锁'
          : '窗口已锁定 · 请右键托盘图标选择「解锁窗口」',
      );
    } else if (exitingLock) {
      windowLockBanner = null;
      if (windowLockBannerTimer) {
        clearTimeout(windowLockBannerTimer);
        windowLockBannerTimer = null;
      }
      showToast('已解除窗口锁定');
    }
    const seq = ++windowModeSeq;
    windowModeSaveChain = windowModeSaveChain.then(async () => {
      try {
        const committed = await setWindowMode(patch, persistRelaxed);
        if (seq === windowModeSeq) {
          windowMode = sanitizeWindowModeSnapshot(committed);
        }
      } catch (err) {
        if (seq === windowModeSeq) {
          windowMode = prev;
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  function handleResetWindowMode() {
    if (mobileMode) return;
    const seq = ++windowModeSeq;
    windowModeSaveChain = windowModeSaveChain.then(async () => {
      try {
        const committed = await resetWindowMode();
        if (seq === windowModeSeq) {
          windowMode = sanitizeWindowModeSnapshot(committed);
          windowLockBanner = null;
          showToast('已恢复默认窗口状态');
        }
      } catch (err) {
        if (seq === windowModeSeq) {
          errorMessage = err instanceof Error ? err.message : String(err);
        }
      }
    });
  }

  async function handleToggleMaximize() {
    if (windowMode.windowLocked) return;
    isMaximized = await toggleMaximizeWindow();
  }
</script>

{#snippet shelfNotice()}
  {#if unavailableTargets.length}
    <OfflineShelfNotice
      targets={unavailableTargets}
      disabled={loading || printingPdf || refreshingShelf}
      onRefresh={handleRefreshAllWorkspaces}
      onRemove={handleCloseWorkspaceRoot}
    />
  {/if}
{/snippet}

<div
  class="app-shell"
  class:maximized={isMaximized || mobileMode}
  class:borderless={!mobileMode && windowMode.borderless}
  class:mobile-shell={mobileMode}
  class:mobile-dark={mobileMode && mobileIsDarkTheme}
  class:is-resizing-sidebar={resizingSidebar || resizingSplit}
>
  {#if dragActive}
    <div class="drop-overlay" aria-live="polite">
      <div class="drop-card">
        <span class="drop-title">{viewStage === 'library' ? '松开以导入到书架' : '松开以直接阅读'}</span>
        <span class="drop-sub">支持 MD · MDX · TXT · LOG · CSV · TSV · HTML · DOCX · XLSX · PPTX · EPUB · MOBI · AZW3 · PDF</span>
      </div>
    </div>
  {/if}

  {#if isLibraryStage}
    {#if mobileMode && mobileHomeTab === 'knowledge'}
      <MobileKnowledgePanel
        {readingStats}
        shelfCount={mobileShelfCount}
        disabled={loading || printingPdf}
        bind:query={knowledgeQuery}
        bind:scope={knowledgeScope}
        onSelectHit={(hit, query) => void handleSelectSearchHit(hit, query, false)}
        onJumpToAnnotation={(path, note) => void handleJumpToGlobalAnnotation(path, note)}
        onMessage={showToast}
        onOpenWorkspaceSearch={(query) => handleOpenWorkspaceSearch(query)}
        onOpenGlobalAnnotations={() => (globalAnnotationsOpen = true)}
        onOpenReadingStats={() => (readingStatsOpen = true)}
      />
    {:else if mobileMode && mobileHomeTab === 'settings'}
      <MobileSettingsView
        {theme}
        {rawHtmlPolicy}
        {backupBusy}
        {autoCheckUpdates}
        {preferences}
        {appVersion}
        {hostIsMobile}
        {samplesAvailable}
        updateAvailableVersion={availableUpdate?.latestVersion ?? null}
        {checkingUpdate}
        updatePhase={updateDialogPhase}
        {availableUpdate}
        {updateProgress}
        {updateErrorMessage}
        {dictionaryInfo}
        disabled={loading || printingPdf}
        onChangeTheme={handleChangeTheme}
        onChangePreferences={handleChangePreferences}
        onPickDictionary={() => void handlePickDictionary()}
        onClearDictionary={() => void handleClearDictionary()}
        onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
        onExportBackup={() => void handleExportBackup()}
        onImportBackup={() => void handleImportBackup()}
        onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
        onCheckUpdates={() => void runUpdateCheck('inline-settings')}
        onOpenRelease={(url) => void handleOpenExternalUrl(url)}
        onOpenSamples={handleOpenSamples}
      />
    {:else if mobileMode}
      <MobileLibraryView
        {shelfNotice}
        scrollPositions={shelfScrollPositions}
        bind:this={mobileLibraryViewRef}
        currentLocation={activeDocument?.path && (activeDocument.section || mobilePdf)
          ? {
              path: activeDocument.path,
              label: mobilePdf
                ? `第 ${pdfCurrentPage} 页`
                : activeDocument.section?.title || `第 ${(activeDocument.section?.index ?? 0) + 1} 章`,
            }
          : null}
        mode={mobileHomeTab === 'recent' ? 'recent' : 'shelf'}
        {workspaces}
        {recentFiles}
        {favoriteFiles}
        readingProgress={mobileProgress}
        {bookTags}
        {bookMetadata}
        {samplesAvailable}
        {busyLabel}
        disabled={loading || printingPdf}
        selectedFolderPath={librarySelectedFolder}
        onSelectFolderPath={(p) => (librarySelectedFolder = p)}
        onCloseFolder={handleCloseWorkspaceRoot}
        onSelectionModeChange={(active) => (mobileBatchSelecting = active)}
        onBookActionSheet={(item, inRecent) => {
          mobileActionTarget = { item, inRecent };
        }}
        onOpenFile={handleOpenFile}
        onOpenFolder={handleOpenFolder}
        onImportFiles={handleImportFiles}
        onImportFolder={handleImportFolder}
        onOpenSamples={handleOpenSamples}
        onOpenBook={(item) => void handleOpenBookFromLibrary(item)}
        onAddToShelf={handleAddToShelf}
        onBatchUpdateTags={handleBatchUpdateTags}
        onBatchRemoveShelfItems={handleBatchRemoveLibraryItems}
        onBatchRemoveRecent={handleBatchRemoveRecent}
        onPruneMissingRecent={() => void handlePruneMissingRecent()}
        onClearRecent={() => void handleClearRecentFiles()}
      />
    {:else}
      <LibraryHome
        {shelfNotice}
        scrollPositions={shelfScrollPositions}
        {workspaces}
        {recentFiles}
        {favoriteFiles}
        {readingProgress}
        {bookTags}
        {bookMetadata}
        {readingStats}
        {samplesAvailable}
        updateAvailableVersion={availableUpdate?.latestVersion ?? null}
        {busyLabel}
        hasActiveWindowMode={hasActiveWindowMode(windowMode)}
        disabled={loading || printingPdf}
        {isMaximized}
        {mobileMode}
        forcedTab={undefined}
        selectedFolderPath={librarySelectedFolder}
        onSelectFolderPath={(p) => (librarySelectedFolder = p)}
        onBookActionSheet={undefined}
        onOpenFile={handleOpenFile}
        onOpenFolder={handleOpenFolder}
        onImportFiles={handleImportFiles}
        onImportFolder={handleImportFolder}
        onAddToShelf={handleAddToShelf}
        onOpenSamples={handleOpenSamples}
        onOpenBook={(item) => void handleOpenBookFromLibrary(item)}
        onToggleFavorite={(item) => void handleToggleFavorite(item.path, item.title)}
        onBookContextMenu={handleLibraryBookContextMenu}
        onBatchUpdateTags={handleBatchUpdateTags}
        onBatchRemoveShelfItems={handleBatchRemoveLibraryItems}
        onBatchRemoveRecent={handleBatchRemoveRecent}
        onFolderContextMenu={handleLibraryFolderContextMenu}
        onBackgroundContextMenu={handleLibraryBackgroundContextMenu}
        onRemoveRecent={(path) => void handleRemoveRecent(path)}
        onPruneMissingRecent={() => void handlePruneMissingRecent()}
        onClearRecent={() => void handleClearRecentFiles()}
        onRevealInExplorer={(path) => void handleRevealInExplorer(path)}
        onOpenWorkspaceSearch={() => handleOpenWorkspaceSearch()}
        onOpenGlobalAnnotations={() => (globalAnnotationsOpen = true)}
        onOpenReadingStats={() => (readingStatsOpen = true)}
        onOpenAppSettings={() => (appSettingsOpen = true)}
        onResetWindowMode={handleResetWindowMode}
        onMinimize={() => void minimizeWindow()}
        onToggleMaximize={() => void handleToggleMaximize()}
        onCloseWindow={handleRequestClose}
      />
    {/if}

    {#if mobileMode}
      {#if !mobileBatchSelecting}
        <MobileBottomNav
          activeTab={mobileHomeTab}
          shelfCount={mobileShelfCount}
          recentCount={recentFiles.length}
          onSelectTab={(tab) => {
            mobileBatchSelecting = false;
            mobileHomeTab = tab;
          }}
        />
      {/if}
      <MobileActionSheet
        open={mobileActionTarget !== null}
        title={mobileActionTarget?.item.title ?? ''}
        subtitle={mobileActionTarget?.item.fileName ?? ''}
        actions={mobileActionSheetItems}
        onClose={() => (mobileActionTarget = null)}
      />
    {/if}
  {:else}
  {#if !mobileMode && !windowMode.borderless}
  <Toolbar
    title={activeDocument?.title ?? workspace?.displayName ?? '留白 · Reed'}
    hasDocument={activeDocument !== null}
    isInShelf={isActiveDocInShelf}
    showAddToShelf={Boolean(activeDocumentPath && !isGuidePath(activeDocumentPath))}
    onAddToShelf={activeDocumentPath ? () => void handleAddToShelf(activeDocumentPath) : undefined}
    isFavorite={activeIsFavorite}
    activeDocumentIsPdf={activeDocument?.format === 'pdf'}
    hasWorkspaces={workspaces.length > 0}
    annotationCount={documentAnnotations.length}
    {rightTab}
    {progress}
    {theme}
    {preferences}
    {windowMode}
    {systemFonts}
    {autoScrollActive}
    {autoScrollSpeed}
    ttsSupported={ttsState.supported}
    ttsActive={ttsState.speaking || ttsState.paused}
    {closeBehavior}
    {rawHtmlPolicy}
    {annotationStorage}
    {backupBusy}
    {autoCheckUpdates}
    {appVersion}
    updateAvailableVersion={availableUpdate?.latestVersion ?? null}
    {checkingUpdate}
    {trayAvailable}
    {showFiles}
    {showToc}
    {canGoBack}
    {canGoForward}
    splitOpen={!mobileMode && splitOpen && viewportWidth >= SPLIT_BREAKPOINT}
    {focusMode}
    {busyLabel}
    {dialogPending}
    disabled={loading || printingPdf}
    {isMaximized}
    onGoHome={() => void handleGoHome()}
    onToggleFiles={handleToggleFiles}
    onToggleToc={handleToggleToc}
    onToggleSplit={() => void handleToggleSplit()}
    onToggleFocusMode={toggleFocusMode}
    onGoBack={() => void navigateHistory('back')}
    onGoForward={() => void navigateHistory('forward')}
    onOpenFind={handleOpenFindBar}
    onOpenWorkspaceSearch={() => handleOpenWorkspaceSearch()}
    onToggleAnnotations={handleToggleAnnotationsTab}
    onOpenGlobalAnnotations={() => (globalAnnotationsOpen = true)}
    onOpenExportPdf={handleOpenExportPdf}
    onToggleFavorite={() => {
      if (activeDocument?.path) {
        void handleToggleFavorite(activeDocument.path, activeDocument.title);
      }
    }}
    onOpenExternalEditor={() => {
      if (activeDocument?.path) {
        void handleOpenExternalEditor(activeDocument.path);
      }
    }}
    onOpenShortcuts={() => (shortcutsOpen = true)}
    onOpenAppSettings={() => (appSettingsOpen = true)}
    onChangeTheme={handleChangeTheme}
    onChangePreferences={handleChangePreferences}
    onRequestSystemFonts={() => void ensureSystemFontsLoaded()}
    onToggleAutoScroll={toggleAutoScroll}
    onChangeAutoScrollSpeed={handleChangeAutoScrollSpeed}
    onToggleTts={handleToggleTts}
    onPreviewWindowMode={handlePreviewWindowMode}
    onCommitWindowMode={handleCommitWindowMode}
    onResetWindowMode={handleResetWindowMode}
    onChangeCloseBehavior={handleChangeCloseBehavior}
    onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
    onChangeAnnotationStorage={handleChangeAnnotationStorage}
    onExportBackup={() => void handleExportBackup()}
    onImportBackup={() => void handleImportBackup()}
    onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
    onCheckUpdates={handleSecondaryCheckUpdates}
    onMinimize={() => void minimizeWindow()}
    onToggleMaximize={() => void handleToggleMaximize()}
    onCloseWindow={handleRequestClose}
  />
  {/if}

  {#if !mobileMode && !windowMode.borderless && !focusMode && openTabs.length >= 2}
    <TabBar
      tabs={openTabs}
      activePath={activeDocument?.path ?? null}
      disabled={loading || printingPdf}
      onSelectTab={(path) => void handleSelectTab(path)}
      onCloseTab={handleCloseTab}
      onCloseOtherTabs={handleCloseOtherTabs}
    />
  {/if}

  <div class="workspace-body">
    {#if !mobileMode && !windowMode.borderless && showFiles && filesOverlayMode}
      <button
        type="button"
        class="drawer-backdrop files-backdrop"
        onclick={closeAllDrawers}
        aria-label="关闭文件栏抽屉"
      ></button>
    {/if}

    {#if !mobileMode && !windowMode.borderless && showFiles}
      <FileTree
        bind:this={fileTreeRef}
        {workspaces}
        activeWorkspaceRoot={workspace?.rootPath ?? null}
        activeFilePath={activeDocument?.path ?? null}
        {favoriteFiles}
        {recentFiles}
        width={sidebarWidth}
        {samplesAvailable}
        {theme}
        {preferences}
        {closeBehavior}
        {rawHtmlPolicy}
        {annotationStorage}
        {backupBusy}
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
        onSelectFavorite={handleSelectFavorite}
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
        onChangeAnnotationStorage={handleChangeAnnotationStorage}
        onExportBackup={() => void handleExportBackup()}
        onImportBackup={() => void handleImportBackup()}
        onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
        onCheckUpdates={handleSecondaryCheckUpdates}
        onOpenShortcuts={() => (shortcutsOpen = true)}
      />
      {#if !filesOverlayMode}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="sidebar-resizer"
          class:dragging={resizingSidebar}
          role="separator"
          tabindex="0"
          aria-orientation="vertical"
          aria-label="调整左侧文件栏宽度"
          aria-valuemin={MIN_SIDEBAR_WIDTH}
          aria-valuemax={MAX_SIDEBAR_WIDTH}
          aria-valuenow={sidebarWidth}
          title="拖动调整宽度，双击恢复默认"
          onpointerdown={handleSidebarResizeStart}
          onpointermove={handleSidebarResizeMove}
          onpointerup={handleSidebarResizeEnd}
          onpointercancel={handleSidebarResizeEnd}
          onlostpointercapture={handleSidebarResizeEnd}
          ondblclick={() => {
            sidebarWidth = DEFAULT_SIDEBAR_WIDTH;
            persistSidebarWidth(sidebarWidth);
          }}
          onkeydown={handleSidebarResizeKeyDown}
        ></div>
      {/if}
    {/if}

    <div
      class="reading-canvas"
      class:no-left-rail={mobileMode || windowMode.borderless || !showFiles || filesOverlayMode}
      class:focus-mode={focusMode}
      class:mobile-mode={mobileMode}
      style:--mobile-bottom-height={mobileMode && mobileBottomHeight ? `${mobileBottomHeight}px` : undefined}
      class:mobile-chrome-visible={mobileMode && (mobileChromeVisible || !activeDocument)}
    >
      {#if activeDocument}
        <div class="reading-progress-bar" aria-hidden="true">
          <div
            class="reading-progress-fill"
            style={`width: ${Math.round(Math.min(1, Math.max(0, progress)) * 100)}%`}
          ></div>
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
        hasWorkspaces={workspaces.length > 0}
        {mobileMode}
        onQueryChange={handleFindQueryChange}
        onToggleCase={handleToggleFindCase}
        onNext={() => void handleStepFind(1)}
        onPrev={() => void handleStepFind(-1)}
        onOpenWorkspaceSearch={() => handleOpenWorkspaceSearch()}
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

      {#if loading}
        <div class="loading-pane">正在加载文档...</div>
      {:else}
        {@const splitVisible = !mobileMode && splitOpen && viewportWidth >= SPLIT_BREAKPOINT}
        <div class="canvas-body" bind:this={splitCanvasBodyEl}>
          <div
            class="primary-pane-wrap"
            style={splitVisible ? `flex: ${splitRatio} 1 0%;` : undefined}
          >
            {#if activeDocument?.format === 'pdf'}
              {#if PdfViewComp}
                <PdfViewComp
                  bind:this={pdfView}
                  document={activeDocument}
                  {initialPosition}
                  annotations={documentAnnotations}
                  {activeAnnotationId}
                  {focusMode}
                  {mobileMode}
                  busy={busyLabel !== null}
                  onSelectAnnotation={(id) => {
                    activeAnnotationId = id;
                    rightTab = 'annotations';
                    showToc = true;
                  }}
                  onTapCenter={() => {
                    if (mobileMode) mobileChromeVisible = !mobileChromeVisible;
                  }}
                  onUserManualScroll={() => {
                    if (autoScrollActive) stopAutoScroll();
                  }}
                  onPositionChange={handlePositionChange}
                  onActiveHeadingChange={(id) => (activeHeadingId = id)}
                  onProgressChange={(ratio) => (progress = ratio)}
                  onOutlineLoaded={(items) => (pdfToc = items)}
                  onCurrentPageChange={(page) => (pdfCurrentPage = page)}
                  onCreateAnnotation={handleCreateAnnotation}
                  onLookupDictionary={(term, rect, anchor) =>
                    void openDictionaryLookup(term, rect, anchor ?? null)}
                  onRequestExternalUrl={handleRequestExternalUrl}
                  onOpenExtractPages={(cur, total) => {
                    if (dialogPending || pdfExtractBusy || pdfExtractPickPending) return;
                    pdfExtractContext = { currentPage: cur, totalPages: total };
                    pdfExtractError = null;
                    pdfExtractCancelled = false;
                    pdfExtractOpen = true;
                  }}
                  onDocumentReady={() => {
                    const pendingPdfJump = pendingSearchJump;
                    if (
                      pendingPdfJump &&
                      pendingPdfJump.page != null &&
                      activeDocument?.path &&
                      samePathCI(pendingPdfJump.path, activeDocument.path)
                    ) {
                      pendingSearchJump = null;
                      pdfView?.jumpToPage(pendingPdfJump.page);
                      findOpen = true;
                      findQuery = pendingPdfJump.query;
                      findCaseSensitive = pendingPdfJump.caseSensitive;
                      pendingFindScroll = true;
                      void executeFind(
                        pendingPdfJump.query,
                        pendingPdfJump.caseSensitive,
                        true,
                      );
                      return;
                    }
                    if (
                      pendingAnnotationJump &&
                      pendingAnnotationJump.page != null &&
                      activeDocument?.path &&
                      samePathCI(pendingAnnotationJump.path, activeDocument.path)
                    ) {
                      const targetPage = pendingAnnotationJump.page;
                      const targetId = pendingAnnotationJump.id;
                      activeAnnotationId = targetId;
                      pendingAnnotationJump = null;
                      if (!pdfView?.jumpToAnnotation?.(targetId)) {
                        pdfView?.jumpToPage(targetPage);
                      }
                      return;
                    }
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
                chineseVariant={preferences.chineseVariant ?? 'original'}
                readingLayout={preferences.readingLayout ?? 'scroll'}
                contentWidth={preferences.contentWidth}
                {typographyKey}
                printing={printingPdf}
                {focusMode}
                {mobileMode}
                tapZoneMode={mobilePrefs.tapZoneMode}
                cbzReadingMode={mobilePrefs.cbzReadingMode}
                edgeBrightnessGesture={mobilePrefs.edgeBrightnessGesture}
                currentBrightness={mobilePrefs.screenBrightness}
                onAdjustBrightness={(val) =>
                  handleChangeMobilePrefs({ ...mobilePrefs, screenBrightness: val })}
                busy={busyLabel !== null}
                {logTailEnabled}
                {logTailPaused}
                onToggleLogTail={() => void handleToggleLogTail()}
                onResumeLogTail={() => void handleResumeLogTail()}
                onLogScrollAwayFromBottom={() => {
                  if (logTailEnabled && !logTailPaused) logTailPaused = true;
                }}
                onTapCenter={() => {
                  if (mobileMode) {
                    mobileChromeVisible = !mobileChromeVisible;
                  }
                }}
                onUserManualScroll={() => {
                  if (autoScrollActive) stopAutoScroll();
                }}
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
                onOpenWikilink={(target) => {
                  closeWikilinkPreview();
                  void handleOpenWikilink(target);
                }}
                onHoverWikilink={handleHoverWikilink}
                onLeaveWikilink={scheduleCloseWikilinkPreview}
                onLookupDictionary={(term, rect, anchor) =>
                  void openDictionaryLookup(term, rect, anchor ?? null)}
                onRequestExternalUrl={handleRequestExternalUrl}
                onOpenExternalUrl={handleOpenExternalUrl}
                onExportMermaidDiagram={handleExportMermaid}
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
          </div>

          {#if splitVisible}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div
              class="split-resizer"
              class:dragging={resizingSplit}
              role="separator"
              tabindex="0"
              aria-orientation="vertical"
              aria-label="调整分屏比例"
              aria-valuemin={30}
              aria-valuemax={70}
              aria-valuenow={Math.round(splitRatio * 100)}
              title="拖动调整分屏比例，双击均分"
              onpointerdown={handleSplitResizeStart}
              onpointermove={handleSplitResizeMove}
              onpointerup={handleSplitResizeEnd}
              onpointercancel={handleSplitResizeEnd}
              onlostpointercapture={handleSplitResizeEnd}
              ondblclick={() => {
                splitRatio = 0.5;
                persistSplitRatio(splitRatio);
              }}
              onkeydown={handleSplitResizeKeyDown}
            ></div>

            <section
              class="split-pane"
              style={`flex: ${1 - splitRatio} 1 0%;`}
              aria-label="右侧分屏文档"
            >
              <div class="split-pane-header">
                <div class="split-header-title-wrap">
                  <span class="split-doc-title" title={secondaryDocument?.path ?? ''}>
                    {secondaryDocument?.title ?? '分屏对照'}
                  </span>
                  {#if secondaryDocument}
                    <span class="split-format-badge">
                      {getFormatBadgeLabel(secondaryDocument.format, secondaryDocument.fileName) ?? 'DOC'}
                    </span>
                  {/if}
                </div>
                <div class="split-header-actions">
                  {#if secondaryDocument?.section && secondaryDocument.section.total > 1}
                    <button
                      type="button"
                      class="split-ctrl-btn"
                      disabled={secondaryLoading || !secondaryDocument.section.hasPrev}
                      title="上一章"
                      aria-label="分屏上一章"
                      onclick={() =>
                        secondaryDocument?.section &&
                        void handleSecondarySelectSection(secondaryDocument.section.index - 1)}
                    >
                      ‹
                    </button>
                    <span class="split-section-pos">
                      {secondaryDocument.section.index + 1}/{secondaryDocument.section.total}
                    </span>
                    <button
                      type="button"
                      class="split-ctrl-btn"
                      disabled={secondaryLoading || !secondaryDocument.section.hasNext}
                      title="下一章"
                      aria-label="分屏下一章"
                      onclick={() =>
                        secondaryDocument?.section &&
                        void handleSecondarySelectSection(secondaryDocument.section.index + 1)}
                    >
                      ›
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="split-ctrl-btn"
                    disabled={!secondaryDocument || secondaryLoading}
                    title="交换左右文档"
                    aria-label="交换左右分屏文档"
                    onclick={() => void handleSwapSplitPanes()}
                  >
                    ⇄
                  </button>
                  <button
                    type="button"
                    class="split-ctrl-btn"
                    title="关闭分屏 (Ctrl+\)"
                    aria-label="关闭分屏"
                    onclick={handleCloseSplit}
                  >
                    ×
                  </button>
                </div>
              </div>

              <div class="split-pane-body">
                {#if secondaryLoading && !secondaryDocument}
                  <div class="loading-pane">正在加载分屏文档...</div>
                {:else if secondaryDocument?.format === 'pdf'}
                  {#if PdfViewComp}
                    <PdfViewComp
                      document={secondaryDocument}
                      initialPosition={null}
                      {focusMode}
                      isSecondary={true}
                      busy={secondaryLoading}
                      onRequestExternalUrl={handleRequestExternalUrl}
                      onPositionChange={() => {}}
                      onActiveHeadingChange={() => {}}
                      onProgressChange={() => {}}
                      onOutlineLoaded={() => {}}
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
                {:else if secondaryDocument}
                  <MarkdownView
                    bind:this={splitViewRef}
                    document={secondaryDocument}
                    initialPosition={secondaryInitialPosition}
                    pendingJumpTarget={null}
                    annotations={[]}
                    activeAnnotationId={null}
                    {theme}
                    readingLayout={preferences.readingLayout ?? 'scroll'}
                    contentWidth={preferences.contentWidth}
                    {typographyKey}
                    printing={false}
                    {focusMode}
                    isSecondary={true}
                    busy={secondaryLoading}
                    onPendingJumpHandled={() => {}}
                    onPositionChange={() => {}}
                    onActiveHeadingChange={() => {}}
                    onProgressChange={() => {}}
                    onOpenFile={handleOpenFile}
                    onOpenFolder={handleOpenFolder}
                    onOpenRelativeFile={() => showToast('请在主视图中打开文档以跳转文内相对链接')}
                    onRequestExternalUrl={handleRequestExternalUrl}
                    onOpenExternalUrl={handleOpenExternalUrl}
                    onExportMermaidDiagram={handleExportMermaid}
                    onSelectSection={(idx) => void handleSecondarySelectSection(idx)}
                    onOpenWikilink={(target) => void handleOpenSecondaryWikilink(target)}
                  />
                {:else}
                  <div class="loading-pane">从左侧文件树右键选择“在右侧分屏打开”</div>
                {/if}
              </div>
            </section>
          {/if}
        </div>
      {/if}
    </div>

    {#if !mobileMode && !windowMode.borderless && showToc && tocOverlayMode && activeDocument}
      <button
        type="button"
        class="drawer-backdrop toc-backdrop"
        onclick={closeAllDrawers}
        aria-label="关闭目录抽屉"
      ></button>
    {/if}

    {#if !mobileMode && !windowMode.borderless && showToc && activeDocument}
      <TocSidebar
        toc={activeDocument.format === 'pdf' ? (pdfToc ?? []) : activeDocument.toc}
        {activeHeadingId}
        activeSectionIndex={activeDocument.format === 'pdf'
          ? null
          : (activeDocument.section?.index ?? null)}
        activeTab={rightTab}
        documentPath={activeDocument.path}
        documentFormat={activeDocument.format}
        currentPdfPage={pdfCurrentPage}
        annotations={documentAnnotations}
        bookmarks={documentBookmarks}
        backlinks={documentBacklinks}
        {backlinksLoading}
        {defaultBookmarkLabel}
        {activeAnnotationId}
        {orphanedAnnotationIds}
        exportBusy={annotationExportBusy}
        overlay={tocOverlayMode}
        onClose={() => (showToc = false)}
        onChangeTab={(tab) => (rightTab = tab)}
        onJump={handleJumpHeading}
        onOpenBacklink={(entry) => void handleOpenBacklink(entry)}
        onJumpAnnotation={(ann) => void handleJumpToAnnotation(ann)}
        onUpdateAnnotation={(id, color, note) => void handleUpdateAnnotation(id, color, note)}
        onDeleteAnnotation={(id) => void handleDeleteAnnotation(id)}
        onAddBookmark={(label) => void handleAddBookmark(label)}
        onJumpBookmark={handleJumpBookmark}
        onDeleteBookmark={(id) => void handleDeleteBookmark(id)}
        onCreatePdfPageNote={handleCreatePdfPageNote}
        onCopyAnnotationsMarkdown={() => void handleCopyAnnotationsMarkdown()}
        onSaveAnnotationsMarkdown={() => void handleSaveAnnotationsMarkdown()}
      />
    {/if}
  </div>

  {#if mobileMode}
    <MobileChrome
      title={activeDocument?.title ?? workspace?.displayName ?? '留白 · Reed'}
      hasDocument={activeDocument !== null}
      isFavorite={activeIsFavorite}
      isDarkTheme={mobileIsDarkTheme}
      bind:bottomHeight={mobileBottomHeight}
      backLabel={mobileHomeTab === 'knowledge' ? '返回知识' : mobileHomeTab === 'recent' ? '返回最近阅读' : '返回书架'}
      section={activeDocument?.section}
      pdf={mobilePdf}
      onPdfAction={(action) => pdfView?.runMobileAction(action)}
      onPdfPage={(page) => pdfView?.jumpToPage(page)}
      {progress}
      annotationCount={documentAnnotations.length}
      readingLayout={preferences.readingLayout ?? 'scroll'}
      visible={mobileChromeVisible}
      activeSheet={mobileSheet}
      {busyLabel}
      canPrevSection={mobileCanPrevSection}
      canNextSection={mobileCanNextSection}
      onPrevSection={mobileHasSections ? () => handleMobileStepSection(-1) : undefined}
      onNextSection={mobileHasSections ? () => handleMobileStepSection(1) : undefined}
      onToggleDayNight={handleMobileToggleDayNight}
      onAddBookmark={activeDocument?.path ? () => void handleAddBookmark() : undefined}
      onBackToLibrary={() => {
        mobileSheet = null;
        mobileChromeVisible = true;
        void handleGoHome();
      }}
      onSeekProgress={handleMobileSeekProgress}
      ttsSupported={ttsState.supported && activeDocument?.format !== 'pdf'}
      ttsActive={ttsState.speaking || ttsState.paused}
      onToggleTts={handleToggleTts}
      onOpenSheet={(sheet) => {
        mobileSheet = sheet;
        if (sheet !== null) {
          mobileChromeVisible = true;
        }
      }}
      onOpenFind={() => {
        mobileSheet = null;
        mobileChromeVisible = true;
        handleOpenFindBar();
      }}
      onToggleFavorite={() => {
        if (activeDocument?.path) {
          void handleToggleFavorite(activeDocument.path, activeDocument.title);
        }
      }}
      onToggleReadingLayout={() => {
        const nextLayout = (preferences.readingLayout ?? 'scroll') === 'scroll' ? 'paged' : 'scroll';
        handleChangePreferences({ ...preferences, readingLayout: nextLayout });
      }}
    >
      {#snippet tocSheet()}
        {#if activeDocument}
          <TocSidebar
            toc={activeDocument.format === 'pdf' ? (pdfToc ?? []) : activeDocument.toc}
            {activeHeadingId}
            activeSectionIndex={activeDocument.format === 'pdf'
              ? null
              : (activeDocument.section?.index ?? null)}
            activeTab="toc"
            documentPath={activeDocument.path}
            documentFormat={activeDocument.format}
            currentPdfPage={pdfCurrentPage}
            annotations={documentAnnotations}
            bookmarks={documentBookmarks}
            backlinks={documentBacklinks}
            {backlinksLoading}
            {defaultBookmarkLabel}
            {activeAnnotationId}
            {orphanedAnnotationIds}
            exportBusy={annotationExportBusy}
            overlay={false}
            mobileMode={true}
            onChangeTab={(tab) => (mobileSheet = tab === 'annotations' ? 'annotations' : 'toc')}
            onOpenBacklink={(entry) => {
              mobileSheet = null;
              void handleOpenBacklink(entry);
            }}
            onJump={(item) => {
              mobileSheet = null;
              handleJumpHeading(item);
            }}
            onJumpAnnotation={(ann) => {
              mobileSheet = null;
              void handleJumpToAnnotation(ann);
            }}
            onUpdateAnnotation={(id, color, note) => void handleUpdateAnnotation(id, color, note)}
            onDeleteAnnotation={(id) => void handleDeleteAnnotation(id)}
            onAddBookmark={(label) => void handleAddBookmark(label)}
            onJumpBookmark={(bm) => {
              mobileSheet = null;
              handleJumpBookmark(bm);
            }}
            onDeleteBookmark={(id) => void handleDeleteBookmark(id)}
            onCreatePdfPageNote={handleCreatePdfPageNote}
            onCopyAnnotationsMarkdown={() => void handleCopyAnnotationsMarkdown()}
            onSaveAnnotationsMarkdown={() => void handleSaveAnnotationsMarkdown()}
          />
        {/if}
      {/snippet}

      {#snippet annotationsSheet()}
        {#if activeDocument}
          <TocSidebar
            toc={activeDocument.format === 'pdf' ? (pdfToc ?? []) : activeDocument.toc}
            {activeHeadingId}
            activeSectionIndex={activeDocument.format === 'pdf'
              ? null
              : (activeDocument.section?.index ?? null)}
            activeTab="annotations"
            documentPath={activeDocument.path}
            documentFormat={activeDocument.format}
            currentPdfPage={pdfCurrentPage}
            annotations={documentAnnotations}
            bookmarks={documentBookmarks}
            backlinks={documentBacklinks}
            {backlinksLoading}
            {defaultBookmarkLabel}
            {activeAnnotationId}
            {orphanedAnnotationIds}
            exportBusy={annotationExportBusy}
            overlay={false}
            mobileMode={true}
            onChangeTab={(tab) => (mobileSheet = tab === 'annotations' ? 'annotations' : 'toc')}
            onOpenBacklink={(entry) => {
              mobileSheet = null;
              void handleOpenBacklink(entry);
            }}
            onJump={(item) => {
              mobileSheet = null;
              handleJumpHeading(item);
            }}
            onJumpAnnotation={(ann) => {
              mobileSheet = null;
              void handleJumpToAnnotation(ann);
            }}
            onUpdateAnnotation={(id, color, note) => void handleUpdateAnnotation(id, color, note)}
            onDeleteAnnotation={(id) => void handleDeleteAnnotation(id)}
            onAddBookmark={(label) => void handleAddBookmark(label)}
            onJumpBookmark={(bm) => {
              mobileSheet = null;
              handleJumpBookmark(bm);
            }}
            onDeleteBookmark={(id) => void handleDeleteBookmark(id)}
            onCreatePdfPageNote={handleCreatePdfPageNote}
            onCopyAnnotationsMarkdown={() => void handleCopyAnnotationsMarkdown()}
            onSaveAnnotationsMarkdown={() => void handleSaveAnnotationsMarkdown()}
          />
        {/if}
      {/snippet}

      {#snippet appearanceSheet()}
        <MobileReaderSettingsSheet
          {theme}
          {preferences}
          {mobilePrefs}
          {backupBusy}
          isCbz={activeDocument?.format === 'cbz'}
          ttsSupported={ttsState.supported && activeDocument?.format !== 'pdf'}
          ttsActive={ttsState.speaking || ttsState.paused}
          onToggleTts={() => {
            mobileSheet = null;
            handleToggleTts();
          }}
          disabled={loading || printingPdf}
          onChangeTheme={handleChangeTheme}
          onChangePreferences={handleChangePreferences}
          onChangeMobilePrefs={handleChangeMobilePrefs}
          onExportBackup={() => void handleExportBackup()}
          onImportBackup={() => void handleImportBackup()}
          onOpenAppSettings={() => {
            mobileSheet = null;
            mobileHomeTab = 'settings';
            void handleGoHome();
          }}
        />
      {/snippet}
    </MobileChrome>
  {/if}
  {/if}

  {#if (availableUpdate && !updateBannerDismissed && !updateDialogOpen && !appSettingsOpen) || errorMessage || positionSaveError}
    <div class="global-banner-stack">
      {#if availableUpdate && !updateBannerDismissed && !updateDialogOpen && !appSettingsOpen}
        <div class="scope-prompt update-banner global-banner-card" role="status" aria-label="发现新版本">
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
      {#if positionSaveError}
        <div class="error-banner global-banner-card" role="alert">
          <span>{positionSaveError}</span>
          <button type="button" disabled={retryingPositions} onclick={retryFailedPositions}>重试保存</button>
        </div>
      {/if}
      {#if errorMessage}
        <div class="error-banner global-banner-card" role="alert">
          <span>{errorMessage}</span>
          <button type="button" onclick={() => (errorMessage = null)}>关闭</button>
        </div>
      {/if}
    </div>
  {/if}

</div>

{#if !mobileMode && windowMode.borderless && !windowMode.windowLocked}
  <BorderlessHoverBar
    title={activeDocument?.title ?? workspace?.displayName ?? '留白 · Reed'}
    {progress}
    hasDocument={activeDocument !== null}
    {windowMode}
    {autoScrollActive}
    onToggleAutoScroll={toggleAutoScroll}
    onPreviewPatch={handlePreviewWindowMode}
    onCommitPatch={handleCommitWindowMode}
    onResetWindowMode={handleResetWindowMode}
  />
{/if}

{#if !mobileMode && windowMode.windowLocked}
  <LockedDragHandle
    {windowMode}
    onPreviewPatch={handlePreviewWindowMode}
    onCommitPatch={handleCommitWindowMode}
    onResetWindowMode={handleResetWindowMode}
    onUnlock={() => handleCommitWindowMode({ windowLocked: false })}
  />
{/if}

<TtsFloatingBar
  state={ttsState}
  voices={ttsVoices}
  {mobileMode}
  onPauseResume={() => {
    const ctrl = ensureTtsController();
    if (ttsState.paused) ctrl.resume();
    else ctrl.pause();
  }}
  onStep={(delta) => ensureTtsController().step(delta)}
  onChangeRate={(rate) => ensureTtsController().setRate(rate)}
  onChangeVoice={(uri) => ensureTtsController().setVoice(uri)}
  onStop={() => ttsController?.stop()}
/>

<TagEditorModal
  open={tagEditorTarget !== null}
  bookTitle={tagEditorTarget?.title ?? ''}
  currentTags={tagEditorTarget?.tags ?? []}
  allExistingTags={allExistingBookTags}
  busy={tagEditorBusy}
  onSave={(tags) => void handleSaveBookTags(tags)}
  onClose={() => {
    if (!tagEditorBusy) tagEditorTarget = null;
  }}
/>

<BookMetaModal
  open={metaEditorTarget !== null}
  bookTitle={metaEditorTarget?.title ?? ''}
  initialMeta={metaEditorTarget?.meta ?? null}
  busy={metaEditorBusy}
  onSave={(meta) => void handleSaveBookMetadata(meta)}
  onClose={() => {
    if (!metaEditorBusy) metaEditorTarget = null;
  }}
/>

<AppSettingsModal
  open={appSettingsOpen}
  {theme}
  {closeBehavior}
  {rawHtmlPolicy}
  {annotationStorage}
  {backupBusy}
  {autoCheckUpdates}
  {rememberWindowBounds}
  {preferences}
  {systemFonts}
  {appVersion}
  updateAvailableVersion={availableUpdate?.latestVersion ?? null}
  {checkingUpdate}
  updatePhase={updateDialogPhase}
  {availableUpdate}
  {updateProgress}
  {updateErrorMessage}
  allowCloseWhileInstalling={updateInstallerLaunched}
  {trayAvailable}
  {readingStats}
  {dictionaryInfo}
  disabled={loading || printingPdf}
  onClose={() => {
    if (isUpdateTransferring() && !updateInstallerLaunched) return;
    if (updateInstallerLaunched) {
      activeUpdateInstallToken = null;
      updateInstallerLaunched = false;
      updateDialogPhase = 'available';
      updateProgress = null;
      void resetUpdateExitGuard().catch(() => {});
    } else if (updateDialogPhase === 'up-to-date' || updateDialogPhase === 'error') {
      updateDialogPhase = 'idle';
      updateErrorMessage = null;
    }
    appSettingsOpen = false;
  }}
  onChangeTheme={handleChangeTheme}
  onChangePreferences={handleChangePreferences}
  onRequestSystemFonts={() => void ensureSystemFontsLoaded()}
  onPickDictionary={() => void handlePickDictionary()}
  onClearDictionary={() => void handleClearDictionary()}
  onChangeRememberWindowBounds={(enabled) => void handleChangeRememberWindowBounds(enabled)}
  onResetWindowBounds={() => void handleResetWindowBounds()}
  onChangeCloseBehavior={handleChangeCloseBehavior}
  onChangeRawHtmlPolicy={handleChangeRawHtmlPolicy}
  onChangeAnnotationStorage={handleChangeAnnotationStorage}
  onExportBackup={() => void handleExportBackup()}
  onImportBackup={() => void handleImportBackup()}
  onChangeAutoCheckUpdates={handleChangeAutoCheckUpdates}
  onCheckUpdates={() => void runUpdateCheck('inline-settings')}
  onInstallUpdate={() => void handleInstallUpdate()}
  onOpenRelease={(url) => void handleOpenExternalUrl(url)}
  onOpenShortcuts={() => (shortcutsOpen = true)}
/>

<PdfExtractDialog
  open={pdfExtractOpen}
  docTitle={activeDocument?.title ?? 'PDF'}
  currentPage={pdfExtractContext.currentPage}
  totalPages={pdfExtractContext.totalPages}
  busy={pdfExtractBusy}
  pending={pdfExtractPickPending}
  progress={pdfExtractProgress}
  errorMessage={pdfExtractError}
  onClose={() => {
    if (pdfExtractPickPending) {
      // The native save picker owns the dialog; it cannot be dismissed underneath it.
      return;
    }
    if (pdfExtractBusy) {
      // A close request while rendering is active cancels the run instead of
      // letting it finish and export in the background.
      cancelPdfExtraction(false);
      return;
    }
    pdfExtractOpen = false;
  }}
  onCancelExtract={() => cancelPdfExtraction(false)}
  onExtract={(params) => void handleExtractPdfPages(params)}
/>

<DictionaryPopover
  open={dictionaryPopover.open}
  x={dictionaryPopover.x}
  y={dictionaryPopover.y}
  query={dictionaryPopover.query}
  loading={dictionaryPopover.loading}
  response={dictionaryPopover.response}
  error={dictionaryPopover.error}
  canSaveAsAnnotation={Boolean(
    !dialogPending &&
      dictionaryPopover.anchor &&
      dictionaryPopover.docPath &&
      activeDocument?.path &&
      samePathCI(dictionaryPopover.docPath, activeDocument.path),
  )}
  {dialogPending}
  onMeasure={repositionDictionaryPopover}
  onClose={closeDictionaryPopover}
  onSearch={(term) => void runDictionaryQuery(term)}
  onConfigureDictionary={() => void handlePickDictionary()}
  onSaveAsAnnotation={(entry) => {
    if (dialogPending) return;
    const anchor = dictionaryPopover.anchor;
    const lookupDocPath = dictionaryPopover.docPath;
    if (!anchor || !lookupDocPath) return;
    if (!activeDocument?.path || !samePathCI(lookupDocPath, activeDocument.path)) {
      closeDictionaryPopover();
      showToast('文档已切换，已取消保存批注');
      return;
    }
    const note = entry.phonetic
      ? `${entry.word} ${entry.phonetic}\n${entry.definition}`
      : `${entry.word}\n${entry.definition}`;
    closeDictionaryPopover();
    void handleCreateAnnotation(anchor, 'blue', note);
  }}
  onCopied={(ok) => showToast(ok ? '已复制释义' : '复制失败')}
/>

<ExternalLinkBar
  url={pendingExternalUrl}
  {dialogPending}
  onConfirm={(url) => {
    if (dialogPending) return;
    pendingExternalUrl = null;
    void handleOpenExternalUrl(url);
  }}
  onDismiss={() => {
    if (dialogPending) return;
    pendingExternalUrl = null;
  }}
  onCopied={(ok) => showToast(ok ? '已复制链接到剪贴板' : '复制链接失败，请手动复制')}
/>

{#if reconnectPrompt}
  <dialog
    class="reconnect-dialog"
    aria-labelledby="reconnect-title"
    aria-describedby="reconnect-body"
    use:showReconnectDialog
    oncancel={() => finishReconnect(false)}
  >
    <strong id="reconnect-title">确认文件是否仍是同一本书</strong>
    <p id="reconnect-body">
      「{reconnectPrompt.before}」所在位置的文件已变化。打开「{reconnectPrompt.after}」时要沿用原有进度、书签和批注吗？
      如果已换书，请取消并将新书另存到其他路径。
    </p>
    <div class="scope-prompt-actions">
      <button type="button" class="scope-secondary" onclick={() => finishReconnect(false)}>取消打开</button>
      <button type="button" class="scope-primary" onclick={() => finishReconnect(true)}>是同一本书，继续打开</button>
    </div>
  </dialog>
{/if}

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
  onRecheck={() => void runUpdateCheck('dialog')}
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
  {favoriteFiles}
  {recentFiles}
  activeFilePath={activeDocument?.path ?? null}
  onSelectWorkspaceFile={(path) => void openFromSwitcher('workspace', path)}
  onSelectFavorite={(path) => void openFromSwitcher('favorite', path)}
  onSelectRecent={(path) => void openFromSwitcher('recent', path)}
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

<GlobalAnnotationsModal
  open={globalAnnotationsOpen}
  onClose={() => (globalAnnotationsOpen = false)}
  onJumpToAnnotation={(docPath, ann) => void handleJumpToGlobalAnnotation(docPath, ann)}
  onCopied={(msg) => showToast(msg)}
  onExported={(msg) => showToast(msg)}
/>

<ReadingStatsModal
  open={readingStatsOpen}
  {readingStats}
  bookTitles={readingStatsBookTitles}
  onOpenBookPath={(path) => {
    readingStatsOpen = false;
    void handleSelectTab(path).then(() => enterReaderStage(viewStage === 'library'));
  }}
  onClose={() => (readingStatsOpen = false)}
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

<WikilinkPreviewPopover
  open={wikilinkPreviewOpen}
  preview={wikilinkPreviewData}
  loading={wikilinkPreviewLoading}
  error={wikilinkPreviewError}
  anchorRect={wikilinkPreviewRect}
  onOpenTarget={() => {
    const target = wikilinkPreviewTarget;
    closeWikilinkPreview();
    if (target) void handleOpenWikilink(target);
  }}
  onPointerEnter={cancelCloseWikilinkPreview}
  onPointerLeave={scheduleCloseWikilinkPreview}
  onClose={closeWikilinkPreview}
/>

{#if windowLockBanner}
  <div class="window-lock-banner" role="status" aria-live="polite">{windowLockBanner}</div>
{/if}

{#if toastNotice}
  <div class="toast-notice" role="status" aria-live="polite">{toastNotice}</div>
{/if}

<style>
  .app-shell {
    height: 100%;
    height: 100dvh;
    width: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--surface-shell-bg, var(--bg-app));
    border: 1px solid var(--border-window);
  }

  .app-shell.maximized,
  .app-shell.borderless {
    border: none;
  }

  .app-shell.is-resizing-sidebar {
    user-select: none;
    cursor: col-resize;
  }

  .sidebar-resizer {
    width: 8px;
    margin: 0 0 8px 0;
    flex-shrink: 0;
    cursor: col-resize;
    position: relative;
    z-index: 12;
    outline: none;
  }

  .sidebar-resizer::after {
    content: '';
    position: absolute;
    top: 12px;
    bottom: 12px;
    left: 3px;
    width: 2px;
    border-radius: 2px;
    background: transparent;
    transition: background-color 0.14s ease;
  }

  .sidebar-resizer:hover::after,
  .sidebar-resizer.dragging::after,
  .sidebar-resizer:focus-visible::after {
    background: color-mix(in srgb, var(--text-accent) 45%, var(--border-strong));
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
    background: var(--surface-paper-bg, var(--bg-paper));
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-canvas);
    margin: 0 10px 10px 0;
    box-shadow: var(--shadow-canvas);
    transition: margin 0.16s ease, box-shadow 0.16s ease;
  }

  .reading-progress-bar {
    height: 2px;
    width: 100%;
    flex-shrink: 0;
    background: transparent;
    position: relative;
    z-index: 15;
    pointer-events: none;
  }

  .reading-progress-fill {
    height: 100%;
    background: color-mix(in srgb, var(--text-accent) 82%, transparent);
    transition: width 0.2s ease-out;
  }

  .reading-canvas.no-left-rail {
    margin-left: 10px;
  }

  .app-shell.borderless .reading-canvas,
  .app-shell.borderless .reading-canvas.no-left-rail {
    margin: 0;
    border: none;
    border-radius: 0;
    box-shadow: none;
  }

  .app-shell.maximized .reading-canvas {
    margin-bottom: 8px;
    margin-right: 8px;
  }

  .canvas-body {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    position: relative;
  }

  .primary-pane-wrap {
    flex: 1 1 0%;
    min-width: 0;
    min-height: 0;
    display: flex;
    position: relative;
  }

  .split-resizer {
    width: 6px;
    margin: 0 -2px;
    flex-shrink: 0;
    cursor: col-resize;
    position: relative;
    z-index: 14;
    outline: none;
  }

  .split-resizer::after {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 2.5px;
    width: 1px;
    background: color-mix(in srgb, var(--text-muted) 16%, transparent);
    transition: width 0.12s ease, background-color 0.12s ease, left 0.12s ease;
  }

  .split-resizer:hover::after,
  .split-resizer.dragging::after,
  .split-resizer:focus-visible::after {
    left: 2px;
    width: 2px;
    background: color-mix(in srgb, var(--text-accent) 55%, var(--border-strong));
  }

  .split-pane {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface-paper-bg, var(--bg-paper));
  }

  .split-pane-header {
    height: 34px;
    padding: 0 8px 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
    border-bottom: 1px solid var(--border-hairline);
    background: var(--bg-elevated);
  }

  .split-header-title-wrap {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .split-doc-title {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .split-format-badge {
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-elevated);
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .split-header-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .split-section-pos {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    padding: 0 3px;
  }

  .split-ctrl-btn {
    width: 24px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .split-ctrl-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .split-ctrl-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .split-pane-body {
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

  .reconnect-dialog {
    width: min(420px, 90vw);
    margin: auto;
    padding: 20px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    color: var(--text-primary);
    background: var(--bg-paper);
    box-shadow: var(--shadow-popover);
    overflow-wrap: anywhere;
  }

  .reconnect-dialog::backdrop {
    background: rgb(0 0 0 / 35%);
  }

  .reconnect-dialog p {
    margin: 12px 0 18px;
    color: var(--text-secondary);
    line-height: 1.6;
  }

  .reconnect-dialog .scope-prompt-actions button {
    min-height: 44px;
  }

  .scope-prompt {
    padding: 8px 14px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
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
    font-size: calc(12px * var(--ui-font-scale, 1));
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
    font-size: calc(13px * var(--ui-font-scale, 1));
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .error-banner button {
    flex-shrink: 0;
    background: rgba(255, 255, 255, 0.16);
    border: 1px solid rgba(255, 255, 255, 0.35);
    color: #ffffff;
    border-radius: 4px;
    padding: 2px 8px;
    cursor: pointer;
  }

  .global-banner-stack {
    position: fixed;
    bottom: 18px;
    right: 18px;
    z-index: 180;
    width: min(440px, calc(100vw - 36px));
    display: flex;
    flex-direction: column;
    gap: 8px;
    pointer-events: none;
  }

  .global-banner-card {
    pointer-events: auto;
    border-radius: 12px;
    border: 1px solid color-mix(in srgb, var(--text-muted) 18%, transparent);
    box-shadow: var(--shadow-popover);
  }

  .loading-pane {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: calc(14px * var(--ui-font-scale, 1));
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
    font-size: calc(12.5px * var(--ui-font-scale, 1));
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
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .drop-sub {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .window-lock-banner {
    position: fixed;
    left: 50%;
    top: 42px;
    transform: translateX(-50%);
    z-index: 260;
    padding: 8px 16px;
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid color-mix(in srgb, var(--brand-dot) 45%, var(--border-panel));
    box-shadow: var(--shadow-popover);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    pointer-events: none;
    white-space: nowrap;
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
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    pointer-events: none;
  }
</style>
