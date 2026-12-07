import { api } from './api';
import { act } from './state.svelte';

/** Progress 0..1 per "service version", kept while the user moves between screens. */
export const downloads = $state<Record<string, number>>({});
export const installing = $state<Record<string, boolean>>({});

export async function install(service: string, version: string): Promise<boolean> {
  const key = `${service} ${version}`;
  installing[key] = true;
  const ok = await act(`install ${key}`, () => api('install', { service, version }), `Installed ${service} ${version}`);
  delete installing[key];
  delete downloads[key];
  return ok;
}
