<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { ask, toast } from '../../lib/state.svelte';

  type Task = { id: string; label: string; command: string };

  let { name }: { name: string } = $props();

  let tasks = $state<Task[]>([]);
  let output = $state('');
  let running = $state('');
  let step = $state('');

  onMount(async () => {
    try {
      tasks = await api('tasks', { name });
    } catch (e) {
      toast(String(e), true);
    }
  });

  async function run(task: Task) {
    if ((await ask({ title: `Run ${task.command}?`, body: "This runs the project's own code. Only continue with code you trust.", confirm: 'Run it' })) === null) return;
    running = crypto.randomUUID();
    step = task.label;
    output = '';
    try {
      const ran = await api<{ ok: boolean; output: string }>('task_run', { name, id: task.id, run: running });
      output = `${ran.output.trimEnd() || '(no output)'}\n\n${ran.ok ? 'Finished.' : 'Failed.'}`;
    } catch (e) {
      toast(String(e), true);
    }
    running = '';
  }
</script>

{#if tasks.length}
  <section class="glass card col">
    <div class="row">
      {#each tasks as t (t.id)}<button title={t.command} disabled={!!running} onclick={() => run(t)}>{t.label}</button>{/each}
      {#if running}
        <span class="muted small" role="status">{step}…</span>
        <button class="danger" onclick={() => api('artisan_stop', { run: running })}>Stop</button>
      {/if}
    </div>
    {#if output}<pre class="out">{output}</pre>{/if}
  </section>
{/if}

<style>
  .out { max-height: 45vh; overflow: auto; margin: 0; user-select: text; white-space: pre-wrap; }
</style>
