//! fd-core::filter — 文件过滤条件
//!
//! 过滤条件只作用于「普通文件」，多个条件之间是 **AND**（同时满足）。
//! 启用过滤后：目录结构与未匹配的文件一律保留，仅删除匹配的文件。
//! 大小与时间边界均为闭区间语义：
//! - `min_size`：文件大小 ≥ 该值（字节）
//! - `max_size`：文件大小 ≤ 该值（字节）
//! - `modified_before_ms`：修改时间严格早于该 Unix 毫秒时间戳

use serde::{Deserialize, Serialize};

/// FILETIME（1601-01-01 起的 100ns）与 Unix 纪元（1970-01-01）之间的差值
const FILETIME_UNIX_EPOCH_DIFF: i64 = 116_444_736_000_000_000;

/// 过滤条件集合；空集合等价于未启用过滤。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FilterSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u64>,
    /// 修改时间早于该 Unix 毫秒时间戳
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_before_ms: Option<i64>,
    /// 允许删除的文件后缀（小写、不含点）；空 = 不限后缀
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
}

impl FilterSpec {
    /// 是否存在任意一个生效条件
    pub fn active(&self) -> bool {
        self.min_size.is_some()
            || self.max_size.is_some()
            || self.modified_before_ms.is_some()
            || !self.extensions.is_empty()
    }

    /// 归一化：后缀去空白、去前导点、转小写、去重并保序
    pub fn normalized(mut self) -> Self {
        let mut exts: Vec<String> = Vec::with_capacity(self.extensions.len());
        for raw in &self.extensions {
            let e = raw.trim().trim_start_matches('.').to_ascii_lowercase();
            if !e.is_empty() && !exts.contains(&e) {
                exts.push(e);
            }
        }
        self.extensions = exts;
        self
    }

    /// 判断一个普通文件是否满足全部条件。
    /// `modified_unix_ms` 为未知时间时传 `i64::MAX`（不会早于任何截止时间）。
    pub fn matches_file(&self, name: &str, size: u64, modified_unix_ms: i64) -> bool {
        if let Some(min) = self.min_size {
            if size < min {
                return false;
            }
        }
        if let Some(max) = self.max_size {
            if size > max {
                return false;
            }
        }
        if let Some(before) = self.modified_before_ms {
            if modified_unix_ms >= before {
                return false;
            }
        }
        if !self.extensions.is_empty() {
            match file_extension_lower(name) {
                Some(ext) if self.extensions.iter().any(|e| e.as_str() == ext.as_str()) => {}
                _ => return false,
            }
        }
        true
    }
}

/// 取文件名后缀（小写、不含点）。无后缀或以点开头的隐藏文件名返回 `None`。
pub fn file_extension_lower(name: &str) -> Option<String> {
    let idx = name.rfind('.')?;
    if idx == 0 || idx + 1 >= name.len() {
        return None;
    }
    Some(name[idx + 1..].to_ascii_lowercase())
}

/// FILETIME → Unix 毫秒；未知 / 非法时间返回 `i64::MAX`（不匹配任何“早于”条件）。
pub fn filetime_to_unix_ms(ft: i64) -> i64 {
    if ft <= 0 {
        return i64::MAX;
    }
    (ft - FILETIME_UNIX_EPOCH_DIFF) / 10_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_filter_is_inactive() {
        assert!(!FilterSpec::default().active());
        assert!(FilterSpec::default().matches_file("a.txt", 0, 0));
    }

    #[test]
    fn extension_normalization() {
        let f = FilterSpec {
            extensions: vec![
                ".TXT".into(),
                " md ".into(),
                "txt".into(),
                "".into(),
                ".".into(),
            ],
            ..Default::default()
        }
        .normalized();
        assert_eq!(f.extensions, vec!["txt", "md"]);
    }

    #[test]
    fn extension_matches_case_insensitively_and_requires_suffix() {
        let f = FilterSpec {
            extensions: vec!["txt".into(), "md".into()],
            ..Default::default()
        };
        assert!(f.matches_file("notes.TXT", 1, 0));
        assert!(f.matches_file("readme.md", 1, 0));
        assert!(!f.matches_file("readme.mdx", 1, 0));
        assert!(!f.matches_file("noext", 1, 0));
        assert!(!f.matches_file(".txt", 1, 0));
        assert!(!f.matches_file("a.", 1, 0));
    }

    #[test]
    fn size_bounds_are_inclusive() {
        let f = FilterSpec {
            min_size: Some(100),
            max_size: Some(200),
            ..Default::default()
        };
        assert!(!f.matches_file("a.bin", 99, 0));
        assert!(f.matches_file("a.bin", 100, 0));
        assert!(f.matches_file("a.bin", 200, 0));
        assert!(!f.matches_file("a.bin", 201, 0));
    }

    #[test]
    fn time_condition_is_strictly_before() {
        let f = FilterSpec {
            modified_before_ms: Some(1_000),
            ..Default::default()
        };
        assert!(f.matches_file("a.txt", 1, 999));
        assert!(!f.matches_file("a.txt", 1, 1_000));
        assert!(!f.matches_file("a.txt", 1, 1_001));
        // 未知时间（i64::MAX）不会匹配“早于”
        assert!(!f.matches_file("a.txt", 1, i64::MAX));
    }

    #[test]
    fn all_conditions_are_anded() {
        let f = FilterSpec {
            min_size: Some(10),
            modified_before_ms: Some(500),
            extensions: vec!["txt".into()],
            ..Default::default()
        };
        assert!(f.matches_file("a.txt", 10, 499));
        // 后缀不满足
        assert!(!f.matches_file("a.md", 10, 499));
        // 大小不满足
        assert!(!f.matches_file("a.txt", 9, 499));
        // 时间不满足
        assert!(!f.matches_file("a.txt", 10, 500));
    }

    #[test]
    fn filetime_conversion() {
        // 1970-01-01T00:00:00Z
        assert_eq!(filetime_to_unix_ms(FILETIME_UNIX_EPOCH_DIFF), 0);
        assert_eq!(
            filetime_to_unix_ms(FILETIME_UNIX_EPOCH_DIFF + 10_000 * 1234),
            1234
        );
        assert_eq!(filetime_to_unix_ms(0), i64::MAX);
        assert_eq!(filetime_to_unix_ms(-1), i64::MAX);
    }
}
