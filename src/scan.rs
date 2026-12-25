//! 扫描逻辑：把 computer-repair-skill 的「只读盘点 + 显式作用域 + 红线排除」
//! 落成可执行的分类规则，只枚举、不删除、不跟随符号链接。
//!
//! 快速扫描算法（多线程工作队列遍历）：
//! - 遍历模型：按根并行分发目录任务到共享工作队列，工作线程用栈（LIFO）取任务、
//!   读取一个目录、把子目录重新入队、普通文件就地分类。任务粒度为「单个目录」，
//!   目录越多并行度越高；每个目录只被一个线程处理，无重复枚举。
//! - 元数据最小化：子项类型用 `DirEntry::file_type()` 判断（Unix 下无 syscall，
//!   来自 readdir 的 d_type）；仅当子项是普通文件且通过分类后，才做一次
//!   `metadata()` 取大小与 mtime，避免「每项两次 stat + 排序整目录」。
//! - 热路径零分配优化：受保护检查用路径后缀的组件级匹配替代整串 to_lowercase；
//!   分类判断直接读 file_name 的 OsStr 字节（Unix），不构造小写 String。
//! - 线程本地结果：每线程累积自己的 Vec/BTreeMap，结束后一次性合并，
//!   热路径无锁竞争；合并阶段统一去重（根重叠时同文件只保留一条）。
//! - 预算：全局原子计数器控制 max_entries；超限后线程停止取新任务，
//!   并在结果中如实报告「未完整枚举」，不以 Top-N 冒充全量。
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    UserTemp,
    Trash,
    BrowserCache,
    DevCache,
    AppCache,
    Logs,
    CrashReports,
    DownloadsInstaller,
    CustomDir,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::UserTemp => "用户临时文件 (TMP)",
            Category::Trash => "废纸篓",
            Category::BrowserCache => "浏览器缓存",
            Category::DevCache => "开发工具缓存",
            Category::AppCache => "应用缓存",
            Category::Logs => "日志文件",
            Category::CrashReports => "崩溃报告",
            Category::DownloadsInstaller => "下载目录安装包",
            Category::CustomDir => "自选目录文件",
        }
    }
    pub fn risk(self) -> &'static str {
        match self {
            Category::UserTemp | Category::Trash | Category::CrashReports => "低风险 · 可再生成",
            Category::BrowserCache | Category::DevCache | Category::AppCache
            | Category::Logs => "中风险 · 建议关闭对应应用后清理",
            Category::DownloadsInstaller | Category::CustomDir => "需确认 · 用户自选范围，逐项核对",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub size: u64,
    pub category: Category,
    pub rule: String,
    pub mtime: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub struct ScanRoot {
    pub path: PathBuf,
    pub category: Category,
    pub label: String,
    pub rule: String,
    /// true = 用户自选目录：其下全部普通文件都是候选（受保护红线仍排除）
    pub is_user_selected: bool,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub kept_map: std::collections::BTreeMap<std::path::PathBuf, usize>,
    pub candidates: Vec<Candidate>,
    pub excluded_kept: usize,
    pub skipped_links: usize,
    pub errors: Vec<String>,
    pub scanned_roots: Vec<PathBuf>,
    pub scanned_labels: Vec<String>,
}

/// 扫描选项：后缀过滤为空表示全部文件。
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    pub ext_filter: Vec<String>,
}

/// 解析用户输入的后缀过滤（逗号 / 分号 / 空白分隔，统一小写，去掉前导点）。
pub fn parse_ext_filter(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let token = raw.trim().trim_start_matches('.').to_lowercase();
        if !token.is_empty() && !out.contains(&token) {
            out.push(token);
        }
    }
    out
}

fn matches_ext_filter(path: &Path, filter: &[String]) -> bool {
    if filter.is_empty() {
        return true;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ext = ext_of(path);
    filter.iter().any(|token| {
        if token.contains('.') {
            name.ends_with(&format!(".{token}"))
        } else {
            ext == *token || name == *token
        }
    })
}

fn home() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        // Windows 优先 USERPROFILE，其次 HOMEDRIVE+HOMEPATH，最后 HOME。
        if let Some(p) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(p);
        }
        if let (Some(d), Some(p)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
            let mut joined = d.to_string_lossy().into_owned();
            joined.push_str(&p.to_string_lossy());
            return PathBuf::from(joined);
        }
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:/"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

/// Windows 用户本地应用数据目录（%LOCALAPPDATA%），缺省回退到 home。
#[cfg(target_os = "windows")]
fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(home)
}

