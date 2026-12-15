#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""RF-1：端口剖面 ↔ `DBSrv/ServerInfo.txt` 公告端口硬门 + 自动同步（单一口径）。

背景（D errata-2；12-12 conformance ServerInfo 公告卡）：
  `ServerInfo.txt` 第三列是 DBSrv 在 `SM_STARTPLAY`(525) 里公告给客户端的 GameGate 端口。
  `alt-port-profile.json` 的 `ports_by_role.game-gate[0]` 是 GameGate 实际监听端口
  （`RunGate/config.conf GatePort1`）。两者由人分别抄写 ⇒ 换根/拷贝/重建就会漂移
  （D r1：profile=17600、RunGate=17600，旧根拷来的 ServerInfo=17200 ⇒ 5000 机器人被路由到
  17200 拒绝链接）。

口径（总监 2026-12-15 裁）：
  - **监听端口** `listen_port = profile["ports_by_role"]["game-gate"][0]`；
  - **公告端口** `announced_port = profile["server_info_game_gate"]`（若显式声明，int）
    否则回退 `listen_port`；
  - `declared_divergence = (announced_port != listen_port)`：允许的显式偏差（conformance
    rust-root 公告 17200 / 监听 17600 的登记装置偏差，见
    `docs/conformance-rust-root-serverinfo-announce-20261214.md`）；未声明字段的普通窗口
    profile 公告必须 == 监听；
  - 硬门：`ServerInfo.txt` 第一行第三列首端口 != 公告端口 ⇒ RED（非零退出，点名两值 +
    profile 路径 + 监听/公告/declared_divergence）；
  - 生成器/同步器用**同一导出口径**写第三列（原子替换；保留前两列；字节保真：无尾换行
    仍无尾换行，conformance 现行 25B `127.0.0.1 127.0.0.1 17200` sha f60e6698… 不变）。

用法：
  python -I -B tools/window/server_info_gate.py --check --root <root> [--profile P] [--json OUT]
  python -I -B tools/window/server_info_gate.py --sync  --root <root> [--profile P] [--what-if]
  python -I -B tools/window/server_info_gate.py --selftest
退出码：0=OK；1=RED/错误；2=用法错。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys

PROFILE_NAME = "alt-port-profile.json"
SERVER_INFO_REL = os.path.join("DBSrv", "ServerInfo.txt")


class GateError(RuntimeError):
    pass


def _is_port_int(v) -> bool:
    return isinstance(v, int) and not isinstance(v, bool) and 1 <= v <= 65535


def derive(profile: dict) -> dict:
    """从 profile 导出 listen_port / announced_port / declared / declared_divergence。

    单一口径：生成器、同步器、preflight 硬门、start 脚本都调用本函数/同一 CLI。
    """
    if not isinstance(profile, dict):
        raise GateError("profile 不是 JSON 对象")
    pbr = profile.get("ports_by_role")
    if not isinstance(pbr, dict):
        raise GateError("profile 缺 ports_by_role")
    gg = pbr.get("game-gate")
    if not isinstance(gg, list) or not gg:
        raise GateError("profile 缺 ports_by_role.game-gate（非空数组）")
    listen = gg[0]
    if not _is_port_int(listen):
        raise GateError("profile ports_by_role.game-gate[0] 非法（需 1..65535 int）：%r" % (listen,))
    declared = "server_info_game_gate" in profile and profile["server_info_game_gate"] is not None
    if declared:
        announced = profile["server_info_game_gate"]
        if not _is_port_int(announced):
            raise GateError(
                "profile server_info_game_gate 非法（需 1..65535 int）：%r" % (announced,))
    else:
        announced = listen
    return {
        "listen_port": int(listen),
        "announced_port": int(announced),
        "declared": bool(declared),
        "declared_divergence": int(announced) != int(listen),
    }


def load_profile(path: str) -> dict:
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except OSError as ex:
        raise GateError("读不了 profile %s：%s" % (path, ex)) from ex
    except ValueError as ex:
        raise GateError("profile 不是合法 JSON %s：%s" % (path, ex)) from ex


