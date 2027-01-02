# NearDesk 协作基准

## 命名与入口

- 产品、窗口和应用包使用 NearDesk，命令行和 Linux 包使用 `neardesk`。Cargo 包名用 `neardesk-*`，Rust 模块引用用 `neardesk_*`。
- 桌面与 CLI 入口为 `crates/app/src/main.rs`，会话授权和剪贴板逻辑见同目录的 `session.rs`、`clipboard.rs`。
- `crates/protocol` 定义握手、连接码与消息，`crates/transport` 负责 QUIC 与中继连接。`crates/capture`、`crates/codec`、`crates/input` 分别负责采集、编解码和输入注入。自建中继见[部署说明](deploy/iroh-relay/README.md)。

## 修改与文档

- 先用 `git status -sb`、`git branch -vv` 和 `git worktree list` 核对分支、上游与工作树。主工作树干净时在 main 执行 `git pull --ff-only`，基于同步后的提交创建或复用独立任务工作树。若有未提交修改，保留现场，在独立工作树同步基准。不要覆盖他人修改、自动暂存或强推。
- 在任务工作树编辑、测试、提交。检查差异，只提交本次变更。不要提交构建产物、凭据、连接码或私人路径。
- [README](README.md) 面向使用者，按功能和使用流程组织。不要写 M1、M2、M3 等里程碑、内部验收、旧名迁移或开发过程。技术细节用功能名称链接到[架构设计](DESIGN.md)、[使用指南](docs/USER-GUIDE.md)或相关专题文档。

## 验证与打包

- 仅改文档时，检查渲染结果、标题、相对链接和命令路径。提交前执行 `git diff --cached --check`。
- Rust 改动按影响范围选择以下命令。跨模块改动跑完整组，涉及可选后端时再给 build、test、check 和 clippy 加上 `--all-features`，放在 Clippy 的 `--` 之前。

```sh
cargo fmt --all --check
cargo build --locked --workspace
cargo test --locked --workspace
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
```

- 按[三端打包指南](docs/PACKAGING.md)使用 Linux 的 `packaging/linux/package-deb.sh`、macOS 的 `packaging/macos/package-dmg.sh` 或 Windows 的 `packaging/windows/package-installer.ps1`。分别记录构建架构、包内容、校验值和目标系统实测结果。交叉编译、脚本语法或占位包结构检查不能证明原生启动、签名和系统权限正常。

## GitHub Release Notes

- 每次发版在 [docs/releases](docs/releases) 中提交与标签同名的英文 Markdown 文件，如 [v0.1.1.md](docs/releases/v0.1.1.md)。标题使用版本标签，正文和链接文字全部使用英文。
- 对照上一正式版与本次标签的实际差异，开头用一两句概括用户收益。按需使用 What’s new、Improvements and fixes、Upgrade notes 等小节，写明新增功能、体验优化、修复及必要的兼容性或迁移操作。首版介绍核心功能，后续版本不重复通用产品介绍。
- 不写测试报告、CI 状态、跑分、验收记录、内部实现过程或大段安装与校验命令。安装与使用细节链接到对应版本文档。
- 发布前检查文案与实际界面、命令和链接一致，发布后回读 GitHub 正文。修订历史说明时同步更新对应文件，仅修改 Release 正文，保留标签、标题和附件。

## 远程协助安全

- 默认无密码桌面连接须由被控端核对身份并明确授权，30 秒未确认则拒绝。仅在被控端主动开启并设置访问密码（6–64 个可见字符、最长 128 字节 UTF-8、不含空格与控制字符），且主控端同时提供有效连接码与正确密码时，才允许跳过 30 秒人工确认直接建立控制会话；密码错误、未开启或触发限流时直接拒绝且不降级为确认弹窗。
- 被控端访问密码读写严格绑定 `host_identity.lock` 排他锁（仅持有主身份锁的实例可编辑与加载，接管锁或开启共享前自动重载磁盘最新配置），仅在配置目录以 `0600` 权限原子存储加盐 PBKDF2-HMAC-SHA256 哈希，不落盘明文，连续校验失败 5 次后锁定 60 秒并限制并发 PBKDF2 任务数防暴力破解与 CPU 耗尽。
- 处于共享连接中或存在待确认接入请求时，被控端在界面与处理层双重禁止修改、开启、关闭、生成、复制或清除访问密码，并立即关闭密码弹窗且清空未保存草稿，防止远端控制者持久化提权或通过剪贴板/画面窃取草稿。空闲监听时修改密码或关闭开关仅影响后续新连接；刷新并作废旧码仍立即撤销旧连接码并断开当前会话。
- 无论通过人工确认还是访问密码接入，均保持仅查看时禁止注入输入、随时可一键切换仅查看或断开、断开或降权时释放全部按键。仅在进程内合成回环基准使用 `--auto-accept`。
- 仅在允许控制且双方启用同步时传送新复制的 UTF-8 文本，每条最多 1 MiB。任一端关闭或切换为仅查看时停止同步。主控端临时密码严格绑定目标设备并在会话结束或切换连接码时清空。测试使用模拟或隔离剪贴板，禁止记录真实剪贴板内容、连接码和访问密码。
