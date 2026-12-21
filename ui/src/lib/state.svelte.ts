import { api } from './api';

export type Service = {
  id: string; label: string; state: 'stopped' | 'starting' | 'running' | 'stopping' | 'failed';
  version: string; port: number; enabled: boolean; installed: boolean; pid: number | null; message: string;
};
export type SiteInfo = { name: string; dir: string; root: string; php: string | null; https: boolean; in_www: boolean; laravel: boolean; lang: 'php' | 'rust' | 'go' };
export type Overview = {
  version: string; root: string; appearance: string; background: string; autostart: boolean; notifications: boolean; php_in_path: boolean; http_port: number; https_port: number;
  services: Service[]; sites: SiteInfo[]; hosts_pending: boolean; hosts_missing: string[]; vc_runtime: boolean;
};

export const app = $state({
  page: 'dashboard',
  /** Extra target for a page, e.g. which service to configure. */
  focus: '',
  /** Search text a page should start with. */
  query: '',
  overview: null as Overview | null,
  toasts: [] as { id: number; text: string; bad: boolean }[],
  dialog: null as null | Dialog,
  busy: {} as Record<string, boolean>,
  update: null as { latest: string; newer: boolean } | null,
  updateDismissed: false,
  /** The user's own background picture, once loaded. */
  photo: '',
});

export type Dialog = {
  title: string; body: string; code?: string; confirm: string; danger?: boolean;
  /** The user must type this before the button unlocks. */
  type?: string;
  input?: { label: string; value: string; password?: boolean };
  done: (value: string | null) => void;
};

let toastId = 0;
export function toast(text: string, bad = false) {
  const id = ++toastId;
  app.toasts.push({ id, text, bad });
  setTimeout(() => dismiss(id), bad ? 12000 : 3500);
}
export function dismiss(id: number) {
  const i = app.toasts.findIndex((t) => t.id === id);
  if (i >= 0) app.toasts.splice(i, 1);
}

export async function refresh() {
  try {
    app.overview = await api<Overview>('overview');
  } catch (e) {
    toast(String(e), true);
  }
}

/** Run an action once, show its error, then refresh. Returns false if it failed. */
export async function act(key: string, fn: () => Promise<unknown>, done?: string): Promise<boolean> {
  if (app.busy[key]) return false;
  app.busy[key] = true;
  try {
    await fn();
    if (done) toast(done);
    return true;
  } catch (e) {
    toast(String(e).replace(/^Error: /, ''), true);
    return false;
  } finally {
    app.busy[key] = false;
    refresh();
  }
}

/** Resolves with the input value ('' when there is no input), or null if cancelled. */
export function ask(options: Omit<Dialog, 'done'>): Promise<string | null> {
  return new Promise((resolve) => {
    app.dialog = {
      ...options,
      done: (value) => {
        app.dialog = null;
        resolve(value);
      },
    };
  });
}

export function go(page: string, focus = '', query = '') {
  app.page = page;
  app.focus = focus;
  app.query = query;
}

export function bytes(n: number): string {
  if (!n) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
  return `${(n / 1024 ** i).toFixed(i ? 1 : 0)} ${units[i]}`;
}

/** Quiet by default: being offline is not worth an error on every start. */
export async function checkUpdate(loud = false) {
  try {
    app.update = await api('update_check');
  } catch (e) {
    if (loud) toast(String(e).replace(/^Error: /, ''), true);
  }
}

export async function installUpdate() {
  const version = app.update!.latest;
  const ok = await ask({
    title: `Update to Liberty ${version}?`,
    body: 'Liberty downloads it from GitHub, stops the running servers and restarts. The old programs are kept in the backups folder.',
    confirm: 'Update',
  });
  if (ok === null) return;
  // Stays busy until the restart takes the window with it.
  if (await act('update', () => api('update_install'), 'Restarting…')) app.busy.update = true;
}
