//! DESIGN.md section 7.9: slicing never changes a verdict. Small temporal
//! models, drawn from a seeded generator over the frame shapes that slicing
//! must read exactly (whole, over a subset, over a changing set, one row,
//! none), are checked with slicing on and off; the verdicts must agree, and
//! a check proved by induction must have no counterexample.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::Verdict;

/// A fixed linear congruential generator: the same models on every run
/// (AGENTS.md law 16).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

/// What a step does to `f`, the field the assertion may watch.
const F_EFFECTS: &[&str] = &[
    "f' = f",
    "(all x: P | x.f' = x.f)",
    "(all x: Sub | x.f' = x.f)",
    "(all x: D | x.g' = x.g)",
    "(some p: P | p.f' = p.f)",
    "(some p: P, x: X | f' = f + p -> x)",
    "(some p: P | f' = f - p -> X)",
    "",
];

/// What a step does to `D` and its field `g`.
const D_EFFECTS: &[&str] = &[
    "D' = D and g' = g",
    "g' = g",
    "D' = D",
    "(all x: D | x.g' = x.g) and D' = D",
    "(some y: Y - D | D' = D + y) and g' = g",
    "",
];

/// What a step does to `G`, the relation the assertion never sees.
const G_EFFECTS: &[&str] = &["G' = G", "(some e: E | G' = G + e)", ""];

const ASSERTIONS: &[&str] = &[
    "always no f",
    "always no Sub.f",
    "always no D",
    "always no g",
    "always (f in f')",
    "always (D in D')",
    "always lone f",
];

fn step(rng: &mut Lcg, name: &str) -> String {
    let parts: Vec<&str> = [
        F_EFFECTS[rng.next(F_EFFECTS.len())],
        D_EFFECTS[rng.next(D_EFFECTS.len())],
        G_EFFECTS[rng.next(G_EFFECTS.len())],
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect();
    let body = if parts.is_empty() {
        "some G".to_string()
    } else {
        parts.join(" and ")
    };
    format!("pred {name} {{ {body} }}\n")
}

fn model(rng: &mut Lcg) -> String {
    let mut text = String::from(
        "sig X {}\nsig E {}\nsig Y {}\nsig P { var f: set X }\nsig Sub extends P {}\n\
         var sig D in Y { var g: set X }\nvar sig G in E {}\n\
         pred stutter { f' = f and D' = D and g' = g and G' = G }\n",
    );
    text += &step(rng, "op1");
    text += &step(rng, "op2");
    text += "fact init { no f and no D and no g and no G }\n";
    text += "fact trans { always (stutter or op1 or op2) }\n";
    let a = ASSERTIONS[rng.next(ASSERTIONS.len())];
    text += &format!("assert A {{ {a} }}\ncheck A for 2 but 3 steps\n");
    text
}

#[test]
fn slicing_agrees_with_the_whole_problem() {
    let mut rng = Lcg(0x5eed_2026_1202);
    for i in 0..120 {
        let text = model(&mut rng);
        let m = elinvar_als::read("random.als", &text)
            .unwrap_or_else(|e| panic!("model {i} does not read: {e:#?}\n{text}"));
        let spec = &m.commands[0];
        let sliced = m.command(spec).report();
        let whole = m.command(spec).slicing(false).report();
        assert!(sliced.errors.is_empty(), "model {i}: {:#?}", sliced.errors);
        assert_eq!(
            sliced.verdict, whole.verdict,
            "model {i}: slicing changed the verdict\n{text}"
        );
        let proved = m.command(spec).by_induction(1).report();
        if proved.verdict == Some(Verdict::Proved) {
            assert_eq!(
                whole.verdict,
                Some(Verdict::Holds),
                "model {i}: proved by induction, but the whole problem disagrees\n{text}"
            );
        }
    }
}