/// 依据 cleanup-protocol / macos-application-cleanup / disk-space-recovery
/// 与 safety-policy 红线给出的可再生成作用域。路径一律用字面绝对路径展开，
/// 不存在（或无权限）的根在扫描时跳过并记入报告。
pub fn default_roots() -> Vec<ScanRoot> {
    let h = home();
    let mut v: Vec<ScanRoot> = Vec::new();
    let mut add = |p: PathBuf, category: Category, label: &str, rule: &str| {
        v.push(ScanRoot {
            path: p,
            category,
            label: label.to_string(),
            rule: rule.to_string(),
            is_user_selected: false,
        });
    };

    add(std::env::temp_dir(), Category::UserTemp, "系统临时目录", "TMPDIR /tmp");

    // ---- macOS 平台专属根 ----
    #[cfg(target_os = "macos")]
    {
        add(h.join("Library/Caches"), Category::AppCache, "应用缓存总目录", "~/Library/Caches");
        add(h.join("Library/Logs"), Category::Logs, "日志目录", "~/Library/Logs");
        add(h.join("Library/Logs/DiagnosticReports"), Category::CrashReports, "崩溃报告", "~/Library/Logs/DiagnosticReports");
        add(h.join(".Trash"), Category::Trash, "废纸篓", "~/.Trash");
        for (sub, label) in [
            ("Google/Chrome/Default/Cache", "Google Chrome 缓存"),
            ("Google/Chrome/Default/Code Cache", "Google Chrome 代码缓存"),
            ("Google/Chrome/Default/GPUCache", "Google Chrome GPU 缓存"),
            ("Google/Chrome/Default/Service Worker/CacheStorage", "Chrome Service Worker 缓存"),
            ("BraveSoftware/Brave-Browser/Default/Cache", "Brave 缓存"),
            ("Microsoft Edge/Default/Cache", "Microsoft Edge 缓存"),
            ("Firefox/Profiles", "Firefox 配置缓存"),
            ("com.apple.Safari/WebKit/Caches", "Safari 缓存"),
        ] {
            add(h.join(format!("Library/Caches/{sub}")), Category::BrowserCache, label, "浏览器缓存子目录");
        }
        for app in ["com.tinyspeck.slackmacgap", "com.hnc.Discord", "com.microsoft.Teams", "com.todesktop.230313mzl4w4u92"] {
            add(h.join(format!("Library/Caches/{app}")), Category::AppCache, "应用缓存", "应用自有缓存目录");
        }
        add(h.join("Library/Caches/pip"), Category::DevCache, "pip 缓存", "~/Library/Caches/pip");
        add(h.join("Library/Caches/Yarn"), Category::DevCache, "Yarn 缓存", "~/Library/Caches/Yarn");
        add(h.join("Library/Developer/Xcode/DerivedData"), Category::DevCache, "Xcode DerivedData", "~/Library/Developer/Xcode/DerivedData");
        add(h.join("Library/Developer/CoreSimulator/Caches"), Category::DevCache, "模拟器缓存", "~/Library/Developer/CoreSimulator/Caches");
        add(h.join("Library/Containers/com.docker.docker/Data/vms"), Category::DevCache, "Docker 虚拟磁盘（仅报告）", "Docker.raw 等");
    }

    // ---- Windows 平台专属根 ----
    #[cfg(target_os = "windows")]
    {
        let la = local_app_data();
        add(la.join("Temp"), Category::UserTemp, "用户临时目录", "%LOCALAPPDATA%\\Temp");
        for (sub, label) in [
            ("Google/Chrome/User Data/Default/Cache", "Google Chrome 缓存"),
            ("Google/Chrome/User Data/Default/Code Cache", "Google Chrome 代码缓存"),
            ("Google/Chrome/User Data/Default/GPUCache", "Google Chrome GPU 缓存"),
            ("Google/Chrome/User Data/Default/Service Worker/CacheStorage", "Chrome Service Worker 缓存"),
            ("BraveSoftware/Brave-Browser/User Data/Default/Cache", "Brave 缓存"),
            ("Microsoft/Edge/User Data/Default/Cache", "Microsoft Edge 缓存"),
            ("Mozilla/Firefox/Profiles", "Firefox 配置缓存"),
            ("Microsoft/Windows/INetCache", "IE/Edge 旧缓存"),
        ] {
            add(la.join(sub), Category::BrowserCache, label, "浏览器缓存子目录");
        }
        for app in ["Microsoft\\Teams", "Discord", "slack"] {
            add(la.join(format!("{app}/Cache")), Category::AppCache, "应用缓存", "应用自有缓存目录");
        }
        add(la.join("pip\\cache"), Category::DevCache, "pip 缓存", "%LOCALAPPDATA%\\pip\\cache");
        add(la.join("Microsoft/Windows/WER/ReportArchive"), Category::Logs, "Windows 错误报告归档（日志/崩溃）", "%LOCALAPPDATA%\\Microsoft\\Windows\\WER\\ReportArchive");
        add(la.join("CrashDumps"), Category::CrashReports, "崩溃转储", "%LOCALAPPDATA%\\CrashDumps");
        // Windows 回收站按盘符分布（$Recycle.Bin），无单一集中用户目录；示意路径未命中则跳过。
        add(h.join("Recycle Bin"), Category::Trash, "回收站（Windows 示意路径）", "%USERPROFILE%\\Recycle Bin（示意）");
    }

    // ---- Linux 平台专属根 ----
    #[cfg(target_os = "linux")]
    {
        add(h.join(".local/share/Trash"), Category::Trash, "回收站", "~/.local/share/Trash");
        for (sub, label) in [
            ("google-chrome/Default/Cache", "Google Chrome 缓存"),
            ("google-chrome/Default/Code Cache", "Google Chrome 代码缓存"),
            ("google-chrome/Default/GPUCache", "Google Chrome GPU 缓存"),
            ("google-chrome/Default/Service Worker/CacheStorage", "Chrome Service Worker 缓存"),
            ("chromium/Default/Cache", "Chromium 缓存"),
            ("BraveSoftware/Brave-Browser/Default/Cache", "Brave 缓存"),
            ("microsoft-edge/Default/Cache", "Microsoft Edge 缓存"),
            ("mozilla/firefox", "Firefox 配置缓存"),
        ] {
            add(h.join(format!(".cache/{sub}")), Category::BrowserCache, label, "浏览器缓存子目录");
        }
        for app in ["slack", "discord", "teams"] {
            for sub in ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "Service Worker/CacheStorage"] {
                add(
                    h.join(format!(".config/{app}/{sub}")),
                    Category::AppCache,
                    "应用缓存",
                    "应用自有缓存子目录（不含配置与登录数据）",
                );
            }
        }
        add(h.join(".cache/pip"), Category::DevCache, "pip 缓存", "~/.cache/pip");
        add(h.join(".local/state"), Category::Logs, "应用状态/日志目录", "~/.local/state");
        add(h.join(".local/share/crash"), Category::CrashReports, "崩溃报告", "~/.local/share/crash");
    }

    // ---- 跨平台共享的再生成缓存根 ----
    for (p, label) in [
        (h.join(".cache"), "通用缓存 ~/.cache"),
        (h.join(".npm/_cacache"), "npm 缓存"),
        (h.join(".pnpm-store"), "pnpm 存储"),
        (h.join(".yarn/cache"), "Yarn 缓存"),
        (h.join(".local/share/pnpm/store"), "pnpm store"),
        (h.join(".cargo/registry"), "Cargo 注册表缓存"),
        (h.join(".gradle/caches"), "Gradle 缓存"),
        (h.join(".m2/repository"), "Maven 本地仓库"),
        (h.join("go/pkg/mod/cache"), "Go 模块缓存"),
        (h.join(".cache/go-build"), "Go 构建缓存"),
    ] {
        add(p, Category::DevCache, label, "开发工具可再生成缓存");
    }

    add(h.join("Downloads"), Category::DownloadsInstaller, "下载目录（仅安装包）", "~/Downloads 中的安装包");

    v
}

