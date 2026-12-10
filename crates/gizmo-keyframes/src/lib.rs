use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value as JsonValue};

/// Backend-agnostic numeric value interpolated by [`Keyframes`].
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(f32),
    Vec2([f32; 2]),
    /// RGBA color with channels in `[0, 1]`.
    Color([f32; 4]),
    /// Decomposed 2D affine transform around an optional pivot `(px, py)`.
    Transform2D {
        tx: f32,
        ty: f32,
        rot: f32,
        sx: f32,
        sy: f32,
        px: f32,
        py: f32,
    },
    /// Arbitrary numeric coordinate vector (e.g. SVG path numbers or RGB triples).
    Coords(Vec<f32>),
    /// Text (a label, a dash pattern): not interpolated; it changes halfway between two stops.
    Text(String),
}

impl Value {
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Option<Self> {
        let mix = |x: f32, y: f32| x + (y - x) * t;
        match (a, b) {
            (Self::Scalar(x), Self::Scalar(y)) => Some(Self::Scalar(mix(*x, *y))),
            (Self::Vec2(x), Self::Vec2(y)) => Some(Self::Vec2([mix(x[0], y[0]), mix(x[1], y[1])])),
            (Self::Color(x), Self::Color(y)) => Some(Self::Color([
                mix(x[0], y[0]),
                mix(x[1], y[1]),
                mix(x[2], y[2]),
                mix(x[3], y[3]),
            ])),
            (
                Self::Transform2D {
                    tx: tx0,
                    ty: ty0,
                    rot: r0,
                    sx: sx0,
                    sy: sy0,
                    px: px0,
                    py: py0,
                },
                Self::Transform2D {
                    tx: tx1,
                    ty: ty1,
                    rot: r1,
                    sx: sx1,
                    sy: sy1,
                    px: px1,
                    py: py1,
                },
            ) => Some(Self::Transform2D {
                tx: mix(*tx0, *tx1),
                ty: mix(*ty0, *ty1),
                rot: mix(*r0, *r1),
                sx: mix(*sx0, *sx1),
                sy: mix(*sy0, *sy1),
                px: mix(*px0, *px1),
                py: mix(*py0, *py1),
            }),
            (Self::Coords(x), Self::Coords(y)) if x.len() == y.len() => Some(Self::Coords(
                x.iter().zip(y.iter()).map(|(u, v)| mix(*u, *v)).collect(),
            )),
            (Self::Text(_), _) | (_, Self::Text(_)) => {
                Some(if t < 0.5 { a.clone() } else { b.clone() })
            }
            _ => None,
        }
    }

    fn zero_like(&self) -> Self {
        match self {
            Self::Scalar(_) => Self::Scalar(0.0),
            Self::Vec2(_) => Self::Vec2([0.0; 2]),
            Self::Color(_) => Self::Color([0.0; 4]),
            Self::Transform2D { .. } => Self::Transform2D {
                tx: 0.0,
                ty: 0.0,
                rot: 0.0,
                sx: 0.0,
                sy: 0.0,
                px: 0.0,
                py: 0.0,
            },
            Self::Coords(v) => Self::Coords(vec![0.0; v.len()]),
            Self::Text(_) => Self::Text(String::new()),
        }
    }

