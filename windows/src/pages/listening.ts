import * as api from '../api';
import type { PageContext, PageHandle, Track } from '../types';
import { formatDuration,
  albumCard,
  confirmDialog,
  emptyBlock,
  h,
  loadingBlock,
  toast,
  trackRow,
} from '../components';

type TabKey = 'history' | 'favorites' | 'updates' | 'subscriptions' | 'bookmarks';
type AlbumTrackRow = Track & { isAlbumRow?: boolean };

const LABELS: Record<TabKey, string> = {
  history: '历史',
  favorites: '收藏',
  updates: '听更新',
  subscriptions: '订阅',
  bookmarks: '书签',
};
const DEFAULT_ORDER: TabKey[] = ['history', 'favorites', 'updates', 'subscriptions', 'bookmarks'];

interface RemoteTabState {
  items: Track[];
  page: number;
  hasMore: boolean;
  loading: boolean;
  error: string | null;
  loaded: boolean;
}

function freshTabState(): RemoteTabState {
  return { items: [], page: 0, hasMore: false, loading: false, error: null, loaded: false };
}

function isAlbumRow(t: Track): boolean {
  return Boolean((t as AlbumTrackRow).isAlbumRow);
}

export function renderListeningPage(ctx: PageContext): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const chipBar = h('div', { style: 'display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:2px 0 16px;' });
  const body = h('div');
  el.append(chipBar, body);

  const stateMap: Record<TabKey, RemoteTabState> = {
    history: freshTabState(),
    favorites: freshTabState(),
    updates: freshTabState(),
    subscriptions: freshTabState(),
    bookmarks: freshTabState(),
  };

  function tabOrder(): TabKey[] {
    const raw = ctx.getState().settings.listeningTabOrder || [];
    const valid = raw.filter((k): k is TabKey => (DEFAULT_ORDER as string[]).includes(k));
    return valid.length ? valid : [...DEFAULT_ORDER];
  }

  let activeTab: TabKey = tabOrder()[0] || 'history';
  let destroyed = false;
  let gen = 0;

  async function loadRemote(key: TabKey, reset: boolean) {
    const st = stateMap[key];
    if (st.loading) return;
    if (reset) {
      st.items = [];
      st.page = 0;
      st.hasMore = false;
      st.error = null;
    }
    st.loading = true;
    if (activeTab === key) renderBody();
    try {
      if (key === 'history') {
        const list = await api.clientApi('history_merged') as Track[];
        if (destroyed) return;
        st.items = Array.isArray(list) ? list : [];
        st.page = 1;
        st.hasMore = false;
        st.error = null;
        st.loaded = true;
        st.loading = false;
        renderBody();
        return;
      }
      let batch: Track[];
      if (key === 'subscriptions') {
        const raw = await api.clientApi('listening_subscriptions', { page: st.page + 1 }) as { albums?: Array<Record<string, unknown>>; list?: Array<Record<string, unknown>> };
        const albums = raw.albums || raw.list || [];
        batch = albums.map((a) => ({
          id: 'album:' + String(a.id ?? a.albumId ?? ''),
          number: '',
          title: String(a.title ?? a.albumTitle ?? '专辑'),
          artist: String(a.artist ?? a.nickname ?? a.anchorName ?? ''),
          album: String(a.title ?? a.albumTitle ?? ''),
          albumKey: String(a.id ?? a.albumId ?? ''),
          duration: 0,
          coverUrl: (a.coverUrl as string | null) ?? null,
          isAlbumRow: true,
        } as AlbumTrackRow));
      } else {
        batch = await api.listeningTabData(key, st.page + 1);
      }
      if (destroyed) return;
      const list = Array.isArray(batch) ? batch : [];
      st.page += 1;
      const seen = new Set(st.items.map((t) => t.id));
      for (const t of list) {
        if (t && t.id && !seen.has(t.id)) {
          seen.add(t.id);
          st.items.push(t);
        }
      }
      st.hasMore = list.length >= 20;
      st.error = null;
      st.loaded = true;
    } catch (e) {
      if (!destroyed) {
        st.error = api.errorMessage(e);
        st.loaded = true;
      }
    } finally {
      st.loading = false;
    }
    if (!destroyed) renderBody();
  }

  function selectTab(key: TabKey) {
    if (activeTab === key) return;
    activeTab = key;
    gen++;
    renderChips();
    renderBody();
    if (!stateMap[key].loaded && !stateMap[key].loading) {
      void loadRemote(key, true);
    }
  }

  function renderChips() {
    chipBar.replaceChildren(
      ...tabOrder().map((k) => {
        const sel = k === activeTab;
        return h(
          'button',
          {
            type: 'button',
            class: sel ? 'chip selected' : 'chip',
            style: 'cursor:pointer;',
            onclick: () => selectTab(k),
          },
          LABELS[k],
        );
      }),
    );
  }

  function renderHistoryOrTrackList(list: Track[], showClear: boolean): Node[] {
    const nodes: Node[] = [];
    const bar = h('div', { style: 'display:flex;align-items:center;justify-content:space-between;margin-bottom:10px;' },
      h('span', { style: 'font-size:14px;font-weight:600;color:var(--text);', text: `${LABELS[activeTab]} · ${list.length} 条` }),
      showClear
        ? h('div', { style: 'display:flex;gap:8px;align-items:center' },
            h('button', {
              type: 'button',
              class: 'btn btn-tonal',
              style: 'font-size:13px;padding:7px 14px;min-height:34px;',
              onclick: () => void loadRemote('history', true),
            }, '刷新'),
            h('button', {
              type: 'button',
              class: 'btn btn-secondary',
              style: 'font-size:13px;padding:7px 14px;min-height:34px;color:#d32f2f;',
              onclick: () => {
                void confirmDialog('清空历史', '确定清空本机显示的历史记录吗？').then((ok) => {
                  if (!ok) return;
                  void api.clearLocalHistory().then(async () => {
                    toast('历史记录已清空');
                    await loadRemote('history', true);
                  }).catch((e) => toast(api.errorMessage(e)));
                });
              },
            }, '清空历史'),
          )
        : null,
    );
    nodes.push(bar);

    const card = h('div', { class: 'card', style: 'padding:6px 4px;border-radius:14px;background:var(--card);' });
    const playingId = ctx.getState().playing?.id;
    list.forEach((t, i) => {
      card.append(
        trackRow(t, {
          index: i,
          playing: playingId === t.id,
          showDownload: true,
          onPlay: () => {
            const resumeMs = Number((t as Track & { positionMs?: number }).positionMs || 0);
            if (ctx.playInAlbum && t.albumKey) {
              void ctx.playInAlbum(t, resumeMs).catch((e) => toast(api.errorMessage(e)));
            } else {
              void ctx.playTracks(list, i, resumeMs).catch((e) => toast(api.errorMessage(e)));
            }
          },
          onDownload: () => void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((e) => toast(api.errorMessage(e))),
          extra: showClear && Number((t as Track & { positionMs?: number }).positionMs || 0) > 0
            ? h('span', {
                class: 'badge',
                style: 'font-size:12px;padding:3px 8px;border-radius:8px;background:var(--primary-soft);color:var(--primary);white-space:nowrap',
                text: '已听 ' + formatDuration(Math.round(Number((t as Track & { positionMs?: number }).positionMs) / 1000)),
              })
            : undefined,
        }),
      );
    });
    nodes.push(card);
    return nodes;
  }

  function renderSubscriptions(list: Track[]): Node[] {
    const albumItems = list.filter(isAlbumRow);
    const trackItems = list.filter((t) => !isAlbumRow(t));
    const nodes: Node[] = [
      h('div', { style: 'font-size:14px;font-weight:600;color:var(--text);margin-bottom:12px;', text: `我的订阅 · ${albumItems.length} 个专辑` }),
    ];
    if (albumItems.length) {
      nodes.push(
        h(
          'div',
          {
            class: 'desktop-grid',
            style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(168px,1fr));gap:18px 16px;',
          },
          ...albumItems.map((t) =>
            albumCard(
              { id: t.albumKey || t.id, title: t.title, artist: t.artist, coverUrl: t.coverUrl, total: 0 },
              () => ctx.navigate({ name: 'album', albumId: t.albumKey, title: t.title, coverUrl: t.coverUrl ?? undefined }),
            ),
          ),
        ),
      );
    }
    if (trackItems.length) {
      nodes.push(h('div', { class: 'card', style: 'padding:6px 4px;border-radius:14px;background:var(--card);margin-top:12px;' }));
      const wrap = nodes[nodes.length - 1] as HTMLElement;
      trackItems.forEach((t, i) => {
        wrap.append(
          trackRow(t, {
            index: i,
            playing: ctx.getState().playing?.id === t.id,
            showDownload: true,
            onPlay: () => void ctx.playTracks(trackItems, i).catch((e) => toast(api.errorMessage(e))),
            onDownload: () => void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((e) => toast(api.errorMessage(e))),
          }),
        );
      });
    }
    return nodes;
  }

  function renderFooter(st: RemoteTabState): HTMLElement | null {
    if (st.error) {
      return h('div', { style: 'display:flex;align-items:center;gap:12px;padding:14px 0 24px;' },
        h('div', { style: 'font-size:12px;color:#d32f2f;', text: st.error }),
        h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadRemote(activeTab, false) }, '重试'),
      );
    }
    if (st.hasMore) {
      return h('div', { style: 'display:flex;justify-content:center;padding:16px 0 28px;' },
        h('button', { type: 'button', class: 'btn btn-tonal', disabled: st.loading, onclick: st.loading ? undefined : () => void loadRemote(activeTab, false) }, st.loading ? '加载中…' : '加载更多'),
      );
    }
    return null;
  }

  function renderBody() {
    if (destroyed) return;
    const st = stateMap[activeTab];
    if (st.error && !st.items.length) {
      body.replaceChildren(
        h('div', { class: 'card', style: 'padding:24px;margin-top:4px;border-radius:16px;background:var(--card);display:flex;flex-direction:column;gap:12px;align-items:flex-start;max-width:560px;' },
          h('div', { style: 'font-size:16px;font-weight:600;color:var(--text);', text: `${LABELS[activeTab]}暂时无法加载` }),
          h('div', { style: 'font-size:13px;color:#d32f2f;word-break:break-word;', text: st.error }),
          h('div', { style: 'font-size:13px;color:var(--muted);', text: '订阅与云端内容需要登录喜马拉雅账号后同步显示，请先登录或导入有效 Cookie。' }),
          h('div', { style: 'display:flex;gap:10px;margin-top:6px;' },
            h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadRemote(activeTab, true) }, '重试'),
            h('button', {
              type: 'button',
              class: 'btn btn-primary',
              onclick: () => ctx.navigate({ name: 'tab', tab: 'settings' }),
            }, '去设置登录'),
          ),
        ),
      );
      return;
    }

    if (st.loading && !st.items.length) {
      body.replaceChildren(loadingBlock('加载中…'));
      return;
    }
    if (!st.items.length) {
      body.replaceChildren(emptyBlock(activeTab === 'history' ? '暂无历史播放记录（登录后会同步云端收听记录）' : `暂无${LABELS[activeTab]}内容`));
      return;
    }
    const contentNodes = activeTab === 'subscriptions' ? renderSubscriptions(st.items) : renderHistoryOrTrackList(st.items, activeTab === 'history');
    const footer = renderFooter(st);
    if (footer) contentNodes.push(footer);
    body.replaceChildren(...contentNodes);
  }

  renderChips();
  renderBody();
  void loadRemote(activeTab, true);

  const historyTimer = window.setInterval(() => {
    if (!destroyed && activeTab === 'history' && !stateMap.history.loading) {
      void loadRemote('history', false);
    }
  }, 20_000);

  return {
    el,
    destroy() {
      destroyed = true;
      gen++;
      window.clearInterval(historyTimer);
    },
  };
}
