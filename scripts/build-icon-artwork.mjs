// Run from the repository root with Node and ffmpeg on PATH.
import { readdirSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

const size = 640;
const pixelCount = size * size;
const packs = 'design/icon-packs';

function ffmpeg(args, input) {
  const result = spawnSync('ffmpeg', ['-v', 'error', '-nostdin', ...args], {
    input, maxBuffer: 8 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(result.stderr.toString());
  return result.stdout;
}

function clearExterior(rgba) {
  // Transparent masters already have finished edges, including their dark binding and thread.
  for (let alpha = 3; alpha < rgba.length; alpha += 4) {
    if (rgba[alpha] < 255) return;
  }
  const channels = [[], [], []];
  const boundary = [];
  for (let n = 0; n < size; n++) {
    for (const pixel of [n, pixelCount - size + n, n * size, n * size + size - 1]) {
      boundary.push(pixel);
      channels.forEach((channel, i) => channel.push(rgba[pixel * 4 + i]));
    }
  }
  const matte = channels.map((channel) => channel.sort((a, b) => a - b)[channel.length >> 1]);
  const queue = new Uint32Array(pixelCount);
  const seen = new Uint8Array(pixelCount);
  let head = 0;
  let tail = 0;
  function visit(pixel) {
    if (seen[pixel]) return;
    seen[pixel] = 1;
    const offset = pixel * 4;
    if (matte.some((color, c) => Math.abs(color - rgba[offset + c]) > 17)) return;
    rgba[offset + 3] = 0;
    queue[tail++] = pixel;
  }
  boundary.forEach(visit);
  // Only contiguous exterior is removed. Enclosed dark inlay remains intact.
  while (head < tail) {
    const p = queue[head++];
    if (p % size) visit(p - 1);
    if (p % size < size - 1) visit(p + 1);
    if (p >= size) visit(p - size);
    if (p < pixelCount - size) visit(p + size);
  }
}

for (const pack of readdirSync(packs).filter((name) => /^\d\d-/.test(name))) {
  const source = path.join(packs, pack, 'artwork');
  // The brand exporter owns the full-resolution app mark and its optical sizes.
  const masters = readdirSync(source).filter((entry) => entry.endsWith('.png') && entry !== 'app-mark.png');
  if (!masters.length) continue;
  const output = path.join('src/assets/artwork', pack);
  mkdirSync(output, { recursive: true });
  for (const name of masters) {
    const rgba = ffmpeg(['-i', path.join(source, name), '-frames:v', '1', '-f', 'rawvideo', '-pix_fmt', 'rgba', 'pipe:1']);
    if (rgba.length !== pixelCount * 4) throw new Error('Expected a 640px square master: ' + name);
    clearExterior(rgba);
    ffmpeg(['-f', 'rawvideo', '-pix_fmt', 'rgba', '-video_size', size + 'x' + size, '-i', 'pipe:0',
      '-vf', 'scale=192:192:flags=lanczos', '-frames:v', '1', '-threads', '1', '-c:v', 'libwebp',
      '-quality', '92', '-compression_level', '5', '-y', path.join(output, name.replace(/\.png$/, '.webp'))], rgba);
  }
}
