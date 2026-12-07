<script lang="ts">
  import { api, pickSave } from '../../lib/api';
  import { act, ask, toast } from '../../lib/state.svelte';
  import Code from '../../lib/Code.svelte';
  import Grid from '../../lib/Grid.svelte';
  import type { Ctx, Grid as Result } from './common';

  let { ctx, schema, text = $bindable('') }: { ctx: Ctx; schema: Record<string, string[]>; text?: string } = $props();

  type Saved = { name: string; sql: string };
  const read = <T,>(key: string): T[] => {
    try {
      return JSON.parse(localStorage.getItem(key) ?? '[]');
    } catch {
      return [];
    }
  };

  let results = $state<Result[]>([]);
  let shown = $state(0);
  let error = $state('');
  let running = $state('');
  let ran = $state('');
  let history = $state<string[]>(read('liberty.history'));
  let saved = $state<Saved[]>(read('liberty.saved'));
  let side = $state<'' | 'history' | 'saved'>('');

  const language = $derived(ctx.engine === 'postgres' || ctx.engine === 'sqlite' ? ctx.engine : 'mysql');
  // Exporting runs the statement again, so it is offered only for a single read.
  const exportable = $derived(/^\s*(select|show)\b[^;]*;?\s*$/i.test(ran));

  async function run(selection = '', explain = false) {
    const sql = (selection.trim() ? selection : text).trim();
    if (!sql || running) return;
    const id = crypto.randomUUID();
    running = id;
    error = '';
    try {
      const statement = explain ? `EXPLAIN ${sql}` : sql;
      results = await api('query', { ...ctx, sql: statement, run: id });
      ran = statement;
      shown = Math.max(0, results.findLastIndex((r) => r.columns.length > 0));
      history = [sql, ...history.filter((h) => h !== sql)].slice(0, 100);
      localStorage.setItem('liberty.history', JSON.stringify(history));
    } catch (e) {
      results = [];
      error = String(e);
    } finally {
      running = '';
    }
  }

  const cancel = () => api('cancel', { run: running }).catch((e) => toast(String(e), true));

  async function keep() {
    const name = await ask({ title: 'Save query', body: 'Saved queries are kept on this PC.', confirm: 'Save', input: { label: 'Name', value: '' } });
    if (!name) return;
    saved = [{ name, sql: text }, ...saved.filter((s) => s.name !== name)];
    localStorage.setItem('liberty.saved', JSON.stringify(saved));
  }
  function forget(name: string) {
    saved = saved.filter((s) => s.name !== name);
    localStorage.setItem('liberty.saved', JSON.stringify(saved));
  }

  async function exportCsv() {
    const path = await pickSave('query.csv', 'csv');
    if (path) await act('csv', () => api('export_csv', { ...ctx, sql: ran, path }), 'Exported');
  }
</script>

<div class="tab">
  <div class="row">
    {#if running}
      <button class="danger" onclick={cancel}>■ Cancel</button><span class="muted small">Running…</span>
    {:else}
      <button class="primary" onclick={() => run()}>▶ Run</button>
      <button onclick={() => run('', true)}>Explain</button>
    {/if}
    <span class="muted small">Ctrl+Enter runs the selection or everything.</span>
    <span class="grow"></span>
    <button class:primary={side === 'history'} onclick={() => (side = side === 'history' ? '' : 'history')}>History</button>
    <button class:primary={side === 'saved'} onclick={() => (side = side === 'saved' ? '' : 'saved')}>Saved</button>
    <button disabled={!text.trim()} onclick={keep}>Save…</button>
  </div>

  <div class="top">
    <div class="grow"><Code bind:value={text} {language} {schema} onrun={(s) => run(s)} placeholder="SELECT …" label="SQL editor" /></div>
    {#if side}
      <aside>
        {#if side === 'history'}
          {#each history as h}<button class="entry mono" onclick={() => (text = h)}>{h}</button>{:else}<p class="muted">Nothing yet.</p>{/each}
        {:else}
          {#each saved as s}
            <div class="row"><button class="entry grow" onclick={() => (text = s.sql)}>{s.name}</button><button class="ghost tiny" aria-label="Delete {s.name}" onclick={() => forget(s.name)}>✕</button></div>
          {:else}<p class="muted">No saved queries.</p>{/each}
        {/if}
      </aside>
    {/if}
  </div>

  <div class="bottom">
    {#if error}
      <pre class="bad">{error}</pre>
    {:else if results.length}
      <div class="row small">
        {#if results.length > 1}
          <div class="segmented">{#each results as _, i}<button class:on={shown === i} onclick={() => (shown = i)}>Result {i + 1}</button>{/each}</div>
        {/if}
        {#if results[shown]}
          <span class="muted">
            {results[shown].columns.length ? `${results[shown].rows.length} row(s)` : `${results[shown].affected} row(s) affected`} · {results[shown].ms} ms
            {results[shown].truncated ? ' · showing the first 10,000' : ''}
          </span>
        {/if}
        <span class="grow"></span>
        {#if exportable}<button class="tiny" onclick={exportCsv}>Export CSV</button>{/if}
      </div>
      {#if results[shown]?.columns.length}
        <div class="grow">{#key results[shown]}<Grid columns={results[shown].columns} rows={results[shown].rows} />{/key}</div>
      {/if}
    {:else}
      <p class="muted">Results appear here.</p>
    {/if}
  </div>
</div>

<style>
  .tab { display: flex; flex-direction: column; gap: 8px; height: 100%; min-height: 0; }
  .top { display: flex; gap: 10px; flex: 0 0 38%; min-height: 130px; }
  .bottom { display: flex; flex-direction: column; gap: 6px; flex: 1; min-height: 0; overflow: auto; }
  aside { width: 260px; overflow: auto; display: flex; flex-direction: column; gap: 4px; }
  .entry { justify-content: flex-start; border-radius: 9px; overflow: hidden; text-overflow: ellipsis; display: block; text-align: left; flex: none; }
</style>