const INSTALLER_EXTS: &[&str] = &["dmg", "pkg", "iso", "msi", "exe", "deb", "rpm", "appimage"];
const LOG_EXTS: &[&str] = &["log", "log.gz", "gz", "zip"];

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// 符号链接或 Windows reparse point（junction / mount point 等）一律视为链接，不跟随。
#[cfg(not(target_os = "windows"))]
pub fn is_link_like(md: &fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

#[cfg(target_os = "windows")]
pub fn is_link_like(md: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// 受保护对象（safety-policy）：凭据、钥匙串、浏览器登录数据、聊天库、
/// 邮件/照片、编辑器 User 配置、同步根等。
/// 判定方式：把候选路径相对 HOME 的部分取出来，与受保护相对目录做「后缀相等或
/// 后缀 + 分隔符」匹配——只比对已存在的 components，不分配字符串、不用小写化。
/// HOME 本身取不到时返回 false（不拦截；扫描根由规则显式给出）。
/// 跨平台受保护后缀（相对 HOME 的目录路径）：凭据、密钥、用户内容目录、同步根。
const PROTECTED_SUFFIXES: &[&[&str]] = &[
    &[".ssh"],
    &[".gnupg"],
    &[".aws"],
    &[".kube"],
    &[".docker", "config"],
    &["Documents"],
    &["Desktop"],
    &["Movies"],
    &["Music"],
    &["Pictures"],
    &["Videos"],
    &["Contacts"],
    &["Favorites"],
    &["Links"],
    &["Saved Games"],
    &["Searches"],
    &["OneDrive"],
    &["Dropbox"],
];

/// 平台专属受保护后缀。
#[cfg(target_os = "macos")]
const PROTECTED_SUFFIXES_PLATFORM: &[&[&str]] = &[
    &["Library", "Keychains"],
    &["Library", "Messages"],
    &["Library", "Mail"],
    &["Library", "Photos"],
    &["Library", "Accounts"],
    &["Library", "Cookies"],
    &["Library", "Safari"],
    &["Library", "MobileSync"],
    &["Library", "Preferences"],
    &["Library", "Group Containers"],
    &["Library", "Mobile Documents"],
    &["Library", "CloudStorage"],
    &["Library", "Application Support", "Code", "User"],
    &["Library", "Application Support", "Cursor", "User"],
    &["Library", "Application Support", "Zed", "User"],
    &["Library", "Application Support", "1Password"],
    &["Library", "Application Support", "Bitwarden"],
    &["Library", "Application Support", "Dashlane"],
    &["Library", "Application Support", "com.apple.TCC"],
    &["Library", "Application Support", "Google"],
    &["Library", "Application Support", "Google", "Chrome"],
    &["Library", "Application Support", "BraveSoftware"],
    &["Library", "Application Support", "Microsoft Edge"],
    &["Library", "Application Support", "Firefox"],
    &["Library", "Application Support", "Chromium"],
    &["Library", "Application Support", "Arc"],
    &["Library", "Application Support", "Vivaldi"],
    &["Library", "Application Support", "Opera"],
    &["Library", "Application Support", "Slack"],
    &["Library", "Application Support", "discord"],
    &["Library", "Application Support", "Telegram Desktop"],
    &["Library", "Application Support", "AddressBook"],
    &["Library", "Developer", "CoreSimulator", "Devices"],
    &["Library", "Developer", "Xcode", "UserData"],
    &["Library", "Containers", "com.tencent.xinWeChat"],
    &["Library", "Containers", "com.tencent.qq"],
];

#[cfg(target_os = "windows")]
const PROTECTED_SUFFIXES_PLATFORM: &[&[&str]] = &[
    &["AppData", "Roaming", "Microsoft", "Credentials"],
    &["AppData", "Roaming", "Microsoft", "Crypto"],
    &["AppData", "Roaming", "Microsoft", "SystemCertificates"],
    &["AppData", "Roaming", "Microsoft", "Vault"],
    &["AppData", "Roaming", "Microsoft", "Protect"],
    &["AppData", "Roaming", "Microsoft", "Windows", "Recent"],
    &["AppData", "Local", "Microsoft", "Credentials"],
    &["AppData", "Local", "Microsoft", "Vault"],
    &["AppData", "Roaming", "Mozilla", "Firefox"],
    &["AppData", "Local", "Google"],
    &["AppData", "Local", "Google", "Chrome", "User Data"],
    &["AppData", "Local", "BraveSoftware"],
    &["AppData", "Local", "Microsoft", "Edge"],
    &["AppData", "Local", "Microsoft", "Edge", "User Data"],
    &["AppData", "Local", "Chromium"],
    &["AppData", "Local", "Chromium", "User Data"],
    &["AppData", "Roaming", "Slack"],
    &["AppData", "Roaming", "discord"],
    &["AppData", "Roaming", "Telegram Desktop"],
];

#[cfg(target_os = "linux")]
const PROTECTED_SUFFIXES_PLATFORM: &[&[&str]] = &[
    &[".config", "google-chrome"],
    &[".config", "chromium"],
    &[".config", "microsoft-edge"],
    &[".config", "BraveSoftware"],
    &[".config", "opera"],
    &[".config", "vivaldi"],
    &[".mozilla"],
    &[".config", "slack"],
    &[".config", "discord"],
    &[".config", "teams"],
    &[".local", "share", "keyrings"],
];

/// 受保护目录中允许放行缓存子目录的浏览器/应用配置目录。
/// 仅当最近的受保护祖先是这些目录之一，且路径本身含明确缓存组件时才放行；
/// 钥匙串、邮件、信息、照片、云盘、编辑器 User 配置等一律不放行。
#[cfg(target_os = "macos")]
const CACHE_ALLOWED_SUFFIXES: &[&[&str]] = &[
    &["Library", "Application Support", "Google", "Chrome"],
    &["Library", "Application Support", "BraveSoftware"],
    &["Library", "Application Support", "Microsoft Edge"],
    &["Library", "Application Support", "Firefox"],
    &["Library", "Application Support", "Chromium"],
    &["Library", "Application Support", "Arc"],
    &["Library", "Application Support", "Vivaldi"],
    &["Library", "Application Support", "Opera"],
    &["Library", "Application Support", "Slack"],
    &["Library", "Application Support", "discord"],
    &["Library", "Application Support", "Telegram Desktop"],
    &["Library", "Containers", "com.tencent.xinWeChat"],
    &["Library", "Containers", "com.tencent.qq"],
];

#[cfg(target_os = "windows")]
const CACHE_ALLOWED_SUFFIXES: &[&[&str]] = &[
    &["AppData", "Local", "Google", "Chrome", "User Data"],
    &["AppData", "Local", "BraveSoftware"],
    &["AppData", "Local", "Microsoft", "Edge", "User Data"],
    &["AppData", "Local", "Chromium", "User Data"],
    &["AppData", "Roaming", "Slack"],
    &["AppData", "Roaming", "discord"],
    &["AppData", "Roaming", "Telegram Desktop"],
    &["AppData", "Roaming", "Mozilla", "Firefox"],
];

#[cfg(target_os = "linux")]
const CACHE_ALLOWED_SUFFIXES: &[&[&str]] = &[
    &[".config", "google-chrome"],
    &[".config", "chromium"],
    &[".config", "microsoft-edge"],
    &[".config", "BraveSoftware"],
    &[".config", "opera"],
    &[".config", "vivaldi"],
    &[".mozilla"],
    &[".config", "slack"],
    &[".config", "discord"],
    &[".config", "teams"],
];

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
const CACHE_ALLOWED_SUFFIXES: &[&[&str]] = &[];

fn path_ends_with_suffix(path: &Path, suffix: &[&str]) -> bool {
    let comps: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if comps.len() < suffix.len() {
        return false;
    }
    let start = comps.len() - suffix.len();
    suffix
        .iter()
        .zip(&comps[start..])
        .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn is_cache_allowed_ancestor(path: &Path) -> bool {
    CACHE_ALLOWED_SUFFIXES
        .iter()
        .any(|suffix| path_ends_with_suffix(path, suffix))
}

fn is_protected(path: &Path) -> bool {
    // 以字节比较组件与受保护后缀，避免每个文件都分配组件 Vec
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let comps: Vec<&[u8]> = path
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.as_bytes()),
                _ => None,
            })
            .collect();
        PROTECTED_SUFFIXES
            .iter()
            .chain(PROTECTED_SUFFIXES_PLATFORM)
            .any(|suffix| {
                if comps.len() < suffix.len() {
                    return false;
                }
                let start = comps.len() - suffix.len();
                suffix
                    .iter()
                    .zip(&comps[start..])
                    .all(|(a, b)| a.as_bytes().eq_ignore_ascii_case(b))
            })
    }
    #[cfg(not(unix))]
    {
        let comps: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        PROTECTED_SUFFIXES
            .iter()
            .chain(PROTECTED_SUFFIXES_PLATFORM)
            .any(|suffix| {
                if comps.len() < suffix.len() {
                    return false;
                }
                let start = comps.len() - suffix.len();
                suffix
                    .iter()
                    .zip(&comps[start..])
                    .all(|(a, b)| a.eq_ignore_ascii_case(b.as_str()))
            })
    }
}

