//! MFT Analysis —— 基于 MFT 的 Windows 磁盘占用分析工具（Tauri 后端）。
//! 需要以管理员身份运行（打开裸卷需要备份语义权限）。
//!
//! 数据模型：所有扫描/快照加载产物都是独立「数据集」（Dataset），由注册表统一管理，
//! 前端以 dataset_id 访问（多标签页并行扫描、快照库条目展示互不干扰）。
//! .mfta 快照库以「库会话」（Library）管理：打开/新建得到 lib_id，
//! 「扫描当前」先入会话内存（pending），点「保存」追加落盘，「另存为」整体复制到新路径。

#![windows_subsystem = "windows"]

use mft_analysis_core as mft;
use mft::Node;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter, State};

const MFT_ROOT: u64 = 5; // $MFT 记录 5 = 根目录
const TOP_FILES_WALK_CAP: usize = 4_000_000; // 子树遍历文件数上限，防止极端情况卡死

#[derive(Serialize, Clone)]
struct DirDto {
    record: u64,
    name: String,
    /// 目录为子树占用，文件为自身大小
    subtree_size: u64,
    /// 仅根目录有意义：全部已扫描记录的大小之和（含父链断裂、不在目录树中的文件），
    /// 用于和卷已用空间对账。
    total_scanned: u64,
    is_dir: bool,
}

#[derive(Serialize)]
struct TopFilesDto {
    files: Vec<(String, u64)>,
    truncated: bool,
}

#[derive(Serialize, Clone)]
struct PieItem {
    name: String,
    size: u64,
}

#[derive(Serialize, Clone)]
struct PieDto {
    title: String,
    total: u64,
    items: Vec<PieItem>,
}

#[derive(Serialize, Clone)]
struct CrumbDto {
    record: u64,
    name: String,
}

#[derive(Serialize, Clone)]
struct ScanStartDto {
    dataset_id: u64,
    drive: char,
}

#[derive(Serialize, Clone)]
struct ScanDoneDto {
    dataset_id: u64,
    count: u64,
    drive: char,
    bytes_per_cluster: u64,
    record_size: u64,
    mft_byte_offset: u64,
    volume_serial: u64,
    cancelled: bool,
}

#[derive(Serialize, Clone)]
struct ScanErrorDto {
    dataset_id: u64,
    error: String,
}

#[derive(Serialize, Clone)]
struct DatasetInfoDto {
    dataset_id: u64,
    drive: char,
    count: u64,
    volume_serial: u64,
    bytes_per_cluster: u64,
    record_size: u64,
    mft_byte_offset: u64,
    total_scanned: u64,
    scanning: bool,
}

#[derive(Serialize, Clone)]
struct VolumeStatsDto {
    total: u64,
    free: u64,
    used: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lpdir: *const u16,
        lpfree_avail: *mut u64,
        lptotal: *mut u64,
        lpfree: *mut u64,
    ) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lp_root_path_name: *const u16) -> u32;
}

/// 已知文件夹 ID：文档（FOLDERID_Documents）
const FOLDERID_DOCUMENTS: GUID = GUID {
    data1: 0xFDD39AD0,
    data2: 0x238F,
    data3: 0x46AF,
    data4: [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7],
};

#[repr(C)]
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(
        rfid: *const GUID,
        dw_flags: u32,
        h_token: isize,
        ppsz_path: *mut *mut u16,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut core::ffi::c_void);
}

// ── 数据集注册表 ──

/// 一份独立的 MFT 记录集：来自一次扫描或一个快照的加载。
struct Dataset {
    nodes: Arc<RwLock<Option<Arc<HashMap<u64, Node>>>>>,
    drive: char,
    volume_serial: u64,
    bytes_per_cluster: u64,
    record_size: u64,
    mft_byte_offset: u64,
    count: AtomicU64,
    scanning: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<mft::ScanProgress>>,
}

#[derive(Default)]
struct AppState {
    /// 所有数据集（扫描结果 + 快照加载展示）
    datasets: RwLock<HashMap<u64, Arc<Dataset>>>,
    /// 打开的快照库会话
    libs: RwLock<HashMap<u64, Arc<Library>>>,
    next_id: AtomicU64,
}

impl AppState {
    fn alloc_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// 注册一个空数据集（扫描即将写入）
    fn register_scan_dataset(&self, info: &mft::VolumeInfo, limit: u64) -> (u64, Arc<Dataset>) {
        let id = self.alloc_id();
        let ds = Arc::new(Dataset {
            nodes: Arc::new(RwLock::new(None)),
            drive: info.drive,
            volume_serial: info.volume_serial,
            bytes_per_cluster: info.bytes_per_cluster,
            record_size: info.record_size,
            mft_byte_offset: info.mft_byte_offset,
            count: AtomicU64::new(0),
            scanning: Arc::new(AtomicBool::new(true)),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(mft::ScanProgress {
                total_bytes: limit,
                ..Default::default()
            })),
        });
        self.datasets.write().unwrap().insert(id, ds.clone());
        (id, ds)
    }

    /// 注册一个已装载数据集（快照内容展示）
    fn register_loaded_dataset(
        &self,
        drive: char,
        meta_serial: u64,
        bytes_per_cluster: u64,
        nodes: HashMap<u64, Node>,
    ) -> (u64, Arc<Dataset>) {
        let id = self.alloc_id();
        let count = nodes.len() as u64;
        let ds = Arc::new(Dataset {
            nodes: Arc::new(RwLock::new(Some(Arc::new(nodes)))),
            drive,
            volume_serial: meta_serial,
            bytes_per_cluster,
            record_size: 0,
            mft_byte_offset: 0,
            count: AtomicU64::new(count),
            scanning: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(mft::ScanProgress::default())),
        });
        self.datasets.write().unwrap().insert(id, ds.clone());
        (id, ds)
    }
}

