<script lang="ts">
  let { name, size = 18 }: { name: string; size?: number } = $props();

  // Files in public/icons/brands, drawn in the brand's colour so they read on every theme.
  const colors: Record<string, string> = {
    go: '#00add8', laravel: '#ff2d20', mariadb: '#b9724a', mysql: '#4d8ab3', nginx: '#009639',
    node: '#5fa04e', php: '#777bb4', postgres: '#5b7fd6', redis: '#dc382d', rust: 'currentColor', static: '#e34f26',
  };
</script>

{#if name in colors}
  <i class="brand-icon" aria-hidden="true" style:width="{name === 'mysql' ? size * 1.6 : size}px" style:height="{name === 'mysql' ? size * 1.6 : size}px" style:background-color={colors[name]} style:mask-image="url(/icons/brands/{name}.svg)"></i>
{:else}
  <!-- No logo for this one: its first letter. -->
  <i class="brand-letter" aria-hidden="true" style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.65}px">{name[0]?.toUpperCase()}</i>
{/if}

<style>
  i { display: inline-block; flex: none; font-style: normal; vertical-align: middle; }
  .brand-icon { mask: center / contain no-repeat; }
  .brand-letter { display: inline-grid; place-items: center; border-radius: 5px; background: var(--accent-soft); color: var(--accent); font-weight: 700; line-height: 1; }
</style>
