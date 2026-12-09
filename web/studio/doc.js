// Instance documents: JSON Pointers, and which block owns an issue (docs/packages.md).

export const escapeToken = (t) => String(t).replace(/~/g, '~0').replace(/\//g, '~1');
export const tokensOf = (ptr) =>
  ptr === '' ? [] : ptr.slice(1).split('/').map((t) => t.replace(/~1/g, '/').replace(/~0/g, '~'));

/** The value at `ptr` (undefined if absent). */
export function getAt(doc, ptr) {
  let cur = doc;
  for (const t of tokensOf(ptr)) {
    if (cur == null || typeof cur !== 'object') return undefined;
    cur = cur[t];
  }
  return cur;
}

/** A copy of `doc` with `value` at `ptr` (objects created on the way; `undefined` removes it). */
export function setAt(doc, ptr, value) {
  const tokens = tokensOf(ptr);
  if (!tokens.length) return value;
  const root = structuredClone(doc ?? {});
  let cur = root;
  tokens.slice(0, -1).forEach((t, n) => {
    // A missing parent of an index (or `-`, the end of an array) is an array.
    if (cur[t] == null || typeof cur[t] !== 'object') cur[t] = /^(\d+|-)$/.test(tokens[n + 1]) ? [] : {};
    cur = cur[t];
  });
  const last = tokens[tokens.length - 1];
  if (value === undefined) {
    if (Array.isArray(cur)) cur.splice(Number(last), 1);
    else delete cur[last];
  } else if (Array.isArray(cur) && last === '-') cur.push(value);
  else cur[last] = value;
  return root;
}

/** Whether `ptr` is `block` or inside it. */
export const within = (ptr, block) => ptr === block || ptr.startsWith(block + '/');

/** The block (pointer) owning `ptr`: the longest block pointer containing it, or null. */
export function ownerOf(ptr, blocks) {
  let best = null;
  for (const b of blocks) if (within(ptr, b) && (best === null || b.length > best.length)) best = b;
  return best;
}

/** Issues grouped by owning block; `''` holds those no block owns. */
export function routeIssues(issues, blocks) {
  const out = new Map([['', []], ...blocks.map((b) => [b, []])]);
  for (const i of issues) out.get(ownerOf(i.at, blocks) ?? '').push(i);
  return out;
}

/** An issue's pointer relative to its block (`/views/x/keyframes` in `/views/x` → `/keyframes`). */
export const relativeTo = (ptr, block) => ptr.slice(block.length);

/** The adaptor marker of a block value, if it is adapted rather than held. */
export const adaptedOf = (v) =>
  v && typeof v === 'object' && !Array.isArray(v) && v.adapted && typeof v.adapted === 'object' ? v.adapted : null;
