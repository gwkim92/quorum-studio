// 외부 브라우저가 닿으면 안 되는 주소(루프백·사설·링크 로컬·공유·멀티캐스트, IPv6에 품은 IPv4 포함)를 판정합니다.
// 외부 브라우저 요청 판정(browser-control)과 연결 필터 프록시(egress-proxy)가 함께 씁니다.

// IPv4 주소 앞 두 칸을 받아 사설·루프백·링크 로컬·공유(CGNAT)·멀티캐스트·예약 대역이면 true입니다.
function privateV4(a, b) {
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a >= 224) return true;
  return false;
}

// IPv6 표기를 16바이트로 바꿉니다(::, 끝의 IPv4 점 표기 포함). 형식이 틀리면 null입니다.
export function parseIpv6(text) {
  let host = String(text || '').toLowerCase();
  const zone = host.indexOf('%');
  if (zone >= 0) host = host.slice(0, zone);
  if (!host.includes(':')) return null;
  let tail = [];
  const dotted = /(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (dotted) {
    const parts = dotted.slice(1).map(Number);
    if (parts.some(n => n > 255)) return null;
    tail = [(parts[0] << 8) | parts[1], (parts[2] << 8) | parts[3]];
    const prefix = host.slice(0, dotted.index);
    if (prefix.endsWith('::')) host = prefix;
    else if (prefix.endsWith(':')) host = prefix.slice(0, -1);
    else return null;
  }
  const halves = host.split('::');
  if (halves.length > 2) return null;
  const toWords = part => (part ? part.split(':') : []).map(word => (/^[0-9a-f]{1,4}$/u.test(word) ? parseInt(word, 16) : NaN));
  const head = toWords(halves[0]);
  const rest = halves.length === 2 ? toWords(halves[1]) : [];
  if ([...head, ...rest].some(Number.isNaN)) return null;
  const total = head.length + rest.length + tail.length;
  let words;
  if (halves.length === 2) {
    if (total > 7) return null;
    words = [...head, ...new Array(8 - total).fill(0), ...rest, ...tail];
  } else {
    if (total !== 8) return null;
    words = [...head, ...tail];
  }
  return words;
}

// IP 주소 문자열(IPv4·IPv6)이 외부 브라우저가 닿으면 안 되는 주소인지 판정합니다.
// IPv6 안에 IPv4를 품은 표기(매핑 ::ffff:, 호환 ::, NAT64 64:ff9b::, 6to4 2002::)는 안의 IPv4로 다시 판정합니다.
export function isPrivateAddress(address) {
  const host = String(address || '').replace(/^\[|\]$/gu, '').toLowerCase();
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (v4) {
    const parts = v4.slice(1).map(Number);
    if (parts.some(n => n > 255)) return true;
    return privateV4(parts[0], parts[1]);
  }
  const words = parseIpv6(host);
  if (!words) return false;
  const embedded = (hi, lo) => privateV4(hi >> 8, hi & 0xff) || (hi === 0 && lo === 0);
  const zeroUntil = n => words.slice(0, n).every(word => word === 0);
  if (words.every(word => word === 0)) return true; // ::
  if (zeroUntil(7) && words[7] === 1) return true; // ::1
  if (zeroUntil(5) && words[5] === 0xffff) return embedded(words[6], words[7]); // ::ffff:a.b.c.d
  if (zeroUntil(6)) return embedded(words[6], words[7]); // ::a.b.c.d(옛 호환 표기)
  if (words[0] === 0x64 && words[1] === 0xff9b) {
    if (words[2] === 1) return true; // 64:ff9b:1::/48 사설 NAT64
    if (words.slice(2, 6).every(word => word === 0)) return embedded(words[6], words[7]);
  }
  if (words[0] === 0x2002) return embedded(words[1], words[2]); // 6to4
  if (words[0] === 0x2001 && words[1] === 0) return true; // Teredo: 안의 주소를 믿을 수 없어 막습니다.
  const first = words[0];
  if ((first & 0xfe00) === 0xfc00) return true; // fc00::/7 고유 로컬
  if ((first & 0xffc0) === 0xfe80 || (first & 0xffc0) === 0xfec0) return true; // 링크 로컬·옛 사이트 로컬
  if ((first & 0xff00) === 0xff00) return true; // 멀티캐스트
  return false;
}
