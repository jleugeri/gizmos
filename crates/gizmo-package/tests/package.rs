//! A small gizmo built from the pieces of the contract: a network model, a drawing that is either
//! held or adapted from the network, an engine form, a component that writes the drawing, and an
//! engine whose inputs depend on the instance.

use std::collections::BTreeMap;

use gizmo_core::{Gizmo, GizmoCapabilities, ParamSpec};
use gizmo_package::{
    Block, Component, GizmoPackage, Instance, Interface, Issue, Package, Packages, Panel, Place,
    ViewSlot, adaptor,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize, JsonSchema)]
struct Network {
    neurons: Vec<Neuron>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Neuron {
    name: String,
    branches: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct KeyedSvg {
    svg: String,
    #[serde(default)]
    keys: Vec<String>,
}

/// Engine options.
#[derive(Serialize, Deserialize, JsonSchema)]
struct EngineCfg {
    /// Playback speed
    #[schemars(range(min = 0.1, max = 10.0))]
    speed: f32,
}

/// Writes the drawing of `/views/neuron` and says which keys it consumes.
struct SvgViewer;

impl Component for SvgViewer {
    fn views(&self) -> Vec<ViewSlot> {
        vec![ViewSlot::new("neuron", "svg").showing("/views/neuron")]
    }
    fn generate(
        &self,
        inst: &Instance,
        _iface: &Interface,
        files: &mut BTreeMap<String, Vec<u8>>,
        issues: &mut Vec<Issue>,
    ) {
        match inst.typed::<KeyedSvg>("/views/neuron") {
            Ok(d) => {
                files.insert("views/neuron/view.svg".into(), d.svg.into_bytes());
            }
            Err(e) => issues.extend(e),
        }
    }
    fn interface(&self, inst: &Instance, iface: &mut Interface) {
        if let Ok(d) = inst.typed::<KeyedSvg>("/views/neuron") {
            iface.consumes.extend(d.keys);
        }
    }
}

/// An engine with one input per neuron.
struct Toy {
    names: Vec<String>,
}

impl Gizmo for Toy {
    fn capabilities_json(&self) -> Option<String> {
        let params = self
            .names
            .iter()
            .map(|n| ParamSpec::float(&format!("{n}.rate"), n, 0.0, 1.0, 0.1, "", 0.5))
            .collect();
        Some(
            GizmoCapabilities {
                params,
                ..Default::default()
            }
            .to_json(),
        )
    }
}

fn package() -> Package {
    Package::new("toy", "Toy neurons", "0.1.0")
        .block(Block::typed::<Network>("/network", "test/network@1", "Network").main())
        .block(
            Block::typed::<KeyedSvg>("/views/neuron", "gizmo/keyed-svg@1", "Neuron drawing").main(),
        )
        .block(Block::form::<EngineCfg>("/engine", "Player").default_value(json!({ "speed": 1.0 })))
        .adapt(
            "/views/neuron",
            "/network",
            adaptor(
                "test/layout@1",
                "test/network@1",
                "gizmo/keyed-svg@1",
                |src, _| {
                    let net: Network =
                        gizmo_package::instance::from_value(src).map_err(|i| vec![i])?;
                    let svg: String = net
                        .neurons
                        .iter()
                        .map(|n| format!("<g id=\"{}\"/>", n.name))
                        .collect();
                    let keys: Vec<String> = net
                        .neurons
                        .iter()
                        .map(|n| format!("{}.soma", n.name))
                        .collect();
                    Ok(json!({ "svg": format!("<svg>{svg}</svg>"), "keys": keys }))
                },
            ),
        )
        .component(SvgViewer)
        .check(|inst, issues| {
            let Ok(net) = inst.typed::<Network>("/network") else {
                return;
            };
            for (i, n) in net.neurons.iter().enumerate() {
                if net.neurons[..i].iter().any(|m| m.name == n.name) {
                    issues.push(Issue::error(
                        format!("/network/neurons/{i}/name"),
                        "duplicate name",
                    ));
                }
            }
        })
        .engine(|inst| {
            let net: Network = inst.typed("/network")?;
            Ok(Box::new(Toy {
                names: net.neurons.into_iter().map(|n| n.name).collect(),
            }) as Box<dyn Gizmo>)
        })
}

fn instance(neurons: Value, drawing: Value) -> Instance {
    Instance::from_doc(json!({
        "gizmo": "toy@0.1.0",
        "network": { "neurons": neurons },
        "views": { "neuron": drawing },
        "engine": { "speed": 2.0 }
    }))
}

fn adapted() -> Value {
    json!({ "adapted": { "by": "test/layout@1", "from": "/network" } })
}

fn two() -> Value {
    json!([{ "name": "a", "branches": 2 }, { "name": "b", "branches": 3 }])
}

#[test]
fn manifest_describes_blocks_adaptors_and_views() {
    let m = package().manifest();
    assert_eq!((m.id.as_str(), m.contract), ("toy", 2));
    let drawing = m.block("/views/neuron").unwrap();
    assert_eq!(drawing.place, Place::Main);
    assert_eq!(drawing.adaptors[0].id, "test/layout@1");
    assert_eq!(drawing.adaptors[0].from, "/network");
    assert_eq!(drawing.adaptors[0].from_type.to_string(), "test/network@1");
    let engine = m.block("/engine").unwrap();
    assert_eq!(engine.ty.to_string(), "gizmo/form@1");
    let schema = engine.schema.as_ref().unwrap();
    assert_eq!(schema["properties"]["speed"]["maximum"], json!(10.0));
    assert_eq!(
        schema["properties"]["speed"]["description"],
        json!("Playback speed")
    );
    assert_eq!(m.views[0].block.as_deref(), Some("/views/neuron"));
    // It round-trips as JSON, which is what Studio reads.
    let back: gizmo_package::Manifest =
        serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    assert_eq!(back, m);
}

#[test]
fn a_package_offers_its_examples_and_its_components() {
    struct Brings;
    impl gizmo_package::Component for Brings {
        fn examples(&self) -> Vec<(String, String, serde_json::Value)> {
            vec![(
                "fast".into(),
                "A fast one".into(),
                json!({ "engine": { "speed": 9.0 } }),
            )]
        }
    }
    let p = package()
        .with_example("slow", "A slow one", json!({ "engine": { "speed": 0.5 } }))
        .component(Brings);
    let ids: Vec<(String, String)> = p
        .manifest()
        .examples
        .into_iter()
        .map(|e| (e.id, e.label))
        .collect();
    assert_eq!(
        ids,
        [
            ("slow".into(), "A slow one".into()),
            ("fast".into(), "A fast one".into())
        ]
    );
    let fast = p.example("fast").unwrap();
    assert_eq!(fast.get("/engine/speed"), Some(&json!(9.0)));
    assert_eq!(fast.package(), Some(("toy", "0.1.0")));
    assert_eq!(
        p.demo().unwrap().get("/engine/speed"),
        Some(&json!(0.5)),
        "the first"
    );
    assert!(p.example("none").is_none());
}

#[test]
fn blank_instance_has_defaults_and_names_what_is_missing() {
    let p = package();
    assert!(p.demo().is_none(), "no example");
    let inst = p.blank();
    assert_eq!(inst.get("/engine/speed"), Some(&json!(1.0)));
    assert_eq!(inst.package(), Some(("toy", "0.1.0")));
    let at: Vec<String> = p.validate(&inst).into_iter().map(|i| i.at).collect();
    assert_eq!(at, ["/network", "/views/neuron"]);
}

#[test]
fn errors_point_into_blocks() {
    let p = package();
    let bad = instance(json!([{ "name": "a", "branches": "many" }]), adapted());
    let issues = p.validate(&bad);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].at, "/network/neurons/0/branches");

