//! .mfta 快照容器：在一个文件内保存多个 MFT 快照，支持追加写入。
//!
//! 文件布局：
//! ```text
//! [文件头]   "MFTA" + 格式版本 u16
//! [快照块]*  "SNAP" + 元数据JSON长度u32 + 元数据JSON
//!            + 原始长度u64 + 压缩长度u64 + zstd 压缩的记录表
//! [尾部索引] N * (块偏移u64 + 元数据JSON长度u32 + 元数据JSON)
//!            + "MFTAIDX1" + 索引总长u32
//! ```
//!
//! 崩溃安全：索引始终写在文件末尾。追加时先截掉旧索引，写完新块后重写索引；
//! 若写块途中崩溃，旧索引仍有效，残留的未索引块会在下次追加时被顺序扫描重建
//! 索引时跳过（其起点处 magic 不是 "SNAP" 或数据不完整即停止）。
//!
//! 记录表为紧凑二进制（每条：记录号 u64、USN 序列号 u16、父记录号 u64、
//! 父序列号 u16、is_dir u8、名字长度 u16、名字 UTF-8、占用字节 u64），
//! 不存 children 与 subtree_size —— 加载后由 parent 重建，与扫描时的做法一致。

use crate::{Node, compute_subtree_sizes};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};

const MAGIC: &[u8; 4] = b"MFTA";
const BLOCK_MAGIC: &[u8; 4] = b"SNAP";
const INDEX_MAGIC: &[u8; 8] = b"MFTAIDX1";
const HEADER_SIZE: u64 = 6;
pub const FORMAT_VERSION: u16 = 1;
const ZSTD_LEVEL: i32 = 6;

/// 一个快照的元数据（JSON 存于块头与索引中）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    /// 快照采集时间（Unix 毫秒）
    pub captured_at_ms: u64,
    /// 盘符（如 "C"）
    pub drive: String,
    /// 卷序列号（Boot Sector 0x48）。0 = 未知（旧格式/手工构造）
    pub volume_serial: u64,
    /// 每簇字节数
    pub bytes_per_cluster: u64,
    /// 有效记录数
    pub record_count: u64,
    /// 用户备注
    #[serde(default)]
    pub note: String,
    /// 全部记录自身大小之和（卷总占用近似值）。0 = 旧格式快照未记录
    #[serde(default)]
    pub total_size: u64,
}

/// 索引中的一条快照目录项
#[derive(Debug, Clone)]
pub struct SnapshotEntry {
    pub index: usize,
    /// 快照块在文件中的起始偏移
    pub offset: u64,
    /// 快照块的结束偏移（下一个块/索引的起点）
    pub end: u64,
    pub meta: SnapshotMeta,
}

// ── 记录表编解码 ──

fn encode_records(nodes: &HashMap<u64, Node>) -> Vec<u8> {
    // 按记录号排序：编码确定，zstd 压缩率也更稳定
    let mut keys: Vec<u64> = nodes.keys().copied().collect();
    keys.sort_unstable();
    let mut out = Vec::with_capacity(keys.len() * 44);
    out.extend_from_slice(&(keys.len() as u64).to_le_bytes());
    for rec in keys {
        let n = &nodes[&rec];
        out.extend_from_slice(&rec.to_le_bytes());
        out.extend_from_slice(&n.seq.to_le_bytes());
        out.extend_from_slice(&n.parent.to_le_bytes());
        out.extend_from_slice(&n.parent_seq.to_le_bytes());
        out.push(u8::from(n.is_dir));
        let name = n.name.as_bytes();
        // 名字超长时截断（MFT 名字上限 255 个 UTF-16 码元，UTF-8 最长 765 字节，
        // u16 容量绰绰有余；此处防御性截断只为保证格式不变量）
        let take = name.len().min(u16::MAX as usize);
        out.extend_from_slice(&(take as u16).to_le_bytes());
        out.extend_from_slice(&name[..take]);
        out.extend_from_slice(&n.self_size.to_le_bytes());
    }
    out
}

