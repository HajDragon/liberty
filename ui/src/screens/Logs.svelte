<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api } from '../lib/api';
  import { toast } from '../lib/state.svelte';

  let files = $state<string[]>([]);
  let file = $state('');
  let content = $state('');
  let filter = $state('');
  let follow = $state(true);
  let box: HTMLPreElement | undefined = $state();

  const lines = $derived(
    content.split('\n').filter((l) => !filter || l.toLowerCase().includes(filter.toLowerCase())).slice(-3000),
  );

  async function load() {
    try {
      files = await api('log_files');
      if (!files.includes(file)) file = files[0] ?? '';
      const next = file ? await api<string>('read_log', { name: file }) : '';
      if (next === content) return;
      content = next;
      await tick();
      if (follow && box) box.scrollTop = box.scrollHeight;
    } catch (e) {
      toast(String(e), true);
    }
  }

  onMount(() => {
    load();
    const timer = setInterval(() => follow && load(), 2000);
    return () => clearInterval(timer);
  });
</script>

<div class="col page">
  <header class="row between">
    <h1>Logs</h1>
    <div class="row">
      <select bind:value={file} onchange={load} aria-label="Log file">{#each files as f}<option value={f}>{f}</option>{/each}</select>
      <input type="search" placeholder="Filter lines" bind:value={filter} aria-label="Filter lines" />
      <label class="row small"><input type="checkbox" bind:checked={follow} /> Follow</label>
      <button onclick={load}>Refresh</button>
    </div>
  </header>
  <pre class="glass card log" bind:this={box}>{#each lines as line}<span class:bad={/error|fatal|emerg|panic/i.test(line)} class:warn={/warn/i.test(line)}>{line}
</span>{:else}Nothing logged yet.{/each}</pre>
</div>

<style>
  .page { height: 100%; }
  .log { flex: 1; min-height: 0; overflow: auto; }
</style>
