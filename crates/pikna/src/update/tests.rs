use super::*;

// ---------- 版本比较 ----------

fn verdict(current: &str, tag: &str) -> Outcome {
    compare_versions(current, tag)
}

fn newer(tag: &str) -> Outcome {
    Outcome::Newer(tag.to_string())
}

#[test]
fn same_version_is_current() {
    assert_eq!(verdict("0.1.0-rc.1", "v0.1.0-rc.1"), Outcome::Current);
    assert_eq!(verdict("0.1.0", "v0.1.0"), Outcome::Current);
    // 标签有没有 v 字头都算同一版
    assert_eq!(verdict("0.1.0", "0.1.0"), Outcome::Current);
}

#[test]
fn newer_core_is_newer() {
    assert_eq!(verdict("0.1.0", "v0.2.0"), newer("v0.2.0"));
    assert_eq!(verdict("0.1.0-rc.1", "v0.1.1"), newer("v0.1.1"));
    assert_eq!(verdict("0.1.0", "v1.0.0"), newer("v1.0.0"));
}

#[test]
fn release_is_newer_than_prerelease_of_same_core() {
    assert_eq!(verdict("0.1.0-rc.1", "v0.1.0"), newer("v0.1.0"));
    // 反过来：正式版用户不该被拉回去装预发布
    assert_eq!(verdict("0.1.0", "v0.1.0-rc.2"), Outcome::Current);
}

#[test]
fn prerelease_numbers_compare_numerically_not_lexically() {
    // rc.10 比 rc.2 新：按字典序比会反过来（"10" < "2"）
    assert_eq!(verdict("0.1.0-rc.2", "v0.1.0-rc.10"), newer("v0.1.0-rc.10"));
    assert_eq!(verdict("0.1.0-rc.10", "v0.1.0-rc.2"), Outcome::Current);
}

#[test]
fn longer_prerelease_series_is_newer_when_prefix_equal() {
    // semver：rc.1 < rc.1.1（段少的排前）
    assert_eq!(
        verdict("0.1.0-rc.1", "v0.1.0-rc.1.1"),
        newer("v0.1.0-rc.1.1")
    );
}

#[test]
fn numeric_prerelease_parts_sort_before_alpha() {
    // semver：数字段排字母段前（1 < alpha）
    assert_eq!(verdict("0.1.0-1", "v0.1.0-alpha"), newer("v0.1.0-alpha"));
}

#[test]
fn running_ahead_of_releases_is_current() {
    // 本地构建跑在发布前头：不算有新版，也不报错
    assert_eq!(verdict("0.2.0", "v0.1.0"), Outcome::Current);
    assert_eq!(verdict("0.1.0-rc.2", "v0.1.0-rc.1"), Outcome::Current);
}

#[test]
fn unparseable_falls_back_to_string_compare() {
    // 完全一样才算最新；不一样就让用户自己去看
    assert_eq!(verdict("0.1.0", "v0.1.0"), Outcome::Current);
    assert_eq!(verdict("0.1.0", "nightly-build"), newer("nightly-build"));
}

// ---------- tag_name 提取 ----------

#[test]
fn extracts_tag_from_recorded_github_response() {
    // 真实的 API 应答（v0.1.0-rc.1 发布时录制，per_page=1）
    let json = include_str!("../../tests/fixtures/github-releases-response.json");
    assert_eq!(extract_tag_name(json), Some("v0.1.0-rc.1".to_string()));
}

#[test]
fn extracts_with_whitespace_variations() {
    assert_eq!(
        extract_tag_name(r#"{"tag_name" :  "v1.2.3"}"#),
        Some("v1.2.3".to_string())
    );
    assert_eq!(
        extract_tag_name("{\n  \"tag_name\":\n\t\"v1\"\n}"),
        Some("v1".to_string())
    );
}

#[test]
fn missing_or_malformed_tag_is_none() {
    assert_eq!(extract_tag_name("[]"), None);
    assert_eq!(extract_tag_name("{}"), None);
    assert_eq!(extract_tag_name(r#"{"tag_name": 123}"#), None);
    assert_eq!(extract_tag_name(r#"{"tag_name": "#), None);
    assert_eq!(extract_tag_name(""), None);
    // 值没有收尾的引号
    assert_eq!(extract_tag_name(r#"{"tag_name": "v1"#), None);
}

#[test]
fn unescapes_json_escapes() {
    assert_eq!(
        extract_tag_name(r#"{"tag_name": "v1\"x\\y"}"#),
        Some("v1\"x\\y".to_string())
    );
    // \u 转义按码位还原
    assert_eq!(
        extract_tag_name(r#"{"tag_name": "v1A"}"#),
        Some("v1A".to_string())
    );
}

// ---------- curl 退出码翻译 ----------

#[test]
fn curl_exit_codes_map_to_readable_reasons() {
    // 网络不通与超时要分出来说（这两条的措辞是中文原文，只核对其非空且互不相同）
    let network = describe_curl_failure(7);
    let timeout = describe_curl_failure(28);
    let http_side = describe_curl_failure(35);
    let other = describe_curl_failure(99);
    assert_ne!(network, timeout);
    assert_ne!(network, http_side);
    assert!(other.contains("99"));
    for text in [network, timeout, http_side, other] {
        assert!(!text.is_empty());
    }
}
