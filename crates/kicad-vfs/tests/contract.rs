//! Backend contract suite: every test runs against BOTH `NativeFs` (real
//! `std::fs` on a tempdir — the semantic oracle) and `MemFs` (which shares
//! its `FsTree` core with the wasm-only OPFS backend, so these assertions
//! pin OPFS tree semantics too).

use kicad_vfs::{DirtyKind, FileKind, MemFs, NativeFs, Vfs, VfsErrorKind, VfsPath};

fn p(s: &str) -> VfsPath {
    VfsPath::new(s).unwrap()
}

/// Run `test` once per backend, with a fresh empty filesystem each time.
fn each_backend(test: impl Fn(&dyn Vfs, &str)) {
    let mem = MemFs::new();
    test(&mem, "mem");
    let tmp = tempfile::tempdir().expect("tempdir");
    let native = NativeFs::new(tmp.path()).expect("native root");
    test(&native, "native");
}

#[track_caller]
fn assert_kind(r: Result<impl std::fmt::Debug, kicad_vfs::VfsError>, kind: VfsErrorKind, ctx: &str) {
    match r {
        Err(e) => assert_eq!(e.kind(), kind, "[{ctx}] wrong error kind: {e}"),
        Ok(v) => panic!("[{ctx}] expected {kind:?}, got Ok({v:?})"),
    }
}

#[test]
fn write_read_roundtrip() {
    each_backend(|fs, ctx| {
        let f = p("/a.kicad_pcb");
        fs.write(&f, b"(kicad_pcb)").unwrap();
        assert_eq!(fs.read(&f).unwrap(), b"(kicad_pcb)", "[{ctx}]");
        assert_eq!(fs.read_to_string(&f).unwrap(), "(kicad_pcb)", "[{ctx}]");
        // Overwrite shrinks.
        fs.write(&f, b"x").unwrap();
        assert_eq!(fs.read(&f).unwrap(), b"x", "[{ctx}]");
        // Binary contents (non-UTF-8) round-trip; read_to_string rejects.
        fs.write(&f, &[0u8, 159, 146, 150]).unwrap();
        assert_eq!(fs.read(&f).unwrap(), vec![0u8, 159, 146, 150], "[{ctx}]");
        assert_kind(fs.read_to_string(&f), VfsErrorKind::InvalidUtf8, ctx);
    });
}

#[test]
fn read_missing_and_dirs() {
    each_backend(|fs, ctx| {
        assert_kind(fs.read(&p("/nope")), VfsErrorKind::NotFound, ctx);
        fs.create_dir_all(&p("/d")).unwrap();
        assert_kind(fs.read(&p("/d")), VfsErrorKind::IsADirectory, ctx);
        assert_kind(fs.write(&p("/d"), b"x"), VfsErrorKind::IsADirectory, ctx);
    });
}

#[test]
fn write_requires_parent() {
    each_backend(|fs, ctx| {
        // std::fs::write semantics: missing parent is an error.
        assert_kind(fs.write(&p("/no/such/file"), b"x"), VfsErrorKind::NotFound, ctx);
        // Parent is a file → NotADirectory.
        fs.write(&p("/f"), b"").unwrap();
        assert_kind(fs.write(&p("/f/child"), b"x"), VfsErrorKind::NotADirectory, ctx);
    });
}

#[test]
fn metadata_and_exists() {
    each_backend(|fs, ctx| {
        let root = VfsPath::root();
        assert!(fs.metadata(&root).unwrap().is_dir(), "[{ctx}]");
        fs.create_dir_all(&p("/d/e")).unwrap();
        fs.write(&p("/d/e/f.txt"), b"hello").unwrap();
        let md = fs.metadata(&p("/d/e/f.txt")).unwrap();
        assert_eq!(md.kind, FileKind::File, "[{ctx}]");
        assert_eq!(md.len, 5, "[{ctx}]");
        assert!(fs.metadata(&p("/d/e")).unwrap().is_dir(), "[{ctx}]");
        assert!(fs.exists(&p("/d/e/f.txt")), "[{ctx}]");
        assert!(fs.is_file(&p("/d/e/f.txt")), "[{ctx}]");
        assert!(fs.is_dir(&p("/d")), "[{ctx}]");
        assert!(!fs.exists(&p("/zzz")), "[{ctx}]");
        assert_kind(fs.metadata(&p("/zzz")), VfsErrorKind::NotFound, ctx);
    });
}

