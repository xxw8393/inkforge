use commands::{Batch, Executor};
use ink_core::{Document, Element, Origin};

#[test]
fn compose_parts_carry_provenance_and_exact_geometry() {
    let mut d = Document::new();
    let b = Batch::from_json(r#"{"request_id":"t","revision":0,"commands":[{"op":"compose","parts":[
      {"name":"斜板","shape":"geometry","geometry":{"shape":"rect","corners":[[0,0],[100,50],[80,90],[-20,40]]},
       "source_strokes":[3,5],"supersedes":[99],"origin":"model_guess","confidence":0.7},
      {"name":"线","shape":"geometry","fixed":true,"geometry":{"shape":"line","from":[0,200],"to":[200,200]}},
      {"name":"人","shape":"motif","label":"阿里巴巴","hint":[50,100,100,190]}],
      "relations":[{"rel":"on","a":"人","b":"线"},{"rel":"set","a":"斜板","prop":"w","value":240}]}]}"#).unwrap();
    Executor { actor: "t".into() }.apply(&mut d, &b).unwrap();
    let o = &d.objects[&d.object_by_name("斜板").unwrap()];
    assert_eq!(o.source_strokes, vec![3, 5]);
    assert_eq!(o.supersedes, vec![99]);
    assert_eq!(o.origin, Origin::ModelGuess);
    assert!((o.confidence - 0.7).abs() < 1e-6);
    let Element::Rect { corners } = &o.element else { panic!() };
    let bb = commands::compose::visual_bbox(&o.element);
    assert!((bb.height() - 180.0).abs() < 0.1, "旋转矩形保持比例 {:?}", corners);
    let man = commands::compose::visual_bbox(&d.objects[&d.object_by_name("人").unwrap()].element);
    assert!((man.max_y - 200.0).abs() < 0.1);
    assert_eq!(d.objects[&d.object_by_name("线").unwrap()].origin, Origin::Geometric);
}

#[test]
fn two_free_parts_settle_symmetrically() {
    let mut d = Document::new();
    let b = Batch::from_json(r#"{"request_id":"t","revision":0,"commands":[{"op":"compose","parts":[
      {"name":"l","shape":"ellipse","hint":[90,90,110,110]},{"name":"r","shape":"ellipse","hint":[310,96,330,116]}],
      "relations":[{"rel":"symmetric","a":"l","b":"r","axis":200},{"rel":"center_h","a":"l","b":"r"}]}]}"#).unwrap();
    Executor { actor: "t".into() }.apply(&mut d, &b).unwrap();
    let c = |n: &str| commands::compose::visual_bbox(&d.objects[&d.object_by_name(n).unwrap()].element).center();
    assert!((c("l").0 + c("r").0 - 400.0).abs() < 0.1 && (c("l").0 - 90.0).abs() < 0.1, "{:?}", c("l"));
}
