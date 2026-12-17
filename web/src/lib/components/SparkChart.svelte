<script lang="ts">
  interface Props {
    data: number[];
    max?: number;
    color?: string;
    height?: number;
  }
  let { data, max = 100, color = 'var(--primary)', height = 44 }: Props = $props();

  let points = $derived.by(() => {
    const arr = data.length > 1 ? data : [0, ...(data.length ? data : [0])];
    const peak = Math.max(max, ...arr, 1);
    const w = 200;
    const h = height;
    return arr
      .map((val, idx) => {
        const x = (idx / (arr.length - 1)) * w;
        const y = h - Math.min(1, Math.max(0, val / peak)) * (h - 6) - 3;
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(' ');
  });

  let areaPoints = $derived(`0,${height} ${points} 200,${height}`);
</script>

<svg viewBox="0 0 200 {height}" preserveAspectRatio="none" class="w-full" style="height:{height}px">
  <polygon points={areaPoints} fill={color} fill-opacity="0.14" />
  <polyline points={points} fill="none" stroke={color} stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" />
</svg>
