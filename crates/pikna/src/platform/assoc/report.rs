//! 一键设为默认的结果，以及讲给用户听的话。
//!
//! 结果的类型与措辞不依赖系统，各平台共用，所以放在这里，好在任何系统上测试；
//! 真正去改默认程序的只有 Windows（[`super::claim`]）。

use crate::i18n::{clause_sep, tr, tr_fmt, trn};

/// 列出的扩展名超过这么多就缩成“前几个 … 共 N 个”，免得一行说明占满屏。
const SHOWN: usize = 16;

/// 一键设为默认的结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Claimed {
    /// 这次设成 pikna、并且系统确认了的扩展名（不带点）。
    pub set: Vec<String>,
    /// 本来就是 pikna、没有动的。
    pub already: Vec<String>,
    /// 系统没有采用、已经撤回的：扩展名与系统实际认的程序（或没采用的原因）。
    pub refused: Vec<(String, String)>,
    /// 撤回时又出了错的（每项一句话，带扩展名）：这些扩展名现在处于半截状态，要去系统设置里看一眼。
    pub stuck: Vec<String>,
}

impl Claimed {
    /// 现在确实是 pikna 的扩展名有几个。
    #[cfg(any(windows, test))]
    pub fn count(&self) -> usize {
        self.set.len() + self.already.len()
    }

    /// 一句话的结果，给界面上的提示条用。
    pub fn summary(&self) -> String {
        let set = self.set.len();
        // 各分句用 `clause_sep()` 连起来，不拼“；……”这样的碎片：各语言的标点与空格不同
        let mut parts = vec![if self.already.is_empty() {
            trn!(
                set,
                "已把 pikna 设成 {count} 个扩展名的默认程序",
                count = set
            )
        } else {
            trn!(
                set,
                "已把 pikna 设成 {count} 个扩展名的默认程序（另有 {already} 个本来就是）",
                count = set,
                already = self.already.len()
            )
        }];
        if !self.refused.is_empty() {
            let n = self.refused.len();
            parts.push(trn!(n, "{count} 个系统没有采用，已撤回", count = n));
        }
        if !self.stuck.is_empty() {
            let n = self.stuck.len();
            parts.push(trn!(
                n,
                "{count} 个撤回时出错，请到系统设置里看一眼",
                count = n
            ));
        }
        parts.join(clause_sep())
    }

    /// 完整的说明，给命令行用。
    pub fn report(&self) -> String {
        let set = self.set.len();
        let mut text = trn!(
            set,
            "已把 pikna 设成 {count} 个扩展名的默认程序（系统已确认）：{list}\n",
            count = set,
            list = list(&self.set)
        );
        if !self.already.is_empty() {
            text.push_str(&tr_fmt!(
                "本来就是 pikna、没有动的 {count} 个：{list}\n",
                count = self.already.len(),
                list = list(&self.already)
            ));
        }
        if !self.refused.is_empty() {
            text.push_str(&tr_fmt!(
                "系统没有采用、已撤回的 {count} 个（请在“设置 → 应用 → 默认应用”里手动选）：\n",
                count = self.refused.len()
            ));
            for (ext, why) in &self.refused {
                text.push_str(&tr_fmt!("  .{ext}：{why}\n", ext = ext, why = why));
            }
        }
        if !self.stuck.is_empty() {
            text.push_str(tr(
                "撤回时又出了错，这些扩展名现在的默认程序可能不对，请到系统设置里看一眼：\n",
            ));
            for line in &self.stuck {
                text.push_str(&format!("  {line}\n"));
            }
        }
        text.push_str(tr(
            "原来的默认程序已记下；想换回去，运行 pikna set-default --undo\n",
        ));
        text
    }
}

/// 恢复原来的默认程序的结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// 换回了原来的程序（原来没有选过的，回到系统自己的默认）。
    pub back: Vec<String>,
    /// 设成 pikna 之后用户自己又改过，所以没有动。
    pub changed: Vec<String>,
    /// 原来的程序已经不在了（卸载了），留给系统去选：扩展名与原来的程序。
    pub gone: Vec<(String, String)>,
    /// 没能恢复的：扩展名与原因。
    pub failed: Vec<(String, String)>,
}

impl Restored {
    /// 一条记录都没有：pikna 还没帮用户设过默认程序，或者已经恢复过了。
    pub fn is_empty(&self) -> bool {
        self.back.is_empty()
            && self.changed.is_empty()
            && self.gone.is_empty()
            && self.failed.is_empty()
    }

