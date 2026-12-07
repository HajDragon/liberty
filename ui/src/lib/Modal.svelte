<script lang="ts">
  import type { Snippet } from 'svelte';
  import Toasts from './Toasts.svelte';

  let { title, onclose, wide = false, children }: { title: string; onclose: () => void; wide?: boolean; children: Snippet } = $props();

  // The native dialog element gives focus trapping, Escape and inert background for free.
  function open(node: HTMLDialogElement) {
    node.showModal();
    return { destroy: () => node.close() };
  }
</script>

<dialog use:open class:wide oncancel={(e) => { e.preventDefault(); onclose(); }} aria-label={title}>
  <header class="row between">
    <h2>{title}</h2>
    <button class="ghost tiny" onclick={onclose} aria-label="Close">✕</button>
  </header>
  <div class="body">{@render children()}</div>
  <Toasts />
</dialog>

<style>
  dialog {
    width: min(520px, 92vw); max-height: 88vh; padding: 20px 22px; color: var(--text);
    background: var(--glass-strong); border: 1px solid var(--stroke); border-radius: 22px;
    box-shadow: inset 0 1px 0 var(--shine), 0 30px 80px rgba(0, 0, 0, 0.35);
    backdrop-filter: blur(40px) saturate(180%);
    animation: pop 0.18s ease-out;
  }
  dialog.wide { width: min(940px, 94vw); }
  dialog::backdrop { background: rgba(8, 10, 22, 0.35); backdrop-filter: blur(3px); }
  header h2 { margin: 0; }
  header { margin-bottom: 14px; }
  @keyframes pop { from { opacity: 0; transform: translateY(8px) scale(0.98); } }
</style>
