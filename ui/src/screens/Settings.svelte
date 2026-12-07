<script lang="ts">
  import { api } from '../lib/api';
  import { act, app, ask, toast } from '../lib/state.svelte';
  import Code from '../lib/Code.svelte';
  import Toggle from '../lib/Toggle.svelte';

  type Option = { key: string; label: string; group: string; kind: string; default: string; help: string; choices?: string[] };
  type Directive = { name: string; value: string; help: string };

  const services = $derived(app.overview!.services.filter((s) => !['mailpit', 'redis', 'meilisearch', 'rustfs'].includes(s.id) && s.installed));
  let id = $state(app.focus || '');
  let tab = $state<'common' | 'all' | 'custom' | 'generated'>(app.query ? 'all' : 'common');
  let schema = $state<Record<string, Option[]>>({});
  let saved = $state<Record<string, string>>({});
  let values = $state<Record<string, string>>({});
  let port = $state(0);
  let savedPort = $state(0);
  let takeover = $state(false);
  let hasPassword = $state(false);
  let custom = $state('');
  let savedCustom = $state('');
  let generated = $state('');
  let directives = $state<Directive[]>([]);
  let search = $state(app.query);
  let newKey = $state('');

  const isPhp = $derived(id.startsWith('php:'));
  const isDatabase = $derived(['mysql', 'mariadb', 'postgres'].includes(id));
  const kind = $derived(isPhp ? 'php' : id === 'mariadb' ? 'mysql' : id);
  const options = $derived(schema[kind] ?? []);
  const groups = $derived([...new Set(options.map((o) => o.group))]);
  const dirty = $derived(JSON.stringify(values) !== JSON.stringify(saved) || port !== savedPort);
  const running = $derived(services.find((s) => s.id === id)?.state === 'running');
  const matches = $derived(
    directives.filter((d) => (d.name + d.help).toLowerCase().includes(search.toLowerCase())).slice(0, 200),
  );

  // Custom files are read after the generated one, so their lines win.
  const norm = (key: string) => key.replaceAll('-', '_');
  const overridden = $derived(
    new Set(savedCustom.split('\n').map((line) => norm(line.match(/^\s*([A-Za-z_][\w.\-]*)[\s=]/)?.[1] ?? ''))),
  );

  $effect(() => {
    if (!services.some((s) => s.id === id) && services.length) id = services[0].id;
  });
  $effect(() => {
    if (id) load(id);
  });

  async function load(target: string) {
    try {
      schema = await api('schema');
      const c = await api('config', { id: target });
      if (target !== id) return;
      saved = { ...c.values };
      values = { ...c.values };
      port = savedPort = c.port ?? 0;
      takeover = c.takeover ?? false;
      hasPassword = c.has_password ?? false;
      custom = savedCustom = await api('read_custom', { id: target });
      generated = await api('read_generated', { id: target });
      directives = [];
      if (tab === 'all') loadDirectives();
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function loadDirectives() {
    try {
      if (isPhp) {
        const all = await api<Record<string, string>>('php_directives', { series: id.slice(4) });
        directives = Object.entries(all).map(([name, value]) => ({ name, value, help: '' }));
      } else if (isDatabase && running) {
        directives = await api('variables', { engine: id });
      }
    } catch (e) {
      toast(String(e), true);
    }
  }

  function set(option: Option | null, key: string, value: string) {
    const next = { ...values };
    // A value equal to the default is not stored, so later defaults still apply.
    if (value === '' || value === option?.default) delete next[key];
    else next[key] = value;
    values = next;
  }

  const on = (v: string) => ['1', 'on', 'true', 'yes'].includes(v.toLowerCase());
  const flip = (o: Option, v: boolean) => {
    const pair = ['1', '0'].includes(o.default) ? ['1', '0'] : /^[A-Z]/.test(o.default) ? ['On', 'Off'] : ['on', 'off'];
    set(o, o.key, v ? pair[0] : pair[1]);
  };

  async function save() {
    const target = id;
    // A setting added but never given a value is dropped.
    const filled = Object.fromEntries(Object.entries($state.snapshot(values)).filter(([, v]) => v.trim()));
    const args = { id: target, values: filled,port: isPhp ? null : port, takeover: isPhp ? null : takeover };
    if (await act('config', () => api('save_config', args), 'Saved and applied')) load(target);
  }

  async function saveCustom() {
    if (await act('config', () => api('write_custom', { id, content: custom }), 'Saved and applied')) load(id);
  }

  async function password() {
    const value = await ask({
      title: 'Administrator password',
      body: `Sets the ${id === 'postgres' ? 'postgres' : 'root'} password. Leave empty to allow connections from this PC without one. Update your projects' settings to match.`,
      confirm: 'Set password',
      input: { label: 'New password', value: '', password: true },
    });
    if (value !== null && (await act('config', () => api('set_admin_password', { engine: id, password: value }), 'Password updated'))) load(id);
  }

  async function remember() {
    const value = await ask({
      title: 'Enter the current password',
      body: 'Use this if the server already has a password Liberty does not know, for example after moving to another PC.',
      confirm: 'Remember',
      input: { label: 'Current password', value: '', password: true },
    });
    if (value !== null) await act('config', () => api('remember_password', { engine: id, password: value }), 'Password remembered');
  }
</script>

<div class="col page">
  <header class="row between">
    <div><h1>Servers</h1><p class="muted small">Every change is checked by the server itself before it applies.</p></div>
    <div class="segmented" role="tablist" aria-label="Service">
      {#each services as s}
        <button role="tab" aria-selected={id === s.id} class:on={id === s.id} onclick={() => (id = s.id)}>{s.label}</button>
      {/each}
    </div>
  </header>

  {#if !services.length}
    <section class="glass card"><p class="muted">Install a server on the Packages screen first.</p></section>
  {:else}
    <div class="row between">
      <div class="segmented" role="tablist" aria-label="View">
        {#each [['common', 'Common'], ['all', 'All settings'], ['custom', 'Custom file'], ['generated', 'Generated file']] as [key, label]}
          <button role="tab" aria-selected={tab === key} class:on={tab === key}
            onclick={() => { tab = key as typeof tab; if (key === 'all' && !directives.length) loadDirectives(); }}>{label}</button>
        {/each}
      </div>
      <div class="row">
        {#if isDatabase}
          <span class="small muted">{hasPassword ? 'Password set' : 'No password'}</span>
          <button disabled={!running} onclick={password}>Set password…</button>
          <button class="ghost" disabled={!running} onclick={remember}>I already have one…</button>
        {/if}
        {#if tab === 'common' || tab === 'all'}
          <button disabled={!dirty} onclick={() => { values = { ...saved }; port = savedPort; }}>Discard</button>
          <button class="primary" disabled={!dirty || app.busy.config} onclick={save}>{app.busy.config ? 'Applying…' : 'Save and apply'}</button>
        {/if}
      </div>
    </div>

    {#if tab === 'common'}
      <div class="groups">
        {#if !isPhp}
          <section class="glass card">
            <h2>Network</h2>
            <label class="option">
              <span>Port<small class="muted">Listens on this PC only.</small></span>
              <input type="number" min="1" max="65535" bind:value={port} />
            </label>
            {#if id === 'nginx'}
              <label class="option">
                <span>HTTPS port<small class="muted">Applies immediately.</small></span>
                <input type="number" min="1" max="65535" value={app.overview!.https_port}
                  onchange={(e) => act('config', () => api('set_https_port', { port: +e.currentTarget.value }), 'HTTPS port changed')} />
              </label>
              <div class="option">
                <span>I manage nginx.conf myself<small class="muted">Liberty stops rewriting the main file.</small></span>
                <Toggle checked={takeover} label="Manage nginx.conf myself"
                  onchange={(v) => { takeover = v; act('config', () => api('save_config', { id, values: $state.snapshot(saved), port: savedPort, takeover: v })); }} />
              </div>
            {/if}
          </section>
        {/if}
        {#each groups as group}
          <section class="glass card">
            <h2>{group}</h2>
            {#each options.filter((o) => o.group === group) as o (o.key)}
              {@const v = values[o.key] ?? o.default}
              <div class="option">
                <span>{o.label}{#if o.key in values}<i class="mark" title="Changed from the default"></i>{/if}<small class="muted">{o.help}</small>{#if overridden.has(norm(o.key))}<small class="warn">Your custom file also sets this, and wins.</small>{/if}</span>
                {#if o.kind === 'bool'}
                  <Toggle checked={on(v)} label={o.label} onchange={(x) => flip(o, x)} />
                {:else if o.kind === 'enum'}
                  <select value={v} aria-label={o.label} onchange={(e) => set(o, o.key, e.currentTarget.value)}>
                    {#each o.choices ?? [] as c}<option value={c}>{c}</option>{/each}
                  </select>
                {:else}
                  <input type={o.kind === 'int' ? 'number' : 'text'} value={v} aria-label={o.label} onchange={(e) => set(o, o.key, e.currentTarget.value)} />
                {/if}
              </div>
            {/each}
          </section>
        {/each}
      </div>
    {:else if tab === 'all'}
      <section class="glass card col">
        <div class="row">
          <input class="grow" type="search" bind:value={search} placeholder="Search all settings" aria-label="Search all settings" />
          <input bind:value={newKey} placeholder="setting_name" aria-label="Setting to add" />
          <button disabled={!newKey} onclick={() => { values = { ...values, [newKey]: values[newKey] ?? ' ' }; newKey = ''; }}>Add setting</button>
        </div>
        {#if Object.keys(values).length}
          <h3>Your changes</h3>
          {#each Object.keys(values) as key (key)}
            <div class="row">
              <code class="grow">{key}</code>
              <input value={values[key].trim()} aria-label={key} onchange={(e) => set(null, key, e.currentTarget.value)} />
              <button class="ghost tiny danger" aria-label="Remove {key}" onclick={() => set(null, key, '')}>✕</button>
            </div>
          {/each}
        {/if}
        {#if id === 'nginx'}
          <p class="muted">Nginx has no list of its settings. Add directives by name here, or write them in the custom file.</p>
        {:else if isDatabase && !running}
          <p class="muted">Start the server to list everything it reports.</p>
        {:else}
          <table class="plain">
            <tbody>
              {#each matches as d (d.name)}
                <tr>
                  <td><code>{d.name}</code>{#if d.help}<br /><small class="muted">{d.help}</small>{/if}</td>
                  <td class="mono muted value">{d.value}</td>
                  <td><button class="tiny" onclick={() => (values = { ...values, [d.name]: d.value.split(' ')[0] || ' ' })}>Change</button></td>
                </tr>
              {/each}
            </tbody>
          </table>
          <p class="muted small">Showing {matches.length} of {directives.length}.</p>
        {/if}
      </section>
    {:else if tab === 'custom'}
      <section class="glass card col editor">
        <div class="row between">
          <span class="muted small">Your own lines. Liberty never rewrites this file; a rejected save is undone.</span>
          <button class="primary" disabled={custom === savedCustom || app.busy.config} onclick={saveCustom}>Save and apply</button>
        </div>
        <div class="grow"><Code bind:value={custom} label="Custom configuration" /></div>
      </section>
    {:else}
      <section class="glass card col editor">
        <span class="muted small">Written by Liberty from your settings. Read only.</span>
        <div class="grow">{#key id + generated}<Code value={generated} readonly label="Generated configuration" />{/key}</div>
      </section>
    {/if}
  {/if}
</div>

<style>
  .page { min-height: 100%; }
  .groups { columns: 360px; column-gap: 14px; }
  .groups section { break-inside: avoid; margin-bottom: 14px; }
  .option { display: flex; align-items: center; justify-content: space-between; gap: 14px; padding: 8px 0; border-bottom: 1px solid var(--stroke); }
  .option:last-child { border-bottom: 0; }
  .option > span { display: flex; flex-direction: column; min-width: 0; }
  .option input, .option select { width: 150px; flex: none; }
  .mark { position: absolute; width: 6px; height: 6px; margin: 6px 0 0 -11px; border-radius: 50%; background: var(--accent); }
  .editor { flex: 1; min-height: 420px; }
  .value { max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
