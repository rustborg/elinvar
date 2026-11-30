-- util/history[Tick] (W15): helpers for dated history tables over an ordered
-- clock `Tick`, including inclusive vs strict latest-row lookup and same-tick
-- conflict detection. Opens `util/ordering[Tick]` automatically. MIT OR Apache-2.0.
pred at_or_before [t1, t2: Tick] { t1 = t2 or t1 in t2.^~next }
pred before_tick [t1, t2: Tick] { t1 in t2.^~next }
pred same_tick [t1, t2: Tick] { t1 = t2 }

-- All rows in `rows` whose timestamp via `at` is at or before `t`.
fun rows_at_or_before [rows: univ, at: univ -> Tick, t: Tick] : set univ {
  { r: rows | at_or_before[r.at, t] }
}

-- Rows in `rows` with the greatest timestamp at or before `t` (inclusive: a
-- change made at tick `t` takes effect for a read at tick `t`).
fun latest [rows: univ, at: univ -> Tick, t: Tick] : set univ {
  { r: rows | at_or_before[r.at, t] and no r2: rows | at_or_before[r2.at, t] and before_tick[r.at, r2.at] }
}

-- Rows in `rows` with the greatest timestamp strictly before `t` (exclusive: a
-- change made at tick `t` takes effect only after tick `t`).
fun latest_strict [rows: univ, at: univ -> Tick, t: Tick] : set univ {
  { r: rows | before_tick[r.at, t] and no r2: rows | before_tick[r2.at, t] and before_tick[r.at, r2.at] }
}

-- Whether any row in `rows` was written at the exact same tick `t` as a read.
pred same_tick_conflict [rows: univ, at: univ -> Tick, t: Tick] {
  some r: rows | r.at = t
}

-- Whether every row in `rows` has a timestamp at or before `t` (no backdated
-- writes relative to `t`).
pred monotonic_append [rows: univ, at: univ -> Tick, t: Tick] {
  all r: rows | at_or_before[r.at, t]
}
