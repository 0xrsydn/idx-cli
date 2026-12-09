// Writes the PNG icons in public/ from public/favicon.svg.
//   cd web && node scripts/gen-icons.mjs
import { readFile, writeFile } from 'node:fs/promises';
import sharp from 'sharp';

const pub = new URL('../public/', import.meta.url);
const tile = await readFile(new URL('favicon.svg', pub), 'utf8');
const maskable = tile.replace('rx="7"', 'rx="0"').replace('translate(5 3)', 'translate(8.2 7.6) scale(.7)');
const png = (svg, size) => sharp(Buffer.from(svg), { density: 72 * (size / 32) * 4 }).resize(size, size).png().toBuffer();

for (const [name, svg, size] of [
	['apple-touch-icon.png', tile.replace('rx="7"', 'rx="0"'), 180],
	['icon-192.png', tile, 192],
	['icon-512.png', tile, 512],
	['icon-maskable-512.png', maskable, 512],
]) {
	await writeFile(new URL(name, pub), await png(svg, size));
}
