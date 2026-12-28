import * as api from '../api';
import type { AccountSummary, AppSettings, DownloadOptionsDto, PageContext, PageHandle } from '../types';
import {
  chipGroup,
  confirmDialog,
  formatBytes,
  h,
  icon,
  settingGroup,
  settingRow,
  settingSwitchRow,
  showDialog,
  showSheet,
  toast,
} from '../components';

type SubPage = 'account' | 'playback' | 'download' | 'media' | 'appearance' | 'dev';

const MENU_ITEMS: { key: SubPage; label: string; desc: string }[] = [
  { key: 'account', label: '账号与听时', desc: '账号列表、Cookie / 短信登录与听时领取' },
  { key: 'playback', label: '播放设置', desc: '音质、倍速、跳过头尾与下载联动' },
  { key: 'download', label: '下载', desc: '下载目录、命名规则与并发数量' },
  { key: 'media', label: '媒体处理', desc: '下载格式、MP3 转码与标签封面嵌入' },
  { key: 'appearance', label: '外观与听过', desc: '主题、种子色与听过页签顺序' },
  { key: 'dev', label: '开发者与日志', desc: '运行日志、备份恢复与缓存清理' },
];

const LISTENING_LABELS: Record<string, string> = {
  history: '历史',
  favorites: '收藏',
  updates: '听更新',
  subscriptions: '订阅',
  bookmarks: '书签',
};
const DEFAULT_LISTENING_ORDER = ['history', 'favorites', 'updates', 'subscriptions', 'bookmarks'];

function formatSeconds(sec: number | null | undefined): string {
  if (sec === null || sec === undefined || !Number.isFinite(sec)) return '未查询';
  const neg = sec < 0;
  const s0 = Math.abs(Math.floor(sec));
  const hours = Math.floor(s0 / 3600);
  const mins = Math.floor((s0 % 3600) / 60);
  const rest = s0 % 60;
  let text = '';
  if (hours > 0) text = `${hours} 小时 ${mins} 分`;
  else if (mins > 0) text = `${mins} 分 ${rest} 秒`;
  else text = `${rest} 秒`;
  return neg ? `欠时 ${text}` : text;
}

