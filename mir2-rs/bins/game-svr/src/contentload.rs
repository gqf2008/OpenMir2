//! Envir 内容清单的**宿主装载半**（R0-2 `MiniMap.txt` / R0-3 `MakeItem.txt`）。
//!
//! 解析半在 `crates/envir`（`minimap.rs` / `makeitem.rs` 的逐行 1:1）；本模块只做
//! 「文件名口径 + `File.Exists` 门 + GBK 解码」的宿主侧接线，与
//! [`crate::guardlist::load_guard_list_file`] 同款：
//!
//! - [`load_minimap_file`] = `Maps.LoadMinMap`（`Maps.cs:387-414`）的文件半：
//!   `M2Share.GetEnvirFilePath("MiniMap.txt")` + `File.Exists`（`:393-394`）；
//! - [`load_make_item_file`] = `LocalDB.LoadMakeItem`（`LocalDB.cs:149-190`）的文件半：
//!   `M2Share.GetEnvirFilePath("MakeItem.txt")` + `File.Exists`（`:154-155`）。
//!
//! `Ok(None)` = 文件不存在（oracle `File.Exists` 假 ⇒ 静默不装载）；
//! `Err` = 读失败 / 解析异常（MiniMap 解析不会失败；MakeItem 的重复组名 ⇒ 对应
//! `Dictionary.Add` 抛异常，宿主按 WRN 登记）。
//!
//! 消费点**已接线**（2026-12-20 注释核对；旧卡 `openmir2-minimap-consumer-wire` closed，制药片 WB 已闭环）：
//! - MiniMap：`lib.rs` `handle_inbound_cmd` 的 `CM_WANTMINIMAP` → `inbound::session_min_map`（会话
//!   `map_id` → `MapName` → `MiniMapRegistry::get` = `Envirnoment.MinMap`）→ `SM_READMINIMAP_OK/FAIL`；
//! - MakeItem：`lib.rs` `handle_shop_cmd_inner`（及区 k `make_drug_zone_local`）的
//!   `CM_USERMAKEDRUGITEM` → `shop::make_drug_item` / `check_need_item`。

use mir2_envir::paths::envir_file_path;
use mir2_envir::{decode_text, MakeItemRegistry, MapLoader, MiniMapRegistry};

/// `Maps.LoadMinMap` 的文件半（`Maps.cs:393-398`）。
///
/// 返回 `(注册表, 被丢弃的重复地图名)`——重复名列表供宿主复刻 `:411` 的
/// `LogService.Error("重复小地图配置信息[...]")`。
///
/// # Errors
/// 读文件失败（非 `NotFound`）。MiniMap 解析本身不产生 `Err`。
pub fn load_minimap_file(
    loader: &MapLoader,
) -> Result<Option<(MiniMapRegistry, Vec<String>)>, String> {
    let path = envir_file_path(&loader.base_path, &loader.envir_dir, "", "MiniMap.txt");
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
    };
    Ok(Some(mir2_envir::load_minimap(&decode_text(&bytes))))
}

/// `LocalDB.LoadMakeItem` 的文件半（`LocalDB.cs:154-158`）。
///
/// `Ok(None)` = 无文件（oracle `File.Exists` 门 ⇒ 空表）。
///
/// # Errors
/// 读文件失败，或解析层冒泡的 `Err`（重复组名 ⇒ `Dictionary.Add` 抛异常，`LocalDB.cs:170/187`）。
pub fn load_make_item_file(loader: &MapLoader) -> Result<Option<MakeItemRegistry>, String> {
    let path = envir_file_path(&loader.base_path, &loader.envir_dir, "", "MakeItem.txt");
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
    };
    mir2_envir::parse_make_item_lines(&decode_text(&bytes))
        .map(Some)
        .map_err(|e| format!("解析 MakeItem.txt 失败：{e}"))
}