    let dup = instance(
        json!([{ "name": "a", "branches": 1 }, { "name": "a", "branches": 1 }]),
        adapted(),
    );
    assert_eq!(p.validate(&dup)[0].at, "/network/neurons/1/name");

    let wrong_from = instance(
        two(),
        json!({ "adapted": { "by": "test/layout@1", "from": "/engine" } }),
    );
    assert_eq!(p.validate(&wrong_from)[0].at, "/views/neuron/adapted/from");

    let other = Instance::from_doc(json!({ "gizmo": "other@1" }));
    assert_eq!(p.validate(&other)[0].at, "/gizmo");
}

#[test]
fn adapted_drawing_is_generated_with_provenance() {
    let p = package();
    let inst = instance(two(), adapted());
    assert!(p.validate(&inst).is_empty(), "{:?}", p.validate(&inst));
    let g = p.generate(&inst).unwrap();
    assert_eq!(
        String::from_utf8(g.files["views/neuron/view.svg"].clone()).unwrap(),
        "<svg><g id=\"a\"/><g id=\"b\"/></svg>"
    );
    assert_eq!(g.provenance.package, "toy@0.1.0");
    assert_eq!(g.provenance.adapted["/views/neuron"], "test/layout@1");
    assert!(!g.provenance.is_stale(&inst));
    let mut changed = inst.clone();
    changed.set("/engine/speed", json!(3.0)).unwrap();
    assert!(g.provenance.is_stale(&changed));
    assert!(g.into_files().contains_key("provenance.json"));
}

