<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, app } from '../../lib/state.svelte';
  import Toggle from '../../lib/Toggle.svelte';

  type Request = { at: number; method: string; path: string; status: number; ms: number };
  type Route = { method: string; path: string; count: number; p50: number; p95: number };
  type Timing = { enabled: boolean; total: number; errors: number; p50: number; p95: number; histogram: number[]; throughput: number[]; from: number; to: number; routes: Route[]; recent: Request[] };

  let { name }: { name: string } = $props();

  const RANGES: [number, string][] = [[15, '15 min'], [60, '1 hour'], [1440, '24 hours'], [0, 'All']];
  const BARS = ['<25ms', '<50ms', '<100ms', '<250ms', '<500ms', '<1s', '>1s'];

  let minutes = $state(60);
  let list = $state<'routes' | 'recent'>('recent');
  let timing = $state<Timing | null>(null);
  let problem = $state('');

  async function load() {
    const asked = minutes;
    try {
      const got = await api<Timing>('timing', { name, minutes: asked });
      // An answer for a range that is no longer chosen is dropped.
      if (asked === minutes) timing = got;
      problem = '';
    } catch (e) {
      problem = String(e);
    }
  }

  onMount(() => {
    load();
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 2000);
    return () => clearInterval(timer);
  });

  async function record(on: boolean) {
    await act('timing', () => api('set_timing', { enabled: on }));
    load();
  }

  const speed = (ms: number) => (ms < 100 ? 'ok' : ms < 500 ? 'warn' : 'slow');
  const time = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`);
  const clock = (at: number) => new Date(at * 1000).toLocaleTimeString();
  const tallest = $derived(Math.max(1, ...(timing?.histogram ?? [])));
  const busiest = $derived(Math.max(1, ...(timing?.throughput ?? [])));
  const line = $derived((timing?.throughput ?? []).map((n, i, all) => `${(i / Math.max(1, all.length - 1)) * 100},${40 - (n / busiest) * 38}`).join(' '));
  const slowest = $derived(timing?.routes.slice(0, 5) ?? []);
</script>

<section class="glass card row between">
  <div class="segmented" role="group" aria-label="Time range">
    {#each RANGES as [value, label] (value)}
      <button class:on={minutes === value} aria-pressed={minutes === value} onclick={() => { minutes = value; load(); }}>{label}</button>
    {/each}
  </div>
  {#if timing}
    <span class="grow small muted">{timing.total} requests · typical {time(timing.p50)} · 95% under {time(timing.p95)} · {timing.errors} server {timing.errors === 1 ? 'error' : 'errors'}</span>
    <span class="row small">Record timing <Toggle checked={timing.enabled} label="Record request timing for all sites" disabled={app.busy.timing} onchange={record} /></span>
  {/if}
</section>

{#if problem}<section class="glass card"><p class="warn">{problem}</p></section>{/if}

{#if timing && !timing.total}
  <section class="glass card">
    <p class="muted">{timing.enabled ? 'No requests in this time. Open the site and they appear here. Nginx must have been restarted since timing was added.' : 'Timing is off.'}</p>
  </section>
{:else if timing}
  <div class="pair">
    <section class="glass card col">
      <h2>Response time</h2>
      <div class="histogram">
        {#each timing.histogram as count, i (i)}
          <div title="{count} requests">
            <i class={i < 3 ? 'ok' : i < 5 ? 'warn' : 'slow'} style:height="{(count / tallest) * 90}px"></i>
            <span class="small muted">{BARS[i]}</span>
          </div>
        {/each}
      </div>
    </section>
    <section class="glass card col">
      <h2>Throughput</h2>
      <svg viewBox="0 0 100 40" preserveAspectRatio="none" role="img" aria-label="Requests over time, at most {busiest} in one step">
        <polygon points="0,40 {line} 100,40" />
        <polyline points={line} />
      </svg>
      <div class="row between small muted"><span>{clock(timing.from)}</span><span>peak {busiest}</span><span>{clock(timing.to)}</span></div>
    </section>
  </div>

  <section class="glass card col">
    <h2>Slowest routes</h2>
    {#each slowest as r (r.method + r.path)}
      <div class="route">
        <span class="chip">{r.method}</span>
        <span class="mono path" title={r.path}>{r.path}</span>
        <span class="bar"><i class={speed(r.p95)} style:width="{(r.p95 / Math.max(1, slowest[0].p95)) * 100}%"></i></span>
        <b class="{speed(r.p95)}-text">{time(r.p95)}</b>
      </div>
    {/each}
  </section>

  <section class="glass card col">
    <div class="segmented" role="group" aria-label="List">
      <button class:on={list === 'recent'} aria-pressed={list === 'recent'} onclick={() => (list = 'recent')}>Recent requests</button>
      <button class:on={list === 'routes'} aria-pressed={list === 'routes'} onclick={() => (list = 'routes')}>Routes</button>
    </div>
    <table class="plain">
      {#if list === 'recent'}
        <thead><tr><th>Time</th><th>Method</th><th>Path</th><th>Status</th><th>Took</th></tr></thead>
        <tbody>
          {#each timing.recent as r}
            <tr><td class="muted">{clock(r.at)}</td><td>{r.method}</td><td class="mono">{r.path}</td><td class:slow-text={r.status >= 500}>{r.status}</td><td class="{speed(r.ms)}-text">{time(r.ms)}</td></tr>
          {/each}
        </tbody>
      {:else}
        <thead><tr><th>Method</th><th>Route</th><th>Requests</th><th>Typical</th><th>95% under</th></tr></thead>
        <tbody>
          {#each timing.routes as r (r.method + r.path)}
            <tr><td>{r.method}</td><td class="mono">{r.path}</td><td>{r.count}</td><td>{time(r.p50)}</td><td class="{speed(r.p95)}-text">{time(r.p95)}</td></tr>
          {/each}
        </tbody>
      {/if}
    </table>
  </section>
{/if}

<style>
  .pair { display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 12px; }
  .histogram { display: grid; grid-template-columns: repeat(7, 1fr); gap: 6px; align-items: end; }
  .histogram div { display: flex; flex-direction: column; align-items: center; justify-content: flex-end; gap: 4px; }
  .histogram i { width: 100%; min-height: 2px; border-radius: 4px 4px 0 0; }
  svg { width: 100%; height: 90px; }
  polygon { fill: var(--accent-soft); }
  polyline { fill: none; stroke: var(--accent); stroke-width: 1.5; vector-effect: non-scaling-stroke; }
  .route { display: grid; grid-template-columns: 56px minmax(0, 1fr) minmax(0, 2fr) 70px; gap: 10px; align-items: center; }
  .route b { text-align: right; }
  .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar i { display: block; height: 6px; border-radius: 3px; }
  i.ok { background: var(--ok); }
  i.warn { background: var(--warn); }
  i.slow { background: var(--danger); }
  .ok-text { color: var(--ok); }
  .warn-text { color: var(--warn); }
  .slow-text { color: var(--danger); }
  td.mono { word-break: break-all; }
</style>
