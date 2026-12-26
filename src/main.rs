// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the LLM8:KB
// SPDX-License-Identifier: Apache-2.0

mod db;

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db_path = std::env::var("KB_DB").unwrap_or_else(|_| "data/kb.sqlite".into());
    if let Some(parent) = Path::new(&db_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = db::open(&db_path);

    match args.first().map(|s| s.as_str()) {
        Some("load") => {
            let path = args
                .get(1)
                .cloned()
                .unwrap_or_else(|| "seeds/nodes.yaml".into());
            db::load_yaml(&conn, &path);
        }
        Some("query") => {
            let q = args.get(1).cloned().unwrap_or_default();
            db::query(&conn, &q, 10);
        }
        Some("decide") => {
            let tags: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|s| s.starts_with("--tag="))
                .map(|s| s.trim_start_matches("--tag=").to_string())
                .collect();
            db::decide(&conn, &tags);
        }
        Some("record") => {
            let node_id = args.get(1).cloned().unwrap_or_default();
            let verdict = args.get(2).cloned().unwrap_or_else(|| "pass".into());
            let note = args.get(3).cloned().unwrap_or_default();
            db::record_outcome(&conn, &node_id, &verdict, &note);
        }
        Some("pack") => {
            let tags: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|s| s.starts_with("--tag="))
                .map(|s| s.trim_start_matches("--tag=").to_string())
                .collect();
            let max_chars = args
                .iter()
                .skip(1)
                .find_map(|s| s.strip_prefix("--max="))
                .and_then(|v| v.parse().ok())
                .unwrap_or(4096usize);
            db::pack(&conn, &tags, max_chars);
        }
        Some("eval") => {
            let dir = args.get(1).cloned().unwrap_or_else(|| ".".into());
            let credits: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|s| s.starts_with("--credit="))
                .map(|s| s.trim_start_matches("--credit=").to_string())
                .collect();
            let cmd = args
                .iter()
                .skip(1)
                .find_map(|s| s.strip_prefix("--cmd="))
                .unwrap_or("cargo build --quiet");
            db::eval(&conn, &dir, &credits, cmd);
        }
        Some("stats") => db::stats(&conn),
        other => {
            eprintln!("usage:");
            eprintln!("  kb load <seeds.yaml>");
            eprintln!("  kb query <keywords>");
            eprintln!("  kb decide [--tag=...]...");
            eprintln!("  kb pack [--tag=...]... [--max=4096]");
            eprintln!("  kb record <node-id> <pass|fail> [note]");
            eprintln!("  kb eval <dir> [--credit=<node-id>]... [--cmd=<shell>]");
            eprintln!("  kb stats");
            let _ = other;
        }
    }
}
