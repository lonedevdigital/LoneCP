<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatBytes } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import CodeEditor from '../lib/components/CodeEditor.svelte';

  interface FileEntry {
    name: string;
    path: string;
    is_dir: boolean;
    size: number;
    mode: string;
    owner: string;
    modified: string;
  }

  interface QuickJump {
    id: string;
    name: string;
    category: string;
    path: string;
    sub_paths: { label: string; path: string }[];
  }

  let currentPath = $state('');
  let entries = $state<FileEntry[]>([]);
  let projects = $state<QuickJump[]>([]);
  let search = $state('');

  let editPath = $state<string | null>(null);
  let editContent = $state('');
  let newNameModal = $state<'file' | 'folder' | null>(null);
  let newItemName = $state('');
  let renameTarget = $state<FileEntry | null>(null);
  let renameValue = $state('');
  let chmodTarget = $state<FileEntry | null>(null);
  let chmodValue = $state('0755');
  let fileInput: HTMLInputElement;

  async function loadDir(path = currentPath) {
    try {
      const q = new URLSearchParams();
      if (path) q.set('path', path);
      if (search.trim()) q.set('search', search.trim());
      const res = await api<{ path: string; entries: FileEntry[] }>(`/files/list?${q.toString()}`);
      currentPath = res.path;
      entries = res.entries;
    } catch (err: any) {
      app.notify(err?.message || 'Cannot open directory', 'error');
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

  async function openFile(entry: FileEntry) {
    if (entry.is_dir) {
      loadDir(entry.path);
      return;
    }
    try {
      const res = await api<{ content: string }>(`/files/read?path=${encodeURIComponent(entry.path)}`);
      editPath = entry.path;
      editContent = res.content;
    } catch (err: any) {
      app.notify(err?.message || 'Cannot open file', 'error');
    }
  }

  async function saveEditedFile() {
    if (!editPath) return;
    try {
      await api('/files/write', {
        method: 'PUT',
        body: JSON.stringify({ path: editPath, content: editContent }),
      });
      app.notify('File saved', 'success');
      editPath = null;
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to save file', 'error');
    }
  }

  async function createNewItem(e: SubmitEvent) {
    e.preventDefault();
    const sep = currentPath.includes('\\') ? '\\' : '/';
    const target = `${currentPath}${currentPath.endsWith(sep) ? '' : sep}${newItemName.trim()}`;
    try {
      if (newNameModal === 'folder') {
        await api('/files/mkdir', { method: 'POST', body: JSON.stringify({ path: target }) });
      } else {
        await api('/files/write', { method: 'PUT', body: JSON.stringify({ path: target, content: '' }) });
      }
      newNameModal = null;
      newItemName = '';
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Create failed', 'error');
    }
  }

  async function submitRename(e: SubmitEvent) {
    e.preventDefault();
    if (!renameTarget || !renameValue.trim()) return;
    const sep = currentPath.includes('\\') ? '\\' : '/';
    const to = `${currentPath}${currentPath.endsWith(sep) ? '' : sep}${renameValue.trim()}`;
    try {
      await api('/files/rename', { method: 'POST', body: JSON.stringify({ from: renameTarget.path, to }) });
      app.notify('Renamed', 'success');
      renameTarget = null;
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Rename failed', 'error');
    }
  }

  async function submitChmod(e: SubmitEvent) {
    e.preventDefault();
    if (!chmodTarget) return;
    try {
      await api('/files/chmod', { method: 'POST', body: JSON.stringify({ path: chmodTarget.path, mode: chmodValue }) });
      app.notify(`Permissions updated to ${chmodValue}`, 'success');
      chmodTarget = null;
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'chmod failed', 'error');
    }
  }

  async function compressEntry(entry: FileEntry) {
    const sep = currentPath.includes('\\') ? '\\' : '/';
    const dest = `${currentPath}${currentPath.endsWith(sep) ? '' : sep}${entry.name}.zip`;
    try {
      await api('/files/compress', { method: 'POST', body: JSON.stringify({ sources: [entry.path], dest_zip: dest }) });
      app.notify(`Created ${entry.name}.zip`, 'success');
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Compress failed', 'error');
    }
  }

  async function deleteItem(entry: FileEntry) {
    if (!confirm(`Delete '${entry.name}'?`)) return;
    await api(`/files/delete?path=${encodeURIComponent(entry.path)}`, { method: 'DELETE' });
    await loadDir();
  }

  async function extractZip(entry: FileEntry) {
    try {
      const res = await api<{ extracted_files: number }>('/files/extract', {
        method: 'POST',
        body: JSON.stringify({ archive: entry.path, dest: currentPath }),
      });
      app.notify(`Extracted ${res.extracted_files} files`, 'success');
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Extract failed', 'error');
    }
  }

  async function handleUpload(e: Event) {
    const files = (e.currentTarget as HTMLInputElement).files;
    if (!files?.length) return;
    const fd = new FormData();
    for (const f of files) fd.append('file', f);
    try {
      await api(`/files/upload?path=${encodeURIComponent(currentPath)}`, { method: 'POST', body: fd });
      app.notify(`Uploaded ${files.length} file(s)`, 'success');
      await loadDir();
    } catch (err: any) {
      app.notify(err?.message || 'Upload failed', 'error');
    }
  }

  onMount(() => {
    const target = app.fileManagerTargetPath || '';
    app.fileManagerTargetPath = null;
    loadProjects();
    loadDir(target);
  });
</script>

<div class="space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">File Manager &amp; Code Editor</h2>
      <p class="text-xs text-fg-muted mt-0.5">Browse server directories, jump directly to any deployed project folder, and edit configs safely</p>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <button type="button" onclick={() => app.openTerminalAt(currentPath)} class="inline-flex items-center gap-1.5 px-2.5 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">
        <Icon name="terminal" size={14} /> Open in Terminal
      </button>
      <button type="button" onclick={() => (newNameModal = 'file')} class="px-2.5 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">+ File</button>
      <button type="button" onclick={() => (newNameModal = 'folder')} class="px-2.5 h-8 rounded-sm border bg-surface-low hover:bg-surface-high text-xs font-medium">+ Folder</button>
      <button type="button" onclick={() => fileInput.click()} class="inline-flex items-center gap-1 px-3 h-8 rounded-sm bg-primary-container text-white text-xs font-medium">
        <Icon name="upload" size={14} /> Upload
      </button>
      <input bind:this={fileInput} type="file" multiple class="hidden" onchange={handleUpload} />
    </div>
  </div>

  <div class="grid grid-cols-1 lg:grid-cols-12 gap-4">
    <aside class="lg:col-span-3 rounded border bg-surface-lowest p-3 space-y-2.5 h-fit">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold">Project Folders</span>
        <button type="button" onclick={loadProjects} class="text-[11px] text-primary hover:underline">Refresh</button>
      </div>
      <div class="space-y-2 max-h-[480px] overflow-auto">
        {#each projects as p}
          <div class="rounded-xs border bg-surface-low p-2 space-y-1">
            <button type="button" onclick={() => loadDir(p.path)} class="w-full text-left flex items-center justify-between gap-1 text-xs font-medium hover:text-primary">
              <span class="truncate">{p.name}</span>
              <span class="text-[10px] px-1.5 py-0.5 rounded-xs bg-surface-high text-fg-muted shrink-0">{p.category}</span>
            </button>
            {#if p.sub_paths.length > 0}
              <div class="pl-2 space-y-0.5 border-l">
                {#each p.sub_paths as sub}
                  <button type="button" onclick={() => loadDir(sub.path)} class="block w-full text-left text-[11px] font-mono text-fg-muted hover:text-fg truncate">
                    ↳ {sub.label}
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    </aside>

    <div class="lg:col-span-9 space-y-3">
      <div class="flex flex-wrap items-center gap-2 rounded border bg-surface-lowest p-2.5">
        <button type="button" onclick={goParent} class="px-2 h-8 rounded-xs border bg-surface-low hover:bg-surface-high text-xs font-mono">..</button>
        <input
          bind:value={currentPath}
          onkeydown={(e) => e.key === 'Enter' && loadDir(currentPath)}
          class="flex-1 min-w-[200px] h-8 px-2.5 rounded-xs border bg-surface-low font-mono text-xs"
        />
        <input
          bind:value={search}
          oninput={() => loadDir(currentPath)}
          placeholder="Search files..."
          class="w-44 h-8 px-2.5 rounded-xs border bg-surface-low text-xs"
        />
      </div>

      <div class="rounded border bg-surface-lowest overflow-x-auto">
        <table class="w-full text-left text-xs">
          <thead class="bg-surface-low border-b text-fg-muted">
            <tr>
              <th class="px-3 py-2 font-medium">Name</th>
              <th class="px-3 py-2 font-medium">Size</th>
              <th class="px-3 py-2 font-medium">Mode</th>
              <th class="px-3 py-2 font-medium">Modified</th>
              <th class="px-3 py-2 font-medium text-right">Actions</th>
            </tr>
          </thead>
          <tbody class="divide-y">
            {#if entries.length === 0}
              <tr><td colspan="5" class="px-4 py-8 text-center text-fg-muted">Empty directory.</td></tr>
            {/if}
            {#each entries as entry}
              <tr class="hover:bg-surface-low/60">
                <td class="px-3 py-2">
                  <button type="button" onclick={() => openFile(entry)} class="flex items-center gap-2 font-mono hover:text-primary text-left">
                    <Icon name={entry.is_dir ? 'folder' : 'file'} size={15} class={entry.is_dir ? 'text-primary' : 'text-fg-muted'} />
                    <span>{entry.name}</span>
                  </button>
                </td>
                <td class="px-3 py-2 font-mono tabular-nums text-fg-muted">{entry.is_dir ? '-' : formatBytes(entry.size)}</td>
                <td class="px-3 py-2 font-mono text-fg-muted">
                  <button type="button" onclick={() => { chmodTarget = entry; chmodValue = entry.mode; }} class="hover:text-primary underline-offset-2 hover:underline">
                    {entry.mode}
                  </button>
                </td>
                <td class="px-3 py-2 font-mono text-fg-muted">{entry.modified}</td>
                <td class="px-3 py-2 text-right whitespace-nowrap space-x-1">
                  {#if entry.name.endsWith('.zip') || entry.name.endsWith('.tar.gz') || entry.name.endsWith('.tgz')}
                    <button type="button" onclick={() => extractZip(entry)} class="px-2 py-0.5 rounded-xs border text-[11px]">Extract</button>
                  {:else}
                    <button type="button" onclick={() => compressEntry(entry)} class="px-2 py-0.5 rounded-xs border text-[11px]">Zip</button>
                  {/if}
                  <button type="button" onclick={() => { renameTarget = entry; renameValue = entry.name; }} class="px-2 py-0.5 rounded-xs border text-[11px]">Rename</button>
                  <a href={`/api/v1/files/download?path=${encodeURIComponent(entry.path)}`} class="px-2 py-0.5 rounded-xs border inline-block text-[11px]">Download</a>
                  <button type="button" onclick={() => deleteItem(entry)} class="px-2 py-0.5 rounded-xs border text-danger-fg text-[11px]">Delete</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </div>
  </div>
</div>

{#if editPath}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <div class="w-full max-w-4xl rounded border bg-surface-low p-5 space-y-3">
      <div class="flex items-center justify-between">
        <span class="font-mono text-xs truncate">{editPath}</span>
        <button type="button" onclick={() => (editPath = null)} class="text-fg-muted hover:text-fg"><Icon name="close" size={18} /></button>
      </div>
      <CodeEditor bind:value={editContent} onSave={saveEditedFile} heightClass="h-[460px]" />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (editPath = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="button" onclick={saveEditedFile} class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save File (Ctrl+S)</button>
      </div>
    </div>
  </div>
{/if}

{#if newNameModal}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={createNewItem} class="w-full max-w-sm rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Create New {newNameModal === 'folder' ? 'Folder' : 'File'}</h3>
      <input bind:value={newItemName} required placeholder={newNameModal === 'folder' ? 'my-folder' : '.env'} class="w-full h-9 px-3 rounded-sm border bg-surface-lowest font-mono text-sm" />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (newNameModal = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Create</button>
      </div>
    </form>
  </div>
{/if}

{#if renameTarget}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={submitRename} class="w-full max-w-sm rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Rename Entry</h3>
      <input bind:value={renameValue} required class="w-full h-9 px-3 rounded-sm border bg-surface-lowest font-mono text-sm" />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (renameTarget = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Rename</button>
      </div>
    </form>
  </div>
{/if}

{#if chmodTarget}
  <div class="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4">
    <form onsubmit={submitChmod} class="w-full max-w-sm rounded border bg-surface-low p-5 space-y-3">
      <h3 class="text-base font-semibold">Permissions (chmod) — {chmodTarget.name}</h3>
      <input bind:value={chmodValue} required placeholder="0755" class="w-full h-9 px-3 rounded-sm border bg-surface-lowest font-mono text-sm" />
      <div class="flex justify-end gap-2">
        <button type="button" onclick={() => (chmodTarget = null)} class="px-3 h-9 rounded-sm border text-xs">Cancel</button>
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Apply Mode</button>
      </div>
    </form>
  </div>
{/if}
