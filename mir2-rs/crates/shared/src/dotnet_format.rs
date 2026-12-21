//! `string.Format` 的最小等价（`{0}`..`{9}` 按序替换，其余字符原样）。
//!
//! 本文件自 `bins/game-svr/src/strings.rs` 原样迁入 `mir2-shared`（卡
//! `openmir2-string-template-config-20261221`）：`game-svr`、`mir2-script`、`mir2-world-bevy`
//! 三处都要按 oracle 的 `string.Format` 语义消费 `String.conf` 模板，不能各写一份。
//!
//! 部署 `String.conf` 的模板是 `%d/%m/%s` 写法（无 `{n}` 占位符）⇒ `string.Format` 原样返回
//! ⇒ 线上文本含字面 `%d`/`%m`（卡 `openmir2-marry-pose` 的「Format/Replace 两臂」节）。
//! C# 的 `{{`/`}}` 转义与 `FormatException` 分支不在本函数范围（模板由 `String.conf` 控制，
//! 部署件无这些形态；越界占位符原样保留，不 panic）。
#[must_use]
pub fn format_dotnet(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '{' {
            out.push(c);
            continue;
        }
        let mut num = String::new();
        let mut closed = false;
        while let Some(&n) = chars.peek() {
            if n == '}' {
                chars.next();
                closed = true;
                break;
            }
            if n.is_ascii_digit() {
                num.push(n);
                chars.next();
            } else {
                break;
            }
        }
        if closed && !num.is_empty() {
            if let Some(a) = num.parse::<usize>().ok().and_then(|i| args.get(i)) {
                out.push_str(a);
                continue;
            }
        }
        out.push('{');
        out.push_str(&num);
        if closed {
            out.push('}');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_dotnet;

    /// 红检：把 `{n}` 替换支删掉 ⇒ 首条断言红；把 `%d` 也当占位符 ⇒ 第二条红。
    #[test]
    fn format_dotnet_substitutes_braces_only() {
        assert_eq!(
            format_dotnet("你的老婆{0}当前位于{1}。", &["阿花", "比奇"]),
            "你的老婆阿花当前位于比奇。",
            "C# 缺省模板（Format 臂）：{{n}} 真替换"
        );
        assert_eq!(
            format_dotnet("%d现在不在线!!!", &["阿花"]),
            "%d现在不在线!!!",
            "部署模板（Format 臂）：% 占位符原样输出"
        );
        assert_eq!(
            format_dotnet("{0} 在 {1} 上线了", &["网名"]),
            "网名 在 {1} 上线了",
            "越界占位符原样保留、不 panic（C# FormatException 面不在范围）"
        );
        assert_eq!(format_dotnet("no-placeholder", &["x"]), "no-placeholder");
    }
}
