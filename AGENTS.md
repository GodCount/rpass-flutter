# Rpass 开发指南

Rpass 是 Flutter 密码管理应用。Dart Pub workspace 的主应用在 `apps/rpass/`，KeePass 数据库和桌面输入模拟通过 `packages/keepass_core/` 的 Rust 桥接实现。

## 开始前

- [项目概览](.agents/project.md)：工作区成员、平台支持、工具链和 CI。
- [开发命令](.agents/commands.md)：依赖安装、运行、代码生成和分层测试。
- [开发规范](.agents/rules.md)：变更范围、代码风格、兼容性与验证。
- [架构与定位](.agents/architecture.md)：涉及数据库、同步、自动填充、原生交互或设置生命周期时，先定位对应链路。

## 核心约定

- 先读邻近实现和测试；保留已有工作区改动，不在当前任务中顺手重构、升级依赖或统一旧命名。
- 遵循仓库的 `analysis_options.yaml` 和 `dart format`；包内导入优先用相对路径，跨包使用该包的公开入口。
- 修改生成文件的来源，再运行对应生成器；新增界面文案同步更新中文和英文 ARB。
- 数据库格式、持久化键、平台通道和局域网协议变更要考虑旧数据、旧客户端以及取消或失败后的状态。
- 验证使用合成凭据和临时数据库。不要向日志、测试夹具或文档写入真实秘密；本地测试不要使用仓库中写死的外部 WebDAV 配置。
- Flutter 包使用 `flutter test`，纯 Dart 包使用 `dart test`；跨语言、原生或设备行为需要对应层的验证。交付时说明已运行和未覆盖的检查。