#[test]
fn mtime_monotonic_across_writes() {
    each_backend(|fs, ctx| {
        let f = p("/m.txt");
        fs.write(&f, b"1").unwrap();
        let t1 = fs.metadata(&f).unwrap().mtime_ms.expect("file mtime");
        // (native mtime granularity is >=1ms; both backends only promise
        // non-decreasing, MemFs promises strictly increasing)
        fs.write(&f, b"2").unwrap();
        let t2 = fs.metadata(&f).unwrap().mtime_ms.expect("file mtime");
        assert!(t2 >= t1, "[{ctx}] mtime went backwards: {t1} -> {t2}");
    });
}

#[test]
fn create_dir_all_idempotent_and_through_files() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/x/y/z")).unwrap();
        fs.create_dir_all(&p("/x/y/z")).unwrap(); // idempotent
        fs.create_dir_all(&VfsPath::root()).unwrap(); // root ok
        fs.write(&p("/x/file"), b"").unwrap();
        assert_kind(
            fs.create_dir_all(&p("/x/file/sub")),
            VfsErrorKind::NotADirectory,
            ctx,
        );
    });
}

#[test]
fn read_dir_sorted_children_only() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/d/sub")).unwrap();
        fs.write(&p("/d/b.txt"), b"").unwrap();
        fs.write(&p("/d/a.txt"), b"").unwrap();
        fs.write(&p("/d/sub/deep.txt"), b"").unwrap();
        let entries = fs.read_dir(&p("/d")).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt", "sub"], "[{ctx}] sorted, no grandchildren");
        let kinds: Vec<FileKind> = entries.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [FileKind::File, FileKind::File, FileKind::Dir], "[{ctx}]");
        assert_eq!(entries[0].path, p("/d/a.txt"), "[{ctx}] full paths");
        // Root listing.
        let root_names: Vec<String> =
            fs.read_dir(&VfsPath::root()).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(root_names, ["d"], "[{ctx}]");
        // Errors.
        assert_kind(fs.read_dir(&p("/nope")), VfsErrorKind::NotFound, ctx);
        assert_kind(fs.read_dir(&p("/d/a.txt")), VfsErrorKind::NotADirectory, ctx);
    });
}

#[test]
fn remove_file_semantics() {
    each_backend(|fs, ctx| {
        fs.write(&p("/f"), b"x").unwrap();
        fs.remove_file(&p("/f")).unwrap();
        assert!(!fs.exists(&p("/f")), "[{ctx}]");
        assert_kind(fs.remove_file(&p("/f")), VfsErrorKind::NotFound, ctx);
        fs.create_dir_all(&p("/d")).unwrap();
        assert_kind(fs.remove_file(&p("/d")), VfsErrorKind::IsADirectory, ctx);
    });
}

#[test]
fn remove_dir_semantics() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/d")).unwrap();
        fs.remove_dir(&p("/d")).unwrap();
        assert!(!fs.exists(&p("/d")), "[{ctx}]");
        fs.create_dir_all(&p("/d")).unwrap();
        fs.write(&p("/d/f"), b"").unwrap();
        assert_kind(fs.remove_dir(&p("/d")), VfsErrorKind::DirectoryNotEmpty, ctx);
        fs.write(&p("/file"), b"").unwrap();
        assert_kind(fs.remove_dir(&p("/file")), VfsErrorKind::NotADirectory, ctx);
        assert_kind(fs.remove_dir(&p("/nope")), VfsErrorKind::NotFound, ctx);
        assert_kind(fs.remove_dir(&VfsPath::root()), VfsErrorKind::Busy, ctx);
    });
}

#[test]
fn remove_dir_all_semantics() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/d/a/b")).unwrap();
        fs.write(&p("/d/f"), b"").unwrap();
        fs.write(&p("/d/a/b/g"), b"").unwrap();
        fs.remove_dir_all(&p("/d")).unwrap();
        assert!(!fs.exists(&p("/d")), "[{ctx}]");
        assert_kind(fs.remove_dir_all(&p("/d")), VfsErrorKind::NotFound, ctx);
        fs.write(&p("/file"), b"").unwrap();
        assert_kind(fs.remove_dir_all(&p("/file")), VfsErrorKind::NotADirectory, ctx);
        // remove_dir_all("/") empties but keeps the root.
        fs.create_dir_all(&p("/q")).unwrap();
        fs.remove_dir_all(&VfsPath::root()).unwrap();
        assert!(fs.read_dir(&VfsPath::root()).unwrap().is_empty(), "[{ctx}]");
    });
}

