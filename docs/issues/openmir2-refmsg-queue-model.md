# `RM_*` 下发模型：oracle 全入队 vs Rust 直发（系统性顺序差异）

> 状态：**立项（未开工）**。本卡只登记与排期，不改产品代码。
> 来源：8/37（`SKILL_FIREWIND` / `SKILL_ENERGYREPULSOR`）驱动出现 `SM_BACKSTEP(9)` 先于
> `SM_MAGICFIRE(638)`，而 golden 相反；追查后确认**不是该支独有**，而是宿主下发模型的系统性差异。

## 1. oracle 模型（唯一判据）

`SendRefMsg`（`src/M2Server/Actor/BaseObject.Message.cs:383`）以自身为中心扫
`±SystemShare.Config.SendRefMsgRange`（缺省 12 ⇒ 25×25），对每个 `Race == ActorRace.Play`
且非 `Ghost` 的对象调 `targetObject.SendMsg(this, wIdent, …)` —— **施法者自己也在其中**
（它就在自己的格子上），**没有"发给自己的那条立即处理"的快路径**；隐身/固定隐身分支
（`src/M2Server/Actor/BaseObject.Message.cs:389`）只是"只发自己"，**仍然入队**。

`SendMsg` 的尾部统一入队：`MsgQueue.Enqueue(sendMessage, (byte)wIdent)`
（`src/M2Server/Actor/BaseObject.Message.cs:181`）⇒ **每个收件人一条优先队列，键 = `(byte)wIdent`**，
出队序 = 优先级升序（.NET 四叉堆；同优先级按入队序）。自延迟消息（`SendSelfDelayMsg`）走
`MessagePriority.Lowest`（255），不是 `(byte)wIdent`——这一条由 golden 的 `Rm.priority` 记录可证。

## 2. Rust 现状（混用模型）

**直发（绕过任何队列，顺序 = 调用序）**，代表性符号：
- `broadcast_ref_msg`（`bins/game-svr/src/lib.rs`，符号锚）；
- `broadcast_ref_msg_with_self`（同文件）；
- `broadcast_ref_msg_with_self_at`（同文件）；
- `send_self_frame`（同文件）；
- 公共体 `broadcast_ref_msg_opt`（同文件）→ `send_ref_msg_to_targets`（同文件）→ 逐个收件人
  `tx.send(SimToGate::SendFrame)`。

**入缓冲（按优先级出队）**：`SpellFrameBuf::flush`（同文件，符号锚）——`push_actor` /
`push_broadcast_cached` / `push_socket` 入队时按 `(RM_* & 0xFF)` 给优先级，逐收件人灌
`game_svr::msgqueue::NetPriorityQueue` 再出队。

**调用点计数（当前 master 实测）**：直发 **57 处**（`broadcast_ref_msg` 9 + `broadcast_ref_msg_with_self` 30
+ `broadcast_ref_msg_with_self_at` 3 + `send_self_frame` 12 + `send_ref_msg_to_targets` 3）；
入缓冲 **44 处**（`push_actor` 19 + `push_broadcast_cached` 18 + `push_socket` 7）。
另有自带逐收件人队列的模块（castle / ground / guild_official / healthspell 各有
`NetPriorityQueue`）。

⇒ 同一次施法里，"效果体直发的帧"与"缓冲后 flush 的帧"按**两个不同的序**落到同一条连接上。

## 3. 暴露面（golden 机判；口径见 §3.1）

- 42 份 magic golden 里，**有逆序的 stem 集合（18 个）**：
  `amyounsul`、`amyounsul2`、`groupamyounsul`、`groupamyounsul2`、`fire`、`skill10`、`fireboom`、
  `fireboom47`、`lightflower`、`snowwind`、`grouplightening`、`firecharm`、`hbfireball`、
  `lightning-11`、`lightning-45`、`fireball`、`fireball-5`、`showhp`；**逆序总次数 136**
  （口径：只用 golden `Rm` 里**已记录**的 `priority` 作键，查不到即计入 UNMAPPED、不猜）。
- 主要 RM pair：`(8103→8090)`、`(10120→10052)`、`(8103→10052)`、`(8092→10052)`、`(10123→10410)`。
- 也就是说：**"同一 `due` 批次内出现 ≥2 条不同 RM"的场景在 14/42 个 stem 上存在**——产品顺序一旦错，
  暴露面远大于 8/37。

### 3.1 判据与它的限定（**引用时必须带上**）

普查键 = **产生该 SM 帧的那条 RM 的 `(byte)ident`**（不是 SM 的）。反例正是本卡起因：
`SM_MAGICFIRE(638)&0xFF = 126`、`SM_BACKSTEP(9)&0xFF = 9`，按 SM 排会把合法序判成逆序；
真实优先级是 `RM_MAGICFIRE(10120)&0xFF = 136` < `RM_PUSH(8092)&0xFF = 156`。
优先级取值：优先取该收件人 `Rm` 里记录的 `priority`（自延迟消息为 255），缺则 `(byte)RM`。
一条 RM 产出多帧（如 `RM_TURN ⇒ SM_TURN + SM_FEATURECHANGED`）共享同一优先级，**不参与判定**；
同优先级 ties 不看；只抓**同一 `due_ms_rel` 批次内、相邻且来自不同 RM 的严格递减**。

**限定**：golden 的每收件人帧序是**pass 内按优先级、pass 间按时间**（装置多 pass 排水），
本判据**看不见 pass 边界** ⇒ 127 是"非优先级序"的**上界**，**不是**"golden 是伪影"的证明。
定性只能靠时间忠实重放（`StepDrainMs=1` 重出 8/37 的 golden：caster 若变成 `9, 638` 则 golden 旧件
是伪影；若仍 `638, 9` 则 oracle 真按优先级出队、须修产品）。

**已知映射缺口（登记）**：`UNMAPPED = SM 0 / 7 / 52 / 807`——`SM 0` 是短包占位（无 RM）；
`7`（`SM_RUSHKUNG`）与 `52`（`SM_ABILITY`）在本仓 **RM→SM 映射表里没有条目**；`807`
（`SM_SPACEMOVE_SHOW2`）对应的 `RM_SPACEMOVE_SHOW(8100)` 在该收件人的 `Rm` 里没有记录
⇒ 这些帧未参与判定，映射表与 `Rm` 记录面都要补。

### 3.3 与 `openmir2-10` 独立口径的交叉核对（**引用本卡时的标准三句**）

`10` 用**不依赖 SM→RM 映射**的办法：把 `multi_victim_same_tick` 放宽**拿掉**，逐收件人按 golden
帧字段做严格序比对（**在 `0e8988dd8` 的 38 份台账 / 176 个接收者**上跑出，可原样引用）：

- **STRICT 面：0 条顺序差异**；
- **RELAXED 面：22 条**（fire / skill10 / 施毒 4 支），全部落在**已登记**的放宽面内
  （例：`groupamyounsul/s1/caster` golden 第 2 位是 `640`、台账是 `656`；`skill10/s1/obs_in`
  golden `31(recog=1002)`、台账 `53(recog=1003)`——两例都是**不同 pass**）。

⇒ 本卡的三句结论：**① 模型上是系统性差异（Rust 57 处直发、oracle 全入队）；② 产品与 oracle
在 STRICT 面 0 差异、RELAXED 面 22 条且都在已登记放宽内；③ 本卡 §3 的 136 次是"oracle 自身
非优先级序"的**上界**（装置多 pass），**不是缺陷计数**——`10` 的读法与本卡一致：**候选、非缺陷**。**
（验收口径由 opc-19 定死：以 `Sent` 严格序 + 全量回归为准；本卡的普查只作排期依据。）

**让它可判定的改进（登记，未做）**：台账 `Sent` 目前只有 `due_ms_rel`、没有 `delivery`，
而 `Rm` 有 `delivery`；给 `Sent` 补 `delivery`（或 `StepDrainMs=1` 让批边界近似 1ms）后，
本卡的普查就能从"上界"变成"可判定"。

### 3.4 放宽清单（**以 `items-it13-37` 的权威清单为准，本卡只引用不复制**）

验证面的放宽**不止** `frame_order_scope`。权威清单见
`docs/issues/parity-comparator-relaxation-inventory.md`（由 `items-it13-37` 维护）；本卡只记与队列模型
相关的部分：

- **`frame_order_scope` 授权**：**6 个 stem**（`fire`、`skill10`、`amyounsul`、`amyounsul2`、
  `groupamyounsul`、`groupamyounsul2`）⇔ **8 条清单条目**（MG-13/14/15/17/18/50/64/65）⇔ **4 个技能**
  （6 / 9 / 10 / 48）。三个数字口径不同，别混用。
- **不在该字段名下的 6 条放宽**（同样影响"阶段 2 后红不红"）：
  `holyshield`（`drop_empty_receivers`，删空接收者）、`groupdeding`（`sort_sm_ident(716)` 组内多重集）、
  `skeleton` / `sinsu` / `angel`（`sent_filter` 的 `keep=[17,638,642]`，只比三个 ident）、
  `frames_640_caster`（不比 640 的 `tag`）。
- **两条全局口径**：`Rm` 面多重集比较、640 `due_ms_rel` 的 `|Δ| ≤ 32` 容差。

### 3.2 一行可复跑命令（台账长期复用）

