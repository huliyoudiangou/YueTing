export interface Track {
  id: string; // "xmly:<number>"
  number: string;
  title: string;
  artist: string;
  album: string;
  albumKey: string;
  duration: number;
  orderNo?: number | null;
  episode?: number | null;
  isPaid?: boolean | null;
  isAuthorized?: boolean | null;
  coverUrl?: string | null;
  intro?: string;
}

export interface Album {
  id: string;
  title: string;
  artist: string;
  intro: string;
  coverUrl?: string | null;
  total: number;
}

export interface AlbumPage {
  album: Album;
  tracks: Track[];
  page: number;
  pageSize: number;
  total: number;
}

export interface SearchPage {
  tracks: Track[];
  albums: Album[];
  page: number;
  pageSize: number;
  total: number;
  kind: string;
}

export interface CommentItem {
  id: string;
  uid: string;
  nickname: string;
  avatarUrl?: string | null;
  content: string;
  createdAt: string;
  likes: number;
  replyCount: number;
  replies: CommentItem[];
}

export interface CommentPage {
  comments: CommentItem[];
  page: number;
  totalPages: number;
  total: number;
}

export interface AccountSummary {
  identity: string;
  uid: string;
  nickname: string;
  avatar?: string | null;
  isActive: boolean;
  isPrimary: boolean;
  remainingSeconds: number | null;
  debtSeconds: number;
  pending: boolean;
  uncertain: boolean;
  autoClaim: boolean;
}

export interface AppSettings {
  themeMode: string; // system | light | dark
  seedColor: number;
  quality: string; // auto | m4a_128 | m4a_64 | mp3_64 | mp3_32
  speed: number;
  volume: number;
  effect: string;
  effectStrength: number;
  skipTrim: boolean;
  skipMode: string; // smart | manual
  introSeconds: number;
  outroSeconds: number;
  danmaku: boolean;
  playMode: string; // list | repeat | single
  autoClaim: boolean;
  pauseDownloadWithPlayback: boolean;
  continueDownloadAfterSleep: boolean;
  historySync: boolean;
  listeningTabOrder: string[]; // history, favorites, updates, subscriptions, bookmarks
}

export interface DownloadOptionsDto {
  albumFolder: boolean;
  nameTemplate: string;
  parallelism: number;
  format: string; // original | mp3
  mp3Bitrate: number;
  embedTags: boolean;
  embedCover: boolean;
  downloadCover: boolean;
  absMetadata: boolean;
  folderPath: string; // chosen custom dir (empty = defaultDir)
  defaultDir: string; // resolved default dir path for display
}

export interface DownloadTask {
  track: Track;
  path: string;
  requestQuality?: string | null;
  quality?: string;
  received: number;
  total: number;
  state: 'QUEUED' | 'RUNNING' | 'PAUSED' | 'DONE' | 'FAILED';
  error?: string | null;
}

export interface PlayStart {
  track: Track;
  url: string;
  isLocal: boolean;
  startPositionMs: number;
  label: string;
}

export interface UiState {
  accounts: AccountSummary[];
  activeAccountId: string | null;
  primaryAccountId: string | null;
  activeIdentity: string;
  quotaRemaining: number | null;
  quotaNewDevice: boolean;
  settings: AppSettings;
  downloadOptions: DownloadOptionsDto;
  downloads: DownloadTask[];
  downloadsTotalBytes: number;
  history: Track[];
  playing: Track | null;
  resumePositionMs: number;
  queue: Track[];
  queueIndex: number;
  queueAllTotal: number;
  queueLoadedRange: [number, number] | null;
  isPlaying: boolean;
  isBuffering: boolean;
  speed: number;
  volume: number;
  sleepAtMillis: number | null;
  sleepAtTrackEnd: boolean;
  message: string | null;
  appVersion: string;
  forcePauseSeq?: number;
}

export type NavTarget =
  | { name: 'tab'; tab: 'home' | 'listening' | 'downloads' | 'settings' }
  | { name: 'album'; albumId: string; title?: string; coverUrl?: string }
  | { name: 'search'; keyword?: string }
  | { name: 'user'; uid: string; nickname?: string };

export interface PageHandle {
  el: HTMLElement;
  destroy?(): void;
}

export interface PageContext {
  getState(): UiState;
  refresh(): Promise<void>;
  navigate(target: NavTarget): void;
  back(): void;
  playTracks(tracks: Track[], index: number, resumePositionMs?: number): Promise<void>;
  playSingle(track: Track): Promise<void>;
  playInAlbum?(track: Track, resumePositionMs?: number): Promise<void>;
  downloadTracks(tracks: Track[], quality?: string): Promise<void>;
  downloadAlbum(albumId: string, from?: number, to?: number): Promise<void>;
  togglePlay(): Promise<void>;
  openPlayer(): void;
  toast(message: string): void;
}
