# rust-gpui-browser

一个追求「快、省内存」的浏览器原型：窗口、标签栏和地址栏用 Rust + [GPUI](https://github.com/zed-industries/gpui) 画，
网页由可替换的引擎画（目前是 CEF，也就是可嵌入的 Chromium）。

状态：**原型**。在云端 Linux（无显卡）上跑通并测过。Windows 版只在自动编译机器上跑过冒烟测试
（能启动、能嵌入并加载网页），还没有人在真机上用过，见 [docs/windows-verification.md](docs/windows-verification.md)。
和计划不一样的地方、踩过的坑、内存数字都在 [implementation-notes.md](implementation-notes.md)。

## 现在能做什么

- 标签：新建、切换、关闭；`target=_blank` 的链接变成新标签
- 地址栏：输入网址或搜索词回车；后退、前进、刷新；标题和网址随页面更新
- 网页作为系统子窗口直接嵌在工具栏下面，随窗口缩放
- 「休眠」后台标签：释放它的网页进程，只留标题和网址，点回去时重新加载
- 快捷键：`Ctrl+T` 新标签，`Ctrl+W` 关闭，`Ctrl+L` 地址栏，`Ctrl+R` / `F5` 刷新

## 代码结构

| 文件 | 作用 |
|------|------|
| `src/engine.rs` | 引擎接口 `Engine`。外壳只认这个接口，里面没有任何 CEF、X11、Win32 的类型 |
| `src/shell.rs` | GPUI 外壳：标签栏、工具栏、网页区域 |
| `src/tabs.rs` | 标签数据模型（纯逻辑，有单元测试） |
| `src/address.rs` | 把地址栏输入变成网址或搜索（有单元测试） |
| `src/text_input.rs` | 地址栏输入框，改自 GPUI 的 `examples/input.rs`，支持输入法 |
| `src/cef_engine/mod.rs` | `Engine` 的 CEF 实现，只用 CEF 的跨平台接口 |
| `src/cef_engine/native_x11.rs` | Linux：摆放、显示、隐藏、聚焦子窗口 |
| `src/cef_engine/native_win.rs` | Windows：同样的事，用 `SetWindowPos` / `ShowWindow` / `SetFocus` |
| `bench/measure.py` | 内存对比脚本（Linux） |

换引擎（比如 Servo）只需要再写一个 `Engine` 的实现，外壳不用改。

## 编译和运行

需要 Rust 1.100 或更新、CMake、Ninja。第一次编译会自动下载约 200 MB 的 CEF。

```sh
cargo run --release -- --url=https://example.com
```

- Linux：需要 X11（Wayland 桌面下通过 XWayland 运行）和 Vulkan 驱动。
- Windows：需要 Visual Studio 2022 的 C++ 工具和 Windows SDK。不想装的话，
  每个 Pull Request 的 **Windows build** 检查会产出可直接运行的压缩包。

常用参数：

| 参数 | 作用 |
|------|------|
| `--url=<网址>` | 启动时打开，可重复，每个一个标签 |
| `--report-ready` | 所有启动标签加载完后在标准输出打印 `READY` |
| `--discard-background-when-loaded` | 加载完后休眠所有后台标签，打印 `DISCARDED` |
| 其它 `--开关` | 原样交给 Chromium，例如 `--disable-gpu` |

环境变量 `BROWSER_PROFILE_DIR` 指定存放 Cookie 和缓存的文件夹；`HTTPS_PROXY` 会作为代理使用。

## 测试

```sh
cargo test          # 单元测试
python3 bench/measure.py --help   # 内存对比
```
