# Security Policy

## Reporting a vulnerability

**Please do not open a public Issue for a security problem.** Report it privately instead:

1. Open the [Security tab](https://github.com/wenmin92/pikna/security) of this repository.
2. Choose **Report a vulnerability** ([direct link](https://github.com/wenmin92/pikna/security/advisories/new)).

Only the maintainers can see what you write there.

Pikna opens files from unknown sources, so a crafted file that crashes it, hangs it, makes it use huge amounts of memory, or makes it do something it should not is a security problem, and we want to hear about it. A file that merely fails to open or looks wrong, with none of those effects, is an ordinary bug: please use a normal Issue for that.

Please include:

- the Pikna version (run `pikna --version`) and your operating system;
- what happens, and what you expected to happen;
- a sample file that triggers it, if you can share one. Put it in the private report, never in a public place. If the form will not take the file, say so in the report and we will find another way.

## What to expect

Pikna is a small project maintained in spare time, so this is a best-effort commitment, not a formal service promise, and there is no bug bounty. We aim to acknowledge a report within 7 days, to keep you informed while we work on it, and to credit you when the fix is published, unless you would rather stay anonymous.

## Supported versions

Pikna has not had a stable release yet (the current version is the pre-release 0.1.0-rc.1). Fixes go to the `main` branch; once there are stable releases, they go to the latest release.

## Scope

In scope: Pikna itself, including the third-party code it ships under `vendor/`, built from this repository.

Out of scope: problems that need an attacker who already controls your account or your computer; vulnerabilities in the operating system, in the system libraries Pikna loads at run time, or in external tools you set up yourself (tesseract, for example). Please report those to their own projects.

---

## 中文

**请不要用公开的 Issue 报告安全问题。** 请到本仓库的 [Security 页](https://github.com/wenmin92/pikna/security)，点 **Report a vulnerability**（[直达链接](https://github.com/wenmin92/pikna/security/advisories/new)），只有维护者看得到。

Pikna 常常打开来路不明的文件，所以：用一份特制的文件让它崩溃、卡死、吃光内存，或者做了它不该做的事，都算安全问题，我们想知道。只是打不开、显示不对，没有这些后果的，是普通的缺陷，请开正常的 Issue。

报告时请写明：

- Pikna 的版本（运行 `pikna --version`）与你的系统；
- 发生了什么，你本来期望怎样；
- 能触发它的样本文件，能分享的话请附上。样本只放进私密报告，别贴在公开的地方；表单不收这个文件的话，在报告里说一声，我们另想办法。

这是一个业余时间维护的小项目，下面是尽力而为，不是服务承诺，也没有漏洞赏金：力争 7 天内回复，修的过程中告诉你进展，修复公布时写上你的名字，你不愿意就不写。

现在还没有正式版本（当前是预发布版 0.1.0-rc.1），修复进 `main` 分支；有了正式版本之后，进最新的那一版。

范围：Pikna 自己，包括随它发布的 `vendor/` 里的第三方代码（从本仓库构建的）。不在范围内的：需要攻击者已经控制了你的账号或电脑才能成立的问题；操作系统、Pikna 运行时才加载的系统库、或你自己另装的外部工具（比如 tesseract）里的漏洞，请报给它们各自的项目。
