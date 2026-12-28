import { invoke } from '@tauri-apps/api/core';
import type {
  AlbumPage,
  CommentPage,
  DownloadOptionsDto,
  PlayStart,
  SearchPage,
  Track,
  UiState,
} from './types';

export interface ApiError {
  code: string;
  message: string;
  retryAfter?: number;
  definitive?: boolean;
}

export function errorMessage(err: unknown): string {
  if (!err) return '操作失败';
  if (typeof err === 'string') return err;
  const e = err as ApiError;
  return e.message || String(err);
}

export async function getState(): Promise<UiState> {
  return invoke<UiState>('get_state');
}

export async function reportPlayback(input: {
  playing: boolean;
  buffering: boolean;
  positionMs: number;
  trackId: string;
  track: Track | null;
}): Promise<void> {
  await invoke('report_playback', { input });
}

// Playback control — resolves URL + checks/prepays listening time in Rust, returns source for AudioEngine.
export async function playQueue(tracks: Track[], index: number, resumePositionMs = 0): Promise<PlayStart | null> {
  return invoke<PlayStart | null>('play_queue', { tracks, index, resumePositionMs });
}

export async function playInAlbumApi(track: Track, resumePositionMs = 0): Promise<PlayStart | null> {
  return invoke<PlayStart | null>('play_in_album', { track, resumePositionMs });
}

export async function onTrackEnded(): Promise<PlayStart | null> {
  return invoke<PlayStart | null>('on_track_ended');
}

export async function stepQueue(delta: number): Promise<PlayStart | null> {
  return invoke<PlayStart | null>('step_queue', { delta });
}

export async function playNext(): Promise<PlayStart | null> {
  return stepQueue(1);
}

export async function playPrev(): Promise<PlayStart | null> {
  return stepQueue(-1);
}

export async function loadMoreQueue(from?: number, to?: number): Promise<void> {
  await invoke('load_more_queue', { from: from ?? null, to: to ?? null });
}

export async function setSpeed(speed: number): Promise<void> {
  await invoke('set_speed', { speed });
}

export async function setVolume(volume: number): Promise<void> {
  await invoke('set_volume', { volume });
}

export async function setEffect(mode: string, strength: number): Promise<void> {
  await invoke('set_effect', { mode, strength });
}

export async function setQuality(quality: string): Promise<void> {
  await invoke('set_quality', { quality });
}

export async function setPlayMode(playMode: string): Promise<void> {
  await invoke('set_play_mode', { playMode });
}

export async function sleepTimer(options: { minutes?: number | null; trackEnd?: boolean }): Promise<void> {
  await invoke('sleep_timer', { minutes: options.minutes ?? null, trackEnd: options.trackEnd ?? false });
}

export async function setSkipTrim(enabled: boolean, mode: string, introSeconds: number, outroSeconds: number): Promise<void> {
  await invoke('set_skip_trim', { enabled, mode, introSeconds, outroSeconds });
}

export async function setDanmaku(enabled: boolean): Promise<void> {
  await invoke('set_danmaku', { enabled });
}

// Downloads
export async function downloadTracks(tracks: Track[], quality?: string): Promise<void> {
  await invoke('download_tracks', { tracks, quality: quality ?? null });
}

export async function downloadAlbum(albumId: string, from?: number | null, to?: number | null): Promise<void> {
  await invoke('download_album', { albumId, from: from ?? null, to: to ?? null });
}

export async function pauseDownloads(ids: string[]): Promise<void> {
  await invoke('pause_downloads', { ids });
}

export async function resumeDownloads(ids: string[]): Promise<void> {
  await invoke('resume_downloads', { ids });
}

export async function removeDownloads(ids: string[]): Promise<void> {
  await invoke('remove_downloads', { ids });
}

export async function clearFinishedDownloads(): Promise<void> {
  await invoke('clear_finished_downloads');
}

export async function setDownloadOptions(options: DownloadOptionsDto): Promise<void> {
  const { folderPath: _f, defaultDir: _d, ...rest } = options;
  await invoke('set_download_options', { options: rest });
}

