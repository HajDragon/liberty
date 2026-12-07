<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { EditorState, Compartment } from '@codemirror/state';
  import { EditorView, keymap, lineNumbers, highlightActiveLine, placeholder as hint } from '@codemirror/view';
  import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
  import { syntaxHighlighting, HighlightStyle, bracketMatching } from '@codemirror/language';
  import { autocompletion, completionKeymap } from '@codemirror/autocomplete';
  import { sql, MySQL, PostgreSQL, SQLite } from '@codemirror/lang-sql';
  import { tags } from '@lezer/highlight';

  let {
    value = $bindable(''), language = 'text', schema = {}, readonly = false, placeholder = '', label = 'Editor', onrun,
  }: {
    value?: string; language?: 'text' | 'mysql' | 'postgres' | 'sqlite'; schema?: Record<string, string[]>; readonly?: boolean;
    placeholder?: string; label?: string; onrun?: (selection: string) => void;
  } = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  const lang = new Compartment();

  const colours = HighlightStyle.define([
    { tag: tags.keyword, color: 'var(--accent)', fontWeight: '600' },
    { tag: [tags.string, tags.special(tags.string)], color: 'var(--ok)' },
    { tag: [tags.number, tags.bool, tags.null], color: 'var(--warn)' },
    { tag: tags.comment, color: 'var(--muted)', fontStyle: 'italic' },
  ]);

  const extension = () =>
    language === 'text' ? [] : sql({ dialect: language === 'postgres' ? PostgreSQL : language === 'sqlite' ? SQLite : MySQL, schema, upperCaseKeywords: true });

  onMount(() => {
    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(), history(), bracketMatching(), highlightActiveLine(), autocompletion(),
          syntaxHighlighting(colours),
          keymap.of([
            { key: 'Mod-Enter', run: (v) => { const r = v.state.selection.main; onrun?.(v.state.sliceDoc(r.from, r.to)); return true; } },
            ...completionKeymap, ...defaultKeymap, ...historyKeymap, indentWithTab,
          ]),
          lang.of(extension()),
          EditorState.readOnly.of(readonly),
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({ 'aria-label': label }),
          hint(placeholder),
          EditorView.updateListener.of((u) => { if (u.docChanged) value = u.state.doc.toString(); }),
        ],
      }),
    });
    return () => view?.destroy();
  });

  $effect(() => {
    const next = value;
    untrack(() => {
      if (view && next !== view.state.doc.toString()) {
        view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: next } });
      }
    });
  });

  $effect(() => {
    schema; language;
    untrack(() => view?.dispatch({ effects: lang.reconfigure(extension()) }));
  });
</script>

<div bind:this={host} class="code"></div>

<style>
  .code { height: 100%; min-height: 0; background: var(--field); border: 1px solid var(--stroke); border-radius: var(--radius-s); overflow: hidden; }
  .code :global(.cm-editor) { height: 100%; font-size: 13px; }
  .code :global(.cm-scroller) { font-family: var(--mono); }
  .code :global(.cm-editor.cm-focused) { outline: 2px solid var(--accent); outline-offset: -2px; }
  .code :global(.cm-gutters) { background: transparent; border: 0; color: var(--muted); }
  .code :global(.cm-content) { caret-color: var(--text); }
  .code :global(.cm-cursor) { border-left-color: var(--text); }
  .code :global(.cm-activeLine) { background: var(--hover); }
  .code :global(.cm-selectionBackground), .code :global(.cm-editor.cm-focused .cm-selectionBackground) { background: var(--accent-soft) !important; }
  .code :global(.cm-tooltip) { background: var(--solid); border: 1px solid var(--stroke); border-radius: 8px; }
</style>
