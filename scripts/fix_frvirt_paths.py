#!/usr/bin/env python3
"""把 Robot_1/frvirt.dat 的设备根路径改指向**克隆体自己的 Robot_1**。

坑（knowledge-map BU / clone_workcell.py 注释）：移植镜像三件套时 frvirt.dat 会把
`/MD:`（以及部分版本的 `/MC:`）指回**源目录**（如向导产物 Robot2）——那底下没有
mc/ud1/ud2/ut1 子目录 ⇒ 引导报 FILE-010 Directory not found、$FILE_VISBCK invalid、
仿真器卡「正在启动…」、services.txt 不落。clone_workcell 换镜像后必须重打本补丁。

用法：python fix_frvirt_paths.py <robot_dir>      # 例：D:\\Documents\\My Workcells\\G13X\\Robot_1
要求：路径用 8.3 短名写入（frvirt.dat 语义，空格分隔、长度可变）。
判据：脚本打印 patched OK + 新的 /MD: 行；引导后 logfile 不再出现 FILE-010。
"""
import re
import subprocess
import sys


def short_path(path: str) -> str:
    ps = ("$s = New-Object -ComObject Scripting.FileSystemObject; "
          f"$s.GetFolder(\"{path}\").ShortPath")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps],
                         capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30)
    s = out.stdout.strip()
    if not s:
        raise SystemExit(f"cannot resolve 8.3 short path for {path!r}: {out.stderr}")
    return s


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    robot_dir = sys.argv[1].rstrip("\\/")
    frvirt = f"{robot_dir}\\frvirt.dat"
    short = short_path(robot_dir)
    print(f"robot_dir = {robot_dir}")
    print(f"8.3       = {short}")

    b = open(frvirt, "rb").read()
    n_total = 0
    for field in (b"/MD:", b"/MC:"):
        pat = re.escape(field) + rb"[^ ]*"
        repl = field + short.encode("gbk")
        nb, n = re.subn(pat, lambda _m: repl, b, count=1)
        if n:
            b = nb
            n_total += n
            print(f"patched {field.decode()} -> {short}")
    if not n_total:
        print("no /MD: or /MC: field found — frvirt.dat format unexpected")
        return 3
    open(frvirt, "wb").write(b)
    line2 = b.split(b"\r\n")[1].decode("gbk", errors="replace")[:120]
    print(f"patched OK; line2 = {line2}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
