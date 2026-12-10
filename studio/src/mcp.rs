//! Local MCP endpoint. Each source query identifies its own drive or snapshot library.
use super::{entry_dto, mft, now_ms, top_files, Node, MFT_ROOT};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use mft::mfta::{MftaWriter, SnapshotEntry, SnapshotMeta};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct Connection {
    url: String,
    token: String,
}
struct Running {
    connection: Connection,
    stop: oneshot::Sender<()>,
    shared: Arc<Shared>,
}
#[derive(Default)]
pub struct Service(Mutex<Option<Running>>);
struct Shared {
    connection: Connection,
    stopped: AtomicBool,
    // One expensive query at a time and one loaded dataset per service.
    loaded: Mutex<Option<Loaded>>,
}
struct Loaded {
    id: String,
    drive: char,
    scan_meta: Option<SnapshotMeta>,
    nodes: HashMap<u64, Node>,
}

#[tauri::command]
pub fn mcp_status(state: tauri::State<Service>) -> Option<Connection> {
    state
        .0
        .lock()
        .unwrap()
        .as_ref()
        .map(|r| r.connection.clone())
}
#[tauri::command]
pub async fn mcp_start(state: tauri::State<'_, Service>, port: u16) -> Result<Connection, String> {
    start(&state, port).await
}

