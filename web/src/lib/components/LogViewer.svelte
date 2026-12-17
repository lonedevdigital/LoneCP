<script lang="ts">
  import { app } from '../stores/app.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    lines: string[];
    emptyText?: string;
    heightClass?: string;
    filename?: string;
    searchQuery?: string;
    levelFilter?: 'all' | 'error' | 'warn';
  }

  let {
    lines,
    emptyText = 'No log output yet.',
    heightClass = 'h-72',
    filename = 'lonecp.log',
    searchQuery = '',
    levelFilter = 'all',
  }: Props = $props();

  let autoScroll = $state(true);
  let showLineNums = $state(true);
  let scrollEl: HTMLDivElement | undefined = $state();

  type LineLevel = 'err' | 'warn' | 'stage' | 'ok' | 'info';

  function classify(line: string): LineLevel {
    const low = line.toLowerCase();
    const { body } = splitTimestamp(line);
    const bodyLow = body.toLowerCase();
    if (
      line.includes('[ERR]') ||
      /^e:\s/.test(bodyLow) ||
      /\b(error|err!|failed|fatal|emerg|crit|panic|exception|traceback|syntaxerror|enoent|eacces|permission denied)\b/.test(low) ||
      /" 5\d\d /.test(line)
    ) {
      return 'err';
    }
    if (line.includes('[WARN]') || /\b(warn|warning)\b/.test(low) || /" 4\d\d /.test(line)) {
      return 'warn';
    }
    if (line.includes('[STAGE')) return 'stage';
    if (/\b(succeeded|completed cleanly|active|started|reloaded cleanly)\b/.test(low)) return 'ok';
    return 'info';
  }

  function splitTimestamp(line: string): { ts: string; body: string } {
    const m = line.match(/^(\[\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}[^\]]*\])\s*(.*)$/);
    if (m) return { ts: m[1], body: m[2] };
    return { ts: '', body: line };
  }

  let filtered = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    return lines
      .map((raw, idx) => ({ raw, idx: idx + 1, level: classify(raw), ...splitTimestamp(raw) }))
      .filter((item) => {
        if (levelFilter === 'error' && item.level !== 'err') return false;
        if (levelFilter === 'warn' && item.level !== 'warn' && item.level !== 'err') return false;
        if (q && !item.raw.toLowerCase().includes(q)) return false;
        return true;
      });
  });

  $effect(() => {
    if (autoScroll && scrollEl && filtered.length > 0) {
      queueMicrotask(() => {
        if (scrollEl) scrollEl.scrollTop = scrollEl.scrollHeight;
      });
    }
  });

  async function copyAll() {
    try {
      await navigator.clipboard.writeText(filtered.map((l) => l.raw).join('\n'));
      app.notify(`Copied ${filtered.length} log lines`, 'success');
    } catch {
      app.notify('Clipboard copy failed', 'error');
    }
  }

  function downloadLog() {
    const blob = new Blob([filtered.map((l) => l.raw).join('\n')], { type: 'text/plain' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    a.click();
    URL.revokeObjectURL(url);
  }
</script>

<div class="rounded-sm border bg-[#050507] text-[#e4e4e7] overflow-hidden flex flex-col">
  <div class="flex flex-wrap items-center justify-between gap-2 px-3 py-1.5 border-b border-[#27272A] bg-[#0B0B0E] text-[11px]">
    <span class="font-mono text-[#a1a1aa] tabular-nums">
      {filtered.length} lines {lines.length !== filtered.length ? `(filtered from ${lines.length})` : ''}
    </span>
    <div class="flex items-center gap-1.5">
      <button
        type="button"
        onclick={() => (showLineNums = !showLineNums)}
        class="px-2 py-0.5 rounded-xs border border-[#27272A] {showLineNums ? 'bg-[#18181D] text-white' : 'text-[#a1a1aa]'}"
      >
        #
      </button>
      <button
        type="button"
        onclick={() => (autoScroll = !autoScroll)}
        class="px-2 py-0.5 rounded-xs border border-[#27272A] {autoScroll ? 'bg-[#7E22CE] text-white border-[#7E22CE]' : 'text-[#a1a1aa]'}"
      >
        Auto-scroll
      </button>
      <button
        type="button"
        onclick={copyAll}
        class="px-2 py-0.5 rounded-xs border border-[#27272A] text-[#e4e4e7] hover:bg-[#18181D]"
      >
        Copy
      </button>
      <button
        type="button"
        onclick={downloadLog}
        class="inline-flex items-center gap-1 px-2 py-0.5 rounded-xs border border-[#27272A] text-[#e4e4e7] hover:bg-[#18181D]"
      >
        <Icon name="download" size={12} /> .log
      </button>
    </div>
  </div>

  <div bind:this={scrollEl} class="{heightClass} overflow-auto p-2.5 font-mono text-[11.5px] leading-5 space-y-0.5">
    {#if filtered.length === 0}
      <div class="text-[#71717a] py-6 text-center">{emptyText}</div>
    {:else}
      {#each filtered as row}
        <div
          class="flex items-start gap-2 px-1.5 rounded-xs {row.level === 'err'
            ? 'bg-[#450A0A]/45 text-[#FCA5A5]'
            : row.level === 'warn'
              ? 'bg-[#451A03]/45 text-[#FDE68A]'
              : row.level === 'stage'
                ? 'bg-[#3B0764]/45 text-[#E9D5FF] font-medium'
                : row.level === 'ok'
                  ? 'text-[#86EFAC]'
                  : 'text-[#e4e4e7]'}"
        >
          {#if showLineNums}
            <span class="select-none text-[#52525b] w-8 text-right shrink-0 tabular-nums">{row.idx}</span>
          {/if}
          {#if row.ts}
            <span class="text-[#71717a] shrink-0 tabular-nums">{row.ts}</span>
          {/if}
          <span class="whitespace-pre-wrap break-all flex-1">{row.body}</span>
        </div>
      {/each}
    {/if}
  </div>
</div>
