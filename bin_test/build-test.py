#!/usr/bin/env python3
"""bin_test alpha-test 编译启动器（对 build.py 的薄编排）。

本项目的 alpha-test 流（Tauri 桌面应用，前端 dist 在 cargo 编译期嵌入）：
  1. UI 源 hash 变化或 bin_test/ui 缺失 → npm build → dist 同步到 bin_test/ui（外挂 dist，供对照/静态检查）
  2. 委托 build.py --mode alpha-test --features desktop 做 cargo release 编译
  3. 产物复制到 bin_test/mft-studio-alpha-test-desktop.exe（字节相同则跳过）

增量状态机（.build-state.json）：前端/后端源文件分开建 SHA256 组合 hash，
未变化的一侧跳过重建。改 TS 后重跑本脚本 ≈ npm build + cargo 增量重嵌 +
复制，秒级到十几秒拿到新测试 exe；真 HMR 可后续接 tauri CLI dev 流。
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
BIN_TEST = Path(__file__).resolve().parent
STATE_FILE = BIN_TEST / ".build-state.json"
UI_SYNC_DIR = BIN_TEST / "ui"
BIN_RELEASE = REPO_ROOT / "bin_release"

RUST_PATTERNS = [       # 后端源码 glob —— Rust 侧增量 hash 键
    "Cargo.toml",
    "Cargo.lock",
    "build.py",
    "bin_test/build-test.py",
    "core/Cargo.toml",
    "core/src/**/*.rs",
    "studio/Cargo.toml",
    "studio/src/**/*.rs",
    "studio/build.rs",
    "studio/tauri.conf.json",
    "studio/capabilities/*.json",
    "ui/vite.config.js",
]
_STATE_KEYS = ("backend_hash", "ui_hash")  # 其他键视为 stale，读时剪枝

ALPHA_MODE = "alpha-test"
ALPHA_FEATURE = "desktop"
TEST_BINARY_NAME = f"mft-studio-{ALPHA_MODE}-{ALPHA_FEATURE}"


def _exe_suffix() -> str:
    return ".exe" if sys.platform == "win32" else ""


def _load_ui_patterns() -> list[str]:
    """从 build.py import UI_PATTERNS——单一真值，不镜像复制。"""
    spec = importlib.util.spec_from_file_location("_build_launcher", str(REPO_ROOT / "build.py"))
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.UI_PATTERNS


UI_PATTERNS = _load_ui_patterns()


def _clear_proxy() -> dict:
    env = dict(os.environ)
    for key in list(env):
        if key.lower() in ("http_proxy", "https_proxy", "all_proxy", "no_proxy"):
            del env[key]
    return env


def _npm() -> str:
    """Windows 下 npm 是 npm.cmd shim，subprocess 直调找不到，必须解析全路径。"""
    npm = shutil.which("npm")
    if npm is None:
        raise SystemExit("[build-test] error: npm not found on PATH")
    return npm


def run(cmd: list[str], cwd: Path) -> None:
    print(f"[build-test] {' '.join(cmd)}", flush=True)
    result = subprocess.run(cmd, cwd=cwd, env=_clear_proxy())
    if result.returncode != 0:
        raise SystemExit(result.returncode)


def _file_hash(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def compute_source_hash(patterns: list[str]) -> str:
    """相对路径 + 内容 hash 组合，增删/改名文件也失效。"""
    files: set[Path] = set()
    for pattern in patterns:
        for path in REPO_ROOT.glob(pattern):
            if path.is_file():
                files.add(path.resolve())
    h = hashlib.sha256()
    for path in sorted(files):
        rel = path.relative_to(REPO_ROOT).as_posix()
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(_file_hash(path).encode("utf-8"))
        h.update(b"\n")
    return h.hexdigest()


def load_state() -> dict[str, str]:
    state: dict[str, str] = {}
    if STATE_FILE.exists():
        try:
            raw = json.loads(STATE_FILE.read_text(encoding="utf-8"))
        except (json.JSONDecodeError, OSError):
            return state
        if isinstance(raw, dict):
            state = {k: v for k, v in raw.items() if k in _STATE_KEYS}  # 剪枝 stale 键
            if len(state) != len(raw):
                save_state(state)
    return state


def save_state(state: dict[str, str]) -> None:
    BIN_TEST.mkdir(parents=True, exist_ok=True)
    STATE_FILE.write_text(json.dumps(state, indent=2), encoding="utf-8")


def ensure_ui_synced(*, force: bool, state: dict[str, str], ui_hash: str) -> bool:
    """ui_hash 门控 dist→ui 同步：UI 未变且 ui/ 存在则跳过。dist 缺失时先 npm build。"""
    mounted = (UI_SYNC_DIR / "index.html").is_file()
    if not (force or state.get("ui_hash") != ui_hash or not mounted):
        print("[build-test] UI unchanged and bin_test/ui present, skipping npm build + sync")
        return False
    dist_index = REPO_ROOT / "dist" / "index.html"
    if not dist_index.is_file() or state.get("ui_hash") != ui_hash or force:
        run([_npm(), "run", "build"], cwd=REPO_ROOT / "ui")
    if not dist_index.is_file():
        raise SystemExit(f"[build-test] error: dist missing after npm build: {dist_index}")
    if UI_SYNC_DIR.exists():
        shutil.rmtree(UI_SYNC_DIR)
    shutil.copytree(REPO_ROOT / "dist", UI_SYNC_DIR)
    print(f"[build-test] synced dist -> {UI_SYNC_DIR}")
    return True


def build_alpha(*, force: bool) -> None:
    """薄编排：ui 同步 →（后端 hash 未变则跳过）委托 build.py --mode alpha-test。"""
    state = load_state()
    ui_hash = compute_source_hash(UI_PATTERNS)
    ui_synced = ensure_ui_synced(force=force, state=state, ui_hash=ui_hash)
    if ui_synced:
        state["ui_hash"] = ui_hash
        save_state(state)

    backend_hash = compute_source_hash(RUST_PATTERNS)
    staged = BIN_RELEASE / f"{ALPHA_MODE}-{ALPHA_FEATURE}{_exe_suffix()}"
    if not force and not ui_synced and state.get("backend_hash") == backend_hash and staged.is_file():
        print("[build-test] backend unchanged, skipping cargo build")
        return
    run([sys.executable, str(REPO_ROOT / "build.py"),
         "--mode", ALPHA_MODE, "--features", ALPHA_FEATURE], cwd=REPO_ROOT)
    state["backend_hash"] = backend_hash
    save_state(state)


def sync_alpha_artifact() -> None:
    """把 staged 二进制复制到 bin_test/，字节相同则跳过（热更新常见路径）。"""
    source = BIN_RELEASE / f"{ALPHA_MODE}-{ALPHA_FEATURE}{_exe_suffix()}"
    target = BIN_TEST / f"{TEST_BINARY_NAME}{_exe_suffix()}"
    if not source.is_file():
        raise SystemExit(f"[build-test] error: staged binary missing: {source}")
    if target.is_file() and source.read_bytes() == target.read_bytes():
        print(f"[build-test] alpha binary unchanged, skipping copy -> {target}")
        return
    try:
        shutil.copy2(source, target)
    except PermissionError:
        print(f"[build-test] error: cannot replace {target} (running exe locked). "
              "Close the running app to swap the backend.")
        raise SystemExit(1)
    print(f"[build-test] copied alpha binary -> {target}")


def parse_args() -> argparse.Namespace:
    import argparse
    parser = argparse.ArgumentParser(description="bin_test alpha-test build launcher.")
    parser.add_argument("--force", action="store_true", help="force full rebuild (npm + cargo)")
    parser.add_argument("--features", choices=(ALPHA_FEATURE,), default=ALPHA_FEATURE)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    BIN_TEST.mkdir(parents=True, exist_ok=True)
    build_alpha(force=args.force)
    sync_alpha_artifact()
    print("[build-test] done")
    return 0


if __name__ == "__main__":
    sys.exit(main())