async fn start(state: &Service, port: u16) -> Result<Connection, String> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let connection = Connection {
        url: format!("http://{address}/mcp"),
        token: Uuid::new_v4().simple().to_string(),
    };
    let shared = Arc::new(Shared {
        connection: connection.clone(),
        stopped: AtomicBool::new(false),
        loaded: Mutex::new(None),
    });
    let app = Router::new()
        .route("/mcp", post(rpc))
        .layer(DefaultBodyLimit::max(32768))
        .layer(middleware::from_fn_with_state(shared.clone(), authorize))
        .with_state(shared.clone());
    let (stop, rx) = oneshot::channel();
    let mut running = state.0.lock().unwrap();
    if running.is_some() {
        return Err("服务已启动".into());
    }
    *running = Some(Running {
        connection: connection.clone(),
        stop,
        shared,
    });
    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(connection)
}
#[tauri::command]
pub fn mcp_stop(state: tauri::State<Service>) {
    if let Some(r) = state.0.lock().unwrap().take() {
        r.shared.stopped.store(true, Ordering::Release);
        let _ = r.stop.send(());
    }
}
async fn authorize(State(s): State<Arc<Shared>>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    if headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if s.stopped.load(Ordering::Acquire) || auth != Some(s.connection.token.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
fn catalog() -> Vec<Value> {
    let mut tools = Vec::new();
    let mut tool = |name, description, properties, required: &[&str]| {
        tools.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}))
    };
    tool(
        "list_drives",
        "List available Windows drive letters.",
        json!({}),
        &[],
    );
    let drive = json!({"drive":{"type":"string","pattern":"^[A-Za-z]:?$","description":"Windows drive letter, for example C:"}});
    tool(
        "volume_info",
        "Get current capacity, free and used bytes for a drive.",
        drive.clone(),
        &["drive"],
    );
    tool("scan_current", "Scan an NTFS drive. Returns a dataset ID, capture time and summary. Replaces the previous dataset.", drive, &["drive"]);
    tool(
        "list_libraries",
        "List .mfta files directly in a directory. Defaults to Documents/MFT-Analysis.",
        json!({"directory":{"type":"string","description":"Absolute Windows directory path"}}),
        &[],
    );
    let library_path =
        json!({"type":"string","description":"Absolute Windows path to a saved .mfta file"});
    tool(
        "create_library",
        "Create an empty .mfta in an existing directory. Fails if the file exists.",
        json!({"path":library_path}),
        &["path"],
    );
    tool("append_snapshot", "Save the current scan_current dataset to an existing library. Use the returned index, captured_at_ms and revision to identify the saved entry.",
        json!({"path":library_path,"dataset":{"type":"string"},"note":{"type":"string"}}), &["path","dataset"]);
    tool("delete_snapshot", "Permanently remove one snapshot and compact the library. Supply the identifiers from append_snapshot or a fresh list_snapshots result.",
        json!({"path":library_path,"index":{"type":"integer","minimum":0},"captured_at_ms":{"type":"integer","minimum":0},"revision":{"type":"string"}}),
        &["path","index","captured_at_ms","revision"]);
    tool(
        "list_snapshots",
        "List saved snapshots in a library.",
        json!({"path":library_path}),
        &["path"],
    );
    tool(
        "load_snapshot",
        "Load a listed snapshot from its library. Replaces the previous dataset.",
        json!({"path":library_path,"index":{"type":"integer","minimum":0},"captured_at_ms":{"type":"integer","minimum":0}}),
        &["path", "index", "captured_at_ms"],
    );
    for (name, description) in [("list_children", "List direct children by allocated bytes; use record IDs to drill down. Defaults to root."),("top_files","Rank files in this subtree by allocated bytes. Defaults to root.")] {
        let mut properties = json!({"dataset":{"type":"string"},"record":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100}});
        if name == "list_children" { properties["offset"] = json!({"type":"integer","minimum":0}); }
        tool(name, description, properties, &["dataset"]);
    }
    tools
}
async fn rpc(State(s): State<Arc<Shared>>, Json(req): Json<Value>) -> Response {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let fail = |code, msg: &str| {
        Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})).into_response()
    };
    let Some(method) = req["method"].as_str().filter(|_| req["jsonrpc"] == "2.0") else {
        return fail(-32600, "Invalid Request");
    };
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match method {
        "initialize" => {
            let requested = req["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = match requested {
                "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                _ => "2025-06-18",
            };
            json!({"protocolVersion":version,"serverInfo":{"name":"mft-analysis-studio","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":catalog()}),
        "tools/call" => {
            let Some(name) = req["params"]["name"].as_str() else {
                return fail(-32602, "Missing tool name");
            };
            let Some(schema) = catalog().into_iter().find(|t| t["name"] == name) else {
                return fail(-32602, "Unknown tool");
            };
            let args = req["params"]
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.as_object().is_some_and(|a| {
                a.keys()
                    .all(|k| schema["inputSchema"]["properties"].get(k).is_some())
            }) {
                return fail(-32602, "Invalid tool arguments");
            }
            let name = name.to_owned();
            match tokio::task::spawn_blocking(move || call(&s, &name, &args)).await {
                Ok(Ok(v)) => json!({"content":[{"type":"text","text":v.to_string()}]}),
                Ok(Err(e)) => json!({"isError":true,"content":[{"type":"text","text":e}]}),
                Err(_) => return fail(-32603, "Query worker failed"),
            }
        }
        _ => return fail(-32601, "Method not found"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
fn drive_arg(args: &Value) -> Result<char, String> {
    let input = args["drive"].as_str().ok_or("请传入盘符 drive，如 C:")?;
    let letter = input.strip_suffix(':').unwrap_or(input);
    match letter.as_bytes() {
        [c] if c.is_ascii_alphabetic() => Ok(c.to_ascii_uppercase() as char),
        _ => Err("无效盘符，请使用 A 至 Z 的单个盘符".into()),
    }
}

fn disk_path(value: &Value) -> Result<&Path, String> {
    use std::path::{Component, Prefix};
    let path = Path::new(value.as_str().ok_or("请传入绝对磁盘路径")?);
    let prefix = path.components().next();
    if path.is_absolute()
        && matches!(prefix, Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        Ok(path)
    } else {
        Err("请使用带盘符的绝对路径".into())
    }
}

fn is_library(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mfta"))
}

fn library_arg(args: &Value) -> Result<&Path, String> {
    let path = library_path(args)?;
    if !is_library(path) || !path.is_file() {
        return Err("请指定存在的 .mfta 文件".into());
    }
    Ok(path)
}

fn library_path(args: &Value) -> Result<&Path, String> {
    let path = disk_path(&args["path"])?;
    if !is_library(path)
        || path.components().any(
            |c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().contains(':')),
        )
    {
        return Err("请指定带盘符的 .mfta 文件路径".into());
    }
    Ok(path)
}

// Bind positional indices to a specific path and the complete ordered catalog.
fn revision(canonical: &Path, entries: &[SnapshotEntry]) -> Result<String, String> {
    let mut hash = Sha256::new();
    hash.update(canonical.as_os_str().as_encoded_bytes());
    for entry in entries {
        hash.update(entry.offset.to_le_bytes());
        hash.update(entry.end.to_le_bytes());
        serde_json::to_writer(&mut hash, &entry.meta).map_err(|e| e.to_string())?;
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn append_scan(path: &Path, ds: &Loaded, args: &Value) -> Result<Value, String> {
    let mut meta = ds
        .scan_meta
        .clone()
        .ok_or("请使用 scan_current 返回的实时扫描数据集")?;
    if let Some(note) = args.get("note") {
        meta.note = note.as_str().ok_or("note 必须是字符串")?.to_owned();
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    let mut writer = MftaWriter::open_append(&canonical)?;
    // Returning the existing receipt makes a retry after a lost response safe.
    let index = match writer.entries().iter().position(|e| e.meta == meta) {
        Some(index) => index,
        None => writer.append_snapshot(&meta, &ds.nodes)?,
    };
    Ok(
        json!({"path":path,"index":index,"captured_at_ms":meta.captured_at_ms,
        "entry":entry_dto(index,&meta),"revision":revision(&canonical,writer.entries())?}),
    )
}

fn remove_entry(path: &Path, args: &Value) -> Result<Value, String> {
    let index = args["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("请指定有效的 index")?;
    let entries = mft::mfta::list_snapshots(path)?;
    let current = revision(&path.canonicalize().map_err(|e| e.to_string())?, &entries)?;
    let entry = entries.get(index).ok_or("快照不存在，请重新列出库条目")?;
    if args["revision"].as_str() != Some(&current)
        || args["captured_at_ms"].as_u64() != Some(entry.meta.captured_at_ms)
    {
        return Err("快照库已变更或标识无效，请重新列出库条目".into());
    }
    let expected: Vec<_> = entries.into_iter().map(|e| e.meta).collect();
    mft::mfta::delete_snapshot(path, index, &expected)?;
    Ok(json!({"path":path,"deleted_index":index,"remaining_snapshots":expected.len()-1}))
}

fn list_libraries(args: &Value) -> Result<Value, String> {
    let directory = match args.get("directory") {
        Some(value) => disk_path(value)?.to_owned(),
        None => super::documents_dir()?.join("MFT-Analysis"),
    };
    let mut paths = Vec::<PathBuf>::new();
    match std::fs::read_dir(&directory) {
        Ok(entries) => {
            for entry in entries {
                let path = entry.map_err(|e| e.to_string())?.path();
                if is_library(&path) && path.is_file() {
                    paths.push(path);
                }
            }
        }
        Err(e) if args.get("directory").is_none() && e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("无法列出 {}: {e}", directory.display())),
    }
    paths.sort();
    Ok(json!({"directory":directory,"libraries":paths}))
}

fn call(s: &Shared, name: &str, args: &Value) -> Result<Value, String> {
    let mut loaded = s.loaded.try_lock().map_err(|_| "查询忙，请稍后重试")?;
    if s.stopped.load(Ordering::Acquire) {
        return Err("服务已停止".into());
    }
    if name == "list_drives" {
        return Ok(json!({"drives":super::list_drives()}));
    }
    if name == "list_libraries" {
        return list_libraries(args);
    }
    if name == "volume_info" {
        let drive = drive_arg(args)?;
        return Ok(
            json!({"drive":drive,"bytes":super::volume_stats(drive)?,"observed_at_ms":now_ms()}),
        );
    }
    if name == "list_snapshots" {
        let path = library_arg(args)?;
        let entries = mft::mfta::list_snapshots(path)?;
        return Ok(
            json!({"revision":revision(&path.canonicalize().map_err(|e| e.to_string())?,&entries)?,"snapshots":entries.iter().map(|e| entry_dto(e.index,&e.meta)).collect::<Vec<_>>()}),
        );
    }
    if name == "create_library" {
        let path = library_path(args)?;
        MftaWriter::create_new(path)?;
        return Ok(json!({"path":path,"snapshot_count":0}));
    }
    if name == "delete_snapshot" {
        return remove_entry(library_arg(args)?, args);
    }
    if name == "scan_current" || name == "load_snapshot" {
        let (drive, nodes, time, coverage, volume) = if name == "scan_current" {
            let drive = drive_arg(args)?;
            let handle = mft::open_volume(drive)?;
            let volume = (handle.info.volume_serial, handle.info.bytes_per_cluster);
            let progress = Mutex::new(mft::ScanProgress::default());
            let limit = 8 * 1024u64.pow(3);
            let nodes = mft::scan_mft(handle, limit, &s.stopped, &progress)?;
            let p = progress.into_inner().unwrap();
            if p.cancelled || s.stopped.load(Ordering::Acquire) {
                return Err("扫描已取消".into());
            }
            (
                drive,
                nodes,
                now_ms(),
                json!({"mft_bytes_read":p.bytes_scanned,"scan_limit_bytes":limit,"possibly_partial":p.bytes_scanned < p.total_bytes || p.bytes_scanned == limit}),
                Some(volume),
            )
        } else {
            let index = args["index"].as_u64().ok_or("缺少有效快照序号")? as usize;
            let (meta, nodes) = mft::mfta::load_snapshot(library_arg(args)?, index)?;
            if Some(meta.captured_at_ms) != args["captured_at_ms"].as_u64() {
                return Err("快照已变更，请重新列出".into());
            }
            (
                meta.drive.chars().next().unwrap_or('?'),
                nodes,
                meta.captured_at_ms,
                Value::Null,
                None,
            )
        };
        let total: u64 = nodes.values().map(|n| n.self_size).sum();
        let scan_meta = volume.map(|(volume_serial, bytes_per_cluster)| SnapshotMeta {
            volume_serial,
            bytes_per_cluster,
            drive: drive.to_string(),
            captured_at_ms: time,
            record_count: nodes.len() as u64,
            total_size: total,
            note: String::new(),
        });
        let id = Uuid::new_v4().to_string();
        let response = json!({"dataset":id,"drive":drive,"captured_at_ms":time,"records":nodes.len(),"allocated_bytes":total,"root_record":MFT_ROOT,"coverage":coverage});
        *loaded = Some(Loaded {
            id,
            drive,
            nodes,
            scan_meta,
        });
        return Ok(response);
    }
    let ds = loaded
        .as_ref()
        .filter(|ds| Some(ds.id.as_str()) == args["dataset"].as_str())
        .ok_or("请先扫描或重新加载快照")?;
    if name == "append_snapshot" {
        return append_scan(library_arg(args)?, ds, args);
    }
    let number = |key: &str, default| {
        args.get(key)
            .map(|v| v.as_u64().ok_or("参数必须是非负整数"))
            .unwrap_or(Ok(default))
    };
    let record = number("record", MFT_ROOT)?;
    let limit = number("limit", 20)? as usize;
    if !(1..=100).contains(&limit) {
        return Err("limit 必须在 1 到 100 之间".into());
    }
    if name == "top_files" {
        let result = top_files(&ds.nodes, record, ds.drive)?;
        return Ok(
            json!({"files":result.files.iter().take(limit).map(|(p,b)|json!({"path":p,"allocated_bytes":b})).collect::<Vec<_>>(),"walk_truncated":result.truncated}),
        );
    }
    let node = ds.nodes.get(&record).ok_or("记录不存在")?;
    let offset = number("offset", 0)? as usize;
    let mut rows: Vec<_> = node
        .children
        .iter()
        .filter_map(|id| ds.nodes.get(id).map(|n| (id, n)))
        .collect();
    rows.sort_unstable_by_key(|(id, n)| (std::cmp::Reverse(n.subtree_size), **id));
    Ok(
        json!({"total_children":rows.len(),"offset":offset,"children":rows.into_iter().skip(offset).take(limit).map(|(id,n)|json!({"record":id,"name":n.name,"is_dir":n.is_dir,"allocated_bytes":n.subtree_size})).collect::<Vec<_>>() }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn post(connection: &Connection, token: &str, msg: Value) -> (u16, Value) {
        let address = connection
            .url
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix("/mcp")
            .unwrap();
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let body = msg.to_string();
        write!(stream,"POST /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response.split_whitespace().nth(1).unwrap().parse().unwrap();
        (
            status,
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap_or(Value::Null),
        )
    }
    #[test]
    fn snapshot_write_lifecycle_over_http() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("临时 库.mfta");
            let service = Service::default();
            let conn = start(&service, 0).await.unwrap();
            let run = |name: &str, args: Value| -> Result<Value, String> {
                let (_, reply) = post(&conn, &conn.token, json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}));
                let result = &reply["result"];
                let text = result["content"][0]["text"].as_str().unwrap();
                if result["isError"] == true { return Err(text.into()); }
                Ok(serde_json::from_str(text).unwrap())
            };
            run("create_library", json!({"path":path})).unwrap();
            let nodes = HashMap::from([(MFT_ROOT,Node { parent:MFT_ROOT,is_dir:true,..Default::default() }),
                (90,Node { name:"test.bin".into(),parent:MFT_ROOT,self_size:4096,..Default::default() })]);
            let meta = SnapshotMeta { drive:"C".into(), captured_at_ms:123, bytes_per_cluster:4096, volume_serial:4321, record_count:2, total_size:4096, note:String::new() };
            // Supply the completed scan directly so this HTTP integration test runs without a raw-volume handle.
            let shared = service.0.lock().unwrap().as_ref().unwrap().shared.clone();
            *shared.loaded.lock().unwrap() = Some(Loaded { id:"live".into(), drive:'C', nodes, scan_meta:Some(meta.clone()) });
            let append = json!({"path":path,"dataset":"live","note":"integration test"});
            assert!(run("append_snapshot",json!({"path":path,"dataset":"stale"})).is_err());
            let first = run("append_snapshot", append.clone()).unwrap();
            assert_eq!(run("append_snapshot", append).unwrap()["index"],0);
            assert!(run("create_library", json!({"path":path})).is_err());
            assert_eq!(run("list_snapshots",json!({"path":path})).unwrap()["revision"], first["revision"]);
            let full_size = std::fs::metadata(&path).unwrap().len();
            let (stored, _) = mft::mfta::load_snapshot(&path,0).unwrap();
            assert_eq!(stored, SnapshotMeta { note:"integration test".into(), ..meta });
            let ids = json!({"path":path,"index":0,"captured_at_ms":123});
            let loaded = run("load_snapshot",ids.clone()).unwrap();
            let files = run("top_files",json!({"dataset":loaded["dataset"]})).unwrap();
            assert_eq!(files["files"][0]["allocated_bytes"],4096);
            assert!(run("append_snapshot",json!({"path":path,"dataset":loaded["dataset"]})).is_err());
            let mut delete = ids;
            delete["revision"] = json!("stale");
            assert!(run("delete_snapshot",delete.clone()).is_err());
            delete["revision"] = first["revision"].clone();
            assert_eq!(run("delete_snapshot",delete.clone()).unwrap()["remaining_snapshots"],0);
            assert!(run("delete_snapshot",delete).is_err());
            assert_eq!(run("list_snapshots",json!({"path":path})).unwrap()["snapshots"],json!([]));
            assert!(path.metadata().unwrap().len() < full_size);
        });
    }

    #[test]
    fn local_agent_can_discover_and_switch_sources() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("test.mfta");
            let nodes = HashMap::from([
                (
                    5,
                    Node {
                        parent: 5,
                        is_dir: true,
                        ..Default::default()
                    },
                ),
                (
                    10,
                    Node {
                        parent: 5,
                        name: "test.bin".into(),
                        self_size: 4096,
                        ..Default::default()
                    },
                ),
            ]);
            let meta = mft::mfta::SnapshotMeta {
                captured_at_ms: 42,
                drive: "C".into(),
                volume_serial: 1,
                bytes_per_cluster: 4096,
                record_count: 2,
                note: String::new(),
                total_size: 4096,
            };
            mft::mfta::MftaWriter::create(&path)
                .unwrap()
                .append_snapshot(&meta, &nodes)
                .unwrap();
            let state = Service::default();
            let c = start(&state, 0).await.unwrap();
            assert_eq!(post(&c, "wrong", json!({})).0, 401);
            let rpc = |method, params| {
                post(
                    &c,
                    &c.token,
                    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
                )
                .1
            };
            assert_eq!(
                rpc("initialize", json!({"protocolVersion":"2025-06-18"}))["result"]
                    ["protocolVersion"],
                "2025-06-18"
            );
            assert_eq!(
                rpc("tools/list", json!({}))["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .len(),
                11
            );
            let query = |name, args| -> Value {
                let res = rpc("tools/call", json!({"name":name,"arguments":args}));
                serde_json::from_str(res["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
            };
            assert!(query("list_drives", json!({}))["drives"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d == "C"));
            assert_eq!(
                query("list_libraries", json!({"directory":temp.path()}))["libraries"],
                json!([path])
            );
            for (name, args) in [
                ("volume_info", json!({})),
                ("scan_current", json!({"drive":"C:/invalid"})),
                ("list_snapshots", json!({"path":"relative.mfta"})),
            ] {
                assert_eq!(
                    rpc("tools/call", json!({"name":name,"arguments":args}))["result"]["isError"],
                    true
                );
            }
            assert!(
                query("volume_info", json!({"drive":"c:"}))["bytes"]["total"]
                    .as_u64()
                    .unwrap()
                    > 0
            );
            assert_eq!(
                query("list_snapshots", json!({"path":path}))["snapshots"][0]["captured_at_ms"],
                42
            );
            let ds = query(
                "load_snapshot",
                json!({"path":path,"index":0,"captured_at_ms":42}),
            );
            let args = json!({"dataset":ds["dataset"]});
            assert_eq!(
                query("list_children", args.clone())["children"][0]["name"],
                "test.bin"
            );
            assert_eq!(
                query("top_files", args)["files"][0]["allocated_bytes"],
                4096
            );
            let second = temp.path().join("第二个 库.MFTA");
            let mut meta = meta;
            meta.captured_at_ms = 84;
            mft::mfta::MftaWriter::create(&second)
                .unwrap()
                .append_snapshot(&meta, &nodes)
                .unwrap();
            assert_eq!(
                query("list_snapshots", json!({"path":second}))["snapshots"][0]["captured_at_ms"],
                84
            );
            let next = query(
                "load_snapshot",
                json!({"path":second,"index":0,"captured_at_ms":84}),
            );
            assert_ne!(next["dataset"], ds["dataset"]);
        });
    }
}
