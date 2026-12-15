using System.Runtime.ExceptionServices;
using NUnit.Framework;
using OpenMir2;

namespace GameSrvTest;

/// <summary>
/// 卡 `openmir2-hutil-arrest-oob-exception` 的离线红牙/守卫测试。
///
/// 旧 `HUtil32.ArrestStringEx` 在 findData=false（非空 source、无 searchAfter 定界）时
/// 进入 else 循环，i=0 访问 sourceSpan[i - 1] 抛 IndexOutOfRangeException，被同函数
/// catch 吞掉并清空 arrestStr、返回 "". 方案 A 用同一可观测结果（清空 arrestStr + 返回 ""）
/// 去掉异常，故断言 = 返回值/引用副作用逐项等价 + FirstChance IndexOutOfRangeException 增量为 0。
/// T11 为异常源守卫（searchAfter=null 走 catch）：保留 catch 返 ""，去 catch 则异常逃逸。
/// </summary>
[TestFixture]
[NonParallelizable]
public class HUtil32ArrestStringExTest
{
    private static (string Ret, string RefValue, int OobDelta) Invoke(
        string source, string searchAfter, string arrestBefore, string initial)
    {
        int oobCount = 0;
        void Handler(object? sender, FirstChanceExceptionEventArgs e)
        {
            if (e.Exception is IndexOutOfRangeException)
            {
                Interlocked.Increment(ref oobCount);
            }
        }

        string arrestStr = initial;
        AppDomain.CurrentDomain.FirstChanceException += Handler;
        try
        {
            int before = Volatile.Read(ref oobCount);
            string ret = HUtil32.ArrestStringEx(source, searchAfter, arrestBefore, ref arrestStr);
            int delta = Volatile.Read(ref oobCount) - before;
            return (ret, arrestStr, delta);
        }
        finally
        {
            AppDomain.CurrentDomain.FirstChanceException -= Handler;
        }
    }

    private static void AssertCase(
        string source, string searchAfter, string arrestBefore, string initial,
        string expectedRet, string expectedRef)
    {
        var result = Invoke(source, searchAfter, arrestBefore, initial);
        Assert.Multiple(() =>
        {
            Assert.That(result.Ret, Is.EqualTo(expectedRet), "返回串应与旧 oracle 观测行为等价");
            Assert.That(result.RefValue, Is.EqualTo(expectedRef), "ref arrestStr 应与旧 oracle 观测行为等价");
            Assert.That(result.OobDelta, Is.EqualTo(0), "不得产生 FirstChance IndexOutOfRangeException");
        });
    }

    [Test] // T1: SM_TURN :393 普通假人名
    public void T1_SmTurnPlainName_NoOob_ClearsRef()
        => AssertCase("dbot1", "(", ")", "LEFTOVER", "", "");

    [Test] // T2: SM_TURN :393 中文 NPC 名
    public void T2_SmTurnChineseName_NoOob_ClearsRef()
        => AssertCase("比奇国王", "(", ")", "LEFTOVER", "", "");

    [Test] // T3: ProcessPacket :40 无 # 的畸形 chunk
    public void T3_ProcessPacketNoHash_NoOob_ClearsRef()
        => AssertCase("abc!", "#", "!", "", "", "");

    [Test] // T4: 正常含 (owner) 的 SM_TURN 用户名
    public void T4_WithParen_ReturnsEmptyAndExtractsOwner()
        => AssertCase("Name(owner)", "(", ")", "LEFTOVER", "", "owner");

    [Test] // T5: 文档示例
    public void T5_BracketExample_ExtractsInner()
        => AssertCase("[1234]", "[", "]", "LEFTOVER", "", "1234");

    [Test] // T6: 有 searchAfter 无 arrestBefore
    public void T6_StartsDelimiterNoArrestBefore_ReturnsSearchAfterPlusSpan()
        => AssertCase("[1234", "[", "]", "LEFTOVER", "[1234", "LEFTOVER");

    [Test] // T7: 空/null source 早退，ref 不动
    public void T7_EmptyOrNullSource_ReturnsEmpty_KeepsRef()
    {
        AssertCase("", "(", ")", "LEFTOVER", "", "LEFTOVER");
        AssertCase(null!, "(", ")", "LEFTOVER", "", "LEFTOVER");
    }

    [Test] // T8: 单字符无定界符
    public void T8_SingleChar_NoOob_ClearsRef()
        => AssertCase("x", "(", ")", "LEFTOVER", "", "");

    [Test] // T9: 定界符只在 index0 且大小写不匹配（StartsWith 区分大小写、IndexOf OrdinalIgnoreCase=0 不 >0）
    public void T9_Index0CaseMismatch_NoOob_ClearsRef()
        => AssertCase("a123", "A", ")", "LEFTOVER", "", "");

    [Test] // T10: 无定界符的普通长串（与 T1 不同形态，覆盖 else 漏清/改返回值变异）
    public void T10_NoDelimiter_NoOob_ClearsRef()
        => AssertCase("plainText", "(", ")", "LEFTOVER", "", "");

    [Test] // T11: 异常源守卫：searchAfter=null（source 长度≥2 时 StartsWith(null) 抛 ArgumentNullException）
    public void T11_NullSearchAfter_ExceptionIsCaught_ReturnsEmpty_ClearsRef()
        => AssertCase("dbot1", null!, ")", "LEFTOVER", "", "");
}
