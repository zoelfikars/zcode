import type { Message, Pasted } from './types';

const MAX_TEXT = 200 * 1024;
const MAX_SIDE = 2000; // gambar lebih besar diperkecil: hemat token dan di bawah batas provider
const MAX_IMAGE = 3.5 * 1024 * 1024;
const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];

const dataUrl = (file: Blob) =>
  new Promise<string>((ok, fail) => {
    const r = new FileReader();
    r.onload = () => ok(r.result as string);
    r.onerror = () => fail(r.error);
    r.readAsDataURL(file);
  });

async function image(file: File): Promise<Pasted> {
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, MAX_SIDE / Math.max(bitmap.width, bitmap.height));
  let url: string;
  let mediaType = file.type;
  if (scale === 1 && file.size <= MAX_IMAGE && IMAGE_TYPES.includes(file.type)) {
    url = await dataUrl(file);
  } else {
    const canvas = document.createElement('canvas');
    canvas.width = Math.round(bitmap.width * scale);
    canvas.height = Math.round(bitmap.height * scale);
    const g = canvas.getContext('2d')!;
    g.fillStyle = '#fff'; // JPEG tidak punya transparansi
    g.fillRect(0, 0, canvas.width, canvas.height);
    g.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    mediaType = 'image/jpeg';
    url = canvas.toDataURL(mediaType, 0.85);
  }
  bitmap.close();
  return { type: 'image', name: file.name || 'image.png', mediaType, data: url.slice(url.indexOf(',') + 1) };
}

async function text(file: File): Promise<Pasted> {
  if (file.size > MAX_TEXT) throw new Error(`${file.name} is larger than 200 KB`);
  const binary = new Error(`${file.name} is not a text file or image (PDF, Word and archives are not supported yet)`);
  let content: string;
  try {
    content = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
  } catch {
    throw binary;
  }
  if (content.includes('\0')) throw binary;
  return { type: 'text', name: file.name || 'pasted.txt', content };
}

export const readPasted = (file: File) => (file.type.startsWith('image/') ? image(file) : text(file));

/** Lampiran tempelan di sebuah pesan, untuk dikirim ulang saat edit / regenerate. */
export function pastedOf(message: Message): Pasted[] {
  return message.parts.flatMap((p): Pasted[] =>
    p.type === 'image' ? [{ type: 'image', name: p.name, mediaType: p.mediaType, data: p.data }]
      : p.type === 'file' && p.pasted ? [{ type: 'text', name: p.path, content: p.content }]
        : []);
}
