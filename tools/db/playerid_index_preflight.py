#!/usr/bin/env python3
"""playerid_index_preflight — 窗口起栈前断言取档三表的 PlayerId 索引在位（卡 openmir2-fetch-read-pacing-followups）。

背景：`sql/mir2_db.sql` 的 dump **不含**三条 `IX_characters_*_PlayerId`（见
`docs/playerid-indexes-20261117.md`）；新环境/重建库漏索引没有自动检测，取档会退回全表扫描
（G 窗实测 10.8 条/s 的上限即来自此）。本工具 fail-closed：索引缺失或判不了 ⇒ 非零退出。

用法（窗口 preflight，放在起栈之前）：
  python -I -B tools/db/playerid_index_preflight.py --db mir2_test_db_r \
      [--mysql D:/mysql/mariadb-10.11.19-winx64/bin/mysql.exe] [--host 127.0.0.1] [--port 3306] \
      [--user root] [--password ''] [--explain] [--probe-player-id 1] \
      [--conf-file <db-srv conf>] [--conf-db-regex PATTERN] [--json]

  * `--conf-file`：若给出，则从配置文件里抽 `database=...`（默认正则）并与 `--db` 比对——
    防「连错库」（读到的库名必须等于栈配置库名）；抽不到 ⇒ rc=3（判不了）。
  * `--explain`：额外断言 `EXPLAIN SELECT * FROM <t> WHERE PlayerId=<N>` 走索引（`key` 为
    `IX_characters_<t>_PlayerId`、`type` ∈ ref/eq_ref/const/range）。

退出码：0 三条索引齐（且 --explain 通过）；2 缺索引/EXPLAIN 未走索引；3 判不了（连接失败/配置抽不到）；
4 用法错误。**密码只出现在 mysql 子进程 argv，不落任何输出。**

自测（无需 MySQL/网络）：`python -I -B tools/db/playerid_index_preflight.py --selftest`
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys

TABLES = ("characters_item", "characters_bagitem", "characters_storageitem")
DB_RE = re.compile(r"^[A-Za-z0-9_]+$")
DEFAULT_CONF_DB_RE = r"(?i)database\s*=\s*([A-Za-z0-9_]+)"
DEFAULT_MYSQL = r"D:\mysql\mariadb-10.11.19-winx64\bin\mysql.exe"
EXPLAIN_OK_TYPES = ("ref", "eq_ref", "const", "range")


def expected_index(table: str) -> str:
    return f"IX_{table}_PlayerId"


def parse_show_index(tsv: str) -> list[dict[str, str]]:
    """解析 `mysql --batch --raw -N` 的 SHOW INDEX 输出（制表符分隔，无表头）。"""
    rows: list[dict[str, str]] = []
    for line in tsv.splitlines():
        if not line.strip():
            continue
        cells = line.split("\t")
        if len(cells) < 5:
            continue
        rows.append(
            {
                "table": cells[0],
                "non_unique": cells[1],
                "key_name": cells[2],
                "seq_in_index": cells[3],
                "column": cells[4],
            }
        )
    return rows


def check_index(rows: list[dict[str, str]], table: str) -> str | None:
    """三条索引逐条核：存在、首列 PlayerId、非唯一。返回 None 表示通过，否则给失败原因。"""
    want = expected_index(table)
    hit = [r for r in rows if r["key_name"] == want]
    if not hit:
        return f"{table}: 缺索引 {want}"
    first = min(hit, key=lambda r: int(r["seq_in_index"]))
    if first["column"] != "PlayerId":
        return f"{table}: {want} 首列为 {first['column']}（应为 PlayerId）"
    if first["non_unique"] != "1":
        return f"{table}: {want} 是唯一索引（Non_unique={first['non_unique']}，应为 1）"
    return None


def parse_explain(tsv: str) -> tuple[str, str] | None:
    """解析 `EXPLAIN` 输出；返回 (type, key)。

    两种真实形态都要认（f1 真库接线打红的根因）：
    * 带表头（`SHOW`-style 输出 / 去掉 `-N`）：第 0 行表头、第 1 行数据；
    * **无表头**（本工具 `Mysql.rows` 一律 `-N`）：只有一行数据，按位置列取
      `id, select_type, table, type, possible_keys, key, ...` ⇒ cells[3]=type、cells[5]=key。
    判据：首行含 `select_type` ⇒ 表头分支，否则按位置列解析。
    """
    lines = [ln for ln in tsv.splitlines() if ln.strip()]
    if not lines:
        return None
    first = lines[0].split("\t")
    if "select_type" in first:
        if len(lines) < 2:
            return None
        cells = lines[1].split("\t")
        if len(cells) < len(first):
            return None
        row = dict(zip(first, cells))
        return row.get("type", ""), row.get("key", "")
    # 无表头：位置列。
    if len(first) < 6:
        return None
    return first[3], first[5]


def check_explain(tsv: str, table: str) -> str | None:
    got = parse_explain(tsv)
    if got is None:
        return f"{table}: EXPLAIN 输出不可解析"
    kind, key = got
    want = expected_index(table)
    if kind not in EXPLAIN_OK_TYPES or key != want:
        return f"{table}: EXPLAIN type={kind!r} key={key!r}（应走 {want}、type∈{EXPLAIN_OK_TYPES}）"
    return None


def conf_db_name(path: str, pattern: str) -> str | None:
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as fh:
            text = fh.read()
    except OSError:
        return None
    m = re.search(pattern, text)
    return m.group(1) if m else None


class Mysql:
    def __init__(self, path: str, host: str, port: int, user: str, password: str, db: str) -> None:
        self.path, self.host, self.port = path, host, port
        self.user, self.password, self.db = user, password, db

    def rows(self, sql: str) -> tuple[int, str, str]:
        argv = [
            self.path,
            "-h",
            self.host,
            "-P",
            str(self.port),
            "-u",
            self.user,
            f"--password={self.password}",
            "--batch",
            "--raw",
            "-N",
            "-e",
            sql,
            self.db,
        ]
        try:
            proc = subprocess.run(argv, capture_output=True, text=True, timeout=60, check=False)
        except (OSError, subprocess.TimeoutExpired) as e:  # noqa: BLE001 - 归类为「判不了」
            return 3, "", f"mysql 调用失败：{type(e).__name__}"
        return proc.returncode, proc.stdout, proc.stderr.strip()


def run(args: argparse.Namespace, client: Mysql) -> tuple[int, dict[str, object]]:
    report: dict[str, object] = {"db": client.db, "checks": [], "ok": False}
    if args.conf_file:
        conf_db = conf_db_name(args.conf_file, args.conf_db_regex)
        report["conf_db"] = conf_db
        if conf_db is None:
            report["error"] = "配置文件里抽不到 database=…，判不了（fail-closed）"
            return 3, report
        if conf_db != client.db:
            report["error"] = f"--db={client.db} 与配置库名 {conf_db} 不一致（防连错库）"
            return 3, report

    for table in TABLES:
        rc, out, err = client.rows(f"SHOW INDEX FROM {table}")
        if rc != 0:
            report["checks"].append({"table": table, "error": f"SHOW INDEX rc={rc}: {err}"})
            report["error"] = "SHOW INDEX 失败（fail-closed）"
            return 3, report
        failure = check_index(parse_show_index(out), table)
        entry: dict[str, object] = {"table": table, "index": expected_index(table), "ok": failure is None}
        if failure:
            entry["error"] = failure
        report["checks"].append(entry)

    if args.explain and all(c.get("ok") for c in report["checks"]):  # type: ignore[union-attr]
        for table in TABLES:
            sql = f"EXPLAIN SELECT * FROM {table} WHERE PlayerId={args.probe_player_id}"
            rc, out, err = client.rows(sql)
            if rc != 0:
                report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                return 3, report
            failure = check_explain(out, table)
            report["checks"].append(
                {"table": table, "explain": True, "ok": failure is None, **( {"error": failure} if failure else {})}
            )

    ok = all(c.get("ok") for c in report["checks"])  # type: ignore[union-attr]
    report["ok"] = ok
    return (0 if ok else 2), report


# ---------------------------------------------------------------- selftest

SHOW_INDEX_GOOD = "\n".join(
    [
        "characters_item\t0\tPRIMARY\t1\tId\tA\t111581\tNULL\tNULL\t\tBTREE\t\t\tNO",
        "characters_item\t1\tIX_characters_item_PlayerId\t1\tPlayerId\tA\t18626\tNULL\tNULL\t\tBTREE\t\t\tNO",
    ]
)
SHOW_INDEX_MISSING = "characters_item\t0\tPRIMARY\t1\tId\tA\t111581\tNULL\tNULL\t\tBTREE\t\t\tNO"
SHOW_INDEX_WRONG_COL = "\n".join(
    [
        "characters_item\t0\tPRIMARY\t1\tId\tA\t111581\tNULL\tNULL\t\tBTREE\t\t\tNO",
        "characters_item\t1\tIX_characters_item_PlayerId\t1\tId\tA\t18626\tNULL\tNULL\t\tBTREE\t\t\tNO",
    ]
)
SHOW_INDEX_UNIQUE = "characters_item\t0\tIX_characters_item_PlayerId\t1\tPlayerId\tA\t18626\tNULL\tNULL\t\tBTREE\t\t\tNO"
EXPLAIN_HEADER = "id\tselect_type\ttable\ttype\tpossible_keys\tkey\tkey_len\tref\trows\tExtra"
EXPLAIN_GOOD = EXPLAIN_HEADER + "\n" \
    "1\tSIMPLE\tcharacters_item\tref\tIX_characters_item_PlayerId\tIX_characters_item_PlayerId\t8\tconst\t13\t"


def show_good(table: str) -> str:
    return "\n".join(
        [
            f"{table}\t0\tPRIMARY\t1\tId\tA\t111581\tNULL\tNULL\t\tBTREE\t\t\tNO",
            f"{table}\t1\t{expected_index(table)}\t1\tPlayerId\tA\t18626\tNULL\tNULL\t\tBTREE\t\t\tNO",
        ]
    )


def explain_good(table: str) -> str:
    idx = expected_index(table)
    return EXPLAIN_HEADER + "\n" + f"1\tSIMPLE\t{table}\tref\t{idx}\t{idx}\t8\tconst\t13\t"


def explain_good_noheader(table: str) -> str:
    idx = expected_index(table)
    return f"1\tSIMPLE\t{table}\tref\t{idx}\t{idx}\t8\tconst\t13\t"
EXPLAIN_ALL = EXPLAIN_HEADER + "\n" \
    "1\tSIMPLE\tcharacters_item\tALL\tNULL\tNULL\tNULL\tNULL\t111581\tUsing where"
EXPLAIN_NOHEADER_REF = "1\tSIMPLE\tcharacters_item\tref\tIX_characters_item_PlayerId\tIX_characters_item_PlayerId\t8\tconst\t13\t"
EXPLAIN_NOHEADER_ALL = "1\tSIMPLE\tcharacters_item\tALL\tNULL\tNULL\tNULL\tNULL\t111581\tUsing where"


def _chk(cond: bool, name: str) -> bool:
    print(f"[selftest] {'PASS' if cond else 'FAIL'} {name}")
    return cond


def selftest() -> int:
    ok = True
    rows = parse_show_index(SHOW_INDEX_GOOD)
    ok &= _chk(check_index(rows, "characters_item") is None, "索引齐全 ⇒ 通过")
    ok &= _chk(check_index(parse_show_index(SHOW_INDEX_MISSING), "characters_item") is not None, "缺索引 ⇒ 失败")
    ok &= _chk(check_index(parse_show_index(SHOW_INDEX_WRONG_COL), "characters_item") is not None, "首列错 ⇒ 失败")
    ok &= _chk(check_index(parse_show_index(SHOW_INDEX_UNIQUE), "characters_item") is not None, "唯一索引 ⇒ 失败")
    ok &= _chk(check_explain(EXPLAIN_GOOD, "characters_item") is None, "EXPLAIN 走索引 ⇒ 通过")
    ok &= _chk(check_explain(EXPLAIN_ALL, "characters_item") is not None, "EXPLAIN 全扫 ⇒ 失败")
    ok &= _chk(parse_explain("") is None, "空 EXPLAIN ⇒ 不可解析")
    ok &= _chk(parse_explain(EXPLAIN_NOHEADER_REF) == ("ref", "IX_characters_item_PlayerId"), "无表头 EXPLAIN ⇒ 位置列解析")
    ok &= _chk(check_explain(EXPLAIN_NOHEADER_REF, "characters_item") is None, "无表头 EXPLAIN 走索引 ⇒ 通过")
    ok &= _chk(check_explain(EXPLAIN_NOHEADER_ALL, "characters_item") is not None, "无表头 EXPLAIN 全扫 ⇒ 失败")

    import tempfile, os  # noqa: PLC0415 - selftest 局部

    fd, path = tempfile.mkstemp(suffix=".conf")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            fh.write("[Setup]\nDatabase=mir2_test_db_r\n")
        ok &= _chk(conf_db_name(path, DEFAULT_CONF_DB_RE) == "mir2_test_db_r", "配置库名抽取（大小写不敏感）")
        ok &= _chk(conf_db_name(path, r"Nomatch=(\w+)") is None, "抽不到 ⇒ None")
    finally:
        os.unlink(path)

    # 端到端：注入假 client，断言 rc 与报告（连错库 / 缺索引 / 全绿）。
    class Fake(Mysql):
        def __init__(self, show: dict[str, str], explain: dict[str, str] | None = None) -> None:
            super().__init__("mysql", "h", 3306, "u", "", "db")
            self.show, self.explain = show, explain

        def rows(self, sql: str) -> tuple[int, str, str]:
            if sql.startswith("SHOW INDEX FROM "):
                table = sql[len("SHOW INDEX FROM "):]
                return 0, self.show.get(table, ""), ""
            if sql.startswith("EXPLAIN SELECT * FROM "):
                table = sql[len("EXPLAIN SELECT * FROM "):].split(" ")[0]
                if self.explain is None:
                    return 1, "", "boom"
                return 0, self.explain.get(table, ""), ""
            return 1, "", "unexpected"

    good = {t: show_good(t) for t in TABLES}
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=False, probe_player_id=1), Fake(good))
    ok &= _chk(rc == 0 and rep["ok"] is True, "三表齐 ⇒ rc=0")
    bad = dict(good)
    bad["characters_bagitem"] = SHOW_INDEX_MISSING
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=False, probe_player_id=1), Fake(bad))
    ok &= _chk(rc == 2 and rep["ok"] is False, "缺一张 ⇒ rc=2")
    all_scan = {t: EXPLAIN_ALL for t in TABLES}
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=True, probe_player_id=1), Fake(good, all_scan))
    ok &= _chk(rc == 2, "--explain 全扫 ⇒ rc=2")
    indexed = {t: explain_good(t) for t in TABLES}
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=True, probe_player_id=1), Fake(good, indexed))
    ok &= _chk(rc == 0, "--explain 走索引 ⇒ rc=0")
    indexed_nh = {t: explain_good_noheader(t) for t in TABLES}
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=True, probe_player_id=1), Fake(good, indexed_nh))
    ok &= _chk(rc == 0, "--explain 无表头（-N 真实形态）⇒ rc=0")
    all_scan_nh = {t: EXPLAIN_NOHEADER_ALL for t in TABLES}
    rc, rep = run(argparse.Namespace(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=True, probe_player_id=1), Fake(good, all_scan_nh))
    ok &= _chk(rc == 2, "--explain 无表头全扫 ⇒ rc=2")

    fd, path = tempfile.mkstemp(suffix=".conf")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            fh.write("Database=other_db\n")
        rc, _ = run(argparse.Namespace(conf_file=path, conf_db_regex=DEFAULT_CONF_DB_RE, explain=False, probe_player_id=1), Fake(good))
        ok &= _chk(rc == 3, "配置库名不一致 ⇒ rc=3（防连错库）")
    finally:
        os.unlink(path)

    print(f"[selftest] {'ALL PASS' if ok else 'FAILED'}")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="窗口起栈前断言 PlayerId 索引在位（fail-closed）")
    ap.add_argument("--mysql", default=DEFAULT_MYSQL)
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=3306)
    ap.add_argument("--user", default="root")
    ap.add_argument("--password", default="")
    ap.add_argument("--db", default=None)
    ap.add_argument("--conf-file", default=None)
    ap.add_argument("--conf-db-regex", default=DEFAULT_CONF_DB_RE)
    ap.add_argument("--explain", action="store_true")
    ap.add_argument("--probe-player-id", type=int, default=1)
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)

    if args.selftest:
        return selftest()
    if not args.db:
        print("playerid_index_preflight: --db 必填（或 --selftest）", file=sys.stderr)
        return 4
    if not DB_RE.match(args.db):
        print(f"playerid_index_preflight: 非法库名 {args.db!r}", file=sys.stderr)
        return 4

    client = Mysql(args.mysql, args.host, args.port, args.user, args.password, args.db)
    rc, report = run(args, client)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=1))
    else:
        print(f"db={report['db']} ok={report['ok']}")
        for c in report["checks"]:  # type: ignore[union-attr]
            state = "PASS" if c.get("ok") else "FAIL"
            extra = c.get("error", "")
            print(f"  [{state}] {c.get('table')}{' explain' if c.get('explain') else ''} {extra}".rstrip())
        if report.get("error"):
            print(f"  error: {report['error']}", file=sys.stderr)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