fn dataset(state: &State<'_, AppState>, id: u64) -> Result<Arc<Dataset>, String> {
    state
        .datasets
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("数据集 {} 不存在", id))
}

fn current_nodes(ds: &Dataset) -> Result<Arc<HashMap<u64, Node>>, String> {
    ds.nodes
        .read()
        .unwrap()
        .clone()
        .ok_or_else(|| "该数据集尚未完成扫描".to_string())
}

// ── 扫描 ──

#[tauri::command]
fn scan_start(
    state: State<'_, AppState>,
    app: AppHandle,
    drive: char,
    limit_gb: f64,
) -> Result<ScanStartDto, String> {
    // 同步打开卷：权限不足 / 非 NTFS 在这里立即报错
    let handle = mft::open_volume(drive)?;
    let info = handle.info.clone();
    let limit = (limit_gb * 1024.0 * 1024.0 * 1024.0) as u64;

    let (id, ds) = state.register_scan_dataset(&info, limit);

    std::thread::spawn(move || {
        let result = mft::scan_mft(handle, limit, &ds.cancel, &ds.progress);
        ds.scanning.store(false, Ordering::Relaxed);
        let cancelled = ds.progress.lock().map(|p| p.cancelled).unwrap_or(false);
        match result {
            Ok(nodes) => {
                let count = nodes.len() as u64;
                ds.count.store(count, Ordering::Relaxed);
                *ds.nodes.write().unwrap() = Some(Arc::new(nodes));
                let _ = app.emit(
                    "scan-done",
                    ScanDoneDto {
                        dataset_id: id,
                        count,
                        drive: info.drive,
                        bytes_per_cluster: info.bytes_per_cluster,
                        record_size: info.record_size,
                        mft_byte_offset: info.mft_byte_offset,
                        volume_serial: info.volume_serial,
                        cancelled,
                    },
                );
            }
            Err(e) => {
                let _ = app.emit("scan-error", ScanErrorDto { dataset_id: id, error: e });
            }
        }
    });

    Ok(ScanStartDto {
        dataset_id: id,
        drive: info.drive,
    })
}

#[tauri::command]
fn scan_cancel(state: State<'_, AppState>, dataset_id: u64) -> Result<(), String> {
    let ds = dataset(&state, dataset_id)?;
    ds.cancel.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn scan_progress(state: State<'_, AppState>, dataset_id: u64) -> Result<mft::ScanProgress, String> {
    let ds = dataset(&state, dataset_id)?;
    let p = ds.progress.lock().unwrap().clone();
    Ok(p)
}

/// 数据集基本信息（状态栏右侧 / 标签页标题用）
#[tauri::command]
fn get_dataset_info(state: State<'_, AppState>, dataset_id: u64) -> Result<DatasetInfoDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = ds.nodes.read().unwrap();
    let total_scanned = nodes
        .as_ref()
        .map(|n| n.values().map(|x| x.self_size).sum())
        .unwrap_or(0);
    Ok(DatasetInfoDto {
        dataset_id,
        drive: ds.drive,
        count: ds.count.load(Ordering::Relaxed),
        volume_serial: ds.volume_serial,
        bytes_per_cluster: ds.bytes_per_cluster,
        record_size: ds.record_size,
        mft_byte_offset: ds.mft_byte_offset,
        total_scanned,
        scanning: ds.scanning.load(Ordering::Relaxed),
    })
}

/// 释放数据集内存（快照条目切换时调用；扫描中的数据集由扫描线程继续持有，无害）
#[tauri::command]
fn release_dataset(state: State<'_, AppState>, dataset_id: u64) -> Result<(), String> {
    state.datasets.write().unwrap().remove(&dataset_id);
    Ok(())
}

// ── 数据查询（均绑定 dataset_id）──

#[tauri::command]
fn get_root(state: State<'_, AppState>, dataset_id: u64) -> Result<DirDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
    let size = nodes.get(&MFT_ROOT).map(|n| n.subtree_size).unwrap_or(0);
    let total_scanned: u64 = nodes.values().map(|n| n.self_size).sum();
    Ok(DirDto {
        record: MFT_ROOT,
        name: format!("{}:\\", ds.drive),
        subtree_size: size,
        total_scanned,
        is_dir: true,
    })
}

/// 枚举本机可用盘符（固定/可移动/网络驱动器），供前端下拉选择。
#[tauri::command]
fn list_drives() -> Vec<String> {
    let mut out = vec![];
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root: Vec<u16> = format!("{}:\\", letter).encode_utf16().chain(Some(0)).collect();
        let t = unsafe { GetDriveTypeW(root.as_ptr()) };
        // 2=可移动 3=固定 4=网络；跳过不存在的/光驱
        if (2..=4).contains(&t) {
            out.push(letter.to_string());
        }
    }
    out
}

