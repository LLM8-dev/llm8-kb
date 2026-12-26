// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the LLM8:KB
// SPDX-License-Identifier: Apache-2.0

//! SQLite knowledge graph: nodes, edges, outcomes + FTS5.

use rusqlite::{params, Connection};
use std::collections::HashMap;

const SCHEMA: &str = r#"
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS nodes (
  id TEXT PRIMARY KEY,
  type TEXT NOT NULL CHECK (type IN ('decision','option','pitfall','artifact','criterion')),
  title TEXT NOT NULL,
  body TEXT NOT NULL DEFAULT '',
  confidence REAL NOT NULL DEFAULT 0.5,
  valid_for TEXT NOT NULL DEFAULT '',
  source TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS edges (
  from_id TEXT NOT NULL,
  to_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  weight REAL NOT NULL DEFAULT 1.0,
  PRIMARY KEY (from_id, to_id, kind)
);
CREATE TABLE IF NOT EXISTS outcomes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  node_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  verdict TEXT NOT NULL CHECK (verdict IN ('pass','fail')),
  note TEXT NOT NULL DEFAULT '',
  ts TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS tags (
  node_id TEXT NOT NULL,
  tag TEXT NOT NULL,
  PRIMARY KEY (node_id, tag)
);
CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
  title, body, content='nodes', content_rowid='rowid'
);
CREATE TRIGGER IF NOT EXISTS nodes_ai AFTER INSERT ON nodes BEGIN
  INSERT INTO nodes_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS nodes_ad AFTER DELETE ON nodes BEGIN
  INSERT INTO nodes_fts(nodes_fts, rowid, title, body) VALUES ('delete', old.rowid, old.title, old.body);
END;
CREATE TRIGGER IF NOT EXISTS nodes_au AFTER UPDATE ON nodes BEGIN
  INSERT INTO nodes_fts(nodes_fts, rowid, title, body) VALUES ('delete', old.rowid, old.title, old.body);
  INSERT INTO nodes_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;
"#;

pub fn open(path: &str) -> Connection {
    let conn = Connection::open(path).expect("open db");
    conn.execute_batch(SCHEMA).expect("schema");
    conn
}

#[derive(serde::Deserialize)]
struct NodeSeed {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    confidence: Option<f64>,
    #[serde(default)]
    valid_for: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    /// edges: list of {to, kind, weight?}
    #[serde(default)]
    edges: Vec<EdgeSeed>,
}

#[derive(serde::Deserialize)]
struct EdgeSeed {
    to: String,
    kind: String,
    #[serde(default)]
    weight: Option<f64>,
}

pub fn load_yaml(conn: &Connection, path: &str) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let seeds: Vec<NodeSeed> = serde_yaml::from_str(&text).unwrap_or_else(|e| {
        panic!("parse {path}: {e}");
    });
    let tx = conn.unchecked_transaction().expect("tx");
    let mut n = 0;
    for s in &seeds {
        tx.execute(
            "INSERT INTO nodes (id, type, title, body, confidence, valid_for, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               title=excluded.title, body=excluded.body,
               confidence=excluded.confidence, valid_for=excluded.valid_for,
               source=excluded.source",
            params![
                s.id,
                s.kind,
                s.title,
                s.body,
                s.confidence.unwrap_or(0.5),
                s.valid_for.clone().unwrap_or_default(),
                s.source.clone().unwrap_or_default()
            ],
        )
        .expect("insert node");
        for tag in &s.tags {
            tx.execute(
                "INSERT OR IGNORE INTO tags (node_id, tag) VALUES (?1, ?2)",
                params![s.id, tag],
            )
            .expect("insert tag");
        }
        for e in &s.edges {
            tx.execute(
                "INSERT OR REPLACE INTO edges (from_id, to_id, kind, weight)
                 VALUES (?1, ?2, ?3, ?4)",
                params![s.id, e.to, e.kind, e.weight.unwrap_or(1.0)],
            )
            .expect("insert edge");
        }
        n += 1;
    }
    tx.commit().expect("commit");
    println!("loaded {n} nodes from {path}");
}

