<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api, createAuthenticatedWs } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import LogViewer from '../lib/components/LogViewer.svelte';

  interface SoftwareItem {
    id: string;
    name: string;
    description: string;
    category: string;
    installed: boolean;
    installed_version: string;
    available_versions: string[];
  }

  interface JobRec {
    id: number;
    package_name: string;
    version: string;
    action: string;
    status: string;
    log_path: string;
    started_at: string;
    finished_at: string | null;
  }

  let catalog = $state<SoftwareItem[]>([]);
  let selectedVersions = $state<Record<string, string>>({});
  let jobs = $state<JobRec[]>([]);
  let logs = $state<string[]>([]);
  let activeJob = $state<JobRec | null>(null);
  let elapsedSec = $state(0);
  let logWs: WebSocket | null = null;
  let timer: ReturnType<typeof setInterval> | null = null;

  let nodeInstalled = $derived(catalog.find((c) => c.id === 'nodejs')?.installed ?? false);

  let progress = $derived.by(() => {
    if (!activeJob) return { pct: 0, stage: 0, label: 'Idle' };
    if (activeJob.status === 'success') return { pct: 100, stage: 3, label: 'Completed cleanly' };
    if (activeJob.status === 'failed' || activeJob.status === 'interrupted') {
      return { pct: 100, stage: 2, label: `Ended (${activeJob.status})` };
    }
    const text = logs.join('\n');
    if (text.includes('[STAGE 3/3]')) return { pct: 90, stage: 3, label: 'Configuring & verifying service...' };
    if (text.includes('[STAGE 2/3]')) return { pct: 55, stage: 2, label: `Installing ${activeJob.package_name}...` };
    if (text.includes('[STAGE 1/3]')) return { pct: 20, stage: 1, label: 'Updating APT package index...' };
    return { pct: 10, stage: 1, label: `Queued ${activeJob.action} ${activeJob.package_name}...` };
  });

  async function loadAll() {
    catalog = await api<SoftwareItem[]>('/installer/catalog');
    for (const item of catalog) {
      if (!selectedVersions[item.id]) {
        selectedVersions[item.id] = item.available_versions[0] || 'latest';
      }
    }
    jobs = await api<JobRec[]>('/installer/jobs');
    if (activeJob) {
      const updated = jobs.find((j) => j.id === activeJob!.id);
      if (updated) activeJob = updated;
    }
  }

  async function trigger(pkg: string, action: 'install' | 'uninstall') {
    try {
      const job = await api<JobRec>('/installer/run', {
        method: 'POST',
        body: JSON.stringify({ package: pkg, version: selectedVersions[pkg] || 'latest', action }),
      });
      app.notify(`Queued ${action} for ${pkg}`, 'info');
      activeJob = job;
      elapsedSec = 0;
      startElapsedTimer();
      logs = [`[${new Date().toISOString().slice(11, 19)}] Queued job #${job.id}: ${action} ${pkg}...`];
      connectJobWs(job.id);
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to queue installer', 'error');
    }
  }

  function startElapsedTimer() {
    if (timer) clearInterval(timer);
    timer = setInterval(() => {
      if (activeJob?.status === 'running') elapsedSec += 1;
      else if (timer) {
        clearInterval(timer);
        timer = null;
      }
    }, 1000);
  }

  async function connectJobWs(jobId: number) {
    if (logWs) logWs.close();
    const ws = await createAuthenticatedWs('/ws/logs', { stream_id: `installer:${jobId}` });
    logWs = ws;
    ws.onmessage = (ev) => {
      logs = [...logs.slice(-400), ev.data];
      if (ev.data.includes('Job completed') || ev.data.includes('Job failed')) {
        loadAll();
      }
    };
  }

  async function viewJobLog(job: JobRec) {
    activeJob = job;
    if (job.status === 'running') {
      connectJobWs(job.id);
      return;
    }
    try {
      const res = await api<{ lines: string[] }>(
        `/logs?source=installer&target=${encodeURIComponent(job.log_path)}&lines=500`
      );
      logs = res.lines;
    } catch (err: any) {
      app.notify(err?.message || 'Could not load installer log', 'error');
    }
  }

  onMount(loadAll);
  onDestroy(() => {
    logWs?.close();
    if (timer) clearInterval(timer);
  });
</script>