/// 某目录下的子项（按大小降序）。`include_files` 为 true 时同时返回文件。
#[tauri::command]
fn get_children(
    state: State<'_, AppState>,
    dataset_id: u64,
    record: u64,
    include_files: bool,
) -> Result<Vec<DirDto>, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
    let node = nodes
        .get(&record)
        .ok_or_else(|| format!("记录 {} 不存在", record))?;
    let mut dirs: Vec<DirDto> = node
        .children
        .iter()
        .filter_map(|&c| nodes.get(&c).map(|n| (c, n)))
        .filter(|(_, n)| n.is_dir || include_files)
        .map(|(c, n)| DirDto {
            record: c,
            name: n.name.clone(),
            subtree_size: if n.is_dir { n.subtree_size } else { n.self_size },
            total_scanned: 0,
            is_dir: n.is_dir,
        })
        .collect();
    dirs.sort_by(|a, b| b.subtree_size.cmp(&a.subtree_size));
    Ok(dirs)
}

#[tauri::command]
fn get_top_files(state: State<'_, AppState>, dataset_id: u64, record: u64) -> Result<TopFilesDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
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
        .map(|&(r, s)| (get_path(&nodes, r, ds.drive), s))
        .collect();
    Ok(TopFilesDto {
        files: list,
        truncated,
    })
}

const PIE_MAX_SLICES: usize = 25;

/// 目录当前层级的空间占用饼图：每个直接子目录一项，直属文件聚合为一项，
/// 其余小项并入「其他」。仅返回 size > 0 的项。
#[tauri::command]
fn get_dir_pie(state: State<'_, AppState>, dataset_id: u64, record: u64) -> Result<PieDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
    let node = nodes
        .get(&record)
        .ok_or_else(|| format!("记录 {} 不存在", record))?;

    let mut items: Vec<PieItem> = Vec::new();
    let mut files_total = 0u64;
    for &c in &node.children {
        if let Some(n) = nodes.get(&c) {
            if n.is_dir {
                if n.subtree_size > 0 {
                    items.push(PieItem {
                        name: n.name.clone(),
                        size: n.subtree_size,
                    });
                }
            } else {
                files_total += n.self_size;
            }
        }
    }
    if files_total > 0 {
        items.push(PieItem {
            name: "[本目录内文件]".into(),
            size: files_total,
        });
    }
    Ok(PieDto {
        title: get_path(&nodes, record, ds.drive),
        total: items.iter().map(|i| i.size).sum(),
        items: top_k_other(items, PIE_MAX_SLICES),
    })
}

/// 子树文件饼图：`by_ext` 时按小写后缀聚合（无后缀归入「[无后缀]」），
/// 否则按单个文件；均只保留 top-k，其余并入「其他」。k 限制在 3..=100。
#[tauri::command]
fn get_files_pie(
    state: State<'_, AppState>,
    dataset_id: u64,
    record: u64,
    by_ext: bool,
    k: usize,
) -> Result<PieDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
    if !nodes.contains_key(&record) {
        return Err(format!("记录 {} 不存在", record));
    }
    let k = k.clamp(3, 100);

    let mut visited: HashSet<u64> = HashSet::new();
    let mut stack = vec![record];
    let mut items: Vec<PieItem> = Vec::new();
    // by_ext 时用 HashMap 聚合，键为后缀
    let mut ext_agg: HashMap<String, u64> = HashMap::new();

    while let Some(r) = stack.pop() {
        if !visited.insert(r) {
            continue;
        }
        if let Some(n) = nodes.get(&r) {
            if !n.is_dir && n.self_size > 0 {
                if by_ext {
                    let ext = match n.name.rfind('.') {
                        Some(i) if i > 0 && i + 1 < n.name.len() => {
                            n.name[i + 1..].to_lowercase()
                        }
                        _ => String::new(),
                    };
                    *ext_agg.entry(ext).or_insert(0) += n.self_size;
                } else {
                    items.push(PieItem {
                        name: n.name.clone(),
                        size: n.self_size,
                    });
                }
                if items.len() >= TOP_FILES_WALK_CAP {
                    break;
                }
            }
            for &c in &n.children {
                stack.push(c);
            }
        }
    }
    if by_ext {
        items = ext_agg
            .into_iter()
            .map(|(ext, size)| PieItem {
                name: if ext.is_empty() {
                    "[无后缀]".into()
                } else {
                    format!(".{}", ext)
                },
                size,
            })
            .collect();
    }
    Ok(PieDto {
        title: get_path(&nodes, record, ds.drive),
        total: items.iter().map(|i| i.size).sum(),
        items: top_k_other(items, k),
    })
}

