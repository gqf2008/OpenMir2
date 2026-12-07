#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""脚本宿主缺省实现台账的自检门（卡 `openmir2-script-host-noop-audit`）。

纯标准库、零副作用（`check` 只读）。子命令：

  check [--strict-lines]   校验台账（JSON）与仓库现状一致；rc=0 绿 / rc=1 红
  selftest                 跑 check 绿 + 三颗牙（各自期望红），并证明真实台账未被动过（sha256）
  mutate X                 历史文档中的调试形态（未实现）；现按未知参数 rc=2 fail-closed

**参数 fail-closed**（卡 `openmir2-gate-ref-residuals`）：本门只认 `check` / `selftest` /
`--strict-lines` / `-h` / `--help`；任何其它 token（例如 `--ref`、`--ref=HEAD`）都 ⇒ rc=2
并在 stderr 打印 `unknown argument '<token>'` + 一行 usage。旧行为把非 `--` token 当子命令，
于是 `--ref HEAD` 的 rc=2 只是「`HEAD` 被当成子命令」而**不是参数校验**；现在两种形态都被
明确拒绝（selftest 断言 stderr 点名未知参数，避免「碰巧 rc=2」冒充真拒绝）。

台账：同目录 `script_host_noop_audit.json`

**证据口径（复审 `94718b41` finding-1 后改）**：
  - `oracle`（`src/**`，冻结面）按 **file:line 精确**核行——oracle 不随分支漂移。
  - `mod` / `evidence`（`npc.rs`、`engine/mod.rs`，热文件）按 **符号**核：
      * `mod`：该文件里存在 `fn <name>` 声明；`mod_line` 仅作文档参考。
      * `evidence`：`impl` 块里存在该方法（语义核）；行号在**默认模式只 WARN、永不判红**，
        `--strict-lines` 时才要求与 `fn` 声明行**逐行相等**。
    ⇒ 别的分支给 `npc.rs` 加/删行（不增删覆写）不会把门判红；需要精确行号时跑 `--strict-lines`。

判红口径（缺一即红）：
  ① 结构：171 行 = ScriptPlayer 168 + ScriptNpc 3（2026-12-05 卡 `openmir2-marry-pose` +3：`bind_dear_human`/`bind_pose_dear_human`/`clear_force_un_marry_dear`）；verdict/safe_kind 计数一致；无重名
  ② 每条 `mod`：文件存在且含 `fn <name>`（strict 时还要求行号命中该声明）
  ③ 每条 `oracle`：文件存在、行号在范围内、该行含（空白归一后的）所引文本
  ④ `needs_card` ⇒ 方法名**不在**对应宿主 impl 块
  ⑤ `safe`+`host_overridden` ⇒ 在 impl 块内，evidence 的 impl/method/line 自洽且行落在块内
  ⑥ `safe`+`equivalent|approximation` ⇒ 未覆写、reason ≥30 字、safe_kind 合法
  ⑦ `covered` ⇒ card ∈ 在途卡集合，且方法未被覆写
  ⑧ 四张子卡 id 都在 `subcards` 里，被引用的行确实指向该卡
  ⑨ **源 ↔ 台账同步**（卡 `openmir2-script-host-setters`）：`engine/mod.rs` 里
     `ScriptPlayer`/`ScriptNpc` 的**每一个缺省实现**都必须有台账行，或在 `DEFAULT_EXEMPT`
     里带理由登记；反向，台账每一行都必须仍能在源里找到缺省实现（防重命名/删除后陈旧）
