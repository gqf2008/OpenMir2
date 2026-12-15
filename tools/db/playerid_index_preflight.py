#!/usr/bin/env python3
"""playerid_index_preflight — 窗口起栈前断言 DB-srv 8 条索引在位（卡 openmir2-fetch-read-pacing-followups / openmir2-dbsrv-save-load-serial）。

背景：`sql/mir2_db.sql` 的 dump 不含 DBSrv 取档/存档所需的二级索引。历史卡
`openmir2-fetch-read-pacing-followups` 只检查三张物品表的三条 PlayerId 单列索引
（`IX_characters_{item,bagitem,storageitem}_PlayerId`，见 `docs/playerid-indexes-20261117.md`）。
卡 `openmir2-dbsrv-save-load-serial` 追加 5 条（见 `docs/playerid-position-indexes-20261215.md`）：
  3 张物品表复合 (PlayerId, Position)、`characters_item_attr(PlayerId, MakeIndex)`、
  `characters_magic(PlayerId)`。索引缺失或判不了 ⇒ 非零退出（fail-closed）。

用法（窗口 preflight，放在起栈之前）：
  python -I -B tools/db/playerid_index_preflight.py --db mir2_test_db_r \
      [--mysql D:/mysql/mariadb-10.11.19-winx64/bin/mysql.exe] [--host 127.0.0.1] [--port 3306] \
      [--user root] [--password ''] [--explain] [--probe-player-id 1] \
      [--conf-file <db-srv conf>] [--conf-db-regex PATTERN] [--json]

  * 必需索引共 8 条（缺一 rc=2）：
      IX_characters_{item,bagitem,storageitem}_PlayerId         (PlayerId)            非唯一
      IX_characters_{item,bagitem,storageitem}_PlayerId_Position (PlayerId, Position) 非唯一
      IX_characters_item_attr_PlayerId_MakeIndex                 (PlayerId, MakeIndex) 非唯一
      IX_characters_magic_PlayerId                               (PlayerId)            非唯一
  * `--conf-file`：若给出，则从配置文件里抽 `database=...`（默认正则）并与 `--db` 比对——
    防「连错库」（读到的库名必须等于栈配置库名）；抽不到 ⇒ rc=3（判不了）。
  * `--explain`：额外用只读 EXPLAIN 断言实际执行计划：
      - 物品表 load `SELECT * FROM <t> WHERE PlayerId=<N>`：type∈ref/range/const/eq_ref，
        key ∈ {单列, 复合}；
      - 物品表槽 UPDATE（清空/更新两种 WHERE 形状，`PlayerId=<N> AND Position=0`）：
        **必须 key=IX_<t>_PlayerId_Position、type∈ref/range/const/eq_ref、rows<=1**；
        若优化器仍选单列或 rows>1 ⇒ rc=2（不得静默豁免；按 design R2 处置：记录计划、
        评估 ANALYZE 统计/另卡评估删单列）；
      - `characters_item_attr` load/update 走 attr 复合索引；`characters_magic` load/delete
        走 magic 单列索引。
  * 目标窗口库必须 rc=0；`mir2_bf_db` 当前仅 3 条单列、预期 rc=2（未应用 D-20261215 的
    预期部署缺口，非假绿）。主库 `mir2_db` 不在本工具授权范围。

退出码：0 八条索引齐（且 --explain 通过）；2 缺索引/索引列序错/唯一/EXPLAIN 不符；
3 判不了（连接失败/配置抽不到）；4 用法错误。**密码只出现在 mysql 子进程 argv，不落任何输出。**

自测（无需 MySQL/网络）：`python -I -B tools/db/playerid_index_preflight.py --selftest`
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys

ITEM_TABLES = ("characters_item", "characters_bagitem", "characters_storageitem")
TABLES = ("characters_item", "characters_bagitem", "characters_storageitem",
          "characters_item_attr", "characters_magic")
DB_RE = re.compile(r"^[A-Za-z0-9_]+$")
DEFAULT_CONF_DB_RE = r"(?i)database\s*=\s*([A-Za-z0-9_]+)"
DEFAULT_MYSQL = r"D:\mysql\mariadb-10.11.19-winx64\bin\mysql.exe"
EXPLAIN_OK_TYPES = ("ref", "eq_ref", "const", "range")

# 每个表必需的索引：索引名 -> 列序（非唯一）。
INDEX_SPECS: dict[str, tuple[tuple[str, tuple[str, ...]], ...]] = {
    "characters_item": (
        ("IX_characters_item_PlayerId", ("PlayerId",)),
        ("IX_characters_item_PlayerId_Position", ("PlayerId", "Position")),
    ),
    "characters_bagitem": (
        ("IX_characters_bagitem_PlayerId", ("PlayerId",)),
        ("IX_characters_bagitem_PlayerId_Position", ("PlayerId", "Position")),
    ),
    "characters_storageitem": (
        ("IX_characters_storageitem_PlayerId", ("PlayerId",)),
        ("IX_characters_storageitem_PlayerId_Position", ("PlayerId", "Position")),
    ),
    "characters_item_attr": (
        ("IX_characters_item_attr_PlayerId_MakeIndex", ("PlayerId", "MakeIndex")),
    ),
    "characters_magic": (
        ("IX_characters_magic_PlayerId", ("PlayerId",)),
    ),
}


def expected_index(table: str) -> str:
    """历史兼容：物品表单列索引名。"""
    return f"IX_{table}_PlayerId"


def composite_index(table: str) -> str:
    return f"IX_{table}_PlayerId_Position"


def attr_index() -> str:
    return "IX_characters_item_attr_PlayerId_MakeIndex"


def magic_index() -> str:
    return "IX_characters_magic_PlayerId"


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


def check_index(rows: list[dict[str, str]], table: str, name: str, columns: tuple[str, ...]) -> str | None:
    """核查一条索引：存在、列序完全等于 columns、非唯一。None 表示通过。"""
    hit = [r for r in rows if r["key_name"] == name]
    if not hit:
        return f"{table}: 缺索引 {name}"
    ordered = sorted(hit, key=lambda r: int(r["seq_in_index"]))
    cols = tuple(r["column"] for r in ordered)
    if cols != columns:
        return f"{table}: {name} 列序为 {list(cols)}（应为 {list(columns)}）"
    if any(r["non_unique"] != "1" for r in ordered):
        return f"{table}: {name} 是唯一索引（Non_unique={ordered[0]['non_unique']}，应为 1）"
    return None


def parse_explain(tsv: str) -> dict[str, str] | None:
    """解析 `EXPLAIN` 输出（带表头或 `mysql -N` 无表头）为 {type,key,rows}。

    带表头：按列名映射；无表头：id, select_type, table, type, possible_keys, key,
    key_len, ref, rows, Extra ⇒ cells[3]=type、cells[5]=key、cells[8]=rows。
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
        return {"type": row.get("type", ""), "key": row.get("key", ""), "rows": row.get("rows", "")}
    if len(first) < 9:
        return None
    return {"type": first[3], "key": first[5], "rows": first[8]}


