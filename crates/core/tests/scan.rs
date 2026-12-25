use std::fs;
use std::path::Path;
use std::process::Command;

use auceps_core::scan::{Progress, scan};
use auceps_core::tree::Tree;

fn write(path: &Path, megabytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Varied bytes, so the file system can't store them as a hole.
    let data: Vec<u8> = (0..megabytes << 20)
        .map(|i| ((i * 31) >> 3) as u8 | 1)
        .collect();
    fs::write(path, data).unwrap();
}

fn clone(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    assert!(
        Command::new("/bin/cp")
            .arg("-c")
            .args([from, to])
            .status()
            .unwrap()
            .success()
    );
}

fn scanned(root: &Path) -> Tree {
    scan(root.to_str().unwrap(), &Progress::default())
        .unwrap()
        .unwrap()
        .0
}

fn at(tree: &Tree, root: &Path, rel: &str) -> u32 {
    tree.find(root.join(rel).to_str().unwrap()).unwrap()
}

const MB: u64 = 1 << 20;

#[test]
fn totals_match_du() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root.join("a/big.bin"), 5);
    fs::write(root.join("a/small.txt"), "hello").unwrap();
    fs::create_dir_all(root.join("b/c")).unwrap();
    for i in 0..300 {
        fs::write(root.join(format!("b/c/{i}")), vec![7u8; 5000]).unwrap();
    }
    fs::hard_link(root.join("a/big.bin"), root.join("b/linked.bin")).unwrap();
    let tree = scanned(&root);
    let du = Command::new("/usr/bin/du")
        .arg("-sk")
        .arg(&root)
        .output()
        .unwrap();
    let kb: u64 = String::from_utf8(du.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(tree.node(0).alloc, kb * 1024);
    assert_eq!(tree.node(0).files, 303);
}

#[test]
fn clones_free_space_only_when_all_copies_go() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root.join("store/lib.bin"), 4);
    clone(&root.join("store/lib.bin"), &root.join("one/lib.bin"));
    clone(&root.join("store/lib.bin"), &root.join("two/lib.bin"));
    write(&root.join("one/own.bin"), 2);
    let mut tree = scanned(&root);
    let (store, one, two) = (
        at(&tree, &root, "store"),
        at(&tree, &root, "one"),
        at(&tree, &root, "two"),
    );
    assert_eq!(tree.freed(&[one]).listed, 6 * MB);
    assert_eq!(tree.freed(&[one]).frees, 2 * MB);
    assert_eq!(tree.freed(&[one, two]).frees, 2 * MB);
    assert_eq!(tree.freed(&[one, two, store]).frees, 6 * MB);
    assert_eq!(tree.unique_bytes(), 6 * MB);
    // Once the other copies are gone, the last one frees its blocks.
    tree.remove(store);
    tree.remove(two);
    assert_eq!(tree.freed(&[one]).frees, 6 * MB);
    assert_eq!(tree.node(0).alloc, 6 * MB);
    assert!(tree.find(root.join("two").to_str().unwrap()).is_none());
}

#[test]
fn hard_links_free_space_only_together() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root.join("a/x.bin"), 3);
    fs::create_dir(root.join("b")).unwrap();
    fs::hard_link(root.join("a/x.bin"), root.join("b/x.bin")).unwrap();
    let tree = scanned(&root);
    let (a, b) = (at(&tree, &root, "a"), at(&tree, &root, "b"));
    assert_eq!(tree.freed(&[a]).frees, 0);
    assert_eq!(tree.freed(&[a, b]).frees, 3 * MB);
}

#[test]
fn a_nested_selection_counts_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root.join("a/b/x.bin"), 3);
    let tree = scanned(&root);
    let nodes = [
        at(&tree, &root, "a/b/x.bin"),
        at(&tree, &root, "a"),
        at(&tree, &root, "a/b"),
    ];
    assert_eq!(tree.freed(&nodes).listed, 3 * MB);
}

#[test]
fn symlinks_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&outside.path().join("x.bin"), 3);
    std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
    assert!(scanned(&root).node(0).alloc < MB);
}

#[test]
fn a_saved_scan_loads_unchanged_and_garbage_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root.join("a/x.bin"), 2);
    clone(&root.join("a/x.bin"), &root.join("b/x.bin"));
    let tree = scanned(&root);
    let mut bytes = Vec::new();
    tree.write_to(&mut bytes).unwrap();
    let loaded = Tree::read_from(&mut bytes.as_slice()).unwrap();
    let b = at(&loaded, &root, "b");
    assert_eq!(loaded.path(b), root.join("b").to_str().unwrap());
    assert_eq!(loaded.freed(&[b]), tree.freed(&[b]));
    assert!(Tree::read_from(&mut &bytes[..bytes.len() / 2]).is_err());
    assert!(Tree::read_from(&mut b"nonsense!".as_slice()).is_err());
}