```bash
cd E:/Users/gxh/Documents/GitHub/OpenMir2/.worktrees/magic-teeth && python -I - <<'PY'
import json,glob,os
M={9:8092,17:10008,31:8103,53:10052,100:11004,638:10120,639:10121,640:10123,642:10125,656:8090,657:10139,716:10205,807:8100,1100:10410}
rows=[]
for f in sorted(glob.glob("mir2-rs/tests/parity/golden/magic/*.json")):
    g=json.load(open(f,encoding="utf-8")); S=os.path.basename(f)[:-5]; fr=gr=iv=0; pr=set(); un=set()
    for c in g.get("cases",[]):
        for r in c.get("Receivers",[]):
            sent=r.get("Sent",[]);  fr+=len(sent)
            pm={m["ident"]:m.get("priority") for m in r.get("Rm",[])}
            def P(s):
                rm=M.get(s["ident"])
                if rm is None or pm.get(rm) is None: return None,None
                return rm,pm[rm]
            d={}
            for s in sent: d.setdefault(s.get("due_ms_rel","NA"),[]).append(s)
            for _,arr in d.items():
                seq=[]
                for s in arr:
                    rm,p=P(s)
                    if p is None: un.add(s["ident"])
                    else: seq.append((rm,p))
                if len(seq)>=2: gr+=1
                for a,b in zip(seq,seq[1:]):
                    if b[1]<a[1] and b[0]!=a[0]: iv+=1; pr.add((a[0],b[0]))
    rows.append((S,fr,gr,iv,sorted(pr),sorted(un)))
bad=[r for r in rows if r[3]>0]
for r in bad: print(r[0],"|",r[1],"|",r[2],"|",r[3],"|",r[4])
print("SET:",sorted(x[0] for x in bad),"COUNT:",len(bad),"INV:",sum(x[3] for x in bad))
print("UNMAPPED:",sorted({i for r in rows for i in r[5]}))
PY
```

## 4. 为什么现在没有大面积红

1. **多重集口径**：`fire` / `skill10` 的 golden 带 `frame_order_scope = multi_victim_same_tick`
   （与 `docs/issues/openmir2-b4-multivictim-strike-order.md` 同源），比较器只对该接收者放宽**次序**；
   `Rm` 一律多重集比较。
2. **pass 边界**：装置多 pass 排水把一部分"优先级序 vs 调用序"的差异吸收进录制序（见 §3.1 限定）。
3. **恰好同序**：其余严格按序比较的 stem，Rust 的调用序恰好与 golden 序一致（否则早已红）。

## 4.1 证据更正（2026-11-21）：本卡的修复证据**只有 8/37**

早先把 **21（`SKILL_SPACEMOVE`）** 也算作本卡证据是错的：21 当前的驱动/比较器红是
**换图簇缺 `SM_SERVERCONFIG(11029)` 一帧**（`golden 有 rust 无=[(11029,…)]`），属**另一条独立线**
（Session 加字段 + 登录同步，另卡已批）。**21 已从本卡证据中移除**——按队列模型去修 21 不会消掉那条红。
本卡的实证基础只剩 **8/37**：`SM_BACKSTEP(9)` 先于 `SM_MAGICFIRE(638)`，且 `StepDrainMs=1` 重放
仍为 `638, 9`（`43` 的实验）⇒ 不是 100ms 排水伪影。

## 5. 修复方案 v1（两段式）

**机制目标（不变）**：所有 `RM_*` 下发（**含发给自己的那条**）统一进**逐收件人**的
`NetPriorityQueue`，键 = `(byte)RM ident`（自延迟消息 255）；同优先级按入队序出队。

**阶段 1（stopgap，按站点，可独立合）**：只处理已确证的 8/37 —— 把该支效果体产生的
`RM_PUSH` 派生帧（`SM_BACKSTEP`）与共享尾的 `RM_MAGICFIRE` 派生帧（`SM_MAGICFIRE`）收进**同一个**
`SpellFrameBuf`，统一按优先级 flush。写集：`mir2-rs/bins/game-svr/src/lib.rs`（8/37 分支及其
`finish_spell_tail` 调用点）。**不含 21**（见 §4.1）。

**阶段 2（全局）**：把 §2 统计的 57 处直发收敛为入队。写集：同一 `lib.rs`（57 处调用点）+
视需要 `mir2-rs/crates/world-bevy/src/world.rs`（效果体内的发送）+ 比较器删除放宽（见 §6）。

**阶段 1 不做也活着（重要，别读成前置）**：阶段 1 只是 stopgap，**可以整段跳过、直接做阶段 2**。
反过来则不行——**只做阶段 1 不做阶段 2**，本卡的全局差异（其余 stem 的直发）仍然存在，只是 8/37 的
红不再出现。阶段 2 落地后，阶段 1 的站点改动按 §6 表第 3 行删除。

**阶段 2 的前置（必须先做）**：让装置序可当基准——给台账 `Sent` 补 `delivery`（`Rm` 已有）或
全量 `StepDrainMs=1` 重出；否则队列化后 Rust 出优先级序、golden 记的是"pass 内优先级 + pass 间时间"，
会**修了产品、红了装置**（§7 具体例子）。

## 6. 移除条件（逐条可执行；"当 X 成立 ⇒ 删 Y，并要求 Z 绿"）

| # | 现在的放宽 | 移除条件（X） | 删除项（Y） | 验收（Z） |
| --- | --- | --- | --- | --- |
| 1 | `frame_order_scope=multi_victim_same_tick`（**6 个 stem**：`fire`、`skill10`、`amyounsul`、`amyounsul2`、`groupamyounsul`、`groupamyounsul2`；对应 **8 条清单条目** MG-13/14/15/17/18/50/64/65，即 **4 个技能** 6 / 9 / 10 / 48） | 阶段 2 合并 **且**这 6 个 stem 的 `Sent` 严格序比对全绿 | 6 份 golden 的 marker + `real_ledger_verify_labels_opts` 的 stem 白名单 + `verify` 的 `multi_victim` 分支 | 全量 `--lib` + 全部 magic 比较器绿 |
| 2 | `Rm` 面通用多重集比较 | 台账 `Rm` 记录 `delivery`/pass 号（装置改动）后 | 把 `Rm` 改为按 `(priority, 入队序)` 严格比 | 全部比较器绿 |
| 3 | 阶段 1 的站点级 `SpellFrameBuf` 收口 | 阶段 2 落地 | 阶段 1 的局部收口代码 | 8/37 对应 stem 的 `real_rust_ledger_*` 严格序绿 |

## 7. 全量修复的预期红（**按"比较面有多宽"分层**，不是按"是否严格序"二分）

**具体前后对比（宽面）**：`fireboom/s1/target` golden 现序 `[17, 638, 53, 31, 656]`；按 RM 优先级
（24 / 68 / 136 / 154 / 167）应为 `[17, 53, 638, 656, 31]` ⇒ **53↔638、656↔31 两组换位**。

| 比较面 | stem（示例） | 阶段 2 后预期 |
| --- | --- | --- |
| **宽**（全帧严格序） | `fireboom`、`fireboom47`、`lightflower`、`snowwind`、`grouplightening`、`lightning-11`、`lightning-45`、`fireball`、`fireball-5`、`firecharm`、`hbfireball`、`showhp` | **必先红**（上表两组换位即预测） |
| 宽（现行 marker，阶段 2 后转宽） | `fire`、`skill10`、`amyounsul`、`amyounsul2`、`groupamyounsul`、`groupamyounsul2` | 删 marker 后按宽面处理，**可能红** |
| **窄**（只比 3 个 ident 的 keep） | `skeleton`、`sinsu`、`angel` | **可能根本不红**——比较面本来就窄 |
| 空接收者裁剪 | `holyshield` | 可能不红 |
| 组内多重集 | `groupdeding`（716 组） | 可能不红 |
| 全局口径 | `Rm` 多重集、640 `due_ms_rel` 的 ±32ms 容差 | 与帧序无关/看不见 |

**各层"绿了"能证明什么 / 不能证明什么（与上面那句配套，防止把"绿"读成"对齐"）**
- **宽面（全帧严格序）**：绿 ⇒ 这些 stem 的**逐帧序列**与 golden 完全一致；**不能**证明 golden 自身就是
  oracle 的客户端可见序（golden = pass 内按优先级 + pass 间按时间，见 §3.1）⇒ 只能升级到"与装置记录
  一致"，要升级到"与 oracle 队列序一致"，须先做 §5 阶段 2 的前置（装置序基准化）。
- **现行 marker（6 个 stem）**：绿 ⇒ 只在**多重集**口径下一致（同 `due` 内的次序未判）⇒ **不能**得出任何
  关于这些 stem 帧序的结论。
- **窄面 keep（`skeleton` / `sinsu` / `angel`）**：绿 ⇒ 只有 `17 / 638 / 642` 三个 ident 的帧集合一致，
  且 640 的 `tag` 等字段不比 ⇒ **不能**推广到其它 ident，也**不能**证明 640 的载荷。
- **空接收者裁剪（`holyshield`）**：绿 ⇒ 只对**有帧的接收者**成立；被删掉的空 `Sent` ⇒ **不能**证明
  该收件人本应无帧（也可能是漏发）。
- **组内多重集（`groupdeding` 的 716 组）**：绿 ⇒ 716 组的**集合**一致 ⇒ **不能**证明组内先后。
- **全局口径（`Rm` 多重集 / 640 `due_ms_rel` ±32ms）**：绿 ⇒ 集合与近似值一致 ⇒ **不能**证明 RM 的
  到达序，也**不能**证明精确的 `due`。

**一句话**：任一层的"绿"都只是"**在该层自己的比较面内**一致"；只有按 §6 把该层的放宽**拆掉之后仍然绿**，
才能把结论升级为"该层帧序已对齐"。**别把"绿"直接读成"对齐"。**

**必须写死的一句**：**"红不了 ≠ 没问题"。** 队列化后上面"窄面/裁剪/组内多重集"的 stem 依然绿，
**不代表**它们的帧序对了，只代表**比较面看不见**。阶段 2 完成后，**不得**拿"全绿"当"帧序已对齐"的
证据——那时要按 §6 表逐条把放宽拆掉，拆完仍绿才算。

验收口径（opc-19 定死）：`Sent` 严格序 + 全量回归。

## 关联

- `docs/issues/openmir2-b4-multivictim-strike-order.md`（同源的多受害者同刻次序产品差异）
- `docs/issues/openmir2-magic-640-delay-sweep.md`（同一类"装置多 pass 伪影"的既有实例）

## 阶段 0 落地记录（2026-11-29，openmir2-56，card/items-scope-triage 251cd192f 之后）

**选型：`Sent` 补 `rm_priority`/`rm_delivery`（路径 A），不取 `StepDrainMs=1` 全量重出。**

理由：
1. B 方案（StepDrainMs=1）= 42 份金标全改写 + due 约定（施法批=0、±32ms 容差、pass 语义）整体重校
   + 比较器全量回归——blast radius 失衡；A = 纯增量字段，旧判据零变化（`sent_fields` 固定表不含新键），
   可逐 stem 滚动，回滚 = revert 装置。
