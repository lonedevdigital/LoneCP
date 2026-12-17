<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatBytes, formatUptime } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import SparkChart from '../lib/components/SparkChart.svelte';

  interface ServiceStatus {
    name: string;
    unit: string;
    active: boolean;
    installed: boolean;
    status_text: string;
  }

  let services = $state<ServiceStatus[]>([]);
  let busyUnit = $state<string | null>(null);
  let swapModal = $state(false);
  let swapSizeMb = $state(2048);
  let swapBusy = $state(false);

  async function loadServices() {
    try {
      services = await api<ServiceStatus[]>('/system/services');
    } catch {
      // ignore
    }
  }

  async function controlSvc(unit: string, action: 'start' | 'stop' | 'restart') {
    busyUnit = unit;
    try {
      const res = await api<{ message: string }>(`/system/services/${unit}/${action}`, { method: 'POST' });
      app.notify(res.message, 'success');
      await loadServices();
    } catch (e: any) {
      app.notify(e?.message || 'Service action failed', 'error');
    } finally {
      busyUnit = null;
    }
  }

  async function applySwap(e: SubmitEvent) {
    e.preventDefault();
    swapBusy = true;
    try {
      const res = await api<{ message: string }>('/system/swap', {
        method: 'POST',
        body: JSON.stringify({ size_mb: Number(swapSizeMb) }),
      });
      app.notify(res.message, 'success');
      swapModal = false;
    } catch (err: any) {
      app.notify(err?.message || 'Swap configuration failed', 'error');
    } finally {
      swapBusy = false;
    }
  }

  onMount(() => {
    loadServices();
  });

  let m = $derived(app.metrics);
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">System Overview &amp; Live Monitoring</h2>
      <p class="text-xs text-fg-muted mt-0.5">
        {#if m}
          <span class="font-mono">{m.hostname}</span> · {m.os_name} · Kernel {m.kernel}
        {:else}
          Connecting to telemetry stream...
        {/if}
      </p>
    </div>
    <span class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs font-medium bg-success-container text-success-fg">
      <span class="w-1.5 h-1.5 rounded-full bg-success"></span>
      Live Stream · 1.5s
    </span>
  </div>

  <!-- 4 Real-Time KPI Cards -->
  <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
    <!-- CPU -->
    <div class="rounded border bg-surface-lowest p-4 flex flex-col justify-between gap-3">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold text-fg-muted">CPU Usage ({m?.cpu_cores ?? '-'} cores)</span>
        <Icon name="cpu" size={18} class="text-primary" />
      </div>
      <div>
        <div class="text-3xl font-semibold tabular-nums">{m ? `${m.cpu_percent.toFixed(1)}%` : '--'}</div>
        <div class="mt-2">
          <SparkChart data={app.cpuHistory} max={100} />
        </div>
      </div>
      <div class="flex items-center justify-between pt-2 border-t text-xs">
        <span class="text-fg-muted">Load Avg</span>
        <span class="font-mono tabular-nums">{m ? m.load_avg.map((n) => n.toFixed(2)).join(' / ') : '--'}</span>
      </div>
    </div>

    <!-- RAM & Swap -->
    <div class="rounded border bg-surface-lowest p-4 flex flex-col justify-between gap-3">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold text-fg-muted">RAM &amp; Swap</span>
        <button
          type="button"
          onclick={() => (swapModal = true)}
          class="text-[11px] px-2 py-0.5 rounded-sm border bg-surface-low hover:bg-surface-high text-fg"
        >
          Swap Manager
        </button>
      </div>
      <div>
        <div class="text-3xl font-semibold tabular-nums">{m ? `${m.ram_percent.toFixed(1)}%` : '--'}</div>
        <div class="mt-2">
          <SparkChart data={app.ramHistory} max={100} />
        </div>
      </div>
      <div class="flex items-center justify-between pt-2 border-t text-xs font-mono tabular-nums">
        <span>{m ? `${formatBytes(m.ram_used_bytes)} / ${formatBytes(m.ram_total_bytes)}` : '--'}</span>
        <span class="text-fg-muted">Swap {m ? formatBytes(m.swap_total_bytes) : '--'}</span>
      </div>
    </div>

    <!-- Disk -->
    <div class="rounded border {m?.disk_alert ? 'border-warning' : ''} bg-surface-lowest p-4 flex flex-col justify-between gap-3">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold text-fg-muted">Disk Storage</span>
        {#if m?.disk_alert}
          <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-warning-container text-warning-fg">
            <Icon name="warning" size={12} /> &gt;85% Alert
          </span>
        {:else}
          <Icon name="database" size={18} class="text-primary" />
        {/if}
      </div>
      <div>
        <div class="text-3xl font-semibold tabular-nums">{m ? `${m.disk_percent.toFixed(1)}%` : '--'}</div>
        <div class="w-full h-2 rounded-full bg-surface-high mt-3 overflow-hidden">
          <div
            class="h-full rounded-full transition-all duration-200 {m?.disk_alert ? 'bg-warning' : 'bg-primary-container'}"
            style="width: {m?.disk_percent ?? 0}%"
          ></div>
        </div>
      </div>
      <div class="flex items-center justify-between pt-2 border-t text-xs font-mono tabular-nums">
        <span>{m ? `${formatBytes(m.disk_used_bytes)} used` : '--'}</span>
        <span class="text-fg-muted">{m ? `${formatBytes(m.disk_total_bytes)} total` : '--'}</span>
      </div>
    </div>

    <!-- Network -->
    <div class="rounded border bg-surface-lowest p-4 flex flex-col justify-between gap-3">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold text-fg-muted">Network I/O</span>
        <Icon name="globe" size={18} class="text-primary" />
      </div>
      <div class="space-y-1">
        <div class="flex items-baseline justify-between">
          <span class="text-xs text-fg-muted">RX</span>
          <span class="text-lg font-semibold font-mono tabular-nums">{m ? `${formatBytes(m.net_rx_bytes_sec)}/s` : '--'}</span>
        </div>
        <div class="flex items-baseline justify-between">
          <span class="text-xs text-fg-muted">TX</span>
          <span class="text-lg font-semibold font-mono tabular-nums">{m ? `${formatBytes(m.net_tx_bytes_sec)}/s` : '--'}</span>
        </div>
        <SparkChart data={app.netRxHistory} max={10} />
      </div>
      <div class="flex items-center justify-between pt-2 border-t text-xs">
        <span class="text-fg-muted">Uptime</span>
        <span class="font-mono tabular-nums">{m ? formatUptime(m.uptime_secs) : '--'}</span>
      </div>
    </div>
  </div>

  <!-- Quick Service Status Grid -->
  <div class="rounded border bg-surface-lowest p-4 space-y-3">
    <div class="flex items-center justify-between">
      <div>
        <h3 class="text-sm font-semibold">Quick Service Status</h3>
        <p class="text-xs text-fg-muted">Native systemd services isolated from loneCP control plane</p>
      </div>
      <button
        type="button"
        onclick={loadServices}
        class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium"
      >
        <Icon name="refresh" size={14} /> Refresh
      </button>
    </div>

    <div class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
      {#each services as svc}
        <div class="rounded-sm border bg-surface-low p-3 flex items-center justify-between gap-2">
          <div class="min-w-0">
            <div class="flex items-center gap-2">
              <span class="w-2 h-2 rounded-full {svc.active ? 'bg-success' : 'bg-danger'}"></span>
              <span class="text-sm font-medium truncate">{svc.name}</span>
            </div>
            <p class="text-[11px] font-mono text-fg-muted truncate mt-0.5">{svc.unit} · {svc.status_text}</p>
          </div>
          <div class="flex items-center gap-1 shrink-0">
            {#if !svc.active}
              <button
                type="button"
                disabled={busyUnit === svc.unit}
                onclick={() => controlSvc(svc.unit, 'start')}
                class="px-2 py-1 rounded-xs bg-primary-container text-white text-[11px] font-medium hover:opacity-90 disabled:opacity-50"
              >
                Start
              </button>
            {:else}
              <button
                type="button"
                disabled={busyUnit === svc.unit}
                onclick={() => controlSvc(svc.unit, 'restart')}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px] font-medium disabled:opacity-50"
              >
                Restart
              </button>
              <button
                type="button"
                disabled={busyUnit === svc.unit}
                onclick={() => controlSvc(svc.unit, 'stop')}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-danger-container hover:text-danger-fg text-[11px] font-medium disabled:opacity-50"
              >
                Stop
              </button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  </div>
</div>

{#if swapModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={applySwap} class="w-full max-w-md rounded border bg-surface-low p-5 space-y-4">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Swapfile Manager (OOM Guard)</h3>
        <button type="button" onclick={() => (swapModal = false)} class="text-fg-muted hover:text-fg">
          <Icon name="close" size={18} />
        </button>
      </div>
      <p class="text-xs text-fg-muted">
        Recommended on 1-2 GB RAM servers so heavy frontend/TypeScript builds never trigger Linux OOM Killer against live apps or databases.
      </p>
      <div class="space-y-1.5">
        <label for="swap-size" class="block text-xs font-medium text-fg-muted">Swap Size (MB)</label>
        <select id="swap-size" bind:value={swapSizeMb} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm">
          <option value={1024}>1024 MB (1 GB)</option>
          <option value={2048}>2048 MB (2 GB - Recommended)</option>
          <option value={4096}>4096 MB (4 GB)</option>
        </select>
      </div>
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (swapModal = false)} class="px-3 h-9 rounded-sm border text-xs font-medium">Cancel</button>
        <button type="submit" disabled={swapBusy} class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">
          {swapBusy ? 'Applying...' : 'Create / Resize Swapfile'}
        </button>
      </div>
    </form>
  </div>
{/if}
