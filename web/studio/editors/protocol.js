// The editor side of Studio's editor protocol v1 (docs/packages.md). An editor in a frame:
//
//   import { connect } from './protocol.js';
//   const studio = connect({
//     types: ['gizmo/keyed-svg@1'],
//     load({ value, blockType, schema, label, issues }) { … show it … },
//     issues(list) { … },                 // issues for this block, pointers relative to it
//     context({ doc, interface }) { … },  // after studio.requestContext()
//   });
//   studio.change(newValue);              // after every edit
//
// Studio is the frame's parent; messages go only to the origin that sent `load`.

export const PROTOCOL = 1;

export function connect({ types = [], load, issues, context }) {
  let studioOrigin = null;
  addEventListener('message', (e) => {
    if (e.source !== parent) return;
    const m = e.data;
    if (!m || m.gizmoEditor !== PROTOCOL) return;
    if (m.type === 'load') {
      studioOrigin = e.origin;
      load?.(m);
    } else if (e.origin !== studioOrigin) {
      return;
    } else if (m.type === 'issues') {
      issues?.(m.issues || []);
    } else if (m.type === 'context') {
      context?.(m);
    }
  });
  const send = (type, body = {}) => {
    if (studioOrigin) parent.postMessage({ gizmoEditor: PROTOCOL, type, ...body }, studioOrigin);
  };
  // `ready` goes out before Studio's origin is known (Studio checks the frame it came from).
  parent.postMessage({ gizmoEditor: PROTOCOL, type: 'ready', types }, '*');
  return {
    change: (value) => send('change', { value }),
    requestContext: () => send('request-context'),
  };
}
