<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatBytes } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';

  interface DbInfo {
    engine: string;
    name: string;
    size_bytes: number;
  }
  interface BackupInfo {
    filename: string;
    engine: string;
    size_bytes: number;
    created_at: string;
  }

  let engine = $state<'mariadb' | 'postgresql'>('mariadb');
  let databases = $state<DbInfo[]>([]);
  let backups = $state<BackupInfo[]>([]);

  let createDbModal = $state(false);
  let newDbName = $state('');

  let userModal = $state(false);
  let uName = $state('');
  let uPass = $state('');
  let uDb = $state('');
  let uHost = $state<'localhost' | '%'>('localhost');

  async function loadAll() {
    try {
      databases = await api<DbInfo[]>(`/databases?engine=${engine}`);
      backups = await api<BackupInfo[]>('/databases/backups');
    } catch (e: any) {
      app.notify(e?.message || 'Failed to query databases', 'error');
    }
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
    } catch (err: any) {
      app.notify(err?.message || 'Failed to create user', 'error');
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

  async function runRestore(b: BackupInfo) {
    const targetDb = databases[0]?.name || prompt('Target database name to restore into:');
    if (!targetDb) return;
    if (!confirm(`Restore '${b.filename}' into ${b.engine} database '${targetDb}'?`)) return;
    try {
      const res = await api<{ message: string }>('/databases/restore', {
        method: 'POST',
        body: JSON.stringify({ engine: b.engine, database: targetDb, filename: b.filename }),
      });
      app.notify(res.message, 'success');
    } catch (err: any) {
      app.notify(err?.message || 'Restore failed', 'error');
    }
  }

  onMount(loadAll);
</script>

<div class="space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Databases Manager</h2>
      <p class="text-xs text-fg-muted mt-0.5">Manage MariaDB/MySQL, PostgreSQL databases, users, privileges, and compressed .sql.gz backups</p>
    </div>
    <div class="flex items-center gap-2">
      <button type="button" onclick={() => { uDb = databases[0]?.name || ''; userModal = true; }} class="px-3 h-9 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
        + Create User
      </button>
      <button type="button" onclick={() => (createDbModal = true)} class="inline-flex items-center gap-1.5 px-3 h-9 rounded-sm bg-primary-container text-white text-xs font-medium hover:opacity-90">
        <Icon name="plus" size={15} /> Create Database
      </button>
    </div>
  </div>

  <div class="flex items-center gap-2">
    <button
      type="button"
      onclick={() => { engine = 'mariadb'; loadAll(); }}
      class="px-3 py-1.5 rounded-sm text-xs font-medium {engine === 'mariadb' ? 'bg-primary-container text-white' : 'border bg-surface-lowest text-fg-muted'}"
    >
      MariaDB / MySQL
    </button>
    <button
      type="button"
      onclick={() => { engine = 'postgresql'; loadAll(); }}
      class="px-3 py-1.5 rounded-sm text-xs font-medium {engine === 'postgresql' ? 'bg-primary-container text-white' : 'border bg-surface-lowest text-fg-muted'}"
    >
      PostgreSQL
    </button>
  </div>

  <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
    <div class="lg:col-span-7 rounded border bg-surface-lowest overflow-x-auto">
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
              <td class="px-3 py-2.5 font-mono font-semibold">{db.name}</td>
              <td class="px-3 py-2.5 font-mono tabular-nums">{formatBytes(db.size_bytes)}</td>
              <td class="px-3 py-2.5 text-right space-x-1">
                <button type="button" onclick={() => runBackup(db.name)} class="px-2 py-1 rounded-xs border bg-surface-low hover:bg-surface-high text-[11px]">Backup .sql.gz</button>
                <button type="button" onclick={() => dropDb(db.name)} class="px-2 py-1 rounded-xs border text-danger-fg hover:bg-danger-container text-[11px]">Drop</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>

    <div class="lg:col-span-5 rounded border bg-surface-lowest p-4 space-y-3">
      <h3 class="text-sm font-semibold">Saved Backups (.sql.gz)</h3>
      {#if backups.length === 0}
        <p class="text-xs text-fg-muted">No backups generated yet.</p>
      {:else}
        <div class="space-y-2 max-h-72 overflow-auto">
          {#each backups as b}
            <div class="flex items-center justify-between gap-2 p-2.5 rounded-xs bg-surface-low text-xs">
              <div class="min-w-0">
                <div class="font-mono truncate">{b.filename}</div>
                <div class="text-[11px] text-fg-muted font-mono">{formatBytes(b.size_bytes)}</div>
              </div>
              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  onclick={() => runRestore(b)}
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
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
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
      <input bind:value={uDb} required placeholder="Target database" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm font-mono" />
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
