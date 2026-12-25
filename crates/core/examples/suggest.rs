//! `cargo run --release --example suggest -- [folder]` prints what the rules find. Changes nothing.
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use auceps_core::{apps::Apps, protect::Protection, rules, scan, tree, usage::Usage};

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| tree::DATA_VOLUME.into());
    let home = std::env::var("HOME").unwrap();
    let (tree, _) = scan::scan(&root, &scan::Progress::default())
        .unwrap()
        .unwrap();
    let t = Instant::now();
    let usage = Usage::collect(&home);
    println!("usage {:.1}s", t.elapsed().as_secs_f32());
    let t = Instant::now();
    let apps = Apps::collect(&tree);
    println!("apps {:.1}s", t.elapsed().as_secs_f32());
    let t = Instant::now();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    let protection = Protection::new(&home, "/nowhere");
    let cx = rules::Context {
        home: &home,
        now,
        protection: &protection,
        usage: &usage,
        apps: &apps,
    };
    let all = rules::analyze(&tree, &cx);
    println!(
        "rules {:.1}s, {} items",
        t.elapsed().as_secs_f32(),
        all.len()
    );
    for g in rules::GROUPS {
        let mut items: Vec<_> = all
            .iter()
            .filter(|c| c.group == g.id && c.suggested)
            .collect();
        items.sort_by_key(|c| std::cmp::Reverse(tree.node(c.node).alloc));
        let freed = tree.freed(&items.iter().map(|c| c.node).collect::<Vec<_>>());
        println!(
            "\n## {} ({} items, listed {:.2} GB, frees {:.2} GB)",
            g.title,
            items.len(),
            freed.listed as f64 / 1e9,
            freed.frees as f64 / 1e9
        );
        for c in items.iter().take(9) {
            println!(
                "  {:3} {:7.2} GB  {}  [{}]",
                c.score,
                tree.node(c.node).alloc as f64 / 1e9,
                c.path,
                c.evidence
                    .iter()
                    .map(|e| format!("{} {:+}", e.text, e.points))
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
    }
    println!("\n## Not suggested, largest");
    let mut rest: Vec<_> = all.iter().filter(|c| !c.suggested).collect();
    rest.sort_by_key(|c| std::cmp::Reverse(tree.node(c.node).alloc));
    for c in rest.iter().take(14) {
        println!(
            "  {:3} {:7.2} GB  {}  {:?}",
            c.score,
            tree.node(c.node).alloc as f64 / 1e9,
            c.path,
            c.in_use
        );
    }
}