    /// 一句话的结果，给界面上的提示条用。
    pub fn summary(&self) -> String {
        if self.is_empty() {
            return tr("没有要恢复的：pikna 还没帮你设过默认程序，或者已经恢复过了").into();
        }
        let back = self.back.len();
        let mut parts = vec![trn!(
            back,
            "已把 {count} 个扩展名换回原来的默认程序",
            count = back
        )];
        if !self.changed.is_empty() {
            parts.push(tr_fmt!(
                "{count} 个你后来自己改过，没有动",
                count = self.changed.len()
            ));
        }
        if !self.gone.is_empty() {
            let n = self.gone.len();
            parts.push(trn!(
                n,
                "{count} 个原来的程序已经不在了，请到系统设置里重新选",
                count = n
            ));
        }
        if !self.failed.is_empty() {
            parts.push(tr_fmt!("{count} 个没能恢复", count = self.failed.len()));
        }
        parts.join(clause_sep())
    }

    /// 完整的说明，给命令行用。
    pub fn report(&self) -> String {
        if self.is_empty() {
            return format!("{}\n", self.summary());
        }
        let mut text = String::new();
        if !self.back.is_empty() {
            text.push_str(&tr_fmt!(
                "已换回原来的默认程序（{count} 个）：{list}\n",
                count = self.back.len(),
                list = list(&self.back)
            ));
        }
        if !self.changed.is_empty() {
            text.push_str(&tr_fmt!(
                "设成 pikna 之后你自己又改过，所以没有动（{count} 个）：{list}\n",
                count = self.changed.len(),
                list = list(&self.changed)
            ));
        }
        if !self.gone.is_empty() {
            text.push_str(&tr_fmt!(
                "原来的程序已经不在了（{count} 个），请到“设置 → 应用 → 默认应用”里重新选：\n",
                count = self.gone.len()
            ));
            for (ext, was) in &self.gone {
                text.push_str(&tr_fmt!("  .{ext}（原来是 {was}）\n", ext = ext, was = was));
            }
        }
        if !self.failed.is_empty() {
            text.push_str(&tr_fmt!(
                "没能恢复的 {count} 个：\n",
                count = self.failed.len()
            ));
            for (ext, why) in &self.failed {
                text.push_str(&tr_fmt!("  .{ext}：{why}\n", ext = ext, why = why));
            }
        }
        text
    }
}

