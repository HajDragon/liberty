<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, app, ask } from '../../lib/state.svelte';

  type Job = { id: string; queue: string; name: string; attempts: number; running: boolean };
  type Failed = { id: string; queue: string; name: string; error: string; at: string };
  type Queue = { connection: string; driver: string; waiting: number; pending: Job[]; failed_total: number; failed: Failed[]; errors: string[]; text?: string };

  let { name }: { name: string } = $props();

  let queue = $state<Queue | null>(null);
  let problem = $state('');
  let loading = false;

  async function load() {
    // Each read starts the whole application, so never two at once.
    if (loading) return;
    loading = true;
    try {
      queue = await api('queue', { name });
      problem = '';
    } catch (e) {
      problem = String(e);
    }
    loading = false;
  }

  onMount(() => {
    load();
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 5000);
    return () => clearInterval(timer);
  });

  const QUESTIONS: Record<string, [string, string]> = {
    flush: ['Delete all failed jobs?', 'They cannot be retried afterwards.'],
    clear: ['Delete all waiting jobs?', 'They are never run.'],
  };

  async function run(action: string, job = '') {
    const question = QUESTIONS[action];
    if (question && (await ask({ title: question[0], body: question[1], confirm: 'Delete', danger: true })) === null) return;
    await act('laravel', async () => {
      const ran = await api<{ ok: boolean; output: string }>('queue_action', { name, id: action, job });
      if (!ran.ok) throw ran.output.trim();
    });
    load();
  }
</script>

{#if problem}<section class="glass card"><p class="warn">{problem}</p></section>{/if}

{#if !queue}
  {#if !problem}<p class="muted">Reading the queue…</p>{/if}
{:else if queue.text !== undefined}
  <section class="glass card col">
    <div class="row between">
      <h2>Failed jobs</h2>
      <div class="row">
        <button disabled={app.busy.laravel} onclick={() => run('once')}>Run one job</button>
        <button onclick={() => run('retry_all')}>Retry all</button>
        <button class="danger" onclick={() => run('flush')}>Delete failed</button>
        <button class="danger" onclick={() => run('clear')}>Clear waiting</button>
      </div>
    </div>
    <pre class="out">{queue.text.trim() || 'No failed jobs.'}</pre>
    <span class="muted small">To retry or delete one job, use queue:retry or queue:forget on the Commands tab.</span>
  </section>
{:else}
  {#each queue.errors as error}<section class="glass card"><p class="warn">{error}</p><p class="muted small">If a table is missing, run the migrations on the Database tab.</p></section>{/each}

  <section class="glass card col">
    <div class="row between">
      <h2>Waiting <span class="muted small">{['database', 'redis'].includes(queue.driver) ? queue.waiting : ''}</span></h2>
      <div class="row">
        <button disabled={app.busy.laravel} onclick={() => run('once')}>Run one job</button>
        <button class="danger" disabled={!queue.waiting} onclick={() => run('clear')}>Clear</button>
      </div>
    </div>
    {#if queue.driver !== 'database'}
      <p class="muted">QUEUE_CONNECTION is "{queue.connection}". Liberty can list waiting jobs only for the database queue.</p>
    {:else if !queue.pending.length}
      <p class="muted">Nothing is waiting.</p>
    {:else}
      <table class="plain">
        <thead><tr><th>Job</th><th>Queue</th><th>Attempts</th><th></th></tr></thead>
        <tbody>
          {#each queue.pending as j (j.id)}
            <tr><td class="mono">{j.name}</td><td class="muted">{j.queue}</td><td class="muted">{j.attempts}</td><td>{#if j.running}<span class="chip">running</span>{/if}</td></tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>

  <section class="glass card col">
    <div class="row between">
      <h2>Failed <span class="muted small">{queue.failed_total}</span></h2>
      <div class="row">
        <button disabled={!queue.failed.length} onclick={() => run('retry_all')}>Retry all</button>
        <button class="danger" disabled={!queue.failed.length} onclick={() => run('flush')}>Delete all</button>
      </div>
    </div>
    {#if !queue.failed.length}
      <p class="muted">No failed jobs.</p>
    {:else}
      <table class="plain">
        <thead><tr><th>Job</th><th>Error</th><th>When</th><th></th></tr></thead>
        <tbody>
          {#each queue.failed as j (j.id)}
            <tr>
              <td class="mono">{j.name}<br /><span class="muted small">{j.queue}</span></td>
              <td class="error">{j.error}</td>
              <td class="muted small">{j.at}</td>
              <td>
                <div class="row">
                  <button class="tiny" onclick={() => run('retry', j.id)}>Retry</button>
                  <button class="tiny danger" onclick={() => run('forget', j.id)}>Delete</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>
{/if}

<style>
  h2 { margin: 0; }
  .out { max-height: 45vh; overflow: auto; user-select: text; }
  .error { overflow-wrap: anywhere; user-select: text; }
</style>
