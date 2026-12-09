using System;
using DBSrv.Storage;
using DBSrv.Storage.Model;
using NUnit.Framework;
using OpenMir2.Packets.ServerPackets;

namespace GameSrvTest;

/// <summary>
/// **卡 `openmir2-rust-dbsrv-failopen-tighten` 的红牙：`GetQryCharState` 默认实现必须 fail-closed。**
///
/// 默认实现（`IPlayDataStorage.GetQryCharState`）只有 bool 版 `GetQryChar` 可用，而 bool
/// 无法区分「无行」与「DB 异常」。若把它映射成 `? Found : Missing`，DB 异常就被折成
/// 「无角色」——删除路径因此在存储故障时静默放行（fail-open）。本牙用一个**只实现 bool 版**
/// 的桩（不覆盖 `GetQryCharState`）钉住：无论 bool 是 true 还是 false，默认实现都必须返回
/// `QueryChrLookup.Error`。
///
/// 变异（默认实现改回 `GetQryChar(...) ? QueryChrLookup.Found : QueryChrLookup.Missing`）
/// ⇒ 两条断言必红（分别拿到 Found / Missing）。
/// </summary>
[TestFixture]
public class DBSrvGetQryCharDefaultImplTest
{
    /// <summary>
    /// 只实现 bool 版 `GetQryChar` 的存储桩：**刻意不覆盖** `GetQryCharState`，
    /// 从而测试到接口默认实现（这也是 Mongo stub 的继承路径）。
    /// </summary>
    private sealed class BoolOnlyStub : IPlayDataStorage
    {
        public bool BoolResult;

        public bool GetQryChar(int nIndex, ref QueryChr QueryChrRcd) => BoolResult;

        public int Index(string sName) => -1;
        public void LoadQuickList() { }
        public int Get(int nIndex, ref CharacterDataInfo HumanRCD) => -1;
        public bool Get(string chrName, ref CharacterDataInfo HumanRCD) => false;
        public CharacterData Query(int playerId) => null!;
        public bool Update(string chrName, CharacterDataInfo HumanRCD) => false;
        public bool UpdateQryChar(int nIndex, QueryChr QueryChrRcd) => false;
        public bool Add(CharacterDataInfo HumanRCD) => false;
        public int Find(string sChrName, System.Collections.Specialized.StringDictionary List) => 0;
        public bool Delete(int nIndex) => false;
        public bool Delete(string sChrName) => false;
        public int Count() => 0;
    }

    [TestCase(true)]
    [TestCase(false)]
    public void DefaultImpl_FoldsNeitherOutcomeIntoMissing(bool boolResult)
    {
        IPlayDataStorage storage = new BoolOnlyStub { BoolResult = boolResult };
        var rcd = new QueryChr { Name = "hero", Level = 33 };

        QueryChrLookup lookup = storage.GetQryCharState(7, ref rcd);

        // fail-closed：bool 版的两种结果都不能当作「有行」或「无行」——一律 Error。
        Assert.That(lookup, Is.EqualTo(QueryChrLookup.Error),
            $"bool GetQryChar={boolResult} 时默认实现必须返回 Error（不得折成 Found/Missing）");
        // 默认实现不应改写入参记录（它根本没有可靠的读结果可填）。
        Assert.That(rcd.Name, Is.EqualTo("hero"), "默认实现不得修改 QueryChrRcd");
        Assert.That(rcd.Level, Is.EqualTo(33), "默认实现不得修改 QueryChrRcd");
    }
}
