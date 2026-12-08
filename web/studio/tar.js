// Minimal POSIX tar reader/writer for gizmo bundles and Studio exports.

export function parseTar(buf) {
  const bytes = new Uint8Array(buf);
  const files = new Map();
  let off = 0;
  const dec = new TextDecoder();
  while (off + 512 <= bytes.length) {
    const hdr = bytes.subarray(off, off + 512);
    if (hdr.every((b) => b === 0)) break;
    const rawName = dec.decode(hdr.subarray(0, 100)).replace(/\0.*$/, '');
    const prefix = dec.decode(hdr.subarray(345, 500)).replace(/\0.*$/, '');
    const name = (prefix ? `${prefix}/${rawName}` : rawName).replace(/^\.\//, '');
    const sizeOct = dec.decode(hdr.subarray(124, 136)).replace(/\0.*$/, '').trim();
    const size = parseInt(sizeOct, 8) || 0;
    const typeFlag = hdr[156];
    off += 512;
    if ((typeFlag === 0 || typeFlag === 48) && name && size >= 0) {
      files.set(name, bytes.slice(off, off + size));
    }
    off += Math.ceil(size / 512) * 512;
  }
  return files;
}

export function buildTar(entries) {
  const enc = new TextEncoder();
  const blocks = [];
  for (const { name, data } of entries) {
    const bytes = typeof data === 'string' ? enc.encode(data) : new Uint8Array(data);
    const hdr = new Uint8Array(512);
    const writeStr = (off, len, s) => {
      const b = enc.encode(s);
      hdr.set(b.subarray(0, len), off);
    };
    const writeOct = (off, len, val) => {
      const s = val.toString(8).padStart(len - 1, '0') + '\0';
      writeStr(off, len, s);
    };
    // Names over 100 bytes go into the ustar prefix field (split at a '/').
    let base = name;
    let prefix = '';
    if (enc.encode(name).length > 100) {
      const cut = name.lastIndexOf('/', name.length - 2);
      for (let i = cut; i > 0; i = name.lastIndexOf('/', i - 1)) {
        if (enc.encode(name.slice(i + 1)).length <= 100 && enc.encode(name.slice(0, i)).length <= 155) {
          prefix = name.slice(0, i);
          base = name.slice(i + 1);
          break;
        }
      }
      if (!prefix) throw new Error(`Path too long for tar: ${name}`);
    }
    writeStr(0, 100, base);
    if (prefix) writeStr(345, 155, prefix);
    writeOct(100, 8, 0o644);
    writeOct(108, 8, 0);
    writeOct(116, 8, 0);
    writeOct(124, 12, bytes.length);
    writeOct(136, 12, Math.floor(Date.now() / 1000));
    hdr.fill(32, 148, 156);
    hdr[156] = 48; // '0'
    writeStr(257, 6, 'ustar\0');
    writeStr(263, 2, '00');
    let sum = 0;
    for (let i = 0; i < 512; i++) sum += hdr[i];
    writeStr(148, 8, sum.toString(8).padStart(6, '0') + '\0 ');
    blocks.push(hdr);
    blocks.push(bytes);
    const rem = bytes.length % 512;
    if (rem !== 0) blocks.push(new Uint8Array(512 - rem));
  }
  blocks.push(new Uint8Array(1024));
  const total = blocks.reduce((a, b) => a + b.length, 0);
  const out = new Uint8Array(total);
  let pos = 0;
  for (const b of blocks) {
    out.set(b, pos);
    pos += b.length;
  }
  return out;
}