def parse_server_info_first_port(data: bytes) -> tuple:
    """返回 (port, err)。取首条有效路由第三列逗号前的首端口。"""
    for raw in data.split(b"\n"):
        line = raw.rstrip(b"\r").strip()
        if not line or line.startswith(b";"):
            continue
        toks = line.split()
        if len(toks) < 3:
            return None, "ServerInfo 首行不是 `ip ip port[,port…]`：%r" % (line,)
        third = toks[2].split(b",")[0]
        try:
            port = int(third.decode("ascii"))
        except (ValueError, UnicodeDecodeError):
            return None, "ServerInfo 第三列端口非法：%r" % (third,)
        if not _is_port_int(port):
            return None, "ServerInfo 第三列端口越界：%d" % port
        if toks[0] != b"127.0.0.1" or toks[1] != b"127.0.0.1":
            return None, "ServerInfo 前两列不是 127.0.0.1：%r" % (line,)
        return port, None
    return None, "ServerInfo 为空（没有路由行）"


def check_root(root: str, profile_path: str = None) -> dict:
    """RL-1 硬门（只读）：profile 公告端口 vs <root>/DBSrv/ServerInfo.txt 第三列。"""
    root = str(root)
    prof_path = profile_path or os.path.join(root, PROFILE_NAME)
    info = {
        "ok": False,
        "root": root,
        "profile": prof_path,
        "server_info": os.path.join(root, SERVER_INFO_REL),
    }
    try:
        prof = load_profile(prof_path)
        info.update(derive(prof))
    except GateError as ex:
        info["error"] = str(ex)
        info["detail"] = "profile 错误：%s（profile=%s）" % (ex, prof_path)
        return info
    si_path = info["server_info"]
    try:
        with open(si_path, "rb") as fh:
            data = fh.read()
    except OSError as ex:
        info["error"] = "读不了 ServerInfo：%s" % ex
        info["detail"] = "缺/读不了 %s：%s" % (si_path, ex)
        return info
    port, err = parse_server_info_first_port(data)
    if err:
        info["error"] = err
        info["detail"] = "%s：%s" % (si_path, err)
        return info
    info["server_info_port"] = port
    info["server_info_sha256"] = hashlib.sha256(data).hexdigest()
    div = "true" if info["declared_divergence"] else "false"
    decl = "true" if info["declared"] else "false"
    if port != info["announced_port"]:
        info["error"] = "announced mismatch"
        info["detail"] = (
            "ServerInfo 公告端口与 profile 不一致：profile=%s "
            "ports_by_role.game-gate[0]=%d server_info_game_gate=%s ⇒ announced_port=%d；"
            "%s 第三列=%d（listen_port=%d declared_divergence=%s declared=%s）"
            % (
                prof_path,
                info["listen_port"],
                info["announced_port"] if info["declared"] else "未声明(回退 game-gate)",
                info["announced_port"],
                si_path,
                port,
                info["listen_port"],
                div,
                decl,
            )
        )
        return info
    info["ok"] = True
    info["detail"] = (
        "公告端口一致：profile=%s listen_port=%d announced_port=%d server_info_port=%d "
        "declared_divergence=%s declared=%s"
        % (prof_path, info["listen_port"], info["announced_port"], port, div, decl)
    )
    return info


def format_line(info: dict) -> str:
    status = "OK" if info.get("ok") else "RED"
    div = "true" if info.get("declared_divergence") else "false"
    decl = "true" if info.get("declared") else "false"
    return (
        "SERVERINFO_GATE %s root=%s profile=%s listen_port=%s announced_port=%s "
        "server_info_port=%s declared_divergence=%s declared=%s detail=%s"
        % (
            status,
            info.get("root", "-"),
            info.get("profile", "-"),
            info.get("listen_port", "-"),
            info.get("announced_port", "-"),
            info.get("server_info_port", "-"),
            div,
            decl,
            info.get("detail", ""),
        )
    )