fn decode_records(data: &[u8]) -> Result<HashMap<u64, Node>, String> {
    if data.len() < 8 {
        return Err("快照数据损坏：长度不足".into());
    }
    let count = u64::from_le_bytes(data[0..8].try_into().unwrap()) as usize;
    let mut nodes = HashMap::with_capacity(count);
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 28 > data.len() {
            return Err("快照数据损坏：记录截断".into());
        }
        let rec = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
        let seq = u16::from_le_bytes(data[pos + 8..pos + 10].try_into().unwrap());
        let parent = u64::from_le_bytes(data[pos + 10..pos + 18].try_into().unwrap());
        let parent_seq = u16::from_le_bytes(data[pos + 18..pos + 20].try_into().unwrap());
        let is_dir = data[pos + 20] != 0;
        let name_len =
            u16::from_le_bytes(data[pos + 21..pos + 23].try_into().unwrap()) as usize;
        pos += 23;
        if pos + name_len + 8 > data.len() {
            return Err("快照数据损坏：名字截断".into());
        }
        let name = String::from_utf8_lossy(&data[pos..pos + name_len]).into_owned();
        pos += name_len;
        let self_size = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
        pos += 8;
        nodes.insert(
            rec,
            Node {
                parent,
                seq,
                parent_seq,
                name,
                self_size,
                is_dir,
                ..Default::default()
            },
        );
    }
    Ok(nodes)
}

/// 由 parent 重建 children 与 subtree_size（与 scan_mft 收尾逻辑一致）
fn rebuild_tree(mut nodes: HashMap<u64, Node>) -> HashMap<u64, Node> {
    let mut parent_map: HashMap<u64, Vec<u64>> = HashMap::new();
    for (&rec, n) in nodes.iter() {
        // 排除父引用自环（根目录 "." 名等），否则根会挂成自己的子节点
        if rec != n.parent {
            parent_map.entry(n.parent).or_default().push(rec);
        }
    }
    let updates: Vec<(u64, Vec<u64>)> = parent_map
        .into_iter()
        .filter(|(k, _)| nodes.contains_key(k))
        .collect();
    for (rec, kids) in updates {
        if let Some(n) = nodes.get_mut(&rec) {
            n.children = kids;
        }
    }
    compute_subtree_sizes(&mut nodes);
    nodes
}

// ── 索引读写 ──

fn write_index(file: &mut File, entries: &[SnapshotEntry]) -> Result<(), String> {
    let mut idx = Vec::new();
    for e in entries {
        let mj = serde_json::to_vec(&e.meta).map_err(|err| format!("元数据序列化失败: {}", err))?;
        idx.extend_from_slice(&e.offset.to_le_bytes());
        idx.extend_from_slice(&(mj.len() as u32).to_le_bytes());
        idx.extend_from_slice(&mj);
    }
    idx.extend_from_slice(INDEX_MAGIC);
    idx.extend_from_slice(&((idx.len() + 4) as u32).to_le_bytes());
    file.write_all(&idx).map_err(|e| format!("写入索引失败: {}", e))?;
    file.flush().map_err(|e| format!("刷新文件失败: {}", e))?;
    Ok(())
}

