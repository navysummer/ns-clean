//! 执行层：只允许操作「末级候选文件」与「删除后为空的目录」。
//!
//! 核心不变式（绝对不可绕过）：
//! 1. 永远不调用 remove_dir_all / 删除目录树。
//! 2. 删除文件仅针对扫描得到的候选文件路径，且先复核：存在、非链接、
//!    仍在已批准根内、大小与扫描时一致。
//! 3. 删除目录仅使用 remove_dir（非递归），且调用前该目录必须已为空；
//!    非空（含被保留文件）直接跳过并报告原因。
//! 4. 目录删除深度最深优先（子目录先于父目录），可一次清掉整条空链；
//!    扫描根目录本身永不删除。
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct ManifestItem {
    pub path: PathBuf,
    pub size: u64,
    pub category: String,
    pub status: String,
    pub rollback: String,
}

#[derive(Debug, Clone, Default)]
pub struct BatchReport {
    pub batch_id: String,
    pub created_at: String,
    pub items: Vec<ManifestItem>,
    pub skipped: Vec<String>,
    pub freed_bytes: u64,
    pub removed_dirs: usize,
}

fn now_label() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // UTC 近似展示（不引第三方库）；批次 ID 以秒戳 + 毫秒保证唯一可读
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = (secs / 3600) % 24;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn home_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(p);
        }
        if let (Some(d), Some(p)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
            let mut joined = d.to_string_lossy().into_owned();
            joined.push_str(&p.to_string_lossy());
            return PathBuf::from(joined);
        }
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(test)]
fn prefer_trash() -> bool {
    // 单元测试直接删除，避免把测试夹具移入用户废纸篓。
    false
}

#[cfg(not(test))]
fn prefer_trash() -> bool {
    true
}

pub fn is_in_trash(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        path.starts_with(home_dir().join(".Trash"))
    }
    #[cfg(target_os = "linux")]
    {
        path.starts_with(home_dir().join(".local/share/Trash"))
    }
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        false
    }
}

fn trash_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "移入废纸篓"
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        "移入回收站"
    }
}

