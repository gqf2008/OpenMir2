﻿using NUnit.Framework;
using OpenMir2;
using M2Server.Monster;
using M2Server.Monster.Monsters;
using SystemModule;
using System.Reflection;

namespace GameSrvTest;

/// <summary>
/// 卡 openmir2-negativetick-family-fix-d24 的怪物侧负 TickCount 族单测。
///
/// 每条站点谓词两条牙：
/// a. **正 tick 等价**：谓词结果与站点原表达式（unchecked 差值）逐一相同；
/// b. **负 tick 不再自锁**：`HUtil32._tickOverride` 注入本机实测负钟，0/已置负值字段不得再恒假/恒真。
/// 另附构造期牙：MonsterObject/ArcherGuard 的 AI tick 字段在构造期已写非零（防「守卫初值 0」误判复发）。
/// </summary>
[TestFixture]
public class MonsterTickGateTest
{
    private const int Neg = -1_143_801_328; // 2026-12-13 本机实测 Environment.TickCount
    private static readonly FieldInfo TickOverride =
        typeof(HUtil32).GetField("_tickOverride", BindingFlags.NonPublic | BindingFlags.Static);

    private object _saved;

    [SetUp]
    public void SetUp()
    {
        _saved = TickOverride.GetValue(null);
        TickOverride.SetValue(null, null);
    }

    [TearDown]
    public void TearDown()
    {
        TickOverride.SetValue(null, _saved);
    }

    private static void SetNow(int now)
    {
        TickOverride.SetValue(null, now);
    }

