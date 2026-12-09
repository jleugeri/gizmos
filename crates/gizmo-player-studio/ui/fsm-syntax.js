// Compact text syntax for the fsm engine's structured guards and effects (Studio sugar only;
// configs always store the JSON forms the engine reads).
//
//   guard:   n >= 3 && armed      !armed || (a < b && c == 1)
//   effects: n += 1 max 5; x = 0; y = n; toggle lit; n--

const OPS = ['==', '!=', '<=', '>=', '<', '>'];

function tokenize(src) {
  const out = [];
  const re = /\s*(&&|\|\||==|!=|<=|>=|\+=|-=|\+\+|--|[<>=!();,]|-?\d+(?:\.\d+)?(?:e-?\d+)?|[A-Za-z_][\w.:]*)/y;
  let m;
  let pos = 0;
  while (pos < src.length) {
    re.lastIndex = pos;
    m = re.exec(src);
    if (!m) {
      if (/^\s*$/.test(src.slice(pos))) break;
      throw new Error(`Unexpected “${src.slice(pos).trim().slice(0, 12)}”`);
    }
    out.push(m[1]);
    pos = re.lastIndex;
  }
  return out;
}

const isNum = (t) => t !== undefined && /^-?\d/.test(t);
const isIdent = (t) => t !== undefined && /^[A-Za-z_]/.test(t);

/** Parse guard text into the engine's guard JSON (null for empty text). */
export function parseGuard(text) {
  const src = (text || '').trim();
  if (!src) return null;
  const toks = tokenize(src);
  let i = 0;
  const peek = () => toks[i];
  const eat = (t) => {
    if (toks[i] !== t) throw new Error(`Expected “${t}”${toks[i] ? ` before “${toks[i]}”` : ''}`);
    i++;
  };
  const atom = () => {
    if (peek() === '!') {
      i++;
      return { not: atom() };
    }
    if (peek() === '(') {
      i++;
      const e = expr();
      eat(')');
      return e;
    }
    const v = toks[i++];
    if (!isIdent(v)) throw new Error(`Expected a variable, got “${v ?? 'end'}”`);
    if (!OPS.includes(peek())) return { var: v };
    const op = toks[i++];
    const rhs = toks[i++];
    if (isNum(rhs)) return { var: v, op, value: Number(rhs) };
    if (isIdent(rhs)) return { var: v, op, value: rhs };
    throw new Error(`Expected a number or variable after “${op}”`);
  };
  const conj = () => {
    const parts = [atom()];
    while (peek() === '&&') {
      i++;
      parts.push(atom());
    }
    return parts.length === 1 ? parts[0] : { all: parts };
  };
  const expr = () => {
    const parts = [conj()];
    while (peek() === '||') {
      i++;
      parts.push(conj());
    }
    return parts.length === 1 ? parts[0] : { any: parts };
  };
  const g = expr();
  if (i < toks.length) throw new Error(`Unexpected “${toks[i]}”`);
  return g;
}

/** Every variable a guard reads. */
export function guardVars(g, out = []) {
  if (!g) return out;
  for (const k of ['all', 'any']) for (const x of g[k] || []) guardVars(x, out);
  if (g.not) guardVars(g.not, out);
  if (g.var !== undefined) out.push(g.var);
  if (g.var2) out.push(g.var2);
  if (typeof g.value === 'string') out.push(g.value);
  return out;
}

/** Guard JSON back to text. */
export function formatGuard(g, nested = false) {
  if (!g) return '';
  if (g.all) {
    const s = g.all.map((x) => formatGuard(x, true)).join(' && ');
    return nested && g.all.length > 1 ? `(${s})` : s;
  }
  if (g.any) {
    const s = g.any.map((x) => formatGuard(x, true)).join(' || ');
    return nested && g.any.length > 1 ? `(${s})` : s;
  }
  if (g.not) {
    const inner = formatGuard(g.not, true);
    return g.not.var !== undefined && !g.not.op && !g.not.var2 && typeof g.not.value !== 'string' ? `!${inner}` : `!(${formatGuard(g.not)})`;
  }
  const op = g.op || '!=';
  const rhs = g.var2 ?? g.value ?? 0;
  if (op === '!=' && typeof rhs === 'number' && rhs === 0) return g.var;
  return `${g.var} ${op} ${rhs}`;
}

/** Parse effect text (`;`- or `,`-separated) into the engine's effect list. */
export function parseEffects(text) {
  const src = (text || '').trim();
  if (!src) return [];
  return src
    .split(/[;,\n]/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((stmt) => {
      const t = tokenize(stmt);
      if (t[0] === 'toggle' && isIdent(t[1]) && t.length === 2) return { toggle: t[1] };
      const v = t[0];
      if (!isIdent(v)) throw new Error(`“${stmt}”: expected a variable`);
      if ((t[1] === '++' || t[1] === '--') && t.length === 2) return { add: v, value: t[1] === '++' ? 1 : -1 };
      if (t[1] === '=' && t.length === 3) {
        if (isNum(t[2])) return { set: v, value: Number(t[2]) };
        if (isIdent(t[2])) return { set: v, from: t[2] };
      }
      if ((t[1] === '+=' || t[1] === '-=') && isNum(t[2])) {
        const e = { add: v, value: (t[1] === '+=' ? 1 : -1) * Number(t[2]) };
        for (let k = 3; k < t.length; k += 2) {
          if ((t[k] === 'min' || t[k] === 'max') && isNum(t[k + 1])) e[t[k]] = Number(t[k + 1]);
          else throw new Error(`“${stmt}”: expected “min N” or “max N”`);
        }
        return e;
      }
      throw new Error(`“${stmt}”: use x = 1, x = y, x += 1 [max N], x--, toggle x`);
    });
}

/** Effect list back to text. */
export function formatEffects(effects) {
  return (effects || [])
    .map((e) => {
      if (e.toggle !== undefined) return `toggle ${e.toggle}`;
      if (e.set !== undefined) return e.from ? `${e.set} = ${e.from}` : `${e.set} = ${e.value ?? 0}`;
      if (e.add !== undefined) {
        const v = e.value ?? 1;
        let s = v === 1 && e.min === undefined && e.max === undefined ? `${e.add}++` : v === -1 && e.min === undefined && e.max === undefined ? `${e.add}--` : `${e.add} ${v < 0 ? '-=' : '+='} ${Math.abs(v)}`;
        if (e.min !== undefined) s += ` min ${e.min}`;
        if (e.max !== undefined) s += ` max ${e.max}`;
        return s;
      }
      return JSON.stringify(e);
    })
    .join('; ');
}
