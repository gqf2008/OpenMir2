using DBSrv.Storage.Model;
using OpenMir2.Packets.ServerPackets;
using System.Collections.Specialized;

namespace DBSrv.Storage
{
    /// <summary>
    /// **卡 `openmir2-dbsrv-getqrychar-tristate`**：`GetQryChar` 的三态结果。
    /// Found=有行 / Missing=无行（数据确实不存在）/ Error=DB/驱动异常（连接或查询失败）。
    /// 调用方按态分别处理：Missing ⇒ 按无角色（warn）；Error ⇒ 拒绝该次操作（Error 日志，不落删除/更新）。
    /// </summary>
    public enum QueryChrLookup
    {
        Found = 0,
        Missing = 1,
        Error = 2,
    }

    /// <summary>
    /// 角色数据存储接口
    /// </summary>
    public interface IPlayDataStorage
    {
        void LoadQuickList();

        int Index(string sName);

        int Get(int nIndex, ref CharacterDataInfo HumanRCD);

        bool Get(string chrName, ref CharacterDataInfo HumanRCD);

        CharacterData Query(int playerId);

        bool GetQryChar(int nIndex, ref QueryChr QueryChrRcd);

        /// <summary>
        /// 三态版 `GetQryChar`（卡 `openmir2-dbsrv-getqrychar-tristate`）。**默认实现返回 `Error`**
        /// （fail-closed 收紧，卡 `openmir2-rust-dbsrv-failopen-tighten`）：bool 版 `GetQryChar` 无法
        /// 区分「有行 / 无行 / DB 异常」，把它映射成 Found/Missing 会把 DB 异常折成「无角色」——
        /// 删除路径因此静默放行（fail-open）。能区分异常的存储（MySQL）必须**显式覆盖**本方法；
        /// 未实现角色读取的存储（Mongo stub）继承本默认 ⇒ 一律 `Error`（拒绝该次读取，不伪装 Missing）。
        /// </summary>
        QueryChrLookup GetQryCharState(int nIndex, ref QueryChr QueryChrRcd)
        {
            return QueryChrLookup.Error;
        }

        bool Update(string chrName, CharacterDataInfo HumanRCD);

        bool UpdateQryChar(int nIndex, QueryChr QueryChrRcd);

        bool Add(CharacterDataInfo HumanRCD);

        int Find(string sChrName, StringDictionary List);

        bool Delete(int nIndex);

        bool Delete(string sChrName);

        int Count();
    }
}