import * as api from '../api';
import type { DownloadTask, PageContext, PageHandle } from '../types';
import {
  confirmDialog,
  coverImg,
  emptyBlock,
  formatBytes,
  h,
  icon,
  toast,
} from '../components';

const tid = (t: DownloadTask): string => t.track.id;

function stateLabel(task: DownloadTask): { text: string; color: string; bg: string } {
  switch (task.state) {
    case 'QUEUED':
      return { text: '排队中', color: 'var(--muted)', bg: 'var(--card-2)' };
    case 'RUNNING': {
      const pct = task.total > 0 ? Math.min(100, Math.round((task.received / task.total) * 100)) : 0;
      return { text: `下载中 ${pct}%`, color: 'var(--primary)', bg: 'var(--primary-soft)' };
    }
    case 'PAUSED':
      return { text: '已暂停', color: 'var(--muted)', bg: 'var(--card-2)' };
    case 'DONE':
      return { text: '已下载', color: 'var(--primary)', bg: 'var(--primary-soft)' };
    case 'FAILED':
      return { text: '失败', color: '#d32f2f', bg: 'rgba(211,47,47,.1)' };
    default:
      return { text: String(task.state), color: 'var(--muted)', bg: 'var(--card-2)' };
  }
}

export function renderDownloadsPage(ctx: PageContext): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const body = h('div');
  el.append(body);

  const collapsed = new Set<string>();
  let lastSig = '';
  let destroyed = false;
  let busy = false;

  async function runAction(fn: () => Promise<unknown>) {
    if (busy) return;
    busy = true;
    try {
      await fn();
      await ctx.refresh().catch(() => undefined);
    } catch (e) {
      toast(api.errorMessage(e));
    } finally {
      busy = false;
    }
    if (!destroyed) renderBody(true);
  }

  function computeSig(): string {
    const tasks = ctx.getState().downloads || [];
    return JSON.stringify(tasks.map((t) => [tid(t), t.state, Math.round((t.received || 0) / 65536), t.error || '', t.total])) + '|' + Array.from(collapsed).join(',');
  }

  function smallBtn(label: string, onClick: () => void, opts?: { danger?: boolean; primary?: boolean }): HTMLElement {
    return h(
      'button',
      {
        type: 'button',
        class: opts?.primary ? 'btn btn-tonal' : 'text-btn',
        disabled: busy,
        style:
          'padding:5px 10px;font-size:12.5px;border-radius:8px;white-space:nowrap;cursor:pointer;line-height:1.3;' +
          (opts?.danger ? 'color:#d32f2f;' : ''),
        onclick: onClick,
      },
      label,
    );
  }

  function renderTaskRow(task: DownloadTask, isLast: boolean): HTMLElement {
    const st = stateLabel(task);
    const pct = task.total > 0 ? Math.min(100, Math.max(0, (task.received / task.total) * 100)) : task.state === 'DONE' ? 100 : 0;
    const cover = coverImg(task.track.coverUrl || null);
    cover.style.width = '44px';
    cover.style.height = '44px';
    cover.style.borderRadius = '8px';
    cover.style.flexShrink = '0';

    const sizeText = task.total > 0
      ? `${formatBytes(task.received || 0)} / ${formatBytes(task.total)}`
      : formatBytes(task.received || 0);

    const actions: Node[] = [];
    if (task.state === 'DONE') {
      actions.push(
        smallBtn('播放', () => void runAction(() => ctx.playSingle(task.track)), { primary: true }),
        smallBtn('打开位置', () => void runAction(() => api.revealDownloadFolder(task.path))),
      );
    } else if (task.state === 'PAUSED' || task.state === 'FAILED') {
      actions.push(smallBtn('继续', () => void runAction(() => api.resumeDownloads([tid(task)])), { primary: true }));
    } else {
      actions.push(smallBtn('暂停', () => void runAction(() => api.pauseDownloads([tid(task)]))));
    }
    actions.push(
      smallBtn('删除', () => {
        void confirmDialog('删除下载', `确定删除「${task.track.title}」的下载任务吗？已下载的文件也会一并删除。`).then((ok) => {
          if (ok) void runAction(() => api.removeDownloads([tid(task)]));
        });
      }, { danger: true }),
    );

    return h(
      'div',
      {
        style: 'display:flex;align-items:center;gap:18px;padding:12px 4px;' + (isLast ? '' : 'border-bottom:1px solid var(--hairline);'),
      },
      h('div', { style: 'flex:1;min-width:0;display:flex;align-items:center;gap:12px;' },
        cover,
        h('div', { style: 'flex:1;min-width:0;display:flex;flex-direction:column;gap:3px;' },
          h('div', { style: 'font-size:14px;font-weight:600;color:var(--text);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: task.track.title }),
          h('div', { style: 'font-size:12px;color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: `${[task.track.artist, sizeText].filter(Boolean).join(' · ')}` }),
          task.error ? h('div', { style: 'font-size:11.5px;color:#d32f2f;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', title: task.error, text: task.error }) : null,
        ),
      ),
      h('div', { style: 'width:200px;flex:0 1 200px;min-width:120px;display:flex;flex-direction:column;gap:5px;' },
        h('div', { style: 'height:5px;border-radius:3px;background:var(--card-2);overflow:hidden;' },
          h('div', { style: `height:100%;border-radius:3px;width:${pct.toFixed(1)}%;background:${task.state === 'FAILED' ? '#d32f2f' : 'var(--primary)'};transition:width .3s;` }),
        ),
        h('div', { style: 'font-size:11px;color:var(--muted);text-align:right;', text: `${Math.round(pct)}%` }),
      ),
      h('div', { style: 'flex-shrink:0;display:flex;flex-direction:row;align-items:center;gap:6px;flex-wrap:nowrap;' },
        h('span', {
          style: `font-size:12px;font-weight:500;padding:4px 10px;border-radius:999px;color:${st.color};background:${st.bg};white-space:nowrap;margin-right:4px;`,
          text: st.text,
        }),
        ...actions,
      ),
    );
  }

  function renderBody(preserveScroll = false) {
    if (destroyed) return;
    const scrollTop = preserveScroll ? el.scrollTop : 0;
    const state = ctx.getState();
    const tasks = state.downloads || [];
    const doneCount = tasks.filter((t) => t.state === 'DONE').length;
    const undoneCount = tasks.length - doneCount;
    const nonDoneIds = tasks.filter((t) => t.state !== 'DONE').map(tid);
    const activeIds = tasks.filter((t) => t.state === 'QUEUED' || t.state === 'RUNNING').map(tid);

    const header = h(
      'div',
      { class: 'card', style: 'padding:16px 20px;border-radius:16px;background:var(--card);margin-bottom:16px;display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap;' },
      h('div', { style: 'display:flex;align-items:baseline;gap:14px;' },
        h('div', { style: 'font-size:18px;font-weight:700;color:var(--text);', text: `已下载 ${doneCount} · 未完成 ${undoneCount}` }),
        h('span', { style: 'font-size:13px;color:var(--muted);', text: `总占用 ${formatBytes(state.downloadsTotalBytes || 0)}` }),
      ),
      h('div', { style: 'display:flex;gap:8px;flex-wrap:wrap;align-items:center;' },
        h('button', {
          type: 'button',
          class: 'btn btn-primary',
          style: 'font-size:13px;padding:8px 16px;min-height:36px;',
          disabled: busy || nonDoneIds.length === 0,
          onclick: () => void runAction(() => api.resumeDownloads(nonDoneIds)),
        }, '全部开始'),
        h('button', {
          type: 'button',
          class: 'btn btn-secondary',
          style: 'font-size:13px;padding:8px 16px;min-height:36px;',
          disabled: busy || activeIds.length === 0,
          onclick: () => void runAction(() => api.pauseDownloads(activeIds)),
        }, '全部暂停'),
        h('button', {
          type: 'button',
          class: 'btn btn-secondary',
          style: 'font-size:13px;padding:8px 16px;min-height:36px;',
          onclick: () => {
            void confirmDialog('清理已完成', '确定移除所有已完成的下载记录吗？（不会删除已下载的文件）').then((ok) => {
              if (ok) void runAction(() => api.clearFinishedDownloads());
            });
          },
        }, '清理已完成'),
        h('button', {
          type: 'button',
          class: 'btn btn-tonal',
          style: 'font-size:13px;padding:8px 16px;min-height:36px;display:flex;align-items:center;gap:5px;',
          onclick: () => {
            void api.revealDownloadFolder().catch((e) => toast(api.errorMessage(e)));
          },
        }, icon('folderOpen', 16), '打开下载目录'),
      ),
    );

    const groups = new Map<string, DownloadTask[]>();
    for (const t of tasks) {
      const key = (t.track.album || '').trim() || '未分专辑';
      const arr = groups.get(key);
      if (arr) arr.push(t);
      else groups.set(key, [t]);
    }

    const groupNodes: Node[] = [];
    for (const [albumName, list] of groups) {
      const isCollapsed = collapsed.has(albumName);
      const groupDone = list.filter((t) => t.state === 'DONE').length;
      const groupNonDone = list.filter((t) => t.state !== 'DONE').map(tid);
      const groupActive = list.filter((t) => t.state === 'QUEUED' || t.state === 'RUNNING').map(tid);

      const inner = h('div', { style: isCollapsed ? 'display:none;' : '' });
      if (!isCollapsed) {
        list.forEach((t, idx) => inner.append(renderTaskRow(t, idx === list.length - 1)));
      }

      const card = h(
        'div',
        { class: 'card', style: 'border-radius:16px;background:var(--card);margin-bottom:14px;padding:12px 20px;' },
        h(
          'div',
          { style: 'display:flex;align-items:center;justify-content:space-between;gap:12px;' },
          h('div', { style: 'display:flex;align-items:center;gap:10px;cursor:pointer;min-width:0;flex:1;', onclick: () => { if (isCollapsed) collapsed.delete(albumName); else collapsed.add(albumName); renderBody(true); } },
            h('span', { style: 'display:flex;color:var(--muted);transition:transform .15s;transform:' + (isCollapsed ? 'rotate(-90deg)' : 'none') + ';' }, icon('chevronDown', 18)),
            h('div', { style: 'font-size:15px;font-weight:700;color:var(--text);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;', text: albumName }),
            h('span', { style: 'font-size:12.5px;color:var(--muted);flex-shrink:0;', text: `共 ${list.length} 项 · 已完成 ${groupDone}` }),
          ),
          h('div', { style: 'display:flex;gap:6px;flex-shrink:0;' },
            smallBtn('全部继续', () => void runAction(() => api.resumeDownloads(groupNonDone)), { primary: true }),
            smallBtn('全部暂停', () => void runAction(() => api.pauseDownloads(groupActive))),
          ),
        ),
        inner,
      );
      groupNodes.push(card);
    }

    body.replaceChildren(header, ...(tasks.length ? groupNodes : [emptyBlock('暂无下载任务，去专辑页或播放页添加下载吧')]));
    if (preserveScroll) el.scrollTop = scrollTop;
  }

  lastSig = computeSig();
  renderBody();
  const timer = window.setInterval(() => {
    if (destroyed) return;
    const sig = computeSig();
    if (sig !== lastSig) {
      lastSig = sig;
      renderBody(true);
    }
  }, 1000);

  return {
    el,
    destroy() {
      destroyed = true;
      window.clearInterval(timer);
    },
  };
}
