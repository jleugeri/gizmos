//! Extended-state pieces of the `fsm` engine: numeric variables, structured guards, and what a
//! state sets.
//!
//! Deliberately data-only (no expression language) so configs stay easy to author in Studio
//! and safe to evaluate:
//!
//! ```json
//! { "var": "count", "op": ">=", "value": 3 }          // guard: compare a variable …
//! { "var": "a", "op": "<", "value": "b" }             // … with a number or a variable
//! { "all": [ … ] }, { "any": [ … ] }, { "not": { … } } // combinators
//! "set": { "count": { "op": "+=", "value": 1 } }      // a state's set: = += -= *= /=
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
    /// `{ var, op, value }` where `value` is a number or a variable name; `op` defaults to `!=`
    /// and `value` to 0, so `{ "var": "armed" }` reads "armed is set".
    Cmp {
        var: String,
        #[serde(default = "default_op")]
        op: CmpOp,
        #[serde(default)]
        value: Operand,
    },
}

impl Guard {
    pub fn eval(&self, vars: &Vars) -> bool {
        match self {
            Guard::All { all } => all.iter().all(|g| g.eval(vars)),
            Guard::Any { any } => any.iter().any(|g| g.eval(vars)),
            Guard::Not { not } => !not.eval(vars),
            Guard::Cmp { var, op, value } => {
                op.eval(vars.get(var).copied().unwrap_or(0.0), value.eval(vars))
            }
        }
    }

    /// Variables this guard reads (for validation).
    pub fn vars<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Guard::All { all } | Guard::Any { any: all } => all.iter().for_each(|g| g.vars(out)),
            Guard::Not { not } => not.vars(out),
            Guard::Cmp { var, value, .. } => {
                out.push(var);
                if let Operand::Var(v) = value {
                    out.push(v);
                }
            }
        }
    }
}

/// One entry of a state's `set`: `{ "op": "=" | "+=" | "-=" | "*=" | "/=", "value": number |
/// "variable" }` (`op` defaults to `=`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetValue {
    #[serde(default = "assign_op")]
    pub op: String,
    pub value: Operand,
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

/// Right-hand side: a number or a variable.
#[derive(Clone, Debug, PartialEq)]
pub enum Rhs {
    Const(f32),
    Var(String),
}

/// Parsed [`SetValue`].
#[derive(Clone, Debug, PartialEq)]
pub struct SetExpr {
    pub op: SetOp,
    pub rhs: Rhs,
}

impl SetExpr {
    pub fn parse(v: &SetValue) -> Result<Self, String> {
        let op = match v.op.trim() {
            "=" => SetOp::Assign,
            "+=" => SetOp::Add,
            "-=" => SetOp::Sub,
            "*=" => SetOp::Mul,
            "/=" => SetOp::Div,
            other => return Err(format!("unknown operator `{other}` (use = += -= *= /=)")),
        };
        let rhs = match &v.value {
            Operand::Num(n) => Rhs::Const(*n),
            Operand::Var(v) => Rhs::Var(v.clone()),
        };
        Ok(SetExpr { op, rhs })
    }

    /// The new value given the current one.
    pub fn apply(&self, cur: f32, vars: &Vars) -> f32 {
        let r = match &self.rhs {
            Rhs::Const(c) => *c,
            Rhs::Var(var) => vars.get(var).copied().unwrap_or(0.0),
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
            Rhs::Var(var) => Some(var),
            Rhs::Const(_) => None,
        }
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
    fn set_values_parse() {
        let p = |j: &str| SetExpr::parse(&serde_json::from_str::<SetValue>(j).unwrap());
        let c = |op, v| SetExpr {
            op,
            rhs: Rhs::Const(v),
        };
        assert_eq!(p(r#"{"value":1.5}"#).unwrap(), c(SetOp::Assign, 1.5));
        assert_eq!(p(r#"{"op":"-=","value":0.5}"#).unwrap(), c(SetOp::Sub, 0.5));
        assert_eq!(
            p(r#"{"op":"*=","value":"gain"}"#).unwrap(),
            SetExpr {
                op: SetOp::Mul,
                rhs: Rhs::Var("gain".into())
            }
        );
        assert!(p(r#"{"op":"%=","value":1}"#).is_err());
        assert!(serde_json::from_str::<SetValue>("1.5").is_err());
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