/// `M2Share.LoadUnForceMasterList`（`M2Share.cs:1215-1235`）的 B3 文件半。
///
/// - 文件存在：`StringList.LoadFromFile`（`decode_text` = `mir2_encoding::decode_string_list` 的
///   BOM 模型；行切分 = .NET `StreamReader.ReadLine`：`\r\n`/`\r`/`\n`）逐行读取 → 每行
///   `Trim()` → 保序/保空行/保重复返回（oracle `LoadList[i].Trim()`）。
/// - 文件缺失：oracle 源码会走 `LoadList.SaveToFile` → `GetEncoding` `FileMode.Open` 抛
///   `FileNotFoundException`（被 `AppService.StartingAsync` catch，跳过 `GameApp.Initialize`
///   余下装载）。按 Leader 2026-12-20 裁定 **(b)**：Rust 返回 [`UnForceMasterLoad::Missing`]，
///   调用方写 WRN、表置空、**不创建文件**、其余装载照常（偏离登记 T-351）。
/// - 读失败（非 NotFound）返回 `Err`（调用方 WRN 登记，表空，不建文件）。
pub enum UnForceMasterLoad {
    /// 文件不存在（裁定 (b)：WRN + 表空 + 不建文件 + 继续）。
    Missing,
    /// 文件存在（可能 0 字节）：逐行 Trim 后的表（顺序/空行/重复保留）。
    Loaded(Vec<String>),
}

/// `StringList.LoadFromFile` 的 BOM 感知解码（`StringList.cs:276-360`）。
///
/// 直接复用 `mir2_envir::decode_text`（= `mir2_encoding::decode_string_list`，与
/// `StringList` 的 GetEncoding+StreamReader 两段 BOM 模型逐字节一致）。
#[must_use]
pub fn decode_unforce_master_text(bytes: &[u8]) -> String {
    decode_text(bytes)
}

