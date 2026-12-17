<script lang="ts">
  import { onMount } from 'svelte';
  import { api, createAuthenticatedWs } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';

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
    started_at: string;
  }

  let catalog = $state<SoftwareItem[]>([]);
  let selectedVersions = $state<Record<string, string>>({});
  let jobs = $state<JobRec[]>([]);
  let logs = $state<string[]>([]);
  let logWs: WebSocket | null = null;

  async function loadAll() {
    catalog = await api<SoftwareItem[]>('/installer/catalog');
    for (const item of catalog) {
      if (!selectedVersions[item.id]) {
        selectedVersions[item.id] = item.available_versions[0] || 'latest';
      }
    }
    jobs = await api<JobRec[]>('/installer/jobs');
  }

  async function trigger(pkg: string, action: 'install' | 'uninstall') {
    try {
      const job = await api<JobRec>('/installer/run', {
        method: 'POST',
        body: JSON.stringify({ package: pkg, version: selectedVersions[pkg] || 'latest', action }),
      });
      app.notify(`Queued ${action} for ${pkg}`, 'info');
      logs = [`[${new Date().toISOString().slice(11, 19)}] Queued job #${job.id}: ${action} ${pkg}...`];
      connectJobWs(job.id);
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to queue installer', 'error');
    }
  }

  async function connectJobWs(jobId: number) {
    if (logWs) logWs.close();
    const ws = await createAuthenticatedWs('/ws/logs', { stream_id: `installer:${jobId}` });
    logWs = ws;
    ws.onmessage = (ev) => {
      logs = [...logs.slice(-300), ev.data];
      if (ev.data.includes('Job completed') || ev.data.includes('Job failed')) {
        loadAll();
      }
    };
  }

  onMount(() => {
    loadAll();
    return () => logWs?.close();
  });
</script>

<div class="space-y-6">
  <div class="flex items-center justify-between">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Software Store (Native Installer)</h2>
      <p class="text-xs text-fg-muted mt-0.5">Sequential single-queue Ubuntu/Debian apt installer — zero dpkg lock conflicts</p>
    </div>
    <button type="button" onclick={loadAll} class="inline-flex items-center gap-1.5 px-3 h-8 rounded-sm border bg-surface-low text-xs font-medium">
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
            <button type="button" onclick={() => trigger(sw.id, 'install')} class="flex-1 h-8 rounded-xs bg-primary-container text-white text-xs font-medium">Install</button>
          {:else}
            <button type="button" onclick={() => trigger(sw.id, 'install')} class="flex-1 h-8 rounded-xs border bg-surface-low hover:bg-surface-high text-xs font-medium">Reinstall</button>
            <button type="button" onclick={() => trigger(sw.id, 'uninstall')} class="px-2.5 h-8 rounded-xs border text-danger-fg hover:bg-danger-container text-xs">Remove</button>
          {/if}
        </div>
      </div>
    {/each}
  </div>

  <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
    <div class="lg:col-span-7 rounded border bg-surface-lowest p-4 space-y-2">
      <h3 class="text-sm font-semibold">Live Installer Console</h3>
      <pre class="h-52 overflow-auto rounded-sm border bg-[#050507] text-[#e4e4e7] p-3 font-mono text-[11px] leading-5 whitespace-pre-wrap">{logs.length ? logs.join('\n') : 'Trigger an install/uninstall job to view live output.'}</pre>
    </div>
    <div class="lg:col-span-5 rounded border bg-surface-lowest p-4 space-y-2">
      <h3 class="text-sm font-semibold">Installer Job History</h3>
      <div class="space-y-1.5 max-h-52 overflow-auto">
        {#each jobs as j}
          <div class="flex items-center justify-between text-xs px-2.5 py-1.5 rounded-xs bg-surface-low font-mono">
            <span>{j.action} {j.package_name} ({j.version})</span>
            <span class="px-1.5 py-0.5 rounded-full text-[10px] {j.status === 'success' ? 'bg-success-container text-success-fg' : j.status === 'running' ? 'bg-primary-container text-white' : 'bg-danger-container text-danger-fg'}">{j.status}</span>
          </div>
        {/each}
      </div>
    </div>
  </div>
</div>
