using System;
using System.Collections;
using System.Collections.Generic;
using System.Reflection;
using System.Text;
using DBSrv;
using DBSrv.Conf;
using DBSrv.Services.Impl;
using DBSrv.Storage;
using DBSrv.Storage.Model;
using DBSrv.Storage.MySQL;
using MySqlConnector;
using NUnit.Framework;
using OpenMir2;
using OpenMir2.Packets.ServerPackets;
using Serilog;
using Serilog.Core;
using Serilog.Events;

namespace GameSrvTest;

/// <summary>
/// **卡 `openmir2-dbsrv-getqrychar-tristate` 的可重复回归牙。**
///
/// 三态 = Found（有行）/ Missing（无行）/ Error（DB/驱动异常）。两层：
/// 1. **存储层**（真 MySQL，[Explicit]）：`GetQryCharState` 三态与日志级别；
/// 2. **调用方**（无 DB，注入桩）：QueryChr 的 Error 态不得伪装成「无角色」，
///    DeleteChr 的 Error 态必须**拒绝删除**（不落 Deleted/Update），Missing 态保持旧行为。
///
/// 变异（Error 并回 Missing）⇒ 调用方两条牙必红：
/// 删掉 UserService 的 `else if (lookup == QueryChrLookup.Error)` 分支或其 DeleteChr 拒删分支。
/// </summary>
[TestFixture]
public class DBSrvGetQryCharTristateCallerTest
{
    private const string Account = "triacct";
    private const string ChrName = "hero";
    private const int SessionId = 424242;

    private Serilog.ILogger? _prevLogger;
    private CapturingSink _sink = null!;

