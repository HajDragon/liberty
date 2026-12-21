<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, app } from '../../lib/state.svelte';
  import Toggle from '../../lib/Toggle.svelte';

  type Dump = { at: number; kind: string; file: string; line: number; source: string; text: string };

  let { name }: { name: string } = $props();

  let dumps = $state<{ enabled: boolean; entries: Dump[] } | null>(null);
  let problem = $state('');

  async function load() {
    try {
      dumps = await api('dumps', { name });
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
    await act('dumps', () => api('set_dumps', { enabled: on }));
    load();
  }

  async function clear() {
    await act('dumps', () => api('dumps_clear'));
    load();
  }
</script>

<section class="glass card row between">
  <span class="grow small muted">Every dump() and dd() this project runs, from pages, background requests, jobs and commands.</span>
  {#if dumps}
    <span class="row small">Record dumps <Toggle checked={dumps.enabled} label="Record dump() and dd() for all sites" disabled={app.busy.dumps} onchange={record} /></span>
    <button class="tiny" disabled={!dumps.entries.length} onclick={clear}>Clear all</button>
  {/if}
</section>

{#if problem}<section class="glass card"><p class="warn">{problem}</p></section>{/if}

{#if dumps && !dumps.entries.length}
  <section class="glass card">
    <p class="muted">{dumps.enabled ? 'Nothing yet. Call dump() in your code and it appears here.' : 'Recording is off. Turning it on restarts PHP; restart the queue and scheduler too.'}</p>
  </section>
{:else if dumps}
  {#each dumps.entries as d}
    <section class="glass card col">
      <div class="row between small">
        <span class="row"><span class="chip">{d.kind}</span><b>{d.source}</b><span class="mono muted">{d.file}:{d.line}</span></span>
        <span class="muted">{new Date(d.at * 1000).toLocaleTimeString()}</span>
      </div>
      <pre>{d.text}</pre>
    </section>
  {/each}
{/if}

<style>
  pre { margin: 0; max-height: 320px; overflow: auto; white-space: pre-wrap; word-break: break-word; }
</style>