2. 阶段 2 的验收边界是 **tick**（flush 在 FRAMES 相位），1ms 级序对验收无增益；多 pass 排水本身
   是对 oracle Run 循环的建模，StepDrainMs=1 反而抹掉 pass 语义。
3. A 的 `rm_delivery` 取**绝对虚拟 ms**（与 `Rm[].delivery` 同语义）⇒ 帧级互检可做（自检牙落地）。

**装置改动（MagicGolden/Program.cs + ClientSpellXYEntry.cs）**：
- `RecordingNetChannel.Buffers` 5 元组 + `CurrentRmPrio`/`CurrentRmDelivery` 静态（OperatePublic
  前置/后清零，与 CurrentDueMs 同法）；`ParseFrames` 条件落 `rm_priority`/`rm_delivery`
  （未盖章帧——`Run()` 内、`DoSpell` 直调产生点——字段不落盘，登记）。
- 盖章点：3 条排水路径（faithful/step/cover）+ OperateStruckPerStep + 怪物 post-loop + 失败面
  （RM_MAGICFIREFAIL→137）共 7 处。
- warrskill 面（`ClientSpellXYEntry::ParseFrames`）输出一字不变（本 stem 不在普查面）。

**金标重出**：44 份 regen（39 直名 + 4 映射名 fireball-5/lightning-11×2/lightning-45 + clone46）；
分类 = 值面零变化（剥新字段 deep-equal）+ 登记类现代化（uenhancer s 系旧 schema 补 recog/due、
Rm.delivery 真墙钟→虚拟钟 1147994062→1001000、groupamyounsul 案例序随现装置）。
`amyounsul-shape2`（4 例，无对应金标产物）与 warrskill×2 独立 CLI 登记不在本轮。

**自检牙（rust 默认套件）**：`golden_sent_rm_stamps_cross_check_against_rm_ledger`——带章 Sent 帧
与本收件人 `Rm` 互检（SM→RM 映射同 §3.2 普查；807 的 Rm 缺口按登记跳过）；≥40 文件、≥2000 章。
变异：金标盖章 +1 ⇒ 红且精确点名（`137 ≠ Rm [(136,0)]`）⇒ 还原绿。

**普查 v2（判定数，替换 §3 的"上界 136/127"）**：相邻对（双方盖章）2148 = 同批非递减 1843 +
**同批真反转 154**（队列化后产品必须逐帧复现的 oracle 确定性序；如 31(p167)→656(p154)、
638(p136)→53(p68)，均为链式入队的堆出队产物）+ 跨批 151（时间序排除）。脚本口径见
设计稿 `openmir2-refmsg-queue-model-design-20261129.md`。

**比较面验证**：盖章不进 `sent_fields`（固定表+条件 recog/due）⇒ 比较器不可见；受影响面
（groupdeding due 新进比较、uenhancer s 系 recog/due 补齐、groupamyounsul 案例序）已全量
重驱 + 6 比较器绿（mg12p0-deliver2：firewind 16 + groupamyounsul 11 + groupdeding 5 +
uenhancer 8 + healing 12 + holyshield 5 = 57 标签）。groupdeding 驱动补 `due_ms_rel`
（SfFrameDue 三元组，施法批 0/交付批 elapsed——装置面改动）。其余 stamp-only stems 的
全量回归 = 验收全量门（234 驱动）。

## 阶段 1 判定记录（2026-11-29，openmir2-56）

**判定：阶段 1（8/37 stopgap）已在产品中实现并经牙族验证——无需新代码。** 证据：
- 8/37 臂（`lib.rs` `case SKILL_FIREWIND/ENERGYREPULSOR` 分支）：`SM_BACKSTEP` 派生帧走
  `spell_buf.push_broadcast_cached_at(..., P_PUSH=156, ...)`；共享尾 `SM_MAGICFIRE` 走
  `push_broadcast_cached(..., P_MAGICFIRE=136, ...)`；`RM_SPELL(17)` 在上游距离门已入同一缓冲
  （`push_batch_buf` take，跨层承重注释在位）；臂尾统一 `spell_buf.flush(online, gates)`。
  帧序注释明写「156 > 136 ⇒ 638 先于逐格 9（golden 实测）」——即本卡 §5 阶段 1 的设计本体。
- 验收（§5 阶段 1：两 stem 严格序绿）：`real_rust_ledger_firewind`（16 标签）+
  `real_rust_ledger_energyrepulsor` + 门内 strict-order 牙（`firewind_default_gate_*` 的
  `per_receiver_frame_seq_matches_golden`）全绿。
- 阶段 2 落地时按 §6 表第 3 行删除本站点级收口（它将被宿主级队列取代）。

## 阶段 2 S2 落地记录（2026-11-29，openmir2-2e，分支 tip 见 card/items-scope-triage）

按 §6.4 判别落地首组（两笔提交：`fb4a22257` world-bevy 统一队列扩容 + `aa5b39af6`
首组站点转换）。

**实现要点**：
- `refmsg_queue.rs`：`RefMsgItem` 双形态（`Params`=RM 参数面 S1 保留 / `ReadyFrame`=已构建
  下行帧）+ `RefMsgQueues` 注册表（key=收件人 actor id；泵按调用方给定收件人序=targets
  升序=直发序；排空后回收空队）。**priority 随项存储**——即时 640 的显式 `Lowest(255)`
  不得被 `(byte)RM_MAGIC_LVEXP=139` 派生值回写（开发期首跑被
  `ready_frames_emit_in_priority_order` 牙咬中后修正）。
- `finish_spell_tail_with`：env 双路（缺省=队列路；`MIR2_REFMSG_DIRECT=1`=原直发逐字节）
  ——638 广播入统一队列（收件人=同一 `ref_msg_cache::targets`）、即时 640 同门显式 255
  入队、函数尾同位泵排（buf Some ⇒ `push_socket` 臂尾统一 flush；None ⇒ 新
  `send_ready_frame_to_actor`，`send_ref_msg_to_targets` 投递段单收件人同语义含镜像记账）；
  排空不变式 `debug_assert`。延迟 640（`Some` 支）不动，S4 并队。
- 交互点核（20 调用点）：19 处 `Some(&mut buf)`（阶段 1 各臂局部 buf、臂尾 flush；含 13
  火符臂 `spell_buf.as_mut()`）、1 处 `None`（35 windtebo）。

**门禁与证据**：
- world-bevy lib **951/0**（refmsg_queue 牙 6/6）；game-svr lib **2666/0**；
  fmt/clippy（双 crate --all-targets -D warnings）/msgcodegen（604 常量）全清；锚门 GREEN。
- **恒等牙**：234 驱动 × 双路（DIRECT=1 / 缺省队列路）各 **0 红**，台账逐字节
  **0 diffs**（含 rng.tsv 全口径；仅 sidecar 含 run_id 例外）；**57 比较器绿**
  （队列路台账 + run_id 空转防线过）。
- **变异（队列 push 摘除）⇒ 161/234 驱动红**：spanning fireball/fire/fireboom/snowwind/
  lightning×2/healing(11)/mabmabe×4/windtebo(3)/showhp(3)/cloak(6)/holyshield(5)/
  group_amyounsul 系/bigcloak/dejiwonho 等约 40+ stem（确认"服务全部施法 stem"判别）；
  台账面：77 写出其中 **16 内容差**（firecross×4、groupdeding×5、uenhancer×7），
  157 缺写=驱动内断言先红；DIRECT=1 路不受变异影响（双路隔离）。
  还原后复验：4 驱动 "1 passed"（核通过数，防 `--exact` 0 匹配假绿）+ 2 台账与队列路
  快照逐字节 IDENTICAL。

**教训（本会话再咬一次）**：`tests::fireball_parity_s1` 是**不存在的测试名**——`--exact`
0 匹配 rc=0 假绿（fireball 驱动实为 `_miss/_edge/_hit`），首查变异 bite 必须用
`--list` 出的真名并核 "1 passed" 行（同 [[exact-filter-needs-full-test-path]]）。

S3 待办修正：宽面 12 stem 切统一队列时按 §1.3 普查口径以**当时 head** 重新定位直发/
缓冲点（638 内联面含 `push_batch_buf` 块与 helper `:987` 形态——boSpellFire=false 的
臂 638 不走共享尾）。

## 阶段 2 S3 落地记录（2026-11-29，openmir2-2e，tip ca0771745）＝判死点命中、停报待裁

按 S3 开工令先普查后转换（普查报 opc-66，裁定 **乙**=时序保留）。

**普查（head 35d6ea28b）**：宽面 12 stem → 4 臂块。判死面锁定 AoE 臂
（fireboom(23)/fireboom47(47)/snowwind(33)/lightflower(24)，struck 排水在施法段）；
B1 集（fireball/lightning/hbfireball/firecharm）53/31/656 全在交付段（S4 面，S3 零转换）；
grouplightening/showhp 零序变面。优先级几何核常量：17←10008=24、53←10052=68、
638←10120=136、656←8090=154、31←8103=167。

**转换（乙）**：`drain_mag_struck_b2` 重构为帧计划单源
（`plan_mag_struck_frames`/`StruckFrameOp`，逻辑单源防双面漂移）+ AoE 臂双路——
DIRECT=1 原双 buf 时序逐字节；队列路 gauge/struck **先于**尾 638 入统一队列，
尾泵=判死发射位；补泵 struck-only 收件人**并发射**；玩家受击 656 两路时序后置不变
（裁定附注②：归宿归 S5/magstruck-order 合流）。

**判死点证据（全 234 驱动双扫 + 归因变异闭环）**：
- 队列路：恰 **12 红** = fireboom/fireboom47/lightflower/snowwind × s1/s5/s13
  （与普查预测面全同）；其余 222 绿（B1/grouplightening/showhp/healing 预测绿成立）。
- 反转对归因（失败原文）：`[17, 53, 638, 31, 656]` vs golden
  `[17, 638, 53, 31, 656]`——**唯一反转对 53(68)↔638(136)**，31/656 位置不动；
  多目标单测观测 `[17, 53, 638, 656×3, 31×4, 656hitter]`——68<136<154<167 全序成立。
