# 开发命令

命令默认从仓库根执行；`(cd … && …)` 表示仅在子 shell 切换目录。先核对 [工具链](project.md#工具链与平台)；如果用 FVM，确保 `flutter` 和 `dart` 都来自同一套固定版本。

## 初始化与运行

```sh
flutter pub get
dart run melos bootstrap
flutter devices
(cd apps/rpass && flutter run -d macos)
```

`flutter run` 的设备 ID 按 `flutter devices` 替换。需要编译验证时，从 `apps/rpass` 执行对应的 `flutter build apk --debug`、`flutter build macos --debug` 或 `flutter build windows --debug`。发布命令、签名和打包以 [工作流](../.github/workflows) 为准。

## 格式与静态分析

- 对修改的 Dart 源文件运行 `dart format <文件>`；只检查可用 `dart format --output=none --set-exit-if-changed <文件>`。
- 工作区分析：`dart run melos analyze`。Flutter 包也可在包目录运行 `flutter analyze`，纯 Dart 包可用 `dart analyze`。
- CI 格式命令见 [ci.yml](../.github/workflows/ci.yml)：`dart run melos format --ignore="*generated*" --ignore="keepass_core" --set-exit-if-changed -o none`。
  Melos 的 `--ignore` 匹配包名，不会单独排除包内的 `generated/` 目录。

## 代码生成

- 本地化：更新 [`zh.arb`](../apps/rpass/lib/src/l10n/zh.arb)（模板）和 [`en.arb`](../apps/rpass/lib/src/l10n/en.arb)，运行 `(cd apps/rpass && flutter gen-l10n)`；输出目录由 [`l10n.yaml`](../apps/rpass/l10n.yaml) 指定。
- FRB：修改 Rust 桥接 API 后，使用与 [`keepass_core/pubspec.yaml`](../packages/keepass_core/pubspec.yaml) 的 `flutter_rust_bridge` 同版本的 codegen，运行 `(cd packages/keepass_core && flutter_rust_bridge_codegen generate)`。配置在 [`flutter_rust_bridge.yaml`](../packages/keepass_core/flutter_rust_bridge.yaml)；一起检查 `lib/src/rust/` 和 `rust/bridge/src/frb_generated.rs`。
- 应用的 `json_serializable` 配置在 [`build.yaml`](../apps/rpass/build.yaml)。仅在修改其生成输入时，从 `apps/rpass` 运行 `dart run build_runner build`；手写 AutoRoute 路由不需要生成。

## 测试

按改动选测试。下列用例不依赖外部 WebDAV 服务：

```sh
(cd apps/rpass && flutter test test/method)
(cd packages/common_native_channel && flutter test)
(cd packages/lan_fill_server && dart test)
(cd packages/remote_fs && dart test test/adapter/local_test.dart)
(cd packages/webdav_client && dart test test/webdav_client_test.dart --name '^(Auth|utils|WebdavXml|Client config) ')
```

CI 使用 `dart run melos test`，按包类型运行测试。当前 [`remote_fs` 的 WebDAV 测试](../packages/remote_fs/test/adapter/webdav_test.dart) 和 [`webdav_client` 的 `Client integration`](../packages/webdav_client/test/webdav_client_test.dart) 使用写死的外部服务配置，会发起读写、重命名和删除；未替换为受控测试配置前，使用上面的离线子集。

Rust 按 [CI](../.github/workflows/ci.yml) 分层验证；Linux 先装 [Enigo 系统依赖](project.md#工具链与平台)：

```sh
(cd packages/keepass_core/rust && cargo clippy --lib)
(cd packages/keepass_core/rust/bridge && cargo check --tests && cargo test)
(cd packages/keepass_core/rust/keepass && cargo test --all-features)
# CI 还在 rust/keepass 下用已安装的 cargo-hack 检查 feature 组合：
(cd packages/keepass_core/rust/keepass && cargo hack check --feature-powerset --no-dev-deps)
```

FFI 端到端用例位于 [`keepass_core/example/integration_test/`](../packages/keepass_core/example/integration_test)，例如 macOS 上运行 `(cd packages/keepass_core/example && flutter test integration_test/app_test.dart -d macos)`。原生插件示例的 `integration_test/` 也应在相应宿主或设备上运行。Android 系统自动填充另在启用了 Autofill Service 的 Android 设备或模拟器验证，Flutter 单测不能覆盖系统交互。
