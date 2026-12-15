using System;
using System.Collections.Generic;

namespace BotSrv
{
    /// <summary>
    /// 卡 `botsrv-selftest-prefix-fallthrough`：`Program.cs` 自检分派的回归牙（不启动服务/不连端口）。
    ///
    /// 背景：分派原先是一串精确 `if (args[0] == "--selftest-xxx")`，没有任何 `--selftest-` 前缀兜底；
    /// 名字拼错/改名/新增未登记时全部落到 `new AppServer()` / `StartAsync` **真起服务**（占端口、连栈、
    /// 拉假人），且退出码来自服务主循环，CI 里表现为挂住或行为怪异。现分派改为登记表
    /// （`Program.SelfTests`，唯一事实源）+ 前缀拒绝：未登记 ⇒ usage + exit 2，绝不进 StartAsync。
    ///
    /// 覆盖：
    ///   D1 已知 24 个自检名全部仍在登记表内且 `FindSelfTest` 能精确找到（删/改名任一入口 ⇒ 红）；
    ///   D2 未登记/拼错/真名前缀的 `--selftest-*`（含任意大小写形态）⇒ `WouldRejectSelfTestArgs=true`；
    ///   D3 非自检参数（无参 / `--port` / `run`）不受影响：不拒且查不到入口（照旧起服务）；
    ///   D4 登记表自洽：24+dispatch 条、全部以 `--selftest-` 开头、无重名、每项都挂 Run 委托；
    ///   D5 只有**前缀判定**大小写不敏感、名字匹配仍逐字精确（Ordinal）：`--SELFTEST-ATTACKROLE`
    ///      / `--Selftest-MouseTimer` 进分派但因名字不逐字相等 ⇒ usage+rc2，绝不落 StartAsync。
    ///
    /// 入口：`BotSrv.exe --selftest-dispatch`（PASS ⇒ exit 0，任一用例不符 ⇒ exit 1）。
    /// </summary>
    internal static class SelfTestDispatchSelfCheck
    {
        // 卡面复核时（master 87ab208e2 / f9 comment）的 19 个既有入口 + selchr-relogin
        // （卡 `openmir2-botsrv-selchr-relogin-valid-reset`）+ attacktarget（卡
        // `openmir2-botsrv-attacker-no-target-positioning`）+ notifyevent-race（卡
        // `openmir2-botsrv-notifyevent-race`）+ mem-gauge（卡 `openmir2-botsrv-mem-gauge`）+ inworld-mem（卡 `openmir2-botsrv-inworld-mem`）；本牙把它们钉住。
        private static readonly string[] KnownSelfTestNames =
        {
            "--selftest-attackrole",
            "--selftest-shopseq",
            "--selftest-guildcastle",
            "--selftest-heropet",
            "--selftest-questseq",
            "--selftest-dropseq",
            "--selftest-attacktarget",
            "--selftest-pairtrade",
            "--selftest-selloff",
            "--selftest-sceneseq",
            "--selftest-probecoords",
            "--selftest-scene-null",
            "--selftest-error-census",
            "--selftest-decode-compat",
            "--selftest-useitems-null",
            "--selftest-mousetimer",
            "--selftest-shared-state",
            "--selftest-loadmetrics",
            "--selftest-leftworld-gate",
            "--selftest-recv-null-context",
            "--selftest-selchr-relogin",
            "--selftest-notifyevent-race",
            "--selftest-mem-gauge",
            "--selftest-inworld-mem",
        };