- 台账差集：恰 AoE 族 16 文件（含 lightflower-nonzero×3/undead——断言面窄于台账面），
  其余 218 文件与 S2 基线逐字节同。
- DIRECT=1：234/234 全绿；全量 lib 双路 2666/0；fmt/clippy clean。
- **归因闭环（变异 v2）**：struck 入队挪到尾后（发射版补泵）⇒ **12/12 全回绿**
  ⇒ 红=纯因同批优先级序（53<638），零帧损失；**「先尾段后 struck 段」的分段时序
  在统一队列里精确复现 golden**——死的不是统一队列模型，是"同批混排优先级序"面。

**裁定问题（opc-66）**：金标按两段时序语义重出（StepDrainMs=1 / rm_delivery 面）
vs 队列模型修正为分段泵排（保留跨周期时序结构）。**不许顺手改金标**——照令停报。

**过程教训（本会话自咬）**：补泵首版 `let _ =` 丢弃泵结果——`pump_ready_frames`
只出队不发射；归因变异（挪尾后）让全部 struck 帧走补泵 ⇒ 53/31 全灭，从而咬出。
发射责任在调用点（与尾泵的 for 循环同构），不是泵的方法义务。

## 阶段 2 S3 修订：分段泵排落地（2026-11-29，openmir2-2e，tip 94313a4ba）＝假设升级

裁定（opc-66，三理由）：**队列模型修正为分段泵排，金标不动**——① golden 是 parity
标准本身（oracle 窗口），StepDrainMs=1 重出=虚构 oracle；② 分段结构=oracle 运行时
真实结构（生产段=oracle 处理相位），统一队列加分段语义是**更准的模型**；③ 归因
变异已实证复现，零探索成本。**判定书写：假设升级非证死**——"平铺同批混排优先级序"
面死，"分段×段内优先级"模型立（生产段结构也是 oracle 行为的一部分）。

**实施**：
- world-bevy：段常量 `REFMSG_SEG_CAST=0`/`REFMSG_SEG_STRUCK=1`；ReadyFrame 增
  `segment` 标签；`enqueue_ready_frame_seg`；`pump_ready_frames` 全量出队（堆序）后按
  segment **稳定**排序 = 段间生产序 × 段内优先级 × 同 (segment,priority) tie 保四叉堆
  布局。新牙 2 支（段序牙 + tie 保序牙——tie 牙首跑咬出期望写错：3 条同键四叉堆序
  `[1,3,2]` 非插入序 `[1,2,3]`）。lib **953/0**。
- game-svr：AoE struck 面入队带 SEG_STRUCK；**struck 计划/入队在尾后**——发射序由
  段标签决定（与代码序无关），代码序恢复 S2 抽数序。首版 struck 先于尾入队会把
  RNG 台账（`Rng/RngSites` 数组）的抽序对调（Sent/Rm 面零变化、驱动仍绿、16 文件
  字节差）——**帧序判据对 RNG 抽序不敏感的实证**，修订后 Rng 台账回归。钉序单测
  638/53 两路并回同期望（机制注释更新）。lib 双路 **2666/0**。

**验收（head 94313a4ba）**：
- 队列路全扫 **234/234 全绿**（12 AoE 红全翻、零波及）；
- **台账 234 文件与 S2 基线（ledgerB）逐字节 0 diff**；
- DIRECT 路 234/234（direct3 扫 + lib DIRECT 2666/0——DIRECT 面未被本轮触及）；
- fmt/clippy clean。快照 E:/UserTemp/s3-identity/（ledger-queue4/ledger-direct3）。

**变异诚实记录**：段标签摘除（平铺）⇒ 0 红（按构造）——struck 入队在尾后 +
尾的同位泵先排 ⇒ 各泵时刻队列只含单段，标签今日不承重；承重面在 **S4 跨相位共存**
（延迟项驻留 + 后续相位即时项同泵）。段间序今日由代码序+同位泵等效承载，S4 并队后
由段标签承载。判死面复现（平铺+单泵=12 红）已在本卡 S3 停报留痕（ca0771745 态）。

**裁定附注②归宿**：656 玩家受击链时序后置保留，S5 收尾与 magstruck-order 卡合流裁定。

## 阶段 2 S4 落地记录（2026-11-29，openmir2-2e，tip 29f7b4150）＝MG-48 判别面

**开工前机检发现**：MG-48 成功臂（monster/stone_time20）**驱动从未落地**（原注"受等键
帧序缺口阻塞，未落驱动"）——S4 实际面 = 延迟并队模型迁移 + C# ExtraCases 落源 +
金标重出 + 两支驱动落地。

**模型（延迟项 Lowest 同队=与即时项共堆跨相位，rotate=true 真机泵）**：
- `cast_mab_mabe_spell` 3 延迟入队点双路（DM×2@600 caster + RM_POISON STONE@650
  target）；尾 640 按 magic_id==50 队列路并队（update/send 两支）；
- `deliver_refmsg_delayed_turns(rotate)`：按首次入队序逐 actor 泵，到期 Params 分派
  生产效果体（`deliver_delay_magic_impl`/`deliver_poison_impl`/640 直通）→ 既有
  TickRecord→drain_b4 管线；`ready_residue` 取代 is_empty 断言（延迟驻留合法）；
- **判别分析**：oracle 装置的 t=0 泵 ≡ 我们施法尾的同位泵（同堆、同插入序
  [DM1,DM2,638,640]、同轮换语义）⇒ 堆历史逐拍对齐。

**验收**：
- 两支成功臂驱动**不放宽首跑 GREEN**（stone_time20 caster 31 落 due 700(15)/800(5)
  ——轮换延迟交付=oracle 真值；monster OperateStruck 每步结算面）；
- mabmabe 单测两支在队列路复现 oracle 堆轮换（末元素移根、泵停——机制级钉）；
- lib 双路 2666/0（×3 稳定）；236 驱动全扫队列路 0 红 / DIRECT 236/236；
- **变异（faithful 面轮换摘除）⇒ monster 臂 Sent 面红**（golden=6 帧 rust=2）——
  等键轮换承重实证；还原后绿。
- 比较器 56/57：余 4 红 = stone_time20/monster 两 label 的**比较器 Rm 组装缺件**
  （oracle Rm 记完整队列观察面：8037/8044/双 8103/10052/11004——label 本批新落，
  驱动 Rm 组装从未存在；帧/交付拍面绿，非产品/模型差异）。**照红即停报**：组装
  补齐归本批收尾或另批，待裁定；不放宽比较器。
- 金标重出（130bf2d35）：C# ExtraCases 落源 + `AllowDuplicateMonsterRm`（既有豁免
  开关）；既有 3 case 值稳定、纯新增 1244 行。

**MG-48 卡面处置**：帧面撤销条件已达成，但比较器 Rm 面待组装补齐 ⇒ 本节暂不删、
两条不移已验，待复验后一并处置。

## 附带发现（2026-11-29，阶段 1 核验时暴露）：bigcloak 内容漂移（另卡建议）

- **名字陷阱**：bigcloak 三驱动的测试名是 `big_cloak_parity_*`（唯一带内下划线的 stem），
  不匹配 `<stem>_parity_*` 约定 ⇒ 按名发现的门 0 匹配假绿（rc=0），比较器读到陈旧台账
  ⇒ 空转守卫红（即全量门"台账 135254 vs env 135224"咬痕的本因）。**已修**：三支改名
  `bigcloak_parity_*`（跟随约定，firewind s1 同法）。
- **内容漂移（改名+驱动后暴露，登记未修）**：新台账 vs 金标 30 条差——两条 657 的
  `due_ms_rel`（golden 800/800 vs 台账 900/900，**交付晚一拍**）与 `recog` 序
  （golden 1001→1002 vs 台账 1002→1001）。机制候选：B17 忠实泵的两项同刻场景
  （卡面"两项场景 tick2 投次项"注）或透明族交付队列差一拍——**未做判别实验前不得当已证根因**。
  另：opc-07 登记的"两条 657 不判先后"取舍与现行比较面（recog 进 sent_fields）已不一致。
  **建议另立小卡**（bigcloak 657 交付拍点 + opc-07 取舍面复核），不并入本卡。

## 阶段 2 S4 收尾（2026-11-29，openmir2-1e，接棒 openmir2-79 上下文交棒；opc-66 配方）＝三面 Sent 时序绿 + MG-48 撤销条件达成

**三面（全为 Sent 时序，Rm 面无余项；oracle 泵迹存档 `E:/UserTemp/s4-mgprobe/err5.txt` + C# 装置源逐行对拍钉机制）**：
1. **stone caster 31 滞后一拍**：机制 = oracle 每 tick 每 actor 一次 `FaithfulPumpOne` 循环的
   **byWho 槽位泵**（caster 先于 target 泵 ⇒ target 结算产的 8103 广播入各收件人队列后，
   caster 要等自己的下一槽位泵，obs 同拍——`PlayObject.Message.cs:1563` 的 `RM_STRUCK_MAG`
   处理器即"各玩家 Operate 自己队列里的 8103 才出 SM 31"）。修 = **槽位机**
   （`drain_refmsg_slots_step`/`pump_slots_once`：byWho [caster,target,obs_in,obs_out] 逐槽
   `pump_slot_items(now, rotate=true)` 双形态泵——ReadyFrame→发射、Params→DM/毒/训练分派、
   Occupant→弃；专用泵取代 `pump_delayed_params` 的"到期 ReadyFrame=漏排"断言面）。
2. **target tick700 批内序 [53,31,100]**：受害者槽内**先于队列泵**结算 `pending_mag_struck`
   （oracle 的 `RM_MAGSTRUCK` 是受害者队列即时项 `(byte)8044=108` < STONE 的 Lowest(255)），
   STONE Params 后泵 ⇒ [53,31] 直发 + 100 在 b4 毒帧段 ⇒ 批内序自然归位。
