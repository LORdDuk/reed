export type ThemeMode = 'system' | 'light' | 'sepia' | 'dark';
export type CloseBehavior = 'ask' | 'minimize-to-tray' | 'exit';
export type WorkspaceKind = 'single-file' | 'folder';
export type DocumentFormat = 'markdown' | 'plain-text' | 'epub' | 'pdf';
export type RawHtmlPolicy = 'omit' | 'sanitized';
export type InstallKind = 'nsis' | 'portable' | 'dev';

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
  | { kind: 'svg'; svgHtml: string; title: string };

export type FontFamilyPreset = 'system' | 'serif' | 'sans' | 'kai' | 'mono';
export type ReadingLayout = 'scroll' | 'paged' | 'dual';
export type PaperSize = 'a4' | 'letter';
export type PageOrientation = 'portrait' | 'landscape';
export type PrintTheme = 'light' | 'sepia';

export interface ReaderPreferences {
  fontSize: number;
  lineHeight: number;
  contentWidth: number;
  paragraphSpacing: number;
  fontFamily: FontFamilyPreset;
  customFontFamily: string;
  readingLayout: ReadingLayout;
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
  index: number;
  total: number;
  title: string;
  hasPrev: boolean;
  hasNext: boolean;
}

export interface DocumentStats {
  lines: number;
  words: number;
  chars: number;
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
}

export interface WorkspaceNode {
  name: string;
  path: string;
  isDir: boolean;
  format?: DocumentFormat;
  children: WorkspaceNode[];
}

export interface WorkspaceSnapshot {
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

export interface ReadingPosition {
  scrollTop: number;
  scrollRatio: number;
  activeHeadingId: string | null;
  sectionIndex?: number | null;
  pageOffsetRatio?: number | null;
  updatedAt: number;
}

export interface BootstrapPayload {
  sessionEpoch: number;
  theme: ThemeMode;
  preferences: ReaderPreferences;
  closeBehavior: CloseBehavior;
  rawHtmlPolicy: RawHtmlPolicy;
  autoCheckUpdates: boolean;
  appVersion: string;
  installKind: InstallKind;
  trayAvailable: boolean;
  recentFiles: RecentEntry[];
  workspace: WorkspaceSnapshot | null;
  workspaces: WorkspaceSnapshot[];
  activeDocument: RenderedDocument | null;
  activePosition: ReadingPosition | null;
  samplesAvailable: boolean;
  bootstrapError?: string | null;
  consumedLaunchToken?: number | null;
}

export interface OpenTargetResponse {
  workspace: WorkspaceSnapshot;
  workspaces: WorkspaceSnapshot[];
  document: RenderedDocument | null;
  position: ReadingPosition | null;
  recentFiles: RecentEntry[];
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
}

export interface FileMutationResponse {
  workspace: WorkspaceSnapshot | null;
  workspaces: WorkspaceSnapshot[];
  recentFiles: RecentEntry[];
  activeChanged: boolean;
  document: RenderedDocument | null;
  position: ReadingPosition | null;
  renamedPath?: string | null;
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

export interface WorkspaceSearchResponse {
  query: string;
  groups: SearchFileGroup[];
  totalHits: number;
  matchedFiles: number;
  searchedFiles: number;
  skippedPdfFiles: number;
  skippedLargeFiles: number;
  truncated: boolean;
  elapsedMs: number;
}

export type HighlightColor = 'yellow' | 'green' | 'blue' | 'pink';

export interface AnnotationAnchor {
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
