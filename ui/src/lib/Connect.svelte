<script lang="ts">
  import Modal from './Modal.svelte';
  import { toast, type Service } from './state.svelte';

  let { service, database = '', onclose }: { service: Service; database?: string; onclose: () => void } = $props();

  const postgres = $derived(service.id === 'postgres');
  const user = $derived(postgres ? 'postgres' : 'root');
  const name = $derived(database || 'your_database');
  // The password is never shown; the placeholder stays empty when none is set.
  const blocks = $derived([
    ['.env (Laravel)', `DB_CONNECTION=${postgres ? 'pgsql' : service.id}\nDB_HOST=127.0.0.1\nDB_PORT=${service.port}\nDB_DATABASE=${name}\nDB_USERNAME=${user}\nDB_PASSWORD=`],
    ['PHP (PDO)', `new PDO('${postgres ? 'pgsql' : 'mysql'}:host=127.0.0.1;port=${service.port};dbname=${name}', '${user}', '');`],
    ['URL', `${postgres ? 'postgresql' : 'mysql'}://${user}@127.0.0.1:${service.port}/${name}`],
  ]);

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast('Copied');
    } catch {
      toast('Could not copy; select the text instead.', true);
    }
  }
</script>

<Modal title="Connect to {service.label}" wide {onclose}>
  <div class="col">
    {#each blocks as [label, text]}
      <div class="row between"><b>{label}</b><button class="tiny" onclick={() => copy(text)}>Copy</button></div>
      <pre class="glass card">{text}</pre>
    {/each}
    <p class="muted small">If you set an administrator password, add it where the password is empty.</p>
  </div>
</Modal>
