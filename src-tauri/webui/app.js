const $ = selector => document.querySelector(selector);
const view = $('#view');
const dialog = $('#dialog');
const dialogBody = $('#dialog-body');

const nav = { overview: '概览', queue: '任务队列', gallery: '媒体画廊', history: '运行历史' };
const tabs = { archive: '归档', gallery: '画廊', failures: '失败项', data: '数据', export: '导出' };
const icons = { overview: 'overview', queue: 'queue', gallery: 'image', history: 'history' };
const mediaTypes = { image: '图片', video: '视频', gif: 'GIF', text: '纯文字', text_tweets: '纯文字' };
const scopes = { images: '图片', videos: '视频', gifs: 'GIF', text_tweets: '纯文字', all: '整个账号' };
const modes = { full: '全量', incremental: '增量', retry: '重试' };
const kinds = { archive: '归档', export: '导出', verify: '校验', layout: '整理', import: '导入' };
// 服务端实际产生的终态：归档、导出、整理、导入的历史结果与队列条目状态。
const outcomes = {
  completed: '已完成', completed_with_issues: '已完成 · 有异常', updated: '已更新', retried: '已重试',
  date_range: '已覆盖日期范围', incomplete: '未完成', stopped: '已停止', authentication: '认证失效，已停止',
  rate_limit: '限流', rate_limited: '限流', cancelled: '已取消', failed: '失败',
  running: '运行中', queued: '等待中'
};

const state = {
  route: 'overview', account: '', tab: 'archive', accounts: [],
  preferences: { theme: 'system', page_size: 50, gallery_page_size: 48, selected_account: null },
  ready: false, shutdown: false, jobs: {}, settings: new Map(), preferenceWrites: new Map(), confirmedPreferences: {},
  libraryError: '',
  gallery: { account: '', media_type: 'all', q: '', date_start: '', date_end: '', sort: 'newest' },
  history: { account: '', kind: '' }, failures: new Map(), exportForms: new Map()
};
const endpoints = { archive: '/api/archive/status', queue: '/api/queue', export: '/api/export/status', layout: '/api/layout/status', legacy: '/api/legacy/status' };
const formatter = new Intl.NumberFormat('zh-CN');
const number = value => formatter.format(Number(value) || 0);
const list = value => Array.isArray(value) ? value : [];
const epoch = () => Date.now() / 1000;
const handle = value => String(value ?? '').trim().replace(/^@/, '').toLowerCase();
const sameAccount = (a, b) => Boolean(a && b && handle(a) === handle(b));
const pathFor = (name, action) => '/api/accounts/' + encodeURIComponent(name) + '/' + action;
const requestURL = (path, params) => path + '?' + new URLSearchParams(params);
const errorText = error => typeof error === 'string' ? error : [error?.message, error?.suggestion].filter(Boolean).join(' ');
const activeAccount = () => state.accounts.find(account => sameAccount(account.screen_name, state.account));

let accountsRev = 0;
const accountFilter = { revision: -1, query: null, matches: [] };

// 账号列表只在读入时归一化一次名称，轮询时按（账号版本, 查询）复用过滤结果。
function setAccounts(rows) {
  state.accounts = list(rows).map(row => {
    row.norm = handle(row.screen_name);
    row.normDisplay = handle(row.display_name);
    return row;
  });
  accountsRev += 1;
  return state.accounts;
}

function filterAccounts(query) {
  if (accountFilter.revision !== accountsRev) {
    accountFilter.revision = accountsRev;
    accountFilter.query = null;
  }
  if (accountFilter.query !== query) {
    accountFilter.query = query;
    accountFilter.matches = query
      ? state.accounts.filter(row => row.norm.includes(query) || row.normDisplay.includes(query))
      : state.accounts;
  }
  return accountFilter.matches;
}

