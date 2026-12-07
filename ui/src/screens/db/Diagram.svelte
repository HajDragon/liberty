<script lang="ts">
  import { api } from '../../lib/api';
  import { toast } from '../../lib/state.svelte';
  import type { Ctx, Meta, TableRef } from './common';

  let { ctx, tables, onopen }: { ctx: Ctx; tables: TableRef[]; onopen: (t: TableRef) => void } = $props();

  const WIDTH = 230;
  const ROW = 20;
  const HEAD = 30;
  const GAP = 70;

  type Box = { table: TableRef; meta: Meta; x: number; y: number; height: number };
  let boxes = $state<Box[]>([]);
  let loading = $state(true);
  let zoom = $state(1);

  async function load() {
    try {
      const real = tables.filter((t) => !t.view).slice(0, 60);
      const metas: Meta[] = [];
      for (const t of real) metas.push(await api('table', { ...ctx, schema: t.schema, name: t.name }));
      // Tables with relations first, so linked ones sit near each other.
      const order = real.map((t, i) => ({ table: t, meta: metas[i] })).sort((a, b) => b.meta.foreign_keys.length - a.meta.foreign_keys.length);
      const columns = Math.max(1, Math.ceil(Math.sqrt(order.length)));
      const bottoms = Array(columns).fill(20);
      boxes = order.map((o) => {
        const height = HEAD + o.meta.columns.length * ROW + 8;
        const column = bottoms.indexOf(Math.min(...bottoms));
        const box = { ...o, x: 20 + column * (WIDTH + GAP), y: bottoms[column], height };
        bottoms[column] += height + 30;
        return box;
      });
    } catch (e) {
      toast(String(e), true);
    } finally {
      loading = false;
    }
  }
  load();

  const width = $derived(Math.max(300, ...boxes.map((b) => b.x + WIDTH + 40)));
  const height = $derived(Math.max(200, ...boxes.map((b) => b.y + b.height + 20)));

  const links = $derived(
    boxes.flatMap((from) =>
      from.meta.foreign_keys.flatMap((fk) => {
        const to = boxes.find((b) => b.table.name === fk.ref_table && b.table.schema === fk.ref_schema);
        if (!to) return [];
        const row = (b: Box, name: string) => b.y + HEAD + b.meta.columns.findIndex((c) => c.name === name) * ROW + ROW / 2;
        const right = to.x >= from.x;
        const x1 = right ? from.x + WIDTH : from.x;
        const x2 = right && to.x !== from.x ? to.x : to.x + WIDTH;
        const bend1 = right ? 40 : -40;
        const bend2 = right && to.x !== from.x ? -40 : 40;
        const y1 = row(from, fk.columns[0]);
        const y2 = row(to, fk.ref_columns[0]);
        return [{ d: `M${x1} ${y1} C${x1 + bend1} ${y1} ${x2 + bend2} ${y2} ${x2} ${y2}`, x2, y2, title: fk.name }];
      }),
    ),
  );
</script>

<div class="wrap">
  <div class="row small">
    <span class="muted">{loading ? 'Reading tables…' : `${boxes.length} tables, ${links.length} relations`}</span>
    <span class="grow"></span>
    <label class="row">Zoom <input type="range" min="0.4" max="1.4" step="0.1" bind:value={zoom} /></label>
  </div>
  <div class="canvas">
    <svg width={width * zoom} height={height * zoom} viewBox="0 0 {width} {height}" role="img" aria-label="Table relations">
      {#each links as l}
        <path d={l.d} class="link"><title>{l.title}</title></path>
        <circle cx={l.x2} cy={l.y2} r="4" class="end" />
      {/each}
      {#each boxes as b}
        <g transform="translate({b.x} {b.y})">
          <rect width={WIDTH} height={b.height} rx="12" class="box" />
          <a href="#open" onclick={(e) => { e.preventDefault(); onopen(b.table); }}>
            <text x="12" y="20" class="title">{b.table.name}</text>
          </a>
          <line x1="0" x2={WIDTH} y1={HEAD - 2} y2={HEAD - 2} class="rule" />
          {#each b.meta.columns as c, i}
            <text x="12" y={HEAD + i * ROW + 14} class:key={b.meta.key.includes(c.name)}>{c.name}</text>
            <text x={WIDTH - 10} y={HEAD + i * ROW + 14} class="type">{c.kind.length > 16 ? c.kind.slice(0, 15) + '…' : c.kind}</text>
          {/each}
        </g>
      {/each}
    </svg>
  </div>
</div>

<style>
  .wrap { display: flex; flex-direction: column; gap: 8px; height: 100%; min-height: 0; }
  .canvas { flex: 1; min-height: 0; overflow: auto; background: var(--field); border: 1px solid var(--stroke); border-radius: var(--radius-s); }
  .box { fill: var(--glass-strong); stroke: var(--stroke); }
  .rule { stroke: var(--stroke); }
  text { fill: var(--text); font: 12px var(--mono); }
  .title { font: 700 14px var(--serif); fill: var(--accent); cursor: pointer; }
  .key { font-weight: 700; }
  .type { fill: var(--muted); text-anchor: end; }
  .link { fill: none; stroke: var(--accent); stroke-width: 1.5; opacity: 0.7; }
  .end { fill: var(--accent); }
</style>
