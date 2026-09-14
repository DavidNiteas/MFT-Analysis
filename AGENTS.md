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
- 官方产物：`bin_release/`（release 用正式发布名 `mft-analysis-studio.exe`，其余 `{mode}-{features}`）；仅 `bin_release/mft-analysis-studio.exe` 入库随版本更新，其余生成物（`bin_test/`、alpha 产物、`.ui-state.json`）均 gitignore
- 运行期开关：无（本项目 dist 为编译期嵌入；desktop 真热更可后续接 tauri CLI dev 流）
