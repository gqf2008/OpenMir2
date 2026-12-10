using System;
using BotSrv.Objects;
using OpenMir2.Enums;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-attacker-no-target-positioning` 的离线牙（不连端口/不起栈）。
    ///
    /// 入口：`BotSrv.exe --selftest-attacktarget`（PASS ⇒ exit 0，任一不符 ⇒ exit 1）。
    /// 用例对应卡面牙：
    /// ①「目标在邻格」⇒ Decision=Attack 且 dir 指向该邻格（= CM_HIT 会打在怪身上，必杀路径）；
    /// ②「目标不存在」⇒ Decision=Wait（本拍不发送任何帧 ⇒ 不出击杀日志）；
    /// ③ 邻格是玩家/商人/死怪 ⇒ Wait；视野远处有怪 ⇒ Seek（走一步朝目标）。
    /// </summary>
    internal static class AttackerTargetSelfCheck
    {
        private static Actor Mon(int id, short x, short y, byte race = ActorRace.Monster)
        {
            return new Actor(null) { RecogId = id, CurrX = x, CurrY = y, Race = race, Death = false, DelActor = false };
        }

        public static int Run()
        {
            int failed = 0;
            Action<string, bool, string> check = (name, ok, detail) =>
            {
                if (!ok) { failed++; }
                Console.WriteLine($"ATTACKTARGET {(ok ? "PASS" : "FAIL")} {name} {detail}");
            };

            const int selfId = 1000;
            short sx = 256, sy = 572;

            // ① 邻格有怪（正右）⇒ Attack dir=2
            var d = AttackerTarget.DecideNext(new[] { Mon(1, (short)(sx + 1), sy) }, selfId, sx, sy);
            check("adjacent_right_attack", d.Kind == AttackerTarget.ActionKind.Attack && d.Dir == 2 && d.Target != null && d.Target.RecogId == 1,
                $"kind={d.Kind} dir={d.Dir}");

            // ① 邻格有怪（左上）⇒ Attack dir=7
            d = AttackerTarget.DecideNext(new[] { Mon(2, (short)(sx - 1), (short)(sy - 1)) }, selfId, sx, sy);
            check("adjacent_upleft_attack", d.Kind == AttackerTarget.ActionKind.Attack && d.Dir == 7, $"kind={d.Kind} dir={d.Dir}");

            // ② 无目标 ⇒ Wait（不发帧）
            d = AttackerTarget.DecideNext(new Actor[0], selfId, sx, sy);
            check("no_target_wait", d.Kind == AttackerTarget.ActionKind.Wait, $"kind={d.Kind}");

            // ② 邻格是玩家（Race=0）⇒ Wait
            d = AttackerTarget.DecideNext(new[] { Mon(3, (short)(sx + 1), sy, ActorRace.Play) }, selfId, sx, sy);
            check("adjacent_player_wait", d.Kind == AttackerTarget.ActionKind.Wait, $"kind={d.Kind}");

            // ② 邻格是商人（Race=50）⇒ Wait
            d = AttackerTarget.DecideNext(new[] { Mon(4, (short)(sx - 1), sy, ActorRace.Merchant) }, selfId, sx, sy);
            check("adjacent_merchant_wait", d.Kind == AttackerTarget.ActionKind.Wait, $"kind={d.Kind}");

            // ② 邻格死怪 ⇒ Wait
            var dead = Mon(5, (short)(sx + 1), sy);
            dead.Death = true;
            d = AttackerTarget.DecideNext(new[] { dead }, selfId, sx, sy);
            check("adjacent_dead_wait", d.Kind == AttackerTarget.ActionKind.Wait, $"kind={d.Kind}");

            // ③ 视野远处（+3,0）⇒ Seek dir=2 Step=(sx+1,sy)
            d = AttackerTarget.DecideNext(new[] { Mon(6, (short)(sx + 3), sy) }, selfId, sx, sy);
            check("far_seek_right", d.Kind == AttackerTarget.ActionKind.Seek && d.Dir == 2 && d.StepX == sx + 1 && d.StepY == sy,
                $"kind={d.Kind} dir={d.Dir} step=({d.StepX},{d.StepY})");

            // ③ 远处斜向（-2,+2）⇒ Seek dir=5 Step=(sx-1,sy+1)
            d = AttackerTarget.DecideNext(new[] { Mon(7, (short)(sx - 2), (short)(sy + 2)) }, selfId, sx, sy);
            check("far_seek_downleft", d.Kind == AttackerTarget.ActionKind.Seek && d.Dir == 5 && d.StepX == sx - 1 && d.StepY == sy + 1,
                $"kind={d.Kind} dir={d.Dir} step=({d.StepX},{d.StepY})");

            // 邻格优先：远处近怪 + 邻格怪 ⇒ Attack
            d = AttackerTarget.DecideNext(new[] { Mon(8, (short)(sx + 2), sy), Mon(9, sx, (short)(sy - 1)) }, selfId, sx, sy);
            check("adjacent_beats_far", d.Kind == AttackerTarget.ActionKind.Attack && d.Dir == 0, $"kind={d.Kind} dir={d.Dir}");

            // 最近者优先：距离 3 与距离 2 两只 ⇒ Seek 朝距离 2 那只
            d = AttackerTarget.DecideNext(new[] { Mon(10, (short)(sx + 3), sy), Mon(11, sx, (short)(sy + 2)) }, selfId, sx, sy);
            check("nearest_seek", d.Kind == AttackerTarget.ActionKind.Seek && d.Dir == 4, $"kind={d.Kind} dir={d.Dir}");

            // 自己不是目标（RecogId == selfId）
            d = AttackerTarget.DecideNext(new[] { Mon(selfId, (short)(sx + 1), sy) }, selfId, sx, sy);
            check("self_ignored", d.Kind == AttackerTarget.ActionKind.Wait, $"kind={d.Kind}");

            // 族判定表：80/100/125 是怪；0/10/11/50/55/60/110/111/112/254 不是
            check("race_monster", AttackerTarget.IsHostileMonster(80) && AttackerTarget.IsHostileMonster(100) && AttackerTarget.IsHostileMonster(125), "");
            check("race_not_monster",
                !AttackerTarget.IsHostileMonster(ActorRace.Play) && !AttackerTarget.IsHostileMonster(ActorRace.NPC)
                && !AttackerTarget.IsHostileMonster(ActorRace.Guard) && !AttackerTarget.IsHostileMonster(ActorRace.Merchant)
                && !AttackerTarget.IsHostileMonster(ActorRace.Exercise) && !AttackerTarget.IsHostileMonster(ActorRace.PlayClone)
                && !AttackerTarget.IsHostileMonster(ActorRace.SabukDoor) && !AttackerTarget.IsHostileMonster(ActorRace.SabukWall)
                && !AttackerTarget.IsHostileMonster(ActorRace.ArcherGuard) && !AttackerTarget.IsHostileMonster(ActorRace.SlaveMonster), "");

            // 8 向位移 ↔ dir 往返
            bool roundtrip = true;
            for (int dir = 0; dir < 8; dir++)
            {
                AttackerTarget.Step(dir, out int dx, out int dy);
                roundtrip &= AttackerTarget.DirFromDelta(dx, dy) == dir;
            }
            check("dir_roundtrip", roundtrip, "");

            Console.WriteLine(failed == 0 ? "ATTACKTARGET SELFTEST GREEN" : $"ATTACKTARGET SELFTEST RED ({failed} failed)");
            return failed == 0 ? 0 : 1;
        }
    }
}