    [OneTimeSetUp]
    public void RegisterGb2312()
    {
        // 产品在 Program.cs 里注册 CodePages；测试宿主不会跑 Program，
        // 而 EDCode/HUtil32.GetBytes 用 gb2312 ⇒ 不注册会抛 NotSupportedException。
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    [SetUp]
    public void InstallSink()
    {
        _prevLogger = LogService.Logger;
        _sink = new CapturingSink();
        LogService.Logger = new LoggerConfiguration()
            .MinimumLevel.Verbose()
            .WriteTo.Sink(_sink)
            .CreateLogger();
    }

    [TearDown]
    public void RestoreLogger()
    {
        if (_prevLogger is not null)
        {
            LogService.Logger = _prevLogger;
        }
    }

    /// <summary>经私有 `QueryChr` 走一遍 CM_QUERYCHR（返回 true = 走 SM_QUERYCHR 分支，不是 526）。</summary>
    private static bool InvokeQueryChr(UserService svc, SessionUserInfo userInfo, SelGateInfo gate)
    {
        var m = typeof(UserService).GetMethod("QueryChr", BindingFlags.NonPublic | BindingFlags.Instance);
        Assert.That(m, Is.Not.Null, "UserService.QueryChr 不存在 ⇒ 牙法失效");
        object[] args = { EDCode.EncodeString($"{Account}/{SessionId}"), userInfo, gate };
        return (bool)m!.Invoke(svc, args)!;
    }

    private static void InvokeDeleteChr(UserService svc, SessionUserInfo userInfo)
    {
        var m = typeof(UserService).GetMethod("DeleteChr", BindingFlags.NonPublic | BindingFlags.Instance);
        Assert.That(m, Is.Not.Null, "UserService.DeleteChr 不存在 ⇒ 牙法失效");
        object[] args = { EDCode.EncodeString(ChrName), userInfo };
        try
        {
            m!.Invoke(svc, args);
        }
        catch (TargetInvocationException tie) when (tie.InnerException is not null)
        {
            Assert.Fail($"DeleteChr 抛出了未捕获异常（进程会被打断）：{tie.InnerException}");
        }
    }

    private static UserService NewService(StubDataStorage data, StubRecordStorage record)
    {
        var conf = new SettingsModel();
        var session = new ClientSession(conf);
        var field = typeof(ClientSession).GetField(
            "_globaSessionList", BindingFlags.NonPublic | BindingFlags.Instance);
        Assert.That(field, Is.Not.Null, "ClientSession._globaSessionList 字段改名 ⇒ 牙法失效");
        var list = (IList<GlobaSessionInfo>)field!.GetValue(session)!;
        list.Add(new GlobaSessionInfo
        {
            Account = Account,
            SessionID = SessionId,
            IPaddr = "127.0.0.1",
            StartPlay = false,
        });
        return new UserService(conf, session, record, data);
    }

    private static SessionUserInfo NewUserInfo() => new()
    {
        sAccount = Account,
        sUserIPaddr = "127.0.0.1",
        sGateIPaddr = "127.0.0.1",
        SessionId = "sock-1",
        nSessionID = SessionId,
        ConnectionId = "no-such-socket",
        // 本机 TickCount 现为负 int（uptime > 2^31 ms）；限速门比较的是差值，
        // 这里必须取活钟，不得写 0/正数（写死会在负区被当成「超速」）。
        dwTick34 = HUtil32.GetTickCount(),
        dwChrTick = HUtil32.GetTickCount(),
    };

    private static SelGateInfo NewGate() => new()
    {
        ConnectionId = "no-such-socket",
        UserList = new List<SessionUserInfo>(),
        nGateID = 1,
    };

    // ---------- 牙：QueryChr 的 Error 态 ≠ 无角色 ----------

    [Test]
    public void QueryChr_GetQryCharThrows_LogsError_DoesNotPretendNoRole_AndSurvives()
    {
        var data = new StubDataStorage { Mode = StubMode.Throw };
        var record = new StubRecordStorage();
        var svc = NewService(data, record);
        var userInfo = NewUserInfo();
        var gate = NewGate();

        bool result = false;
        Assert.DoesNotThrow(() => result = InvokeQueryChr(svc, userInfo, gate),
            "DB 异常不得让 CM_QUERYCHR 打成无回包/崩溃");

        Assert.That(result, Is.True, "Error 态仍走 SM_QUERYCHR 分支（拒绝的是该候选，不是整条命令）");
        Assert.That(_sink.Has(LogEventLevel.Error, "候选读取异常"), Is.True,
            "必须打 Error 级日志（含 account/id/name）");
        Assert.That(_sink.Has(LogEventLevel.Warning, "候选无角色行"), Is.False,
            "DB 异常不得伪装成「数据不一致 ⇒ 无角色」的 warn");

        // 后续请求正常：同一服务换回正常桩再查一次 ⇒ 走进 Found 分支、无新异常。
        data.Mode = StubMode.Found;
        _sink.Clear();
        Assert.DoesNotThrow(() => result = InvokeQueryChr(svc, userInfo, gate));
        Assert.That(result, Is.True);
        Assert.That(_sink.Has(LogEventLevel.Error, "候选读取异常"), Is.False, "后续请求不得再报异常");
    }

    [Test]
    public void QueryChr_MissingRow_KeepsLegacyNoRoleWarn()
    {
        var data = new StubDataStorage { Mode = StubMode.Missing };
        var svc = NewService(data, new StubRecordStorage());
        var userInfo = NewUserInfo();
        var gate = NewGate();

        bool result = false;
        Assert.DoesNotThrow(() => result = InvokeQueryChr(svc, userInfo, gate));
        Assert.That(result, Is.True, "无行仍按「无角色」处理并回 SM_QUERYCHR");
        Assert.That(_sink.Has(LogEventLevel.Warning, "候选无角色行"), Is.True,
            "Missing 态的原 warn 文案必须保留（父卡 openmir2-dbsrv-getqrychar-failopen 的牙）");
        Assert.That(_sink.Has(LogEventLevel.Error, "候选读取异常"), Is.False,
            "Missing 不得被误报成 DB 异常");
    }

    // ---------- 牙：DeleteChr 的 Error 态必须拒删 ----------

    [Test]
    public void DeleteChr_GetQryCharThrows_RejectsDeletion_LogsError_NoUpdate()
    {
        var data = new StubDataStorage { Mode = StubMode.Throw };
        var record = new StubRecordStorage();
        var svc = NewService(data, record);
        var userInfo = NewUserInfo();

        Assert.DoesNotThrow(() => InvokeDeleteChr(svc, userInfo), "拒删路径不得抛出/崩溃");

        Assert.That(record.UpdateCalls, Is.EqualTo(0), "Error 态不得落 Update（更不得删索引）");
        Assert.That(_sink.Has(LogEventLevel.Error, "拒绝删除"), Is.True,
            "拒绝删除必须打 Error 级日志（含 account/name）");

        // 后续请求正常：换成 Missing 桩 ⇒ 旧行为（幽灵索引自愈删除）照旧生效。
        data.Mode = StubMode.Missing;
        _sink.Clear();
        Assert.DoesNotThrow(() => InvokeDeleteChr(svc, userInfo));
        Assert.That(record.UpdateCalls, Is.EqualTo(1), "Missing 态仍走旧的删除路径（默认不变优先级）");
        Assert.That(record.LastUpdatedDeleted, Is.True, "Missing 态标记 Deleted=true 并落 Update");
        Assert.That(_sink.Has(LogEventLevel.Error, "拒绝删除"), Is.False, "后续请求不得再报错");
    }

    [Test]
    public void DeleteChr_MissingRow_KeepsLegacyDeletePath()
    {
        var data = new StubDataStorage { Mode = StubMode.Missing };
        var record = new StubRecordStorage();
        var svc = NewService(data, record);

        Assert.DoesNotThrow(() => InvokeDeleteChr(svc, NewUserInfo()));
        Assert.That(record.UpdateCalls, Is.EqualTo(1), "Missing 态保持旧行为：等级按 0、标记删除");
        Assert.That(record.LastUpdatedDeleted, Is.True);
    }

    // ---------- 桩 ----------

    private enum StubMode
    {
        Found,
        Missing,
        Throw,
    }

    private sealed class StubDataStorage : IPlayDataStorage
    {
        public StubMode Mode;

        public bool GetQryChar(int nIndex, ref QueryChr QueryChrRcd)
        {
            switch (Mode)
            {
                case StubMode.Throw:
                    throw new InvalidOperationException("注入的 DB 故障（牙用）");
                case StubMode.Found:
                    QueryChrRcd = new QueryChr { Name = ChrName, Job = 1, Hair = 2, Sex = 0, Level = 33 };
                    return true;
                default:
                    return false;
            }
        }

        // 卡 `openmir2-rust-dbsrv-failopen-tighten`：默认实现已 fail-closed（恒 Error），
        // 桩必须像真实存储一样**显式实现**三态；Throw 模式保留「异常穿透到 UserService
        // 兜底 catch」的路径（母卡牙「候选读取异常」即走该支）。
        public QueryChrLookup GetQryCharState(int nIndex, ref QueryChr QueryChrRcd)
        {
            switch (Mode)
            {
                case StubMode.Throw:
                    throw new InvalidOperationException("注入的 DB 故障（牙用）");
                case StubMode.Found:
                    QueryChrRcd = new QueryChr { Name = ChrName, Job = 1, Hair = 2, Sex = 0, Level = 33 };
                    return QueryChrLookup.Found;
                default:
                    return QueryChrLookup.Missing;
            }
        }

        public int Index(string sName) => sName == ChrName ? 7 : -1;
        public void LoadQuickList() { }
        public int Get(int nIndex, ref CharacterDataInfo HumanRCD) => -1;
        public bool Get(string chrName, ref CharacterDataInfo HumanRCD) => false;
        public CharacterData Query(int playerId) => null;
        public bool Update(string chrName, CharacterDataInfo HumanRCD) => false;
        public bool UpdateQryChar(int nIndex, QueryChr QueryChrRcd) => false;
        public bool Add(CharacterDataInfo HumanRCD) => false;
        public int Find(string sChrName, System.Collections.Specialized.StringDictionary List) => 0;
        public bool Delete(int nIndex) => false;
        public bool Delete(string sChrName) => false;
        public int Count() => 0;
    }

    private sealed class StubRecordStorage : IPlayRecordStorage
    {
        public int UpdateCalls;
        public bool LastUpdatedDeleted;

        public int Index(string sName) => sName == ChrName ? 7 : -1;
        public PlayerRecordData Get(int nIndex, ref bool success)
        {
            success = true;
            return new PlayerRecordData { Id = nIndex, sAccount = Account, sChrName = ChrName, Deleted = false };
        }
        public PlayerRecordData GetBy(int nIndex, ref bool success)
        {
            success = true;
            return new PlayerRecordData { Id = nIndex, sAccount = Account, sChrName = ChrName, Deleted = false };
        }
        public int FindByAccount(string sAccount, ref IList<PlayQuick> ChrList)
        {
            ChrList = new List<PlayQuick> { new() { Account = Account, Index = 7, ChrName = ChrName } };
            return ChrList.Count;
        }
        public int ChrCountOfAccount(string sAccount) => 1;
        public bool Add(PlayerRecordData HumRecord) => false;
        public bool Delete(string sName) => false;
        public bool Update(int nIndex, ref PlayerRecordData HumDBRecord)
        {
            UpdateCalls++;
            LastUpdatedDeleted = HumDBRecord.Deleted;
            return true;
        }
        public void UpdateBy(int nIndex, ref PlayerRecordData HumDBRecord) { }
        public int FindByName(string sChrName, ArrayList ChrList) => 0;
        public void LoadQuickList() { }
    }

    private sealed class CapturingSink : ILogEventSink
    {
        private readonly List<LogEvent> _events = new();

        public void Emit(LogEvent logEvent)
        {
            lock (_events)
            {
                _events.Add(logEvent);
            }
        }

        public void Clear()
        {
            lock (_events)
            {
                _events.Clear();
            }
        }

        public bool Has(LogEventLevel level, string token)
        {
            lock (_events)
            {
                return _events.Exists(e => e.Level == level && e.RenderMessage().Contains(token));
            }
        }
    }
}

/// <summary>
/// 存储层三态牙（真 MySQL；门禁以 `--filter DBSrvGetQryCharTristateStorageTest` 显式跑）。
/// 红检：Error 并回 Missing（异常/连接失败返回 Missing）⇒ 两条 Error 牙红；
/// 删掉 Missing 的 warn ⇒ Missing 牙红。
/// </summary>
[TestFixture]
[Explicit("需要本机 MySQL（root/空口令）；门禁以 --filter 显式跑。")]
public class DBSrvGetQryCharTristateStorageTest
{
    private static readonly string Db = $"mir2_gq3_test_{Environment.ProcessId}";
    private static readonly string DbNoTable = $"mir2_gq3_test_{Environment.ProcessId}_nochr";
    private static string Cs => $"server=127.0.0.1;uid=root;pwd=;database={Db};";
    private static string CsNoTable => $"server=127.0.0.1;uid=root;pwd=;database={DbNoTable};";

