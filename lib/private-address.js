// 외부 브라우저가 닿으면 안 되는 주소(루프백·사설·링크 로컬·공유·멀티캐스트, IPv6에 품은 IPv4 포함)를 판정합니다.
// 외부 브라우저 요청 판정(browser-control)과 연결 필터 프록시(egress-proxy)가 함께 씁니다.

// IPv4 주소 앞 세 칸을 받아 외부 브라우저가 닿으면 안 되는 대역이면 true입니다.
// 막음: 0/8, 10/8, 100.64/10(CGNAT), 127/8, 169.254/16, 172.16/12, 192.0.0/24(IETF 프로토콜용),
//       192.0.2/24·198.51.100/24·203.0.113/24(문서용), 192.88.99/24(옛 6to4 중계), 192.168/16, 224/4 이상(멀티캐스트·예약·브로드캐스트).
// 둠: 198.18/15(벤치마크용이지만 fake-ip 방식 DNS 프록시가 공개 이름에 이 대역을 돌려주므로 공개로 봅니다).
function privateV4(a, b, c) {
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return true;
  if (a === 192 && b === 88 && c === 99) return true;
  if (a === 198 && b === 51 && c === 100) return true;
  if (a === 203 && b === 0 && c === 113) return true;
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
// IPv6는 안에 IPv4를 품는 표기를 먼저 안의 IPv4로 판정하고, 그 밖에는 전역 유니캐스트(2000::/3)만 공개로 봅니다.
//   안의 IPv4로 판정: ::ffff:0:0/96(매핑), ::ffff:0:0:0/96(SIIT 변환), 64:ff9b::/96(NAT64), 2002::/16(6to4)
//   막음: ::/96(미지정·루프백·옛 호환 표기 전체), 64:ff9b의 나머지(64:ff9b:1::/48 사설 NAT64 포함), 2000::/3 밖 전체
//         (100::/64 폐기용, 5f00::/16, fc00::/7, fe80::/10, ff00::/8 등), 2001::/23(Teredo·벤치마크 등 IETF 프로토콜용),
//         2001:db8::/32·3fff::/20(문서용)
export function isPrivateAddress(address) {
  const host = String(address || '').replace(/^\[|\]$/gu, '').toLowerCase();
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (v4) {
    const parts = v4.slice(1).map(Number);
    if (parts.some(n => n > 255)) return true;
    return privateV4(parts[0], parts[1], parts[2]);
  }
  const words = parseIpv6(host);
  if (!words) return false;
  const embedded = (hi, lo) => privateV4(hi >> 8, hi & 0xff, lo >> 8);
  const zeroUntil = n => words.slice(0, n).every(word => word === 0);
  if (zeroUntil(5) && words[5] === 0xffff) return embedded(words[6], words[7]); // ::ffff:a.b.c.d
  if (zeroUntil(4) && words[4] === 0xffff && words[5] === 0) return embedded(words[6], words[7]); // ::ffff:0:a.b.c.d
  if (zeroUntil(6)) return true; // ::, ::1, ::a.b.c.d
  if (words[0] === 0x64 && words[1] === 0xff9b) {
    if (words.slice(2, 6).every(word => word === 0)) return embedded(words[6], words[7]);
    return true;
  }
  if (words[0] === 0x2002) return embedded(words[1], words[2]); // 6to4
  if ((words[0] & 0xe000) !== 0x2000) return true; // 2000::/3 밖
  if (words[0] === 0x2001 && words[1] < 0x200) return true; // 2001::/23
  if (words[0] === 0x2001 && words[1] === 0xdb8) return true; // 문서용
  if (words[0] === 0x3fff && (words[1] & 0xf000) === 0) return true; // 3fff::/20 문서용
  return false;
}
