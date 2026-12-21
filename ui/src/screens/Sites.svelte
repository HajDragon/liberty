<script lang="ts">
  import { onMount } from 'svelte';
  import Brand from '../lib/Brand.svelte';
  import { api, pickFolder } from '../lib/api';
  import { act, app, ask, go, toast, type SiteInfo } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';
  import Toggle from '../lib/Toggle.svelte';

  type Config = { path: string; root: string; php: string; https: boolean; extra: string; takeover: boolean; port: number; command: string };
  type Dev = { kind: string; state: string; message: string };
  type Row = { info: SiteInfo; config: Config };

  let sites = $state<Row[]>([]);
  let php = $state<{ series: string }[]>([]);
  let kinds = $state<string[]>([]);
  let ca = $state<{ trusted: boolean; path: string } | null>(null);
  let edit = $state<{ name: string; config: Config; external: boolean; native: boolean } | null>(null);
  type Starter = { frontend: string; starterKit: boolean; workos: boolean; teams: boolean; classComponents: boolean; phpunit: boolean; noBoost: boolean };
  let project = $state<{ name: string; kind: string; lang: string; starter: Starter } | null>(null);
  const blank = (kind: string) => ({ name: '', kind, lang: '', starter: { frontend: 'blade', starterKit: false, workos: false, teams: false, classComponents: false, phpunit: false, noBoost: false } });
  const frontends = [['blade', 'Blade'], ['react', 'React'], ['svelte', 'Svelte'], ['vue', 'Vue'], ['livewire', 'Livewire']];
  // The three Laravels are one choice in the form, followed by the language.
  const types = $derived([...new Set(kinds.map((k) => k.replace(/^laravel-.*/, 'laravel')))]);

  // The dev server of each site that has a command.
  let dev = $state<Record<string, Dev>>({});
  let log = $state<{ name: string; text: string } | null>(null);

  async function loadDev() {
    const found: Record<string, Dev> = {};
    for (const { info, config } of sites.filter((r) => r.config.command)) {
      const list = await api<Dev[]>('app_processes', { name: info.name }).catch(() => []);
      const d = list.find((p) => p.kind === 'dev');
      if (d) found[info.name] = d;
    }
    dev = found;
  }

  async function toggleDev(name: string) {
    const stop = dev[name]?.state === 'running';
    await act(`dev ${name}`, () => api(stop ? 'app_stop' : 'app_start', { name, id: 'dev' }));
    loadDev();
  }

  const showLog = async (name: string) => (log = { name, text: await api('app_log', { name, id: 'dev' }).catch(String) });

  type Share = { name: string; url: string | null; state: string; message: string };
  let shares = $state<Share[]>([]);
  const loadShares = async () => (shares = await api<Share[]>('shares').catch(() => []) ?? []);

  async function share(name: string) {
    const ok = await ask({
      title: `Put ${name}.test on the internet?`,
      body: 'Anyone who has the address can use the site until you stop sharing or quit Liberty. Everything in the folder served can be reached, and error pages with debugging on (APP_DEBUG) can show passwords and keys from .env. Stop Vite and run npm run build first: visitors cannot reach .test or localhost addresses. The first time, Liberty downloads cloudflared (53 MB). Nginx restarts for a moment.',
      confirm: 'Share', danger: true,
    });
    if (ok === null) return;
    await act(`share ${name}`, () => api('share_start', { name }));
    loadShares();
  }

  async function unshare(name: string) {
    await act(`share ${name}`, () => api('share_stop', { name }), 'Sharing stopped');
    loadShares();
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast('Address copied');
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function load() {
    try {
      [sites, php, kinds] = await Promise.all([api('sites'), api('php_list'), api('project_kinds')]);
      ca = await api('ca_status');
      loadDev();
      loadShares();
    } catch (e) {
      toast(String(e), true);
    }
  }
  onMount(() => {
    // The Laravel screen's "New project" button lands here.
    if (app.focus === 'new-laravel') {
      project = blank('laravel');
      app.focus = '';
    }
    load();
    const timer = setInterval(() => document.visibilityState === 'visible' && (loadDev(), loadShares()), 3000);
    return () => clearInterval(timer);
  });

  const open = (what: string, name?: string) => act('open', () => api('open', { what, name }));

  async function save(e: Event) {
    e.preventDefault();
    const s = edit!;
    if (await act('site', () => api('save_site', { name: s.name, site: $state.snapshot(s.config) }), 'Site saved')) {
      edit = null;
      load();
    }
  }

  async function addFolder() {
    const path = await pickFolder('Folder to serve');
    if (!path) return;
    const guess = path.split(/[\\/]/).pop()!.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
    const name = await ask({ title: 'Add site', body: path, confirm: 'Add', input: { label: 'Name (becomes name.test)', value: guess } });
    if (name === null) return;
    const config: Config = { path, root: '', php: '', https: true, extra: '', takeover: false, port: 0, command: '' };
    if (await act('site', () => api('save_site', { name, site: config }), `${name}.test added`)) load();
  }

  async function remove(row: Row) {
    const ok = await ask({
      title: `Remove ${row.info.name}.test?`,
      body: 'Liberty forgets this site and its options. Your files stay where they are.',
      confirm: 'Remove', danger: true,
    });
    if (ok !== null && (await act('site', () => api('remove_site', { name: row.info.name })))) load();
  }

  async function create(e: Event) {
    e.preventDefault();
    const p = project!;
    const kind = p.kind === 'laravel' ? `laravel-${p.lang}` : p.kind;
    if (await act('project', () => api('create_project', { name: p.name, kind, starter: p.starter }), `${p.name}.test created`)) {
      project = null;
      load();
    }
  }

  async function trust() {
    const ok = await ask({
      title: 'Trust the local certificate authority?',
      body: 'Your browser will then accept HTTPS for .test sites. The authority is limited to .test and localhost. Windows shows its own confirmation next. Firefox may need "enterprise roots" switched on.',
      confirm: 'Continue',
    });
    if (ok !== null && (await act('ca', () => api('trust_ca'), 'Certificate trusted'))) load();
  }
</script>

<div class="col">
  <header class="row between">
    <div><h1>Sites</h1><p class="muted small">Every folder in www becomes a .test site.</p></div>
    <div class="row">
      <button class="primary" onclick={() => (project = blank('php'))}>+ New project</button>
      <button onclick={addFolder}>Add folder</button>
      <button disabled={app.busy.site} onclick={() => act('site', () => api('refresh_sites'), 'Sites reloaded').then(load)}>Rescan</button>
      <button onclick={() => open('folder')}>Open Liberty folder</button>
    </div>
  </header>


  {#if ca}
    <section class="glass card row between">
      <span class="grow">HTTPS certificate authority: <b class={ca.trusted ? 'ok' : 'warn'}>{ca.trusted ? 'trusted' : 'not trusted yet'}</b>{#if ca.trusted}<br /><span class="muted small">Windows trusts it. Firefox and Zen keep their own list: if they warn, import certs\liberty-ca.crt there instead of accepting the warning.</span>{/if}</span>
      {#if ca.trusted}
        <button class="danger" onclick={() => act('ca', () => api('untrust_ca'), 'Certificate removed').then(load)}>Remove trust</button>
      {:else}
        <button onclick={trust}>Trust it…</button>
      {/if}
    </section>
  {/if}

  {#each shares as s (s.name)}
    <section class="glass card row between" role="status">
      <span class="grow"><b class="warn">{s.name}.test is public</b><br />
        {#if s.url}<span class="mono" style="user-select:text">{s.url}</span>
        {:else}<span class="muted small">{s.state === 'failed' ? s.message : 'Waiting for the address…'}</span>{/if}
      </span>
      <div class="row">
        {#if s.url}<button class="tiny" onclick={() => copy(s.url!)}>Copy</button>{/if}
        <button class="tiny danger" disabled={app.busy[`share ${s.name}`]} onclick={() => unshare(s.name)}>Stop sharing</button>
      </div>
    </section>
  {/each}

  <section class="glass card">
    {#if !sites.length}
      <p class="muted">No sites yet.</p>
    {:else}
      <table class="plain">
        <thead><tr><th>Address</th><th>Folder served</th><th>PHP</th><th>HTTPS</th><th></th></tr></thead>
        <tbody>
          {#each sites as row (row.info.name)}
            <tr>
              <td style="white-space:nowrap"><Brand name={row.info.lang !== 'php' ? row.info.lang : row.info.laravel ? 'laravel' : row.info.php ? 'php' : 'static'} /> <button class="ghost tiny" onclick={() => open('site', row.info.name)}><b>{row.info.name}.test</b> ↗</button></td>
              <td class="mono muted" style="overflow-wrap:anywhere">{row.config.port ? `port ${row.config.port}` : row.info.root}</td>
              <td>{row.config.port ? '—' : row.info.lang !== 'php' ? { rust: 'Rust', go: 'Go' }[row.info.lang] : row.info.php ?? '—'}</td>
              <td>{row.info.https ? 'on' : 'off'}</td>
              <td>
                <!-- Without a width the table squeezes this column to one button per line. -->
                <div class="row" style="justify-content:flex-end;min-width:250px">
                  {#if row.info.laravel}<button class="tiny primary" onclick={() => go('laravel', row.info.name)}>Laravel</button>{/if}
                  {#if row.config.command}
                    {@const d = dev[row.info.name]}
                    <button class="tiny" class:primary={d?.state !== 'running'} disabled={app.busy[`dev ${row.info.name}`]} title={d?.message || row.config.command} onclick={() => toggleDev(row.info.name)}>
                      {app.busy[`dev ${row.info.name}`] ? 'Working…' : d?.state === 'running' ? 'Stop' : 'Start'}
                    </button>
                    <button class="tiny" class:danger={d?.state === 'failed'} onclick={() => showLog(row.info.name)}>Output</button>
                  {/if}
                  {#if !shares.some((s) => s.name === row.info.name)}
                    <button class="tiny" disabled={app.busy[`share ${row.info.name}`]} onclick={() => share(row.info.name)}>{app.busy[`share ${row.info.name}`] ? 'Working…' : 'Share'}</button>
                  {/if}
                  <button class="tiny" onclick={() => open('folder', row.info.name)}>Folder</button>
                  <button class="tiny" onclick={() => open('terminal', row.info.name)}>Terminal</button>
                  <button class="tiny" onclick={() => (edit = { name: row.info.name, external: !row.info.in_www, native: row.info.lang !== 'php', config: { ...row.config } })}>Options</button>
                  {#if !row.info.in_www}<button class="tiny danger" onclick={() => remove(row)}>Remove</button>{/if}
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>
</div>

{#if edit}
  <Modal title="{edit.name}.test" wide onclose={() => (edit = null)}>
    <form class="col" onsubmit={save}>
      <div class="row">
        {#if !edit.native}
        <label class="col grow">PHP version
          <select bind:value={edit.config.php}>
            <option value="">Default</option>
            {#each php as v}<option value={v.series}>PHP {v.series}</option>{/each}
          </select>
        </label>
        <label class="col grow">Web root inside the folder
          <input bind:value={edit.config.root} placeholder="automatic (public/ if present)" />
        </label>
        {:else}
          <span class="grow muted small">Nginx passes requests to the port in this project's .env (SERVER_PORT).</span>
        {/if}
        <div class="col">HTTPS<Toggle checked={edit.config.https} label="HTTPS" onchange={(v) => (edit!.config.https = v)} /></div>
      </div>
      <div class="row">
        <label class="col">Proxy to port
          <input type="number" min="0" max="65535" value={edit.config.port || ''} oninput={(e) => (edit!.config.port = Number(e.currentTarget.value) || 0)} placeholder="off" />
        </label>
        <label class="col grow">Command that starts it (optional)
          <input bind:value={edit.config.command} placeholder="npm run dev" disabled={!edit.config.port} />
        </label>
      </div>
      <p class="muted small">For Next, Nuxt, Django or any server of your own: Nginx passes the site to that port instead of serving files. The command runs in the site folder with PORT set.</p>
      <label class="col">Extra Nginx lines for this site
        <textarea bind:value={edit.config.extra} rows="6" placeholder={'location /api/ {\n    add_header Access-Control-Allow-Origin *;\n}'} disabled={edit.config.takeover}></textarea>
      </label>
      <label class="row">
        <input type="checkbox" bind:checked={edit.config.takeover} />
        <span>I manage this site's config file myself <span class="muted small">(config/custom/sites/{edit.name}.conf)</span></span>
      </label>
      <p class="muted small">Nginx checks the result first; if it is rejected, nothing changes.</p>
      <div class="row" style="justify-content:flex-end">
        <button type="button" onclick={() => (edit = null)}>Cancel</button>
        <button class="primary" disabled={app.busy.site}>Save</button>
      </div>
    </form>
  </Modal>
{/if}

{#if log}
  <Modal title="{log.name}.test output" wide onclose={() => (log = null)}>
    <pre class="glass card" style="max-height:50vh;overflow:auto">{log.text || 'Nothing yet.'}</pre>
    <div class="row" style="justify-content:flex-end">
      <button onclick={() => showLog(log!.name)}>Refresh</button>
      <button onclick={() => (log = null)}>Close</button>
    </div>
  </Modal>
{/if}

{#if project}
  <Modal title="New project" onclose={() => (project = null)}>
    <form class="col" onsubmit={create}>
      <label class="col">Name
        <input bind:value={project.name} placeholder="my-app" pattern="[a-z0-9]([a-z0-9\-]*[a-z0-9])?" title="Lower-case letters, digits and dashes" required />
      </label>
      <label class="col">Type
        <select bind:value={project.kind}>{#each types as k}<option value={k}>{k}</option>{/each}</select>
      </label>
      {#if project.kind === 'laravel'}
        <fieldset class="row">
          <legend>Language</legend>
          {#each [['php', 'PHP'], ['rust', 'Rust (beta)'], ['go', 'Go (beta)']] as [id, label]}
            <label class="row"><input type="radio" name="lang" value={id} bind:group={project.lang} required /> {label}</label>
          {/each}
        </fieldset>
      {/if}
      {#if project.kind === 'laravel' && project.lang === 'rust'}
        <p class="muted small">Needs Rust from rustup.rs with the Microsoft C++ build tools. The first build takes several minutes.</p>
      {:else if project.kind === 'laravel' && project.lang === 'go'}
        <p class="muted small">Liberty downloads Go and the Laravel CLI if needed. This can take several minutes.</p>
      {:else if project.kind === 'laravel' && project.lang === 'php'}
        {@const starter = project.starter}
        <label class="row">
          <input type="checkbox" bind:checked={starter.starterKit} onchange={() => (starter.frontend = starter.starterKit ? 'react' : 'blade')} />
          Use a starter kit
        </label>
        <label class="col">Frontend stack
          <select bind:value={starter.frontend}>
            {#each frontends.filter(([id]) => !starter.starterKit || id !== 'blade') as [id, label]}<option value={id}>{label}</option>{/each}
          </select>
        </label>
        {#if starter.starterKit}
          <label class="col">Authentication
            <select bind:value={starter.workos}>
              <option value={false}>Laravel's built-in authentication</option>
              <option value={true}>WorkOS (needs a WorkOS account)</option>
            </select>
          </label>
          {#if !starter.workos}
            {#if starter.frontend === 'livewire'}
              <label class="row"><input type="checkbox" checked={!starter.classComponents} onchange={(e) => (starter.classComponents = !e.currentTarget.checked)} /> Single-file Livewire components</label>
            {/if}
            {#if starter.frontend !== 'livewire' || !starter.classComponents}
              <label class="row"><input type="checkbox" bind:checked={starter.teams} /> Teams support</label>
            {/if}
          {/if}
        {/if}
        <label class="col">Testing framework
          <select bind:value={starter.phpunit}>
            <option value={false}>Pest</option>
            <option value={true}>PHPUnit</option>
          </select>
        </label>
        <label class="row"><input type="checkbox" checked={!starter.noBoost} onchange={(e) => (starter.noBoost = !e.currentTarget.checked)} /> Laravel Boost, for AI assisted coding</label>
        <p class="muted small">Starts on SQLite; switch databases on the Laravel screen. Needs an internet connection and takes several minutes.</p>
      {:else if project.kind === 'laravel' || project.kind === 'symfony'}
        <p class="muted small">Needs Composer (Packages screen) and an internet connection. This can take a few minutes.</p>
      {/if}
      <div class="row" style="justify-content:flex-end">
        <button type="button" onclick={() => (project = null)}>Cancel</button>
        <button class="primary" disabled={app.busy.project}>{app.busy.project ? 'Creating…' : 'Create'}</button>
      </div>
    </form>
  </Modal>
{/if}