#[test]
fn rename_file_semantics() {
    each_backend(|fs, ctx| {
        fs.write(&p("/a"), b"A").unwrap();
        // Plain move.
        fs.rename(&p("/a"), &p("/b")).unwrap();
        assert!(!fs.exists(&p("/a")), "[{ctx}]");
        assert_eq!(fs.read(&p("/b")).unwrap(), b"A", "[{ctx}]");
        // Replace existing file silently (the atomic-save step).
        fs.write(&p("/c"), b"C").unwrap();
        fs.rename(&p("/b"), &p("/c")).unwrap();
        assert_eq!(fs.read(&p("/c")).unwrap(), b"A", "[{ctx}]");
        // Missing source.
        assert_kind(fs.rename(&p("/nope"), &p("/x")), VfsErrorKind::NotFound, ctx);
        // Missing target parent.
        assert_kind(fs.rename(&p("/c"), &p("/no/dir/x")), VfsErrorKind::NotFound, ctx);
        // File onto dir.
        fs.create_dir_all(&p("/d")).unwrap();
        assert_kind(fs.rename(&p("/c"), &p("/d")), VfsErrorKind::IsADirectory, ctx);
        // Rename to self: no-op success.
        fs.rename(&p("/c"), &p("/c")).unwrap();
        assert_eq!(fs.read(&p("/c")).unwrap(), b"A", "[{ctx}]");
    });
}

#[test]
fn rename_dir_semantics() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/src/sub")).unwrap();
        fs.write(&p("/src/f"), b"F").unwrap();
        fs.write(&p("/src/sub/g"), b"G").unwrap();
        // Move whole subtree.
        fs.rename(&p("/src"), &p("/dst")).unwrap();
        assert!(!fs.exists(&p("/src")), "[{ctx}]");
        assert_eq!(fs.read(&p("/dst/f")).unwrap(), b"F", "[{ctx}]");
        assert_eq!(fs.read(&p("/dst/sub/g")).unwrap(), b"G", "[{ctx}]");
        // Dir onto empty dir: replaces.
        fs.create_dir_all(&p("/empty")).unwrap();
        fs.rename(&p("/dst"), &p("/empty")).unwrap();
        assert_eq!(fs.read(&p("/empty/f")).unwrap(), b"F", "[{ctx}]");
        // Dir onto non-empty dir.
        fs.create_dir_all(&p("/other")).unwrap();
        fs.write(&p("/other/x"), b"").unwrap();
        assert_kind(fs.rename(&p("/empty"), &p("/other")), VfsErrorKind::DirectoryNotEmpty, ctx);
        // Dir onto file.
        fs.write(&p("/plain"), b"").unwrap();
        assert_kind(fs.rename(&p("/empty"), &p("/plain")), VfsErrorKind::NotADirectory, ctx);
        // Dir into its own subtree.
        assert_kind(fs.rename(&p("/empty"), &p("/empty/sub/inner")), VfsErrorKind::InvalidPath, ctx);
    });
}

#[test]
fn atomic_write_pattern() {
    each_backend(|fs, ctx| {
        fs.create_dir_all(&p("/proj")).unwrap();
        let board = p("/proj/x.kicad_pcb");
        // Fresh save.
        fs.atomic_write(&board, b"(kicad_pcb v1)").unwrap();
        assert_eq!(fs.read(&board).unwrap(), b"(kicad_pcb v1)", "[{ctx}]");
        // Overwrite save.
        fs.atomic_write(&board, b"(kicad_pcb v2)").unwrap();
        assert_eq!(fs.read(&board).unwrap(), b"(kicad_pcb v2)", "[{ctx}]");
        // No temp litter.
        let names: Vec<String> =
            fs.read_dir(&p("/proj")).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["x.kicad_pcb"], "[{ctx}] no temp files left behind");
        // Failure leaves the old contents intact and no litter
        // (target in a missing dir → the temp write itself fails).
        assert_kind(
            fs.atomic_write(&p("/proj/missing/y"), b"z"),
            VfsErrorKind::NotFound,
            ctx,
        );
        assert_eq!(fs.read(&board).unwrap(), b"(kicad_pcb v2)", "[{ctx}]");
    });
}

