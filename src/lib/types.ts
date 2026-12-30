export type ThemeMode = 'system' | 'light' | 'sepia' | 'dark';
export type TransparencyMode = 'off' | 'background' | 'full';
export type CloseBehavior = 'ask' | 'minimize-to-tray' | 'exit';

export interface WindowModeSnapshot {
  borderless: boolean;
  transparencyMode: TransparencyMode;
  backgroundOpacity: number;
  fullOpacity: number;
  textHalo: boolean;
  alwaysOnTop: boolean;
  windowLocked: boolean;
  clickThroughOnWindowLock: boolean;
  globalHotkeyActive: boolean;
}

export type WindowModePatch = Partial<Omit<WindowModeSnapshot, 'globalHotkeyActive'>>;
export type WorkspaceKind = 'single-file' | 'folder';

export interface ShelfTarget {
  kind: WorkspaceKind;
  path: string;
}
export type DocumentFormat =
  | 'markdown'
  | 'plain-text'
  | 'tabular'
  | 'html'
  | 'docx'
  | 'xlsx'
  | 'pptx'
  | 'epub'
  | 'mobi'
  | 'pdf'
  | 'cbz';
export type RawHtmlPolicy = 'omit' | 'sanitized';
export type AnnotationStorageMode = 'app-data' | 'workspace-portable';
export type InstallKind = 'nsis' | 'portable' | 'dev' | 'mobile';

export type BackupSection =
  | 'preferences' | 'annotations' | 'bookmarks' | 'bookTags'
  | 'bookMetadata' | 'favorites' | 'positions' | 'readingStats';

export interface BackupPreviewRow {
  index: number;
  sourcePath: string;
  bookId: string;
  sample: string | null;
  kind: 'exact' | 'revised' | 'relocated' | 'ambiguous' | 'unknown';
  /** Indices refer to BackupPreview.targets. Never submit a raw path. */
  target: number | null;
  candidates: number[];
  parts: BackupSection[];
  conflicts: BackupSection[];
  /** Selected sections with local data at this destination, including identical data. */
  existingParts: BackupSection[];
  addedAnnotations: number;
  conflictCopies: number;
  issue: string | null;
}

export interface BackupPreview {
  token: number;
  version: 1 | 2;
  sections: BackupSection[];
  targets: string[];
  documents: BackupPreviewRow[];
}

export interface BackupSelection {
  token: number;
  sections: BackupSection[];
  /** Omit skipped books. Only exact, conflict-free matches may be automatic. */
  documents: Array<{
    index: number;
    target: number;
    decision: 'automatic' | 'keepLocal' | 'useBackup';
  }>;
}

export interface BackupExportSummary {
  path: string;
  documentCount: number;
  annotationCount: number;
  unavailableFolders?: number;
}

export interface StorageCapacity {
  used: number;
  limit: number;
}

export interface StorageUsage {
  folders: StorageCapacity;
  files: StorageCapacity;
  bookmarks: StorageCapacity;
  bookTags: StorageCapacity;
  bookMetadata: StorageCapacity;
  stateBytes: StorageCapacity;
  serialCache?: (StorageCapacity & { reclaimable: number; busy: boolean }) | null;
  readOnlyReason: string | null;
}

export interface BackupRestoreResult extends BackupImportSummary {
  shelf: RefreshWorkspacesResponse;
  favoriteFiles: FavoriteEntry[];
  bookTags: Record<string, string[]>;
  bookMetadata: Record<string, BookCustomMeta>;
  readingStats: ReadingStats;
  changedPositions: string[];
}

export interface BackupImportSummary {
  theme: ThemeMode;
  preferences: ReaderPreferences;
  restoredDocuments: number;
  mergedAnnotations: number;
  conflictCopies: number;
  skippedAnnotations: number;
  unmatchedDocuments: number;
}

export interface UpdateAvailableInfo {
  token: number;
  currentVersion: string;
  latestVersion: string;
  pubDate: string | null;
  notes: string | null;
  releaseUrl: string;
  installKind: InstallKind;
  canAutoInstall: boolean;
}

export type UpdateCheckResponse =
  | ({ status: 'available' } & UpdateAvailableInfo)
  | {
      status: 'up-to-date';
      currentVersion: string;
      installKind: InstallKind;
    };

export interface UpdateProgressEvent {
  token?: number;
  phase: 'downloading' | 'installing';
  downloadedBytes: number;
  totalBytes: number | null;
}

export interface WorkspaceChangedEvent {
  activeDocumentChanged: boolean;
  treeChanged: boolean;
}

