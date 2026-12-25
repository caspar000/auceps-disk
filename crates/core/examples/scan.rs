//! `cargo run --release --example scan -- <folder>` prints totals and the largest folders.
use auceps_core::scan::{Progress, scan};

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| auceps_core::tree::DATA_VOLUME.into());
    let start = std::time::Instant::now();
    let (tree, errors) = scan(&root, &Progress::default()).unwrap().unwrap();
    let gb = |b: u64| b as f64 / 1e9;
    println!(
        "{:.1}s, {} files, {} nodes, {} unreadable",
        start.elapsed().as_secs_f32(),
        tree.node(0).files,
        tree.nodes.len(),
        errors.len()
    );
    println!(
        "listed {:.2} GB, unique {:.2} GB",
        gb(tree.node(0).alloc),
        gb(tree.unique_bytes())
    );
    for c in tree.children(0).take(12) {
        println!(
            "{:8.2} GB  frees {:8.2}  {}",
            gb(tree.node(c).alloc),
            gb(tree.freed(&[c]).frees),
            tree.path(c)
        );
    }
}
