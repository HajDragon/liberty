<script lang="ts">
  import { api } from '../lib/api';
  import { act, app, checkUpdate, installUpdate } from '../lib/state.svelte';
  import Toggle from '../lib/Toggle.svelte';

  const o = $derived(app.overview!);

  const themes = [['white', 'White'], ['black', 'Black'], ['light', 'Colour light'], ['dark', 'Colour dark'], ['system', 'Colour, follows Windows']];
  // Files in public/wallpapers; credits are in the README there.
  const wallpapers = ['Pale Fog', 'Soft Sky', 'Pastel Clouds', 'Sunrise Ridge', 'Blue Hills', 'Misty Pines', 'Dusk Sea', 'Twilight', 'Violet Ridges', 'Rose Moonrise']
    .map((name) => [name.toLowerCase().replaceAll(' ', '-'), name]);

  let file = $state<HTMLInputElement>();
  const choose = (id: string) => act('background', () => api('set_background', { id }));

  async function upload() {
    const picked = file!.files?.[0];
    file!.value = '';
    if (!picked) return;
    await act('background', async () => {
      const image = await createImageBitmap(picked).catch(() => { throw new Error('That file is not a picture Liberty can read.'); });
      // No larger than a screen needs, whatever was picked.
      const scale = Math.min(1, 2560 / Math.max(image.width, image.height));
      const canvas = document.createElement('canvas');
      canvas.width = Math.round(image.width * scale);
      canvas.height = Math.round(image.height * scale);
      canvas.getContext('2d')!.drawImage(image, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL('image/webp', 0.85);
      await api('set_photo', { data });
      app.photo = data;
    });
  }

  async function remove() {
    await act('background', () => api('set_photo', { data: null }));
    app.photo = '';
  }
</script>

<div class="col" style="max-width:720px">
  <h1>Preferences</h1>

  <section class="glass card col">
    <h2>Appearance</h2>
    <div class="segmented" role="radiogroup" aria-label="Theme" style="align-self:flex-start">
      {#each themes as [key, label]}
        <button role="radio" aria-checked={o.appearance === key} class:on={o.appearance === key} onclick={() => act('theme', () => api('set_appearance', { appearance: key }))}>{label}</button>
      {/each}
    </div>

    <h3>Background photo</h3>
    <div class="photos" role="radiogroup" aria-label="Background photo">
      <button role="radio" aria-checked={!o.background} class:on={!o.background} onclick={() => choose('')}>None</button>
      {#each wallpapers as [id, name]}
        <button role="radio" aria-checked={o.background === id} aria-label={name} title={name} class:on={o.background === id} onclick={() => choose(id)}>
          <img src={`/wallpapers/${id}-thumb.webp`} alt="" />
        </button>
      {/each}
      {#if app.photo || o.background === 'custom'}
        <button role="radio" aria-checked={o.background === 'custom'} aria-label="Your photo" title="Your photo" class:on={o.background === 'custom'} onclick={() => choose('custom')}>
          {#if app.photo}<img src={app.photo} alt="" />{:else}Yours{/if}
        </button>
      {/if}
    </div>
    <div class="row">
      <button onclick={() => file!.click()}>Upload your own…</button>
      {#if app.photo || o.background === 'custom'}<button class="danger" onclick={remove}>Remove your photo</button>{/if}
      <input bind:this={file} type="file" accept="image/*" hidden onchange={upload} />
    </div>
  </section>

  <section class="glass card col">
    <h2>Behaviour</h2>
    <div class="row between">
      <span>Start enabled services when Liberty opens</span>
      <Toggle checked={o.autostart} label="Start services on open" onchange={(v) => act('auto', () => api('set_autostart', { enabled: v }))} />
    </div>
    <div class="row between">
      <span>Windows notifications when something fails or mail is caught</span>
      <div class="row">
        <button class="tiny" disabled={!o.notifications} onclick={() => act('toast', () => api('test_notification'))}>Test</button>
        <Toggle checked={o.notifications} label="Notifications" onchange={(v) => act('notify', () => api('set_notifications', { enabled: v }))} />
      </div>
    </div>
    <p class="muted small">Closing the window keeps Liberty in the tray. Choose Quit there to stop everything.</p>
  </section>

  <section class="glass card col">
    <h2>Folder</h2>
    <code>{o.root}</code>
    <p class="muted small">Everything lives here: servers, data, settings and your sites. Move the whole folder to move Liberty.</p>
    <div class="row"><button onclick={() => act('open', () => api('open', { what: 'folder' }))}>Open folder</button></div>
  </section>

  <section class="glass card col">
    <h2>Updates</h2>
    <p>You have Liberty {o.version}.
      {#if app.update}{app.update.newer ? `Version ${app.update.latest} is available.` : 'It is up to date.'}{/if}</p>
    <div class="row">
      <button disabled={app.busy.check || app.busy.update} onclick={() => act('check', () => checkUpdate(true))}>Check for updates</button>
      {#if app.update?.newer}<button class="primary" disabled={app.busy.update} onclick={installUpdate}>{app.busy.update ? 'Updating…' : `Update to ${app.update.latest}`}</button>{/if}
    </div>
  </section>

  <section class="glass card">
    <h2>About</h2>
    <p>Liberty {o.version}, a local web development stack.</p>
    <p class="muted small">Interface font: Libron by Nico Verbruggen, SIL Open Font License. Background photos from Pexels. Servers are downloaded from their own projects under their own licences.</p>
  </section>
</div>

<style>
  .photos { display: grid; grid-template-columns: repeat(auto-fill, minmax(112px, 1fr)); gap: 8px; }
  .photos button { aspect-ratio: 16 / 9; padding: 0; border-radius: var(--radius-s); overflow: hidden; }
  .photos button.on { outline: 2px solid var(--accent); outline-offset: 2px; }
  .photos img { width: 100%; height: 100%; object-fit: cover; }
</style>
