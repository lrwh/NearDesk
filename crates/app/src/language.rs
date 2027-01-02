//! UI text is resolved at paint time, including pending notifications.
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Chinese,
}

macro_rules! messages {
    ($($key:ident => $en:literal, $zh:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Msg { $($key,)* }
        impl Language {
            pub fn text(self, key: Msg) -> &'static str {
                let (en, zh) = match key { $(Msg::$key => ($en, $zh),)* };
                match self { Self::English => en, Self::Chinese => zh }
            }
        }
        #[test]
        fn every_message_has_both_translations() {
            for key in [$(Msg::$key,)*] {
                let en = Language::English.text(key);
                let zh = Language::Chinese.text(key);
                assert!(!en.is_empty() && !zh.is_empty());
                assert_ne!(en, zh, "{key:?}");
                assert!(!en.chars().any(|c| ('一'..='龥').contains(&c)));
            }
        }
    };
}

messages! {
    AutoSave => "Save new connection codes in the system vault", "自动将新设备连接码保存到系统凭据库";
    AutoDownload => "Automatically check and download stable updates", "自动检查并下载正式版更新";
    CheckNow => "Check for updates", "检查更新";
    Current => "Up to date", "已是最新版本";
    Checking => "Checking…", "正在检查…";
    Download => "Download", "下载更新";
    Downloading => "Downloading and verifying…", "正在下载并校验…";
    Install => "Open installer", "打开安装包";
    Opened => "Installer opened", "已打开安装包";
    Opening => "Opening installer…", "正在打开安装包…";
    FailedUpdate => "Update failed. Retry or visit GitHub.", "更新失败，请重试或前往 GitHub";
    UpdateReady => "Update available", "有可用更新";
    InstallIdle => "Stop sharing before installing.", "请先关闭共享再安装";
    InstallHelp => "Confirm installation in the system installer.", "下载并校验后，由你确认安装";
    SavePrefs => "Could not save preferences.", "无法保存偏好设置";
    Updates => "Updates", "版本更新";

    SaveLanguage => "Could not save language. This change applies until exit.", "无法保存语言偏好，本次运行仍生效";
    Relay => "Relay", "中继";
    Local => "This device", "本机";
    Theme => "Switch light / dark theme", "切换浅色 / 深色";
    Personal => "Personal", "自用版";
    Encrypted => "Encrypted", "端到端加密";
    Home => "Remote desktop", "远程控制";
    History => "Recent", "最近连接";
    Settings => "Settings", "高级设置";
    Refreshed => "Code refreshed. All old codes are now invalid.", "已刷新连接码，旧连接码已失效";
    HistoryFailed => "Could not save recent connections.", "最近连接保存失败";
    Waiting => "Waiting for approval", "等待对方确认";
    Connecting => "Connecting to remote device", "正在连接远程设备";
    Sending => "Sending connection request", "正在发送连接请求";
    Securing => "Establishing a secure connection", "正在建立安全连接";
    Secured => "End-to-end encryption active", "已建立端到端加密连接";
    LocalPrint => "Your fingerprint", "本机指纹";
    EscapeHint => "Press Esc to cancel the connection.", "按 Esc 键可取消连接";
    VerifyLocal => "Ask the host to check this fingerprint first.", "请让对方核对本机节点指纹后再授权";
    Cancel => "Cancel connection", "取消连接";
    RefreshFailed => "Old codes remain valid. Check permissions and close other instances.", "刷新失败，旧码未撤销，请检查配置权限或其他实例";
    ListenerFailed => "Old codes revoked. Turn sharing back on to try again.", "旧码已撤销，新监听启动失败，请重新开启共享";
    IdentityFailed => "Sharing stopped. Could not save this device’s identity.", "无法保存本机身份，已停止共享";
    Expired => "Code expired. Paste a new code in Recent.", "连接码已失效，请在最近连接中粘贴新码更新";
    Denied => "Request declined or timed out.", "对方已拒绝请求或确认超时";
    MissingRelay => "No relay in code. Copy again when the relay is ready or set a custom relay.", "连接码缺少中继，请等对方中继就绪后重新复制，或配置自定义中继";
    Invalid => "Invalid code. Paste the code again.", "连接码无效，请重新粘贴";
    NetworkFailed => "Could not start networking. Check the relay URL and network.", "网络初始化失败，请检查中继地址和网络";
    ShareFailed => "Cannot share. Check screen recording and input permissions.", "无法共享，请检查屏幕录制及输入权限";
    ConnectFailed => "Connection failed, declined or timed out. Check the code and network.", "连接失败、请求被拒绝或超时，请核对连接码和网络";
    Ended => "Session ended", "连接已结束";
    Controlled => "Under remote control", "正在被远程控制";
    Viewing => "Sharing view only", "仅查看共享中";
    Downgrade => "View only", "切换为仅查看";
    Allow => "Allow control", "允许控制";
    End => "Disconnect", "断开";
    RejectRefresh => "Decline and revoke all codes", "拒绝并刷新连接码";
    Request => "Remote assistance request", "收到远程协助请求";
    VerifyPeer => "Verify this authenticated fingerprint with the other person.", "请向对方核对已认证的节点指纹";
    ConsentClip => "Control allows two-way text sync (1 MiB per item).", "允许控制后可双向同步新剪贴板文本 (1 MiB)";
    NoSync => "Clipboard sync is off", "剪贴板同步已关闭";
    ViewOnly => "View only", "仅允许查看";
    Reject => "Decline", "拒绝";
    Share => "Share screen", "允许控制本设备";
    Inactive => "Sharing off", "未开启共享";
    Generating => "Creating code", "正在生成连接码";
    Listening => "Approval required", "等待连接 · 接入需手动确认";
    Code => "Connection code", "本机连接码";
    Fingerprint => "NodeId fingerprint", "本机节点指纹 (NodeId)";
    Unavailable => "No identity", "身份不可用";
    Trusted => "Share with trusted peers only", "仅发给信任的人";
    RevokeHint => "Revoke all codes and stop the session. Address changes do not revoke codes.", "撤销所有旧码并断开当前共享，地址自动更新不会撤销旧码";
    EndRevoke => "End & revoke", "断开并作废旧码";
    Refresh => "Refresh & revoke", "刷新并作废旧码";
    Address => "IP changes keep old codes", "地址更新不撤销旧码";
    Reveal => "Show full code", "查看完整连接码";
    Copied => "Copied", "已复制";
    Copy => "Copy code", "复制连接码";
    RelayOnlyCopied => "Copied. Wait for the relay to connect before using this relay-only code.", "已复制（仅中继模式，请等待中继连接后再使用）";
    LanCopied => "Copied. LAN only for now. Wait for the relay or set a custom relay.", "已复制（暂未连上中继，仅限同局域网，跨 4G 请稍候或配置自定义中继）";
    WriteFailed => "Cannot write to the clipboard.", "无法写入系统剪贴板";
    Private => "Private connection code", "私有连接码";
    Hide => "Hide full code", "隐藏完整连接码";
    RefreshEnds => "Ends session", "刷新将断开连接";
    Initializing => "Starting network…", "正在初始化网络…";
    StartHint => "Turn on sharing above to listen", "打开上方开关即可开始监听";
    RevokeHintShort => "Only refreshing revokes old codes", "地址可能更新，刷新才会作废旧码";
    Sync => "Sync new clipboard text both ways (1 MiB)", "允许双向同步新剪贴板文本 (1 MiB)";
    DirectLan => "Direct only · LAN", "仅直连 · 局域网模式";
    RelayReady => "Relay online · Internet ready", "已连中继 · 支持跨公网/4G";
    RelayWaiting => "Waiting for relay · Offline", "等待中继 · 暂不可连接";
    LanOnly => "Waiting for relay · LAN only", "等待中继 · 当前仅限局域网";
    Assist => "Connect remotely", "远程控制设备";
    Direct => "Direct only", "仅直连";
    DirectMode => "Direct only", "仅直连模式";
    Custom => "Custom relay", "自定义中继";
    CustomReady => "Custom relay", "已配置自定义中继";
    Automatic => "Automatic", "自动选择";
    Ready => "Ready", "已准备好连接";
    PasteHint => "Paste a NearDesk code (ra3:...)", "粘贴对方发来的 NearDesk 连接码 (ra3:...)";
    Paste => "Paste", "粘贴";
    EmptyClipboard => "No text on the clipboard.", "剪贴板中没有可用文本";
    Clear => "Clear", "清空";
    Connect => "Connect", "连接";
    Busy => "Handle the request or end sharing first.", "有接入请求或正在共享，请先结束当前连接";
    AutoMap => "Auto-map Cmd ↔ Ctrl across platforms", "跨系统自动映射 Cmd ↔ Ctrl";
    Network => "Network", "中继与网络";
    Clipboard => "Clipboard", "剪贴板与安全";
    Disabled => "Off", "已关闭";
    Paused => "Paused", "同步已暂停";
    Enabled => "On", "已开启";
    Granted => "Granted", "已授权";
    Missing => "Required", "未授权";
    Screen => "Screen recording", "录屏与系统录音";
    OpenScreen => "Recording settings", "打开录屏设置";
    Access => "Accessibility", "辅助功能";
    OpenAccess => "Open accessibility", "打开辅助功能设置";
    OpenFailed => "Open Privacy & Security manually in System Settings.", "无法打开系统设置，请手动前往隐私与安全性";
    Recheck => "Recheck", "重新检测";
    Restart => "Permissions granted. Restart NearDesk after granting screen recording.", "权限已就绪，录屏授权后请重启 NearDesk";
    PermissionHint => "Restart after approval. Still blocked? Remove the old entry (−) and try again.", "录屏授权后请重启。仍缺权限时，点减号移除旧条目，再从上方重新授权。";
    SettingsHint => "Network and quality apply next session. Sharpening applies immediately.", "网络与画质在下次连接生效，文字锐化即时生效";
    RelayUrl => "Custom relay URL", "自定义中继地址";
    RelayHint => "Leave blank to choose a public relay automatically", "Relay URL · 留空自动选择公共中继";
    NoRelay => "Direct connections only (no relay)", "仅直连（不使用中继）";
    Mapping => "Key mapping", "默认映射策略";
    Cross => "Auto", "跨系统自动";
    Always => "Always swap", "始终交换";
    Never => "Off", "关闭";
    Dark => "Dark mode", "深色模式";
    Cursor => "Hide local cursor during control", "控制时隐藏本地光标";
    Sharpen => "Text sharpening (CAS)", "文字锐化增强 (CAS)";
    Quality => "Quality", "远程画质";
    Recommended => "Smooth · Default", "流畅 · 推荐";
    Hd => "HD", "高清";
    Ultra => "Ultra", "原画超清";
    Advanced => "Advanced sharing and diagnostics", "进阶选项 · 共享画质与调试";
    Fps => "FPS limit", "帧率上限";
    Rate => "Bitrate", "共享码率";
    Auto => "Auto", "自动";
    Synthetic => "Use a test image (real input disabled)", "使用合成测试画面（禁用真实输入）";
    EndFirst => "End the current session or respond to the request first.", "请先结束当前连接或处理接入请求";
    VaultBusy => "Accessing the system credential store. Please wait.", "正在访问系统凭据库，请稍候";
    UpdateFirst => "Copy a fresh code and use Paste & connect.", "请先复制对方的新码，点击粘贴连接码并连接";
    SaveFailed => "Could not save history.", "记录保存失败";
    Partial => "Code saved but history update failed. Retry or choose Forget.", "系统已记住，记录保存失败，请重试或忘记";
    Saved => "Saved to the system credential store.", "已保存到系统凭据库";
    ReadFailed => "Cannot read credentials. Copy a new code and use Paste & connect.", "无法读取凭据，请复制新码并粘贴更新";
    StoreFailed => "Could not save the code. It is available in memory only.", "系统保存失败，新码仅保留在内存中";
    RemoveFailed => "Entry kept. Unlock the credential store and retry deletion.", "无法删除系统凭据，已保留记录，请解锁后重试";
    Reading => "Accessing the system credential store…", "正在访问系统凭据库…";
    HistoryHint => "Codes and passwords are saved in the vault. Approval is needed without a password.", "连接码与访问密码存入系统凭据库，未提供有效密码时仍需对方 30 秒确认。";
    PrivateHistory => "New codes stay in memory unless you choose Remember.", "新设备连接码仅本次可用，点击记住可保存。";
    Empty => "No recent connections", "暂无连接记录";
    Alias => "Add a device note", "添加设备备注";
    Remembered => "Saved", "已记住";
    Temporary => "In memory", "仅本次";
    UpdateNeeded => "Needs code", "缺少连接码";
    UpdateHint => "Paste a fresh code for this device from the clipboard and connect", "从剪贴板读取同一设备的新码并连接";
    Update => "Paste & connect", "粘贴连接码并连接";
    Forget => "Forget", "忘记";
    Remember => "Remember", "记住";
    Delete => "Delete record and credential", "删除记录和凭据";
    NoteFailed => "Cannot save. Check permissions and remove any codes from the note.", "保存失败，请检查权限或移除备注中的连接码";
    Mismatch => "Invalid code or wrong device. Copy the code again.", "连接码无效或设备不匹配，请重新复制";
    Smooth => "Smooth", "流畅";
    Detecting => "Checking", "检测中";
    First => "Waiting for video", "等待首帧";
    Control => "Control", "控制中";
    View => "View only", "仅查看";
    Select => "Select display", "选择显示器";
    SyncOn => "Clipboard sync active. Click to turn off.", "剪贴板同步中，点击关闭";
    SyncPaused => "Clipboard sync paused. Click to turn off.", "同步暂停，点击关闭";
    SyncOff => "Enable clipboard sync", "启用剪贴板同步";
    ToggleMapping => "Toggle Cmd ↔ Ctrl mapping", "切换 Cmd 与 Ctrl 映射";
    RefreshFrame => "Refresh video (request keyframe)", "刷新画面（请求关键帧）";
    Requested => "Keyframe requested", "已请求关键帧";
    ToggleQuality => "Adjust quality, zoom and sharpening", "切换画质与文字锐化";
    ToggleStats => "Show or hide diagnostics", "展开或收起性能诊断";
    Fullscreen => "Toggle full screen", "切换全屏";
    WaitingVideo => "Waiting for the first frame…", "正在等待首帧…";
    CloseQuality => "Close quality settings", "关闭画质";
    QualityRequested => "Quality change requested", "已请求切换画质";
    QualityFailed => "Could not send quality request", "画质请求发送失败";
    FitKey => "Fit window F6", "适应窗口 F6";
    PixelKey => "Actual size F7", "物理 1:1 F7";
    PanKey => "Drag to pan F10", "拖动平移 F10";
    Panning => "Panning · Press F10 again to exit", "平移中 · 再按 F10 退出";
    ZoomRange => "Custom zoom 10% – 400%", "自定义缩放 10% – 400%";
    Diagnostics => "Diagnostics", "性能诊断";
    CloseStats => "Close diagnostics", "关闭诊断";
    Fallback => " (fallback)", "（已回退）";
    Loading => "Fetching displays…", "正在获取显示器列表";
    Pan => "Pan", "平移";
    Fit => "Fit", "适应";
    Zoom => "Zoom", "缩放";
    Keyframe => "Waiting for keyframe", "等待关键帧";
    Software => "Software decoding", "初始软件解码";
    Ffmpeg => "FFmpeg decoding", "初始 FFmpeg 解码";
    Format => "H.264/NV12 switch", "收到 H.264/NV12 格式切换";
    Recovered => "Keyframe recovered", "关键帧恢复成功";
    RecoveryFailed => "Kept software decoding", "恢复失败，继续软件解码";
    FfmpegFailed => "FFmpeg error/timeout", "FFmpeg 解码失败或超时";
    SoftwareFailed => "OpenH264 error", "OpenH264 解码失败";
    LoadFailed => "Cannot load identity. Close other instances and check configuration permissions.", "无法加载身份，请关闭其他实例并检查配置权限";
    VerifyingPassword => "Verifying access password", "正在验证访问密码";
    VerifyPasswordHint => "Connecting directly using the access password.", "正在使用访问密码免确认直连";
    WrongPassword => "Incorrect access password. Enter it again or leave blank for 30 s approval.", "访问密码错误，请重新输入或留空走 30 秒人工确认";
    PasswordDisabled => "Host has not enabled password access. Clear the password for 30 s approval.", "对方未开启密码免确认，请清空密码走 30 秒人工确认";
    TooManyAttempts => "Too many failed password attempts. Please wait 60 s and retry.", "密码错误次数过多，请等待 60 秒后重试";
    PasswordUnsupported => "Host may not support password access or connection failed. Clear password for 30 s approval.", "对方版本暂不支持密码免确认或连接失败，可清空密码走 30 秒人工确认";
    ListeningPassword => "Password access on", "等待连接 · 密码免确认已开启";
    AccessPassword => "Password access", "密码免确认";
    AccessPasswordTitle => "Unattended access password", "被控端访问密码";
    AccessPasswordOff => "Off", "未开启";
    AccessPasswordUnset => "Not set", "未设置";
    SetPassword => "Set password", "设置密码";
    ManagePassword => "Manage", "管理密码";
    PasswordPlaceholder => "Enter 6–64 visible characters", "请输入 6–64 位可见字符密码";
    GeneratePassword => "Generate", "随机生成";
    CopyPassword => "Copy", "复制";
    SavePassword => "Save", "保存密码";
    ClearPassword => "Clear", "清除密码";
    Close => "Close", "关闭";
    PasswordSaved => "Access password saved and enabled.", "访问密码已保存并开启";
    PasswordCleared => "Access password cleared.", "访问密码已清除";
    PasswordCopied => "Password copied to clipboard.", "已复制访问密码";
    PasswordTooShort => "Password must be at least 6 characters.", "密码长度不能少于 6 位";
    PasswordTooLong => "Password must be at most 64 characters (128 bytes).", "密码长度不能超过 64 位（128 字节）";
    PasswordInvalidChars => "Use visible characters with no spaces or control characters.", "请使用可见字符，不要包含空格或控制字符";
    PasswordSaveFailed => "Could not save access password. Check configuration permissions.", "无法保存访问密码，请检查配置目录权限";
    PasswordSetFirst => "Set a password before enabling unattended access.", "请先设置访问密码后再开启";
    PasswordHashNote => "Stored locally as a salted hash only. Changes apply to new connections.", "本地仅存加盐哈希不存明文，修改或关闭仅影响后续新连接";
    ShowPassword => "Show password", "显示密码";
    HidePassword => "Hide password", "隐藏密码";
    ClientPasswordHint => "Access password (optional — blank for 30 s approval)", "访问密码（选填，留空则需对方 30 秒确认）";
    PasswordSavedTag => "Password", "已存密码";
    EditPasswordHint => "Change password and reconnect", "修改密码并连接";
    PasswordPrefilled => "Ticket loaded. Enter the new password or leave blank for 30 s approval.", "已回填连接码，请输入新密码或留空走 30 秒确认";
    PasswordLockedSharing => "End the current sharing session before changing the access password.", "请先结束当前共享后再修改访问密码";
    PasswordAnotherInstance => "Close other NearDesk instances before managing the access password.", "请先关闭其他 NearDesk 实例后再管理访问密码";
    PasswordStorageError => "Access password storage unavailable. Check configuration permissions.", "访问密码存储不可用，请检查配置目录权限或文件状态";
    PasswordUnavailable => "Unavailable", "不可用";
    StoreRolledBack => "Could not save history. Reverted the new credential store entry.", "历史保存失败，已回滚本次系统凭据写入";
    RollbackFailed => "History save and vault rollback both failed. Unlock the vault and choose Forget.", "历史保存与凭据回滚均失败，请解锁凭据库后点击忘记重试";
}
impl Language {
    pub fn countdown(self, seconds: u32) -> String {
        match self {
            Self::English => format!("Declines in {} s", seconds),
            Self::Chinese => format!("{} 秒后自动拒绝", seconds),
        }
    }
    pub fn security(self, ready: &str) -> String {
        match self {
            Self::English => format!("{} · End-to-end encrypted", ready),
            Self::Chinese => format!("{} · 端到端加密", ready),
        }
    }
    pub fn devices(self, count: usize) -> String {
        match self {
            Self::English => format!("Devices · {}", count),
            Self::Chinese => format!("{} 台设备", count),
        }
    }
    pub fn node(self, fingerprint: &str, state: &str) -> String {
        match self {
            Self::English => format!("Node {} · {}", fingerprint, state),
            Self::Chinese => format!("节点 {} · {}", fingerprint, state),
        }
    }
    pub fn traffic(self, sent: f32, received: f32) -> String {
        match self {
            Self::English => format!("TX {:.1} KiB     Video RX {:.1} KiB", sent, received),
            Self::Chinese => format!("TX {:.1} KiB     RX 视频 {:.1} KiB", sent, received),
        }
    }
    pub fn rate(self, kbps: f32, rtt: &str) -> String {
        match self {
            Self::English => format!("Receive {:.0} kbps    RTT {} ms", kbps, rtt),
            Self::Chinese => format!("接收码率 {:.0} kbps    RTT {} ms", kbps, rtt),
        }
    }
    pub fn timing(self, encode: f32, decode: f32) -> String {
        match self {
            Self::English => format!(
                "Encode (unknown) {:.2} ms   Decode {:.2} ms",
                encode, decode
            ),
            Self::Chinese => format!("编码器未知 · {:.2} ms   解码 {:.2} ms", encode, decode),
        }
    }
    pub fn render(self, fps: f32, ms: f32) -> String {
        match self {
            Self::English => format!("Render {:.1} FPS    Upload + submit {:.2} ms", fps, ms),
            Self::Chinese => format!("渲染 {:.1} FPS    上传与提交 {:.2} ms", fps, ms),
        }
    }
    pub fn drops(self, stale: u64, skipped: u64) -> String {
        match self {
            Self::English => format!("Stale {}     Skipped {}", stale, skipped),
            Self::Chinese => format!("过期 {}     跳过 {}", stale, skipped),
        }
    }
    pub fn decoder(self, backend: &str, fallback: &str) -> String {
        match self {
            Self::English => format!("Decoder  {}{}", backend, fallback),
            Self::Chinese => format!("本地解码  {}{}", backend, fallback),
        }
    }
    pub fn overwritten(self, count: u64) -> String {
        match self {
            Self::English => format!("Overwritten {}", count),
            Self::Chinese => format!("覆盖 {}", count),
        }
    }
    pub fn initial(self, backend: &str) -> String {
        match self {
            Self::English => format!("Initial decoder {}", backend),
            Self::Chinese => format!("初始后端 {}", backend),
        }
    }
    pub fn errors(self, note: &str, errors: u32, retries: u8) -> String {
        match self {
            Self::English => format!("{} · Errors {} · Retries {}", note, errors, retries),
            Self::Chinese => format!("{} · 错误 {} · 重试 {}", note, errors, retries),
        }
    }
    pub fn display(self, number: usize) -> String {
        match self {
            Self::English => format!("Display {}", number),
            Self::Chinese => format!("显示器 {}", number),
        }
    }
}

