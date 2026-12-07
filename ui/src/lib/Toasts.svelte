<script lang="ts">
  import { app, dismiss } from './state.svelte';

  let box: HTMLDivElement;

  // A modal dialog covers the whole page, whatever the z-index. Only a popover shown after it
  // paints above it, and only one inside it can be clicked: so Modal renders its own copy.
  $effect(() => {
    const any = app.toasts.length > 0;
    queueMicrotask(() => {
      if (!box.isConnected) return;
      box.hidePopover();
      if (any) box.showPopover();
    });
  });
</script>

<div bind:this={box} popover="manual" class="toasts" role="status" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <button class="toast glass" class:bad={t.bad} onclick={() => dismiss(t.id)}>{t.text}</button>
  {/each}
</div>

<style>
  .toasts { position: fixed; inset: 18px 18px auto auto; margin: 0; padding: 0; border: 0; background: none; color: inherit; overflow: visible; width: min(420px, 80vw); }
  .toasts:popover-open { display: flex; flex-direction: column; gap: 8px; }
  .toast { display: block; text-align: left; white-space: pre-wrap; border-radius: 14px; padding: 11px 15px; background: var(--glass-strong); max-height: 40vh; overflow: auto; }
  .toast.bad { border-color: var(--danger); }
  /* While a dialog is open, hide the page's copy behind it. */
  :global(body:has(dialog[open])) .toasts:not(:global(dialog *)) { display: none; }
</style>