/// .NET `StreamReader.ReadLine` 的行切分：`\r\n`、单独 `\r`、单独 `\n` 均为终止符；
/// 文件末尾有换行时不产生额外空行，中间空行保留。
#[must_use]
pub fn split_read_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut it = text.char_indices().peekable();
    while let Some((idx, ch)) = it.next() {
        if ch == '\n' {
            out.push(&text[start..idx]);
            start = idx + 1;
        } else if ch == '\r' {
            out.push(&text[start..idx]);
            let mut next = idx + 1;
            if matches!(it.peek(), Some((_, '\n'))) {
                if let Some((ni, _)) = it.next() {
                    next = ni + 1;
                }
            }
            start = next;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// `M2Share.LoadUnForceMasterList`（`M2Share.cs:1215-1235`）的文件半。
///
/// # Errors
/// 读文件失败（非 NotFound）。
pub fn load_unforce_master_file(loader: &MapLoader) -> Result<UnForceMasterLoad, String> {
    let path = envir_file_path(
        &loader.base_path,
        &loader.envir_dir,
        "",
        "UnForceMaster.txt",
    );
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UnForceMasterLoad::Missing)
        }
        Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
    };
    let text = decode_unforce_master_text(&bytes);
    Ok(UnForceMasterLoad::Loaded(
        split_read_lines(&text)
            .into_iter()
            .map(|line| line.trim().to_string())
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_envir::MakeItem;

    /// 用例级唯一临时目录序号（照 `guardlist.rs` 测试的 pid+原子计数口径）。
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    struct Fixture {
        base: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    impl Fixture {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!(
                "gs-contentload-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(base.join("Envir")).unwrap();
            Fixture { base }
        }

        fn loader(&self) -> MapLoader {
            MapLoader::new(self.base.clone(), "Map", "Envir")
        }
    }

    /// 文件半：无 `MiniMap.txt` ⇒ `Ok(None)`（oracle `File.Exists` 门 ⇒ 不装载）。
    #[test]
    fn minimap_missing_is_none() {
        let f = Fixture::new();
        assert!(load_minimap_file(&f.loader()).unwrap().is_none());
    }

    /// 文件半：部署件形态（ASCII + CRLF + 空行）⇒ 逐字段解析 + 重复丢弃。
    #[test]
    fn minimap_reads_deployed_shape() {
        let f = Fixture::new();
        // 部署件前几行 + 一处重复（大小写不同）+ 一处空行。
        let body = b"D001  1\r\nD002  2\r\n\r\n631  200\r\n64   202\r\nd001  999\r\n";
        std::fs::write(f.base.join("Envir").join("MiniMap.txt"), body).unwrap();
        let (reg, dups) = load_minimap_file(&f.loader()).unwrap().expect("Some");
        assert_eq!(reg.len(), 4, "5 行里 1 行重复被丢");
        assert_eq!(reg.get("D001"), Some(1), "先到保留");
        assert_eq!(reg.get("631"), Some(200));
        assert_eq!(reg.get("64"), Some(202));
        assert_eq!(dups, vec!["d001".to_string()]);
    }

    /// 文件半：无 `MakeItem.txt` ⇒ `Ok(None)`。
    #[test]
    fn make_item_missing_is_none() {
        let f = Fixture::new();
        assert!(load_make_item_file(&f.loader()).unwrap().is_none());
    }

    /// 文件半：部署件 `MakeItem.txt` 的 **GBK 字节**（`[赤血魔剑]` = `5B B3E0 D1AA C4A7 BDA3 5D`）
    /// ⇒ GBK 解码 + 逐字段解析。
    #[test]
    fn make_item_reads_deployed_gbk_shape() {
        let f = Fixture::new();
        let mut body: Vec<u8> = vec![b'['];
        // 赤血魔剑（GBK = B3E0 D1AA C4A7 BDA3）
        body.extend_from_slice(&[0xB3, 0xE0, 0xD1, 0xAA, 0xC4, 0xA7, 0xBD, 0xA3]);
        body.push(b']');
        body.extend_from_slice(b"\r\n");
        // 罗刹\t1（罗刹 = C2DE C9B2）
        body.extend_from_slice(&[0xC2, 0xDE, 0xC9, 0xB2]);
        body.extend_from_slice(b"\t1\r\n");
        // 攻击神水\t1（攻击神水 = B9 A5 BB F7 C9 F1 CB AE）
        body.extend_from_slice(&[0xB9, 0xA5, 0xBB, 0xF7, 0xC9, 0xF1, 0xCB, 0xAE]);
        body.extend_from_slice(b"\t1");
        std::fs::write(f.base.join("Envir").join("MakeItem.txt"), &body).unwrap();

        let reg = load_make_item_file(&f.loader()).unwrap().expect("Some");
        assert_eq!(reg.len(), 1);
        let items = reg.get("赤血魔剑").expect("GBK 组名解码");
        assert_eq!(
            items,
            [
                MakeItem {
                    item_name: "罗刹".to_string(),
                    item_count: 1
                },
                MakeItem {
                    item_name: "攻击神水".to_string(),
                    item_count: 1
                },
            ]
        );
    }

    /// 文件半：重复组名 ⇒ `Err`（`Dictionary.Add` 抛异常的对照；宿主按 WRN 登记）。
    #[test]
    fn make_item_duplicate_group_is_err() {
        let f = Fixture::new();
        std::fs::write(
            f.base.join("Envir").join("MakeItem.txt"),
            "[A]\n甲 1\n[A]\n乙 2\n",
        )
        .unwrap();
        let err = load_make_item_file(&f.loader()).unwrap_err();
        assert!(err.contains("MakeItem.txt"), "错误信息应点名文件：{err}");
    }
    /// B3：`load_unforce_master_file` 的 oracle 语义（存在=BOM 感知逐行 Trim；缺失=Missing 且不建文件）。
    #[test]
    fn unforce_master_load_matches_string_list_semantics() {
        let f = Fixture::new();
        let p = f.base.join("Envir").join("UnForceMaster.txt");
        // 缺失 ⇒ Missing，且不得创建文件（裁定 (b)：oracle 实际是 FileNotFoundException，也不建）。
        assert!(matches!(
            load_unforce_master_file(&f.loader()).unwrap(),
            UnForceMasterLoad::Missing
        ));
        assert!(!p.exists(), "缺失分支不得创建 UnForceMaster.txt");

        // 0 字节存在 ⇒ Loaded(空表)（StringList.LoadFromFile 空文件 0 行）。
        std::fs::write(&p, b"").unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => assert!(v.is_empty()),
            UnForceMasterLoad::Missing => panic!("0 字节文件是存在支"),
        }

        // GBK + CRLF + 中间空行 + 首尾空白 + 重复项：逐行 Trim、保序、保空行、保重复。
        let gbk = crate::downlink::gbk("  甲  \r\n\r\n乙\r丙\n  甲  \r\n");
        std::fs::write(&p, &gbk).unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => {
                assert_eq!(
                    v,
                    vec!["甲", "", "乙", "丙", "甲"],
                    "ReadLine 认 \\r\\n/\\r/\\n；Trim；保空行/重复"
                );
            }
            UnForceMasterLoad::Missing => panic!("文件存在"),
        }

        // UTF-8 BOM（StringList 的 BOM 模型）⇒ 正确去 BOM/解码。
        let mut utf8 = vec![0xEF, 0xBB, 0xBF];
        utf8.extend_from_slice("师父A\n师父B\n".as_bytes());
        std::fs::write(&p, &utf8).unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => assert_eq!(v, vec!["师父A", "师父B"]),
            UnForceMasterLoad::Missing => panic!("BOM 文件存在"),
        }

        // UTF-16 LE BOM（FF FE）与 UTF-16 BE BOM（FE FF）：StringList.GetEncoding 的两种 Unicode 支。
        let mut le = vec![0xFF, 0xFE];
        for u in "甲\r\n乙".encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&p, &le).unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => assert_eq!(v, vec!["甲", "乙"]),
            UnForceMasterLoad::Missing => panic!("UTF-16LE BOM 文件存在"),
        }
        let mut be = vec![0xFE, 0xFF];
        for u in "丙\n丁".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        std::fs::write(&p, &be).unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => assert_eq!(v, vec!["丙", "丁"]),
            UnForceMasterLoad::Missing => panic!("UTF-16BE BOM 文件存在"),
        }

        // `UnMaster.txt` loader 整段注释（M2Share.cs:1180-1206）：存在也不读、不建、不改内容；
        // `load_unforce_master_file` 只认 UnForceMaster.txt，且两个 Save* 无写盘。
        let unmaster = f.base.join("Envir").join("UnMaster.txt");
        let unmaster_bytes = crate::downlink::gbk("不应被读入\r\n");
        std::fs::write(&unmaster, &unmaster_bytes).unwrap();
        std::fs::write(&p, crate::downlink::gbk("甲\r\n")).unwrap();
        let before_force = std::fs::read(&p).unwrap();
        match load_unforce_master_file(&f.loader()).unwrap() {
            UnForceMasterLoad::Loaded(v) => {
                assert_eq!(v, vec!["甲"], "UnMaster.txt 不得混入强制表")
            }
            UnForceMasterLoad::Missing => panic!("UnForceMaster.txt 存在"),
        }
        assert_eq!(
            std::fs::read(&unmaster).unwrap(),
            unmaster_bytes,
            "UnMaster.txt 存在也不得被读/改/删"
        );
        assert_eq!(
            std::fs::read(&p).unwrap(),
            before_force,
            "加载只读，不改 UnForceMaster.txt 字节"
        );
        std::fs::remove_file(&p).unwrap();
        assert!(matches!(
            load_unforce_master_file(&f.loader()).unwrap(),
            UnForceMasterLoad::Missing
        ));
        assert!(!p.exists(), "UnForceMaster.txt 缺失支仍不得创建文件");
        assert_eq!(
            std::fs::read(&unmaster).unwrap(),
            unmaster_bytes,
            "UnMaster.txt 依然不动"
        );
    }
}
