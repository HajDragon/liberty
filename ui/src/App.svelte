<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { api, native, onProgress } from './lib/api';
  import { act, app, checkUpdate, go, installUpdate, refresh } from './lib/state.svelte';
  import { downloads } from './lib/downloads.svelte';
  import Modal from './lib/Modal.svelte';
  import Palette from './lib/Palette.svelte';
  import Toasts from './lib/Toasts.svelte';
  import Dashboard from './screens/Dashboard.svelte';
  import Sites from './screens/Sites.svelte';
  import Laravel from './screens/Laravel.svelte';
  import Php from './screens/Php.svelte';
  import Settings from './screens/Settings.svelte';
  import Database from './screens/Database.svelte';
  import Packages from './screens/Packages.svelte';
  import Logs from './screens/Logs.svelte';
  import Preferences from './screens/Preferences.svelte';

  const pages = [
    ['dashboard', 'Dashboard', 'M4 4h7v7H4zM13 4h7v4h-7zM13 11h7v9h-7zM4 14h7v6H4z'],
    ['sites', 'Sites', 'sites'],
    ['laravel', 'Laravel', 'laravel'],
    ['database', 'Database', 'database'],
    ['php', 'PHP', 'php'],
    ['settings', 'Servers', 'servers'],
    ['packages', 'Packages', 'packages'],
    ['logs', 'Logs', 'logs'],
    ['preferences', 'Preferences', 'preferences'],
  ];

  let typed = $state('');
  let palette = $state(false);
  let input = $state('');
  const dark = matchMedia('(prefers-color-scheme: dark)');
  let systemDark = $state(dark.matches);

  // Derived, so the 2.5 s refresh only touches the window when the choice changes.
  const choice = $derived(app.overview?.appearance ?? 'white');
  const background = $derived(app.overview?.background ?? '');
  const photo = $derived(background === 'custom' ? app.photo : background && `/wallpapers/${background}.webp`);

  $effect(() => {
    document.documentElement.dataset.theme = choice === 'system' ? (systemDark ? 'dark' : 'light') : choice;
  });
  $effect(() => {
    document.documentElement.toggleAttribute('data-photo', !!photo);
  });
  // Fetched once, not with every refresh: it is a large string.
  $effect(() => {
    if (background === 'custom' && !app.photo) api<string | null>('photo').then((p) => (app.photo = p ?? ''));
  });
  // The see-through window backdrop must match the app, not follow Windows on its own.
  $effect(() => {
    if (native) getCurrentWindow().setTheme(choice === 'system' ? null : choice === 'dark' || choice === 'black' ? 'dark' : 'light');
  });

  $effect(() => {
    typed = '';
    input = app.dialog?.input?.value ?? '';
  });

  onMount(() => {
    if (native) document.documentElement.classList.add('native');
    const change = () => (systemDark = dark.matches);
    dark.addEventListener('change', change);
    onProgress((p) => (downloads[`${p.service} ${p.version}`] = p.total ? p.done / p.total : 0));
    refresh();
    const timer = setInterval(() => document.visibilityState === 'visible' && refresh(), 2500);
    checkUpdate();
    const updates = setInterval(() => checkUpdate(), 6 * 60 * 60 * 1000);
    return () => { clearInterval(updates); clearInterval(timer); dark.removeEventListener('change', change); };
  });

  const running = $derived(app.overview?.services.filter((s) => s.state === 'running').length ?? 0);
</script>

<svelte:window onkeydown={(e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k' && !app.dialog) {
    e.preventDefault();
    palette = !palette;
  }
}} />

