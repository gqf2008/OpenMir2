using System;
using System.Collections.Generic;
using BotSrv.Objects;
using BotSrv.Player;
using OpenMir2;
using OpenMir2.Packets.ClientPackets;
using Serilog;
using Serilog.Core;
using Serilog.Events;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-mousetimer-firstindex-aoore`：`MouseTimerTimer` 耐久/修理告警
    /// 循环边界的牙（不启动服务/不连端口）。
    ///
    /// 背景：`src/BotSrv/Player/RobotPlayer.cs` 的 `MouseTimerTimer` 原写作
    /// `for (int i = MShare.UseItems.Length; i > 0; i--)` —— 首轮 i=14 直接索引 `UseItems[14]`
    /// （数组长 14）⇒ IndexOutOfRangeException，且 0 号槽永远扫不到。
    ///
    /// 槽号语义（行为等价优先）：冻结客户端 `ClMain.pas` 的 ClientGetSendUseItems 用
    /// `Index in [0..U_FASHION]`（docs/botsrv-decode-compat-attribution-20261115.md §3.3）；
    /// oracle 发送侧 `for i = 0; i < UseItems.Length` 且把 i 直接写进槽号
    /// （src/M2Server/Player/PlayObject.Base.cs:1023-1047）⇒ 0..13。原 Pascal 写法
    /// `for i := High(UseItems) downto 0` 即 Length-1..0，本卡据此更正。
    ///
    /// 现状：`MouseTimerTimer` **未接线**（全仓无任何 Timer 订阅），缺陷属潜伏；一旦恢复
    /// 接线或手工调用即必崩。本牙不改接线、不改 `g_gcGeneral` 初值（A4）。
    ///
    /// 覆盖：
    ///   ① 到点（距上次 >60s）、MySelf 非 null 且未死亡、槽 0 与槽 13 各放一件低持久装备
    ///      ⇒ 不抛 AOORE，且两槽都被访问（日志各出一条告警）——同时证明首下标=13、下界=0。
    ///   ② 未到点（<60s）⇒ 不进入循环（不产生告警）。
    /// 改坏必红：把首下标改回 `Length` ⇒ ① 红（IndexOutOfRangeException）；
    /// 把下界改回 `> 0` ⇒ ① 红（槽 0 无告警）；删 60s 门 ⇒ ② 红。
    ///
    /// 入口：`BotSrv.exe --selftest-mousetimer`（PASS ⇒ exit 0，任一用例不符 ⇒ exit 1）。
    /// </summary>
    internal static class MouseTimerSelfCheck
    {
        public static int Run()
        {
            var sink = new MemorySink();
            LogService.Logger = new LoggerConfiguration()
                .MinimumLevel.Verbose()
                .WriteTo.Sink(sink)
                .CreateLogger();

            int failed = 0;
            void Check(string name, bool ok, string detail = "")
            {
                if (!ok)
                {
                    failed++;
                }
                Console.WriteLine($"MOUSETIMER {(ok ? "PASS" : "FAIL")} {name}{(detail.Length > 0 ? " " + detail : "")}");
            }

            // 自检会临时改全局静态量：结束后原样恢复（A4：不改默认行为）。
            ClientItem[] savedUseItems = MShare.UseItems;
            THumActor savedSelf = MShare.MySelf;
            bool savedG1 = MShare.g_gcGeneral[1];
            bool savedG9 = MShare.g_gcGeneral[9];
            try
            {
                var bot = new RobotPlayer();
                MShare.MySelf = new THumActor(bot) { Death = false };
                MShare.g_gcGeneral[1] = true;   // 持久告警开
                MShare.g_gcGeneral[9] = false;  // 修理支关：避免走 ItemArr/EatItem 路径

                MShare.UseItems = MShare.CreateEmptyClientItemSlots(14);
                MShare.UseItems[0] = LowDura("测试刀-槽0");
                MShare.UseItems[13] = LowDura("测试刀-槽13");

                // ---------- ① 到点：边界 13..0 全覆盖，不 AOORE ----------
                bot.MDwDuraWarningTick = MShare.GetTickCount() - 120 * 1000;
                sink.Clear();
                Exception ex = null;
                try
                {
                    bot.MouseTimerTimer(null, EventArgs.Empty);
                }
                catch (Exception e)
                {
                    ex = e;
                }
                Check("due-boundary-no-aoore", ex == null,
                    ex == null ? "" : ex.GetType().Name + ": " + ex.Message);
                Check("due-visits-last-slot-13", sink.Contains("测试刀-槽13"), "lines=" + sink.Count);
                Check("due-visits-first-slot-0", sink.Contains("测试刀-槽0"), "lines=" + sink.Count);

                // ---------- ② 未到点（<60s）：不进入循环 ----------
                bot.MDwDuraWarningTick = MShare.GetTickCount();
                sink.Clear();
                ex = null;
                try
                {
                    bot.MouseTimerTimer(null, EventArgs.Empty);
                }
                catch (Exception e)
                {
                    ex = e;
                }
                Check("not-due-no-aoore", ex == null,
                    ex == null ? "" : ex.GetType().Name + ": " + ex.Message);
                Check("not-due-skips-loop", !sink.Contains("测试刀-槽0") && !sink.Contains("测试刀-槽13"),
                    "lines=" + sink.Count);
            }
            finally
            {
                MShare.UseItems = savedUseItems;
                MShare.MySelf = savedSelf;
                MShare.g_gcGeneral[1] = savedG1;
                MShare.g_gcGeneral[9] = savedG9;
            }

            Console.WriteLine(failed == 0 ? "MOUSETIMER SELFTEST PASS" : $"MOUSETIMER SELFTEST FAIL ({failed})");
            return failed == 0 ? 0 : 1;
        }

        /// <summary>低持久、非 StdMode 7/25 的装备（触发「持久已到底限」告警支）。</summary>
        private static ClientItem LowDura(string name)
        {
            ClientItem item = new ClientItem();
            item.Item.Name = name;
            item.Item.StdMode = 5;
            item.Dura = 100;
            item.DuraMax = 5000;
            return item;
        }

        /// <summary>内存日志 sink：把 Serilog 渲染后的消息收进列表（告警是唯一的可观测副作用）。</summary>
        private sealed class MemorySink : ILogEventSink
        {
            private readonly List<string> _lines = new List<string>();
            private readonly object _gate = new object();

            public int Count
            {
                get { lock (_gate) { return _lines.Count; } }
            }

            public void Clear()
            {
                lock (_gate) { _lines.Clear(); }
            }

            public bool Contains(string fragment)
            {
                lock (_gate)
                {
                    foreach (string line in _lines)
                    {
                        if (line.Contains(fragment))
                        {
                            return true;
                        }
                    }
                    return false;
                }
            }

            public void Emit(LogEvent logEvent)
            {
                string line = logEvent.RenderMessage();
                lock (_gate) { _lines.Add(line); }
            }
        }
    }
}
