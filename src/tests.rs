use crate::{model::*, sync};
use std::fs;

#[test]
fn rejects_unsafe_windows_paths() {
    for s in [
        "../foo",
        "./file",
        "C:/out",
        "//host/f",
        "dir\\file",
        "a/aux.txt",
        "x../.",
        "NUL",
        "LPT5.doc",
        "COM²",
        "a:b",
        "A /x",
        "a.",
        "x//y",
        "/x",
        "x\n",
    ] {
        assert!(valid_path(s).is_err(), "{s}");
    }
    valid_path("资料/项目 a/abc.rs").unwrap();
}
#[test]
fn safe_frame_limits() {
    assert!(recv::<Message>(&mut &u32::MAX.to_le_bytes()[..]).is_err());
    assert!(recv::<Message>(&mut &b"\x05\0\0\0ab"[..]).is_err());
    assert!(sync::check_indices(&[0, 0], 2).is_err());
    assert!(sync::check_indices(&[1], 1).is_err());
    assert!(sync::check_indices(&[2, 1], 3).is_err());
    assert!(globs(&["../secret".into()]).is_err());
    assert!(
        !globs(&["out/*.exe".into()])
            .unwrap()
            .is_match("out/old/a.exe")
    );
}
#[test]
fn interrupted_or_corrupted_copy_keeps_last_good_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out");
    fs::write(&path, "old").unwrap();
    let f = Entry {
        path: "out".into(),
        size: 3,
        sha256: "0".repeat(64),
    };
    for data in ["ab", "bad"] {
        assert!(sync::receive(dir.path(), &f, &mut data.as_bytes()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    }
    assert!(sync::prepare(dir.path(), &[f], &[]).is_err());
    assert!(path.exists());
}
#[test]
fn case_collisions_and_secrets_are_rejected() {
    let entry = |name: &str| Entry {
        path: name.to_owned(),
        size: 1,
        sha256: "f".repeat(64),
    };
    assert!(validate_manifest(&[entry("ABC"), entry("abc")]).is_err());
    assert!(validate_manifest(&[entry("debug/.env.dev")]).is_err());
    assert!(validate_manifest(&[entry(".local/log")]).is_err());
}

#[test]
fn recover_only_verified_inputs_from_interrupted_sync() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pending = root.join("pending.json");
    fs::write(root.join("a"), b"abc").unwrap();
    fs::write(root.join("b"), b"bad").unwrap();
    let e = Entry {
        path: "a".to_owned(),
        size: 3,
        sha256: hash(&root.join("a")).unwrap(),
    };
    let mut b = e.clone();
    b.path = "b".into();
    write_json(&pending, &vec![e.clone(), b]).unwrap();
    assert_eq!(sync::recover(root, vec![], &pending).unwrap(), vec![e]);
}
#[test]
fn identical_artifacts_transfer_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let entry = |p: &str| Entry {
        path: p.into(),
        size: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
    };
    let entries = [entry("a"), entry("b")];
    let plan = sync::artifact_plan(root, &entries).unwrap();
    assert_eq!(plan.request, [0]);
    assert_eq!(plan.copies, [(0, 1)]);
    fs::write(root.join("b"), "abc").unwrap();
    let plan = sync::artifact_plan(root, &entries).unwrap();
    assert!(plan.request.is_empty());
    assert_eq!(plan.copies, [(1, 0)]);
}