/// 执行一轮清理。
/// - `targets`：已批准（用户勾选）的候选文件（路径、扫描大小、类别标签）。
/// - `allowed_roots`：扫描根，越界目标拒绝；扫描根目录本身也不会被删除。
/// - `candidate_dirs`：树中目录集合（用于判定哪些目录允许在清空后删除）。
pub fn execute(
    targets: &[(PathBuf, u64, String)],
    allowed_roots: &[PathBuf],
    candidate_dirs: &HashSet<PathBuf>,
) -> BatchReport {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut report = BatchReport {
        batch_id: format!("batch-{}-{:03}", now.as_secs(), now.subsec_millis()),
        created_at: now_label(),
        ..Default::default()
    };

    // 1) 逐文件复核（存在、非链接、普通文件、仍在批准根内、大小未变）
    let canonical_roots: Vec<PathBuf> = allowed_roots
        .iter()
        .filter_map(|r| fs::canonicalize(r).ok())
        .collect();
    let mut items: Vec<ManifestItem> = Vec::with_capacity(targets.len());
    let mut valid_indices: Vec<usize> = Vec::new();
    let mut canonical_by_path: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (path, size, cat) in targets {
        let mut it = ManifestItem {
            path: path.clone(),
            size: *size,
            category: cat.clone(),
            status: String::new(),
            rollback: "优先移入系统废纸篓/回收站（可恢复）；失败则直接删除；本批次记录原路径".into(),
        };
        if !allowed_roots.iter().any(|r| path.starts_with(r)) {
            it.status = "跳过：越出批准扫描根".into();
            report.skipped.push(format!("{}：越界，拒绝", path.display()));
            items.push(it);
            continue;
        }
        let md = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                it.status = format!("已消失（{e}）");
                items.push(it);
                continue;
            }
        };
        if crate::scan::is_link_like(&md) {
            it.status = "跳过：符号链接，不跟随".into();
            report.skipped.push(format!("{}：符号链接", path.display()));
            items.push(it);
            continue;
        }
        if !md.is_file() {
            it.status = "跳过：不是普通文件".into();
            report.skipped.push(format!("{}：非普通文件", path.display()));
            items.push(it);
            continue;
        }
        if md.len() != *size {
            it.status = format!("跳过：大小已变化（扫描 {}，现在 {}）", size, md.len());
            report.skipped.push(format!("{}：扫描后大小变化", path.display()));
            items.push(it);
            continue;
        }
        let canonical_path = match fs::canonicalize(path) {
            Ok(p) => p,
            Err(e) => {
                it.status = format!("跳过：无法解析路径（{e}）");
                report.skipped.push(format!("{}：无法解析路径", path.display()));
                items.push(it);
                continue;
            }
        };
        if !canonical_roots.iter().any(|r| canonical_path.starts_with(r)) {
            it.status = "跳过：越出批准扫描根".into();
            report.skipped.push(format!("{}：越界，拒绝", path.display()));
            items.push(it);
            continue;
        }
        if crate::scan::is_protected_root(&canonical_path) {
            it.status = "跳过：受保护路径".into();
            report.skipped.push(format!("{}：受保护路径", path.display()));
            items.push(it);
            continue;
        }
        canonical_by_path.insert(path.clone(), canonical_path);
        valid_indices.push(items.len());
        items.push(it);
    }

    // 2) 批量移入系统回收站/废纸篓（macOS 一次 osascript 处理一批，避免逐文件启动进程）
    let trash_results: HashMap<PathBuf, Result<(), String>> = if prefer_trash() {
        let to_trash: Vec<PathBuf> = valid_indices
            .iter()
            .map(|&i| items[i].path.clone())
            .filter(|p| !is_in_trash(p))
            .collect();
        trash_paths(&to_trash)
    } else {
        HashMap::new()
    };

    let mut removed_canonical_files: Vec<PathBuf> = Vec::new();
    for &i in &valid_indices {
        let path = items[i].path.clone();
        let size = items[i].size;
        let result: Result<&'static str, String> = if is_in_trash(&path) {
            match fs::remove_file(&path) {
                Ok(()) => Ok("永久删除"),
                Err(e) => Err(e.to_string()),
            }
        } else if prefer_trash() {
            match trash_results.get(&path) {
                Some(Ok(())) => Ok(trash_label()),
                Some(Err(trash_err)) => match fs::remove_file(&path) {
                    Ok(()) => Ok("直接删除"),
                    Err(e) => Err(format!("移入回收站失败（{trash_err}），直接删除也失败：{e}")),
                },
                None => match fs::remove_file(&path) {
                    Ok(()) => Ok("直接删除"),
                    Err(e) => Err(e.to_string()),
                },
            }
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok("直接删除"),
                Err(e) => Err(e.to_string()),
            }
        };
        match result {
            Ok(method) => {
                items[i].status = format!("已处理（{method}），释放 {} 字节", size);
                report.freed_bytes += size;
                removed_canonical_files.push(
                    canonical_by_path
                        .get(&path)
                        .cloned()
                        .unwrap_or_else(|| path.clone()),
                );
            }
            Err(e) => {
                items[i].status = format!("失败：{e}（可能被占用，请关闭对应应用后重试）");
                report.skipped.push(format!("{}：{e}", path.display()));
            }
        }
    }
    report.items = items;

    // 3) 按深度从深到浅，尝试删除变空的候选目录（仅 remove_dir，非空跳过）
    let mut dirs: Vec<PathBuf> = candidate_dirs.iter().cloned().collect();
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in dirs {
        // 扫描根目录本身永不删除（例如用户自选 ~/Downloads，清理后 Downloads 仍保留）
        if allowed_roots.contains(&d) {
            continue;
        }
        let d_canonical = match fs::canonicalize(&d) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if canonical_roots.iter().any(|r| r == &d_canonical) {
            continue;
        }
        if !canonical_roots.iter().any(|r| d_canonical.starts_with(r)) {
            continue;
        }
        // 只考虑已删文件祖先链上的目录，避免误碰无关空目录
        let on_chain = removed_canonical_files
            .iter()
            .any(|f| f.parent().map(|par| par.starts_with(&d_canonical)).unwrap_or(false));
        if !on_chain {
            continue;
        }
        match fs::symlink_metadata(&d) {
            Ok(md) if md.is_dir() && !crate::scan::is_link_like(&md) => {}
            _ => continue,
        }
        match fs::read_dir(&d) {
            Ok(mut rd) => {
                if rd.next().is_some() {
                    continue; // 非空：含保留文件或未删子项，绝不删
                }
            }
            Err(_) => continue,
        }
        // 并发写入等导致非空时 remove_dir 失败，静默跳过并留待复扫
        if fs::remove_dir(&d).is_ok() {
            report.removed_dirs += 1;
        }
    }

    report
}

