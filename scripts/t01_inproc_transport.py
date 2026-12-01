#!/usr/bin/env python3
"""进程内 transport：直接调 roboguide-mcp 的 server 函数，绕开 stdio MCP 握手。

为什么需要它（2026-12-01 T-01 实测）：`McpChannel` 的 stdio 传输每次会话要
`connect()` 全链（RPC ping + 控制台 KCL 凭据发现 + HTTP KCL + FTP + 身份对账），
实测 ~113s+；而**底层工具本身是好的**（`get_pose` 直调 0.x 秒返回完整 JSON）。
T-01 要验的是**通道语义**（run/abort/读对拍/原子性），不是 stdio 传输层
⇒ 用进程内直调做动态对拍；stdio 传输另由连通性探针单独记一笔。

用法（与 `McpChannel(transport=...)` 注入点兼容）::

    from t01_inproc_transport import InProcTransport
    mcp = cc.McpChannel(transport=InProcTransport(r"D:\\roboguide-mcp\\roboguide-mcp-t01"))
"""
from __future__ import annotations

import sys
from pathlib import Path


class InProcTransport:
    """`call(tool, **args) -> str`：与 `StdioMcpTransport` 同接口。"""

    def __init__(self, server_dir: str):
        self.server_dir = str(server_dir)
        self._server = None

    def _mod(self):
        if self._server is None:
            if self.server_dir not in sys.path:
                sys.path.insert(0, self.server_dir)
            import server  # noqa: PLC0415 —— 运行时按目录选实例
            self._server = server
        return self._server

    def call(self, tool: str, **args) -> str:
        mod = self._mod()
        fn = getattr(mod, tool, None)
        if fn is None:
            raise RuntimeError(f"tool {tool!r} 不存在于 {self.server_dir}/server.py")
        # mcp.tool() 装饰的函数仍是原函数，可直调
        out = fn(**args)
        return out if isinstance(out, str) else str(out)

    def close(self) -> None:
        pass