export async function pickDownloadFolder(): Promise<string | null> {
  return invoke<string | null>('pick_download_folder');
}

export async function revealDownloadFolder(path?: string): Promise<void> {
  await invoke('reveal_download_folder', { path: path ?? null });
}

export async function setAutoDownloadAlbum(albumId: string, enabled: boolean): Promise<void> {
  await invoke('set_auto_download_album', { albumId, enabled });
}

export async function getAutoDownloadAlbums(): Promise<string[]> {
  return invoke<string[]>('get_auto_download_albums');
}

// Accounts, credentials & login
export async function importCookie(cookieText: string): Promise<UiState> {
  return invoke<UiState>('import_cookie', { cookieText });
}

export async function signOutAccount(identity?: string): Promise<void> {
  await invoke('sign_out_account', { identity: identity ?? null });
}

export async function switchAccount(identity: string): Promise<void> {
  await invoke('switch_account', { identity });
}

export async function setPrimaryAccount(identity: string): Promise<void> {
  await invoke('set_primary_account', { identity });
}

export async function renameAccount(identity: string, nickname: string): Promise<void> {
  await invoke('rename_account', { identity, nickname });
}

export async function removeAccount(identity: string): Promise<void> {
  await invoke('remove_account', { identity });
}

export async function syncProfile(): Promise<void> {
  await invoke('sync_profile');
}

export async function queryQuota(): Promise<number> {
  return invoke<number>('query_quota');
}

export async function claimRewardOnce(): Promise<string> {
  return invoke<string>('claim_reward_once');
}

export async function setAutoClaim(enabled: boolean): Promise<void> {
  await invoke('set_auto_claim', { enabled });
}

export async function resumeRewards(): Promise<string> {
  return invoke<string>('resume_rewards');
}

export async function quotaDiagnostics(): Promise<string> {
  return invoke<string>('quota_diagnostics');
}

export async function runGeetest(captchaId?: string): Promise<Record<string, string>> {
  return invoke<Record<string, string>>('run_geetest', { captchaId: captchaId ?? null });
}

export async function sendSms(mobile: string, geetest: Record<string, string>): Promise<string> {
  return clientApi<string>('send_sms', { mobile, geetest });
}

export async function verifySms(challengeId: string, code: string): Promise<UiState> {
  return invoke<UiState>('verify_sms', { challengeId, code });
}

// Generic catalogue / social / experience calls via client_api dispatch.
export async function clientApi<T = unknown>(action: string, params: Record<string, unknown> = {}): Promise<T> {
  return invoke<T>('client_api', { action, params });
}

export async function homeChannels(): Promise<{ order: number[]; hidden: number[] }> {
  return clientApi('home_channels');
}

export async function setHomeChannels(order: number[], hidden: number[]): Promise<void> {
  await clientApi('set_home_channels', { order, hidden });
}

export async function homeRecommend(page: number): Promise<unknown> {
  return clientApi('home_recommend', { page });
}

export async function homeCategories(): Promise<unknown> {
  return clientApi('home_categories');
}

export async function homeRank(page: number, rankId?: number): Promise<unknown> {
  return clientApi('home_rank', { page, rankId: rankId ?? null });
}

export async function categoryAlbums(categoryId: number, page: number, sort?: string): Promise<unknown> {
  return clientApi('category_albums', { categoryId, page, sort: sort ?? '' });
}

export async function search(keyword: string, page: number, kind = 'all'): Promise<SearchPage> {
  return clientApi<SearchPage>('search', { keyword, page, kind });
}

export async function albumPage(albumId: string, page = 1, pageSize = 200, ascending = true): Promise<AlbumPage> {
  return clientApi<AlbumPage>('album_page', { albumId, page, pageSize, ascending });
}

export async function albumDetail(albumId: string): Promise<unknown> {
  return clientApi('album_detail', { albumId });
}

