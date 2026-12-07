<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, ask, toast } from '../../lib/state.svelte';

  type Entry = { time: string; level: string; message: string; class: string; at: string; detail: string };
  type Log = { files: string[]; file: string; entries: Entry[]; partial: boolean };

  let { name }: { name: string } = $props();
  const SERIOUS = ['error', 'critical', 'alert', 'emergency'];

  let log = $state<Log | null>(null);
  /** Empty follows the newest file. */
  let file = $state('');
  let level = $state('all');
  let search = $state('');
  let open = $state('');

  // Repeats of the same entry collapse into one row, newest first.
  const groups = $derived.by(() => {
    const found = new Map<string, { key: string; entry: Entry; count: number }>();
    const text = search.toLowerCase();
    for (const entry of [...(log?.entries ?? [])].reverse()) {
      if (level === 'errors' && !SERIOUS.includes(entry.level)) continue;
      if (level === 'warnings' && !SERIOUS.includes(entry.level) && entry.level !== 'warning') continue;
      if (text && !`${entry.message}\n${entry.class}\n${entry.detail}`.toLowerCase().includes(text)) continue;
      const key = `${entry.level}|${entry.class}|${entry.message}|${entry.at}`;
      const group = found.get(key);
      if (group) group.count++;
      else found.set(key, { key, entry, count: 1 });
    }
    return [...found.values()];
  });

  async function load() {
    try {
      log = await api<Log>('laravel_log', { name, file });
    } catch (e) {
      file = '';
      toast(String(e), true);
    }
  }

  onMount(() => {
    load();
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 3000);
    return () => clearInterval(timer);
  });

  async function clear() {
    const of = log!.file;
    if ((await ask({ title: `Empty ${of}?`, body: 'Everything in this log file is removed. This cannot be undone.', confirm: 'Empty it', danger: true })) === null) return;
    await act('laravel', () => api('laravel_log_clear', { name, file: of }), 'Log emptied');
    load();
  }
</script>

<section class="glass card col">
  <div class="row">
    {#if log?.files.length}
      <select aria-label="Log file" value={log.file} onchange={(e) => { file = e.currentTarget.value; load(); }}>
        {#each log.files as f}<option value={f}>{f}</option>{/each}
      </select>
    {/if}
    <div class="segmented" role="radiogroup" aria-label="Level">
      {#each [['all', 'Everything'], ['warnings', 'Warnings and up'], ['errors', 'Errors']] as [id, label]}
        <button role="radio" aria-checked={level === id} class:on={level === id} onclick={() => (level = id)}>{label}</button>
      {/each}
    </div>
    <input class="grow" type="search" placeholder="Search" aria-label="Search the log" bind:value={search} />
    <button class="danger" disabled={!log?.entries.length} onclick={clear}>Empty</button>
  </div>

  {#if !log}
    <p class="muted">Reading…</p>
  {:else if !groups.length}
    <p class="muted">{log.entries.length ? 'Nothing matches.' : 'The log is empty.'}</p>
  {:else}
    <ul>
      {#each groups.slice(0, 200) as g (g.key)}
        <li>
          <button class="ghost entry" aria-expanded={open === g.key} onclick={() => (open = open === g.key ? '' : g.key)}>
            <span class="chip {SERIOUS.includes(g.entry.level) ? 'bad' : g.entry.level === 'warning' ? 'warn' : ''}">{g.entry.level}</span>
            <span class="grow text">
              {g.entry.class ? `${g.entry.class}: ` : ''}{g.entry.message.slice(0, 300)}
              {#if g.entry.at}<br /><span class="mono muted small">{g.entry.at}</span>{/if}
            </span>
            {#if g.count > 1}<span class="chip">{g.count}×</span>{/if}
            <span class="muted small">{g.entry.time.slice(0, 19).replace('T', ' ')}</span>
          </button>
          {#if open === g.key}<pre>{g.entry.detail || g.entry.message}</pre>{/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if log?.partial}<span class="muted small">This file is large: only its last 2 MB are shown.</span>{/if}
</section>

<style>
  ul { list-style: none; margin: 0; padding: 0; }
  li { border-bottom: 1px solid var(--stroke); }
  li:last-child { border-bottom: 0; }
  .entry { width: 100%; display: flex; gap: 10px; text-align: left; white-space: normal; border-radius: var(--radius-s); padding: 8px 6px; }
  .text { overflow-wrap: anywhere; }
  pre { max-height: 45vh; overflow: auto; padding: 8px 6px 12px; user-select: text; }
</style>
