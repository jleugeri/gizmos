//! A gizmo made only of core components: a keyed SVG drawing, a nav bar computed from the
//! interface, a trace file input, and a gpu plot. Its engine has one input per neuron.

use gizmo_components::{Controls, FileInput, NavBar, SvgView, gpu};
use gizmo_core::{ActionSpec, Gizmo, GizmoCapabilities, ParamSpec};
use gizmo_package::{GizmoPackage, Instance, Package};
use serde_json::{Value, json};

struct Engine {
    neurons: usize,
}

impl Gizmo for Engine {
    fn capabilities_json(&self) -> Option<String> {
        let mut params: Vec<ParamSpec> = (0..self.neurons)
            .map(|i| {
                ParamSpec::float(
                    &format!("n{i}.rate"),
                    &format!("Rate {i}"),
                    0.0,
                    1.0,
                    0.1,
                    "",
                    0.5,
                )
            })
            .collect();
        let mut hidden = ParamSpec::float("debug", "Debug", 0.0, 1.0, 0.1, "", 0.0);
        hidden.auto_nav = false;
        params.push(hidden);
        let caps = GizmoCapabilities {
            params,
            actions: vec![ActionSpec {
                id: "play".into(),
                label: "Play".into(),
                enabled: true,
            }],
            ..Default::default()
        };
        Some(caps.to_json())
    }
}

fn package() -> Package {
    Package::new("replay", "Trace replay", "0.1.0")
        .component(
            SvgView::new("neuron")
                .label("Neuron")
                .prop("aspect_ratio", "4/3"),
        )
        .component(NavBar::new("nav").rules(Controls {
            labels: [("play".to_string(), "Run".to_string())].into(),
            ..Default::default()
        }))
        .component(FileInput::new("/trace", "Trace").accepts(&["event-trace@1"]))
        .view(gpu("raster").prop("xLabel", "t"))
        .engine(|inst| {
            let n = inst.get("/neurons").and_then(Value::as_u64).unwrap_or(1) as usize;
            Ok(Box::new(Engine { neurons: n }))
        })
}

const SVG: &str = r#"<svg viewBox="0 0 10 10"><circle id="soma"/></svg>"#;

fn instance() -> Instance {
    let mut inst = Instance::new("replay", "0.1.0").with_asset("assets/run.bin", vec![1, 2, 3]);
    inst.set("/neurons", json!(2)).unwrap();
    inst.set(
        "/views/neuron",
        json!({ "svg": SVG, "keyframes": { "base": {}, "keys": { "v": [
            { "name": "rest", "coord": 0, "values": { "soma.opacity": 0 } },
            { "name": "spike", "coord": 1, "values": { "soma.opacity": 1 } }
        ] } } }),
    )
    .unwrap();
    inst.set(
        "/trace",
        json!({ "asset": "assets/run.bin", "type": "event-trace@1" }),
    )
    .unwrap();
    inst
}

fn errors(p: &Package, inst: &Instance) -> Vec<String> {
    p.validate(inst)
        .into_iter()
        .filter(|i| i.is_error())
        .map(|i| format!("{} {}", i.at, i.message))
        .collect()
}

#[test]
fn manifest_lists_component_blocks_and_views() {
    let m = package().manifest();
    let blocks: Vec<(&str, String)> = m
        .blocks
        .iter()
        .map(|b| (b.at.as_str(), b.ty.to_string()))
        .collect();
    assert!(blocks.contains(&("/views/neuron", "gizmo/keyed-svg@1".into())));
    assert!(blocks.contains(&("/views/nav", "gizmo/controls@1".into())));
    assert!(blocks.contains(&("/trace", "gizmo/asset@1".into())));
    let trace = m.blocks.iter().find(|b| b.at == "/trace").unwrap();
    assert_eq!(trace.accepts, ["event-trace@1"]);
    let slots: Vec<(&str, &str)> = m
        .views
        .iter()
        .map(|v| (v.slot.as_str(), v.kind.as_str()))
        .collect();
    assert_eq!(
        slots,
        [("neuron", "svg"), ("nav", "nav"), ("raster", "gpu")]
    );
    assert_eq!(m.views[0].props["aspect_ratio"], "4/3");
}

