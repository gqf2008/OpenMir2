﻿using OpenMir2;

namespace M2Server.Monster
{
    /// <summary>
    /// 卡 openmir2-negativetick-family-fix-d24：怪物侧负 TickCount 自锁族站点谓词。
    ///
    /// 背景：`HUtil32.GetTickCount()` = `Environment.TickCount`（int32 开机毫秒），本机 uptime
    /// &gt; 2^31 ms 后为负。凡「tick 字段初值 0 + 差值门」且该字段可能仍为 0 的站点，负钟下
    /// 差值恒负 ⇒ `&gt;` 型门恒假（自锁）/ `&lt;=` 型门恒真（永不刷新）。修法与 D-23 同口径：
    /// **0 视为「从未发生」哨兵**，其余按 int32 未检查回绕差值判定；正 tick 下与原表达式逐字等价。
    ///
    /// 本类集中放置**站点谓词**，使每条口都有可直接驱动的单测（`HUtil32._tickOverride` 时钟接缝）；
    /// 生产站点只做一行替换，不再内联原表达式。
    /// </summary>
    public static class MonsterTickGate
    {
        /// <summary>
        /// `MonsterObject.UpdateMonsterVisible` 的节流门：原 `(now - SearchTick) <= SearchTime` 则 return。
        /// `!ElapsedBeyond` ⇔ `last != 0 &amp;&amp; delta &lt;= interval`，与原 `&lt;=` 逐字等价；
        /// 0（从未刷新，如 ExplosionSpider/SpiderHouseMonster 构造期显式清零）⇒ 不节流。
        /// </summary>
        public static bool SearchThrottled(int searchTick, int searchTime)
        {
            return !TickGate.ElapsedBeyond(HUtil32.GetTickCount(), searchTick, searchTime);
        }

        /// <summary>
        /// `MonsterObject.CheckRoyalty` 的叛变线：原 `now &gt; MasterRoyaltyTick`。
        /// 0 是显式「立刻叛变」标记（SpiritMutinyTick 生效时置 0），与正 tick 下 `now &gt; 0` 等价。
        /// </summary>
        public static bool RoyaltyDeadlineReached(int royaltyTick)
        {
            return royaltyTick == 0 || HUtil32.GetTickCount() > royaltyTick;
        }

        /// <summary>
        /// `MonsterObject.CheckRoyalty` 的入魔 12h 判死：原 `MasterTick &gt; 0` 守卫 + `(now - MasterTick) &gt; 12h`。
        /// 负钟下 `MasterTick` 被写成负值，`&gt; 0` 守卫误判「未设」⇒ 判死永不触发；改 `!= 0` + 回绕差值。
        /// </summary>
        public static bool SlaveTamedTimeout(int masterTick)
        {
            return masterTick != 0 && TickGate.ElapsedBeyond(HUtil32.GetTickCount(), masterTick, 12 * 60 * 60 * 1000);
        }

        /// <summary>`BaseObject.Run` 目标焦点超时清理：原 `(now - TargetFocusTick) &gt; interval`。</summary>
        public static bool TargetFocusExpired(int focusTick, int interval)
        {
            return TickGate.ElapsedBeyond(HUtil32.GetTickCount(), focusTick, interval);
        }

        /// <summary>`BaseObject.Run` 开血条超时关闭：原 `(now - ShowHpTick) &gt; ShowHpInterval`。</summary>
        public static bool ShowHpExpired(int showHpTick, int interval)
        {
            return TickGate.ElapsedBeyond(HUtil32.GetTickCount(), showHpTick, interval);
        }

        /// <summary>`ElfWarriorMonster.Run` 无目标 60s 缩回：原 `(now - DigDownTick) &gt; 6 * 10 * 1000`。</summary>
        public static bool DigDownDue(int digDownTick)
        {
            return TickGate.ElapsedBeyond(HUtil32.GetTickCount(), digDownTick, 6 * 10 * 1000);
        }

        /// <summary>`SandMobObject.Run` 现身低血 3s 缩回：原 `(now - _mDwAppearStart) &gt; 3000`。</summary>
        public static bool AppearStartDue(int appearStart)
        {
            return TickGate.ElapsedBeyond(HUtil32.GetTickCount(), appearStart, 3000);
        }

        /// <summary>`RunAway.Run` 逃跑 5s 节拍：原 `(now - time1) &gt; 5000`（time1 为每次 Run 的局部 0）。</summary>
        public static bool RunDelayDue(int runTick)
        {
            return TickGate.ElapsedBeyond(HUtil32.GetTickCount(), runTick, 5000);
        }
    }
}