fn is_user_content_path(path: &Path) -> bool {
    const USER_CONTENT: &[&str] = &[
        "documents",
        "desktop",
        "movies",
        "music",
        "pictures",
        "videos",
        "contacts",
        "favorites",
        "links",
        "saved games",
        "searches",
        "onedrive",
        "dropbox",
    ];
    path.components().any(|c| match c {
        std::path::Component::Normal(s) => {
            let s = s.to_string_lossy().to_lowercase();
            USER_CONTENT.contains(&s.as_str())
        }
        _ => false,
    })
}

fn is_cache_component(path: &Path) -> bool {
    const CACHE_NAMES: &[&str] = &[
        "cache",
        "caches",
        "code cache",
        "gpucache",
        "dawncache",
        "dawngraphitecache",
        "dawnwebgpucache",
        "cachestorage",
        "cache2",
        "startupcache",
        "shader-cache",
        "thumbnails",
        "jumplistcache",
        "offlinecache",
        "cacheddata",
    ];
    path.components().any(|c| match c {
        std::path::Component::Normal(s) => {
            let s = s.to_string_lossy().to_lowercase();
            CACHE_NAMES.contains(&s.as_str())
        }
        _ => false,
    })
}

fn path_eq_ci(a: &Path, b: &Path) -> bool {
    let mut ac = a.components();
    let mut bc = b.components();
    loop {
        match (ac.next(), bc.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) => {
                if !x
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&y.as_os_str().to_string_lossy())
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

fn path_starts_with_ci(path: &Path, base: &Path) -> bool {
    let mut pc = path.components();
    for bc in base.components() {
        match pc.next() {
            Some(x)
                if x.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&bc.as_os_str().to_string_lossy()) => {}
            _ => return false,
        }
    }
    true
}

/// 自选扫描根是否落在受保护范围内：
/// - 根自身命中受保护后缀 → 拒绝；
/// - 根位于受保护目录内部 → 拒绝（用户内容目录一律拒绝；浏览器/应用配置目录下仅放行明确的缓存子目录）。
///
/// 先规范化路径，避免 `..` 或大小写差异绕过红线。
pub fn is_protected_root(path: &Path) -> bool {
    let p = norm_path(path);
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return true;
    }
    if is_protected(&p) {
        return true;
    }
    let mut nearest_protected: Option<&Path> = None;
    let mut cur = p.parent();
    while let Some(parent) = cur {
        if is_protected(parent) {
            nearest_protected = Some(parent);
            break;
        }
        cur = parent.parent();
    }
    let Some(ancestor) = nearest_protected else {
        return false;
    };
    if is_user_content_path(&p) {
        return true;
    }
    if !is_cache_component(&p) {
        return true;
    }
    !is_cache_allowed_ancestor(ancestor)
}

