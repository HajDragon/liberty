<script lang="ts">
  type Cell = string | null;

  let {
    columns, rows, editable = false, readonly = [], sort = '', desc = false, edited = {}, deleted = new Set<number>(),
    onsort, onedit, ondelete,
  }: {
    columns: string[]; rows: Cell[][]; editable?: boolean; readonly?: string[]; sort?: string; desc?: boolean;
    edited?: Record<string, Cell>; deleted?: Set<number>;
    onsort?: (column: string) => void; onedit?: (row: number, column: number, value: Cell) => void; ondelete?: (row: number) => void;
  } = $props();

  // Only the visible rows are in the page, so 10,000-row results stay smooth.
  const HEIGHT = 29;
  let scrollTop = $state(0);
  let view = $state(600);
  const first = $derived(Math.max(0, Math.floor(scrollTop / HEIGHT) - 10));
  const visible = $derived(rows.slice(first, first + Math.ceil(view / HEIGHT) + 20));

  let editing = $state<{ row: number; column: number } | null>(null);
  // Kept apart from `editing`: the text box is still read while it is being removed.
  let draft = $state('');
  let full = $state<string | null>(null);

  const value = (r: number, c: number): Cell => (`${r}:${c}` in edited ? edited[`${r}:${c}`] : rows[r][c]);

  function start(r: number, c: number) {
    if (!editable || readonly.includes(columns[c]) || deleted.has(r)) {
      full = value(r, c);
      return;
    }
    draft = value(r, c) ?? '';
    editing = { row: r, column: c };
  }

  function commit() {
    if (!editing) return;
    const { row, column } = editing;
    const text = draft;
    const before = value(row, column);
    editing = null;
    // Opening a NULL cell and leaving it alone must not turn it into empty text.
    if (before === null && text === '') return;
    if (text !== before) onedit?.(row, column, text);
  }

  function focus(node: HTMLTextAreaElement) {
    node.focus();
    node.select();
  }
</script>

<div class="grid" bind:clientHeight={view} onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
  <table>
    <thead>
      <tr>
        <th class="num">#</th>
        {#each columns as c}
          <th aria-sort={sort === c ? (desc ? 'descending' : 'ascending') : undefined}>
            {#if onsort}
              <button class="ghost tiny" onclick={() => onsort(c)}>{c} {sort === c ? (desc ? '▼' : '▲') : ''}</button>
            {:else}{c}{/if}
          </th>
        {/each}
        {#if ondelete}<th></th>{/if}
      </tr>
    </thead>
    <tbody>
      {#if first}<tr style="height:{first * HEIGHT}px"></tr>{/if}
      {#each visible as _, i (first + i)}
        {@const r = first + i}
        <tr class:deleted={deleted.has(r)}>
          <td class="num">{r + 1}</td>
          {#each columns as _c, c}
            {@const v = value(r, c)}
            <td class:changed={`${r}:${c}` in edited} class:null={v === null} ondblclick={() => start(r, c)}
                tabindex="0" onkeydown={(e) => { if (e.key === 'Enter' && !editing) { e.preventDefault(); start(r, c); } }}>
              {#if editing && editing.row === r && editing.column === c}
                <div class="editor">
                  <textarea use:focus bind:value={draft} rows={draft.includes('\n') ? 5 : 1} aria-label={columns[c]}
                    onblur={commit}
                    onkeydown={(e) => {
                      e.stopPropagation();
                      if (e.key === 'Escape') editing = null;
                      else if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); commit(); }
                    }}></textarea>
                  <button class="tiny" onmousedown={(e) => { e.preventDefault(); editing = null; onedit?.(r, c, null); }}>NULL</button>
                </div>
              {:else}
                {v === null ? 'NULL' : v.length > 120 ? v.slice(0, 120) + '…' : v}
              {/if}
            </td>
          {/each}
          {#if ondelete}
            <td><button class="ghost tiny danger" onclick={() => ondelete(r)} aria-label="Delete row {r + 1}">{deleted.has(r) ? '↺' : '✕'}</button></td>
          {/if}
        </tr>
      {/each}
      {#if rows.length - first - visible.length > 0}<tr style="height:{(rows.length - first - visible.length) * HEIGHT}px"></tr>{/if}
    </tbody>
  </table>
  {#if !rows.length}<p class="muted empty">No rows.</p>{/if}
</div>

{#if full !== null}
  <div class="peek glass">
    <div class="row between"><b>Value</b><button class="ghost tiny" onclick={() => (full = null)}>✕</button></div>
    <pre>{full}</pre>
  </div>
{/if}

<style>
  .grid { overflow: auto; height: 100%; border: 1px solid var(--stroke); border-radius: var(--radius-s); background: var(--field); }
  table { border-collapse: separate; border-spacing: 0; min-width: 100%; font-family: var(--mono); font-size: 12.5px; }
  th { position: sticky; top: 0; z-index: 1; background: var(--glass-strong); backdrop-filter: blur(12px); text-align: left; font-weight: 600; padding: 3px 6px; border-bottom: 1px solid var(--stroke); white-space: nowrap; }
  th button { font-family: var(--mono); font-size: 12.5px; font-weight: 600; }
  td { height: 29px; padding: 0 12px; border-bottom: 1px solid var(--stroke); border-right: 1px solid var(--stroke); white-space: pre; max-width: 360px; overflow: hidden; text-overflow: ellipsis; position: relative; }
  tr:hover td { background: var(--hover); }
  .num { color: var(--muted); text-align: right; width: 44px; user-select: none; }
  td.null { color: var(--muted); font-style: italic; }
  td.changed { background: var(--accent-soft); }
  tr.deleted td { text-decoration: line-through; opacity: 0.5; }
  .editor { position: absolute; inset: 0 auto auto 0; z-index: 3; display: flex; gap: 4px; background: var(--solid); border-radius: 8px; box-shadow: var(--shadow); padding: 1px; min-width: 100%; }
  .editor textarea { min-height: 27px; padding: 3px 8px; min-width: 190px; white-space: pre; }
  .empty { padding: 16px; }
  .peek { position: fixed; right: 26px; bottom: 26px; z-index: 20; width: min(440px, 60vw); max-height: 50vh; overflow: auto; padding: 12px 16px; background: var(--glass-strong); }
</style>