/// 扩展名清单：空格隔开，太长就只列前几个。
fn list(exts: &[String]) -> String {
    if exts.len() <= SHOWN {
        exts.join(" ")
    } else {
        tr_fmt!(
            "{list} … 共 {count} 个",
            list = exts[..SHOWN].join(" "),
            count = exts.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_clean_claim_is_one_short_sentence() {
        let claimed = Claimed {
            set: names(&["png", "jpg"]),
            ..Claimed::default()
        };
        assert_eq!(claimed.count(), 2);
        assert_eq!(claimed.summary(), "已把 pikna 设成 2 个扩展名的默认程序");
    }

    #[test]
    fn the_summary_mentions_what_was_left_alone_and_what_was_refused() {
        let claimed = Claimed {
            set: names(&["png"]),
            already: names(&["jpg", "jpeg"]),
            refused: vec![("gif".into(), "现在是 gifFile".into())],
            ..Claimed::default()
        };
        assert_eq!(claimed.count(), 3);
        let summary = claimed.summary();
        assert!(summary.contains("另有 2 个本来就是"), "{summary}");
        assert!(summary.contains("1 个系统没有采用，已撤回"), "{summary}");
    }

    #[test]
    fn a_rollback_that_failed_is_never_hidden() {
        let claimed = Claimed {
            set: names(&["png"]),
            stuck: vec![".gif：拒绝访问".into()],
            ..Claimed::default()
        };
        assert!(claimed.summary().contains("1 个撤回时出错"));
        assert!(claimed.report().contains(".gif：拒绝访问"));
    }

    #[test]
    fn the_report_names_each_refusal_and_how_to_undo() {
        let claimed = Claimed {
            set: names(&["png"]),
            refused: vec![("gif".into(), "现在是 gifFile".into())],
            ..Claimed::default()
        };
        let report = claimed.report();
        assert!(report.contains("png"), "{report}");
        assert!(report.contains(".gif：现在是 gifFile"), "{report}");
        assert!(report.contains("set-default --undo"), "{report}");
    }

    #[test]
    fn a_long_list_is_cut_short_but_keeps_the_count() {
        let many: Vec<String> = (0..40).map(|n| format!("e{n}")).collect();
        let text = list(&many);
        assert!(text.starts_with("e0 e1 "), "{text}");
        assert!(text.ends_with("共 40 个"), "{text}");
        assert!(!text.contains("e39"), "{text}");
        // 不长的原样列全
        assert_eq!(list(&names(&["a", "b"])), "a b");
    }

    #[test]
    fn nothing_to_restore_says_so() {
        let restored = Restored::default();
        assert!(restored.is_empty());
        assert!(restored.summary().contains("没有要恢复的"));
        assert!(restored.report().ends_with('\n'));
    }

    #[test]
    fn a_restore_reports_every_kind_of_outcome() {
        let restored = Restored {
            back: names(&["png"]),
            changed: names(&["jpg"]),
            gone: vec![("gif".into(), "Applications\\Old.exe".into())],
            failed: vec![("bmp".into(), "拒绝访问".into())],
        };
        assert!(!restored.is_empty());
        let summary = restored.summary();
        assert!(
            summary.contains("1 个扩展名换回原来的默认程序"),
            "{summary}"
        );
        assert!(summary.contains("你后来自己改过"), "{summary}");
        assert!(summary.contains("已经不在了"), "{summary}");
        assert!(summary.contains("没能恢复"), "{summary}");
        let report = restored.report();
        assert!(
            report.contains(".gif（原来是 Applications\\Old.exe）"),
            "{report}"
        );
        assert!(report.contains(".bmp：拒绝访问"), "{report}");
    }

    #[test]
    fn the_english_summary_agrees_with_the_number_and_joins_the_clauses_with_semicolons() {
        with_lang(Lang::En, || {
            let one = Claimed {
                set: names(&["png"]),
                ..Claimed::default()
            };
            assert_eq!(
                one.summary(),
                "pikna is now the default app for 1 extension"
            );
            let two = Claimed {
                set: names(&["png", "jpg"]),
                ..Claimed::default()
            };
            assert_eq!(
                two.summary(),
                "pikna is now the default app for 2 extensions"
            );

            let mixed = Claimed {
                set: names(&["png"]),
                already: names(&["jpg", "jpeg"]),
                refused: vec![("gif".into(), "now gifFile".into())],
                stuck: names(&[".bmp: access denied"]),
            };
            let summary = mixed.summary();
            assert_eq!(
                summary,
                "pikna is now the default app for 1 extension (2 more already were); \
                 1 wasn’t accepted by the system and was rolled back; \
                 1 couldn’t be rolled back (please check system settings)"
            );
            assert!(!has_cjk(&summary), "{summary}");

            let refused = Claimed {
                set: names(&["png"]),
                refused: vec![("gif".into(), "a".into()), ("bmp".into(), "b".into())],
                ..Claimed::default()
            };
            assert!(
                refused
                    .summary()
                    .ends_with("; 2 weren’t accepted by the system and were rolled back"),
                "{}",
                refused.summary()
            );
        });
    }

    #[test]
    fn the_english_claim_report_reads_in_english_from_top_to_bottom() {
        with_lang(Lang::En, || {
            let claimed = Claimed {
                set: names(&["png"]),
                already: names(&["jpg"]),
                refused: vec![("gif".into(), "now gifFile".into())],
                stuck: names(&[".bmp: access denied"]),
            };
            let want = [
                "pikna is now the default app for 1 extension (confirmed by the system): png",
                "Already pikna, left alone (1): jpg",
                "Not accepted by the system and rolled back (1; please choose them by hand in “Settings → Apps → Default apps”):",
                "  .gif: now gifFile",
                "Rolling back failed too; the default apps for these extensions may now be wrong, please check system settings:",
                "  .bmp: access denied",
                "The previous default apps have been noted; to switch back, run pikna set-default --undo",
            ]
            .join("\n")
                + "\n";
            let report = claimed.report();
            assert_eq!(report, want);
            assert!(!has_cjk(&report), "{report}");
        });
    }

    #[test]
    fn the_english_restore_texts_agree_with_the_numbers_too() {
        with_lang(Lang::En, || {
            let restored = Restored {
                back: names(&["png", "jpg"]),
                changed: names(&["gif"]),
                gone: vec![("tif".into(), "Old.exe".into())],
                failed: vec![("bmp".into(), "access denied".into())],
            };
            assert_eq!(
                restored.summary(),
                "Restored the previous default app for 2 extensions; \
                 1 changed by you since, left alone; \
                 1 previous app is gone (please choose again in system settings); \
                 1 couldn’t be restored"
            );
            let want = [
                "Restored the previous default app (2): png jpg",
                "Changed by you after being set to pikna, so left alone (1): gif",
                "The previous app is gone (1); please choose again in “Settings → Apps → Default apps”:",
                "  .tif (was Old.exe)",
                "Couldn’t be restored (1):",
                "  .bmp: access denied",
            ]
            .join("\n")
                + "\n";
            let report = restored.report();
            assert_eq!(report, want);
            assert!(!has_cjk(&report), "{report}");

            let one = Restored {
                back: names(&["png"]),
                ..Restored::default()
            };
            assert_eq!(
                one.summary(),
                "Restored the previous default app for 1 extension"
            );
            let none = Restored::default().summary();
            assert!(none.starts_with("Nothing to restore"), "{none}");
            assert!(!has_cjk(&none), "{none}");
        });
    }

    #[test]
    fn a_long_list_says_how_many_in_english_too() {
        with_lang(Lang::En, || {
            let many: Vec<String> = (0..40).map(|n| format!("e{n}")).collect();
            let text = list(&many);
            assert!(text.starts_with("e0 e1 "), "{text}");
            assert!(text.ends_with(" … 40 in total"), "{text}");
        });
    }
}
