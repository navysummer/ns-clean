# 清痕 ns-clean

Rust + GPUI 的谨慎清理工具，支持 **macOS / Windows / Linux** 三平台与
**ARM32 / ARM64 / x86 / x86_64** 四架构。界面取古风「水墨金玉」风格（底色 #0f0d0a、金 #c9a25f、衬线标题），
清痕先只读扫描、分类预览，确认后才执行清理。完整规则说明见应用内「软件介绍」，
规则来源为 [computer-repair-skill](https://github.com/88lin/computer-repair-skill) 的只读盘点、
预览确认、逐项复核与复扫验证流程。

## 核心规则（不可绕过）

- 扫描结果只展示候选文件。非候选文件（如目录 p 下保留的 b.txt）不出现在树中。
- 树默认折叠，只显示根目录，逐层展开。勾选父级 = 选中其全部后代候选文件（三态显示）。
- 执行只删已勾选的末级候选文件；目录仅在删除后确为空（`remove_dir` 前复核为空）时才删。
  含保留项的目录不会被删，扫描根目录本身永不删除。绝不用 `remove_dir_all`。
- 不跟随符号链接 / junction / reparse point；主目录、系统目录、应用数据总目录等危险根会被拒绝作为扫描根。
- 受保护目录不再强制排除：明确选择 Documents、Keychains、浏览器配置或 `.ssh` / `.aws` 等凭据目录时，会按自选目录规则扫描其普通文件，请自行核对风险。
- 每批写清单到 `$TMPDIR/ns-clean-batches/*.manifest.txt`，保留逐项状态供复扫核对。

## 快速扫描算法

多线程工作队列并行遍历（见 `src/scan.rs` 模块头）：

- **任务粒度为单个目录**：线程从共享队列（`Mutex<VecDeque>` + `Condvar`）取目录任务，
  子目录重新入队，普通文件就地分类；目录越多并行度越高，无重复枚举。
- **元数据最小化**：子项类型用 `DirEntry::file_type()`（Unix 来自 readdir d_type，无 syscall）；
  只有候选文件才做一次 `metadata()` 取大小/mtime。不再整目录排序、不再每项两次 stat。
- **热路径少分配**：分类判断直接读文件名与后缀，不构造多余字符串；仅候选文件读取元数据。
- **线程本地合并**：每线程累积自己的结果，结束按根统一去重（重叠根同文件只留一条）。
- **预算如实报告**：全局原子计数封顶 max_entries；超限写入 errors「未完整枚举」，不冒充全量。

## 跨平台与窗口控制

- 扫描默认根按平台自适应：macOS（`~/Library/Caches`、`~/Library/Logs`、`~/.Trash`、Xcode DerivedData 等）、
  Windows（`%LOCALAPPDATA%` 下浏览器/应用缓存、WER 报告、`%LOCALAPPDATA%\Temp` 等）、
  Linux（`~/.cache`、`~/.local/share/Trash`、浏览器缓存子目录等），并叠加跨平台开发工具缓存
  （npm / pnpm / Yarn / pip / Cargo / Gradle / Maven / Go）。
- 删除优先进入系统回收站/废纸篓：macOS 通过 JXA 调用 `NSFileManager.trashItemAtURL` 批量移入废纸篓
  （每 200 个一批，不再逐文件启动 Finder）；Windows 走 `SHFileOperationW`（`FOF_ALLOWUNDO`）；
  Linux 走 freedesktop `~/.local/share/Trash`（含 `.trashinfo`）。失败回退直接删除并记入清单。
  已在废纸篓/回收站内的项目会直接永久删除，确认框会明确提示。
- 窗口控制按平台条件编译：macOS 用系统红绿灯（关闭/最小化/缩放全屏）；Windows / Linux 隐藏系统标题栏，
  右上角自绘「最小化 / 最大化·还原 / 关闭」按钮，并分别通过 `WindowControlArea`（Windows 映射到
  `HTMINBUTTON/HTMAXBUTTON/HTCLOSE` 系统动作）与 `on_click` + `start_window_move`（Linux 客户端装饰）实现。
  关闭最后一个窗口后退出应用。

## 构建与运行

```bash
cargo run --release   # 开发运行
cargo test            # 49 个测试：纯逻辑 + 并行扫描 + 执行器真实文件系统回归 + GPUI 真实事件交互测试
cargo clippy --all-targets  # 零警告
cargo build --release # 产物 target/release/ns-clean
```

可选的离屏视觉验证（macOS，启用 GPUI 测试平台与 `image` 可选依赖；默认构建不启用）：

```bash
cargo run --features visual-test -- --visual-capture
# 输出 /tmp/ns-clean-visual-{initial,settings-scan,settings-llm,about,scanned,confirm}.png
```

> macOS 无 Xcode（仅 Command Line Tools，缺 `metal` 编译器）时，Cargo.toml 已启用
> `gpui_platform` 的 `runtime_shaders`，在运行时编译着色器，避免构建期失败；
> 同时必须启用 `font-kit`，否则平台使用 NoopTextSystem、界面文字不渲染。

## 依赖按目标平台（不跨平台泄漏）

`Cargo.toml` 按 `[target.'cfg(...)'.dependencies]` 精确声明：macOS 才引入 `runtime_shaders` / `font-kit`
（`gpui_platform_macos`）；Linux 才启用 wgpu 的 `x11` / `wayland`；Windows 才声明 `windows` crate 与
`gpui_platform_windows`。公共 `gpui` 关闭默认 features，避免为非目标平台启用 `wayland/x11/windows-manifest`。
非目标平台的 crate 不会进入依赖树（可用 `cargo tree --target <t> -i <crate>` 验证）。

## 交叉构建（在 macOS / Linux 上为 Windows / Linux 出包）

依赖 `tools/zig-rc`、`tools/zig-cc` 等脚本；脚本优先使用 `ZIG` 环境变量，其次 `/usr/local/zig/zig`，否则使用 `PATH` 中的 `zig`（CI 安装 Zig 0.17.1）：

- **Windows MSVC / GNU**：`embed-resource` 需要资源编译器。用 `tools/zig-rc` 冒充 `llvm-rc`，
  并设置 `RC_<target>` 环境变量指向它。MSVC 目标还需 `+crt-static`（见 `.cargo/config.toml`）以静态链接 CRT、
  不依赖 vcruntime；静态 CRT 库需构建机装有 Visual Studio / Build Tools。
  ```bash
  RC_x86_64_pc_windows_msvc=$PWD/tools/zig-rc cargo build --target x86_64-pc-windows-msvc
  ```
  Windows GNU 交叉 release 需显式导出 `GPUI_SHADERS_DIR=$PWD/tools/shaders-out`（`.cargo/config.toml`
  不再写死本机绝对路径；Windows 原生 MSVC 构建会自动调用 `fxc.exe`，无需该变量）。
- **Linux（glibc / musl）**：`tools/zig-cc` 把 cargo 的 target triple 翻译为 zig 的 target query，
  同时用于 `CC_<target>` 与 `CXX_<target>`（`freetype-sys` 需 C++ 编译）；`RUST_FONTCONFIG_DLOPEN=1`
  让 `yeslogic-fontconfig-sys` 走 dlopen、跳过 pkg-config 交叉检测。
  ```bash
  CC_x86_64_unknown_linux_gnu=$PWD/tools/zig-cc CXX_x86_64_unknown_linux_gnu=$PWD/tools/zig-cc \
  RUST_FONTCONFIG_DLOPEN=1 cargo build --target x86_64-unknown-linux-gnu
  ```
- `vendor/gpui_platform_linux` 为依赖补丁（`[patch.crates-io]`）：修复 32 位 ARM 上把 X11 窗口 id（u64）
  传给 `ashpd::WindowIdentifier::from_xid`（参数为 `c_ulong`，32 位为 u32）导致的类型不匹配。

## 运行依赖（三平台自包含）

- **macOS**：只链接系统框架（AppKit / Metal / CoreText / Foundation 等）并使用系统字体，
  **不依赖 Xcode 或 Command Line Tools**。
- **Windows**：`+crt-static` 静态链接 CRT，**不依赖 vcruntime140.dll / msvcp140.dll 等 VC++ 运行库**，
  产物在 Windows 上双击即可运行。
- **Linux**：musl 目标可静态链接（`libc.a` 等，自带 self-contained 运行库）；glibc 目标依赖目标系统的
  glibc / libxkbcommon / fontconfig（构建机需 `libxkbcommon-dev`、`libxkbcommon-x11-dev`）。
- 界面字体只用各平台系统自带字体（macOS 宋体/黑体、Windows 宋体/雅黑、Linux Noto CJK），不随包分发。

## 操作流程

1. 点「开始扫描」（或先「选择目录…」加入自选范围，可多次选择追加；也可直接在自选目录输入框手动键入/粘贴路径，
   支持 `~` 展开与带引号的路径）。
   输入框支持左右/Home/End、退格/Delete、Cmd/Ctrl+左右跳到行首/行尾、Cmd/Ctrl+退格/Delete 删除到行首/行尾、
   Cmd/Ctrl+V 粘贴（目录/后缀输入框多行会转成逗号分隔）；Esc 在无浮层时让输入框失焦。
   目录选择与复扫前都会校验：不存在/非目录/符号链接/范围过大都会拒绝并提示。
2. 根目录逐层展开核对；点整行可展开目录或勾选文件，工具栏支持「展开全部 / 折叠全部 / 全选 / 清空」，
   根级行提供「全选此根 / 取消全选」；看每行类别/规则/日期与「含保留 N 项」徽标。
3. 勾选要清理的项，点「清理所选」→ 确认清单（分类汇总、完整可滚动清单、AI 安全复核）→ 执行。
   确认框说明：优先移入废纸篓/回收站（可恢复），失败则直接删除；目录仅变空后删除；扫描根不删。
4. 看底部批次状态；点「复扫」用相同范围核对，清理后按路径保留树的展开状态。

## 设置与大模型辅助

- 顶栏「设置」打开设置面板：「扫描设置」可配置扫描文件格式后缀（默认留空 = 全部文件，可清空；支持 `log`、`.log`、`*.log` 写法，`*` 视为全部文件；未命中后缀的文件作为保留项不进树，也不会导致父目录被删）；「大模型」可配置 Base URL、API Key、接口格式（OpenAI Chat / OpenAI Responses / Anthropic Messages）与模型列表（点「获取模型列表」拉取，只能从列表选择模型，不能手输）。API Key 默认掩码显示，可用按钮或 Cmd/Ctrl+L 切换显示。
- 配置大模型后，顶栏「开始扫描」变为「AI 辅助扫描」、底部「清理所选」变为「AI 辅助清理所选」、「复扫」变为「AI 辅助复扫」。扫描/复扫会请求 AI 给出规则建议（显示在右侧「AI 建议」），清理确认时会请求 AI 对所选清单做安全复核；AI 仅提供建议，不会自动改动规则或代替你确认。未配置时保持原行为。
- 配置持久化到 `~/.config/ns-clean/config.json`（Unix 权限 0600），包含后缀过滤、Base URL、API Key、模型、接口格式与范围开关；测试构建不写用户配置。
- 所有输入框聚焦显示闪烁光标，光标按实际编辑位置渲染；支持左右/Home/End、退格/Delete、Cmd/Ctrl+左右跳到行首/行尾、Cmd/Ctrl+退格/Delete 删除到行首/行尾、Cmd/Ctrl+V 粘贴；文本左对齐，光标为独立竖线不挤占文字。
- 设置/软件介绍/确认弹层支持点击遮罩关闭、Esc 关闭、内容区阻止冒泡与滚动；顶栏「软件介绍」可打开完整规则说明。

## 结构

```
src/main.rs      GPUI 界面（清痕，古风金玉；窗口控制按平台 cfg；含 UI 交互测试）
src/scan.rs      规则根（按平台）+ 并行扫描 + 分类 + 危险根校验 + 后缀过滤
src/tree.rs      仅候选文件的树构建、三态勾选、父选子全选、展开状态保留
src/executor.rs  只删末级文件 + 条件删空目录 + 平台回收站（macOS 批量 JXA）+ 批次清单
src/llm.rs       大模型接口格式适配（OpenAI Chat / Responses / Anthropic Messages）与测试
src/config.rs    配置持久化（~/.config/ns-clean/config.json）与测试
tools/           zig-rc / zig-cc 交叉构建包装脚本
vendor/          gpui_platform_linux 补丁（armv7 类型修复）
```

## 多平台 / 多架构交叉构建（无需系统运行时依赖）

全部产物零系统依赖（macOS 免 Xcode / Windows 免 vcruntime / Linux 免额外运行时）：

| 目标 | 特性 | 状态 |
| --- | --- | --- |
| `x86_64-apple-darwin` | macOS release | ✅ 已验证 |
| `x86_64-unknown-linux-musl` | Linux x86_64 静态 | ✅ release |
| `aarch64-unknown-linux-musl` | Linux ARM64 静态 | ✅ release |
| `armv7-unknown-linux-musleabihf` | Linux ARMv7 静态 | ✅ release |
| `x86_64-unknown-linux-gnu` | Linux x86_64 动态 | ✅ release |
| `aarch64-unknown-linux-gnu` | Linux ARM64 动态 | ✅ release |
| `armv7-unknown-linux-gnueabihf` | Linux ARMv7 动态 | ✅ release |
| `x86_64-pc-windows-gnu` | Windows x86_64 动态 | ✅ release 链接（见下） |
| `i686-unknown-linux-gnu` | Linux i686 | ✅ check |

构建脚本与依赖见 `tools/` 与 `vendor/`。关键说明：

- **Windows release DXBC shader**：gpui_renderer_d3d11 在 release 需用 fxc/dxc 编译 HLSL→DXBC。
  交叉构建（无 fxc.exe）通过 `GPUI_SHADERS_DIR` 提供预编译 `.cso` 实现；本机 macOS 无法跑 dxc，故 Windows release 交叉链接链路验证通过，但需有效 `.cso`：
  ```
  tools/build-d3d11-shaders.sh [path-to-dxc]
  ```
  并在调用 cargo 前设置 `export GPUI_SHADERS_DIR=$(pwd)/tools/shaders-out`。
  - Linux/Windows 主机可内置 dxc 一行编译（同上脚本）。
  - 在 Windows 主机上直接 `cargo build --release` 自动走 fxc，无需此脚本。
- Windows 链接使用 MinGW（zig）CRT 静态、系统导入库动态，不依赖 vcruntime；
  vendor 内 `vendor/libunwind/libunwind-x86_64.a` 由 zig 官方源码构建，供 Rust panic unwind。
- 全部 `cargo check --all-targets` / `cargo clippy --all-targets` / `cargo test` 在本机零警告零报错（无 `#[allow]`）。

## Windows release 链接兜底（无 dxc 时）

gpui_renderer_d3d11 在 release 必须有效 `.cso`（DXBC）。`GPUI_SHADERS_DIR`
指向预编译 `.cso` 目录即可让链接通过；本机无 dxc，由脚本生成占位 blob 使
链接通过（16 个，运行时 D3D11 会降级）。

```
export GPUI_SHADERS_DIR=$(pwd)/tools/shaders-out
cargo build --release --target x86_64-pc-windows-gnu
```

真正可用 Windows release：Windows 主机直接 `cargo build --release`，自动走
fxc；或在任何能跑 Linux dxc 的环境用 `tools/build-d3d11-shaders.sh` 生成有效
.cso。本机 podman 镜像无法稳定运行 dxc（动态链接器段错误），故仅见上述
兜底链路。

## GitHub Actions 构建与发布

工作流：`.github/workflows/build-release.yml`

- **触发条件**：仅推送 `v*` tag 触发构建；`main` 与其他分支 push 不构建（版本号由 tag 决定，不再有 main 快照构建）。
- **构建矩阵**（9 个平台/架构组合）：

  | 平台 | 架构 | 目标三元组 | Runner |
  | --- | --- | --- | --- |
  | macOS | x86_64 | `x86_64-apple-darwin` | `macos-15-intel` |
  | macOS | arm64 | `aarch64-apple-darwin` | `macos-15-intel`（交叉编译，与 x86_64 同一作业内构建） |
  | Windows | x86 | `i686-pc-windows-msvc` | `windows-latest` |
  | Windows | x86_64 | `x86_64-pc-windows-msvc` | `windows-latest` |
  | Windows | arm64 | `aarch64-pc-windows-msvc` | `windows-11-arm` |
  | Linux | x86 | `i686-unknown-linux-gnu` | `ubuntu-latest` |
  | Linux | x86_64 | `x86_64-unknown-linux-musl` | `ubuntu-latest` |
  | Linux | arm32 | `armv7-unknown-linux-musleabihf` | `ubuntu-latest` |
  | Linux | arm64 | `aarch64-unknown-linux-musl` | `ubuntu-latest` |

  > macOS 已不支持 32 位 x86 / ARM32，Rust 也没有对应标准库目标；Windows ARM32
  > （`thumbv7a-pc-windows-msvc`）没有 rustup 标准库，因此这三个组合不在矩阵中。
- **产物类型与命名**：
  - Windows：`ns-clean-<版本>-windows-<架构>.exe`（独立可执行文件，静态 CRT）。
  - Linux：`ns-clean-<版本>-linux-<架构>.deb` 与 `.rpm`（安装到 `/usr/bin/ns-clean`，附带 `.desktop` 与文档；架构映射 `x86_64→amd64/x86_64`、`x86→i386/i686`、`arm32→armhf/armv7hl`、`arm64→arm64/aarch64`）。
  - macOS：`ns-clean-<版本>-macos-<架构>.dmg`（内含 `ns-clean.app` 与 `/Applications` 链接，已做 ad-hoc 签名，未公证）。
  - tag 构建的 `<版本>` 即 tag 名（如 `v0.0.1`）。
- **tag 发布**：推送 `v0.0.1` 这类 tag 时，构建全部矩阵后创建同名 GitHub Release（名称 `清痕 v0.0.1`），并把全部平台/架构产物（如 `ns-clean-v0.0.1-macos-arm64.dmg`、`ns-clean-v0.0.1-windows-x86_64.exe`、`ns-clean-v0.0.1-linux-x86_64.deb` / `.rpm`）上传到该 Release。
- **构建方式**：macOS 将 x86_64（原生）与 arm64（交叉编译）合并在**单个** `macos-15-intel` 作业内顺序构建（避开 GitHub 托管 macOS runner 容量紧张导致第二次申请 runner 一直排队、无法分配的问题，也省一半 macOS 计费分钟数），用 `hdiutil` 生成 DMG（`.app` 内含 `icon.icns`）；Windows 原生 MSVC 构建（自动定位 `fxc.exe` 编译 D3D11 着色器）并直接产出 `.exe`；Linux 在 `ubuntu-latest` 安装 Zig 0.17.1 交叉构建各架构，用 `dpkg-deb` 与 `rpmbuild` 生成 `.deb` / `.rpm`（含应用图标与 `.desktop`）。

## 已知边界

- Windows release DXBC shader：跨平台无 dxc 编译器（macOS/Linux 主机均缺失
  可用 dxc，npm/GitHub 无独立编译器包），仅能保证链接通过占位；运行时真实
  D3D11 图形依赖需 fxc/容器 dxc。
- 其余七平台/五架构/九交叉目标（macOS + Linux x86_64/ARM64/ARMv7，x86_64-pc-windows-gnu）
  已零警告构建。
