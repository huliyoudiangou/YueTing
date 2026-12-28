import * as api from '../api';
import type { Album, PageContext, PageHandle, Track } from '../types';
import {
  albumCard,
  emptyBlock,
  h,
  icon,
  loadingBlock,
  normalizeAlbums,
  toast,
  trackRow,
} from '../components';

type UserTab = 'tracks' | 'albums' | 'subs';

function asObj(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function pickStr(obj: Record<string, unknown>, keys: string[]): string {
  for (const k of keys) {
    const v = obj[k];
    if (typeof v === 'string' && v.trim()) return v.trim();
    if (typeof v === 'number' && Number.isFinite(v)) return String(v);
  }
  return '';
}

function pickNum(obj: Record<string, unknown>, keys: string[]): number | null {
  for (const k of keys) {
    const v = obj[k];
    const n = typeof v === 'string' ? Number(v) : typeof v === 'number' ? v : NaN;
    if (Number.isFinite(n)) return n;
  }
  return null;
}

function fullUrl(u: string): string {
  if (!u) return '';
  if (u.startsWith('//')) return `https:${u}`;
  return u;
}

function extractAlbums(raw: unknown): Album[] {
  const direct = normalizeAlbums(raw);
  if (direct.length) return direct;
  const o = asObj(raw);
  if (!o) return [];
  for (const k of ['albums', 'list', 'content', 'data', 'items', 'records', 'results']) {
    const v = o[k];
    if (Array.isArray(v)) {
      const n = normalizeAlbums(v);
      if (n.length) return n;
    }
  }
  return [];
}

export function renderUserPage(ctx: PageContext, uid: string): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const topBar = h(
    'div',
    { style: 'display:flex;align-items:center;gap:8px;margin-bottom:14px;' },
    h('button', { type: 'button', class: 'btn btn-secondary', style: 'font-size:13px;padding:7px 14px;min-height:34px;display:flex;align-items:center;gap:4px;', onclick: () => ctx.back() }, icon('chevronLeft', 18), '返回'),
    h('div', { style: 'font-size:17px;font-weight:700;color:var(--text);margin-left:4px;', text: '主播主页' }),
  );
  const profileWrap = h('div');
  const chipsWrap = h('div', { style: 'display:flex;gap:8px;padding:4px 0 14px;' });
  const body = h('div');
  el.append(topBar, profileWrap, chipsWrap, body);

  let destroyed = false;
  let tab: UserTab = 'tracks';
  let profileRaw: unknown = null;
  let profileLoading = true;
  let profileError: string | null = null;

  const cache: Record<UserTab, { tracks: Track[]; albums: Album[]; page: number; hasMore: boolean; loading: boolean; error: string | null; loaded: boolean }> = {
    tracks: { tracks: [], albums: [], page: 0, hasMore: false, loading: false, error: null, loaded: false },
    albums: { tracks: [], albums: [], page: 0, hasMore: false, loading: false, error: null, loaded: false },
    subs: { tracks: [], albums: [], page: 0, hasMore: false, loading: false, error: null, loaded: false },
  };

  async function loadProfile() {
    profileLoading = true;
    profileError = null;
    renderProfile();
    try {
      profileRaw = await api.userProfile(uid);
    } catch (e) {
      profileError = api.errorMessage(e);
    } finally {
      profileLoading = false;
    }
    if (!destroyed) renderProfile();
  }

  function statPill(label: string, val: number): HTMLElement {
    return h('span', { style: 'font-size:13px;color:var(--muted);padding:3px 10px;border-radius:999px;background:var(--card-2);', text: `${label} ${val}` });
  }

  function renderProfile() {
    if (destroyed) return;
    if (profileLoading && !profileRaw) {
      profileWrap.replaceChildren(loadingBlock('加载主播信息…'));
      return;
    }
    if (profileError && !profileRaw) {
      profileWrap.replaceChildren(
        h('div', { class: 'card', style: 'padding:16px;border-radius:14px;background:var(--card);margin-bottom:14px;display:flex;align-items:center;gap:14px;' },
          h('div', { style: 'font-size:13px;color:#d32f2f;', text: profileError }),
          h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadProfile() }, '重试'),
        ),
      );
      return;
    }

    const o = asObj(profileRaw) || {};
    const inner = asObj(o.user) || asObj(o.userInfo) || asObj(o.profile) || asObj(o.data) || o;
    const nickname = pickStr(inner, ['nickname', 'nickName', 'name']) || '主播用户';
    const avatar = fullUrl(pickStr(inner, ['avatarUrl', 'avatar', 'avatarImg', 'logoPic', 'coverPath', 'imgUrl']));
    const intro = pickStr(inner, ['intro', 'signature', 'personalSignature', 'desc', 'description']).replace(/<[^>]+>/g, '');
    const tracksCount = pickNum(inner, ['tracksCount', 'trackCount', 'soundCount', 'tracks', 'totalTracks']);
    const albumCount = pickNum(inner, ['albumCount', 'albumsCount', 'albums']);
    const fansCount = pickNum(inner, ['fansCount', 'fans', 'followers', 'followerCount']);

    const statsNodes: Node[] = [];
    if (tracksCount !== null) statsNodes.push(statPill('声音', tracksCount));
    if (albumCount !== null) statsNodes.push(statPill('专辑', albumCount));
    if (fansCount !== null) statsNodes.push(statPill('粉丝', fansCount));

    profileWrap.replaceChildren(
      h(
        'div',
        { class: 'card', style: 'display:flex;gap:18px;padding:20px 22px;border-radius:16px;background:var(--card);margin-bottom:14px;align-items:center;' },
        avatar
          ? h('img', { src: avatar, style: 'width:64px;height:64px;border-radius:50%;object-fit:cover;flex-shrink:0;background:var(--primary-soft);' })
          : h('div', { style: 'width:64px;height:64px;border-radius:50%;flex-shrink:0;display:flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary);font-size:24px;font-weight:700;', text: nickname.slice(0, 1) }),
        h(
          'div',
          { style: 'flex:1;min-width:0;display:flex;flex-direction:column;gap:7px;' },
          h('div', { style: 'display:flex;align-items:center;gap:14px;flex-wrap:wrap;' },
            h('div', { style: 'font-size:20px;font-weight:700;color:var(--text);', text: nickname }),
            ...statsNodes,
          ),
          intro ? h('div', { style: 'font-size:13px;color:var(--muted);line-height:1.55;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;', text: intro }) : null,
        ),
      ),
    );
  }

  async function loadTab(key: UserTab, reset: boolean) {
    const st = cache[key];
    if (st.loading) return;
    if (reset) {
      st.tracks = [];
      st.albums = [];
      st.page = 0;
      st.hasMore = false;
      st.error = null;
    }
    st.loading = true;
    renderBody();
    try {
      const nextPage = st.page + 1;
      if (key === 'tracks') {
        const batch = await api.userTracks(uid, nextPage);
        const list = Array.isArray(batch) ? batch : [];
        st.page = nextPage;
        const seen = new Set(st.tracks.map((t) => t.id));
        for (const t of list) {
          if (t && t.id && !seen.has(t.id)) {
            seen.add(t.id);
            st.tracks.push(t);
          }
        }
        st.hasMore = list.length >= 20;
      } else {
        const raw = key === 'albums' ? await api.userAlbums(uid, nextPage) : await api.userSubscriptions(uid, nextPage);
        const batch = extractAlbums(raw);
        st.page = nextPage;
        const seen = new Set(st.albums.map((a) => a.id));
        let added = 0;
        for (const a of batch) {
          if (!seen.has(a.id)) {
            seen.add(a.id);
            st.albums.push(a);
            added++;
          }
        }
        st.hasMore = batch.length > 0 && (added > 0 || st.albums.length === batch.length);
        if (added === 0) {
          st.hasMore = false;
          if (st.page > 1) toast('没有更多了');
        }
      }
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

  function renderChips() {
    const tabs: { key: UserTab; label: string }[] = [
      { key: 'tracks', label: 'TA 的声音' },
      { key: 'albums', label: 'TA 的专辑' },
      { key: 'subs', label: 'TA 的订阅' },
    ];
    chipsWrap.replaceChildren(
      ...tabs.map((t) => {
        const sel = t.key === tab;
        return h(
          'button',
          {
            type: 'button',
            class: sel ? 'chip selected' : 'chip',
            style: 'cursor:pointer;padding:8px 18px;font-size:13.5px;',
            onclick: () => {
              if (tab !== t.key) {
                tab = t.key;
                renderChips();
                renderBody();
                if (!cache[tab].loaded && !cache[tab].loading) void loadTab(tab, true);
              }
            },
          },
          t.label,
        );
      }),
    );
  }

  function renderBody() {
    if (destroyed) return;
    const st = cache[tab];
    if (st.error && !st.tracks.length && !st.albums.length) {
      body.replaceChildren(
        h('div', { class: 'card', style: 'padding:20px;border-radius:14px;background:var(--card);display:flex;flex-direction:column;gap:12px;align-items:flex-start;max-width:560px;' },
          h('div', { style: 'font-size:13px;color:#d32f2f;word-break:break-word;', text: st.error }),
          h('div', { style: 'display:flex;gap:8px;' },
            h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadTab(tab, true) }, '重试'),
            h('button', { type: 'button', class: 'btn btn-secondary', onclick: () => ctx.navigate({ name: 'tab', tab: 'settings' }) }, '去设置导入 Cookie'),
          ),
        ),
      );
      return;
    }
    if (st.loading && !st.tracks.length && !st.albums.length) {
      body.replaceChildren(loadingBlock('加载中…'));
      return;
    }

    const nodes: Node[] = [];
    if (tab === 'tracks') {
      if (!st.tracks.length) {
        body.replaceChildren(emptyBlock('TA 暂未发布声音'));
        return;
      }
      const card = h('div', { class: 'card', style: 'padding:6px 4px;border-radius:14px;background:var(--card);' });
      const playingId = ctx.getState().playing?.id;
      st.tracks.forEach((t, i) => {
        card.append(
          trackRow(t, {
            index: i,
            playing: playingId === t.id,
            showDownload: true,
            onPlay: () => void ctx.playTracks(st.tracks, i).catch((e) => toast(api.errorMessage(e))),
            onDownload: () => void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((e) => toast(api.errorMessage(e))),
          }),
        );
      });
      nodes.push(card);
    } else {
      if (!st.albums.length) {
        body.replaceChildren(emptyBlock(tab === 'albums' ? 'TA 暂未创建专辑' : 'TA 暂未订阅专辑'));
        return;
      }
      nodes.push(
        h('div', {
          class: 'desktop-grid',
          style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(168px,1fr));gap:18px 16px;',
        },
          ...st.albums.map((a) =>
            albumCard(a, () => ctx.navigate({ name: 'album', albumId: a.id, title: a.title, coverUrl: a.coverUrl || undefined })),
          ),
        ),
      );
    }

    if (st.error) {
      nodes.push(
        h('div', { style: 'display:flex;align-items:center;gap:12px;padding:14px 0 20px;' },
          h('div', { style: 'font-size:12px;color:#d32f2f;', text: st.error }),
          h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadTab(tab, false) }, '重试'),
        ),
      );
    } else if (st.hasMore) {
      nodes.push(
        h('div', { style: 'display:flex;justify-content:center;padding:16px 0 28px;' },
          h('button', { type: 'button', class: 'btn btn-tonal', disabled: st.loading, onclick: st.loading ? undefined : () => void loadTab(tab, false) }, st.loading ? '加载中…' : '加载更多'),
        ),
      );
    } else {
      nodes.push(h('div', { style: 'text-align:center;font-size:12px;color:var(--muted);padding:16px 0 24px;', text: '没有更多了' }));
    }
    body.replaceChildren(...nodes);
  }

  renderProfile();
  renderChips();
  renderBody();
  void loadProfile();
  void loadTab('tracks', true);

  return {
    el,
    destroy() {
      destroyed = true;
    },
  };
}
