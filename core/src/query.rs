use crate::{Node, MFT_ROOT_REC as MFT_ROOT};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub const TOP_FILES_WALK_CAP: usize = 4_000_000; // 子树遍历文件数上限，防止极端情况卡死

#[derive(Serialize)]
pub struct TopFilesDto {
    pub files: Vec<(String, u64)>,
    pub truncated: bool,
}

#[derive(Serialize, Clone)]
pub struct VolumeStatsDto {
    pub total: u64,
    pub free: u64,
    pub used: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lpdir: *const u16,
        lpfree_avail: *mut u64,
        lptotal: *mut u64,
        lpfree: *mut u64,
    ) -> i32;
}

pub fn top_files(
    nodes: &HashMap<u64, Node>,
    record: u64,
    drive: char,
) -> Result<TopFilesDto, String> {
    if !nodes.contains_key(&record) {
        return Err(format!("记录 {} 不存在", record));
    }

    let mut visited: HashSet<u64> = HashSet::new();
    let mut stack = vec![record];
    let mut files: Vec<(u64, u64)> = Vec::new();
    let mut truncated = false;

    while let Some(r) = stack.pop() {
        if !visited.insert(r) {
            continue;
        }
        if let Some(n) = nodes.get(&r) {
            if !n.is_dir && n.self_size > 0 {
                files.push((r, n.self_size));
                if files.len() >= TOP_FILES_WALK_CAP {
                    truncated = true;
                    break;
                }
            }
            for &c in &n.children {
                stack.push(c);
            }
        }
    }

    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.truncate(500);
    let list: Vec<(String, u64)> = files
        .iter()
        .map(|&(r, s)| (get_path(nodes, r, drive), s))
        .collect();
    Ok(TopFilesDto {
        files: list,
        truncated,
    })
}

pub fn volume_stats(drive: char) -> Result<VolumeStatsDto, String> {
    let mut path: Vec<u16> = format!("{}:\\", drive).encode_utf16().collect();
    path.push(0);
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free_avail, &mut total, &mut free) };
    if ok == 0 {
        return Err("获取卷空间信息失败".into());
    }
    Ok(VolumeStatsDto {
        total,
        free,
        used: total.saturating_sub(free),
    })
}

/// 回溯生成完整路径。
pub fn get_path(nodes: &HashMap<u64, Node>, record: u64, drive: char) -> String {
    if record == MFT_ROOT {
        return format!("{}:\\", drive);
    }
    let mut parts = vec![];
    let mut cur = record;
    for _ in 0..64 {
        match nodes.get(&cur) {
            Some(node) if cur != MFT_ROOT && !node.name.is_empty() => {
                parts.push(node.name.clone());
                if node.parent == cur {
                    break;
                }
                cur = node.parent;
            }
            _ => break,
        }
    }
    parts.reverse();
    if parts.is_empty() {
        format!("<orphan-{}>", record)
    } else {
        format!("{}:\\{}", drive, parts.join("\\"))
    }
}