/// 降序排列并裁剪：保留 top-k，其余合并为「其他」项；全零时返回空。
fn top_k_other(mut items: Vec<PieItem>, k: usize) -> Vec<PieItem> {
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items.retain(|i| i.size > 0);
    if items.len() > k {
        let rest: u64 = items[k..].iter().map(|i| i.size).sum();
        items.truncate(k);
        items.push(PieItem {
            name: "其他".into(),
            size: rest,
        });
    }
    items
}

/// 从根目录到指定记录的面包屑链。
#[tauri::command]
fn get_chain(state: State<'_, AppState>, dataset_id: u64, record: u64) -> Result<Vec<CrumbDto>, String> {
    let ds = dataset(&state, dataset_id)?;
    let nodes = current_nodes(&ds)?;
    let mut chain = vec![];
    let mut cur = record;
    for _ in 0..64 {
        if cur == MFT_ROOT {
            chain.push(CrumbDto {
                record: MFT_ROOT,
                name: format!("{}:\\", ds.drive),
            });
            break;
        }
        match nodes.get(&cur) {
            Some(n) if n.parent != cur => {
                chain.push(CrumbDto {
                    record: cur,
                    name: n.name.clone(),
                });
                cur = n.parent;
            }
            _ => break,
        }
    }
    chain.reverse();
    Ok(chain)
}

/// 卷的总量/空闲/已用（与资源管理器磁盘属性同一口径），用于和扫描结果对账。
#[tauri::command]
fn get_volume_stats(state: State<'_, AppState>, dataset_id: u64) -> Result<VolumeStatsDto, String> {
    let ds = dataset(&state, dataset_id)?;
    let mut path: Vec<u16> = format!("{}:\\", ds.drive).encode_utf16().collect();
    path.push(0);
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free_avail,
            &mut total,
            &mut free,
        )
    };
    if ok == 0 {
        return Err("获取卷空间信息失败".into());
    }
    Ok(VolumeStatsDto {
        total,
        free,
        used: total.saturating_sub(free),
    })
}

/// 仅允许从扫描结果得到的真实路径；孤儿记录（<orphan-N>）没有对应文件系统项。
fn validate_explorer_path(path: &str) -> Result<(), String> {
    if path.starts_with('<') {
        return Err("该记录没有有效路径（父链断裂的孤儿记录）".into());
    }
    Ok(())
}

/// 回溯生成完整路径。
fn get_path(nodes: &HashMap<u64, Node>, record: u64, drive: char) -> String {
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

/// 导出文本内容到「文档\MFT-Analysis\」下（按 UTF-8 带 BOM，Excel/记事本均友好），
/// 返回写出的完整路径，供调用方在资源管理器中定位。
#[tauri::command]
fn export_text(suggested_name: String, content: String) -> Result<String, String> {
    let dir = documents_dir()?.join("MFT-Analysis");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建导出目录失败: {}", e))?;
    // 防止路径分隔符逃逸导出目录
    let safe_name: String = suggested_name
        .chars()
        .map(|c| if c == '/' || c == '\\' || c == ':' { '_' } else { c })
        .collect();
    let path = dir.join(safe_name);
    let mut data = vec![0xEF, 0xBB, 0xBF]; // UTF-8 BOM
    data.extend_from_slice(content.as_bytes());
    std::fs::write(&path, &data).map_err(|e| format!("写入导出文件失败: {}", e))?;
    Ok(path.to_string_lossy().into_owned())
}

fn documents_dir() -> Result<std::path::PathBuf, String> {
    unsafe {
        let mut raw: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_DOCUMENTS, 0, 0, &mut raw);
        if hr == 0 && !raw.is_null() {
            let mut len = 0usize;
            while *raw.add(len) != 0 {
                len += 1;
            }
            let path = std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw, len));
            CoTaskMemFree(raw as *mut core::ffi::c_void);
            return Ok(path.into());
        }
        if !raw.is_null() {
            CoTaskMemFree(raw as *mut core::ffi::c_void);
        }
    }
    // 兜底：%USERPROFILE%\Documents
    let home =
        std::env::var_os("USERPROFILE").ok_or_else(|| "无法确定文档目录".to_string())?;
    Ok(std::path::PathBuf::from(home).join("Documents"))
}

/// 在资源管理器中打开所在目录并选中该项。
#[tauri::command]
fn reveal_in_explorer(path: String) -> Result<(), String> {
    validate_explorer_path(&path)?;
    std::process::Command::new("explorer")
        .arg(format!("/select,{}", path))
        .spawn()
        .map_err(|e| format!("打开资源管理器失败: {}", e))?;
    Ok(())
}

/// 在资源管理器中打开该目录本身。
#[tauri::command]
fn open_dir(path: String) -> Result<(), String> {
    validate_explorer_path(&path)?;
    std::process::Command::new("explorer")
        .arg(&path)
        .spawn()
        .map_err(|e| format!("打开资源管理器失败: {}", e))?;
    Ok(())
}

