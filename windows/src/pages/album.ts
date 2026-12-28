import * as api from '../api';
import type { Album, PageContext, PageHandle, Track } from '../types';
import {
  coverImg,
  emptyBlock,
  h,
  icon,
  loadingBlock,
  settingSwitchRow,
  showDialog,
  toast,
  trackRow,
} from '../components';

function cleanIntro(text: string): string {
  return (text || '').replace(/<[^>]+>/g, '').replace(/&nbsp;/g, ' ').replace(/\s+/g, ' ').trim();
}

async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toast('链接已复制');
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.append(ta);
    ta.select();
    try {
      document.execCommand('copy');
      toast('链接已复制');
    } catch {
      toast('复制失败，请手动复制');
    }
    ta.remove();
  }
}

export function renderAlbumPage(ctx: PageContext, albumId: string): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const titleEl = h('div', { style: 'font-size:15px;font-weight:600;color:var(--text);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:560px;', text: '专辑详情' });
  const topBar = h(
    'div',
    { style: 'display:flex;align-items:center;justify-content:flex-end;margin-bottom:10px;' },
    h('span', { style: 'flex:1;color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding-right:12px', text: '' }),
    h('button', {
      type: 'button',
      class: 'btn btn-secondary',
      style: 'font-size:13px;padding:7px 14px;min-height:34px;',
      onclick: () => void copyText(`https://www.ximalaya.com/album/${albumId}`),
    }, icon('copy', 16), '复制链接'),
  );
  const body = h('div');
  el.append(topBar, body);

  const pageSize = 200;
  let ascending = localStorage.getItem('yueting_catalogue_ascending') !== '0';
  let album: Album | null = null;
  let tracks: Track[] = [];
  let total = 0;
  let loadedPages = 0;
  let intro = '';
  let introExpanded = false;
  let subscribed = false;
  let autoDl = false;
  let loading = false;
  let error: string | null = null;
  let destroyed = false;
  let gen = 0;

  void api.getAutoDownloadAlbums().then((ids) => {
    if (destroyed) return;
    autoDl = Array.isArray(ids) && ids.map(String).includes(String(albumId).replace(/^xmly:/, ''));
    renderBody(true);
  }).catch(() => undefined);

  function toggleAutoDownload(next: boolean) {
    const prev = autoDl;
    autoDl = next;
    renderBody(true);
    void api.setAutoDownloadAlbum(albumId, next).then(() => {
      toast(next ? '已开启新集自动下载' : '已关闭新集自动下载');
    }).catch((e) => {
      autoDl = prev;
      toast(api.errorMessage(e));
      if (!destroyed) renderBody(true);
    });
  }

  async function loadFirst() {
    const myGen = ++gen;
    loading = true;
    error = null;
    renderBody();
    try {
      const res = await api.albumPage(albumId, 1, pageSize, ascending);
      if (destroyed || myGen !== gen) return;
      album = res.album || album;
      tracks = res.tracks || [];
      total = res.total ?? album?.total ?? tracks.length;
      loadedPages = 1;
      if (res.album?.intro) intro = res.album.intro;
      titleEl.textContent = album?.title || '专辑详情';
      loading = false;
      renderBody();
      if (!intro) {
        void api.albumIntro(albumId).then((t) => {
          if (!destroyed && myGen === gen && t && !intro) {
            intro = t;
            renderBody(true);
          }
        }).catch(() => undefined);
      }
    } catch (e) {
      if (destroyed || myGen !== gen) return;
      loading = false;
      error = api.errorMessage(e);
      renderBody();
    }
  }

  async function loadMore() {
    if (loading) return;
    const myGen = gen;
    loading = true;
    renderBody(true);
    try {
      const res = await api.albumPage(albumId, loadedPages + 1, pageSize, ascending);
      if (destroyed || myGen !== gen) return;
      loadedPages += 1;
      const seen = new Set(tracks.map((t) => t.id));
      let added = 0;
      for (const t of res.tracks || []) {
        if (!seen.has(t.id)) {
          seen.add(t.id);
          tracks.push(t);
          added++;
        }
      }
      if (res.total) total = res.total;
      if (added === 0) total = tracks.length;
    } catch (e) {
      if (!destroyed) toast(api.errorMessage(e));
    } finally {
      if (myGen === gen) loading = false;
    }
    if (!destroyed && myGen === gen) renderBody(true);
  }

  void api.isSubscribed(albumId).then((v) => {
    if (!destroyed) {
      subscribed = Boolean(v);
      renderBody(true);
    }
  }).catch(() => undefined);

  function renderSide(): HTMLElement {
    const info = album;
    const cover = coverImg(info?.coverUrl || null);
    cover.style.width = '200px';
    cover.style.height = '200px';
    cover.style.maxWidth = '100%';
    cover.style.margin = '2px auto 16px';
    cover.style.borderRadius = '14px';
    cover.style.overflow = 'hidden';
    cover.style.boxShadow = '0 6px 20px rgba(0,0,0,.10)';

    const cleanAid = String(albumId).replace(/^xmly:/, '');
    const historyHit = ctx.getState().history.find((t) => t.albumKey === albumId || String(t.albumKey).replace(/^xmly:/, '') === cleanAid);
    const totalCount = total || info?.total || 0;
    const totalLabel = totalCount > 0 ? `共 ${totalCount} 集` : `${tracks.length} 集已加载`;

    const playBtn = h(
      'button',
      {
        type: 'button',
        class: 'btn btn-primary',
        style: 'width:100%;padding:10px 16px;border-radius:999px;display:flex;align-items:center;justify-content:center;gap:6px;',
        onclick: () => {
          if (!tracks.length) {
            if (historyHit) void ctx.playSingle(historyHit).catch((e) => toast(api.errorMessage(e)));
            return;
          }
          const idx = historyHit ? tracks.findIndex((t) => t.id === historyHit.id) : -1;
          const resumeMs = idx >= 0 ? Number((historyHit as Track & { positionMs?: number } | undefined)?.positionMs || 0) : 0;
          void ctx.playTracks(tracks, idx >= 0 ? idx : 0, resumeMs).catch((e) => toast(api.errorMessage(e)));
        },
      },
      icon('play', 18),
      historyHit ? '继续播放' : '播放',
    );

    return h(
      'aside',
      { class: 'album-side' },
      h(
        'div',
        { class: 'card', style: 'padding:18px;border-radius:16px;background:var(--card);display:flex;flex-direction:column;gap:12px;' },
        cover,
        h('div', { style: 'font-size:17px;font-weight:700;color:var(--text);line-height:1.4;text-align:center;', text: info?.title || `专辑 ${albumId}` }),
        info?.artist ? h('div', { style: 'font-size:13px;color:var(--muted);text-align:center;', text: info.artist }) : null,
        h('div', { style: 'font-size:13px;color:var(--muted);text-align:center;padding-bottom:4px;', text: totalLabel }),
        playBtn,
        h('div', { style: 'display:flex;gap:8px;' },
          h('button', {
            type: 'button',
            class: subscribed ? 'btn btn-tonal' : 'btn btn-secondary',
            style: 'flex:1;padding:9px 10px;',
            onclick: () => {
              void api.subscribeAlbum(albumId, !subscribed).then(async () => {
                subscribed = !subscribed;
                toast(subscribed ? '已订阅' : '已取消订阅');
                await ctx.refresh().catch(() => undefined);
                renderBody(true);
              }).catch((e) => toast(api.errorMessage(e)));
            },
          }, subscribed ? '已订阅' : '订阅'),
          h('button', {
            type: 'button',
            class: 'btn btn-secondary',
            style: 'flex:1;padding:9px 10px;display:flex;align-items:center;justify-content:center;gap:4px;',
            onclick: openDownloadDialog,
          }, icon('download', 16), '下载'),
        ),
        h('div', { style: 'margin:0 -10px -8px;' },
          settingSwitchRow('新集自动下载', '', autoDl, (v) => toggleAutoDownload(v)),
        ),
      ),
    );
  }

  function renderIntroCard(): HTMLElement {
    const introClean = cleanIntro(intro || album?.intro || '');
    return h(
      'div',
      { class: 'card', style: 'margin-bottom:14px;padding:14px 16px;border-radius:14px;background:var(--card);font-size:13px;color:var(--muted);line-height:1.7;' },
      h('div', { style: 'font-size:14px;font-weight:600;color:var(--text);margin-bottom:6px;', text: '专辑简介' }),
      h('div', {
        style: introExpanded ? '' : 'display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;',
        text: introClean || '暂无简介',
      }),
      introClean.length > 80
        ? h('button', { type: 'button', class: 'text-btn', style: 'padding:4px 0 0;font-size:12px;', onclick: () => { introExpanded = !introExpanded; renderBody(true); } }, introExpanded ? '收起' : '展开全部')
        : null,
    );
  }

  function openDownloadDialog() {
    const content = h('div', { style: 'display:flex;flex-direction:column;gap:14px;padding-top:4px;' });
    const totalCount = Math.max(total || album?.total || tracks.length || 1, 1);
    const uidSuffix = `${Date.now()}`;

    const wholeRadio = h('input', { type: 'radio', name: `dlmode-${uidSuffix}`, checked: true, style: 'accent-color:var(--primary);' });
    const customRadio = h('input', { type: 'radio', name: `dlmode-${uidSuffix}`, style: 'accent-color:var(--primary);' });
    const fromInput = h('input', { type: 'number', class: 'text-input', min: 1, max: totalCount, value: 1, disabled: true, style: 'width:100px;padding:8px;' });
    const toInput = h('input', { type: 'number', class: 'text-input', min: 1, max: totalCount, value: totalCount, disabled: true, style: 'width:100px;padding:8px;' });
    const errText = h('div', { style: 'color:#d32f2f;font-size:12px;min-height:16px;display:none;' });

    const syncDisabled = () => {
      fromInput.disabled = !customRadio.checked;
      toInput.disabled = !customRadio.checked;
    };
    wholeRadio.addEventListener('change', syncDisabled);
    customRadio.addEventListener('change', syncDisabled);

    const autoCheck = h('input', { type: 'checkbox', checked: autoDl, style: 'width:18px;height:18px;accent-color:var(--primary);' });
    autoCheck.addEventListener('change', () => toggleAutoDownload(autoCheck.checked));

    content.append(
      h('label', { style: 'display:flex;align-items:center;gap:8px;font-size:14px;color:var(--text);cursor:pointer;' }, wholeRadio, `下载整本（${totalCount} 集）`),
      h('div', { style: 'display:flex;flex-direction:column;gap:10px;' },
        h('label', { style: 'display:flex;align-items:center;gap:8px;font-size:14px;color:var(--text);cursor:pointer;' }, customRadio, '自定义区间'),
        h('div', { style: 'display:flex;align-items:center;gap:10px;padding-left:26px;font-size:13px;color:var(--muted);flex-wrap:wrap;' },
          h('span', { text: '起始集' }), fromInput, h('span', { text: '结束集' }), toInput,
        ),
      ),
      errText,
      h('div', { style: 'display:flex;align-items:center;justify-content:space-between;padding:10px 12px;background:var(--card);border-radius:10px;border:1px solid var(--hairline);' },
        h('span', { style: 'font-size:14px;color:var(--text);', text: '新集自动下载' }),
        autoCheck,
      ),
      h('button', {
        type: 'button',
        class: 'btn btn-primary',
        style: 'width:100%;padding:11px;border-radius:999px;',
        onclick: () => {
          errText.style.display = 'none';
          const whole = wholeRadio.checked;
          let from: number | undefined;
          let to: number | undefined;
          if (!whole) {
            from = Number(fromInput.value);
            to = Number(toInput.value);
            if (!Number.isInteger(from) || !Number.isInteger(to) || from < 1 || to < 1 || from > totalCount || to > totalCount) {
              errText.textContent = `请输入 1 到 ${totalCount} 之间的整数集数`;
              errText.style.display = 'block';
              return;
            }
            if (from > to) {
              errText.textContent = '起始集不能大于结束集';
              errText.style.display = 'block';
              return;
            }
          }
          ctx.downloadAlbum(albumId, from, to).then(() => {
            toast(whole ? '已开始下载整本' : `已开始下载第 ${from}-${to} 集`);
            dlg.close();
            void ctx.refresh().catch(() => undefined);
          }).catch((e) => {
            errText.textContent = api.errorMessage(e);
            errText.style.display = 'block';
          });
        },
      }, '开始下载'),
    );
    const dlg = showDialog('下载专辑', content);
  }

  function renderMain(): HTMLElement {
    const nodes: Node[] = [];
    nodes.push(renderIntroCard());

    nodes.push(
      h(
        'div',
        { style: 'display:flex;align-items:center;justify-content:space-between;gap:12px;margin-bottom:10px;flex-wrap:wrap;' },
        h('div', { style: 'font-size:15px;font-weight:700;color:var(--text);', text: `曲目列表 · 已加载 ${tracks.length} / 共 ${total || tracks.length} 集` }),
        h('div', { style: 'display:flex;align-items:center;gap:8px;' },
          h('button', {
            type: 'button',
            class: 'btn btn-secondary',
            style: 'font-size:13px;padding:7px 14px;min-height:34px;display:flex;align-items:center;gap:5px;',
            onclick: openDownloadDialog,
          }, icon('download', 15), '下载整本/区间'),
          h('button', {
            type: 'button',
            class: 'btn btn-tonal',
            style: 'font-size:13px;padding:7px 14px;min-height:34px;display:flex;align-items:center;gap:5px;',
            onclick: () => {
              ascending = !ascending;
              try { localStorage.setItem('yueting_catalogue_ascending', ascending ? '1' : '0'); } catch { /* ignore */ }
              tracks = [];
              void loadFirst();
            },
          }, icon('sort', 16), ascending ? '正序' : '倒序'),
        ),
      ),
    );

    if (!tracks.length && loading) nodes.push(loadingBlock('加载曲目…'));
    else if (!tracks.length) nodes.push(emptyBlock('暂无曲目'));
    else {
      const listCard = h('div', { class: 'card', style: 'padding:6px 4px;border-radius:14px;background:var(--card);' });
      const state = ctx.getState();
      tracks.forEach((t, i) => {
        listCard.append(
          trackRow(t, {
            index: i,
            playing: state.playing?.id === t.id,
            showDownload: true,
            onPlay: () => {
              void ctx.playTracks(tracks, i).then(() => renderBody(true)).catch((e) => toast(api.errorMessage(e)));
            },
            onDownload: () => {
              void ctx.downloadTracks([t]).then(() => toast('已加入下载')).catch((e) => toast(api.errorMessage(e)));
            },
          }),
        );
      });
      nodes.push(listCard);
      if (tracks.length < total) {
        nodes.push(
          h('div', { style: 'display:flex;justify-content:center;padding:16px 0 24px;' },
            h('button', { type: 'button', class: 'btn btn-tonal', disabled: loading, onclick: loading ? undefined : () => void loadMore() }, loading ? '加载中…' : `加载更多（剩余 ${Math.max(0, total - tracks.length)} 集）`),
          ),
        );
      } else {
        nodes.push(h('div', { style: 'text-align:center;color:var(--muted);font-size:12px;padding:16px 0 24px;', text: '已全部加载' }));
      }
    }
    return h('div', { class: 'album-main', style: 'min-width:0;' }, ...nodes);
  }

  function renderBody(preserveScroll = false) {
    if (destroyed) return;
    const scrollTop = preserveScroll ? el.scrollTop : 0;
    if (!album && loading && !tracks.length) {
      body.replaceChildren(loadingBlock('加载专辑详情…'));
      return;
    }
    if (error && !tracks.length && !album) {
      body.replaceChildren(
        h('div', { class: 'card', style: 'padding:28px;display:flex;flex-direction:column;align-items:flex-start;gap:14px;max-width:560px;' },
          h('div', { style: 'color:#d32f2f;font-size:14px;word-break:break-word;', text: error }),
          h('button', { type: 'button', class: 'btn btn-tonal', onclick: () => void loadFirst() }, '重试'),
        ),
      );
      return;
    }
    body.replaceChildren(h('div', { class: 'album-layout' }, renderSide(), renderMain()));
    if (preserveScroll) el.scrollTop = scrollTop;
  }

  void loadFirst();

  return {
    el,
    destroy() {
      destroyed = true;
      gen++;
    },
  };
}
