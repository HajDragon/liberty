import { api } from '../../lib/api';
import { act, ask } from '../../lib/state.svelte';

export type Ctx = { engine: string; database: string };
export type TableRef = { schema: string; name: string; view: boolean };
export type Column = { name: string; kind: string; nullable: boolean; default: string | null; extra: string; comment: string; collation: string; binary: boolean };
export type Index = { name: string; columns: string[]; unique: boolean; primary: boolean };
export type ForeignKey = { name: string; columns: string[]; ref_schema: string; ref_table: string; ref_columns: string[]; on_delete: string; on_update: string };
export type Meta = { columns: Column[]; indexes: Index[]; foreign_keys: ForeignKey[]; key: string[]; transactional: boolean };
export type Grid = { columns: string[]; rows: (string | null)[][]; affected: number; truncated: boolean; ms: number };

export function quoted(engine: string, table: TableRef): string {
  const q = engine === 'mysql' || engine === 'mariadb' ? '`' : '"';
  const one = (s: string) => q + s.split(q).join(q + q) + q;
  return table.schema ? `${one(table.schema)}.${one(table.name)}` : one(table.name);
}

/** Show the SQL a structure change would run, then run it. `type` forces typing a name. */
export async function change(ctx: Ctx, request: Record<string, unknown>, title: string, type?: string): Promise<boolean> {
  let sql: string[] = [];
  const built = await act('ddl', async () => {
    sql = await api('structure_preview', { engine: ctx.engine, change: request });
  });
  if (!built || !sql.length) return false;
  const ok = await ask({ title, body: 'This is the SQL that will run.', code: sql.join(';\n') + ';', confirm: 'Run', danger: !!type, type });
  if (ok === null) return false;
  return act('ddl', () => api('structure_run', { ...ctx, change: request }), 'Done');
}
