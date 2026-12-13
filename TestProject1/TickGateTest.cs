using NUnit.Framework;
using OpenMir2;

namespace GameSrvTest;

/// <summary>
/// 卡 `openmir2-negativetick-family-fix` 的三条红牙（C# 侧 seam：纯函数 + `HUtil32._tickOverride`）。
///
/// 背景：`Environment.TickCount` 是 int32 开机毫秒，uptime &gt; 2^31 ms 后为负（本机 2026-12-02
/// 04:41:37 起）。原「初值 0 + 差值门 + 唯一写点在门内」的自锁形态已由 643 仪器件证实；修法统一为
/// **0=unset 哨兵**（`TickGate`）。
/// </summary>
[TestFixture]
public class TickGateTest
{
    /// <summary>牙 a：负 tick + last=0（从未发生）⇒ 过门；`&lt;` 型不得拦截。</summary>
    [Test]
    public void NegativeTick_UnsetLast_AllowsFirstUse()
    {
        const int now = -1_143_801_328; // 2026-12-13 本机实测 Environment.TickCount
        Assert.That(TickGate.ElapsedBeyond(now, 0, 1000), Is.True, "负钟 + last=0 ⇒ 必须放行");
        Assert.That(TickGate.WithinInterval(now, 0, 3000), Is.False, "< 型：last=0 不得判窗内");
        // 对照：原表达式（自锁形态）在同样输入下恒假/恒真
        Assert.That(unchecked(now - 0) > 1000, Is.False, "原 > 型表达式在负钟下恒假");
        Assert.That(unchecked(now - 0) < 3000, Is.True, "原 < 型表达式在负钟下恒真");
    }

    /// <summary>牙 b：正 tick 行为逐字不变（首用必过；窗内第二次被拦；过窗放行；严格边界）。</summary>
    [Test]
    public void PositiveTick_OriginalBehaviorUnchanged()
    {
        // 首点/首查：last=0，正 tick 下原表达式早已过门 ⇒ 修后同
        Assert.That(TickGate.ElapsedBeyond(50_000, 0, 10_000), Is.True);
        // 窗内第二次：now-last = 5000 ≤ 10000 ⇒ 拦（严格 >）
        Assert.That(TickGate.ElapsedBeyond(55_000, 50_000, 10_000), Is.False);
        // 恰好等于窗：仍拦；多 1ms 才放
        Assert.That(TickGate.ElapsedBeyond(60_000, 50_000, 10_000), Is.False);
        Assert.That(TickGate.ElapsedBeyond(60_001, 50_000, 10_000), Is.True);
        // < 型：窗内拦、窗外放
        Assert.That(TickGate.WithinInterval(51_000, 50_000, 3000), Is.True);
        Assert.That(TickGate.WithinInterval(52_999, 50_000, 3000), Is.True, "δ到窗：拦");
        Assert.That(TickGate.WithinInterval(53_000, 50_000, 3000), Is.False, "严格 <：等于窗已放行");
        Assert.That(TickGate.WithinInterval(53_001, 50_000, 3000), Is.False);
    }

    /// <summary>牙 c：跨 2^31 符号边界时差值按 int32 回绕为真实小正（不翻转成巨值）。</summary>
    [Test]
    public void CrossSignBoundary_DeltaIsSmallPositive()
    {
        const int last = int.MaxValue - 500; // 转负前 500ms（uptime = 2^31-501）
        const int now = int.MinValue + 499;  // 转负后 499ms（uptime = 2^31+499）
        Assert.That(unchecked(now - last), Is.EqualTo(1000), "回绕后差值 = 真实经过 1000ms");
        Assert.That(TickGate.ElapsedBeyond(now, last, 1000), Is.False, "恰好 1000ms：严格 > 不通过");
        Assert.That(TickGate.ElapsedBeyond(now, last, 999), Is.True, "999ms 窗：差值小正 ⇒ 通过");
        Assert.That(TickGate.WithinInterval(now, last, 3000), Is.True, "3000ms 窗内：< 型仍拦");
    }

    /// <summary>牙 d（补充）：2^31 边界前一瞬已写正 tick、边后比较不得把"刚刚发生"判成"很久以前"。</summary>
    [Test]
    public void CrossBoundary_DoesNotExplodeToHugeElapsed()
    {
        const int last = int.MaxValue;   // 边界前 0ms
        const int now = int.MinValue;    // 边界后 0ms
        Assert.That(unchecked(now - last), Is.EqualTo(1), "跨边界 1ms ⇒ 差值 1（不炸成负巨值）");
        Assert.That(TickGate.ElapsedBeyond(now, last, 1000), Is.False);
    }
}
