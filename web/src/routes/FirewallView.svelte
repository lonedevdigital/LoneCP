<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';

  interface FirewallRule {
    num: number;
    to: string;
    action: string;
    from: string;
    protected: boolean;
  }

  interface FirewallStatus {
    enabled: boolean;
    installed: boolean;
    protected_ports: number[];
    ssh_ports: number[];
    panel_port: number;
    rules: FirewallRule[];
  }

  interface CronJob {
    id: number;
    name: string;
    schedule: string;
    command: string;
    enabled: boolean;
  }

  let tab = $state<'ufw' | 'cron'>('ufw');
  let fw = $state<FirewallStatus | null>(null);
  let crons = $state<CronJob[]>([]);

  let rAction = $state<'allow' | 'deny'>('allow');
  let rPort = $state('');
  let rProto = $state<'tcp' | 'udp' | 'any'>('tcp');
  let rFrom = $state('');

  let cName = $state('');
  let cSchedule = $state('0 * * * *');
  let cCommand = $state('');

  async function loadAll() {
    fw = await api<FirewallStatus>('/firewall/status');
    crons = await api<CronJob[]>('/cron');
  }

  async function toggleUfw() {
    if (!fw) return;
    try {
      const res = await api<{ message: string }>('/firewall/toggle', {
        method: 'POST',
        body: JSON.stringify({ enabled: !fw.enabled }),
      });
      app.notify(res.message, 'success');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'UFW toggle failed', 'error');
    }
  }

  async function addRule(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/firewall/rules', {
        method: 'POST',
        body: JSON.stringify({
          action: rAction,
          port: rPort,
          proto: rProto,
          from_ip: rFrom || undefined,
        }),
      });
      app.notify(res.message, 'success');
      rPort = '';
      rFrom = '';
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to add rule', 'error');
    }
  }

  async function delRule(num: number) {
    try {
      const res = await api<{ message: string }>(`/firewall/rules/${num}`, { method: 'DELETE' });
      app.notify(res.message, 'info');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Blocked or failed', 'error');
    }
  }

  async function addCron(e: SubmitEvent) {
    e.preventDefault();
    try {
      await api('/cron', {
        method: 'POST',
        body: JSON.stringify({ name: cName, schedule: cSchedule, command: cCommand }),
      });
      app.notify('Cron job scheduled', 'success');
      cName = '';
      cCommand = '';
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to create cron', 'error');
    }
  }

  async function toggleCron(c: CronJob) {
    await api(`/cron/${c.id}/toggle`, {
      method: 'POST',
      body: JSON.stringify({ enabled: !c.enabled }),
    });
    await loadAll();
  }

  async function delCron(id: number) {
    await api(`/cron/${id}`, { method: 'DELETE' });
    await loadAll();
  }

  onMount(loadAll);
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Firewall (UFW) &amp; Cron Jobs</h2>
      <p class="text-xs text-fg-muted mt-0.5">Auto-detected SSH &amp; panel ports are locked against accidental lockout</p>
    </div>
    <div class="flex items-center gap-2">
      <button type="button" onclick={() => (tab = 'ufw')} class="px-3 py-1.5 rounded-sm text-xs font-medium {tab === 'ufw' ? 'bg-primary-container text-white' : 'border bg-surface-lowest'}">Firewall (UFW)</button>
      <button type="button" onclick={() => (tab = 'cron')} class="px-3 py-1.5 rounded-sm text-xs font-medium {tab === 'cron' ? 'bg-primary-container text-white' : 'border bg-surface-lowest'}">Cron Jobs</button>
    </div>
  </div>

  {#if tab === 'ufw' && fw}
    <div class="rounded border bg-surface-lowest p-4 flex flex-wrap items-center justify-between gap-3">
      <div class="space-y-1">
        <div class="flex items-center gap-2">
          <span class="w-2.5 h-2.5 rounded-full {fw.enabled ? 'bg-success' : 'bg-danger'}"></span>
          <span class="text-sm font-semibold">UFW Status: {fw.enabled ? 'Active' : 'Inactive'}</span>
        </div>
        <p class="text-xs text-fg-muted font-mono">
          Protected Ports (Locked): SSH [{fw.ssh_ports.join(', ')}] · Panel [:{fw.panel_port}]
        </p>
      </div>
      <button type="button" onclick={toggleUfw} class="px-4 h-9 rounded-sm {fw.enabled ? 'border text-danger-fg hover:bg-danger-container' : 'bg-primary-container text-white'} text-xs font-medium">
        {fw.enabled ? 'Disable UFW' : 'Enable UFW Safely'}
      </button>
    </div>

    <form onsubmit={addRule} class="rounded border bg-surface-lowest p-4 grid grid-cols-1 sm:grid-cols-5 gap-2.5 items-end">
      <div>
        <label class="block text-[11px] text-fg-muted mb-1">Action</label>
        <select bind:value={rAction} class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs">
          <option value="allow">ALLOW</option>
          <option value="deny">DENY</option>
        </select>
      </div>
      <div>
        <label class="block text-[11px] text-fg-muted mb-1">Port / Range</label>
        <input bind:value={rPort} required placeholder="80 or 8000:8100" class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono" />
      </div>
      <div>
        <label class="block text-[11px] text-fg-muted mb-1">Protocol</label>
        <select bind:value={rProto} class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs">
          <option value="tcp">TCP</option>
          <option value="udp">UDP</option>
          <option value="any">Any</option>
        </select>
      </div>
      <div>
        <label class="block text-[11px] text-fg-muted mb-1">Source IP (Optional)</label>
        <input bind:value={rFrom} placeholder="Anywhere" class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono" />
      </div>
      <button type="submit" class="h-9 rounded-sm bg-primary-container text-white text-xs font-medium">+ Add Rule</button>
    </form>

    <div class="rounded border bg-surface-lowest overflow-x-auto">
      <table class="w-full text-left text-xs">
        <thead class="bg-surface-low border-b text-fg-muted">
          <tr>
            <th class="px-3 py-2.5">#</th>
            <th class="px-3 py-2.5">To</th>
            <th class="px-3 py-2.5">Action</th>
            <th class="px-3 py-2.5">From</th>
            <th class="px-3 py-2.5 text-right">Manage</th>
          </tr>
        </thead>
        <tbody class="divide-y">
          {#each fw.rules as r}
            <tr>
              <td class="px-3 py-2 font-mono">{r.num}</td>
              <td class="px-3 py-2 font-mono font-semibold">{r.to}</td>
              <td class="px-3 py-2 font-mono">{r.action}</td>
              <td class="px-3 py-2 font-mono text-fg-muted">{r.from}</td>
              <td class="px-3 py-2 text-right">
                {#if r.protected}
                  <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-surface-high text-[11px] text-fg-muted">
                    <Icon name="lock" size={11} /> Protected
                  </span>
                {:else}
                  <button type="button" onclick={() => delRule(r.num)} class="px-2 py-1 rounded-xs border text-danger-fg text-[11px]">Delete</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if tab === 'cron'}
    <form onsubmit={addCron} class="rounded border bg-surface-lowest p-4 space-y-3">
      <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <div>
          <label class="block text-[11px] text-fg-muted mb-1">Job Name</label>
          <input bind:value={cName} required placeholder="nightly-cleanup" class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs" />
        </div>
        <div>
          <label class="block text-[11px] text-fg-muted mb-1">Schedule Preset</label>
          <div class="flex gap-1.5">
            <input bind:value={cSchedule} required class="flex-1 h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono" />
            <select onchange={(e) => (cSchedule = (e.currentTarget as HTMLSelectElement).value)} class="h-9 px-2 rounded-sm border bg-surface-low text-xs">
              <option value="* * * * *">Every Min</option>
              <option value="0 * * * *" selected>Hourly</option>
              <option value="0 2 * * *">Daily 02:00</option>
              <option value="0 3 * * 0">Weekly</option>
            </select>
          </div>
        </div>
        <div>
          <label class="block text-[11px] text-fg-muted mb-1">Command</label>
          <input bind:value={cCommand} required placeholder="/usr/bin/certbot renew --quiet" class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono" />
        </div>
      </div>
      <div class="flex justify-end">
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">+ Add Cron Job</button>
      </div>
    </form>

    <div class="rounded border bg-surface-lowest overflow-x-auto">
      <table class="w-full text-left text-xs">
        <thead class="bg-surface-low border-b text-fg-muted">
          <tr>
            <th class="px-3 py-2.5">Name</th>
            <th class="px-3 py-2.5">Schedule</th>
            <th class="px-3 py-2.5">Command</th>
            <th class="px-3 py-2.5">Status</th>
            <th class="px-3 py-2.5 text-right">Actions</th>
          </tr>
        </thead>
        <tbody class="divide-y">
          {#if crons.length === 0}
            <tr><td colspan="5" class="px-4 py-6 text-center text-fg-muted">No cron jobs configured.</td></tr>
          {/if}
          {#each crons as c}
            <tr>
              <td class="px-3 py-2 font-medium">{c.name}</td>
              <td class="px-3 py-2 font-mono">{c.schedule}</td>
              <td class="px-3 py-2 font-mono text-fg-muted">{c.command}</td>
              <td class="px-3 py-2">
                <span class="px-2 py-0.5 rounded-full text-[11px] {c.enabled ? 'bg-success-container text-success-fg' : 'bg-surface-high text-fg-muted'}">
                  {c.enabled ? 'Enabled' : 'Paused'}
                </span>
              </td>
              <td class="px-3 py-2 text-right space-x-1">
                <button type="button" onclick={() => toggleCron(c)} class="px-2 py-1 rounded-xs border text-[11px]">{c.enabled ? 'Pause' : 'Enable'}</button>
                <button type="button" onclick={() => delCron(c.id)} class="px-2 py-1 rounded-xs border text-danger-fg text-[11px]">Delete</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
