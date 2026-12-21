// Sample data so the screens can be viewed in a plain browser during development.
// Imported only when import.meta.env.DEV is true and Tauri is absent.
import options from '../../../crates/core/src/options.json';

let appearance = 'white';
let background = '';
let photo: string | null = null;
const service = (id: string, label: string, version: string, port: number, state: string, message = '') =>
  ({ id, label, version, port, state, message, enabled: id !== 'mariadb', installed: true, pid: state === 'running' ? 4000 + port % 1000 : null });
const services = [
  service('nginx', 'Nginx', '1.30.8', 80, 'running'),
  service('php:8.5', 'PHP 8.5', '8.5.13', 9850, 'running'),
  service('php:8.4', 'PHP 8.4', '8.4.28', 9840, 'stopped'),
  service('mysql', 'MySQL', '8.4.13', 3306, 'running'),
  service('mariadb', 'MariaDB', '11.8.10', 3307, 'stopped'),
  service('postgres', 'PostgreSQL', '18.7-3', 5432, 'running'),
  service('mailpit', 'Mailpit', '1.34.1', 8025, 'stopped'),
];
const site = (name: string, php: string, https = true, in_www = true) => ({
  name, php, https, in_www, laravel: name === 'shop' || name === 'api', lang: name === 'api' ? 'rust' : 'php', dir: `C:\\liberty\\www\\${name}`, root: `C:\\liberty\\www\\${name}${name === 'shop' ? '\\public' : ''}`,
});
const sites = [site('shop', '8.5'), site('blog', '8.4'), site('api', '8.5', false, false)];

const col = (name: string, kind: string, extra: Partial<Record<string, unknown>> = {}) =>
  ({ name, kind, nullable: false, default: null, extra: '', comment: '', binary: false, ...extra });
const tables: Record<string, any> = {
  customers: {
    columns: [col('id', 'bigint unsigned', { extra: 'auto_increment' }), col('name', 'varchar(120)'), col('email', 'varchar(190)'), col('country', 'char(2)', { nullable: true }), col('created_at', 'datetime', { default: 'CURRENT_TIMESTAMP' })],
    foreign_keys: [],
  },
  orders: {
    columns: [col('id', 'bigint unsigned', { extra: 'auto_increment' }), col('customer_id', 'bigint unsigned'), col('total', 'decimal(10,2)'), col('status', "enum('new','paid','sent')", { default: 'new' }), col('note', 'text', { nullable: true })],
    foreign_keys: [{ name: 'fk_orders_customer', columns: ['customer_id'], ref_schema: 'shop', ref_table: 'customers', ref_columns: ['id'], on_delete: 'CASCADE', on_update: 'NO ACTION' }],
  },
  order_items: {
    columns: [col('id', 'bigint unsigned'), col('order_id', 'bigint unsigned'), col('sku', 'varchar(40)'), col('qty', 'int', { default: '1' })],
    foreign_keys: [{ name: 'fk_items_order', columns: ['order_id'], ref_schema: 'shop', ref_table: 'orders', ref_columns: ['id'], on_delete: 'CASCADE', on_update: 'NO ACTION' }],
  },
};
const meta = (name: string) => ({
  ...(tables[name] ?? tables.customers),
  indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true, primary: true }],
  key: ['id'],
  transactional: true,
});
const rows = (name: string) => {
  const columns = meta(name).columns.map((c: any) => c.name);
  const data = Array.from({ length: 60 }, (_, i) =>
    columns.map((c: string) =>
      c === 'id' ? String(i + 1) : c === 'email' ? `user${i + 1}@example.test` : c === 'note' || c === 'country' ? (i % 3 ? 'NL' : null) : c === 'total' ? (19.5 + i).toFixed(2) : `${c} ${i + 1}`,
    ),
  );
  return { columns, rows: data, affected: 0, truncated: false, ms: 3 };
};
const grid = (columns: string[], data: (string | null)[][]) => ({ columns, rows: data, affected: 0, truncated: false, ms: 2 });

