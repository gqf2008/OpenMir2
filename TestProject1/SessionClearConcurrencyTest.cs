using System;
using System.Collections.Concurrent;
using System.Threading;
using System.Threading.Tasks;
using LoginSrv;
using LoginSrv.Services;
using NUnit.Framework;

namespace GameSrvTest;

/// <summary>
/// 卡 `openmir2-login-srv-sessionclear-crash` 的回归牙（oracle C# 侧）。
///
/// 事故：`SessionManager` 的两张裸 `Dictionary` 被并发访问——TimedService 每 10ms
/// `SessionClearKick()` 走 `GetSessions()` 的 `Values.ToArray()`，包处理循环（ClientSession）
/// 同时 `AddSession/UpdateSession/Delete/DeleteByAccount` ⇒ 字典在枚举中被改，
/// `ToArray()` 内部 `CopyTo` 越界（或 `InvalidOperationException`）。
///
/// 牙：写臂（Add/Update/Delete 循环）+ 读臂（GetSessions 循环）跑固定时长，任何异常即失败。
/// 修复前（无锁）应抛异常变红；修复后必须绿。
/// </summary>
[TestFixture]
public class SessionClearConcurrencyTest
{
    [Test]
    public void ConcurrentAddDeleteAndSnapshotDoesNotThrow()
    {
        var mgr = new SessionManager();
        var errors = new ConcurrentQueue<Exception>();
        using var stop = new CancellationTokenSource();

        var writer = Task.Run(() =>
        {
            try
            {
                var next = 0;
                while (!stop.IsCancellationRequested)
                {
                    var batch = new int[200];
                    for (var j = 0; j < batch.Length; j++)
                    {
                        var sid = next++;
                        batch[j] = sid;
                        mgr.AddSession(sid, new SessionConnInfo { Account = "u" + sid, SessionID = sid });
                    }
                    for (var j = 0; j < batch.Length; j++)
                    {
                        mgr.UpdateSession(batch[j], "srv", false);
                        mgr.Delete("u" + batch[j], batch[j]);
                    }
                }
            }
            catch (Exception ex)
            {
                errors.Enqueue(ex);
            }
        });

        var reader = Task.Run(() =>
        {
            try
            {
                while (!stop.IsCancellationRequested)
                {
                    var list = mgr.GetSessions();
                    if (list != null)
                    {
                        foreach (var c in list)
                        {
                            _ = c.Account;
                        }
                    }
                }
            }
            catch (Exception ex)
            {
                errors.Enqueue(ex);
            }
        });

        Thread.Sleep(TimeSpan.FromSeconds(2));
        stop.Cancel();
        Task.WaitAll(writer, reader);

        Assert.That(errors, Is.Empty, "并发 Add/Delete 与 GetSessions().ToArray() 不得抛异常");
    }
}