export type LightboxMedia =
  | { kind: 'image'; src: string; alt: string }
  | { kind: 'svg'; svgHtml: string; title: string; source?: string };

export type TreeSortMode = 'name-asc' | 'name-desc' | 'mtime-desc' | 'mtime-asc';
export type LibrarySortMode =
  | 'recent-desc'
  | 'name-asc'
  | 'name-desc'
  | 'progress-desc'
  | 'format-asc';
export type ViewStage = 'library' | 'reader';
export type LibraryFilterTab = 'all' | 'favorites' | 'recent' | 'folders';
export type LibraryStatusFilter = 'all' | 'unread' | 'reading' | 'finished';
export type LibraryViewMode = 'grid' | 'list';
export type RightSidebarTab = 'toc' | 'annotations' | 'bookmarks';
export type ChineseVariant = 'original' | 'simplified' | 'traditional';

export interface BookmarkEntry {
  id: string;
  label: string;
  scrollTop: number;
  scrollRatio: number;
  sectionIndex?: number | null;
  headingId?: string | null;
  pageNumber?: number | null;
  pageOffsetRatio?: number | null;
  createdAt: number;
}

export interface NewBookmarkInput {
  label: string;
  scrollTop: number;
  scrollRatio: number;
  sectionIndex?: number | null;
  headingId?: string | null;
  pageNumber?: number | null;
  pageOffsetRatio?: number | null;
}

export interface ReadingStats {
  totalSeconds: number;
  dailySeconds: Record<string, number>;
  documentSeconds: Record<string, number>;
}

export interface PruneRecentResponse {
  recentFiles: RecentEntry[];
  removedCount: number;
}

export interface BookCoverResponse {
  dataUrl: string | null;
}

export interface BookCustomMeta {
  title?: string;
  author?: string;
  description?: string;
}

export interface LibraryBookItem {
  path: string;
  title: string;
  fileName: string;
  format: DocumentFormat | null;
  progress: number;
  isFavorite: boolean;
  tags?: string[];
  author?: string;
  description?: string;
  subtitle?: string;
  lastOpenedAt?: number;
  modifiedAt?: number | null;
  workspaceKind?: WorkspaceKind | null;
  workspaceRoot?: string | null;
  source: 'workspace' | 'recent' | 'favorite';
}

export type FontFamilyPreset = 'system' | 'serif' | 'sans' | 'kai' | 'mono';
export type ReadingLayout = 'scroll' | 'paged' | 'dual';
export type PaperSize = 'a4' | 'letter';
export type PageOrientation = 'portrait' | 'landscape';
export type PrintTheme = 'light' | 'sepia';

export type PaperPreset = 'default' | 'xuanzhi' | 'eyecare' | 'parchment' | 'oled' | 'custom';

export interface CustomThemeColors {
  bgApp?: string | null;
  bgPaper?: string | null;
  textPrimary?: string | null;
  textAccent?: string | null;
}

export interface ReaderPreferences {
  fontSize: number;
  lineHeight: number;
  contentWidth: number;
  paragraphSpacing: number;
  fontFamily: FontFamilyPreset;
  customFontFamily: string;
  readingLayout: ReadingLayout;
  paragraphIndent?: boolean;
  cjkSpacing?: boolean;
  chineseVariant?: ChineseVariant;
  uiFontFamily?: FontFamilyPreset;
  customUiFontFamily?: string;
  uiFontSize?: number;
  paperPreset?: PaperPreset;
  customThemeColors?: CustomThemeColors;
}

export interface DialectInfo {
  id: string;
  name: string;
  rawHtmlPolicy: RawHtmlPolicy;
  extensions: string[];
}

export interface TocItem {
  id: string;
  level: number;
  title: string;
  line: number;
  sectionIndex?: number | null;
}

export interface DocumentSectionInfo {
  sectionIds?: string[];
  index: number;
  total: number;
  title: string;
  hasPrev: boolean;
  hasNext: boolean;
}

export interface FrontMatterField {
  key: string;
  value: string;
}

export interface DocumentFrontMatter {
  title?: string | null;
  author?: string | null;
  date?: string | null;
  description?: string | null;
  tags?: string[];
  extra?: FrontMatterField[];
  raw: string;
}

export interface DocumentStats {
  lines: number;
  words: number;
  chars: number;
  cjkChars?: number;
  latinWords?: number;
  readingMinutes?: number;
}

export interface RenderedDocument {
  path: string | null;
  fileName: string | null;
  title: string;
  format: DocumentFormat;
  encoding?: string | null;
  dialect: DialectInfo;
  html: string;
  toc: TocItem[];
  stats: DocumentStats;
  section?: DocumentSectionInfo | null;
  resourceUrl?: string | null;
  fileSizeBytes?: number | null;
  frontMatter?: DocumentFrontMatter | null;
}

