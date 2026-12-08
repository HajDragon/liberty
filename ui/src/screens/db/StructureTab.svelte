<script lang="ts">
  import { api } from '../../lib/api';
  import { ask, toast } from '../../lib/state.svelte';
  import Modal from '../../lib/Modal.svelte';
  import Code from '../../lib/Code.svelte';
  import ColumnFields, { type Def } from './ColumnFields.svelte';
  import { change, type Column, type Ctx, type Meta, type TableRef } from './common';

  let { ctx, table, tables, ondone }: { ctx: Ctx; table: TableRef; tables: TableRef[]; ondone: (next?: TableRef | null) => void } = $props();

  let meta = $state<Meta | null>(null);
  let definition = $state('');
  let column = $state<{ from: Def | null; def: Def } | null>(null);
  let index = $state<{ name: string; columns: string[]; unique: boolean } | null>(null);
  let key = $state<{ name: string; column: string; target: number; refColumn: string; onDelete: string; onUpdate: string } | null>(null);
  let targetColumns = $state<string[]>([]);

  const at = $derived({ schema: table.schema, name: table.name });
  const rules = ['NO ACTION', 'RESTRICT', 'CASCADE', 'SET NULL'];

  async function load() {
    try {
      meta = await api('table', { ...ctx, ...at });
      definition = await api('definition', { ...ctx, ...at });
    } catch (e) {
      toast(String(e), true);
    }
  }
  load();

  async function run(request: Record<string, unknown>, title: string, type?: string) {
    const done = await change(ctx, request, title, type);
    if (done) load();
    return done;
  }

  const toDef = (c: Column): Def => ({
    name: c.name, kind: c.kind, nullable: c.nullable, default: c.default ?? '',
    auto: c.extra.includes('auto_increment') || c.extra === 'identity', primary: false,
    comment: c.comment, collation: c.collation, extra: c.extra,
  });

  // MariaDB reports defaults as SQL; MySQL reports the bare text, which needs quoting.
  function editColumn(c: Column) {
    const def = toDef(c);
    if (ctx.engine === 'mysql' && c.default != null && !/^(-?\d+(\.\d+)?|CURRENT_TIMESTAMP.*|NULL|b'[01]+')$/i.test(c.default)) {
      def.default = `'${c.default.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`;
    }
    column = { from: { ...def }, def };
  }

  async function saveColumn(e: Event) {
    e.preventDefault();
    const c = $state.snapshot(column!);
    const request = c.from
      ? { action: 'change_column', ...at, from: c.from, column: c.def }
      : { action: 'add_column', ...at, column: c.def };
    if (await run(request, c.from ? `Change ${c.from.name}` : 'Add column')) column = null;
  }

  async function saveIndex(e: Event) {
    e.preventDefault();
    const i = $state.snapshot(index!);
    if (await run({ action: 'add_index', ...at, index: i.name, columns: i.columns, unique: i.unique }, 'Add index')) index = null;
  }

  async function pickTarget() {
    const t = tables[key!.target];
    const m = await api<Meta>('table', { ...ctx, schema: t.schema, name: t.name });
    targetColumns = m.columns.map((c) => c.name);
    key!.refColumn = m.key[0] ?? targetColumns[0];
  }

  async function saveKey(e: Event) {
    e.preventDefault();
    const k = $state.snapshot(key!);
    const t = tables[k.target];
    const request = {
      action: 'add_foreign_key', ...at, constraint: k.name, columns: [k.column],
      ref_schema: t.schema, ref_table: t.name, ref_columns: [k.refColumn], on_delete: k.onDelete, on_update: k.onUpdate,
    };
    if (await run(request, 'Add foreign key')) key = null;
  }

  async function rename() {
    const to = await ask({ title: 'Rename table', body: table.name, confirm: 'Next', input: { label: 'New name', value: table.name } });
    if (to === null || to === table.name) return;
    if (await change(ctx, { action: 'rename_table', ...at, to }, 'Rename table')) ondone({ ...table, name: to });
  }
  async function truncate() {
    if (await change(ctx, { action: 'truncate_table', ...at }, `Delete every row in ${table.name}?`, table.name)) ondone();
  }
  async function drop() {
    if (await change(ctx, { action: 'drop_table', ...at, view: table.view }, `Drop ${table.name}?`, table.name)) ondone(null);
  }
</script>

