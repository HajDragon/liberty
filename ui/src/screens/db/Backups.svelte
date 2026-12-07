<script lang="ts">
  import { api } from '../../lib/api';
  import { act, app, ask, bytes, toast } from '../../lib/state.svelte';
  import Modal from '../../lib/Modal.svelte';
  import type { Ctx } from './common';

  let { ctx, onclose, onrestored }: { ctx: Ctx; onclose: () => void; onrestored: () => void } = $props();

  type Backup = { name: string; path: string; bytes: number };
  let list = $state<Backup[] | null>(null);

  // Backups are named engine-database-time, so only this server's files are offered.
  const mine = $derived((list ?? []).filter((b) => b.name.startsWith(ctx.engine + '-')));

  async function load() {
    try {
      list = await api('backups');
    } catch (e) {
      toast(String(e), true);
      list = [];
    }
  }
  load();

  async function restore(b: Backup) {
    const ok = await ask({
      title: `Restore into ${ctx.database}?`,
      body: `${b.name} will run against ${ctx.database}. It can replace tables and data that are there now.`,
      confirm: 'Restore', danger: true, type: ctx.database,
    });
    if (ok !== null && (await act('dump', () => api('restore', { ...ctx, path: b.path }), 'Restored'))) onrestored();
  }

  async function remove(b: Backup) {
    const ok = await ask({ title: 'Delete this backup?', body: `${b.name} is deleted for good.`, confirm: 'Delete', danger: true });
    if (ok !== null && (await act('dump', () => api('delete_backup', { name: b.name })))) load();
  }
</script>

<Modal title="Backups" wide {onclose}>
  {#if !list}
    <p class="muted">Loading…</p>
  {:else if !mine.length}
    <p class="muted">No backups of this server yet. Use Backup to make one.</p>
  {:else}
    <table class="plain">
      <tbody>
        {#each mine as b (b.name)}
          <tr>
            <td class="mono">{b.name}</td>
            <td class="muted small">{bytes(b.bytes)}</td>
            <td>
              <div class="row" style="justify-content:flex-end">
                <button class="tiny" disabled={app.busy.dump || !ctx.database} onclick={() => restore(b)}>Restore…</button>
                <button class="tiny danger" disabled={app.busy.dump} onclick={() => remove(b)}>Delete</button>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</Modal>
