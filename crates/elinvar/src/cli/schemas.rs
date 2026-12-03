//! Versioned JSON Schemas (draft 2020-12) for every verb's `--json` output
//! (AGENTS.md laws 18 and 19). `cargo x generate` writes each entry to
//! `docs/schema/<name>-v1.json` and checks that they stay in sync.

/// Metadata and JSON Schema text for one Elinvar response schema.
#[derive(Clone, Copy, Debug)]
pub struct SchemaSpec {
    /// Short verb name (`result`, `diff`, `import`, `render`, `eval`, `tests`, `accepts`).
    pub name: &'static str,
    /// Subject accepted by `elinvar explain <subject>`.
    pub subject: &'static str,
    /// Workspace-relative file path written by `cargo x generate`.
    pub file: &'static str,
    /// MCP resource URI (`elinvar://schema/<name>-v1.json`).
    pub uri: &'static str,
    /// Human-readable title for MCP resource listings.
    pub title: &'static str,
    /// One-line description for MCP resource listings.
    pub description: &'static str,
    /// The JSON Schema (draft 2020-12) document text.
    pub text: &'static str,
}

/// JSON Schema for `elinvar diff --json` (version 1).
pub const DIFF_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/diff-v1.json",
  "title": "Elinvar diff response, version 1",
  "description": "The JSON output of `elinvar diff` (model diff, `--of FUN`, or SQL schema diff).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "verdict", "only_in_old", "only_in_new", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "verdict": {
          "description": "null when there are errors",
          "enum": ["equivalent", "tightened", "loosened", "diverged", "unknown", "vacuous", null]
        },
        "only_in_old": { "oneOf": [{ "$ref": "#/$defs/result" }, { "type": "null" }] },
        "only_in_new": { "oneOf": [{ "$ref": "#/$defs/result" }, { "type": "null" }] },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" } },
        "story": { "type": "string" },
        "unchanged_skipped": {
          "description": "for SQL schema diff, unread rules identical in both schemas",
          "type": "array",
          "items": { "type": "string" }
        },
        "not_compared": {
          "description": "for SQL schema diff with --ignore-unread, differing unread rules that were not compared",
          "type": "array",
          "items": { "type": "string" }
        },
        "sliced_tables": {
          "description": "for SQL schema diff, tables included when auto-sliced to changed tables and their dependencies",
          "type": "array",
          "items": { "type": "string" }
        },
        "unreached_rules": {
          "description": "for SQL schema diff, changed trigger rules whose step was never reached within the searched steps (turns equivalent into unknown)",
          "type": "array",
          "items": { "type": "string" }
        }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "diff" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "sizes": {
      "type": "object",
      "additionalProperties": { "type": "integer", "minimum": 0 }
    },
    "tuples": {
      "type": "array",
      "items": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
    },
    "instance": {
      "type": "object",
      "required": ["atoms", "relations"],
      "additionalProperties": false,
      "properties": {
        "atoms": { "type": "array", "items": { "type": "string" } },
        "bitwidth": { "type": "integer", "minimum": 1, "maximum": 32 },
        "ints": { "type": "object", "additionalProperties": { "type": "integer" } },
        "relations": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "arity", "tuples"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "arity": { "type": "integer", "minimum": 1 },
              "tuples": { "$ref": "#/$defs/tuples" }
            }
          }
        }
      }
    },
    "trace": {
      "type": "object",
      "required": ["fixed", "states", "loop_to", "steps"],
      "additionalProperties": false,
      "properties": {
        "fixed": { "$ref": "#/$defs/instance" },
        "states": { "type": "array", "items": { "$ref": "#/$defs/instance" }, "minItems": 1 },
        "loop_to": { "type": "integer", "minimum": 0 },
        "steps": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["step", "to", "action", "args", "changes"],
            "additionalProperties": false,
            "properties": {
              "step": { "type": "integer", "minimum": 0 },
              "to": { "type": "integer", "minimum": 0 },
              "action": { "type": ["string", "null"] },
              "args": { "type": "array", "items": { "type": "string" } },
              "changes": {
                "type": "array",
                "items": {
                  "type": "object",
                  "required": ["relation", "gained", "lost"],
                  "additionalProperties": false,
                  "properties": {
                    "relation": { "type": "string" },
                    "gained": { "$ref": "#/$defs/tuples" },
                    "lost": { "$ref": "#/$defs/tuples" }
                  }
                }
              }
            }
          }
        }
      }
    },
    "result": {
      "type": "object",
      "required": ["elinvar", "command", "name", "verdict", "scope", "shrunk_to", "fully_shrunk",
                   "instance", "trace", "broken_at", "note", "errors", "stats", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "enum": ["run", "check"] },
        "name": { "type": "string" },
        "verdict": {
          "enum": ["found", "none", "counterexample", "holds", "proved", "vacuous", "unknown", null]
        },
        "scope": { "$ref": "#/$defs/sizes" },
        "shrunk_to": { "oneOf": [{ "$ref": "#/$defs/sizes" }, { "type": "null" }] },
        "fully_shrunk": { "type": "boolean" },
        "instance": { "oneOf": [{ "$ref": "#/$defs/instance" }, { "type": "null" }] },
        "trace": { "oneOf": [{ "$ref": "#/$defs/trace" }, { "type": "null" }] },
        "broken_at": { "type": ["integer", "null"], "minimum": 0 },
        "broken_witness": {
          "type": "array",
          "items": {
            "type": "array",
            "prefixItems": [{ "type": "string" }, { "type": "string" }],
            "minItems": 2,
            "maxItems": 2
          }
        },
        "expect": { "type": "integer", "minimum": 0 },
        "expect_met": { "type": ["boolean", "null"] },
        "note": { "type": ["string", "null"] },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" } },
        "warnings": { "type": "array", "items": { "$ref": "#/$defs/error" } },
        "stats": {
          "type": "object",
          "required": ["primary_variables", "gates", "conflicts"],
          "additionalProperties": false,
          "properties": {
            "primary_variables": { "type": "integer", "minimum": 0 },
            "gates": { "type": "integer", "minimum": 0 },
            "conflicts": { "type": "integer", "minimum": 0 }
          }
        },
        "core": {
          "type": "object",
          "required": ["used", "unused"],
          "additionalProperties": false,
          "properties": {
            "used": { "type": "array", "items": { "type": "string" } },
            "unused": { "type": "array", "items": { "type": "string" } }
          }
        },
        "story": { "type": "string" }
      }
    },
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar import --json` (version 1).
pub const IMPORT_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/import-v1.json",
  "title": "Elinvar import response, version 1",
  "description": "The JSON output of `elinvar import` on SQL DDL.",
  "oneOf": [
    {
      "type": "object",
      "required": [
        "elinvar",
        "tables",
        "skipped",
        "ignored",
        "outside_referencing_tables",
        "dropped_triggers",
        "sample_values",
        "model"
      ],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "tables": { "type": "array", "items": { "type": "string" } },
        "views": {
          "description": "SQL views and named SELECT queries imported as Alloy functions",
          "type": "array",
          "items": { "type": "string" }
        },
        "skipped": {
          "description": "constraint-bearing SQL rules not carried into the model",
          "type": "array",
          "items": { "$ref": "#/$defs/sql_note" }
        },
        "ignored": {
          "description": "non-rule SQL statements ignored during import",
          "type": "array",
          "items": { "$ref": "#/$defs/sql_note" }
        },
        "outside_referencing_tables": {
          "description": "when --tables sliced the schema, excluded tables pointing into the slice",
          "type": "array",
          "items": { "type": "string" }
        },
        "dropped_triggers": {
          "description": "when --tables sliced the schema, triggers dropped with their reasons",
          "type": "array",
          "items": { "type": "string" }
        },
        "sample_values": {
          "description": "inferred database-valid sample strings keyed by lowercase table.col",
          "type": "object",
          "additionalProperties": { "type": "array", "items": { "type": "string" } }
        },
        "model": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "import" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "sql_note": {
      "type": "object",
      "required": ["place", "sql", "reason"],
      "additionalProperties": false,
      "properties": {
        "place": { "$ref": "#/$defs/place" },
        "sql": { "type": "string" },
        "reason": { "type": "string" }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar render --json` (version 1).