def rewrite_bytes(data: bytes, announced_port: int) -> tuple:
    """把 ServerInfo 每个有效路由行的第三列写成 str(announced_port)。

    保留前两列、CRLF/尾换行状态（无尾换行仍无尾换行 ⇒ 25B conformance 字节保真）。
    返回 (new_bytes, info)。
    """
    if not _is_port_int(announced_port):
        raise GateError("announced_port 非法：%r" % (announced_port,))
    lines = data.split(b"\n")
    out = []
    routes = 0
    old_ports = []
    for raw in lines:
        had_cr = raw.endswith(b"\r")
        body = raw[:-1] if had_cr else raw
        stripped = body.strip()
        if not stripped or stripped.startswith(b";"):
            out.append(raw)
            continue
        toks = stripped.split()
        if len(toks) < 3:
            raise GateError("ServerInfo 行列数 < 3：%r" % (body,))
        old_third = toks[2]
        try:
            old_ports.append(int(old_third.split(b",")[0].decode("ascii")))
        except (ValueError, UnicodeDecodeError) as ex:
            raise GateError("ServerInfo 第三列端口非法：%r" % (old_third,)) from ex
        new_toks = [toks[0], toks[1], str(int(announced_port)).encode("ascii")] + list(toks[3:])
        out.append(b" ".join(new_toks) + (b"\r" if had_cr else b""))
        routes += 1
    if routes == 0:
        raise GateError("ServerInfo 没有有效路由行")
    new_data = b"\n".join(out)
    port, err = parse_server_info_first_port(new_data)
    if err or port != int(announced_port):
        raise GateError("ServerInfo 写后校验失败：port=%r err=%r" % (port, err))
    return new_data, {
        "routes": routes,
        "old_ports": old_ports,
        "new_port": int(announced_port),
        "changed": new_data != data,
        "bytes": len(new_data),
        "sha256": hashlib.sha256(new_data).hexdigest(),
    }


def atomic_write(path: str, data: bytes) -> None:
    """同目录临时文件 + os.replace 原子替换（失败清理临时件）。"""
    directory = os.path.dirname(os.path.abspath(path))
    tmp = os.path.join(directory, ".%s.tmp.%d" % (os.path.basename(path), os.getpid()))
    try:
        with open(tmp, "wb") as fh:
            fh.write(data)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp, path)
    except BaseException:
        try:
            if os.path.exists(tmp):
                os.remove(tmp)
        except OSError:
            pass
        raise


def sync_root(root: str, profile_path: str = None, what_if: bool = False) -> dict:
    """按 profile 导出的公告端口同步 <root>/DBSrv/ServerInfo.txt 第三列（原子写）。"""
    root = str(root)
    prof_path = profile_path or os.path.join(root, PROFILE_NAME)
    info = {"ok": False, "root": root, "profile": prof_path, "what_if": bool(what_if)}
    try:
        prof = load_profile(prof_path)
        derived = derive(prof)
    except GateError as ex:
        info["error"] = str(ex)
        info["detail"] = str(ex)
        return info
    info.update(derived)
    si_path = os.path.join(root, SERVER_INFO_REL)
    try:
        with open(si_path, "rb") as fh:
            data = fh.read()
        new_data, rinfo = rewrite_bytes(data, derived["announced_port"])
    except (OSError, GateError) as ex:
        info["error"] = str(ex)
        info["detail"] = str(ex)
        return info
    info["rewrite"] = rinfo
    if not what_if and rinfo["changed"]:
        try:
            atomic_write(si_path, new_data)
        except OSError as ex:
            info["error"] = str(ex)
            info["detail"] = str(ex)
            return info
    if not what_if:
        check = check_root(root, prof_path)
        info["check"] = check
        info["ok"] = bool(check.get("ok"))
        if not info["ok"]:
            info["detail"] = check.get("detail", "写后校验 RED")
            return info
    else:
        info["ok"] = True
    info["detail"] = (
        "synced（%s）：listen_port=%d announced_port=%d old_ports=%s new_port=%d bytes=%d "
        "sha256=%s changed=%s declared_divergence=%s"
        % (
            "what-if" if what_if else "written",
            info["listen_port"],
            info["announced_port"],
            ",".join(str(p) for p in rinfo["old_ports"]),
            rinfo["new_port"],
            rinfo["bytes"],
            rinfo["sha256"],
            "true" if rinfo["changed"] else "false",
            "true" if info["declared_divergence"] else "false",
        )
    )
    return info