// ── .mfta 快照与演化分析 ──

#[derive(Serialize, Clone)]
struct SnapshotEntryDto {
    index: usize,
    captured_at_ms: u64,
    drive: String,
    volume_serial: u64,
    record_count: u64,
    /// 快照总占用（全部记录 self_size 之和；0 = 旧格式未记录）
    total_size: u64,
    note: String,
}

fn entry_dto(index: usize, meta: &mft::mfta::SnapshotMeta) -> SnapshotEntryDto {
    SnapshotEntryDto {
        index,
        captured_at_ms: meta.captured_at_ms,
        drive: meta.drive.clone(),
        volume_serial: meta.volume_serial,
        record_count: meta.record_count,
        total_size: meta.total_size,
        note: meta.note.clone(),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 默认快照库路径：文档\MFT-Analysis\snapshots.mfta
#[tauri::command]
fn snapshot_default_path() -> Result<String, String> {
    Ok(documents_dir()?
        .join("MFT-Analysis")
        .join("snapshots.mfta")
        .to_string_lossy()
        .into_owned())
}

// ── 库会话 ──

#[derive(Serialize, Clone)]
struct LibraryDto {
    lib_id: u64,
    path: String,
    volume_serial: u64,
    drive: String,
    entries: Vec<SnapshotEntryDto>,
}

#[derive(Serialize, Clone)]
struct LoadedEntryDto {
    dataset_id: u64,
    entry: SnapshotEntryDto,
}

#[derive(Serialize, Clone)]
struct LibraryStartDto {
    lib_id: u64,
    dataset_id: u64,
    drive: char,
}

#[derive(Serialize, Clone)]
struct CaptureDoneDto {
    lib_id: u64,
    dataset_id: u64,
    path: String,
    entry: SnapshotEntryDto,
}

#[derive(Serialize, Clone)]
struct CaptureErrorDto {
    lib_id: u64,
    dataset_id: u64,
    error: String,
}

/// 快照库会话：磁盘文件 + 会话新增（未落盘）条目。
/// 「扫描当前」把新扫描加入 pending；「保存」把 pending 追加到 path；
/// 「另存为」把整个库（磁盘内容 + pending）复制到新路径并把会话指向新路径。
struct Library {
    path: Mutex<String>,
    volume_serial: u64,
    drive: Mutex<String>,
    /// 全部条目元数据（磁盘已有 + 会话新增），index 即快照索引
    entries: Mutex<Vec<mft::mfta::SnapshotMeta>>,
    /// 磁盘上已有的条目数；index >= base_count 的条目在 pending 中
    base_count: AtomicUsize,
    /// 会话新增、尚未落盘的条目
    pending: Mutex<Vec<(mft::mfta::SnapshotMeta, Arc<HashMap<u64, Node>>)>>,
}

fn lib(state: &State<'_, AppState>, lib_id: u64) -> Result<Arc<Library>, String> {
    state
        .libs
        .read()
        .unwrap()
        .get(&lib_id)
        .cloned()
        .ok_or_else(|| format!("快照库 {} 未打开", lib_id))
}

fn lib_dto(lib_id: u64, l: &Library) -> LibraryDto {
    let entries = l.entries.lock().unwrap();
    LibraryDto {
        lib_id,
        path: l.path.lock().unwrap().clone(),
        volume_serial: l.volume_serial,
        drive: l.drive.lock().unwrap().clone(),
        entries: entries
            .iter()
            .enumerate()
            .map(|(i, m)| entry_dto(i, m))
            .collect(),
    }
}

/// 打开已有 .mfta 库（只读列出；卷身份取第一个条目）
#[tauri::command]
async fn open_library(state: State<'_, AppState>, path: String) -> Result<LibraryDto, String> {
    let p = std::path::Path::new(&path);
    let list = mft::mfta::list_snapshots(p)?;
    if list.is_empty() {
        return Err("该文件中还没有快照，无法确定库的卷身份".into());
    }
    let volume_serial = list[0].meta.volume_serial;
    let drive = list[0].meta.drive.clone();
    let entries: Vec<mft::mfta::SnapshotMeta> = list.into_iter().map(|e| e.meta).collect();
    let lib_id = state.alloc_id();
    let l = Arc::new(Library {
        path: Mutex::new(path.clone()),
        volume_serial,
        drive: Mutex::new(drive),
        base_count: AtomicUsize::new(entries.len()),
        entries: Mutex::new(entries),
        pending: Mutex::new(Vec::new()),
    });
    state.libs.write().unwrap().insert(lib_id, l.clone());
    Ok(lib_dto(lib_id, &l))
}

/// 把扫描结果作为快照写入 .mfta 文件的内部实现。
/// create_new=true 时目标不允许已存在（新建库语义）。
fn write_snapshot(
    nodes: &HashMap<u64, Node>,
    meta: &mft::mfta::SnapshotMeta,
    path: &str,
    create_new: bool,
) -> Result<SnapshotEntryDto, String> {
    let p = std::path::Path::new(path);
    let mut writer = if p.exists() {
        if create_new {
            return Err("目标文件已存在".into());
        }
        mft::mfta::MftaWriter::open_append(p)?
    } else {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
        }
        mft::mfta::MftaWriter::create(p)?
    };
    writer.append_snapshot(&meta, nodes)?;
    let last = writer.entries().last().unwrap();
    Ok(entry_dto(last.index, &last.meta))
}

/// 新建快照库：选盘 + 首扫 + 立即保存到指定路径 + 自动装载。
/// 返回 lib_id 与展示数据集 id；扫描完成后 emit capture-done。
#[tauri::command]
fn new_library(
    state: State<'_, AppState>,
    app: AppHandle,
    drive: char,
    limit_gb: f64,
    path: String,
    note: String,
) -> Result<LibraryStartDto, String> {
    if std::path::Path::new(&path).exists() {
        return Err("目标文件已存在".into());
    }
    let handle = mft::open_volume(drive)?;
    let info = handle.info.clone();
    let limit = (limit_gb * 1024.0 * 1024.0 * 1024.0) as u64;

    let lib_id = state.alloc_id();
    let l = Arc::new(Library {
        path: Mutex::new(path.clone()),
        volume_serial: info.volume_serial,
        drive: Mutex::new(info.drive.to_string()),
        base_count: AtomicUsize::new(0),
        entries: Mutex::new(Vec::new()),
        pending: Mutex::new(Vec::new()),
    });
    state.libs.write().unwrap().insert(lib_id, l.clone());

    let (dataset_id, ds) = state.register_scan_dataset(&info, limit);

    std::thread::spawn(move || {
        let result = mft::scan_mft(handle, limit, &ds.cancel, &ds.progress);
        ds.scanning.store(false, Ordering::Relaxed);
        let cancelled = ds.progress.lock().map(|p| p.cancelled).unwrap_or(false);
        match result {
            Ok(nodes) => {
                let count = nodes.len() as u64;
                ds.count.store(count, Ordering::Relaxed);
                let nodes = Arc::new(nodes);
                *ds.nodes.write().unwrap() = Some(nodes.clone());
                let meta = mft::mfta::SnapshotMeta {
                    captured_at_ms: now_ms(),
                    drive: info.drive.to_string(),
                    volume_serial: info.volume_serial,
                    bytes_per_cluster: info.bytes_per_cluster,
                    record_count: count,
                    total_size: nodes.values().map(|n| n.self_size).sum(),
                    note,
                };
                // 注意：不能把 l.path.lock() 直接写进 match 实参——临时 MutexGuard
                // 会存活到整个 match 结束，导致 Ok 分支里再次锁 l.path 自死锁。
                let path_str = l.path.lock().unwrap().clone();
                match write_snapshot(&nodes, &meta, &path_str, true) {
                    Ok(entry) => {
                        l.entries.lock().unwrap().push(
                            mft::mfta::SnapshotMeta {
                                captured_at_ms: entry.captured_at_ms,
                                drive: entry.drive.clone(),
                                volume_serial: entry.volume_serial,
                                bytes_per_cluster: meta.bytes_per_cluster,
                                record_count: entry.record_count,
                                total_size: entry.total_size,
                                note: entry.note.clone(),
                            },
                        );
                        l.base_count.store(1, Ordering::Relaxed);
                        let _ = app.emit(
                            "capture-done",
                            CaptureDoneDto {
                                lib_id,
                                dataset_id,
                                path: path_str,
                                entry,
                            },
                        );
                    }
                    Err(e) => {
                        let _ = app.emit(
                            "capture-error",
                            CaptureErrorDto { lib_id, dataset_id, error: e },
                        );
                    }
                }
                if cancelled {
                    // 已取消的首扫结果不完整，不作为有效快照处理（scan 已写则忽略此标记）
                }
            }
            Err(e) => {
                let _ = app.emit(
                    "capture-error",
                    CaptureErrorDto { lib_id, dataset_id, error: e },
                );
            }
        }
    });

    Ok(LibraryStartDto {
        lib_id,
        dataset_id,
        drive: info.drive,
    })
}

/// 「扫描当前」：对库绑定的磁盘做一次 MFT 扫描并加入库会话（pending，未落盘）。
/// 点「保存」后才追加写入文件。返回瞬态数据集 id 供进度轮询与即时展示。
#[tauri::command]
fn capture_to_library(
    state: State<'_, AppState>,
    app: AppHandle,
    lib_id: u64,
    drive: char,
    limit_gb: f64,
    note: String,
) -> Result<LibraryStartDto, String> {
    let l = lib(&state, lib_id)?;
    let handle = mft::open_volume(drive)?;
    let info = handle.info.clone();

    // 卷身份预检：避免扫完才发现不能入库
    let bound = l.volume_serial;
    if bound != 0 && bound != info.volume_serial {
        return Err(format!(
            "卷不匹配：该库绑定的是另一块磁盘（序列号 0x{:X}），当前 {} 盘序列号 0x{:X}",
            bound, info.drive, info.volume_serial
        ));
    }

    let limit = (limit_gb * 1024.0 * 1024.0 * 1024.0) as u64;
    let (dataset_id, ds) = state.register_scan_dataset(&info, limit);

    std::thread::spawn(move || {
        let result = mft::scan_mft(handle, limit, &ds.cancel, &ds.progress);
        ds.scanning.store(false, Ordering::Relaxed);
        match result {
            Ok(nodes) => {
                let count = nodes.len() as u64;
                ds.count.store(count, Ordering::Relaxed);
                let nodes = Arc::new(nodes);
                *ds.nodes.write().unwrap() = Some(nodes.clone());
                let meta = mft::mfta::SnapshotMeta {
                    captured_at_ms: now_ms(),
                    drive: info.drive.to_string(),
                    volume_serial: info.volume_serial,
                    bytes_per_cluster: info.bytes_per_cluster,
                    record_count: count,
                    total_size: nodes.values().map(|n| n.self_size).sum(),
                    note,
                };
                let entry_index = {
                    let mut entries = l.entries.lock().unwrap();
                    entries.push(meta.clone());
                    entries.len() - 1
                };
                l.pending
                    .lock()
                    .unwrap()
                    .push((meta, nodes));
                let _ = app.emit(
                    "capture-done",
                    CaptureDoneDto {
                        lib_id,
                        dataset_id,
                        path: l.path.lock().unwrap().clone(),
                        entry: entry_dto(entry_index, &l.entries.lock().unwrap()[entry_index]),
                    },
                );
            }
            Err(e) => {
                let _ = app.emit(
                    "capture-error",
                    CaptureErrorDto { lib_id, dataset_id, error: e },
                );
            }
        }
    });

    Ok(LibraryStartDto {
        lib_id,
        dataset_id,
        drive: info.drive,
    })
}

/// 「保存」：把会话中未落盘的条目追加写入原路径。
/// async：zstd 追加写入可能耗时，放异步运行时避免冻结主线程/UI。
#[tauri::command]
async fn save_library(state: State<'_, AppState>, lib_id: u64) -> Result<LibraryDto, String> {
    let l = lib(&state, lib_id)?;
    // 先克隆再传参：若把 l.path.lock() 直接写进调用实参，临时守卫会活到语句结束，
    // 与 flush_pending 内部对 l.path 的加锁形成自死锁。
    let path = l.path.lock().unwrap().clone();
    flush_pending(&l, &path, false)?;
    Ok(lib_dto(lib_id, &l))
}

/// 「另存为」：把整个库（磁盘内容 + 会话新增）复制到新路径，会话改指新路径。
fn flush_pending(l: &Library, dst: &str, move_session: bool) -> Result<(), String> {
    let pending: Vec<(mft::mfta::SnapshotMeta, Arc<HashMap<u64, Node>>)> =
        l.pending.lock().unwrap().clone();
    let src = l.path.lock().unwrap().clone();

    if pending.is_empty() {
        if move_session && src != dst {
            std::fs::copy(&src, dst).map_err(|e| format!("复制库文件失败: {}", e))?;
        }
    } else {
        // 先把磁盘上已有的内容复制过去（如果有）
        if src != dst && std::path::Path::new(&src).exists() {
            std::fs::copy(&src, dst).map_err(|e| format!("复制库文件失败: {}", e))?;
        }
        let mut writer = if std::path::Path::new(dst).exists() {
            mft::mfta::MftaWriter::open_append(std::path::Path::new(dst))?
        } else {
            if let Some(parent) = std::path::Path::new(dst).parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
            }
            mft::mfta::MftaWriter::create(std::path::Path::new(dst))?
        };
        for (meta, nodes) in &pending {
            writer.append_snapshot(meta, nodes)?;
        }
    }

    // 提交会话状态：pending 已落盘
    l.base_count
        .fetch_add(l.pending.lock().unwrap().len(), Ordering::Relaxed);
    l.pending.lock().unwrap().clear();
    if move_session {
        *l.path.lock().unwrap() = dst.to_string();
    }
    Ok(())
}

