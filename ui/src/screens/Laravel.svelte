<script lang="ts">
  import { api } from '../lib/api';
  import { act, app, ask, go, toast } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';

  type Project = { name: string; dir: string; version: string; requires_php: string; php: string; database: string; app_url: string; packages: string[]; production: boolean };
  type Check = { id: string; ok: boolean; title: string; detail: string; fix: string | null };
  type Change = { key: string; from: string | null; to: string | null; secret: boolean; selected: boolean };

  // Repairs "Set up project" may run by itself, in this order.
  const AUTO = ['php', 'composer', 'extensions', 'env', 'install', 'key', 'start_db', 'database', 'link', 'config_clear'];
  const DATABASES = [['sqlite', 'SQLite'], ['mysql', 'MySQL'], ['mariadb', 'MariaDB'], ['pgsql', 'PostgreSQL']];

  const projects = $derived(app.overview!.sites.filter((s) => s.laravel).map((s) => s.name));
  let name = $state(app.focus || '');
  let project = $state<Project | null>(null);
  let checks = $state<Check[]>([]);
  let changes = $state<Change[]>([]);
  let target = $state<string | null>(null);
  let step = $state('');
  let migrations = $state<string | null>(null);

  const busy = $derived(!!app.busy.laravel);
  const fixable = $derived(checks.some((c) => c.fix && [...AUTO, 'web'].includes(c.id)));
  const chosen = $derived(changes.filter((c) => c.selected).map((c) => c.key));
  const problems = $derived(checks.filter((c) => !c.ok).length);

  $effect(() => {
    if (!projects.includes(name)) name = projects[0] ?? '';
  });
  // Only the name should restart loading; the 2.5 s refresh must not.
  const current = $derived(name);
  $effect(() => {
    project = null;
    checks = [];
    changes = [];
    target = null;
    if (current) load(current);
  });

  async function load(of = name) {
    try {
      const [p, h] = await Promise.all([api<Project>('project', { name: of }), api<Check[]>('health', { name: of })]);
      const plan = h.some((c) => c.id === 'env' && c.ok) && !p.production ? await api<Change[]>('env_plan', { name: of, database: target }) : [];
      if (of !== name) return;
      [project, checks, changes] = [p, h, plan];
    } catch (e) {
      toast(String(e), true);
    }
  }

  const repair = (of: string, id: string) => api('fix', { name: of, id });

  async function trust() {
    const ok = await ask({
      title: 'Trust the local certificate authority?',
      body: 'Your browser will then accept HTTPS for .test sites. The authority is limited to .test and localhost. Windows shows its own confirmation next.',
      confirm: 'Continue',
    });
    if (ok === null) return;
    await act('laravel', () => api('trust_ca'), 'Certificate trusted');
    load();
  }

  const confirmCode = (title: string) =>
    ask({ title, body: "This runs the project's own Composer and Artisan scripts. Only continue with code you trust.", confirm: 'Continue' });

  async function fix(check: Check) {
    const of = name;
    if (check.id === 'sync') return document.getElementById('env')?.scrollIntoView({ behavior: 'smooth' });
    if (check.id === 'trust') return trust();
    if (check.id === 'install' && (await confirmCode('Install PHP packages?')) === null) return;
    step = check.title;
    await act('laravel', () => (check.id === 'hosts' ? api('sync_hosts') : repair(of, check.id)), 'Done');
    step = '';
    load();
  }

  async function setUp() {
    const of = name;
    if ((await confirmCode(`Set up ${of}?`)) === null) return;
    await act('laravel', async () => {
      const tried = new Set<string>();
      let now = checks;
      for (;;) {
        const id = AUTO.find((id) => !tried.has(id) && now.some((c) => c.id === id && c.fix));
        if (!id) break;
        tried.add(id);
        step = now.find((c) => c.id === id)!.title;
        await repair(of, id);
        // A .env this run just made holds nothing of the user's yet.
        if (id === 'env') {
          const plan = await api<Change[]>('env_plan', { name: of, database: null });
          await api('env_apply', { name: of, database: null, keys: plan.filter((c) => c.selected).map((c) => c.key) });
        }
        now = await api<Check[]>('health', { name: of });
      }
      if (now.some((c) => c.id === 'database' && c.ok) && now.some((c) => c.id === 'install' && c.ok)) {
        step = 'Migrations';
        await repair(of, 'migrate');
      }
      // Last: a busy port must not stop the project itself from being prepared.
      if (now.some((c) => c.id === 'web' && c.fix)) {
        step = 'Web server';
        await repair(of, 'web');
      }
    }, `${of} is set up`);
    step = '';
    await load();
    if (checks.some((c) => c.id === 'sync' && !c.ok)) toast('One thing left: review the .env changes at the bottom.');
  }

  async function preview(database: string) {
    target = database === project!.database ? null : database;
    try {
      changes = await api('env_plan', { name, database: target });
    } catch (e) {
      toast(String(e), true);
      target = null;
      load();
    }
  }

  async function apply() {
    const of = name;
    const database = target;
    const ok = await act('laravel', () => api('env_apply', { name: of, database, keys: chosen }), '.env updated; the old one is in backups/env');
    if (!ok) return;
    target = null;
    // A new database still has to exist and get its tables.
    if (database && (await ask({ title: 'Prepare the new database?', body: 'Liberty creates it if needed and runs the migrations. Data is not copied from the old one.', confirm: 'Create and migrate' })) !== null) {
      await act('laravel', async () => {
        let now = await api<Check[]>('health', { name: of });
        for (const id of ['extensions', 'start_db', 'database']) {
          if (now.some((c) => c.id === id && c.fix)) {
            step = id;
            await repair(of, id);
            now = await api<Check[]>('health', { name: of });
          }
        }
        step = 'Migrations';
        await repair(of, 'migrate');
      }, 'Database ready');
      step = '';
    }
    load();
  }

  async function showMigrations() {
    const of = name;
    step = 'Reading migrations';
    await act('laravel', async () => (migrations = await api('migration_status', { name: of })));
    step = '';
  }

  async function migrate() {
    const of = name;
    migrations = null;
    step = 'Migrations';
    await act('laravel', () => repair(of, 'migrate'), 'Migrations run');
    step = '';
    load();
  }

  const shown = (v: string | null) => (v === null ? 'not set' : v === '' ? 'empty' : v);
