<script lang="ts">
  import { api } from '../api/client';
  import { app } from '../stores/app.svelte';
  import Icon from './Icon.svelte';

  interface FileEntry {
    name: string;
    path: string;
    is_dir: boolean;
  }

  interface QuickJump {
    id: string;
    name: string;
    category: string;
    path: string;
    sub_paths: { label: string; path: string }[];
  }

  interface Props {
    open: boolean;
    mode?: 'dir' | 'file';
    title?: string;
    initialPath?: string;
    onSelect: (path: string) => void;
    onClose: () => void;
  }

  let {
    open,
    mode = 'dir',
    title = 'Select Folder',
    initialPath = '',
    onSelect,
    onClose,
  }: Props = $props();

  let currentPath = $state('');
  let entries = $state<FileEntry[]>([]);
  let projects = $state<QuickJump[]>([]);
  let loading = $state(false);

  async function loadDir(path = '') {
    loading = true;
    try {
      const q = path ? `?path=${encodeURIComponent(path)}` : '';
      const res = await api<{ path: string; entries: FileEntry[] }>(`/files/list${q}`);
      currentPath = res.path;
      entries = res.entries;
    } catch (err: any) {
      app.notify(err?.message || 'Cannot open directory', 'error');
    } finally {
      loading = false;
    }
  }

  async function loadProjects() {
    try {
      projects = await api<QuickJump[]>('/files/projects');
    } catch {
      projects = [];
    }
  }

  function goParent() {
    const norm = currentPath.replace(/\\/g, '/');
    const idx = norm.lastIndexOf('/');
    if (idx > 0) loadDir(norm.slice(0, idx));
    else if (idx === 0) loadDir('/');
  }

  $effect(() => {
    if (open) {
      loadProjects();
      loadDir(initialPath || '');
    }
  });
</script>

{#if open}
  <div class="fixed inset-0 z-50 bg-black/65 flex items-center justify-center p-4">
    <div class="w-full max-w-2xl rounded border bg-surface-low p-4 space-y-3 shadow-lg">
      <div class="flex items-center justify-between">
        <h3 class="text-sm font-semibold">{title}</h3>
        <button type="button" onclick={onClose} class="text-fg-muted hover:text-fg" aria-label="Close picker">
          <Icon name="close" size={18} />
        </button>
      </div>

      {#if projects.length > 0}
        <div class="flex flex-wrap gap-1.5">
          {#each projects as p}
            <button
              type="button"
              onclick={() => loadDir(p.path)}
              class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px] font-mono"
            >
              {p.name}
            </button>
            {#each p.sub_paths as sub}
              <button
                type="button"
                onclick={() => loadDir(sub.path)}
                class="px-2 py-1 rounded-xs border bg-surface-lowest hover:bg-surface-high text-[11px] font-mono text-primary"
              >
                {p.name}/{sub.label}
              </button>
            {/each}
          {/each}
        </div>
      {/if}

      <div class="flex items-center gap-2">
        <button type="button" onclick={goParent} class="px-2.5 h-8 rounded-xs border bg-surface-lowest hover:bg-surface-high text-xs font-mono">..</button>
        <input
          bind:value={currentPath}
          onkeydown={(e) => e.key === 'Enter' && loadDir(currentPath)}
          class="flex-1 h-8 px-2.5 rounded-xs border bg-surface-lowest font-mono text-xs"
        />
        <button type="button" onclick={() => loadDir(currentPath)} class="px-2.5 h-8 rounded-xs border bg-surface-lowest text-xs">Go</button>
      </div>

      <div class="h-64 overflow-auto rounded-sm border bg-surface-lowest divide-y">
        {#if loading}
          <div class="p-4 text-xs text-fg-muted text-center">Loading...</div>
        {:else if entries.length === 0}
          <div class="p-4 text-xs text-fg-muted text-center">Directory is empty.</div>
        {:else}
          {#each entries as entry}
            {#if mode === 'dir' ? entry.is_dir : true}
              <button
                type="button"
                onclick={() => {
                  if (entry.is_dir) loadDir(entry.path);
                  else if (mode === 'file') {
                    onSelect(entry.path);
                    onClose();
                  }
                }}
                class="w-full px-3 py-2 flex items-center justify-between text-left text-xs hover:bg-surface-low"
              >
                <span class="flex items-center gap-2 font-mono truncate">
                  <Icon name={entry.is_dir ? 'folder' : 'file'} size={14} class={entry.is_dir ? 'text-primary' : 'text-fg-muted'} />
                  <span class="truncate">{entry.name}</span>
                </span>
                <span class="text-[11px] text-fg-muted shrink-0">
                  {entry.is_dir ? 'Open' : 'Select file'}
                </span>
              </button>
            {/if}
          {/each}
        {/if}
      </div>

      <div class="flex items-center justify-between gap-2 pt-1">
        <span class="text-[11px] font-mono text-fg-muted truncate">Current: {currentPath}</span>
        <div class="flex items-center gap-2 shrink-0">
          <button type="button" onclick={onClose} class="px-3 h-8 rounded-sm border text-xs">Cancel</button>
          {#if mode === 'dir'}
            <button
              type="button"
              onclick={() => {
                onSelect(currentPath);
                onClose();
              }}
              class="px-4 h-8 rounded-sm bg-primary-container text-white text-xs font-medium"
            >
              Select This Folder
            </button>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}
