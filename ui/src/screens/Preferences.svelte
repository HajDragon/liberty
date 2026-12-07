<script lang="ts">
  import { api } from '../lib/api';
  import { act, app } from '../lib/state.svelte';
  import Toggle from '../lib/Toggle.svelte';

  const o = $derived(app.overview!);
</script>

<div class="col" style="max-width:720px">
  <h1>Preferences</h1>

  <section class="glass card col">
    <h2>Appearance</h2>
    <div class="segmented" role="radiogroup" aria-label="Theme" style="align-self:flex-start">
      {#each [['system', 'Follow Windows'], ['light', 'Light'], ['dark', 'Dark']] as [key, label]}
        <button role="radio" aria-checked={o.theme === key} class:on={o.theme === key} onclick={() => act('theme', () => api('set_theme', { theme: key }))}>{label}</button>
      {/each}
    </div>
  </section>

  <section class="glass card col">
    <h2>Behaviour</h2>
    <div class="row between">
      <span>Start enabled services when Devstack opens</span>
      <Toggle checked={o.autostart} label="Start services on open" onchange={(v) => act('auto', () => api('set_autostart', { enabled: v }))} />
    </div>
    <p class="muted small">Closing the window keeps Devstack in the tray. Choose Quit there to stop everything.</p>
  </section>

  <section class="glass card col">
    <h2>Folder</h2>
    <code>{o.root}</code>
    <p class="muted small">Everything lives here: servers, data, settings and your sites. Move the whole folder to move Devstack.</p>
    <div class="row"><button onclick={() => act('open', () => api('open', { what: 'folder' }))}>Open folder</button></div>
  </section>

  <section class="glass card">
    <h2>About</h2>
    <p>Devstack 0.1.0, a local web development stack.</p>
    <p class="muted small">Interface font: Libron by Nico Verbruggen, SIL Open Font License. Servers are downloaded from their own projects under their own licences.</p>
  </section>
</div>
