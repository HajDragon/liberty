<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api';
  import Brand from '../lib/Brand.svelte';
  import { act, app, ask, toast } from '../lib/state.svelte';
  import { downloads, install, installing } from '../lib/downloads.svelte';

  type Package = { service: string; version: string; size_mb: number; note: string; installed: boolean; listed: boolean };

  const names: Record<string, string> = { nginx: 'Nginx', php: 'PHP', mysql: 'MySQL', mariadb: 'MariaDB', postgres: 'PostgreSQL', redis: 'Redis', meilisearch: 'Meilisearch', rustfs: 'RustFS', mailpit: 'Mailpit', composer: 'Composer', node: 'Node', go: 'Go', laravel: 'Laravel CLI', cloudflared: 'cloudflared' };
  let packages = $state<Package[]>([]);
  let active = $state<Record<string, string>>({});
  const services = $derived(
    Object.keys(names).sort((a, b) => Number(b === app.focus) - Number(a === app.focus)),
  );

  async function load() {
    try {
      const r = await api('packages');
      packages = r.packages;
      active = r.active;
    } catch (e) {
      toast(String(e), true);
    }
  }
  onMount(load);

  const inUse = (p: Package) =>
    p.service === 'php'
      ? Object.entries(active).some(([id, v]) => id.startsWith('php:') && v === p.version)
      : active[p.service] === p.version;

  async function add(p: Package) {
    if (await install(p.service, p.version)) load();
  }

  async function remove(p: Package) {
    const ok = await ask({ title: `Remove ${names[p.service]} ${p.version}?`, body: 'Program files are deleted. Database data folders are never deleted.', confirm: 'Remove', danger: true });
    if (ok !== null && (await act('package', () => api('uninstall', { service: p.service, version: p.version })))) load();
  }

  async function use(p: Package) {
    const database = ['mysql', 'mariadb', 'postgres'].includes(p.service);
    if (database) {
      const ok = await ask({
        title: `Switch to ${names[p.service]} ${p.version}?`,
        body: 'A different release series starts with its own empty data folder; the old one stays untouched. Back up first, then import into the new server from the Database screen.',
        confirm: 'Switch',
      });
      if (ok === null) return;
    }
    if (await act('package', () => api('use_version', { service: p.service, version: p.version }), `Now using ${p.version}`)) load();
  }
</script>

<div class="col">
  <header>
    <h1>Packages</h1>
    <p class="muted small">Downloaded from each project's official site and checked against a known checksum before installing.</p>
  </header>
  <div class="cards">
    {#each services as service (service)}
      <section class="glass card col">
        <h2 class="row"><Brand name={service} />{names[service]}</h2>
        {#each packages.filter((p) => p.service === service) as p (p.version)}
          {@const key = `${p.service} ${p.version}`}
          <div class="version">
            <div class="row between">
              <span><b>{p.version}</b> {#if p.installed && inUse(p)}<span class="chip">in use</span>{/if}</span>
              <div class="row">
                {#if installing[key]}
                  <span class="small muted">{Math.round((downloads[key] ?? 0) * 100)}%</span>
                {:else if p.installed}
                  {#if !inUse(p) && !['composer', 'node', 'cloudflared'].includes(service)}<button class="tiny" onclick={() => use(p)}>Use</button>{/if}
                  <button class="tiny danger" onclick={() => remove(p)}>Remove</button>
                {:else}
                  <button class="tiny primary" onclick={() => add(p)}>Install · {p.size_mb} MB</button>
                {/if}
              </div>
            </div>
            {#if installing[key]}<progress value={downloads[key] ?? 0} max="1"></progress>{/if}
            {#if p.note}<small class="muted">{p.note}</small>{/if}
          </div>
        {/each}
      </section>
    {/each}
  </div>
</div>

<style>
  .cards { align-items: start; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); }
  .version { border-top: 1px solid var(--stroke); padding-top: 8px; }
  progress { width: 100%; accent-color: var(--accent); }
</style>
