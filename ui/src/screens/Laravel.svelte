<script lang="ts">
  import { onMount } from 'svelte';
  import Brand from '../lib/Brand.svelte';
  import { api } from '../lib/api';
  import { act, app, ask, go, toast } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';
  import Artisan from './laravel/Artisan.svelte';
  import Database from './laravel/Database.svelte';
  import Deps from './laravel/Packages.svelte';
  import Tasks from './laravel/Tasks.svelte';
  import Logs from './laravel/Logs.svelte';
  import Mail from './laravel/Mail.svelte';
  import Queue from './laravel/Queue.svelte';
  import Timing from './laravel/Timing.svelte';
  import Dumps from './laravel/Dumps.svelte';

  type Project = { lang: 'php' | 'rust' | 'go'; name: string; dir: string; version: string; requires_php: string; php: string; database: string; app_url: string; packages: string[]; production: boolean };
  type Check = { id: string; ok: boolean; title: string; detail: string; fix: string | null };
  type Change = { key: string; from: string | null; to: string | null; secret: boolean; selected: boolean };

  type Service = { id: string; label: string; purpose: string; installed: boolean; running: boolean; used: boolean; missing: string[] };
  type Agents = { boost: boolean; connected: boolean; shared: boolean; snippet: string };
  type Process = { kind: string; label: string; command: string; state: string; message: string; url: string | null };

  // Repairs "Set up project" may run by itself, in this order.
  const AUTO = ['toolchain', 'php', 'composer', 'extensions', 'env', 'install', 'key', 'redis', 'meilisearch', 'rustfs', 'start_db', 'database', 'bucket', 'link', 'config_clear', 'node', 'npm', 'assets'];
  const DATABASES = [['sqlite', 'SQLite'], ['mysql', 'MySQL'], ['mariadb', 'MariaDB'], ['pgsql', 'PostgreSQL']];

  const projects = $derived(app.overview!.sites.filter((s) => s.laravel).map((s) => s.name));
  let name = $state(app.focus || '');
  let project = $state<Project | null>(null);
  let checks = $state<Check[]>([]);
  let changes = $state<Change[]>([]);
  let target = $state<string | null>(null);
  let step = $state('');
  let tab = $state('overview');
  const TABS = [['overview', 'Overview'], ['timing', 'Timing'], ['dumps', 'Dumps'], ['logs', 'Logs'], ['mail', 'Mail'], ['database', 'Database'], ['artisan', 'Commands'], ['packages', 'Packages'], ['queue', 'Queue']];
  let processes = $state<Process[]>([]);
  let services = $state<Service[]>([]);
  let agents = $state<Agents | null>(null);
  let output = $state<{ kind: string; label: string; text: string } | null>(null);

  const busy = $derived(!!app.busy.laravel);
  const native = $derived(project !== null && project.lang !== 'php');
  const fixable = $derived(checks.some((c) => c.fix && [...AUTO, 'server', 'web'].includes(c.id)));
  const chosen = $derived(changes.filter((c) => c.selected).map((c) => c.key));
  const problems = $derived(checks.filter((c) => !c.ok).length);
  // What needs attention comes first; the sort keeps the order within each half.
  const sorted = $derived([...checks].sort((a, b) => Number(a.ok) - Number(b.ok)));

  $effect(() => {
    if (!projects.includes(name)) name = projects[0] ?? '';
  });
  // Only the name should restart loading; the 2.5 s refresh must not.
  const current = $derived(name);
  $effect(() => {
    project = null;
    checks = [];
    changes = [];
    processes = [];
    services = [];
    agents = null;
    target = null;
    if (current) load(current);
  });

  async function loadProcesses(of = name) {
    try {
      const list = await api<Process[]>('app_processes', { name: of });
      if (of === name) processes = list;
      if (output) output.text = await api('app_log', { name: of, id: output.kind });
    } catch {
      // The project just went away; the next full load reports it.
    }
  }
  onMount(() => {
    const timer = setInterval(() => current && tab === 'overview' && document.visibilityState === 'visible' && loadProcesses(), 2000);
    return () => clearInterval(timer);
  });

  async function run(start: boolean, list: Process[]) {
    const of = name;
    await act('process', async () => {
      const failed: string[] = [];
      for (const p of list) {
        // One that cannot start must not keep the others from starting.
        await api(start ? 'app_start' : 'app_stop', { name: of, id: p.kind }).catch((e) => failed.push(`${p.label}: ${e}`));
        await loadProcesses(of);
      }
      if (failed.length) throw failed.join('\n');
    });
    load();
  }

  async function setUpService(s: Service) {
    step = s.label;
    await act('laravel', () => api('service_setup', { id: s.id }), `${s.label} is running`);
    step = '';
    load();
  }

  async function addPackages(s: Service) {
    const of = name;
    const body = `Runs composer require ${s.missing.join(' ')}, which changes composer.json and runs the packages' scripts.`;
    if ((await ask({ title: `Add ${s.label} support to ${of}?`, body, confirm: 'Add packages' })) === null) return;
    step = 'Composer';
    await act('laravel', () => api('service_require', { name: of, id: s.id }), 'Packages added');
    step = '';
    load();
  }

  async function connect(boost: boolean) {
    const of = name;
    const body = boost
      ? "Runs composer require laravel/boost --dev, which changes composer.json and runs the packages' scripts. Boost then writes guidelines and settings for the agents it finds. Existing agent files are copied to backups/agents first."
      : "Adds Liberty to .mcp.json in the project. If Boost is installed, its entry is pointed at Liberty's PHP. Existing files are copied to backups/agents first.";
    if ((await ask({ title: `Connect coding agents to ${of}?`, body, confirm: 'Connect' })) === null) return;
    step = 'Coding agents';
    await act('laravel', () => api('connect_agents', { name: of, boost }), 'Agents connected');
    step = '';
    load();
  }

  async function copySetup() {
    try {
      await navigator.clipboard.writeText(agents!.snippet);
      toast('Settings copied');
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function showOutput(p: Process) {
    try {
      output = { kind: p.kind, label: p.label, text: await api('app_log', { name, id: p.kind }) };
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function load(of = name) {
    try {
      const [p, h] = await Promise.all([api<Project>('project', { name: of }), api<Check[]>('health', { name: of })]);
      const plan = h.some((c) => c.id === 'env' && c.ok) && !p.production ? await api<Change[]>('env_plan', { name: of, database: target }) : [];
      if (of !== name) return;
      [project, checks, changes] = [p, h, plan];
      const found = await api<Service[]>('project_services', { name: of });
      if (of === name) services = found;
      const connection = await api<Agents>('agents', { name: of });
      if (of === name) agents = connection;
      await loadProcesses(of);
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
    ask({ title, body: "This runs the project's own code and build scripts. Only continue with code you trust.", confirm: 'Continue' });

  async function fix(check: Check) {
    const of = name;
    if (check.id === 'sync') return document.getElementById('env')?.scrollIntoView({ behavior: 'smooth' });
    if (check.id === 'trust') return trust();
    if (check.id === 'install' && (await confirmCode('Install the packages?')) === null) return;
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
      // Rust and Go serve themselves; the first start compiles them.
      if (now.some((c) => c.id === 'server' && c.fix)) {
        step = 'Application server';
        await repair(of, 'server');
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

  async function show(id: string) {
    tab = id;
    // The other tabs can change .env checks and the database.
    if (id === 'overview') await load();
  }

  async function review() {
    await show('overview');
    document.getElementById('env')?.scrollIntoView({ behavior: 'smooth' });
  }

  const shown = (v: string | null) => (v === null ? 'not set' : v === '' ? 'empty' : v);
</script>

<div class="col">
  <header class="row between">
    <div><h1>Laravel</h1><p class="muted small">Everything for your projects in one place.</p></div>
    <div class="row">
      {#if projects.length}
        <div class="segmented" role="tablist" aria-label="Project">
          {#each projects as p}
            <button role="tab" aria-selected={name === p} class:on={name === p} disabled={busy} onclick={() => (name = p)}>{p}</button>
          {/each}
        </div>
      {/if}
      <button class="primary" onclick={() => go('sites', 'new-laravel')}>+ New project</button>
    </div>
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
        <b>Laravel {native ? (project.lang === 'rust' ? 'Rust' : 'Go') : ''} {project.version}</b>
        <span class="muted">{native ? '' : `· PHP ${project.php} `}· {project.database}{project.packages.length ? ` · ${project.packages.join(', ')}` : ''}</span>
        <br /><span class="mono muted small">{project.dir}</span>
      </span>
      <button onclick={() => act('open', () => api('open', { what: 'site', name }))}>Open site</button>
      <button onclick={() => go('database', `project:${name}`)}>Edit data</button>
      <button onclick={() => act('open', () => api('open', { what: 'terminal', name }))}>Terminal</button>
      <button onclick={() => act('open', () => api('open', { what: 'folder', name }))}>Folder</button>
    </section>

    <div class="segmented tabs" role="tablist" aria-label="Tool">
      {#each TABS as [id, label]}
        <button role="tab" aria-selected={tab === id} class:on={tab === id} onclick={() => show(id)}>{label}</button>
      {/each}
    </div>

    {#if tab !== 'overview'}
      {#key name}
        {#if tab === 'timing'}<Timing {name} />
        {:else if tab === 'dumps' && native}<section class="glass card"><p class="muted">Dumps are for PHP. Laravel {project.lang === 'rust' ? 'Rust' : 'Go'} prints to the output under Logs.</p></section>
        {:else if tab === 'dumps'}<Dumps {name} />
        {:else if tab === 'logs'}<Logs {name} />
        {:else if tab === 'mail' && native}<section class="glass card"><p class="muted">Laravel {project.lang === 'rust' ? 'Rust' : 'Go'} cannot send mail over SMTP yet, so there is nothing to catch. With MAIL_MAILER=log, mail shows under Logs.</p></section>
        {:else if tab === 'mail'}<Mail {name} onreview={review} />
        {:else if tab === 'database'}<Database {name} {native} production={project.production} />
        {:else if tab === 'artisan'}<Tasks {name} /><Artisan {name} {native} />
        {:else if tab === 'packages'}<Deps {name} production={project.production} />
        {:else}<Queue {name} />{/if}
      {/key}
    {:else}
    <section class="glass card col">
      <div class="row between">
        <h2>Health <span class="muted small">{problems ? `${problems} to look at` : 'all good'}</span></h2>
        <div class="row">
          {#if busy}<span class="muted small" role="status">Working: {step}…</span>{/if}
          <button disabled={busy} onclick={() => load()}>Check again</button>
          <button class="primary" disabled={busy || !fixable || project.production} onclick={setUp}>Set up project</button>
        </div>
      </div>
      <ul>
        {#each sorted as c (c.id)}
          <li>
            <span class={c.ok ? 'ok' : 'warn'} aria-label={c.ok ? 'OK' : 'Needs attention'}>{c.ok ? '✓' : '!'}</span>
            <span class="grow"><b>{c.title}</b><br /><span class="muted small">{c.detail}</span></span>
            {#if c.fix}<button class="tiny" disabled={busy} onclick={() => fix(c)}>{c.fix}</button>{/if}
          </li>
        {/each}
      </ul>
    </section>

    {#if checks.some((c) => c.id === 'install' && c.ok)}
      <section class="glass card col">
        <div class="row between">
          <h2>Processes</h2>
          <div class="row">
            <button disabled={app.busy.process || processes.every((p) => p.state === 'running')} onclick={() => run(true, processes)}>Start all</button>
            <button disabled={app.busy.process || !processes.some((p) => p.state === 'running')} onclick={() => run(false, processes)}>Stop all</button>
          </div>
        </div>
        <ul>
          {#each processes as p (p.kind)}
            <li>
              <span class={p.state === 'running' ? 'ok' : p.state === 'failed' ? 'warn' : 'muted'} aria-label={p.state}>{p.state === 'failed' ? '!' : '●'}</span>
              <span class="grow">
                <b>{p.label}</b> <span class="muted small">{p.state}</span><br />
                <span class="mono muted small">{p.url ?? p.command}</span>
                {#if p.state === 'failed'}<br /><span class="warn small message">{p.message}</span>{/if}
              </span>
              <button class="tiny" onclick={() => showOutput(p)}>Output</button>
              {#if p.state === 'running'}
                <button class="tiny" disabled={app.busy.process} onclick={() => run(false, [p])}>Stop</button>
              {:else}
                <button class="tiny" disabled={app.busy.process} onclick={() => run(true, [p])}>Start</button>
              {/if}
            </li>
          {/each}
        </ul>
        <span class="muted small">They stop when Liberty quits. The queue picks up code changes by itself.</span>
      </section>
    {/if}

    {#if services.length}
      <section class="glass card col">
        <h2>Services</h2>
        <ul>
          {#each services as s (s.id)}
            <li>
              <span class={s.running ? 'ok' : s.used ? 'warn' : 'muted'} aria-label={s.running ? 'running' : 'stopped'}>{!s.running && s.used ? '!' : '●'}</span>
              <Brand name={s.id} />
              <span class="grow">
                <b>{s.label}</b> <span class="muted small">{s.running ? 'running' : s.installed ? 'stopped' : 'not installed'}{s.used ? ' · used by this project' : ''}</span><br />
                <span class="muted small">{s.purpose}</span>
              </span>
              {#if s.missing.length && checks.some((c) => c.id === 'install' && c.ok) && !project.production}
                <button class="tiny" disabled={busy} onclick={() => addPackages(s)}>Add to project</button>
              {/if}
              {#if !s.running}
                <button class="tiny" disabled={busy} onclick={() => setUpService(s)}>{s.installed ? 'Start' : 'Install and start'}</button>
              {/if}
            </li>
          {/each}
        </ul>
        <span class="muted small">After starting one, apply the .env changes below to connect the project.</span>
      </section>
    {/if}

    {#if agents && checks.some((c) => c.id === 'install' && c.ok) && !project.production}
      <section class="glass card col">
        <div class="row between">
          <h2>Coding agents <span class="muted small">{agents.connected ? 'connected' : 'not connected'}{agents.boost ? ' · Boost installed' : ''}</span></h2>
          <div class="row">
            <button onclick={copySetup}>Copy settings</button>
            {#if !agents.boost && !native}
              <button disabled={busy} onclick={() => connect(false)}>Connect without Boost</button>
              <button class="primary" disabled={busy} onclick={() => connect(true)}>Add Boost and connect</button>
            {:else}
              <button class="primary" disabled={busy} onclick={() => connect(false)}>{agents.connected ? 'Connect again' : 'Connect'}</button>
            {/if}
          </div>
        </div>
        <span class="muted small">Agents opened in this folder can then read logs, caught mail, queue and process output, start servers and save database snapshots. They cannot delete or restore anything through Liberty. Copy settings gives the entry for agents that do not read .mcp.json.</span>
        {#if agents.shared}<span class="warn small">.mcp.json is tracked by git, and it holds paths from this PC. Check before you commit it.</span>{/if}
      </section>
    {/if}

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
  {/if}
</div>

{#if output}
  <Modal title="{output.label} output" wide onclose={() => (output = null)}>
    <pre class="glass card">{output.text.trim() || 'Nothing yet.'}</pre>
  </Modal>
{/if}

<style>
  h2 { margin: 0; }
  .tabs { align-self: flex-start; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 12px; padding: 9px 0; border-bottom: 1px solid var(--stroke); }
  li:last-child { border-bottom: 0; }
  li > span:first-child { width: 16px; text-align: center; font-weight: 700; }
  pre { max-height: 55vh; overflow: auto; margin: 0; white-space: pre-wrap; }
  .message { white-space: pre-wrap; }
</style>