/// 尝试从文件末尾读取索引。返回 None 表示索引缺失/损坏（需顺序扫描重建）。
fn read_index(file: &mut File) -> Result<Option<Vec<(u64, SnapshotMeta)>>, String> {
    let file_len = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    if file_len < HEADER_SIZE + 12 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(file_len - 4))
        .map_err(|e| e.to_string())?;
    let mut b4 = [0u8; 4];
    file.read_exact(&mut b4).map_err(|e| e.to_string())?;
    let total = u32::from_le_bytes(b4) as u64;
    if total < 12 || total > file_len - HEADER_SIZE {
        return Ok(None);
    }
    let start = file_len - total;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; total as usize];
    file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    if &buf[buf.len() - 12..buf.len() - 4] != INDEX_MAGIC {
        return Ok(None);
    }
    let entries_end = buf.len() - 12;
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos + 12 <= entries_end {
        let offset = u64::from_le_bytes(buf[pos..pos + 8].try_into().unwrap());
        let mlen = u32::from_le_bytes(buf[pos + 8..pos + 12].try_into().unwrap()) as usize;
        pos += 12;
        if pos + mlen > entries_end {
            return Err(".mfta 索引损坏".into());
        }
        let meta: SnapshotMeta = serde_json::from_slice(&buf[pos..pos + mlen])
            .map_err(|e| format!(".mfta 索引元数据损坏: {}", e))?;
        pos += mlen;
        out.push((offset, meta));
    }
    Ok(Some(out))
}

/// 读取某块头中的压缩长度，推算块结束偏移。
/// 块布局：SNAP(4) meta_len(4) meta raw_len(8) comp_len(8) zstd
fn read_block_end(file: &mut File, offset: u64) -> Option<u64> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic).ok()?;
    if &magic != BLOCK_MAGIC { return None; }
    let mut b4 = [0u8; 4];
    file.read_exact(&mut b4).ok()?;
    let meta_len = u32::from_le_bytes(b4) as u64;
    let length_at = offset.checked_add(16 + meta_len)?;
    file.seek(SeekFrom::Start(length_at))
        .ok()?;
    let mut b8 = [0u8; 8];
    file.read_exact(&mut b8).ok()?;
    let comp_len = u64::from_le_bytes(b8);
    length_at.checked_add(8)?.checked_add(comp_len)
}

/// 顺序扫描所有快照块，重建索引（索引缺失/损坏时的兜底）。
fn scan_blocks(file: &mut File) -> Result<Vec<(u64, SnapshotMeta)>, String> {
    let file_len = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut pos = HEADER_SIZE;
    while pos + 40 <= file_len {
        file.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        let mut magic = [0u8; 4];
        if file.read_exact(&mut magic).is_err() || &magic != BLOCK_MAGIC {
            break;
        }
        let mut b4 = [0u8; 4];
        if file.read_exact(&mut b4).is_err() {
            break;
        }
        let meta_len = u32::from_le_bytes(b4) as u64;
        if pos + 8 + meta_len + 16 > file_len {
            break;
        }
        let mut mj = vec![0u8; meta_len as usize];
        if file.read_exact(&mut mj).is_err() {
            break;
        }
        let meta: SnapshotMeta = match serde_json::from_slice(&mj) {
            Ok(m) => m,
            Err(_) => break,
        };
        let mut b8 = [0u8; 8];
        if file.read_exact(&mut b8).is_err() {
            break;
        }
        let _raw_len = u64::from_le_bytes(b8);
        if file.read_exact(&mut b8).is_err() {
            break;
        }
        let comp_len = u64::from_le_bytes(b8);
        let next = pos + 8 + meta_len + 16 + comp_len;
        if next > file_len {
            break;
        }
        out.push((pos, meta));
        pos = next;
    }
    Ok(out)
}

fn collect_entries(file: &mut File) -> Result<Vec<SnapshotEntry>, String> {
    let raw = match read_index(file)? {
        Some(list) => list,
        None => scan_blocks(file)?,
    };
    let mut out = Vec::with_capacity(raw.len());
    for (i, (offset, meta)) in raw.into_iter().enumerate() {
        let end = read_block_end(file, offset)
            .ok_or_else(|| format!("快照 {} 的块头损坏", i))?;
        out.push(SnapshotEntry {
            index: i,
            offset,
            end,
            meta,
        });
    }
    Ok(out)
}

