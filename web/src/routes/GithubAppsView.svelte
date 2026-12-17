<script lang="ts">
  import { onMount } from 'svelte';
  import { api, createAuthenticatedWs } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import LogViewer from '../lib/components/LogViewer.svelte';

  interface AppService {
    id: number;
    app_id: number;
    name: string;
    root_dir: string;
    service_type: string;
    install_cmd: string;
    build_cmd: string;
    start_cmd: string;
    output_dir: string;
    port: number;
    pm2_name: string;
  }

  interface Deployment {
    id: number;
    ref_name: string;
    commit_hash: string;
    status: string;
    duration_ms: number;
    log_path: string;
    started_at: string;
  }

  interface GithubApp {
    id: number;
    name: string;
    repo_url: string;
    auth_type: string;
    has_secret: boolean;
    branch: string;
    target_ref: string;
    current_commit: string;
    base_path: string;
    services: AppService[];
    latest_deployment: Deployment | null;
  }

  interface InspectResult {
    branches: string[];
    tags: string[];
    latest_branch_commit: string;
    current_commit: string;
    update_available: boolean;
  }

  interface EnvEntry {
    key: string;
    value: string;
  }

  let apps = $state<GithubApp[]>([]);
  let selectedId = $state<number | null>(null);
  let inspectData = $state<InspectResult | null>(null);
  let inspecting = $state(false);
  let targetRef = $state('main');

  let addModal = $state(false);
  let newName = $state('');
  let newUrl = $state('');
  let newAuth = $state('public');
  let newSecret = $state('');
  let newBranch = $state('main');

  let svcModal = $state(false);
  let svcName = $state('api');
  let svcRoot = $state('./api');
  let svcType = $state<'pm2' | 'static'>('pm2');
  let svcInstall = $state('npm ci');
  let svcBuild = $state('npm run build');
  let svcStart = $state('npm start');
  let svcOutput = $state('dist');
  let svcPort = $state(3001);

  let envModalSvc = $state<AppService | null>(null);
  let envEntries = $state<EnvEntry[]>([]);
  let envRawMode = $state(false);
  let envRawText = $state('');
  let showSecrets = $state(false);

  let liveLogs = $state<string[]>([]);
  let activeDeployId = $state<number | null>(null);
  let deployWs: WebSocket | null = null;
  let deployments = $state<Deployment[]>([]);

  let selectedApp = $derived(apps.find((a) => a.id === selectedId) || null);

  async function loadApps() {
    try {
      apps = await api<GithubApp[]>('/github/apps');
      app.githubAppsCount = apps.length;
      if (!selectedId && apps.length > 0) {
        selectApp(apps[0]);
      } else if (selectedId) {
        const cur = apps.find((a) => a.id === selectedId);
        if (cur) loadDeployments(cur.id);
      }
    } catch (e: any) {
      app.notify(e?.message || 'Failed to load GitHub apps', 'error');
    }
  }

  async function selectApp(a: GithubApp) {
    selectedId = a.id;
    targetRef = a.target_ref || a.branch;
    inspectData = null;
    await loadDeployments(a.id);
  }

  async function loadDeployments(appId: number) {
    try {
      deployments = await api<Deployment[]>(`/github/apps/${appId}/deployments`);
    } catch {
      deployments = [];
    }
  }

  async function createApp(e: SubmitEvent) {
    e.preventDefault();
    try {
      const created = await api<GithubApp>('/github/apps', {
        method: 'POST',
        body: JSON.stringify({
          name: newName,
          repo_url: newUrl,
          auth_type: newAuth,
          secret: newSecret || undefined,
          branch: newBranch,
        }),
      });
      addModal = false;
      newName = '';
      newUrl = '';
      newSecret = '';
      await loadApps();
      selectApp(created);
      app.notify(`Added repository '${created.name}'`, 'success');
    } catch (err: any) {
      app.notify(err?.message || 'Failed to add repo', 'error');
    }
  }

  async function inspectVersions() {
    if (!selectedApp) return;
    inspecting = true;
    try {
      inspectData = await api<InspectResult>(`/github/apps/${selectedApp.id}/inspect`);
      app.notify('Fetched latest branches & tags from GitHub', 'info');
    } catch (err: any) {
      app.notify(err?.message || 'GitHub inspect failed', 'error');
    } finally {
      inspecting = false;
    }
  }

  async function saveService(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedApp) return;
    try {
      await api(`/github/apps/${selectedApp.id}/services`, {
        method: 'POST',
        body: JSON.stringify({
          name: svcName,
          root_dir: svcRoot,
          service_type: svcType,
          install_cmd: svcInstall,
          build_cmd: svcBuild,
          start_cmd: svcStart,
          output_dir: svcOutput,
          port: Number(svcPort),
        }),
      });
      svcModal = false;
      await loadApps();
      app.notify(`Saved sub-service '${svcName}'`, 'success');
    } catch (err: any) {
      app.notify(err?.message || 'Failed to save service', 'error');
    }
  }

  async function openEnvEditor(svc: AppService) {
    envModalSvc = svc;
    showSecrets = false;
    envRawMode = false;
    try {
      envEntries = await api<EnvEntry[]>(`/github/services/${svc.id}/env?unmask=true`);
      envRawText = envEntries.map((x) => `${x.key}=${x.value}`).join('\n');
    } catch {
      envEntries = [];
      envRawText = '';
    }
  }

  async function saveEnv() {
    if (!envModalSvc) return;
    let payload = envEntries;
    if (envRawMode) {
      payload = envRawText
        .split('\n')
        .map((l) => l.trim())
        .filter((l) => l && !l.startsWith('#') && l.includes('='))
        .map((l) => {
          const idx = l.indexOf('=');
          return { key: l.slice(0, idx).trim(), value: l.slice(idx + 1) };
        });
    }
    try {
      await api(`/github/services/${envModalSvc.id}/env`, {
        method: 'PUT',
        body: JSON.stringify(payload),
      });
      envModalSvc = null;
      app.notify('Encrypted .env updated cleanly', 'success');
    } catch (err: any) {
      app.notify(err?.message || 'Failed to save .env', 'error');
    }
  }

  async function startDeploy(refOverride?: string) {
    if (!selectedApp) return;
    liveLogs = [`[${new Date().toISOString().slice(11, 19)}] Triggering zero-downtime staging deploy...`];
    try {
      const dep = await api<Deployment>(`/github/apps/${selectedApp.id}/deploy`, {
        method: 'POST',
        body: JSON.stringify({ target_ref: refOverride || targetRef }),
      });
      activeDeployId = dep.id;
      connectDeployLogs(dep.id);
      await loadDeployments(selectedApp.id);
    } catch (err: any) {
      app.notify(err?.message || 'Deploy failed to start', 'error');
    }
  }

  async function connectDeployLogs(deploymentId: number) {
    if (deployWs) deployWs.close();
    try {
      const ws = await createAuthenticatedWs('/ws/logs', { stream_id: `deploy:${deploymentId}` });
      deployWs = ws;
      ws.onmessage = (ev) => {
        liveLogs = [...liveLogs.slice(-400), ev.data];
        if (ev.data.includes('Deployment succeeded') || ev.data.includes('Deployment failed')) {
          loadApps();
          activeDeployId = null;
        }
      };
    } catch {
      // ignore
    }
  }

  async function cancelDeploy() {
    if (!activeDeployId) return;
    await api(`/github/deployments/${activeDeployId}/cancel`, { method: 'POST' });
    app.notify('Sent cancellation signal to build process group', 'info');
  }

  async function viewHistoricalLog(logPath: string) {
    try {
      const res = await api<{ lines: string[] }>(
        `/logs?source=deploy&target=${encodeURIComponent(logPath)}&lines=300`
      );
      liveLogs = res.lines;
    } catch (err: any) {
      app.notify(err?.message || 'Could not read deploy log', 'error');
    }
  }

  async function deleteApp(id: number) {
    if (!confirm('Remove this GitHub App from loneCP?')) return;
    await api(`/github/apps/${id}`, { method: 'DELETE' });
    if (selectedId === id) selectedId = null;
    await loadApps();
  }

  async function deleteService(serviceId: number, serviceName: string) {
    if (!confirm(`Delete sub-service '${serviceName}'?`)) return;
    await api(`/github/services/${serviceId}`, { method: 'DELETE' });
    app.notify(`Removed sub-service '${serviceName}'`, 'info');
    await loadApps();
  }

  onMount(() => {
    loadApps();
    return () => deployWs?.close();
  });
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">GitHub Apps &amp; Smart Deployer</h2>
      <p class="text-xs text-fg-muted mt-0.5">Atomic symlink staging, multi-folder API/Frontend, encrypted .env, and instant version rollback</p>
    </div>
    <button
      type="button"
      onclick={() => (addModal = true)}
      class="inline-flex items-center gap-1.5 px-3 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90"
    >
      <Icon name="plus" size={15} /> Add GitHub App
    </button>
  </div>

  <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
    <!-- Apps Sidebar List -->
    <div class="lg:col-span-4 space-y-2">
      {#if apps.length === 0}
        <div class="rounded border bg-surface-lowest p-6 text-center text-xs text-fg-muted">
          No GitHub repositories configured yet. Click <strong>Add GitHub App</strong> to get started.
        </div>
      {/if}
      {#each apps as item}
        <div
          role="button"
          tabindex="0"
          onclick={() => selectApp(item)}
          onkeydown={(e) => e.key === 'Enter' && selectApp(item)}
          class="w-full text-left rounded border p-3.5 transition-colors cursor-pointer {selectedId === item.id ? 'border-primary bg-surface-low' : 'bg-surface-lowest hover:bg-surface-low'}"
        >
          <div class="flex items-center justify-between gap-2">
            <span class="font-semibold text-sm truncate">{item.name}</span>
            <span class="px-2 py-0.5 rounded-full text-[11px] font-mono bg-surface-high text-fg-muted">{item.branch}</span>
          </div>
          <p class="text-[11px] font-mono text-fg-muted truncate mt-1">{item.repo_url}</p>
          <div class="flex items-center justify-between mt-2.5 text-[11px]">
            <span class="font-mono text-fg-muted">
              {item.current_commit ? `commit ${item.current_commit}` : 'not deployed'}
            </span>
            <span class="text-fg-muted">{item.services.length} services</span>
          </div>
        </div>
      {/each}
    </div>

    <!-- Selected App Workspace -->
    <div class="lg:col-span-8 space-y-4">
      {#if selectedApp}
        <!-- Version & Update Controls -->
        <div class="rounded border bg-surface-lowest p-4 space-y-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div class="flex items-center gap-2">
                <h3 class="text-base font-semibold">{selectedApp.name}</h3>
                {#if inspectData?.update_available}
                  <span class="px-2 py-0.5 rounded-full text-[11px] font-medium bg-warning-container text-warning-fg">Update Available</span>
                {/if}
              </div>
              <p class="text-xs font-mono text-fg-muted">{selectedApp.base_path}/current</p>
            </div>
            <div class="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onclick={() => app.openFilesAt(selectedApp.base_path)}
                class="px-2.5 h-8 rounded-sm border text-xs font-medium hover:bg-surface-high"
              >
                Open Folder
              </button>
              <button
                type="button"
                onclick={inspectVersions}
                disabled={inspecting}
                class="px-2.5 h-8 rounded-sm border text-xs font-medium hover:bg-surface-high"
              >
                {inspecting ? 'Checking...' : 'Check GitHub Versions'}
              </button>
              <button
                type="button"
                onclick={() => deleteApp(selectedApp.id)}
                class="px-2.5 h-8 rounded-sm border text-xs text-danger-fg hover:bg-danger-container"
              >
                Delete
              </button>
            </div>
          </div>

          <div class="flex flex-wrap items-end gap-2 pt-2 border-t">
            <div class="flex-1 min-w-[180px]">
              <label for="ref-select" class="block text-[11px] font-medium text-fg-muted mb-1">Target Branch / Tag / Release</label>
              {#if inspectData}
                <select id="ref-select" bind:value={targetRef} class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono">
                  <optgroup label="Branches">
                    {#each inspectData.branches as b}
                      <option value={b}>{b}</option>
                    {/each}
                  </optgroup>
                  {#if inspectData.tags.length > 0}
                    <optgroup label="Tags / Releases">
                      {#each inspectData.tags as t}
                        <option value={t}>{t}</option>
                      {/each}
                    </optgroup>
                  {/if}
                </select>
              {:else}
                <input id="ref-select" type="text" bind:value={targetRef} class="w-full h-9 px-2.5 rounded-sm border bg-surface-low text-xs font-mono" />
              {/if}
            </div>
            <button
              type="button"
              onclick={() => startDeploy(targetRef)}
              class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90"
            >
              Deploy / Switch Version
            </button>
            <button
              type="button"
              onclick={() => startDeploy(selectedApp.branch)}
              class="px-3 h-9 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium"
            >
              1-Click Update ({selectedApp.branch})
            </button>
          </div>
        </div>

        <!-- Sub-Services (API, Frontend, etc.) -->
        <div class="rounded border bg-surface-lowest p-4 space-y-3">
          <div class="flex items-center justify-between">
            <h4 class="text-sm font-semibold">Sub-Services &amp; Folder Structure</h4>
            <button
              type="button"
              onclick={() => (svcModal = true)}
              class="inline-flex items-center gap-1 px-2.5 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium"
            >
              <Icon name="plus" size={14} /> Add Sub-Service
            </button>
          </div>

          {#if selectedApp.services.length === 0}
            <p class="text-xs text-fg-muted">Add sub-services such as <code>api</code> (<code>./backend</code> via PM2) and <code>frontend</code> (<code>./web</code> Static dist/).</p>
          {:else}
            <div class="space-y-2">
              {#each selectedApp.services as svc}
                <div class="rounded-sm border bg-surface-low p-3 flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div class="flex items-center gap-2">
                      <span class="text-sm font-semibold">{svc.name}</span>
                      <span class="px-1.5 py-0.5 rounded-xs text-[11px] font-mono bg-surface-high">{svc.service_type}</span>
                      {#if svc.service_type === 'pm2'}
                        <span class="text-xs font-mono text-primary">:{svc.port}</span>
                      {/if}
                    </div>
                    <p class="text-[11px] font-mono text-fg-muted mt-0.5">
                      dir: {svc.root_dir} · build: {svc.build_cmd || 'none'}
                    </p>
                  </div>
                  <div class="flex items-center gap-2">
                    <button
                      type="button"
                      onclick={() => openEnvEditor(svc)}
                      class="px-2.5 h-7 rounded-xs border bg-surface-lowest hover:bg-surface-high text-xs font-medium"
                    >
                      .env Manager
                    </button>
                    <button
                      type="button"
                      onclick={() => app.navigate('domains')}
                      class="px-2.5 h-7 rounded-xs border bg-surface-lowest hover:bg-surface-high text-xs font-medium"
                    >
                      Attach Domain
                    </button>
                    <button
                      type="button"
                      onclick={() => deleteService(svc.id, svc.name)}
                      class="px-2 h-7 rounded-xs border text-danger-fg hover:bg-danger-container text-xs"
                    >
                      Delete
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Live Deploy Logs + History -->
        <div class="rounded border bg-surface-lowest p-4 space-y-3">
          <div class="flex items-center justify-between">
            <h4 class="text-sm font-semibold">Deploy Output Logs (Timestamped)</h4>
            {#if activeDeployId}
              <button
                type="button"
                onclick={cancelDeploy}
                class="px-2.5 h-7 rounded-xs bg-danger-container text-danger-fg text-xs font-medium"
              >
                Cancel Build
              </button>
            {/if}
          </div>
          <LogViewer
            lines={liveLogs}
            heightClass="h-56"
            filename={selectedApp ? `deploy-${selectedApp.name}.log` : 'deploy.log'}
            emptyText="No active deploy log selected."
          />

          {#if deployments.length > 0}
            <div class="pt-2 border-t">
              <p class="text-xs font-semibold mb-2">Recent Deployments</p>
              <div class="space-y-1.5 max-h-44 overflow-auto">
                {#each deployments as d}
                  <div class="flex items-center justify-between text-xs px-2.5 py-1.5 rounded-xs bg-surface-low">
                    <div class="flex items-center gap-2 font-mono">
                      <span class="px-1.5 py-0.5 rounded-full text-[10px] {d.status === 'success' ? 'bg-success-container text-success-fg' : d.status === 'running' ? 'bg-primary-container text-white' : 'bg-danger-container text-danger-fg'}">{d.status}</span>
                      <span>{d.ref_name}</span>
                      <span class="text-fg-muted">{d.commit_hash || '-'}</span>
                    </div>
                    <div class="flex items-center gap-2">
                      <span class="text-[11px] font-mono text-fg-muted">{(d.duration_ms / 1000).toFixed(1)}s</span>
                      <button type="button" onclick={() => viewHistoricalLog(d.log_path)} class="text-[11px] text-primary hover:underline">Log</button>
                    </div>
                  </div>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</div>

{#if addModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={createApp} class="w-full max-w-md rounded border bg-surface-low p-5 space-y-3.5">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Add GitHub Repository</h3>
        <button type="button" onclick={() => (addModal = false)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <div>
        <label class="block text-xs text-fg-muted mb-1">App Name</label>
        <input bind:value={newName} required placeholder="my-fullstack-app" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
      </div>
      <div>
        <label class="block text-xs text-fg-muted mb-1">GitHub URL</label>
        <input bind:value={newUrl} required placeholder="https://github.com/user/repo.git" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
      </div>
      <div class="grid grid-cols-2 gap-3">
        <div>
          <label class="block text-xs text-fg-muted mb-1">Auth Type</label>
          <select bind:value={newAuth} class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm">
            <option value="public">Public</option>
            <option value="pat">Private (PAT Token)</option>
            <option value="ssh">Private (SSH Key)</option>
          </select>
        </div>
        <div>
          <label class="block text-xs text-fg-muted mb-1">Default Branch</label>
          <input bind:value={newBranch} required class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
      </div>
      {#if newAuth !== 'public'}
        <div>
          <label class="block text-xs text-fg-muted mb-1">{newAuth === 'pat' ? 'GitHub Personal Access Token' : 'SSH Private Deploy Key'}</label>
          <textarea bind:value={newSecret} rows="3" class="w-full p-2.5 rounded-sm border bg-surface-lowest text-xs font-mono"></textarea>
        </div>
      {/if}
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" onclick={() => (addModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save Repository</button>
      </div>
    </form>
  </div>
{/if}

{#if svcModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={saveService} class="w-full max-w-lg rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-base font-semibold">Configure Sub-Service</h3>
        <button type="button" onclick={() => (svcModal = false)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <div class="grid grid-cols-2 gap-3">
        <div>
          <label class="block text-xs text-fg-muted mb-1">Service Name</label>
          <input bind:value={svcName} required placeholder="api / frontend" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
        </div>
        <div>
          <label class="block text-xs text-fg-muted mb-1">Type</label>
          <select bind:value={svcType} class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm">
            <option value="pm2">PM2 Process (API / SSR)</option>
            <option value="static">Static Build (Frontend dist/)</option>
          </select>
        </div>
      </div>
      <div class="grid grid-cols-2 gap-3">
        <div>
          <label class="block text-xs text-fg-muted mb-1">Root Folder in Repo</label>
          <input bind:value={svcRoot} required placeholder="./api" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
        </div>
        {#if svcType === 'pm2'}
          <div>
            <label class="block text-xs text-fg-muted mb-1">App Port</label>
            <input type="number" bind:value={svcPort} required class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
          </div>
        {:else}
          <div>
            <label class="block text-xs text-fg-muted mb-1">Build Output Folder</label>
            <input bind:value={svcOutput} required placeholder="dist" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
          </div>
        {/if}
      </div>
      <div>
        <label class="block text-xs text-fg-muted mb-1">Install Command</label>
        <input bind:value={svcInstall} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-xs font-mono" />
      </div>
      <div>
        <label class="block text-xs text-fg-muted mb-1">Build Command</label>
        <input bind:value={svcBuild} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-xs font-mono" />
      </div>
      {#if svcType === 'pm2'}
        <div>
          <label class="block text-xs text-fg-muted mb-1">Start Command (for PM2)</label>
          <input bind:value={svcStart} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-xs font-mono" />
        </div>
      {/if}
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" onclick={() => (svcModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save Sub-Service</button>
      </div>
    </form>
  </div>
{/if}

{#if envModalSvc}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <div class="w-full max-w-2xl rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <div>
          <h3 class="text-base font-semibold">.env Manager — {envModalSvc.name}</h3>
          <p class="text-xs text-fg-muted">Encrypted at rest with AES-256-GCM</p>
        </div>
        <div class="flex items-center gap-2">
          <button type="button" onclick={() => (showSecrets = !showSecrets)} class="px-2.5 h-8 rounded-sm border text-xs">{showSecrets ? 'Mask' : 'Reveal'}</button>
          <button type="button" onclick={() => {
            if (!envRawMode) envRawText = envEntries.map((x) => `${x.key}=${x.value}`).join('\n');
            envRawMode = !envRawMode;
          }} class="px-2.5 h-8 rounded-sm border text-xs">{envRawMode ? 'Form Mode' : 'Raw Mode'}</button>
          <button type="button" onclick={() => (envModalSvc = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
        </div>
      </div>

      {#if envRawMode}
        <textarea bind:value={envRawText} rows="12" spellcheck="false" class="w-full p-3 rounded-sm border bg-surface-lowest font-mono text-xs"></textarea>
      {:else}
        <div class="space-y-2 max-h-80 overflow-auto pr-1">
          {#each envEntries as entry, i}
            <div class="flex items-center gap-2">
              <input bind:value={entry.key} placeholder="KEY" class="w-1/3 h-8 px-2.5 rounded-sm border bg-surface-lowest font-mono text-xs" />
              <input type={showSecrets ? 'text' : 'password'} bind:value={entry.value} placeholder="VALUE" class="flex-1 h-8 px-2.5 rounded-sm border bg-surface-lowest font-mono text-xs" />
              <button type="button" onclick={() => (envEntries = envEntries.filter((_, idx) => idx !== i))} class="px-2 h-8 rounded-sm border text-danger-fg text-xs">×</button>
            </div>
          {/each}
          <button type="button" onclick={() => (envEntries = [...envEntries, { key: '', value: '' }])} class="px-3 h-8 rounded-sm border text-xs font-medium">+ Add Variable</button>
        </div>
      {/if}

      <div class="flex justify-end gap-2 pt-2 border-t">
        <button type="button" onclick={() => (envModalSvc = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="button" onclick={saveEnv} class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save Encrypted .env</button>
      </div>
    </div>
  </div>
{/if}