<div class="col scroll">
  <div class="row">
    {#if !table.view}
      <button onclick={rename}>Rename</button>
      <button class="danger" onclick={truncate}>Empty table…</button>
    {/if}
    <button class="danger" onclick={drop}>Drop {table.view ? 'view' : 'table'}…</button>
  </div>

  {#if meta}
    <section>
      <div class="row between"><h2>Columns</h2>
        {#if !table.view}<button class="tiny" onclick={() => (column = { from: null, def: { name: '', kind: '', nullable: true, default: '', auto: false, primary: false } })}>+ Column</button>{/if}
      </div>
      <table class="plain">
        <thead><tr><th>Name</th><th>Type</th><th>NULL</th><th>Default</th><th>Extra</th><th></th></tr></thead>
        <tbody>
          {#each meta.columns as c}
            <tr>
              <td><b>{c.name}</b> {#if meta.key.includes(c.name)}<span class="chip">key</span>{/if}</td>
              <td class="mono">{c.kind}</td>
              <td>{c.nullable ? 'yes' : 'no'}</td>
              <td class="mono muted">{c.default ?? '—'}</td>
              <td class="small muted">{c.extra} {c.comment}</td>
              <td>
                {#if !table.view}
                  <div class="row" style="justify-content:flex-end">
                    <button class="tiny" onclick={() => editColumn(c)}>Edit</button>
                    <button class="tiny danger" onclick={() => run({ action: 'drop_column', ...at, column: c.name }, `Drop column ${c.name}?`, c.name)}>Drop</button>
                  </div>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </section>

    {#if !table.view}
      <section>
        <div class="row between"><h2>Indexes</h2><button class="tiny" onclick={() => (index = { name: '', columns: [], unique: false })}>+ Index</button></div>
        <table class="plain">
          <tbody>
            {#each meta.indexes as i}
              <tr>
                <td><b>{i.name}</b></td><td class="mono">{i.columns.join(', ')}</td>
                <td>{i.primary ? 'primary' : i.unique ? 'unique' : ''}</td>
                <td style="text-align:right"><button class="tiny danger" onclick={() => run({ action: 'drop_index', ...at, index: i.name, primary: i.primary }, `Drop index ${i.name}?`, i.name)}>Drop</button></td>
              </tr>
            {:else}<tr><td class="muted">No indexes.</td></tr>{/each}
          </tbody>
        </table>
      </section>

      <section>
        <div class="row between"><h2>Foreign keys</h2>
          <button class="tiny" onclick={() => { key = { name: `fk_${table.name}_`, column: meta!.columns[0].name, target: 0, refColumn: '', onDelete: 'NO ACTION', onUpdate: 'NO ACTION' }; pickTarget(); }}>+ Foreign key</button>
        </div>
        <table class="plain">
          <tbody>
            {#each meta.foreign_keys as f}
              <tr>
                <td><b>{f.name}</b></td>
                <td class="mono">{f.columns.join(', ')} → {f.ref_table}({f.ref_columns.join(', ')})</td>
                <td class="small muted">on delete {f.on_delete}, on update {f.on_update}</td>
                <td style="text-align:right"><button class="tiny danger" onclick={() => run({ action: 'drop_foreign_key', ...at, constraint: f.name }, `Drop ${f.name}?`, f.name)}>Drop</button></td>
              </tr>
            {:else}<tr><td class="muted">No foreign keys.</td></tr>{/each}
          </tbody>
        </table>
      </section>
    {/if}

    <section class="col">
      <h2>Definition</h2>
      <div style="height:260px">{#key definition}<Code value={definition} readonly language={ctx.engine === 'postgres' ? 'postgres' : 'mysql'} label="Table definition" />{/key}</div>
    </section>
  {:else}<p class="muted">Loading…</p>{/if}
</div>

{#if column}
  <Modal title={column.from ? `Change ${column.from.name}` : 'Add column'} wide onclose={() => (column = null)}>
    <form class="col" onsubmit={saveColumn}>
      <ColumnFields bind:column={column.def} engine={ctx.engine} keys={!column.from} />
      <p class="muted small">The default is written as SQL: 0, 'text' or CURRENT_TIMESTAMP.{#if column.from && ctx.engine !== 'postgres'} Changing a column rewrites its definition; its comment and ON UPDATE rule are kept.{/if}</p>
      <div class="row" style="justify-content:flex-end"><button class="primary">Show SQL</button></div>
    </form>
  </Modal>
{/if}

{#if index && meta}
  <Modal title="Add index" onclose={() => (index = null)}>
    <form class="col" onsubmit={saveIndex}>
      <input bind:value={index.name} placeholder="index name" aria-label="Index name" required />
      {#each meta.columns as c}
        <label class="row"><input type="checkbox" value={c.name} bind:group={index.columns} /> {c.name}</label>
      {/each}
      <label class="row"><input type="checkbox" bind:checked={index.unique} /> Unique</label>
      <div class="row" style="justify-content:flex-end"><button class="primary">Show SQL</button></div>
    </form>
  </Modal>
{/if}

{#if key && meta}
  <Modal title="Add foreign key" onclose={() => (key = null)}>
    <form class="col" onsubmit={saveKey}>
      <label class="col">Name<input bind:value={key.name} required /></label>
      <label class="col">Column<select bind:value={key.column}>{#each meta.columns as c}<option value={c.name}>{c.name}</option>{/each}</select></label>
      <label class="col">References table
        <select bind:value={key.target} onchange={pickTarget}>{#each tables as t, i}{#if !t.view}<option value={i}>{t.name}</option>{/if}{/each}</select>
      </label>
      <label class="col">Column<select bind:value={key.refColumn}>{#each targetColumns as c}<option value={c}>{c}</option>{/each}</select></label>
      <div class="row">
        <label class="col grow">On delete<select bind:value={key.onDelete}>{#each rules as r}<option>{r}</option>{/each}</select></label>
        <label class="col grow">On update<select bind:value={key.onUpdate}>{#each rules as r}<option>{r}</option>{/each}</select></label>
      </div>
      <div class="row" style="justify-content:flex-end"><button class="primary">Show SQL</button></div>
    </form>
  </Modal>
{/if}

<style>
  .scroll { height: 100%; overflow: auto; gap: 20px; padding-right: 6px; }
</style>