    fn add_weighted(&mut self, other: &Self, w: f32) -> bool {
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => {
                *a += *b * w;
                true
            }
            (Self::Vec2(a), Self::Vec2(b)) => {
                a[0] += b[0] * w;
                a[1] += b[1] * w;
                true
            }
            (Self::Color(a), Self::Color(b)) => {
                for i in 0..4 {
                    a[i] += b[i] * w;
                }
                true
            }
            (
                Self::Transform2D {
                    tx,
                    ty,
                    rot,
                    sx,
                    sy,
                    px,
                    py,
                },
                Self::Transform2D {
                    tx: btx,
                    ty: bty,
                    rot: br,
                    sx: bsx,
                    sy: bsy,
                    px: bpx,
                    py: bpy,
                },
            ) => {
                *tx += *btx * w;
                *ty += *bty * w;
                *rot += *br * w;
                *sx += *bsx * w;
                *sy += *bsy * w;
                *px += *bpx * w;
                *py += *bpy * w;
                true
            }
            (Self::Coords(a), Self::Coords(b)) if a.len() == b.len() => {
                for (x, y) in a.iter_mut().zip(b.iter()) {
                    *x += *y * w;
                }
                true
            }
            // Text does not blend: the last key that sets it wins.
            (Self::Text(a), Self::Text(b)) => {
                a.clone_from(b);
                true
            }
            _ => false,
        }
    }

    fn scale_by(&mut self, inv_w: f32) {
        match self {
            Self::Scalar(a) => *a *= inv_w,
            Self::Vec2(a) => {
                a[0] *= inv_w;
                a[1] *= inv_w;
            }
            Self::Color(a) => {
                for x in a.iter_mut() {
                    *x = (*x * inv_w).clamp(0.0, 1.0);
                }
            }
            Self::Transform2D {
                tx,
                ty,
                rot,
                sx,
                sy,
                px,
                py,
            } => {
                *tx *= inv_w;
                *ty *= inv_w;
                *rot *= inv_w;
                *sx *= inv_w;
                *sy *= inv_w;
                *px *= inv_w;
                *py *= inv_w;
            }
            Self::Coords(a) => {
                for x in a.iter_mut() {
                    *x *= inv_w;
                }
            }
            Self::Text(_) => {}
        }
    }

    fn approx_eq(&self, other: &Self) -> bool {
        const EPS: f32 = 1e-4;
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => (a - b).abs() <= EPS,
            (Self::Vec2(a), Self::Vec2(b)) => {
                (a[0] - b[0]).abs() <= EPS && (a[1] - b[1]).abs() <= EPS
            }
            (Self::Color(a), Self::Color(b)) => {
                a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= EPS)
            }
            (
                Self::Transform2D {
                    tx: tx0,
                    ty: ty0,
                    rot: r0,
                    sx: sx0,
                    sy: sy0,
                    px: px0,
                    py: py0,
                },
                Self::Transform2D {
                    tx: tx1,
                    ty: ty1,
                    rot: r1,
                    sx: sx1,
                    sy: sy1,
                    px: px1,
                    py: py1,
                },
            ) => {
                (tx0 - tx1).abs() <= EPS
                    && (ty0 - ty1).abs() <= EPS
                    && (r0 - r1).abs() <= EPS
                    && (sx0 - sx1).abs() <= EPS
                    && (sy0 - sy1).abs() <= EPS
                    && (px0 - px1).abs() <= EPS
                    && (py0 - py1).abs() <= EPS
            }
            (Self::Coords(a), Self::Coords(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= EPS)
            }
            (Self::Text(a), Self::Text(b)) => a == b,
            _ => false,
        }
    }

    fn from_json(v: &JsonValue, base: Option<&Self>) -> Result<Self, String> {
        match v {
            JsonValue::String(t) => Ok(Self::Text(t.clone())),
            JsonValue::Number(n) => Ok(Self::Scalar(
                n.as_f64().ok_or("Expected finite number")? as f32
            )),
            JsonValue::Array(arr) => {
                let mut nums = Vec::with_capacity(arr.len());
                for item in arr {
                    let x = item
                        .as_f64()
                        .ok_or("Expected numeric array element in keyframe value")?
                        as f32;
                    nums.push(x);
                }
                match nums.len() {
                    2 => Ok(Self::Vec2([nums[0], nums[1]])),
                    4 => Ok(Self::Color([nums[0], nums[1], nums[2], nums[3]])),
                    _ => Ok(Self::Coords(nums)),
                }
            }
            JsonValue::Object(obj) => {
                let (btx, bty, brot, bsx, bsy, bpx, bpy) = match base {
                    Some(Self::Transform2D {
                        tx,
                        ty,
                        rot,
                        sx,
                        sy,
                        px,
                        py,
                    }) => (*tx, *ty, *rot, *sx, *sy, *px, *py),
                    _ => (0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0),
                };
                let get = |k: &str, default: f32| -> Result<f32, String> {
                    match obj.get(k) {
                        Some(val) => Ok(val
                            .as_f64()
                            .ok_or_else(|| format!("Expected number for transform field '{k}'"))?
                            as f32),
                        None => Ok(default),
                    }
                };
                Ok(Self::Transform2D {
                    tx: get("tx", btx)?,
                    ty: get("ty", bty)?,
                    rot: get("rot", brot)?,
                    sx: get("sx", bsx)?,
                    sy: get("sy", bsy)?,
                    px: get("px", bpx)?,
                    py: get("py", bpy)?,
                })
            }
            _ => Err(format!("Unsupported keyframe value: {v}")),
        }
    }

    pub fn to_json(&self) -> JsonValue {
        match self {
            Self::Scalar(x) => serde_json::json!(x),
            Self::Vec2(v) => serde_json::json!(v),
            Self::Color(c) => serde_json::json!(c),
            Self::Transform2D {
                tx,
                ty,
                rot,
                sx,
                sy,
                px,
                py,
            } => serde_json::json!({
                "tx": tx,
                "ty": ty,
                "rot": rot,
                "sx": sx,
                "sy": sy,
                "px": px,
                "py": py,
            }),
            Self::Coords(v) => serde_json::json!(v),
            Self::Text(t) => serde_json::json!(t),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Slot {
    value: Value,
    dirty: bool,
}

/// Snapshot of named [`Value`]s with per-parameter dirty tracking for incremental visual updates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    slots: BTreeMap<String, Slot>,
}

impl Frame {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: Value) -> &mut Self {
        self.slots.insert(key.into(), Slot { value, dirty: true });
        self
    }

    /// Update a parameter in place, marking it dirty only if its value actually changed.
    pub fn set(&mut self, key: &str, value: Value) {
        if let Some(slot) = self.slots.get_mut(key) {
            if !slot.value.approx_eq(&value) {
                slot.value = value;
                slot.dirty = true;
            }
        } else {
            self.slots
                .insert(key.to_string(), Slot { value, dirty: true });
        }
    }

    /// Mark every parameter dirty (e.g. for an initial full sync or forced refresh).
    pub fn mark_all_dirty(&mut self) {
        for slot in self.slots.values_mut() {
            slot.dirty = true;
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.slots.get(key).map(|s| &s.value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.slots.iter().map(|(k, s)| (k.as_str(), &s.value))
    }

    pub fn scalar(&self, key: &str) -> Option<f32> {
        match self.get(key) {
            Some(Value::Scalar(x)) => Some(*x),
            _ => None,
        }
    }

    pub fn vec2(&self, key: &str) -> Option<[f32; 2]> {
        match self.get(key) {
            Some(Value::Vec2(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn color(&self, key: &str) -> Option<[f32; 4]> {
        match self.get(key) {
            Some(Value::Color(c)) => Some(*c),
            _ => None,
        }
    }

    pub fn coords(&self, key: &str) -> Option<&[f32]> {
        match self.get(key) {
            Some(Value::Coords(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    /// Serialize all parameters currently marked dirty into a JSON object and clear their dirty flags.
    /// Returns `None` if no parameters are dirty.
    /// Like [`Frame::flush_dirty_json`], with each value as the SVG attribute text it becomes
    /// ([`format_attr`], with `format`'s template for that parameter). Overlay parameters
    /// (`@…`) stay values.
    pub fn flush_dirty_attrs(&mut self, format: &BTreeMap<String, String>) -> Option<String> {
        let mut obj = Map::new();
        for (k, slot) in &mut self.slots {
            if slot.dirty {
                let v = if k.starts_with('@') {
                    slot.value.to_json()
                } else {
                    let attr = k.rsplit_once('.').map_or(k.as_str(), |(_, a)| a);
                    JsonValue::String(format_attr(
                        attr,
                        &slot.value,
                        format.get(k).map(String::as_str),
                    ))
                };
                obj.insert(k.clone(), v);
                slot.dirty = false;
            }
        }
        if obj.is_empty() {
            None
        } else {
            serde_json::to_string(&JsonValue::Object(obj)).ok()
        }
    }

    pub fn flush_dirty_json(&mut self) -> Option<String> {
        let mut obj = Map::new();
        for (k, slot) in &mut self.slots {
            if slot.dirty {
                obj.insert(k.clone(), slot.value.to_json());
                slot.dirty = false;
            }
        }
        if obj.is_empty() {
            None
        } else {
            serde_json::to_string(&JsonValue::Object(obj)).ok()
        }
    }
}

/// A value as the text of SVG attribute `attr` (`text` for an element's text): colours as
/// `rgba(…)` (for `fill`, `stroke`, `stop-color`), transforms as `translate/rotate/scale`, numbers
/// with three decimals. A `template` replaces each `{}` with the next number (rounded; list
/// elements with two decimals) and each `{:.N}` with it to `N` decimals.
pub fn format_attr(attr: &str, v: &Value, template: Option<&str>) -> String {
    let nums: Vec<f32> = match v {
        Value::Scalar(x) => vec![*x],
        Value::Vec2(a) => a.to_vec(),
        Value::Color(a) => a.to_vec(),
        Value::Coords(a) => a.clone(),
        _ => Vec::new(),
    };
    match v {
        Value::Text(t) => return t.clone(),
        Value::Transform2D {
            tx,
            ty,
            rot,
            sx,
            sy,
            px,
            py,
        } if attr == "transform" => {
            let mut parts = Vec::new();
            if tx.abs() > 1e-4 || ty.abs() > 1e-4 {
                parts.push(format!("translate({tx:.2},{ty:.2})"));
            }
            let pivot = px.abs() > 1e-4 || py.abs() > 1e-4;
            if pivot {
                parts.push(format!("translate({px:.2},{py:.2})"));
            }
            if rot.abs() > 1e-4 {
                parts.push(format!("rotate({rot:.2})"));
            }
            if (sx - 1.0).abs() > 1e-4 || (sy - 1.0).abs() > 1e-4 {
                parts.push(format!("scale({sx:.3},{sy:.3})"));
            }
            if pivot {
                parts.push(format!("translate({:.2},{:.2})", -px, -py));
            }
            return parts.join(" ");
        }
        Value::Color(_) | Value::Coords(_)
            if matches!(attr, "fill" | "stroke" | "stop-color")
                && (nums.len() == 3 || nums.len() == 4) =>
        {
            let ch = |i: usize| (nums[i] * 255.0).round().clamp(0.0, 255.0) as u8;
            let a = nums.get(3).copied().unwrap_or(1.0);
            return format!("rgba({},{},{},{a})", ch(0), ch(1), ch(2));
        }
        _ => {}
    }
    if let Some(t) = template {
        let mut out = String::new();
        let mut rest = t;
        let mut i = 0;
        let list = nums.len() > 1;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let Some(close) = rest[open..].find('}') else {
                break;
            };
            let spec = &rest[open + 1..open + close];
            let x = nums.get(i).copied().unwrap_or(0.0);
            i += 1;
            match spec
                .strip_prefix(":.")
                .and_then(|n| n.parse::<usize>().ok())
            {
                Some(d) => out.push_str(&format!("{x:.d$}")),
                None if list => out.push_str(&format!("{x:.2}")),
                None => out.push_str(&format!("{}", x.round() as i64)),
            }
            rest = &rest[open + close + 1..];
        }
        out.push_str(rest);
        return out;
    }
    match v {
        Value::Scalar(x) => format!("{x:.3}"),
        _ => nums
            .iter()
            .map(|x| format!("{x:.2}"))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// How a single [`Key`] is queried during evaluation.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyQuery {
    /// Piecewise-linear evaluation at key coordinate `coord`.
    At(f32),
    /// Direct linear interpolation by `t` in `[0, 1]` between two named stops.
    Between { from: String, to: String, t: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateEntry {
    pub key: String,
    pub query: KeyQuery,
    pub weight: f32,
}

/// Per-frame coordinates for active [`Key`]s passed into [`Keyframes::eval`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub entries: Vec<StateEntry>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, coord: f32) -> &mut Self {
        self.set_weighted(key, coord, 1.0)
    }

    pub fn set_weighted(&mut self, key: impl Into<String>, coord: f32, weight: f32) -> &mut Self {
        self.entries.push(StateEntry {
            key: key.into(),
            query: KeyQuery::At(coord),
            weight,
        });
        self
    }

    pub fn between(
        &mut self,
        key: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        t: f32,
    ) -> &mut Self {
        self.between_weighted(key, from, to, t, 1.0)
    }

    pub fn between_weighted(
        &mut self,
        key: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        t: f32,
        weight: f32,
    ) -> &mut Self {
        self.entries.push(StateEntry {
            key: key.into(),
            query: KeyQuery::Between {
                from: from.into(),
                to: to.into(),
                t,
            },
            weight,
        });
        self
    }
}

#[derive(Clone, Debug)]
struct Stop {
    name: String,
    coord: f32,
    frame: Frame,
}

/// One independent animation key consisting of sorted named [`Frame`] stops.
#[derive(Clone, Debug)]
pub struct Key {
    pub name: String,
    stops: Vec<Stop>,
    /// What it shows when its value is unknown or undriven (a floating net, `NaN`).
    floating: Option<Frame>,
}

impl Key {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            stops: Vec::new(),
            floating: None,
        }
    }

    /// What this key shows at a `NaN` coordinate (floating, unknown); without it, `NaN` sets
    /// nothing (its parameters stay at `base`).
    pub fn floating(mut self, frame: Frame) -> Self {
        self.floating = Some(frame);
        self
    }

    /// Add a sparse [`Frame`] stop along this key, keeping stops sorted by `coord`.
    pub fn stop(mut self, name: impl Into<String>, coord: f32, frame: Frame) -> Self {
        self.stops.push(Stop {
            name: name.into(),
            coord,
            frame,
        });
        self.stops.sort_by(|a, b| a.coord.total_cmp(&b.coord));
        self
    }

    /// Return the `(min, max)` coordinate range across all stops on this key.
    pub fn coord_range(&self) -> Option<(f32, f32)> {
        Some((self.stops.first()?.coord, self.stops.last()?.coord))
    }

    /// Evaluate all parameters defined on this key for `query`.
    pub fn eval(&self, query: &KeyQuery) -> Frame {
        let mut out = Frame::new();
        if self.stops.is_empty() {
            return out;
        }
        let (a, b, t) = match query {
            KeyQuery::At(coord) if coord.is_nan() => {
                return self.floating.clone().unwrap_or_default();
            }
            KeyQuery::At(coord) => {
                if self.stops.len() == 1 || *coord <= self.stops[0].coord {
                    (&self.stops[0], &self.stops[0], 0.0)
                } else if *coord >= self.stops[self.stops.len() - 1].coord {
                    let last = &self.stops[self.stops.len() - 1];
                    (last, last, 0.0)
                } else {
                    let idx = self
                        .stops
                        .partition_point(|s| s.coord <= *coord)
                        .saturating_sub(1);
                    let s0 = &self.stops[idx];
                    let s1 = &self.stops[idx + 1];
                    let span = (s1.coord - s0.coord).max(1e-6);
                    (s0, s1, ((*coord - s0.coord) / span).clamp(0.0, 1.0))
                }
            }
            KeyQuery::Between { from, to, t } => {
                let s0 = self.stops.iter().find(|s| s.name == *from);
                let s1 = self.stops.iter().find(|s| s.name == *to);
                match (s0, s1) {
                    (Some(a), Some(b)) => (a, b, t.clamp(0.0, 1.0)),
                    (Some(a), None) => (a, a, 0.0),
                    (None, Some(b)) => (b, b, 0.0),
                    (None, None) => return out,
                }
            }
        };

        for (k, sa) in &a.frame.slots {
            if let Some(sb) = b.frame.slots.get(k) {
                if let Some(mixed) = Value::lerp(&sa.value, &sb.value, t) {
                    out.insert(k.clone(), mixed);
                }
            } else {
                out.insert(k.clone(), sa.value.clone());
            }
        }
        for (k, sb) in &b.frame.slots {
            if !a.frame.slots.contains_key(k) {
                out.insert(k.clone(), sb.value.clone());
            }
        }
        out
    }
}

#[derive(Deserialize)]
struct RawStop {
    name: String,
    coord: f32,
    #[serde(default)]
    values: BTreeMap<String, JsonValue>,
}

#[derive(Deserialize)]
struct RawKeyframes {
    #[serde(default)]
    base: BTreeMap<String, JsonValue>,
    #[serde(default)]
    keys: BTreeMap<String, Vec<RawStop>>,
    #[serde(default)]
    format: BTreeMap<String, String>,
    /// Per key: what it shows when floating (`NaN`).
    #[serde(default)]
    floating: BTreeMap<String, BTreeMap<String, JsonValue>>,
}

/// Sparse orthogonal keyframe table evaluated in Rust for both SVG and WebGPU views.
#[derive(Clone, Debug, Default)]
pub struct Keyframes {
    pub base: Frame,
    pub keys: Vec<Key>,
    pub format: BTreeMap<String, String>,
}

impl Keyframes {
    /// Parse a keyframe JSON document into a [`Keyframes`] table.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let raw: RawKeyframes =
            serde_json::from_str(json).map_err(|e| format!("Invalid keyframes JSON: {e}"))?;

        let mut base = Frame::new();
        for (k, v) in &raw.base {
            base.insert(k.clone(), Value::from_json(v, None)?);
        }

        let mut keys = Vec::with_capacity(raw.keys.len());
        for (key_name, raw_stops) in raw.keys {
            let mut key = Key::new(key_name);
            for rs in raw_stops {
                let mut frame = Frame::new();
                for (k, v) in &rs.values {
                    let parsed = Value::from_json(v, base.get(k))?;
                    frame.insert(k.clone(), parsed);
                }
                key = key.stop(rs.name, rs.coord, frame);
            }
            if let Some(f) = raw.floating.get(&key.name) {
                let mut frame = Frame::new();
                for (k, v) in f {
                    frame.insert(k.clone(), Value::from_json(v, base.get(k))?);
                }
                key = key.floating(frame);
            }
            keys.push(key);
        }

        Ok(Self {
            base,
            keys,
            format: raw.format,
        })
    }

    /// Evaluate `state` in place into `frame`, setting per-parameter `dirty` flags only when
    /// a resolved value changed. Parameters with no active key (`weight > 0`) revert to `base`.
    pub fn eval_into(&self, state: &State, frame: &mut Frame) {
        let mut acc: BTreeMap<String, (Value, f32)> = BTreeMap::new();

        for entry in &state.entries {
            if entry.weight <= 0.0 {
                continue;
            }
            let Some(key) = self.keys.iter().find(|k| k.name == entry.key) else {
                continue;
            };
            let local = key.eval(&entry.query);
            for (name, slot) in local.slots {
                match acc.get_mut(&name) {
                    Some((sum, w_sum)) => {
                        if sum.add_weighted(&slot.value, entry.weight) {
                            *w_sum += entry.weight;
                        }
                    }
                    None => {
                        let mut sum = slot.value.zero_like();
                        sum.add_weighted(&slot.value, entry.weight);
                        acc.insert(name, (sum, entry.weight));
                    }
                }
            }
        }

        // Update parameters untouched by any active key back toward `base`
        for (name, base_slot) in &self.base.slots {
            if !acc.contains_key(name) {
                frame.set(name, base_slot.value.clone());
            }
        }

        // Write blended values for parameters set by >= 1 active key
        for (name, (mut sum, w_sum)) in acc {
            if w_sum > 0.0 {
                sum.scale_by(1.0 / w_sum);
                frame.set(&name, sum);
            }
        }
    }

    /// Convenience helper returning a newly allocated evaluated [`Frame`].
    pub fn eval(&self, state: &State) -> Frame {
        let mut frame = self.base.clone();
        self.eval_into(state, &mut frame);
        frame
    }

    /// Serialize `format` templates as a JSON object for the SVG applier.
    pub fn format_json(&self) -> String {
        serde_json::to_string(&self.format).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Stateful controller for a keyframed SVG view, implementing the `configure_view` / `poll_view`
/// side of the open `Gizmo` View Protocol.
#[derive(Clone, Debug, Default)]
pub struct KeyframeView {
    keyframes: Option<Keyframes>,
    frame: Frame,
    last_state: Option<State>,
    initialized: bool,
}

impl KeyframeView {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse `keyframes.json`, reset internal dirty state, and return `format` JSON for the viewer.
    pub fn configure(&mut self, json: &str) -> Result<Option<String>, String> {
        let keyframes = Keyframes::from_json(json)?;
        let fmt = keyframes.format_json();
        let mut frame = keyframes.base.clone();
        frame.mark_all_dirty();
        self.keyframes = Some(keyframes);
        self.frame = frame;
        self.last_state = None;
        self.initialized = false;
        Ok(Some(fmt))
    }

    /// Evaluate `state` against the configured [`Keyframes`] and emit `{"attrs":{...}}` if dirty.
    pub fn poll(&mut self, state: &State, force: bool) -> Option<String> {
        let kf = self.keyframes.as_ref()?;
        if !force && self.initialized && self.last_state.as_ref() == Some(state) {
            return None;
        }
        kf.eval_into(state, &mut self.frame);
        self.last_state = Some(state.clone());
        self.initialized = true;
        if force {
            self.frame.mark_all_dirty();
        }
        self.frame
            .flush_dirty_attrs(&kf.format)
            .map(|attrs| format!(r#"{{"attrs":{attrs}}}"#))
    }

    pub fn keyframes(&self) -> Option<&Keyframes> {
        self.keyframes.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "base": {
            "arm1.transform": { "tx": 200.0, "ty": 200.0, "rot": 0.0 },
            "arm2.rot": 0.0,
            "arm1.color": [0.0, 0.0, 1.0, 1.0]
        },
        "keys": {
            "shoulder": [
                { "name": "min", "coord": -90.0, "values": { "arm1.transform": { "rot": -90.0 } } },
                { "name": "max", "coord":  90.0, "values": { "arm1.transform": { "rot":  90.0 } } }
            ],
            "elbow": [
                { "name": "straight", "coord": 0.0,   "values": { "arm2.rot": 0.0,   "arm1.color": [0.0, 0.0, 1.0, 1.0] } },
                { "name": "bent",     "coord": 120.0, "values": { "arm2.rot": 120.0, "arm1.color": [0.0, 1.0, 0.0, 1.0] } }
            ],
            "heat": [
                { "name": "cool", "coord": 0.0, "values": { "arm1.color": [0.0, 0.0, 1.0, 1.0] } },
                { "name": "hot",  "coord": 1.0, "values": { "arm1.color": [1.0, 0.0, 0.0, 1.0] } }
            ]
        },
        "format": {
            "label.text": "{} ms"
        }
    }"#;

    #[test]
    fn orthogonal_keys_inherit_base_transform_and_do_not_interfere() {
        let kf = Keyframes::from_json(SAMPLE_JSON).unwrap();
        let mut st = State::new();
        st.between("shoulder", "min", "max", 0.75)
            .set("elbow", 60.0);

        let frame = kf.eval(&st);
        assert_eq!(
            frame.get("arm1.transform"),
            Some(&Value::Transform2D {
                tx: 200.0,
                ty: 200.0,
                rot: 45.0,
                sx: 1.0,
                sy: 1.0,
                px: 0.0,
                py: 0.0,
            })
        );
        assert_eq!(frame.scalar("arm2.rot"), Some(60.0));
        assert_eq!(frame.color("arm1.color"), Some([0.0, 0.5, 0.5, 1.0]));
    }

    #[test]
    fn shared_param_blends_and_tracks_per_param_dirty_flags() {
        let kf = Keyframes::from_json(SAMPLE_JSON).unwrap();
        let mut frame = kf.base.clone();
        frame.mark_all_dirty();

        let mut st = State::new();
        st.set("shoulder", 90.0)
            .set("elbow", 120.0)
            .between("heat", "cool", "hot", 1.0);

        kf.eval_into(&st, &mut frame);
        assert_eq!(frame.color("arm1.color"), Some([0.5, 0.5, 0.0, 1.0]));

        // First flush emits initial values and clears all dirty flags
        assert!(frame.flush_dirty_json().is_some());
        // Re-evaluating the exact same state marks nothing dirty
        kf.eval_into(&st, &mut frame);
        assert!(frame.flush_dirty_json().is_none());

        // Changing only elbow marks only elbow's affected params dirty
        let mut st2 = State::new();
        st2.set("shoulder", 90.0)
            .set("elbow", 60.0)
            .between("heat", "cool", "hot", 1.0);
        kf.eval_into(&st2, &mut frame);
        let diff = frame.flush_dirty_json().unwrap();
        assert!(diff.contains("\"arm2.rot\""));
        assert!(!diff.contains("\"arm1.transform\""));

        // Deactivating heat (weight = 0.0) reverts arm1.color to elbow-only and marks it dirty
        let mut st3 = State::new();
        st3.set("shoulder", 90.0)
            .set("elbow", 60.0)
            .between_weighted("heat", "cool", "hot", 1.0, 0.0);
        kf.eval_into(&st3, &mut frame);
        let diff2 = frame.flush_dirty_json().unwrap();
        assert!(diff2.contains("\"arm1.color\""));
        assert_eq!(frame.color("arm1.color"), Some([0.0, 0.5, 0.5, 1.0]));
    }

    #[test]
    fn keyframe_view_configure_and_poll_lifecycle() {
        let mut view = KeyframeView::new();
        assert!(view.poll(&State::new(), false).is_none());

        let fmt = view.configure(SAMPLE_JSON).unwrap().unwrap();
        assert!(fmt.contains("label.text"));

        let mut st = State::new();
        st.set("elbow", 60.0);
        let first = view.poll(&st, false).unwrap();
        assert!(first.starts_with(r#"{"attrs":"#));
        assert!(view.poll(&st, false).is_none());
        assert!(view.poll(&st, true).is_some());
    }

    #[test]
    fn key_coord_range_returns_min_and_max_stop_coords() {
        let kf = Keyframes::from_json(SAMPLE_JSON).unwrap();
        let shoulder = kf.keys.iter().find(|k| k.name == "shoulder").unwrap();
        assert_eq!(shoulder.coord_range(), Some((-90.0, 90.0)));
        assert_eq!(Key::new("empty").coord_range(), None);
    }
}
