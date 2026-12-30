<script lang="ts">
  import { removeSource, saveSource, type SourceConfig, type SourceCredentials } from '../sourcesApi';
  import { onDestroy, untrack } from 'svelte';

  let { source, onDone, onCancel, busy = $bindable(false) }: {
    source: SourceConfig | null;
    onDone: (saved: SourceConfig | null) => void;
    onCancel: () => void;
    busy: boolean;
  } = $props();

  const seed = untrack(() => source);
  let initial = $state.raw(seed);
  let id = seed?.id ?? crypto.randomUUID();
  let kind = $state<SourceConfig['kind']>(seed?.kind ?? 'opds');
  let name = $state(seed?.name ?? '');
  let address = $state(seed?.baseUrl ?? '');
  let allowLan = $state(seed?.allowLan ?? false);
  let auth = $state(seed ? 'keep' : 'none');
  let username = $state('');
  let secret = $state('');
  let error = $state('');
  let removing = $state(false);
  let remember = $state(true);

  let revision = 0;
  let alive = true;

  function clearLogin() {
    username = secret = error = '';
  }

  $effect.pre(() => {
    const next = source;
    if (next === initial) return;
    revision++;
    initial = next;
    id = next?.id ?? crypto.randomUUID();
    kind = next?.kind ?? 'opds';
    name = next?.name ?? '';
    address = next?.baseUrl ?? '';
    allowLan = next?.allowLan ?? false;
    auth = next ? 'keep' : 'none';
    remember = true;
    busy = removing = false;
    clearLogin();
  });

  onDestroy(() => {
    alive = false;
    revision++;
    clearLogin();
  });

  async function save() {
    if (!alive || busy || removing) return;
    const run = ++revision;
    busy = true;
    error = '';
    try {
      let url: URL;
      try { url = new URL(address.trim()); }
      catch { throw new Error('请填写完整的 HTTP 或 HTTPS 目录地址'); }
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password ||
          /[?#]/.test(url.href) || /[\s\\]/.test(address.trim()))
        throw new Error('目录地址仅支持 HTTP 或 HTTPS，请去掉账号、查询参数和网址片段');
      if (!name.trim()) throw new Error('请输入书库名称');
      let credentials: SourceCredentials | null = null;
      if (auth === 'basic' || auth === 'bearer') {
        if (url.protocol !== 'https:') throw new Error('请使用 HTTPS 地址保护登录凭据');
        if (!secret || (auth === 'basic' && (!username.trim() || username.includes(':'))) ||
          (auth === 'bearer' && !/^[!-~]+$/.test(secret))) throw new Error('请检查账号或令牌格式');
        credentials = auth === 'basic'
          ? { kind: 'basic', username: username.trim(), password: secret }
          : { kind: 'bearer', token: secret };
      }
      const config: SourceConfig = { id, name: name.trim(), kind, baseUrl: url.href, allowLan: (kind === 'opds' || kind === 'webDav') && allowLan, rule: initial?.rule };
      await saveSource(config, credentials
        ? { mode: remember ? 'remember' : 'session', credentials }
        : { mode: auth === 'keep' ? 'keep' : 'clear' });
      if (run !== revision) return;
      clearLogin();
      onDone(config);
    } catch (err) {
      if (run === revision) error = err instanceof Error ? err.message : String(err);
    } finally {
      if (run === revision) busy = false;
    }
  }
  async function remove() {
    if (!alive || busy || !removing || !initial) return;
    const run = ++revision;
    busy = true;
    error = '';
    try {
      await removeSource(id);
      if (run === revision) onDone(null);
    } catch (err) {
      if (run === revision) error = String(err);
    } finally {
      if (run === revision) busy = false;
    }
  }
</script>

<form onsubmit={(e) => { e.preventDefault(); if (!removing) void save(); }} autocomplete="off">
  {#if removing}
    <h3>移除「{initial?.name}」？</h3>
    <p>将删除书库配置和本地凭据，已下载的书籍和阅读进度会保留。</p>
    <div class="actions">
      <button type="button" disabled={busy} onclick={() => (removing = false)}>取消</button>
      <button type="button" class="danger" disabled={busy} onclick={remove}>确认移除</button>
    </div>
  {:else}
    {#if !initial?.rule}
      <label>书源类型<select disabled={busy} value={kind} onchange={(event) => {
        kind = event.currentTarget.value as SourceConfig['kind'];
        allowLan = false;
        clearLogin();
      }}>
        <option value="opds">OPDS 1.2 / 2.0</option><option value="webDav">WebDAV 目录</option><option value="rss">RSS / Atom 订阅</option>
      </select></label>
    {/if}
    <label>书库名称<input disabled={busy} required maxlength="80" placeholder="例如，家庭书房" bind:value={name} /></label>
    <label>{kind === "rss" ? "订阅地址" : "目录地址"}<input disabled={busy} type="url" oninput={clearLogin} required maxlength="4096" placeholder="https://…/opds" spellcheck="false" autocapitalize="off" bind:value={address} /></label>
    <p>请填写完整入口，勿在地址内填写账号或令牌。</p>
    {#if kind === "opds" || kind === "webDav"}
    <label class="lan"><input disabled={busy} type="checkbox" bind:checked={allowLan} />允许访问此书库的局域网地址</label>
    <p>仅在连接可信的家庭 NAS 或自建书库时开启。</p>
    {/if}
    <label>登录方式<select disabled={busy} value={auth} onchange={(event) => { auth = event.currentTarget.value; clearLogin(); }}>
      {#if initial}<option value="keep">保留现有设置</option>{/if}
      <option value="none">{initial ? '无需登录（清除凭据）' : '无需登录'}</option>
      <option value="basic">账号和密码 · Basic</option>
      <option value="bearer">访问令牌 · Bearer</option>
    </select></label>
    {#if auth === 'keep'}
      <p>如已保存登录信息，更换目录地址或书源类型时请选择清除凭据或重新填写。</p>
    {:else if auth === 'basic' || auth === 'bearer'}
      {#if auth === 'basic'}<label>账号<input disabled={busy} required autocomplete="off" bind:value={username} /></label>{/if}
      <label>{auth === 'basic' ? '密码' : '访问令牌'}<input disabled={busy} type="password" required maxlength="8192" autocomplete="new-password" bind:value={secret} /></label>
      <label class="lan"><input disabled={busy} type="checkbox" bind:checked={remember} />在此设备记住登录凭据</label>
      <p>{remember ? '使用 Windows 或 Android 系统密钥保护，不随阅读备份导出。' : '仅本次使用，退出应用后需重新登录。保存后会清除旧的已记住凭据。'}仅通过 HTTPS 同源发送。</p>
    {/if}
    <div class="actions">
      {#if initial}<button type="button" disabled={busy} class="danger" onclick={() => { clearLogin(); removing = true; }}>移除书库</button>{/if}
      <button type="button" disabled={busy} onclick={onCancel}>取消</button>
      <button class="primary" type="submit" disabled={busy}>{busy ? '保存中…' : '保存并连接'}</button>
    </div>
  {/if}
  {#if error}<div role="alert">{error}</div>{/if}
</form>

<style>
  form { display:grid; gap:16px; max-width:470px; margin:8px auto; color:var(--text-primary); }
  label { display:grid; gap:7px; font-size:14px; font-weight:550; }
  input,select,button { font:inherit; color:inherit; border-radius:9px; min-height:40px; }
  input:not([type=checkbox]),select { width:100%; min-width:0; background:var(--bg-panel); border:1px solid var(--border-strong); padding:8px 10px; }
  .lan,.actions { display:flex; align-items:center; gap:8px; flex-wrap:wrap; }
  input[type=checkbox] { width:17px; min-height:17px; margin:0; accent-color:var(--text-accent); }
  .actions { justify-content:flex-end; margin-top:12px; }
  button { border:none; cursor:pointer; background:var(--bg-pill); padding:8px 13px; font-size:14px; }
  button:hover { background:var(--bg-pill-hover); }
  .primary,.primary:hover { background:var(--text-accent); color:var(--bg-panel); }
  .danger,[role=alert] { color:var(--brand-dot); margin-right:auto; }
  p { color:var(--text-secondary); font-size:13px; line-height:1.6; margin:-8px 0 0; }
</style>
