<script lang="ts">
  import { onMount } from 'svelte';
  import { api, pickFolder } from '../lib/api';
  import { act, app, ask, go, toast, type SiteInfo } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';
  import Toggle from '../lib/Toggle.svelte';

  type Config = { path: string; root: string; php: string; https: boolean; extra: string; takeover: boolean };
  type Row = { info: SiteInfo; config: Config };

  let sites = $state<Row[]>([]);
  let php = $state<{ series: string }[]>([]);
  let kinds = $state<string[]>([]);
  let ca = $state<{ trusted: boolean; path: string } | null>(null);
  let edit = $state<{ name: string; config: Config; external: boolean; native: boolean } | null>(null);
  let project = $state<{ name: string; kind: string; lang: string } | null>(null);
  // The three Laravels are one choice in the form, followed by the language.
  const types = $derived([...new Set(kinds.map((k) => k.replace(/^laravel-.*/, 'laravel')))]);

  async function load() {
    try {
      [sites, php, kinds] = await Promise.all([api('sites'), api('php_list'), api('project_kinds')]);
      ca = await api('ca_status');
    } catch (e) {
      toast(String(e), true);
    }
  }
  onMount(() => {
    // The Laravel screen's "New project" button lands here.
    if (app.focus === 'new-laravel') {
      project = { name: '', kind: 'laravel', lang: '' };
      app.focus = '';
    }
    load();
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
    const config: Config = { path, root: '', php: '', https: true, extra: '', takeover: false };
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
    if (await act('project', () => api('create_project', { name: p.name, kind }), `${p.name}.test created`)) {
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
      <button class="primary" onclick={() => (project = { name: '', kind: 'php', lang: '' })}>+ New project</button>
      <button onclick={addFolder}>Add folder</button>
      <button disabled={app.busy.site} onclick={() => act('site', () => api('refresh_sites'), 'Sites reloaded').then(load)}>Rescan</button>
      <button onclick={() => open('folder')}>Open Liberty folder</button>
    </div>
  </header>

  {#if app.overview?.hosts_pending}
    <section class="glass card row between">
      <span class="grow">Some <code>.test</code> names are not in the hosts file yet.</span>
      <button disabled={app.busy.hosts} onclick={() => act('hosts', () => api('sync_hosts'), 'Hosts file updated')}>Update hosts file</button>
    </section>
  {/if}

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

  <section class="glass card">
    {#if !sites.length}
      <p class="muted">No sites yet.</p>
    {:else}
      <table class="plain">
        <thead><tr><th>Address</th><th>Folder served</th><th>PHP</th><th>HTTPS</th><th></th></tr></thead>
        <tbody>
          {#each sites as row (row.info.name)}
            <tr>
              <td><button class="ghost tiny" onclick={() => open('site', row.info.name)}><b>{row.info.name}.test</b> ↗</button></td>
              <td class="mono muted">{row.info.root}</td>
              <td>{row.info.lang !== 'php' ? { rust: 'Rust', go: 'Go' }[row.info.lang] : row.info.php ?? '—'}</td>
              <td>{row.info.https ? 'on' : 'off'}</td>
              <td>
                <div class="row" style="justify-content:flex-end">
                  {#if row.info.laravel}<button class="tiny primary" onclick={() => go('laravel', row.info.name)}>Laravel</button>{/if}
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
