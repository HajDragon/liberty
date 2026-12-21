<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { ask, toast } from '../../lib/state.svelte';

  type Command = {
    name: string; description: string; hidden?: boolean; usage: string[];
    definition: { arguments: Record<string, { description: string; is_required: boolean }>; options: Record<string, { name: string; description: string }> };
  };
  type Ran = { ok: boolean; output: string; snapshot: string | null };

  let { name, native = false }: { name: string; native?: boolean } = $props();

  const key = $derived(`artisan:${name}`);
  const GLOBAL = ['--help', '--quiet', '--silent', '--verbose', '--version', '--ansi', '--no-interaction', '--env'];

  let commands = $state<Command[]>([]);
  let line = $state('');
  let output = $state('');
  let running = $state('');
  let loading = $state(true);
  let history = $state<string[]>([]);

  const word = $derived(line.trimStart().split(/\s+/)[0] ?? '');
  const chosen = $derived(commands.find((c) => c.name === word));
  const matches = $derived(chosen ? [] : commands.filter((c) => !c.hidden && (c.name.includes(word) || c.description.toLowerCase().includes(word.toLowerCase()))));

  onMount(async () => {
    try {
      history = JSON.parse(localStorage.getItem(key) ?? '[]');
      commands = await api('artisan_commands', { name });
    } catch (e) {
      toast(String(e), true);
    }
    loading = false;
  });

  async function run() {
    const typed = line.trim();
    if (!typed || running) return;
    // These can throw data away.
    if (/^(db:wipe|migrate:(fresh|refresh|reset|rollback)|queue:(flush|clear))\b/.test(typed)) {
      if ((await ask({ title: `Run ${typed}?`, body: 'This removes data. For database changes a snapshot is saved first.', confirm: 'Run it', danger: true })) === null) return;
    }
    running = crypto.randomUUID();
    output = '';
    try {
      const ran = await api<Ran>('artisan_run', { name, line: typed, run: running });
      output = `${ran.output.trimEnd() || '(no output)'}\n\n${ran.ok ? 'Finished.' : 'Failed.'}${ran.snapshot ? ' A snapshot was saved first (Database tab).' : ''}`;
      history = [typed, ...history.filter((h) => h !== typed)].slice(0, 20);
      localStorage.setItem(key, JSON.stringify(history));
    } catch (e) {
      toast(String(e), true);
    }
    running = '';
  }
</script>

<section class="glass card col">
  <form class="row" onsubmit={(e) => { e.preventDefault(); run(); }}>
    <code>{native ? 'laravel' : 'php artisan'}</code>
    <input class="grow mono" aria-label="Command" placeholder={loading ? 'Reading the commands…' : 'route:list'} autocomplete="off" spellcheck="false" bind:value={line} />
    {#if running}
      <button type="button" class="danger" onclick={() => api('artisan_stop', { run: running })}>Stop</button>
    {:else}
      <button class="primary" disabled={!chosen}>Run</button>
    {/if}
  </form>
  {#if history.length}
    <div class="row">
      <span class="muted small">Recent</span>
      {#each history.slice(0, 6) as h}<button class="tiny mono" onclick={() => (line = h)}>{h}</button>{/each}
    </div>
  {/if}
  {#if running}<p class="muted" role="status">Running…</p>{/if}
  {#if output}<pre class="out">{output}</pre>{/if}
</section>

{#if chosen}
  <section class="glass card col">
    <h2>{chosen.name}</h2>
    <p class="muted">{chosen.description}</p>
    <code>{chosen.usage[0]}</code>
    {#if native}<div class="row"><button class="tiny" disabled={!!running} onclick={() => { line = `help ${chosen.name}`; run(); }}>Show its options</button></div>{/if}
    <table class="plain">
      <tbody>
        {#each Object.entries(chosen.definition.arguments ?? {}) as [arg, info]}
          <tr><td><code>{arg}</code>{info.is_required ? ' (required)' : ''}</td><td>{info.description}</td></tr>
        {/each}
        {#each Object.values(chosen.definition.options ?? {}).filter((o) => !GLOBAL.includes(o.name)) as option}
          <tr><td><button class="tiny mono" onclick={() => (line = `${line.trimEnd()} ${option.name}`)}>{option.name}</button></td><td>{option.description}</td></tr>
        {/each}
      </tbody>
    </table>
  </section>
{:else if matches.length}
  <section class="glass card">
    <ul>
      {#each matches as c (c.name)}
        <li><button class="ghost" onclick={() => (line = `${c.name} `)}><code>{c.name}</code><span class="muted small">{c.description}</span></button></li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  h2 { margin: 0; }
  ul { list-style: none; margin: 0; padding: 0; max-height: 45vh; overflow: auto; }
  li button { width: 100%; justify-content: flex-start; gap: 14px; border-radius: var(--radius-s); }
  li code { min-width: 220px; text-align: left; }
  li span { overflow: hidden; text-overflow: ellipsis; }
  .out { max-height: 45vh; overflow: auto; user-select: text; }
</style>