    private CapturingSink _sink = null!;
    private Serilog.ILogger? _prevLogger;

    [OneTimeSetUp]
    public void CreateTempDatabase()
    {
        using var conn = new MySqlConnection("server=127.0.0.1;uid=root;pwd=;");
        conn.Open();
        Exec(conn, $"DROP DATABASE IF EXISTS `{Db}`");
        Exec(conn, $"DROP DATABASE IF EXISTS `{DbNoTable}`");
        Exec(conn, $"CREATE DATABASE `{Db}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci");
        Exec(conn, $"CREATE DATABASE `{DbNoTable}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci");
        Exec(conn, $"CREATE TABLE `{Db}`.`characters` (" +
                   "`Id` INT NOT NULL PRIMARY KEY, `ChrName` VARCHAR(32) NOT NULL, `Job` TINYINT NOT NULL, " +
                   "`Hair` TINYINT NOT NULL, `Sex` TINYINT NOT NULL, `Level` SMALLINT NOT NULL)");
    }

    [OneTimeTearDown]
    public void DropTempDatabase()
    {
        using var conn = new MySqlConnection("server=127.0.0.1;uid=root;pwd=;");
        conn.Open();
        Exec(conn, $"DROP DATABASE IF EXISTS `{Db}`");
        Exec(conn, $"DROP DATABASE IF EXISTS `{DbNoTable}`");
    }

