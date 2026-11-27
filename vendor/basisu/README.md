# basisu（pikna 的精简版）

[Basis Universal](https://github.com/BinomialLLC/basis_universal) 的纯 Rust 转码器，只做一件事：
把 `.ktx2` 与 `.basis` 里的 **ETC1S** 和 **UASTC LDR 4×4** 转成 RGBA8，供看图用。

## 来源与许可

上游是 crates.io 上的 [`basisu` 0.1.0](https://crates.io/crates/basisu)
（仓库 <https://github.com/marcogomez/basisu>，Apache-2.0）：把 Binomial LLC 的官方 C++ 转码器
v2_1_0 移植成纯 Rust，宣称与参考实现逐字节一致。许可见 `LICENSE`（原样取自上游：
Apache-2.0，版权属 Binomial LLC 与 Marco Gomez）。

## 为什么要精简

上游为了转成二十一种 GPU 格式（BC1–BC7、ASTC、ETC2、EAC、ATC、FXT1、PVRTC……），带着一批由官方表格生成的
Rust 源码（十来 MB，编进去约多出 0.9 MiB），还有 HDR 与 XUASTC 的转码、视频帧状态。看图只要像素，
这些都用不上；留下的部分编进去只有几十 KB。

## 改了什么

**去掉的：**

* 所有 GPU 目标格式的转码（`basislz/etc1s_*.rs` 里除 RGBA32 以外的、`uastc/` 里的 BC1/BC3/BC4/BC5/BC7/ETC/EAC/ASTC
  转码、`etc/` 里的块打包、`astc/`、`pvrtc/`、`fastenc/`）与它们用的全部查找表（`tables/`）；
* UASTC HDR 4×4、UASTC HDR 6×6、XUASTC（`astc/`、`uastc_hdr*/`、`xuastc/`）：遇到会说明“暂不支持”；
* ETC1S 视频：只转 I 帧（第一帧），P 帧要靠上一帧的状态，说明“暂不支持”；
* 引用全局码本的 `.basis` 文件；
* `no_std` / `libm` / `portable-atomic` 的支持，上游的 `OnceBox`（`uastc/bise.rs` 改用标准库的 `OnceLock`）；
* `basislz/decoder.rs` 里没人用的 `decode_rice`、`decode_truncated_binary`、`bits_remaining`、`remove_bits`、
  `floor_log2i`；`uastc/tables.rs` 里只给目标格式转码用的三张表（`IS_LA`、`ASTC_TO_BC7_PERM`、`BC7_TO_ASTC_PERM`）；
  `color.rs` 与 `etc.rs` 只留 RGBA32 用得到的部分。

**重写的：**

* 容器层（上游的 `api.rs`、`basis.rs`、`ktx2.rs`、`transcoder.rs`、`dispatch.rs`）换成 `src/texture.rs`：
  KTX2 与 `.basis` 的解析规矩与参考转码器一致（认哪些文件头、描述符、全局数据），但文件里读出来的每个偏移与长度
  都走 `checked_*` 运算与带检查的切片，坏文件得到 `Error`、不会 panic、不会申请离谱的内存；
  `forbid(unsafe_code)`；
* Zstandard 与 zlib 的解压不在库里，调用方通过 `Inflate` 回调提供（pikna 用自己的解压器，并限制内存）；
  只解压要的那一张图用得到的开头，不解整级。zlib 超压缩的 UASTC 上游不收（KTX-Software 先自己解开再转码），
  KTX2 规范允许，这里收；
* 转 RGBA32 的路径（`Etc1sTranscoder::transcode_rgba32`）、UASTC 的整块解包（`unpack_blocks`）：只写出
  文件里的像素（边缘不足一块的裁掉）。

**小改的：**

* `basislz/etc1s.rs`：去掉视频相关状态；由码流算出来的计数用 `wrapping_add` / `wrapping_sub`，
  与 C++ 的 32 位无符号运算一致（否则调试版会在溢出检查上 panic）；
* `basislz/huffman.rs`：`init` 结束时把 `tree` 补成偶数长度，损坏的码表不会让解码越界；
* `basislz/decoder.rs` 与 `etc1s.rs`：加了 `BitwiseDecoder::overrun()`。参考解码器读到码流尽头以后会一直读
  零、把整张图“解”完；这里在读出的位数超过数据 8 个字节以后判为被截断（合法的码流不会读过尽头），
  所以截断的文件得到错误、不是一张后半截乱码的图，也不会为一个声称几亿像素的小文件空转。

## 核对过什么

* 用官方 C++ 工具 `basisu`（v2.10.0，即 tag `v2_1_0`）的 `-unpack` 当参照：以它自己编码的 65 个文件
  （ETC1S 与 UASTC、RGB、RGBA、灰度、亮度加透明度、mipmap、纹理数组、立方体贴图、Zstandard 与不压缩、
  `.basis`、各种质量与 RDO 设置、1×1 与不足一块的小图、真实照片）共 126 张图，转出的 RGBA8 与参照逐字节相同；
  UASTC 的十九种模式都出现过（每种至少九块）；
* 上游项目自带的真实文件（`webgl/texture_test/assets/*.basis`、`test_files/*.ktx2`、`webgl/ktx2_studio/assets/*.ktx2`）、
  three.js 的示例贴图、Khronos 的 KTX-Software 用 `ktx create` 写的 BasisLZ 样本：能转的 56 张图与参照逐字节相同，
  其余（XUASTC、HDR、`.basis` 里的 ASTC 与 HDR、视频的 P 帧）按“暂不支持”拒绝；
* 突变测试：把上面的文件逐字节翻转、改文件头、截断、插入与删除、拼接，共两百多万个变体，调试版（开着溢出检查）
  没有 panic、没有超过 1.5 秒的。
