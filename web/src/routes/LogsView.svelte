<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api/client';
  import Icon from '../lib/components/Icon.svelte';

  interface AuditRec {
    id: number;
    timestamp: string;
    username: string;
    ip_address: string;
    action: string;
    target: string;
    status: string;
    detail: string;
  }

  let source = $state<'audit' | 'system' | 'nginx' | 'pm2' | 'panel'>('audit');
  let target = $state('');
  let stream = $state('access');
  let search = $state('');

  let auditRows = $state<AuditRec[]>([]);
  let logLines = $state<string[]>([]);

  async function fetchLogs() {
    if (source === 'audit') {
      const q = search.trim() ? `?search=${encodeURIComponent(search.trim())}` : '';
      auditRows = await api<AuditRec[]>(`/audit${q}`);
      return;
    }
    const params = new URLSearchParams({ source, lines: '300' });
    if (target.trim()) params.set('target', target.trim());
    if (source === 'nginx' || source === 'pm2') params.set('stream', stream);
    if (search.trim()) params.set('search', search.trim());
    const res = await api<{ lines: string[] }>(`/logs?${params.toString()}`);
    logLines = res.lines;
  }

  function downloadCurrentLog() {
    const content =
      source === 'audit'
        ? auditRows.map((r) => `[${r.timestamp}] ${r.username}@${r.ip_address} ${r.action} ${r.target} (${r.status}) ${r.detail}`).join('\n')
        : logLines.join('\n');
    const blob = new Blob([content], { type: 'text/plain' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `lonecp-${source}.log`;
    a.click();
    URL.revokeObjectURL(url);
  }

  onMount(fetchLogs);
</script>

<div class="space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Centralized Logs &amp; Audit Trail</h2>
      <p class="text-xs text-fg-muted mt-0.5">Unified timestamped logs across Panel Audit, Systemd, Nginx, and PM2</p>
    </div>
    <button type="button" onclick={downloadCurrentLog} class="inline-flex items-center gap-1.5 px-3 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
      <Icon name="download" size={14} /> Download .log
    </button>
  </div>

  <div class="flex flex-wrap items-center gap-2">
    {#each [['audit', 'Audit Trail'], ['system', 'System (journalctl)'], ['nginx', 'Nginx Logs'], ['pm2', 'PM2 Logs'], ['panel', 'Panel Log']] as [id, label]}
      <button
        type="button"
        onclick={() => {
          source = id as typeof source;
          stream = id === 'pm2' ? 'stdout' : 'access';
          fetchLogs();
        }}
        class="px-3 py-1.5 rounded-sm text-xs font-medium {source === id ? 'bg-primary-container text-white' : 'border bg-surface-lowest text-fg-muted'}"
      >
        {label}
      </button>
    {/each}
  </div>

  <div class="flex flex-wrap items-center gap-2 rounded border bg-surface-lowest p-3">
    {#if source !== 'audit' && source !== 'panel'}
      <input
        bind:value={target}
        placeholder={source === 'nginx' ? 'Domain (optional)' : source === 'pm2' ? 'PM2 app name (required)' : 'Unit (e.g. nginx)'}
        class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono w-56"
      />
    {/if}
    {#if source === 'nginx'}
      <select bind:value={stream} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs">
        <option value="access">Access Log</option>
        <option value="error">Error Log</option>
      </select>
    {:else if source === 'pm2'}
      <select bind:value={stream} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs">
        <option value="stdout">Stdout</option>
        <option value="stderr">Stderr (Error)</option>
      </select>
    {/if}
    <input bind:value={search} placeholder="Search keyword..." class="flex-1 min-w-[180px] h-8 px-2.5 rounded-xs border bg-surface-low text-xs" />
    <button type="button" onclick={fetchLogs} class="px-3 h-8 rounded-xs bg-primary-container text-white text-xs font-medium">Load Logs</button>
  </div>

  {#if source === 'audit'}
    <div class="rounded border bg-surface-lowest overflow-x-auto">
      <table class="w-full text-left text-xs">
        <thead class="bg-surface-low border-b text-fg-muted">
          <tr>
            <th class="px-3 py-2">Timestamp</th>
            <th class="px-3 py-2">User / IP</th>
            <th class="px-3 py-2">Action</th>
            <th class="px-3 py-2">Target</th>
            <th class="px-3 py-2">Status</th>
            <th class="px-3 py-2">Detail</th>
          </tr>
        </thead>
        <tbody class="divide-y">
          {#each auditRows as r}
            <tr>
              <td class="px-3 py-2 font-mono text-[11px] text-fg-muted whitespace-nowrap">{r.timestamp.replace('T', ' ').slice(0, 19)}</td>
              <td class="px-3 py-2 font-mono text-[11px]">{r.username}@{r.ip_address}</td>
              <td class="px-3 py-2 font-mono font-medium">{r.action}</td>
              <td class="px-3 py-2 font-mono">{r.target}</td>
              <td class="px-3 py-2">
                <span class="px-1.5 py-0.5 rounded-full text-[10px] {r.status === 'failed' ? 'bg-danger-container text-danger-fg' : 'bg-success-container text-success-fg'}">{r.status}</span>
              </td>
              <td class="px-3 py-2 text-fg-muted">{r.detail}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else}
    <pre class="h-[460px] overflow-auto rounded border bg-[#050507] text-[#e4e4e7] p-3 font-mono text-[11px] leading-5 whitespace-pre-wrap">{logLines.length ? logLines.join('\n') : 'No log lines found.'}</pre>
  {/if}
</div>
