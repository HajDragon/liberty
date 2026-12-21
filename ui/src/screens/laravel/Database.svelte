<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, ask, bytes, toast } from '../../lib/state.svelte';

  type Snapshot = { id: string; time: number; engine: string; database: string; branch: string; label: string; automatic: boolean; bytes: number; other_branch: boolean };
  type Ran = { ok: boolean; output: string; snapshot: string | null };

  let { name, production, native = false }: { name: string; production: boolean; native?: boolean } = $props();

  let output = $state('');
  let snapshots = $state<Snapshot[]>([]);
  let step = $state('Reading migrations');
  let label = $state('');

  async function load() {
    try {
      snapshots = await api('snapshots', { name });
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function status() {
    try {
      output = await api('migration_status', { name });
    } catch (e) {
      output = String(e);
    }
    step = '';
  }

  onMount(() => {
    load();
    status();
  });

  const QUESTIONS: Record<string, [string, string, string]> = {
    rollback: ['Roll back one migration?', 'A snapshot is saved first, so you can get the data back.', 'Roll back'],
    fresh: ['Drop all tables and start again?', 'Every table is removed, then migrations and seeders run. A snapshot is saved first.', 'Drop and rebuild'],
  };

  async function run(action: string, title: string) {
    const question = QUESTIONS[action];
    if (question && (await ask({ title: question[0], body: question[1], confirm: question[2], danger: true })) === null) return;
    step = title;
    await act('laravel', async () => {
      const ran = await api<Ran>('db_action', { name, id: action });
      output = ran.output;
      if (!ran.ok) throw `${title} failed; see the output below.`;
    }, action === 'pretend' ? undefined : `${title}: done`);
    step = '';
    load();
  }

  async function save() {
    step = 'Saving a snapshot';
    if (await act('laravel', () => api('snapshot', { name, label }), 'Snapshot saved')) label = '';
    step = '';
    load();
  }

  async function restore(s: Snapshot) {
    const branch = s.other_branch ? ` It was taken on branch ${s.branch}, not the one you are on now.` : '';
    const body = `Everything in ${s.database} is replaced by this snapshot.${branch} The present state is saved first. Queue, scheduler and Reverb are stopped for a moment.`;
    if ((await ask({ title: `Restore the snapshot from ${when(s.time)}?`, body, confirm: 'Restore', danger: true })) === null) return;
    step = 'Restoring';
    await act('laravel', () => api('snapshot_restore', { name, id: s.id }), 'Database restored');
    step = '';
    load();
    status();
  }

  async function remove(s: Snapshot) {
    if ((await ask({ title: 'Delete this snapshot?', body: `${s.label || when(s.time)}. This cannot be undone.`, confirm: 'Delete', danger: true })) === null) return;
    await act('laravel', () => api('snapshot_delete', { name, id: s.id }));
    load();
  }

  const addToIde = () => act('laravel', () => api('jetbrains_datasource', { name }), 'Data source added to .idea/dataSources.xml');

  const when = (t: number) => new Date(t * 1000).toLocaleString();
</script>

<section class="glass card col">
  <div class="row between">
    <h2>Migrations</h2>
    <div class="row">
      {#if step}<span class="muted small" role="status">{step}…</span>{/if}
      <button disabled={!!step} onclick={() => { step = 'Reading migrations'; status(); }}>Status</button>
      {#if !native}<button disabled={!!step || production} onclick={() => run('pretend', 'Preview')}>Preview SQL</button>{/if}
      <button disabled={!!step || production} onclick={() => run('seed', 'Seed')}>Seed</button>
      {#if !native}<button disabled={!!step || production} onclick={() => run('rollback', 'Roll back')}>Roll back</button>{/if}
      <button class="danger" disabled={!!step || production} onclick={() => run('fresh', 'Fresh')}>Fresh and seed</button>
      <button class="primary" disabled={!!step || production} onclick={() => run('migrate', 'Migrate')}>Migrate</button>
    </div>
  </div>
  <pre>{output.trimEnd() || '…'}</pre>
  {#if production}<span class="warn small">APP_ENV is production, so Liberty does not change this database.</span>{/if}
</section>

<section class="glass card col">
  <div class="row between">
    <h2>Snapshots</h2>
    <form class="row" onsubmit={(e) => { e.preventDefault(); save(); }}>
      <input placeholder="Name (optional)" aria-label="Snapshot name" maxlength="80" bind:value={label} />
      <button disabled={!!step || production}>Save snapshot</button>
    </form>
  </div>
  {#if !snapshots.length}
    <p class="muted">None yet. One is saved automatically before every change above.</p>
  {:else}
    <table class="plain">
      <thead><tr><th>Taken</th><th>Name</th><th>Database</th><th>Branch</th><th>Size</th><th></th></tr></thead>
      <tbody>
        {#each snapshots as s (s.id)}
          <tr>
            <td>{when(s.time)}</td>
            <td>{s.label} {#if s.automatic}<span class="chip">automatic</span>{/if}</td>
            <td class="mono muted">{s.database} · {s.engine}</td>
            <td class="mono muted">{s.branch}</td>
            <td class="muted">{bytes(s.bytes)}</td>
            <td>
              <div class="row">
                <button class="tiny" disabled={!!step || production} onclick={() => restore(s)}>Restore</button>
                <button class="tiny danger" disabled={!!step} onclick={() => remove(s)}>Delete</button>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    <span class="muted small">The five newest automatic snapshots are kept; named ones stay until you delete them.</span>
  {/if}
</section>

<section class="glass card col">
  <div class="row between">
    <h2>JetBrains IDE</h2>
    <button disabled={production} onclick={addToIde}>Add data source</button>
  </div>
  <span class="muted small">Adds this database to the Database tool window of PhpStorm and the other JetBrains IDEs, and leaves your other data sources as they are. No password is written: the IDE asks for it if there is one.</span>
</section>

<style>
  h2 { margin: 0; }
  pre { max-height: 40vh; overflow: auto; user-select: text; }
</style>