    /// <summary>SearchThrottled ⇔ 原 `(now - last) <= searchTime`（last != 0）；0 ⇒ 不节流。</summary>
    [Test]
    public void SearchThrottled_PositiveEquivalent_NegativeUnsetNotThrottled()
    {
        const int searchTime = 3000;
        var positiveCases = new[] { 0, 48_000, 49_999, 50_000, 53_000, 53_001 };
        foreach (int last in positiveCases)
        {
            SetNow(50_000);
            bool original = unchecked(50_000 - last) <= searchTime;
            Assert.That(MonsterTickGate.SearchThrottled(last, searchTime), Is.EqualTo(original), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.SearchThrottled(0, searchTime), Is.False, "从未刷新 ⇒ 必须放行");
        Assert.That(unchecked(Neg - 0) <= searchTime, Is.True, "对照：原 `<=` 在负钟下恒真（永不刷新）");
        Assert.That(MonsterTickGate.SearchThrottled(Neg - 1000, searchTime), Is.True, "负钟已刷 1s ⇒ 仍节流");
        Assert.That(MonsterTickGate.SearchThrottled(Neg - 5000, searchTime), Is.False, "负钟已刷 5s ⇒ 放行");
    }

    /// <summary>RoyaltyDeadlineReached ⇔ 原 `now > royaltyTick`；0 = 显式立刻叛变。</summary>
    [Test]
    public void RoyaltyDeadline_PositiveEquivalent_NegativeUnsetFires()
    {
        SetNow(50_000);
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(0), Is.EqualTo(50_000 > 0));
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(49_999), Is.True);
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(50_001), Is.False);
        SetNow(Neg);
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(0), Is.True, "0=立刻叛变（原 now>0 在负钟下漏）");
        Assert.That(Neg > 0, Is.False, "对照：原 `now > 0` 在负钟下恒假");
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(Neg - 1), Is.True);
        Assert.That(MonsterTickGate.RoyaltyDeadlineReached(Neg + 1), Is.False);
    }

    /// <summary>SlaveTamedTimeout ⇔ `MasterTick > 0 && (now - MasterTick) > 12h`；负值非 0 也要判。</summary>
    [Test]
    public void SlaveTamedTimeout_PositiveEquivalent_NegativeSetFires()
    {
        const int TwelveHours = 12 * 60 * 60 * 1000;
        SetNow(50_000_000);
        Assert.That(MonsterTickGate.SlaveTamedTimeout(0), Is.EqualTo(false), "0=未设 ⇒ 不判死（原守卫跳过）");
        Assert.That(MonsterTickGate.SlaveTamedTimeout(50_000_000 - TwelveHours), Is.EqualTo(false), "恰好 12h：严格 > 不放行");
        Assert.That(MonsterTickGate.SlaveTamedTimeout(50_000_000 - TwelveHours - 1), Is.True);
        SetNow(Neg);
        Assert.That(MonsterTickGate.SlaveTamedTimeout(Neg - TwelveHours - 1), Is.True, "负钟已置负值 ⇒ 按回绕差值判死");
        Assert.That(Neg - TwelveHours - 1 > 0, Is.False, "对照：原 `MasterTick > 0` 守卫在负钟下误判未设");
        Assert.That(MonsterTickGate.SlaveTamedTimeout(0), Is.False);
    }

    /// <summary>TargetFocusExpired ⇔ 原 `(now - focusTick) > 30000`。</summary>
    [Test]
    public void TargetFocusExpired_PositiveEquivalent_NegativeUnsetExpires()
    {
        const int interval = 30000;
        foreach (int last in new[] { 0, 20_000, 19_999, 19_998 })
        {
            SetNow(50_000);
            Assert.That(MonsterTickGate.TargetFocusExpired(last, interval),
                Is.EqualTo(unchecked(50_000 - last) > interval), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.TargetFocusExpired(0, interval), Is.True, "0=从未聚焦 ⇒ 清理（正 tick 同）");
        Assert.That(unchecked(Neg - 0) > interval, Is.False, "对照：原 `>` 在负钟下恒假");
        Assert.That(MonsterTickGate.TargetFocusExpired(Neg - 1000, interval), Is.False);
    }

    /// <summary>ShowHpExpired ⇔ 原 `(now - ShowHpTick) > ShowHpInterval`。</summary>
    [Test]
    public void ShowHpExpired_PositiveEquivalent_NegativeUnsetExpires()
    {
        const int interval = 5000;
        foreach (int last in new[] { 0, 45_000, 44_999 })
        {
            SetNow(50_000);
            Assert.That(MonsterTickGate.ShowHpExpired(last, interval),
                Is.EqualTo(unchecked(50_000 - last) > interval), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.ShowHpExpired(0, interval), Is.True);
        Assert.That(unchecked(Neg - 0) > interval, Is.False, "对照：原 `>` 在负钟下恒假");
        Assert.That(MonsterTickGate.ShowHpExpired(Neg - 1000, interval), Is.False);
    }

    /// <summary>DigDownDue ⇔ 原 `(now - DigDownTick) > 60000`。</summary>
    [Test]
    public void DigDownDue_PositiveEquivalent_NegativeUnsetDue()
    {
        foreach (int last in new[] { 0, 40_000, 39_999 })
        {
            SetNow(100_000);
            Assert.That(MonsterTickGate.DigDownDue(last),
                Is.EqualTo(unchecked(100_000 - last) > 60_000), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.DigDownDue(0), Is.True);
        Assert.That(unchecked(Neg - 0) > 60_000, Is.False, "对照：原 `>` 在负钟下恒假");
        Assert.That(MonsterTickGate.DigDownDue(Neg - 1000), Is.False);
    }

    /// <summary>AppearStartDue ⇔ 原 `(now - _mDwAppearStart) > 3000`。</summary>
    [Test]
    public void AppearStartDue_PositiveEquivalent_NegativeUnsetDue()
    {
        foreach (int last in new[] { 0, 47_000, 46_999 })
        {
            SetNow(50_000);
            Assert.That(MonsterTickGate.AppearStartDue(last),
                Is.EqualTo(unchecked(50_000 - last) > 3000), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.AppearStartDue(0), Is.True);
        Assert.That(unchecked(Neg - 0) > 3000, Is.False, "对照：原 `>` 在负钟下恒假");
        Assert.That(MonsterTickGate.AppearStartDue(Neg - 1000), Is.False);
    }

    /// <summary>RunDelayDue ⇔ 原 `(now - time1) > 5000`（局部 0）。</summary>
    [Test]
    public void RunDelayDue_PositiveEquivalent_NegativeUnsetDue()
    {
        foreach (int last in new[] { 0, 44_999, 45_000 })
        {
            SetNow(50_000);
            Assert.That(MonsterTickGate.RunDelayDue(last),
                Is.EqualTo(unchecked(50_000 - last) > 5000), "last=" + last);
        }
        SetNow(Neg);
        Assert.That(MonsterTickGate.RunDelayDue(0), Is.True);
        Assert.That(unchecked(Neg - 0) > 5000, Is.False, "对照：原 `>` 在负钟下恒假");
        Assert.That(MonsterTickGate.RunDelayDue(Neg - 1000), Is.False);
    }

    /// <summary>
    /// 构造期牙（D-24 归因订正）：MonsterObject/ArcherGuard 均经 AnimalObject 构造器把
    /// AttackTick/WalkTick/SearchEnemyTick/WalkWaitTick 写成「负钟时刻 - 0..3000ms」，运行门
    /// 在负钟下照常可过。若有人删掉这些初始化，本牙红。
    /// </summary>
    [Test]
    public void MonsterConstructors_InitializeAiTickFields_UnderNegativeClock()
    {
        var savedLogger = LogService.Logger;
        LogService.Logger = new Serilog.LoggerConfiguration().CreateLogger();
        System.Text.Encoding.RegisterProvider(System.Text.CodePagesEncodingProvider.Instance);
        try
        {
            SystemShare.ActorMgr = new ActorMgr();
            SetNow(Neg);

            var guard = new ArcherGuard();
        Assert.That(guard.WalkTick, Is.Not.Zero, "ArcherGuard.WalkTick 构造期已初始化");
        Assert.That(guard.AttackTick, Is.Not.Zero, "ArcherGuard.AttackTick 构造期已初始化");

        var monster = new MonsterObject();
        Assert.That(monster.WalkTick, Is.Not.Zero);
        Assert.That(monster.AttackTick, Is.Not.Zero);

        SetNow(Neg + 3000);
        Assert.That(TickGate.ElapsedBeyond(HUtil32.GetTickCount(), guard.WalkTick, guard.WalkSpeed), Is.True,
            "负钟下 3s 后守卫步行门可过（不自锁）");
        Assert.That(TickGate.ElapsedBeyond(HUtil32.GetTickCount(), guard.AttackTick, guard.NextHitTime), Is.True,
            "负钟下 3s 后守卫攻击门可过（不自锁）");
        }
        finally
        {
            LogService.Logger = savedLogger;
        }
    }
}
