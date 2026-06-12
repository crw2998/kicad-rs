//! Property tests for VfsPath normalization (the rules every backend keys on).

use proptest::prelude::*;
use kicad_vfs::VfsPath;

/// Raw path material: segments that exercise `.`/`..`/empties/unicode.
fn raw_segment() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        Just(".".to_string()),
        Just("..".to_string()),
        "[a-zA-Z0-9._ -]{1,8}",
        Just("πcb".to_string()),
        Just("...".to_string()),
        Just(".hidden".to_string()),
    ]
}

fn raw_abs_path() -> impl Strategy<Value = String> {
    (proptest::collection::vec(raw_segment(), 0..8), any::<bool>()).prop_map(|(segs, trail)| {
        let mut s = String::from("/");
        s.push_str(&segs.join("/"));
        if trail {
            s.push('/');
        }
        s
    })
}

/// Oracle: straightforward stack-based normalization, independent impl.
fn oracle_normalize(s: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    }
}

proptest! {
    /// Canonical form: starts with '/', no "", "." or ".." segments,
    /// no trailing slash except root.
    #[test]
    fn normalized_is_canonical(raw in raw_abs_path()) {
        let p = VfsPath::new(&raw).unwrap();
        let s = p.as_str();
        prop_assert!(s.starts_with('/'));
        if s != "/" {
            prop_assert!(!s.ends_with('/'), "trailing slash: {s:?}");
            for seg in s[1..].split('/') {
                prop_assert!(!seg.is_empty(), "empty segment in {s:?}");
                prop_assert_ne!(seg, ".");
                prop_assert_ne!(seg, "..");
            }
        }
    }

    /// Idempotence: re-parsing the canonical form is the identity.
    #[test]
    fn normalization_idempotent(raw in raw_abs_path()) {
        let once = VfsPath::new(&raw).unwrap();
        let twice = VfsPath::new(once.as_str()).unwrap();
        prop_assert_eq!(once.as_str(), twice.as_str());
    }

    /// Agreement with the independent oracle.
    #[test]
    fn matches_oracle(raw in raw_abs_path()) {
        let p = VfsPath::new(&raw).unwrap();
        let expected = oracle_normalize(&raw);
        prop_assert_eq!(p.as_str(), expected.as_str());
    }

    /// `..` can never escape the root: joining arbitrary relative material
    /// onto a base stays canonical and absolute.
    #[test]
    fn join_never_escapes(
        base in raw_abs_path(),
        rel_segs in proptest::collection::vec(raw_segment(), 0..8),
    ) {
        let base = VfsPath::new(&base).unwrap();
        let rel = rel_segs.join("/");
        let joined = base.join(&rel).unwrap();
        prop_assert!(joined.as_str().starts_with('/'));
        // And the result equals the oracle: absolute `rel` replaces the
        // base (Path::join rule), otherwise resolve against it.
        let combined = if rel.starts_with('/') {
            rel.clone()
        } else {
            format!("{}/{}", base.as_str(), rel)
        };
        let expected = oracle_normalize(&combined);
        prop_assert_eq!(joined.as_str(), expected.as_str());
    }

    /// parent/file_name round-trip: any non-root canonical path equals
    /// parent.join(file_name).
    #[test]
    fn parent_join_file_name_roundtrip(raw in raw_abs_path()) {
        let p = VfsPath::new(&raw).unwrap();
        if !p.is_root() {
            let parent = p.parent().unwrap();
            let name = p.file_name().unwrap();
            // file_name of a canonical path never normalizes further
            // (it cannot be "", "." or ".."), so join is exact.
            let rebuilt = parent.join(name).unwrap();
            prop_assert_eq!(rebuilt.as_str(), p.as_str());
        }
    }

    /// components() reconstructs the canonical string.
    #[test]
    fn components_rebuild(raw in raw_abs_path()) {
        let p = VfsPath::new(&raw).unwrap();
        let rebuilt = if p.components().next().is_none() {
            "/".to_string()
        } else {
            p.components().fold(String::new(), |mut acc, seg| {
                acc.push('/');
                acc.push_str(seg);
                acc
            })
        };
        prop_assert_eq!(rebuilt.as_str(), p.as_str());
    }
}
