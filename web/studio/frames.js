// Editors in frames, message protocol v1 (docs/packages.md). Studio's side:
//
//   const ed = openFrameEditor(container, { url, block, value, schema, issues, onChange, context });
//   ed.setValue(v); ed.setIssues(list); ed.close();
//
// Messages are `{ gizmoEditor: 1, type, … }`:
//   editor → Studio   ready { types }            change { value }       request-context {}
//   Studio → editor   load { value, blockType, schema, label, issues }       issues { issues }
//                     context { doc, interface }
// Preinstalled editors share Studio's origin; others load cross-origin in a sandboxed frame and
// can only talk to Studio by these messages.

export const PROTOCOL = 1;
const READY_TIMEOUT_MS = 15000;

export function openFrameEditor(container, { url, block, value, schema, issues = [], onChange, context }) {
  const href = new URL(url, location.href);
  const origin = href.origin;
  const sameOrigin = origin === location.origin;
  const frame = document.createElement('iframe');
  frame.className = 'ps-editor-frame';
  frame.title = `${block.label} editor`;
  if (!sameOrigin) frame.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-popups allow-downloads');
  frame.src = href.href;
  const note = document.createElement('div');
  note.className = 'ps-frame-note hidden';
  container.replaceChildren(frame, note);

  let ready = false;
  let cur = { value, issues };
  const send = (type, body = {}) => frame.contentWindow?.postMessage({ gizmoEditor: PROTOCOL, type, ...body }, origin);
  const load = () =>
    send('load', { value: cur.value, blockType: block.type, schema, label: block.label, issues: cur.issues });

  const timer = setTimeout(() => {
    if (ready) return;
    note.textContent = `The editor at ${href.href} did not answer (it must send a \`ready\` message, protocol ${PROTOCOL}).`;
    note.classList.remove('hidden');
  }, READY_TIMEOUT_MS);

  function onMessage(e) {
    if (e.source !== frame.contentWindow || e.origin !== origin) return;
    const m = e.data;
    if (!m || m.gizmoEditor !== PROTOCOL) return;
    if (m.type === 'ready') {
      ready = true;
      clearTimeout(timer);
      note.classList.add('hidden');
      if (Array.isArray(m.types) && m.types.length && !m.types.includes(block.type)) {
        note.textContent = `This editor handles ${m.types.join(', ')}, not ${block.type}.`;
        note.classList.remove('hidden');
      }
      load();
    } else if (m.type === 'change' && ready) {
      cur.value = m.value;
      onChange?.(m.value);
    } else if (m.type === 'request-context') {
      send('context', context?.() || {});
    }
  }
  addEventListener('message', onMessage);

  return {
    frame,
    setValue(v) {
      cur.value = v;
      if (ready) load();
    },
    setIssues(list) {
      cur.issues = list;
      if (ready) send('issues', { issues: list });
    },
    sendContext() {
      if (ready) send('context', context?.() || {});
    },
    close() {
      clearTimeout(timer);
      removeEventListener('message', onMessage);
      frame.remove();
    },
  };
}
