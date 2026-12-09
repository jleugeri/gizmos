//! `gizmo/controls@1`: a `nav` bar whose controls are computed from the instance's interface.
//!
//! The package sets the rules for every instance ([`NavBar::rules`]); an instance may refine them
//! in its block at `/views/<slot>`. A network with more neurons gets more controls, because the
//! interface has more inputs; rules match ids by pattern (`n*.rate`, `i(*)`).

use std::collections::BTreeMap;

use gizmo_package::issue::escape_token;
use gizmo_package::{Block, Component, Instance, Interface, Issue, ViewSlot};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The type name.
pub const CONTROLS: &str = "gizmo/controls@1";

/// Which controls a nav bar shows, and how.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    /// Ids of inputs, actions and outputs to show, in this order (`*` matches anything); empty
    /// shows all of them in the interface's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub show: Vec<String>,
    /// Ids to leave out (`*` matches anything), applied after `show`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<String>,
    /// Labels to use instead of the interface's, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Markup instead of the automatic bar (elements with `data-ui-value`, `data-action` or
    /// `data-readout`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

impl Controls {
    /// These rules refined by an instance's: its `show` replaces ours when set, `hide` adds,
    /// `labels` and `html` override.
    pub fn refined_by(&self, inst: &Controls) -> Controls {
        let mut labels = self.labels.clone();
        labels.extend(inst.labels.clone());
        Controls {
            show: if inst.show.is_empty() {
                self.show.clone()
            } else {
                inst.show.clone()
            },
            hide: self.hide.iter().chain(&inst.hide).cloned().collect(),
            labels,
            html: inst.html.clone().or_else(|| self.html.clone()),
        }
    }

    /// The controls for `iface`, in order.
    pub fn items(&self, iface: &Interface) -> Vec<Item> {
        let all = all_items(iface);
        let mut out: Vec<Item> = Vec::new();
        let mut take = |it: &Item| {
            if !out.iter().any(|o| o.id == it.id) && !self.hide.iter().any(|h| matches(h, &it.id)) {
                out.push(it.clone());
            }
        };
        if self.show.is_empty() {
            // Inputs the engine keeps out of automatic bars only appear when named in `show`.
            all.iter()
                .filter(|(_, auto)| *auto)
                .map(|(it, _)| it)
                .for_each(&mut take);
        } else {
            for pattern in &self.show {
                all.iter()
                    .map(|(it, _)| it)
                    .filter(|it| matches(pattern, &it.id))
                    .for_each(&mut take);
            }
        }
        for it in &mut out {
            if let Some(l) = self.labels.get(&it.id) {
                it.label = l.clone();
            }
        }
        out
    }
}

/// One control of a nav bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// `input`, `action` or `output`.
    pub kind: String,
    pub label: String,
}

/// Every control of `iface`, in order, and whether it belongs in an automatic bar.
fn all_items(iface: &Interface) -> Vec<(Item, bool)> {
    let item = |id: &str, kind: &str, label: &str| Item {
        id: id.into(),
        kind: kind.into(),
        label: label.into(),
    };
    let inputs = iface
        .inputs
        .iter()
        .map(|p| (item(&p.id, "input", &p.label), p.auto_nav));
    let actions = iface
        .actions
        .iter()
        .map(|a| (item(&a.id, "action", &a.label), true));
    let outputs = iface
        .outputs
        .iter()
        .map(|r| (item(&r.id, "output", &r.label), true));
    inputs.chain(actions).chain(outputs).collect()
}

