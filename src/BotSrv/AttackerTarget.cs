using System;
using BotSrv.Objects;
using OpenMir2.Enums;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-attacker-no-target-positioning`（P3，测具）：攻击器的**目标选取**纯函数。
    ///
    /// 背景（E2 窗口 wE2-01/wE2-02 证据，game-svr DBG 行逐字）：
    /// `攻击：actor_id=4194972 前方格 (257,572) 无目标 ⇒ 仍按 oracle 抽攻击力（attack_swing）+ 只播动作帧`。
    /// 旧 DropExp/Attack 序列按**固定朝向**对自身前方格盲挥 ⇒ 真机 kills 恒 0，「刷怪→击杀」缺读数。
    ///
    /// 本模块只做判定（不碰 socket/不写日志），供 DropExpSequenceTick 与自检共用：
    /// - **邻格**有活怪 ⇒ `Attack`（CM_HIT 的 Tag 用指向该怪的 8 向 dir；服务端 `GetPoseCreate`
    ///   取前方格，故 Tag 必须指向怪物所在邻格）；
    /// - 邻格无、**视野**（本假人同屏 ActorList）有怪 ⇒ `Seek`（CM_WALK 朝目标走一步）；
    /// - 视野无怪 ⇒ `Wait`（不发送任何帧——“目标不存在不出击杀日志”的判据面）。
    ///
    /// 口径锚：服务端 `CM_HIT` 要求 `Recog == 自己 CurrX/CurrY`（attackwire `at_self`），目标 =
    /// `Tag` 方向的**前方格**首个 `!Ghost && !Death`；所以攻击器必须先贴到邻格并朝目标。
    /// </summary>
    public static class AttackerTarget
    {
        /// <summary>目标动作种类。</summary>
        public enum ActionKind
        {
            /// <summary>无目标：本拍不发任何帧。</summary>
            Wait = 0,
            /// <summary>目标在视野内、不在邻格：朝目标走一步。</summary>
            Seek = 1,
            /// <summary>目标在邻格：发 CM_HIT，Tag 指向目标。</summary>
            Attack = 2,
        }

        /// <summary>一拍的决策。`Dir` 语义随 `Kind`：Attack=命中方向；Seek=走步方向。</summary>
        public struct Decision
        {
            public ActionKind Kind;
            public int Dir;
            public short StepX;
            public short StepY;
            public Actor Target;
        }

        /// <summary>8 向位移（与 `BaseObject.GetFrontPosition` / RobotPlayer 前方格同口径）。</summary>
        public static void Step(int dir, out int dx, out int dy)
        {
            switch (dir)
            {
                case 0: dx = 0; dy = -1; break;
                case 1: dx = 1; dy = -1; break;
                case 2: dx = 1; dy = 0; break;
                case 3: dx = 1; dy = 1; break;
                case 4: dx = 0; dy = 1; break;
                case 5: dx = -1; dy = 1; break;
                case 6: dx = -1; dy = 0; break;
                case 7: dx = -1; dy = -1; break;
                default: dx = 0; dy = 0; break;
            }
        }

        /// <summary>位移 → 8 向 dir；非相邻/零位移 ⇒ -1。</summary>
        public static int DirFromDelta(int dx, int dy)
        {
            if (dx == 0 && dy < 0) return 0;
            if (dx > 0 && dy < 0) return 1;
            if (dx > 0 && dy == 0) return 2;
            if (dx > 0 && dy > 0) return 3;
            if (dx == 0 && dy > 0) return 4;
            if (dx < 0 && dy > 0) return 5;
            if (dx < 0 && dy == 0) return 6;
            if (dx < 0 && dy < 0) return 7;
            return -1;
        }

        /// <summary>怪物族（攻击目标）判定：Race ≥ Monster(80)，排除城门/城墙/守卫弓手/宠物。
        /// 玩家(0)/NPC(10)/守卫(11)/动物与商人(50)/练功师(55)/人型怪(60) 都不是目标。</summary>
        public static bool IsHostileMonster(byte race)
        {
            return race >= ActorRace.Monster
                && race != ActorRace.SabukDoor
                && race != ActorRace.SabukWall
                && race != ActorRace.ArcherGuard
                && race != ActorRace.SlaveMonster;
        }

        /// <summary>活着的攻击目标（同屏表里的 Actor）；死亡/被删的不算。</summary>
        public static bool IsLiveTarget(Actor a)
        {
            return a != null && !a.Death && !a.DelActor && IsHostileMonster(a.Race);
        }

        /// <summary>一拍决策：邻格优先（最近的活怪），其次视野内最近的目标（Seek），否则 Wait。
        /// `selfRecogId` = 本假人 actor id（排除自己）。</summary>
        public static Decision DecideNext(Actor[] actors, int selfRecogId, int sx, int sy)
        {
            var d = new Decision { Kind = ActionKind.Wait, Dir = -1, StepX = (short)sx, StepY = (short)sy, Target = null };
            if (actors == null)
            {
                return d;
            }
            Actor adj = null;
            int adjDist = int.MaxValue;
            Actor far = null;
            int farDist = int.MaxValue;
            for (int i = 0; i < actors.Length; i++)
            {
                Actor a = actors[i];
                if (!IsLiveTarget(a) || a.RecogId == selfRecogId)
                {
                    continue;
                }
                int dx = a.CurrX - sx;
                int dy = a.CurrY - sy;
                int cheb = Math.Max(Math.Abs(dx), Math.Abs(dy));
                if (cheb <= 1)
                {
                    if (cheb < adjDist) { adjDist = cheb; adj = a; }
                }
                int manh = Math.Abs(dx) + Math.Abs(dy);
                if (manh < farDist) { farDist = manh; far = a; }
            }
            if (adj != null)
            {
                d.Kind = ActionKind.Attack;
                d.Dir = DirFromDelta(adj.CurrX - sx, adj.CurrY - sy);
                d.Target = adj;
                return d;
            }
            if (far != null && farDist > 1)
            {
                int dx = Math.Sign(far.CurrX - sx);
                int dy = Math.Sign(far.CurrY - sy);
                int dir = DirFromDelta(dx, dy);
                if (dir >= 0)
                {
                    d.Kind = ActionKind.Seek;
                    d.Dir = dir;
                    d.StepX = (short)(sx + dx);
                    d.StepY = (short)(sy + dy);
                    d.Target = far;
                }
            }
            return d;
        }
    }
}
