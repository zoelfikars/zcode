import type { Commit } from './types';

/** Potongan garis dalam satu baris: kolom asal/tujuan, `half` menandai dari mana ke mana. */
export interface Edge { from: number; to: number; half: 'top' | 'bottom'; color: number }
export interface GraphRow { commit: Commit; col: number; edges: Edge[] }

/** Susun jalur graph. `commits` harus urut anak sebelum induk (git log --date-order). */
export function layout(commits: Commit[]): { rows: GraphRow[]; width: number } {
  const lanes: (string | null)[] = []; // hash yang ditunggu tiap kolom
  let width = 1;
  const free = () => {
    const i = lanes.indexOf(null);
    return i >= 0 ? i : lanes.push(null) - 1;
  };
  const rows = commits.map((commit) => {
    const edges: Edge[] = [];
    let col = lanes.indexOf(commit.hash);
    if (col < 0) col = free();
    lanes.forEach((want, i) => {
      if (want === null) return;
      if (want === commit.hash) {
        edges.push({ from: i, to: col, half: 'top', color: i });
        lanes[i] = null;
      } else {
        edges.push({ from: i, to: i, half: 'top', color: i }, { from: i, to: i, half: 'bottom', color: i });
      }
    });
    commit.parents.forEach((p, n) => {
      let j = n === 0 ? col : lanes.indexOf(p);
      if (j < 0) j = free();
      lanes[j] = p;
      edges.push({ from: col, to: j, half: 'bottom', color: j });
    });
    width = Math.max(width, lanes.length, col + 1);
    while (lanes.length && lanes[lanes.length - 1] === null) lanes.pop();
    return { commit, col, edges };
  });
  return { rows, width };
}