pub const RENDER_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/render-v1.json",
  "title": "Elinvar render response, version 1",
  "description": "The JSON output of `elinvar render` (Graphviz DOT, Mermaid, or SQL replay).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "format", "diagram"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "format": { "enum": ["dot", "mermaid", "sql"] },
        "state": { "type": ["integer", "null"], "minimum": 0 },
        "diagram": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "errors"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "render" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar eval --json` (version 1).
pub const EVAL_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/eval-v1.json",
  "title": "Elinvar eval response, version 1",
  "description": "The JSON output of `elinvar eval` for an expression, formula, or integer term.",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "expression", "state", "value"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "expression": { "type": "string" },
        "state": { "type": "integer", "minimum": 0 },
        "value": {
          "oneOf": [
            { "type": "boolean" },
            { "type": "integer" },
            { "$ref": "#/$defs/tuples" }
          ]
        },
        "warnings": { "type": "array", "items": { "$ref": "#/$defs/error" }, "description": "cli.state_past_end when `state` is past the trace's last state" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "errors"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "eval" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "tuples": {
      "type": "array",
      "items": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
    },
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar tests --json` (version 1).
pub const TESTS_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/tests-v1.json",
  "title": "Elinvar tests response, version 1",
  "description": "The JSON output of `elinvar tests` (step reachability and per-guard refusal tests).",
  "oneOf": [
    {
      "type": "object",
      "required": [
        "elinvar",
        "command",
        "scope",
        "steps",
        "cases",
        "dead_steps",
        "expected_dead_steps",
        "unreachable_guards",
        "not_reached",
        "unfinished"
      ],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "tests" },
        "scope": { "type": "integer", "minimum": 0 },
        "steps": { "type": "integer", "minimum": 1 },
        "cases": { "type": "array", "items": { "$ref": "#/$defs/test_case" } },
        "dead_steps": { "type": "array", "items": { "type": "string" } },
        "expected_dead_steps": { "type": "array", "items": { "type": "string" } },
        "unreachable_guards": { "type": "array", "items": { "type": "string" } },
        "not_reached": { "type": "array", "items": { "type": "string" } },
        "unfinished": { "type": "array", "items": { "type": "string" } }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "tests" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "tuples": {
      "type": "array",
      "items": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
    },
    "instance": {
      "type": "object",
      "required": ["atoms", "relations"],
      "additionalProperties": false,
      "properties": {
        "atoms": { "type": "array", "items": { "type": "string" } },
        "bitwidth": { "type": "integer", "minimum": 1, "maximum": 32 },
        "ints": { "type": "object", "additionalProperties": { "type": "integer" } },
        "relations": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "arity", "tuples"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "arity": { "type": "integer", "minimum": 1 },
              "tuples": { "$ref": "#/$defs/tuples" }
            }
          }
        }
      }
    },
    "trace": {
      "type": "object",
      "required": ["fixed", "states", "loop_to", "steps"],
      "additionalProperties": false,
      "properties": {
        "fixed": { "$ref": "#/$defs/instance" },
        "states": { "type": "array", "items": { "$ref": "#/$defs/instance" }, "minItems": 1 },
        "loop_to": { "type": "integer", "minimum": 0 },
        "steps": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["step", "to", "action", "args", "changes"],
            "additionalProperties": false,
            "properties": {
              "step": { "type": "integer", "minimum": 0 },
              "to": { "type": "integer", "minimum": 0 },
              "action": { "type": ["string", "null"] },
              "args": { "type": "array", "items": { "type": "string" } },
              "changes": {
                "type": "array",
                "items": {
                  "type": "object",
                  "required": ["relation", "gained", "lost"],
                  "additionalProperties": false,
                  "properties": {
                    "relation": { "type": "string" },
                    "gained": { "$ref": "#/$defs/tuples" },
                    "lost": { "$ref": "#/$defs/tuples" }
                  }
                }
              }
            }
          }
        }
      }
    },
    "test_case": {
      "type": "object",
      "required": ["kind", "step"],
      "additionalProperties": false,
      "properties": {
        "kind": {
          "enum": ["allowed", "refused", "dead_step", "unreachable_guard", "not_reached", "unknown"]
        },
        "step": { "type": "string" },
        "rule": { "type": "string" },
        "args": {
          "description": "concrete witness argument atoms bound to the step under test",
          "type": "array",
          "items": { "type": "string" }
        },
        "trace": { "$ref": "#/$defs/trace" },
        "sql": { "type": "string" },
        "note": { "type": "string" }
      }
    },
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar accepts --json` (version 1).
pub const ACCEPTS_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/accepts-v1.json",
  "title": "Elinvar accepts response, version 1",
  "description": "The JSON output of `elinvar accepts` on a trace JSON or SQL DML script.",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "command", "allowed", "failed_rules", "checks", "all_checks_hold"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "accepts" },
        "allowed": { "type": "boolean" },
        "failed_rules": { "type": "array", "items": { "type": "string" } },
        "checks": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "holds"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "holds": { "type": "boolean" }
            }
          }
        },
        "all_checks_hold": { "type": "boolean" },
        "unread_rules": {
          "description": "number of SQL schema rules not read by import; a statement they refuse may be allowed here",
          "type": "integer",
          "minimum": 1
        },
        "refused_statements": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["line", "statement", "rules"],
            "additionalProperties": false,
            "properties": {
              "line": { "type": "integer", "minimum": 1 },
              "statement": { "type": "string" },
              "rules": { "type": "array", "items": { "type": "string" } }
            }
          }
        }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "errors"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "accepts" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar fuzz --json` (version 1).
