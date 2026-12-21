<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { ask, toast } from '../../lib/state.svelte';

  type Installed = { name: string; version: string; dev: boolean };
  type Recommended = { name: string; purpose: string; dev: boolean };
  type Found = { name: string; description: string; version: string; note: string };
  type Project = { lang: 'php' | 'rust' | 'go'; installed: Installed[]; recommended: Recommended[] };

  let { name, production }: { name: string; production: boolean } = $props();

  let project = $state<Project | null>(null);
  let query = $state('');
  let found = $state<Found[] | null>(null);
  let searching = $state(false);
  let version = $state('');
  let dev = $state(false);
  let running = $state('');
  let step = $state('');
  let output = $state('');

  const registry = { php: 'Packagist', rust: 'crates.io', go: 'pkg.go.dev' };
  const have = $derived(new Set(project?.installed.map((p) => p.name)));

  async function load() {
    try {
      project = await api('project_packages', { name });
    } catch (e) {
      toast(String(e), true);
    }
  }
  onMount(load);

  async function search(e: Event) {
    e.preventDefault();
    searching = true;
    try {
      found = await api('package_search', { name, query });
    } catch (err) {
      toast(String(err), true);
    }
    searching = false;
  }

  async function change(action: 'add' | 'remove' | 'update', pkg: string, options: { version?: string; dev?: boolean } = {}) {
    const request = { name, action, package: pkg, version: options.version ?? '', dev: options.dev ?? false };
    try {
      const command = await api<string>('package_command', request);
      const body = `Runs ${command} in the project. This changes its files and can run the packages' own scripts.`;
      if ((await ask({ title: `${action === 'add' ? 'Add' : action === 'remove' ? 'Remove' : 'Update'} ${pkg}?`, body, confirm: 'Run it', danger: action === 'remove' })) === null) return;
      running = crypto.randomUUID();
      step = command;
      output = '';
      const ran = await api<{ ok: boolean; output: string }>('package_run', { ...request, run: running });
      output = `${ran.output.trimEnd() || '(no output)'}\n\n${ran.ok ? 'Finished.' : 'Failed.'}`;
    } catch (e) {
      toast(String(e), true);
    }
    running = '';
    load();
  }

  const locked = $derived(!!running || production);
</script>

{#if running || output}
  <section class="glass card col">
    {#if running}
      <div class="row between">
        <span class="mono small" role="status">{step}…</span>
        <button class="danger" onclick={() => api('artisan_stop', { run: running })}>Stop</button>
      </div>
    {:else}
      <pre class="out">{output}</pre>
    {/if}
  </section>
{/if}

{#if !project}
  <p class="muted">Reading the packages…</p>
{:else}
  <section class="glass card col">
    <h2>Find on {registry[project.lang]}</h2>
    <form class="row" onsubmit={search}>
      <input class="grow" type="search" placeholder="Search" aria-label="Search packages" bind:value={query} />
      <input placeholder="Version (optional)" aria-label="Version" bind:value={version} />
      {#if project.lang !== 'go'}<label class="row"><input type="checkbox" bind:checked={dev} /> Only for development</label>{/if}
      <button class="primary" disabled={searching || !query.trim()}>{searching ? 'Searching…' : 'Search'}</button>
    </form>
    {#if found}
      {#if !found.length}
        <p class="muted">Nothing found.</p>
      {:else}
        <ul>
          {#each found as f (f.name)}
            <li>
              <span class="grow"><b class="mono">{f.name}</b> <span class="muted small">{f.version} {f.note}</span><br /><span class="muted small">{f.description}</span></span>
              <button class="tiny" disabled={locked} onclick={() => change('add', f.name, { version, dev })}>{have.has(f.name) ? 'Add again' : 'Add'}</button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
  </section>

  <section class="glass card col">
    <h2>Recommended</h2>
    <ul>
      {#each project.recommended as r (r.name)}
        <li>
          <span class="grow"><b class="mono">{r.name}</b>{#if r.dev} <span class="chip">development</span>{/if}<br /><span class="muted small">{r.purpose}</span></span>
          {#if have.has(r.name)}<span class="chip">added</span>{:else}<button class="tiny" disabled={locked} onclick={() => change('add', r.name, { dev: r.dev })}>Add</button>{/if}
        </li>
      {/each}
    </ul>
  </section>

  <section class="glass card col">
    <h2>In this project <span class="muted small">{project.installed.length}</span></h2>
    <ul>
      {#each project.installed as p (p.name)}
        <li>
          <span class="grow"><b class="mono">{p.name}</b> <span class="muted small">{p.version}</span>{#if p.dev} <span class="chip">{project.lang === 'go' ? 'indirect' : 'development'}</span>{/if}</span>
          <button class="tiny" disabled={locked} onclick={() => change('update', p.name)}>Update</button>
          <button class="tiny danger" disabled={locked} onclick={() => change('remove', p.name, { dev: p.dev })}>Remove</button>
        </li>
      {/each}
    </ul>
    {#if production}<span class="warn small">APP_ENV is production, so Liberty does not change this project.</span>{/if}
  </section>
{/if}

<style>
  h2 { margin: 0; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 12px; padding: 8px 0; border-bottom: 1px solid var(--stroke); }
  li:last-child { border-bottom: 0; }
  .grow { min-width: 0; overflow-wrap: anywhere; }
  .out { max-height: 40vh; overflow: auto; margin: 0; user-select: text; white-space: pre-wrap; }
</style>
