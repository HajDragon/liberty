<script lang="ts">
  import { api } from '../lib/api';
  import Brand from '../lib/Brand.svelte';
  import { act, app, go, toast, type Service } from '../lib/state.svelte';
  import { downloads, install, installing } from '../lib/downloads.svelte';
  import Toggle from '../lib/Toggle.svelte';

  const o = $derived(app.overview!);
  const installed = $derived(o.services.filter((s) => s.installed));
  const missing = $derived(['nginx', 'php', 'mysql'].filter((id) => !installed.some((s) => s.id === id || s.id.startsWith(id + ':'))));

  async function all(method: 'start_all' | 'stop_all') {
    await act(method, async () => {
      const errors = await api<string[]>(method);
      errors.forEach((e) => toast(e, true));
    });
  }

  async function installDefaults() {
    const { packages } = await api('packages');
    const wanted = { nginx: '1.30.8', php: '8.5.13', mysql: '8.4.13' } as Record<string, string>;
    for (const service of missing) {
      const found = packages.find((p: any) => p.service === service && p.version === wanted[service]);
      if (found && !(await install(service, found.version))) return;
    }
  }

  const control = (s: Service, method: string) => act(s.id, () => api(method, { id: s.id }));
  const busy = (s: Service) => app.busy[s.id] || s.state === 'starting' || s.state === 'stopping';
</script>

<div class="col">
  <header class="row between">
    <div>
      <h1>Dashboard</h1>
      <p class="muted small">{o.root}</p>
    </div>
    <div class="row">
      <button class="primary" disabled={app.busy.start_all || !installed.length} onclick={() => all('start_all')}>▶ Start all</button>
      <button disabled={app.busy.stop_all} onclick={() => all('stop_all')}>■ Stop all</button>
      <button onclick={() => act('open', () => api('open', { what: 'terminal' }))}>Terminal</button>
    </div>
  </header>

  {#if !o.vc_runtime}
    <section class="glass card row between">
      <div class="grow">
        <h3>Microsoft Visual C++ runtime is missing</h3>
        <p class="muted small">PHP and the databases will not start without it. Install the x64 package from Microsoft.</p>
      </div>
      <button onclick={() => act('open', () => api('open', { what: 'vcredist' }))}>Open Microsoft's page</button>
    </section>
  {/if}

  {#if missing.length}
    <section class="glass card row between">
      <div class="grow">
        <h2>Set up the default stack</h2>
        <p class="muted">Downloads {missing.join(', ')} from the official sites and checks each file before installing.</p>
        {#each Object.keys(installing) as key}
          <div class="small">{key}<progress value={downloads[key] ?? 0} max="1"></progress></div>
        {/each}
      </div>
      <button class="primary" disabled={Object.keys(installing).length > 0} onclick={installDefaults}>
        {Object.keys(installing).length ? 'Installing…' : 'Install'}
      </button>
    </section>
  {/if}

  {#if o.hosts_pending}
    <section class="glass card row between">
      <div class="grow">
        <h3>.test names need updating</h3>
        <p class="muted small">Windows will ask for permission to edit the hosts file. Only Liberty's own lines change.</p>
      </div>
      <button disabled={app.busy.hosts} onclick={() => act('hosts', () => api('sync_hosts'), 'Hosts file updated')}>Update hosts file</button>
    </section>
  {/if}

  <div class="cards">
    {#each o.services as s (s.id)}
      {#if s.installed}
        <article class="glass card col service {s.state}">
          <div class="row between">
            <div class="row"><i class="dot" aria-hidden="true"></i><Brand name={s.id.split(':')[0]} /><h2>{s.label}</h2></div>
            {#if !s.id.startsWith('php:')}
              <Toggle checked={s.enabled} label="Include {s.label} in Start all" onchange={(v) => act(s.id, () => api('enable', { id: s.id, enabled: v }))} />
            {/if}
          </div>
          <p class="muted small">{s.version} · port {s.port}{s.pid ? ` · PID ${s.pid}` : ''}<br /><span class="state">{busy(s) ? 'working…' : s.state}</span></p>
          {#if s.message}<pre class="message">{s.message}</pre>{/if}
          <div class="row">
            {#if s.state === 'running'}
              <button class="tiny" disabled={busy(s)} onclick={() => control(s, 'stop')}>Stop</button>
              <button class="tiny" disabled={busy(s)} onclick={() => control(s, 'restart')}>Restart</button>
              {#if s.message}
                <button class="tiny danger" disabled={busy(s)} onclick={() => act(s.id, () => api('stop', { id: s.id, force: true }))}>Force stop</button>
              {/if}
            {:else}
              <button class="tiny primary" disabled={busy(s)} onclick={() => control(s, 'start')}>Start</button>
            {/if}
            {#if s.id === 'mailpit'}
              <button class="tiny" disabled={s.state !== 'running'} onclick={() => act('open', () => api('open', { what: 'mailpit' }))}>Inbox</button>
            {:else if s.id === 'rustfs'}
              <button class="tiny" disabled={s.state !== 'running'} onclick={() => act('open', () => api('open', { what: 'rustfs' }))}>Console</button>
            {:else if !['redis', 'meilisearch'].includes(s.id)}
              <button class="tiny ghost" onclick={() => go('settings', s.id)}>Configure</button>
            {/if}
            {#if ['mysql', 'mariadb', 'postgres'].includes(s.id)}
              <button class="tiny ghost" disabled={s.state !== 'running'} onclick={() => go('database', s.id)}>Browse</button>
            {/if}
          </div>
        </article>
      {/if}
    {/each}
  </div>

  <section class="glass card">
    <div class="row between">
      <h2>Sites</h2>
      <button class="tiny" onclick={() => go('sites')}>Manage</button>
    </div>
    {#if !o.sites.length}
      <p class="muted">Add a folder to <code>www</code> or create a project to get a <code>.test</code> address.</p>
    {:else}
      <div class="row">
        {#each o.sites as site}
          <button onclick={() => act('open', () => api('open', { what: 'site', name: site.name }))}>{site.name}.test ↗</button>
        {/each}
      </div>
    {/if}
  </section>
</div>

<style>
  .service { gap: 8px; }
  .service h2 { margin: 0; }
  .service p { margin: 0; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--muted); }
  .running .dot { background: var(--ok); box-shadow: 0 0 12px var(--ok); }
  .failed .dot { background: var(--danger); }
  .starting .dot, .stopping .dot { background: var(--warn); }
  .failed .state { color: var(--danger); }
  .message { max-height: 110px; overflow: auto; color: var(--danger); }
  progress { width: 100%; accent-color: var(--accent); }
</style>
