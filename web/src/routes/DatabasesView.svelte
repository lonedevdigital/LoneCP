<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatBytes, formatUptime } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';

  interface DbInfo {
    engine: string;
    name: string;
    size_bytes: number;
  }
  interface DbUser {
    username: string;
    host: string;
  }
  interface DbTable {
    name: string;
    rows: number;
    size_bytes: number;
  }
  interface BackupInfo {
    filename: string;
    engine: string;
    size_bytes: number;
    created_at: string;
  }
  interface RedisInfo {
    running: boolean;
    version: string;
    used_memory_human: string;
    connected_clients: number;
    total_keys: number;
    uptime_secs: number;
  }

  let engine = $state<'mariadb' | 'postgresql' | 'redis'>('mariadb');
  let databases = $state<DbInfo[]>([]);
  let dbUsers = $state<DbUser[]>([]);
  let backups = $state<BackupInfo[]>([]);
  let redisInfo = $state<RedisInfo | null>(null);

  let selectedDb = $state<string | null>(null);
  let dbTables = $state<DbTable[]>([]);

  let createDbModal = $state(false);
  let newDbName = $state('');

  let userModal = $state(false);
  let uName = $state('');
  let uPass = $state('');
  let uDb = $state('');
  let uHost = $state<'localhost' | '%'>('localhost');

  let restoreModalBackup = $state<BackupInfo | null>(null);
  let restoreTargetDb = $state('');
  let uploadTargetDb = $state('');
  let sqlFileInput: HTMLInputElement;

  async function loadAll() {
    try {
      if (engine === 'redis') {
        redisInfo = await api<RedisInfo>('/databases/redis/info');
        return;
      }
      const [dbs, usrs, bks] = await Promise.all([
        api<DbInfo[]>(`/databases?engine=${engine}`),
        api<DbUser[]>(`/databases/users?engine=${engine}`),
        api<BackupInfo[]>('/databases/backups'),
      ]);
      databases = dbs;
      dbUsers = usrs;
      backups = bks;
      if (!uploadTargetDb && dbs.length > 0) uploadTargetDb = dbs[0].name;
    } catch (e: any) {
      app.notify(e?.message || 'Failed to query databases', 'error');
    }
  }

  async function inspectTables(dbName: string) {
    selectedDb = dbName;
    try {
      dbTables = await api<DbTable[]>(`/databases/${engine}/${encodeURIComponent(dbName)}/tables`);
    } catch (err: any) {
      dbTables = [];
      app.notify(err?.message || 'Failed to load tables', 'error');
    }
  }

  async function copyConnString(dbName: string) {
    const snippet =
      engine === 'mariadb'
        ? `DATABASE_URL="mysql://USER:PASSWORD@127.0.0.1:3306/${dbName}"`
        : `DATABASE_URL="postgresql://USER:PASSWORD@127.0.0.1:5432/${dbName}"`;
    await navigator.clipboard.writeText(snippet);
    app.notify(`Copied .env connection template for '${dbName}'`, 'success');
  }

  async function createDb(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/databases', {
        method: 'POST',
        body: JSON.stringify({ engine, name: newDbName }),
      });
      app.notify(res.message, 'success');
      createDbModal = false;
      newDbName = '';
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to create database', 'error');
    }
  }

  async function dropDb(name: string) {
    if (!confirm(`Drop database '${name}' permanently?`)) return;
    await api(`/databases/${engine}/${encodeURIComponent(name)}`, { method: 'DELETE' });
    if (selectedDb === name) selectedDb = null;
    app.notify(`Dropped '${name}'`, 'info');
    await loadAll();
  }

  async function createUser(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/databases/users', {
        method: 'POST',
        body: JSON.stringify({
          engine,
          username: uName,
          password: uPass,
          database: uDb,
          host: uHost,
        }),
      });
      app.notify(res.message, 'success');
      userModal = false;
      uName = '';
      uPass = '';
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to create user', 'error');
    }
  }

  async function dropUser(u: DbUser) {
    if (!confirm(`Drop user '${u.username}' (${u.host})?`)) return;
    try {
      const res = await api<{ message: string }>(
        `/databases/users?engine=${engine}&username=${encodeURIComponent(u.username)}&host=${encodeURIComponent(u.host)}`,
        { method: 'DELETE' }
      );
      app.notify(res.message, 'info');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to drop user', 'error');
    }
  }

  async function runBackup(dbName: string) {
    try {
      const b = await api<BackupInfo>('/databases/backup', {
        method: 'POST',
        body: JSON.stringify({ engine, database: dbName }),
      });
      app.notify(`Backup created: ${b.filename}`, 'success');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Backup failed', 'error');
    }
  }

  async function submitRestore(e: SubmitEvent) {
    e.preventDefault();
    if (!restoreModalBackup || !restoreTargetDb) return;
    try {
      const res = await api<{ message: string }>('/databases/restore', {
        method: 'POST',
        body: JSON.stringify({
          engine: restoreModalBackup.engine,
          database: restoreTargetDb,
          filename: restoreModalBackup.filename,
        }),
      });
      app.notify(res.message, 'success');
      restoreModalBackup = null;
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Restore failed', 'error');
    }
  }

  async function deleteBackupFile(filename: string) {
    if (!confirm(`Delete backup '${filename}'?`)) return;
    await api(`/databases/backups/${encodeURIComponent(filename)}`, { method: 'DELETE' });
    app.notify('Backup deleted', 'info');
    await loadAll();
  }

  async function handleSqlUpload(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !uploadTargetDb) return;
    const fd = new FormData();
    fd.append('file', file);
    try {
      const res = await api<{ message: string }>(
        `/databases/restore-upload?engine=${engine}&database=${encodeURIComponent(uploadTargetDb)}`,
        { method: 'POST', body: fd }
      );
      app.notify(res.message, 'success');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'SQL import failed', 'error');
    }
  }

  async function flushRedis() {
    if (!confirm('Flush ALL keys in Redis (FLUSHALL)?')) return;
    try {
      const res = await api<{ message: string }>('/databases/redis/flush', { method: 'POST' });
      app.notify(res.message, 'info');
      await loadAll();
    } catch (err: any) {
      app.notify(err?.message || 'Redis flush failed', 'error');
    }
  }

  onMount(loadAll);
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Databases Manager</h2>
      <p class="text-xs text-fg-muted mt-0.5">Manage MariaDB/MySQL, PostgreSQL, Redis, table inspection, users, and .sql.gz backups</p>
    </div>
    {#if engine !== 'redis'}
      <div class="flex flex-wrap items-center gap-2">
        <button type="button" onclick={() => { uDb = databases[0]?.name || ''; userModal = true; }} class="px-3 h-9 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
          + Create User
        </button>
        <button type="button" onclick={() => (createDbModal = true)} class="inline-flex items-center gap-1.5 px-3 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90">
          <Icon name="plus" size={15} /> Create Database
        </button>
      </div>
    {/if}
  </div>

  <div class="flex items-center gap-2">
    {#each [['mariadb', 'MariaDB / MySQL'], ['postgresql', 'PostgreSQL'], ['redis', 'Redis Cache']] as [id, label]}
      <button
        type="button"
        onclick={() => { engine = id as typeof engine; selectedDb = null; loadAll(); }}
        class="px-3 py-1.5 rounded-sm text-xs font-medium {engine === id ? 'bg-primary-container text-white' : 'border bg-surface-lowest text-fg-muted hover:text-fg'}"
      >
        {label}
      </button>
    {/each}
  </div>

  {#if engine === 'redis'}
    <div class="rounded border bg-surface-lowest p-5 space-y-4">
      <div class="flex items-center justify-between">
        <div class="flex items-center gap-2">
          <span class="w-2.5 h-2.5 rounded-full {redisInfo?.running ? 'bg-success' : 'bg-danger'}"></span>
          <h3 class="text-sm font-semibold">Redis Server {redisInfo?.running ? `(v${redisInfo.version})` : '(Not running / Not installed)'}</h3>
        </div>
        <div class="flex items-center gap-2">
          <button type="button" onclick={loadAll} class="px-3 h-8 rounded-sm border bg-surface-low text-xs font-medium">Refresh / PING</button>
          {#if redisInfo?.running}
            <button type="button" onclick={flushRedis} class="px-3 h-8 rounded-sm border text-danger-fg hover:bg-danger-container text-xs font-medium">FLUSHALL</button>
          {:else}
            <button type="button" onclick={() => app.navigate('installer')} class="px-3 h-8 rounded-sm bg-primary-container text-white text-xs font-medium">Install Redis</button>
          {/if}
        </div>
      </div>

      {#if redisInfo?.running}
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-3 font-mono text-xs">
          <div class="p-3 rounded-sm border bg-surface-low">
            <div class="text-fg-muted text-[11px]">Used Memory</div>
            <div class="text-lg font-semibold mt-0.5">{redisInfo.used_memory_human}</div>
          </div>
          <div class="p-3 rounded-sm border bg-surface-low">
            <div class="text-fg-muted text-[11px]">Total Keys</div>
            <div class="text-lg font-semibold mt-0.5 tabular-nums">{redisInfo.total_keys}</div>
          </div>
          <div class="p-3 rounded-sm border bg-surface-low">
            <div class="text-fg-muted text-[11px]">Clients</div>
            <div class="text-lg font-semibold mt-0.5 tabular-nums">{redisInfo.connected_clients}</div>
          </div>
          <div class="p-3 rounded-sm border bg-surface-low">
            <div class="text-fg-muted text-[11px]">Uptime</div>
            <div class="text-lg font-semibold mt-0.5 tabular-nums">{formatUptime(redisInfo.uptime_secs)}</div>
          </div>
        </div>
      {/if}
    </div>
  {:else}
    <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
      <!-- Left: Databases + Tables Inspector -->
      <div class="lg:col-span-7 space-y-4">
        <div class="rounded border bg-surface-lowest overflow-x-auto">
          <table class="w-full text-left text-xs">
            <thead class="bg-surface-low border-b text-fg-muted">
              <tr>
                <th class="px-3 py-2.5 font-medium">Database Name</th>
                <th class="px-3 py-2.5 font-medium">Disk Size</th>
                <th class="px-3 py-2.5 font-medium text-right">Actions</th>
              </tr>
            </thead>
            <tbody class="divide-y">
              {#if databases.length === 0}
                <tr><td colspan="3" class="px-4 py-8 text-center text-fg-muted">No databases found for {engine}.</td></tr>
              {/if}
              {#each databases as db}
                <tr class="hover:bg-surface-low/60">
                  <td class="px-3 py-2.5 font-mono font-semibold">
                    <button type="button" onclick={() => inspectTables(db.name)} class="hover:text-primary underline-offset-2 hover:underline">
                      {db.name}
                    </button>
                  </td>
                  <td class="px-3 py-2.5 font-mono tabular-nums">{formatBytes(db.size_bytes)}</td>
                  <td class="px-3 py-2.5 text-right whitespace-nowrap space-x-1">
                    <button type="button" onclick={() => inspectTables(db.name)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Tables</button>
                    <button type="button" onclick={() => copyConnString(db.name)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">.env URL</button>
                    <button type="button" onclick={() => runBackup(db.name)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Backup</button>
                    <button type="button" onclick={() => dropDb(db.name)} class="px-2 py-1 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]">Drop</button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>

        {#if selectedDb}
          <div class="rounded border bg-surface-lowest p-4 space-y-2.5">
            <div class="flex items-center justify-between">
              <h3 class="text-sm font-semibold font-mono">Tables in {selectedDb} ({dbTables.length})</h3>
              <button type="button" onclick={() => (selectedDb = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={16} /></button>
            </div>
            <div class="max-h-56 overflow-auto rounded-sm border">
              <table class="w-full text-left text-xs">
                <thead class="bg-surface-low border-b text-fg-muted">
                  <tr>
                    <th class="px-3 py-2">Table</th>
                    <th class="px-3 py-2">Est. Rows</th>
                    <th class="px-3 py-2 text-right">Size</th>
                  </tr>
                </thead>
                <tbody class="divide-y font-mono">
                  {#if dbTables.length === 0}
                    <tr><td colspan="3" class="px-3 py-4 text-center text-fg-muted">No tables in database.</td></tr>
                  {/if}
                  {#each dbTables as t}
                    <tr>
                      <td class="px-3 py-1.5">{t.name}</td>
                      <td class="px-3 py-1.5 tabular-nums text-fg-muted">{t.rows}</td>
                      <td class="px-3 py-1.5 tabular-nums text-right">{formatBytes(t.size_bytes)}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          </div>
        {/if}

        <!-- Database Users -->
        <div class="rounded border bg-surface-lowest p-4 space-y-2.5">
          <h3 class="text-sm font-semibold">Database Users ({dbUsers.length})</h3>
          {#if dbUsers.length === 0}
            <p class="text-xs text-fg-muted">No custom users created yet.</p>
          {:else}
            <div class="space-y-1.5 max-h-48 overflow-auto">
              {#each dbUsers as u}
                <div class="flex items-center justify-between px-2.5 py-1.5 rounded-xs bg-surface-low text-xs font-mono">
                  <span>{u.username}<span class="text-fg-muted">@{u.host}</span></span>
                  <button type="button" onclick={() => dropUser(u)} class="px-2 py-0.5 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]">Drop</button>
                </div>
              {/each}
            </div>
          {/if}
        </div>
      </div>

      <!-- Right: Backups & SQL Import -->
      <div class="lg:col-span-5 space-y-4">
        <div class="rounded border bg-surface-lowest p-4 space-y-3">
          <h3 class="text-sm font-semibold">Import Local .sql / .sql.gz</h3>
          <div class="flex items-center gap-2">
            <select bind:value={uploadTargetDb} class="flex-1 h-8 px-2 rounded-xs border bg-surface-low text-xs font-mono">
              <option value="">-- Target DB --</option>
              {#each databases as d}
                <option value={d.name}>{d.name}</option>
              {/each}
            </select>
            <button
              type="button"
              disabled={!uploadTargetDb}
              onclick={() => sqlFileInput.click()}
              class="px-3 h-8 rounded-xs bg-primary-container text-white text-xs font-medium disabled:opacity-45"
            >
              Upload &amp; Restore
            </button>
            <input bind:this={sqlFileInput} type="file" accept=".sql,.gz" class="hidden" onchange={handleSqlUpload} />
          </div>
        </div>

        <div class="rounded border bg-surface-lowest p-4 space-y-3">
          <h3 class="text-sm font-semibold">Saved Backups (.sql.gz)</h3>
          {#if backups.length === 0}
            <p class="text-xs text-fg-muted">No backups generated yet.</p>
          {:else}
            <div class="space-y-2 max-h-80 overflow-auto">
              {#each backups as b}
                <div class="flex items-center justify-between gap-2 p-2.5 rounded-xs bg-surface-low text-xs">
                  <div class="min-w-0">
                    <div class="font-mono truncate">{b.filename}</div>
                    <div class="text-[11px] text-fg-muted font-mono">{formatBytes(b.size_bytes)}</div>
                  </div>
                  <div class="flex items-center gap-1 shrink-0">
                    <button
                      type="button"
                      onclick={() => {
                        restoreModalBackup = b;
                        restoreTargetDb = databases[0]?.name || '';
                      }}
                      class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]"
                    >
                      Restore
                    </button>
                    <a
                      href={`/api/v1/databases/backups/${encodeURIComponent(b.filename)}`}
                      class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px]"
                    >
                      Download
                    </a>
                    <button
                      type="button"
                      onclick={() => deleteBackupFile(b.filename)}
                      class="px-2 py-1 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]"
                    >
                      ×
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>
      </div>
    </div>
  {/if}
</div>

{#if createDbModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={createDb} class="w-full max-w-sm rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Create {engine} Database</h3>
      <input bind:value={newDbName} required placeholder="app_production" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (createDbModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Create</button>
      </div>
    </form>
  </div>
{/if}

{#if userModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={createUser} class="w-full max-w-sm rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Create {engine} User</h3>
      <input bind:value={uName} required placeholder="db_user" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
      <input type="password" bind:value={uPass} required minlength="8" placeholder="Strong password (min 8 chars)" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm" />
      <select bind:value={uDb} required class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm font-mono">
        <option value="">-- Select Database --</option>
        {#each databases as d}
          <option value={d.name}>{d.name}</option>
        {/each}
      </select>
      <select bind:value={uHost} class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm">
        <option value="localhost">localhost (Recommended)</option>
        <option value="%">% (Remote Access)</option>
      </select>
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (userModal = false)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Create &amp; Grant</button>
      </div>
    </form>
  </div>
{/if}

{#if restoreModalBackup}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={submitRestore} class="w-full max-w-md rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Restore Backup</h3>
      <p class="text-xs font-mono text-fg-muted break-all">{restoreModalBackup.filename}</p>
      <div>
        <label for="restore-target" class="block text-xs text-fg-muted mb-1">Target Database</label>
        <select id="restore-target" bind:value={restoreTargetDb} required class="w-full h-9 px-2.5 rounded-sm border bg-surface-lowest text-sm font-mono">
          <option value="">-- Choose Target Database --</option>
          {#each databases as d}
            <option value={d.name}>{d.name}</option>
          {/each}
        </select>
      </div>
      <div class="flex justify-end gap-2 pt-1">
        <button type="button" onclick={() => (restoreModalBackup = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Restore Now</button>
      </div>
    </form>
  </div>
{/if}