def _rows_int(plan: dict[str, str]) -> int | None:
    raw = (plan.get("rows") or "").strip()
    if not raw or raw.upper() == "NULL":
        return None
    try:
        return int(raw)
    except ValueError:
        return None


def check_explain_select(tsv: str, table: str) -> str | None:
    """物品表 load：走单列或复合任一索引、type 有效。"""
    plan = parse_explain(tsv)
    if plan is None:
        return f"{table}: EXPLAIN 输出不可解析"
    allowed = {expected_index(table), composite_index(table)}
    if plan["type"] not in EXPLAIN_OK_TYPES or plan["key"] not in allowed:
        return (f"{table}: EXPLAIN type={plan['type']!r} key={plan['key']!r} "
                f"（应走 {sorted(allowed)}、type∈{EXPLAIN_OK_TYPES}）")
    return None


def check_explain_slot_update(tsv: str, table: str) -> str | None:
    """物品表槽 UPDATE：必须实际选中复合索引且 rows<=1。

    rows 是优化器统计估计；若仍选单列或 rows>1 ⇒ 失败（不得静默豁免；按 design R2 处置）。
    """
    plan = parse_explain(tsv)
    if plan is None:
        return f"{table}: EXPLAIN 输出不可解析"
    want = composite_index(table)
    if plan["type"] not in EXPLAIN_OK_TYPES or plan["key"] != want:
        return (f"{table}: 槽 UPDATE EXPLAIN type={plan['type']!r} key={plan['key']!r} "
                f"（必须 key={want}、type∈{EXPLAIN_OK_TYPES}；若优化器仍选单列，"
                f"不得静默豁免，按 design R2 记录计划/评估 ANALYZE/另卡评估删单列）")
    rows = _rows_int(plan)
    if rows is None or rows > 1:
        return (f"{table}: 槽 UPDATE EXPLAIN rows={plan.get('rows')!r}（统计估计应<=1；"
                f"rows>1 属统计漂移，按 design R2 处置，不得静默豁免）")
    return None


