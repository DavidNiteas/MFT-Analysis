//! 快照演化分析：对比两个 MFT 快照，产出新增 / 删除 / 移动重命名 /
//! 重建 / 大小变化五类变更，以及目录级空间占用增量与目录占用时间线。
//!
//! 文件身份匹配策略：
//! 1. 主匹配键 =（MFT 记录号, USN 序列号）。序列号在记录删除后被复用时会
//!    递增，因此键相同即为"同一个文件"，不会把记录复用误判为未变化。
//! 2. 键相同但完整路径不同 → 移动/重命名。
//! 3. 键相同且路径相同但占用大小不同 → 大小变化（内容增删）。
//! 4. 未按键匹配上的记录，按完整路径配对 → 重建（旧的删了，原位新建）。
//! 5. 剩余未配对的 → 纯新增 / 纯删除。

use crate::mfta::{SnapshotMeta, load_snapshot};
use crate::{Node, MFT_ROOT_REC};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

/// 每类变更/目录增量返回的条数上限（按大小降序截取）
const MAX_ROWS: usize = 20_000;

fn drive_char(meta: &SnapshotMeta) -> char {
    meta.drive.chars().next().unwrap_or('?')
}

/// 生成每个记录的完整路径（含盘符前缀，如 C:\Windows\System32）。
/// 孤儿记录（父链断裂/成环/无名）用 `<orphan-记录号>` 起头，保证唯一。
pub fn build_path_map(nodes: &HashMap<u64, Node>, drive: char) -> HashMap<u64, String> {
    let mut memo: HashMap<u64, String> = HashMap::with_capacity(nodes.len());
    for &start in nodes.keys() {
        if memo.contains_key(&start) {
            continue;
        }
        // 沿父链向上收集未解析的节点，直到命中 memo / 根 / 断链 / 环
        let mut chain: Vec<u64> = Vec::new();
        let mut cur = start;
        loop {
            if memo.contains_key(&cur) || chain.contains(&cur) {
                break;
            }
            chain.push(cur);
            match nodes.get(&cur) {
                Some(n)
                    if cur != MFT_ROOT_REC
                        && !n.name.is_empty()
                        && n.parent != cur
                        && nodes.contains_key(&n.parent) =>
                {
                    cur = n.parent;
                }
                _ => break,
            }
        }
        // 链顶的基准路径
        let base = if let Some(p) = memo.get(&cur) {
            p.clone()
        } else if cur == MFT_ROOT_REC {
            format!("{}:\\", drive)
        } else {
            format!("<orphan-{}>", cur)
        };
        // 从链顶向下展开（根的基准路径自带结尾反斜杠，勿重复添加分隔符；
        // 断链/成环的链顶孤儿也要带上自己的名字）
        let top_in_memo = memo.contains_key(&cur);
        let mut path = base;
        for &r in chain.iter().rev() {
            if r != cur {
                if !path.ends_with('\\') {
                    path.push('\\');
                }
                path.push_str(&nodes[&r].name);
            } else if !top_in_memo && cur != MFT_ROOT_REC && !nodes[&cur].name.is_empty() {
                if !path.ends_with('\\') {
                    path.push('\\');
                }
                path.push_str(&nodes[&cur].name);
            }
            memo.insert(r, path.clone());
        }
    }
    memo
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Deleted,
    Moved,
    Resized,
    Recreated,
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// 现路径（moved 时为新路径）
    pub path: String,
    /// moved 时的旧路径，其余为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub is_dir: bool,
    /// 变更前占用字节（added 为 0）
    pub old_size: u64,
    /// 变更后占用字节（deleted 为 0）
    pub new_size: u64,
    /// new_size - old_size（有符号）
    pub delta: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffReport {
    pub meta_a: SnapshotMeta,
    pub meta_b: SnapshotMeta,
    pub added: Vec<Change>,
    pub deleted: Vec<Change>,
    pub moved: Vec<Change>,
    pub recreated: Vec<Change>,
    pub resized: Vec<Change>,
    /// 新增项占用合计
    pub added_size: u64,
    /// 删除项占用合计
    pub deleted_size: u64,
    /// 目录占用总增量（含 resized 贡献）
    pub delta: i64,
    /// 任一类别触达上限被截断
    pub truncated: bool,
}

type Key = (u64, u16);

fn keys_of(nodes: &HashMap<u64, Node>) -> HashMap<Key, u64> {
    nodes
        .iter()
        .map(|(&rec, n)| ((rec, n.seq), rec))
        .collect()
}

fn sort_and_cap(mut v: Vec<Change>, truncated: &mut bool) -> Vec<Change> {
    v.sort_by(|a, b| b.delta.abs().cmp(&a.delta.abs()).then(a.path.cmp(&b.path)));
    if v.len() > MAX_ROWS {
        v.truncate(MAX_ROWS);
        *truncated = true;
    }
    v
}

fn make_change(
    kind: ChangeKind,
    path: String,
    old_path: Option<String>,
    is_dir: bool,
    old_size: u64,
    new_size: u64,
) -> Change {
    Change {
        kind,
        path,
        old_path,
        is_dir,
        old_size,
        new_size,
        delta: new_size as i64 - old_size as i64,
    }
}

/// 对比两个快照。两个快照必须来自同一个卷（volume_serial 已知时校验）。
pub fn diff_snapshots(
    meta_a: &SnapshotMeta,
    nodes_a: &HashMap<u64, Node>,
    meta_b: &SnapshotMeta,
    nodes_b: &HashMap<u64, Node>,
) -> Result<DiffReport, String> {
    if meta_a.volume_serial != 0
        && meta_b.volume_serial != 0
        && meta_a.volume_serial != meta_b.volume_serial
    {
        return Err(format!(
            "两个快照来自不同的卷（{}: 0x{:016X} 与 {}: 0x{:016X}），无法对比",
            meta_a.drive, meta_a.volume_serial, meta_b.drive, meta_b.volume_serial
        ));
    }

    let paths_a = build_path_map(nodes_a, drive_char(meta_a));
    let paths_b = build_path_map(nodes_b, drive_char(meta_b));
    let keys_a = keys_of(nodes_a);
    let keys_b = keys_of(nodes_b);

    let mut moved = Vec::new();
    let mut resized = Vec::new();
    let mut unmatched_a: Vec<Key> = Vec::new();

    for (&key, &rec_a) in &keys_a {
        match keys_b.get(&key) {
            Some(&rec_b) => {
                let na = &nodes_a[&rec_a];
                let nb = &nodes_b[&rec_b];
                let pa = &paths_a[&rec_a];
                let pb = &paths_b[&rec_b];
                if pa != pb {
                    moved.push(make_change(
                        ChangeKind::Moved,
                        pb.clone(),
                        Some(pa.clone()),
                        na.is_dir,
                        na.self_size,
                        nb.self_size,
                    ));
                } else if na.self_size != nb.self_size {
                    resized.push(make_change(
                        ChangeKind::Resized,
                        pa.clone(),
                        None,
                        na.is_dir,
                        na.self_size,
                        nb.self_size,
                    ));
                }
            }
            None => unmatched_a.push(key),
        }
    }

    // 未按键匹配的记录，按完整路径配对 → 重建
    let mut path_idx_b: HashMap<&str, Key> = HashMap::new();
    for &key in keys_b.keys() {
        if !keys_a.contains_key(&key) {
            path_idx_b.insert(paths_b[&key.0].as_str(), key);
        }
    }
    let mut used_b: std::collections::HashSet<Key> = std::collections::HashSet::new();
    let mut recreated = Vec::new();
    let mut deleted = Vec::new();
    for &key in &unmatched_a {
        let rec_a = key.0;
        let pa = paths_a[&rec_a].as_str();
        let na = &nodes_a[&rec_a];
        if let Some(&kb) = path_idx_b.get(pa) {
            if used_b.insert(kb) {
                let nb = &nodes_b[&kb.0];
                recreated.push(make_change(
                    ChangeKind::Recreated,
                    pa.to_owned(),
                    None,
                    na.is_dir || nb.is_dir,
                    na.self_size,
                    nb.self_size,
                ));
                continue;
            }
        }
        deleted.push(make_change(
            ChangeKind::Deleted,
            pa.to_owned(),
            None,
            na.is_dir,
            na.self_size,
            0,
        ));
    }

    let mut added = Vec::new();
    for &key in keys_b.keys() {
        if keys_a.contains_key(&key) || used_b.contains(&key) {
            continue;
        }
        let rec_b = key.0;
        let nb = &nodes_b[&rec_b];
        added.push(make_change(
            ChangeKind::Added,
            paths_b[&rec_b].clone(),
            None,
            nb.is_dir,
            0,
            nb.self_size,
        ));
    }

    let mut truncated = false;
    let added = sort_and_cap(added, &mut truncated);
    let deleted = sort_and_cap(deleted, &mut truncated);
    let moved = sort_and_cap(moved, &mut truncated);
    let recreated = sort_and_cap(recreated, &mut truncated);
    let resized = sort_and_cap(resized, &mut truncated);

    let added_size: u64 = added.iter().map(|c| c.new_size).sum();
    let deleted_size: u64 = deleted.iter().map(|c| c.old_size).sum();
    let delta = sum_delta(&added) as i64
        - sum_delta(&deleted) as i64
        + sum_delta(&recreated) as i64
        + sum_delta(&resized) as i64;

    Ok(DiffReport {
        meta_a: meta_a.clone(),
        meta_b: meta_b.clone(),
        added,
        deleted,
        moved,
        recreated,
        resized,
        added_size,
        deleted_size,
        delta,
        truncated,
    })
}

fn sum_delta(v: &[Change]) -> u64 {
    // 仅汇总正向增量（moved 的 delta 为 0，recreated/resized 可正可负）
    v.iter().filter(|c| c.delta > 0).map(|c| c.delta as u64).sum()
}

#[derive(Debug, Clone, Serialize)]
pub struct DirDelta {
    pub path: String,
    pub old_size: u64,
    pub new_size: u64,
    pub delta: i64,
}

/// 目录级空间增量：按路径匹配目录，返回子树占用发生变化的目录，
/// 按 |delta| 降序。目录被删除 → new_size=0；新出现 → old_size=0。
pub fn dir_deltas(
    meta_a: &SnapshotMeta,
    nodes_a: &HashMap<u64, Node>,
    meta_b: &SnapshotMeta,
    nodes_b: &HashMap<u64, Node>,
) -> Result<Vec<DirDelta>, String> {
    if meta_a.volume_serial != 0
        && meta_b.volume_serial != 0
        && meta_a.volume_serial != meta_b.volume_serial
    {
        return Err("两个快照来自不同的卷，无法对比".into());
    }
    let paths_a = build_path_map(nodes_a, drive_char(meta_a));
    let paths_b = build_path_map(nodes_b, drive_char(meta_b));

    let mut dirs_a: HashMap<&str, u64> = HashMap::new();
    for (rec, n) in nodes_a {
        if n.is_dir {
            dirs_a.insert(paths_a[rec].as_str(), n.subtree_size);
        }
    }
    let mut dirs_b: HashMap<&str, u64> = HashMap::new();
    for (rec, n) in nodes_b {
        if n.is_dir {
            dirs_b.insert(paths_b[rec].as_str(), n.subtree_size);
        }
    }

    let mut out: Vec<DirDelta> = Vec::new();
    for (path, new_size) in &dirs_b {
        let old_size = dirs_a.get(path).copied().unwrap_or(0);
        if old_size != *new_size {
            out.push(DirDelta {
                path: (*path).to_owned(),
                old_size,
                new_size: *new_size,
                delta: *new_size as i64 - old_size as i64,
            });
        }
    }
    for (path, old_size) in &dirs_a {
        if !dirs_b.contains_key(path) {
            out.push(DirDelta {
                path: (*path).to_owned(),
                old_size: *old_size,
                new_size: 0,
                delta: -(*old_size as i64),
            });
        }
    }
    out.sort_by(|a, b| b.delta.abs().cmp(&a.delta.abs()).then(a.path.cmp(&b.path)));
    out.truncate(MAX_ROWS);
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct TimelinePoint {
    pub captured_at_ms: u64,
    /// 该时点目录的子树占用；目录不存在时为 0
    pub size: u64,
    /// 该时点目录是否存在于快照中
    pub exists: bool,
}

/// 目录占用时间线：按给定快照序号顺序依次加载（同一时刻内存中只有单个
/// 快照），取指定路径目录的子树占用。
pub fn dir_timeline(
    mfta_path: &Path,
    indices: &[usize],
    dir_path: &str,
) -> Result<Vec<TimelinePoint>, String> {
    let mut out = Vec::with_capacity(indices.len());
    for &i in indices {
        let (meta, nodes) = load_snapshot(mfta_path, i)?;
        let paths = build_path_map(&nodes, drive_char(&meta));
        let mut by_path: HashMap<&str, u64> = HashMap::with_capacity(nodes.len());
        for (rec, p) in &paths {
            by_path.insert(p.as_str(), *rec);
        }
        let hit = by_path
            .get(dir_path)
            .and_then(|&rec| nodes.get(&rec));
        out.push(TimelinePoint {
            captured_at_ms: meta.captured_at_ms,
            size: hit.map(|n| n.subtree_size).unwrap_or(0),
            exists: hit.is_some(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mfta::SnapshotMeta;
    use crate::MFT_ROOT_REC;
    use std::path::PathBuf;

    fn dir(rec: u64, parent: u64, name: &str) -> (u64, Node) {
        (
            rec,
            Node {
                parent,
                seq: 1,
                name: name.to_owned(),
                is_dir: true,
                ..Default::default()
            },
        )
    }

    fn file(rec: u64, parent: u64, seq: u16, name: &str, size: u64) -> (u64, Node) {
        (
            rec,
            Node {
                parent,
                seq,
                name: name.to_owned(),
                self_size: size,
                ..Default::default()
            },
        )
    }

    fn meta(drive: &str) -> SnapshotMeta {
        SnapshotMeta {
            captured_at_ms: 0,
            drive: drive.into(),
            volume_serial: 0xAAAA,
            bytes_per_cluster: 4096,
            record_count: 0,
            total_size: 0,
            note: String::new(),
        }
    }

    #[test]
    fn path_map_basic_and_orphan() {
        let nodes = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Windows"),
            file(11, 10, 3, "notepad.exe", 100),
            // 父记录不存在 → 孤儿
            file(50, 999, 4, "lost.txt", 1),
            // 环：60 -> 70 -> 60
            dir(60, 70, "x"),
            dir(70, 60, "y"),
        ]);
        let pm = build_path_map(&nodes, 'D');
        assert_eq!(pm[&10], "D:\\Windows");
        assert_eq!(pm[&11], "D:\\Windows\\notepad.exe");
        assert_eq!(pm[&50], "<orphan-50>\\lost.txt");
        // 环上节点仍应得到确定路径且不挂死
        let p60 = &pm[&60];
        assert!(p60.starts_with("<orphan-"), "{}", p60);
    }

    #[test]
    fn diff_categories() {
        let nodes_a = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Docs"),
            file(20, 10, 5, "keep.txt", 100),   // 两边都在，大小不变
            file(21, 10, 5, "gone.txt", 200),   // 删除
            file(22, 10, 5, "grown.txt", 300),  // 大小变化
            file(23, 10, 5, "old.bin", 400),    // 移动：B 里换父目录
            file(24, 10, 5, "rebuilt.dll", 500), // 重建：B 里记录复用（序列号变）
            file(25, 10, 5, "moved.txt", 600),  // 重命名：记录不变，名字变
        ]);
        let nodes_b = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Docs"),
            file(20, 10, 5, "keep.txt", 100),
            file(22, 10, 5, "grown.txt", 900),
            file(23, MFT_ROOT_REC, 5, "old.bin", 400),   // 移到根目录下（记录不变）
            file(24, 10, 6, "rebuilt.dll", 500), // 序列号变了 → 记录复用
            file(25, 10, 5, "renamed.txt", 600), // 25 改名（记录不变）
            file(27, 10, 8, "new.dat", 700), // 新增
        ]);

        let m = meta("C");
        let r = diff_snapshots(&m, &nodes_a, &m, &nodes_b).unwrap();

        assert_eq!(r.deleted.len(), 1);
        assert_eq!(r.deleted[0].path, "C:\\Docs\\gone.txt");
        assert_eq!(r.deleted[0].old_size, 200);

        assert_eq!(r.resized.len(), 1);
        assert_eq!(r.resized[0].path, "C:\\Docs\\grown.txt");
        assert_eq!(r.resized[0].delta, 600);

        assert_eq!(r.moved.len(), 2); // 移动 + 重命名各一处
        assert_eq!(r.moved[0].old_path.as_deref(), Some("C:\\Docs\\moved.txt"));
        assert_eq!(r.moved[0].path, "C:\\Docs\\renamed.txt");

        assert_eq!(r.recreated.len(), 1);
        assert_eq!(r.recreated[0].path, "C:\\Docs\\rebuilt.dll");

        assert_eq!(r.added.len(), 1);
        assert_eq!(r.added[0].path, "C:\\Docs\\new.dat");
        assert_eq!(r.added_size, 700);

        assert_eq!(r.deleted_size, 200);
    }

    #[test]
    fn cross_volume_diff_rejected() {
        let nodes = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
        ]);
        let mut mb = meta("C");
        mb.volume_serial = 0xBBBB;
        let ma = meta("C");
        assert!(diff_snapshots(&ma, &nodes, &mb, &nodes).is_err());
    }

    #[test]
    fn dir_deltas_and_timeline() {
        let tmp = std::env::temp_dir().join(format!("mfta-diff-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let path: PathBuf = tmp.join("t.mfta");

        let nodes_a = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Docs"),
            file(20, 10, 1, "a.txt", 100),
        ]);
        let nodes_b = HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Docs"),
            file(20, 10, 1, "a.txt", 450),
        ]);
        let mut m0 = meta("C");
        m0.captured_at_ms = 1000;
        let mut m1 = meta("C");
        m1.captured_at_ms = 2000;
        // 测试节点是手工构造的：先接好 children，再算 subtree_size
        let mut nodes_a = nodes_a;
        nodes_a.get_mut(&10).unwrap().children = vec![20];
        crate::compute_subtree_sizes(&mut nodes_a);
        let mut nodes_b = nodes_b;
        nodes_b.get_mut(&10).unwrap().children = vec![20];
        crate::compute_subtree_sizes(&mut nodes_b);

        let mut w = crate::mfta::MftaWriter::create(&path).unwrap();
        w.append_snapshot(&m0, &nodes_a).unwrap();
        w.append_snapshot(&m1, &nodes_b).unwrap();
        drop(w);

        // 目录增量
        let deltas = dir_deltas(&m0, &nodes_a, &m1, &nodes_b).unwrap();
        assert!(deltas.iter().any(|d| d.path == "C:\\Docs" && d.delta == 350));

        // 时间线
        let tl = dir_timeline(&path, &[0, 1], "C:\\Docs").unwrap();
        assert_eq!(tl.len(), 2);
        assert_eq!(tl[0].size, 100);
        assert_eq!(tl[1].size, 450);
        assert!(tl[1].exists);
        // 不存在的目录：size 0 且 exists=false
        let tl2 = dir_timeline(&path, &[0], "C:\\Nope").unwrap();
        assert_eq!(tl2[0].size, 0);
        assert!(!tl2[0].exists);
        // 根目录路径
        let tl3 = dir_timeline(&path, &[0], "C:\\").unwrap();
        assert_eq!(tl3[0].size, 100);

        std::fs::remove_file(&path).ok();
        std::fs::remove_dir(&tmp).ok();
    }
}