#[test]
fn flush_is_ok() {
    each_backend(|fs, ctx| {
        fs.write(&p("/f"), b"x").unwrap();
        fs.flush().unwrap_or_else(|e| panic!("[{ctx}] flush failed: {e}"));
    });
}

// ---------------------------------------------------------------------------
// MemFs-specific: dirty log + snapshot (the IndexedDB adapter contract)
// ---------------------------------------------------------------------------

#[test]
fn memfs_dirty_log_coalesces() {
    let fs = MemFs::new();
    // Seeding does not dirty.
    fs.import_dir(&p("/proj")).unwrap();
    fs.import(&p("/proj/a"), b"A".to_vec(), Some(1_000)).unwrap();
    assert!(!fs.is_dirty());

    fs.write(&p("/proj/a"), b"A2").unwrap();
    fs.write(&p("/proj/b"), b"B").unwrap();
    fs.create_dir_all(&p("/proj/lib")).unwrap();
    fs.remove_file(&p("/proj/b")).unwrap();
    let dirty = fs.take_dirty();
    let as_pairs: Vec<(&str, &DirtyKind)> =
        dirty.iter().map(|d| (d.path.as_str(), &d.kind)).collect();
    assert_eq!(
        as_pairs,
        vec![
            ("/proj/a", &DirtyKind::PutFile),
            ("/proj/b", &DirtyKind::Delete), // write+delete coalesced to final state
            ("/proj/lib", &DirtyKind::PutDir),
        ]
    );
    assert!(!fs.is_dirty(), "drained");

    // Rename journals delete(old) + put(new), recursively for dirs.
    fs.write(&p("/proj/lib/x"), b"X").unwrap();
    fs.take_dirty();
    fs.rename(&p("/proj/lib"), &p("/proj/lib2")).unwrap();
    let dirty = fs.take_dirty();
    let as_pairs: Vec<(&str, &DirtyKind)> =
        dirty.iter().map(|d| (d.path.as_str(), &d.kind)).collect();
    assert_eq!(
        as_pairs,
        vec![
            ("/proj/lib", &DirtyKind::Delete),
            ("/proj/lib/x", &DirtyKind::Delete),
            ("/proj/lib2", &DirtyKind::PutDir),
            ("/proj/lib2/x", &DirtyKind::PutFile),
        ]
    );
}

#[test]
fn memfs_snapshot_roundtrip() {
    let src = MemFs::new();
    src.import_dir(&p("/proj")).unwrap();
    src.import(&p("/proj/a"), b"A".to_vec(), Some(123_456)).unwrap();
    src.import(&p("/proj/b"), b"B".to_vec(), None).unwrap();

    // export → import into a fresh fs (what the IDB adapter does at mount).
    let dst = MemFs::new();
    for e in src.export() {
        match e.data {
            Some(data) => dst.import(&e.path, data, e.mtime_ms).unwrap(),
            None => dst.import_dir(&e.path).unwrap(),
        }
    }
    assert_eq!(dst.read(&p("/proj/a")).unwrap(), b"A");
    assert_eq!(dst.metadata(&p("/proj/a")).unwrap().mtime_ms, Some(123_456));
    assert_eq!(dst.read(&p("/proj/b")).unwrap(), b"B");
    assert!(!dst.is_dirty(), "snapshot load must not dirty");

    // Imported wall-clock mtimes don't break write monotonicity.
    dst.write(&p("/proj/a"), b"A2").unwrap();
    assert!(dst.metadata(&p("/proj/a")).unwrap().mtime_ms.unwrap() > 123_456);
}

#[test]
fn handle_is_object_safe_and_shareable() {
    use kicad_vfs::VfsHandle;
    let h: VfsHandle = std::sync::Arc::new(MemFs::new());
    h.write(&p("/x"), b"1").unwrap();
    let h2 = h.clone();
    std::thread::spawn(move || {
        h2.write(&p("/y"), b"2").unwrap();
    })
    .join()
    .unwrap();
    assert!(h.exists(&p("/x")) && h.exists(&p("/y")));
}
