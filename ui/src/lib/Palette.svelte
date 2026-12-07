<script lang="ts">
  import Modal from './Modal.svelte';
  import { api } from './api';
  import { act, app, go } from './state.svelte';

  let { pages, onclose }: { pages: string[][]; onclose: () => void } = $props();

  type Command = { label: string; run: () => unknown };
  let search = $state('');
  let at = $state(0);

  const all = $derived.by<Command[]>(() => {
    const o = app.overview;
    const list: Command[] = pages.map(([id, label]) => ({ label: `Go to ${label}`, run: () => go(id) }));
    if (!o) return list;
    for (const s of o.sites) {
      list.push({ label: `Open ${s.name}.test`, run: () => act('open', () => api('open', { what: 'site', name: s.name })) });
      list.push({ label: `Terminal in ${s.name}`, run: () => act('open', () => api('open', { what: 'terminal', name: s.name })) });
      list.push({ label: `Folder of ${s.name}`, run: () => act('open', () => api('open', { what: 'folder', name: s.name })) });
    }
    for (const s of o.services.filter((x) => x.installed)) {
      const methods = s.state === 'running' ? ['stop', 'restart'] : ['start'];
      for (const method of methods) {
        list.push({ label: `${method[0].toUpperCase()}${method.slice(1)} ${s.label}`, run: () => act(s.id, () => api(method, { id: s.id })) });
      }
    }
    list.push({ label: 'Start all services', run: () => act('start_all', () => api('start_all')) });
    list.push({ label: 'Stop all services', run: () => act('stop_all', () => api('stop_all')) });
    return list;
  });

  const shown = $derived(
    all.filter((c) => search.toLowerCase().split(/\s+/).every((word) => c.label.toLowerCase().includes(word))).slice(0, 12),
  );

  function choose(command: Command | undefined) {
    if (!command) return;
    onclose();
    command.run();
  }

  function keys(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') at = Math.min(shown.length - 1, at + 1);
    else if (e.key === 'ArrowUp') at = Math.max(0, at - 1);
    else if (e.key === 'Enter') choose(shown[at]);
    else return;
    e.preventDefault();
  }
</script>

<Modal title="Commands" {onclose}>
  <div class="col">
    <!-- svelte-ignore a11y_autofocus: a dialog should start on its search box -->
    <input autofocus bind:value={search} oninput={() => (at = 0)} onkeydown={keys} placeholder="Type to search" aria-label="Search commands" />
    <div class="list">
      {#each shown as command, i}
        <button class="ghost entry" class:on={i === at} onclick={() => choose(command)}>{command.label}</button>
      {:else}<p class="muted">No match.</p>{/each}
    </div>
  </div>
</Modal>

<style>
  .list { display: flex; flex-direction: column; gap: 2px; }
  .entry { justify-content: flex-start; border-radius: 10px; }
  .entry.on { background: var(--accent-soft); color: var(--accent); }
</style>