3. **monster 656/31 对×2**：两因齐修——(a) 怪受害者 pending 在 **OperatePerStep 怪结算趟**
   （byWho 趟后）结算 + **玩家侧排空趟**（多趟直至无交付，上界 8 = `MaxDrainPasses`）——
   DM2 在排空趟弹出 ⇒ 怪受击 #2 跨步驻留到下一拍（金标 31(4)@700；桩位机中途把驻留 pending
   直发过一次，被比较器咬出后修=b4 只跑毒/推挤帧段）；(b) rig 怪补展示表项
   （oracle `RecordingMonster` 的 `GetFeature` = `MakeMonsterFeature(0,0,0)=0`，`Dir=4` ctor
   缺省）——仅 magic 50 队列路登记（其它 stem 维持"无 display ⇒ 帧早退"既有口径，
   `lightflower/undead` 声明式收窄面依赖它）。

**验收（基线 28592a3a4 vs 本批 tip 四份台账逐字节比对）**：
- 比较器 `real_rust_ledger_mabmabe` **5/5 label 全绿**（s1/s5/s13/stone_time20/monster；
  基线红 18 条：caster 31 due ×2 + target 批内序位 5-7 ×15 + monster 三收件人缺帧 ×6——全翻）；
- 236 驱动队列路全扫 0 红；**台账逐字节 diff vs 基线 = 恰好 `mabmabe_monster.json` +
  `mabmabe_stone_time20.json` 两文件**（本批目标面），其余 234 文件零差；
- **DIRECT 路 236 文件基线↔tip 逐字节全等**（直发零波及的硬证据；快照
  `E:/UserTemp/s4-1e-identity/ledger-direct`）；queue 快照 `ledger-queue`；
- lib：world-bevy 954/0（+`pump_slot_items` 双形态泵牙）、game-svr 2666/0；
- fmt/clippy -D warnings/msgcodegen --check/prose 锚门绿（收尾提交前终跑）。

**附带修复（基线既有红，非本批回归）**：`spell_p3b4_50_mab_mabe_two_phases_and_gates`
在 28592a3a4 已红（master cfe87a207 绿；二分 = 28592a3a4 引入）——根因 = S4-79 的 nc 补泵
差集化（oracle 每 tick 单泵，正确修正）改了堆演化，但该单测 F50-D2 块的期望还是旧
「同 tick 二次轮换 + 单跳 deliver(600)」形态的产物。修 = 按 oracle 节奏补 t=100..500 五步
轮换再投递（期望值不变；堆演化与 oracle 泵迹逐拍对齐）。**交棒时点 lib 非全绿**——
s4-79 记录的"2666/0"是 29f7b4150/4a94402ab 时点的值，28592a3a4 落地后未复跑全量，接棒会话
按门禁全跑才发现。教训入 [[memory-cluster-gates]]：**每笔提交后 lib 全量必须复跑**。

**MG-48 卡面处置（opc-66 配方授权的"删节+移已验"）**：撤销条件（队列模型纳入完整堆 +
两支不放宽比较器转绿）**达成** ⇒ 「MG-48 最小复现」节已删（本记录即删除凭证；
复现要素已物化在 repo：golden `mabmabe.json` 的 stone_time20/monster 两 case + 两支驱动 +
比较器）；`parity-gap-magic.json` MG-48 notes ③ 的两条「未验」改「已验」（证据=本批
5/5 全绿）。**scope 不动**（partial→full 与全板计数是 coverage-report/总监口径，
B 类纪律：升满先报裁——本批只做配方授权的删节+移已验两件事）。

**变异（生产调用点承重，红→还原→绿各验）**：见提交信息（M1 槽位泵轮换摘除、
M2 DM 分派摘除、M3 毒分派摘除——全部咬生产函数）。

## 阶段 2 S5 落地记录（2026-11-29，openmir2-1e；接 master c7745252f）

### ① 无判据面/剩余直发族普查（设计稿 §1.3 要求"落地前以当时 head 重普查"）

**普查口径**（HEAD c7745252f，符号清点、定义行与注释剔除）：
- 广播族直发 `broadcast_ref_msg_with_self(_at)`：**28 处调用**（生产 26 + 牙 2）；
- `send_self_frame`：**11 处**；`send_ref_msg_to_targets`：**3 处**（2 处在公共核心
  `broadcast_ref_msg_opt` 内）；
- 缓冲族 `SpellFrameBuf::new`：**48 处**（生产 30 + 牙/测试 18）；`push_actor` 19、
  `push_broadcast_cached(_at)` 19。

**分类**（关键结论：剩余面**绝大多数有判据面**——非 AoE/非 50 stem 的 golden 面在
直发/buf 语义下已绿；"无判据面"集合很小且大多在设计稿 §1.3 已声明不在本卡强制面）：
| 组 | 面 | 判据面 |
| --- | --- | --- |
| 已切统一队列 | 尾 638/640（S2）、AoE struck（S3）、mabmabe 三族+槽位机（S4）、**8/37/21 面本批（②，见下）** | 比较器 |
| golden 绿的剩余直发/buf | 非 AoE/非 50 stem 的效果体面、b3/b4/b5 管线（31/53/656/657/1100/11004/642）、639 失败帧族（U-2 面）、`flush_hitter_name_colors`（656 hitter——golden 零案例承载，见 ④） | 比较器（直发/buf 语义下绿） |
| 无判据面 | GM 命令 buf（`apply_pending_gm_m_commands`）、换装 changelight（52/752）、动作/骷髅下行（world_session 套件覆盖）、宠物回家 p22、client_conf 广播、`route_to_gate` 单发宽口径（§1.3：属出口卡范围） | 无 magic golden；部分有 lib/套件牙 |

**转换策略结论**：buf 与统一队列是**同语义堆的两种承载**（同为 .NET 四叉堆复刻、同一
`ref_msg_cache` 收件人源、(byte)ident 键）——单站转换在"同 tick 单源"前提下帧序恒等
（②的三面实证：22 驱动 + 3 比较器绿 + 两路台账与 S4 快照逐字节同）。**逐族迁移**是
可判别的（每族有比较器咬），但直发绿的 stem 迁移**无正确性增益**（golden 本就匹配
直发序）——按族排期为 **S6 出口序列**（建议顺序：b4 struck 族 → b3 状态族 → 效果体
639 族 → b5 穿透族；每族=S3 式独立段+比较器），不由本批一次性盲迁。无判据面集合
按 §1.3 维持出口卡口径。

### ② 阶段 1 spell_buf 站点删除：8/37/21 面切统一队列（本批代码）

阶段 1 的 stopgap = `push_batch_buf`/`spell_buf`（8 firewind/37 energyrepulsor/21
spacemove 的 per-recipient 缓冲，"17=24/9=156 同队、臂尾 flush"）。本批：**队列路
（缺省）该三面全部入统一队列**（17 prio 24 SEG_CAST 含施法者滤除、21 的
806(106)/638(136)、firewind 逐格 9(156) 按步坐标、共享尾 638 最后入队——堆形承重注
全部原样保留），臂尾 `pump_ready_frames` 泵排（堆序=buf flush 同语义）；**新增
`enqueue_batch_broadcast(_at)`**（buf 同源收件人 + `push_observe` 同口径照记）。
**DIRECT=1 buf 旧路逐字节原样保留**（回滚面；21 的 806 回调是 `&World` 不可入队 ⇒
队列路回调内只收帧、cast 返回后入队——106<136 无等键 tie，堆序不受插入序影响）。

验收：firewind 16 + energyrepulsor 3 + spacemove 3 = **22 驱动绿 + 3 比较器绿**；
DIRECT 面 22 驱动绿且台账与 S4 直发快照**逐字节同**。**全量终验**：236 驱动队列路
0 红 + **队列台账 vs S4 快照（`E:/UserTemp/s4-1e-identity/ledger-queue`）零字节差** +
**直发台账 vs S4 快照零字节差**（本批=发射机制替换，帧面恒等的硬证据）+ 57 比较器
全绿 + lib world-bevy 954/0、game-svr 2666/0 + fmt/clippy -D warnings/msgcodegen/
prose 锚门绿。**变异（生产调用点 `enqueue_batch_broadcast` 入队摘除）⇒ firewind
驱动层即红**（"火球必有 SM_MAGICFIRE 帧"，638 全缺）；还原后 s1 复绿。快照
`E:/UserTemp/s5-identity/ledger-queue-post`。

### ③ faithful 复核（MG-48 面在统一队列世界的最终形态）

金标 `faithful_pump=true` 共 **3 label**：`firecharm/monster(13)`、`mabmabe/stone_time20(50)`、
`mabmabe/monster(50)`。最终形态核对：
- **mabmabe 两支**：S4 起延迟三族全在统一队列 + 槽位机交付（S4-1e 三面绿）——统一队列
  世界的 faithful 完整形态，比较器绿；
- **firecharm**：仍走 `deliver_self_delay_msgs_turns()`（faithful 自延迟真机泵）+ 640 在
  `self_delay_msgs`（尾函数 `unified_delay` 门 magic_id==50 限定）。比较器绿；
  **登记**：firecharm 的 caster 队列在 oracle 是一条 MsgQueue（受击 600ms + 640 1000ms
  共堆），现行"双队列分持"（受击在 pending_mag_struck、640 在 self_delay）靠 faithful
  泵语义对齐 golden——如后续把它并进统一队列（S6 段候选），必须**整族**迁移（DM/受击/
  640 同批），不许单 face 挪（会劈开 oracle 单队列的堆历史；16/28/29/49-54 的
  657/1100 同理）。**判据：三支比较器绿 = 现行形态成立**，本批不改。

### ④ 656 时序面与 magstruck-order（name-color）卡合流裁定材料

**机制现状**：hitter 656（SetPkFlag→RefNameColor）在 rust 由 `deliver_mag_struck` 计算、
`flush_hitter_name_colors` **主批后直发**（buf 会按 (byte)154 插到 31(167) 前，与 golden
`[638, 31, 656]` 相反——故独立后置；两路同）。oracle 机制（C# 对拍钉死）：受击者自己
队列里的自投递 `RM_STRUCK_MAG` 出队（self 分支）时 `SetPkFlag` → `RefNameColor()` →
`SendRefMsg(8090)` ⇒ **8090(154) 入各玩家统一队列，各玩家自己的下一槽位泵出 656**。
**观测性现状**：现行金标**零案例**承载该 656（成功臂全部命中"PvpFlag 已置 ⇒ SetPkFlag
no-op"形状）⇒ 时序面在 golden 上不可观测，两机制在现有判据下不可判别。
**合流裁定问题（请总监裁）**：(a) 维持现状（主批后直发，零改动零风险）；(b) 按统一队列
世界迁正式形态：受害者槽内 self 分支结算时把 8090(154, SEG_STRUCK) 入各玩家队列——
观测面不变（golden 零案例），但机制归一（S5 后 b4/b5 族迁移 S6 时免二次改）。(b) 需要
先有**承载该面的 oracle ExtraCase**（金标重出授权）才可判别，建议与 S6 首段一起裁。
本批不动代码，材料即本节。

