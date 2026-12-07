<script lang="ts">
  import { onMount } from 'svelte';
  import { api, pickFile, pickSave } from '../lib/api';
  import { act, app, ask, bytes, go, toast } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';
  import Backups from './db/Backups.svelte';
  import Connect from '../lib/Connect.svelte';
  import DataTab from './db/DataTab.svelte';
  import StructureTab from './db/StructureTab.svelte';
  import SqlTab from './db/SqlTab.svelte';
  import Diagram from './db/Diagram.svelte';
  import ServerTab from './db/ServerTab.svelte';
  import ColumnFields, { type Def } from './db/ColumnFields.svelte';
  import { change, type TableRef } from './db/common';

  type Info = TableRef & { rows: number; bytes: number };
  type Tab = 'data' | 'structure' | 'sql' | 'diagram' | 'server';
  type Owned = { project: string; engine: string; database: string; label: string; note: string | null };

  const SERVERS = ['mysql', 'mariadb', 'postgres'];
  const NAMES: Record<string, string> = { sqlite: 'SQLite', mysql: 'MySQL', mariadb: 'MariaDB', postgres: 'PostgreSQL' };

  const engines = $derived(app.overview!.services.filter((s) => ['mysql', 'mariadb', 'postgres'].includes(s.id) && s.installed));
  let engine = $state(['mysql', 'mariadb', 'postgres'].includes(app.focus) ? app.focus : '');
  let owned = $state<Owned[] | null>(null);
  // The project database asked for, until its server is up and shows it.
  let wanted = '';
  let databases = $state<string[]>([]);
  let database = $state('');
  let tables = $state<Info[]>([]);
  let table = $state<Info | null>(null);
  let tab = $state<Tab>('sql');
  let search = $state('');
  let sql = $state('');
  let version = $state(0);
  let creating = $state<{ name: string; columns: Def[] } | null>(null);
  let showBackups = $state(false);
  let connect = $state(false);
  let columnsFor = $state<Record<string, string[]>>({});

  const service = $derived(engines.find((e) => e.id === engine));
  const file = $derived(engine === 'sqlite');
  // A database file needs no server.
  const running = $derived(file || service?.state === 'running');
  const project = $derived(owned?.find((o) => o.engine === engine && o.database === database) ?? null);
  const TABS = $derived(
    [['data', 'Data'], ['structure', 'Structure'], ['sql', 'SQL'], ['diagram', 'Diagram'], ['server', 'Server']].filter(([k]) => !file || (k !== 'structure' && k !== 'server')),
  );
  const ctx = $derived({ engine, database });
  const shown = $derived(tables.filter((t) => t.name.toLowerCase().includes(search.toLowerCase())));
  const system = $derived(['mysql', 'information_schema', 'performance_schema', 'sys', 'postgres'].includes(database));

  $effect(() => {
    if (owned && engine !== 'sqlite' && !engines.some((e) => e.id === engine) && engines.length) {
      engine = (engines.find((e) => e.state === 'running') ?? engines[0]).id;
    }
  });
  $effect(() => {
    if (engine && engine !== 'sqlite' && running) loadDatabases();
  });

  onMount(async () => {
    try {
      const found = await api<Owned[]>('project_databases');
      const asked = found.find((o) => `project:${o.project}` === app.focus && o.engine);
      // Coming from a server's Browse button keeps that server.
      const ready = (o: Owned) => o.engine === 'sqlite' || engines.some((e) => e.id === o.engine && e.state === 'running');
      // Prefer one that can be shown at once over one whose server is stopped.
      // Asked for one project: open that one or nothing, never another one's data.
      const named = app.focus.startsWith('project:');
      const refused = named && !asked ? found.find((o) => `project:${o.project}` === app.focus)?.note : null;
      if (refused) toast(refused, true);
      const first = asked ?? (named || SERVERS.includes(app.focus) ? undefined : (found.find(ready) ?? found.find((o) => o.engine)));
      owned = found;
      if (first) await openProject(first);
    } catch (e) {
      owned = [];
      toast(String(e), true);
    }
  });

  function clear() {
    database = '';
    databases = [];
    tables = [];
    table = null;
    tab = 'sql';
  }

  async function openProject(o: Owned) {
    if (engine === o.engine && database === o.database) return;
    const same = engine === o.engine;
    clear();
    engine = o.engine;
    if (o.engine === 'sqlite') {
      database = o.database;
      await loadTables();
      // Loading takes a moment: do not override a table clicked meanwhile.
      if (!table && tables.length && engine === 'sqlite' && database === o.database) pick(tables[0]);
    } else {
      wanted = o.database;
      // A change of server loads by itself.
      if (same && running) await loadDatabases();
    }
  }

  async function loadDatabases(select?: string) {
    if (!select && wanted) select = wanted;
    try {
      databases = await api('databases', { engine });
      if (select && select === wanted) {
        wanted = '';
        if (!databases.includes(select)) {
          toast(`${select} does not exist yet. Set the project up on the Laravel screen.`, true);
          select = undefined;
        }
      }
      const hidden = ['information_schema', 'performance_schema', 'sys', 'mysql'];
      const next = select ?? (databases.includes(database) ? database : (databases.find((d) => !hidden.includes(d)) ?? databases[0] ?? ''));
      await openDatabase(next);
    } catch (e) {
      databases = [];
      tables = [];
      table = null;
      toast(String(e), true);
    }
  }

  async function openDatabase(name: string) {
    if (name !== database) {
      table = null;
      tab = 'sql';
    }
    database = name;
    await loadTables();
  }

  async function loadTables() {
    if (!database) return;
    try {
      tables = await api('tables', { engine, database });
      table = tables.find((t) => t.name === table?.name && t.schema === table?.schema) ?? null;
      if (!table && (tab === 'data' || tab === 'structure')) tab = 'sql';
      // Column names for completion; capped so huge schemas stay quick.
      const names: Record<string, string[]> = {};
      for (const t of tables.slice(0, 40)) {
        const meta = await api('table', { engine, database, schema: t.schema, name: t.name });
        names[t.name] = meta.columns.map((c: { name: string }) => c.name);
      }
      columnsFor = names;
    } catch (e) {
      toast(String(e), true);
    }
  }

  function pick(t: TableRef) {
    table = tables.find((x) => x.name === t.name && x.schema === t.schema) ?? null;
    if (tab !== 'structure' || file) tab = 'data';
    version++;
  }

  async function refreshAll() {
    await (file ? loadTables() : loadDatabases());
    version++;
  }

  async function newDatabase() {
    const name = await ask({ title: 'New database', body: '', confirm: 'Next', input: { label: 'Name', value: '' } });
    if (name && (await change({ engine, database: '' }, { action: 'create_database', name }, `Create ${name}`))) loadDatabases(name);
  }
  async function dropDatabase() {
    const name = database;
    // PostgreSQL cannot drop the database it is connected to.
    if (await change({ engine, database: '' }, { action: 'drop_database', name }, `Drop database ${name}?`, name)) {
      database = '';
      loadDatabases();
    }
  }
  async function snapshot() {
    const name = database;
    await act('dump', () => api('snapshot', { name, label: 'before editing' }), 'Snapshot saved. Restore it on the Laravel screen, Database tab.');
  }
  async function backup() {
    await act('dump', async () => toast(`Backup written to ${await api('backup', ctx)}`));
  }
  async function exportSql() {
    const path = await pickSave(`${database}.sql`, 'sql');
    if (path) await act('dump', () => api('dump', { ...ctx, path }), 'Exported');
  }
  async function importSql() {
    const path = await pickFile(['sql'], 'SQL file');
    if (!path) return;
    const ok = await ask({ title: `Run ${path.split(/[\\/]/).pop()} in ${database}?`, body: 'The file can change or delete existing data. Take a backup first if it matters.', confirm: 'Import', danger: true });
    if (ok !== null && (await act('dump', () => api('restore', { ...ctx, path }), 'Imported'))) loadTables();
  }
  async function copyAcross() {
    const to = engine === 'mysql' ? 'mariadb' : 'mysql';
    const ok = await ask({ title: `Copy ${database} to ${to}?`, body: 'Both servers must be running. The source is not changed. Some engine-specific features may not carry over.', confirm: 'Copy' });
    if (ok !== null) await act('dump', () => api('copy_database', { ...ctx, to }), `Copied to ${to}`);
  }

  const blank = (): Def => ({ name: '', kind: '', nullable: true, default: '', auto: false, primary: false });
  function newTable() {
    const id = { name: 'id', kind: engine === 'postgres' ? 'bigint' : 'bigint unsigned', nullable: false, default: '', auto: true, primary: true };
    creating = { name: '', columns: [id, blank()] };
  }
  async function createTable(e: Event) {
    e.preventDefault();
    const c = $state.snapshot(creating!);
    const schema = engine === 'postgres' ? 'public' : database;
    const columns = c.columns.filter((x) => x.name);
    if (await change(ctx, { action: 'create_table', schema, name: c.name, columns }, `Create ${c.name}`)) {
      creating = null;
      await loadTables();
      pick({ schema, name: c.name, view: false });
    }
  }
