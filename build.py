#!/usr/bin/env python3
"""统一编译入口 —— 整个编译矩阵的唯一启动器。

读这份 docstring 即读编译说明书：每个产物都由下列正交维度决定。

  --mode release|alpha-test     release = 完整发布（npm 构建 + cargo release，dist 嵌入 exe）
                                alpha-test = 测试构建（dist 已存在则直接嵌入，产物可覆盖）
  --features desktop|auto-bin   功能面。本项目单功能面 desktop（Tauri 桌面应用）；
                                auto-bin = 平台探查降级（当前恒为 desktop）
  --side both|frontend|backend  单边编译（默认 both：前端 + 后端）
  --check                       按功能面逐个 cargo check（不产出二进制）

无任何 flag 的默认行为 = `cargo check --workspace`（最轻动作，保持零回归）。

维度矩阵与产物（落 bin_release/）：
  release    × desktop → bin_release/mft-analysis-studio.exe   （正式发布名，嵌入完整前端 dist）
  alpha-test × desktop → bin_release/alpha-test-desktop.exe    （测试产物，命名 {mode}-{face}，可覆盖）
  同步构建 CLI：release → bin_release/mft-analysis-cli.exe；alpha-test → bin_release/alpha-test-cli.exe。

前端 dist 增量门：UI 源 hash（UI_PATTERNS）未变且 dist/index.html 存在 → 跳过 npm build。
alpha-test 的热更新编排（外挂 dist 同步 + 增量状态机）见 bin_test/build-test.py。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

# ------------------------- 项目常量 -------------------------
STUDIO_PACKAGE = "mft-analysis-studio"   # Tauri 应用包（编译目标）
CLI_BINARY = "mft-analysis-cli"          # core 包的控制台入口
MANIFEST = "Cargo.toml"                  # workspace 根清单
UI_DIR = "ui"                            # 前端源码目录（vite outDir=../dist）
DIST_INDEX = "dist/index.html"           # 相对仓库根
BIN_RELEASE = "bin_release"              # 官方产物目录

# 功能面 -> (cargo --features 值或 None=默认, staging 名后缀)
FEATURE_FACES = {
    "desktop": (None, "desktop"),
}

# UI 源文件 glob —— 增量 hash 门的单一真值。
# bin_test/build-test.py 用 importlib 加载它，保证两处 hash 门永不漂移。
UI_PATTERNS = [
    "ui/index.html",
    "ui/package.json",
    "ui/package-lock.json",
    "ui/vite.config.js",
    "ui/src/**/*",
]

UI_STATE_FILE = Path(BIN_RELEASE) / ".ui-state.json"
REPO_ROOT = Path(__file__).resolve().parent
# ------------------------------------------------------------


def _clear_proxy(env: dict) -> dict:
    """去掉常见代理变量，让构建直连网络。"""
    cleaned = dict(env)
    for key in list(cleaned):
        if key.lower() in ("http_proxy", "https_proxy", "all_proxy", "no_proxy"):
            del cleaned[key]
    return cleaned


def _exe_suffix() -> str:
    return ".exe" if sys.platform == "win32" else ""


def _file_hash(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _source_hash(patterns: list[str]) -> str:
    """相对路径 + 内容 hash 组合，增删/改名文件也会使缓存失效。"""
    h = hashlib.sha256()
    for pattern in patterns:
        for path in sorted(REPO_ROOT.glob(pattern)):
            if not path.is_file():
                continue
            rel = path.relative_to(REPO_ROOT).as_posix()
            h.update(rel.encode("utf-8"))
            h.update(b"\0")
            h.update(_file_hash(path).encode("utf-8"))
            h.update(b"\n")
    return h.hexdigest()


def _dist_ready() -> bool:
    return (REPO_ROOT / DIST_INDEX).is_file()


def _ui_dist_fresh() -> bool:
    """存储 hash == 当前源 hash 且 dist 存在 → 前端未变，跳过 npm 构建。"""
    if not _dist_ready():
        return False
    try:
        state = json.loads((REPO_ROOT / UI_STATE_FILE).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return False
    return state.get("ui_hash") == _source_hash(UI_PATTERNS)


def _npm_build() -> int:
    npm = shutil.which("npm")  # Windows 下 npm.cmd shim，必须解析全路径
    if npm is None:
        print("[build-system] error: npm not found on PATH", flush=True)
        return 1
    ui_dir = REPO_ROOT / UI_DIR
    print(f"[build-system] {subprocess.list2cmdline([npm, 'run', 'build'])} (cwd={ui_dir})", flush=True)
    rc = subprocess.call([npm, "run", "build"], cwd=ui_dir, env=_clear_proxy(os.environ))
    if rc == 0:
        (REPO_ROOT / UI_STATE_FILE).parent.mkdir(parents=True, exist_ok=True)
        (REPO_ROOT / UI_STATE_FILE).write_text(
            json.dumps({"ui_hash": _source_hash(UI_PATTERNS)}, indent=2), encoding="utf-8"
        )
    return rc


def _require_dist() -> bool:
    if _dist_ready():
        return True
    print(f"[build-system] error: frontend dist missing: {REPO_ROOT / DIST_INDEX}", flush=True)
    print("[build-system] run --side both/frontend (auto npm build) or build it first", flush=True)
    return False


def _cargo_build(mode: str) -> int:
    """cargo release 构建 Tauri 应用；dist 由 tauri-build 在编译期嵌入。"""
    cmd = ["cargo", "build", "--release", "--manifest-path", MANIFEST, "-p", STUDIO_PACKAGE, "-p", "mft-analysis-core", "--bins"]
    print(f"[build-system] {subprocess.list2cmdline(cmd)}", flush=True)
    return subprocess.call(cmd, cwd=REPO_ROOT, env=_clear_proxy(os.environ))


def _cargo_check(face: str) -> int:
    cmd = ["cargo", "check", "--manifest-path", MANIFEST, "-p", STUDIO_PACKAGE, "-p", "mft-analysis-core", "--bins"]
    features, _ = FEATURE_FACES[face]
    if features is not None:
        cmd.extend(["--features", features])
    print(f"[build-system] {subprocess.list2cmdline(cmd)}", flush=True)
    return subprocess.call(cmd, cwd=REPO_ROOT, env=_clear_proxy(os.environ))


def _stage_binary(staged_name: str, binary: str = STUDIO_PACKAGE) -> bool:
    """编译 → 立即复制重命名到产物目录（多 face 同名冲突时逐个 stage）。"""
    source = REPO_ROOT / "target" / "release" / f"{binary}{_exe_suffix()}"
    if not source.is_file():
        print(f"[build-system] error: built binary not found: {source}", flush=True)
        return False
    bin_dir = REPO_ROOT / BIN_RELEASE
    bin_dir.mkdir(parents=True, exist_ok=True)
    target = bin_dir / f"{staged_name}{_exe_suffix()}"
    shutil.copy2(source, target)
    print(f"[build-system] staged: {target.name} <- {source}", flush=True)
    return True


def _probe_auto_bin() -> list[str]:
    """auto-bin：平台/依赖探查 → 可行集降级。本项目恒为 desktop
    （core 依赖 NTFS 原生 API，desktop 是唯一功能面）。"""
    if sys.platform != "win32":
        print("[build-system] warn: non-Windows platform; NTFS scan requires Windows", flush=True)
    return ["desktop"]


def _matrix_build(mode: str, features: str, side: str, check: bool = False) -> int:
    faces = _probe_auto_bin() if features == "auto-bin" else [features]
    print(f"[build-system] matrix faces: {', '.join(faces)} (mode={mode}, side={side})", flush=True)

    if check:
        for face in faces:
            if _cargo_check(face) != 0:
                return 1
        return 0

    if side == "frontend":
        if _ui_dist_fresh():
            print("[build-system] UI unchanged and dist fresh, skipping npm build", flush=True)
            return 0
        return _npm_build()

    # backend / both 都需要 dist 存在（tauri-build 编译期嵌入）
    if side == "both" and mode == "release":
        # release 完整发布：UI 变了才重建 npm（dist-fresh 增量门）
        if _ui_dist_fresh():
            print("[build-system] UI unchanged and dist fresh, skipping npm build", flush=True)
        elif _npm_build() != 0:
            return 1
    if not _require_dist():
        return 1

    for face in faces:
        if _cargo_build(mode) != 0:
            return 1
        # release 用正式发布名，其余模式仍用 {mode}-{face}
        staged_name = STUDIO_PACKAGE if mode == "release" else f"{mode}-{face}"
        if not _stage_binary(staged_name):
            return 1
        if not _stage_binary(CLI_BINARY if mode == "release" else f"{mode}-cli", CLI_BINARY):
            return 1
    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Unified build matrix (mode x features x side). Read module docstring for the spec."
    )
    parser.add_argument("--mode", choices=("release", "alpha-test"), default=None)
    parser.add_argument("--features", choices=tuple(FEATURE_FACES) + ("auto-bin",), default=None)
    parser.add_argument("--side", choices=("both", "frontend", "backend"), default=None)
    parser.add_argument("--check", action="store_true", help="per-face cargo check (no binary)")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    matrix_explicit = any(v is not None for v in (args.mode, args.features, args.side))
    if args.check and matrix_explicit:
        return _matrix_build(args.mode or "release", args.features or "auto-bin",
                             args.side or "both", check=True)
    if not matrix_explicit:
        # 默认最轻动作：全 workspace 快速检查（零回归默认路径）
        cmd = ["cargo", "check", "--workspace", "--manifest-path", MANIFEST]
        print(f"[build-system] {subprocess.list2cmdline(cmd)}", flush=True)
        return subprocess.call(cmd, cwd=REPO_ROOT, env=_clear_proxy(os.environ))
    return _matrix_build(args.mode or "release", args.features or "auto-bin",
                         args.side or "both")


if __name__ == "__main__":
    sys.exit(main())
