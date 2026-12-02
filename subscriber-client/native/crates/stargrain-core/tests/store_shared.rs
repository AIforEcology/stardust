//! Two processes on one state file (desktop app + CLI, iOS app + share extension), simulated with
//! two FileStores on the same path: neither may lose the other's writes or read stale values.

use serde_json::json;
use stargrain_core::store::{FileStore, KeyValueStore};

fn path(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("stargrain-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("state.json")
}

#[test]
fn a_write_by_one_process_is_seen_by_the_other() {
    let p = path("seen");
    let app = FileStore::open(&p).unwrap();
    let extension = FileStore::open(&p).unwrap();
    app.set("latest", json!({"code": "B2-S"})).unwrap();
    extension.set("latest", json!({"code": "CX-XS"})).unwrap();
    assert_eq!(app.get("latest"), Some(json!({"code": "CX-XS"})));
}

#[test]
fn writes_to_different_keys_are_both_kept() {
    let p = path("keep");
    let a = FileStore::open(&p).unwrap();
    let b = FileStore::open(&p).unwrap();
    a.set("auth", json!("key-1")).unwrap();
    b.set("outbox", json!([1, 2])).unwrap();
    a.set("latest", json!("x")).unwrap();
    let fresh = FileStore::open(&p).unwrap();
    assert_eq!(fresh.get("auth"), Some(json!("key-1")));
    assert_eq!(fresh.get("outbox"), Some(json!([1, 2])));
    assert_eq!(fresh.get("latest"), Some(json!("x")));
    assert!(!p.with_extension("json.lock").exists(), "lock released");
}

#[test]
fn concurrent_writers_lose_nothing() {
    let p = path("race");
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let p = p.clone();
            std::thread::spawn(move || {
                let s = FileStore::open(&p).unwrap();
                for i in 0..25 {
                    s.set(&format!("t{t}-{i}"), json!(i)).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let s = FileStore::open(&p).unwrap();
    for t in 0..4 {
        for i in 0..25 {
            assert_eq!(s.get(&format!("t{t}-{i}")), Some(json!(i)), "t{t}-{i}");
        }
    }
}

#[test]
fn a_stale_lock_from_a_crashed_process_is_taken_over() {
    let p = path("stale");
    let lock = p.with_extension("json.lock");
    std::fs::write(&lock, "").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let s = FileStore::open(&p).unwrap();
    s.set("k", json!(1)).unwrap();
    assert_eq!(s.get("k"), Some(json!(1)));
}
