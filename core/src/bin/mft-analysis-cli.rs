use mft_analysis_core::{self as mft, mfta, query, Node, MFT_ROOT_REC};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{atomic::AtomicBool, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const HELP: &str = "MFT Analysis CLI (Windows)

  volume DRIVE
  scan DRIVE [--record ID] [--limit N]
  snapshots LIBRARY.mfta
  snapshot LIBRARY.mfta INDEX [--record ID] [--limit N]
  diff LIBRARY.mfta INDEX_A INDEX_B

Results are JSON on stdout. Errors go to stderr with a nonzero exit code.
scan reads a live NTFS volume and requires administrator privileges.
scan and snapshot show child entries and top files under the given record
(default root, limit 20, maximum 500). Snapshot indexes start at zero.";

fn drive_letter(input: &str) -> Result<char, String> {
    let input = input.strip_suffix(':').unwrap_or(input);
    if input.len() == 1 && input.as_bytes()[0].is_ascii_alphabetic() {
        Ok(input.as_bytes()[0].to_ascii_uppercase() as char)
    } else {
        Err("请输入单个盘符，如 C:".into())
    }
}

fn index(s: &str) -> Result<usize, String> {
    s.parse().map_err(|_| format!("无效的快照序号 {s}"))
}

struct View {
    record: u64,
    limit: usize,
}
impl View {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut record = None;
        let mut limit = None;
        for pair in args.chunks(2) {
            let [key, value] = pair else {
                return Err("选项缺少值".into());
            };
            match key.as_str() {
                "--record" if record.is_none() => {
                    record = Some(value.parse().map_err(|_| "无效记录号")?)
                }
                "--limit" if limit.is_none() => {
                    limit = Some(value.parse().map_err(|_| "无效条数")?)
                }
                _ => return Err(format!("未知或重复选项 {key}")),
            }
        }
        let limit = limit.unwrap_or(20);
        if !(1..=500).contains(&limit) {
            return Err("--limit 范围为 1 到 500".into());
        }
        Ok(Self {
            record: record.unwrap_or(MFT_ROOT_REC),
            limit,
        })
    }

    fn report(&self, nodes: &HashMap<u64, Node>, drive: char) -> Result<Value, String> {
        let node = nodes
            .get(&self.record)
            .ok_or_else(|| format!("记录 {} 不存在", self.record))?;
        let mut children: Vec<_> = node
            .children
            .iter()
            .filter_map(|id| nodes.get(id).map(|n| (id, n)))
            .collect();
        children.sort_unstable_by_key(|(id, n)| (std::cmp::Reverse(n.subtree_size), **id));
        let top = query::top_files(nodes, self.record, drive)?;
        let child_count = children.len();
        let children: Vec<_> = children
            .into_iter()
            .take(self.limit)
            .map(|(id, n)| {
                json!({
                    "record":id, "name":n.name, "is_dir":n.is_dir, "allocated_bytes":n.subtree_size
                })
            })
            .collect();
        let files: Vec<_> = top
            .files
            .into_iter()
            .take(self.limit)
            .map(|(path, bytes)| {
                json!({
                    "path":path, "allocated_bytes":bytes
                })
            })
            .collect();
        Ok(
            json!({"record":self.record, "path":query::get_path(nodes,self.record,drive),
            "records_in_volume":nodes.len(), "allocated_bytes_in_volume":nodes.values().map(|n|n.self_size).sum::<u64>(),
            "subtree_bytes":node.subtree_size, "total_children":child_count,"children":children,
            "top_files":files,"walk_truncated":top.truncated}),
        )
    }
}

fn run(args: &[String]) -> Result<Value, String> {
    match args {
        [cmd, drive] if cmd == "volume" => {
            let drive = drive_letter(drive)?;
            Ok(json!({"drive":drive, "bytes":query::volume_stats(drive)?}))
        }
        [cmd, drive, options @ ..] if cmd == "scan" => {
            let view = View::parse(options)?;
            let drive = drive_letter(drive)?;
            let handle = mft::open_volume(drive)?;
            let progress = Mutex::default();
            let limit = 8 * 1024u64.pow(3);
            let nodes = mft::scan_mft(handle, limit, &AtomicBool::new(false), &progress)?;
            let captured = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_millis() as u64;
            let p = progress.into_inner().unwrap();
            Ok(
                json!({"drive":drive,"captured_at_ms":captured,"mft_bytes_read":p.bytes_scanned,"scan_limit_bytes":limit,
                "possibly_partial":p.bytes_scanned < p.total_bytes || p.bytes_scanned == limit,
                "analysis":view.report(&nodes,drive)?}),
            )
        }
        [cmd, file] if cmd == "snapshots" => {
            let entries = mfta::list_snapshots(Path::new(file))?;
            Ok(
                json!({"snapshots":entries.iter().map(|e|json!({"index":e.index,"meta":e.meta})).collect::<Vec<_>>() }),
            )
        }
        [cmd, file, idx, options @ ..] if cmd == "snapshot" => {
            let view = View::parse(options)?;
            let idx = index(idx)?;
            let (meta, nodes) = mfta::load_snapshot(Path::new(file), idx)?;
            let drive = drive_letter(&meta.drive)?;
            Ok(json!({"index":idx,"meta":meta,"analysis":view.report(&nodes,drive)?}))
        }
        [cmd, file, a, b] if cmd == "diff" => {
            let path = Path::new(file);
            let (a, b) = (index(a)?, index(b)?);
            let (meta_a, nodes_a) = mfta::load_snapshot(path, a)?;
            let (meta_b, nodes_b) = mfta::load_snapshot(path, b)?;
            Ok(json!(mft::diff::diff_snapshots(
                &meta_a, &nodes_a, &meta_b, &nodes_b
            )?))
        }
        _ => Err("命令或参数无效，请运行 --help".into()),
    }
}

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [arg] if arg == "--help" || arg == "-h" || arg == "help") {
        println!("{HELP}");
        return std::process::ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(data) => {
            println!("{data}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", json!({"error":error}));
            std::process::ExitCode::FAILURE
        }
    }
}