"""

import contextlib
import hashlib
import io
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..', '..', '..'))
LEDGER = os.path.join(HERE, 'script_host_noop_audit.json')
NPC_RS = os.path.join(ROOT, 'mir2-rs', 'bins', 'game-svr', 'src', 'npc.rs')

KNOWN_CARDS = {
    # `openmir2-gm-script-host-seam` 已合并落地（master 73c39cca）并覆写了
    # permission / set_permission / process_user_line_msg ⇒ 不再是「在途卡」。
    'openmir2-script-sendmsg-host',
}
SUBCARDS = {
    'openmir2-script-action-var-text',
    'openmir2-script-envir-root-host',
    'openmir2-script-dyn-var-host',
    'openmir2-script-user-account',
}
ENGINE_MOD = os.path.join(ROOT, 'mir2-rs', 'crates', 'script', 'src', 'engine', 'mod.rs')
# 缺省实现但**不进台账**的四条：台账口径 = C# 处理器直接调用的 `IPlayerActor` 面，
# 这四条是本引擎内部的收口/查询辅助（无同名 C# 方法）。每条都要写理由；
# 源里消失后会判红（防陈旧豁免）。
DEFAULT_EXEMPT = {
    'take_say_abort': '引擎内部说词中断位（C# `ProcessSayMsg` 的 BoAbortSay 语义，无对标方法）',
    'take_world_actions': '世界副作用队列出队（宿主脚本尾应用），本仓特有通道',
    'use_item_name_count': '装备位按名计数辅助（`CHECKITEMW` 名字型），C# 无同名方法',
    'use_item_slot_present': '装备位存在性辅助，C# 无同名方法',
}
TRAIT_OF = {'player': 'ScriptPlayer', 'npc': 'ScriptNpc'}
VERDICTS = {'safe', 'needs_card', 'covered'}
SAFE_KINDS = {'overridden', 'equivalent', 'approximation'}
IMPL_OF = {'player': 'ScriptPlayer for NpcPlayer', 'npc': 'ScriptNpc for HostNpc'}


def norm(s):
    return re.sub(r'\s+', ' ', s).strip()


def read_lines(path):
    with open(path, encoding='utf-8', errors='replace') as f:
        return f.read().split('\n')


def parse_trait_defaults(path):
    """解析 `ScriptPlayer`/`ScriptNpc` 里**有缺省体**的方法（`{…}` 而非仅 `;` 声明）。

    只看 trait 体内 4 空格缩进的 `fn` 成员（方法体里的嵌套 `fn` 缩进更深，不误收）。
    返回值 `{trait_key: [name, ...]}`（trait_key 与台账的 `trait` 字段同域）。
    """
    lines = read_lines(path)
    out = {'player': [], 'npc': []}
    cur = None
    for i, l in enumerate(lines):
        m = re.match(r'pub trait (ScriptPlayer|ScriptNpc)\b', l)
        if m:
            cur = 'player' if m.group(1) == 'ScriptPlayer' else 'npc'
            continue
        if cur is not None and l.rstrip() == '}':
            cur = None
            continue
        if cur is None:
            continue
        mm = re.match(r'^    fn\s+([A-Za-z0-9_]+)', l)
        if not mm:
            continue
        body = ''
        j = i
        while j < len(lines):
            body += lines[j]
            if ';' in lines[j] or '{' in lines[j]:
                break
            j += 1
        # 有 `{` 且 `{` 在第一个 `;` 之前 ⇒ 缺省体；否则是仅声明（`;`）的必需方法。
        has_brace = '{' in body
        has_semi = ';' in body
        if has_brace and (not has_semi or body.index('{') < body.index(';')):
            out[cur].append(mm.group(1))
    return out


def parse_impls(path):
    """返回 {impl_name: dict(methods=set, line_of=dict, start=int, end=int)}。"""
    lines = read_lines(path)
    out = {}
    for i, l in enumerate(lines):
        m = re.search(r'impl\s+(Script(?:Player|Npc))\s+for\s+(NpcPlayer|HostNpc)', l)
        if not m:
            continue
        end = i + 1
        while end < len(lines) and lines[end].rstrip() != '}':
            end += 1
        key = '%s for %s' % (m.group(1), m.group(2))
        methods, line_of = set(), {}
        for j in range(i + 1, end):
            mm = re.match(r'\s*fn\s+([A-Za-z0-9_]+)', lines[j])
            if mm:
                methods.add(mm.group(1))
                line_of.setdefault(mm.group(1), j + 1)
        out[key] = dict(methods=methods, line_of=line_of, start=i + 1, end=end)
    return out


class Ctx:
    def __init__(self, strict_lines=False):
        self.strict = strict_lines
        self.impls = parse_impls(NPC_RS)
        self.defaults = parse_trait_defaults(ENGINE_MOD)
        self._mod_cache = {}
        self.warnings = []

    def mod_lines(self, path):
        if path not in self._mod_cache:
            self._mod_cache[path] = read_lines(path)
        return self._mod_cache[path]


def _validate_row(r, ctx, errs, warns):
    """单行校验（异常由调用方兜底成干净 RED 并点名）。"""
    name = r.get('name')
    tag = '`%s`' % name
    v = r.get('verdict')
    if v not in VERDICTS:
        errs.append('%s verdict 非法: %r' % (tag, v))
    if r.get('kind') not in {'noop', 'const', 'delegate'}:
        errs.append('%s kind 非法: %r' % (tag, r.get('kind')))
    if not r.get('semantics'):
        errs.append('%s 缺 semantics' % tag)
    if not r.get('reason'):
        errs.append('%s 缺 reason' % tag)

    # ② mod：符号定位（行号默认只 WARN；strict 才要求精确）
    mf = r.get('mod_file') or ''
    mpath = os.path.join(ROOT, mf)
    if not os.path.isfile(mpath):
        errs.append('%s mod 文件不存在: %r' % (tag, mf))
    else:
        mlines = ctx.mod_lines(mpath)
        hits = [i + 1 for i, l in enumerate(mlines)
                if re.search(r'\bfn\s+' + re.escape(name) + r'\b', l)]
        if not hits:
            errs.append('%s mod 文件里找不到 fn 声明: %s' % (tag, mf))
        elif ctx.strict and r.get('mod_line') not in hits:
            errs.append('%s mod_line %r 不在 fn 声明行 %s 里（strict）' % (tag, r.get('mod_line'), hits))
        elif r.get('mod_line') not in hits:
            warns.append('%s mod_line %r 已漂移（现为 %s）；符号核通过' % (tag, r.get('mod_line'), hits))

    # ③ oracle：冻结面（src/**），两种模式都精确核行
    o = r.get('oracle')
    if not o:
        errs.append('%s 缺 oracle file:line（本台账所有行都应可核）' % tag)
    else:
        path = os.path.join(ROOT, o.get('file', ''))
        if not os.path.isfile(path):
            errs.append('%s oracle 文件不存在: %s' % (tag, o.get('file')))
        else:
            olines = read_lines(path)
            ln = o.get('line') or 0
            if not isinstance(ln, int) or ln < 1 or ln > len(olines):
                errs.append('%s oracle 行号越界: %s:%r' % (tag, o.get('file'), ln))
            elif norm(o.get('text', '')) not in norm(olines[ln - 1]):
                errs.append('%s oracle 行上不含所引文本: %s:%d' % (tag, o.get('file'), ln))

    # ④⑤⑥⑦ 覆写一致性（语义判定，两种模式都硬性）
    impl = ctx.impls[IMPL_OF[r['trait']]]
    is_impl = name in impl['methods']
    actual = impl['line_of'].get(name)
    if v == 'needs_card':
        if is_impl:
            errs.append('%s 判「需开卡」但 %s 已覆写（npc.rs:%r）'
                        % (tag, IMPL_OF[r['trait']], actual))
    elif v == 'covered':
        if r.get('card') not in KNOWN_CARDS:
            errs.append('%s covered 指向未知卡: %r' % (tag, r.get('card')))
        if is_impl:
            errs.append('%s covered 但 %s 已覆写 ⇒ 不该再挂在在途卡下' % (tag, IMPL_OF[r['trait']]))
    else:
        kind = r.get('safe_kind')
        if kind not in SAFE_KINDS:
            errs.append('%s safe 行 safe_kind 非法: %r' % (tag, kind))
        elif kind == 'overridden':
            if not r.get('host_overridden') or not is_impl:
                errs.append('%s 标「已覆写」但 %s impl 块里没有该方法'
                            % (tag, IMPL_OF[r['trait']]))
            ev = r.get('evidence')
            if not isinstance(ev, dict) or not ev:
                errs.append('%s 标「已覆写」但缺 evidence 对象' % tag)
            else:
                if ev.get('impl') != IMPL_OF[r['trait']]:
                    errs.append('%s evidence.impl 与 trait 不符: %r' % (tag, ev.get('impl')))
                if ev.get('method') != name:
                    errs.append('%s evidence.method 与行名不符: %r' % (tag, ev.get('method')))
                ln = ev.get('line')
                if ctx.strict:
                    if actual is None:
                        errs.append('%s evidence 方法不在 impl 块内（strict）' % tag)
                    elif ln != actual:
                        errs.append('%s evidence.line %r ≠ 声明行 %d（strict）' % (tag, ln, actual))
                else:
                    # 默认模式：行号只作文档参考 —— 别的分支给热文件加/删行（哪怕整块前移）
                    # 都只 WARN，绝不判红。
                    if not isinstance(ln, int) or not (impl['start'] < ln <= impl['end']):
                        warns.append('%s evidence.line %r 已越出 impl 块 [%d,%d]（现为 %r）；符号核通过'
                                     % (tag, ln, impl['start'], impl['end'], actual))
                    elif ln != actual:
                        warns.append('%s evidence.line %d 已漂移（现为 %r）；符号核通过'
                                     % (tag, ln, actual))
        else:
            if r.get('host_overridden') or is_impl:
                errs.append('%s 标「%s」但宿主已覆写 ⇒ 口径矛盾' % (tag, kind))
            if len((r.get('reason') or '')) < 30:
                errs.append('%s 判安全但理由过短（需给出等价/近似证明）' % tag)

    # ⑧ 子卡
    sc = r.get('subcard')
    if sc is not None:
        if sc not in SUBCARDS:
            errs.append('%s subcard 未知: %r' % (tag, sc))
        if v != 'needs_card':
            errs.append('%s 非 needs_card 却挂了子卡' % tag)


def validate(doc, ctx):
    errs = []
    warns = ctx.warnings

    def need(cond, msg):
        if not cond:
            errs.append(msg)

    rows = doc.get('rows') or []
    need(doc.get('card') == 'openmir2-script-host-noop-audit', 'card id 不符')
    need(isinstance(doc.get('base_oid'), str) and len(doc['base_oid']) >= 7, '缺 base_oid')
    need(bool(doc.get('line_baseline')), '缺 line_baseline（证据行号基线）')
    need(len(rows) == 171, '行数应为 171（ScriptPlayer 168 + ScriptNpc 3），实为 %d' % len(rows))
    traits = [r.get('trait') for r in rows]
    need(traits.count('player') == 168, 'player 缺省实现应为 168，实为 %d' % traits.count('player'))
    need(traits.count('npc') == 3, 'npc 缺省实现应为 3，实为 %d' % traits.count('npc'))
    names = [r.get('name') for r in rows]
    need(len(names) == len(set(names)),
         '台账有重名方法: %s' % sorted({n for n in names if names.count(n) > 1}))
    cnt = {v: sum(1 for r in rows if r.get('verdict') == v) for v in VERDICTS}
    need(cnt['safe'] + cnt['needs_card'] + cnt['covered'] == len(rows), 'verdict 三态未覆盖全部行')
    sk = {k: sum(1 for r in rows if r.get('safe_kind') == k) for k in SAFE_KINDS}
    need(sum(sk.values()) == cnt['safe'],
         'safe_kind 计数(%d)与 safe 行数(%d)不符' % (sum(sk.values()), cnt['safe']))
    declared = doc.get('counts') or {}
    for k in ('safe', 'needs_card', 'covered'):
        need(declared.get(k) == cnt[k],
             'counts.%s 声明 %r 与实算 %d 不符' % (k, declared.get(k), cnt[k]))
    for k, v in sk.items():
        if 'safe_kind' in declared:
            need(declared['safe_kind'].get(k) == v,
                 'counts.safe_kind.%s 声明 %r 与实算 %d 不符'
                 % (k, declared['safe_kind'].get(k), v))

    for impl_name in IMPL_OF.values():
        need(impl_name in ctx.impls and ctx.impls[impl_name]['methods'],
             '解析不到 impl %s（npc.rs 结构变了？）' % impl_name)

    for r in rows:
        try:
            _validate_row(r, ctx, errs, warns)
        except Exception as e:  # noqa: BLE001 —— 门自身异常也必须干净 RED 并点名
            errs.append('`%s` 校验过程异常（门 bug 或台账形态非法）: %s: %s'
                        % (r.get('name'), type(e).__name__, e))

    # ⑨ 源 ↔ 台账同步（卡 `openmir2-script-host-setters`）：防「mod.rs 新增 setter 缺省体、
    #    台账没补行」的静默缺口；反向防重命名/删除后的陈旧行。
    ledger_by_trait = {'player': set(), 'npc': set()}
    for r in rows:
        if r.get('trait') in ledger_by_trait:
            ledger_by_trait[r['trait']].add(r.get('name'))
    for trait, src_trait in TRAIT_OF.items():
        parsed = ctx.defaults.get(trait) or []
        if not parsed:
            errs.append('解析不到 `%s` 的缺省实现（mod.rs 结构变了？）' % src_trait)
            continue
        parsed_set = set(parsed)
        for n in sorted(parsed_set - ledger_by_trait[trait] - set(DEFAULT_EXEMPT)):
            errs.append('源里新增了缺省实现 `%s::%s` 但台账没有行（补行或登记豁免）'
                        % (src_trait, n))
        for n in sorted(ledger_by_trait[trait] - parsed_set):
            errs.append('台账行 `%s` 在 `%s` 里已无缺省实现（删行或复核重名）'
                        % (n, src_trait))
    for n, why in DEFAULT_EXEMPT.items():
        if n not in (ctx.defaults.get('player') or []):
            errs.append('豁免 `%s` 在源里找不到缺省实现（豁免陈旧：%s）' % (n, why))

    declared_subs = {s.get('id') for s in (doc.get('subcards') or [])}
    need(declared_subs == SUBCARDS,
         'subcards 声明与门内置集合不一致: %s' % sorted(declared_subs ^ SUBCARDS))
    for s in doc.get('subcards') or []:
        need(isinstance(s.get('oid'), str) and len(s['oid']) == 40,
             '子卡 %s 的 oid 非法' % s.get('id'))

    return errs


def sha256(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(65536), b''):
            h.update(chunk)
    return h.hexdigest()


def cmd_check(doc_path=LEDGER, strict_lines=False):
    try:
        with open(doc_path, encoding='utf-8') as f:
            doc = json.load(f)
    except Exception as e:  # noqa: BLE001
        print('RED: 台账读取失败: %s' % e)
        return 1
    ctx = Ctx(strict_lines)
    errs = validate(doc, ctx)
    if errs:
        print('RED: %d 处不一致%s' % (len(errs), '（strict-lines）' if strict_lines else ''))
        for e in errs[:50]:
            print('  - ' + e)
        if len(errs) > 50:
            print('  ... 其余 %d 条省略' % (len(errs) - 50))
        return 1
    rows = doc['rows']
    if ctx.warnings:
        print('WARN: %d 处行号已漂移（符号核通过，仅文档参考值过时）：' % len(ctx.warnings))
        for w in ctx.warnings[:10]:
            print('  ~ ' + w)
    print('GREEN: %d 行台账全部可核（safe %d / needs_card %d / covered %d；行号基线 %s）' % (
        len(rows), sum(1 for r in rows if r['verdict'] == 'safe'),
        sum(1 for r in rows if r['verdict'] == 'needs_card'),
        sum(1 for r in rows if r['verdict'] == 'covered'), doc.get('line_baseline')))
    return 0


def mut_tooth1(doc):
    target = next(r for r in doc['rows'] if r['verdict'] == 'safe' and r['safe_kind'] == 'overridden')
    target['oracle'] = {'file': 'src/Modules/ScriptEngine/__no_such_file__.cs', 'line': 999999,
                        'text': 'fn %s' % target['name']}
    return '牙①：%s 的 oracle 改成 src/.../__no_such_file__.cs:999999' % target['name']


def mut_tooth2(doc):
    # 任取一条**当前未覆写**（needs_card）的行，谎称已覆写 ⇒ 必须红在「impl 块里没有该方法」。
    target = next(r for r in doc['rows'] if r['verdict'] == 'needs_card')
    target['verdict'] = 'safe'
    target['safe_kind'] = 'overridden'
    target['host_overridden'] = True
    target['reason'] = 'NpcPlayer 已在 npc.rs 覆写，缺省实现不被使用。'
    target['evidence'] = {'file': 'mir2-rs/bins/game-svr/src/npc.rs',
                          'impl': IMPL_OF[target['trait']], 'method': target['name'], 'line': 1}
    doc['counts']['safe'] += 1
    doc['counts']['needs_card'] -= 1
    doc['counts']['safe_kind']['overridden'] += 1
    return '牙②：把 `%s` 改判「safe：已覆写」（该行确无 impl）' % target['name']


def mut_tooth3(doc):
    target = next(r for r in doc['rows'] if r['verdict'] == 'safe' and r['safe_kind'] == 'overridden')
    target['evidence']['line'] = 1  # 落在 impl 块外
    return '牙③：%s 的 evidence.line 改成 1（impl 块外）' % target['name']


def mut_tooth4(doc):
    """默认模式的反向牙：行号漂移**不得**误红（只 WARN）。"""
    target = next(r for r in doc['rows'] if r['verdict'] == 'safe' and r['safe_kind'] == 'overridden')
    target['evidence']['line'] = 1
    return '牙④（默认模式）：%s 的 evidence.line 改成 1 —— 默认必须 GREEN（只 WARN）' % target['name']


def mut_tooth5(doc):
    """台账少一行（计数同步改）⇒ 必须红：源有缺省实现、台账缺行。"""
    idx = next(i for i, r in enumerate(doc['rows']) if r['verdict'] == 'needs_card')
    r = doc['rows'].pop(idx)
    doc['counts']['needs_card'] -= 1
    return '牙⑤：删掉 needs_card 行 `%s`（源里仍有缺省实现）⇒ 同步门红' % r['name']


def run_extra_default_case():
    """假来源侧「新增缺省实现」（不动真实源码）⇒ 必须红在同步门。"""
    doc = json.loads(json.dumps(json.load(open(LEDGER, encoding='utf-8'))))
    ctx = Ctx(False)
    ctx.defaults = {k: list(v) for k, v in ctx.defaults.items()}
    ctx.defaults['player'].append('__fake_new_default__')
    try:
        errs = validate(doc, ctx)
    except Exception as e:  # noqa: BLE001
        print('  TRACEBACK（非期望！）: 假缺省触发 %s: %s' % (type(e).__name__, e))
        return 1
    hit = [e for e in errs if '__fake_new_default__' in e]
    if hit:
        print('  RED（期望）: 源新增缺省 `__fake_new_default__` ⇒ %s' % hit[0])
        return 0
    print('  GREEN/错误形态（非期望！）: 源新增缺省未被同步门抓住: %s' % (errs[:1] or 'no error'))
    return 1


def run_moved_impl_case():
    """minor 回归：把一条「已覆写」方法挪到**另一个 impl 块** ⇒ 必须干净 RED，不得 traceback。"""
    doc = json.loads(json.dumps(json.load(open(LEDGER, encoding='utf-8'))))
    ctx = Ctx(False)
    src = ctx.impls[IMPL_OF['player']]
    dst = ctx.impls[IMPL_OF['npc']]
    name = 'sys_msg'
    dst['methods'].add(name)
    dst['line_of'][name] = src['line_of'].pop(name)
    src['methods'].discard(name)
    try:
        errs = validate(doc, ctx)
    except Exception as e:  # noqa: BLE001
        print('  TRACEBACK（非期望！）: 挪 impl 块触发了 %s: %s' % (type(e).__name__, e))
        return 1
    if errs and any('impl 块里没有该方法' in x for x in errs):
        print('  RED（期望·干净）: 把 sys_msg 挪到 HostNpc impl ⇒ %d 处不一致；首条: %s'
              % (len(errs), errs[0]))
        return 0
    print('  GREEN/错误形态（非期望！）: 挪 impl 块未被干净判红: %s' % (errs[:1] or 'no error'))
    return 1


def run_case(name, mutate, strict=False, expect_red=True):
    doc = json.loads(json.dumps(json.load(open(LEDGER, encoding='utf-8'))))
    how = mutate(doc)
    errs = validate(doc, Ctx(strict))
    red = bool(errs)
    got = 'RED' if red else 'GREEN'
    if red == expect_red:
        extra = ('；首条: %s' % errs[0]) if errs else ''
        print('  %s（期望）: %s%s' % (got, how, extra))
        return 0
    print('  %s（非期望！）: %s（期望 %s）%s' % (got, how, 'RED' if expect_red else 'GREEN',
                                                 ('；首条: %s' % errs[0]) if errs else ''))
    return 1


def cmd_selftest():
    before = sha256(LEDGER)
    print('== 台账 sha256（运行前）: %s' % before)
    rc = cmd_check()
    print('== check（默认模式）rc=%d（期望 0）' % rc)
    rc_strict = cmd_check(strict_lines=True)
    print('== check --strict-lines rc=%d（期望 0）' % rc_strict)
    if rc != 0 or rc_strict != 0:
        return 1
    rcs = [run_case('tooth1', mut_tooth1),
           run_case('tooth2', mut_tooth2),
           run_case('tooth3', mut_tooth3, strict=True),
           run_case('tooth4', mut_tooth4, strict=False, expect_red=False),
           run_case('tooth5', mut_tooth5),
           run_extra_default_case(),
           run_moved_impl_case()]

    # CLI 参数 fail-closed 牙（卡 `openmir2-gate-ref-residuals`）：未知参数 ⇒ rc=2 + usage，
    # **关键**是证明「真拒绝」而非「值被当子命令」——旧实现下 `--ref HEAD` 也会 rc=2
    # （`HEAD` 被当子命令、stderr 为空），所以用例必须断言 stderr 点名 `unknown argument`
    # 且含 `usage:`，否则「碰巧 rc=2」会冒充真拒绝。
    def cli_case(argv, want):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = main(['script_host_noop_audit.py'] + argv)
        err_s = err.getvalue()
        ok = rc == 2 and ("unknown argument '%s'" % want) in err_s and 'usage:' in err_s
        if ok:
            print('  RED（期望）: %s ⇒ rc=2 + usage（点名 %s）'
                  % (' '.join(argv), want))
            return 0
        print('  %s（非期望！）: %s ⇒ rc=%d stderr=%r（期望真拒绝，不是「值当子命令」）'
              % ('GREEN' if rc == 0 else 'rc!=2', ' '.join(argv), rc,
                 err_s.strip()[:200]))
        return 1

    rcs += [cli_case(['--ref', 'HEAD'], '--ref'),
            cli_case(['--ref=HEAD'], '--ref=HEAD'),
            cli_case(['--ref'], '--ref')]
    out_h, err_h = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out_h), contextlib.redirect_stderr(err_h):
        rc_h = main(['script_host_noop_audit.py', '--help'])
    if rc_h == 0 and 'usage:' in out_h.getvalue():
        print('  RED（期望）: --help ⇒ rc=0 + usage')
        rcs.append(0)
    else:
        print('  %s（非期望！）: --help ⇒ rc=%d stdout=%r'
              % ('GREEN' if rc_h == 0 else 'rc!=0', rc_h, out_h.getvalue().strip()[:200]))
        rcs.append(1)
    after = sha256(LEDGER)
    print('== 台账 sha256（运行后）: %s' % after)
    if after != before:
        print('RED: 真实台账被改动（sha 变化）')
        return 1
    print('== 还原证明: sha256 前后一致（%s）' % before)
    ok = all(rc == 0 for rc in rcs)
    print('== selftest %s（默认模式永不因行号误红；--strict-lines 逐行精确；含源↔台账同步 2 牙 + 4 条 CLI fail-closed 牙）' % ('GREEN' if ok else 'RED'))
    return 0 if ok else 1


# ---------------------------------------------------------------------------
# CLI 参数处理（fail-closed）。**只做参数校验，不触碰任何判定逻辑**：
# 未知 token ⇒ rc=2 + usage。旧实现把非 `--` token 当子命令，`--ref HEAD` 的 rc=2
# 其实是值 `HEAD` 被当子命令（stderr 为空、走 __doc__ 分支）——不是参数校验。
# ---------------------------------------------------------------------------
_BOOL_FLAGS = frozenset({'-h', '--help', '--strict-lines'})
_SUBCOMMANDS = frozenset({'check', 'selftest'})
USAGE = 'usage: script_host_noop_audit.py [check|selftest] [--strict-lines]'


def unknown_argument(argv):
    """argv[0] 是程序名；返回本门不认识的**第一个** token，全认识则 None。"""
    for arg in argv[1:]:
        if arg in _BOOL_FLAGS or arg in _SUBCOMMANDS:
            continue
        return arg
    return None


def main(argv):
    bad = unknown_argument(argv)
    if bad is not None:
        print("unknown argument '%s'" % bad, file=sys.stderr)
        print(USAGE, file=sys.stderr)
        return 2
    if '-h' in argv or '--help' in argv:
        print(USAGE)
        return 0
    args = [a for a in argv[1:] if not a.startswith('--')]
    strict = '--strict-lines' in argv
    cmd = args[0] if args else 'check'
    if cmd == 'check':
        return cmd_check(strict_lines=strict)
    if cmd == 'selftest':
        return cmd_selftest()
    print(__doc__)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv))