#[tauri::command]
async fn save_library_as(
    state: State<'_, AppState>,
    lib_id: u64,
    dst_path: String,
) -> Result<LibraryDto, String> {
    let l = lib(&state, lib_id)?;
    flush_pending(&l, &dst_path, true)?;
    Ok(lib_dto(lib_id, &l))
}

/// 释放库会话（关闭库标签页时调用；未保存的 pending 将丢失）
#[tauri::command]
fn release_library(state: State<'_, AppState>, lib_id: u64) -> Result<(), String> {
    state.libs.write().unwrap().remove(&lib_id);
    Ok(())
}

/// 装载库中第 index 个条目为展示数据集。
/// 会话新增（未落盘）条目直接取内存；磁盘条目从文件加载。
/// async：load_snapshot 需解压整块记录表并重建树，放异步运行时避免冻结 UI。
#[tauri::command]
async fn library_entry_dataset(
    state: State<'_, AppState>,
    lib_id: u64,
    index: usize,
) -> Result<LoadedEntryDto, String> {
    let l = lib(&state, lib_id)?;
    let base = l.base_count.load(Ordering::Relaxed);
    if index < base {
        let path = l.path.lock().unwrap().clone();
        let (meta, nodes) = mft::mfta::load_snapshot(std::path::Path::new(&path), index)?;
        let drive = meta.drive.chars().next().unwrap_or('C');
        let (dataset_id, _) =
            state.register_loaded_dataset(drive, meta.volume_serial, meta.bytes_per_cluster, nodes);
        Ok(LoadedEntryDto {
            dataset_id,
            entry: entry_dto(index, &meta),
        })
    } else {
        let pending = l.pending.lock().unwrap();
        let rel = index - base;
        let (meta, nodes) = pending
            .get(rel)
            .ok_or_else(|| format!("快照 {} 不存在", index))?;
        let drive = meta.drive.chars().next().unwrap_or('C');
        let (dataset_id, _) = state.register_loaded_dataset(
            drive,
            meta.volume_serial,
            meta.bytes_per_cluster,
            (**nodes).clone(),
        );
        Ok(LoadedEntryDto {
            dataset_id,
            entry: entry_dto(index, meta),
        })
    }
}