def check_explain_key(tsv: str, label: str, want_key: str) -> str | None:
    plan = parse_explain(tsv)
    if plan is None:
        return f"{label}: EXPLAIN 输出不可解析"
    if plan["type"] not in EXPLAIN_OK_TYPES or plan["key"] != want_key:
        return (f"{label}: EXPLAIN type={plan['type']!r} key={plan['key']!r} "
                f"（应走 {want_key}、type∈{EXPLAIN_OK_TYPES}）")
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

    indexes_ok = True
    for table in TABLES:
        rc, out, err = client.rows(f"SHOW INDEX FROM {table}")
        if rc != 0:
            report["checks"].append({"table": table, "error": f"SHOW INDEX rc={rc}: {err}", "ok": False})  # type: ignore[union-attr]
            report["error"] = "SHOW INDEX 失败（fail-closed）"
            return 3, report
        rows = parse_show_index(out)
        for name, columns in INDEX_SPECS[table]:
            failure = check_index(rows, table, name, columns)
            entry: dict[str, object] = {"table": table, "index": name, "ok": failure is None}
            if failure:
                entry["error"] = failure
                indexes_ok = False
            report["checks"].append(entry)  # type: ignore[union-attr]

    if args.explain:
        if not indexes_ok:
            report["error"] = "索引不全，跳过 EXPLAIN（先修索引，不静默豁免）"
        else:
            pid = args.probe_player_id

            def add(check_name: str, label: str, failure: str | None) -> None:
                entry: dict[str, object] = {
                    "table": label.split()[0], "explain": True, "check": check_name,
                    "ok": failure is None,
                }
                if failure:
                    entry["error"] = failure
                report["checks"].append(entry)  # type: ignore[union-attr]

            for table in ITEM_TABLES:
                sql = f"EXPLAIN SELECT * FROM {table} WHERE PlayerId={pid}"
                rc, out, err = client.rows(sql)
                if rc != 0:
                    report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                    return 3, report
                add("select", table, check_explain_select(out, table))

                clear_sql = (f"EXPLAIN UPDATE {table} SET Position = 0, MakeIndex = 0, StdIndex = 0, "
                             f"Dura = 0, DuraMax = 0 WHERE PlayerId = {pid} AND Position = 0 "
                             f"AND MakeIndex = 0 AND StdIndex = 0")
                rc, out, err = client.rows(clear_sql)
                if rc != 0:
                    report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                    return 3, report
                add("slot_clear", table, check_explain_slot_update(out, table))

                update_sql = (f"EXPLAIN UPDATE {table} SET Position = 0, MakeIndex = 0, StdIndex = 0, "
                              f"Dura = 0, DuraMax = 0 WHERE PlayerId = {pid} AND Position = 0")
                rc, out, err = client.rows(update_sql)
                if rc != 0:
                    report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                    return 3, report
                add("slot_update", table, check_explain_slot_update(out, table))

            attr_load = (f"EXPLAIN SELECT * FROM characters_item_attr "
                         f"WHERE PlayerId={pid} AND MakeIndex IN (0, 123)")
            rc, out, err = client.rows(attr_load)
            if rc != 0:
                report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                return 3, report
            add("attr_select", "characters_item_attr", check_explain_key(out, "characters_item_attr load", attr_index()))

            attr_upd = (f"EXPLAIN UPDATE characters_item_attr SET VALUE0 = VALUE0 "
                        f"WHERE PlayerId = {pid} AND MakeIndex = 123")
            rc, out, err = client.rows(attr_upd)
            if rc != 0:
                report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                return 3, report
            add("attr_update", "characters_item_attr", check_explain_key(out, "characters_item_attr update", attr_index()))

            magic_load = f"EXPLAIN SELECT * FROM characters_magic WHERE PlayerId={pid}"
            rc, out, err = client.rows(magic_load)
            if rc != 0:
                report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                return 3, report
            add("magic_select", "characters_magic", check_explain_key(out, "characters_magic load", magic_index()))

            magic_del = f"EXPLAIN DELETE FROM characters_magic WHERE PlayerId={pid}"
            rc, out, err = client.rows(magic_del)
            if rc != 0:
                report["error"] = f"EXPLAIN 失败（rc={rc}）：{err}"
                return 3, report
            add("magic_delete", "characters_magic", check_explain_key(out, "characters_magic delete", magic_index()))

    ok = all(c.get("ok") for c in report["checks"]) and report.get("error") is None  # type: ignore[union-attr]
    report["ok"] = ok
    return (0 if ok else 2), report


