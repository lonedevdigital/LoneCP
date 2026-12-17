<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import CodeEditor from '../lib/components/CodeEditor.svelte';
  import LogViewer from '../lib/components/LogViewer.svelte';
  import FolderPickerModal from '../lib/components/FolderPickerModal.svelte';

  interface DomainRec {
    id: number;
    domain: string;
    mode: string;
    upstream_port: number;
    root_path: string;
    php_version: string;
    websocket_enabled: boolean;
    max_body_mb: number;
    ssl_enabled: boolean;
    force_https: boolean;
    ssl_expires_at: string | null;
  }

  let domains = $state<DomainRec[]>([]);
  let formModal = $state(false);
  let fDomain = $state('');
  let fMode = $state<'proxy' | 'static' | 'php' | 'hybrid'>('proxy');
  let fPort = $state(3001);
  let fRoot = $state('/var/www/lonecp-apps');
  let fPhp = $state('8.3');
  let fWs = $state(true);
  let fBodyMb = $state(50);
  let fForceHttps = $state(false);
  let rootPickerOpen = $state(false);

  let configDom = $state<DomainRec | null>(null);
  let configText = $state('');

  let sslDom = $state<DomainRec | null>(null);
  let sslEmail = $state('');
  let sslBusy = $state(false);

  let logDom = $state<DomainRec | null>(null);
  let logStream = $state<'access' | 'error'>('access');
  let logLines = $state<string[]>([]);

  async function loadDomains() {
    try {
      domains = await api<DomainRec[]>('/domains');
    } catch (e: any) {
      app.notify(e?.message || 'Failed to load domains', 'error');
    }
  }

  async function saveDomain(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/domains', {
        method: 'POST',
        body: JSON.stringify({
          domain: fDomain,
          mode: fMode,
          upstream_port: Number(fPort),
          root_path: fRoot,
          php_version: fPhp,
          websocket_enabled: fWs,
          max_body_mb: Number(fBodyMb),
          force_https: fForceHttps,
        }),
      });
      app.notify(res.message, 'success');
      formModal = false;
      fDomain = '';
      await loadDomains();
    } catch (err: any) {
      app.notify(err?.message || 'nginx -t validation failed', 'error');
    }
  }

  async function removeDomain(id: number) {
    if (!confirm('Delete this domain vhost?')) return;
    await api(`/domains/${id}`, { method: 'DELETE' });
    await loadDomains();
  }

  async function openRawConfig(d: DomainRec) {
    configDom = d;
    const res = await api<{ content: string }>(`/domains/${d.id}/config`);
    configText = res.content;
  }

  async function saveRawConfig() {
    if (!configDom) return;
    try {
      const res = await api<{ message: string }>(`/domains/${configDom.id}/config`, {
        method: 'PUT',
        body: JSON.stringify({ content: configText }),
      });
      app.notify(res.message, 'success');
      configDom = null;
    } catch (err: any) {
      app.notify(err?.message || 'nginx -t rolled back changes', 'error');
    }
  }

  async function issueSsl(e: SubmitEvent) {
    e.preventDefault();
    if (!sslDom) return;
    sslBusy = true;
    try {
      await api(`/domains/${sslDom.id}/ssl`, {
        method: 'POST',
        body: JSON.stringify({ email: sslEmail }),
      });
      app.notify(`SSL enabled for ${sslDom.domain}`, 'success');
      sslDom = null;
      await loadDomains();
    } catch (err: any) {
      app.notify(err?.message || 'Certbot SSL failed', 'error');
    } finally {
      sslBusy = false;
    }
  }

  async function openLogs(d: DomainRec, kind: 'access' | 'error' = 'access') {
    logDom = d;
    logStream = kind;
    const res = await api<{ lines: string[] }>(
      `/logs?source=nginx&target=${encodeURIComponent(d.domain)}&stream=${kind}&lines=300`
    );
    logLines = res.lines;
  }

  onMount(loadDomains);
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Domains &amp; SSL Manager</h2>
      <p class="text-xs text-fg-muted mt-0.5">Nginx vhost automation with atomic nginx -t rollback &amp; Let's Encrypt Auto SSL</p>
    </div>
    <button type="button" onclick={() => (formModal = true)} class="inline-flex items-center gap-1.5 px-3 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90">
      <Icon name="plus" size={15} /> Add Domain
    </button>
  </div>

  <div class="rounded border bg-surface-lowest overflow-x-auto">
    <table class="w-full text-left text-xs">
      <thead class="bg-surface-low border-b text-fg-muted">
        <tr>
          <th class="px-3 py-2.5 font-medium">Domain</th>
          <th class="px-3 py-2.5 font-medium">Routing Mode</th>
          <th class="px-3 py-2.5 font-medium">Target</th>
          <th class="px-3 py-2.5 font-medium">SSL Status</th>
          <th class="px-3 py-2.5 font-medium text-right">Actions</th>
        </tr>
      </thead>
      <tbody class="divide-y">
        {#if domains.length === 0}
          <tr><td colspan="5" class="px-4 py-8 text-center text-fg-muted">No domains configured yet.</td></tr>
        {/if}
        {#each domains as d}
          <tr class="hover:bg-surface-low/60">
            <td class="px-3 py-2.5 font-mono font-semibold">{d.domain}</td>
            <td class="px-3 py-2.5">
              <span class="px-2 py-0.5 rounded-xs bg-surface-high font-mono uppercase text-[11px]">{d.mode}</span>
            </td>
            <td class="px-3 py-2.5 font-mono text-fg-muted">
              {#if d.mode === 'proxy'}
                127.0.0.1:{d.upstream_port}
              {:else if d.mode === 'hybrid'}
                /api → :{d.upstream_port} · {d.root_path}
              {:else if d.mode === 'php'}
                PHP {d.php_version} · {d.root_path}
              {:else}
                {d.root_path}
              {/if}
            </td>
            <td class="px-3 py-2.5">
              {#if d.ssl_enabled}
                <div class="flex flex-col gap-0.5">
                  <span class="px-2 py-0.5 rounded-full text-[11px] bg-success-container text-success-fg font-medium w-fit">
                    HTTPS {d.force_https ? '(Forced)' : ''}
                  </span>
                  {#if d.ssl_expires_at}
                    <span class="text-[10px] font-mono text-fg-muted">Exp: {d.ssl_expires_at.slice(0, 16)}</span>
                  {/if}
                </div>
              {:else}
                <span class="px-2 py-0.5 rounded-full text-[11px] bg-surface-high text-fg-muted">HTTP Only</span>
              {/if}
            </td>
            <td class="px-3 py-2.5 text-right whitespace-nowrap space-x-1">
              <button type="button" onclick={() => (sslDom = d)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">SSL</button>
              <button type="button" onclick={() => openRawConfig(d)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Config</button>
              <button type="button" onclick={() => openLogs(d, 'access')} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Logs</button>
              <button type="button" onclick={() => removeDomain(d.id)} class="px-2 py-1 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]">Delete</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#if logDom}
    <div class="rounded border bg-surface-lowest p-4 space-y-3">
      <div class="flex items-center justify-between">
        <div class="flex items-center gap-2">
          <h3 class="text-sm font-semibold">Nginx Logs — {logDom.domain}</h3>
          <button type="button" onclick={() => openLogs(logDom!, 'access')} class="px-2.5 py-1 rounded-xs text-xs {logStream === 'access' ? 'bg-primary-container text-white' : 'border bg-surface-low'}">Access Log</button>
          <button type="button" onclick={() => openLogs(logDom!, 'error')} class="px-2.5 py-1 rounded-xs text-xs {logStream === 'error' ? 'bg-danger text-white' : 'border bg-surface-low'}">Error Log</button>
        </div>
        <button type="button" onclick={() => (logDom = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={16} /></button>
      </div>
      <LogViewer
        lines={logLines}
        heightClass="h-60"
        filename={`nginx-${logDom.domain}-${logStream}.log`}
        emptyText="No Nginx log lines recorded for this domain yet."
      />
    </div>
  {/if}
</div>

{#if formModal}
  <div class="fixed inset-0 z-40 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={saveDomain} class="w-full max-w-lg rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Add / Update Domain</h3>
        <button type="button" onclick={() => (formModal = false)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <div class="grid grid-cols-2 gap-3">
        <div>
          <label for="dom-name" class="block text-xs text-fg-muted mb-1">Domain / Subdomain</label>
          <input id="dom-name" bind:value={fDomain} required placeholder="app.example.com" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
        <div>
          <label for="dom-mode" class="block text-xs text-fg-muted mb-1">Mode</label>
          <select id="dom-mode" bind:value={fMode} class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm">
            <option value="proxy">Reverse Proxy (PM2/Port)</option>
            <option value="static">Static / SPA (dist/)</option>
            <option value="php">PHP-FPM</option>
            <option value="hybrid">Hybrid (/api Proxy + Static /)</option>
          </select>
        </div>
      </div>
      {#if fMode === 'proxy' || fMode === 'hybrid'}
        <div>
          <label for="dom-port" class="block text-xs text-fg-muted mb-1">Upstream Port (127.0.0.1)</label>
          <input id="dom-port" type="number" bind:value={fPort} required class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
      {/if}
      {#if fMode !== 'proxy'}
        <div>
          <label for="dom-root" class="block text-xs text-fg-muted mb-1">Document Root Folder</label>
          <div class="flex gap-2">
            <input id="dom-root" bind:value={fRoot} required class="flex-1 h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
            <button type="button" onclick={() => (rootPickerOpen = true)} class="px-3 h-9 rounded-sm border bg-surface-lowest hover:bg-surface-high text-xs font-medium shrink-0">
              Browse...
            </button>
          </div>
        </div>
      {/if}
      {#if fMode === 'php'}
        <div>
          <label for="dom-php" class="block text-xs text-fg-muted mb-1">PHP Version</label>
          <select id="dom-php" bind:value={fPhp} class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm">
            <option value="8.3">PHP 8.3</option>
            <option value="8.2">PHP 8.2</option>
            <option value="8.1">PHP 8.1</option>
          </select>
        </div>
      {/if}
      <div class="grid grid-cols-2 gap-3 items-center">
        <div>
          <label for="dom-body" class="block text-xs text-fg-muted mb-1">Max Upload (MB)</label>
          <input id="dom-body" type="number" bind:value={fBodyMb} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
        <label class="flex items-center gap-2 text-xs pt-4 cursor-pointer">
          <input type="checkbox" bind:checked={fWs} /> Enable WebSocket Upgrade
        </label>
      </div>
      <div class="flex justify-end gap-2 pt-2">
        <button type="button" onclick={() => (formModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save &amp; Test (nginx -t)</button>
      </div>
    </form>
  </div>
{/if}

{#if configDom}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <div class="w-full max-w-3xl rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold font-mono">{configDom.domain}.conf</h3>
        <button type="button" onclick={() => (configDom = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <CodeEditor bind:value={configText} onSave={saveRawConfig} />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (configDom = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="button" onclick={saveRawConfig} class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Validate (nginx -t) &amp; Reload</button>
      </div>
    </div>
  </div>
{/if}

{#if sslDom}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={issueSsl} class="w-full max-w-md rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Auto SSL (Let's Encrypt)</h3>
        <button type="button" onclick={() => (sslDom = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <p class="text-xs text-fg-muted">Issue HTTPS certificate for <strong class="font-mono text-fg">{sslDom.domain}</strong> via Certbot.</p>
      <div>
        <label for="ssl-email" class="block text-xs text-fg-muted mb-1">Admin Email</label>
        <input id="ssl-email" type="email" bind:value={sslEmail} required placeholder="admin@example.com" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
      </div>
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" onclick={() => (sslDom = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" disabled={sslBusy} class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">
          {sslBusy ? 'Issuing...' : 'Issue / Renew SSL'}
        </button>
      </div>
    </form>
  </div>
{/if}

<FolderPickerModal
  open={rootPickerOpen}
  mode="dir"
  title="Select Document Root Folder"
  initialPath={fRoot}
  onSelect={(p) => (fRoot = p)}
  onClose={() => (rootPickerOpen = false)}
/>
