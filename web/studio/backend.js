// Studio backend: the Rust plugins (crates/gizmo-studio) behind one interface.
//
// Served by `gizmo studio`, calls go to the native server (`POST api/call/<plugin>/<op>`);
// hosted, the same registry runs as WASM in the page. `?backend=wasm` forces WASM.
//
//   const b = await backend();
//   b.mode                                  // 'native' | 'wasm'
//   b.plugins                               // [{ id, label, roles, ops }]
//   await b.call('layered-svg/compile', {}, svgText)   // → JSON result; throws Error on failure
//   await b.generate('layered-svg', { drawing: 'main' }, srcText)
//                                           // → { path: text } of the files the editor generates

const WASM_MODULE = '../engines/studio/pkg/gizmo_studio.js';
const enc = new TextEncoder();

function bytes(data) {
  if (data == null) return new Uint8Array();
  if (typeof data === 'string') return enc.encode(data);
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  throw new TypeError('backend payload must be a string, Uint8Array or ArrayBuffer');
}

function framed(args, data) {
  const head = enc.encode(JSON.stringify(args ?? null) + '\n');
  const payload = bytes(data);
  const body = new Uint8Array(head.length + payload.length);
  body.set(head);
  body.set(payload, head.length);
  return body;
}

async function post(url, body) {
  const res = await fetch(url, { method: 'POST', body });
  const out = await res.json().catch(() => ({ error: `HTTP ${res.status}` }));
  if ('error' in out) throw new Error(out.error);
  return out.ok;
}

function wasmError(e) {
  return new Error(typeof e === 'string' ? e : e?.message || String(e));
}

async function nativeBackend() {
  const r = await fetch('api/plugins', { cache: 'no-store' });
  if (!r.ok || !(r.headers.get('content-type') || '').includes('json')) return null;
  const plugins = await r.json();
  if (!Array.isArray(plugins)) return null;
  return {
    mode: 'native',
    plugins,
    call: (path, args = {}, data = null) => post(`api/call/${path}`, framed(args, data)),
    generate: async (editor, roles, source) => (await post(`api/generate/${editor}`, framed({ roles }, source))).files,
  };
}

async function wasmBackend() {
  const mod = await import(WASM_MODULE);
  await mod.default();
  return {
    mode: 'wasm',
    plugins: JSON.parse(mod.describe()),
    async call(path, args = {}, data = null) {
      try {
        return JSON.parse(mod.call(path, JSON.stringify(args ?? null), bytes(data)));
      } catch (e) {
        throw wasmError(e);
      }
    },
    async generate(editor, roles, source) {
      try {
        return JSON.parse(mod.generate(editor, JSON.stringify({ roles }), bytes(source))).files;
      } catch (e) {
        throw wasmError(e);
      }
    },
  };
}

let backendPromise = null;

/** The Studio backend, chosen once per page. */
export function backend() {
  if (!backendPromise) {
    backendPromise = (async () => {
      const forceWasm = new URLSearchParams(location.search).get('backend') === 'wasm';
      if (!forceWasm) {
        const native = await nativeBackend().catch(() => null);
        if (native) return native;
      }
      return wasmBackend();
    })();
  }
  return backendPromise;
}