fn check_header(file: &mut File) -> Result<(), String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut head = [0u8; 6];
    file.read_exact(&mut head)
        .map_err(|_| "文件太小，不是有效的 .mfta 文件".to_string())?;
    if &head[0..4] != MAGIC {
        return Err("不是有效的 .mfta 文件".into());
    }
    let version = u16::from_le_bytes([head[4], head[5]]);
    if version > FORMAT_VERSION {
        return Err(format!(
            ".mfta 格式版本过新（文件 v{}，本程序支持 v{}），请升级程序",
            version, FORMAT_VERSION
        ));
    }
    Ok(())
}

// ── 写入端 ──

/// .mfta 写入器：create 新建空文件，open_append 打开已有文件继续追加。
pub struct MftaWriter {
    file: File,
    entries: Vec<SnapshotEntry>,
}

impl MftaWriter {
    /// 新建 .mfta 文件（覆盖同名文件）
    pub fn create(path: &Path) -> Result<Self, String> {
        Self::initialize(path, false)
    }

    /// Atomically reserve the new library name, including against other Studio instances.
    pub fn create_new(path: &Path) -> Result<Self, String> {
        Self::initialize(path, true)
    }

    fn initialize(path: &Path, exclusive_name: bool) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .create_new(exclusive_name)
            .create(!exclusive_name)
            .truncate(!exclusive_name)
            .open(path)
            .map_err(|e| format!("无法创建 {}: {}", path.display(), e))?;
        file.write_all(MAGIC)
            .and_then(|_| file.write_all(&FORMAT_VERSION.to_le_bytes()))
            .map_err(|e| format!("写入文件头失败: {}", e))?;
        write_index(&mut file, &[])?;
        Ok(Self {
            file,
            entries: Vec::new(),
        })
    }

    /// 打开已有 .mfta 文件准备追加。索引缺失/损坏时自动顺序扫描重建。
    pub fn open_append(path: &Path) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)
            .map_err(|e| format!("无法打开 {}: {}", path.display(), e))?;
        check_header(&mut file)?;
        let entries = collect_entries(&mut file)?;
        Ok(Self { file, entries })
    }

    pub fn entries(&self) -> &[SnapshotEntry] {
        &self.entries
    }

    /// 追加一个快照。返回其索引号。
    /// 同一文件不允许混存不同卷的快照（volume_serial 已知时校验）。
    pub fn append_snapshot(
        &mut self,
        meta: &SnapshotMeta,
        nodes: &HashMap<u64, Node>,
    ) -> Result<usize, String> {
        if let Some(prev) = self.entries.first() {
            if prev.meta.volume_serial != 0
                && meta.volume_serial != 0
                && prev.meta.volume_serial != meta.volume_serial
            {
                return Err(format!(
                    "该文件保存的是卷 {}（序列号 0x{:016X}）的快照，不能混入其他卷",
                    prev.meta.drive, prev.meta.volume_serial
                ));
            }
        }

        // 截掉尾部旧索引，把新块写到数据区末尾
        let data_end = self
            .entries
            .last()
            .map(|e| e.end)
            .unwrap_or(HEADER_SIZE);
        self.file
            .set_len(data_end)
            .map_err(|e| format!("截断旧索引失败: {}", e))?;
        self.file
            .seek(SeekFrom::Start(data_end))
            .map_err(|e| e.to_string())?;

        let mut m = meta.clone();
        m.record_count = nodes.len() as u64;
        let payload = encode_records(nodes);
        let compressed = zstd::bulk::compress(&payload, ZSTD_LEVEL)
            .map_err(|e| format!("zstd 压缩失败: {}", e))?;

        let mj = serde_json::to_vec(&m).map_err(|e| format!("元数据序列化失败: {}", e))?;
        let mut block = Vec::with_capacity(8 + mj.len() + 16 + compressed.len());
        block.extend_from_slice(BLOCK_MAGIC);
        block.extend_from_slice(&(mj.len() as u32).to_le_bytes());
        block.extend_from_slice(&mj);
        block.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        block.extend_from_slice(&(compressed.len() as u64).to_le_bytes());
        block.extend_from_slice(&compressed);

        self.file
            .write_all(&block)
            .map_err(|e| format!("写入快照块失败: {}", e))?;
        self.file
            .flush()
            .map_err(|e| format!("刷新文件失败: {}", e))?;

        let entry = SnapshotEntry {
            index: self.entries.len(),
            offset: data_end,
            end: data_end + block.len() as u64,
            meta: m,
        };
        self.entries.push(entry);
        write_index(&mut self.file, &self.entries)?;
        Ok(self.entries.len() - 1)
    }
}

