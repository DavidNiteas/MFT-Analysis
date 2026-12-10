# AGENTS.md

## 项目结构

- `core/` 是 NTFS 扫描、占用查询、快照容器和差异分析的 Rust 库。CLI 位于 `core/src/bin/mft-analysis-cli.rs`。
- `studio/` 是 Tauri 桌面后端，本机 MCP 的工具定义和 HTTP 服务位于 `studio/src/mcp.rs`。
- `ui/` 是 React/Vite 前端。Studio 编译时嵌入仓库根目录的 `dist/`。

## 构建与测试

在 Windows 上使用 Python 3.11+、Rust stable MSVC、C++ Build Tools、Windows SDK 和 Node.js/npm。首次检出后在仓库根执行 `npm ci --prefix ui`。

统一入口为 `python build.py --mode <release|alpha-test> --features <desktop|auto-bin> --side <both|frontend|backend>`。当前 `auto-bin` 选择 `desktop`。

| 命令或选项 | 行为 |
| --- | --- |
| `python build.py --mode release --features desktop --side both` | 构建前端和 Rust，在 `bin_release/` 生成 `mft-analysis-studio.exe` 和 `mft-analysis-cli.exe` |
| `--side frontend` | 根据 UI 源文件哈希更新 `dist/` |
| `--side backend` | 用已有 `dist/` 构建 Rust 和两个 exe |
| `--mode alpha-test --features desktop` | 使用已有 `dist/` 生成 `alpha-test-desktop.exe` 和 `alpha-test-cli.exe` |
| `python build.py` | 执行 `cargo check --workspace` |
| `python build.py --check --features desktop` | 检查桌面和 CLI 编译目标 |
| `cargo test --locked --release --workspace` | 执行核心库、CLI 及本机 MCP 集成测试 |
| `python bin_test/build-test.py` | 按源码哈希增量构建桌面测试版，同步 `bin_test/ui/` 和 `bin_test/mft-studio-alpha-test-desktop.exe` |

统一构建入口只依赖 Python 标准库。`UI_PATTERNS` 决定前端哈希。哈希相同且 `dist/index.html` 存在时复用已构建的前端。全新检出时先构建前端或运行完整 release 构建，再执行需要嵌入资源的桌面检查和测试。

## 发布

将源码和锁文件提交到 Git。`bin_release/`、`dist/` 和本地测试产物由 Git 忽略。在待发布提交上创建与项目版本对应的 `vX.Y.Z` 标签并推送。Windows 工作流构建两个 release exe、运行工作区测试，再上传 GitHub Release 附件。[发布工作流](.github/workflows/release.yml)
