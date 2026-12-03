// 설치형 앱(웹 매니페스트)용 아이콘을 만든다. 의존성 없이 Node만 쓴다.
// 사용: node scripts/make-icons.js
// 그림은 public/index.html의 .brand-mark(32×32 viewBox)를 그대로 키운 것이다:
// 삼각형 선 + 색 점 네 개. 배경은 #0d1117 단색으로 꽉 채우고(모서리는 OS가 깎는다),
// 선은 어두운 테마의 --ink(#f4f4f6)로 칠한다.
// PNG는 거리 함수(SDF)로 한 픽셀을 8×8로 나눠 덮인 비율을 재서 그린다(안티에일리어싱).
import { writeFileSync, mkdirSync } from 'node:fs';
import { deflateSync } from 'node:zlib';

const outDir = new URL('../public/icons/', import.meta.url);
mkdirSync(outDir, { recursive: true });

const BG = '#0d1117';
const LINE = '#f4f4f6';
// .brand-mark 원본 좌표(32×32)
const mark = {
  triangle: [[16, 7], [24, 22], [8, 22]],
  strokeWidth: 2,
  dots: [
    { x: 16, y: 7, r: 2.7, color: '#5b9bff' },
    { x: 24, y: 22, r: 2.7, color: '#f2935c' },
    { x: 8, y: 22, r: 2.7, color: '#a48bfa' },
    { x: 16, y: 17, r: 2.1, color: '#2dd4a0' },
  ],
};
// 그림의 테두리 상자(점 반지름 포함): x 5.3–26.7, y 4.3–24.7 → 가운데 (16, 14.5), 폭 21.4
const box = { cx: 16, cy: 14.5, w: 21.4 };

// scale: 그림 폭이 캔버스에서 차지하는 비율
function layout(size, scale) {
  const k = (size * scale) / box.w;
  const tx = size / 2 - box.cx * k;
  const ty = size / 2 - box.cy * k;
  return { k, tx, ty };
}

function svg(size, scale) {
  const { k, tx, ty } = layout(size, scale);
  const p = ([x, y]) => `${+(x * k + tx).toFixed(2)} ${+(y * k + ty).toFixed(2)}`;
  const [a, b, c] = mark.triangle;
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}">`,
    `  <rect width="${size}" height="${size}" fill="${BG}"/>`,
    `  <path d="M${p(a)} L${p(b)} L${p(c)} Z" fill="none" stroke="${LINE}" stroke-width="${+(mark.strokeWidth * k).toFixed(2)}" stroke-linejoin="round"/>`,
    ...mark.dots.map(d => `  <circle cx="${+(d.x * k + tx).toFixed(2)}" cy="${+(d.y * k + ty).toFixed(2)}" r="${+(d.r * k).toFixed(2)}" fill="${d.color}"/>`),
    '</svg>',
    '',
  ].join('\n');
}

const hex = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16));

function segmentDistance(px, py, [ax, ay], [bx, by]) {
  const dx = bx - ax, dy = by - ay;
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

function raster(size, scale) {
  const { k, tx, ty } = layout(size, scale);
  const tri = mark.triangle.map(([x, y]) => [x * k + tx, y * k + ty]);
  const half = (mark.strokeWidth * k) / 2;
  const dots = mark.dots.map(d => ({ x: d.x * k + tx, y: d.y * k + ty, r: d.r * k, rgb: hex(d.color) }));
  // 그리는 순서: 배경 → 선 → 점(SVG와 같음)
  const layers = [
    { rgb: hex(LINE), inside: (x, y) => Math.min(...[0, 1, 2].map(i => segmentDistance(x, y, tri[i], tri[(i + 1) % 3]))) <= half },
    ...dots.map(d => ({ rgb: d.rgb, inside: (x, y) => Math.hypot(x - d.x, y - d.y) <= d.r })),
  ];
  const bg = hex(BG);
  const N = 8;
  const pixels = Buffer.alloc(size * size * 3);
  for (let py = 0; py < size; py++) {
    for (let px = 0; px < size; px++) {
      const acc = [0, 0, 0];
      for (let sy = 0; sy < N; sy++) {
        for (let sx = 0; sx < N; sx++) {
          const x = px + (sx + 0.5) / N, y = py + (sy + 0.5) / N;
          let rgb = bg;
          for (const layer of layers) if (layer.inside(x, y)) rgb = layer.rgb;
          acc[0] += rgb[0]; acc[1] += rgb[1]; acc[2] += rgb[2];
        }
      }
      const o = (py * size + px) * 3;
      for (let i = 0; i < 3; i++) pixels[o + i] = Math.round(acc[i] / (N * N));
    }
  }
  return pixels;
}

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let i = 0; i < 8; i++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc32(buf) {
  let c = 0xffffffff;
  for (const byte of buf) c = crcTable[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function chunk(type, data) {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}
// 투명 없는 RGB(색 유형 2) 8비트 PNG
function png(size, pixels) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0); ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; ihdr[9] = 2; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;
  const rows = Buffer.alloc(size * (size * 3 + 1));
  for (let y = 0; y < size; y++) pixels.copy(rows, y * (size * 3 + 1) + 1, y * size * 3, (y + 1) * size * 3);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(rows, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

// 일반 아이콘은 그림 폭 62%, maskable은 가운데 80% 안전 영역(반지름 40% 원) 안에 들어가게 56%(가장 먼 점까지 반지름 약 191px < 204.8px).
const ANY = 0.62;
const MASKABLE = 0.56;
const files = [
  ['icon.svg', () => svg(512, ANY)],
  ['icon-192.png', () => png(192, raster(192, ANY))],
  ['icon-512.png', () => png(512, raster(512, ANY))],
  ['icon-maskable-512.png', () => png(512, raster(512, MASKABLE))],
  ['apple-touch-icon.png', () => png(180, raster(180, ANY))],
];
for (const [name, make] of files) {
  writeFileSync(new URL(name, outDir), make());
  console.log('public/icons/' + name);
}
