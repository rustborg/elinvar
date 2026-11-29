//! Microbenchmarks for Alloy 6 parsing/typechecking and SQL DDL import
//! (`cargo x bench micro`).

use std::hint::black_box;
use std::time::Instant;

fn bench<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    f();
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let avg_us = start.elapsed().as_micros() / u128::from(iters);
    println!("bench {name}: {avg_us} us ({iters} iters)");
}

const SAMPLE_ALS: &str = "
sig Person { var follows: set Person }
sig Item {
  owner: one Person,
  var shared: set Person,
  var notes: set Person
}
fun canOpen: Item -> Person { owner + (shared & owner.~follows) }
pred share[i: Item, p: Person] {
  i.owner in p.follows
  shared' = shared + i->p
  follows' = follows
  notes' = notes
}
pred unfollow[p, q: Person] {
  q in p.follows
  follows' = follows - p->q
  shared' = shared
  notes' = notes
}
pred note[i: Item, p: Person] {
  p in i.shared
  notes' = notes + i->p
  follows' = follows
  shared' = shared
}
pred nothing { follows' = follows and shared' = shared and notes' = notes }
fact {
  no shared and no notes
  always (nothing
    or (some i: Item, p: Person | share[i, p] or note[i, p])
    or (some p, q: Person | unfollow[p, q]))
}
assert NotesNeedAccess {
  always all i: Item, p: Person | note[i, p] implies p in i.canOpen
}
check NotesNeedAccess for 3 but 6 steps
";

const SAMPLE_SQL: &str = "
CREATE TABLE users (
  id INTEGER PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  role TEXT NOT NULL CHECK (role IN ('admin', 'member', 'guest'))
);
CREATE TABLE orgs (
  id INTEGER PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  owner_id INTEGER NOT NULL REFERENCES users(id)
);
CREATE TABLE memberships (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL REFERENCES orgs(id),
  user_id INTEGER NOT NULL REFERENCES users(id),
  level INTEGER NOT NULL CHECK (level >= 0 AND level <= 5)
);
CREATE TABLE documents (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL REFERENCES orgs(id),
  author_id INTEGER NOT NULL REFERENCES users(id),
  status TEXT NOT NULL CHECK (status IN ('draft', 'published', 'archived'))
);
";

fn main() {
    bench("als/read_sharing_model", 200, || {
        let m = elinvar_als::read("sharing.als", SAMPLE_ALS).expect("valid sample model");
        assert_eq!(black_box(m.commands.len()), 1);
    });
    bench("als/import_sql_4tables", 200, || {
        let imp = elinvar_als::import_sql("schema.sql", SAMPLE_SQL).expect("valid SQL DDL");
        assert_eq!(black_box(imp.tables.len()), 4);
    });
}
