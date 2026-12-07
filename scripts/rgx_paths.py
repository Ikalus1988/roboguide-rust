#!/usr/bin/env python3
"""跨平台数据根路径（`RGX_CORPUS_DIR` 单一真源）。

数据政策：产线备份 / 金标准 / 语料 / workcell 二进制真源在本地数据目录，
**永不入库**。Windows 采集机默认 `D:\\roboguide-rust-data`，macOS/WSL 上
必须用 `RGX_CORPUS_DIR` 指过去（或指向挂载点，例如 `/mnt/d/roboguide-rust-data`）。

用法::

    from rgx_paths import corpus_dir, corpus

    DATA = corpus_dir() / "kin_calib"
    OUT  = corpus("g23")

硬编码盘符是 macOS 移植的硬阻塞（2026-12-02）：`.drive` 在 POSIX 上是空串、
`D:\\...` 也解析不出目录。**不要**再写 `Path(r"D:\\roboguide-rust-data\\...")`。
"""

from __future__ import annotations

import os
from pathlib import Path

#: 默认值只服务 Windows 采集机；其它平台请显式设 `RGX_CORPUS_DIR`。
DEFAULT_CORPUS = r"D:\roboguide-rust-data"


def corpus_dir() -> Path:
    """数据真源根目录。`RGX_CORPUS_DIR` 优先，否则 Windows 默认盘符。"""
    env = os.environ.get("RGX_CORPUS_DIR")
    return Path(env) if env else Path(DEFAULT_CORPUS)


def corpus(*parts: str) -> Path:
    """`corpus_dir() / parts...` 的语法糖。"""
    return corpus_dir().joinpath(*parts)


def repo_dir() -> Path:
    """本仓根（`scripts/` 的上一级）。"""
    return Path(__file__).resolve().parent.parent
