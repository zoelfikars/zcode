/** Cari file berdasarkan potongan path; nama yang berawalan cocok didahulukan. `lowered` = list versi huruf kecil. */
export function searchFiles(list: string[], lowered: string[], query: string): string[] {
  const q = query.toLowerCase();
  if (!q) return list;
  const hits: { i: number; s: number }[] = [];
  for (let i = 0; i < list.length; i++) {
    const lf = lowered[i];
    if (!lf.includes(q)) continue;
    const name = lf.slice(lf.lastIndexOf('/') + 1);
    hits.push({ i, s: name.startsWith(q) ? 0 : name.includes(q) ? 1 : 2 });
  }
  hits.sort((x, y) => x.s - y.s || list[x.i].length - list[y.i].length);
  return hits.map((h) => list[h.i]);
}
