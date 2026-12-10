// Compact text syntax for the fsm engine's structured guards (Studio sugar only; configs always
// store the JSON form the engine reads):  n >= 3 && armed      !armed || (a < b && c == 1)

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
    return g.not.var !== undefined && !g.not.op && typeof g.not.value !== 'string' ? `!${inner}` : `!(${formatGuard(g.not)})`;
  }
  const op = g.op || '!=';
  const rhs = g.value ?? 0;
  if (op === '!=' && typeof rhs === 'number' && rhs === 0) return g.var;
  return `${g.var} ${op} ${rhs}`;
}