export async function albumIntro(albumId: string): Promise<string> {
  const r = await clientApi<{ intro?: string } | unknown>('album_detail', { albumId });
  if (r && typeof r === 'object' && 'intro' in (r as Record<string, unknown>)) {
    return String((r as Record<string, unknown>).intro ?? '');
  }
  return '';
}

export async function trackDetail(trackId: string): Promise<Track | null> {
  return clientApi<Track | null>('track_detail', { trackId });
}

export async function trackComments(trackId: string, page = 1): Promise<CommentPage> {
  return clientApi<CommentPage>('track_comments', { trackId, page });
}

export async function danmaku(trackId: string): Promise<unknown> {
  return clientApi('danmaku', { trackId });
}

export async function subscribeAlbum(albumId: string, subscribe: boolean): Promise<unknown> {
  return clientApi('subscribe_album', { albumId, subscribe });
}

export async function isSubscribed(albumId: string): Promise<boolean> {
  return clientApi<boolean>('is_subscribed', { albumId });
}

export async function toggleLikeTrack(trackId: string, like: boolean): Promise<void> {
  await clientApi('toggle_like_track', { trackId, like });
}

export async function isLikedTrack(trackId: string): Promise<boolean> {
  return clientApi<boolean>('is_liked_track', { trackId });
}

export async function addBookmark(trackId: string): Promise<void> {
  await clientApi('add_bookmark', { trackId });
}

export async function listeningTabData(tab: string, page = 1): Promise<Track[]> {
  return clientApi<Track[]>('listening_tab_data', { tab, page });
}

export async function setListeningTabOrder(order: string[]): Promise<void> {
  await clientApi('set_listening_tab_order', { order });
}

export async function cloudHistory(page = 1): Promise<unknown> {
  return clientApi('cloud_history', { page });
}

export async function deleteCloudHistory(trackIds: string[]): Promise<void> {
  await clientApi('delete_cloud_history', { trackIds });
}

export async function clearLocalHistory(): Promise<void> {
  await clientApi('clear_local_history');
}

export async function userProfile(uid: string): Promise<unknown> {
  return clientApi('user_profile', { uid });
}

export async function userTracks(uid: string, page = 1): Promise<Track[]> {
  return clientApi<Track[]>('user_tracks', { uid, page });
}

export async function userAlbums(uid: string, page = 1): Promise<unknown> {
  return clientApi('user_albums', { uid, page });
}

export async function userSubscriptions(uid: string, page = 1): Promise<unknown> {
  return clientApi('user_subscriptions', { uid, page });
}

// Settings & system
export async function setThemeMode(themeMode: string): Promise<void> {
  await invoke('set_theme_mode', { themeMode });
}

export async function setSeedColor(seedColor: number): Promise<void> {
  await invoke('set_seed_color', { seedColor });
}

export async function setHistorySync(enabled: boolean): Promise<void> {
  await invoke('set_history_sync', { enabled });
}

export async function setPauseDownloadWithPlayback(enabled: boolean): Promise<void> {
  await invoke('set_pause_download_with_playback', { enabled });
}

export async function setContinueDownloadAfterSleep(enabled: boolean): Promise<void> {
  await invoke('set_continue_download_after_sleep', { enabled });
}

export async function setPlayVolume(volume: number): Promise<void> {
  return setVolume(volume);
}

export async function getLogs(): Promise<string[]> {
  return invoke<string[]>('get_logs');
}

export async function clearLogs(): Promise<void> {
  await invoke('clear_logs');
}

export async function exportLogs(): Promise<string> {
  return invoke<string>('export_logs');
}

export async function exportBackup(): Promise<string> {
  return invoke<string>('export_backup');
}

export async function importBackup(): Promise<string> {
  return invoke<string>('import_backup');
}

export async function clearAudioCache(): Promise<number> {
  return invoke<number>('clear_audio_cache');
}

export async function clearDanmakuCache(): Promise<void> {
  await clientApi('clear_danmaku_cache');
}