pub const FUZZ_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/fuzz-v1.json",
  "title": "Elinvar fuzz response, version 1",
  "description": "The JSON output of `elinvar fuzz` (random SQL differential testing against a real database).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "command", "verdict", "against", "seed", "scripts_run", "statements_run", "database_allowed", "database_refused", "model_allowed", "model_refused", "rows_inserted", "rule_refusals", "rules_never_fired", "unread_rules", "disagreement", "note", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "fuzz" },
        "verdict": { "enum": ["agreed", "disagreed", "unknown"] },
        "against": { "type": "string" },
        "seed": { "type": "integer", "minimum": 0 },
        "scripts_run": { "type": "integer", "minimum": 0 },
        "statements_run": { "type": "integer", "minimum": 0 },
        "database_allowed": { "type": "integer", "minimum": 0 },
        "database_refused": { "type": "integer", "minimum": 0 },
        "model_allowed": { "type": "integer", "minimum": 0 },
        "model_refused": { "type": "integer", "minimum": 0 },
        "rows_inserted": {
          "description": "accepted INSERT count per table across all scripts",
          "type": "object",
          "additionalProperties": { "type": "integer", "minimum": 0 }
        },
        "rule_refusals": {
          "description": "model refusal count per trigger, check, or constraint rule",
          "type": "object",
          "additionalProperties": { "type": "integer", "minimum": 0 }
        },
        "rules_never_fired": {
          "description": "declared schema rules (triggers, checks, unique constraints) that never refused a statement",
          "type": "array",
          "items": { "type": "string" }
        },
        "unread_rules": { "type": "integer", "minimum": 0 },
        "explained_by_unread": {
          "description": "database refusals matched to unread SQL rules, counted per rule",
          "type": "object",
          "additionalProperties": { "type": "integer", "minimum": 0 }
        },
        "disagreement": {
          "oneOf": [
            { "type": "null" },
            {
              "type": "object",
              "required": ["script", "line", "statement", "database_allowed", "database_error", "model_allowed", "model_rules", "shrunk"],
              "additionalProperties": false,
              "properties": {
                "script": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                "line": { "type": "integer", "minimum": 1 },
                "statement": { "type": "string" },
                "database_allowed": { "type": "boolean" },
                "database_error": { "type": ["string", "null"] },
                "model_allowed": { "type": "boolean" },
                "model_rules": { "type": "array", "items": { "type": "string" } },
                "shrunk": { "type": "boolean", "description": "false when shrinking stopped (time limit or a database failure); `note` says why" }
              }
            }
          ]
        },
        "note": { "type": ["string", "null"] },
        "story": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "fuzz" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar discover --json` (version 1).
pub const DISCOVER_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/discover-v1.json",
  "title": "Elinvar discover response, version 1",
  "description": "The JSON output of `elinvar discover` (proved SQL schema invariants and the rules they rest on).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "command", "tables", "scope", "candidates_checked", "candidates_unfinished", "unread_rules", "invariants", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "discover" },
        "tables": { "type": "array", "items": { "type": "string" } },
        "scope": { "type": "integer", "minimum": 1 },
        "candidates_checked": { "type": "integer", "minimum": 0 },
        "candidates_unfinished": { "type": "integer", "minimum": 0 },
        "unread_rules": { "type": "integer", "minimum": 0 },
        "invariants": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["table", "column", "kind", "sentence", "formula", "rules"],
            "additionalProperties": false,
            "properties": {
              "table": { "type": "string" },
              "column": { "type": ["string", "null"] },
              "kind": { "type": "string" },
              "sentence": { "type": "string" },
              "formula": { "type": "string" },
              "rules": { "type": "array", "items": { "type": "string" } }
            }
          }
        },
        "rejected": {
          "description": "candidates that were not proved by induction, with brief counterexamples or reasons",
          "type": "array",
          "items": {
            "type": "object",
            "required": ["table", "column", "kind", "sentence", "formula", "reason", "counterexample"],
            "additionalProperties": false,
            "properties": {
              "table": { "type": "string" },
              "column": { "type": ["string", "null"] },
              "kind": { "type": "string" },
              "sentence": { "type": "string" },
              "formula": { "type": "string" },
              "reason": { "enum": ["counterexample", "not_inductive"] },
              "counterexample": { "type": ["string", "null"] }
            }
          }
        },
        "story": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "discover" },
        "errors": { "type": "array", "items": { "$ref": "#/$defs/error" }, "minItems": 1 },
        "story": { "type": "string" }
      }
    }
  ],
  "$defs": {
    "place": {
      "type": "object",
      "required": ["file", "line", "column"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 },
        "column": { "type": "integer", "minimum": 1 }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": { "oneOf": [{ "$ref": "#/$defs/place" }, { "type": "null" }] }
      }
    }
  }
}
"##;

/// JSON Schema for `elinvar ci --json` (version 1).
pub const CI_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/ci-v1.json",
  "title": "Elinvar ci response, version 1",
  "description": "The JSON output of `elinvar ci` (repository manifest runner).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "command", "manifest", "verdict", "passed", "failed", "unknown", "elapsed_ms", "entries", "markdown"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "ci" },
        "manifest": { "type": "string" },
        "verdict": { "enum": ["passed", "failed", "unknown"] },
        "passed": { "type": "integer", "minimum": 0 },
        "failed": { "type": "integer", "minimum": 0 },
        "unknown": { "type": "integer", "minimum": 0 },
        "elapsed_ms": { "type": "integer", "minimum": 0 },
        "entries": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "kind", "file", "expected", "actual", "outcome", "elapsed_ms"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "kind": { "enum": ["check", "run", "accepts", "diff", "discover", "tests"] },
              "file": { "type": "string" },
              "expected": { "type": "string" },
              "actual": { "type": "string" },
              "outcome": { "enum": ["passed", "failed", "unknown"] },
              "elapsed_ms": { "type": "integer", "minimum": 0 },
              "message": { "type": "string" }
            }
          }
        },
        "markdown": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "manifest", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "ci" },
        "manifest": { "type": "string" },
        "errors": {
          "type": "array",
          "minItems": 1,
          "items": {
            "type": "object",
            "required": ["code", "message"],
            "additionalProperties": true,
            "properties": {
              "code": { "type": "string" },
              "message": { "type": "string" },
              "fix": { "type": "string" }
            }
          }
        },
        "story": { "type": "string" }
      }
    }
  ]
}
"##;

/// JSON Schema for `elinvar audit --json` (version 1).
pub const AUDIT_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/audit-v1.json",
  "title": "Elinvar audit response, version 1",
  "description": "The JSON output of `elinvar audit` (direct single-state database dump auditing without the SAT solver).",
  "oneOf": [
    {
      "type": "object",
      "required": ["elinvar", "command", "verdict", "rows_audited", "tables", "rule_violations", "promises", "skipped_promises", "unread_rules", "warnings", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "audit" },
        "verdict": { "enum": ["clean", "violations"] },
        "rows_audited": { "type": "integer", "minimum": 0 },
        "tables": {
          "type": "object",
          "additionalProperties": { "type": "integer", "minimum": 0 }
        },
        "rule_violations": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["rule", "detail"],
            "additionalProperties": false,
            "properties": {
              "rule": { "type": "string" },
              "table": { "type": "string" },
              "detail": { "type": "string" },
              "line": { "type": "integer", "minimum": 1 }
            }
          }
        },
        "promises": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "holds"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "holds": { "type": "boolean" }
            }
          }
        },
        "skipped_promises": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "reason"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "reason": { "type": "string" }
            }
          }
        },
        "unread_rules": { "type": "integer", "minimum": 0 },
        "warnings": {
          "type": "array",
          "description": "rows and statements of the dump that were not read: audit.dropped_rows, audit.ignored_statement, audit.no_rows",
          "items": {
            "type": "object",
            "required": ["code", "message", "fix", "place"],
            "additionalProperties": false,
            "properties": {
              "code": { "enum": ["audit.dropped_rows", "audit.ignored_statement", "audit.no_rows"] },
              "message": { "type": "string" },
              "fix": { "type": "string" },
              "place": {
                "type": "object",
                "required": ["file", "line", "column"],
                "additionalProperties": false,
                "properties": {
                  "file": { "type": "string" },
                  "line": { "type": "integer", "minimum": 1 },
                  "column": { "type": "integer", "minimum": 1 }
                }
              }
            }
          }
        },
        "story": { "type": "string" }
      }
    },
    {
      "type": "object",
      "required": ["elinvar", "command", "errors", "story"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "audit" },
        "errors": {
          "type": "array",
          "minItems": 1,
          "items": {
            "type": "object",
            "required": ["code", "message"],
            "additionalProperties": true,
            "properties": {
              "code": { "type": "string" },
              "message": { "type": "string" },
              "fix": { "type": "string" }
            }
          }
        },
        "story": { "type": "string" }
      }
    }
  ]
}
"##;

/// JSON Schema for everything `check` and `run` print with `--json`
/// (version 1). One result is `schema:result`, referred to by its `$id`.
pub const RESULTS_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/results-v1.json",
  "title": "Elinvar check and run output, version 1",
  "description": "What `check` and `run` print with `--json`: one result (schema:result) when the file has one command or the command is named; an array of results, in the file's order, when it has more; with `check --summary`, a summary of the checks; with `run --all`, the instances found.",
  "oneOf": [
    { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json" },
    {
      "type": "array",
      "minItems": 2,
      "items": { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json" }
    },
    {
      "description": "check --summary",
      "type": "object",
      "required": ["elinvar", "command", "summary", "unused_by_any"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "check" },
        "summary": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "verdict", "scope", "expect", "expect_met", "warnings", "needed_rules"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "verdict": {
                "description": "null when the check has errors",
                "enum": ["counterexample", "holds", "proved", "vacuous", "unknown", null]
              },
              "scope": { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json#/$defs/sizes" },
              "expect": { "type": ["integer", "null"], "minimum": 0 },
              "expect_met": { "type": ["boolean", "null"] },
              "warnings": { "type": "array", "items": { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json#/$defs/error" } },
              "needed_rules": {
                "description": "with --explain, the rules a holds check needed",
                "type": "array",
                "items": { "type": "string" }
              }
            }
          }
        },
        "unused_by_any": {
          "description": "with --explain, the rules no holds check needed",
          "type": "array",
          "items": { "type": "string" }
        }
      }
    },
    {
      "description": "run --all",
      "type": "object",
      "required": ["elinvar", "command", "name", "count", "complete", "instances"],
      "additionalProperties": false,
      "properties": {
        "elinvar": { "const": 1 },
        "command": { "const": "run" },
        "name": { "type": "string" },
        "count": { "type": "integer", "minimum": 0 },
        "complete": { "description": "every instance up to the scope was found, within the budget and --limit", "type": "boolean" },
        "instances": {
          "type": "array",
          "items": {
            "oneOf": [
              { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json#/$defs/instance" },
              {
                "description": "a trace, without the steps a result's trace names",
                "type": "object",
                "required": ["fixed", "states", "loop_to"],
                "additionalProperties": false,
                "properties": {
                  "fixed": { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json#/$defs/instance" },
                  "states": {
                    "type": "array",
                    "minItems": 1,
                    "items": { "$ref": "https://github.com/rustborg/elinvar/docs/schema/result-v1.json#/$defs/instance" }
                  },
                  "loop_to": { "type": "integer", "minimum": 0 }
                }
              }
            ]
          }
        },
        "sql": {
          "description": "with --format sql, each instance as SQL statements",
          "type": "array",
          "items": { "type": "string" }
        }
      }
    }
  ]
}
"##;

/// JSON Schema for a refusal before any verb runs (version 1): a usage error
/// or an unreadable input, printed with `--json` in place of the verb's result.
pub const USAGE_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/rustborg/elinvar/docs/schema/usage-v1.json",
  "title": "Elinvar usage refusal, version 1",
  "description": "What `--json` prints, with exit status 3, when a verb cannot start: a flag, argument, or verb it does not take (`cli.usage`), or an input it cannot read (`cli.input`). Errors found in a model or schema that was read use the verb's own result instead.",
  "type": "object",
  "required": ["elinvar", "code", "error", "help"],
  "additionalProperties": false,
  "properties": {
    "elinvar": { "const": 1 },
    "code": { "enum": ["cli.usage", "cli.input"] },
    "error": { "type": "string", "description": "what was refused, naming the flag, argument, or path" },
    "help": { "type": "string", "description": "the help text of the verb, or of `elinvar` for an unknown verb" }
  }
}
"##;

/// All versioned JSON Schemas exposed by `elinvar explain schema:<name>`,
/// MCP `resources/list`, and `cargo x generate`.
pub const SCHEMAS: &[SchemaSpec] = &[
    SchemaSpec {
        name: "result",
        subject: "schema:result",
        file: "docs/schema/result-v1.json",
        uri: "elinvar://schema/result-v1.json",
        title: "Elinvar Result JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for check and run results.",
        text: elinvar_engine::RESULT_SCHEMA,
    },
    SchemaSpec {
        name: "results",
        subject: "schema:results",
        file: "docs/schema/results-v1.json",
        uri: "elinvar://schema/results-v1.json",
        title: "Elinvar Check and Run Output JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for every shape check and run print: one result, an array of results, a summary, or run --all.",
        text: RESULTS_SCHEMA,
    },
    SchemaSpec {
        name: "diff",
        subject: "schema:diff",
        file: "docs/schema/diff-v1.json",
        uri: "elinvar://schema/diff-v1.json",
        title: "Elinvar Diff JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for diff responses.",
        text: DIFF_SCHEMA,
    },
    SchemaSpec {
        name: "import",
        subject: "schema:import",
        file: "docs/schema/import-v1.json",
        uri: "elinvar://schema/import-v1.json",
        title: "Elinvar Import JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for SQL import responses.",
        text: IMPORT_SCHEMA,
    },
    SchemaSpec {
        name: "render",
        subject: "schema:render",
        file: "docs/schema/render-v1.json",
        uri: "elinvar://schema/render-v1.json",
        title: "Elinvar Render JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for render responses.",
        text: RENDER_SCHEMA,
    },
    SchemaSpec {
        name: "eval",
        subject: "schema:eval",
        file: "docs/schema/eval-v1.json",
        uri: "elinvar://schema/eval-v1.json",
        title: "Elinvar Eval JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for eval responses.",
        text: EVAL_SCHEMA,
    },
    SchemaSpec {
        name: "tests",
        subject: "schema:tests",
        file: "docs/schema/tests-v1.json",
        uri: "elinvar://schema/tests-v1.json",
        title: "Elinvar Tests JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for model-based test generation responses.",
        text: TESTS_SCHEMA,
    },
    SchemaSpec {
        name: "accepts",
        subject: "schema:accepts",
        file: "docs/schema/accepts-v1.json",
        uri: "elinvar://schema/accepts-v1.json",
        title: "Elinvar Accepts JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for trace and SQL script accepts responses.",
        text: ACCEPTS_SCHEMA,
    },
    SchemaSpec {
        name: "fuzz",
        subject: "schema:fuzz",
        file: "docs/schema/fuzz-v1.json",
        uri: "elinvar://schema/fuzz-v1.json",
        title: "Elinvar Fuzz JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for random SQL differential fuzzing responses.",
        text: FUZZ_SCHEMA,
    },
    SchemaSpec {
        name: "discover",
        subject: "schema:discover",
        file: "docs/schema/discover-v1.json",
        uri: "elinvar://schema/discover-v1.json",
        title: "Elinvar Discover JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for discovered and proved SQL schema invariants.",
        text: DISCOVER_SCHEMA,
    },
    SchemaSpec {
        name: "ci",
        subject: "schema:ci",
        file: "docs/schema/ci-v1.json",
        uri: "elinvar://schema/ci-v1.json",
        title: "Elinvar CI JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for repository CI manifest runner responses.",
        text: CI_SCHEMA,
    },
    SchemaSpec {
        name: "audit",
        subject: "schema:audit",
        file: "docs/schema/audit-v1.json",
        uri: "elinvar://schema/audit-v1.json",
        title: "Elinvar Audit JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for direct SQL dump audit responses.",
        text: AUDIT_SCHEMA,
    },
    SchemaSpec {
        name: "usage",
        subject: "schema:usage",
        file: "docs/schema/usage-v1.json",
        uri: "elinvar://schema/usage-v1.json",
        title: "Elinvar Usage Refusal JSON Schema (v1)",
        description: "JSON Schema (draft 2020-12) for a verb that cannot start: a usage error or an unreadable input.",
        text: USAGE_SCHEMA,
    },
];

/// Looks up a schema by its `elinvar explain` subject (for example `"schema:diff"`).
pub fn by_subject(subject: &str) -> Option<&'static SchemaSpec> {
    SCHEMAS.iter().find(|s| s.subject == subject)
}

/// Looks up a schema by its MCP resource URI (for example `"elinvar://schema/diff-v1.json"`).
pub fn by_uri(uri: &str) -> Option<&'static SchemaSpec> {
    SCHEMAS.iter().find(|s| s.uri == uri)
}
