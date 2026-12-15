using BotSrv.Player;
using OpenMir2;
using Serilog;
using System;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-selchr-relogin-valid-reset`：churn 重登卡死的装置侧根因牙（不启动服务/不连端口）。
    ///
    /// 根因（openmir2-1d 2026-12-10 定位，证据链见 E:/UserTemp/relogin-diag-20261210/relogin-locate-20261210.md）：
    /// `ClearChrs` 只清角色名不清 `Valid` ⇒ 重登第二次 SM_QUERYCHR 后 0 号槽 stale-valid，解析出的角色
    /// 被放进 1 号槽，而发送读 0 号槽（空名）⇒ `SendSelChr("")` 静默 return ⇒ 重登干等 30s 超时。
    ///
    /// 牙用真实 `SelectChrScene`（socket 未连：SendSocket 只打 WRN、不发字节）+ 真实 520 body
    /// （`EDCode.EncodeString` 往返）驱动 `ClientGetReceiveChrs`，观测量 = `RobotClient.ChrName`
    /// （`SendSelChr` 发送前先置位）：
    ///   S1 首登：收 520 ⇒ 选中服务端 `*` 标记的角色；
    ///   S2 重登：复位观测值后再收同一 520 ⇒ 仍须选中（**红臂 = 删 ClearChrs 的 Valid 复位，S2 必红**）；
    ///   S3 负臂：空 body ⇒ 不发 CM_SELCHR，改走建角支（NotifyEvent=NewChr 已排）；
    ///   S4 2 角色：`*` 标在第 2 个角色 ⇒ 从 1 号槽选中（select 与落槽同源，不得错位到 0 号槽）。
    ///
    /// 入口：`BotSrv.exe --selftest-selchr-relogin`（PASS ⇒ exit 0，任一用例不符 ⇒ exit 1）。
    /// </summary>
    internal static class SelChrReloginSelfCheck
    {
        public static int Run()
        {
            // 自检不起 AppServer：初始化最小 logger（与 ProbeCoordsSelfCheck 同法），
            // 否则 SendSelChr/SendSocket 的 LogService 调用会 NRE。
            LogService.Logger = new LoggerConfiguration().CreateLogger();

            int failed = 0;

            // 与生产同构：RobotPlayer 构造时自带 SelectChrScene（socket 不 Connect）。
            var robot = new RobotPlayer { LoginId = "selchr0", ChrName = string.Empty };
            var scene = robot.SelectChrScene;
            string oneChar = EDCode.EncodeString("tchurn0/0/0/7/0/");

            // S1 首登。
            scene.ClientGetReceiveChrs(oneChar);
            Check(ref failed, robot.ChrName == "tchurn0",
                "S1 first 520 selects the server-marked char", robot.ChrName);

            // S2 重登：观测值复位后再收同一 520。红臂（ClearChrs 不复位 Valid）下
            // 0 号槽 stale-valid ⇒ AddChr 拒绝落槽 ⇒ 发送读空名早退 ⇒ ChrName 仍为空。
            robot.ChrName = string.Empty;
            scene.ClientGetReceiveChrs(oneChar);
            Check(ref failed, robot.ChrName == "tchurn0",
                "S2 relogin: second 520 after ClearChrs must still select (Valid reset)", robot.ChrName);

            // S3 负臂：空 body ⇒ 建角色支，不得发 CM_SELCHR。
            robot.ChrName = string.Empty;
            scene.ClientGetReceiveChrs(string.Empty);
            Check(ref failed, robot.ChrName == string.Empty,
                "S3 empty body must not select", robot.ChrName);
            bool pendingNewChr = scene.HasPendingNotifyForTest();
            Check(ref failed, pendingNewChr,
                "S3 empty body schedules NewChr", pendingNewChr ? "set" : "<null>");

            // S4 2 角色：`*` 在第 2 个 ⇒ 1 号槽被选中（旧实现只解析第 1 个 ⇒ 选 tchurn0 必红）。
            robot.ChrName = string.Empty;
            scene.ClientGetReceiveChrs(EDCode.EncodeString("tchurn0/0/0/7/0/*tchurn1/0/0/9/1/"));
            Check(ref failed, robot.ChrName == "tchurn1",
                "S4 two chars: starred index stored & selected from the same slot", robot.ChrName);

            Console.WriteLine(failed == 0
                ? "SELCHR_RELOGIN SELFTEST PASS: S1 首登选中 / S2 重登仍选中（ClearChrs 复位 Valid）/ S3 空 body 走建角支 / S4 2 角色 select 与落槽同源"
                : $"SELCHR_RELOGIN SELFTEST FAIL: {failed} 项不符（见上方 RED 行）");
            return failed == 0 ? 0 : 1;
        }

        private static void Check(ref int failed, bool ok, string name, string detail)
        {
            if (ok)
            {
                Console.WriteLine($"SELCHR_RELOGIN PASS {name} [{detail}]");
            }
            else
            {
                Console.WriteLine($"SELCHR_RELOGIN FAIL {name} [{detail}]");
                failed++;
            }
        }
    }
}