export function renderSettingsPage(ctx: PageContext): PageHandle {
  const el = h('div', { class: 'page-scroll', style: 'padding-top:16px;padding-left:24px;padding-right:24px;box-sizing:border-box;width:100%;' });
  const menuCard = h('div', { class: 'settings-menu card', style: 'padding:8px;display:flex;flex-direction:column;gap:4px;border-radius:16px;background:var(--card);position:sticky;top:8px;' });
  const menuVersion = h('div', { style: 'font-size:11.5px;color:var(--muted);padding:12px 12px 8px;border-top:1px solid var(--hairline);margin-top:8px;line-height:1.5;' });
  const panel = h('div', { class: 'settings-panel', style: 'min-width:0;width:100%;max-width:820px;' });
  const layout = h(
    'div',
    { class: 'settings-layout', style: 'display:grid;grid-template-columns:210px minmax(0,1fr);gap:24px;align-items:start;' },
    menuCard,
    panel,
  );
  el.append(layout);

  let sub: SubPage = 'account';
  let destroyed = false;
  let accountsGrid: HTMLElement | null = null;
  let lastAccSig = '';
  let lastQuotaSig = '';
  const quotaValueRef: { el: HTMLElement | null } = { el: null };

  async function applySetting(fn: () => Promise<unknown>, refresh = true) {
    try {
      await fn();
      if (refresh) await ctx.refresh().catch(() => undefined);
    } catch (e) {
      toast(api.errorMessage(e));
    }
    if (!destroyed) renderPanel();
  }

  function saveDlOpts(patch: Partial<DownloadOptionsDto>) {
    const next: DownloadOptionsDto = { ...ctx.getState().downloadOptions, ...patch };
    return applySetting(() => api.setDownloadOptions(next));
  }

  function chipBox<T>(title: string, options: { value: T; label: string }[], selected: T, onSelect: (v: T) => void): HTMLElement {
    return h(
      'div',
      { style: 'padding:12px 16px;display:flex;flex-direction:column;gap:10px;' },
      title ? h('div', { style: 'font-size:13px;color:var(--text);font-weight:500;', text: title }) : null,
      chipGroup<T>(options, selected, onSelect),
    );
  }

  function accountCard(acc: AccountSummary): HTMLElement {
    const badge = (text: string, primary = false) =>
      h('span', {
        style: `font-size:10px;padding:2px 6px;border-radius:6px;margin-left:6px;${primary ? 'background:var(--primary);color:#fff;' : 'background:var(--primary-soft);color:var(--primary);'}`,
        text,
      });

    const avatarNode = acc.avatar
      ? h('img', { src: acc.avatar, style: 'width:40px;height:40px;border-radius:50%;object-fit:cover;flex-shrink:0;background:var(--primary-soft);' })
      : h('div', { style: 'width:40px;height:40px;border-radius:50%;flex-shrink:0;display:flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary);font-weight:600;font-size:16px;', text: (acc.nickname || 'U').slice(0, 1) });

    const small = (label: string, onClick: () => void, danger = false) =>
      h('button', {
        type: 'button',
        class: 'text-btn',
        style: `font-size:12px;padding:5px 8px;border-radius:8px;${danger ? 'color:#d32f2f;' : ''}`,
        onclick: onClick,
      }, label);

    return h(
      'div',
      { class: 'card', style: 'padding:14px;border-radius:14px;background:var(--card);border:1px solid var(--hairline);display:flex;flex-direction:column;justify-content:space-between;' },
      h('div', { style: 'display:flex;gap:10px;align-items:center;' },
        avatarNode,
        h('div', { style: 'flex:1;min-width:0;display:flex;flex-direction:column;gap:3px;' },
          h('div', { style: 'font-size:14px;font-weight:600;color:var(--text);display:flex;align-items:center;flex-wrap:wrap;' },
            h('span', { text: acc.nickname || '未命名账号' }),
            ...(acc.isActive ? [badge('当前')] : []),
            ...(acc.isPrimary ? [badge('主账号', true)] : []),
            ...(acc.pending ? [badge('验证中')] : []),
          ),
          h('div', { style: 'font-size:11px;color:var(--muted);', text: `UID：${acc.uid || acc.identity}` }),
          h('div', {
            style: `font-size:12px;color:${acc.debtSeconds > 0 ? '#d32f2f' : 'var(--primary)'};`,
            text: acc.remainingSeconds !== null && acc.remainingSeconds !== undefined ? `剩余 ${formatSeconds(acc.remainingSeconds)}` : '剩余听时：未查询',
          }),
        ),
      ),
      h('div', { style: 'display:flex;justify-content:flex-end;flex-wrap:wrap;gap:2px;margin-top:10px;' },
        ...(!acc.isActive ? [small('切换', () => void applySetting(async () => { await api.switchAccount(acc.identity); toast('已切换账号'); }))] : []),
        ...(!acc.isPrimary ? [small('设为主账号', () => void applySetting(() => api.setPrimaryAccount(acc.identity)))] : []),
        small('改名', () => openRenameDialog(acc)),
        small('退出此账号', () => {
          void confirmDialog('退出登录', `确定退出「${acc.nickname || acc.uid}」的登录吗？`).then((ok) => {
            if (ok) void applySetting(() => api.signOutAccount(acc.identity));
          });
        }),
        small('删除', () => {
          void confirmDialog('删除账号', `将从本机移除账号「${acc.nickname || acc.uid}」及其凭证，确定删除？`).then((ok) => {
            if (ok) void applySetting(async () => { await api.removeAccount(acc.identity); toast('已删除账号'); });
          });
        }, true),
      ),
    );
  }

  function fillAccountsGrid() {
    if (!accountsGrid) return;
    const accounts = ctx.getState().accounts || [];
    if (accounts.length) {
      accountsGrid.replaceChildren(...accounts.map(accountCard));
    } else {
      accountsGrid.replaceChildren(
        h('div', { class: 'card', style: 'grid-column:1 / -1;padding:22px;text-align:center;color:var(--muted);font-size:13px;' }, '尚未添加账号，可通过上方「导入 Cookie」或「手机号短信登录」添加'),
      );
    }
    lastAccSig = JSON.stringify(accounts);
  }

  function openRenameDialog(acc: AccountSummary) {
    const input = h('input', { class: 'text-input', type: 'text', value: acc.nickname || '', placeholder: '输入新的昵称', style: 'width:100%;padding:10px 12px;box-sizing:border-box;margin-bottom:12px;' });
    const dlg = showDialog('修改昵称', h('div', {},
      input,
      h('button', {
        type: 'button',
        class: 'btn btn-primary',
        style: 'width:100%;padding:10px;border-radius:999px;',
        onclick: () => {
          const name = input.value.trim();
          if (!name) {
            toast('昵称不能为空');
            return;
          }
          void api.renameAccount(acc.identity, name).then(async () => {
            dlg.close();
            toast('昵称已修改');
            await ctx.refresh().catch(() => undefined);
            if (!destroyed) fillAccountsGrid();
          }).catch((e) => toast(api.errorMessage(e)));
        },
      }, '保存'),
    ));
  }

  function openCookieSheet() {
    const ta = h('textarea', {
      class: 'text-input',
      placeholder: '粘贴 1&_token=...; 1&_device=... 完整 Cookie',
      style: 'width:100%;min-height:130px;box-sizing:border-box;padding:10px;font-size:12px;resize:vertical;margin-bottom:12px;',
    });
    const btn = h('button', {
      type: 'button',
      class: 'btn btn-primary',
      style: 'width:100%;padding:11px;border-radius:999px;',
      onclick: () => {
        const text = ta.value.trim();
        if (!text) {
          toast('请先粘贴完整 Cookie');
          return;
        }
        btn.disabled = true;
        void api.importCookie(text).then(async () => {
          sheet.close();
          toast('登录成功');
          await ctx.refresh().catch(() => undefined);
          if (!destroyed && sub === 'account') renderPanel();
        }).catch((e) => {
          btn.disabled = false;
          toast(api.errorMessage(e));
        });
      },
    }, '确认导入');
    const sheet = showSheet('导入 Cookie 添加账号', h('div', { style: 'min-width:360px;max-width:80vw;' }, ta, btn));
  }

  function openDiagnostics() {
    const pre = h('pre', { style: 'max-height:58vh;min-width:480px;max-width:78vw;overflow:auto;white-space:pre-wrap;word-break:break-word;font-size:12px;background:var(--card);padding:12px;border-radius:10px;margin:0;' }, '正在获取诊断信息…');
    showDialog('额度诊断', pre);
    void api.quotaDiagnostics().then((txt) => {
      pre.textContent = txt || '暂无诊断信息';
    }).catch((e) => {
      pre.textContent = api.errorMessage(e);
    });
  }

  function quotaText(): string {
    const q = ctx.getState().quotaRemaining;
    return q !== null && q !== undefined ? formatSeconds(q) : '未查询';
  }

  function accountView(): Node[] {
    const s = ctx.getState().settings;
    accountsGrid = h('div', {
      style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:14px;margin-bottom:16px;',
    });
    fillAccountsGrid();

    const quotaRow = settingRow('当前剩余听时', '当前活跃账号可用听时', quotaText(), () => void applySetting(async () => { const n = await api.queryQuota(); toast(`当前剩余 ${formatSeconds(n)}`); }));
    quotaValueRef.el = quotaRow.querySelector('.setting-row-value') as HTMLElement | null;
    lastQuotaSig = quotaText();

    return [
      h('div', { style: 'display:flex;gap:10px;flex-wrap:wrap;margin-bottom:14px;' },
        h('button', { type: 'button', class: 'btn btn-primary', style: 'border-radius:999px;padding:10px 18px;', onclick: openCookieSheet }, '导入 Cookie 添加账号'),
        h('button', {
          type: 'button',
          class: 'btn btn-secondary',
          style: 'border-radius:999px;padding:10px 18px;',
          onclick: () => window.dispatchEvent(new CustomEvent('yueting-open-sms-login')),
        }, '手机号短信登录'),
        h('button', { type: 'button', class: 'btn btn-tonal', style: 'border-radius:999px;padding:10px 18px;', onclick: () => void applySetting(async () => { await api.syncProfile(); toast('资料已同步'); }) }, '同步资料'),
      ),
      accountsGrid,
      settingGroup('听时与额度', [
        quotaRow,
        chipBox('额度操作', [
          { value: 'query', label: '查询时长' },
          { value: 'claim', label: '单次领取' },
          { value: 'resume', label: '恢复领取任务' },
          { value: 'diag', label: '额度诊断' },
        ], '', (v) => {
          if (v === 'query') void applySetting(async () => { const n = await api.queryQuota(); toast(`当前剩余 ${formatSeconds(n)}`); });
          else if (v === 'claim') void applySetting(async () => { const msg = await api.claimRewardOnce(); toast(msg || '领取完成'); });
          else if (v === 'resume') void applySetting(async () => { const msg = await api.resumeRewards(); toast(msg || '已恢复领取任务'); });
          else if (v === 'diag') openDiagnostics();
        }),
        settingSwitchRow('自动领取', '自动执行听时领取任务', s.autoClaim, (v) => void applySetting(() => api.setAutoClaim(v))),
      ]),
    ];
  }

  function playbackView(): Node[] {
    const s: AppSettings = ctx.getState().settings;
    const introIn = h('input', { type: 'number', class: 'text-input', min: 0, max: 3600, value: s.introSeconds, style: 'width:90px;padding:8px;' });
    const outroIn = h('input', { type: 'number', class: 'text-input', min: 0, max: 3600, value: s.outroSeconds, style: 'width:90px;padding:8px;' });
    return [
      settingGroup('音质与倍速', [
        chipBox('默认音质', [
          { value: 'auto', label: '自动' },
          { value: 'm4a_128', label: 'M4A 128' },
          { value: 'm4a_64', label: 'M4A 64' },
          { value: 'mp3_64', label: 'MP3 64' },
          { value: 'mp3_32', label: 'MP3 32' },
        ], s.quality, (v) => void applySetting(() => api.setQuality(v))),
        chipBox('默认倍速', [
          { value: 0.75, label: '0.75x' },
          { value: 1.0, label: '1.0x' },
          { value: 1.25, label: '1.25x' },
          { value: 1.5, label: '1.5x' },
          { value: 2.0, label: '2.0x' },
        ], s.speed, (v) => void applySetting(() => api.setSpeed(v))),
      ]),
      settingGroup('跳过头尾', [
        settingSwitchRow('开启跳过头尾', '播放时自动跳过片头与片尾', s.skipTrim, (v) => void applySetting(() => api.setSkipTrim(v, s.skipMode, s.introSeconds, s.outroSeconds))),
        chipBox('跳过模式', [
          { value: 'smart', label: '智能' },
          { value: 'manual', label: '手动' },
        ], s.skipMode, (v) => void applySetting(() => api.setSkipTrim(s.skipTrim, v, s.introSeconds, s.outroSeconds))),
        h('div', { style: 'padding:10px 16px;display:flex;flex-direction:column;gap:12px;' },
          h('div', { style: 'display:flex;align-items:center;gap:12px;font-size:13px;color:var(--text);flex-wrap:wrap;' },
            h('span', { text: '片头秒数' }), introIn,
            h('span', { text: '片尾秒数' }), outroIn,
          ),
          h('button', {
            type: 'button',
            class: 'btn btn-tonal',
            style: 'align-self:flex-start;border-radius:999px;padding:8px 16px;',
            onclick: () => {
              const introSec = Math.max(0, Math.min(3600, Math.round(Number(introIn.value) || 0)));
              const outroSec = Math.max(0, Math.min(3600, Math.round(Number(outroIn.value) || 0)));
              void applySetting(async () => {
                await api.setSkipTrim(s.skipTrim, s.skipMode, introSec, outroSec);
                toast('跳过头尾已保存');
              });
            },
          }, '保存跳过头尾'),
        ),
      ]),
      settingGroup('播放联动', [
        settingSwitchRow('封面弹幕', '在播放封面显示弹幕内容', s.danmaku, (v) => void applySetting(() => api.setDanmaku(v))),
        settingSwitchRow('暂停播放时暂停当前集下载', '避免播放与下载抢占网络带宽', s.pauseDownloadWithPlayback, (v) => void applySetting(() => api.setPauseDownloadWithPlayback(v))),
        settingSwitchRow('定时结束后继续下载', '睡眠定时停止播放后后台继续下载任务', s.continueDownloadAfterSleep, (v) => void applySetting(() => api.setContinueDownloadAfterSleep(v))),
        settingSwitchRow('云端历史同步', '同步播放历史到云端账号', s.historySync, (v) => void applySetting(() => api.setHistorySync(v))),
      ]),
    ];
  }

  function downloadView(): Node[] {
    const opts: DownloadOptionsDto = ctx.getState().downloadOptions;
    const tplInput = h('input', { type: 'text', class: 'text-input', value: opts.nameTemplate || '', style: 'width:100%;box-sizing:border-box;padding:10px 12px;' });
    return [
      settingGroup('下载位置', [
        h('div', { style: 'padding:12px 16px;display:flex;align-items:center;justify-content:space-between;gap:16px;flex-wrap:wrap;' },
          h('div', { style: 'min-width:0;flex:1;display:flex;flex-direction:column;gap:4px;' },
            h('div', { style: 'font-size:13.5px;color:var(--text);font-weight:500;word-break:break-all;', text: `当前目录：${opts.folderPath || opts.defaultDir || '默认目录'}` }),
            opts.folderPath ? h('div', { style: 'font-size:12px;color:var(--muted);word-break:break-all;', text: `默认下载地址：${opts.defaultDir || '系统默认目录'}` }) : null,
          ),
          h('button', {
            type: 'button',
            class: 'btn btn-tonal',
            style: 'border-radius:999px;padding:8px 16px;flex-shrink:0;',
            onclick: () => {
              void api.pickDownloadFolder().then(async (p) => {
                if (p) {
                  toast('下载位置已更新');
                  await ctx.refresh().catch(() => undefined);
                  if (!destroyed) renderPanel();
                }
              }).catch((e) => toast(api.errorMessage(e)));
            },
          }, '选择文件夹'),
        ),
      ]),
      settingGroup('文件与命名', [
        settingSwitchRow('按专辑建立文件夹', '每个专辑单独保存到独立子文件夹', opts.albumFolder, (v) => void saveDlOpts({ albumFolder: v })),
        settingSwitchRow('下载专辑封面', '下载时同时保存专辑封面图片', opts.downloadCover, (v) => void saveDlOpts({ downloadCover: v })),
        settingSwitchRow('生成 Audiobookshelf 元数据', '生成 metadata.json 以便 ABS 媒体库识别', opts.absMetadata, (v) => void saveDlOpts({ absMetadata: v })),
        h('div', { style: 'padding:12px 16px;display:flex;flex-direction:column;gap:8px;' },
          h('div', { style: 'font-size:13px;color:var(--text);font-weight:500;', text: '文件名格式' }),
          tplInput,
          h('div', { style: 'font-size:11.5px;color:var(--muted);line-height:1.5;', text: '可用变量：{number} {order} {episode} {order:4} {title} {album} {artist}' }),
          h('button', {
            type: 'button',
            class: 'btn btn-tonal',
            style: 'align-self:flex-start;border-radius:999px;padding:8px 16px;margin-top:2px;',
            onclick: () => {
              const t = tplInput.value.trim();
              if (!t) {
                toast('文件名格式不能为空');
                return;
              }
              void saveDlOpts({ nameTemplate: t }).then(() => {
                toast('文件名格式已保存');
              });
            },
          }, '保存文件名格式'),
        ),
      ]),
      settingGroup('并发下载', [
        chipBox('同时下载数量', [
          { value: 1, label: '1 集' },
          { value: 2, label: '2 集' },
          { value: 3, label: '3 集' },
        ], opts.parallelism || 1, (v) => void saveDlOpts({ parallelism: v })),
      ]),
    ];
  }

  function mediaView(): Node[] {
    const opts: DownloadOptionsDto = ctx.getState().downloadOptions;
    return [
      settingGroup('下载格式', [
        chipBox('保存格式', [
          { value: 'original', label: '原始格式' },
          { value: 'mp3', label: 'MP3' },
        ], opts.format || 'original', (v) => void saveDlOpts({ format: v })),
        chipBox('MP3 码率（仅转码 MP3 时生效）', [
          { value: 32, label: '32K' },
          { value: 64, label: '64K' },
          { value: 96, label: '96K' },
          { value: 128, label: '128K' },
          { value: 192, label: '192K' },
        ], opts.mp3Bitrate || 64, (v) => void saveDlOpts({ mp3Bitrate: v })),
      ]),
      settingGroup('标签与封面', [
        settingSwitchRow('嵌入标签', '写入标题、艺术家、专辑等音频标签', opts.embedTags, (v) => void saveDlOpts({ embedTags: v })),
        settingSwitchRow('嵌入封面', '将封面图片写入音频文件内部', opts.embedCover, (v) => void saveDlOpts({ embedCover: v })),
      ]),
    ];
  }

  function appearanceView(): Node[] {
    const s = ctx.getState().settings;
    const swatches = [
      { hex: '#0A84FF', num: 0xff0a84ff },
      { hex: '#6750A4', num: 0xff6750a4 },
      { hex: '#1A73E8', num: 0xff1a73e8 },
      { hex: '#0F9D58', num: 0xff0f9d58 },
      { hex: '#E91E63', num: 0xffe91e63 },
      { hex: '#FF5722', num: 0xffff5722 },
      { hex: '#009688', num: 0xff009688 },
      { hex: '#3F51B5', num: 0xff3f51b5 },
    ];
    const currentOrder = (s.listeningTabOrder?.length ? s.listeningTabOrder : [...DEFAULT_LISTENING_ORDER]).filter((k) => LISTENING_LABELS[k]);

    const move = (idx: number, delta: number) => {
      const nextIdx = idx + delta;
      if (nextIdx < 0 || nextIdx >= currentOrder.length) return;
      const next = [...currentOrder];
      const tmp = next[idx];
      next[idx] = next[nextIdx];
      next[nextIdx] = tmp;
      void applySetting(() => api.setListeningTabOrder(next));
    };

    return [
      settingGroup('主题', [
        chipBox('主题模式', [
          { value: 'system', label: '跟随系统' },
          { value: 'light', label: '浅色' },
          { value: 'dark', label: '深色' },
        ], s.themeMode || 'system', (v) => void applySetting(() => api.setThemeMode(v))),
        h('div', { style: 'padding:8px 16px 14px;display:flex;align-items:center;gap:14px;flex-wrap:wrap;' },
          h('div', { style: 'font-size:13px;color:var(--text);font-weight:500;', text: '种子色' }),
          h('div', { style: 'display:flex;gap:12px;flex-wrap:wrap;' },
            ...swatches.map((sw) =>
              h('button', {
                type: 'button',
                title: sw.hex,
                style: `width:32px;height:32px;border-radius:50%;border:none;cursor:pointer;background:${sw.hex};${s.seedColor === sw.num ? 'box-shadow:0 0 0 3px var(--card),0 0 0 5px var(--primary);' : ''}`,
                onclick: () => void applySetting(() => api.setSeedColor(sw.num)),
              }),
            ),
          ),
        ),
      ]),
      settingGroup('听过页签顺序', [
        ...currentOrder.map((key, idx) =>
          h('div', { style: 'display:flex;align-items:center;justify-content:space-between;padding:10px 16px;' },
            h('span', { style: 'font-size:14px;color:var(--text);', text: LISTENING_LABELS[key] || key }),
            h('div', { style: 'display:flex;gap:6px;' },
              h('button', { type: 'button', class: 'icon-btn', disabled: idx === 0, title: '上移', onclick: () => move(idx, -1) }, icon('arrowUp', 16)),
              h('button', { type: 'button', class: 'icon-btn', disabled: idx === currentOrder.length - 1, title: '下移', onclick: () => move(idx, 1) }, icon('arrowDown', 16)),
            ),
          ),
        ),
        h('div', { style: 'padding:8px 16px 12px;display:flex;justify-content:flex-end;' },
          h('button', { type: 'button', class: 'text-btn', style: 'font-size:12px;', onclick: () => void applySetting(() => api.setListeningTabOrder([...DEFAULT_LISTENING_ORDER])) }, '恢复默认顺序'),
        ),
      ]),
    ];
  }

  function openLogsSheet() {
    const pre = h('pre', { style: 'max-height:55vh;min-width:560px;max-width:80vw;overflow:auto;font-size:11.5px;white-space:pre-wrap;word-break:break-word;background:var(--card);padding:12px;border-radius:8px;margin:0;color:var(--text);' }, '正在读取日志…');
    const refreshLogs = async () => {
      try {
        const logs = await api.getLogs();
        pre.textContent = (logs || []).join('\n') || '暂无日志';
        pre.scrollTop = pre.scrollHeight;
      } catch (e) {
        pre.textContent = api.errorMessage(e);
      }
    };
    const content = h(
      'div',
      { style: 'display:flex;flex-direction:column;gap:10px;' },
      h('div', { style: 'display:flex;gap:8px;flex-wrap:wrap;' },
        h('button', { type: 'button', class: 'btn btn-tonal', style: 'font-size:12px;padding:6px 12px;', onclick: () => void refreshLogs() }, '刷新'),
        h('button', {
          type: 'button',
          class: 'btn btn-secondary',
          style: 'font-size:12px;padding:6px 12px;',
          onclick: () => {
            void api.clearLogs().then(() => { pre.textContent = '日志已清空'; }).catch((e) => toast(api.errorMessage(e)));
          },
        }, '清空'),
        h('button', {
          type: 'button',
          class: 'btn btn-primary',
          style: 'font-size:12px;padding:6px 12px;',
          onclick: () => {
            void api.exportLogs().then((p) => toast(`日志已导出：${p}`)).catch((e) => toast(api.errorMessage(e)));
          },
        }, '导出日志'),
      ),
      pre,
    );
    showSheet('运行日志', content, { maxHeight: '75vh' });
    void refreshLogs();
  }

  function devView(): Node[] {
    return [
      settingGroup('日志与缓存', [
        settingRow('查看运行日志', '查看、导出或清空应用运行日志', '', openLogsSheet),
        settingRow('清理音频缓存', '清理试听或在线播放产生的缓存文件', '', () => void applySetting(async () => { const freed = await api.clearAudioCache(); toast(`已释放 ${formatBytes(freed || 0)}`); })),
      ]),
      settingGroup('备份与恢复', [
        settingRow('导出备份', '导出设置、账号凭证等数据到文件', '', () => void applySetting(async () => { const p = await api.exportBackup(); toast(`备份已保存到 ${p}`); }, false)),
        settingRow('导入备份', '从备份文件恢复设置与账号数据', '', () => {
          void confirmDialog('导入备份', '导入备份会覆盖当前相关设置与数据，建议先导出备份。确定继续？').then((ok) => {
            if (!ok) return;
            void applySetting(async () => {
              const msg = await api.importBackup();
              toast(msg || '备份导入成功');
            });
          });
        }),
      ]),
      settingGroup('关于', [
        settingRow('YueTing Windows', '喜马拉雅听书客户端', ctx.getState().appVersion || '0.1.0', () => undefined),
      ]),
    ];
  }

  function renderMenu() {
    const itemBtns = MENU_ITEMS.map((m) => {
      const sel = m.key === sub;
      return h(
        'button',
        {
          type: 'button',
          class: `settings-menu-item${sel ? ' selected' : ''}`,
          style:
            'width:100%;text-align:left;border:none;cursor:pointer;padding:10px 14px;border-radius:10px;font-size:14px;transition:background .14s;' +
            (sel ? 'background:var(--primary-soft);color:var(--primary);font-weight:600;' : 'background:transparent;color:var(--text);font-weight:500;'),
          onclick: () => {
            if (sub === m.key) return;
            sub = m.key;
            renderMenu();
            renderPanel();
            el.scrollTop = 0;
          },
        },
        m.label,
      );
    });
    menuCard.replaceChildren(...itemBtns, menuVersion);
    menuVersion.textContent = `关于 YueTing · ${ctx.getState().appVersion || '0.1.0'}`;
  }

  function renderPanel() {
    if (destroyed) return;
    const top = el.scrollTop;
    accountsGrid = null;
    quotaValueRef.el = null;
    const meta = MENU_ITEMS.find((m) => m.key === sub)!;
    const content =
      sub === 'account' ? accountView() :
      sub === 'playback' ? playbackView() :
      sub === 'download' ? downloadView() :
      sub === 'media' ? mediaView() :
      sub === 'appearance' ? appearanceView() :
      devView();
    panel.replaceChildren(
      h('div', { style: 'margin-bottom:16px;' },
        h('div', { style: 'font-size:20px;font-weight:700;color:var(--text);', text: meta.label }),
        h('div', { style: 'font-size:13px;color:var(--muted);margin-top:4px;', text: meta.desc }),
      ),
      ...content,
    );
    el.scrollTop = top;
  }

  renderMenu();
  renderPanel();

  // Poll account/quota changes locally without rebuilding panel inputs.
  const timer = window.setInterval(() => {
    if (destroyed || sub !== 'account') return;
    const st = ctx.getState();
    const sig = JSON.stringify(st.accounts || []);
    if (sig !== lastAccSig && accountsGrid && accountsGrid.isConnected) {
      fillAccountsGrid();
    }
    const q = quotaText();
    if (q !== lastQuotaSig && quotaValueRef.el && quotaValueRef.el.isConnected) {
      quotaValueRef.el.textContent = q;
      lastQuotaSig = q;
    }
  }, 1500);

  return {
    el,
    destroy() {
      destroyed = true;
      window.clearInterval(timer);
    },
  };
}
