# AGENTS.md

## 编译体系

- 统一入口：`python build.py --mode <release|alpha-test> --features <desktop|auto-bin> --side <both|frontend|backend>`（系统 Python 3.11+，依赖仅标准库；底层 cargo/npm 靠 PATH）
- 维度矩阵：
  - `release × desktop` → `bin_release/mft-analysis-studio.exe`（正式发布名；npm 构建 + cargo release，前端 dist 编译期嵌入 exe）
  - `alpha-test × desktop` → `bin_release/alpha-test-desktop.exe`（测试构建，dist 已存在则直接嵌入，产物可覆盖）
  - `--side frontend` 只重建前端 dist；`--side backend` 只编 Rust（要求 dist 已存在）
  - `--check` 按功能面逐个 `cargo check`
  - 默认（无 flag）= `cargo check --workspace`（最轻动作，零回归）
- 前端增量门：UI 源 hash（build.py `UI_PATTERNS`）未变且 `dist/index.html` 存在 → 跳过 npm build
- alpha 测试：`python bin_test/build-test.py`（bin_test 布局：增量 hash 状态机 + dist 同步到 `bin_test/ui/` + 产物 `bin_test/mft-studio-alpha-test-desktop.exe`，改前端/后端后重跑即可增量拿新 exe）
- 本地构建产物位于 `bin_release/`，整个目录由 Git 忽略。推送正式版本标签（如 `v0.1.0`）后，GitHub Actions 在 Windows 上运行统一构建和测试，将 `mft-analysis-studio.exe` 与 `mft-analysis-cli.exe` 作为该标签的 Release 附件发布。
- 运行期开关：无（本项目 dist 为编译期嵌入；desktop 真热更可后续接 tauri CLI dev 流）
