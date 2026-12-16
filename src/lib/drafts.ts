// Draft composer yang tahan ditutup: teks di localStorage, lampiran tempelan di IndexedDB
// (gambar bisa beberapa MB, melewati kuota localStorage).
import type { Pasted } from './types';

const KEY = 'zcode.drafts';
const STORE = 'pasted';

export function loadTexts(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '{}');
  } catch {
    return {};
  }
}

export function saveTexts(drafts: Record<string, string>) {
  const kept = JSON.stringify(Object.fromEntries(Object.entries(drafts).filter(([, v]) => v)));
  try {
    localStorage.setItem(KEY, kept);
  } catch { /* penyimpanan penuh atau diblokir: draft tetap ada di memori */ }
}

const done = <T>(r: IDBRequest<T>) =>
  new Promise<T>((ok, fail) => {
    r.onsuccess = () => ok(r.result);
    r.onerror = () => fail(r.error);
  });

function open() {
  const r = indexedDB.open('zcode-drafts', 1);
  r.onupgradeneeded = () => r.result.createObjectStore(STORE);
  return done(r);
}

export async function loadPasted(): Promise<Record<string, Pasted[]>> {
  try {
    const db = await open();
    const store = db.transaction(STORE).objectStore(STORE);
    const [keys, values] = await Promise.all([done(store.getAllKeys()), done(store.getAll())]);
    db.close();
    return Object.fromEntries(keys.map((k, i) => [String(k), values[i] as Pasted[]]));
  } catch {
    return {};
  }
}

export async function savePasted(drafts: Record<string, Pasted[]>) {
  try {
    const db = await open();
    const store = db.transaction(STORE, 'readwrite').objectStore(STORE);
    store.clear();
    for (const [id, items] of Object.entries(drafts)) if (items.length) store.put(items, id);
    db.close(); // menunggu transaksi selesai dulu
  } catch { /* sama seperti di atas */ }
}
