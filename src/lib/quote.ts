/** Pisahkan teks pesan user menjadi potongan biasa dan kutipan (baris berawalan ">"), untuk ditampilkan. */
export function splitQuotes(text: string): { quote: boolean; text: string }[] {
  const out: { quote: boolean; text: string }[] = [];
  for (const line of text.split('\n')) {
    const m = /^> ?(.*)$/.exec(line);
    const quote = m !== null;
    const body = m ? m[1] : line;
    const last = out[out.length - 1];
    if (last && last.quote === quote) last.text += `\n${body}`;
    else out.push({ quote, text: body });
  }
  return out.map((p) => ({ ...p, text: p.text.replace(/^\n+|\n+$/g, '') })).filter((p) => p.text);
}
