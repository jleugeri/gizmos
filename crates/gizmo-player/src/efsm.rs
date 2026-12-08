//! Extended-state pieces of the `fsm` engine: numeric variables, structured guards and effects.
//!
//! Deliberately data-only (no expression language) so configs stay easy to author in Studio
//! and safe to evaluate:
//!
//! ```json
//! { "var": "count", "op": ">=", "value": 3 }          // guard: compare a variable
//! { "var": "a", "op": "<", "var2": "b" }              // … or two variables
//! { "all": [ … ] }, { "any": [ … ] }, { "not": { … } } // combinators
//! { "set": "count", "value": 0 }                      // effect: assign
//! { "add": "count", "value": 1, "max": 5 }            // effect: increment (optionally clamped)
//! { "toggle": "armed" }                               // effect: 0 ↔ 1
//! { "set": "a", "from": "b" }                         // effect: copy another variable
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

pub type Vars = BTreeMap<String, f32>;

/// A variable declaration: a bare number, or `{ value, label, unit, readout }`.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum VarDef {
    Value(f32),
    Full {
        #[serde(default)]
        value: f32,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: String,
        /// Publish as a nav readout (default true).
        #[serde(default = "yes")]
        readout: bool,
    },
}

fn yes() -> bool {
    true
}

impl VarDef {
    pub fn initial(&self) -> f32 {
        match self {
            VarDef::Value(v) => *v,
            VarDef::Full { value, .. } => *value,
        }
    }
    pub fn label<'a>(&'a self, id: &'a str) -> &'a str {
        match self {
            VarDef::Full { label: Some(l), .. } => l,
            _ => id,
        }
    }
    pub fn unit(&self) -> &str {
        match self {
            VarDef::Full { unit, .. } => unit,
            VarDef::Value(_) => "",
        }
    }
    pub fn is_readout(&self) -> bool {
        match self {
            VarDef::Full { readout, .. } => *readout,
            VarDef::Value(_) => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum CmpOp {
    #[serde(rename = "==")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
}

impl CmpOp {
    fn eval(self, a: f32, b: f32) -> bool {
        const EPS: f32 = 1e-6;
        match self {
            CmpOp::Eq => (a - b).abs() <= EPS,
            CmpOp::Ne => (a - b).abs() > EPS,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b + EPS,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a + EPS >= b,
        }
    }
}

fn default_op() -> CmpOp {
    CmpOp::Ne
}

/// A value in a condition or a `set` entry: a number, or the name of a variable.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Operand {
    Num(f32),
    Var(String),
}

impl Default for Operand {
    fn default() -> Self {
        Operand::Num(0.0)
    }
}

impl Operand {
    pub fn eval(&self, vars: &Vars) -> f32 {
        match self {
            Operand::Num(n) => *n,
            Operand::Var(v) => vars.get(v).copied().unwrap_or(0.0),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Guard {
    All {
        all: Vec<Guard>,
    },
    Any {
        any: Vec<Guard>,
    },
    Not {
        not: Box<Guard>,
    },
    /// `{ var, op, value }` where `value` is a number or a variable name (older configs may use
    /// `var2`); `op` defaults to `!=` and `value` to 0, so `{ "var": "armed" }` reads "armed is set".
    Cmp {
        var: String,
        #[serde(default = "default_op")]
        op: CmpOp,
        #[serde(default)]
        value: Operand,
        #[serde(default)]
        var2: Option<String>,
    },
}

impl Guard {
    pub fn eval(&self, vars: &Vars) -> bool {
        match self {
            Guard::All { all } => all.iter().all(|g| g.eval(vars)),
            Guard::Any { any } => any.iter().any(|g| g.eval(vars)),
            Guard::Not { not } => !not.eval(vars),
            Guard::Cmp {
                var,
                op,
                value,
                var2,
            } => {
                let a = vars.get(var).copied().unwrap_or(0.0);
                let b = var2
                    .as_ref()
                    .map(|v| vars.get(v).copied().unwrap_or(0.0))
                    .unwrap_or_else(|| value.eval(vars));
                op.eval(a, b)
            }
        }
    }

    /// Variables this guard reads (for validation).
    pub fn vars<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Guard::All { all } | Guard::Any { any: all } => all.iter().for_each(|g| g.vars(out)),
            Guard::Not { not } => not.vars(out),
            Guard::Cmp {
                var, value, var2, ..
            } => {
                out.push(var);
                if let Some(v) = var2 {
                    out.push(v);
                }
                if let Operand::Var(v) = value {
                    out.push(v);
                }
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Effect {
    Set {
        set: String,
        #[serde(default)]
        value: f32,
        #[serde(default)]
        from: Option<String>,
    },
    Add {
        add: String,
        #[serde(default = "one")]
        value: f32,
        #[serde(default)]
        min: Option<f32>,
        #[serde(default)]
        max: Option<f32>,
    },
    Toggle {
        toggle: String,
    },
}

fn one() -> f32 {
    1.0
}

impl Effect {
    pub fn apply(&self, vars: &mut Vars) {
        match self {
            Effect::Set { set, value, from } => {
                let v = from
                    .as_ref()
                    .map(|f| vars.get(f).copied().unwrap_or(0.0))
                    .unwrap_or(*value);
                vars.insert(set.clone(), v);
            }
            Effect::Add {
                add,
                value,
                min,
                max,
            } => {
                let mut v = vars.get(add).copied().unwrap_or(0.0) + value;
                if let Some(lo) = min {
                    v = v.max(*lo);
                }
                if let Some(hi) = max {
                    v = v.min(*hi);
                }
                vars.insert(add.clone(), v);
            }
            Effect::Toggle { toggle } => {
                let v = vars.get(toggle).copied().unwrap_or(0.0);
                vars.insert(toggle.clone(), if v.abs() > 1e-6 { 0.0 } else { 1.0 });
            }
        }
    }

    pub fn var(&self) -> &str {
        match self {
            Effect::Set { set, .. } => set,
            Effect::Add { add, .. } => add,
            Effect::Toggle { toggle } => toggle,
        }
    }
}

/// A right-hand side in a state's `set` map: a number, or a string `"1.8"`, `"n"`, `"n + 1"`,
/// `"n - 0.5"`.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum SetValue {
    Num(f32),
    /// `{ "op": "=" | "+=" | "-=" | "*=" | "/=", "value": number | "variable" }` (Studio's form).
    Full {
        #[serde(default = "assign_op")]
        op: String,
        value: Operand,
    },
    /// Older string forms: `"n"`, `"n + 1"`, `"+= 1"`.
    Text(String),
}

fn assign_op() -> String {
    "=".into()
}

/// How a `set` entry combines with the current value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
}

/// Right-hand side: a number, or a variable (optionally `± k`, the older `"n + 1"` form).
#[derive(Clone, Debug, PartialEq)]
pub enum Rhs {
    Const(f32),
    Var { var: String, offset: f32 },
}

/// Parsed [`SetValue`]: `"= 1.8"`, `"+= 1"`, `"*= gain"`, `"/= 2"`, or (older forms) a bare
/// number, `"n"`, `"n + 1"`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetExpr {
    pub op: SetOp,
    pub rhs: Rhs,
}

impl SetExpr {
    pub fn parse(v: &SetValue) -> Result<Self, String> {
        let text = match v {
            SetValue::Num(n) => {
                return Ok(SetExpr {
                    op: SetOp::Assign,
                    rhs: Rhs::Const(*n),
                });
            }
            SetValue::Full { op, value } => {
                let op = match op.trim() {
                    "=" => SetOp::Assign,
                    "+=" => SetOp::Add,
                    "-=" => SetOp::Sub,
                    "*=" => SetOp::Mul,
                    "/=" => SetOp::Div,
                    other => return Err(format!("unknown operator `{other}` (use = += -= *= /=)")),
                };
                let rhs = match value {
                    Operand::Num(n) => Rhs::Const(*n),
                    Operand::Var(v) => Rhs::Var {
                        var: v.clone(),
                        offset: 0.0,
                    },
                };
                return Ok(SetExpr { op, rhs });
            }
            SetValue::Text(t) => t.trim(),
        };
        let (op, rest) = [
            ("+=", SetOp::Add),
            ("-=", SetOp::Sub),
            ("*=", SetOp::Mul),
            ("/=", SetOp::Div),
            ("=", SetOp::Assign),
        ]
        .iter()
        .find_map(|(p, op)| text.strip_prefix(p).map(|r| (*op, r.trim())))
        .unwrap_or((SetOp::Assign, text));
        Ok(SetExpr {
            op,
            rhs: Rhs::parse(rest)?,
        })
    }

    /// The new value given the current one.
    pub fn apply(&self, cur: f32, vars: &Vars) -> f32 {
        let r = match &self.rhs {
            Rhs::Const(c) => *c,
            Rhs::Var { var, offset } => vars.get(var).copied().unwrap_or(0.0) + offset,
        };
        match self.op {
            SetOp::Assign => r,
            SetOp::Add => cur + r,
            SetOp::Sub => cur - r,
            SetOp::Mul => cur * r,
            SetOp::Div if r.abs() > 1e-12 => cur / r,
            SetOp::Div => cur,
        }
    }

    pub fn var(&self) -> Option<&str> {
        match &self.rhs {
            Rhs::Var { var, .. } => Some(var),
            Rhs::Const(_) => None,
        }
    }
}

impl Rhs {
    fn parse(text: &str) -> Result<Self, String> {
        if let Ok(n) = text.parse::<f32>() {
            return Ok(Rhs::Const(n));
        }
        let split = text
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '+' || *c == '-')
            .map(|(i, _)| i);
        let (name, offset) = match split {
            Some(i) => {
                let num: f32 = text[i + 1..]
                    .trim()
                    .parse()
                    .map_err(|_| format!("`{text}`: expected a number or a variable"))?;
                let sign = if &text[i..i + 1] == "-" { -1.0 } else { 1.0 };
                (text[..i].trim(), sign * num)
            }
            None => (text, 0.0),
        };
        if name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "_.:()".contains(c))
        {
            return Err(format!("`{text}`: expected a number or a variable"));
        }
        Ok(Rhs::Var {
            var: name.to_string(),
            offset,
        })
    }
}

pub fn apply_all(effects: &[Effect], vars: &mut Vars) {
    for e in effects {
        e.apply(vars);
    }
}

/// Replace `{name}` in `text` with the variable's value (integers without decimals).
/// `{{` / `}}` produce literal braces; unknown names are left as written, so TeX like
/// `$x_{1}$` survives unless a variable is literally called `1`.
pub fn interpolate(text: &str, vars: &Vars) -> String {
    if !text.contains('{') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('{')
            && let Some(j) = tail.find('}')
            && let Some(v) = vars.get(&tail[1..j])
        {
            out.push_str(&format_num(*v));
            rest = &tail[j + 1..];
            continue;
        }
        out.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

pub fn format_num(v: f32) -> String {
    if (v - v.round()).abs() < 1e-4 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, f32)]) -> Vars {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn guards_compare_and_combine() {
        let v = vars(&[("n", 3.0), ("m", 5.0), ("armed", 1.0)]);
        let g: Guard = serde_json::from_str(r#"{"var":"n","op":">=","value":3}"#).unwrap();
        assert!(g.eval(&v));
        let g: Guard = serde_json::from_str(r#"{"var":"n","op":"<","var2":"m"}"#).unwrap();
        assert!(g.eval(&v));
        let g: Guard = serde_json::from_str(r#"{"var":"n","op":"<","value":"m"}"#).unwrap();
        assert!(g.eval(&v));
        let g: Guard = serde_json::from_str(r#"{"var":"armed"}"#).unwrap();
        assert!(g.eval(&v));
        let g: Guard = serde_json::from_str(
            r#"{"all":[{"var":"armed"},{"not":{"any":[{"var":"n","op":"==","value":0},{"var":"m","op":">","value":9}]}}]}"#,
        )
        .unwrap();
        assert!(g.eval(&v));
    }

    #[test]
    fn effects_update_vars() {
        let mut v = vars(&[("n", 4.0), ("src", 7.0)]);
        let effs: Vec<Effect> = serde_json::from_str(
            r#"[{"add":"n","max":5},{"add":"n","max":5},{"toggle":"t"},{"set":"c","from":"src"},{"set":"z","value":2}]"#,
        )
        .unwrap();
        apply_all(&effs, &mut v);
        assert_eq!(v["n"], 5.0);
        assert_eq!(v["t"], 1.0);
        assert_eq!(v["c"], 7.0);
        assert_eq!(v["z"], 2.0);
    }

    #[test]
    fn set_values_parse() {
        let p = |t: &str| SetExpr::parse(&SetValue::Text(t.into()));
        let c = |op, v| SetExpr {
            op,
            rhs: Rhs::Const(v),
        };
        let var = |op, n: &str, o| SetExpr {
            op,
            rhs: Rhs::Var {
                var: n.into(),
                offset: o,
            },
        };
        assert_eq!(p("1.5").unwrap(), c(SetOp::Assign, 1.5));
        assert_eq!(p("= -2").unwrap(), c(SetOp::Assign, -2.0));
        assert_eq!(p("+= 1").unwrap(), c(SetOp::Add, 1.0));
        assert_eq!(p("*= gain").unwrap(), var(SetOp::Mul, "gain", 0.0));
        assert_eq!(p("n").unwrap(), var(SetOp::Assign, "n", 0.0));
        assert_eq!(p("n + 1").unwrap(), var(SetOp::Assign, "n", 1.0));
        assert_eq!(p("v(x)-0.5").unwrap(), var(SetOp::Assign, "v(x)", -0.5));
        assert!(p("n * 2").is_err());
        assert!(p("").is_err());
        assert!(p("+= ").is_err());
        let full: SetValue = serde_json::from_str(r#"{"op":"*=","value":"gain"}"#).unwrap();
        assert_eq!(SetExpr::parse(&full).unwrap(), var(SetOp::Mul, "gain", 0.0));
        let full: SetValue = serde_json::from_str(r#"{"op":"-=","value":0.5}"#).unwrap();
        assert_eq!(SetExpr::parse(&full).unwrap(), c(SetOp::Sub, 0.5));
        let bad: SetValue = serde_json::from_str(r#"{"op":"%=","value":1}"#).unwrap();
        assert!(SetExpr::parse(&bad).is_err());
        let v = Vars::new();
        assert_eq!(c(SetOp::Div, 0.0).apply(3.0, &v), 3.0);
        assert_eq!(c(SetOp::Mul, 2.0).apply(3.0, &v), 6.0);
    }

    #[test]
    fn captions_interpolate_known_vars_only() {
        let v = vars(&[("n", 2.0), ("x", 0.25)]);
        assert_eq!(
            interpolate("{n} pulses, x = {x}, $v_{out}$ {{n}}", &v),
            "2 pulses, x = 0.25, $v_{out}$ {n}"
        );
    }
}