# ---------------------------------------------------------------- selftest

EXPLAIN_HEADER = "id\tselect_type\ttable\ttype\tpossible_keys\tkey\tkey_len\tref\trows\tExtra"


def explain_noheader(table: str, typ: str, key: str, rows: str = "1") -> str:
    return f"1\tSIMPLE\t{table}\t{typ}\t{key}\t{key}\t8\tconst\t{rows}\t"


def explain_header(table: str, typ: str, key: str, rows: str = "1") -> str:
    return EXPLAIN_HEADER + "\n" + explain_noheader(table, typ, key, rows)


def show_indexes(table: str, *, omit: set[str] | None = None, overrides: dict[str, tuple[str, tuple[str, ...], str]] | None = None) -> str:
    """生成 SHOW INDEX TSV。overrides: index_name -> (non_unique, cols, suffix_label) 用于造坏例。"""
    omit = omit or set()
    overrides = overrides or {}
    specs: list[tuple[str, tuple[str, ...]]] = [("PRIMARY", ("Id" if table not in ("characters_ablity", "characters_status", "characters_bonusability") else "PlayerId"))]
    specs += list(INDEX_SPECS[table])
    lines = []
    for name, cols in specs:
        if name in omit and name != "PRIMARY":
            continue
        non_unique = "0" if name == "PRIMARY" else "1"
        use_cols = cols
        if name in overrides:
            non_unique, use_cols, _ = overrides[name]
        for seq, col in enumerate(use_cols, 1):
            lines.append(f"{table}\t{non_unique}\t{name}\t{seq}\t{col}\tA\t100\tNULL\tNULL\t\tBTREE\t\t\tNO")
    return "\n".join(lines)


def _chk(cond: bool, name: str) -> bool:
    print(f"[selftest] {'PASS' if cond else 'FAIL'} {name}")
    return cond