</script>

{#if owned === null}
  <p class="muted">Looking for your databases…</p>
{:else if !engines.length && !owned.some((o) => o.engine)}
  <div class="col">
    <h1>Database</h1>
    <section class="glass card col"><p>No database server is installed yet.</p><div><button class="primary" onclick={() => go('packages', 'mysql')}>Open Packages</button></div></section>
  </div>
{:else}
  <div class="layout">
    <aside class="glass">
      {#if owned.length}
        <span class="muted small">Your projects</span>
        <div class="projects">
          {#each owned as o (o.project)}
            <button class="ghost entry" class:on={project?.project === o.project} disabled={!o.engine} title={o.note ?? `${NAMES[o.engine]}: ${o.label}`} onclick={() => openProject(o)}>
              <span class="name">{o.project}</span>
              <span class="muted small kind">{o.engine ? NAMES[o.engine] : 'unavailable'}</span>
            </button>
          {/each}
        </div>
      {/if}
      <select bind:value={engine} onchange={() => { wanted = ''; clear(); }} aria-label="Server">
        {#if file}<option value="sqlite">SQLite file</option>{/if}
        {#each engines as e}<option value={e.id}>{e.label} {e.state === 'running' ? '' : '(stopped)'}</option>{/each}
      </select>
      {#if running}
        {#if !file}
        <div class="row nowrap">
          <select class="grow" value={database} onchange={(e) => openDatabase(e.currentTarget.value)} aria-label="Database">
            {#each databases as d}<option value={d}>{d}</option>{/each}
          </select>
          <button class="tiny" title="New database" aria-label="New database" onclick={newDatabase}>+</button>
        </div>
        {/if}
        <input type="search" placeholder="Find table" bind:value={search} aria-label="Find table" />
        <div class="tables">
          {#each shown as t (t.schema + '.' + t.name)}
            <button class="ghost entry" class:on={table?.name === t.name && table?.schema === t.schema} onclick={() => pick(t)} title={file ? t.name : `${t.rows} rows (estimate), ${bytes(t.bytes)}`}>
              <span class="icon">{t.view ? '◇' : '▦'}</span>
              <span class="name">{engine === 'postgres' && t.schema !== 'public' ? `${t.schema}.` : ''}{t.name}</span>
            </button>
          {:else}<p class="muted small">No tables.</p>{/each}
        </div>
        <div class="row tools">
          {#if file}
            <button class="tiny wide" onclick={snapshot} disabled={app.busy.dump}>Save a snapshot</button>
          {:else}
          <button class="tiny" onclick={newTable}>+ Table</button>
          <button class="tiny" onclick={backup} disabled={app.busy.dump}>Backup</button>
          <button class="tiny" onclick={exportSql}>Export</button>
          <button class="tiny" onclick={importSql}>Import</button>
          <button class="tiny" onclick={() => (showBackups = true)}>Restore…</button>
          <button class="tiny" onclick={() => (connect = true)}>Connect…</button>
          {#if engine !== 'postgres'}<button class="tiny" onclick={copyAcross}>Copy to…</button>{/if}
          {#if !system && database}<button class="tiny danger" onclick={dropDatabase}>Drop</button>{/if}
          {/if}
        </div>
      {/if}
    </aside>

    <section class="glass main">
      {#if !running}
        <div class="col center">
          <p>{service?.label} is not running.</p>
          <button class="primary" disabled={app.busy[engine]} onclick={() => act(engine, () => api('start', { id: engine }))}>
            {app.busy[engine] ? 'Starting…' : `Start ${service?.label}`}
          </button>
        </div>
      {:else}
        <div class="row between">
          <div class="segmented" role="tablist">
            {#each TABS as [key, label]}
              <button role="tab" aria-selected={tab === key} class:on={tab === key} disabled={!table && (key === 'data' || key === 'structure')} onclick={() => (tab = key as Tab)}>{label}</button>
            {/each}
          </div>
          <div class="row">
            <b>{file ? `${database} › ${project?.label ?? 'SQLite'}` : database}{table ? ` › ${table.name}` : ''}</b>
            <button class="tiny ghost" onclick={refreshAll} title="Reload" aria-label="Reload">⟳</button>
          </div>
        </div>
        <div class="panel">
          {#if tab === 'sql'}
            {#key engine + database}<SqlTab {ctx} schema={columnsFor} bind:text={sql} />{/key}
          {:else if tab === 'data' && table}
            {#key `${engine}.${database}.${table.schema}.${table.name}.${version}`}<DataTab {ctx} {table} />{/key}
          {:else if tab === 'structure' && table}
            {#key `${engine}.${database}.${table.schema}.${table.name}.${version}`}
              <StructureTab {ctx} {table} {tables} ondone={async (next) => {
                if (next === null) { table = null; tab = 'sql'; }
                else if (next) table = { ...table!, name: next.name };
                await loadTables();
                version++;
              }} />
            {/key}
          {:else if tab === 'diagram'}
            {#key `${engine}.${database}.${tables.length}`}<Diagram {ctx} {tables} onopen={pick} />{/key}
          {:else if tab === 'server'}
            {#key engine}<ServerTab {ctx} {databases} />{/key}
          {/if}
        </div>
      {/if}
    </section>
  </div>
{/if}

{#if showBackups}
  <Backups {ctx} onclose={() => (showBackups = false)} onrestored={() => { showBackups = false; refreshAll(); }} />
{/if}
{#if connect && service}
  <Connect {service} {database} onclose={() => (connect = false)} />
{/if}

{#if creating}
  <Modal title="New table in {database}" wide onclose={() => (creating = null)}>
    <form class="col" onsubmit={createTable}>
      <input bind:value={creating.name} placeholder="table name" aria-label="Table name" required />
      {#each creating.columns as _, i}<ColumnFields bind:column={creating.columns[i]} {engine} keys />{/each}
      <div class="row between">
        <button type="button" onclick={() => (creating!.columns = [...creating!.columns, blank()])}>+ Column</button>
        <button class="primary">Show SQL</button>
      </div>
    </form>
  </Modal>
{/if}

<style>
  .layout { display: grid; grid-template-columns: 232px minmax(0, 1fr); gap: 12px; height: 100%; }
  aside, .main { display: flex; flex-direction: column; gap: 8px; padding: 12px; min-height: 0; }
  .nowrap { flex-wrap: nowrap; }
  .projects { max-height: 30%; overflow: auto; display: flex; flex-direction: column; gap: 1px; flex: none; }
  .kind { margin-left: auto; }
  .tools .wide { grid-column: 1 / -1; }
  .tables { flex: 1; min-height: 60px; overflow: auto; display: flex; flex-direction: column; gap: 1px; }
  .entry { justify-content: flex-start; border-radius: 9px; min-height: 30px; flex: none; }
  .entry.on { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
  .entry .name { overflow: hidden; text-overflow: ellipsis; }
  .icon { color: var(--muted); }
  .tools { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 5px; }
  .tools button { padding-inline: 3px; min-width: 0; justify-content: center; }
  .panel { flex: 1; min-height: 0; }
  .center { margin: auto; align-items: center; }
</style>