    [SetUp]
    public void InstallSink()
    {
        _prevLogger = LogService.Logger;
        _sink = new CapturingSink();
        LogService.Logger = new LoggerConfiguration()
            .MinimumLevel.Verbose()
            .WriteTo.Sink(_sink)
            .CreateLogger();
    }

    [TearDown]
    public void RestoreLogger()
    {
        if (_prevLogger is not null)
        {
            LogService.Logger = _prevLogger;
        }
    }

    private static void Exec(MySqlConnection conn, string sql)
    {
        using var cmd = conn.CreateCommand();
        cmd.CommandText = sql;
        cmd.ExecuteNonQuery();
    }

    private static PlayDataStorage NewStorage() =>
        new(new StorageOption { DBType = "MySQL", ConnectionString = Cs });

    [Test]
    public void PresentRow_StateFound_AndLegacyBoolTrue()
    {
        using (var conn = new MySqlConnection(Cs))
        {
            conn.Open();
            Exec(conn, "REPLACE INTO `characters` (Id, ChrName, Job, Hair, Sex, Level) VALUES (1, 'hero', 1, 2, 0, 33)");
        }
        QueryChr rcd = null;
        var state = NewStorage().GetQryCharState(1, ref rcd);
        Assert.That(state, Is.EqualTo(QueryChrLookup.Found));
        Assert.That(rcd, Is.Not.Null);
        Assert.That(rcd!.Name, Is.EqualTo("hero"));
        Assert.That(rcd.Level, Is.EqualTo((ushort)33));

        QueryChr legacy = null;
        Assert.That(NewStorage().GetQryChar(1, ref legacy), Is.True, "旧 bool API 兼容：Found ⇒ true");
    }