fn norm_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.components().collect())
}

/// 范围过大的目录（主目录、系统目录、应用数据总目录等）不允许作为自选扫描根，
/// 避免一次误选把整个用户目录或系统目录纳入候选。
pub fn is_dangerous_root(path: &Path) -> bool {
    let p = norm_path(path);
    let h = norm_path(&home());
    if path_eq_ci(&p, &h) || path_starts_with_ci(&h, &p) {
        return true;
    }
    if p.parent().is_none() {
        return true;
    }

    #[cfg(target_os = "macos")]
    {
        let sys = [
            "/", "/System", "/Library", "/Applications", "/usr", "/usr/local", "/opt", "/bin",
            "/sbin", "/etc", "/private", "/private/etc", "/private/var", "/var", "/dev",
            "/cores", "/Volumes",
        ];
        if sys.iter().any(|s| path_eq_ci(&p, Path::new(s))) {
            return true;
        }
        // 系统目录的后代同样拒绝；仅保留临时目录（/private/tmp、/private/var/folders、/private/var/tmp）。
        let sys_prefixes = [
            "/System", "/usr", "/bin", "/sbin", "/etc", "/private/etc", "/dev", "/cores",
            "/Applications", "/Library", "/opt", "/Volumes", "/private",
        ];
        if sys_prefixes
            .iter()
            .any(|s| path_starts_with_ci(&p, Path::new(s)))
        {
            let allowed_temp = ["/private/tmp", "/private/var/folders", "/private/var/tmp"];
            if !allowed_temp
                .iter()
                .any(|s| path_starts_with_ci(&p, Path::new(s)))
            {
                return true;
            }
        }
        // 其他用户的主目录同样拒绝；自己的主目录子目录仍按下方规则判断。
        if let Some(parent) = h.parent()
            && path_starts_with_ci(&p, parent)
            && !path_starts_with_ci(&p, &h)
        {
            return true;
        }
        let rel = [
            "Library",
            "Library/Application Support",
            "Library/Containers",
            "Library/Group Containers",
            "Library/Developer",
            "Library/Developer/Xcode",
            "Library/Developer/CoreSimulator",
            ".config",
            ".local",
            ".local/share",
            ".ssh",
            ".gnupg",
            ".aws",
            ".kube",
        ];
        if rel.iter().any(|r| path_eq_ci(&p, &h.join(r))) {
            return true;
        }
        // 应用数据总目录的直接子目录（如 Application Support/Code、Containers/<app>）
        // 仍属于过大的应用数据范围；更深的缓存子目录（.../Cache 等）仍允许。
        if let Some(parent) = p.parent() {
            let app_data_parents = [
                "Library/Application Support",
                "Library/Containers",
                "Library/Group Containers",
            ];
            if app_data_parents
                .iter()
                .any(|r| path_eq_ci(parent, &h.join(r)))
            {
                return true;
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for var in [
            "WINDIR",
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
        ] {
            if let Some(v) = std::env::var_os(var) {
                let d = norm_path(Path::new(&v));
                if path_eq_ci(&p, &d)
                    || path_starts_with_ci(&p, &d)
                    || path_starts_with_ci(&d, &p)
                {
                    return true;
                }
            }
        }
        for var in ["APPDATA", "LOCALAPPDATA", "USERPROFILE"] {
            if let Some(v) = std::env::var_os(var) {
                let d = norm_path(Path::new(&v));
                if path_eq_ci(&p, &d) || path_starts_with_ci(&d, &p) {
                    return true;
                }
            }
        }
        // 其他用户的主目录同样拒绝；自己的主目录子目录仍按下方规则判断。
        if let Some(parent) = h.parent()
            && path_starts_with_ci(&p, parent)
            && !path_starts_with_ci(&p, &h)
        {
            return true;
        }
        let rel = [
            "AppData",
            "AppData/Local",
            "AppData/Roaming",
            "AppData/Local/Microsoft",
            "AppData/Roaming/Microsoft",
            "AppData/Local/Microsoft/Windows",
            "AppData/Roaming/Microsoft/Windows",
        ];
        if rel.iter().any(|r| path_eq_ci(&p, &h.join(r))) {
            return true;
        }
    }

    #[cfg(target_os = "linux")]
    {
        let sys = [
            "/", "/usr", "/etc", "/var", "/opt", "/bin", "/sbin", "/lib", "/lib64", "/boot",
            "/dev", "/proc", "/sys", "/run", "/home", "/root", "/srv", "/mnt", "/media",
        ];
        if sys.iter().any(|s| path_eq_ci(&p, Path::new(s))) {
            return true;
        }
        let sys_prefixes = [
            "/usr", "/etc", "/var", "/opt", "/bin", "/sbin", "/lib", "/lib64", "/boot", "/dev",
            "/proc", "/sys", "/run", "/root", "/srv", "/mnt", "/media",
        ];
        if sys_prefixes
            .iter()
            .any(|s| path_starts_with_ci(&p, Path::new(s)))
        {
            return true;
        }
        // 其他用户的主目录同样拒绝；自己的主目录子目录仍按下方规则判断。
        if let Some(parent) = h.parent()
            && path_starts_with_ci(&p, parent)
            && !path_starts_with_ci(&p, &h)
        {
            return true;
        }
        let rel = [
            ".config",
            ".local",
            ".local/share",
            ".mozilla",
            ".ssh",
            ".gnupg",
            ".aws",
            ".kube",
        ];
        if rel.iter().any(|r| path_eq_ci(&p, &h.join(r))) {
            return true;
        }
    }

    false
}

fn name_and_ext(path: &Path) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    (name.clone(), ext_of(path))
}

fn classify_file(path: &Path, root: &ScanRoot, root_is_downloads: bool) -> Option<Category> {
    let (name, ext) = name_and_ext(path);

    if root_is_downloads {
        if INSTALLER_EXTS.contains(&ext.as_str()) {
            return Some(Category::DownloadsInstaller);
        }
        return None;
    }

    match root.category {
        Category::UserTemp => Some(Category::UserTemp),
        Category::Trash => Some(Category::Trash),
        Category::BrowserCache => {
            // IndexedDB / Local Storage / Login Data / Cookies 同级受保护，绝不入选
            if name.contains("indexeddb") || name.contains("local storage") || name == "cookies"
                || name == "login data" || name == "bookmarks" || name == "preferences" {
                None
            } else {
                Some(Category::BrowserCache)
            }
        }
        Category::DevCache => Some(Category::DevCache),
        Category::Logs => {
            if LOG_EXTS.contains(&ext.as_str()) || name.ends_with(".ips") || name.ends_with(".crash") {
                Some(Category::Logs)
            } else {
                None
            }
        }
        Category::CrashReports => Some(Category::CrashReports),
        Category::AppCache => {
            if name.contains("indexeddb") || name.contains("local storage") {
                None
            } else {
                Some(Category::AppCache)
            }
        }
        Category::CustomDir => Some(Category::CustomDir),
        Category::DownloadsInstaller => {
            if INSTALLER_EXTS.contains(&ext.as_str()) {
                Some(Category::DownloadsInstaller)
            } else {
                None
            }
        }
    }
}

/// 工作队列任务：单个待读取目录 + 归属规则。
struct DirTask {
    dir: PathBuf,
    root_idx: usize,
}

struct WorkQueue {
    inner: Mutex<QueueState>,
    available: Condvar,
}

struct QueueState {
    tasks: VecDeque<DirTask>,
    active_workers: usize,
    done: bool,
}

impl WorkQueue {
    fn new() -> Self {
        Self {
            inner: Mutex::new(QueueState {
                tasks: VecDeque::new(),
                active_workers: 0,
                done: false,
            }),
            available: Condvar::new(),
        }
    }

    fn push(&self, task: DirTask) {
        let mut q = self.inner.lock().unwrap();
        q.tasks.push_back(task);
        self.available.notify_one();
    }

    fn push_many(&self, tasks: impl IntoIterator<Item = DirTask>) {
        let mut q = self.inner.lock().unwrap();
        q.tasks.extend(tasks);
        self.available.notify_all();
    }

    /// 取一个任务；队列空且无活跃worker时返回None（全部完成）。
    fn pop(&self) -> Option<DirTask> {
        let mut q = self.inner.lock().unwrap();
        loop {
            if q.done {
                return None;
            }
            if let Some(task) = q.tasks.pop_front() {
                q.active_workers += 1;
                return Some(task);
            }
            if q.active_workers == 0 {
                q.done = true;
                self.available.notify_all();
                return None;
            }
            q = self.available.wait(q).unwrap();
        }
    }

    fn finish_one(&self) {
        let mut q = self.inner.lock().unwrap();
        q.active_workers -= 1;
        if q.active_workers == 0 && q.tasks.is_empty() {
            q.done = true;
        }
        self.available.notify_all();
    }
}

struct LocalResult {
    candidates: Vec<Candidate>,
    kept_map: BTreeMap<PathBuf, usize>,
    excluded_kept: usize,
    skipped_links: usize,
    errors: Vec<String>,
}

fn worker_loop(
    queue: Arc<WorkQueue>,
    roots: Arc<Vec<ScanRoot>>,
    child_roots: Arc<HashSet<PathBuf>>,
    budget: Arc<AtomicUsize>,
    max_entries: usize,
    ext_filter: Arc<Vec<String>>,
) -> LocalResult {
    let mut local = LocalResult {
        candidates: Vec::new(),
        kept_map: BTreeMap::new(),
        excluded_kept: 0,
        skipped_links: 0,
        errors: Vec::new(),
    };
    loop {
        if budget.load(Ordering::Relaxed) >= max_entries {
            return local;
        }
        let Some(task) = queue.pop() else {
            return local;
        };
        let root = &roots[task.root_idx];
        let is_downloads = root.category == Category::DownloadsInstaller;
        let mut subdirs: Vec<DirTask> = Vec::new();

        let rd = match fs::read_dir(&task.dir) {
            Ok(r) => r,
            Err(e) => {
                local.errors.push(format!("无法读取 {}：{}", task.dir.display(), e));
                queue.finish_one();
                continue;
            }
        };

        for entry in rd {
            if budget.load(Ordering::Relaxed) >= max_entries {
                break;
            }
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            budget.fetch_add(1, Ordering::Relaxed);

            // file_type() 在 Unix 上不发 syscall（来自 readdir d_type）
            let ft = match entry.file_type() {
                Ok(f) => f,
                Err(_) => continue,
            };
            let path = entry.path();

            if ft.is_symlink() {
                local.skipped_links += 1;
                *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                continue;
            }
            if ft.is_dir() {
                #[cfg(target_os = "windows")]
                {
                    if let Ok(md) = entry.metadata()
                        && is_link_like(&md)
                    {
                        local.skipped_links += 1;
                        *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                        continue;
                    }
                }
                // 受保护目录无论默认根还是自选根都直接剪枝，绝不进入。
                if is_protected(&path) {
                    local.excluded_kept += 1;
                    *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                    continue;
                }
                // 更具体的子根会单独作为种子扫描，父根不再重复进入其子树。
                if child_roots.contains(&path) {
                    continue;
                }
                subdirs.push(DirTask {
                    dir: path,
                    root_idx: task.root_idx,
                });
            } else if ft.is_file() {
                if is_protected(&path) {
                    local.excluded_kept += 1;
                    *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                    continue;
                }
                match classify_file(&path, root, is_downloads) {
                    Some(cat) if matches_ext_filter(&path, &ext_filter) => {
                        // 仅候选文件做一次 metadata（大小 + mtime）
                        if let Ok(md) = entry.metadata() {
                            if is_link_like(&md) {
                                local.skipped_links += 1;
                                *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                                continue;
                            }
                            local.candidates.push(Candidate {
                                path: path.clone(),
                                size: md.len(),
                                category: cat,
                                rule: root.rule.clone(),
                                mtime: md.modified().ok(),
                            });
                        }
                    }
                    _ => {
                        // 非候选或未命中后缀过滤：不进树，但父目录标记含保留项 → 删后非空、不可删目录
                        *local.kept_map.entry(task.dir.clone()).or_insert(0) += 1;
                    }
                }
            }
        }

        queue.push_many(subdirs);
        queue.finish_one();
    }
}

/// 快速扫描入口（算法见模块头）：多线程目录队列并行遍历 + 一次 stat + 线程本地合并。
pub fn scan(roots: &[ScanRoot], max_entries: usize) -> ScanResult {
    scan_with_options(roots, max_entries, &ScanOptions::default())
}

pub fn scan_with_options(roots: &[ScanRoot], max_entries: usize, options: &ScanOptions) -> ScanResult {
    let mut out = ScanResult::default();
    let roots_arc = Arc::new(roots.to_vec());
    let ext_filter = Arc::new(options.ext_filter.clone());

    // 种子任务：根目录存在性/链接检查（主线程，数量少）
    let queue = Arc::new(WorkQueue::new());
    let mut valid_roots: Vec<(usize, &ScanRoot)> = Vec::new();
    for (idx, root) in roots.iter().enumerate() {
        let path = &root.path;
        // 去掉末尾分隔符后再 lstat，避免 `link/` 被系统解析为目录而绕过符号链接检查。
        let check: PathBuf = path.components().collect();
        if root.is_user_selected && is_protected_root(&check) {
            out.errors.push(format!("跳过受保护目录：{}", path.display()));
            continue;
        }
        if root.is_user_selected && is_dangerous_root(&check) {
            out.errors.push(format!("跳过范围过大的目录：{}", path.display()));
            continue;
        }
        match fs::symlink_metadata(&check) {
            Ok(md) => {
                if is_link_like(&md) {
                    out.skipped_links += 1;
                    continue;
                }
                if !md.is_dir() {
                    continue;
                }
                valid_roots.push((idx, root));
            }
            Err(e) => {
                out.errors.push(format!("跳过 {}：{}", path.display(), e));
            }
        }
    }
    let mut seed_count = 0usize;
    let mut seeded: HashSet<PathBuf> = HashSet::new();
    let valid_keys: Vec<(usize, &ScanRoot, PathBuf)> = valid_roots
        .iter()
        .map(|&(idx, root)| (idx, root, root.path.components().collect::<PathBuf>()))
        .collect();
    // 被有效父根包含的子根仍单独作为种子，但父根遍历到该目录时不再进入，
    // 这样更具体的自选根可以使用自己的分类规则，且不会重复枚举。
    let child_roots: HashSet<PathBuf> = valid_keys
        .iter()
        .filter(|(_, _, key)| {
            valid_keys
                .iter()
                .any(|(_, _, other)| other != key && key.starts_with(other))
        })
        .map(|(_, _, key)| key.clone())
        .collect();
    for (idx, root, norm_key) in &valid_keys {
        if !seeded.insert(norm_key.clone()) {
            continue;
        }
        out.scanned_roots.push(norm_key.clone());
        out.scanned_labels.push(root.label.clone());
        queue.push(DirTask {
            dir: norm_key.clone(),
            root_idx: *idx,
        });
        seed_count += 1;
    }
    if seed_count == 0 {
        return out;
    }

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let budget = Arc::new(AtomicUsize::new(0));
    let child_roots = Arc::new(child_roots);

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let q = Arc::clone(&queue);
        let r = Arc::clone(&roots_arc);
        let c = Arc::clone(&child_roots);
        let b = Arc::clone(&budget);
        let f = Arc::clone(&ext_filter);
        handles.push(std::thread::spawn(move || worker_loop(q, r, c, b, max_entries, f)));
    }

    let mut seen: HashSet<PathBuf> = HashSet::new();
    for h in handles {
        let local = h.join().unwrap();
        out.excluded_kept += local.excluded_kept;
        out.skipped_links += local.skipped_links;
        out.errors.extend(local.errors);
        for (dir, n) in local.kept_map {
            *out.kept_map.entry(dir).or_insert(0) += n;
        }
        for c in local.candidates {
            if seen.insert(c.path.clone()) {
                out.candidates.push(c);
            }
        }
    }

    if budget.load(Ordering::Relaxed) >= max_entries {
        out.errors
            .push(format!("已达扫描条目上限 {max_entries}，其余范围未完整枚举"));
    }
    out
}

pub fn fmt_bytes(n: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// 将文件修改时间格式化为 UTC 日期（YYYY-MM-DD），用于预览逐项核对。
pub fn fmt_date(t: Option<SystemTime>) -> String {
    let Some(t) = t else {
        return "日期未知".to_string();
    };
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    // civil-from-days（Howard Hinnant 算法）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}