impl Language {
    fn path() -> Option<PathBuf> {
        crate::history::config()
            .filter(|p| p.is_absolute())
            .map(|p| p.with_file_name("language"))
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| Self::read(&path).ok())
            .unwrap_or_default()
    }
    pub fn save(self) -> io::Result<()> {
        let path = Self::path().ok_or_else(|| io::Error::other("no configuration directory"))?;
        self.write(&path)
    }
    // Never follow a redirected preference file or modify an existing inode.
    fn directory(path: &Path) -> io::Result<&Path> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 {
                        return Err(io::ErrorKind::InvalidInput.into());
                    }
                }
            }
            Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(dir)
    }
    fn read(path: &Path) -> io::Result<Self> {
        Self::directory(path)?;
        let mut data = Vec::new();
        fs::File::open(path)?.take(6).read_to_end(&mut data)?;
        Ok(match data.as_slice() {
            b"zh-CN" => Self::Chinese,
            _ => Self::English,
        })
    }
    fn write(self, path: &Path) -> io::Result<()> {
        let dir = Self::directory(path)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(match self {
            Self::English => b"en",
            Self::Chinese => b"zh-CN",
        })?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Language::*;
    #[test]
    fn dynamic_labels_keep_values_when_switching() {
        for (lang, countdown, status) in [
            (English, "Declines in 30 s", "FFmpeg error/timeout"),
            (Chinese, "30 秒后自动拒绝", "FFmpeg 解码失败或超时"),
        ] {
            assert_eq!(lang.countdown(30), countdown);
            assert!(
                lang.node("012345abcdef", lang.text(Msg::Remembered))
                    .contains("012345abcdef")
            );
            let note = lang.errors(lang.text(Msg::FfmpegFailed), 17, 2);
            assert!(note.contains(status) && note.contains("17") && note.ends_with('2'));
        }
    }

    #[test]
    fn preference_round_trip_and_fallback() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("language");
        assert_eq!(Language::load(), English);
        assert_eq!(Language::read(&path).unwrap_or_default(), English);
        for language in [Chinese, English, Chinese] {
            language.write(&path)?;
            assert_eq!(Language::read(&path)?, language);
        }
        for bytes in [b"zh-CN!".as_slice(), b"", b"\xff", b"fr"] {
            fs::write(&path, bytes)?;
            assert_eq!(Language::read(&path)?, English);
        }
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(Chinese.write(&path).is_err());
        assert_eq!(Language::read(&path).unwrap_or_default(), English);
        Ok(())
    }
    #[test]
    #[cfg(unix)]
    fn rejects_linked_preferences() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("language");
        let other = dir.path().join("other");
        fs::write(&other, b"unchanged")?;
        std::os::unix::fs::symlink(&other, &path)?;
        assert!(Chinese.write(&path).is_err());
        fs::remove_file(&path)?;
        fs::hard_link(&other, &path)?;
        assert!(Chinese.write(&path).is_err());
        assert_eq!(fs::read(other)?, b"unchanged");
        Ok(())
    }
}