### 关联

- 出口序列（S6 候选段）：b4 struck 族 / b3 状态族 / 效果体 639 族 / b5 穿透族 / firecharm
  整族（faithful）——每族独立段+比较器，顺序与取舍归总监。
- table_counts 部署漂移红（stditems 1012 vs 启动日志 1000）仍开放（S4 收尾登记）。

## 阶段 2 收官确认 + S6 出口序列落卡（2026-11-29，opc-66 验收裁定；S5 并于 master 120ec4722）

**S1–S5 全落，refmsg 项目核心收官**：统一队列模型在施法族面全面运行、阶段 1 stopgap
退役（buf 退役为 DIRECT 专用回滚面）、`MIR2_REFMSG_DIRECT` 回滚开关在位、发射机制
替换帧面恒等（两路台账 vs 基线快照零字节差）、性能代价 ~0。

**三裁定（2026-11-29 验收笔）**：
1. **S6 出口序列照建议序执行**：b4 struck 族 → b3 状态族 → 效果体 639 族 → b5 穿透族 →
   firecharm 整族（殿后）。每族 = 独立段 + 独立比较器照纪律；红即停报照旧。
   定性 = **长尾族迁移序列（低强度续行）**：触发点让位（有更高优先事项时 S6 暂停），
   不设截止。
2. **656 时序面 = (a) 维持现状**（主批后直发）：金标零承载案例 ⇒ 无可判别；迁正式形态
   需 C# 装置 ExtraCase 金标授权，**与 magstruck-order（name-color）卡合流时一并提**。
3. **firecharm 整族迁 S6 殿后**：整族同批纪律照办（DM/受击/640 同批；657/1100 整族
   前提已在案）。

**S6 段开工口径**（每段同一验收模板）：族内全部生产站点切统一队列（enqueue_ready_frame_seg
+ 臂尾/步尾泵排）→ 族比较器绿 → 全量 236 驱动双路 0 红 → 两路台账 vs 上段快照逐字节
比对（迁移面以外零差）→ 变异咬族内生产调用点 → 独立提交 + docs 记录 + 推双远端送审。

## S6 段一落地记录（2026-11-30，openmir2-1e；b4/b5 struck 族）

**范围按代码实况合并**：b4/b5 的 struck 发射是同一个四行块（单源 `drain_mag_struck_b2` +
buf flush），段边界按实况合并为一段（原序列 b4/b5 分列拆无可拆）。

**转换**：`drain_mag_struck_b2 → buf → flush` 双路化——队列路（缺省）= `plan_mag_struck_frames`
（结算+抽序不变）→ `emit_struck_plan_slots(..., self_frames_via_queue=true)`（SEG_STRUCK、
`(byte)ident`、同 `ref_msg_cache` 源）→ 同步泵排；DIRECT=1 buf 旧路逐字节保留。
**`emit_struck_plan_slots` 升生产**（返回就绪帧收件人首见序；S4 槽位机两调用点传
`self_frames_via_queue=false` 保 [53,31] 金标批序）。

**段内抓出的共存面缺陷**（分层设防实证：sweep 盲区由单测咬出）：mabmabe（magic 50）的
统一延迟项（DM2/LVEXP）与 b4 struck 广播**同收件人队列共存**——`pump_ready_frames` 会
弹出到期 Params（debug 断言咬住）；轮换式泵还会扰动 F50 单测钉死的 caster 轮换相位。
修 = 新增 `pump_ready_frames_stop_at_params`（只出到期就绪帧、遇 Params 即停、零轮换——
延迟项交付归 `pump_delayed_params` 所有）；b4/b5 用它，槽位机/AoE/尾泵不适用（各自队列
无共存面）。

**段内抓出的快照污染**（流程缺陷）：S5 快照拷贝晚于 lib 套件运行 ⇒ default-gate 用例
（trace off/Rng 0/sidecar=default-gate）覆盖了 firewind/energyrepulsor s1/s5/s13 六文件。
修 = 快照一律"sweep 后、lib 前"重取；S6 参照以 S4 期快照（`s4-1e-identity/ledger-queue`）
为基准（本段收官 diff 对它全零）。**重演记录**：直发 sweep 后误用被覆盖的队列账重拍快照
（mabmabe 文件=直发变体）⇒ mabmabe 比较器红，队列 sweep 重跑后修复——队列 sweep 必须最
后跑或直发用独立台账目录。

**验收（vs S4 期参照 `s4-1e-identity/ledger-{queue,direct}`）**：236 驱动队列 0 红 +
**队列台账 vs 参照 236 文件零字节差**；236 驱动直发 0 红 + **直发台账 vs 参照零字节差**；
57 比较器全绿；lib world-bevy 954/0（含共存面泵新增）、game-svr 2666/0（F50 单测过=
共存面语义钉死）；fmt rc=0、clippy -D warnings 无错、msgcodegen OK、prose 锚门 GREEN。
**变异（b4 泵排摘除，生产调用点）⇒ fireball 比较器即红**（edge/hit 的 31/53 全缺 6 条差，
驱动层粗断言不咬——比较器是本面唯一红点）；还原复绿。

## S6 段二摸底记录（2026-11-30，openmir2-1e；段一并于 master f2637447e 后）

**b3 状态族结构**：`b3_outcome_frames` 四面（透明 657 / 开血 1100 / 训练 640 / 改名色 656）
+ 两个入口——plain `drain_b3_self_deliveries`（同拍发射）与 pilot `drain_b3_self_deliveries_with_pending`
（657 per-viewer 延迟：按「产生者 turn vs 收件人 turn」入 rig 级 pending，viewer 下一拍
flush——blueprint §12.1 批准偏离，bigcloak 金标钉住）。

**时序模型判定：两面不同构，段二必须拆**。plain 面 = 同拍机制替换（buf→队列+同步泵排，
段一同构，字节恒等预期）；pilot 面 = **turn 语义**（同 tick 内先跑的 viewer 次拍收、后跑的
当拍收）——统一队列的 due-time 语义表达不了 turn 拆分，pilot 面迁移 = 槽位机式 per-actor
泵排模型（S4 载具）或维持 pilot 现状，**不得混入同拍段**。

**段二执行拆分**：
- **2a（下一节拍）**：plain 面转换——`b3_outcome_frames` 双路化（队列路 SEG_CAST/入队 +
  同步泵排；DIRECT buf 逐字节保留），覆盖 plain 入口的调用面（驱动循环的 plain b3 调用点
  + 生产入口 44415 面）；with_pending 调用点（657 pilot 面）不动。验收模板照旧。
- **2b（2a 后）**：with_pending 面（bigcloak 657 + firecharm 整族合并段）——与 S6 序的
  "firecharm 整族殿后"合并为**收官段**，届时裁定 pilot pending 机制 vs 槽位机 per-actor
  泵排的替换形态（657 的 per-viewer turn 语义须有金标咬合才可动；现行 pilot 金标绿=成立）。

**调用点地图（HEAD f2637447e）**：plain = 驱动循环 3 处（88590/89017/89049）+ 生产/段入口
1 处（44415）+ rig 牙 1 处（78583）；pilot = 驱动 2 处（90659/90725）+ rig 2 处（87369/87395）。
行号会漂，以符号为准。

## S6 段二 2a 落地记录（2026-11-30，openmir2-1e；b3 状态族 plain 面）

**转换**：`drain_b3_self_deliveries` 双路化（签名 &World→&mut World，调用点同步）——队列路
（缺省）= 新增 [`b3_outcome_frames_queue`]（四面：657 **逐收件人 body**（各收件人自己的
`HitSpeed`，不能单 body 广播）/ 1100 广播含自 / 640 显式 Lowest(255) / 656 include_self=false，
同 `ref_msg_cache` 源，SEG_DELIVERY=2 新段号预留）→ **共存面专用泵**同步泵排；DIRECT=1
buf 旧路逐字节保留。pilot 面（with_pending 的 657 per-viewer turn 语义）**不在本段**（2b
拆分判定见摸底记录）。

**验收（vs 段一参照 `s5-identity/ledger-queue-post-prev` 与 S4 期直发参照）**：236 驱动
队列 0 红 + 队列台账 vs 段一参照**零字节差**；236 驱动直发 0 红（独立台账目录
`s62-direct-check`）+ 直发台账 vs S4 期参照**零字节差**；57 比较器全绿（干净台账、
sweep 后 lib 前取——快照时序坑第三次咬痕：比较器电池 55 失败=lib 套件 default-gate
覆盖台账，重跑 sweep 修复）；lib 954/0+2666/0；fmt/clippy/msgcodegen/锚门绿。
**变异（b3 泵排摘除，生产调用点）⇒ groupdeding 比较器红**（caster 640 全缺 4 条差；
fireball 不咬=其驱动走 with_pending 面——2b 边界的实证）；还原复绿。

**直发比对方法论修正**：链式 sweep（直发先、队列后）后盘上=队列账，"队列账 vs 直发参照"
的比对对 mabmabe 两文件**必差**（S4 起两路 face 分歧=预期）——直发比对须独立台账目录
（`MIR2_MAGIC_LEDGER_DIR` 覆盖）重跑 sweep 后比对。本段直发零差已按此取证。

## S6 段三落地记录（2026-11-30，openmir2-1e；639 失败帧族独立直发站点）