<div class="space-y-6">
  <div class="flex items-center justify-between">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Software Store (Native Installer)</h2>
      <p class="text-xs text-fg-muted mt-0.5">Sequential single-queue Ubuntu/Debian apt installer with live stage progress</p>
    </div>
    <button type="button" onclick={loadAll} class="inline-flex items-center gap-1.5 px-3 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
      <Icon name="refresh" size={14} /> Refresh
    </button>
  </div>

  <div class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-4 gap-4">
    {#each catalog as sw}
      <div class="rounded border bg-surface-lowest p-4 flex flex-col justify-between gap-3">
        <div>
          <div class="flex items-center justify-between gap-2">
            <span class="text-sm font-semibold">{sw.name}</span>
            <span class="px-2 py-0.5 rounded-full text-[10px] font-medium {sw.installed ? 'bg-success-container text-success-fg' : 'bg-surface-high text-fg-muted'}">
              {sw.installed ? 'Installed' : 'Not Installed'}
            </span>
          </div>
          <p class="text-xs text-fg-muted mt-1">{sw.description}</p>
          {#if sw.installed_version}
            <p class="text-[11px] font-mono text-primary mt-2 truncate">{sw.installed_version}</p>
          {/if}
          {#if sw.id === 'pm2' && !nodeInstalled && !sw.installed}
            <p class="text-[11px] text-warning-fg bg-warning-container px-2 py-1 rounded-xs mt-2">
              Install Node.js first before installing PM2.
            </p>
          {/if}
        </div>
        <div class="flex items-center gap-2 pt-2 border-t">
          {#if sw.available_versions.length > 1}
            <select bind:value={selectedVersions[sw.id]} class="h-8 px-2 rounded-xs border bg-surface-low text-xs font-mono">
              {#each sw.available_versions as v}
                <option value={v}>v{v}</option>
              {/each}
            </select>
          {/if}
          {#if !sw.installed}
            <button
              type="button"
              disabled={sw.id === 'pm2' && !nodeInstalled}
              onclick={() => trigger(sw.id, 'install')}
              class="flex-1 h-8 rounded-xs bg-primary-container text-white text-xs font-medium disabled:opacity-45"
            >
              Install
            </button>
          {:else}
            <button type="button" onclick={() => trigger(sw.id, 'install')} class="flex-1 h-8 rounded-xs border bg-surface-low hover:bg-surface-high text-xs font-medium">Reinstall</button>
            <button type="button" onclick={() => trigger(sw.id, 'uninstall')} class="px-2.5 h-8 rounded-xs border text-danger-fg hover:bg-danger-container text-xs">Remove</button>
          {/if}
        </div>
      </div>
    {/each}
  </div>

  <!-- Live Progress + Structured Console -->
  <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
    <div class="lg:col-span-7 rounded border bg-surface-lowest p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 class="text-sm font-semibold">
            Installer Progress {activeJob ? `— ${activeJob.action} ${activeJob.package_name}` : ''}
          </h3>
          <p class="text-xs text-fg-muted">{progress.label}</p>
        </div>
        {#if activeJob}
          <span class="font-mono text-xs tabular-nums px-2 py-0.5 rounded-full {activeJob.status === 'success' ? 'bg-success-container text-success-fg' : activeJob.status === 'running' ? 'bg-primary-container text-white' : 'bg-danger-container text-danger-fg'}">
            {activeJob.status} · {progress.pct}% {activeJob.status === 'running' ? `(${elapsedSec}s)` : ''}
          </span>
        {/if}
      </div>

      <!-- 3-Step Visual Bar -->
      <div class="space-y-1.5">
        <div class="w-full h-2 rounded-full bg-surface-high overflow-hidden">
          <div
            class="h-full rounded-full transition-all duration-300 {activeJob?.status === 'failed' ? 'bg-danger' : activeJob?.status === 'success' ? 'bg-success' : 'bg-primary-container'}"
            style="width: {progress.pct}%"
          ></div>
        </div>
        <div class="grid grid-cols-3 text-[11px] font-mono text-fg-muted">
          <span class={progress.stage >= 1 ? 'text-fg font-medium' : ''}>1. Update Index</span>
          <span class="text-center {progress.stage >= 2 ? 'text-fg font-medium' : ''}">2. Install Package</span>
          <span class="text-right {progress.stage >= 3 ? 'text-fg font-medium' : ''}">3. Configure &amp; Verify</span>
        </div>
      </div>

      <LogViewer
        lines={logs}
        heightClass="h-60"
        filename={activeJob ? `installer-${activeJob.package_name}-${activeJob.id}.log` : 'installer.log'}
        emptyText="Trigger an install/uninstall or click 'View Log' on any job in history."
      />
    </div>

    <div class="lg:col-span-5 rounded border bg-surface-lowest p-4 space-y-2.5">
      <h3 class="text-sm font-semibold">Installer Job History</h3>
      <div class="space-y-1.5 max-h-[340px] overflow-auto">
        {#if jobs.length === 0}
          <p class="text-xs text-fg-muted py-4 text-center">No installer jobs recorded yet.</p>
        {/if}
        {#each jobs as j}
          <div class="flex items-center justify-between gap-2 text-xs px-2.5 py-2 rounded-xs bg-surface-low font-mono">
            <div class="min-w-0">
              <div class="truncate font-medium">{j.action} {j.package_name} ({j.version})</div>
              <div class="text-[10px] text-fg-muted">{j.started_at.replace('T', ' ').slice(0, 19)}</div>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <span class="px-1.5 py-0.5 rounded-full text-[10px] {j.status === 'success' ? 'bg-success-container text-success-fg' : j.status === 'running' ? 'bg-primary-container text-white' : 'bg-danger-container text-danger-fg'}">
                {j.status}
              </span>
              <button type="button" onclick={() => viewJobLog(j)} class="px-2 py-0.5 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]">
                View Log
              </button>
            </div>
          </div>
        {/each}
      </div>
    </div>
  </div>
</div>
