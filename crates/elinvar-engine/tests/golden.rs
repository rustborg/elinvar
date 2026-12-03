//! DESIGN.md section 7.8: the first instances of some commands are golden
//! files, so a change in which instance comes first is seen, and CI compares
//! them on three platforms (R14). `cargo x bless instances` rewrites them,
//! as part of an intended change only (AGENTS.md law 30).

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::logic::{Decl, Expr, Formula, Multiplicity, Variable};
use elinvar_engine::{Model, Outcome};
use std::collections::BTreeMap;

fn var(name: &str) -> (Variable, Expr) {
    let v = Variable::new(name);
    let e = Expr::variable(&v);
    (v, e)
}

fn commands() -> BTreeMap<&'static str, Outcome> {
    let mut out = BTreeMap::new();

    // A family where someone is their own step-grandfather
    // (book/chapter4/grandpa2.als, run ownGrandpa for 4 Person).
    let mut m = Model::new();
    let person = m.abstract_set("Person");
    let man = m.extends("Man", &person);
    let woman = m.extends("Woman", &person);
    let father = m.field_with("father", &person, Multiplicity::Lone, &man);
    let mother = m.field_with("mother", &person, Multiplicity::Lone, &woman);
    let wife = m.field_with("wife", &man, Multiplicity::Lone, &woman);
    let husband = m.field_with("husband", &woman, Multiplicity::Lone, &man);
    let (p, pe) = var("p");
    m.fact(Formula::no(
        vec![Decl::new(&p, &person)],
        &pe.is_in(&pe.join(&mother.union(&father).closure())),
    ));
    m.fact(wife.equals(&husband.transpose()));
    let parent = mother
        .union(&father)
        .union(&father.join(&wife))
        .union(&mother.join(&husband));
    let own = Formula::some(
        vec![Decl::new(&p, &person)],
        &pe.is_in(&pe.join(&parent).join(&parent).intersection(&man)),
    );
    out.insert(
        "grandpa2 run ownGrandpa",
        m.run(&own).scope(4).solve().unwrap(),
    );

    // A file system whose root is inside a directory
    // (book/chapter4/filesystem.als, check RootTop).
    let mut m = Model::new();
    let object = m.abstract_set("Object");
    let dir = m.extends("Dir", &object);
    let root = m.extends("Root", &dir);
    let _file = m.extends("File", &object);
    let contents = m.field("contents", &dir, &object);
    m.fact(root.one());
    m.fact(object.is_in(&root.join(&contents.reflexive_closure())));
    let (o, oe) = var("o");
    let root_top = Formula::no(
        vec![Decl::new(&o, &object)],
        &root.is_in(&oe.join(&contents)),
    );
    out.insert(
        "filesystem check RootTop",
        m.check(&root_top).scope(3).solve().unwrap(),
    );
    out
}

#[test]
fn first_instances() {
    let got: BTreeMap<&str, serde_json::Value> = commands()
        .into_iter()
        .map(|(k, v)| (k, serde_json::to_value(&v.instance).unwrap()))
        .collect();
    let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/first_instances.json"
    );
    if std::env::var("ELINVAR_BLESS").as_deref() == Ok("instances") {
        std::fs::write(path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(path)
        .expect("golden file missing; `cargo x bless instances` writes it");
    assert_eq!(
        text, want,
        "first instances changed; if intended, `cargo x bless instances`"
    );
}
