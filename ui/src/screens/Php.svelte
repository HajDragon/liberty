<script lang="ts">
  import { onMount } from 'svelte';
  import { api, pickFile } from '../lib/api';
  import { act, app, ask, go, toast } from '../lib/state.svelte';
  import Modal from '../lib/Modal.svelte';
  import Toggle from '../lib/Toggle.svelte';

  type Version = { series: string; version: string; default: boolean; sites: string[]; workers: number };
  type Extension = { name: string; enabled: boolean; builtin: boolean; custom: boolean; download: boolean };

  let versions = $state<Version[]>([]);
  let series = $state('');
  let extensions = $state<Extension[]>([]);
  let search = $state('');
  let info = $state<{ name: string; text: string } | null>(null);

  const shown = $derived(extensions.filter((e) => e.name.includes(search.toLowerCase())));

  async function load() {
    try {
      versions = await api('php_list');
      if (!versions.some((v) => v.series === series)) series = versions.find((v) => v.default)?.series ?? versions[0]?.series ?? '';
      await loadExtensions();
    } catch (e) {
      toast(String(e), true);
    }
  }
  async function loadExtensions() {
    extensions = series ? await api('extensions', { series }) : [];
  }
  onMount(load);

  async function flip(e: Extension, on: boolean) {
    await act(`ext ${e.name}`, () => api('set_extension', { series, name: e.name, enabled: on }), `${e.name} ${on ? 'on' : 'off'}`);
    loadExtensions().catch((err) => toast(String(err), true));
  }

  async function get(name: string) {
    if (await act('ext', () => api('get_extension', { series, name }), `${name} downloaded; switch it on to load it`)) loadExtensions();
  }

  async function add() {
    const ok = await ask({
      title: 'Add an extension file',
      body: 'An extension is program code that runs as you, and Liberty cannot verify this file. Only add DLLs you trust, built for this PHP series (64-bit, non-thread-safe).',
      confirm: 'Choose file',
    });
    if (ok === null) return;
    const path = await pickFile(['dll'], 'PHP extension');
    if (path && (await act('ext', () => api('add_extension', { series, path }), 'Added; switch it on to load it'))) loadExtensions();
  }

  async function details(name: string) {
    await act('info', async () => (info = { name, text: await api('extension_info', { series, name }) }));
  }

  async function remove(v: Version) {
    const ok = await ask({ title: `Remove PHP ${v.version}?`, body: 'The program files are deleted. Your settings are kept for a later install.', confirm: 'Remove', danger: true });
    if (ok !== null && (await act('php', () => api('uninstall', { service: 'php', version: v.version })))) load();
  }
</script>

<div class="col">
  <header class="row between">
    <div><h1>PHP</h1><p class="muted small">Versions run side by side; each keeps its own settings and extensions.</p></div>
    <div class="row">
      <span class="row small">Use default PHP in terminals
        <Toggle checked={app.overview!.php_in_path} label="Add the default PHP to your PATH" disabled={!versions.length}
          onchange={async (v) => {
            const ok = !v || (await ask({ title: 'Change your PATH?', body: 'Liberty adds its default PHP folder to your user PATH. New terminals will use it. Switching this off removes it again.', confirm: 'Add to PATH' })) !== null;
            if (ok) act('path', async () => {
              const warning = await api<string | null>('php_in_terminal', { enabled: v });
              toast(warning ?? 'PATH updated; open a new terminal', !!warning);
            });
          }} />
      </span>
      <button class="primary" onclick={() => go('packages', 'php')}>+ Install version</button>
    </div>
  </header>

  <section class="glass card">
    {#if !versions.length}
      <p class="muted">No PHP installed yet.</p>
    {:else}
      <table class="plain">
        <thead><tr><th>Version</th><th>Used by</th><th>Workers</th><th></th></tr></thead>
        <tbody>
          {#each versions as v (v.series)}
            <tr>
              <td><b>{v.version}</b> {#if v.default}<span class="chip">default</span>{/if}</td>
              <td class="small muted">{v.sites.length ? v.sites.map((s) => s + '.test').join(', ') : '—'}</td>
              <td>
                <input type="number" min="1" max="16" value={v.workers} style="width:80px" aria-label="Workers for PHP {v.series}"
                  onchange={(e) => act('php', () => api('php_set_workers', { series: v.series, workers: +e.currentTarget.value })).then(load)} />
              </td>
              <td>
                <div class="row" style="justify-content:flex-end">
                  {#if !v.default}<button class="tiny" onclick={() => act('php', () => api('php_set_default', { series: v.series })).then(load)}>Make default</button>{/if}
                  <button class="tiny" onclick={() => go('settings', 'php:' + v.series)}>Settings</button>
                  <button class="tiny danger" onclick={() => remove(v)}>Remove</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>

  {#if versions.length}
    <section class="glass card col">
      <div class="row between">
        <div class="row">
          <h2 style="margin:0">Extensions</h2>
          <select bind:value={series} onchange={() => loadExtensions().catch((e) => toast(String(e), true))} aria-label="PHP version">
            {#each versions as v}<option value={v.series}>PHP {v.series}</option>{/each}
          </select>
          <span class="muted small">{extensions.filter((e) => e.enabled).length} of {extensions.length} on</span>
        </div>
        <div class="row">
          <input type="search" placeholder="Search extensions" bind:value={search} aria-label="Search extensions" />
          <button onclick={add}>Add file…</button>
        </div>
      </div>
      <div class="extensions">
        {#each shown as e (e.name)}
          <div class="extension">
            <Toggle checked={e.enabled} label={e.name} disabled={e.builtin || e.custom || e.download || app.busy[`ext ${e.name}`]} onchange={(v) => flip(e, v)} />
            <span class="grow mono">{e.name}</span>
            {#if e.builtin}<span class="muted small">built in</span>{/if}
            {#if e.custom}<span class="muted small">custom file</span>{/if}
            {#if e.download}
              <button class="tiny" disabled={app.busy.ext} onclick={() => get(e.name)}>{app.busy.ext ? 'Getting…' : 'Download'}</button>
            {:else}
              <button class="ghost tiny" disabled={!e.enabled} onclick={() => details(e.name)}>Details</button>
            {/if}
          </div>
        {/each}
      </div>
    </section>
  {/if}
</div>

{#if info}
  <Modal title={info.name} wide onclose={() => (info = null)}>
    <div class="col">
      <div><button class="tiny" onclick={() => go('settings', 'php:' + series, info!.name + '.')}>Edit its settings</button></div>
      <pre>{info.text}</pre>
    </div>
  </Modal>
{/if}

<style>
  .extensions { display: grid; gap: 2px 18px; grid-template-columns: repeat(auto-fill, minmax(250px, 1fr)); }
  .extension { display: flex; align-items: center; gap: 10px; padding: 5px 4px; border-bottom: 1px solid var(--stroke); }
</style>
