<script lang="ts">
  import { api, pickFile, pickSave } from '../../lib/api';
  import { act, app, ask, toast } from '../../lib/state.svelte';
  import Grid from '../../lib/Grid.svelte';
  import Modal from '../../lib/Modal.svelte';
  import { quoted, type Column, type Ctx, type Grid as Result, type Meta, type TableRef } from './common';

  let { ctx, table }: { ctx: Ctx; table: TableRef } = $props();

  type Filter = { column: string; op: string; value: string };
  const operators = [['contains', 'contains'], ['eq', '='], ['ne', '≠'], ['lt', '<'], ['le', '≤'], ['gt', '>'], ['ge', '≥'], ['starts', 'starts with'], ['null', 'is NULL'], ['notnull', 'is not NULL']];

  let meta = $state<Meta | null>(null);
  let grid = $state<Result | null>(null);
  let offset = $state(0);
  let limit = $state(200);
  let sort = $state('');
  let desc = $state(false);
  let filters = $state<Filter[]>([]);
  let total = $state<number | null>(null);
  let edited = $state<Record<string, string | null>>({});
  let deleted = $state(new Set<number>());
  let adding = $state<Record<string, { value: string; mode: 'default' | 'value' | 'null' }> | null>(null);
  let inserts = $state<Record<string, string | null>[]>([]);
  let loading = $state(false);

  const pending = $derived(Object.keys(edited).length + deleted.size + inserts.length);
  const editable = $derived(!!meta && meta.key.length > 0 && !table.view);
  const where = $derived({ ...ctx, schema: table.schema, name: table.name });
  const usable = () => $state.snapshot(filters).filter((f) => f.column);

  function reset() {
    edited = {};
    deleted = new Set();
    inserts = [];
  }

  async function load() {
    loading = true;
    try {
      meta = await api('table', where);
      grid = await api('rows', { ...where, page: { offset, limit, sort, desc, filters: usable() } });
      reset();
    } catch (e) {
      toast(String(e), true);
    } finally {
      loading = false;
    }
  }
  load();

  async function guard(): Promise<boolean> {
    if (!pending) return true;
    return (await ask({ title: 'Discard unsaved changes?', body: `${pending} change(s) have not been saved.`, confirm: 'Discard', danger: true })) !== null;
  }

  async function reload(move: () => void) {
    if (!(await guard())) return;
    move();
    load();
  }

  function onedit(row: number, column: number, value: string | null) {
    const key = `${row}:${column}`;
    const next = { ...edited };
    if (value === grid!.rows[row][column]) delete next[key];
    else next[key] = value;
    edited = next;
  }

  function ondelete(row: number) {
    const next = new Set(deleted);
    if (!next.delete(row)) next.add(row);
    deleted = next;
  }

  function changes() {
    const g = grid!;
    const keyOf = (row: number) => Object.fromEntries(meta!.key.map((k) => [k, g.rows[row][g.columns.indexOf(k)]]));
    const updates: Record<number, Record<string, string | null>> = {};
    for (const [cell, value] of Object.entries(edited)) {
      const [r, c] = cell.split(':').map(Number);
      if (!deleted.has(r)) (updates[r] ??= {})[g.columns[c]] = value;
    }
    return [
      ...[...deleted].map((r) => ({ op: 'delete', key: keyOf(r) })),
      ...Object.entries(updates).map(([r, values]) => ({ op: 'update', key: keyOf(+r), values })),
      ...$state.snapshot(inserts).map((values) => ({ op: 'insert', values })),
    ];
  }

  async function save() {
    const list = changes();
    let sql: string[] = [];
    if (!(await act('rows', async () => (sql = await api('preview', { ...where, changes: list }))))) return;
    const warning = meta!.transactional ? 'All of it is saved together, or none of it.' : 'This table cannot roll back: if one change fails, earlier ones stay.';
    const ok = await ask({ title: `Save ${list.length} change(s)?`, body: warning, code: sql.join('\n'), confirm: 'Save', danger: deleted.size > 0 });
    if (ok === null) return;
    if (await act('rows', () => api('apply', { ...where, changes: list }), 'Saved')) load();
  }

  function startInsert() {
    adding = Object.fromEntries(meta!.columns.filter((c) => !c.binary).map((c) => [c.name, { value: '', mode: 'default' as const }]));
  }

  function addRow(e: Event) {
    e.preventDefault();
    const row: Record<string, string | null> = {};
    for (const [name, field] of Object.entries(adding!)) {
      if (field.mode === 'value') row[name] = field.value;
      else if (field.mode === 'null') row[name] = null;
    }
    inserts = [...inserts, row];
    adding = null;
  }

  const hint = (c: Column) => (c.extra.includes('auto_increment') || c.extra === 'identity' ? 'automatic' : c.default != null ? `default ${c.default}` : c.nullable ? 'NULL' : 'required');

  async function exportCsv() {
    const path = await pickSave(`${table.name}.csv`, 'csv');
    if (path) await act('csv', () => api('export_csv', { ...ctx, sql: `SELECT * FROM ${quoted(ctx.engine, table)}`, path }), 'Exported');
  }
  async function importCsv() {
    const path = await pickFile(['csv'], 'CSV file');
    if (path && (await act('csv', () => api('import_csv', { ...where, path }), 'Imported'))) load();
  }
  async function countRows() {
    await act('count', async () => (total = await api('count', { ...where, filters: usable() })));
  }