// ── 读取端 ──

/// Compact a saved library. Check the caller's listing before using a positional index.
pub fn delete_snapshot(path: &Path, index: usize, expected: &[SnapshotMeta]) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    // Deny concurrent writers, including another compactor, until the replace commits.
    let mut src = OpenOptions::new().read(true).write(true).share_mode(1 | 4).open(path).map_err(io)?;
    check_header(&mut src)?;
    let raw = read_index(&mut src)?.ok_or("索引不完整，已取消删除")?;
    if !raw.iter().map(|(_, m)| m).eq(expected) { return Err("库已变更，请重新打开".into()); }
    if index >= raw.len() { return Err("快照序号越界".into()); }
    let index_start = {
        src.seek(SeekFrom::End(-4)).map_err(io)?;
        let mut len = [0; 4];
        src.read_exact(&mut len).map_err(io)?;
        src.metadata().map_err(io)?.len() - u32::from_le_bytes(len) as u64
    };
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(io)?;
    src.rewind().map_err(io)?;
    std::io::copy(&mut (&mut src).take(HEADER_SIZE), temp.as_file_mut()).map_err(io)?;
    let mut entries = Vec::new();
    let mut next = HEADER_SIZE;
    for (i, (offset, meta)) in raw.into_iter().enumerate() {
        let end = read_block_end(&mut src, offset).ok_or("快照块头损坏")?;
        if offset != next || end > index_start { return Err("快照块边界损坏".into()); }
        next = end;
        if i == index { continue; }
        let dst = temp.as_file_mut();
        let start = dst.stream_position().map_err(io)?;
        src.seek(SeekFrom::Start(offset)).map_err(io)?;
        let copied = std::io::copy(&mut (&mut src).take(end - offset), dst).map_err(io)?;
        if copied != end - offset { return Err("快照块被截断".into()); }
        entries.push(SnapshotEntry { index: entries.len(), offset: start, end: start + copied, meta });
    }
    if next != index_start { return Err("索引未覆盖全部快照，已取消删除".into()); }
    write_index(temp.as_file_mut(), &entries)?;
    temp.as_file().sync_all().map_err(io)?;
    let temp_path = temp.into_temp_path();
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
    // ReplaceFileW preserves the original file's ACL; never unlink the original first.
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(original: *const u16, replacement: *const u16, backup: *const u16,
            flags: u32, exclude: *mut std::ffi::c_void, reserved: *mut std::ffi::c_void) -> i32;
    }
    let replaced = unsafe { ReplaceFileW(wide(path).as_ptr(), wide(&temp_path).as_ptr(), std::ptr::null(),
        0, std::ptr::null_mut(), std::ptr::null_mut()) };
    if replaced == 0 { return Err(format!("替换快照库失败: {}", std::io::Error::last_os_error())); }
    Ok(())
}

/// 列出 .mfta 文件中的所有快照（只读索引，不加载记录）
pub fn list_snapshots(path: &Path) -> Result<Vec<SnapshotEntry>, String> {
    let mut file =
        File::open(path).map_err(|e| format!("无法打开 {}: {}", path.display(), e))?;
    check_header(&mut file)?;
    collect_entries(&mut file)
}

