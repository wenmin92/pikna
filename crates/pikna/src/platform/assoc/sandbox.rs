//! 测试用的私有注册表子树：真的写注册表，但关在 `Software\pikna-test-<进程号>-<名字>` 里，
//! 不碰真实的文件关联；离开作用域时整棵删掉。

use super::regkit::delete_tree;
use super::windows::Layout;

pub(super) struct Sandbox(String);

impl Sandbox {
    pub(super) fn new(tag: &str) -> Self {
        let sandbox = Self(format!(r"Software\pikna-test-{}-{tag}", std::process::id()));
        // 上一次崩溃留下的同名残余也清掉，保证从空白开始
        let _ = delete_tree(&sandbox.0);
        sandbox
    }

    pub(super) fn layout(&self) -> Layout {
        Layout::under(&self.0)
    }

    /// 子树里的某个位置（相对 `HKEY_CURRENT_USER`）。
    pub(super) fn path(&self, rest: &str) -> String {
        format!(r"{}\{rest}", self.0)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = delete_tree(&self.0);
    }
}
