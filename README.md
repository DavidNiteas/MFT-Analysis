# MFT Analysis — 磁盘占用分析 / Disk Usage Analyzer

[English](#english) | [中文](#中文)

<a id="中文"></a>
## 中文

直接读取 NTFS 的 MFT（Master File Table），几秒内统计出整个卷的磁盘占用分布。不递归遍历文件系统，因此**快得多**，也不受文件占用、权限（对目录树的）影响。

### 特点

- **快**：扫描约 150 万条 MFT 记录仅需数秒（SSD），没有逐文件的 API 遍历
- **准**：按 runlist 实际分配的簇计算物理占用，对 NTFS 压缩、稀疏文件、容器镜像层均准确；全卷总量与 `fsutil` 对账偏差 < 1%
- **全**：包含资源管理器看不到或进不去的部分（`System Volume Information`、`$Extend`、休眠文件等系统元数据）
- **可追溯**：自研 `.mfta` 快照格式（二进制容器 + zstd 压缩），可保存多次扫描并做**演化对比**与**目录占用时间线**分析
- **GUI**：Tauri 2 + React，双工作区（MFT 扫描 / 快照库分析），支持**多标签并行扫描**、**中英切换**与**白天/黑夜模式**
- **双许可**：MIT OR Apache-2.0（与 Rust 相同）

### 界面布局

- **左侧活动栏**：切换「MFT 扫描」与「快照库分析」两个工作区，底部为语言与主题切换
- **MFT 扫描工作区**：多标签页，每个标签是一个盘符的扫描结果，可**并行扫描**多个磁盘；扫描参数（盘符、MFT 读取上限）通过覆盖页设置
- **快照库分析工作区**：顶部标签 = 打开的 `.mfta` 库；三栏布局——左栏快照时间线列表（保存 / 另存为 / 扫描当前 / 比对分析），中右栏展示选中快照的目录树与 Top 文件
- **底部状态栏**：左侧为当前操作的实时进度条与状态文本；右侧为数据集基本信息（盘符、记录数、簇大小、卷序列号）

### 功能

- 目录树按占用排序展开，可切换显示/隐藏文件，目录与文件以不同图标区分并均显示大小
- 右键菜单：打开所在目录 / 打开此目录 / 复制路径 / 空间饼图（目录）/ **时间演化分析**（仅快照库工作区）
- Top 文件排行（按文件名或后缀聚合的饼图分析，支持 Top-K，其余归「其他」）
- 导出：Top 文件列表 CSV、目录树文本、演化对比 CSV（UTF-8 带 BOM，写到「文档\MFT-Analysis\」）
- 对账行：磁盘已用 / 已统计 / 差额（NTFS 元数据与保留区）

### `.mfta` 快照库

在库页面勾选一个条目，点击「删除快照」并确认。删除已保存条目时，Studio 在同一目录复制保留的压缩块、重建索引后替换原文件，以回收空间。请预留足够存放保留数据的临时空间。删除后条目从 0 重新编号。

### 从 agent 查询磁盘与快照

**命令行**　运行项目的 release 构建后，在项目根目录使用 PowerShell。CLI 独立运行，查询结果写入标准输出（JSON），错误写入标准错误并返回非零退出码。

```powershell
$cli = '.\bin_release\mft-analysis-cli.exe'
& $cli volume C:
& $cli scan C: --limit 10                       # 实时扫描 NTFS，需要管理员权限
& $cli snapshots '.\历史.mfta'                   # 列出库中的快照序号及元数据
& $cli snapshot '.\历史.mfta' 0 --limit 10       # 查看根目录子项和子树大文件
& $cli diff '.\历史.mfta' 0 1                    # 比较两个快照
```

使用 `--record ID` 查看某个目录，ID 取自上一次结果中的 `children[].record`。通过 `--help` 查看用法。

**本机 MCP 服务**

1. 需要分析实时 NTFS 目录和大文件时，以管理员身份启动 Studio。只查看容量或已有快照时，使用有相应读取权限的普通账户即可。
2. 在左侧「MCP」页设置本机端口，点击「启动服务」。持有令牌的本机 agent 可以按请求选择 Studio 有权读取的磁盘和库。
3. 在本机 agent 中添加 **Streamable HTTP** 类型的 MCP 服务，使用页面显示的 URL（默认 `http://127.0.0.1:8765/mcp`）和 Bearer token。每次启动服务都会生成新令牌。
4. Agent 可以用 `list_drives` 枚举盘符，再向 `volume_info` 或 `scan_current` 传入 `drive`（如 `"D:"`）。`list_libraries` 默认列出「文档\MFT-Analysis」目录下的 `.mfta` 文件，也接受 `directory` 指定其他目录。向 `list_snapshots` 传入库的绝对路径 `path`，再用相同路径、序号 `index` 和采集时间 `captured_at_ms` 调用 `load_snapshot`。

要保存当前扫描，调用 `create_library(path)` 在已有目录中新建空库，已有库可直接使用。把 `scan_current` 返回的 `dataset` 和目标库的 `path` 传给 `append_snapshot`，可附带 `note`。请在加载其他快照或发起下一次扫描之前保存。

回读使用追加结果中的 `path`、`index` 和 `captured_at_ms`。要永久删除该条快照并回收空间，向 `delete_snapshot` 传入这三个字段及 `revision`。库发生变化时，重新调用 `list_snapshots` 并核对目标条目后再删除。

`list_children` 和 `top_files` 接受返回的数据集 ID、可选的目录记录号和条数。目录列表支持 `offset` 翻页。服务每次保留一个数据集，后续查询复用同一次扫描。实时扫描沿用 8 GiB MFT 读取上限，结果中的 `coverage` 报告读取字节数和可能的不完整状态。

### 快照库功能

把多次扫描保存为一个 `.mfta` 文件（自研二进制容器，记录表 zstd 压缩；默认库路径「文档\MFT-Analysis\snapshots.mfta」）：

- **采集**：「扫描当前」把绑定磁盘的 MFT 扫描加入库会话；点「保存」追加落盘（未保存时条目会标记「未保存」，比对/时间线分析前会自动先保存）
- **条目信息**：每个快照显示采集时间、记录数、**总占用**（全部记录物理占用之和）与备注
- **比对分析**：勾选**恰好 2 个**快照条目后点「比对分析」，得到新增 / 删除 / 移动重命名 / 重建 / 大小变化五类差异，以及按 |增量| 排序的目录占用变化表，可导出 CSV
- **时间演化分析**：在快照库工作区对任意目录/文件**右键 → 时间演化分析**，以折线图呈现该路径子树占用随快照序列的变化（某时点为 0 表示当时该路径不存在）
- **单卷约束**：一个 `.mfta` 库通过卷序列号绑定一块磁盘（Boot Sector 0x48），禁止跨卷混存快照；崩溃后库文件可顺序扫描自动重建索引

### 工作原理

1. 读取 Boot Sector 获取卷参数，解析 `$MFT` 自身的 `$DATA` runlist，分段读完整个 MFT（不依赖"连续 N 条空记录即结束"的猜测）
2. 逐记录解析 `$FILE_NAME` / `$DATA` / `$INDEX_ALLOCATION`，应用 USA fixup，并把扩展记录（`$ATTRIBUTE_LIST` 指向的）的大小合并回基础记录
3. 重建目录树，后序遍历累加每个目录的子树大小；快照间比对以「记录号 + USN 序列号」为主身份、路径辅助匹配

### 大小口径（重要）

本工具统计的是**物理磁盘占用**（实际分配的簇），不是文件的逻辑大小：

- NTFS 压缩、稀疏文件按真实占用计算
- 容器镜像层占位文件（WCIFS，未在本卷分配簇）计 0
- 硬链接文件只计一次

因此与资源管理器属性页（"大小 / 占用空间"）对比时，典型差异 ±1~2%，来源包括：硬链接 Explorer 按路径重复统计、扫描期间的磁盘活动、NTFS 元数据本身的归属口径。对账行显示「磁盘已用 / 已统计 / 差额」，差额即未归属的元数据与保留区。

### 使用要求

- Windows 10 / 11，NTFS 卷
- **必须以管理员身份运行**（读取裸卷 `\\.\X:` 需要相应权限）
- WebView2 运行时（Windows 10 1803+ / Windows 11 自带）

### 直接使用（无需构建）

在 [GitHub Releases](https://github.com/DavidNiteas/MFT-Analysis/releases) 的 **Assets** 中下载桌面版或 CLI。桌面版已嵌入前端，可直接运行。

1. 下载桌面版 `mft-analysis-studio.exe`。命令行用户下载 `mft-analysis-cli.exe` 并运行 `--help`。
2. **右键 → 以管理员身份运行**
3. 在「MFT 扫描」工作区新建扫描选择盘符；或切到「快照库分析」打开 / 新建 `.mfta` 库

> 程序未做代码签名，首次运行 Windows SmartScreen 可能提示"未知发布者"，选择"仍要运行"即可。
> 首次通过 Releases 发布前，也可下载[旧版桌面程序](https://github.com/DavidNiteas/MFT-Analysis/raw/54831b1c7a159bdcba4fc315e8ccfa3f9ec51c02/bin_release/mft-analysis-studio.exe)。

### 构建

前置依赖：Rust toolchain、[Node.js](https://nodejs.org)、Python 3.11+（构建脚本仅用标准库）。

统一构建入口（底层自动驱动 npm 与 cargo）：

```bash
python build.py --mode release --features desktop --side both
# 产物：bin_release/mft-analysis-studio.exe（正式发布名，前端 dist 编译期嵌入）

python build.py --mode alpha-test --features desktop   # 测试构建：bin_release/alpha-test-desktop.exe
python build.py --check                                # 按功能面逐个 cargo check
python build.py                                        # 默认 = cargo check --workspace（最轻量）
```

`--side frontend` 只重建前端 dist；`--side backend` 只编 Rust（要求 dist 已存在）。前端源码未变化且 dist 存在时会自动跳过 npm 构建。

开发模式（热重载）：

```bash
cargo install tauri-cli --version "^2"   # 仅需一次
cd ui && npm run dev                     # 终端 1：vite dev server
cargo tauri dev                          # 终端 2（在仓库根目录执行）
```

### 使用

1. **扫描**：左侧活动栏进入「MFT 扫描」→「+ 新建扫描」→ 覆盖页选盘符与 MFT 读取上限（默认 8 GB，约 800 万条记录，远超实际需求）→ 确认。可多开标签并行扫描不同磁盘。扫描进度见底部状态栏。
2. **分析**：目录树按占用排序展开，右键查看饼图；右侧 Top 文件排行可按文件名/后缀聚合。
3. **快照库**：切到「快照库分析」→「+ 新建」选盘符完成首次扫描（或「+ 打开」已有库）→ 之后可随时「扫描当前」追加快照、「保存」落盘。
4. **演化分析**：勾选 2 个快照「比对分析」；或对目录/文件右键「时间演化分析」。

### 项目结构

```
core/             mft-analysis-core：MFT 扫描解析 + .mfta 快照 + 演化比对算法（纯 Rust，无 GUI 依赖）
studio/           mft-analysis-studio：Tauri GUI（Rust 后端 + 窗口配置 + 图标）
ui/               React 前端（Vite 构建，产物输出到根目录 dist/）
build.py          统一构建入口
bin_release/      本地构建输出（由 Git 忽略）
```

### 安全说明

程序以只读方式打开卷，**不会写入任何数据**；但 MFT 是活动卷的内部结构，扫描结果只是某一时刻的快照，且运行期间文件增删会带来轻微误差。`.mfta` 库文件是本工具唯一的写入产物（仅写入你指定的库文件路径）。

---

<a id="english"></a>
## English

Reads the NTFS Master File Table (MFT) directly and computes the disk usage distribution of an entire volume within seconds. It never walks the file system recursively, so it is **much faster** and unaffected by locked files or directory permissions.

### Features

- **Fast**: scanning ~1.5 million MFT records takes only a few seconds (SSD) — no per-file API enumeration
- **Accurate**: physical usage is computed from runlist-allocated clusters, correct for NTFS compression, sparse files and container image layers; total volume figures reconcile with `fsutil` within < 1%
- **Complete**: includes what Explorer cannot see or enter (`System Volume Information`, `$Extend`, hibernation files and other system metadata)
- **Traceable**: a custom `.mfta` snapshot format (binary container + zstd) stores multiple scans and supports **evolution diff** and **directory size timeline** analysis
- **GUI**: Tauri 2 + React with two workbenches (MFT Scan / Snapshot Library), **multi-tab parallel scanning**, **Chinese/English switching** and **light/dark mode**
- **Dual licensed**: MIT OR Apache-2.0 (same as Rust)

### UI layout

- **Activity bar (left)**: switches between the "MFT Scan" and "Snapshot Library" workbenches; language and theme toggles at the bottom
- **MFT Scan workbench**: multi-tab; each tab is one drive's scan result, and multiple drives can be scanned **in parallel**; scan parameters (drive, MFT read limit) are set in an overlay
- **Snapshot Library workbench**: top tabs = opened `.mfta` libraries; three panes — left: snapshot timeline list (Save / Save As / Scan Now / Diff), middle & right: directory tree and top files of the selected snapshot
- **Status bar (bottom)**: left — live progress bar and status text of the current operation; right — dataset info (drive, record count, cluster size, volume serial)

### Capabilities

- Directory tree sorted by usage, expandable; optional show/hide of files; folders and files use different icons, both with sizes
- Context menu: open containing folder / open this folder / copy path / space pie chart (folders) / **timeline analysis** (Snapshot Library workbench only)
- Top files ranking (pie analysis by file name or aggregated by extension, with Top-K and an "Other" bucket)
- Export: top-files CSV, directory tree text, diff-report CSV (UTF-8 with BOM, written to `Documents\MFT-Analysis\`)
- Reconciliation line: disk used / accounted / gap (NTFS metadata and reserved areas)

### The `.mfta` snapshot library

Store multiple scans in one `.mfta` file (custom binary container, zstd-compressed record table; default path `Documents\MFT-Analysis\snapshots.mfta`):

- **Capture**: "Scan Now" adds a scan of the bound drive to the library session; "Save" appends it to disk (unsaved entries are marked "(unsaved)"; diff/timeline auto-save first)
- **Entry info**: each snapshot shows capture time, record count, **total size** (sum of physical usage of all records) and the note
- **Diff**: check **exactly 2** snapshot entries and click "Diff" — added / deleted / moved-renamed / recreated / resized categories plus a directory-size delta table sorted by |delta|, exportable as CSV
- **Timeline**: in the Snapshot Library workbench, right-click any directory/file → "Timeline analysis" to plot the subtree size of that path across the snapshot series (a zero point means the path did not exist at that time)
- **Single-volume constraint**: a library is bound to one disk via its volume serial (boot sector 0x48); mixing volumes is rejected. If the file is corrupted by a crash, the index is rebuilt by sequential scan

### How it works

1. Reads the boot sector for volume parameters, parses the `$DATA` runlist of `$MFT` itself, and reads the entire MFT in chunks (no "N consecutive empty records means end" guessing)
2. Parses `$FILE_NAME` / `$DATA` / `$INDEX_ALLOCATION` per record, applies the USA fixup, and merges sizes from extension records (pointed to by `$ATTRIBUTE_LIST`) back into the base record
3. Rebuilds the directory tree and post-order accumulates subtree sizes; snapshots are matched primarily by "record number + USN sequence", with paths as a secondary hint

### Size semantics (important)

The tool reports **physical disk usage** (actually allocated clusters), not the logical size of files:

- NTFS-compressed and sparse files count their real allocation
- Container layer placeholder files (WCIFS, no clusters allocated on this volume) count as 0
- Hard-linked files are counted once

Expect a typical ±1–2% difference versus the Explorer properties page ("size / size on disk"), caused by Explorer counting hard links once per path, disk activity during scanning, and how NTFS metadata ownership is attributed. The reconciliation line shows "disk used / accounted / gap", where the gap is unattributed metadata and reserved areas.

### Requirements

- Windows 10 / 11, NTFS volume
- **Must run as administrator** (opening the raw volume `\\.\X:` requires that privilege)
- WebView2 runtime (built into Windows 10 1803+ / Windows 11)

### Use a prebuilt binary (no build needed)

Download the desktop app or CLI from **Assets** on the [GitHub Releases page](https://github.com/DavidNiteas/MFT-Analysis/releases). The desktop app includes the frontend.

1. Download `mft-analysis-studio.exe` for the desktop app. For command-line use, download `mft-analysis-cli.exe` and run it with `--help`.
2. **Right-click → Run as administrator**
3. Create a scan in the "MFT Scan" workbench, or open/create an `.mfta` library in the "Snapshot Library" workbench

> The binary is not code-signed; Windows SmartScreen may warn about an "unknown publisher" on first run — choose "Run anyway".
> Until the first Release is published, the [previous desktop build](https://github.com/DavidNiteas/MFT-Analysis/raw/54831b1c7a159bdcba4fc315e8ccfa3f9ec51c02/bin_release/mft-analysis-studio.exe) is also available.

### Building

Prerequisites: Rust toolchain, [Node.js](https://nodejs.org), Python 3.11+ (the build script uses the standard library only).

Unified build entry (drives npm and cargo under the hood):

```bash
python build.py --mode release --features desktop --side both
# Output: bin_release/mft-analysis-studio.exe (official release name, frontend dist embedded)

python build.py --mode alpha-test --features desktop   # test build: bin_release/alpha-test-desktop.exe
python build.py --check                                # cargo check per functional face
python build.py                                        # default = cargo check --workspace (lightest)
```

`--side frontend` rebuilds only the frontend dist; `--side backend` only compiles Rust (dist must exist). npm build is skipped automatically when UI sources are unchanged and dist exists.

Dev mode (hot reload):

```bash
cargo install tauri-cli --version "^2"   # once
cd ui && npm run dev                     # terminal 1: vite dev server
cargo tauri dev                          # terminal 2 (repository root)
```

### Usage

1. **Scan**: open the "MFT Scan" workbench → "+ New Scan" → pick drive and MFT read limit in the overlay (default 8 GB, ~8 million records, far beyond typical needs) → confirm. Open more tabs to scan several drives in parallel. Progress is shown in the bottom status bar.
2. **Analyze**: expand the directory tree sorted by usage, right-click for pie charts; the top-files ranking aggregates by name or extension.
3. **Snapshot library**: switch to the "Snapshot Library" workbench → "+ New" picks a drive and runs the first scan (or "+ Open" an existing library) → "Scan Now" appends more snapshots, "Save" persists them.
4. **Evolution analysis**: check 2 snapshots and click "Diff"; or right-click a directory/file → "Timeline analysis".

### Project layout

```
core/             mft-analysis-core: MFT scanning/parsing + .mfta snapshots + diff engine (pure Rust)
studio/           mft-analysis-studio: Tauri GUI (Rust backend + window config + icons)
ui/               React frontend (Vite build, output to dist/ in the repository root)
build.py          unified build entry
bin_release/      local build output (ignored by Git)
```

### Safety

The program opens the volume **read-only and never writes any data**; however, the MFT is a live structure, so results are only a point-in-time snapshot and file churn during scanning introduces minor drift. The only file this tool writes is the `.mfta` library file (at the path you choose).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache License, Version 2.0](LICENSE-APACHE), at your option.

Copyright (c) 2026 David Niteas