pub fn query(conn: &Connection, q: &str, limit: i64) {
    // FTS5 tokenizes on the exact text, so a bare "borrowing" won't match a
    // document containing "borrow". Build a forgiving query: prefix-match each
    // whitespace-separated term, OR them together.
    let terms: Vec<String> = q
        .split_whitespace()
        .filter(|t| !t.is_empty())
        // FTS5 prefix syntax: bare term followed by `*`. Strip punctuation and
        // quote only if the term contains characters FTS5 would treat as syntax.
        .map(|t| {
            let cleaned: String = t
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if cleaned.is_empty() {
                String::new()
            } else {
                format!("{cleaned}*")
            }
        })
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        println!("empty query");
        return;
    }
    let fts_query = terms.join(" OR ");

    let mut stmt = conn
        .prepare(
            "SELECT n.id, n.type, n.title, n.body, n.confidence
             FROM nodes_fts f JOIN nodes n ON n.rowid = f.rowid
             WHERE nodes_fts MATCH ?1
             ORDER BY rank LIMIT ?2",
        )
        .expect("prepare");
    let rows = stmt
        .query_map(params![fts_query, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
            ))
        })
        .expect("query");
    let mut found = 0;
    for row in rows.flatten() {
        println!("--- {} [{}] (conf {:.2})\n{}\n", row.0, row.1, row.4, row.3);
        found += 1;
    }
    if found == 0 {
        println!("no matches for {q:?}");
    }
}

/// Decide: for each requested tag, find decision nodes, list their options
/// (edges kind=has_option) ordered by confidence * edge weight.
pub fn decide(conn: &Connection, tags: &[String]) {
    let mut decisions: HashMap<String, (String, f64)> = HashMap::new();
    for tag in tags {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT n.id, n.title, n.confidence
                 FROM nodes n JOIN tags t ON t.node_id = n.id
                 WHERE t.tag = ?1 AND n.type = 'decision'",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![tag], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })
            .expect("query");
        for row in rows.flatten() {
            decisions.entry(row.0).or_insert((row.1, row.2));
        }
    }
    if decisions.is_empty() {
        println!("no decision nodes for tags: {tags:?}");
        return;
    }
    let mut ids: Vec<&String> = decisions.keys().collect();
    ids.sort();
    for id in ids {
        let (title, conf) = &decisions[id];
        println!("\n== {id}: {title} (conf {conf:.2})");
        // options via has_option edges
        let mut stmt = conn
            .prepare(
                "SELECT o.id, o.title, o.confidence, e.weight
                 FROM edges e JOIN nodes o ON o.id = e.to_id
                 WHERE e.from_id = ?1 AND e.kind = 'has_option'
                 ORDER BY o.confidence * e.weight DESC",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                ))
            })
            .expect("query");
        for row in rows.flatten() {
            println!("   [{}] {} (score {:.2})", row.0, row.1, row.2 * row.3);
        }
        // pitfalls guarding this decision
        let mut stmt = conn
            .prepare(
                "SELECT p.id, p.title FROM edges e JOIN nodes p ON p.id = e.from_id
                 WHERE e.to_id = ?1 AND e.kind = 'guards' LIMIT 5",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .expect("query");
        for row in rows.flatten() {
            println!("   ! pitfall {}: {}", row.0, row.1);
        }
    }
}