def selftest() -> int:
    ok = True
    all_show = {t: show_indexes(t) for t in TABLES}
    attr_plan = explain_noheader("characters_item_attr", "ref", attr_index())
    magic_plan = explain_noheader("characters_magic", "ref", magic_index())

    class Fake(Mysql):
        def __init__(
            self,
            show: dict[str, str],
            *,
            load: dict[str, str] | None = None,
            slot_clear: dict[str, str] | None = None,
            slot_update: dict[str, str] | None = None,
            attr_load: str | None = None,
            attr_update: str | None = None,
            magic_load: str | None = None,
            magic_delete: str | None = None,
            explain_rc: int = 0,
            db: str = "db",
        ) -> None:
            super().__init__("mysql", "h", 3306, "u", "", db)
            self.show = show
            self.load = load or {}
            self.slot_clear = slot_clear or {}
            self.slot_update = slot_update or {}
            self.attr_load = attr_load if attr_load is not None else attr_plan
            self.attr_update = attr_update if attr_update is not None else attr_plan
            self.magic_load = magic_load if magic_load is not None else magic_plan
            self.magic_delete = magic_delete if magic_delete is not None else magic_plan
            self.explain_rc = explain_rc

        def rows(self, sql: str) -> tuple[int, str, str]:
            if sql.startswith("SHOW INDEX FROM "):
                table = sql[len("SHOW INDEX FROM "):]
                return 0, self.show.get(table, ""), ""
            if self.explain_rc != 0:
                return self.explain_rc, "", "boom"
            if sql.startswith("EXPLAIN SELECT * FROM characters_item_attr"):
                return 0, self.attr_load, ""
            if sql.startswith("EXPLAIN UPDATE characters_item_attr"):
                return 0, self.attr_update, ""
            if sql.startswith("EXPLAIN SELECT * FROM characters_magic"):
                return 0, self.magic_load, ""
            if sql.startswith("EXPLAIN DELETE FROM characters_magic"):
                return 0, self.magic_delete, ""
            if sql.startswith("EXPLAIN SELECT * FROM "):
                table = sql[len("EXPLAIN SELECT * FROM "):].split(" ")[0]
                return 0, self.load.get(table, ""), ""
            if sql.startswith("EXPLAIN UPDATE "):
                table = sql[len("EXPLAIN UPDATE "):].split(" ")[0]
                if "AND MakeIndex = 0 AND StdIndex = 0" in sql:
                    return 0, self.slot_clear.get(table, ""), ""
                return 0, self.slot_update.get(table, ""), ""
            return 1, "", "unexpected"

    def ns(**kw: object) -> argparse.Namespace:
        base = dict(conf_file=None, conf_db_regex=DEFAULT_CONF_DB_RE, explain=False, probe_player_id=1)
        base.update(kw)
        return argparse.Namespace(**base)

    good_load = {t: explain_noheader(t, "ref", expected_index(t)) for t in ITEM_TABLES}
    good_slot = {t: explain_noheader(t, "range", composite_index(t), "1") for t in ITEM_TABLES}

    rc, rep = run(ns(), Fake(all_show))
    ok &= _chk(rc == 0 and rep["ok"] is True, "8 条索引齐 ⇒ rc=0")
    for label, table, omit in [
        ("缺单列 characters_item", "characters_item", {"IX_characters_item_PlayerId"}),
        ("缺复合 characters_bagitem", "characters_bagitem", {"IX_characters_bagitem_PlayerId_Position"}),
        ("缺 attr 复合", "characters_item_attr", {"IX_characters_item_attr_PlayerId_MakeIndex"}),
        ("缺 magic 单列", "characters_magic", {"IX_characters_magic_PlayerId"}),
    ]:
        hit = dict(all_show)
        hit[table] = show_indexes(table, omit=omit)
        rc, rep = run(ns(), Fake(hit))
        ok &= _chk(rc == 2 and rep["ok"] is False, f"{label} ⇒ rc=2")
    bad_order = dict(all_show)
    bad_order["characters_item"] = show_indexes(
        "characters_item",
        overrides={"IX_characters_item_PlayerId_Position": ("1", ("Position", "PlayerId"), "order")},
    )
    rc, rep = run(ns(), Fake(bad_order))
    ok &= _chk(rc == 2, "复合列序错 ⇒ rc=2")
    bad_unique = dict(all_show)
    bad_unique["characters_item"] = show_indexes(
        "characters_item",
        overrides={"IX_characters_item_PlayerId_Position": ("0", ("PlayerId", "Position"), "unique")},
    )
    rc, rep = run(ns(), Fake(bad_unique))
    ok &= _chk(rc == 2, "复合为唯一索引 ⇒ rc=2")
    bad_unique_single = dict(all_show)
    bad_unique_single["characters_item"] = show_indexes(
        "characters_item",
        overrides={"IX_characters_item_PlayerId": ("0", ("PlayerId",), "unique")},
    )
    rc, rep = run(ns(), Fake(bad_unique_single))
    ok &= _chk(rc == 2, "单列为唯一索引 ⇒ rc=2")

    # EXPLAIN 解析（表头/无表头）。
    parsed = parse_explain(explain_header("characters_item", "ref", expected_index("characters_item"), "13"))
    ok &= _chk(parsed == {"type": "ref", "key": expected_index("characters_item"), "rows": "13"}, "带表头 EXPLAIN 解析")
    parsed_nh = parse_explain(explain_noheader("characters_item", "range", composite_index("characters_item"), "1"))
    ok &= _chk(parsed_nh == {"type": "range", "key": composite_index("characters_item"), "rows": "1"}, "无表头 EXPLAIN 解析")
    ok &= _chk(parse_explain("") is None, "空 EXPLAIN ⇒ 不可解析")

    # --explain 全绿：load 允许单列或复合；槽 UPDATE 必须复合 rows<=1。
    mixed_load = dict(good_load)
    mixed_load["characters_bagitem"] = explain_noheader("characters_bagitem", "ref", composite_index("characters_bagitem"), "46")
    rc, rep = run(ns(explain=True), Fake(all_show, load=mixed_load, slot_clear=good_slot, slot_update=good_slot))
    ok &= _chk(rc == 0 and rep["ok"] is True, "--explain load 单列/复合+槽复合 rows=1 ⇒ rc=0")

    all_scan = {t: explain_noheader(t, "ALL", "NULL", "95076") for t in ITEM_TABLES}
    rc, rep = run(ns(explain=True), Fake(all_show, load=all_scan, slot_clear=good_slot, slot_update=good_slot))
    ok &= _chk(rc == 2, "--explain load 全扫 ⇒ rc=2")
    single_slot = {t: explain_noheader(t, "range", expected_index(t), "13") for t in ITEM_TABLES}
    rc, rep = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=single_slot, slot_update=good_slot))
    ok &= _chk(rc == 2, "--explain 槽清空仍选单列 ⇒ rc=2（不静默豁免）")
    rc, rep = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=good_slot, slot_update=single_slot))
    ok &= _chk(rc == 2, "--explain 槽更新仍选单列 ⇒ rc=2（不静默豁免）")
    rows2_slot = {t: explain_noheader(t, "range", composite_index(t), "2") for t in ITEM_TABLES}
    rc, rep = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=rows2_slot, slot_update=good_slot))
    ok &= _chk(rc == 2, "--explain 槽 UPDATE rows=2（统计漂移）⇒ rc=2")
    bad_attr = explain_noheader("characters_item_attr", "ALL", "NULL", "100")
    rc, rep = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=good_slot, slot_update=good_slot,
                                        attr_load=bad_attr))
    ok &= _chk(rc == 2, "--explain attr load 未走 attr 复合 ⇒ rc=2")
    bad_magic = explain_noheader("characters_magic", "ALL", "NULL", "8")
    rc, rep = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=good_slot, slot_update=good_slot,
                                        magic_delete=bad_magic))
    ok &= _chk(rc == 2, "--explain magic delete 未走 magic 索引 ⇒ rc=2")

    # 配置库名抽取 / 防连错库 / 连接失败。
    import os
    import tempfile  # noqa: PLC0415 - selftest 局部

    fd, path = tempfile.mkstemp(suffix=".conf")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            fh.write("[Setup]\nDatabase=mir2_test_db_r\n")
        ok &= _chk(conf_db_name(path, DEFAULT_CONF_DB_RE) == "mir2_test_db_r", "配置库名抽取（大小写不敏感）")
        ok &= _chk(conf_db_name(path, r"Nomatch=(\w+)") is None, "抽不到 ⇒ None")
        rc, _ = run(ns(conf_file=path), Fake(all_show, db="mir2_test_db_r"))
        ok &= _chk(rc == 0, "配置库名一致 ⇒ rc=0")
    finally:
        os.unlink(path)
    fd, path = tempfile.mkstemp(suffix=".conf")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            fh.write("Database=other_db\n")
        rc, _ = run(ns(conf_file=path), Fake(all_show))
        ok &= _chk(rc == 3, "配置库名不一致 ⇒ rc=3（防连错库）")
    finally:
        os.unlink(path)
    rc, _ = run(ns(explain=True), Fake(all_show, load=good_load, slot_clear=good_slot, slot_update=good_slot,
                                       explain_rc=1))
    ok &= _chk(rc == 3, "EXPLAIN 调用失败 ⇒ rc=3（判不了）")

    print(f"[selftest] {'ALL PASS' if ok else 'FAILED'}")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="窗口起栈前断言 DB-srv 所需 8 条索引在位（fail-closed）")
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
            label = str(c.get("table", ""))
            if c.get("explain"):
                label += f" explain:{c.get('check', '')}"
            elif c.get("index"):
                label += f" {c.get('index')}"
            extra = c.get("error", "")
            print(f"  [{state}] {label} {extra}".rstrip())
        if report.get("error"):
            print(f"  error: {report['error']}", file=sys.stderr)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