    [Test]
    public void MissingRow_StateMissing_LogsWarn_AndLegacyBoolFalse()
    {
        QueryChr rcd = null;
        var state = NewStorage().GetQryCharState(2, ref rcd);
        Assert.That(state, Is.EqualTo(QueryChrLookup.Missing));
        Assert.That(rcd, Is.Null, "无行不得伪造记录");
        Assert.That(_sink.Has(LogEventLevel.Warning, "GetQryChar 无行 id=2"), Is.True);
        Assert.That(_sink.Has(LogEventLevel.Error, "GetQryChar"), Is.False, "无行不是 Error");

        QueryChr legacy = null;
        Assert.That(NewStorage().GetQryChar(2, ref legacy), Is.False, "旧 bool API 兼容：Missing ⇒ false");
    }

    [Test]
    public void OpenFailure_StateError_LogsOpenError_NotWarn()
    {
        var bad = new PlayDataStorage(new StorageOption
        {
            DBType = "MySQL",
            ConnectionString = "server=127.0.0.1;port=13306;uid=root;pwd=;database=" + Db + ";Connection Timeout=1;",
        });
        QueryChr rcd = null;
        var state = bad.GetQryCharState(1, ref rcd);
        Assert.That(state, Is.EqualTo(QueryChrLookup.Error), "连不上库必须是 Error 态，不得伪装成 Missing");
        Assert.That(_sink.Has(LogEventLevel.Error, "GetQryChar 打开连接失败"), Is.True);
        Assert.That(_sink.Has(LogEventLevel.Warning, "GetQryChar 无行"), Is.False);
    }

    [Test]
    public void QueryException_StateError_LogsExceptionError_NotWarn()
    {
        var noTable = new PlayDataStorage(new StorageOption { DBType = "MySQL", ConnectionString = CsNoTable });
        QueryChr rcd = null;
        var state = noTable.GetQryCharState(1, ref rcd);
        Assert.That(state, Is.EqualTo(QueryChrLookup.Error), "SQL 异常必须是 Error 态");
        Assert.That(_sink.Has(LogEventLevel.Error, "GetQryChar 异常"), Is.True);
        Assert.That(_sink.Has(LogEventLevel.Warning, "GetQryChar 无行"), Is.False);
    }

    private sealed class CapturingSink : ILogEventSink
    {
        private readonly List<LogEvent> _events = new();

        public void Emit(LogEvent logEvent)
        {
            lock (_events)
            {
                _events.Add(logEvent);
            }
        }

        public bool Has(LogEventLevel level, string token)
        {
            lock (_events)
            {
                return _events.Exists(e => e.Level == level && e.RenderMessage().Contains(token));
            }
        }
    }
}
