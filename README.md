# MFT Analysis

[中文](#中文) · [English](#english) · [GitHub Releases](https://github.com/DavidNiteas/MFT-Analysis/releases/latest)

## 中文

MFT Analysis 读取 Windows NTFS 卷的主文件表（MFT），按实际分配空间统计目录和文件的占用。可以在桌面端查看目录树，通过 CLI 获取 JSON，或让本机 agent 通过 MCP 查询磁盘并管理历史快照。

### 下载与权限

从发布页的 **Assets** 下载需要的 Windows x64 程序。[下载最新版本](https://github.com/DavidNiteas/MFT-Analysis/releases/latest)

| 程序 | 用途 | 运行条件 |
| --- | --- | --- |
| `mft-analysis-studio.exe` | 桌面分析、快照管理、本机 MCP 服务 | Windows 10/11，WebView2 Runtime，前端已嵌入 exe |
| `mft-analysis-cli.exe` | 从 PowerShell 或脚本查询磁盘、读取和比较快照 | 可独立运行 |

实时扫描 NTFS 需要提升**执行扫描的进程**的权限。桌面和 MCP 扫描时，以管理员身份启动 Studio。CLI 扫描时，从管理员终端执行 `scan`。查询容量和读取已有库只需要相应的读取权限，修改库还需要目标目录的写入权限。

### 桌面分析与快照

- **MFT 扫描**。在新标签页选盘并扫描，按占用展开目录、查看大文件、空间饼图和扫描进度。支持并行扫描多个卷、切换语言与主题，以及导出目录树文本和 CSV。
- **快照库分析**。新建库时选择盘符并保存首份扫描。在已有库中，「扫描当前」先将结果加入会话，点击「保存」追加到磁盘。勾选两个快照可比较新增、删除、移动或重命名、重建和大小变化。右键目录或文件可查看占用时间线。
- **回收库空间**。勾选一个条目并确认删除。删除已保存的快照时，会在同目录复制保留的压缩块、重建索引并替换原库。需要足够的临时空间。删除后序号会顺移，删完最后一条会留下可继续使用的空库。

`.mfta` 保存文件名、父子关系和分配字节数等元数据。快照属于同一个卷，已知卷序列号不一致时会拒绝追加。扫描期间磁盘仍可能变化。硬链接按记录计一次，稀疏和压缩文件按实际分配统计，未归属记录与保留空间会影响与系统已用量的对账。

### PowerShell 快速开始

在下载 CLI 的目录中运行。库文件名和快照序号按实际结果替换。

```powershell
.\mft-analysis-cli.exe volume C:
.\mft-analysis-cli.exe scan C: --limit 10
.\mft-analysis-cli.exe snapshots '.\history.mfta'
.\mft-analysis-cli.exe snapshot '.\history.mfta' 0 --limit 10
.\mft-analysis-cli.exe diff '.\history.mfta' 0 1
```

命令成功时向标准输出写 JSON，失败时向标准错误写错误并返回非零退出码。`scan` 和 `snapshot` 默认从根目录查看前 20 项，`--limit` 支持 1–500。将 `analysis.children[].record` 传给 `--record` 可查询子树。库中快照从 0 开始编号。

### 从 agent 连接 MCP

1. 打开 Studio 左侧 **MCP** 页，选择端口并启动服务。
2. 在本机 agent 中添加 **Streamable HTTP** 服务，填入页面显示的 URL（默认 `http://127.0.0.1:8765/mcp`）。将页面上的令牌用于 `Authorization: Bearer <token>`。停止并重启服务后，使用新令牌。
3. agent 按调用传入盘符或库路径。持有令牌的客户端能以 Studio 的权限读取分析结果、写入库和永久删除快照。服务监听本机回环地址。

**保存一次扫描并读回**。先调用 `scan_current` 并保留返回的 `dataset`。在已有目录用 `create_library` 新建库，或直接选已有库，然后调用 `append_snapshot(path, dataset)`。用返回的 `path`、`index` 和 `captured_at_ms` 调用 `load_snapshot`，再把新返回的 `dataset` 交给 `list_children` 或 `top_files`。同一服务只保留一个数据集，下一次扫描或加载会替换上一次结果。

需要删除时，再向 `delete_snapshot` 传入上述三个定位字段和 `revision`。库已变化时，重新调用 `list_snapshots` 并核对目标。完整工具参数见下方共用参考表。[MCP 工具参考](#mcp-tools)

### 从源码构建

Windows 构建需要 Rust stable MSVC 工具链、Visual Studio C++ Build Tools 和 Windows SDK、Node.js/npm 及 Python 3.11+。首次在仓库根目录运行以下命令。

```powershell
npm ci --prefix ui
python build.py --mode release --features desktop --side both
cargo test --locked --release --workspace
```

两个 exe 位于 `bin_release/`。该目录由 Git 忽略。开发构建和版本发布说明见 [AGENTS.md](AGENTS.md)。

## English

MFT Analysis reads the NTFS Master File Table on Windows to show allocated disk space by directory and file. Use Studio for interactive analysis and snapshot management, the standalone CLI for JSON reports, or the local MCP server for agent access.

### Download and run

Choose `mft-analysis-studio.exe` (desktop app with embedded UI and MCP server) or `mft-analysis-cli.exe` (standalone console app) under **Assets**. Studio requires Windows 10/11 and the WebView2 Runtime. [Latest Windows x64 release](https://github.com/DavidNiteas/MFT-Analysis/releases/latest)

Run Studio as administrator to scan a live NTFS volume through the GUI or MCP. For a direct CLI scan, run the terminal as administrator. Volume capacity queries and offline snapshot reads work with ordinary read access. Snapshot writes require write access to the library and its directory.

### Analyze and compare

In **MFT Scan**, open a tab, select a drive, and scan. Expand directories by allocation, inspect top files and pie charts, and export text or CSV. In **Snapshot Library**, creating a library saves the first scan. **Scan Now** adds subsequent scans to the session and **Save** writes them to disk. Select two entries for a file and directory diff, or open a path's timeline from its context menu.

A `.mfta` library stores compressed file metadata for a volume. Counts reflect allocated clusters, with hard links counted once. Activity during a scan and filesystem metadata can affect reconciliation with Windows. Deleting a saved snapshot compacts the library and renumbers subsequent entries. Allow free space for a temporary copy of the retained blocks. Deleting the last entry leaves an empty library.

### CLI and MCP

From the CLI download directory, run `.\mft-analysis-cli.exe --help`. Use `volume` for capacity, `scan` for live analysis, `snapshots` to list entries, `snapshot` to explore one, and `diff` to compare two zero-based indexes. Commands write JSON to stdout and report failures on stderr with a nonzero exit code. For `scan` and `snapshot`, `--record` selects a subtree and `--limit` sets the number of results (1–500, default 20).

Start the server on Studio's **MCP** page. Configure the local agent for **Streamable HTTP** with the displayed URL (default `http://127.0.0.1:8765/mcp`) and bearer token. The token changes with each server start. Authenticated clients can query drives and read, create, append to, or compact libraries with Studio's filesystem permissions.

Call `scan_current`, then pass the returned `dataset` to `append_snapshot` before starting another scan or loading a snapshot. The server holds one dataset at a time. Use the returned identifiers to read the saved entry or delete it. For CLI and MCP scans, the MFT read limit is 8 GiB. Check `possibly_partial` in the CLI result or under `coverage` in the MCP result.

### Build from source

On Windows, install Rust stable (MSVC), Visual Studio C++ Build Tools and Windows SDK, Node.js/npm, and Python 3.11+. From the repository root, run `npm ci --prefix ui`, then `python build.py --mode release --features desktop --side both`. Both executables are staged in `bin_release/`. Run `cargo test --locked --release --workspace` for the workspace tests.

<a id="mcp-tools"></a>
## MCP 工具参考 / MCP tools

方括号表示可选参数。库和目录使用带盘符的绝对路径。Optional parameters appear in brackets. Supply absolute drive-letter paths for libraries and directories.

| Tool | Arguments | 结果 / Result |
| --- | --- | --- |
| `list_drives` | — | 可用盘符 / Available drive letters |
| `volume_info` | `drive` | 容量、空闲、已用字节 / Capacity, free and used bytes |
| `scan_current` | `drive` | 实时扫描数据集及覆盖情况 / Live dataset and scan coverage |
| `list_children` | `dataset`, [`record`, `limit`, `offset`] | 按占用分页列出直接子项 / Direct children ranked by allocation |
| `top_files` | `dataset`, [`record`, `limit`] | 子树大文件排行 / Largest files in the subtree |
| `list_libraries` | [`directory`] | 指定目录下的库，默认位于文档文件夹的 `MFT-Analysis` 子目录 / Libraries directly in the given directory, defaulting to `Documents\MFT-Analysis` |
| `create_library` | `path` | 新建空库，同名文件会报错 / Create an empty library at an unused path |
| `append_snapshot` | `path`, `dataset`, [`note`] | 写入当前实时扫描并返回条目标识 / Save the current live scan and return its identifiers |
| `list_snapshots` | `path` | 快照列表和库修订标识 / Snapshot entries and library revision |
| `load_snapshot` | `path`, `index`, `captured_at_ms` | 读回快照并返回数据集 ID / Load a saved dataset |
| `delete_snapshot` | `path`, `index`, `captured_at_ms`, `revision` | 永久删除条目并压缩库 / Delete the identified entry and reclaim space |

## License

Copyright © 2026 David Niteas. Available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
