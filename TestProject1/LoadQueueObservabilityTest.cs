using System.Collections.Generic;
using GameSrv.Word;
using NUnit.Framework;
using OpenMir2;
using OpenMir2.Data;
using Serilog;

namespace GameSrvTest;

/// <summary>
/// 卡 `openmir2-csharp-loadqueue-window-observability`：
/// ① 删除环（T-339 唯一实现）的 N/Q/删除数/守卫命中与夹具期望一致（正常档）；
/// ② 极端 Q≥⌈N/2⌉+1 形状演练不抛、当档清空（供 removeat 卡 L3 真机取证的同源离线牙）。
/// </summary>
public class LoadQueueObservabilityTest
{
    /// <summary>删除环命中守卫会走 LogService.Warn；单测进程里未初始化 Serilog 时是空引用，这里给个静默 logger。</summary>
    [SetUp]
    public void EnsureLogger()
    {
        LogService.Logger ??= new LoggerConfiguration().MinimumLevel.Fatal().CreateLogger();
    }

    private static List<UserOpenInfo> Table(int n)
    {
        var list = new List<UserOpenInfo>(n);
        for (int i = 0; i < n; i++)
        {
            list.Add(null);
        }
        return list;
    }

    /// <summary>R3 正常档形状 N=1000 / Q=5：按值删的恰是处理集 E0..E4（不是旧环的隔位 0,2,4…）。</summary>
    [Test]
    public void NormalBatchRemovesExactlyTheQueuedValues()
    {
        var list = Table(1000);
        var queue = new List<int> { 0, 1, 2, 3, 4 };
        int removed = WorldServer.ReapLoadPlayList(list, queue, out int guardHits);
        Assert.That(removed, Is.EqualTo(5));
        Assert.That(guardHits, Is.EqualTo(0));
        Assert.That(list.Count, Is.EqualTo(995));
    }

    /// <summary>卡面危险形状 Q≥⌈N/2⌉+1：同一删除环不抛、实删 Q、守卫 0（旧正向环在此必 OOB）。</summary>
    [Test]
    public void ExtremeQnShapeClearsBatchWithoutThrow()
    {
        var cases = new (int n, int q)[] { (2, 2), (4, 3), (990, 990), (1000, 501), (1000, 1000) };
        foreach ((int n, int q) in cases)
        {
            Assert.That(q, Is.GreaterThanOrEqualTo(WorldServer.LoadQueueQnThreshold(n)),
                $"夹具形状不满足 Q≥⌈N/2⌉+1：N={n} Q={q}");
            (bool pass, string detail) = WorldServer.RehearseLoadQueueQn(n, q);
            Assert.That(pass, Is.True, detail);
        }
    }

    /// <summary>越界守卫：命中逐次计数（不吞）、不抛，合法项照删。</summary>
    [Test]
    public void GuardHitsAreCountedAndDoNotThrow()
    {
        var list = Table(3);
        var queue = new List<int> { 5, 1, -1 };
        int removed = WorldServer.ReapLoadPlayList(list, queue, out int guardHits);
        Assert.That(removed, Is.EqualTo(1));
        Assert.That(guardHits, Is.EqualTo(2));
        Assert.That(list.Count, Is.EqualTo(2));
    }

    /// <summary>`MIR2_LOADQUEUE_TEST_QN` 解析两向：合法 `N,Q` 通过；缺项/多项/非数/越界全拒。</summary>
    [Test]
    public void ParseAcceptsValidAndRejectsInvalid()
    {
        Assert.That(WorldServer.TryParseLoadQueueTestQn("990,990", out int n, out int q), Is.True);
        Assert.That(n, Is.EqualTo(990));
        Assert.That(q, Is.EqualTo(990));
        Assert.That(WorldServer.TryParseLoadQueueTestQn(" 8 , 5 ", out n, out q), Is.True);

        Assert.That(WorldServer.TryParseLoadQueueTestQn("", out _, out _), Is.False);
        Assert.That(WorldServer.TryParseLoadQueueTestQn("8", out _, out _), Is.False);
        Assert.That(WorldServer.TryParseLoadQueueTestQn("8,5,1", out _, out _), Is.False);
        Assert.That(WorldServer.TryParseLoadQueueTestQn("1,1", out _, out _), Is.False, "N 必须 ≥2");
        Assert.That(WorldServer.TryParseLoadQueueTestQn("8,0", out _, out _), Is.False, "Q 必须 ≥1");
        Assert.That(WorldServer.TryParseLoadQueueTestQn("x,5", out _, out _), Is.False);
        Assert.That(WorldServer.TryParseLoadQueueTestQn("8;5", out _, out _), Is.False);
    }

    /// <summary>阈值 = ⌈N/2⌉+1（removeat 卡 L3 的判据口径）。</summary>
    [Test]
    public void ThresholdIsCeilHalfPlusOne()
    {
        Assert.That(WorldServer.LoadQueueQnThreshold(2), Is.EqualTo(2));
        Assert.That(WorldServer.LoadQueueQnThreshold(3), Is.EqualTo(3));
        Assert.That(WorldServer.LoadQueueQnThreshold(4), Is.EqualTo(3));
        Assert.That(WorldServer.LoadQueueQnThreshold(5), Is.EqualTo(4));
        Assert.That(WorldServer.LoadQueueQnThreshold(990), Is.EqualTo(496));
        Assert.That(WorldServer.LoadQueueQnThreshold(1000), Is.EqualTo(501));
    }
}
