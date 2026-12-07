<script lang="ts">
  import { api } from '../../lib/api';
  import { ask, toast } from '../../lib/state.svelte';
  import Grid from '../../lib/Grid.svelte';
  import Modal from '../../lib/Modal.svelte';
  import { change, type Ctx, type Grid as Result } from './common';

  let { ctx, databases }: { ctx: Ctx; databases: string[] } = $props();

  let view = $state<'users' | 'processes' | 'variables'>('users');
  let grid = $state<Result | null>(null);
  let variables = $state<{ name: string; value: string; help: string }[]>([]);
  let search = $state('');
  let user = $state<{ name: string; host: string; grants: string[]; database: string } | null>(null);

  const postgres = $derived(ctx.engine === 'postgres');
  const filtered = $derived(
    variables.filter((v) => v.name.toLowerCase().includes(search.toLowerCase())).map((v) => [v.name, v.value, v.help || null]),
  );

  async function load() {
    try {
      if (view === 'variables') variables = await api('variables', ctx);
      else grid = await api(view, ctx);
    } catch (e) {
      grid = null;
      toast(String(e), true);
    }
  }
  load();

  function show(next: typeof view) {
    view = next;
    grid = null;
    load();
  }

  async function create() {
    const name = await ask({ title: 'New user', body: postgres ? 'A login role.' : 'The user can connect from this PC.', confirm: 'Next', input: { label: 'User name', value: '' } });
    if (!name) return;
    const password = await ask({ title: `Password for ${name}`, body: 'Choose a password.', confirm: 'Next', input: { label: 'Password', value: '', password: true } });
    if (password === null) return;
    if (await change(ctx, { action: 'create_user', user: name, host: 'localhost', password }, `Create ${name}`)) load();
  }

  async function manage(row: (string | null)[]) {
    const name = row[0] ?? '';
    const host = postgres ? '' : (row[1] ?? '');
    try {
      user = { name, host, grants: await api('grants', { ...ctx, user: name, host }), database: databases[0] ?? '' };
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function act_(action: 'grant' | 'revoke') {
    const u = user!;
    if (await change(ctx, { action, user: u.name, host: u.host, database: u.database }, `${action === 'grant' ? 'Grant' : 'Revoke'} access`)) {
      manage([u.name, u.host]);
    }
  }

  async function password() {
    const u = user!;
    const value = await ask({ title: `New password for ${u.name}`, body: '', confirm: 'Next', input: { label: 'Password', value: '', password: true } });
    if (value !== null) await change(ctx, { action: 'set_password', user: u.name, host: u.host, password: value }, 'Change password');
  }

  async function drop() {
    const u = user!;
    if (await change(ctx, { action: 'drop_user', user: u.name, host: u.host }, `Drop ${u.name}?`, u.name)) {
      user = null;
      load();
    }
  }
</script>

<div class="tab">
  <div class="row">
    <div class="segmented">
      {#each [['users', 'Users'], ['processes', 'Processes'], ['variables', 'Variables']] as [key, label]}
        <button class:on={view === key} onclick={() => show(key as typeof view)}>{label}</button>
      {/each}
    </div>
    <button onclick={load}>Refresh</button>
    <span class="grow"></span>
    {#if view === 'users'}<button class="primary" onclick={create}>+ User</button>{/if}
    {#if view === 'variables'}<input type="search" bind:value={search} placeholder="Search variables" aria-label="Search variables" />{/if}
  </div>

  <div class="body">
    {#if view === 'users' && grid}
      <table class="plain">
        <thead><tr>{#each grid.columns as c}<th>{c}</th>{/each}<th></th></tr></thead>
        <tbody>
          {#each grid.rows as row}
            <tr>{#each row as v}<td class="mono">{v}</td>{/each}
              <td style="text-align:right">
                {#if row[0] !== 'root' && row[0] !== 'postgres' && !row[0]?.startsWith('mysql.') && row[0] !== 'mariadb.sys'}
                  <button class="tiny" onclick={() => manage(row)}>Manage</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      <p class="muted small">Change the administrator password on the Servers screen, so Devstack keeps control of the server.</p>
    {:else if view === 'processes' && grid}
      <Grid columns={grid.columns} rows={grid.rows} />
    {:else if view === 'variables'}
      <Grid columns={['name', 'value', 'description']} rows={filtered} />
    {/if}
  </div>
</div>

{#if user}
  <Modal title={postgres ? user.name : `${user.name}@${user.host}`} wide onclose={() => (user = null)}>
    <div class="col">
      <div class="row">
        <select bind:value={user.database} aria-label="Database">{#each databases as d}<option value={d}>{d}</option>{/each}</select>
        <button onclick={() => act_('grant')}>Grant all</button>
        <button onclick={() => act_('revoke')}>Revoke all</button>
        <span class="grow"></span>
        <button onclick={password}>Password…</button>
        <button class="danger" onclick={drop}>Drop user…</button>
      </div>
      <pre class="glass card">{user.grants.join('\n') || 'No table privileges.'}</pre>
    </div>
  </Modal>
{/if}

<style>
  .tab { display: flex; flex-direction: column; gap: 8px; height: 100%; min-height: 0; }
  .body { flex: 1; min-height: 0; overflow: auto; }
</style>
