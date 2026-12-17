<script lang="ts">
  interface Props {
    value: string;
    readonly?: boolean;
    onSave?: () => void;
    heightClass?: string;
  }
  let { value = $bindable(''), readonly = false, onSave, heightClass = 'h-[420px]' }: Props = $props();

  let lineCount = $derived(Math.max(1, value.split('\n').length));

  function handleKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      onSave?.();
      return;
    }
    if (e.key === 'Tab' && !readonly) {
      e.preventDefault();
      const el = e.currentTarget as HTMLTextAreaElement;
      const start = el.selectionStart;
      const end = el.selectionEnd;
      value = value.slice(0, start) + '  ' + value.slice(end);
      queueMicrotask(() => {
        el.selectionStart = el.selectionEnd = start + 2;
      });
    }
  }
</script>

<div class="flex border rounded bg-surface-lowest font-mono text-[12px] leading-5 overflow-hidden {heightClass}">
  <div class="select-none py-2.5 px-2.5 text-right text-fg-muted bg-surface-low border-r overflow-hidden min-w-[44px]">
    {#each Array(lineCount) as _, i}
      <div>{i + 1}</div>
    {/each}
  </div>
  <textarea
    bind:value
    {readonly}
    onkeydown={handleKeydown}
    spellcheck="false"
    class="flex-1 w-full h-full p-2.5 bg-transparent text-fg resize-none focus:outline-none overflow-auto whitespace-pre"
  ></textarea>
</div>