</script>

<div class="col">
  <header class="row between">
    <div><h1>Laravel</h1><p class="muted small">Health, setup and .env for your projects.</p></div>
    {#if projects.length}
      <div class="segmented" role="tablist" aria-label="Project">
        {#each projects as p}
          <button role="tab" aria-selected={name === p} class:on={name === p} disabled={busy} onclick={() => (name = p)}>{p}</button>
        {/each}
      </div>
    {/if}
  </header>

  {#if !projects.length}
    <section class="glass card row between">
      <span class="grow muted">No Laravel projects yet. Create one or add your folder on the Sites screen.</span>
      <button class="primary" onclick={() => go('sites')}>Open Sites</button>
    </section>
  {:else if !project}
    <p class="muted">Checking {name}…</p>
  {:else}
    <section class="glass card row between">
      <span class="grow">
        <b>Laravel {project.version}</b>
        <span class="muted">· PHP {project.php} · {project.database}{project.packages.length ? ` · ${project.packages.join(', ')}` : ''}</span>
        <br /><span class="mono muted small">{project.dir}</span>
      </span>
      <button onclick={() => act('open', () => api('open', { what: 'site', name }))}>Open site</button>
      <button onclick={() => act('open', () => api('open', { what: 'terminal', name }))}>Terminal</button>
      <button onclick={() => act('open', () => api('open', { what: 'folder', name }))}>Folder</button>
    </section>

    <section class="glass card col">
      <div class="row between">
        <h2>Health <span class="muted small">{problems ? `${problems} to look at` : 'all good'}</span></h2>
        <div class="row">
          {#if busy}<span class="muted small" role="status">Working: {step}…</span>{/if}
          <button disabled={busy} onclick={showMigrations}>Migrations</button>
          <button disabled={busy} onclick={() => load()}>Check again</button>
          <button class="primary" disabled={busy || !fixable || project.production} onclick={setUp}>Set up project</button>
        </div>
      </div>
      <ul>
        {#each checks as c (c.id)}
          <li>
            <span class={c.ok ? 'ok' : 'warn'} aria-label={c.ok ? 'OK' : 'Needs attention'}>{c.ok ? '✓' : '!'}</span>
            <span class="grow"><b>{c.title}</b><br /><span class="muted small">{c.detail}</span></span>
            {#if c.fix}<button class="tiny" disabled={busy} onclick={() => fix(c)}>{c.fix}</button>{/if}
          </li>
        {/each}
      </ul>
    </section>

    {#if checks.some((c) => c.id === 'env' && c.ok) && !project.production}
      <section class="glass card col" id="env">
        <div class="row between">
          <h2>.env and database</h2>
          <div class="segmented" role="radiogroup" aria-label="Database">
            {#each DATABASES as [id, label]}
              {@const on = (target ?? project.database) === id}
              <button role="radio" aria-checked={on} class:on disabled={busy} onclick={() => preview(id)}>{label}</button>
            {/each}
          </div>
        </div>
        {#if !changes.length}
          <p class="muted">.env already matches Liberty.</p>
        {:else}
          <table class="plain">
            <thead><tr><th></th><th>Key</th><th>Now</th><th>After</th></tr></thead>
            <tbody>
              {#each changes as change (change.key)}
                <tr>
                  <td><input type="checkbox" bind:checked={change.selected} aria-label="Change {change.key}" /></td>
                  <td><code>{change.key}</code></td>
                  <td class="mono muted">{shown(change.from)}</td>
                  <td class="mono">{change.to === null ? 'commented out' : shown(change.to)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
          <div class="row between">
            <span class="muted small">Only ticked keys change. Everything else in the file stays as it is.</span>
            <button class="primary" disabled={busy || !chosen.length} onclick={apply}>Apply to .env</button>
          </div>
        {/if}
      </section>
    {/if}
  {/if}
</div>

{#if migrations !== null}
  <Modal title="Migrations in {name}" wide onclose={() => (migrations = null)}>
    <div class="col">
      <pre class="glass card">{migrations.trim()}</pre>
      <div class="row" style="justify-content:flex-end">
        <button onclick={() => (migrations = null)}>Close</button>
        <button class="primary" disabled={busy || project?.production} onclick={migrate}>Run migrate</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  h2 { margin: 0; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 12px; padding: 9px 0; border-bottom: 1px solid var(--stroke); }
  li:last-child { border-bottom: 0; }
  li > span:first-child { width: 16px; text-align: center; font-weight: 700; }
  pre { max-height: 55vh; overflow: auto; margin: 0; }
</style>
