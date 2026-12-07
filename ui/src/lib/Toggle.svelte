<script lang="ts">
  let { checked, label, disabled = false, onchange }: { checked: boolean; label: string; disabled?: boolean; onchange: (v: boolean) => void } = $props();
</script>

<button type="button" role="switch" aria-checked={checked} aria-label={label} {disabled} class:on={checked} onclick={() => onchange(!checked)}>
  <span></span>
</button>

<style>
  button { width: 42px; min-height: 24px; height: 24px; padding: 0; justify-content: flex-start; flex: none; }
  button span { width: 18px; height: 18px; margin-left: 2px; border-radius: 50%; background: var(--muted); transition: transform 0.2s cubic-bezier(0.3, 1.4, 0.6, 1), background 0.2s; }
  button.on { background: var(--accent); border-color: transparent; }
  button.on:hover:not(:disabled) { background: var(--accent); }
  button.on span { transform: translateX(18px); background: var(--on-accent); }
</style>
