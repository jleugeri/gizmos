// Studio on a project's instances (`gizmo studio <folder>`, `gizmo mcp`'s `open_studio`): the
// server holds them (`/api/workspace`), Studio shows them and sends its edits back, and changes
// made elsewhere (an agent's tools, undo there) come in while the page is open.

const b64 = (bytes) => {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
};
const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

const fingerprint = (x) => JSON.stringify([x.doc, [...x.assets.keys()], [...x.assets.values()].map((b) => b.length)]);

// What the page last sent or received of an instance is its `wsSent` fingerprint.
const fromServer = (x) => {
  const y = { slug: x.slug, doc: x.doc, assets: new Map(Object.entries(x.assets || {}).map(([k, v]) => [k, unb64(v)])), wsVersion: x.version };
  y.wsSent = fingerprint(y);
  return y;
};

/** The project's instances if Studio is served on one, else null. */
export async function openWorkspace() {
  if (!new URLSearchParams(location.search).has('workspace')) return null;
  const r = await fetch('/api/workspace', { cache: 'no-store' }).catch(() => null);
  if (!r?.ok) return null;
  const data = await r.json();
  return { root: data.root, version: data.version, instances: data.instances.map(fromServer) };
}

/** Send every instance of `list` the page changed since it last sent or received it. */
export async function sendChanged(list) {
  for (const x of list) {
    const f = fingerprint(x);
    if (x.wsSent === f) continue;
    const body = JSON.stringify({ doc: x.doc, assets: Object.fromEntries([...x.assets].map(([k, v]) => [k, b64(v)])) });
    const r = await fetch(`/api/workspace/instance?slug=${encodeURIComponent(x.slug)}`, { method: 'PUT', body });
    const j = await r.json();
    if (!r.ok) throw new Error(j.error || r.statusText);
    x.wsVersion = j.version;
    x.wsSent = f;
  }
}

/** Remove instance `slug`: the server moves its folder to the Trash; returns `{ version, trash }`. */
export async function removeFromWorkspace(slug) {
  const r = await fetch(`/api/workspace/instance?slug=${encodeURIComponent(slug)}`, { method: 'DELETE' });
  const j = await r.json();
  if (!r.ok) throw new Error(j.error || r.statusText);
  return j;
}

/**
 * Watch the server: `onChange(instances, gone)` gets the instances changed elsewhere (newer than
 * the page has), as `{ slug, doc, assets, wsVersion }`, and the slugs of those removed there.
 */
export function watchWorkspace(ws, known, onChange) {
  (async () => {
    for (;;) {
      const r = await fetch(`/api/workspace/wait?since=${ws.version}`, { cache: 'no-store' }).catch(() => null);
      if (!r?.ok) {
        await new Promise((res) => setTimeout(res, 3000));
        continue;
      }
      const { version } = await r.json();
      if (version <= ws.version) continue;
      const all = await (await fetch('/api/workspace', { cache: 'no-store' })).json();
      ws.version = all.version;
      const mine = known();
      // Newer than the page has and different (the page's own edit coming back is neither).
      const newer = [];
      const there = new Set(all.instances.map((x) => x.slug));
      // Gone there (a folder removed): only those the server had (sent or received).
      const gone = mine.filter((y) => y.wsVersion != null && !there.has(y.slug)).map((y) => y.slug);
      for (const x of all.instances.map(fromServer)) {
        const have = mine.find((y) => y.slug === x.slug);
        if (have && (have.wsVersion ?? -1) >= x.wsVersion) continue;
        if (have && fingerprint(have) === x.wsSent) have.wsVersion = x.wsVersion;
        else newer.push(x);
      }
      if (newer.length || gone.length) onChange(newer, gone);
    }
  })();
}