#[test]
fn held_drawing_is_used_as_is() {
    let p = package();
    let inst = instance(
        two(),
        json!({ "svg": "<svg>by hand</svg>", "keys": ["a.soma"] }),
    );
    let g = p.generate(&inst).unwrap();
    assert_eq!(g.files["views/neuron/view.svg"], b"<svg>by hand</svg>");
    assert!(g.provenance.adapted.is_empty());
}

#[test]
fn interface_follows_the_instance() {
    let p = package();
    let one = p
        .interface(&instance(
            json!([{ "name": "a", "branches": 1 }]),
            adapted(),
        ))
        .unwrap();
    let two = p.interface(&instance(two(), adapted())).unwrap();
    assert_eq!(one.inputs.len(), 1);
    assert_eq!(two.inputs.len(), 2);
    assert_eq!(two.consumes, ["a.soma", "b.soma"]);
    assert_eq!(two.unbound(), ["a.soma", "b.soma"]);
}

#[test]
fn create_runs_and_invalid_instances_do_not() {
    let p = package();
    assert!(p.create(&instance(two(), adapted())).is_ok());
    let err = p.create(&instance(json!("nope"), adapted())).err().unwrap();
    assert_eq!(err[0].at, "/network/neurons");
}

#[test]
fn packages_answer_in_json() {
    let mut ps = Packages::new();
    ps.add(package());
    let inst = instance(two(), adapted());
    assert_eq!(ps.validate_json("toy", &inst), "[]");
    assert!(
        ps.validate_json("nope", &inst)
            .contains("no package `nope`")
    );
    assert!(
        ps.generate("toy", &inst)
            .unwrap()
            .contains_key("views/neuron/view.svg")
    );
    let iface: Interface = serde_json::from_str(&ps.interface_json("toy", &inst).unwrap()).unwrap();
    assert_eq!(iface.inputs.len(), 2);
    assert!(
        ps.example_json("toy", "any").is_none(),
        "the toy has no example"
    );
    assert_eq!(ps.for_instance(&inst).unwrap().manifest().id, "toy");
}

#[test]
fn set_writes_into_arrays() {
    let mut inst = Instance::new("toy", "0.1.0");
    inst.set("/list", json!([1, 2])).unwrap();
    inst.set("/list/1", json!(5)).unwrap();
    inst.set("/list/-", json!(6)).unwrap();
    inst.set("/list/3", json!({})).unwrap();
    inst.set("/list/3/a", json!(true)).unwrap();
    assert_eq!(inst.get("/list").unwrap(), &json!([1, 5, 6, { "a": true }]));
    assert_eq!(inst.set("/list/9", json!(0)).unwrap_err().at, "/list");
    assert_eq!(inst.set("/list/01", json!(0)).unwrap_err().at, "/list");
    inst.set("/n", json!(1)).unwrap();
    assert_eq!(inst.set("/n/x", json!(0)).unwrap_err().at, "/n");
}

#[test]
fn a_package_places_blocks_and_editor_views() {
    let m = package()
        .hide("/views/neuron")
        .place("/engine", Place::Main)
        .panel(
            Panel::new("net-editor", "canvas", "/network")
                .main()
                .labelled("Network"),
        )
        .panel(Panel::new("net-editor", "list", "/network"))
        .manifest();
    assert_eq!(m.block("/views/neuron").unwrap().place, Place::Hidden);
    assert_eq!(m.block("/engine").unwrap().place, Place::Main);
    let panels: Vec<_> = m
        .panels
        .iter()
        .map(|p| (p.view.as_str(), p.place, p.label.as_str()))
        .collect();
    assert_eq!(
        panels,
        [
            ("canvas", Place::Main, "Network"),
            ("list", Place::Sidebar, "")
        ]
    );
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(json["panels"][0]["place"], "main");
    assert_eq!(
        json["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["at"] == "/views/neuron")
            .unwrap()["place"],
        "hidden"
    );
}

#[test]
fn a_package_hides_one_of_studios_own_views() {
    let m = package()
        .panel(Panel::studio("preview").hidden())
        .manifest();
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(json["panels"][0]["editor"], "studio");
    assert_eq!(json["panels"][0]["block"], "");
    assert_eq!(json["panels"][0]["place"], "hidden");
}

#[test]
fn a_blocks_default_is_in_the_manifest() {
    let m = package()
        .block(
            Block::opaque("/extra", "x/y@1", "Extra")
                .optional()
                .default_value(serde_json::json!({ "name": "blank" })),
        )
        .manifest();
    assert_eq!(
        m.block("/extra").unwrap().default,
        Some(serde_json::json!({ "name": "blank" }))
    );
}

#[test]
fn a_packages_description_is_in_the_manifest() {
    let m = package().description("A toy.").manifest();
    assert_eq!(m.description, "A toy.");
    let json = serde_json::to_value(package().manifest()).unwrap();
    assert!(
        json.get("description").is_none(),
        "an empty description is left out"
    );
}