export interface WorkspaceNode {
  name: string;
  path: string;
  isDir: boolean;
  format?: DocumentFormat;
  modifiedAt?: number | null;
  children: WorkspaceNode[];
}

export interface WorkspaceSnapshot {
  scannedAt?: number;
  kind: WorkspaceKind;
  rootPath: string;
  displayName: string;
  tree: WorkspaceNode[];
  fileCount: number;
  truncated: boolean;
  initialFile: string | null;
}

export interface RecentEntry {
  path: string;
  title: string;
  fileName: string;
  lastOpenedAt: number;
  workspaceKind?: WorkspaceKind | null;
  workspaceRoot?: string | null;
}

export interface FavoriteEntry {
  path: string;
  title: string;
  fileName: string;
  pinnedAt: number;
  workspaceKind?: WorkspaceKind | null;
  workspaceRoot?: string | null;
}

export interface ToggleFavoriteResponse {
  isFavorite: boolean;
  favoriteFiles: FavoriteEntry[];
}

export interface ParagraphLocator {
  sectionId?: string | null;
  exact: string;
  prefix: string;
  suffix: string;
  offsetRatio: number;
  bookRatio: number;
}

export interface ReadingPosition {
  locator?: ParagraphLocator | null;
  scrollTop: number;
  scrollRatio: number;
  activeHeadingId: string | null;
  sectionIndex?: number | null;
  sectionTotal?: number | null;
  pageOffsetRatio?: number | null;
  updatedAt: number;
}

export interface BootstrapPayload {
  sessionEpoch: number;
  theme: ThemeMode;
  preferences: ReaderPreferences;
  windowMode?: WindowModeSnapshot;
  closeBehavior: CloseBehavior;
  rawHtmlPolicy: RawHtmlPolicy;
  annotationStorage: AnnotationStorageMode;
  autoCheckUpdates: boolean;
  rememberWindowBounds?: boolean;
  dictionaryInfo?: DictionaryInfo | null;
  appVersion: string;
  installKind: InstallKind;
  platform?: string;
  isMobile?: boolean;
  mobileLibraryRoot?: string;
  trayAvailable: boolean;
  recentFiles: RecentEntry[];
  favoriteFiles: FavoriteEntry[];
  readingProgress?: Record<string, number>;
  bookTags?: Record<string, string[]>;
  bookMetadata?: Record<string, BookCustomMeta>;
  readingStats?: ReadingStats;
  activeBookmarks?: BookmarkEntry[];
  workspace: WorkspaceSnapshot | null;
  workspaces: WorkspaceSnapshot[];
  unavailableTargets?: ShelfTarget[];
  activeDocument: RenderedDocument | null;
  activePosition: ReadingPosition | null;
  samplesAvailable: boolean;
  bootstrapError?: string | null;
  openedFileExplicitly: boolean;
  consumedLaunchToken?: number | null;
}

export type OpenTargetMode = 'browse' | 'import';

export interface OpenTargetResponse {
  workspace: WorkspaceSnapshot;
  workspaces: WorkspaceSnapshot[];
  document: RenderedDocument | null;
  position: ReadingPosition | null;
  recentFiles: RecentEntry[];
  openedFileExplicitly?: boolean;
  shelfImport?: {
    /** An existing serial was replaced and its reading records were remapped. */
    updatedPath?: string;
    requested: number;
    added: number;
    covered: number;
    failed: number;
    unavailableTargets?: ShelfTarget[];
    readingProgress?: Record<string, number>;
  };
}

export interface ReadFileResponse {
  workspace: WorkspaceSnapshot;
  document: RenderedDocument;
  position: ReadingPosition | null;
  recentFiles: RecentEntry[];
}

export interface RefreshWorkspacesResponse {
  workspace: WorkspaceSnapshot | null;
  workspaces: WorkspaceSnapshot[];
  unavailableTargets?: ShelfTarget[];
  readingProgress?: Record<string, number>;
}

export interface FileMutationResponse {
  workspace: WorkspaceSnapshot | null;
  workspaces: WorkspaceSnapshot[];
  recentFiles: RecentEntry[];
  favoriteFiles: FavoriteEntry[];
  activeChanged: boolean;
  document: RenderedDocument | null;
  position: ReadingPosition | null;
  renamedPath?: string | null;
  warning?: string | null;
}

