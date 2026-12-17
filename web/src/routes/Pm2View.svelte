<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatBytes } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import LogViewer from '../lib/components/LogViewer.svelte';
  import FolderPickerModal from '../lib/components/FolderPickerModal.svelte';

  interface Pm2Proc {
    pm_id: number;
    name: string;
    status: string;
    cpu: number;
    memory_bytes: number;
    uptime_ms: number;
    restarts: number;
    mode: string;
    pid: number;
    cwd: string;
    port: number | null;
    section: string;
    section_custom: boolean;
  }

  interface Pm2SectionGroup {
    name: string;
    procs: Pm2Proc[];
    onlineCount: number;
    totalCpu: number;
    totalMem: number;
  }

  let procs = $state<Pm2Proc[]>([]);
  let activeSectionFilter = $state<string>('ALL');
  let searchQuery = $state('');
  let collapsedSections = $state<Record<string, boolean>>({});

  let addModal = $state(false);
  let newName = $state('');
  let newSection = $state('');
  let newCwd = $state('/var/www/lonecp-apps');
  let newScript = $state('dist/index.js');
  let newInstances = $state(1);
  let newPort = $state(3005);

  let sectionModalProc = $state<Pm2Proc | null>(null);
  let sectionModalValue = $state('');

  let cwdPickerOpen = $state(false);
  let scriptPickerOpen = $state(false);

  let activeLogProc = $state<string | null>(null);
  let logStream = $state<'stdout' | 'stderr'>('stdout');
  let logLines = $state<string[]>([]);
  let logFilter = $state('');

  const allSectionNames = $derived.by(() => {
    const set = new Set<string>();
    for (const p of procs) {
      set.add(p.section || 'General');
    }
    return Array.from(set).sort((a, b) => {
      if (a === 'General') return 1;
      if (b === 'General') return -1;
      return a.localeCompare(b);
    });
  });

  const sections = $derived.by((): Pm2SectionGroup[] => {
    const q = searchQuery.trim().toLowerCase();
    const filtered = procs.filter((p) => {
      if (activeSectionFilter !== 'ALL' && (p.section || 'General') !== activeSectionFilter) {
        return false;
      }
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.cwd.toLowerCase().includes(q) ||
        (p.section || 'General').toLowerCase().includes(q) ||
        (p.port !== null && String(p.port).includes(q))
      );
    });

    const grouped = new Map<string, Pm2Proc[]>();
    for (const p of filtered) {
      const sec = p.section || 'General';
      const arr = grouped.get(sec);
      if (arr) {
        arr.push(p);
      } else {
        grouped.set(sec, [p]);
      }
    }

    const keys = Array.from(grouped.keys()).sort((a, b) => {
      if (a === 'General') return 1;
      if (b === 'General') return -1;
      return a.localeCompare(b);
    });

    return keys.map((name) => {
      const items = grouped.get(name)!;
      let onlineCount = 0;
      let totalCpu = 0;
      let totalMem = 0;
      for (const item of items) {
        if (item.status === 'online') onlineCount += 1;
        totalCpu += item.cpu;
        totalMem += item.memory_bytes;
      }
      return { name, procs: items, onlineCount, totalCpu, totalMem };
    });
  });

  const allCollapsed = $derived(
    sections.length > 0 && sections.every((s) => !!collapsedSections[s.name])
  );

  function toggleSectionCollapse(name: string) {
    collapsedSections = { ...collapsedSections, [name]: !collapsedSections[name] };
  }

  function toggleCollapseAll() {
    const nextState = !allCollapsed;
    const next: Record<string, boolean> = {};
    for (const s of sections) {
      next[s.name] = nextState;
    }
    collapsedSections = next;
  }

  async function loadProcs() {
    try {
      procs = await api<Pm2Proc[]>('/pm2/processes');
      if (activeSectionFilter !== 'ALL' && !procs.some((p) => (p.section || 'General') === activeSectionFilter)) {
        activeSectionFilter = 'ALL';
      }
    } catch (e: any) {
      app.notify(e?.message || 'Failed to load PM2 list', 'error');
    }
  }

  async function act(name: string, action: string) {
    try {
      const res = await api<{ message: string }>(`/pm2/processes/${encodeURIComponent(name)}/${action}`, { method: 'POST' });
      app.notify(res.message, 'success');
      await loadProcs();
    } catch (err: any) {
      app.notify(err?.message || 'PM2 action failed', 'error');
    }
  }

  async function actSection(sectionName: string, action: string) {
    try {
      const res = await api<{ message: string }>(
        `/pm2/sections/${encodeURIComponent(sectionName)}/${action}`,
        { method: 'POST' }
      );
      app.notify(res.message, 'success');
      await loadProcs();
    } catch (err: any) {
      app.notify(err?.message || 'Section action failed', 'error');
    }
  }

  function openAddModal(presetSection = '') {
    newSection = presetSection === 'General' ? '' : presetSection;
    addModal = true;
  }

  async function createProc(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/pm2/processes', {
        method: 'POST',
        body: JSON.stringify({
          name: newName,
          cwd: newCwd,
          script: newScript,
          instances: Number(newInstances),
          port: Number(newPort),
          section: newSection.trim() || null,
        }),
      });
      app.notify(res.message, 'success');
      addModal = false;
      newName = '';
      newSection = '';
      await loadProcs();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to create PM2 process', 'error');
    }
  }

  function openSectionModal(proc: Pm2Proc) {
    sectionModalProc = proc;
    sectionModalValue = proc.section_custom ? proc.section : '';
  }

  async function saveSectionModal(resetAuto = false) {
    if (!sectionModalProc) return;
    try {
      const targetSection = resetAuto ? '' : sectionModalValue.trim();
      const res = await api<{ message: string }>(
        `/pm2/processes/${encodeURIComponent(sectionModalProc.name)}/section`,
        {
          method: 'PUT',
          body: JSON.stringify({ section: targetSection }),
        }
      );
      app.notify(res.message, 'success');
      sectionModalProc = null;
      await loadProcs();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to update process section', 'error');
    }
  }

  async function openLogs(name: string, stream: 'stdout' | 'stderr' = logStream) {
    activeLogProc = name;
    logStream = stream;
    try {
      const res = await api<{ lines: string[] }>(
        `/pm2/processes/${encodeURIComponent(name)}/logs?stream=${stream}&lines=300`
      );
      logLines = res.lines;
    } catch (err: any) {
      app.notify(err?.message || 'Failed to read PM2 logs', 'error');
    }
  }

  function fmtUptimeMs(ms: number): string {
    const s = Math.floor(ms / 1000);
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    if (m < 60) return `${m}m`;
    const h = Math.floor(m / 60);
    if (h < 24) return `${h}h`;
    return `${Math.floor(h / 24)}d`;
  }

  function handleScriptSelected(fullPath: string) {
    const normCwd = newCwd.replace(/\/+$/, '');
    if (normCwd && fullPath.startsWith(normCwd + '/')) {
      newScript = fullPath.slice(normCwd.length + 1);
    } else {
      newScript = fullPath;
    }
  }

  onMount(loadProcs);
