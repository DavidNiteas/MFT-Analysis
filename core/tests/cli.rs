use mft_analysis_core::{
    mfta::{MftaWriter, SnapshotMeta},
    Node, MFT_ROOT_REC,
};
use serde_json::Value;
use std::{collections::HashMap, process::Command};

#[test]
fn cli_reads_and_compares_saved_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("测试 库.mfta");
    let mut writer = MftaWriter::create(&path).unwrap();
    let mut nodes = HashMap::from([
        (
            MFT_ROOT_REC,
            Node {
                parent: MFT_ROOT_REC,
                is_dir: true,
                ..Default::default()
            },
        ),
        (
            42,
            Node {
                name: "例.bin".into(),
                parent: MFT_ROOT_REC,
                seq: 1,
                ..Default::default()
            },
        ),
    ]);
    for size in [1024, 4096] {
        nodes.get_mut(&42).unwrap().self_size = size;
        let meta = SnapshotMeta {
            drive: "C".into(),
            captured_at_ms: size,
            total_size: size,
            record_count: 2,
            volume_serial: 1,
            bytes_per_cluster: 4096,
            note: String::new(),
        };
        writer.append_snapshot(&meta, &nodes).unwrap();
    }
    drop(writer);
    let run = |cmd: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mft-analysis-cli"))
            .arg(cmd)
            .arg(&path)
            .args(args)
            .output()
            .unwrap()
    };
    let read = |cmd, args: &[&str]| -> Value {
        let result = run(cmd, args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    };
    assert_eq!(
        read("snapshots", &[])["snapshots"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let snapshot = read("snapshot", &["1", "--limit", "1"]);
    assert_eq!(
        snapshot["analysis"]["top_files"][0]["allocated_bytes"],
        4096
    );
    assert_eq!(snapshot["analysis"]["children"][0]["record"], 42);
    assert_eq!(
        read("diff", &["0", "1"])["resized"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let failure = run("snapshot", &["9"]);
    assert!(!failure.status.success() && failure.stdout.is_empty());
    assert!(serde_json::from_slice::<Value>(&failure.stderr).unwrap()["error"].is_string());
}