#[test]
fn valid_instance_generates_views_and_controls() {
    let p = package();
    let inst = instance();
    assert!(errors(&p, &inst).is_empty(), "{:?}", errors(&p, &inst));
    let files = p.generate(&inst).unwrap().files;
    assert_eq!(files["views/neuron/view.svg"], SVG.as_bytes());
    assert!(files.contains_key("views/neuron/keyframes.json"));
    let nav: Value = serde_json::from_slice(&files["views/nav/controls.json"]).unwrap();
    let ids: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    // One rate per neuron, no `debug` (kept out of automatic bars), the play action relabelled.
    assert_eq!(ids, ["n0.rate", "n1.rate", "play"]);
    assert_eq!(nav["items"][2]["label"], "Run");
    // The drawing consumes its keys.
    assert_eq!(p.interface(&inst).unwrap().consumes, ["v"]);
}

#[test]
fn more_neurons_more_controls_and_instance_rules() {
    let p = package();
    let mut inst = instance();
    inst.set("/neurons", json!(3)).unwrap();
    inst.set(
        "/views/nav",
        json!({ "show": ["n*.rate", "debug"], "hide": ["n1.*"] }),
    )
    .unwrap();
    let files = p.generate(&inst).unwrap().files;
    let nav: Value = serde_json::from_slice(&files["views/nav/controls.json"]).unwrap();
    let ids: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["n0.rate", "n2.rate", "debug"]);
}

#[test]
fn issues_point_into_the_blocks() {
    let p = package();
    let mut inst = instance();
    inst.set(
        "/views/neuron/keyframes/keys/v/1",
        json!({ "name": "spike", "coord": 1, "values": { "axon.opacity": 1 } }),
    )
    .unwrap();
    inst.set(
        "/trace",
        json!({ "asset": "assets/missing.bin", "type": "spikes@2" }),
    )
    .unwrap();
    inst.set("/views/nav", json!({ "show": ["nope"] })).unwrap();
    let all = p.validate(&inst);
    let at = |ptr: &str| all.iter().find(|i| i.at == ptr).map(|i| i.message.clone());
    assert!(
        at("/views/neuron/keyframes/keys/v/1/values/axon.opacity")
            .unwrap()
            .contains("#axon")
    );
    assert!(at("/trace/asset").unwrap().contains("no file"));
    assert!(at("/trace/type").unwrap().contains("event-trace@1"));
    assert!(
        at("/views/nav/show/0")
            .unwrap()
            .contains("matches no control")
    );
    assert!(p.generate(&inst).is_err());
}

#[test]
fn bad_svg_and_unsafe_asset_paths() {
    let p = package();
    let mut inst = instance();
    inst.set(
        "/views/neuron/svg",
        json!("<svg><g id=\"a\"/><g id=\"a\"/></svg>"),
    )
    .unwrap();
    inst.set("/trace/asset", json!("../secret")).unwrap();
    let errs = errors(&p, &inst);
    assert!(
        errs.iter()
            .any(|e| e.starts_with("/views/neuron/svg ") && e.contains("Duplicate")),
        "{errs:?}"
    );
    assert!(
        errs.iter()
            .any(|e| e.starts_with("/trace/asset ") && e.contains("files live in")),
        "{errs:?}"
    );
}

#[test]
fn svg_from_an_asset() {
    let p = package();
    let mut inst = instance().with_asset("assets/neuron.svg", SVG.as_bytes().to_vec());
    inst.set("/views/neuron/svg", json!({ "asset": "assets/neuron.svg" }))
        .unwrap();
    assert!(errors(&p, &inst).is_empty(), "{:?}", errors(&p, &inst));
    assert_eq!(
        p.generate(&inst).unwrap().files["views/neuron/view.svg"],
        SVG.as_bytes()
    );
}
