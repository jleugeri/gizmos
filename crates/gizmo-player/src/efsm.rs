//! Extended-state pieces of the `fsm` engine: numeric variables, structured guards, and what a
//! state sets.
//!
//! Data only (a tree, no text syntax), so Studio edits it with drop-downs and it is safe to
//! evaluate:
//!
//! ```json
//! { "op": ">=", "a": "count", "b": 3 }                // a condition (see [`Cond`]), nesting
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

/// A condition: an expression over the variables. A number, a variable (by name), or an operator
/// with its arguments `a` and `b` (`not` takes only `a`), each again any of these:
///
/// ```json
/// { "op": ">=", "a": "n", "b": 3 }
/// { "op": "and", "a": "armed", "b": { "op": "<", "a": "n", "b": "need" } }
/// ```
///
/// Comparisons give 1 or 0; a value counts as true when it is not 0 (so `"armed"` alone reads
/// "armed is set").
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Cond {
    Num(f32),
    Var(String),
    Op(Box<CondOp>),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CondOp {
    pub op: Op,
    pub a: Cond,
    #[serde(default)]
    pub b: Option<Cond>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Op {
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
    #[serde(rename = "and")]
    And,
    #[serde(rename = "or")]
    Or,
    #[serde(rename = "not")]
    Not,
}

impl Op {
    pub fn symbol(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "≠",
            Op::Lt => "<",
            Op::Le => "≤",
            Op::Gt => ">",
            Op::Ge => "≥",
            Op::And => "∧",
            Op::Or => "∨",
            Op::Not => "¬",
        }
    }
}

impl Cond {
    pub fn value(&self, vars: &Vars) -> f32 {
        const EPS: f32 = 1e-6;
        let t = |b: bool| if b { 1.0 } else { 0.0 };
        match self {
            Cond::Num(n) => *n,
            Cond::Var(v) => vars.get(v).copied().unwrap_or(0.0),
            Cond::Op(o) => {
                let a = o.a.value(vars);
                if o.op == Op::Not {
                    return t(a == 0.0);
                }
                let b = o.b.as_ref().map_or(0.0, |b| b.value(vars));
                t(match o.op {
                    Op::Eq => (a - b).abs() <= EPS,
                    Op::Ne => (a - b).abs() > EPS,
                    Op::Lt => a < b,
                    Op::Le => a <= b + EPS,
                    Op::Gt => a > b,
                    Op::Ge => a + EPS >= b,
                    Op::And => a != 0.0 && b != 0.0,
                    Op::Or => a != 0.0 || b != 0.0,
                    Op::Not => unreachable!(),
                })
            }
        }
    }

    pub fn holds(&self, vars: &Vars) -> bool {
        self.value(vars) != 0.0
    }

    /// Variables this condition reads.
    pub fn vars<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Cond::Num(_) => {}
            Cond::Var(v) => out.push(v),
            Cond::Op(o) => {
                o.a.vars(out);
                if let Some(b) = &o.b {
                    b.vars(out);
                }
            }
        }
    }

    /// Checks shape: binary operators have `b`, `not` has none.
    pub fn check(&self) -> Result<(), String> {
        if let Cond::Op(o) = self {
            match (o.op, &o.b) {
                (Op::Not, Some(_)) => return Err("`not` takes only `a`".into()),
                (Op::Not, None) => {}
                (op, None) => return Err(format!("`{}` needs `b`", op.symbol())),
                _ => {}
            }
            o.a.check()?;
            if let Some(b) = &o.b {
                b.check()?;
            }
        }
        Ok(())
    }

    /// As text: `n ≥ 3 ∧ (armed ∨ ¬done)` (parentheses only where precedence needs them:
    /// comparisons bind tighter than ∧, ∧ tighter than ∨).
    pub fn text(&self) -> String {
        self.text_in(0)
    }

    fn text_in(&self, outer: u8) -> String {
        let prec = |op: Op| match op {
            Op::Or => 1,
            Op::And => 2,
            Op::Not => 4,
            _ => 3,
        };
        match self {
            Cond::Num(n) => format_num(*n),
            Cond::Var(v) => v.clone(),
            Cond::Op(o) if o.op == Op::Not => format!("¬{}", o.a.text_in(4)),
            Cond::Op(o) => {
                let p = prec(o.op);
                // A comparison inside a comparison needs parentheses either way.
                let inner = if p == 3 { 4 } else { p };
                let s = format!(
                    "{} {} {}",
                    o.a.text_in(inner),
                    o.op.symbol(),
                    o.b.as_ref().map_or(String::new(), |b| b.text_in(inner))
                );
                if p < outer { format!("({s})") } else { s }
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
    fn conditions_nest() {
        let v = vars(&[("n", 3.0), ("m", 5.0), ("armed", 1.0)]);
        let c = |j: &str| serde_json::from_str::<Cond>(j).unwrap();
        assert!(c(r#"{"op":">=","a":"n","b":3}"#).holds(&v));
        assert!(c(r#"{"op":"<","a":"n","b":"m"}"#).holds(&v));
        assert!(c(r#""armed""#).holds(&v));
        let deep = c(
            r#"{"op":"and","a":"armed","b":{"op":"not","a":{"op":"or","a":{"op":"==","a":"n","b":0},"b":{"op":">","a":"m","b":9}}}}"#,
        );
        assert!(deep.holds(&v));
        assert_eq!(deep.text(), "armed ∧ ¬(n = 0 ∨ m > 9)");
        assert!(c(r#"{"op":">=","a":"n"}"#).check().is_err());
        assert!(c(r#"{"op":"not","a":"n","b":1}"#).check().is_err());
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