# ---------------------------------------------------------------------------
# selftest（离线、临时目录；含生成器临时根产出与 conformance 25B 字节保真）
# ---------------------------------------------------------------------------

def _selftest_profile(root: str, game_gate, announce_marker=("__absent__",), extra=None) -> str:
    os.makedirs(root, exist_ok=True)
    prof = {"ports_by_role": {"game-gate": game_gate if isinstance(game_gate, list) else [game_gate],
                              "game-svr": [15000]}}
    if announce_marker[0] != "__absent__":
        prof["server_info_game_gate"] = announce_marker[0]
    if extra:
        prof.update(extra)
    path = os.path.join(root, PROFILE_NAME)
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(prof, fh, ensure_ascii=False)
    return path


def _selftest_write_si(root: str, data: bytes) -> str:
    p = os.path.join(root, SERVER_INFO_REL)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as fh:
        fh.write(data)
    return p


def _selftest_generator(repo: str, tmp: str) -> list:
    """生成器临时根：--game-gate-port 17600 + --announce-game-gate-port 17200 两条路径。"""
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    import alt_port_profile as app  # noqa: E402  同目录工具
    checks = []
    mir = os.path.join(tmp, "mirserver")
    files = {
        "DBServer/dbsvr.conf": (
            "[Setup]\nServerPort=6000\nGatePort=5100\n"
            "[Server]\nMarketPort=5700\nIDSPort=5600\n"
            "[DataBase]\nConnctionString=Server=127.0.0.1;Port=3306;User Id=root;Password=;database=mir2_db;\n"
        ),
        "DBServer/AddrTable.txt": "10.10.0.163\n",
        "DBServer/ServerInfo.txt": "127.0.0.1 127.0.0.1 7200",
        "LoginSrv/logsrv.conf": (
            "[Server]\nGatePort=5500\nServerPort=5600\nRunPort=7200\nDBSPort=6000\n"
            "[DataBase]\nConnctionString=Server=127.0.0.1;Port=3306;User Id=root;Password=;database=mir2_account;\n"
        ),
        "LoginSrv/AddrTable.txt": "TestSrv Title1 10.10.0.102 10.10.0.102 10.10.0.102:7100\r\n",
        "LoginSrv/ServerAddr.txt": "10.10.0.163\r\n",
        "LoginSrv/UserLimit.txt": "TestSrv TestSrv 10000\r\n",
        "M2GameSvr/Server.conf": (
            "[Server]\nGatePort=5000\nDBPort=6000\nIDSPort=5600\n"
            "[DataBase]\nConnctionString=Server=127.0.0.1;Port=3306;User Id=root;Password=;database=mir2_data;\n"
        ),
        "LoginGate/config.conf": "[LoginGate]\nServerPort0=5500\nGatePort0=7000\n",
        "SelGate/config.conf": "[SelGate]\nServerPort0=5100\nGatePort0=7100\n",
        "RunGate/config.conf": (
            "[GameGate]\nCount=3\n"
            "ServerPort1=5000\nGatePort1=7200\n"
            "ServerPort2=5000\nGatePort2=7201\n"
            "ServerPort3=5000\nGatePort3=7202\n"
        ),
    }
    for rel, text in files.items():
        p = os.path.join(mir, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as fh:
            fh.write(text.encode("latin-1"))
    src_args = []
    for role, rel in (("db-srv", "DBServer/dbsvr.conf"),
                      ("login-srv", "LoginSrv/logsrv.conf")):
        src_args += ["--source", "%s=%s" % (role, os.path.join(mir, rel))]

    def gen(name, extra_cli):
        root = os.path.join(tmp, name)
        argv = ["generate", "--deploy", root, "--mir-server-root", mir, "--repo-root", repo]
        argv += src_args + ["--db-mode", "test"] + extra_cli
        rc = app.main(argv)
        return root, rc

    root, rc = gen("deploy-17600", ["--game-gate-port", "17600"])
    si = open(os.path.join(root, "DBSrv", "ServerInfo.txt"), "rb").read() \
        if os.path.isfile(os.path.join(root, "DBSrv", "ServerInfo.txt")) else b""
    rg = open(os.path.join(root, "RunGate", "config.conf"), "rb").read() \
        if os.path.isfile(os.path.join(root, "RunGate", "config.conf")) else b""
    conf = {}
    try:
        conf = json.load(open(os.path.join(root, PROFILE_NAME), encoding="utf-8"))
    except Exception:
        pass
    good_si = si == b"127.0.0.1 127.0.0.1 17600"
    good_rg = b"GatePort1=17600" in rg and b"GatePort2=17601" in rg and b"GatePort3=17602" in rg
    good_prof = (conf.get("ports_by_role", {}).get("game-gate") == [17600, 17601, 17602]
                 and conf.get("server_info_game_gate") == 17600)
    c = check_root(root) if good_si and good_prof else {"ok": False}
    checks.append((
        "generator --game-gate-port 17600 产出 ServerInfo=17600 + RunGate GatePort1=17600 + profile 一致",
        rc == 0 and good_si and good_rg and good_prof and c.get("ok") is True
        and c.get("declared_divergence") is False and c.get("listen_port") == 17600,
    ))
    # 显式公告偏差（conformance 口径）：listen 17600 / announce 17200，ServerInfo 25B 字节保真
    root2, rc2 = gen("deploy-announce-17200",
                     ["--game-gate-port", "17600", "--announce-game-gate-port", "17200"])
    si2 = open(os.path.join(root2, "DBSrv", "ServerInfo.txt"), "rb").read() \
        if os.path.isfile(os.path.join(root2, "DBSrv", "ServerInfo.txt")) else b""
    sha_ok = hashlib.sha256(si2).hexdigest().startswith("f60e6698f13ddcbd")
    c2 = check_root(root2) if sha_ok else {"ok": False}
    checks.append((
        "generator --announce-game-gate-port 17200 产出 25B sha f60e6698… 且 declared_divergence=true",
        rc2 == 0 and si2 == b"127.0.0.1 127.0.0.1 17200" and sha_ok
        and c2.get("ok") is True and c2.get("declared_divergence") is True
        and c2.get("listen_port") == 17600 and c2.get("announced_port") == 17200,
    ))
    return checks


def selftest() -> int:
    import tempfile
    checks = []

    def chk(cond, name):
        checks.append((name, bool(cond)))

    with tempfile.TemporaryDirectory(prefix="sigate-selftest-") as tmp:
        # 1) profile 17600 + ServerInfo 17200（无字段）⇒ RED 且点名两值/路径
        r = os.path.join(tmp, "r1")
        _selftest_profile(r, [17600])
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17200")
        info = check_root(r)
        line = format_line(info)
        chk(not info["ok"] and "17600" in info["detail"] and "17200" in info["detail"]
            and os.path.join(r, PROFILE_NAME) in info["detail"]
            and "declared_divergence=false" in line and line.startswith("SERVERINFO_GATE RED"),
            "profile 17600 + ServerInfo 17200（无字段）⇒ RED 含两值+profile+declared_divergence")

        # 2) profile 17600 + ServerInfo 17600（无字段）⇒ PASS declared_divergence=false
        r = os.path.join(tmp, "r2")
        _selftest_profile(r, [17600])
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17600")
        info = check_root(r)
        line = format_line(info)
        chk(info["ok"] and info["listen_port"] == 17600 and info["announced_port"] == 17600
            and info["declared"] is False and info["declared_divergence"] is False
            and "declared_divergence=false" in line and line.startswith("SERVERINFO_GATE OK"),
            "profile 17600 + ServerInfo 17600（无字段）⇒ PASS declared_divergence=false")

        # 3) profile 17600 + 字段 17200 + ServerInfo 17200 ⇒ PASS declared_divergence=true
        r = os.path.join(tmp, "r3")
        _selftest_profile(r, [17600], announce_marker=(17200,))
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17200")
        info = check_root(r)
        line = format_line(info)
        chk(info["ok"] and info["listen_port"] == 17600 and info["announced_port"] == 17200
            and info["declared"] is True and info["declared_divergence"] is True
            and "declared_divergence=true" in line and "listen_port=17600" in line
            and "announced_port=17200" in line,
            "字段 17200 + ServerInfo 17200 ⇒ PASS declared_divergence=true（公告 vs 监听可见）")

        # 4) 字段 17200 + ServerInfo 17600 ⇒ RED（点名两值）
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17600")
        info = check_root(r)
        chk(not info["ok"] and "17200" in info["detail"] and "17600" in info["detail"]
            and info["declared_divergence"] is True,
            "字段 17200 + ServerInfo 17600 ⇒ RED（两值+declared_divergence=true）")

        # 5) 生成器临时根（17600 默认 / 17200 公告显式偏差 + 25B sha）
        try:
            repo = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
            checks.extend(_selftest_generator(repo, tmp))
        except Exception as ex:  # 失败记 RED 不崩
            checks.append(("generator selftest 异常：%s" % ex, False))

        # 6) 同步：17200 → 17600 原子写、25B 无尾换行、无临时残留；再跑 idempotent
        r = os.path.join(tmp, "r6")
        _selftest_profile(r, [17600])
        si_p = _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17200")
        sres = sync_root(r)
        after = open(si_p, "rb").read()
        leftovers = [n for n in os.listdir(os.path.join(r, "DBSrv")) if ".tmp." in n]
        chk(sres["ok"] and after == b"127.0.0.1 127.0.0.1 17600" and len(after) == 25
            and not after.endswith(b"\n") and not leftovers,
            "sync 17200→17600：原子写 25B 无尾换行、临时件清空、写后 check OK")
        sres2 = sync_root(r)
        chk(sres2["ok"] and sres2["rewrite"]["changed"] is False
            and open(si_p, "rb").read() == after,
            "sync 幂等（已一致 changed=false，字节不变）")
        # what-if 不写
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 17200")
        sres3 = sync_root(r, what_if=True)
        chk(sres3["ok"] and open(si_p, "rb").read() == b"127.0.0.1 127.0.0.1 17200",
            "sync --what-if 不写文件")

        # 7) 畸形 profile / 缺 ServerInfo / 空 ServerInfo ⇒ RED 带原因
        r = os.path.join(tmp, "r7")
        os.makedirs(r)
        chk(not check_root(r)["ok"], "缺 profile ⇒ RED")
        _selftest_profile(r, [17600])
        chk(not check_root(r)["ok"], "缺 ServerInfo ⇒ RED")
        _selftest_write_si(r, b"")
        chk(not check_root(r)["ok"], "空 ServerInfo ⇒ RED")
        _selftest_write_si(r, b"127.0.0.1 127.0.0.1 notaport")
        chk(not check_root(r)["ok"], "ServerInfo 端口非数字 ⇒ RED")
        with open(os.path.join(r, PROFILE_NAME), "w", encoding="utf-8") as fh:
            json.dump({"ports_by_role": {"game-svr": [15000]}}, fh)
        chk(not check_root(r)["ok"], "profile 缺 game-gate ⇒ RED")

    # 汇集（_selftest_generator 追加在检查之后也统一打印）
    pass_n = 0
    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
        pass_n += 1 if ok else 0
    ok_all = pass_n == len(checks)
    print("server_info_gate selftest: %s %d/%d"
          % ("GREEN" if ok_all else "RED", pass_n, len(checks)))
    return 0 if ok_all else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="RF-1 ServerInfo 公告端口硬门 / 同步")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--sync", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--root", default="")
    ap.add_argument("--profile", default="")
    ap.add_argument("--what-if", action="store_true")
    ap.add_argument("--json", default="")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not (args.check or args.sync) or not args.root:
        ap.print_usage(sys.stderr)
        return 2
    if args.check and args.sync:
        print("server_info_gate: --check 与 --sync 互斥", file=sys.stderr)
        return 2
    info = (check_root(args.root, args.profile or None) if args.check
            else sync_root(args.root, args.profile or None, what_if=args.what_if))
    print(format_line(info))
    if not info.get("ok"):
        print("RED: " + str(info.get("detail", "unknown")), file=sys.stderr)
    if args.json:
        os.makedirs(os.path.dirname(os.path.abspath(args.json)), exist_ok=True)
        with open(args.json, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(info, fh, ensure_ascii=False, indent=2, sort_keys=True)
            fh.write("\n")
    return 0 if info.get("ok") else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
