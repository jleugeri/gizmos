// Studio's state-machine editor for `player/fsm@1` blocks, over editor protocol v1. The editor
// (`fsm.js`) works on a small context: `inst.configText` (the block's JSON), `inst.views` (the
// drawing's keyframes, for its picture keys), `caps` (the instance's actions) and `commit()`.

import { connect } from '../protocol.js';
import { fsmEditor } from './fsm.js';

const $ = (id) => document.getElementById(id);
const inst = { configText: '{}', views: [] };
let caps = null;

const ctx = {
  inst,
  get caps() {
    return caps;
  },
  setStatus(msg, isError = false) {
    $('status').textContent = msg || '';
    $('status').className = isError ? 'err' : '';
  },
  commit() {
    try {
      studio.change(JSON.parse(inst.configText));
      ctx.setStatus('');
    } catch (err) {
      ctx.setStatus(`Config JSON error: ${err.message}`, true);
    }
    render();
  },
  // The preview runs in Studio, not here: no live state.
  live: () => null,
  onMounted() {},
  onLivePatch() {},
};

function render() {
  const box = $('editor');
  const y = scrollY;
  box.replaceChildren();
  fsmEditor.render(box, ctx);
  scrollTo(0, y);
}

function showIssues(list) {
  $('issues').replaceChildren(
    ...list.map((i) => {
      const li = document.createElement('li');
      li.className = i.severity === 'error' ? 'fsm-issue' : '';
      li.textContent = (i.at ? `${i.at}: ` : '') + i.message;
      return li;
    })
  );
}

const studio = connect({
  types: ['player/fsm@1'],
  load(m) {
    inst.configText = JSON.stringify(m.value ?? {}, null, 2);
    showIssues(m.issues || []);
    render();
    studio.requestContext();
  },
  issues: showIssues,
  context({ doc, interface: iface }) {
    const kf = doc?.views?.schema?.keyframes;
    inst.views = kf && !kf.adapted ? [{ kind: 'svg', assets: { keyframes: JSON.stringify(kf) } }] : [];
    caps = iface || null;
    render();
  },
});