        public static int Run()
        {
            int failed = 0;

            // D1 已知 24 个入口仍可精确分派。
            foreach (string name in KnownSelfTestNames)
            {
                Func<int> run = Program.FindSelfTest(name);
                bool ok = run != null && run.Method != null && run.Method.Name == "Run";
                Check(ref failed, ok, "D1 known entry dispatchable", name);
            }

            // D2 未登记/拼错/大小写不符 ⇒ 必拒（fail-fast，绝不进 StartAsync）。
            string[] mustReject =
            {
                "--selftest-bogus",
                "--selftest-",
                "--selftest-attackrol",           // 少一个字母
                "--SELFTEST-BOGUS",               // 大写形态的未登记名（前缀判定必须大小写不敏感）
                "--Selftest-Bogus",               // 混合大小写形态
                "--SELFTEST-",                    // 大写前缀本身
                "--selftest-AttackRole",          // 大小写不符的已登记名：名字匹配逐字精确，仍拒
                "--selftest-recv-null",           // 真名前缀但不是登记名
                "--selftest-dispatchx",           // 本入口名字多一个字母
            };
            foreach (string arg in mustReject)
            {
                Check(ref failed, Program.WouldRejectSelfTestArgs(new[] { arg }),
                    "D2 unregistered must be rejected", arg);
                Check(ref failed, Program.FindSelfTest(arg) == null,
                    "D2 unregistered must not resolve", arg);
            }

            // D3 非自检参数不受影响（无参/普通参数照旧起服务）。
            string[][] notSelfTest =
            {
                new string[0],
                new[] { "--port" },
                new[] { "--port", "6000" },
                new[] { "run" },
            };
            foreach (string[] argv in notSelfTest)
            {
                Check(ref failed, !Program.IsSelfTestArg(argv),
                    "D3 non-selftest arg is not a selftest arg", string.Join(" ", argv));
                Check(ref failed, !Program.WouldRejectSelfTestArgs(argv),
                    "D3 non-selftest arg must not be rejected", string.Join(" ", argv));
                Check(ref failed, argv.Length == 0 || Program.FindSelfTest(argv[0]) == null,
                    "D3 non-selftest arg resolves to no entry", string.Join(" ", argv));
            }

            // D5 前缀判定大小写不敏感（任意大小写都进分派），但名字匹配仍逐字精确 ⇒ 换大小写的
            // 已登记名按未登记拒绝（usage+rc2），不会落到 StartAsync。
            string[] caseVariants =
            {
                "--SELFTEST-ATTACKROLE",
                "--Selftest-MouseTimer",
                "--SELFTEST-DISPATCH",
            };
            foreach (string arg in caseVariants)
            {
                Check(ref failed, Program.IsSelfTestArg(new[] { arg }),
                    "D5 case variant enters dispatch", arg);
                Check(ref failed, Program.FindSelfTest(arg) == null,
                    "D5 case variant does not resolve (name match is Ordinal)", arg);
                Check(ref failed, Program.WouldRejectSelfTestArgs(new[] { arg }),
                    "D5 case variant is rejected with usage+exit 2", arg);
            }

            // D4 登记表自洽：24 个既有 + 本牙，全部带前缀、无重名、每项有 Run 委托。
            var seen = new HashSet<string>(StringComparer.Ordinal);
            foreach (var st in Program.SelfTests)
            {
                bool ok = st.Name != null && st.Name.StartsWith("--selftest-", StringComparison.Ordinal)
                          && st.Run != null && seen.Add(st.Name);
                Check(ref failed, ok, "D4 registry entry valid & unique", st.Name ?? "<null>");
            }
            Check(ref failed, Program.SelfTests.Length == KnownSelfTestNames.Length + 1,
                "D4 registry size == 24 known + dispatch",
                $"got {Program.SelfTests.Length}, want {KnownSelfTestNames.Length + 1}");
            Check(ref failed, Program.FindSelfTest("--selftest-dispatch") != null,
                "D4 dispatch selftest itself is registered", "--selftest-dispatch");

            Console.WriteLine(failed == 0
                ? $"DISPATCH SELFTEST PASS: D1 {KnownSelfTestNames.Length} 个既有入口仍可精确分派；D2 未登记/拼错/真名前缀（含大写出入）均拒；D3 非自检参数不受影响；D4 登记表 {Program.SelfTests.Length} 条自洽；D5 前缀大小写不敏感、名字匹配仍逐字精确"
                : $"DISPATCH SELFTEST FAIL: {failed} 项不符（见上方 RED 行）");
            return failed == 0 ? 0 : 1;
        }

        private static void Check(ref int failed, bool ok, string name, string detail)
        {
            if (ok)
            {
                Console.WriteLine($"DISPATCH PASS {name} {detail}");
            }
            else
            {
                Console.WriteLine($"DISPATCH FAIL {name} {detail}");
                failed++;
            }
        }
    }
}