**范围按站点归属收窄**：普查 17 处 `sm_magicfire_fail` = 13 生产站点，其中 **10 处为独立
直发**（`broadcast_ref_msg_with_self(.., &[fail])`，段三转换面）；**3 处嵌在毒族
per-recipient buf 排序方案内**（52→53→638→639→642→100 同 buf 堆序——单独抽 639 会破序，
归 buf 族后续段，与 2b 一起收官）。其余 4 处 = 装置/牙自建帧（非发射站点）。

**转换**：新增 `emit_magicfire_fail_frame`（每施法至多一条 639 的单帧站点）——DIRECT=1
`broadcast_ref_msg_with_self` 逐字节保留；队列路（缺省）= `enqueue_batch_broadcast`
（include_self=true——处理器 `:1794-1800` 无自守卫）+ 共存泵同步泵排（`(byte)8019=163`）。

**验收（vs S4 期直发参照独立目录取证 + 段二 2a 队列参照）**：236 驱动直发 0 红
（`MIR2_MAGIC_LEDGER_DIR=s63-direct-check`）+ **直发台账 vs 参照零字节差**；236 驱动
队列 0 红 + **队列台账 vs 段二参照零字节差**；57 比较器全绿；lib 954/0+2666/0；
fmt/clippy/msgcodegen/锚门绿。**变异（639 队列入队摘除）⇒ 火球比较器不咬（miss 臂零
639）、amyounsul2 不咬（U-2 面 639 走 buf 嵌入站点=2b 边界实证）、lib 牙
`spell_frame_warr_skill_explicit_case_sends_nothing_and_default_arm_gets_639` 红**
（魔号 3 战士门失败臂的 639 全缺——转换站点的生产路径）；还原复绿。

**边界记录**：639 的 golden 承载面分散——warr 门牙在 lib（非台账）、U-2 面在 buf 嵌入
站点（2b）、转换站点本体由双快照零字节差钉死。buf 族后续段收官时 U-2 面随 2b 一起裁。

## S6 段二 2b 开工审计（2026-11-30，openmir2-1e；段三并于 master 99f19a1ba 后）

**三合一组成与规模判定**：
1. **firecharm 整族**（金标 monster(13) caster 队列五成员已钉死）：10008 占位(24) +
   10120 638(136) + **10125 护身符面(141，mabmabe 没有的新成员——消费点在效果体，
   非尾函数)** + 10123 延迟 640(255,@1000) + 8021 延迟 DM(255,**@1200 非 600**)。
   迁移 = 门扩展（19367 占位/18639 尾 640/90845 槽位机）+ **效果体 DM 与 10125 面的
   入队改造**（cast 位置在 13 专属效果体，非 cast_mab_mabe_spell）+ 槽位机对
   pending_mag_struck@1200 的结算面核对（monster 是否 OperateStruck 待核）。
   **规模 = S4 级**（mabmabe 同型走完用了 S4+三次续段）。
2. **毒族 buf 嵌入站点**：3 处 639 + 同 buf 的 52/53/638/642/100（per-recipient buf，
   S5② 同构转换可预期字节恒等，规模 = 段二级）。
3. **pilot 657 面**：turn 语义金标前提未满足（现行 pilot 金标绿=成立）⇒ **本段不动**，
   登记为队列 turn 模型待业面（需 C# 装置 ExtraCase 授权后才可判别迁移）。

**节拍判断（如实）**：2b 的 firecharm 部分是 S4 级（效果体审计+整族五成员+槽位机核对），
不宜在本车道已连续四段送审的上下文尾部强推。摸底已落卡（本节），建议：新上下文按本卡
审计执行 2b-①（firecharm 整族）→ 2b-②（毒族 buf 块）两笔；pilot 657 按 3 维持现状。
等价地：本车道若继续，则先做 2b-②（毒族 buf 块，规模段二级）再以新上下文做 2b-①。

## S6 段二 2b 开工单（2026-11-30，opc-66 裁定：新上下文执行；交接方 openmir2-1e）

你是本项目团队成员（openmir2-2f），执行 refmsg 长尾收官段 2b-① + 2b-②（单分支顺序段）。
仓库主检出 E:\Users\gxh\Documents\GitHub\OpenMir2；**车道 worktree = .worktrees/items-scope-triage**
（分支 card/items-scope-triage，与 master 同步后再开工；构建定向 -p、-j 4）。

【任务 2b-①：firecharm 整族切统一队列（S4 级）】
金标 firecharm/monster(13)，faithful_pump=true，caster 队列五成员（已钉死，勿重判）：
10008 占位(24) + 10120 638(136) + **10125 护身符面(141)** + 10123 延迟 640(255,@1000) +
8021 延迟 DM(255,**@1200**)。四个门：lib.rs 19367（RM_SPELL 占位）、18639（尾 640 unified）、
90845（驱动槽位机 face）、world.rs 21797（cast_mab_mabe_spell 的 delay_via_unified 调用——
注意 13 的 DM 不走 cast_mab_mabe_spell，在 13 专属效果体内，需审计其 SendSelfDelayMsg(RM_DELAYMAGIC)
与 10125 护身符消费点并改造入队）。monster 是否 OperateStruck 需核（golden caster 无 31/656）。
模板=S4 槽位机（magic_id 门 50→50|13 四处）+ 变异咬族内生产点 + 双路台账 vs 参照逐字节。

【任务 2b-②：毒族 buf 块切统一队列（段二级）】
handle_spell_cmd_with_magic 内 3 处 639 嵌入 per-recipient buf（52→53→638→639→642→100 同
buf 堆序，约 21479/22267/22288 行号会漂以符号锚 sm_magicfire_fail+buf.push_broadcast_cached 定位）
——**整块**转队列（六种 face 全部 enqueue_ready_frame_seg + 共存泵同步泵排，S5② 同构；
单抽 639 破堆序=已证不可）。金标承载=amyounsul2 的 U-2 面（比较器咬点）。

【段纪律（四段沉淀，违者必红）】
①台账快照一律"sweep 后、lib 前"取（lib 套件 default-gate 用例覆盖台账=三咬痕）；
②直发比对须 MIR2_MAGIC_LEDGER_DIR 独立目录重跑（链式 sweep 后盘上=队列账；mabmabe 两文件
队列/直发必差=S4 起预期分歧非回归）；③队列 sweep 最后跑；④变异先查 golden 承载面分散度
（段三教训：火球/amyounsul2 不咬、lib 牙 spell_frame_warr_* 咬）；⑤红了停贴原文停报。

【参照与门禁】参照快照 E:/UserTemp/s5-identity/ledger-queue-post（2a 后干净队列账）、
s4-1e-identity/ledger-{queue,direct}（S4 期）；门禁=236 驱动双路 0 红+两路台账 vs 参照
零字节差+57 比较器+lib 双套+fmt/clippy/msgcodegen/锚门+变异咬生产。交付=独立提交贴证据+
卡面记录+推 walgit/origin 双远端+报 opc-66，不自行 approve/merge。

【pilot 657 本段不动】（turn 金标前提未满足，现行 pilot 金标绿=成立）。
【完成定义】2b-①② 全绿送审并账后，refmsg 项目长尾收官，转待命等 Owner 终报。

## S6 段二 2b-① 落地记录（2026-11-30，openmir2-2f；firecharm 整族切统一队列，opc-66 派工）

**转换面（开工单四门 + 效果体两站点；行号会漂，以符号为准）**：
1. **RM_SPELL 占位门**（B1 集合 else-if 链）：`req.magic_id == 50` → `(50 || 13)`，13 队列路
   占位面（caster occupant SEG_CAST + 他者 ready 17 prio 24）；DIRECT=1 走 else 直发原样。
2. **护身符 642 面**（B1 13 支 UseAmulet 非删除支）：队列路
   `refmsg_queues.enqueue_ready_frame_as(RM_DURACHANGE, prio 141)` 入统一队列；
   DIRECT=1 保 spell_buf push 原样。入队序 = oracle 语句序：642(:325) → DM(:338) → 638(:648)
   → 640(:666)，尾泵出队序 136→141 与 golden caster Sent `[638, 642]` 同。
3. **效果体 DM**（`outcome.delayed` 支）：13 队列路 `send_delayed_via_unified_queue`
   （@1200、Lowest 255）；其余五魔号（1/5/11/44/45）与 DIRECT=1 保 self_delay 原样。
4. **尾 640 unified 门**（finish_spell_tail_with）：`(50 || 13) && !direct`。
5. **驱动面**：`unified_delay_face` / `slot_face_active` 扩 13——monster（faithful_pump=true）
   走槽位机（怪无 HpBefore ⇒ 不 Operate，leftover→struck_rm 单独记 8044，无需 display 登记）；
   miss/edge/hit 走装置泵 `deliver_refmsg_delayed_turns(false)`。
   `delay_msgs_all`（90671 一带）与逐条/逐击重建块**不扩 13**：13 单 DM 走既有单事件重建块
   （`delay_msg` 快照已链 `delayed_msgs_snapshot`，统一队列载荷照抓）。

**轮换账（本段机制发现，B17 注补记）**：self_delay 面 firecharm/monster 在 due 拍（+1000）
等键堆根 = 640，靠驱动 t=0 的**两次**泵轮换（v1 怪物面泵 + B17，均 self_delay-only）+ 尾泵
不转（延迟项直入堆）凑偶数前置轮换。统一队列面尾泵已消耗一次轮换（施法批排空的
rotate-on-not-due，S4-79）⇒ B17 对 13 队列路补**一次**统一队列轮换即复位（实测：缺本拍
⇒ 640 交付步 1000→1100，与 B17 注 2026-11-26 的漂移同因；补后复绿台账零差）。50 不补
（S4 槽位机配方轮换预算已配平）。

**牙的连带改造（判据不变、载体适配，判据均保持原文）**：
- `SpellFrameRig::deliver` / `B4Rig::deliver` 双面泵（S4 先例同构：self_delay +
  `deliver_refmsg_delayed_turns(true)`），b1 deliver 排空判据改双面；
