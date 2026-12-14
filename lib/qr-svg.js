// 의존성 없는 QR 코드(Version 1~10, Error Correction M, Byte 모드) SVG 생성기입니다.

const ALIGNMENT_POSITIONS = {
  1: [],
  2: [6, 18],
  3: [6, 22],
  4: [6, 26],
  5: [6, 30],
  6: [6, 34],
  7: [6, 22, 38],
  8: [6, 24, 42],
  9: [6, 26, 46],
  10: [6, 28, 50],
};

// Version 1~10, Level M 블록 정의: [ecCodewordsPerBlock, group1Blocks, group1Data, group2Blocks, group2Data]
const VERSION_TABLE_M = {
  1: [10, 1, 16, 0, 0],
  2: [16, 1, 28, 0, 0],
  3: [26, 1, 44, 0, 0],
  4: [18, 2, 32, 0, 0],
  5: [24, 2, 43, 0, 0],
  6: [16, 4, 27, 0, 0],
  7: [18, 4, 31, 0, 0],
  8: [22, 2, 38, 2, 39],
  9: [22, 3, 36, 2, 37],
  10: [26, 4, 43, 1, 44],
};

const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);
{
  let x = 1;
  for (let i = 0; i < 255; i++) {
    GF_EXP[i] = x;
    GF_EXP[i + 255] = x;
    GF_LOG[x] = i;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
  }
}

function gfMul(a, b) {
  if (a === 0 || b === 0) return 0;
  return GF_EXP[GF_LOG[a] + GF_LOG[b]];
}

function rsGeneratorPoly(degree) {
  let poly = new Uint8Array([1]);
  for (let i = 0; i < degree; i++) {
    const next = new Uint8Array(poly.length + 1);
    const factor = GF_EXP[i];
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j];
      next[j + 1] ^= gfMul(poly[j], factor);
    }
    poly = next;
  }
  return poly;
}

function rsComputeEcc(data, ecCount) {
  const gen = rsGeneratorPoly(ecCount);
  const res = new Uint8Array(ecCount);
  for (const byte of data) {
    const factor = byte ^ res[0];
    res.copyWithin(0, 1);
    res[ecCount - 1] = 0;
    if (factor !== 0) {
      for (let j = 0; j < ecCount; j++) {
        res[j] ^= gfMul(gen[j + 1], factor);
      }
    }
  }
  return res;
}

function chooseVersion(byteLength) {
  for (let ver = 1; ver <= 10; ver++) {
    const [, g1c, g1d, g2c, g2d] = VERSION_TABLE_M[ver];
    const dataBytes = g1c * g1d + g2c * g2d;
    const countBits = ver < 10 ? 8 : 16;
    const maxBytes = Math.floor((dataBytes * 8 - 4 - countBits) / 8);
    if (byteLength <= maxBytes) return ver;
  }
  throw new RangeError('QR 코드로 인코딩할 주소가 너무 깁니다(최대 213바이트).');
}

function buildCodewords(bytes, version) {
  const [ecPerBlock, g1c, g1d, g2c, g2d] = VERSION_TABLE_M[version];
  const dataCapacity = g1c * g1d + g2c * g2d;
  const bits = [];
  const pushBits = (val, len) => {
    for (let i = len - 1; i >= 0; i--) bits.push((val >>> i) & 1);
  };

  pushBits(0b0100, 4); // Byte mode
  pushBits(bytes.length, version < 10 ? 8 : 16);
  for (const b of bytes) pushBits(b, 8);

  const totalDataBits = dataCapacity * 8;
  const terminator = Math.min(4, totalDataBits - bits.length);
  pushBits(0, terminator);
  while (bits.length % 8 !== 0) bits.push(0);

  const data = new Uint8Array(dataCapacity);
  for (let i = 0; i < bits.length / 8; i++) {
    let val = 0;
    for (let j = 0; j < 8; j++) val = (val << 1) | bits[i * 8 + j];
    data[i] = val;
  }
  const padBytes = [0xec, 0x11];
  for (let i = bits.length / 8, p = 0; i < dataCapacity; i++, p = (p + 1) % 2) {
    data[i] = padBytes[p];
  }

  const dataBlocks = [];
  const ecBlocks = [];
  let offset = 0;
  for (let i = 0; i < g1c; i++) {
    const block = data.subarray(offset, offset + g1d);
    dataBlocks.push(block);
    ecBlocks.push(rsComputeEcc(block, ecPerBlock));
    offset += g1d;
  }
  for (let i = 0; i < g2c; i++) {
    const block = data.subarray(offset, offset + g2d);
    dataBlocks.push(block);
    ecBlocks.push(rsComputeEcc(block, ecPerBlock));
    offset += g2d;
  }

  const out = [];
  const maxDataLen = Math.max(g1d, g2d);
  for (let i = 0; i < maxDataLen; i++) {
    for (const block of dataBlocks) {
      if (i < block.length) out.push(block[i]);
    }
  }
  for (let i = 0; i < ecPerBlock; i++) {
    for (const block of ecBlocks) {
      out.push(block[i]);
    }
  }
  return Uint8Array.from(out);
}