fn trash_paths(paths: &[PathBuf]) -> HashMap<PathBuf, Result<(), String>> {
    let mut out = HashMap::new();
    #[cfg(target_os = "macos")]
    {
        for chunk in paths.chunks(200) {
            let results = trash_batch_macos(chunk);
            for (p, r) in chunk.iter().zip(results) {
                out.insert(p.clone(), r);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        for p in paths {
            let r = trash_windows(p).map(|_| ());
            out.insert(p.clone(), r);
        }
    }
    #[cfg(target_os = "linux")]
    {
        for p in paths {
            let r = trash_linux(p).map(|_| ());
            out.insert(p.clone(), r);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        for p in paths {
            out.insert(p.clone(), Err("当前平台不支持回收站".into()));
        }
    }
    out
}

/// macOS：用 NSFileManager.trashItemAtURL 批量移入废纸篓（不依赖 Finder 自动化权限）。
#[cfg(target_os = "macos")]
fn trash_batch_macos(paths: &[PathBuf]) -> Vec<Result<(), String>> {
    if paths.is_empty() {
        return Vec::new();
    }
    const SCRIPT: &str = r#"
ObjC.import('Foundation');
function run(argv) {
  var fm = $.NSFileManager.defaultManager;
  var out = [];
  for (var i = 0; i < argv.length; i++) {
    var url = $.NSURL.fileURLWithPath(argv[i]);
    var err = Ref();
    var ok = fm.trashItemAtURLResultingItemURLError(url, null, err);
    if (ok) { out.push({ok: true}); }
    else { out.push({ok: false, err: err[0] ? ObjC.unwrap(err[0].localizedDescription) : 'unknown'}); }
  }
  return JSON.stringify(out);
}
"#;
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-l")
        .arg("JavaScript")
        .arg("-e")
        .arg(SCRIPT)
        .arg("--")
        .args(paths.iter().map(|p| p.to_string_lossy().into_owned()))
        .output();
    let fail_all = |msg: String| -> Vec<Result<(), String>> {
        paths.iter().map(|_| Err(msg.clone())).collect()
    };
    let output = match output {
        Ok(o) => o,
        Err(e) => return fail_all(format!("无法启动 osascript：{e}")),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return fail_all(format!("osascript 失败：{}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<Vec<serde_json::Value>, _> = serde_json::from_str(stdout.trim());
    let Ok(parsed) = parsed else {
        return fail_all("回收站返回格式异常".into());
    };
    if parsed.len() != paths.len() {
        return fail_all("回收站返回数量不匹配".into());
    }
    parsed
        .into_iter()
        .map(|v| {
            if v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
                Ok(())
            } else {
                Err(v.get("err")
                    .and_then(|s| s.as_str())
                    .unwrap_or("未知错误")
                    .to_string())
            }
        })
        .collect()
}

/// Windows 回收站：SHFileOperationW + FO_DELETE + FOF_ALLOWUNDO（可恢复）。
#[cfg(target_os = "windows")]
fn trash_windows(path: &Path) -> Result<&'static str, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFileOperationW,
        SHFILEOPSTRUCTW,
    };
    // pFrom 需要双 NUL 结尾的宽字符串（可含多个路径，这里单个）。
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    let result = unsafe { SHFileOperationW(&mut op) };
    if result == 0 && !path.exists() {
        Ok("移入回收站")
    } else {
        Err(format!("SHFileOperationW 返回 {result}"))
    }
}

/// Linux（freedesktop）回收站：把文件移入 ~/.local/share/Trash/files 并写 .trashinfo。
#[cfg(target_os = "linux")]
fn trash_linux(path: &Path) -> Result<&'static str, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let trash = home.join(".local/share/Trash");
    let files = trash.join("files");
    let info = trash.join("info");
    fs::create_dir_all(&files).map_err(|e| format!("创建回收站 files 失败：{e}"))?;
    fs::create_dir_all(&info).map_err(|e| format!("创建回收站 info 失败：{e}"))?;

    let name = path.file_name().ok_or_else(|| "无法取得文件名".to_string())?;
    let name_str = name.to_string_lossy().into_owned();
    let mut dest = files.join(&name_str);
    let mut n = 1u32;
    while dest.exists() {
        dest = files.join(format!("{name_str}.{n}"));
        n += 1;
    }
    let dest_name = dest.file_name().unwrap_or(name).to_string_lossy().into_owned();
    let info_text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        url_encode(path.to_string_lossy().as_bytes()),
        trash_date()
    );
    fs::write(info.join(format!("{dest_name}.trashinfo")), info_text)
        .map_err(|e| e.to_string())?;
    fs::rename(path, &dest).map_err(|e| e.to_string())?;
    Ok("移入回收站")
}

/// RFC 2396 风格 URL 编码（trashinfo 的 Path 字段要求）。
#[cfg(target_os = "linux")]
fn url_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &b in bytes {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 民用日→日期（Howard Hinnant civil_from_days），供 trashinfo 的 DeletionDate。
#[cfg(target_os = "linux")]
fn trash_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}")
}

pub fn write_manifest(report: &BatchReport, dir: &Path) -> Option<PathBuf> {
    let _ = fs::create_dir_all(dir);
    let name = format!("{}.manifest.txt", report.batch_id);
    let out = dir.join(&name);
    let mut s = String::new();
    s.push_str(&format!("批次 {}\n时间 {}\n", report.batch_id, report.created_at));
    s.push_str(&format!("已释放字节 {}\n已删空目录 {}\n跳过 {} 项\n\n", report.freed_bytes, report.removed_dirs, report.skipped.len()));
    for it in &report.items {
        s.push_str(&format!("[{}] {} | {} | {} | 回滚: {}\n", it.category, it.path.display(), it.size, it.status, it.rollback));
    }
    if !report.skipped.is_empty() {
        s.push_str("\n--- 跳过 ---\n");
        for sk in &report.skipped {
            s.push_str(&format!("- {sk}\n"));
        }
    }
    fs::write(&out, s).ok()?;
    Some(out)
}

pub fn collect_dirs(roots: &[crate::tree::Node]) -> HashSet<PathBuf> {
    let mut set = HashSet::new();
    fn rec(n: &crate::tree::Node, set: &mut HashSet<PathBuf>) {
        if n.is_dir {
            set.insert(n.path.clone());
            for c in &n.children {
                rec(c, set);
            }
        }
    }
    for r in roots {
        rec(r, &mut set);
    }
    set
}