/// 加载第 index 个快照，返回其元数据与重建好目录树的记录表
pub fn load_snapshot(
    path: &Path,
    index: usize,
) -> Result<(SnapshotMeta, HashMap<u64, Node>), String> {
    let mut file =
        File::open(path).map_err(|e| format!("无法打开 {}: {}", path.display(), e))?;
    check_header(&mut file)?;
    let entries = collect_entries(&mut file)?;
    let e = entries
        .get(index)
        .ok_or_else(|| format!("快照序号 {} 越界（共 {} 个）", index, entries.len()))?;

    let block_len = (e.end - e.offset) as usize;
    file.seek(SeekFrom::Start(e.offset))
        .map_err(|err| err.to_string())?;
    let mut block = vec![0u8; block_len];
    file.read_exact(&mut block)
        .map_err(|err| format!("读取快照块失败: {}", err))?;

    let meta_len = u32::from_le_bytes(block[4..8].try_into().unwrap()) as usize;
    let at = 8 + meta_len;
    let raw_len = u64::from_le_bytes(block[at..at + 8].try_into().unwrap()) as usize;
    let comp_len = u64::from_le_bytes(block[at + 8..at + 16].try_into().unwrap()) as usize;
    let payload = zstd::bulk::decompress(&block[at + 16..at + 16 + comp_len], raw_len)
        .map_err(|e| format!("zstd 解压失败: {}", e))?;
    let nodes = decode_records(&payload)?;
    Ok((e.meta.clone(), rebuild_tree(nodes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MFT_ROOT_REC;

    fn dir(rec: u64, parent: u64, name: &str, self_size: u64) -> (u64, Node) {
        (
            rec,
            Node {
                parent,
                seq: 1,
                name: name.to_owned(),
                self_size,
                is_dir: true,
                ..Default::default()
            },
        )
    }

    fn file(rec: u64, parent: u64, name: &str, size: u64) -> (u64, Node) {
        (
            rec,
            Node {
                parent,
                seq: 7,
                name: name.to_owned(),
                self_size: size,
                is_dir: false,
                ..Default::default()
            },
        )
    }

    fn sample_nodes() -> HashMap<u64, Node> {
        HashMap::from([
            (MFT_ROOT_REC, Node { parent: MFT_ROOT_REC, ..Default::default() }),
            dir(10, MFT_ROOT_REC, "Users", 0),
            dir(20, 10, "alice", 0),
            file(30, 20, "a.txt", 100),
            file(31, 20, "b.bin", 4096),
        ])
    }

    fn meta(at_ms: u64) -> SnapshotMeta {
        SnapshotMeta {
            captured_at_ms: at_ms,
            drive: "C".into(),
            volume_serial: 0x1234,
            bytes_per_cluster: 4096,
            record_count: 0,
            total_size: 0,
            note: String::new(),
        }
    }

    #[test]
    fn roundtrip_and_append() {
        let dir = std::env::temp_dir().join(format!("mfta-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mfta");

        let mut nodes2 = sample_nodes();
        // 第二个快照：a.txt 变大，多了 c.log
        nodes2.get_mut(&30).unwrap().self_size = 900;
        nodes2.insert(32, file(32, 20, "c.log", 64).1);

        let mut w = MftaWriter::create(&path).unwrap();
        w.append_snapshot(&meta(1000), &sample_nodes()).unwrap();
        w.append_snapshot(&meta(2000), &nodes2).unwrap();
        assert_eq!(w.entries().len(), 2);
        drop(w);

        // 追加打开：索引应可读
        let mut w = MftaWriter::open_append(&path).unwrap();
        assert_eq!(w.entries().len(), 2);
        w.append_snapshot(&meta(3000), &sample_nodes()).unwrap();
        drop(w);

        let list = list_snapshots(&path).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].meta.captured_at_ms, 2000);
        assert_eq!(list[1].meta.record_count, 6);
        assert_eq!(list[2].meta.record_count, 5);

        // 加载并校验树重建（20 的子树 = 100 + 4096）
        let (m, nodes) = load_snapshot(&path, 0).unwrap();
        assert_eq!(m.captured_at_ms, 1000);
        assert_eq!(nodes[&20].subtree_size, 4196);
        assert_eq!(nodes[&30].name, "a.txt");
        assert_eq!(nodes[&20].children.len(), 2);
        let (_, nodes1) = load_snapshot(&path, 1).unwrap();
        assert_eq!(nodes1[&20].subtree_size, 900 + 4096 + 64);

        std::fs::remove_file(&path).ok();
        std::fs::remove_dir(&dir).ok();
    }

    #[test]
    fn append_recovers_after_crash() {
        let dir = std::env::temp_dir().join(format!("mfta-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mfta");

        let mut w = MftaWriter::create(&path).unwrap();
        w.append_snapshot(&meta(1000), &sample_nodes()).unwrap();
        drop(w);

        // 模拟"追加中途崩溃"：先截掉尾部索引（append_snapshot 追加前会做的
        // 第一步），随后写了一个裸块但没来得及写新索引
        let list = list_snapshots(&path).unwrap();
        let data_end = list[0].end;
        {
            use std::io::Write as _;
            let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.set_len(data_end).unwrap();

            let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            let nodes2 = sample_nodes();
            let payload = encode_records(&nodes2);
            let compressed = zstd::bulk::compress(&payload, ZSTD_LEVEL).unwrap();
            let mj = serde_json::to_vec(&meta(2000)).unwrap();
            let mut block = Vec::new();
            block.extend_from_slice(BLOCK_MAGIC);
            block.extend_from_slice(&(mj.len() as u32).to_le_bytes());
            block.extend_from_slice(&mj);
            block.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            block.extend_from_slice(&(compressed.len() as u64).to_le_bytes());
            block.extend_from_slice(&compressed);
            f.write_all(&block).unwrap();
        }

        // 索引缺失 → 顺序扫描应发现 2 个块
        let mut w = MftaWriter::open_append(&path).unwrap();
        assert_eq!(w.entries().len(), 2);
        w.append_snapshot(&meta(3000), &sample_nodes()).unwrap();
        drop(w);

        let list = list_snapshots(&path).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].meta.captured_at_ms, 2000);

        std::fs::remove_file(&path).ok();
        std::fs::remove_dir(&dir).ok();
    }

    #[test]
    fn delete_compacts_and_preserves_other_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("历史.mfta");
        let mut w = MftaWriter::create(&path).unwrap();
        for time in [1, 2, 3] { w.append_snapshot(&meta(time), &sample_nodes()).unwrap(); }
        let listed: Vec<_> = w.entries().iter().map(|e| e.meta.clone()).collect();
        assert!(delete_snapshot(&path, 1, &listed).is_err()); // writer still active
        drop(w);
        let before = std::fs::read(&path).unwrap();
        assert!(delete_snapshot(&path, 3, &listed).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        delete_snapshot(&path, 1, &listed).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() < before.len() as u64);
        for (i, time) in [1, 3].into_iter().enumerate() {
            let (m, n) = load_snapshot(&path, i).unwrap();
            assert_eq!(m.captured_at_ms, time);
            assert_eq!(n[&20].subtree_size, 4196);
        }
        assert!(delete_snapshot(&path, 1, &listed).is_err()); // stale indexes
        MftaWriter::open_append(&path).unwrap().append_snapshot(&meta(4), &sample_nodes()).unwrap();
    }

    #[test]
    fn cross_volume_rejected() {
        let dir = std::env::temp_dir().join(format!("mfta-vol-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mfta");
        let mut w = MftaWriter::create(&path).unwrap();
        w.append_snapshot(&meta(1000), &sample_nodes()).unwrap();
        let mut other = meta(2000);
        other.volume_serial = 0x9999;
        assert!(w.append_snapshot(&other, &sample_nodes()).is_err());
        drop(w);
        std::fs::remove_file(&path).ok();
        std::fs::remove_dir(&dir).ok();
    }
}