/// 列出 .mfta 中的所有快照（不打开会话，供轻量查看）
#[tauri::command]
fn snapshot_list(path: String) -> Result<Vec<SnapshotEntryDto>, String> {
    let list = mft::mfta::list_snapshots(std::path::Path::new(&path))?;
    Ok(list
        .iter()
        .map(|e| entry_dto(e.index, &e.meta))
        .collect())
}

/// 对比 .mfta 中两个快照，返回演化差异报告。
/// async：需加载并解压两份快照再做全量对比，放异步运行时避免冻结 UI。
#[tauri::command]
async fn diff_snapshots(
    path: String,
    index_a: usize,
    index_b: usize,
) -> Result<mft::diff::DiffReport, String> {
    let p = std::path::Path::new(&path);
    let (meta_a, nodes_a) = mft::mfta::load_snapshot(p, index_a)?;
    let (meta_b, nodes_b) = mft::mfta::load_snapshot(p, index_b)?;
    mft::diff::diff_snapshots(&meta_a, &nodes_a, &meta_b, &nodes_b)
}

/// 两个快照之间各目录的子树占用增量
#[tauri::command]
async fn dir_deltas(
    path: String,
    index_a: usize,
    index_b: usize,
) -> Result<Vec<mft::diff::DirDelta>, String> {
    let p = std::path::Path::new(&path);
    let (meta_a, nodes_a) = mft::mfta::load_snapshot(p, index_a)?;
    let (meta_b, nodes_b) = mft::mfta::load_snapshot(p, index_b)?;
    mft::diff::dir_deltas(&meta_a, &nodes_a, &meta_b, &nodes_b)
}

