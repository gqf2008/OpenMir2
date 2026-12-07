using System;
using BotSrv.Player;
using OpenMir2;
using OpenMir2.Packets.ClientPackets;
using Serilog;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-useitems-null`：`MShare.UseItems` 空槽语义的牙（不启动服务/不连端口）。
    ///
    /// 背景：`MShare.UseItems = new ClientItem[14]`（全 null），而 202/203（SM_DELITEM /
    /// SM_UPDATEITEM）分支遍历全 14 槽直接解引用 `.Item.Name` ⇒ 服务端没发过的槽让整帧 NRE
    /// （被 `RunPacketGuard` 计进 `recv_packet_null`，物品交互流程不可用）。
    /// 冻结客户端 `ClMain.pas:12588-12608` 先对 14 槽 FillChar（零值记录：空槽 Name 为空串，不是 null）；
    /// oracle 服务端 `src/M2Server/Player/PlayObject.Base.cs:1019-1050` 只发非空槽。
    /// 本卡把 BotSrv 侧初始化对齐 FillChar 语义，并给 202/203 消费点补判空。
    ///
    /// 覆盖（全部走真实收包链路 `ClientManager.ProcessOnePacket` ⇒ `RobotPlayer.ProcessPacket`）：
    ///   ① 初始化后 UseItems 14 槽 / g_TIItems / g_spItems 槽均为「非 null、Name 为空串」，
    ///      且 `InitClientItems` 幂等（已有槽不被重建冲掉——共享静态表，别冲别的 bot）；
    ///   ② 空槽帧：202/203 到达而 UseItems 仍是 null 槽（旧静态表形态）⇒ 不抛、recv 类别不涨；
    ///   ③ 空 621 帧（空 body / 只有 index）⇒ 不抛、槽不变；
    ///   ④ 真实 621 帧 ⇒ 只写服务端发来的槽，其余槽保持空槽；
    ///   ⑤ 真实 203 帧 ⇒ 命中槽被替换（顺带压 g_SellDlgItem 判空与 g_TIItems/g_spItems 解引用）；
    ///   ⑥ 真实 202 帧 ⇒ 命中槽清空（Name 置空、槽对象仍在）。
    /// 改坏必红：删 InitClientItems 填充 ⇒ ①/④ 红；删 202/203 的槽判空 ⇒ ② 红；
    /// 删 g_SellDlgItem 判空或 g_TIItems/g_spItems 初始化 ⇒ ⑤/⑥ 红；把填充改成「重建数组」⇒ ① 幂等用例红。
    ///
    /// 入口：`BotSrv.exe --selftest-useitems-null`（PASS ⇒ exit 0，任一用例不符 ⇒ exit 1）。
    /// </summary>
    internal static class UseItemsNullSelfCheck
    {
        public static int Run()
        {
            // 自检不起 AppServer；`RunPacketGuard` 的错误路径需要无 sink 的 logger（与 DecodeCompat 同法）。
            LogService.Logger = new LoggerConfiguration().CreateLogger();
            BotErrorCensus.ResetForSelftest();

            int failed = 0;
            void Check(string name, bool ok, string detail = "")
            {
                if (!ok)
                {
                    failed++;
                }
                Console.WriteLine($"USEITEMSNULL {(ok ? "PASS" : "FAIL")} {name}{(detail.Length > 0 ? " " + detail : "")}");
            }

            // ---------- ① 初始化 = FillChar 语义（非 null、Name 为空串）且幂等 ----------
            MShare.UseItems = new ClientItem[14];
            MShare.g_TIItems = new TMovingItem[2];
            MShare.g_spItems = new TMovingItem[2];
            MShare.InitClientItems();
            Check("init-useitems-empty-nonnull", AllEmptyClientSlots(MShare.UseItems, out string d1), d1);
            Check("init-tiitems-empty-nonnull", AllEmptyMovingSlots(MShare.g_TIItems, out string d2), d2);
            Check("init-spitems-empty-nonnull", AllEmptyMovingSlots(MShare.g_spItems, out string d3), d3);

            ClientItem keep = new ClientItem();
            keep.Item.Name = "保留装备";
            keep.MakeIndex = 9001;
            MShare.UseItems[0] = keep;
            MShare.InitClientItems();
            Check("init-keeps-existing-slot", ReferenceEquals(MShare.UseItems[0], keep),
                MShare.UseItems[0] == null ? "slot0=null" : "slot0=" + (MShare.UseItems[0].Item.Name ?? "<null>"));

            var bot = new RobotPlayer();
            bot.MarkInWorldOnConnectionForTest(7001, 10, 20, 1);
            var cm = new ClientManager();
            const string sid = "useitems-null";
            cm.AddClient(sid, bot);

            // ---------- ② 空槽帧：202/203 到达时 UseItems 全 null（旧静态表形态）⇒ 不抛、不计数 ----------
            ClientItem ghost = new ClientItem();
            ghost.Item.Name = "空槽测试";
            ghost.Item.StdMode = 5;
            ghost.MakeIndex = 424242;
            string ghostBody = EDCode.EncodeBuffer(ghost);

            MShare.UseItems = new ClientItem[14]; // 强制旧形态：全 null（判空的牙）
            MShare.g_SellDlgItem = null;
            Dispatch(cm, sid, Messages.SM_UPDATEITEM, ghostBody, out long u0, out long u1, out long u2);
            Check("null-slot-update-no-recv-error", u0 == 0 && u1 == 0 && u2 == 0,
                $"delta null={u0} other={u1} index={u2}");
            Dispatch(cm, sid, Messages.SM_DELITEM, ghostBody, out long e0, out long e1, out long e2);
            Check("null-slot-delitem-no-recv-error", e0 == 0 && e1 == 0 && e2 == 0,
                $"delta null={e0} other={e1} index={e2}");

            // ---------- ③ 空 621 帧：空 body / 只有 index ⇒ 不抛、槽不变 ----------
            MShare.UseItems = new ClientItem[14];
            MShare.InitClientItems();
            Dispatch(cm, sid, Messages.SM_SENDUSEITEMS, string.Empty, out long s0, out long s1, out long s2);
            bool stillEmpty1 = AllEmptyClientSlots(MShare.UseItems, out string de);
            Check("empty-useitems-frame-no-recv-error", s0 == 0 && s1 == 0 && s2 == 0 && stillEmpty1,
                $"delta null={s0} other={s1} index={s2} {de}");
            Dispatch(cm, sid, Messages.SM_SENDUSEITEMS, "13/", out long s3, out long s4, out long s5);
            bool stillEmpty2 = AllEmptyClientSlots(MShare.UseItems, out string de2);
            Check("index-only-useitems-frame-no-recv-error", s3 == 0 && s4 == 0 && s5 == 0 && stillEmpty2,
                $"delta null={s3} other={s4} index={s5} {de2}");

            // ---------- ④ 真实 621 帧：只写发来的槽，其余槽保持空槽 ----------
            ClientItem sword = new ClientItem();
            sword.Item.Name = "木剑";
            sword.Item.StdMode = 5;
            sword.Item.Shape = 1;
            sword.Item.Weight = 3;
            sword.MakeIndex = 12345;
            sword.Dura = 10;
            sword.DuraMax = 20;
            string swordBody = EDCode.EncodeBuffer(sword);

            MShare.UseItems = new ClientItem[14];
            MShare.InitClientItems();
            Dispatch(cm, sid, Messages.SM_SENDUSEITEMS, "3/" + swordBody + "/", out long g0, out long g1, out long g2);
            bool slot3 = MShare.UseItems[3] != null && MShare.UseItems[3].Item.Name == "木剑"
                && MShare.UseItems[3].MakeIndex == 12345 && MShare.UseItems[3].DuraMax == 20;
            bool othersEmpty = AllEmptyClientSlotsExcept(MShare.UseItems, 3, out string dOthers);
            Check("real-useitems-frame-fills-slot3", g0 == 0 && g1 == 0 && g2 == 0 && slot3 && othersEmpty,
                $"delta null={g0} other={g1} index={g2} slot3={SlotText(MShare.UseItems, 3)} others={dOthers}");

            // ---------- ⑤ 真实 203 帧：命中槽被替换（g_SellDlgItem 为 null 的判空牙 + TI/sp 解引用） ----------
            MShare.g_SellDlgItem = null;
            ClientItem updated = new ClientItem();
            updated.Item.Name = "木剑";
            updated.Item.StdMode = 5;
            updated.Item.Shape = 1;
            updated.MakeIndex = 12345;
            updated.Dura = 7;
            updated.DuraMax = 20;
            Dispatch(cm, sid, Messages.SM_UPDATEITEM, EDCode.EncodeBuffer(updated), out long v0, out long v1, out long v2);
            bool replaced = MShare.UseItems[3] != null && MShare.UseItems[3].Item.Name == "木剑"
                && MShare.UseItems[3].Dura == 7;
            Check("real-update-frame-replaces-slot3", v0 == 0 && v1 == 0 && v2 == 0 && replaced,
                $"delta null={v0} other={v1} index={v2} slot3={SlotText(MShare.UseItems, 3)}");

            // 非 null 的卖品槽：命中时照旧替换（语义不变的对照，不是判空路径）。
            ClientItem sellDlg = new ClientItem();
            sellDlg.Item.Name = "旧卖品";
            sellDlg.MakeIndex = 12345;
            MShare.g_SellDlgItem = sellDlg;
            Dispatch(cm, sid, Messages.SM_UPDATEITEM, EDCode.EncodeBuffer(updated), out long w0, out long w1, out long w2);
            Check("update-frame-replaces-selldlgitem", w0 == 0 && w1 == 0 && w2 == 0
                && MShare.g_SellDlgItem != null && MShare.g_SellDlgItem.Item.Name == "木剑",
                $"delta null={w0} other={w1} index={w2} name={(MShare.g_SellDlgItem == null ? "<null>" : MShare.g_SellDlgItem.Item.Name)}");

            // ---------- ⑥ 真实 202 帧：命中槽清空（Name 置空、槽对象仍在） ----------
            MShare.g_SellDlgItem = null;
            Dispatch(cm, sid, Messages.SM_DELITEM, EDCode.EncodeBuffer(updated), out long x0, out long x1, out long x2);
            bool cleared = MShare.UseItems[3] != null && MShare.UseItems[3].Item.Name == string.Empty;
            Check("real-delitem-frame-clears-slot3", x0 == 0 && x1 == 0 && x2 == 0 && cleared,
                $"delta null={x0} other={x1} index={x2} slot3={SlotText(MShare.UseItems, 3)}");

            Console.WriteLine(failed == 0 ? "USEITEMSNULL SELFTEST PASS" : $"USEITEMSNULL SELFTEST FAIL ({failed})");
            return failed == 0 ? 0 : 1;
        }

        /// <summary>槽数组全是 FillChar 空槽：非 null、Item 非 null、Name 恰好为空串（null 不算）。</summary>
        private static bool AllEmptyClientSlots(ClientItem[] slots, out string detail)
        {
            return AllEmptyClientSlotsExcept(slots, -1, out detail);
        }

        private static bool AllEmptyClientSlotsExcept(ClientItem[] slots, int except, out string detail)
        {
            for (int i = 0; i < slots.Length; i++)
            {
                if (i == except)
                {
                    continue;
                }
                if (slots[i] == null)
                {
                    detail = $"slot{i}=null";
                    return false;
                }
                if (slots[i].Item == null)
                {
                    detail = $"slot{i}.Item=null";
                    return false;
                }
                if (slots[i].Item.Name != string.Empty)
                {
                    detail = $"slot{i}.Name={(slots[i].Item.Name == null ? "<null>" : slots[i].Item.Name)}";
                    return false;
                }
            }
            detail = $"slots={slots.Length}";
            return true;
        }

        private static bool AllEmptyMovingSlots(TMovingItem[] slots, out string detail)
        {
            for (int i = 0; i < slots.Length; i++)
            {
                if (slots[i] == null)
                {
                    detail = $"slot{i}=null";
                    return false;
                }
                if (slots[i].Item == null)
                {
                    detail = $"slot{i}.Item=null";
                    return false;
                }
                if (slots[i].Item.Item == null)
                {
                    detail = $"slot{i}.Item.Item=null";
                    return false;
                }
                if (slots[i].Item.Item.Name != string.Empty)
                {
                    detail = $"slot{i}.Name={(slots[i].Item.Item.Name == null ? "<null>" : slots[i].Item.Item.Name)}";
                    return false;
                }
            }
            detail = $"slots={slots.Length}";
            return true;
        }

        private static string SlotText(ClientItem[] slots, int index)
        {
            if (index < 0 || index >= slots.Length || slots[index] == null)
            {
                return "<null>";
            }
            return $"name={(slots[index].Item.Name == null ? "<null>" : slots[index].Item.Name)} mk={slots[index].MakeIndex} dura={slots[index].Dura}";
        }

        /// <summary>经生产收包链路 dispatch 一帧，返回三类 recv 计数的增量。</summary>
        private static void Dispatch(ClientManager cm, string sid, int ident, string body,
            out long deltaNull, out long deltaOther, out long deltaIndex)
        {
            long n0 = BotErrorCensus.Get(BotErrorCensus.RecvPacketNull);
            long o0 = BotErrorCensus.Get(BotErrorCensus.RecvPacketOther);
            long i0 = BotErrorCensus.Get(BotErrorCensus.RecvPacketIndex);
            cm.ProcessOnePacket(new RecvicePacket
            {
                SessionId = sid,
                ReviceData = Frame((ushort)ident, 0, 0, 0, 0, body),
            });
            deltaNull = BotErrorCensus.Get(BotErrorCensus.RecvPacketNull) - n0;
            deltaOther = BotErrorCensus.Get(BotErrorCensus.RecvPacketOther) - o0;
            deltaIndex = BotErrorCensus.Get(BotErrorCensus.RecvPacketIndex) - i0;
        }

        /// <summary>组一条服务端→客户端的线上帧：`#` + 16 字符头 + 加密 body + `!`。</summary>
        private static string Frame(ushort ident, int recog, int param, int tag, int series, string body)
        {
            CommandMessage msg = new CommandMessage
            {
                Recog = recog,
                Ident = ident,
                Param = (ushort)param,
                Tag = (ushort)tag,
                Series = (ushort)series,
            };
            return "#" + EDCode.EncodeMessage(msg) + body + "!";
        }
    }
}
