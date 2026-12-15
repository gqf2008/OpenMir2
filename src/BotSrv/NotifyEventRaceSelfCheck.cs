using BotSrv.Scenes;
using System;
using System.Threading;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-notifyevent-race`：`SceneBase.DoNotifyEvent` 回调清空竞态根修的离线牙
    /// （不启动服务/不连端口/无 sleep 依赖）。
    ///
    /// 根因：旧 `DoNotifyEvent` 先同步调用 `NotifyEvent()` 再 `NotifyEvent = null`；当回调
    /// （如 `SendQueryChr`）执行期间收包线程快速回包并 `SetNotifyEvent(NewChr, 1000)` 时，
    /// 返回后的 `NotifyEvent = null` 会把新排事件清掉，假人永久停在选角场景。
    /// 修法：`_notifySync` 锁内到期检查+先摘除，锁外调用回调；tick 比较用回绕安全 helper。
    ///
    /// 覆盖：
    ///   T1 重入竞态（确定性复现根因；旧序/去掉先摘除必红）；
    ///   T2 单事件正常路径（到期触发一次即清空；未到期保留；ClearNotifyEvent 清空）；
    ///   T3 跨线程压力（可选不阻断，但本实现用确定性同步确保不 flaky）；
    ///   T4 NotifyEventTickUtil 回绕矩阵（正钟/负钟/跨 int32 wrap）；
    ///   T5 既有自检回归（selchr-relogin S3 / dispatch / 未登记前缀拒绝）。
    ///
    /// 入口：`BotSrv.exe --selftest-notifyevent-race`（PASS ⇒ exit 0，任一用例不符 ⇒ exit 1）。
    /// </summary>
    internal static class NotifyEventRaceSelfCheck
    {
        private sealed class TestScene : SceneBase
        {
            public TestScene() : base(SceneType.Login, null)
            {
            }

            public void SetForTest(Action ev, int nTime) => SetNotifyEvent(ev, nTime);
            public void ClearForTest() => ClearNotifyEvent();
        }

        public static int Run()
        {
            int failed = 0;

            // T1 重入竞态：回调执行期间新排的事件必须保留，回调返回后不得被清除。
            {
                var scene = new TestScene();
                int firstRan = 0;
                int secondRan = 0;
                Action second = () => secondRan++;
                Action first = null;
                first = () =>
                {
                    firstRan++;
                    scene.SetForTest(second, -1);
                };
                scene.SetForTest(first, -1);
                scene.DoNotifyEvent();
                Check(ref failed, firstRan == 1, "T1 first callback runs once", firstRan.ToString());
                Check(ref failed, scene.HasPendingNotifyForTest(),
                    "T1 reentrant SetNotifyEvent survives callback return", scene.HasPendingNotifyForTest() ? "set" : "<null>");
                scene.DoNotifyEvent();
                Check(ref failed, secondRan == 1, "T1 second callback runs next tick", secondRan.ToString());
                Check(ref failed, !scene.HasPendingNotifyForTest(),
                    "T1 pending cleared after second callback", scene.HasPendingNotifyForTest() ? "set" : "<null>");
            }

            // T2 单事件正常路径。
            {
                var scene = new TestScene();
                int ran = 0;
                Action ev = () => ran++;
                scene.SetForTest(ev, -1);
                scene.DoNotifyEvent();
                Check(ref failed, ran == 1 && !scene.HasPendingNotifyForTest(),
                    "T2 expired event fires once and clears", $"ran={ran} pending={scene.HasPendingNotifyForTest()}");
                scene.DoNotifyEvent();
                Check(ref failed, ran == 1, "T2 cleared event does not fire again", ran.ToString());

                scene.SetForTest(ev, 10000);
                scene.DoNotifyEvent();
                Check(ref failed, ran == 1 && scene.HasPendingNotifyForTest(),
                    "T2 future event waits and stays pending", $"ran={ran} pending={scene.HasPendingNotifyForTest()}");
                scene.ClearForTest();
                Check(ref failed, !scene.HasPendingNotifyForTest(),
                    "T2 ClearNotifyEvent clears pending", scene.HasPendingNotifyForTest() ? "set" : "<null>");
                scene.DoNotifyEvent();
                Check(ref failed, ran == 1, "T2 cleared future event never fires", ran.ToString());
            }

            // T3 跨线程压力：worker 连续排事件，main 连续 DoNotifyEvent；最后一次排的事件不得丢。
            {
                var scene = new TestScene();
                int runs = 0;
                int lastSeen = 0;
                const int N = 2000;
                Action workerEv = () => Interlocked.Increment(ref runs);
                Action lastEv = () =>
                {
                    Interlocked.Increment(ref runs);
                    Interlocked.Exchange(ref lastSeen, 1);
                };
                using (var done = new ManualResetEventSlim(false))
                {
                    var worker = new Thread(() =>
                    {
                        for (int i = 0; i < N - 1; i++)
                        {
                            scene.SetForTest(workerEv, -1);
                        }
                        scene.SetForTest(lastEv, -1);
                        done.Set();
                    });
                    worker.IsBackground = true;
                    worker.Start();
                    while (!done.IsSet)
                    {
                        scene.DoNotifyEvent();
                        Thread.Yield();
                    }
                    worker.Join();
                    for (int i = 0; i < 16 && scene.HasPendingNotifyForTest(); i++)
                    {
                        scene.DoNotifyEvent();
                    }
                    int totalRuns = Volatile.Read(ref runs);
                    int seen = Volatile.Read(ref lastSeen);
                    Check(ref failed, totalRuns > 0 && seen == 1 && !scene.HasPendingNotifyForTest(),
                        "T3 cross-thread last scheduled event observed",
                        $"runs={totalRuns} lastSeen={seen} pending={scene.HasPendingNotifyForTest()}");
                }
            }

            // T4 NotifyEventTickUtil 回绕矩阵。
            {
                int now = 1000;
                int deadline = 1000;
                Check(ref failed, !NotifyEventTickUtil.HasPassed(now, deadline),
                    "T4 now==deadline is not passed", $"{now}/{deadline}");
                Check(ref failed, NotifyEventTickUtil.HasPassed(now + 1, deadline),
                    "T4 now>deadline is passed", $"{now + 1}/{deadline}");
                Check(ref failed, !NotifyEventTickUtil.HasPassed(now - 1, deadline),
                    "T4 now<deadline is not passed", $"{now - 1}/{deadline}");

                int negNow = -1000029000;
                int negDeadline = -1000030000;
                Check(ref failed, NotifyEventTickUtil.HasPassed(negNow, negDeadline),
                    "T4 negative clock now>deadline is passed", $"{negNow}/{negDeadline}");
                Check(ref failed, !NotifyEventTickUtil.HasPassed(negDeadline, negDeadline),
                    "T4 negative clock equal is not passed", $"{negDeadline}/{negDeadline}");

                int wrapNow = int.MinValue + 5;
                int wrapDeadline = int.MaxValue - 5;
                Check(ref failed, NotifyEventTickUtil.HasPassed(wrapNow, wrapDeadline),
                    "T4 wrap around int32 min/max is passed", $"{wrapNow}/{wrapDeadline}");
                Check(ref failed, !NotifyEventTickUtil.HasPassed(wrapDeadline, wrapNow),
                    "T4 wrap reverse is not passed", $"{wrapDeadline}/{wrapNow}");
            }

            // T5 既有自检回归：selchr-relogin S3 改读 bool 后仍绿；dispatch 补 22 known 后绿；
            // 未登记 --selftest-* 仍拒绝。
            {
                Func<int> relogin = Program.FindSelfTest("--selftest-selchr-relogin");
                int reloginRc = relogin != null ? relogin() : 1;
                Check(ref failed, reloginRc == 0, "T5 selchr-relogin selftest passes", reloginRc.ToString());

                Func<int> dispatch = Program.FindSelfTest("--selftest-dispatch");
                int dispatchRc = dispatch != null ? dispatch() : 1;
                Check(ref failed, dispatchRc == 0, "T5 dispatch selftest passes", dispatchRc.ToString());

                Check(ref failed,
                    Program.WouldRejectSelfTestArgs(new[] { "--selftest-not-registered" })
                    && Program.FindSelfTest("--selftest-not-registered") == null,
                    "T5 unregistered selftest is rejected", "--selftest-not-registered");
            }

            Console.WriteLine(failed == 0
                ? "NOTIFYEVENT_RACE SELFTEST PASS: T1 重入保留新事件 / T2 正常到期与清空 / T3 跨线程不丢末事件 / T4 tick 回绕矩阵 / T5 既有自检回归"
                : $"NOTIFYEVENT_RACE SELFTEST FAIL: {failed} 项不符（见上方 FAIL 行）");
            return failed == 0 ? 0 : 1;
        }

        private static void Check(ref int failed, bool ok, string name, string detail)
        {
            if (ok)
            {
                Console.WriteLine($"NOTIFYEVENT_RACE PASS {name} [{detail}]");
            }
            else
            {
                Console.WriteLine($"NOTIFYEVENT_RACE FAIL {name} [{detail}]");
                failed++;
            }
        }
    }
}
