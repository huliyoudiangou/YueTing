import * as api from '../api';
import type { Album, PageContext, PageHandle, SearchPage, Track } from '../types';
import {
  albumCard,
  coverImg,
  emptyBlock,
  h,
  icon,
  loadingBlock,
  normalizeAlbums,
  normalizeTracks,
  toast,
  trackRow,
} from '../components';

type DiscoverTab = 'recommend' | 'category' | 'rank';
type SearchKind = 'all' | 'album' | 'track';
interface CategoryItem {
  id: number;
  title: string;
}
interface FeedSection {
  title: string;
  albums: Album[];
  tracks: Track[];
}
interface RankItem {
  title: string;
  subtitle: string;
  coverUrl?: string | null;
  albumId?: string;
  track?: Track;
}
interface RankBoard {
  title: string;
  items: RankItem[];
}

function asObj(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function pickArray(obj: Record<string, unknown> | null, keys: string[]): unknown[] | null {
  if (!obj) return null;
  for (const k of keys) {
    const v = obj[k];
    if (Array.isArray(v)) return v;
    if (v && typeof v === 'object') {
      const nested = pickArray(v as Record<string, unknown>, ['list', 'items', 'data', 'content', 'albums', 'tracks', 'records']);
      if (nested) return nested;
    }
  }
  return null;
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

function extractAlbums(raw: unknown): Album[] {
  const direct = normalizeAlbums(raw);
  if (direct.length) return direct;
  const arr = pickArray(asObj(raw), ['albums', 'list', 'content', 'data', 'items', 'records', 'results']);
  if (arr) {
    const n = normalizeAlbums(arr);
    if (n.length) return n;
  }
  if (Array.isArray(raw)) {
    const mapped: Album[] = [];
    for (const item of raw) {
      const o = asObj(item);
      if (!o) continue;
      const id = pickStr(o, ['id', 'albumId', 'album_id']);
      const title = pickStr(o, ['title', 'albumTitle', 'name']);
      if (id && title) {
        mapped.push({
          id,
          title,
          artist: pickStr(o, ['artist', 'anchorName', 'nickname', 'authorName', 'artistName']),
          intro: pickStr(o, ['intro', 'description', 'shortIntro']),
          coverUrl: pickStr(o, ['coverUrl', 'cover', 'coverImageUrl', 'coverPath']) || null,
          total: pickNum(o, ['total', 'tracksCount', 'trackCount', 'tracks', 'albumTracksCount']) ?? 0,
        });
      }
    }
    return mapped;
  }
  return [];
}

function extractTracks(raw: unknown): Track[] {
  const direct = normalizeTracks(raw);
  if (direct.length) return direct;
  const arr = pickArray(asObj(raw), ['tracks', 'list', 'content', 'data', 'items', 'records', 'results']);
  return arr ? normalizeTracks(arr) : [];
}

function parseCategories(raw: unknown): CategoryItem[] {
  let list: unknown[] | null = Array.isArray(raw) ? raw : null;
  if (!list) {
    list = pickArray(asObj(raw), ['categories', 'list', 'data', 'content', 'items', 'channels', 'results']);
  }
  if (!list) return [];
  const out: CategoryItem[] = [];
  const seen = new Set<number>();
  for (const item of list) {
    const o = asObj(item);
    if (!o) continue;
    const id = pickNum(o, ['id', 'categoryId', 'channelId', 'value']);
    const title = pickStr(o, ['title', 'name', 'categoryName', 'channelName', 'label']);
    if (id !== null && id > 0 && title && !seen.has(id)) {
      seen.add(id);
      out.push({ id, title });
    }
  }
  return out;
}

function splitRawItems(arr: unknown[]): { albumItems: unknown[]; trackItems: unknown[] } {
  const albumItems: unknown[] = [];
  const trackItems: unknown[] = [];
  for (const item of arr) {
    const o = asObj(item);
    if (!o) continue;
    const hasTrackId = o.trackId !== undefined || o.track_id !== undefined || asObj(o.track) !== null;
    const hasDuration = o.duration !== undefined || o.durationSeconds !== undefined;
    if (hasTrackId) {
      trackItems.push(item);
    } else if (o.albumTitle !== undefined || o.tracksCount !== undefined || o.trackCount !== undefined || o.totalCount !== undefined) {
      albumItems.push(item);
    } else if (hasDuration && (o.albumId !== undefined || o.album_id !== undefined || o.artist !== undefined || o.nickname !== undefined || o.anchorNickName !== undefined)) {
      trackItems.push(item);
    } else {
      albumItems.push(item);
    }
  }
  return { albumItems, trackItems };
}

function albumsAndTracksFromArray(arr: unknown[]): { albums: Album[]; tracks: Track[] } {
  const { albumItems, trackItems } = splitRawItems(arr);
  return { albums: normalizeAlbums(albumItems), tracks: normalizeTracks(trackItems) };
}

function isSectionItem(v: unknown): boolean {
  const o = asObj(v);
  if (!o) return false;
  return Boolean(pickArray(o, ['list', 'items', 'albums', 'tracks', 'content', 'data', 'cards', 'feeds', 'moduleContent']));
}

function parseFeedSections(raw: unknown): { sections: FeedSection[]; albums: Album[]; tracks: Track[] } {
  const sections: FeedSection[] = [];
  const rootArr = Array.isArray(raw)
    ? raw
    : pickArray(asObj(raw), ['sections', 'list', 'modules', 'moduleList', 'data', 'content', 'items', 'feeds', 'results']);

  if (rootArr && rootArr.some(isSectionItem)) {
    for (const s of rootArr) {
      const o = asObj(s);
      if (!o) continue;
      const title = pickStr(o, ['title', 'name', 'moduleTitle', 'categoryName', 'headerTitle', 'subTitle']) || '为你推荐';
      const inner = pickArray(o, ['list', 'items', 'content', 'data', 'cards', 'moduleContent', 'feeds']);
      let albums: Album[] = [];
      let tracks: Track[] = [];
      if (Array.isArray(o.albums)) albums = extractAlbums(o.albums);
      if (Array.isArray(o.tracks)) tracks = extractTracks(o.tracks);
      if (inner) {
        const split = albumsAndTracksFromArray(inner);
        if (split.albums.length > albums.length) albums = split.albums;
        if (split.tracks.length > tracks.length) tracks = split.tracks;
      }
      if (albums.length || tracks.length) sections.push({ title, albums, tracks });
    }
  }

  if (sections.length) return { sections, albums: [], tracks: [] };

  if (rootArr) {
    const split = albumsAndTracksFromArray(rootArr);
    if (split.albums.length || split.tracks.length) return { sections, albums: split.albums, tracks: split.tracks };
  }
  const o = asObj(raw);
  if (o && Array.isArray(o.albums) && Array.isArray(o.tracks)) {
    return { sections, albums: normalizeAlbums(o.albums), tracks: normalizeTracks(o.tracks) };
  }
  return { sections, albums: extractAlbums(raw), tracks: extractTracks(raw) };
}

function toRankItem(rawItem: unknown): RankItem | null {
  const o = asObj(rawItem);
  if (!o) return null;
  const nestedTrack = asObj(o.track) || asObj(o.trackInfo) || null;
  const src = nestedTrack || o;
  const nestedAlbum = asObj(src.album) || asObj(o.album) || null;

  const trackId = pickStr(src, ['trackId', 'track_id', 'trackKey']);
  const plainId = pickStr(src, ['id']);
  const albumId =
    pickStr(o, ['albumId', 'album_id', 'albumKey']) ||
    (nestedAlbum ? pickStr(nestedAlbum, ['id', 'albumId']) : '') ||
    pickStr(src, ['albumId', 'album_id', 'albumKey']) ||
    '';

  const hasDuration = pickNum(src, ['duration', 'durationMs', 'seconds']) !== null;
  const total = pickNum(o, ['total', 'tracksCount', 'trackCount']) ?? (nestedAlbum ? pickNum(nestedAlbum, ['total', 'tracksCount']) : null);
  const idIsXmly = plainId.startsWith('xmly:') || trackId.startsWith('xmly:');
  const looksTrack = Boolean(trackId || nestedTrack || idIsXmly || (hasDuration && total === null) || (plainId && albumId && total === null));
  const resolvedId = trackId || (looksTrack ? plainId : '');
  const title = pickStr(src, ['title', 'trackTitle', 'name']) || pickStr(o, ['title', 'name', 'albumTitle']);
  const coverUrl =
    pickStr(src, ['coverUrl', 'cover', 'coverImageUrl', 'coverPath', 'imgUrl']) ||
    pickStr(o, ['coverUrl', 'cover', 'coverImageUrl', 'imgUrl']) ||
    (nestedAlbum ? pickStr(nestedAlbum, ['coverUrl', 'cover']) : '') ||
    null;
  const artist =
    pickStr(src, ['artist', 'anchorName', 'nickname', 'authorName']) ||
    pickStr(o, ['artist', 'anchorName', 'nickname', 'artistName']) ||
    (nestedAlbum ? pickStr(nestedAlbum, ['title', 'name']) : '');

  if (looksTrack && resolvedId) {
    const track = normalizeTracks([{ ...src, id: src.id ?? resolvedId, trackId: trackId || resolvedId }]);
    const t: Track = track[0] || {
      id: resolvedId.startsWith('xmly:') ? resolvedId : `xmly:${resolvedId}`,
      number: resolvedId.replace(/^xmly:/, ''),
      title: title || '未命名声音',
      artist,
      album: albumId ? artist : '',
      albumKey: albumId,
      duration: pickNum(src, ['duration']) ?? 0,
      coverUrl,
    };
    return {
      title: t.title || title || '未命名声音',
      subtitle: t.artist || artist || '点击查看',
      coverUrl: t.coverUrl || coverUrl,
      albumId: albumId || undefined,
      track: t,
    };
  }

  const aid = pickStr(o, ['id', 'albumId', 'album_id']) || (nestedAlbum ? pickStr(nestedAlbum, ['id']) : '');
  if (!aid) return title ? { title, subtitle: artist, coverUrl } : null;
  return { title: title || '未命名专辑', subtitle: artist, coverUrl, albumId: aid };
}

function parseRankBoards(raw: unknown): RankBoard[] {
  const boards: RankBoard[] = [];
  const rootArr = Array.isArray(raw)
    ? raw
    : pickArray(asObj(raw), ['ranks', 'rankList', 'boards', 'sections', 'list', 'content', 'data', 'items']);

  if (rootArr && rootArr.length) {
    const nonSectionItems = rootArr.filter((it) => {
      const o = asObj(it);
      return o ? pickArray(o, ['list', 'tracks', 'albums', 'items', 'content', 'data']) === null : false;
    });
    if (nonSectionItems.length >= rootArr.length * 0.6) {
      const items = rootArr.map(toRankItem).filter((x): x is RankItem => x !== null);
      if (items.length) boards.push({ title: '热门排行', items });
      return boards;
    }
    for (const b of rootArr) {
      const o = asObj(b);
      if (!o) continue;
      const inner =
        pickArray(o, ['list', 'tracks', 'albums', 'items', 'content', 'data']) ||
        (Array.isArray(b) ? b : null);
      if (!inner) continue;
      const items = inner.map(toRankItem).filter((x): x is RankItem => x !== null);
      if (items.length) {
        boards.push({ title: pickStr(o, ['title', 'name', 'rankName']) || '排行榜', items });
      }
    }
  }
  if (!boards.length) {
    const fallback = extractAlbums(raw).map((a) => ({
      title: a.title,
      subtitle: a.artist,
      coverUrl: a.coverUrl,
      albumId: a.id,
    }));
    if (fallback.length) boards.push({ title: '热门专辑榜', items: fallback });
  }
  return boards;
}

function errorRow(msg: string, onRetry: () => void): HTMLElement {
  return h(
    'div',
    {
      class: 'card',
      style: 'padding:20px;border-radius:14px;background:var(--card);display:flex;flex-direction:column;gap:12px;align-items:flex-start;max-width:520px;',
    },
    h('div', { style: 'font-size:13px;color:#d32f2f;word-break:break-word;', text: msg }),
    h('button', { type: 'button', class: 'btn btn-tonal', onclick: onRetry }, '重试'),
  );
}

function chipBtn(label: string, selected: boolean, onClick: () => void): HTMLButtonElement {
  return h(
    'button',
    {
      type: 'button',
      class: selected ? 'chip selected' : 'chip',
      style: 'cursor:pointer;',
      onclick: onClick,
    },
    label,
  );
}

export function renderDiscoverPage(ctx: PageContext): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const tabsWrap = h('div');
  const body = h('div');
  el.append(tabsWrap, body);

  let destroyed = false;
  let gen = 0;

  let tab: DiscoverTab = 'recommend';
  let lastMainTab: DiscoverTab = 'recommend';
  let searchOpen = false;
  let searchKeyword = '';
  let searchKind: SearchKind = 'all';
  let searchTracks: Track[] = [];
  let searchAlbums: Album[] = [];
  let searchPage = 0;
  let searchTotal = 0;
  let searchHasMore = false;
  let searchLoading = false;
  let searchError: string | null = null;

  let categories: CategoryItem[] = [];
  let catError: string | null = null;
  let selectedChipCat: CategoryItem | null = null;

  let recSections: FeedSection[] = [];
  let recAlbums: Album[] = [];
  let recTracks: Track[] = [];
  let recPage = 0;
  let recHasMore = true;
  let recLoading = false;
  let recError: string | null = null;

  let catAlbums: Album[] = [];
  let catPage = 0;
  let catHasMore = true;
  let catLoading = false;
  let catFeedError: string | null = null;

  let drillCat: CategoryItem | null = null;
  let drillAlbums: Album[] = [];
  let drillPage = 0;
  let drillHasMore = true;
  let drillLoading = false;
  let drillError: string | null = null;

  let rankBoards: RankBoard[] = [];
  let rankLoaded = false;
  let rankLoading = false;
  let rankError: string | null = null;

  function mergeAlbums(target: Album[], incoming: Album[]): number {
    const seen = new Set(target.map((a) => a.id));
    let added = 0;
    for (const a of incoming) {
      if (!seen.has(a.id)) {
        seen.add(a.id);
        target.push(a);
        added++;
      }
    }
    return added;
  }

  function mergeTracks(target: Track[], incoming: Track[]): number {
    const seen = new Set(target.map((t) => t.id));
    let added = 0;
    for (const t of incoming) {
      if (!seen.has(t.id)) {
        seen.add(t.id);
        target.push(t);
        added++;
      }
    }
    return added;
  }

  function openAlbum(a: { id: string; title: string; coverUrl?: string | null }) {
    ctx.navigate({ name: 'album', albumId: a.id, title: a.title, coverUrl: a.coverUrl || undefined });
  }

  async function loadCategories() {
    try {
      const raw = await api.homeCategories();
      if (destroyed) return;
      categories = parseCategories(raw);
      catError = null;
    } catch (e) {
      if (destroyed) return;
      catError = api.errorMessage(e);
    }
    if (!destroyed) renderTabsAndBody();
  }

  async function loadRecommend(reset: boolean) {
    if (recLoading) return;
    const myGen = gen;
    if (reset) {
      recPage = 0;
      recSections = [];
      recAlbums = [];
      recTracks = [];
      recHasMore = true;
      recError = null;
    }
    recLoading = true;
    renderBody();
    try {
      const raw = await api.homeRecommend(recPage + 1);
      if (destroyed || myGen !== gen) return;
      recPage += 1;
      const parsed = parseFeedSections(raw);
      let added = 0;
      for (const s of parsed.sections) {
        const existing = recSections.find((x) => x.title === s.title);
        if (existing) {
          added += mergeAlbums(existing.albums, s.albums);
          added += mergeTracks(existing.tracks, s.tracks);
        } else {
          recSections.push(s);
          added += s.albums.length + s.tracks.length;
        }
      }
      added += mergeAlbums(recAlbums, parsed.albums);
      added += mergeTracks(recTracks, parsed.tracks);
      if (recPage === 1 || added > 0) recHasMore = added > 0;
      if (added === 0) recHasMore = false;
      recError = null;
    } catch (e) {
      if (destroyed || myGen !== gen) return;
      recError = api.errorMessage(e);
    } finally {
      if (myGen === gen) recLoading = false;
    }
    if (!destroyed && myGen === gen) renderBody();
  }

  async function loadCategoryChipFeed(reset: boolean) {
    const c = selectedChipCat;
    if (!c || catLoading) return;
    const myGen = gen;
    if (reset) {
      catPage = 0;
      catAlbums = [];
      catHasMore = true;
      catFeedError = null;
    }
    catLoading = true;
    renderBody();
    try {
      const raw = await api.categoryAlbums(c.id, catPage + 1);
      if (destroyed || myGen !== gen) return;
      catPage += 1;
      const batch = extractAlbums(raw);
      mergeAlbums(catAlbums, batch);
      catHasMore = batch.length > 0;
      catFeedError = null;
    } catch (e) {
      if (destroyed || myGen !== gen) return;
      catFeedError = api.errorMessage(e);
    } finally {
      if (myGen === gen) catLoading = false;
    }
    if (!destroyed && myGen === gen) renderBody();
  }

  async function loadDrill(reset: boolean) {
    const c = drillCat;
    if (!c || drillLoading) return;
    if (reset) {
      drillPage = 0;
      drillAlbums = [];
      drillHasMore = true;
      drillError = null;
    }
    drillLoading = true;
    renderBody();
    try {
      const raw = await api.categoryAlbums(c.id, drillPage + 1);
      if (destroyed || drillCat !== c) return;
      drillPage += 1;
      const batch = extractAlbums(raw);
      mergeAlbums(drillAlbums, batch);
      drillHasMore = batch.length > 0;
      drillError = null;
      if (!batch.length && drillPage > 1) toast('没有更多了');
    } catch (e) {
      if (destroyed || drillCat !== c) return;
      drillError = api.errorMessage(e);
    } finally {
      drillLoading = false;
    }
    if (!destroyed && drillCat === c) renderBody();
  }

  async function loadRank() {
    if (rankLoading) return;
    rankLoading = true;
    rankError = null;
    renderBody();
    try {
      const raw = await api.homeRank(1);
      if (destroyed) return;
      rankBoards = parseRankBoards(raw);
      rankLoaded = true;
    } catch (e) {
      if (destroyed) return;
      rankError = api.errorMessage(e);
    } finally {
      rankLoading = false;
    }
    if (!destroyed) renderBody();
  }

  async function runSearch(reset: boolean) {
    const kw = searchKeyword.trim();
    if (!kw || searchLoading) return;
    if (reset) {
      searchTracks = [];
      searchAlbums = [];
      searchPage = 0;
      searchTotal = 0;
      searchHasMore = true;
      searchError = null;
    }
    searchLoading = true;
    renderBody();
    try {
      const res: SearchPage = await api.search(kw, searchPage + 1, searchKind);
      if (destroyed || !searchOpen) return;
      searchPage += 1;
      const batchT = res.tracks || [];
      const batchA = res.albums || [];
      mergeTracks(searchTracks, batchT);
      mergeAlbums(searchAlbums, batchA);
      searchTotal = res.total || 0;
      const gotBatch = batchT.length + batchA.length > 0;
      searchHasMore = gotBatch && (searchTotal > 0 ? searchTracks.length + searchAlbums.length < searchTotal : true);
      searchError = null;
    } catch (e) {
      if (destroyed) return;
      searchError = api.errorMessage(e);
    } finally {
      searchLoading = false;
    }
    if (!destroyed) renderBody();
  }

  function openSearch(keyword: string) {
    const kw = keyword.trim();
    if (!kw) return;
    if (!searchOpen) lastMainTab = tab;
    searchKeyword = kw;
    searchOpen = true;
    renderTabsAndBody();
    void runSearch(true);
  }

  function closeSearch() {
    searchOpen = false;
    tab = lastMainTab;
    gen++;
    renderTabsAndBody();
  }

  function renderTabs() {
    tabsWrap.replaceChildren();
    if (searchOpen) return;
    const segBtn = (label: string, key: DiscoverTab) =>
      h(
        'button',
        {
          type: 'button',
          class: tab === key ? 'chip selected' : 'chip',
          style:
            'border:none;cursor:pointer;padding:8px 22px;border-radius:999px;font-size:14px;font-weight:' + (tab === key ? '600' : '500') + ';' +
            (tab === key ? 'background:var(--primary-soft);color:var(--primary);' : 'background:transparent;color:var(--muted);'),
          onclick: () => switchTab(key),
        },
        label,
      );
    tabsWrap.append(
      h(
        'div',
        {
          style: 'display:inline-flex;align-items:center;gap:4px;padding:4px;border-radius:999px;background:var(--card);border:1px solid var(--hairline);margin-bottom:16px;',
        },
        segBtn('推荐', 'recommend'),
        segBtn('分类', 'category'),
        segBtn('排行', 'rank'),
      ),
    );
  }

  function switchTab(next: DiscoverTab) {
    if (tab === next) return;
    tab = next;
    gen++;
    renderTabs();
    renderBody();
    if (tab === 'recommend' && selectedChipCat === null && recPage === 0 && !recLoading) void loadRecommend(true);
    if (tab === 'rank' && !rankLoaded && !rankLoading) void loadRank();
    if (tab === 'category' && !categories.length && !catError) void loadCategories();
  }

  function sectionHeader(title: string, right?: HTMLElement): HTMLElement {
    return h(
      'div',
      { style: 'display:flex;align-items:center;justify-content:space-between;margin:20px 0 12px;' },
      h('div', { style: 'font-size:17px;font-weight:700;color:var(--text);', text: title }),
      right || h('span'),
    );
  }

  function albumGrid(albums: Album[]): HTMLElement {
    return h(
      'div',
      {
        class: 'desktop-grid',
        style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(168px,1fr));gap:18px 16px;',
      },
      ...albums.map((a) => albumCard(a, () => openAlbum(a))),
    );
  }

  function trackListCard(tracks: Track[], startOffset = 0): HTMLElement {
    const wrap = h('div', { class: 'card', style: 'padding:6px 4px;border-radius:14px;background:var(--card);margin-bottom:8px;' });
    tracks.forEach((t, i) => {
      wrap.append(
        trackRow(t, {
          index: startOffset + i,
          playing: ctx.getState().playing?.id === t.id,
          showDownload: true,
          onPlay: () => void ctx.playTracks(tracks, i).catch((e) => toast(api.errorMessage(e))),
          onDownload: () => void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((e) => toast(api.errorMessage(e))),
        }),
      );
    });
    return wrap;
  }

  function loadMoreBtn(label: string, loading: boolean, onClick: () => void): HTMLElement {
    return h(
      'div',
      { style: 'display:flex;justify-content:center;padding:18px 0 28px;' },
      h(
        'button',
        {
          type: 'button',
          class: 'btn btn-tonal',
          disabled: loading,
          onclick: loading ? undefined : onClick,
        },
        loading ? '加载中…' : label,
      ),
    );
  }

  function renderRecommend(): Node[] {
    const out: Node[] = [];
    const chips = h('div', { style: 'display:flex;flex-wrap:wrap;gap:8px;margin-bottom:6px;' });
    chips.append(chipBtn('推荐', selectedChipCat === null, () => {
      if (selectedChipCat !== null) {
        selectedChipCat = null;
        gen++;
        renderBody();
        if (recPage === 0) void loadRecommend(true);
      }
    }));
    for (const c of categories) {
      chips.append(
        chipBtn(c.title, selectedChipCat?.id === c.id, () => {
          if (selectedChipCat?.id !== c.id) {
            selectedChipCat = c;
            gen++;
            renderBody();
            void loadCategoryChipFeed(true);
          }
        }),
      );
    }
    out.push(chips);

    if (selectedChipCat) {
      out.push(sectionHeader(selectedChipCat.title, h('button', { type: 'button', class: 'text-btn', onclick: () => { selectedChipCat = null; gen++; renderBody(); } }, '返回综合推荐')));
      if (catFeedError) {
        out.push(errorRow(catFeedError, () => void loadCategoryChipFeed(catAlbums.length === 0)));
      } else if (!catAlbums.length && catLoading) {
        out.push(loadingBlock('加载分类内容…'));
      } else if (!catAlbums.length) {
        out.push(emptyBlock('暂无内容'));
      } else {
        out.push(albumGrid(catAlbums));
        if (catHasMore) out.push(loadMoreBtn('加载更多', catLoading, () => void loadCategoryChipFeed(false)));
      }
      return out;
    }

    if (recError && !recAlbums.length && !recSections.length && !recTracks.length) {
      out.push(errorRow(recError, () => void loadRecommend(true)));
      return out;
    }

    for (const s of recSections) {
      out.push(sectionHeader(s.title));
      if (s.albums.length) out.push(albumGrid(s.albums));
      if (s.tracks.length) out.push(trackListCard(s.tracks));
    }

    if (recAlbums.length) {
      out.push(sectionHeader(recSections.length ? '热门专辑' : '推荐专辑'));
      out.push(albumGrid(recAlbums));
    }
    if (recTracks.length) {
      out.push(sectionHeader(recSections.length || recAlbums.length ? '热门声音' : '推荐声音'));
      out.push(trackListCard(recTracks));
    }

    if (recLoading && recPage === 0) {
      out.push(loadingBlock('加载推荐内容…'));
    } else if (!recSections.length && !recAlbums.length && !recTracks.length && !recLoading && !recError) {
      out.push(emptyBlock('暂无推荐内容'));
    } else if (recError) {
      out.push(errorRow(recError, () => void loadRecommend(false)));
    } else if (recHasMore || recPage === 0) {
      out.push(loadMoreBtn('加载更多', recLoading, () => void loadRecommend(false)));
    }
    return out;
  }

  function renderCategoryTab(): Node[] {
    if (drillCat) {
      const nodes: Node[] = [
        h(
          'div',
          { style: 'display:flex;align-items:center;gap:14px;margin:2px 0 14px;' },
          h('button', { type: 'button', class: 'btn btn-secondary', onclick: () => { drillCat = null; renderBody(); } }, '← 返回分类'),
          h('span', { style: 'font-size:18px;font-weight:700;color:var(--text);', text: drillCat.title }),
        ),
      ];
      if (drillError && !drillAlbums.length) nodes.push(errorRow(drillError, () => void loadDrill(true)));
      else if (drillLoading && !drillAlbums.length) nodes.push(loadingBlock('加载专辑…'));
      else if (!drillAlbums.length && !drillLoading) nodes.push(emptyBlock('该分类暂无专辑'));
      else {
        nodes.push(albumGrid(drillAlbums));
        if (drillError) nodes.push(errorRow(drillError, () => void loadDrill(false)));
        if (drillHasMore) nodes.push(loadMoreBtn('加载更多', drillLoading, () => void loadDrill(false)));
      }
      return nodes;
    }

    if (catError && !categories.length) return [errorRow(catError, () => void loadCategories())];
    if (!categories.length) return [loadingBlock('加载分类…')];
    return [
      h(
        'div',
        { style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(160px,1fr));gap:14px;padding-top:2px;' },
        ...categories.map((c) =>
          h(
            'button',
            {
              type: 'button',
              class: 'card',
              style: 'cursor:pointer;padding:22px 16px;border-radius:14px;background:var(--card);color:var(--text);font-size:15px;font-weight:600;text-align:center;transition:transform .12s,border-color .12s;',
              onmouseenter: (e: Event) => { (e.currentTarget as HTMLElement).style.borderColor = 'var(--primary)'; },
              onmouseleave: (e: Event) => { (e.currentTarget as HTMLElement).style.borderColor = 'var(--hairline)'; },
              onclick: () => {
                drillCat = c;
                renderBody();
                void loadDrill(true);
              },
            },
            c.title,
          ),
        ),
      ),
    ];
  }

  function renderRankTab(): Node[] {
    if (rankError && !rankBoards.length) return [errorRow(rankError, () => void loadRank())];
    if (!rankLoaded && rankLoading) return [loadingBlock('加载排行榜…')];
    if (!rankBoards.length) return [emptyBlock('暂无排行数据')];

    const grid = h(
      'div',
      {
        class: 'rank-grid',
        style: 'display:grid;grid-template-columns:repeat(auto-fit,minmax(360px,1fr));gap:18px;align-items:start;',
      },
      ...rankBoards.map((b) => {
        const card = h('div', { class: 'card', style: 'border-radius:16px;background:var(--card);padding:16px 14px 10px;' });
        card.append(
          h('div', { style: 'font-size:16px;font-weight:700;color:var(--text);padding:0 4px 10px;border-bottom:1px solid var(--hairline);margin-bottom:4px;', text: b.title || '排行榜' }),
        );
        const items = b.items.slice(0, 30);
        const trackPool: Track[] = [];
        items.forEach((it) => { if (it.track) trackPool.push(it.track); });

        items.forEach((it, idx) => {
          const trackIdx = it.track ? trackPool.indexOf(it.track) : -1;
          const cover = coverImg(it.coverUrl || null);
          cover.style.width = '42px';
          cover.style.height = '42px';
          cover.style.borderRadius = '8px';
          cover.style.flexShrink = '0';

          const children: Node[] = [
            h('div', {
              style: `width:24px;flex-shrink:0;text-align:center;font-weight:700;font-size:14px;color:${idx < 3 ? 'var(--primary)' : 'var(--muted)'};`,
              text: String(idx + 1),
            }),
            cover,
            h(
              'div',
              { style: 'flex:1;min-width:0;display:flex;flex-direction:column;gap:2px;' },
              h('div', { style: 'font-size:13.5px;color:var(--text);font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: it.title }),
              it.subtitle ? h('div', { style: 'font-size:12px;color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: it.subtitle }) : null,
            ),
          ];
          if (it.track) {
            children.push(
              h('button', {
                type: 'button',
                class: 'icon-btn',
                title: '下载',
                onclick: (e: Event) => {
                  e.stopPropagation();
                  const t = it.track;
                  if (t) void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((err) => toast(api.errorMessage(err)));
                },
              }, icon('download', 18)),
            );
          }
          card.append(
            h('div', {
              style: 'display:flex;align-items:center;gap:10px;padding:8px 4px;border-radius:10px;cursor:pointer;' + (idx < items.length - 1 ? 'border-bottom:1px solid var(--hairline);' : ''),
              onclick: () => {
                if (it.track) {
                  void ctx.playTracks(trackPool.length ? trackPool : [it.track], Math.max(0, trackIdx)).catch((e) => toast(api.errorMessage(e)));
                } else if (it.albumId) {
                  ctx.navigate({ name: 'album', albumId: it.albumId, title: it.title, coverUrl: it.coverUrl || undefined });
                }
              },
            }, ...children),
          );
        });
        return card;
      }),
    );
    return [grid];
  }

  function renderSearch(): Node[] {
    const nodes: Node[] = [
      h(
        'div',
        { style: 'display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap;margin-bottom:14px;' },
        h('div', { style: 'display:flex;align-items:center;gap:14px;min-width:0;' },
          h('button', { type: 'button', class: 'btn btn-secondary', onclick: closeSearch }, '← 返回推荐'),
          h('div', { style: 'font-size:18px;font-weight:700;color:var(--text);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: `搜索：${searchKeyword}` }),
        ),
        h(
          'div',
          { style: 'display:flex;gap:8px;' },
          chipBtn('全部', searchKind === 'all', () => { if (searchKind !== 'all') { searchKind = 'all'; renderBody(); void runSearch(true); } }),
          chipBtn('专辑', searchKind === 'album', () => { if (searchKind !== 'album') { searchKind = 'album'; renderBody(); void runSearch(true); } }),
          chipBtn('声音', searchKind === 'track', () => { if (searchKind !== 'track') { searchKind = 'track'; renderBody(); void runSearch(true); } }),
        ),
      ),
    ];

    if (searchError && !searchAlbums.length && !searchTracks.length) {
      nodes.push(errorRow(searchError, () => void runSearch(true)));
      return nodes;
    }
    if (searchLoading && !searchAlbums.length && !searchTracks.length) {
      nodes.push(loadingBlock('搜索中…'));
      return nodes;
    }
    const showAlbums = searchKind === 'all' || searchKind === 'album';
    const showTracks = searchKind === 'all' || searchKind === 'track';
    if (!searchAlbums.length && !searchTracks.length && !searchLoading) {
      nodes.push(emptyBlock('未找到相关内容，换个关键词试试'));
      return nodes;
    }
    if (showAlbums && searchAlbums.length) {
      nodes.push(sectionHeader('相关专辑'));
      nodes.push(albumGrid(searchAlbums));
    }
    if (showTracks && searchTracks.length) {
      nodes.push(sectionHeader('相关声音'));
      nodes.push(trackListCard(searchTracks));
    }
    if (searchError) nodes.push(errorRow(searchError, () => void runSearch(false)));
    if (searchHasMore) nodes.push(loadMoreBtn('加载下一页', searchLoading, () => void runSearch(false)));
    return nodes;
  }

  function renderBody() {
    if (destroyed) return;
    body.replaceChildren(...(searchOpen ? renderSearch() : tab === 'recommend' ? renderRecommend() : tab === 'category' ? renderCategoryTab() : renderRankTab()));
  }

  function renderTabsAndBody() {
    renderTabs();
    renderBody();
  }

  const onExternalSearch = (ev: Event) => {
    const kw = String((ev as CustomEvent).detail || '').trim();
    if (kw) openSearch(kw);
  };
  window.addEventListener('yueting-search', onExternalSearch);

  renderTabsAndBody();
  void loadCategories();
  void loadRecommend(true);

  return {
    el,
    destroy() {
      destroyed = true;
      gen++;
      window.removeEventListener('yueting-search', onExternalSearch);
    },
  };
}
