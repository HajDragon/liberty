<script lang="ts">
  export type Def = { name: string; kind: string; nullable: boolean; default: string; auto: boolean; primary: boolean; comment?: string; collation?: string; extra?: string };

  let { column = $bindable(), engine, keys = false }: { column: Def; engine: string; keys?: boolean } = $props();

  const types = $derived(
    engine === 'postgres'
      ? ['integer', 'bigint', 'text', 'varchar(255)', 'boolean', 'numeric(10,2)', 'real', 'double precision', 'date', 'timestamptz', 'jsonb', 'uuid', 'bytea']
      : ['int', 'bigint', 'varchar(255)', 'text', 'longtext', 'tinyint(1)', 'decimal(10,2)', 'float', 'double', 'date', 'datetime', 'timestamp', 'json', 'blob'],
  );
</script>

<div class="row">
  <input bind:value={column.name} placeholder="name" aria-label="Column name" style="width:160px" />
  <input bind:value={column.kind} placeholder="type" aria-label="Column type" list="types-{engine}" style="width:160px" />
  <datalist id="types-{engine}">{#each types as t}<option value={t}></option>{/each}</datalist>
  <input bind:value={column.default} placeholder="default (SQL)" aria-label="Default" class="grow" disabled={column.auto} />
  <label class="row small"><input type="checkbox" bind:checked={column.nullable} /> NULL</label>
  {#if keys}
    <label class="row small"><input type="checkbox" bind:checked={column.primary} /> Key</label>
    <label class="row small"><input type="checkbox" bind:checked={column.auto} /> Auto</label>
  {/if}
</div>