function createMatrix(version) {
  const size = 17 + version * 4;
  const modules = Array.from({ length: size }, () => new Uint8Array(size));
  const isFunc = Array.from({ length: size }, () => new Uint8Array(size));
  const setFunc = (r, c, dark) => {
    if (r < 0 || c < 0 || r >= size || c >= size) return;
    modules[r][c] = dark ? 1 : 0;
    isFunc[r][c] = 1;
  };

  const drawFinder = (top, left) => {
    for (let dy = -1; dy <= 7; dy++) {
      for (let dx = -1; dx <= 7; dx++) {
        const r = top + dy;
        const c = left + dx;
        if (r < 0 || c < 0 || r >= size || c >= size) continue;
        const dist = Math.max(Math.abs(dy - 3), Math.abs(dx - 3));
        setFunc(r, c, dist !== 2 && dist <= 3);
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, size - 7);
  drawFinder(size - 7, 0);

  for (let i = 8; i < size - 8; i++) {
    const dark = i % 2 === 0;
    setFunc(6, i, dark);
    setFunc(i, 6, dark);
  }

  const centers = ALIGNMENT_POSITIONS[version];
  for (const cy of centers) {
    for (const cx of centers) {
      if ((cy === 6 && cx === 6) || (cy === 6 && cx === size - 7) || (cy === size - 7 && cx === 6)) continue;
      for (let dy = -2; dy <= 2; dy++) {
        for (let dx = -2; dx <= 2; dx++) {
          const dist = Math.max(Math.abs(dy), Math.abs(dx));
          setFunc(cy + dy, cx + dx, dist !== 1);
        }
      }
    }
  }

  setFunc(size - 8, 8, true);

  // Format reserve cells
  for (let i = 0; i < 9; i++) {
    if (i !== 6) {
      setFunc(8, i, false);
      setFunc(i, 8, false);
    }
  }
  for (let i = 0; i < 8; i++) {
    setFunc(8, size - 1 - i, false);
    if (i < 7) setFunc(size - 1 - i, 8, false);
  }

  if (version >= 7) {
    let rem = version << 12;
    for (let i = 17; i >= 12; i--) {
      if ((rem >>> i) & 1) rem ^= 0x1f25 << (i - 12);
    }
    const verBits = (version << 12) | rem;
    for (let i = 0; i < 18; i++) {
      const bit = Boolean((verBits >>> i) & 1);
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFunc(a, b, bit);
      setFunc(b, a, bit);
    }
  }

  return { size, modules, isFunc, setFunc };
}

function drawCodewords(matrix, codewords) {
  const { size, modules, isFunc } = matrix;
  let bitIdx = 0;
  const totalBits = codewords.length * 8;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    const upward = ((right + 1) & 2) === 0;
    for (let step = 0; step < size; step++) {
      const r = upward ? size - 1 - step : step;
      for (let j = 0; j < 2; j++) {
        const c = right - j;
        if (isFunc[r][c]) continue;
        let bit = 0;
        if (bitIdx < totalBits) {
          bit = (codewords[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1;
          bitIdx++;
        }
        modules[r][c] = bit;
      }
    }
  }
}

const MASK_FNS = [
  (r, c) => (r + c) % 2 === 0,
  r => r % 2 === 0,
  (_, c) => c % 3 === 0,
  (r, c) => (r + c) % 3 === 0,
  (r, c) => (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0,
  (r, c) => ((r * c) % 2) + ((r * c) % 3) === 0,
  (r, c) => (((r * c) % 2) + ((r * c) % 3)) % 2 === 0,
  (r, c) => (((r + c) % 2) + ((r * c) % 3)) % 2 === 0,
];

function applyMask(modules, isFunc, size, maskId) {
  const fn = MASK_FNS[maskId];
  const out = modules.map(row => new Uint8Array(row));
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      if (!isFunc[r][c] && fn(r, c)) out[r][c] ^= 1;
    }
  }
  return out;
}

function drawFormatBits(modules, size, maskId) {
  // Error Correction Level M = 0b00
  const data = maskId & 0x7;
  let rem = data << 10;
  for (let i = 14; i >= 10; i--) {
    if ((rem >>> i) & 1) rem ^= 0x537 << (i - 10);
  }
  const bits = ((data << 10) | rem) ^ 0x5412;

  const bit = idx => (bits >>> idx) & 1;
  // Top-left copy: bit 14 (MSB) at (8,0) .. bit 0 (LSB) at (0,8)
  const coordsTopLeft = [
    [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
    [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
  ];
  for (let i = 0; i < 15; i++) {
    const [r, c] = coordsTopLeft[i];
    modules[r][c] = bit(14 - i);
  }
  // Split copy: bottom-left vertical (bits 14..8) & top-right horizontal (bits 7..0)
  for (let i = 0; i < 7; i++) modules[size - 1 - i][8] = bit(14 - i);
  for (let i = 0; i < 8; i++) modules[8][size - 8 + i] = bit(7 - i);
}

function penaltyScore(modules, size) {
  let score = 0;
  // Rule 1: 5+ consecutive same-color modules
  for (let r = 0; r < size; r++) {
    let runColor = modules[r][0];
    let runLen = 1;
    for (let c = 1; c < size; c++) {
      if (modules[r][c] === runColor) runLen++;
      else {
        if (runLen >= 5) score += 3 + (runLen - 5);
        runColor = modules[r][c];
        runLen = 1;
      }
    }
    if (runLen >= 5) score += 3 + (runLen - 5);
  }
  for (let c = 0; c < size; c++) {
    let runColor = modules[0][c];
    let runLen = 1;
    for (let r = 1; r < size; r++) {
      if (modules[r][c] === runColor) runLen++;
      else {
        if (runLen >= 5) score += 3 + (runLen - 5);
        runColor = modules[r][c];
        runLen = 1;
      }
    }
    if (runLen >= 5) score += 3 + (runLen - 5);
  }
  // Rule 2: 2x2 blocks
  for (let r = 0; r < size - 1; r++) {
    for (let c = 0; c < size - 1; c++) {
      const v = modules[r][c];
      if (v === modules[r][c + 1] && v === modules[r + 1][c] && v === modules[r + 1][c + 1]) score += 3;
    }
  }
  // Rule 3: 1:1:3:1:1 finder-like patterns
  const matchPattern = arr => {
    let hits = 0;
    for (let i = 0; i <= arr.length - 11; i++) {
      const p1 = arr[i] === 1 && arr[i + 1] === 0 && arr[i + 2] === 1 && arr[i + 3] === 1 && arr[i + 4] === 1
        && arr[i + 5] === 0 && arr[i + 6] === 1 && arr[i + 7] === 0 && arr[i + 8] === 0 && arr[i + 9] === 0 && arr[i + 10] === 0;
      const p2 = arr[i] === 0 && arr[i + 1] === 0 && arr[i + 2] === 0 && arr[i + 3] === 0 && arr[i + 4] === 1
        && arr[i + 5] === 0 && arr[i + 6] === 1 && arr[i + 7] === 1 && arr[i + 8] === 1 && arr[i + 9] === 0 && arr[i + 10] === 1;
      if (p1 || p2) hits += 40;
    }
    return hits;
  };
  for (let r = 0; r < size; r++) score += matchPattern(modules[r]);
  const col = new Uint8Array(size);
  for (let c = 0; c < size; c++) {
    for (let r = 0; r < size; r++) col[r] = modules[r][c];
    score += matchPattern(col);
  }
  // Rule 4: dark ratio balance
  let dark = 0;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) dark += modules[r][c];
  }
  const percent = (dark * 100) / (size * size);
  const k = Math.floor(Math.abs(percent - 50) / 5);
  score += k * 10;
  return score;
}

export function encodeQrMatrix(text) {
  const bytes = new TextEncoder().encode(String(text || ''));
  if (!bytes.length) throw new RangeError('QR 코드로 인코딩할 내용이 비어 있습니다.');
  const version = chooseVersion(bytes.length);
  const codewords = buildCodewords(bytes, version);
  const matrix = createMatrix(version);
  drawCodewords(matrix, codewords);

  let bestMask = 0;
  let bestScore = Infinity;
  let bestModules = null;
  for (let mask = 0; mask < 8; mask++) {
    const candidate = applyMask(matrix.modules, matrix.isFunc, matrix.size, mask);
    drawFormatBits(candidate, matrix.size, mask);
    const s = penaltyScore(candidate, matrix.size);
    if (s < bestScore) {
      bestScore = s;
      bestMask = mask;
      bestModules = candidate;
    }
  }
  return {
    version,
    mask: bestMask,
    size: matrix.size,
    modules: bestModules.map(row => Array.from(row)),
  };
}

export function renderQrSvg(text, { margin = 4, dark = '#0d1117', light = '#ffffff' } = {}) {
  const { size, modules } = encodeQrMatrix(text);
  const total = size + margin * 2;
  const parts = [];
  for (let r = 0; r < size; r++) {
    let c = 0;
    while (c < size) {
      if (!modules[r][c]) {
        c++;
        continue;
      }
      const start = c;
      while (c < size && modules[r][c]) c++;
      parts.push(`M${start + margin},${r + margin}h${c - start}v1h-${c - start}z`);
    }
  }
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${total} ${total}" role="img" aria-label="QR Code" shape-rendering="crispEdges">`,
    `<rect width="100%" height="100%" fill="${light}"/>`,
    `<path d="${parts.join('')}" fill="${dark}"/>`,
    '</svg>',
  ].join('');
}
