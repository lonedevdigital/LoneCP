<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { createAuthenticatedWs } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import '@xterm/xterm/css/xterm.css';

  interface TermTab {
    id: number;
    title: string;
    cwd: string;
    status: 'connecting' | 'connected' | 'closed';
  }

  let tabs = $state<TermTab[]>([]);
  let activeTabId = $state<number>(0);
  let seq = 1;

  let containerEl: HTMLDivElement;
  let instances = new Map<number, { term: any; fit: any; ws: WebSocket; el: HTMLDivElement }>();

  async function spawnTab(cwd = '') {
    const id = seq++;
    const label = cwd ? cwd.split(/[\\/]/).filter(Boolean).pop() || 'shell' : `bash-${id}`;
    tabs = [...tabs, { id, title: label, cwd, status: 'connecting' }];
    activeTabId = id;

    // Lazy-load xterm.js ONLY when Web Terminal is opened
    const [{ Terminal }, { FitAddon }] = await Promise.all([
      import('@xterm/xterm'),
      import('@xterm/addon-fit'),
    ]);

    const el = document.createElement('div');
    el.className = 'w-full h-full';
    containerEl.appendChild(el);

    const term = new Terminal({
      cursorBlink: true,
      fontSize: 13,
      fontFamily: 'JetBrains Mono, ui-monospace, Consolas, monospace',
      theme: {
        background: '#050507',
        foreground: '#f4f4f5',
        cursor: '#c084fc',
        selectionBackground: '#3b0764',
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();

    const ws = await createAuthenticatedWs('/ws/terminal', cwd ? { cwd } : undefined);
    ws.binaryType = 'arraybuffer';

    ws.onopen = () => {
      updateTabStatus(id, 'connected');
      fit.fit();
      ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows }));
    };

    ws.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        term.write(new Uint8Array(ev.data));
      } else {
        term.write(ev.data);
      }
    };

    ws.onclose = () => {
      updateTabStatus(id, 'closed');
      term.write('\r\n\x1b[33m[loneCP] Terminal disconnected.\x1b[0m\r\n');
    };

    term.onData((data: string) => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(data);
      }
    });

    term.onResize(({ cols, rows }: { cols: number; rows: number }) => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'resize', cols, rows }));
      }
    });

    instances.set(id, { term, fit, ws, el });
    switchTab(id);
  }

  function updateTabStatus(id: number, status: TermTab['status']) {
    tabs = tabs.map((t) => (t.id === id ? { ...t, status } : t));
  }

  function switchTab(id: number) {
    activeTabId = id;
    for (const [k, inst] of instances.entries()) {
      inst.el.style.display = k === id ? 'block' : 'none';
      if (k === id) {
        queueMicrotask(() => {
          inst.fit.fit();
          inst.term.focus();
        });
      }
    }
  }

  function closeTab(id: number) {
    const inst = instances.get(id);
    if (inst) {
      inst.ws.close();
      inst.term.dispose();
      inst.el.remove();
      instances.delete(id);
    }
    tabs = tabs.filter((t) => t.id !== id);
    if (activeTabId === id && tabs.length > 0) {
      switchTab(tabs[tabs.length - 1].id);
    }
  }

  function handleResize() {
    const inst = instances.get(activeTabId);
    inst?.fit.fit();
  }

  onMount(() => {
    window.addEventListener('resize', handleResize);
    const initial = app.terminalInitialCwd || '';
    app.terminalInitialCwd = null;
    spawnTab(initial);
  });

  onDestroy(() => {
    window.removeEventListener('resize', handleResize);
    for (const inst of instances.values()) {
      inst.ws.close();
      inst.term.dispose();
    }
    instances.clear();
  });
</script>

<div class="space-y-3 h-full flex flex-col">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-xl font-semibold tracking-tight">Web Terminal (Interactive PTY)</h2>
      <p class="text-xs text-fg-muted mt-0.5">Origin &amp; single-use ticket protected bash shell with automatic zombie cleanup</p>
    </div>
    <button
      type="button"
      onclick={() => spawnTab('')}
      class="inline-flex items-center gap-1.5 px-3 h-8 rounded-sm bg-primary-container text-white text-xs font-medium"
    >
      <Icon name="plus" size={14} /> New Tab
    </button>
  </div>

  <!-- Terminal Tab Strip -->
  <div class="flex items-center gap-1.5 overflow-x-auto border-b pb-2">
    {#each tabs as t}
      <div class="inline-flex items-center gap-2 px-3 py-1.5 rounded-sm border text-xs {activeTabId === t.id ? 'bg-surface-high border-primary text-fg' : 'bg-surface-lowest text-fg-muted'}">
        <span class="w-1.5 h-1.5 rounded-full {t.status === 'connected' ? 'bg-success' : t.status === 'connecting' ? 'bg-warning' : 'bg-danger'}"></span>
        <button type="button" onclick={() => switchTab(t.id)} class="font-mono">{t.title}</button>
        {#if tabs.length > 1}
          <button type="button" onclick={() => closeTab(t.id)} class="hover:text-danger-fg">×</button>
        {/if}
      </div>
    {/each}
  </div>

  <!-- xterm.js Container -->
  <div bind:this={containerEl} class="w-full h-[520px] rounded border bg-[#050507] p-2 overflow-hidden"></div>
</div>