- **SEG_DELIVERY 帧滞留排空（新共存面）**：b3 出的 640 帧（到期）与未到期 DM 同队 ⇒
  `pump_ready_frames_stop_at_params` 停在 Params 根、帧滞留 ⇒ 下拍延迟泵撞「到期 ReadyFrame」
  不变式断言（`pump_delayed_params`，2026-11-30 实测）。两 rig deliver 追加 `pump_slots_once`
  补泵循环：守卫 = 延迟项∧就绪帧**共存**；每轮恰一泵（GetMessage 单操作——轮换拍与投出拍
  交替，滞留帧至多 2 轮出头），帧发出后 `ready_residue` 清零 ⇒ 守卫收口，8 上限防御。
  DIRECT 面统一队列空 ⇒ 守卫恒不触发，既有牙零影响（B4Rig 50 牙全绿实证）。

**验收证据（2026-11-30）**：
- firecharm 四件双路 0 红：队列路（ledger-2b1-post3）+ DIRECT=1（ledger-2b1-post3-direct）；
  台账 vs 2a 基线（ledger-2b1-baseline / -baseline-direct，开工时快照）**逐字节零差**
  （post3 双路 IDENTICAL × 4）；
- 全量驱动逐件（--ignored --exact 全路径，串行）：队列路 248/248 全绿（ledger-2b1-suite-q2）；
  DIRECT 路 248/248 全绿（ledger-2b1-suite-d）；
- lib 双套：game-svr 2666/0、world-bevy 954/0（三件 13 载体连带牙改双面后全绿）；
- fmt / clippy（workspace --all-targets -D warnings）/ msgcodegen --check（604 条）/
  docs 锚门（--prose --base master）全 GREEN；
- 变异咬生产：见下方变异记录。

**变异记录（642 队列位次，咬族内生产点；2026-11-30 实测）**：把 642 的统一队列入队改即发
（`enqueue_ready_frame_as` → `send_self_frame`，仅队列路分支）⇒
- `firecharm_parity_miss`：`oracle 队列序应为 [638, 642, …]；实得 [642, 638]`（order assert 红）；
- `firecharm_parity_hit`：同上红；
- `firecharm_parity_monster`：`caster 640 的 due_ms_rel 超 TickCount 容差：golden [1000] 台账 [1100]`
  （642 提前发射改变尾泵堆布局，等键轮换账移位——双重咬合实证）。
还原复绿（post3 台账口径）。变异证明：队列路 642 入统一队列的**位次**（而非仅存在性）是
golden 判据的承重面。

**边界登记**：pilot 657 面本段不动（turn 金标前提未满足，维持现状登记）；14/15 护身符组
（consume_b3_amulet）不在本段（P2 面，行号漂以符号为准）；毒族 buf 块归 2b-②（下一笔
连续做）；642 直发独立目录取证口径对 firecharm 不适用（五成员里 642 在金标 caster 队列
为队列项非直发分歧面——mabmabe 两文件队列/直发必差 = S4 起预期分歧的登记对 13 同成立）。

## S6 段二 2b-② 落地记录（2026-11-30，openmir2-2f；毒族 buf 块切统一队列；2b-① 已并 master b45c37ec7 后连续做）

**转换面（3 处 639 嵌入站点 + B5 块六面整块；行号会漂以符号为准）**：
- **B3/32 圣言术 invalid 臂**：队列路改走段三 `emit_magicfire_fail_frame`（enqueue_batch_broadcast
  include_self + 共存泵即排；本支 buf 空 ⇒ 与 buf 原生序逐字节同，早退单帧构造）；DIRECT=1
  buf 原样。32 invalid 无独立 golden（639 承载面普查：warr 门牙 + uenhancer/amulet_off_fail）。
- **B5/36 无极真气 gate-fail 臂**：队列路 `enqueue_ready_frame_seg(RM_MAGICFIREFAIL, prio 137)`
  按缓存收件人逐收件人入队 + 臂尾泵回；DIRECT=1 buf 原样。
- **B5/36 defense 臂（invalid_cast，玩家入口不可达）**：同上双路；642（护身符已消耗）已在
  统一队列，臂尾泵回保堆序 [639(137) < 642(141)]。
- **B5 块整块（六种 face）**：53 前奏（self+broadcast）/ 22 臂 safe-zone SysMsg / 36 成功臂
  100（AttPowerUp）/ magic_events（prio 0）/ 52（prio 67）/ 657 广播（逐收件人 body，含在线
  守卫——与 DIRECT helper 同口径）/ 657 自更新 / 642（`consume_b3_amulet` 加 `via_unified`
  参数，B3 14/15 调用点传 false 零变化）→ 队列路全部 `enqueue_ready_frame_seg` 入统一队列
  （入队序 = 代码序 = buf 原生推入序）；臂尾**泵回 buf** 再统一 flush（buf 保持发射载体——
  与尾泵 push_socket 回填同一语义；等价性：堆按非降优先级序出队、重插等键段保相对序 ⇒
  flush 出帧序与 DIRECT buf 原生堆序逐字节同）。DIRECT=1 全走 buf 原样（恒等牙面）。
- 尾 638/640 走 finish_spell_tail 既有双路（零改动）；640 对 36 走 self_delay（不在
  unified_delay 集）——golden 640@1000 面零变化。

**验收证据（2026-11-30）**：
- firecharm 四件复验绿（2b-① 面无回归）；2b-② 相关族（uenhancer 8 + warr 3 + 穿透/火墙/
  amyounsul 族）双路 spot 45/45 绿；
- **全量驱动逐件（--ignored --exact 全路径，串行）**：队列路 248/248 全绿（ledger-2b2-suite-q），
  DIRECT 路 248/248 全绿（ledger-2b2-suite-d，含墙钟容差件 mg12_recovery）；
- **两路台账 vs 2b-① 期基线（ledger-2b1-suite-q2/-suite-d）逐字节零差**：队列路 472 common
  非 run 文件 diff=0（236 diff 全为 run sidecar 的 run_id，属预期）；DIRECT 路 472 common
  非 run diff=0；
- lib 双套：game-svr 2666/0、world-bevy 954/0；fmt / clippy（workspace -D warnings）/
  msgcodegen（604 条）/ docs 锚门全 GREEN；
- **变异咬金标承载（U-2 面，2026-11-30 实测）**：36 gate-fail 639 队列入队摘除 ⇒
  `real_rust_ledger_uenhancer` 比较器红（`[amulet_off_fail/caster|target|obs_in] Sent 条数不等
  golden 有 rust 无=[(639,…)]`×3）；还原后 8 驱动 + 比较器全绿。变异证明：队列路 639 入队
  是 U-2 面承重生产点（变异首跑曾因未重编译+驱动无内联断言而假绿——驱动只落台账，
  断言在比较器，须 `cargo build` 强制重编译并跑比较器电池，教训入坑簿）。

**坑簿（本段新增）**：
1. **驱动与比较器是两个进程两类测试**：parity 驱动（game-svr lib，--exact 全路径）只写台账
   不比金标；比较器（mir2-parity-tests，real_rust_ledger_*）读台账对金标——变异咬点必须跑
   比较器；且 lib.rs 改动后 cargo test 可能 0.2s "Finished" 不重编译（mtime 边界）⇒ 变异后
   先 `cargo build -p game-svr --tests` 强制重编译再驱动。
2. pump_ready_frames 的 `pump_due` 轮换后即 break（oracle GetMessage 单操作语义）——
   "轮换一次把滞留帧转到根" 需要两次泵调用（2b-① 的滞留排空循环按每轮一泵设计即基于此）。

**边界登记**：B3（14/15/31/32 成功路径）仍 buf 原生（2b-② 面只切 32-invalid 与 B5 整块；
B3 面时序归后续段或维持现状由总监裁）；pilot 657 不动（turn 金标前提未满足维持现状）。
refmsg 长尾至此收官：S1–S6 全落，B5/B1/B2/B4 直发族全部入统一队列（B3 主体面保留 buf+
dual 尾），DIRECT 回滚开关全程在位。

## 服务器端发布包记录（2026-11-30，openmir2-1e；新派工：三车道发布准备）

**包**：`E:/UserTemp/pkg-build/mir2-server-20261130-0cbab429.zip`（25.7MB；构建自 master
`0cbab4298` release profile，`cargo build --release -j 4` 全 7 exe）。打包脚本
`tools/release/package_server.py`（确定性、幂等、入库可复现）+ 模板 `tools/release/release_readme.md`。

**包结构**（按开工单契约）：`mir2-rs/target/release/*.exe`（start 脚本原生解析路径，零改动
`-Root`+`-RequireRelease` 可用）+ 六角色目录（M2GameSvr/Server.conf 生产口径 + Envir 整目录
2.3MB + Map/最小集 **314 张=MapInfo 实际引用**（570 张中取引用闭包）+ Castle）+ DBServer/
LoginSrv（config+AddrTable+ServerAddr+UserLimit——缺则启动失败要响）/LoginGate/SelGate/
RunGate 各角色全部文本资产 + sql 三库 + migrations + account_provision.ps1 + 起停脚本 +
MANIFEST.sha256（每文件一行含自身行；自指约定=自身行哈希位替换 64 零后 sha256，可验证）
+ README（前置/端口/开号/起停/校验/首放 2000/分片）。

**两处口径修正（README 已登记）**：①LoginSrv 账号面改指本机 mir2_account（部署件原指
10.10.0.199 远端 C# 库=部署环境 artifact；自包含口径与 Server.conf/dbsvr.conf 一致）；
②LoginSrv 的 ServerAddr/UserLimit 必带（缺则启动失败 M1④）。

**冒烟证据（干净目录解包全链）**：`E:/UserTemp/pkg-smoke/` 解包 → SQL 导 `mir2smoke_*`
三库（13/7/11 表，避开共享 dev 库；smoke conf 三面指 smoke 库——台账 MISMATCH 4 条=运行
时状态写入的如实痕迹）→ provision smokebot1（INNER JOIN protection 行齐）→ 起栈
`-RequireRelease`：**七端口全 LISTENING（5000/6000/5100/5500/5600/7000/7100/7200）**、
pid.json 六角色 → **run_bots 单 bot GREEN（1/1 登录成功、1/1 进世界）** → stop 栈全停
（PORT_DOWN 全绿）→ 原封包 MANIFEST 全验 **OK（988 内容文件 0 mismatch + SELF_OK）** →
zip 解压复验 **1002 文件 0 差 + SELF_OK + 7 exe + 314 map**。