<div class="backdrop" aria-hidden="true" style:background-image={photo ? `linear-gradient(var(--veil), var(--veil)), url("${photo}")` : null}>
  {#if !photo && choice !== 'white' && choice !== 'black'}<i></i><i></i><i></i>{/if}
</div>

<div class="shell">
  <nav class="glass" aria-label="Main">
    <div class="brand">
      {#if choice === 'white' || choice === 'black'}
        <!-- The shapes of public/icon.svg, in the theme's own two colours. -->
        <svg viewBox="0 0 512 512" width="30" height="30" aria-hidden="true">
          <rect x="24" y="24" width="464" height="464" rx="120" style="fill:var(--text)" />
          <g style="fill:var(--solid)">
            <path d="M262 62c8 46 74 70 74 134 0 45-36 74-80 74s-80-29-80-74c0-34 20-56 38-74 2 22 10 36 24 42-8-46 2-76 24-102z" />
            <rect x="152" y="292" width="208" height="42" rx="21" />
            <rect x="174" y="348" width="164" height="42" rx="21" opacity=".8" />
            <rect x="196" y="404" width="120" height="42" rx="21" opacity=".6" />
          </g>
        </svg>
      {:else}<img src="/icon.svg" alt="" width="30" height="30" />{/if}
      <span>Liberty</span>
    </div>
    {#each pages as [id, label, path]}
      <button class="ghost" class:on={app.page === id} aria-current={app.page === id ? 'page' : undefined} aria-label={label} title={label} onclick={() => go(id)}>
        {#if id === 'dashboard'}
          <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round"><path d={path} /></svg>
        {:else}<i class="icon" aria-hidden="true" style:mask-image={`url(/icons/${path}.svg)`}></i>
        {/if}
        <span>{label}</span>
      </button>
    {/each}
    <div class="grow"></div>
    <button class="ghost" aria-label="Commands (Ctrl+K)" title="Commands (Ctrl+K)" onclick={() => (palette = true)}>
      <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l4 4" /></svg>
      <span>Ctrl+K</span>
    </button>
    <p class="muted small status"><i class:live={running > 0}></i>{running} running</p>
  </nav>

  <main>
    {#if app.update?.newer && !app.updateDismissed}
      <section class="glass card row between banner" role="status">
        <span class="grow">Liberty {app.update.latest} is released. Do you want to update?
          {#if app.busy.update}<span class="muted small">Downloading {Math.round((downloads[`liberty ${app.update.latest}`] ?? 0) * 100)}%</span>{/if}</span>
        <button class="primary" disabled={app.busy.update} onclick={installUpdate}>Update</button>
        <button class="ghost" aria-label="Close" title="Close" onclick={() => (app.updateDismissed = true)}>✕</button>
      </section>
    {/if}
    {#if app.overview?.hosts_pending}
      {@const missing = app.overview.hosts_missing}
      <section class="glass card row between banner" role="alert">
        <span class="grow"><b class="warn">!</b>
          {#if missing.length}<b>{missing.join(', ')}</b>: not in the hosts file yet, so {missing.length === 1 ? 'this site' : 'these sites'} will not load.
          {:else}The hosts file still lists sites that are gone.{/if}</span>
        <button class="primary" disabled={app.busy.hosts} onclick={() => act('hosts', () => api('sync_hosts'), 'Hosts file updated')}>Update hosts file</button>
      </section>
    {/if}
    {#if !app.overview}
      <p class="muted">Loading…</p>
    {:else if app.page === 'dashboard'}<Dashboard />
    {:else if app.page === 'sites'}<Sites />
    {:else if app.page === 'laravel'}<Laravel />
    {:else if app.page === 'database'}<Database />
    {:else if app.page === 'php'}<Php />
    {:else if app.page === 'settings'}<Settings />
    {:else if app.page === 'packages'}<Packages />
    {:else if app.page === 'logs'}<Logs />
    {:else}<Preferences />
    {/if}
  </main>
</div>

<Toasts />

{#if palette}<Palette {pages} onclose={() => (palette = false)} />{/if}

{#if app.dialog}
  {@const d = app.dialog}
  <Modal title={d.title} onclose={() => d.done(null)}>
    <form class="col" onsubmit={(e) => { e.preventDefault(); if (!d.type || typed === d.type) d.done(input); }}>
      <p>{d.body}</p>
      {#if d.code}<pre class="glass card">{d.code}</pre>{/if}
      {#if d.input}
        <!-- svelte-ignore a11y_autofocus -->
        <label class="col">{d.input.label}<input autofocus type={d.input.password ? 'password' : 'text'} bind:value={input} /></label>
      {/if}
      {#if d.type}
        <label class="col"><span>Type <b>{d.type}</b> to confirm</span><!-- svelte-ignore a11y_autofocus -->
        <input autofocus bind:value={typed} autocomplete="off" /></label>
      {/if}
      <div class="row" style="justify-content:flex-end">
        <button type="button" onclick={() => d.done(null)}>Cancel</button>
        <button type="submit" class={d.danger ? 'danger' : 'primary'} disabled={!!d.type && typed !== d.type}>{d.confirm}</button>
      </div>
    </form>
  </Modal>
{/if}

<style>
  .banner { position: sticky; top: 0; z-index: 2; margin-bottom: 12px; backdrop-filter: blur(20px); }
  .backdrop { position: fixed; inset: 0; z-index: -1; background-color: var(--tint); background-size: cover; background-position: center; overflow: hidden; }
  .backdrop i { position: absolute; border-radius: 50%; filter: blur(80px); animation: drift 28s ease-in-out infinite alternate; }
  .backdrop i:nth-child(1) { width: 46vw; height: 46vw; left: -10vw; top: -16vw; background: var(--blob-a); }
  .backdrop i:nth-child(2) { width: 40vw; height: 40vw; right: -12vw; top: 30vh; background: var(--blob-b); animation-delay: -9s; }
  .backdrop i:nth-child(3) { width: 30vw; height: 30vw; left: 30vw; bottom: -18vw; background: var(--blob-c); animation-delay: -17s; }
  @keyframes drift { to { transform: translate(5vw, 6vh) scale(1.12); } }

  .shell { display: grid; grid-template-columns: 188px minmax(0, 1fr); gap: 14px; padding: 12px; height: 100%; }
  nav { display: flex; flex-direction: column; gap: 3px; padding: 14px 10px; min-height: 0; overflow: auto; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 0 8px 14px; font-size: 19px; font-weight: 700; }
  nav button { justify-content: flex-start; gap: 11px; border-radius: 12px; min-height: 38px; flex: none; }
  .icon { width: 20px; height: 20px; margin: 0 -1px; flex: none; background: currentColor; mask: center / contain no-repeat; }
  nav button.on { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
  .status { display: flex; align-items: center; gap: 8px; padding: 0 10px; margin: 0; }
  .status i { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); }
  .status i.live { background: var(--ok); box-shadow: 0 0 10px var(--ok); }
  main { min-height: 0; overflow: auto; padding: 8px 6px 8px 2px; }


  @media (max-width: 1050px) {
    .shell { grid-template-columns: 62px minmax(0, 1fr); }
    nav span, .brand span, .status { display: none; }
    nav button { justify-content: center; }
  }
</style>
