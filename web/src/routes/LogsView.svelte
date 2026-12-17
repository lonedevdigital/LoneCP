<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api } from '../lib/api/client';
  import Icon from '../lib/components/Icon.svelte';
  import LogViewer from '../lib/components/LogViewer.svelte';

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

  interface DomainRec {
    domain: string;
  }
  interface Pm2Proc {
    name: string;
  }
  interface DeployItem {
    id: number;
    app_name: string;
    ref_name: string;
    status: string;
    log_path: string;
    started_at: string;
  }

  let source = $state<'audit' | 'system' | 'nginx' | 'pm2' | 'deploy' | 'panel'>('audit');
  let target = $state('');
  let stream = $state('access');
  let search = $state('');
  let levelFilter = $state<'all' | 'error' | 'warn'>('all');
  let lineCount = $state(300);
  let liveTail = $state(false);
  let pollTimer: ReturnType<typeof setInterval> | null = null;

  let domains = $state<DomainRec[]>([]);
  let pm2Procs = $state<Pm2Proc[]>([]);
  let deploys = $state<DeployItem[]>([]);

  let auditRows = $state<AuditRec[]>([]);
  let logLines = $state<string[]>([]);

  async function loadDropdownOptions() {
    try {
      const [d, p, dep] = await Promise.all([
        api<DomainRec[]>('/domains').catch(() => []),
        api<Pm2Proc[]>('/pm2/processes').catch(() => []),
        api<DeployItem[]>('/github/deployments').catch(() => []),
      ]);
      domains = d;
      pm2Procs = p;
      deploys = dep;
    } catch {
      // ignore
    }
  }

  async function fetchLogs() {
    if (source === 'audit') {
      const q = search.trim() ? `?search=${encodeURIComponent(search.trim())}&limit=${lineCount}` : `?limit=${lineCount}`;
      auditRows = await api<AuditRec[]>(`/audit${q}`);
      return;
    }
    if (source === 'pm2' && !target.trim()) {
      logLines = [];
      return;
    }
    if (source === 'deploy' && !target.trim()) {
      logLines = [];
      return;
    }
    const params = new URLSearchParams({ source, lines: String(lineCount) });
    if (target.trim()) params.set('target', target.trim());
    if (source === 'nginx' || source === 'pm2') params.set('stream', stream);
    const res = await api<{ lines: string[] }>(`/logs?${params.toString()}`);
    logLines = res.lines;
  }

  function switchSource(next: typeof source) {
    source = next;
    target = '';
    if (next === 'pm2') {
      stream = 'stdout';
      target = pm2Procs[0]?.name || '';
    } else if (next === 'nginx') {
      stream = 'access';
    } else if (next === 'deploy') {
      target = deploys[0]?.log_path || '';
    }
    fetchLogs();
  }

  function toggleLiveTail() {
    liveTail = !liveTail;
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    if (liveTail) {
      fetchLogs();
      pollTimer = setInterval(fetchLogs, 2000);
    }
  }

  onMount(() => {
    loadDropdownOptions();
    fetchLogs();
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
  });
</script>

<div class="space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Centralized Logs &amp; Audit Trail</h2>
      <p class="text-xs text-fg-muted mt-0.5">Unified timestamped logs with dropdown target selection, severity filter, and live tail</p>
    </div>
    <button
      type="button"
      onclick={toggleLiveTail}
      class="inline-flex items-center gap-1.5 px-3 h-8 rounded-sm text-xs font-medium {liveTail ? 'bg-success-container text-success-fg border border-success' : 'border bg-surface-low hover:bg-surface-high'}"
    >
      <span class="w-2 h-2 rounded-full {liveTail ? 'bg-success' : 'bg-fg-muted'}"></span>
      {liveTail ? 'Live Tail (2s) ON' : 'Live Tail OFF'}
    </button>
  </div>

  <div class="flex flex-wrap items-center gap-2">
    {#each [
      ['audit', 'Audit Trail'],
      ['system', 'System (journalctl)'],
      ['nginx', 'Nginx Logs'],
      ['pm2', 'PM2 Logs'],
      ['deploy', 'Deploy Logs'],
      ['panel', 'Panel Log'],
    ] as [id, label]}
      <button
        type="button"
        onclick={() => switchSource(id as typeof source)}
        class="px-3 py-1.5 rounded-sm text-xs font-medium {source === id ? 'bg-primary-container text-white' : 'border bg-surface-lowest text-fg-muted hover:text-fg'}"
      >
        {label}
      </button>
    {/each}
  </div>

  <!-- Target, Stream, Level & Search Controls -->
  <div class="flex flex-wrap items-center gap-2 rounded border bg-surface-lowest p-3">
    {#if source === 'system'}
      <select bind:value={target} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono">
        <option value="">All System Units</option>
        <option value="lonecp">lonecp</option>
        <option value="nginx">nginx</option>
        <option value="mariadb">mariadb</option>
        <option value="postgresql">postgresql</option>
        <option value="redis-server">redis-server</option>
        <option value="ufw">ufw</option>
      </select>
    {:else if source === 'nginx'}
      <select bind:value={target} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono">
        <option value="">Global Nginx</option>
        {#each domains as d}
          <option value={d.domain}>{d.domain}</option>
        {/each}
      </select>
      <select bind:value={stream} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs">
        <option value="access">Access Log</option>
        <option value="error">Error Log</option>
      </select>
    {:else if source === 'pm2'}
      <select bind:value={target} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono">
        <option value="">-- Select PM2 Process --</option>
        {#each pm2Procs as p}
          <option value={p.name}>{p.name}</option>
        {/each}
      </select>
      <select bind:value={stream} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs">
        <option value="stdout">Stdout</option>
        <option value="stderr">Stderr (Error)</option>
      </select>
    {:else if source === 'deploy'}
      <select bind:value={target} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono max-w-xs">
        <option value="">-- Select Deployment --</option>
        {#each deploys as d}
          <option value={d.log_path}>{d.app_name} · {d.ref_name} ({d.status})</option>
        {/each}
      </select>
    {/if}

    {#if source !== 'audit'}
      <select bind:value={levelFilter} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs">
        <option value="all">All Levels</option>
        <option value="warn">Warnings &amp; Errors</option>
        <option value="error">Errors Only</option>
      </select>
    {/if}

    <select bind:value={lineCount} onchange={fetchLogs} class="h-8 px-2.5 rounded-xs border bg-surface-low text-xs font-mono">
      <option value={100}>100 lines</option>
      <option value={300}>300 lines</option>
      <option value={500}>500 lines</option>
      <option value={1000}>1000 lines</option>
    </select>

    <input bind:value={search} placeholder="Filter keyword..." class="flex-1 min-w-[160px] h-8 px-2.5 rounded-xs border bg-surface-low text-xs" />
    <button type="button" onclick={fetchLogs} class="inline-flex items-center gap-1 px-3 h-8 rounded-xs bg-primary-container text-white text-xs font-medium">
      <Icon name="refresh" size={13} /> Load
    </button>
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
          {#if auditRows.length === 0}
            <tr><td colspan="6" class="px-4 py-8 text-center text-fg-muted">No audit entries matched.</td></tr>
          {/if}
          {#each auditRows as r}
            <tr class="hover:bg-surface-low/50">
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
    <LogViewer
      lines={logLines}
      heightClass="h-[460px]"
      filename={`lonecp-${source}.log`}
      searchQuery={search}
      {levelFilter}
      emptyText={source === 'pm2' && !target ? 'Select a PM2 process above.' : source === 'deploy' && !target ? 'No deployments recorded yet.' : 'No matching log lines found.'}
    />
  {/if}
</div>
