namespace LoginSrv.Services
{
    public class SessionManager
    {
        private readonly Dictionary<int, SessionConnInfo> sessionMap = new Dictionary<int, SessionConnInfo>();
        private readonly Dictionary<string, SessionConnInfo> sessionAccountMap = new Dictionary<string, SessionConnInfo>();

        /// <summary>
        /// 卡 `openmir2-login-srv-sessionclear-crash`：两张表会被两个 hosted service 并发访问——
        /// TimedService 每 10ms 走 `SessionClearKick()`（`GetSessions()` 内部 `Values.ToArray()`），
        /// 包处理循环（ClientSession）同时 `AddSession/UpdateSession/Delete/DeleteByAccount`。
        /// `Dictionary` 非线程安全：枚举期间被改 ⇒ `ToArray()` 的 `CopyTo` 抛越界
        /// （异常原文："Destination array is not long enough to copy all the items in the collection"）。
        /// 所有字典访问统一经本锁；`GetSessions()` 在锁内取快照，返回语义（含空表返 null）不变。
        /// 字段级 `Kicked`/`KickTick` 的写读发生在对象引用上（`SessionConnInfo`），不属字典操作，
        /// 按 oracle 原状保留（bool/long 写为原子；时序可见性差异已单列说明，卡面登记）。
        /// </summary>
        private readonly object _syncRoot = new object();

        public void AddSession(int sessionId, SessionConnInfo sessionConnInfo)
        {
            lock (_syncRoot)
            {
                sessionMap.Add(sessionId, sessionConnInfo);
                sessionAccountMap.Add(sessionConnInfo.Account, sessionConnInfo);
            }
        }

        public SessionConnInfo GetSession(string account)
        {
            lock (_syncRoot)
            {
                return sessionAccountMap[account];
            }
        }

        public void UpdateSession(int sessionId, string sServerName, bool isPayMent)
        {
            lock (_syncRoot)
            {
                if (sessionMap.ContainsKey(sessionId))
                {
                    sessionMap[sessionId].ServerName = sServerName;
                    sessionMap[sessionId].IsPayMent = isPayMent;
                }
            }
        }

        public bool IsLogin(int sessionId)
        {
            lock (_syncRoot)
            {
                if (sessionMap.ContainsKey(sessionId))
                {
                    return true;
                }
                return false;
            }
        }

        /// <summary>
        /// 按账号移除会话（顶号时立即释放账号占用，避免旧会话残留导致"已登录"锁定）
        /// </summary>
        public void DeleteByAccount(string account)
        {
            lock (_syncRoot)
            {
                if (sessionAccountMap.TryGetValue(account, out SessionConnInfo connInfo))
                {
                    sessionAccountMap.Remove(account);
                    if (connInfo != null)
                    {
                        sessionMap.Remove(connInfo.SessionID);
                    }
                }
            }
        }

        public bool IsLogin(string sessionId)
        {
            lock (_syncRoot)
            {
                if (sessionAccountMap.ContainsKey(sessionId))
                {
                    return true;
                }
                return false;
            }
        }

        public void Delete(string account, int sessionId)
        {
            lock (_syncRoot)
            {
                if (sessionMap.Remove(sessionId))
                {
                    sessionAccountMap.Remove(account);
                }
            }
        }

        public SessionConnInfo[] GetSessions()
        {
            lock (_syncRoot)
            {
                return sessionMap.Count > 0 ? sessionMap.Values.ToArray() : null;
            }
        }
    }
}