function el(tag, className, ...children) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  for (const child of children.flat()) {
    if (child == null || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

// 同值短路：每 600ms 的轮询只改真正变化的属性，避免重复写 DOM 触发样式重算。
function setText(node, value) {
  if (node.textContent !== value) node.textContent = value;
}

function setDisabled(node, value) {
  if (node.disabled !== value) node.disabled = value;
}

function setHidden(node, value) {
  if (node.hidden !== value) node.hidden = value;
}

function icon(name) {
  const namespace = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(namespace, 'svg');
  const use = document.createElementNS(namespace, 'use');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('aria-hidden', 'true');
  use.setAttribute('href', '#i-' + name);
  svg.append(use);
  return svg;
}

function button(label, onClick, { cls = '', symbol, disabled = false, iconOnly = false, title } = {}) {
  const node = el('button', cls, symbol && icon(symbol), iconOnly ? null : el('span', '', label));
  node.type = 'button';
  node.disabled = disabled;
  if (title || iconOnly) node.title = title || label;
  if (iconOnly) node.setAttribute('aria-label', label);
  node.addEventListener('click', onClick);
  return node;
}

function select(options, value, onChange, label) {
  const control = el('select', '', Object.entries(options).map(([key, text]) => {
    const option = el('option', '', text);
    option.value = key;
    return option;
  }));
  control.value = value;
  if (label) control.setAttribute('aria-label', label);
  if (onChange) control.addEventListener('change', () => onChange(control.value));
  return control;
}

function input(type, value = '', placeholder = '') {
  const control = el('input');
  control.type = type;
  control.value = value;
  control.placeholder = placeholder;
  return control;
}

function field(label, control, cls = '') {
  return el('label', 'field ' + cls, el('span', '', label), control);
}

function checkbox(label, checked) {
  const control = input('checkbox');
  control.checked = checked;
  return el('label', 'check', control, el('span', '', label));
}

function details(title, ...children) {
  return el('details', '', el('summary', '', title), ...children);
}

function heading(title, description) {
  return el('div', 'page-heading', el('h1', '', title), description && el('p', '', description));
}

function card(title, symbol, anchor) {
  const header = el('header', 'card-heading', el('span', 'card-mark', icon(symbol)), el('h2', '', title));
  header.tabIndex = -1;
  const contents = el('div', 'stack');
  const panel = el('section', 'panel overview-card stack', header, contents);
  if (anchor) panel.id = anchor;
  return [panel, contents];
}

function metrics(entries) {
  return el('dl', 'metrics', entries.map(([label, value, compact]) =>
    el('div', '', el('dt', '', label), el('dd', compact ? 'meta-value' : '', value))));
}

function detailList(entries) {
  return el('dl', 'detail-list', entries.map(([label, value]) => el('div', '', el('dt', '', label), el('dd', '', value))));
}

function makeTable(headers, rows, emptyLabel) {
  if (!rows.length) return el('p', 'empty', emptyLabel);
  const columns = headers.map(label => {
    const th = el('th', '', label);
    th.scope = 'col';
    return th;
  });
  const contents = rows.map(row => el('tr', '', row.map(cell => cell instanceof HTMLTableCellElement ? cell : el('td', '', cell ?? '—'))));
  return el('div', 'table-wrap', el('table', '', el('thead', '', el('tr', '', columns)), el('tbody', '', contents)));
}

function notice(message, failed = false) {
  const node = el('p', failed ? 'notice error' : 'notice', message);
  node.setAttribute('role', failed ? 'alert' : 'status');
  return node;
}

function notify(message, failed = false) {
  if (!message) return;
  const item = el('div', failed ? 'toast error' : 'toast', message);
  const area = $('#notifications');
  area.append(item);
  while (area.childElementCount > 3) area.firstElementChild.remove();
  setTimeout(() => item.remove(), failed ? 8500 : 4200);
}

// 读取失败时的统一重试面板。
function retryPane(error, retry) {
  return el('div', 'stack', notice(errorText(error), true), el('div', 'actions', button('重试', retry)));
}

function bytes(value) {
  let size = Math.max(0, Number(value) || 0);
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return (unit ? size.toFixed(size >= 100 ? 0 : 1) : Math.round(size)) + ' ' + units[unit];
}

function dateTime(value) {
  if (!value) return '—';
  const numeric = Number(value);
  const date = new Date(Number.isFinite(numeric) ? (numeric < 1e12 ? numeric * 1000 : numeric) : value);
  return Number.isNaN(date.getTime()) ? '—' : date.toLocaleString('zh-CN', { hour12: false });
}

function duration(value) {
  const secs = Math.max(0, Math.floor(Number(value) || 0));
  const time = [Math.floor(secs / 3600), Math.floor(secs / 60) % 60, secs % 60];
  return time.map(part => String(part).padStart(2, '0')).join(':');
}

function checkResponse(value) {
  if (value?.ok === false) throw new Error(errorText(value.error) || '操作未完成');
  return value;
}

async function api(path, { method = 'GET', body, signal } = {}) {
  // 调用方未自带信号时默认 30 秒超时，服务端持锁时按钮不会永久停在 disabled。
  const timeout = !signal;
  const options = { method, signal: signal ?? AbortSignal.timeout(30_000), credentials: 'same-origin', cache: 'no-store' };
  if (body !== undefined) {
    options.headers = { 'Content-Type': 'application/json' };
    options.body = JSON.stringify(body);
  }
  let response;
  try {
    response = await fetch(path, options);
  } catch (error) {
    if (timeout && error?.name === 'TimeoutError') throw new Error('本机服务 30 秒未响应，请稍后重试');
    throw error;
  }
  let value;
  try {
    value = await response.json();
  } catch (error) {
    if (error.name === 'AbortError') throw error;
    throw new Error('本机服务返回了无效响应（HTTP ' + response.status + '）');
  }
  if (!response.ok) throw new Error(errorText(value?.error) || '请求失败（HTTP ' + response.status + '）');
  return value;
}

const post = (path, body) => api(path, { method: 'POST', body });
const put = (path, body) => api(path, { method: 'PUT', body });

async function run(control, work, status) {
  if (control?.disabled || state.shutdown) return;
  if (control) {
    control.dataset.working = 'true';
    control.disabled = true;
  }
  const busyDialog = dialog.open && dialog.contains(control) ? dialogBody : null;
  if (busyDialog) {
    busyDialog.setAttribute('aria-busy', 'true');
    $('#close-dialog').disabled = true;
  }
  try {
    if (status) status.replaceChildren();
    return await work();
  } catch (error) {
    const message = errorText(error) || '无法连接本机服务';
    const target = status || busyDialog;
    if (target?.isConnected) {
      const old = target.querySelector('.action-error');
      if (old) old.remove();
      const warning = notice(message, true);
      warning.classList.add('action-error');
      target.append(warning);
    } else {
      notify(message, true);
    }
  } finally {
    if (busyDialog) {
      busyDialog.removeAttribute('aria-busy');
      $('#close-dialog').disabled = false;
    }
    if (control) {
      delete control.dataset.working;
      if (control.isConnected && !state.shutdown) control.disabled = false;
    }
    updateLocks();
  }
}

const action = (label, work, options, status) => button(label, event => run(event.currentTarget, work, status), options);

function showDialog(title, contents, cls = '') {
  dialog.className = cls;
  $('#dialog-title').textContent = title;
  dialogBody.replaceChildren(...contents);
  if (!dialog.open) dialog.showModal();
}

function closeDialog() {
  if (dialogBody.getAttribute('aria-busy') === 'true') return;
  dialogBody.querySelector('video')?.pause();
  dialog.close();
}

function confirmAction(title, message, label, work, danger = false) {
  const confirm = action(label, async () => {
    await work();
    dialog.close();
  }, { cls: danger ? 'danger' : 'primary' });
  showDialog(title, [el('p', 'help', message),
    el('div', 'actions', button('取消', closeDialog), confirm)]);
}

function progressBar(value, max, label, active) {
  const bar = el('progress');
  bar.setAttribute('aria-label', label);
  bar.max = Math.max(1, Number(max) || 0);
  if (max > 0 || !active) bar.value = Math.max(0, Number(value) || 0);
  return bar;
}

// 归档、导出、整理、导入四个进度区共用同一套组装：标题、说明、进度条、补充内容、路径、错误。
function progressPanel({ title, lead, value, max, label, active, extra = [], summary, paths = [], finishedAt, error, footer = [] }) {
  return [
    title && el('h3', '', title),
    lead && el('p', 'help', lead),
    progressBar(value, max, label, active),
    ...extra,
    summary && el('p', 'help', summary),
    ...paths.filter(Boolean).map(text => el('p', 'path', text)),
    finishedAt && el('p', 'help', '结束于 ' + dateTime(finishedAt)),
    error && notice(errorText(error), true),
    ...footer.filter(Boolean)
  ].filter(Boolean);
}

function focusFragment(fragment) {
  const section = document.getElementById(fragment);
  if (section) {
    section.scrollIntoView({ block: 'start' });
    section.querySelector('.card-heading')?.focus({ preventScroll: true });
  }
}

let viewCleanup = () => {};

function navigate(route, account = '', tab = 'archive', { fragment, persist = true, focus = false } = {}) {
  viewCleanup();
  viewCleanup = () => {};
  state.route = route;
  state.account = account;
  state.tab = tab;
  if (persist) savePreference('selected_account', account || null);
  renderView();
  syncChrome();
  if (fragment) focusFragment(fragment);
  else if (focus) {
    $('#workspace').focus({ preventScroll: true });
    window.scrollTo({ top: 0 });
  }
}

function switchTab(tab) {
  navigate('account', state.account, tab, { persist: false });
  $('#account-tabs')?.querySelector('[aria-current]')?.focus({ preventScroll: true });
}

function applyTheme(theme) {
  $('#theme').value = theme;
  document.documentElement.dataset.theme = theme;
}

function savePreference(key, value) {
  if (!state.ready || state.preferences[key] === value) return;
  state.preferences[key] = value;
  const previousWrite = state.preferenceWrites.get(key) || Promise.resolve();
  const write = previousWrite.then(async () => {
    try {
      checkResponse(await put('/api/preferences', { key, value }));
      state.confirmedPreferences[key] = value;
    } catch (error) {
      if (state.preferences[key] === value) {
        state.preferences[key] = state.confirmedPreferences[key];
        if (key === 'theme') applyTheme(state.preferences.theme);
        if (key.endsWith('page_size')) view.querySelector('[data-pref="' + key + '"]')?.refreshPreference?.();
      }
      notify('偏好保存失败 · ' + errorText(error), true);
    }
  });
  state.preferenceWrites.set(key, write);
}

function jobRunning(key) {
  const job = state.jobs[key];
  if (key === 'legacy') return Boolean(job?.progress?.running);
  return Boolean(job?.running);
}

function queueItems(queue = state.jobs.queue) {
  return list(queue?.items);
}

function queueState(item) {
  return item.status;
}

function queueWaiting(item) {
  return queueState(item) === 'queued';
}

function waitingCount(queue = state.jobs.queue) {
  let count = 0;
  for (const item of queueItems(queue)) if (queueWaiting(item)) count += 1;
  return count;
}

function queueActive() {
  const queue = state.jobs.queue;
  return Boolean(queue?.running || queueItems(queue).some(item => queueState(item) === 'running')
    || (!queue?.paused && waitingCount(queue)));
}

function accountName(value) {
  const key = value?.screen_name ?? value ?? '';
  if (typeof key !== 'string' && typeof key !== 'number') return '';
  return state.accounts.find(row => String(row.user_id) === String(key))?.screen_name ?? String(key).replace(/^@/, '');
}

function archiveAccountName(progress = state.jobs.archive) {
  return accountName(progress?.target);
}

function queueAccount(item) {
  return accountName(item.screen_name);
}

function queueCooldown(queue = state.jobs.queue) {
  const until = Number(queue?.cooldown_until);
  return Math.max(0, Math.ceil((until > 1e12 ? until / 1000 : until) - epoch())) || 0;
}

function queueLabel() {
  if (!state.jobs.queue) return '正在读取队列';
  const cooldown = queueCooldown();
  if (cooldown > 0) return '限流冷却 ' + duration(cooldown);
  if (state.jobs.queue.paused) return state.jobs.queue.pause_reason || '队列已暂停';
  if (queueActive()) return '队列运行中';
  return '队列空闲';
}

function activeJobs() {
  return ['archive', 'export', 'layout', 'legacy'].filter(jobRunning);
}

function navigateToJob() {
  const target = archiveAccountName();
  if (jobRunning('archive') && state.accounts.some(row => sameAccount(row.screen_name, target))) {
    navigate('account', target, 'archive', { focus: true });
  } else if (jobRunning('export')) {
    const account = accountName(state.jobs.export.account);
    if (state.accounts.some(row => sameAccount(row.screen_name, account))) navigate('account', account, 'export', { focus: true });
    else navigate('overview', '', 'archive', { fragment: 'overview-export' });
  } else if (jobRunning('legacy')) {
    openLegacy();
  } else if (jobRunning('layout')) {
    navigate('overview', '', 'archive', { fragment: 'overview-storage' });
  } else navigate('queue', '', 'archive', { focus: true });
}

let chromeKey = '';
let sidebarKey = '';
let sidebarPage = 1;
let sidebarQuery = '';

function syncChrome() {
  if (state.shutdown) return;
  const login = state.login;
  const count = waitingCount();
  const jobs = activeJobs();
  const jobTitle = { archive: '归档中', export: '导出中', layout: '整理中', legacy: '导入中' };
  const status = [
    [login?.saved ? (login.account?.screen_name ? '@' + login.account.screen_name : '已登录') : login ? '未登录' : '正在读取登录状态',
      'user', login?.saved ? 'ok' : '', 'overview-login'],
    [state.network?.route || '网络路线待确认', 'network', '', 'overview-network'],
    [state.storage ? '本机 ' + bytes(state.storage.bytes) : '本机数据待确认', 'drive', '', 'overview-storage'],
    [jobs.length ? jobs.map(key => jobTitle[key]).join(' · ') + (count ? ' · 排队 ' + count : '') : count ? '排队 ' + count + ' · ' + queueLabel() : queueLabel(),
      'queue', jobs.length ? 'active' : count ? 'warn' : '', 'job']
  ];
  const key = JSON.stringify(status);
  if (key !== chromeKey) {
    chromeKey = key;
    const area = $('#header-status');
    if (!area.childElementCount) {
      area.append(...status.map(([, symbol, , destination]) => {
        const control = button('', () => destination === 'job' ? navigateToJob()
          : navigate('overview', '', 'archive', { fragment: destination }), { cls: 'capsule', symbol });
        control.append(el('span', 'dot'));
        return control;
      }));
    }
    status.forEach(([label, , tone], index) => {
      const control = area.children[index];
      control.children[1].textContent = label;
      control.lastElementChild.className = 'dot ' + tone;
      control.lastElementChild.hidden = !tone;
      control.title = label;
    });
  }
  const version = $('#version');
  const versionText = state.program?.version ? 'v' + state.program.version : '';
  setHidden(version, !versionText);
  setText(version, versionText);
  const ready = state.ready && !state.shutdown;
  setDisabled($('#theme'), !ready);
  setDisabled($('#shutdown'), !ready);
  const search = $('#account-search');
  if (search.dataset.working !== 'true') setDisabled(search, !state.ready);
  if (!state.busyEnqueueAll) setDisabled($('#enqueue-all'), !ready || state.accounts.length === 0);
  for (const link of $('#nav').children) {
    if (link.dataset.route === state.route) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
    if (link.dataset.route === 'queue') {
      const badge = link.lastElementChild;
      setText(badge, number(count));
      setHidden(badge, !count);
    }
  }
  const running = jobRunning('archive') ? archiveAccountName() : '';
  const items = queueItems();
  const queueStates = new Map(items.filter(item => queueWaiting(item) || queueState(item) === 'running')
    .map(item => [handle(queueAccount(item)), queueState(item) === 'running' ? 'active' : 'warn']));
  const query = handle(search.value);
  const matches = filterAccounts(query);
  if (query !== sidebarQuery) sidebarPage = 1;
  sidebarQuery = query;
  const pageSize = 100;
  sidebarPage = Math.min(sidebarPage, Math.max(1, Math.ceil(matches.length / pageSize)));
  const rows = matches.slice((sidebarPage - 1) * pageSize, sidebarPage * pageSize);
  const tones = rows.map(row => sameAccount(running, row.screen_name) ? 'active' : queueStates.get(row.norm) || (row.pending ? 'bad' : ''));
  const side = JSON.stringify([rows.map(row => [row.screen_name, row.display_name, row.media]), tones,
    state.account, query, state.ready, state.libraryError, sidebarPage, matches.length, state.accounts.length]);
  if (side === sidebarKey) return;
  sidebarKey = side;
  $('#account-count').textContent = number(state.accounts.length);
  const buttons = rows.map((row, index) => {
    const tone = tones[index];
    const name = row.screen_name;
    const label = { active: '运行中', warn: '排队中', bad: '待重试' }[tone];
    const item = button('', () => navigate('account', name, 'archive', { focus: true }), { cls: 'account-button' });
    item.replaceChildren(...[el('span', 'avatar', [...String(row.display_name || name)].slice(0, 2).join('').toUpperCase()),
      el('span', 'account-label', el('strong', '', '@' + name), el('small', '', number(row.media) + ' 项媒体')),
      tone ? el('span', 'dot ' + tone) : null].filter(Boolean));
    item.title = [row.display_name, '@' + name, label].filter(Boolean).join(' · ');
    item.setAttribute('aria-label', '@' + name + ' · ' + number(row.media) + ' 项媒体' + (label ? ' · ' + label : ''));
    if (sameAccount(name, state.account)) item.setAttribute('aria-current', 'page');
    return item;
  });
  const accountList = $('#account-list');
  accountList.replaceChildren(...(buttons.length ? buttons : [el('p', 'empty compact',
    query ? '回车添加新账号' : state.libraryError ? '账号列表读取失败' : state.ready ? '在上方输入 @账号名' : '等待连接…')]));
  if (matches.length > pageSize) accountList.append(pager(sidebarPage, matches.length, pageSize, page => {
    sidebarPage = page;
    syncChrome();
    accountList.scrollTop = 0;
  }, '个'));
}

async function refreshLibrary() {
  const version = ++libraryRequest;
  const results = await Promise.allSettled([api('/api/storage'), api('/api/accounts')]);
  if (version !== libraryRequest || state.shutdown) return;
  if (results[0].status === 'fulfilled') acceptStorage(results[0].value);
  if (results[1].status === 'fulfilled') setAccounts(results[1].value);
  // 读取失败时保留错误态，避免侧栏静默留空。
  state.libraryError = results[1].status === 'fulfilled' ? '' : errorText(results[1].reason);
  syncChrome();
  refreshLibraryView();
  const failure = results.find(result => result.status === 'rejected');
  if (failure) throw new Error(errorText(failure.reason));
}
let libraryRequest = 0;

function acceptStorage(storage) {
  state.storage = storage;
}

function refreshLibraryView() {
  if (state.route === 'overview') {
    updateOverview();
  } else if (state.route === 'account') {
    updateAccountHeader();
  }
  view.querySelector('.results')?.reload?.();
}

let pollTimer;
let pollRequest = 0;
const jobRevisions = new Map();
let pollFailures = 0;
let activeRequest = false;
let pollAgain = false;
let pollAll = true;
let cooldownTimer;
const lastPoll = new Map();

function refreshSoon() {
  clearTimeout(pollTimer);
  pollAll = true;
  if (activeRequest) {
    pollAgain = true;
    return;
  }
  if (state.ready && !state.shutdown) pollTimer = setTimeout(pollJobs, 0);
}

function writeJob(key, value) {
  jobRevisions.set(key, (jobRevisions.get(key) || 0) + 1);
  state.jobs[key] = value;
  syncChrome();
  updateJobView();
  trackCooldown();
  refreshSoon();
}

function completedJob(oldValue, newValue) {
  return Boolean(oldValue && (oldValue.running && !newValue?.running ||
    newValue?.finished_at && oldValue.finished_at !== newValue.finished_at));
}

async function pollJobs() {
  if (state.shutdown || activeRequest) return;
  activeRequest = true;
  const batch = ++pollRequest;
  const now = Date.now();
  const entries = Object.entries(endpoints).filter(([key]) => pollAll || !lastPoll.has(key) || now - lastPoll.get(key) >= 5000
    || jobRunning(key) || (key === 'queue' || key === 'archive') && queueActive() || key === 'legacy' && state.legacyStarting);
  pollAll = false;
  for (const [key] of entries) lastPoll.set(key, now);
  const revisions = entries.map(([key]) => jobRevisions.get(key));
  const requests = await Promise.allSettled(entries.map(([, endpoint]) => api(endpoint, { signal: AbortSignal.timeout(4500) })));
  try {
    if (state.shutdown || batch !== pollRequest) return;
    let refresh = false;
    requests.forEach((response, index) => {
      const [key] = entries[index];
      if (response.status !== 'fulfilled' || jobRevisions.get(key) !== revisions[index]) return;
      const old = state.jobs[key];
      const next = response.value;
      if (key === 'legacy' ? completedJob(old?.progress, next?.progress) || (old && !old.report && next?.report)
        : key !== 'queue' && completedJob(old, next)) refresh = true;
      state.jobs[key] = next;
    });
    if (requests.length && requests.every(result => result.status === 'rejected')) {
      if (++pollFailures === 2) notify('与本机服务的连接中断，正在重试。', true);
    } else {
      pollFailures = 0;
    }
    syncChrome();
    updateJobView();
    trackCooldown();
    if (refresh) {
      void refreshLibrary().catch(error => notify(errorText(error), true));
      view.querySelector('#account-data-table')?.reload?.();
    }
  } finally {
    activeRequest = false;
    if (!state.shutdown) {
      const delay = pollAgain ? 0 : pollFailures ? 5000
        : activeJobs().length || queueActive() && !queueCooldown() || state.legacyStarting ? 600 : 5000;
      pollAgain = false;
      pollTimer = setTimeout(pollJobs, delay);
    }
  }
}

function trackCooldown() {
  if (cooldownTimer || !queueCooldown() || state.shutdown) return;
  cooldownTimer = setTimeout(() => {
    cooldownTimer = undefined;
    syncChrome();
    view.querySelector('#queue-state')?.update?.();
    trackCooldown();
  }, 1000);
}

function updateJobView() {
  updateLocks();
  view.querySelector('#queue-state')?.update?.();
  view.querySelector('#archive-progress')?.update?.();
  view.querySelector('#export-progress')?.update?.();
  view.querySelector('#layout-progress')?.update?.();
  if (dialog.open) dialogBody.querySelector('#legacy-progress')?.update?.();
}

function updateLocks() {
  const active = activeJobs().length > 0 || queueActive() && queueCooldown() === 0 || Boolean(state.login?.pending);
  const localLocked = active || Boolean(state.legacyStarting);
  for (const control of document.querySelectorAll('[data-lock]')) {
    if (control.dataset.working === 'true') continue;
    const kind = control.dataset.lock;
    setDisabled(control, state.shutdown || control.dataset.unavailable === 'true' ||
      (kind === 'local' && localLocked) || (kind === 'archive' && active));
  }
}

function lock(control, kind = 'local', unavailable = false) {
  control.dataset.lock = kind;
  control.dataset.unavailable = String(Boolean(unavailable));
  return control;
}

function dateRange(start, end) {
  if (start && end && start > end) throw new Error('结束日期须与起始日期相同或更晚');
}

function displaySignature(node, value) {
  const signature = JSON.stringify(value);
  if (node.signature === signature) return false;
  node.signature = signature;
  return true;
}

function renderView() {
  if (state.shutdown) {
    view.replaceChildren(heading('服务已安全关闭', '重新启动 XArchive 后，可继续使用本机归档库。'));
    return;
  }
  if (state.route === 'overview') renderOverview();
  else if (state.route === 'queue') renderQueue();
  else if (state.route === 'gallery') view.replaceChildren(heading('媒体画廊', '浏览本机归档的媒体与推文。'), galleryPanel());
  else if (state.route === 'history') renderHistory();
  else renderAccount();
  updateJobView();
}

async function queueAction(endpoint, options, body) {
  const snapshot = await api(endpoint, options || { method: 'POST', body });
  writeJob('queue', snapshot);
  return snapshot;
}

async function enqueueAll() {
  if (state.busyEnqueueAll) return;
  state.busyEnqueueAll = true;
  $('#enqueue-all').disabled = true;
  try {
    await queueAction('/api/queue/enqueue-all-incremental');
    notify('已提交全库增量任务');
  } finally {
    state.busyEnqueueAll = false;
    syncChrome();
  }
}

function renderQueue() {
  const status = el('span', 'pill');
  const rows = el('div', 'stack');
  let page = 1;
  const toggle = action('暂停队列', async () => {
    await queueAction(state.jobs.queue?.paused ? '/api/queue/resume' : '/api/queue/pause');
  });
  const clear = button('清空等待项', () => confirmAction('清空等待项', '清空所有等待中的条目，当前运行的任务继续执行。',
    '确认清空', () => queueAction('/api/queue/clear'), true), { cls: 'danger' });
  const controls = el('div', 'actions', toggle, clear,
    action('一键全库增量', enqueueAll, { cls: 'primary', symbol: 'refresh', disabled: !state.accounts.length }));
  const panel = el('section', 'panel stack', el('div', 'between', el('h2', '', '队列条目'), status), controls, rows);
  panel.id = 'queue-state';
  panel.update = () => {
    const snapshot = state.jobs.queue;
    setText(status, queueLabel());
    setText(toggle.firstElementChild, snapshot?.paused ? '继续队列' : '暂停队列');
    if (toggle.dataset.working !== 'true') setDisabled(toggle, !snapshot);
    if (clear.dataset.working !== 'true') setDisabled(clear, !snapshot || !waitingCount());
    const items = queueItems();
    const pageSize = 50;
    page = Math.min(page, Math.max(1, Math.ceil(items.length / pageSize)));
    const offset = (page - 1) * pageSize;
    const visible = items.slice(offset, offset + pageSize);
    if (!displaySignature(rows, [Boolean(snapshot), items.length, page, visible])) return;
    rows.replaceChildren(makeTable(['序号', '账号', '模式', '状态', '摘要', '操作'], visible.map((item, index) => {
      const account = queueAccount(item);
      const status = queueState(item);
      return [number(item.position ?? offset + index + 1), account ? '@' + account : '—', modes[item.mode] ?? item.mode,
        outcomes[status] ?? status, el('td', 'wrap', item.summary ?? item.message ?? '—'),
        queueWaiting(item) && item.id != null ? action('取消排队', () =>
          queueAction('/api/queue/items/' + encodeURIComponent(item.id), { method: 'DELETE' })) : '—'];
    }), snapshot ? '目前没有队列条目。' : '正在读取队列…'));
    if (items.length > pageSize) rows.append(pager(page, items.length, pageSize, target => {
      page = target;
      panel.update();
    }, '条'));
  };
  view.replaceChildren(heading('任务队列', '管理待执行的归档与重试任务。'), panel);
}

function pager(current, total, pageSize, onPage, label = '项') {
  const pages = Math.max(1, Math.ceil(total / pageSize));
  const move = (name, symbol, to, disabled) => button(name, () => onPage(to), { cls: 'icon-button', symbol, iconOnly: true, disabled });
  return el('div', 'pager', el('span', 'pager-count', '共 ' + number(total) + ' ' + label),
    move('上一页', 'prev', current - 1, current <= 1), el('span', '', current + ' / ' + pages),
    move('下一页', 'next', current + 1, current >= pages));
}

// 每次只向服务端请求一页。换页、切换筛选或离开页面时终止旧请求。
function pagedResults(result, prefKey, fetchPage, render, rowLabel) {
  let page = 1;
  let request;
  let searchTimer;
  const size = () => Number(state.preferences[prefKey]) || (prefKey === 'gallery_page_size' ? 48 : 50);
  const lastPageOf = (total, pageSize) => Math.max(1, Math.ceil((Number(total) || 0) / pageSize));
  const load = async () => {
    clearTimeout(searchTimer);
    request?.abort();
    const controller = new AbortController();
    request = controller;
    const pageSize = size();
    result.setAttribute('aria-busy', 'true');
    if (!result.childElementCount) result.append(el('p', 'empty', '正在读取…'));
    try {
      let data = await fetchPage(page, pageSize, controller.signal);
      if (controller.signal.aborted) return;
      const requested = Number(data.page) || page;
      const resolvedSize = Number(data.page_size) || pageSize;
      // 总数在两次请求之间变少时直接收敛到最后一页并补取一次，不递归重试。
      if (requested > lastPageOf(data.total, resolvedSize)) {
        page = lastPageOf(data.total, resolvedSize);
        data = await fetchPage(page, resolvedSize, controller.signal);
        if (controller.signal.aborted) return;
      } else page = requested;
      const total = Number(data.total) || 0;
      const usedSize = Number(data.page_size) || resolvedSize;
      page = Math.min(page, lastPageOf(total, usedSize));
      result.replaceChildren(render(list(data.items).slice(0, usedSize)),
        pager(page, total, usedSize, target => { page = target; void load(); }, rowLabel));
    } catch (error) {
      if (!controller.signal.aborted) result.replaceChildren(retryPane(error, load));
    } finally {
      if (request === controller) result.removeAttribute('aria-busy');
    }
  };
  result.reload = load;
  viewCleanup = () => { clearTimeout(searchTimer); request?.abort(); };
  return (debounced = false) => {
    page = 1;
    clearTimeout(searchTimer);
    request?.abort();
    if (debounced) searchTimer = setTimeout(load, 275);
    else void load();
  };
}

function pageSizeControl(key, options, reload) {
  const control = select(options, state.preferences[key], value => {
    savePreference(key, Number(value));
    reload();
  });
  control.dataset.pref = key;
  control.refreshPreference = () => {
    control.value = state.preferences[key];
    reload();
  };
  return field('每页', control);
}

function filterControl(label, options, filters, key, reload) {
  return field(label, select(options, filters[key], value => {
    filters[key] = value;
    reload();
  }));
}

function accountOptions() {
  const choices = Object.create(null);
  choices[''] = '全部账号';
  for (const account of state.accounts) choices[account.screen_name] = '@' + account.screen_name;
  return choices;
}

// 字段与服务端 MediaItemRow 一一对应，不再做无语义的兼容回退。
function mediaInfo(row) {
  return {
    id: row.entity_id,
    kind: row.media_type,
    mime: row.mime_type,
    text: row.tweet_text,
    account: accountName(row.target_screen_name),
    author: accountName(row.author_screen_name),
    displayName: row.author_display_name,
    date: row.published_at,
    tweetId: row.tweet_id
  };
}

function mediaURL(id) {
  return '/media-file/' + encodeURIComponent(id);
}

function originalTweet(item) {
  if (!/^\d+$/.test(String(item.tweetId))) return null;
  const author = item.author || item.account;
  return 'https://x.com/' + (/^[\w]{1,15}$/.test(author) ? author + '/status/' : 'i/web/status/') + item.tweetId;
}

function mediaPreview(item) {
  let media;
  const hasMedia = ['image', 'video', 'gif'].includes(item.kind);
  const playable = item.kind === 'video' || item.kind === 'gif' && item.mime !== 'image/gif';
  if (hasMedia) {
    const placeholder = el('div', 'media-unavailable', icon('image'),
      el('strong', '', '无法加载此媒体'), el('p', '', '本地文件可能已移动、删除或损坏。'));
    placeholder.setAttribute('role', 'status');
    media = el('div', 'preview-media');
    if (item.id == null) {
      media.append(placeholder);
    } else {
      const player = el(playable ? 'video' : 'img');
      if (playable) {
        player.controls = true;
        player.preload = 'metadata';
        player.playsInline = true;
        player.muted = item.kind === 'gif';
        player.loop = item.kind === 'gif';
      } else player.alt = '归档图片原图';
      player.addEventListener('error', () => player.replaceWith(placeholder), { once: true });
      player.src = mediaURL(item.id);
      media.append(player);
    }
  }
  const original = originalTweet(item);
  const link = original && el('a', '', '查看原推');
  if (link) {
    link.href = original;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
  }
  const meta = el('aside', 'stack',
    el('h3', '', item.displayName || (item.author ? '@' + item.author : '推文')),
    el('p', 'help', [item.displayName && item.author ? '@' + item.author : '', dateTime(item.date)].filter(Boolean).join(' · ')),
    el('p', 'tweet-text', item.text || '这条推文没有归档正文。'), link);
  return { title: media ? '媒体预览' : '推文详情', content: media ? el('div', 'preview-grid', media, meta) : meta };
}

function openMedia(items, index) {
  const preview = el('div', 'lightbox-content');
  const position = el('span', 'lightbox-position');
  position.setAttribute('aria-live', 'polite');
  position.tabIndex = -1;
  const previous = button('上一条', () => move(-1), { symbol: 'prev', cls: 'lightbox-previous', title: '上一条（←）' });
  const next = button('下一条', () => move(1), { symbol: 'next', cls: 'lightbox-next', title: '下一条（→）' });
  const controls = el('footer', 'lightbox-nav', previous, position, next);

  function render(content) {
    preview.replaceChildren(content);
    position.textContent = (index + 1) + ' / ' + items.length;
    previous.disabled = index === 0;
    next.disabled = index === items.length - 1;
  }

  function move(step) {
    const target = index + step;
    if (target < 0 || target >= items.length) return;
    const focused = document.activeElement;
    const focusWasInPreview = preview.contains(focused);
    preview.querySelector('video')?.pause();
    index = target;
    const { title, content } = mediaPreview(items[index]);
    $('#dialog-title').textContent = title;
    render(content);
    if (focusWasInPreview || (focused === previous && previous.disabled) || (focused === next && next.disabled)) {
      position.focus({ preventScroll: true });
    }
    dialog.scrollTop = 0;
  }

  const { title, content } = mediaPreview(items[index]);
  render(content);
  showDialog(title, [preview, controls], 'lightbox');
}

function galleryCards(rows) {
  if (!rows.length) return el('p', 'empty', '当前筛选没有匹配的媒体或推文。');
  const items = rows.map(mediaInfo);
  return el('div', 'gallery', items.map((item, index) => {
    const image = (item.kind === 'image' || item.kind === 'gif' && item.mime === 'image/gif') && item.id != null;
    const moving = item.kind === 'video' || item.kind === 'gif';
    const thumb = el('span', 'thumb', icon(image ? 'image' : moving ? 'play' : 'text'));
    if (image) {
      const picture = el('img');
      picture.alt = '';
      picture.loading = 'lazy';
      picture.decoding = 'async';
      picture.addEventListener('error', () => picture.remove(), { once: true });
      picture.src = mediaURL(item.id);
      thumb.append(picture);
    }
    thumb.append(el('span', 'media-kind', mediaTypes[item.kind] ?? item.kind));
    const account = item.author || item.account;
    const control = button('', () => openMedia(items, index), { cls: 'media-card' });
    control.replaceChildren(thumb, el('span', 'media-caption',
      el('strong', '', account ? '@' + account : '归档推文'),
      el('span', 'line-clamp', item.text || '无正文'),
      el('small', '', dateTime(item.date))));
    return control;
  }));
}

function galleryPanel(account = '') {
  const filters = state.gallery;
  const result = el('div', 'results');
  const reload = pagedResults(result, 'gallery_page_size', (page, page_size, signal) => {
    dateRange(filters.date_start, filters.date_end);
    return api(requestURL('/api/media', { ...filters, account: account || filters.account, page, page_size }), { signal });
  }, galleryCards, '项');
  const search = input('search', filters.q, '搜索推文正文');
  search.addEventListener('input', () => { filters.q = search.value; reload(true); });
  const dates = ['date_start', 'date_end'].map(key => {
    const control = input('date', filters[key]);
    control.addEventListener('change', () => { filters[key] = control.value; reload(); });
    return control;
  });
  const bar = el('div', 'filter-bar',
    account ? null : filterControl('账号', accountOptions(), filters, 'account', reload),
    filterControl('类型', { all: '全部', image: '图片', video: '视频', gif: 'GIF' }, filters, 'media_type', reload),
    field('关键词', search, 'wide'), field('起始日期', dates[0]), field('结束日期', dates[1]),
    filterControl('排序', { newest: '最新', oldest: '最早' }, filters, 'sort', reload),
    pageSizeControl('gallery_page_size', { 48: '48 项', 96: '96 项' }, reload));
  reload();
  return el('section', 'panel stack', bar, result);
}

function renderHistory() {
  const filters = state.history;
  const result = el('div', 'results');
  const columns = ['时间', '账号', '类型', '模式', '结果', '新增', '复用', '失败', '耗时', '摘要'];
  const reload = pagedResults(result, 'page_size', (page, page_size, signal) =>
    api(requestURL('/api/history', { ...filters, page, page_size }), { signal }), items =>
    makeTable(columns, items.map(item => {
      const account = accountName(item.screen_name);
      return [dateTime(item.started_at), account ? '@' + account : '—',
        kinds[item.kind] ?? item.kind, modes[item.mode] ?? item.mode, outcomes[item.outcome] ?? item.outcome,
        number(item.added), number(item.reused), number(item.failed), duration(item.finished_at - item.started_at),
        el('td', 'wrap', item.summary ?? '—')];
    }), '当前筛选没有运行记录。'), '条');
  view.replaceChildren(heading('运行历史', '查看归档、导出、整理与导入的执行结果。'),
    el('section', 'panel stack',
      el('div', 'filter-bar', filterControl('账号', accountOptions(), filters, 'account', reload),
        filterControl('类型', { '': '全部类型', archive: '归档', export: '导出', verify: '校验', layout: '整理', import: '导入' }, filters, 'kind', reload),
        pageSizeControl('page_size', { 50: '50 条', 100: '100 条' }, reload)),
      result));
  reload();
}

function updateAccountHeader() {
  const header = $('#account-header');
  if (!header) return;
  const account = activeAccount();
  const entries = [
    ['推文', account ? number(account.tweets) : '—'], ['媒体', account ? number(account.media) : '—'],
    ['待重试', account ? number(account.pending) : '—'], ['占用', account ? bytes(account.bytes) : '—'],
    ['上次全量', dateTime(account?.last_full_at), true], ['上次增量', dateTime(account?.last_incremental_at), true]
  ];
  if (!displaySignature(header, [state.account, account?.display_name, entries])) return;
  const name = '@' + state.account;
  header.replaceChildren(heading(name, account?.display_name && account.display_name !== state.account ? account.display_name : ''),
    metrics(entries));
}

function renderAccount() {
  const header = el('section', 'hero');
  header.id = 'account-header';
  const menu = el('nav', 'tabs', Object.entries(tabs).map(([key, label]) => {
    const control = button(label, () => switchTab(key), { cls: 'tab' });
    if (state.tab === key) control.setAttribute('aria-current', 'page');
    return control;
  }));
  menu.id = 'account-tabs';
  menu.setAttribute('aria-label', '账号工作区');
  const content = el('section', 'tab-content');
  view.replaceChildren(header, menu, content);
  updateAccountHeader();
  const account = state.account;
  const panels = { archive: archivePanel, gallery: galleryPanel, failures: failuresPanel, data: dataPanel, export: exportPanel };
  content.append(panels[state.tab](account));
}

function settingsRecord(account) {
  const key = handle(account);
  if (!state.settings.has(key)) state.settings.set(key, { queue: Promise.resolve(), version: 0, saved: 0 });
  return state.settings.get(key);
}

function loadSettings(account) {
  const record = settingsRecord(account);
  if (record.value) return Promise.resolve(record.value);
  if (!record.read) {
    record.read = api(pathFor(account, 'settings')).then(value => (record.value = value))
      .finally(() => { record.read = null; });
  }
  return record.read;
}

function showSettingsStatus(record, message, failed = false) {
  if (!record.status?.isConnected) {
    if (failed) notify(message, true);
    return;
  }
  record.status.textContent = message;
  record.status.classList.toggle('danger', failed);
}

function flushSettings(account) {
  const record = settingsRecord(account);
  clearTimeout(record.timer);
  const version = record.version;
  if (record.saved === version) return record.queue;
  if (record.scheduled === version) return record.queue;
  record.scheduled = version;
  const snapshot = structuredClone(record.value);
  record.queue = record.queue.catch(() => {}).then(async () => {
    try {
      dateRange(snapshot.date_start, snapshot.date_end);
      if (snapshot.media_types && !Object.values(snapshot.media_types).some(Boolean)) throw new Error('至少选择一种媒体类型');
      checkResponse(await put(pathFor(account, 'settings'), snapshot));
      record.saved = version;
      if (record.version === version) showSettingsStatus(record, '选项已保存');
    } catch (error) {
      if (record.version === version) showSettingsStatus(record, '选项未保存 · ' + errorText(error), true);
      throw error;
    } finally {
      if (record.scheduled === version) record.scheduled = null;
    }
  });
  return record.queue;
}

async function archiveCommand(account, mode, enqueue = false) {
  await loadSettings(account);
  await flushSettings(account);
  if (enqueue) {
    await queueAction('/api/queue/enqueue', undefined, { accounts: [account], mode });
    notify('@' + account + ' 已加入队列');
  } else {
    const value = settingsRecord(account).value;
    const settings = { ...value, target: value.target || account };
    writeJob('archive', await post('/api/archive/start', { ...settings, mode }));
  }
}

function dateFields(start, end) {
  start.min = end.min = '1970-01-01';
  start.max = end.max = '9999-12-31';
  return el('div', 'fields', field('起始日期 · UTC', start), field('结束日期 · UTC', end));
}

function archiveForm(account, settings) {
  const record = settingsRecord(account);
  const stateLine = el('p', 'inline-status', record.version !== record.saved ? '选项待保存' : '选项按账号自动保存');
  stateLine.setAttribute('role', 'status');
  record.status = stateLine;
  const types = el('div', 'checks', ...['image', 'video', 'gif'].map(key => {
    const option = checkbox(mediaTypes[key], settings.media_types?.[key] ?? true);
    option.firstElementChild.name = key;
    return option;
  }));
  const retweets = checkbox('转推中的媒体', settings.include_retweets !== false);
  const timeline = checkbox('纯文字推文', settings.include_timeline);
  const start = input('date', settings.date_start ?? '');
  const end = input('date', settings.date_end ?? '');
  const image = select({ orig: '原图', large: '大图' }, settings.image_quality);
  const video = select({ highest: '最高码率', medium: '中等码率' }, settings.video_quality);
  const pace = select({ standard: '标准', careful: '稳妥 · 间隔加倍' }, settings.request_pace);
  const concurrency = select({ 1: '1', 2: '2', 3: '3' }, settings.concurrency);
  const retries = select({ 1: '1', 2: '2', 3: '3', 4: '4', 5: '5' }, settings.retry_limit);
  const enqueueMode = select({ incremental: '增量', full: '全量' }, 'incremental', null, '排队归档模式');
  const startAction = (label, mode, cls) => lock(action(label, () => archiveCommand(account, mode), { cls }), 'archive');
  const options = el('div', 'option-grid',
    el('section', 'option-group stack', el('h3', '', '内容与范围'), types, el('div', 'checks', retweets, timeline), dateFields(start, end)),
    el('section', 'option-group stack', el('h3', '', '下载质量'), field('图片质量', image), field('视频质量', video)),
    el('section', 'option-group stack', el('h3', '', '请求节奏'), field('请求节奏', pace), field('下载并发', concurrency), field('重试上限', retries)));
  options.addEventListener('change', () => {
    record.value = {
      ...record.value, target: settings.target || account,
      media_types: Object.fromEntries([...types.querySelectorAll('input')].map(control => [control.name, control.checked])),
      include_retweets: retweets.firstElementChild.checked, include_timeline: timeline.firstElementChild.checked,
      date_start: start.value || null, date_end: end.value || null, image_quality: image.value, video_quality: video.value,
      request_pace: pace.value, concurrency: Number(concurrency.value), retry_limit: Number(retries.value)
    };
    record.version += 1;
    showSettingsStatus(record, '正在等待保存…');
    clearTimeout(record.timer);
    record.timer = setTimeout(() => void flushSettings(account).catch(() => {}), 350);
  });
  return [options, stateLine, el('div', 'actions separator', startAction('增量归档', 'incremental', 'primary'),
    startAction('全量归档', 'full'), enqueueMode,
    action('加入队列', () => archiveCommand(account, enqueueMode.value, true), { symbol: 'queue' }))];
}

function makeLogs() {
  const area = el('div', 'log-area');
  area.setAttribute('role', 'log');
  area.setAttribute('aria-live', 'off');
  area.setAttribute('aria-label', '最近 200 条任务日志');
  area.tabIndex = 0;
  let current = [];
  let incoming = [];
  let paused = false;
  const toggle = button('暂停自动滚动', () => {
    paused = !paused;
    syncControls();
    if (!paused) render();
  });
  const latest = button('回到最新', () => {
    paused = false;
    syncControls();
    render();
  }, { cls: 'text-button' });
  function syncControls() {
    setText(toggle.firstElementChild, paused ? '继续自动滚动' : '暂停自动滚动');
    setHidden(latest, !paused);
  }

  // 滚底合成到下一帧，且只在用户原本就在底部时自动跟随，避免打断上翻阅读。
  let scrollQueued = false;
  function scrollToLatest() {
    if (scrollQueued) return;
    scrollQueued = true;
    requestAnimationFrame(() => {
      scrollQueued = false;
      area.scrollTop = area.scrollHeight;
    });
  }

  function render() {
    const atBottom = area.scrollHeight - area.scrollTop - area.clientHeight < 24;
    let overlap = Math.min(current.length, incoming.length);
    while (overlap && !incoming.slice(0, overlap).every((line, index) => current[current.length - overlap + index] === line)) overlap -= 1;
    const changed = overlap !== current.length || overlap !== incoming.length;
    while (area.childElementCount > overlap) area.firstElementChild.remove();
    for (const line of incoming.slice(overlap)) area.append(el('div', 'log-line', line));
    if (!incoming.length) area.replaceChildren(el('p', 'help', '任务开始后显示日志。'));
    current = incoming;
    if (!paused || changed && atBottom) scrollToLatest();
  }

  const panel = details('任务日志', el('div', 'stack', el('div', 'actions', toggle, latest), area));
  area.addEventListener('scroll', () => {
    if (paused || area.scrollHeight - area.scrollTop - area.clientHeight < 24) return;
    paused = true;
    syncControls();
  });
  panel.addEventListener('toggle', () => { if (panel.open && !paused) render(); });
  panel.update = lines => {
    incoming = list(lines).slice(-200).map(String);
    if (panel.open && !paused) render();
  };
  syncControls();
  return panel;
}

function archiveProgress(account) {
  const status = el('h2', '', '归档进度');
  const stop = action('停止归档', async () => {
    checkResponse(await post('/api/archive/stop'));
    refreshSoon();
    notify('已请求停止归档');
  }, { cls: 'danger' });
  const body = el('div', 'stack');
  const logs = makeLogs();
  const panel = el('section', 'panel stack', el('div', 'between', status, stop), body, logs);
  panel.id = 'archive-progress';
  panel.update = () => {
    const latest = state.jobs.archive;
    const progress = sameAccount(archiveAccountName(latest), account) ? latest : null;
    const archived = activeAccount();
    setHidden(stop, !progress?.running);
    setText(status, progress?.running ? '归档进行中' : '归档进度');
    if (progress) {
      const elapsed = progress.started_at ? Math.max(0, (progress.finished_at || epoch()) - progress.started_at) : 0;
      const completed = !progress.running && ['completed', 'updated', 'retried', 'date_range'].includes(progress.outcome);
      const done = completed ? 1 : progress.page_item ?? 0;
      const total = completed ? 1 : progress.page_total ?? 0;
      const stats = [
        ['新增', number(progress.added)], ['复用', number(Number(progress.reused || 0) + Number(progress.existing || 0))],
        ['跳过', number(Math.max(0, Number(progress.skipped || 0) - Number(progress.existing || 0)))],
        ['失败', number(progress.failed)], ['待重试', number(progress.pending)], ['耗时', duration(elapsed)],
        ['平均速率', bytes(elapsed ? progress.bytes / elapsed : 0) + '/秒']
      ];
      const message = progress.running ? progress.current_item || progress.stage || '正在准备归档…'
        : progress.summary || progress.stage || outcomes[progress.outcome] || '归档已结束';
      const failure = errorText(progress.error);
      if (displaySignature(body, [stats, message, failure, done, total, progress.running, progress.finished_at])) {
        body.replaceChildren(...progressPanel({ value: done, max: total, label: '当前归档页进度', active: progress.running,
          extra: [metrics(stats)], summary: message, finishedAt: progress.finished_at, error: failure }));
      }
      logs.update(progress.logs);
    } else {
      let message = archived?.summary || '开始归档后可查看任务进度和日志。';
      if (latest?.running) message = '当前正在归档 ' + (archiveAccountName(latest) ? '@' + archiveAccountName(latest) : '其他账号');
      if (displaySignature(body, message)) body.replaceChildren(el('p', 'help', message));
      logs.update([]);
    }
  };
  return panel;
}

function archivePanel(account) {
  const form = el('div', 'stack');
  const load = async () => {
    form.replaceChildren(el('p', 'help', '正在读取归档选项…'));
    try {
      const settings = await loadSettings(account);
      if (!form.isConnected) return;
      form.replaceChildren(...archiveForm(account, settings));
      updateLocks();
    } catch (error) {
      if (form.isConnected) form.replaceChildren(retryPane(error, load));
    }
  };
  void load();
  return el('div', 'stack', el('section', 'panel stack', el('h2', '', '归档选项'), form), archiveProgress(account));
}

function failuresPanel(account) {
  const key = handle(account);
  if (!state.failures.has(key)) state.failures.set(key, { status: 'all' });
  const filters = state.failures.get(key);
  const result = el('div', 'results');
  const reload = pagedResults(result, 'page_size', (page, page_size, signal) =>
    api(requestURL(pathFor(account, 'failures'), { status: filters.status, page, page_size }), { signal }),
  items => makeTable(['推文 ID', '类型', '状态', '尝试次数', '失败原因'], items.map(item =>
    [item.tweet_id, mediaTypes[item.kind] ?? item.kind, item.terminal ? '已达上限' : '待重试',
      number(item.attempts), el('td', 'wrap', item.reason || '—')]), '当前筛选没有失败项。'), '条');
  reload();
  return el('section', 'panel stack',
    el('div', 'between', el('h2', '', '失败与待重试'),
      lock(action('重试待重试项', async () => {
        await archiveCommand(account, 'retry');
        if (state.route === 'account' && state.tab === 'failures' && sameAccount(state.account, account)) switchTab('archive');
      }, { cls: 'primary', symbol: 'refresh' }), 'archive')),
    el('div', 'filter-bar',
      filterControl('状态', { all: '全部', pending: '待重试', failed: '已达上限' }, filters, 'status', reload),
      pageSizeControl('page_size', { 50: '50 条', 100: '100 条' }, reload)), result);
}

function issueList(label, items, render = item => el('div', 'path', String(item))) {
  if (!items.length) return null;
  const pageSize = 50;
  const results = el('div', 'stack');
  const count = items.length;
  function show(page) {
    results.replaceChildren(el('div', 'issue-list', items.slice((page - 1) * pageSize, page * pageSize).map(render)));
    if (count > pageSize) results.append(pager(page, count, pageSize, show, '条'));
  }
  const panel = details(label + ' · ' + number(count), results);
  panel.addEventListener('toggle', () => { if (panel.open && !results.childElementCount) show(1); });
  return panel;
}

async function prepareDelete(account, scope) {
  await flushSettings(account);
  const preview = await post(pathFor(account, 'delete-preview'), { scope });
  const all = scope === 'all';
  const name = input('text');
  name.autocomplete = 'off';
  name.spellcheck = false;
  const disable = !all ? checkbox('同时取消归档选项中的此类型', false) : null;
  const submit = lock(action(all ? '确认移除' : '确认删除', async () => {
    await flushSettings(account);
    const result = await post(pathFor(account, 'delete'), {
      scope, disable_type: disable?.firstElementChild.checked ?? false,
      confirmation: name.value.trim(), preview_token: preview.token
    });
    state.settings.delete(handle(account));
    dialog.close();
    if (all) navigate('overview', '', 'archive', { focus: true });
    await refreshLibrary();
    $('#account-data-table')?.reload?.();
    const orphaned = list(result.orphaned_files);
    showDialog('删除结果', [
      notice(orphaned.length ? '索引已更新，部分文件未能删除。' : '删除完成。', Boolean(orphaned.length)),
      ...[result.backup && el('p', 'path', '索引备份  ' + result.backup), issueList('未能删除的文件', orphaned)].filter(Boolean)
    ]);
  }, { cls: 'danger' }), 'local', all);
  name.addEventListener('input', () => {
    submit.dataset.unavailable = String(!sameAccount(name.value, account));
    updateLocks();
  });
  showDialog(all ? '移除整个账号' : '确认删除' + scopes[scope], [
    el('p', 'help', '@' + account + ' · ' + scopes[scope] + '。执行前会备份索引。删除文件后需重新下载才能恢复。'),
    detailList([
      ['来源记录', number(preview.sources)], ['推文元数据', number(preview.tweet_metadata)],
      ['账号推文关联', number(preview.tweet_links)], ['将删除的文件', number(preview.files) + ' 个 · ' + bytes(preview.bytes)],
      ['仍被其他来源引用的文件', number(preview.retained_files)]
    ]),
    ...[all ? field('输入账号名 ' + account + ' 确认移除', name) : disable].filter(Boolean),
    el('div', 'actions', button('取消', closeDialog), submit)
  ]);
  updateLocks();
}

function openMediaLocation(account) {
  return post('/api/storage/open-media', { account: account || null }).then(checkResponse);
}

function dataPanel(account) {
  const table = el('div', 'stack');
  table.id = 'account-data-table';
  let request = 0;
  table.reload = async () => {
    const revision = ++request;
    if (!table.childElementCount) table.append(el('p', 'help', '正在读取数据统计…'));
    try {
      const rows = await api(pathFor(account, 'data'));
      if (!table.isConnected || revision !== request) return;
      table.replaceChildren(makeTable(['类型', '来源条数', '唯一文件', '占用空间', '操作'], list(rows).map(row =>
        [scopes[row.scope] ?? row.scope, number(row.sources), row.scope === 'text_tweets' ? '—' : number(row.files),
          row.scope === 'text_tweets' ? '—' : bytes(row.bytes),
          lock(action('删除', () => prepareDelete(account, row.scope), { cls: 'danger' }), 'local', !row.sources)]),
      '此账号尚无归档数据。'));
      updateLocks();
    } catch (error) {
      if (table.isConnected && revision === request) table.replaceChildren(retryPane(error, table.reload));
    }
  };
  void table.reload();

  const inspect = lock(action('校验完整性', async () => {
    const report = await post(pathFor(account, 'inspect'));
    if (!table.isConnected) return;
    const groups = [['缺失文件', list(report.missing_files)], ['内容变化', list(report.changed_files)], ['未登记文件', list(report.untracked_files)]];
    const total = groups.reduce((sum, [, items]) => sum + items.length, 0);
    showDialog('完整性校验 · @' + account, [
      notice(total ? '发现 ' + number(total) + ' 条待核对记录。' : '未发现缺失、变化或未登记的文件。'),
      el('p', 'help', '临时文件 ' + number(report.temporary_files) + ' 个'),
      ...groups.map(([name, items]) => issueList(name, items)).filter(Boolean)
    ]);
  }));
  const reset = lock(button('重置全量进度', () =>
    confirmAction('重置全量进度', '清除 @' + account + ' 的全量检查点和完成标记。下次全量归档将从首页重新检查。', '确认重置', async () => {
      checkResponse(await post(pathFor(account, 'reset-progress')));
      notify('已重置全量进度');
      await refreshLibrary();
    }, true)));
  return el('section', 'panel stack', el('h2', '', '归档数据'), table,
    el('p', 'help', '占用按唯一媒体文件统计。同一文件可能被多个账号或类型引用。'),
    el('div', 'actions separator', inspect, reset, action('打开媒体位置', () => openMediaLocation(account)),
      lock(action('移除整个账号', () => prepareDelete(account, 'all'), { cls: 'danger' }))));
}

function getExportForm(account) {
  if (!state.exportForms.has(account)) state.exportForms.set(account, {
    mode: 'full', media_types: { image: true, video: true, gif: true }, date_start: '', date_end: ''
  });
  return state.exportForms.get(account);
}

let exportDirectoryRequest;
let exportDirectoryVersion = 0;

function ensureExportDirectory() {
  if ('exportDirectory' in state) return Promise.resolve(state.exportDirectory);
  if (!exportDirectoryRequest) {
    const version = exportDirectoryVersion;
    const request = api('/api/export/directory').then(result => {
      if (version === exportDirectoryVersion) state.exportDirectory = result.directory;
    }).finally(() => { if (exportDirectoryRequest === request) exportDirectoryRequest = null; });
    exportDirectoryRequest = request;
  }
  return exportDirectoryRequest.then(() => state.exportDirectory);
}

// 切换数据目录后丢弃旧的导出目录与表单，防止继续导出到上一个目录。
function resetExportState() {
  delete state.exportDirectory;
  exportDirectoryRequest = null;
  exportDirectoryVersion += 1;
  state.exportForms.clear();
  delete state.networkTarget;
}

function openExportDirectory(directory) {
  return post('/api/export/open-directory', { directory }).then(checkResponse);
}

function exportPanel(account = '') {
  const form = getExportForm(account);
  const [panel, content] = card(account ? '导出此账号' : '全库导出', 'export', account ? null : 'overview-export');
  const mode = select({ full: '全量 · 新建目录', incremental: '增量 · 补充上次目录' }, form.mode,
    value => { form.mode = value; });
  const types = el('fieldset', '', el('legend', 'help', '媒体类型'), el('div', 'checks',
    Object.entries(form.media_types).map(([key, checked]) => {
      const control = checkbox(mediaTypes[key], checked);
      control.firstElementChild.addEventListener('change', event => { form.media_types[key] = event.currentTarget.checked; });
      return control;
    })));
  const dates = ['date_start', 'date_end'].map(key => {
    const control = input('date', form[key]);
    control.addEventListener('change', () => { form[key] = control.value; });
    return control;
  });
  const progress = el('div', 'stack');
  progress.id = 'export-progress';
  const progressBody = el('div', 'stack');
  const chosen = el('div', 'path path-box');
  const feedback = el('div', 'stack');
  const choose = lock(button('选择目录', () => pathDialog('选择导出目录', '', '输入输出目录路径', '选择目录', async path => {
    const result = await post('/api/export/choose-directory', path ? { path } : {});
    state.exportDirectory = result.directory;
    progress.update();
  })));
  const open = action('打开输出目录', () => openExportDirectory(state.exportDirectory), undefined, feedback);
  const start = lock(action('开始导出', async () => {
    if (!state.exportDirectory) throw new Error('请先选择输出目录');
    if (!Object.values(form.media_types).some(Boolean)) throw new Error('至少选择一种导出类型');
    dateRange(form.date_start, form.date_end);
    const targetId = account ? (state.accounts.find(row => sameAccount(row.screen_name, account))?.user_id || account) : null;
    writeJob('export', await post('/api/export/start', { account: targetId, mode: form.mode,
      media_types: form.media_types, date_start: form.date_start || null, date_end: form.date_end || null,
      output_directory: state.exportDirectory }));
  }, { cls: 'primary', symbol: 'export' }, feedback));
  const stop = action('停止导出', async () => {
    checkResponse(await post('/api/export/stop'));
    refreshSoon();
    notify('已请求停止导出');
  }, { cls: 'danger' }, feedback);
  const options = el('div', 'stack', field('导出模式', mode), types, dateFields(...dates));
  const exportHelp = el('p', 'help', '请选择数据目录之外的路径。增量导出保留用户对已有文件的修改。');
  const formatOptions = account ? options : details('导出选项', options);
  progress.update = () => {
    const current = state.jobs.export;
    const visible = current && (current.account ? sameAccount(accountName(current.account), account) : !account);
    chosen.textContent = state.exportDirectory || '尚未选择输出目录';
    start.dataset.unavailable = String(!state.exportDirectory);
    setHidden(start, Boolean(visible && current.running));
    setHidden(open, !state.exportDirectory);
    setHidden(stop, !visible || !current.running);
    updateLocks();
    if (!visible) {
      if (displaySignature(progressBody, [false, current?.running])) {
        progressBody.replaceChildren(...(current?.running ? [el('p', 'help', '另一个范围的导出任务正在运行。')] : []));
      }
      return;
    }
    const fields = [current.running, current.stage, current.done, current.total, current.copied, current.skipped,
      current.bytes, current.checked_bytes, current.current_item, current.finished_at, current.error];
    const results = list(current.accounts);
    const issues = list(current.issues);
    if (!displaySignature(progressBody, [fields, results.length, issues.length, current.started_at])) return;
    const folders = issueList('各账号输出目录', results, result => el('div', 'stack',
      el('p', 'help', '@' + accountName(result.account) + ' · ' + number(result.indexed) + ' 个文件'),
      el('p', 'path', result.directory),
      el('div', 'actions', action('打开此目录', () => openExportDirectory(result.directory)))));
    const warnings = issueList('保留或跳过的文件', issues, issue =>
      el('div', 'stack separator', el('p', 'help', (issue.account ? '@' + accountName(issue.account) + ' · ' : '') + (issue.message || issue.reason)),
        el('p', 'path', issue.path)));
    progressBody.replaceChildren(...progressPanel({
      title: current.stage || (current.running ? '导出中' : '导出结果'),
      value: current.done, max: current.total, label: '导出进度', active: current.running,
      summary: '已处理 ' + number(current.done) + ' / ' + number(current.total) + ' · 导出 ' + number(current.copied) +
        ' · 跳过 ' + number(current.skipped) + ' · 已复制 ' + bytes(current.bytes) + ' · 已核对 ' + bytes(current.checked_bytes),
      paths: [current.current_item], finishedAt: current.finished_at, error: current.error, footer: [folders, warnings]
    }));
  };
  progress.append(el('div', 'actions', start, stop, open), progressBody);
  content.append(chosen, el('div', 'actions', choose), formatOptions, exportHelp, feedback, progress);
  void ensureExportDirectory().then(() => progress.update()).catch(error => {
    if (feedback.isConnected) feedback.replaceChildren(notice(errorText(error), true));
  });
  return panel;
}

function pathDialog(title, initial, placeholder, submitLabel, submit) {
  const value = input('text', initial ?? '', placeholder);
  value.spellcheck = false;
  value.autocomplete = 'off';
  const confirm = action(submitLabel, async () => { await submit(value.value.trim()); dialog.close(); }, { cls: 'primary' });
  value.addEventListener('keydown', event => { if (event.key === 'Enter') confirm.click(); });
  showDialog(title, [field('目录路径（留空使用本机选择器）', value),
    el('div', 'actions', button('取消', closeDialog), confirm)]);
}

async function changeStorage(path) {
  await settleWrites();
  const response = await post('/api/storage/choose', path ? { path } : {});
  const chosen = response?.status ?? response;
  if (!chosen) return;
  acceptStorage(chosen);
  state.settings.clear();
  setAccounts([]);
  state.gallery.account = '';
  state.history.account = '';
  state.failures.clear();
  state.jobs = {};
  resetExportState();
  for (const key of Object.keys(endpoints)) jobRevisions.set(key, (jobRevisions.get(key) || 0) + 1);
  await Promise.all([
    refreshLibrary().catch(error => notify(errorText(error), true)),
    refreshConnection(),
    reloadPreferences().catch(error => notify(errorText(error), true))
  ]);
  // 新目录的导出位置要重新读取，避免新面板沿用旧目录。
  void ensureExportDirectory().catch(error => notify(errorText(error), true));
  navigate('overview', '', 'archive', { fragment: 'overview-storage' });
  refreshSoon();
  notify('已切换数据目录');
}

async function reloadPreferences() {
  await Promise.allSettled(state.preferenceWrites.values());
  const result = await api('/api/preferences');
  const theme = ['system', 'light', 'dark'].includes(result.theme) ? result.theme : 'system';
  state.preferences = {
    theme, page_size: Number(result.page_size) === 100 ? 100 : 50,
    gallery_page_size: Number(result.gallery_page_size) === 96 ? 96 : 48,
    selected_account: result.selected_account || null
  };
  state.confirmedPreferences = { ...state.preferences };
  applyTheme(theme);
}

async function refreshConnection() {
  const [login, network] = await Promise.allSettled([api('/api/login'), api('/api/network/route')]);
  if (login.status === 'fulfilled') state.login = login.value;
  else notify(errorText(login.reason), true);
  if (network.status === 'fulfilled') {
    state.network = typeof network.value === 'string' ? { route: network.value } : network.value;
  } else notify(errorText(network.reason), true);
  syncChrome();
  updateOverview();
}

function openLayout(layout, directory) {
  const label = layout === 'C' ? 'C · 按账号再分类型' : 'A · 按账号与月份';
  const confirm = lock(action('确认整理', async () => {
    writeJob('layout', await post('/api/layout/organize', { layout, directory }));
    dialog.close();
  }, { cls: 'primary' }));
  showDialog('确认整理存储结构', [
    el('p', 'help', '将按 ' + label + ' 整理约 ' + number(state.storage?.media) + ' 个媒体文件。执行前会备份索引。'),
    el('p', 'path path-box', directory), el('p', 'help', '可随时停止，已移动的文件会保留，下次可以继续。'),
    el('div', 'actions', button('取消', closeDialog), confirm)
  ]);
  updateLocks();
}

function overviewStorage() {
  const [panel, contents] = card('本机数据', 'drive', 'overview-storage');
  const data = el('div', 'stack');
  const status = el('div', 'stack separator');
  const organize = lock(button('整理存储结构', () => openLayout(layout.value, state.storage.path)));
  const layout = select({ C: 'C · 按账号再分类型', A: 'A · 按账号与月份' }, 'C', () => updateButtons());
  const init = lock(action('初始化数据目录', async () => {
    acceptStorage(await post('/api/storage/init'));
    await Promise.all([refreshLibrary(), refreshConnection(), reloadPreferences()]);
  }, { cls: 'primary' }));
  const choose = lock(button('切换目录', () => pathDialog('切换本机数据目录', '', '输入数据目录路径', '选择目录', changeStorage)));
  const open = action('打开媒体位置', () => openMediaLocation());
  const legacy = button('导入旧库', openLegacy);
  const controls = el('div', 'actions', init, choose, open, legacy);
  const arrangement = el('div', 'actions', field('存储结构', layout), organize);
  const stop = action('停止整理', async () => {
    checkResponse(await post('/api/layout/stop'));
    refreshSoon();
    notify('已请求停止整理');
  }, { cls: 'danger' });
  const layoutInfo = el('div', 'stack');
  status.id = 'layout-progress';
  status.append(layoutInfo, el('div', 'actions', stop));
  status.update = () => {
    const current = state.jobs.layout;
    const visible = Boolean(current?.running || current?.stage || current?.error);
    setHidden(status, !visible);
    setHidden(stop, !current?.running);
    if (visible && displaySignature(layoutInfo, current)) {
      layoutInfo.replaceChildren(...progressPanel({
        title: current.stage || '整理存储结构',
        value: current.done, max: current.total, label: '整理进度', active: current.running,
        summary: '已处理 ' + number(current.done) + ' / ' + number(current.total) + ' · 已移动 ' + number(current.renamed),
        paths: [current.current, current.backup && '索引备份  ' + current.backup], error: current.error
      }));
    }
    updateButtons();
  };
  function updateButtons() {
    const ready = state.storage?.initialized;
    init.hidden = Boolean(ready);
    open.hidden = !ready;
    arrangement.hidden = !ready;
    organize.dataset.unavailable = String(!ready || (layout.value === state.storage?.layout &&
      !(state.jobs.layout?.layout === layout.value && (state.jobs.layout.stopped || state.jobs.layout.error))));
    updateLocks();
  }
  panel.update = () => {
    const storage = state.storage;
    if (displaySignature(data, storage)) {
      data.replaceChildren(el('p', 'path path-box', storage?.path || '尚未选定数据目录'),
        el('p', 'help', storage?.initialized ? number(storage.sources) + ' 条媒体来源 · ' +
          number(storage.pending) + ' 项待重试' : '初始化数据目录后即可归档。'));
    }
    if (layout.dataset.serverValue !== storage?.layout) {
      layout.value = storage?.layout || 'C';
      layout.dataset.serverValue = storage?.layout || 'C';
    }
    updateButtons();
  };
  contents.append(data, controls, arrangement, status);
  return panel;
}

function applyLogin(value) {
  state.login = value;
  syncChrome();
  updateOverview();
}

function overviewLogin() {
  const [panel, contents] = card('手动凭据登录', 'user', 'overview-login');
  const display = el('div', 'login-status');
  const feedback = el('div', 'login-feedback');
  const auth = input('password');
  const csrf = input('password');
  for (const control of [auth, csrf]) {
    control.autocomplete = 'off';
    control.maxLength = 4096;
    control.required = true;
  }
  const proxy = () => $('#proxy')?.value.trim() ?? state.login?.proxy ?? '';
  const manualSave = lock(button('验证并保存凭据', () => {}, { cls: 'primary' }));
  manualSave.type = 'submit';
  const saveCredential = async () => {
    const auth_token = auth.value.trim();
    const ct0 = csrf.value.trim();
    if (!auth_token || !ct0) throw new Error('请填写 auth_token 和 ct0');
    const result = checkResponse(await post('/api/login/manual', { auth_token, ct0, proxy: proxy() }));
    auth.value = csrf.value = '';
    applyLogin(result);
    feedback.replaceChildren(notice('已验证并保存凭据。'));
    await refreshConnection();
  };
  const form = el('form', 'stack', el('div', 'fields', field('auth_token', auth), field('ct0', csrf)),
    el('div', 'actions', manualSave));
  form.addEventListener('submit', event => { event.preventDefault(); void run(manualSave, saveCredential, feedback); });
  const guide = el('ol', 'login-steps',
    el('li', '', '在自己的浏览器登录 X，打开 ', el('code', '', 'https://x.com'), '，按 ', el('kbd', '', 'F12'), '。'),
    el('li', '', '在开发者工具中选择 Application（应用）→ Cookies → ', el('code', '', 'https://x.com'), '。'),
    el('li', '', '从 Value（值）列复制 ', el('code', '', 'auth_token'), ' 和 ', el('code', '', 'ct0'), '，分别粘贴到下方再提交。'));
  const manual = details('更新/更换凭据', el('div', 'stack', guide,
    el('p', 'help', '为减少杀毒软件误报，XArchive 不再自动启动或读取浏览器。凭据仅通过本机 Windows DPAPI 加密保存。'), form));
  const summary = manual.firstElementChild;
  let wasSaved;
  manual.addEventListener('toggle', () => { if (!manual.open) auth.value = csrf.value = ''; });
  panel.update = () => {
    const login = state.login;
    const saved = Boolean(login?.saved);
    const controlsReady = Boolean(state.storage?.initialized);
    const account = login?.account?.screen_name;
    if (displaySignature(display, [saved, account, login?.verified_at, controlsReady])) {
      display.replaceChildren(...[
        el('p', 'caption', el('strong', '', saved ? '已登录' + (account ? ' @' + account : '') : '未登录')),
        saved && el('p', 'help', '验证时间 ' + dateTime(login.verified_at)),
        !controlsReady && el('p', 'help', '请先初始化本机数据目录。')
      ].filter(Boolean));
    }
    if (wasSaved !== saved) {
      const focusWasInForm = form.contains(document.activeElement);
      summary.hidden = !saved;
      manual.open = !saved;
      wasSaved = saved;
      if (saved && focusWasInForm) summary.focus({ preventScroll: true });
    }
    auth.disabled = csrf.disabled = !controlsReady;
    manualSave.dataset.unavailable = String(!controlsReady);
    updateLocks();
  };
  contents.append(display, manual, feedback);
  return panel;
}

function rateLimits(rates) {
  return Object.entries(rates ?? {}).map(([operation, rate]) => el('p', 'help', operation + ' · 剩余 ' +
    (rate.remaining ?? '未知') + ' · 恢复 ' + dateTime(rate.reset_at)));
}

function openPlatformOverride() {
  const patch = el('textarea');
  patch.rows = 8;
  patch.spellcheck = false;
  patch.placeholder = '{}';
  const submit = lock(action('保存覆写参数', async () => {
    let parsed;
    try { parsed = JSON.parse(patch.value); }
    catch { throw new Error('请输入有效的 JSON 对象'); }
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error('请输入有效的 JSON 对象');
    const result = checkResponse(await post('/api/platform/override', { patch_json: patch.value }));
    dialog.close();
    notify(result.message || '接口参数已覆写');
  }, { cls: 'primary' }));
  showDialog('覆写 platform.json 参数', [
    el('p', 'help', '仅填写要更新的参数。服务将校验 JSON 并保存到本机。'),
    field('JSON 参数', patch), el('div', 'actions', button('取消', closeDialog), submit)
  ]);
  updateLocks();
}

function overviewNetwork() {
  const [panel, contents] = card('网络与连接', 'network', 'overview-network');
  const proxy = input('text', state.login?.proxy ?? '', '例如 http://127.0.0.1:7890');
  proxy.id = 'proxy';
  proxy.spellcheck = false;
  proxy.autocomplete = 'off';
  const route = el('p', 'caption');
  const target = input('text', state.networkTarget ?? '', '可选，输入 @账号名');
  target.spellcheck = false;
  target.maxLength = 80;
  target.addEventListener('input', () => { state.networkTarget = target.value; });
  const timeline = checkbox('诊断包含时间线', Boolean(state.includeTimeline));
  timeline.firstElementChild.addEventListener('change', event => { state.includeTimeline = event.currentTarget.checked; });
  const results = el('div', 'stack');
  const save = lock(action('保存代理', async () => {
    checkResponse(await post('/api/network/proxy', { proxy: proxy.value.trim() }));
    await refreshConnection();
    notify('已保存代理设置');
  }, undefined, results));
  const diagnose = lock(action('连接诊断', async () => {
    const report = await post('/api/network/diagnose', { target: target.value.trim(), include_timeline: timeline.firstElementChild.checked });
    const rows = list(report.items).map(item => [item.label, item.status, el('td', 'wrap', item.detail)]);
    results.replaceChildren(...[
      makeTable(['项目', '状态', '详情'], rows, '暂无诊断明细。'), ...rateLimits(report.rate_limits),
      report.error && notice(errorText(report.error), true)
    ].filter(Boolean));
  }, undefined, results));
  const probe = lock(action('接口探测', async () => {
    if (!target.value.trim()) throw new Error('请输入要探测的账号');
    const report = await post('/api/platform/probe', { target: target.value.trim() });
    const stats = report.stats;
    results.replaceChildren(...[
      notice((report.stage || '接口探测') + ' · ' + (report.ok ? '通过' : '未通过'), !report.ok),
      stats && el('p', 'help', '推文 ' + number(stats.tweets) + ' · 图片 ' + number(stats.images) + ' · 视频 ' + number(stats.videos) +
        ' · GIF ' + number(stats.gifs) + ' · 不可用 ' + number(stats.unavailable)),
      ...list(report.notices).map(item => el('p', 'help', item)),
      ...rateLimits(report.rate_limits), report.error && notice(errorText(report.error), true)
    ].filter(Boolean));
  }, undefined, results));
  const refresh = lock(action('刷新接口参数', async () => {
    const report = await post('/api/platform/refresh');
    results.replaceChildren(...[
      notice(report.ok ? '已刷新接口参数' : errorText(report.error) || '刷新未完成', !report.ok),
      list(report.updated_operations).length && el('p', 'help', report.updated_operations.join(' · ')),
      ...list(report.notices).map(item => el('p', 'help', item))
    ].filter(Boolean));
  }, undefined, results));
  const override = lock(button('高级 · 覆写平台参数', openPlatformOverride, { cls: 'text-button' }));
  const actions = [save, diagnose, probe, refresh, override];
  contents.append(route, field('代理地址', proxy), el('p', 'help', '留空时使用系统代理设置。'),
    el('div', 'actions', save, diagnose), details('接口工具', el('div', 'stack',
      field('目标账号', target), timeline, el('div', 'actions', probe, refresh, override))), results);
  panel.update = () => {
    const serverProxy = state.login?.proxy ?? '';
    if (proxy.dataset.serverValue !== serverProxy) {
      proxy.dataset.serverValue = serverProxy;
      proxy.value = serverProxy;
    }
    route.textContent = '当前路线  ' + (state.network?.route || '待确认');
    for (const control of actions) control.dataset.unavailable = String(!state.storage?.initialized || state.login?.pending);
    updateLocks();
  };
  return panel;
}

function updateOverview() {
  if (state.route !== 'overview') return;
  const hero = $('#overview-hero');
  if (hero && displaySignature(hero, [state.storage, state.accounts.length])) {
    const storage = state.storage;
    hero.replaceChildren(heading('归档库概览', '管理本机保存的 X 推文、媒体与归档任务。'),
      metrics([['已归档账号', number(state.accounts.length)], ['推文', number(storage?.tweets)],
        ['媒体', number(storage?.media)], ['本机占用', bytes(storage?.bytes)]]));
  }
  for (const id of ['overview-storage', 'overview-login', 'overview-network']) document.getElementById(id)?.update?.();
}

function renderOverview() {
  const hero = el('section', 'hero');
  hero.id = 'overview-hero';
  const cards = el('div', 'card-grid', overviewStorage(), overviewLogin(), overviewNetwork(), exportPanel());
  view.replaceChildren(hero, cards);
  updateOverview();
}

function openLegacy() {
  const source = input('text', '', '留空使用本机文件选择器');
  source.spellcheck = false;
  source.autocomplete = 'off';
  let selection;
  const selected = el('div', 'stack');
  const summary = el('div', 'stack');
  const report = el('div', 'stack');
  const controls = el('div', 'stack');
  controls.id = 'legacy-progress';
  const feedback = el('div', 'stack');
  const choose = lock(action('选择旧库文件', async () => {
    const path = source.value.trim();
    selection = await post('/api/legacy/choose', path ? { path } : {});
    selected.replaceChildren(...(!selection ? [] : [
      field('旧库文件', el('span', 'path path-box', selection.path)),
      field('导入目录', el('span', 'path path-box', selection.destination))
    ]));
    controls.update();
  }, undefined, feedback));
  const start = button('确认导入', () => {
    if (!selection || state.legacyStarting || jobRunning('legacy')) return;
    const parameters = { path: selection.path, destination: selection.destination };
    state.legacyStarting = true;
    controls.update();
    updateLocks();
    refreshSoon();
    void run(null, async () => {
      try {
        const result = await post('/api/legacy/import', parameters);
        const previous = state.jobs.legacy;
        writeJob('legacy', { progress: { ...previous?.progress, running: false, stage: result.stopped ? '导入已停止' : '导入已结束' }, report: result });
        await refreshLibrary();
      } finally {
        state.legacyStarting = false;
        controls.update();
        updateLocks();
      }
    }, feedback);
  }, { cls: 'primary' });
  lock(start);
  const stop = action('停止导入', async () => {
    checkResponse(await post('/api/legacy/stop'));
    refreshSoon();
    if (feedback.isConnected) feedback.append(notice('已请求停止导入'));
  }, { cls: 'danger' }, feedback);
  controls.append(el('div', 'actions', choose, start, stop));

  function renderReport(value) {
    if (!value) return [];
    const counts = value.counts ?? {};
    return [
      notice(value.stopped ? '导入已停止' : value.passed ? '导入核对通过' : '导入核对未通过', !value.passed && !value.stopped),
      detailList([
        ['推文', number(counts.imported_tweets) + ' / ' + number(counts.old_tweets)],
        ['唯一媒体', number(counts.imported_media) + ' / ' + number(counts.expected_media)],
        ['来源', number(counts.imported_sources) + ' / ' + number(counts.old_sources)],
        ['摘要核对', number(counts.digests_checked)]
      ]),
      value.error && notice(errorText(value.error), true),
      issueList('导入说明', list(value.notices)), issueList('缺失文件', list(value.missing)),
      issueList('不一致记录', list(value.mismatches)),
      issueList('旧版待重试队列', list(value.pending), entry => el('div', 'stack',
        el('strong', '', entry.key), el('pre', 'path', (JSON.stringify(entry.items, null, 2) ?? '').slice(0, 6000)))),
      value.report_path && el('p', 'path', '完整报告  ' + value.report_path),
      value.snapshot && el('p', 'path', '只读副本  ' + value.snapshot)
    ].filter(Boolean);
  }

  controls.update = () => {
    const current = state.jobs.legacy;
    const progress = current?.progress;
    const pending = state.legacyStarting;
    const running = Boolean(progress?.running || pending);
    start.dataset.unavailable = String(!selection);
    start.hidden = !selection || running;
    choose.hidden = running;
    stop.hidden = !progress?.running;
    if (displaySignature(summary, [running, progress?.stage, progress?.done, progress?.total])) {
      summary.replaceChildren(...(running ? progressPanel({
        lead: (progress?.running ? progress.stage || '正在导入旧库…' : '正在启动导入…') +
          ' · ' + number(progress?.done) + ' / ' + number(progress?.total),
        value: progress?.done, max: progress?.total, label: '旧库导入进度', active: true
      }) : []));
    }
    const value = current?.report;
    if (value !== report.lastReport && displaySignature(report, value ?? null)) report.replaceChildren(...renderReport(value));
    report.lastReport = value;
  };
  source.addEventListener('input', () => {
    selection = null;
    selected.replaceChildren();
    controls.update();
    updateLocks();
  });
  showDialog('导入旧库', [
    el('p', 'help', '请先关闭旧版程序，再选择旧库文件。导入完成后可查看核对报告。'),
    field('旧库文件路径', source), selected, controls, feedback, summary, report
  ]);
  controls.update();
  updateLocks();
  refreshSoon();
}

function openAbout() {
  const search = input('search', '', '包名或许可名称');
  const sections = select({}, '', value => void load(Number(value)), '许可章节');
  const contents = el('textarea', 'license');
  contents.readOnly = true;
  contents.setAttribute('aria-label', '许可全文');
  const status = el('div', 'stack');
  const count = el('span', 'help');
  let index = 0;
  let titles = [];
  let loading = false;
  const previous = button('上一节', () => load(index - 1), { symbol: 'prev' });
  const next = button('下一节', () => load(index + 1), { symbol: 'next' });
  function updateList() {
    const query = search.value.trim().toLowerCase();
    const choices = titles.map((title, index) => [title, index]).filter(([title]) => String(title).toLowerCase().includes(query));
    const options = choices.map(([title, section]) => {
      const option = el('option', '', title);
      option.value = section;
      return option;
    });
    if (choices.length && !choices.some(([, section]) => section === index)) {
      const option = el('option', '', '选择匹配章节');
      option.value = '';
      option.disabled = true;
      options.unshift(option);
    }
    sections.replaceChildren(...options);
    sections.value = choices.some(([, section]) => section === index) ? String(index) : '';
    count.textContent = titles.length ? '第 ' + (index + 1) + ' / ' + titles.length + ' 节' : '';
    previous.disabled = loading || index <= 0;
    next.disabled = loading || index >= titles.length - 1;
    sections.disabled = loading || !choices.length;
    if (!loading && query && !choices.length) status.replaceChildren(el('p', 'help', '没有匹配的许可章节。'));
    else if (!loading && !status.querySelector('.error')) status.replaceChildren();
  }
  const load = async section => {
    loading = true;
    updateList();
    status.replaceChildren(el('p', 'help', '正在读取许可…'));
    try {
      const result = await api(requestURL('/api/licenses', { section }));
      if (!sections.isConnected) return;
      index = Number(result.section) || 0;
      titles = list(result.titles);
      contents.value = result.text ?? '';
      contents.scrollTop = 0;
      status.replaceChildren();
    } catch (error) {
      status.replaceChildren(retryPane(error, () => load(section)));
    } finally {
      loading = false;
      updateList();
    }
  };
  search.addEventListener('input', updateList);
  showDialog('关于 XArchive', [
    el('p', 'caption', [state.program?.name || 'XArchive', state.program?.version && 'v' + state.program.version,
      state.program?.development && '开发模式'].filter(Boolean).join(' · ')),
    el('p', 'help', '个人 X 媒体归档工具，与 X Corp. 无隶属关系。'),
    el('h3', '', '开源许可'), field('搜索章节', search), field('许可章节', sections),
    el('div', 'actions', previous, count, next), status, contents
  ]);
  void load(0);
}

function requestShutdown() {
  confirmAction('停止服务', '停止后，本页将断开与本机服务的连接。正在运行的任务会由本机服务处理。', '确认停止', async () => {
    await settleWrites();
    checkResponse(await post('/api/shutdown'));
    state.shutdown = true;
    clearTimeout(pollTimer);
    clearTimeout(cooldownTimer);
    viewCleanup();
    $('#header-status').replaceChildren(el('span', 'pill', '本机服务已关闭'));
    for (const control of document.querySelectorAll('.topbar button, .topbar select, .sidebar button, .sidebar input')) control.disabled = true;
    renderView();
    $('#workspace').focus({ preventScroll: true });
  }, true);
}

function settleWrites() {
  const writes = [...[...state.settings.keys()].map(flushSettings), ...state.preferenceWrites.values()];
  return Promise.allSettled(writes);
}

function accountSearch(event) {
  event.preventDefault();
  const control = $('#account-search');
  const query = handle(control.value);
  if (!query || !state.ready || state.shutdown) return;
  const exact = state.accounts.find(row => row.norm === query);
  const matches = filterAccounts(query);
  const found = exact ?? (!control.value.trim().startsWith('@') && matches.length ? matches[0] : null);
  if (found) {
    navigate('account', found.screen_name, 'archive', { focus: true });
    return;
  }
  if (!/^[a-z0-9_]{1,15}$/i.test(query)) {
    if (!matches.length) notify('请输入 1–15 位英文字母、数字或下划线组成的 X 账号名。', true);
    return;
  }
  void run(control, async () => {
    const settings = await post('/api/accounts', { account: query });
    const name = accountName(settings.target) || query;
    settingsRecord(name).value = settings;
    control.value = '';
    if (!state.accounts.some(row => sameAccount(row.screen_name, name))) setAccounts([...state.accounts, { screen_name: name }]);
    navigate('account', name, 'archive', { focus: true });
    await refreshLibrary();
    notify('已添加 @' + name);
  });
}

async function boot() {
  try {
    state.program = await api('/api/program');
  } catch (error) {
    const feedback = el('div', 'stack', notice(errorText(error), true), el('div', 'actions', action('重新连接', boot)));
    view.replaceChildren(heading('无法连接本机服务', '请确认 XArchive 服务正在运行。'), feedback);
    return;
  }
  const results = await Promise.allSettled([reloadPreferences(), refreshLibrary(), refreshConnection()]);
  // 登录接口自行提示失败，这里补偏好与归档库读取的失败提示。
  if (results[0].status === 'rejected' && state.storage?.initialized) notify(errorText(results[0].reason), true);
  if (results[1].status === 'rejected') notify(errorText(results[1].reason), true);
  state.ready = true;
  const last = state.accounts.find(row => sameAccount(row.screen_name, state.preferences.selected_account));
  if (last) navigate('account', last.screen_name, 'archive', { persist: false });
  else navigate('overview', '', 'archive', { persist: false });
  refreshSoon();
}

$('#nav').append(...Object.entries(nav).map(([key, label]) => {
  const control = button(label, () => {
    if (state.ready && !state.shutdown) navigate(key, '', 'archive', { focus: true });
  }, { cls: 'nav-button', symbol: icons[key] });
  control.dataset.route = key;
  if (key === 'queue') control.append(el('span', 'badge'));
  return control;
}));
$('#brand').addEventListener('click', event => {
  event.preventDefault();
  if (state.ready && !state.shutdown) navigate('overview', '', 'archive', { focus: true });
});
$('#theme').addEventListener('change', event => {
  const theme = event.currentTarget.value;
  applyTheme(theme);
  savePreference('theme', theme);
});
$('#account-form').addEventListener('submit', accountSearch);
$('#account-search').addEventListener('input', syncChrome);
$('#enqueue-all').addEventListener('click', event => run(event.currentTarget, enqueueAll));
$('#about').addEventListener('click', openAbout);
$('#shutdown').addEventListener('click', requestShutdown);
$('#close-dialog').addEventListener('click', closeDialog);
document.addEventListener('keydown', event => {
  if (!dialog.open || !dialog.classList.contains('lightbox') || event.ctrlKey || event.altKey || event.metaKey) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    closeDialog();
  } else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    event.preventDefault();
    const direction = event.key === 'ArrowLeft' ? '.lightbox-previous' : '.lightbox-next';
    dialogBody.querySelector(direction)?.click();
  }
}, { capture: true });
dialog.addEventListener('cancel', event => {
  if (dialogBody.getAttribute('aria-busy') === 'true') event.preventDefault();
});
dialog.addEventListener('close', () => {
  if (dialog.open) return;
  dialogBody.querySelector('video')?.pause();
  dialogBody.replaceChildren();
});
syncChrome();
void boot();