</script>

<div class="space-y-5">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">PM2 Process Manager</h2>
      <p class="text-xs text-fg-muted mt-0.5">Grouped by process section, with batch controls, folder browsing, and timestamped logs</p>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <button type="button" onclick={loadProcs} class="px-3 h-9 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium inline-flex items-center gap-1.5">
        <Icon name="refresh" size={14} /> Refresh
      </button>
      <button type="button" onclick={() => act('all', 'save')} class="px-3 h-9 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
        Save List (pm2 save)
      </button>
      <button type="button" onclick={() => openAddModal()} class="inline-flex items-center gap-1.5 px-3 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90">
        <Icon name="plus" size={15} /> Add Process
      </button>
    </div>
  </div>

  <!-- Section Filter Pills & Search -->
  <div class="flex flex-wrap items-center justify-between gap-3 rounded border bg-surface-lowest p-3">
    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        onclick={() => (activeSectionFilter = 'ALL')}
        class="px-2.5 py-1 rounded-sm text-xs font-medium transition-colors {activeSectionFilter === 'ALL'
          ? 'bg-primary-container text-white'
          : 'border bg-surface-low hover:bg-surface-high text-fg-muted'}"
      >
        All ({procs.length})
      </button>
      {#each allSectionNames as secName}
        {@const count = procs.filter((p) => (p.section || 'General') === secName).length}
        <button
          type="button"
          onclick={() => (activeSectionFilter = secName)}
          class="px-2.5 py-1 rounded-sm text-xs font-medium transition-colors {activeSectionFilter === secName
            ? 'bg-primary-container text-white'
            : 'border bg-surface-low hover:bg-surface-high text-fg-muted'}"
        >
          {secName} ({count})
        </button>
      {/each}
    </div>
    <div class="flex items-center gap-2">
      <input
        bind:value={searchQuery}
        placeholder="Filter app, path, or port..."
        class="h-8 w-48 sm:w-56 px-2.5 rounded-sm border bg-surface-low text-xs"
      />
      {#if sections.length > 1}
        <button
          type="button"
          onclick={toggleCollapseAll}
          class="h-8 px-2.5 rounded-sm border bg-surface-low hover:bg-surface-high text-xs whitespace-nowrap"
        >
          {allCollapsed ? 'Expand All' : 'Collapse All'}
        </button>
      {/if}
    </div>
  </div>

  {#if sections.length === 0}
    <div class="rounded border bg-surface-lowest px-4 py-10 text-center text-xs text-fg-muted">
      {procs.length === 0 ? 'No PM2 processes running.' : 'No PM2 processes match the active filter.'}
    </div>
  {:else}
    <div class="space-y-4">
      {#each sections as sec}
        {@const isCollapsed = !!collapsedSections[sec.name]}
        <section class="rounded border bg-surface-lowest overflow-hidden">
          <!-- Section Header -->
          <div class="flex flex-wrap items-center justify-between gap-2 bg-surface-low px-3.5 py-2.5 border-b">
            <button
              type="button"
              onclick={() => toggleSectionCollapse(sec.name)}
              class="flex items-center gap-2 text-left min-w-0"
            >
              <Icon
                name="chevronRight"
                size={15}
                class="text-fg-muted transition-transform {isCollapsed ? '' : 'rotate-90'}"
              />
              <span class="text-sm font-semibold tracking-tight">{sec.name}</span>
              <span class="px-2 py-0.5 rounded-full text-[11px] font-medium {sec.onlineCount === sec.procs.length ? 'bg-success-container text-success-fg' : 'bg-danger-container text-danger-fg'}">
                {sec.onlineCount}/{sec.procs.length} online
              </span>
              <span class="text-[11px] font-mono text-fg-muted hidden sm:inline">
                CPU {sec.totalCpu.toFixed(1)}% · RAM {formatBytes(sec.totalMem)}
              </span>
            </button>

            <div class="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                onclick={() => actSection(sec.name, 'reload')}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]"
                title="Reload all processes in this section"
              >
                Reload Section
              </button>
              <button
                type="button"
                onclick={() => actSection(sec.name, 'start')}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]"
              >
                Start All
              </button>
              <button
                type="button"
                onclick={() => actSection(sec.name, 'stop')}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]"
              >
                Stop All
              </button>
              <button
                type="button"
                onclick={() => openAddModal(sec.name)}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px] inline-flex items-center gap-1"
              >
                <Icon name="plus" size={12} /> Add
              </button>
            </div>
          </div>

          {#if !isCollapsed}
            <div class="overflow-x-auto">
              <table class="w-full text-left text-xs">
                <thead class="bg-surface-low/50 border-b text-fg-muted">
                  <tr>
                    <th class="px-3 py-2 font-medium">ID</th>
                    <th class="px-3 py-2 font-medium">App Name</th>
                    <th class="px-3 py-2 font-medium">Status</th>
                    <th class="px-3 py-2 font-medium">CPU</th>
                    <th class="px-3 py-2 font-medium">RAM</th>
                    <th class="px-3 py-2 font-medium">Uptime</th>
                    <th class="px-3 py-2 font-medium">Restarts</th>
                    <th class="px-3 py-2 font-medium">Mode / Port</th>
                    <th class="px-3 py-2 font-medium text-right">Actions</th>
                  </tr>
                </thead>
                <tbody class="divide-y">
                  {#each sec.procs as p}
                    <tr class="hover:bg-surface-low/60">
                      <td class="px-3 py-2.5 font-mono text-fg-muted">{p.pm_id}</td>
                      <td class="px-3 py-2.5">
                        <div class="flex items-center gap-1.5 flex-wrap">
                          <span class="font-semibold">{p.name}</span>
                          <button
                            type="button"
                            onclick={() => openSectionModal(p)}
                            class="px-1.5 py-0.5 rounded-xs border bg-surface-low hover:bg-surface-high text-[10px] text-fg-muted inline-flex items-center gap-1"
                            title="Change process section"
                          >
                            {p.section}{p.section_custom ? ' *' : ''}
                            <Icon name="edit" size={10} />
                          </button>
                        </div>
                        <div class="text-[11px] font-mono text-fg-muted truncate max-w-[240px]">{p.cwd}</div>
                      </td>
                      <td class="px-3 py-2.5">
                        <span class="px-2 py-0.5 rounded-full text-[11px] font-medium {p.status === 'online' ? 'bg-success-container text-success-fg' : 'bg-danger-container text-danger-fg'}">
                          {p.status}
                        </span>
                      </td>
                      <td class="px-3 py-2.5 font-mono tabular-nums">{p.cpu.toFixed(1)}%</td>
                      <td class="px-3 py-2.5 font-mono tabular-nums">{formatBytes(p.memory_bytes)}</td>
                      <td class="px-3 py-2.5 font-mono tabular-nums">{fmtUptimeMs(p.uptime_ms)}</td>
                      <td class="px-3 py-2.5 font-mono tabular-nums">{p.restarts}</td>
                      <td class="px-3 py-2.5 font-mono">{p.mode}{p.port ? ` :${p.port}` : ''}</td>
                      <td class="px-3 py-2.5 text-right whitespace-nowrap space-x-1">
                        <button type="button" onclick={() => openLogs(p.name, 'stdout')} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Logs</button>
                        <button type="button" onclick={() => app.openFilesAt(p.cwd)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Files</button>
                        <button type="button" onclick={() => act(p.name, 'reload')} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Reload</button>
                        <button type="button" onclick={() => act(p.name, p.status === 'online' ? 'stop' : 'start')} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">
                          {p.status === 'online' ? 'Stop' : 'Start'}
                        </button>
                        <button type="button" onclick={() => act(p.name, 'flush')} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Flush</button>
                        <button type="button" onclick={() => act(p.name, 'delete')} class="px-2 py-1 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]">Delete</button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
        </section>
      {/each}
    </div>
  {/if}

  {#if activeLogProc}
    <div class="rounded border bg-surface-lowest p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <h3 class="text-sm font-semibold">Live Logs — {activeLogProc}</h3>
          <button
            type="button"
            onclick={() => openLogs(activeLogProc!, 'stdout')}
            class="px-2.5 py-1 rounded-xs text-xs font-medium {logStream === 'stdout' ? 'bg-primary-container text-white' : 'border bg-surface-low'}"
          >
            Stdout (Out)
          </button>
          <button
            type="button"
            onclick={() => openLogs(activeLogProc!, 'stderr')}
            class="px-2.5 py-1 rounded-xs text-xs font-medium {logStream === 'stderr' ? 'bg-danger text-white' : 'border bg-surface-low'}"
          >
            Stderr (Error)
          </button>
        </div>
        <div class="flex items-center gap-2">
          <input bind:value={logFilter} placeholder="Filter keyword..." class="h-8 px-2.5 rounded-sm border bg-surface-low text-xs" />
          <button type="button" onclick={() => openLogs(activeLogProc!, logStream)} class="px-2.5 h-8 rounded-sm border text-xs">Refresh</button>
          <button type="button" onclick={() => (activeLogProc = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={16} /></button>
        </div>
      </div>
      <LogViewer
        lines={logLines}
        searchQuery={logFilter}
        heightClass="h-64"
        filename={`pm2-${activeLogProc}-${logStream}.log`}
        emptyText="No PM2 log lines recorded."
      />
    </div>
  {/if}
</div>

{#if sectionModalProc}
  <div class="fixed inset-0 z-40 bg-black/60 flex items-center justify-center p-4">
    <form
      onsubmit={(e) => {
        e.preventDefault();
        saveSectionModal(false);
      }}
      class="w-full max-w-md rounded border bg-surface-low p-5 space-y-3"
    >
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Assign Process Section</h3>
        <button type="button" onclick={() => (sectionModalProc = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <p class="text-xs text-fg-muted">
        Process: <span class="font-mono font-semibold text-fg">{sectionModalProc.name}</span>
      </p>
      <div>
        <label for="pm2-edit-section" class="block text-xs text-fg-muted mb-1">Section Name</label>
        <input
          id="pm2-edit-section"
          bind:value={sectionModalValue}
          placeholder="e.g. Ainz, Dreamteams, Workers (leave blank for auto)"
          class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm"
        />
      </div>
      {#if allSectionNames.length > 0}
        <div class="flex flex-wrap gap-1.5">
          {#each allSectionNames as secName}
            <button
              type="button"
              onclick={() => (sectionModalValue = secName)}
              class="px-2 py-0.5 rounded-xs border text-[11px] {sectionModalValue === secName ? 'bg-primary-container text-white border-transparent' : 'bg-surface-lowest hover:bg-surface-high'}"
            >
              {secName}
            </button>
          {/each}
        </div>
      {/if}
      <div class="flex justify-between items-center gap-2 pt-1">
        <button type="button" onclick={() => saveSectionModal(true)} class="px-3 h-9 rounded-sm border text-xs text-fg-muted hover:text-fg">
          Reset Auto
        </button>
        <div class="flex gap-2">
          <button type="button" onclick={() => (sectionModalProc = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
          <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save Section</button>
        </div>
      </div>
    </form>
  </div>
{/if}

{#if addModal}
  <div class="fixed inset-0 z-40 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={createProc} class="w-full max-w-lg rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Add PM2 Process</h3>
        <button type="button" onclick={() => (addModal = false)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div>
          <label for="pm2-name" class="block text-xs text-fg-muted mb-1">Process Name</label>
          <input id="pm2-name" bind:value={newName} required placeholder="Ainz-Worker" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
        </div>
        <div>
          <label for="pm2-section" class="block text-xs text-fg-muted mb-1">Section (optional)</label>
          <input id="pm2-section" list="pm2-section-list" bind:value={newSection} placeholder="Auto-detect from prefix" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
          <datalist id="pm2-section-list">
            {#each allSectionNames as secName}
              <option value={secName}></option>
            {/each}
          </datalist>
        </div>
      </div>
      <div>
        <label for="pm2-cwd" class="block text-xs text-fg-muted mb-1">Working Directory</label>
        <div class="flex gap-2">
          <input id="pm2-cwd" bind:value={newCwd} required class="flex-1 h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
          <button type="button" onclick={() => (cwdPickerOpen = true)} class="px-3 h-9 rounded-sm border bg-surface-lowest hover:bg-surface-high text-xs font-medium shrink-0">
            Browse...
          </button>
        </div>
      </div>
      <div>
        <label for="pm2-script" class="block text-xs text-fg-muted mb-1">Entry Script / Command</label>
        <div class="flex gap-2">
          <input id="pm2-script" bind:value={newScript} required class="flex-1 h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
          <button type="button" onclick={() => (scriptPickerOpen = true)} class="px-3 h-9 rounded-sm border bg-surface-lowest hover:bg-surface-high text-xs font-medium shrink-0">
            Pick File...
          </button>
        </div>
      </div>
      <div class="grid grid-cols-2 gap-3">
        <div>
          <label for="pm2-inst" class="block text-xs text-fg-muted mb-1">Instances</label>
          <input id="pm2-inst" type="number" min="1" max="32" bind:value={newInstances} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
        <div>
          <label for="pm2-port" class="block text-xs text-fg-muted mb-1">PORT Env (checked)</label>
          <input id="pm2-port" type="number" min="1" max="65535" bind:value={newPort} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
      </div>
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" onclick={() => (addModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Start Process</button>
      </div>
    </form>
  </div>
{/if}

<FolderPickerModal
  open={cwdPickerOpen}
  mode="dir"
  title="Select Working Directory for PM2"
  initialPath={newCwd}
  onSelect={(p) => (newCwd = p)}
  onClose={() => (cwdPickerOpen = false)}
/>

<FolderPickerModal
  open={scriptPickerOpen}
  mode="file"
  title="Select Entry Script File"
  initialPath={newCwd}
  onSelect={handleScriptSelected}
  onClose={() => (scriptPickerOpen = false)}
/>