/// Whether `id` matches `pattern` (`*` matches any run of characters).
pub fn matches(pattern: &str, id: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == id;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !id.starts_with(first)
        || !id[first.len()..].ends_with(last)
        || id.len() < first.len() + last.len()
    {
        return false;
    }
    let mut rest = &id[first.len()..id.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

/// A `nav` view whose controls come from the interface, filtered by [`Controls`] rules. It writes
/// `views/<slot>/controls.json` (`{ "items": [{ id, kind, label }], "html"? }`).
pub struct NavBar {
    slot: String,
    label: String,
    rules: Controls,
}

impl NavBar {
    pub fn new(slot: &str) -> Self {
        Self {
            slot: slot.into(),
            label: "Controls".into(),
            rules: Controls::default(),
        }
    }

    /// The rules for every instance.
    pub fn rules(mut self, rules: Controls) -> Self {
        self.rules = rules;
        self
    }

    pub fn label(mut self, label: &str) -> Self {
        self.label = label.into();
        self
    }

    pub fn at(&self) -> String {
        format!("/views/{}", escape_token(&self.slot))
    }

    /// The rules for `inst` (the package's, refined by the instance's block).
    pub fn effective(&self, inst: &Instance) -> Result<Controls, Vec<Issue>> {
        match inst.get(&self.at()) {
            None => Ok(self.rules.clone()),
            Some(_) => Ok(self.rules.refined_by(&inst.typed::<Controls>(&self.at())?)),
        }
    }
}

impl Component for NavBar {
    fn blocks(&self) -> Vec<Block> {
        vec![Block::typed::<Controls>(&self.at(), CONTROLS, &self.label).optional()]
    }

    fn views(&self) -> Vec<ViewSlot> {
        vec![
            ViewSlot::new(&self.slot, "nav")
                .showing(&self.at())
                .labelled(&self.label),
        ]
    }

    fn validate(&self, inst: &Instance, iface: &Interface, issues: &mut Vec<Issue>) {
        let Ok(own) = inst.typed::<Controls>(&self.at()) else {
            return;
        };
        let ids: Vec<String> = all_items(iface).into_iter().map(|(i, _)| i.id).collect();
        let at = self.at();
        for (field, list) in [("show", &own.show), ("hide", &own.hide)] {
            for (i, p) in list.iter().enumerate() {
                if !ids.iter().any(|id| matches(p, id)) {
                    issues.push(Issue::warning(
                        format!("{at}/{field}/{i}"),
                        format!("`{p}` matches no control of this instance"),
                    ));
                }
            }
        }
        for id in own.labels.keys() {
            if !ids.contains(id) {
                issues.push(Issue::warning(
                    format!("{at}/labels/{}", escape_token(id)),
                    format!("this instance has no control `{id}`"),
                ));
            }
        }
        if let Some(html) = &own.html
            && !["data-ui-value", "data-action", "data-readout"]
                .iter()
                .any(|a| html.contains(a))
        {
            issues.push(Issue::warning(
                format!("{at}/html"),
                "the markup has no `data-ui-value`, `data-action` or `data-readout` element",
            ));
        }
    }

    fn generate(
        &self,
        inst: &Instance,
        iface: &Interface,
        files: &mut BTreeMap<String, Vec<u8>>,
        issues: &mut Vec<Issue>,
    ) {
        let rules = match self.effective(inst) {
            Ok(r) => r,
            Err(e) => return issues.extend(e),
        };
        let mut out = json!({ "items": rules.items(iface) });
        if let Some(html) = &rules.html {
            out["html"] = Value::String(html.clone());
        }
        let text = serde_json::to_string_pretty(&out).expect("controls serialize") + "\n";
        files.insert(
            format!("views/{}/controls.json", self.slot),
            text.into_bytes(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn patterns() {
        assert!(matches("*", "anything"));
        assert!(matches("n*.rate", "n12.rate"));
        assert!(matches("i(*)", "i(Mp:d)"));
        assert!(!matches("i(*)", "v(x)"));
        assert!(matches("a*b*c", "aXbYc"));
        assert!(!matches("a*b*c", "acb"));
        assert!(!matches("ab*ba", "aba"));
        assert!(matches("play", "play"));
        assert!(!matches("play", "player"));
    }
}