/// 指定目录在各快照时点上的子树占用（时间线）。
/// async：逐快照解压加载，放异步运行时避免冻结 UI。
#[tauri::command]
async fn dir_timeline(
    path: String,
    dir_path: String,
    indices: Vec<usize>,
) -> Result<Vec<mft::diff::TimelinePoint>, String> {
    mft::diff::dir_timeline(std::path::Path::new(&path), &indices, &dir_path)
}

// ── 文件对话框（rfd）──

/// 弹出保存文件对话框，返回选定路径（用户取消则返回 None）
#[tauri::command]
async fn pick_save_path(default_name: String) -> Result<Option<String>, String> {
    let picked = rfd::FileDialog::new()
        .set_title("选择保存位置")
        .add_filter("MFT 快照库", &["mfta"])
        .set_file_name(&default_name)
        .save_file();
    Ok(picked.map(|p| p.to_string_lossy().into_owned()))
}

/// 弹出打开文件对话框（.mfta），返回选定路径
#[tauri::command]
async fn pick_open_path() -> Result<Option<String>, String> {
    let picked = rfd::FileDialog::new()
        .set_title("打开快照库")
        .add_filter("MFT 快照库", &["mfta"])
        .pick_file();
    Ok(picked.map(|p| p.to_string_lossy().into_owned()))
}

fn main() {
    let state = AppState::default();

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            scan_start,
            scan_cancel,
            scan_progress,
            get_dataset_info,
            release_dataset,
            get_root,
            get_children,
            get_top_files,
            get_chain,
            get_volume_stats,
            get_dir_pie,
            get_files_pie,
            reveal_in_explorer,
            open_dir,
            list_drives,
            export_text,
            snapshot_default_path,
            snapshot_list,
            open_library,
            new_library,
            capture_to_library,
            save_library,
            save_library_as,
            release_library,
            library_entry_dataset,
            diff_snapshots,
            dir_deltas,
            dir_timeline,
            pick_save_path,
            pick_open_path
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
