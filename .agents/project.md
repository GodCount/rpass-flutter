# 项目概览

Rpass（Record Password）以 KeePass KDBX 作为密码库，提供凭据管理、密码生成、导入导出、生物识别解锁、自动填充和远程同步。

## 工作区

以根 [pubspec.yaml](../pubspec.yaml) 的 `workspace` 为准；成员共享根 `pubspec.lock`。

- [`apps/rpass`](../apps/rpass/pubspec.yaml)：Flutter 主应用，负责界面、路由、状态、系统交互和功能编排。
- [`packages/keepass_core`](../packages/keepass_core/README.md)：Flutter/Rust 桥接；Rust workspace 包含 `bridge`、`keepass`、`utils_proc_macro`，涵盖 KDBX 和桌面输入模拟。
- [`packages/common_native_channel`](../packages/common_native_channel/pubspec.yaml)：可复用 Flutter 原生插件，如应用列表、前一焦点窗口等平台能力。
- [`packages/lan_fill_server`](../packages/lan_fill_server/README.md)：纯 Dart 局域网传输，含客户端、服务端和 DTO，供手机到桌面的填充和文件传输使用。
- [`packages/remote_fs`](../packages/remote_fs/lib/remote_fs.dart)：纯 Dart 文件接口，封装本地文件和 WebDAV 两种适配器。
- [`packages/webdav_client`](../packages/webdav_client/pubspec.yaml)：`remote_fs` 使用的纯 Dart WebDAV 客户端，基于 Dio 和 XML。

`example/` 用于包的示例和设备集成测试，不是主应用，也不是根 workspace 成员。

## 工具链与平台

- Flutter 按 [`.fvmrc`](../.fvmrc) 和工作流固定为 `3.38.10`；workspace Dart 约束为 `>=3.10.0 <4.0.0`。
- Rust 由 [`rust-toolchain.toml`](../rust-toolchain.toml) 固定为 `1.97.1`。`keepass_core` 的 native assets hook 在 Flutter 构建时调用 Cargo，通常不需要先手工拷贝动态库。
- Melos 配置在根 `pubspec.yaml`，当前约束 `^8.8.0`；可从根目录通过 `dart run melos` 使用工作区版本。
- 当前发布工作流产出 Android APK、macOS DMG、Windows ZIP；存在 iOS、Linux runner，但没有对应发布工作流，不能据此认定功能与已发布平台一致。
- Android 构建使用 JDK 17；macOS 和 Windows 构建使用各自宿主的 Flutter 原生工具链。Linux CI 为 Enigo 安装 `libxkbcommon-dev`、`libwayland-dev`、`libxkbcommon-x11-dev`。

## CI 与发布

- [CI](../.github/workflows/ci.yml) 面向提交到 `master` 的 PR，检查 Dart 格式、Melos 分析和测试、Rust Clippy 及各 crate 的测试或 feature 组合。
- [发布工作流](../.github/workflows/release.yml) 由手动触发，用主应用 `pubspec.yaml` 的版本生成标签和发布草稿，并收集各平台产物。验证本地功能不需要发布签名材料。
- 目录、版本、命令或平台矩阵有变动时，以清单、锁文件和工作流为准，并更新受影响的本指南。
