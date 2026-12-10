pikna for Linux
================

pikna is a small, fast image viewer and converter. This package is portable:
it does not install itself or change your system just by being unpacked.

What is inside
--------------

  pikna                  the program
  README.txt             this note
  LICENSE                the Mozilla Public License 2.0
  THIRD-PARTY-NOTICES.txt  licenses of the libraries inside the program
  pikna.desktop          a desktop entry template (for manual installs and packagers)
  pikna.png              the application icon (256 x 256)

Try it
------

Open a terminal in this folder and run:

  chmod +x ./pikna
  ./pikna

You can also open a picture directly:

  ./pikna /path/to/picture.png

Install it for your user
------------------------

If ~/.local/bin is in your PATH (most desktop Linux systems put it there,
sometimes after the next login), copy the program there:

  mkdir -p ~/.local/bin
  cp pikna ~/.local/bin/pikna
  chmod 755 ~/.local/bin/pikna

Then register it with your desktop:

  pikna register

`pikna register` writes a desktop entry and icon under ~/.local/share and adds
pikna to your default applications for the image types it can open. It does not
need root and does not touch other users' files. `pikna unregister` removes the
registration again.

The included pikna.desktop is a template for manual installs and package
maintainers. It assumes the program is available in PATH as `pikna`; normal
users do not need to copy it because `pikna register` writes an entry with the
program's exact location. The matching icon can be installed as
~/.local/share/icons/hicolor/256x256/apps/pikna.png.

What Linux needs
----------------

This build asks for glibc 2.28 or newer (Debian 10, Ubuntu 18.10, RHEL 8 and
newer). It also uses the keyboard and window libraries that a normal desktop
Linux already has. On a very small or server installation one may be missing;
pikna's error message names the package to install.

More
----

Install and usage guides: https://wenmin92.github.io/pikna/
Source code and releases: https://github.com/wenmin92/pikna
Please report problems at: https://github.com/wenmin92/pikna/issues

pikna 是小巧、快速的看图与格式转换软件。这个包是便携式的：解开本身不会安装，
也不会改动系统。

试用：在本目录打开终端，运行 `chmod +x ./pikna`，再运行 `./pikna`；
也可以直接用 `./pikna /path/to/picture.png` 打开一张图。

安装给当前用户：把 `pikna` 复制到 `~/.local/bin`（多数桌面系统已把它放进 PATH，
有的要重新登录），再运行 `pikna register`。登记会写入当前用户的桌面入口、
图标与默认程序表，不需要 root；`pikna unregister` 可撤销。

附带的 `pikna.desktop` 是给手工安装与打包者用的模板，假定程序能以 `pikna`
在 PATH 里找到；普通用户不必复制它，因为 `pikna register` 会按程序实际位置
生成入口。图标可安装为 `~/.local/share/icons/hicolor/256x256/apps/pikna.png`。

这个版本要求 glibc 2.28 或更新（Debian 10、Ubuntu 18.10、RHEL 8 及更新）。
窗口与键盘库使用桌面 Linux 通常已有的系统库；特别精简的系统缺了哪一个，
pikna 的报错会写出要安装的软件包名称。

文档：https://wenmin92.github.io/pikna/
源代码与发布：https://github.com/wenmin92/pikna
问题反馈：https://github.com/wenmin92/pikna/issues