export interface PendingRelativePrompt {
  status: 'requires-confirmation';
  token: number;
  targetPath: string;
  targetFileName: string;
  suggestedFolder: string;
  suggestedFolderName: string;
  fragment: string | null;
  singleFileMode: boolean;
}

export type RelativeOpenResponse =
  | {
      status: 'opened';
      workspace: WorkspaceSnapshot;
      document: RenderedDocument;
      position: ReadingPosition | null;
      recentFiles: RecentEntry[];
      fragment: string | null;
      blockId?: string | null;
    }
  | PendingRelativePrompt;

export interface ConfirmRelativeResponse {
  workspace: WorkspaceSnapshot;
  workspaces: WorkspaceSnapshot[];
  document: RenderedDocument | null;
  position: ReadingPosition | null;
  recentFiles: RecentEntry[];
  fragment: string | null;
}

export interface SearchHit {
  path: string;
  fileName: string;
  title: string;
  format: DocumentFormat;
  line: number;
  sectionIndex?: number | null;
  sectionTitle?: string | null;
  snippet: string;
  snippetBefore: string;
  snippetMatch: string;
  snippetAfter: string;
  page?: number;
  contextBefore?: string[];
  contextAfter?: string[];
}

export interface SearchFileGroup {
  path: string;
  fileName: string;
  workspaceRoot: string;
  workspaceName: string;
  relativePath: string;
  title: string;
  format: DocumentFormat;
  totalMatches: number;
  hits: SearchHit[];
}

export type SkipReason = 'unreadable' | 'pdf' | 'tooLarge' | 'unsupported' | 'byteLimit' | 'fileLimit';

export interface WorkspaceSearchResponse {
  skippedEntries?: { path: string; reason: SkipReason }[];
  skippedCount?: number;
  partialRoots?: string[];
  partialEpubs?: [string, number, number][];
  offlineRoots?: string[];
  query: string;
  groups: SearchFileGroup[];
  totalHits: number;
  matchedFiles: number;
  searchedFiles: number;
  skippedPdfFiles: number;
  skippedLargeFiles: number;
  skippedUnreadableFiles?: number;
  skippedUnsupportedFiles?: number;
  truncated: boolean;
  truncationReasons?: ('fileLimit' | 'byteLimit' | 'hitLimit')[];
  elapsedMs: number;
}

export type HighlightColor = 'yellow' | 'green' | 'blue' | 'pink';

export interface AnnotationAnchor {
  sectionId?: string | null;
  exact: string;
  prefix: string;
  suffix: string;
  sourceLine: number;
  sectionIndex?: number | null;
  headingId?: string | null;
  headingTitle?: string | null;
}

export interface Annotation {
  id: string;
  anchor: AnnotationAnchor;
  color: HighlightColor;
  note: string;
  createdAt: number;
  updatedAt: number;
}

export interface GlobalAnnotationDocumentGroup {
  docPath: string;
  docTitle: string;
  fileName: string;
  workspaceRoot?: string | null;
  workspaceName?: string | null;
  storageSource: string;
  annotations: Annotation[];
}

export interface GlobalAnnotationsResponse {
  groups: GlobalAnnotationDocumentGroup[];
  totalAnnotations: number;
  totalDocuments: number;
}

export type BacklinkKind = 'relative-link' | 'wikilink';

export interface BacklinkEntry {
  sourcePath: string;
  sourceTitle: string;
  sourceFileName: string;
  workspaceRoot: string;
  workspaceName: string;
  relativePath: string;
  line: number;
  snippet: string;
  linkKind: BacklinkKind;
}

export interface BacklinksResponse {
  targetPath: string;
  items: BacklinkEntry[];
  searchedFiles: number;
  truncated: boolean;
}

export type DictionaryFormat = 'stardict' | 'tsv' | 'json';

export interface DictionaryInfo {
  name: string;
  path: string;
  format: DictionaryFormat;
  entryCount: number;
}

export interface DictionaryEntry {
  word: string;
  phonetic?: string | null;
  definition: string;
}

export interface DictionaryLookupResponse {
  configured: boolean;
  dictionaryName?: string | null;
  query: string;
  entries: DictionaryEntry[];
  suggestions: string[];
}

export interface PdfExtractPagePayload {
  widthPt: number;
  heightPt: number;
  jpegBase64: string;
}

export interface WikilinkPreview {
  targetPath: string;
  title: string;
  fileName: string;
  excerpt: string;
  fragment?: string | null;
  blockId?: string | null;
  format: string;
}

export interface OpenDocumentTab {
  path: string;
  title: string;
  fileName: string;
  format?: DocumentFormat | null;
}
