<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { act, app, ask, toast } from '../../lib/state.svelte';

  type Address = { Name: string; Address: string };
  type Summary = { ID: string; From: Address | null; To: Address[] | null; Subject: string; Created: string; Read: boolean };
  type Message = Summary & { Date: string; Text: string; HTML: string; Attachments: { FileName: string }[] | null };
  type Status = { installed: boolean; running: boolean; synced: boolean };

  let { name, onreview }: { name: string; onreview: () => void } = $props();

  let status = $state<Status | null>(null);
  let all = $state(false);
  let list = $state<Summary[]>([]);
  let message = $state<Message | null>(null);
  let asText = $state(false);

  async function load() {
    try {
      status = await api<Status>('mail_status', { name });
      if (status.running) list = (await api<{ messages: Summary[] }>('mail_list', { name: all ? null : name })).messages;
    } catch {
      // Mailpit may still be starting; the next round tries again.
    }
  }

  onMount(() => {
    load();
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 3000);
    return () => clearInterval(timer);
  });

  async function setUp() {
    await act('laravel', () => api('service_setup', { id: 'mailpit' }), 'Mailpit is running');
    load();
  }

  async function open(id: string) {
    try {
      message = await api('mail_message', { id });
      asText = false;
      load();
    } catch (e) {
      toast(String(e), true);
    }
  }

  async function remove(ids: string[]) {
    if (ids.length > 1 && (await ask({ title: `Delete ${ids.length} messages?`, body: 'This cannot be undone.', confirm: 'Delete', danger: true })) === null) return;
    await act('laravel', () => api('mail_delete', { ids }));
    message = null;
    load();
  }

  const who = (a: Address | null | undefined) => (a ? (a.Name ? `${a.Name} <${a.Address}>` : a.Address) : '');
  // Sandboxed and without remote content: a message must not run code or report that it was read.
  const page = (html: string) => `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:"><style>body{background:#fff;color:#111;font-family:sans-serif}</style>${html}`;
</script>

{#if !status}
  <p class="muted">Looking for Mailpit…</p>
{:else if !status.running}
  <section class="glass card row between">
    <span class="grow muted">Mailpit catches the mail your project sends, so nothing reaches real addresses.{status.installed ? ' It is not running.' : ''}</span>
    <button class="primary" disabled={app.busy.laravel} onclick={setUp}>{status.installed ? 'Start Mailpit' : 'Install and start Mailpit'}</button>
  </section>
{:else}
  {#if !status.synced}
    <section class="glass card row between">
      <span class="grow warn">This project does not send to Mailpit under its own name yet.</span>
      <button onclick={onreview}>Review .env</button>
    </section>
  {/if}
  <section class="glass card col">
    <div class="row between">
      <div class="segmented" role="radiogroup" aria-label="Inbox">
        <button role="radio" aria-checked={!all} class:on={!all} onclick={() => { all = false; message = null; load(); }}>{name}</button>
        <button role="radio" aria-checked={all} class:on={all} onclick={() => { all = true; message = null; load(); }}>All mail</button>
      </div>
      <div class="row">
        <button onclick={() => act('open', () => api('open', { what: 'mailpit' }))}>Open in browser</button>
        <button class="danger" disabled={!list.length} onclick={() => remove(list.map((m) => m.ID))}>Delete these</button>
      </div>
    </div>
    {#if !list.length}
      <p class="muted">No mail yet.</p>
    {:else}
      <ul>
        {#each list as m (m.ID)}
          <li>
            <button class="ghost" class:unread={!m.Read} aria-current={message?.ID === m.ID} onclick={() => open(m.ID)}>
              <span class="grow">{m.Subject || '(no subject)'}<br /><span class="muted small">{who(m.From)} → {(m.To ?? []).map(who).join(', ')}</span></span>
              <span class="muted small">{new Date(m.Created).toLocaleString()}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  {#if message}
    <section class="glass card col">
      <div class="row between">
        <span class="grow"><b>{message.Subject || '(no subject)'}</b><br /><span class="muted small">{who(message.From)} → {(message.To ?? []).map(who).join(', ')}</span></span>
        {#if message.HTML && message.Text}
          <button onclick={() => (asText = !asText)}>{asText ? 'Show HTML' : 'Show text'}</button>
        {/if}
        <button class="danger" onclick={() => remove([message!.ID])}>Delete</button>
        <button onclick={() => (message = null)}>Close</button>
      </div>
      {#if message.Attachments?.length}
        <span class="muted small">Attachments: {message.Attachments.map((a) => a.FileName).join(', ')}</span>
      {/if}
      {#if message.HTML && !asText}
        <iframe title="Message" sandbox="" srcdoc={page(message.HTML)}></iframe>
      {:else}
        <pre>{message.Text || '(empty)'}</pre>
      {/if}
    </section>
  {/if}
{/if}

<style>
  ul { list-style: none; margin: 0; padding: 0; max-height: 40vh; overflow: auto; }
  li button { width: 100%; text-align: left; white-space: normal; border-radius: var(--radius-s); padding: 7px 8px; }
  li button[aria-current='true'] { background: var(--accent-soft); }
  .unread { font-weight: 700; }
  iframe { width: 100%; height: 55vh; border: 1px solid var(--stroke); border-radius: var(--radius-s); background: #fff; }
  pre { max-height: 55vh; overflow: auto; user-select: text; }
</style>