pub fn record_outcome(conn: &Connection, node_id: &str, verdict: &str, note: &str) {
    let run_id = format!(
        "run-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    conn.execute(
        "INSERT INTO outcomes (node_id, run_id, verdict, note) VALUES (?1, ?2, ?3, ?4)",
        params![node_id, run_id, verdict, note],
    )
    .expect("record");
    // Bayesian-ish update: pass -> conf += 0.05*(1-conf), fail -> conf *= 0.9
    let mut conf: f64 = conn
        .query_row(
            "SELECT confidence FROM nodes WHERE id = ?1",
            params![node_id],
            |r| r.get(0),
        )
        .unwrap_or(0.5);
    conf = if verdict == "pass" {
        conf + 0.05 * (1.0 - conf)
    } else {
        conf * 0.9
    };
    conn.execute(
        "UPDATE nodes SET confidence = ?1 WHERE id = ?2",
        params![conf, node_id],
    )
    .expect("update conf");
    println!("recorded {verdict} for {node_id} (conf now {conf:.3})");
}

pub fn stats(conn: &Connection) {
    let counts: Vec<(String, i64)> = conn
        .prepare("SELECT type, COUNT(*) FROM nodes GROUP BY type")
        .and_then(|mut s| {
            s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    for (t, c) in counts {
        println!("{t}: {c}");
    }
    let edges: i64 = conn
        .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get(0))
        .unwrap_or(0);
    let outcomes: i64 = conn
        .query_row("SELECT COUNT(*) FROM outcomes", [], |r| r.get(0))
        .unwrap_or(0);
    println!("edges: {edges}, outcomes: {outcomes}");
}

/// Render a compact Markdown prompt pack for the given tags.
///
/// Pack contents, in order (highest signal first):
///   1. Resolved decisions: the recommended option (top-ranked) + a one-line
///      rule from its body.
///   2. Active pitfalls guarding those decisions (the mistakes to avoid).
///   3. Any `artifact` nodes reachable from the decisions (concrete files).
///
/// Kept deliberately terse: this text is meant to be pasted into a small
/// model's system prompt, so it must stay under a few KB.
pub fn pack(conn: &Connection, tags: &[String], max_chars: usize) {
    let mut out = String::new();
    out.push_str("# Rust knowledge pack\n\n");

    // 1. decisions + recommended option
    let mut decisions: HashMap<String, String> = HashMap::new();
    for tag in tags {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT n.id, n.title
                 FROM nodes n JOIN tags t ON t.node_id = n.id
                 WHERE t.tag = ?1 AND n.type = 'decision'",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![tag], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .expect("query");
        for row in rows.flatten() {
            decisions.entry(row.0).or_insert(row.1);
        }
    }

    if decisions.is_empty() {
        println!("no decisions for tags: {tags:?}");
        return;
    }

    let mut ids: Vec<&String> = decisions.keys().collect();
    ids.sort();

    let mut any_decision = false;
    let mut pitfalls: Vec<(String, String)> = Vec::new();
    let mut artifacts: Vec<(String, String, String)> = Vec::new();

    for id in &ids {
        let title = &decisions[*id];
        // Recommended option = highest confidence*weight. A decision may have
        // no options (it may only carry a rule and pitfall guards).
        let best = conn
            .prepare(
                "SELECT o.id, o.title, o.body
                 FROM edges e JOIN nodes o ON o.id = e.to_id
                 WHERE e.from_id = ?1 AND e.kind = 'has_option'
                 ORDER BY o.confidence * e.weight DESC LIMIT 1",
            )
            .and_then(|mut s| {
                s.query_row(params![id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
            })
            .ok();

        any_decision = true;
        if let Some((opt_id, opt_title, opt_body)) = best {
            out.push_str(&format!("## {title}\n- Choose: **{opt_title}**\n"));
            let rule = first_sentence(&opt_body);
            if !rule.is_empty() {
                out.push_str(&format!("- Why: {rule}\n"));
            }
            out.push_str(&format!("- id: `{opt_id}`\n"));
        } else {
            // No options: emit the decision's own body as the rule.
            let body: String = conn
                .query_row("SELECT body FROM nodes WHERE id = ?1", params![id], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            out.push_str(&format!("## {title}\n"));
            let rule = first_sentence(&body);
            if !rule.is_empty() {
                out.push_str(&format!("- Rule: {rule}\n"));
            }
            out.push_str(&format!("- id: `{id}`\n"));
        }
        out.push('\n');

        // 2. pitfalls guarding this decision: decision -> has_option -> option
        //    -> guards -> pitfall.
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT p.id, p.title
                 FROM edges opt JOIN edges g ON g.from_id = opt.to_id
                 JOIN nodes p ON p.id = g.to_id
                 WHERE opt.from_id = ?1 AND opt.kind = 'has_option'
                   AND g.kind = 'guards'",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .expect("query");
        for row in rows.flatten() {
            pitfalls.push(row);
        }

        // 3. artifacts required by this decision
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.title, a.body FROM edges e JOIN nodes a ON a.id = e.to_id
                 WHERE e.from_id = ?1 AND e.kind IN ('requires','produces')",
            )
            .expect("prepare");
        let rows = stmt
            .query_map(params![id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .expect("query");
        for row in rows.flatten() {
            artifacts.push(row);
        }
    }

    if !pitfalls.is_empty() {
        pitfalls.sort();
        pitfalls.dedup();
        out.push_str("## Avoid\n");
        for (id, title) in pitfalls.iter().take(10) {
            out.push_str(&format!("- {title} (`{id}`)\n"));
        }
        out.push('\n');
    }

    if !artifacts.is_empty() {
        artifacts.sort();
        artifacts.dedup();
        out.push_str("## Artifacts\n");
        for (id, title, body) in artifacts.iter().take(5) {
            out.push_str(&format!("- {title} (`{id}`)\n"));
            let rule = first_sentence(body);
            if !rule.is_empty() {
                out.push_str(&format!("  {rule}\n"));
            }
        }
        out.push('\n');
    }

    if !any_decision {
        println!("no resolvable decisions for tags: {tags:?}");
        return;
    }

    // Hard cap so the pack always fits a system prompt.
    let mut text = out;
    if text.len() > max_chars {
        text.truncate(max_chars);
        if let Some(cut) = text.rfind('\n') {
            text.truncate(cut + 1);
        }
        text.push_str("…(truncated)\n");
    }
    print!("{text}");
}

/// First sentence of a body, for a one-line "why".
fn first_sentence(body: &str) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.find(". ") {
        Some(i) => flat[..=i].trim().to_string(),
        None => {
            if flat.len() > 160 {
                format!("{}…", &flat[..160])
            } else {
                flat
            }
        }
    }
}

/// Run a build/check command in `dir` and record the outcome against every
/// credited node. This closes the loop: real compile results become evidence.
///
/// Usage:
///   kb eval <dir> --credit=<node-id>... [--cmd="cargo build --quiet"]
///
/// Verdict is `pass` on exit code 0, else `fail`. The command's stderr tail is
/// stored as the note so a reviewer can see what went wrong.
pub fn eval(conn: &Connection, dir: &str, credits: &[String], cmd: &str) {
    if credits.is_empty() {
        eprintln!("eval: no --credit=<node-id> given; nothing to record");
        return;
    }
    let started = std::time::Instant::now();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(dir)
        .output();

    let (verdict, note) = match output {
        Ok(o) => {
            let ok = o.status.success();
            let mut note = String::new();
            if !ok {
                // last few lines of stderr are the useful part
                let stderr = String::from_utf8_lossy(&o.stderr);
                let lines: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
                let tail = lines.len().saturating_sub(3);
                note = lines[tail..].join(" | ");
                if note.len() > 500 {
                    note.truncate(500);
                }
            }
            (if ok { "pass" } else { "fail" }, note)
        }
        Err(e) => ("fail", format!("spawn failed: {e}")),
    };

    let elapsed = started.elapsed().as_secs_f64();
    println!("eval: {cmd} in {dir} -> {verdict} ({elapsed:.2}s)");
    for id in credits {
        // record_outcome updates confidence and prints one line per node
        record_outcome(conn, id, verdict, &note);
    }
}