export async function mock(method: string, args: Record<string, any>): Promise<any> {
  switch (method) {
    case 'overview':
      return { version: '0.2.0', root: 'C:\\liberty', appearance, background, vc_runtime: true, autostart: true, notifications: true, php_in_path: false, http_port: 80, https_port: 443, services, sites, hosts_pending: true, hosts_missing: ['shop', 'api'] };
    case 'set_timing': case 'set_dumps': case 'dumps_clear': return null;
    case 'dumps': {
      const at = Date.now() / 1000;
      return { enabled: true, entries: [
        { at: at - 4, kind: 'dump', file: 'app/Http/Controllers/OrderController.php', line: 42, source: 'GET /orders/42', text: 'App\\Models\\Order {#1\n  +id: 42\n  +total: "19.95"\n}' },
        { at: at - 60, kind: 'dd', file: 'app/Jobs/SyncInventory.php', line: 18, source: 'artisan queue:listen', text: 'array:2 [\n  "sku" => "A-1"\n  "left" => 3\n]' },
      ] };
    }
    case 'timing': {
      const to = Date.now() / 1000;
      const route = (method: string, path: string, p95: number) => ({ method, path, count: 12, p50: Math.round(p95 / 2), p95 });
      return {
        enabled: true, total: 214, errors: 1, p50: 88, p95: 420, from: to - 3600, to,
        histogram: [12, 40, 82, 55, 18, 5, 2], throughput: Array.from({ length: 30 }, (_, i) => Math.round(10 + 8 * Math.sin(i / 4))),
        routes: [route('POST', '/checkout', 1320), route('GET', '/dashboard', 260), route('GET', '/orders/:id', 233), route('GET', '/', 88)],
        recent: [{ at: to - 5, method: 'GET', path: '/orders/42', status: 200, ms: 233 }, { at: to - 18, method: 'POST', path: '/checkout', status: 500, ms: 1320 }, { at: to - 40, method: 'GET', path: '/', status: 200, ms: 70 }],
      };
    }
    case 'update_check': return { latest: '9.9.9', newer: true };
    case 'set_appearance': appearance = args.appearance; return null;
    case 'set_background': background = args.id; return null;
    case 'set_photo': photo = args.data; background = photo ? 'custom' : ''; return null;
    case 'photo': return photo;
    case 'start': case 'stop': {
      const s = services.find((x) => x.id === args.id);
      if (s) s.state = method === 'start' ? 'running' : 'stopped';
      return null;
    }
    case 'start_all': case 'stop_all': return [];
    case 'sites': return sites.map((info) => ({ info, config: { path: '', root: '', php: '', https: info.https, extra: '', takeover: false, ...(info.name === 'blog' ? { port: 3000, command: 'npm run dev' } : { port: 0, command: '' }) } }));
    case 'shares': return [{ name: 'shop', url: 'https://quiet-red-fox.trycloudflare.com', state: 'running', message: '' }];
    case 'php_list': return [
      { series: '8.5', version: '8.5.13', default: true, sites: ['shop', 'api'], workers: 4 },
      { series: '8.4', version: '8.4.28', default: false, sites: ['blog'], workers: 4 },
    ];
    case 'extensions': return 'bcmath curl fileinfo gd intl mbstring mysqli opcache openssl pdo_mysql pdo_pgsql sodium sqlite3 xsl zip'.split(' ')
      .map((name, i) => ({ name, enabled: i % 4 !== 0, builtin: name === 'bcmath', custom: false, download: false }));
    case 'extension_info': return `${args.name}\n\n${args.name} support => enabled`;
    case 'php_directives': return { memory_limit: '512M', 'date.timezone': 'UTC', display_errors: '1', max_input_vars: '1000' };
    case 'project_kinds': return ['php', 'static', 'laravel-php', 'laravel-rust', 'laravel-go', 'symfony', 'wordpress'];
    case 'ca_status': return { trusted: false, path: 'C:\\liberty\\data\\ca\\ca.crt' };
    case 'schema': return options;
    case 'config': return { values: args.id === 'nginx' ? { gzip: 'on' } : {}, port: services.find((s) => s.id === args.id)?.port, takeover: false, has_password: false };
    case 'read_custom': return '# Your own lines go here\n';
    case 'read_generated': return `# Generated by Liberty for ${args.id}\nlisten 127.0.0.1;\n`;
    case 'packages': return {
      packages: [['nginx', '1.30.8', 2], ['php', '8.5.13', 33], ['php', '8.4.28', 32], ['php', '8.3.30', 31], ['mysql', '8.4.13', 270], ['mariadb', '11.8.10', 90], ['postgres', '18.7-3', 330], ['mailpit', '1.34.1', 10], ['composer', '2.11.3', 3]]
        .map(([service, version, size_mb]) => ({ service, version, size_mb, note: version === '8.3.30' ? 'Security fixes only.' : '', installed: version !== '8.3.30', listed: true })),
      active: { nginx: '1.30.8', 'php:8.5': '8.5.13', 'php:8.4': '8.4.28', mysql: '8.4.13', mariadb: '11.8.10', postgres: '18.7-3', mailpit: '1.34.1' },
    };
    case 'log_files': return ['mysql.log', 'nginx-error.log', 'php-8.5.log'];
    case 'read_log': return '2026-12-07 10:00:01 [notice] start worker processes\n2026-12-07 10:00:04 [warn] low worker_connections\n2026-12-07 10:01:10 [error] open() "favicon.ico" failed\n';
    case 'databases': return args.engine === 'postgres' ? ['postgres', 'shop'] : ['information_schema', 'mysql', 'shop', 'blog'];
    case 'tables': return Object.keys(tables).map((name, i) => ({ schema: args.engine === 'postgres' ? 'public' : 'shop', name, view: false, rows: 60 * (i + 1), bytes: 16384 * (i + 1) }));
    case 'table': {
      const m = meta(args.name);
      if (args.engine === 'postgres') m.foreign_keys = m.foreign_keys.map((f: any) => ({ ...f, ref_schema: 'public' }));
      return m;
    }
    case 'definition': return `CREATE TABLE \`${args.name}\` (\n  \`id\` bigint unsigned NOT NULL AUTO_INCREMENT,\n  PRIMARY KEY (\`id\`)\n) ENGINE=InnoDB;`;
    case 'rows': return rows(args.name);
    case 'count': return 60;
    case 'preview': return args.changes.map((c: any) => `${c.op.toUpperCase()} ${args.name} …;`);
    case 'query': return [rows('customers')];
    case 'structure_preview': return [`-- ${args.change.action}`];
    case 'users': return grid(['user', 'host', 'plugin'], [['root', 'localhost', 'caching_sha2_password'], ['app', 'localhost', 'caching_sha2_password']]);
    case 'grants': return ["GRANT USAGE ON *.* TO `app`@`localhost`"];
    case 'processes': return grid(['id', 'user', 'db', 'command', 'time'], [['8', 'root', 'shop', 'Query', '0']]);
    case 'variables': return [{ name: 'max_connections', value: '151', category: '', help: 'Maximum simultaneous clients.' }, { name: 'sql_mode', value: 'STRICT_TRANS_TABLES', category: '', help: '' }];
    case 'backups': return [{ name: 'mysql-shop-20261207-101500.sql', path: 'backups/mysql-shop-20261207-101500.sql', bytes: 48213 }];
    case 'backup': return 'C:\\liberty\\data\\backups\\shop.sql';
    case 'project_databases': case 'snapshots': case 'artisan_commands': return [];
    case 'migration_status': return 'Migration name ........ Ran';
    case 'tasks': return [{ id: 'test', label: 'Test', command: 'cargo test' }, { id: 'build', label: 'Build', command: 'cargo build' }];
    case 'project_packages': return { lang: args.name === 'api' ? 'rust' : 'php', installed: [{ name: 'laravel-rust', version: '0.4.0', dev: false }, { name: 'serde', version: '1.0.229', dev: false }], recommended: [{ name: 'reqwest', purpose: 'HTTP client', dev: false }, { name: 'insta', purpose: 'Snapshot tests', dev: true }] };
    case 'package_search': return [{ name: 'uuid', description: 'Generate and parse UUIDs.', version: '1.19.0', note: '400.0M downloads' }];
    case 'project': return { lang: args.name === 'api' ? 'rust' : 'php', name: args.name, dir: `C:\\liberty\\www\\${args.name}`, version: '12.0.0', requires_php: '^8.3', php: '8.5.13', database: 'mysql', app_url: `https://${args.name}.test`, packages: [], production: false };
    case 'health': return [{ id: 'env', ok: true, title: '.env file', detail: 'Present', fix: null }];
    case 'env_plan': case 'project_services': return [];
    case 'app_processes': return args.name === 'blog' ? [{ kind: 'dev', label: 'Dev server', command: 'npm run dev', state: 'stopped', message: '' }] : [];
    case 'agents': return { boost: false, connected: false, shared: false, snippet: '{}' };
    default: return null;
  }
}
