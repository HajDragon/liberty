import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open, save } from '@tauri-apps/plugin-dialog';

export const native = isTauri();

export async function api<T = any>(method: string, args: Record<string, unknown> = {}): Promise<T> {
  if (native) return invoke<T>('api', { method, args });
  // Browser preview during development only; never part of the built app.
  if (import.meta.env.DEV) return (await import('./mock')).mock(method, args) as T;
  throw new Error('Open this screen inside the Devstack app.');
}

export type Progress = { service: string; version: string; done: number; total: number };

export function onProgress(handler: (p: Progress) => void) {
  if (native) listen<Progress>('progress', (e) => handler(e.payload));
}

export async function pickFile(extensions: string[], title: string): Promise<string | null> {
  if (!native) return null;
  return (await open({ title, multiple: false, filters: [{ name: title, extensions }] })) as string | null;
}

export async function pickFolder(title: string): Promise<string | null> {
  if (!native) return null;
  return (await open({ title, directory: true })) as string | null;
}

export async function pickSave(name: string, extension: string): Promise<string | null> {
  if (!native) return null;
  return save({ defaultPath: name, filters: [{ name: extension.toUpperCase(), extensions: [extension] }] });
}