</script>

<div class="tab">
  <div class="row">
    <button onclick={() => (filters = [...filters, { column: meta?.columns[0]?.name ?? '', op: 'contains', value: '' }])}>+ Filter</button>
    {#if filters.length}<button class="primary" onclick={() => reload(() => { offset = 0; total = null; })}>Apply filter</button>{/if}
    <button onclick={() => reload(() => {})} disabled={loading}>Refresh</button>
    <span class="grow"></span>
    {#if editable}<button onclick={startInsert}>+ Row</button>{/if}
    <button onclick={exportCsv}>Export CSV</button>
    {#if !table.view}<button onclick={importCsv}>Import CSV</button>{/if}
    {#if pending}
      <button onclick={reset}>Discard</button>
      <button class="primary" disabled={app.busy.rows} onclick={save}>Review {pending} change{pending > 1 ? 's' : ''}</button>
    {/if}
  </div>

  {#each filters as f, i}
    <div class="row">
      <select bind:value={f.column} aria-label="Column">{#each meta?.columns ?? [] as c}<option value={c.name}>{c.name}</option>{/each}</select>
      <select bind:value={f.op} aria-label="Operator">{#each operators as [op, label]}<option value={op}>{label}</option>{/each}</select>
      {#if f.op !== 'null' && f.op !== 'notnull'}
        <input class="grow" bind:value={f.value} aria-label="Value" onkeydown={(e) => e.key === 'Enter' && reload(() => (offset = 0))} />
      {/if}
      <button class="ghost tiny" aria-label="Remove filter" onclick={() => { filters = filters.filter((_, n) => n !== i); reload(() => (offset = 0)); }}>✕</button>
    </div>
  {/each}

  {#if meta && !editable && !table.view}<p class="warn small">Read only: this table has no primary or unique key, so a row cannot be identified safely.</p>{/if}

  {#if inserts.length}
    <div class="row small">
      {#each inserts as row, i}
        <span class="chip">new row {i + 1}: {Object.keys(row).length} value(s)
          <button class="ghost tiny" aria-label="Remove new row" onclick={() => (inserts = inserts.filter((_, n) => n !== i))}>✕</button></span>
      {/each}
    </div>
  {/if}

  <div class="body">
    {#if grid}
      {#key grid}
        <Grid columns={grid.columns} rows={grid.rows} {editable} {sort} {desc} {edited} {deleted}
          readonly={meta?.columns.filter((c) => c.binary).map((c) => c.name) ?? []}
          onsort={(c) => reload(() => { desc = sort === c ? !desc : false; sort = c; offset = 0; })}
          {onedit} ondelete={editable ? ondelete : undefined} />
      {/key}
    {:else}<p class="muted">Loading…</p>{/if}
  </div>

  <div class="row small">
    <button class="tiny" disabled={offset === 0} onclick={() => reload(() => (offset = Math.max(0, offset - limit)))}>‹ Previous</button>
    <span>Rows {grid?.rows.length ? offset + 1 : 0}–{offset + (grid?.rows.length ?? 0)}{total !== null ? ` of ${total}` : ''}</span>
    <button class="tiny" disabled={(grid?.rows.length ?? 0) < limit} onclick={() => reload(() => (offset += limit))}>Next ›</button>
    <button class="tiny ghost" onclick={countRows}>Count rows</button>
    <span class="grow"></span>
    <label class="row">Per page
      <select value={limit} onchange={(e) => { const n = +e.currentTarget.value; reload(() => { limit = n; offset = 0; }); }}>
        {#each [100, 200, 500, 1000] as n}<option value={n}>{n}</option>{/each}
      </select>
    </label>
    <span class="muted">Double-click a cell to {editable ? 'edit' : 'view'} it.</span>
  </div>
</div>

{#if adding && meta}
  <Modal title="New row in {table.name}" wide onclose={() => (adding = null)}>
    <form class="col" onsubmit={addRow}>
      {#each meta.columns.filter((c) => !c.binary) as c}
        <div class="row">
          <span style="width:220px"><b>{c.name}</b> <small class="muted">{c.kind}</small></span>
          <select bind:value={adding[c.name].mode} aria-label="{c.name} source">
            <option value="default">{hint(c)}</option>
            <option value="value">value</option>
            {#if c.nullable}<option value="null">NULL</option>{/if}
          </select>
          <input class="grow" bind:value={adding[c.name].value} aria-label={c.name} oninput={() => (adding![c.name].mode = 'value')} />
        </div>
      {/each}
      <div class="row" style="justify-content:flex-end">
        <button type="button" onclick={() => (adding = null)}>Cancel</button>
        <button class="primary">Add to changes</button>
      </div>
    </form>
  </Modal>
{/if}

<style>
  .tab { display: flex; flex-direction: column; gap: 8px; height: 100%; min-height: 0; }
  .body { flex: 1; min-height: 0; }
</style>
