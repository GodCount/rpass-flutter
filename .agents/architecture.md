# 架构与代码定位

## 启动、路由与状态

- [`lib/main.dart`](../apps/rpass/lib/main.dart) 初始化窗口、生物识别能力、原生通道、Rust 和应用状态；[`app.dart`](../apps/rpass/lib/src/app.dart) 组装主题、语言、路由和生物识别上下文。
- [`route.dart`](../apps/rpass/lib/src/route.dart) 手写 AutoRoute 移动端和桌面端路由树，`AuthGuard` 根据 KDBX 是否解锁控制导航。路由声明随页面维护，通过 [`page/route.dart`](../apps/rpass/lib/src/page/route.dart) 导出。
- [`store/index.dart`](../apps/rpass/lib/src/store/index.dart) 聚合设置、本地文件信息和 KDBX controller；设置由 [`store/settings/`](../apps/rpass/lib/src/store/settings) 中的 controller/service 管理，普通偏好走 SharedPreferences。
- [`page/root_page.dart`](../apps/rpass/lib/src/page/root_page.dart) 串联托盘、快捷键、后台锁定和原生自动填充事件。改设置或生命周期时，检查读取默认值、保存、即时通知和下次启动是否一致。

## 密码库与同步

- 创建、解锁、外部导入和改主密码入口在 [`page/auth_kdbx/`](../apps/rpass/lib/src/page/auth_kdbx)；`KdbxController` 掌管当前 KDBX、分组和摘要缓存、事件订阅及锁库清理；[`kdbx/`](../apps/rpass/lib/src/kdbx) 组织条目处理、导入适配和填充逻辑。
- 从 Dart 公开入口 [`keepass_core.dart`](../packages/keepass_core/lib/keepass_core.dart) 到 Rust API [`rust/bridge/src/api/`](../packages/keepass_core/rust/bridge/src/api)，再到 [`rust/keepass/`](../packages/keepass_core/rust/keepass) 的 KDBX 实现。改桥接签名时同步生成 Dart 和 Rust 绑定，并检查调用方。
- [`store/kdbx/controller.dart`](../apps/rpass/lib/src/store/kdbx/controller.dart) 中的 `SyncKdbxController` 编排打开远程库、合并、写回；应用层 [`remotes_fs/`](../apps/rpass/lib/src/remotes_fs) 保存、恢复同步配置，文件操作经 `remote_fs` 转给本地或 `webdav_client`。改同步时覆盖首次上传、已有文件合并、取消解锁、写入失败及重试。
- [`context/biometric.dart`](../apps/rpass/lib/src/context/biometric.dart) 对接生物识别存储。修改凭据更新路径时，同时核对改主密码、同步触发的凭据更新以及禁用/清除后的重新解锁。

## 三条填充路径

- **桌面自动输入**：[`kdbx/auto_type.dart`](../apps/rpass/lib/src/kdbx/auto_type.dart) 解析序列，[`kdbx/auto_fill.dart`](../apps/rpass/lib/src/kdbx/auto_fill.dart) 恢复目标窗口焦点并调用 Enigo。语法可在单测验证；焦点、权限和实际键盘输入需要目标平台验证。
- **Android 系统自动填充**：[`autofill/`](../apps/rpass/android/app/src/main/kotlin/com/godcount/rpass/autofill) 含 `MyAutofillService`、`AutofillActivity` 和解析 `AssistStructure` 的 `ViewStructureParser`。[`NativeChannel.kt`](../apps/rpass/android/app/src/main/kotlin/com/godcount/rpass/NativeChannel.kt) 与 [`native/platform/android.dart`](../apps/rpass/lib/src/native/platform/android.dart) 对接，由根页面处理数据库匹配并响应系统。改字段识别或通道载荷时，核对表单、锁库/解锁及无匹配场景。
- **局域网填充/传输**：[`context/lan_fill_server.dart`](../apps/rpass/lib/src/context/lan_fill_server.dart) 管扫码、设备确认、连接状态及回调，[`lan_fill_server`](../packages/lan_fill_server/lib/lan_fill_server.dart) 管客户端、服务端和协议数据。协议变更核对两端、旧版本互通及取消、断连后的清理；不要为了测试跳过设备确认。

## 界面和平台代码归属

- 应用页面在 [`page/`](../apps/rpass/lib/src/page)，可复用组件在 [`widget/`](../apps/rpass/lib/src/widget)，主题在 [`theme/`](../apps/rpass/lib/src/theme)，界面字符串通过 [`i18n.dart`](../apps/rpass/lib/src/i18n.dart) 读取。
- Android 自动填充等应用专属交互留在 `apps/rpass`；可复用平台能力在 [`common_native_channel`](../packages/common_native_channel/lib/common_native_channel.dart)，两套通道不能混用。
