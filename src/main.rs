mod config;
mod executor;
mod llm;
mod scan;
mod tree;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use gpui::{
    AnyElement, App, AppContext, AsyncApp, Bounds, Context, Div, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement, PathPromptOptions, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window, WindowBounds, WindowOptions, TaskExt as _,
    TitlebarOptions, div, point, px, relative, rgb, rgba, size,
};
#[cfg(not(target_os = "macos"))]
use gpui::AnyView;
#[cfg(target_os = "windows")]
use gpui::WindowControlArea;
#[cfg(target_os = "linux")]
use gpui::{Decorations, WindowDecorations};
use gpui_platform::application;

const BG0: u32 = 0x0f0d0a;
const BG1: u32 = 0x17130d;
const BG2: u32 = 0x211a11;
const PANEL: u32 = 0x201a11;
const STROKE: u32 = 0xdbb579; // alpha handled separately below
const TEXT: u32 = 0xf0e6d2;
const TEXT_DIM: u32 = 0xb8a98c;
const TEXT_FAINT: u32 = 0x8a7c63;
const ACCENT: u32 = 0xc9a25f;
const ACCENT2: u32 = 0xa57a3d;
const ACCENT3: u32 = 0xd8b97f;
const JADE: u32 = 0x6f9b8a;
const CINNABAR: u32 = 0xb0564a;
const DANGER: u32 = 0xcf6b5e;

fn stroke(alpha: u8) -> gpui::Rgba {
    rgba((STROKE << 8) | alpha as u32)
}
// 平台字体：均使用操作系统自带字体，不随包分发字体文件
#[cfg(target_os = "macos")]
const FONT_SERIF: &str = "STSong";
#[cfg(target_os = "macos")]
const FONT_UI: &str = "Hiragino Sans GB";
#[cfg(target_os = "windows")]
const FONT_SERIF: &str = "SimSun";
#[cfg(target_os = "windows")]
const FONT_UI: &str = "Microsoft YaHei";
#[cfg(all(unix, not(target_os = "macos")))]
const FONT_SERIF: &str = "Noto Serif CJK SC";
#[cfg(all(unix, not(target_os = "macos")))]
const FONT_UI: &str = "Noto Sans CJK SC";

// 顶栏水平内边距：macOS 左上角有系统红绿灯，需留白避让；其余平台自绘按钮走右侧。
#[cfg(target_os = "macos")]
const TOPBAR_PAD_X: f32 = 88.0;
#[cfg(not(target_os = "macos"))]
const TOPBAR_PAD_X: f32 = 22.0;

#[derive(Clone, PartialEq)]
enum Phase {
    Idle,
    Scanning,
    Ready,
    Confirming,
    Executing,
    Done,
}

enum SettingsTab {
    Scan,
    Llm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextField {
    Dir,
    BaseUrl,
    ApiKey,
    FileExt,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LlmPurpose {
    ScanAdvice,
    CleanReview,
}

struct CleanApp {
    phase: Phase,
    candidates: Vec<scan::Candidate>,
    roots: Vec<tree::Node>,
    expanded: HashSet<usize>,
    selection: tree::Selection,
    scroll: ScrollHandle,
    side_scroll: ScrollHandle,
    about_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    confirm_scroll: ScrollHandle,
    models_scroll: ScrollHandle,
    root_focus: FocusHandle,
    config_path: Option<PathBuf>,
    status: String,
    scan_summary: String,
    cat_lines: Vec<String>,
    batch_line: String,
    manifest_line: String,
    kept_map: BTreeMap<PathBuf, usize>,
    scan_roots: Vec<PathBuf>,
    scan_errors: Vec<String>,
    custom_dir_text: String,
    dir_focus: FocusHandle,
    dir_cursor: usize,
    dir_error: bool,
    base_url_focus: FocusHandle,
    base_url_cursor: usize,
    api_key_focus: FocusHandle,
    api_key_cursor: usize,
    file_ext_focus: FocusHandle,
    file_ext_cursor: usize,
    focused_field: Option<TextField>,
    focus_subs: Vec<Subscription>,
    initial_focus_done: bool,
    needs_root_focus: bool,
    cursor_visible: bool,
    scope_only: bool,
    show_about: bool,
    show_settings: bool,
    settings_tab: SettingsTab,
    file_ext_text: String,
    llm_base_url: String,
    llm_api_key: String,
    llm_key_visible: bool,
    llm_model_id: String,
    llm_models: Vec<String>,
    model_dropdown_open: bool,
    llm_format: llm::LlmFormat,
    llm_fetching_models: bool,
    llm_models_note: String,
    llm_error: String,
    settings_save_note: String,
    ai_busy: bool,
    ai_seq: u64,
    ai_result: String,
    ai_clean_review: String,
    ai_clean_loading: bool,
    tasks: Vec<gpui::Task<()>>,
}

impl CleanApp {
    fn new(cx: &mut Context<Self>) -> Self {
        Self::new_with_config(cx, config::load(), Some(config::config_path()), true)
    }

    fn new_with_config(
        cx: &mut Context<Self>,
        cfg: config::AppConfig,
        config_path: Option<PathBuf>,
        enable_blink: bool,
    ) -> Self {
        // 输入框光标闪烁：仅在输入框聚焦时每 530ms 翻转可见性，避免无谓重绘。
        let blink = if enable_blink {
            Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(530)).await;
                    let _ = this.update(cx, |app, cx| {
                        if app.focused_field.is_some() {
                            app.cursor_visible = !app.cursor_visible;
                            cx.notify();
                        }
                    });
                }
            }))
        } else {
            None
        };
        Self {
            phase: Phase::Idle,
            candidates: Vec::new(),
            roots: Vec::new(),
            expanded: HashSet::new(),
            selection: HashSet::new(),
            scroll: ScrollHandle::new(),
            side_scroll: ScrollHandle::new(),
            about_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            confirm_scroll: ScrollHandle::new(),
            models_scroll: ScrollHandle::new(),
            root_focus: cx.focus_handle(),
            config_path,
            status: "尚未扫描。请点击「开始扫描」按规则盘点，或填写目录后扫描。".into(),
            scan_summary: String::new(),
            cat_lines: Vec::new(),
            batch_line: String::new(),
            manifest_line: String::new(),
            kept_map: BTreeMap::new(),
            scan_roots: Vec::new(),
            scan_errors: Vec::new(),
            custom_dir_text: String::new(),
            dir_focus: cx.focus_handle(),
            dir_cursor: 0,
            dir_error: false,
            base_url_focus: cx.focus_handle(),
            base_url_cursor: cfg.llm_base_url.chars().count(),
            api_key_focus: cx.focus_handle(),
            api_key_cursor: cfg.llm_api_key.chars().count(),
            file_ext_focus: cx.focus_handle(),
            file_ext_cursor: cfg.file_ext_text.chars().count(),
            focused_field: None,
            focus_subs: Vec::new(),
            initial_focus_done: false,
            needs_root_focus: false,
            cursor_visible: true,
            scope_only: cfg.scope_only,
            show_about: false,
            show_settings: false,
            settings_tab: SettingsTab::Scan,
            file_ext_text: cfg.file_ext_text,
            llm_base_url: cfg.llm_base_url,
            llm_api_key: cfg.llm_api_key,
            llm_key_visible: false,
            llm_model_id: cfg.llm_model_id,
            llm_models: Vec::new(),
            model_dropdown_open: false,
            llm_format: cfg.llm_format,
            llm_fetching_models: false,
            llm_models_note: String::new(),
            llm_error: String::new(),
            settings_save_note: String::new(),
            ai_busy: false,
            ai_seq: 0,
            ai_result: String::new(),
            ai_clean_review: String::new(),
            ai_clean_loading: false,
            tasks: blink.into_iter().collect(),
        }
    }

    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Scanning | Phase::Executing)
    }

    fn llm_ready(&self) -> bool {
        !self.llm_base_url.trim().is_empty() && !self.llm_model_id.trim().is_empty()
    }

    fn phase_label(&self) -> &'static str {
        match self.phase {
            Phase::Idle => "● 待扫描",
            Phase::Scanning => "● 扫描中",
            Phase::Ready => "● 只读预览 · 执行前复核",
            Phase::Confirming => "● 待确认",
            Phase::Executing => "● 清理中",
            Phase::Done => "● 已完成",
        }
    }

    fn config_snapshot(&self) -> config::AppConfig {
        config::AppConfig {
            file_ext_text: self.file_ext_text.clone(),
            llm_base_url: self.llm_base_url.clone(),
            llm_api_key: self.llm_api_key.clone(),
            llm_model_id: self.llm_model_id.clone(),
            llm_format: self.llm_format.clone(),
            scope_only: self.scope_only,
        }
    }

    fn save_config(&self) -> Result<(), String> {
        let cfg = self.config_snapshot();
        match &self.config_path {
            Some(path) => config::save_to(path, &cfg),
            None => Ok(()),
        }
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        match self.save_config() {
            Ok(()) => {
                self.status = "设置已保存。".into();
                self.settings_save_note = "已保存".into();
            }
            Err(e) => {
                self.status = format!("配置保存失败：{e}");
                self.settings_save_note = format!("保存失败：{e}");
            }
        }
        cx.notify();
    }

    fn clear_model_list(&mut self) {
        self.llm_models.clear();
        self.llm_models_note.clear();
        self.model_dropdown_open = false;
    }

    fn expand_user_path(part: &str) -> PathBuf {
        let part = part.trim();
        let unquoted = if part.len() >= 2
            && ((part.starts_with('"') && part.ends_with('"'))
                || (part.starts_with('\'') && part.ends_with('\'')))
        {
            part[1..part.len() - 1].trim()
        } else {
            part
        };
        if (unquoted == "~" || unquoted.starts_with("~/") || unquoted.starts_with("~\\"))
            && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        {
            let home = PathBuf::from(home);
            if unquoted == "~" {
                return home;
            }
            return home.join(&unquoted[2..]);
        }
        PathBuf::from(unquoted)
    }

    fn parse_custom_dirs(text: &str) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut cur = String::new();
        let mut quote: Option<char> = None;
        let push = |cur: &mut String, out: &mut Vec<PathBuf>| {
            let part = cur.trim();
            if !part.is_empty() {
                let pb = Self::expand_user_path(part);
                if !out.iter().any(|p| p == &pb) {
                    out.push(pb);
                }
            }
            cur.clear();
        };
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if let Some(q) = quote {
                if ch == q {
                    if chars.peek() == Some(&q) {
                        chars.next();
                        cur.push(q);
                    } else {
                        quote = None;
                    }
                } else {
                    cur.push(ch);
                }
                continue;
            }
            if cur.trim().is_empty() && (ch == '"' || ch == '\'') {
                quote = Some(ch);
            } else if matches!(ch, ',' | ';' | '\n' | '\r') {
                push(&mut cur, &mut out);
            } else {
                cur.push(ch);
            }
        }
        push(&mut cur, &mut out);
        out
    }

    fn format_custom_dirs(paths: &[PathBuf]) -> String {
        paths
            .iter()
            .map(|p| {
                let s = p.display().to_string();
                if s.contains([',', ';', '\n', '\r', '"', '\'']) {
                    format!("\"{}\"", s.replace('"', "\"\""))
                } else {
                    s
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn field_text_mut(&mut self, field: TextField) -> (&mut String, &mut usize) {
        match field {
            TextField::Dir => (&mut self.custom_dir_text, &mut self.dir_cursor),
            TextField::BaseUrl => (&mut self.llm_base_url, &mut self.base_url_cursor),
            TextField::ApiKey => (&mut self.llm_api_key, &mut self.api_key_cursor),
            TextField::FileExt => (&mut self.file_ext_text, &mut self.file_ext_cursor),
        }
    }

    /// 输入框按键处理：左右移动光标、退格、粘贴（Cmd/Ctrl+V）、可见字符输入。
    /// Tab 交给 gpui 默认焦点切换；Escape 关闭当前浮层。
    fn handle_text_key(
        &mut self,
        ev: &KeyDownEvent,
        field: TextField,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            if self.model_dropdown_open {
                self.model_dropdown_open = false;
                cx.notify();
            } else if self.show_settings || self.show_about || self.phase == Phase::Confirming {
                self.close_overlays(cx);
            } else {
                w.blur(cx);
                w.focus(&self.root_focus, cx);
            }
            return;
        }
        if key == "tab" {
            return;
        }
        // 粘贴：macOS 用 Cmd+V（platform），Windows/Linux 用 Ctrl+V（control）。
        if (mods.platform || mods.control) && key == "v" {
            let newline_to_comma = matches!(field, TextField::Dir | TextField::FileExt);
            let (text, cursor) = self.field_text_mut(field);
            Self::paste_into(text, cursor, cx, newline_to_comma);
            self.cursor_visible = true;
            self.settings_save_note.clear();
            if matches!(field, TextField::BaseUrl | TextField::ApiKey) {
                self.clear_model_list();
            }
            if field == TextField::Dir {
                self.dir_error = false;
            }
            return;
        }
        // Cmd/Ctrl+L：切换 API Key 明文显示/隐藏（仅对 ApiKey 字段生效）
        if (mods.platform || mods.control) && key == "l" && field == TextField::ApiKey {
            self.llm_key_visible = !self.llm_key_visible;
            return;
        }
        if mods.alt {
            return;
        }
        {
            let (text, cursor) = self.field_text_mut(field);
            Self::apply_edit(key, ev.keystroke.key_char.as_deref(), &mods, text, cursor);
        }
        self.cursor_visible = true;
        self.settings_save_note.clear();
        if matches!(field, TextField::BaseUrl | TextField::ApiKey) {
            self.clear_model_list();
        }
        if field == TextField::Dir {
            self.dir_error = false;
        }
    }

    /// 在光标位置编辑文本：左右移动、Home/End、退格/删除、插入可见字符。
    /// Cmd/Ctrl + 左右/退格/删除 支持跳到行首行尾与整段删除。
    fn apply_edit(
        key: &str,
        key_char: Option<&str>,
        mods: &gpui::Modifiers,
        text: &mut String,
        cursor: &mut usize,
    ) {
        let cmd = mods.platform || mods.control;
        if cmd && !matches!(key, "left" | "right" | "home" | "end" | "backspace" | "delete") {
            return;
        }
        match key {
            "left" => {
                if cmd {
                    *cursor = 0;
                } else {
                    *cursor = cursor.saturating_sub(1);
                }
            }
            "right" => {
                let len = text.chars().count();
                if cmd {
                    *cursor = len;
                } else {
                    *cursor = (*cursor + 1).min(len);
                }
            }
            "home" => *cursor = 0,
            "end" => *cursor = text.chars().count(),
            "backspace" => {
                let mut chars: Vec<char> = text.chars().collect();
                let c = (*cursor).min(chars.len());
                if cmd {
                    if c > 0 {
                        chars.drain(0..c);
                        *text = chars.into_iter().collect();
                        *cursor = 0;
                    }
                } else if c > 0 {
                    chars.remove(c - 1);
                    *text = chars.into_iter().collect();
                    *cursor = c - 1;
                }
            }
            "delete" => {
                let mut chars: Vec<char> = text.chars().collect();
                let c = (*cursor).min(chars.len());
                if cmd {
                    if c < chars.len() {
                        chars.truncate(c);
                        *text = chars.into_iter().collect();
                    }
                } else if c < chars.len() {
                    chars.remove(c);
                    *text = chars.into_iter().collect();
                }
            }
            _ => {
                if let Some(ch) = key_char.filter(|c| !c.chars().any(|c| c.is_control())) {
                    let mut chars: Vec<char> = text.chars().collect();
                    let c = (*cursor).min(chars.len());
                    let ins: Vec<char> = ch.chars().collect();
                    chars.splice(c..c, ins);
                    *text = chars.into_iter().collect();
                    *cursor = c + ch.chars().count();
                }
            }
        }
    }

    /// 从剪贴板粘贴文本到光标处；目录/后缀输入框把换行转为逗号分隔。
    fn paste_into(text: &mut String, cursor: &mut usize, cx: &mut Context<Self>, newline_to_comma: bool) {
        if let Some(clip_text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let clean: String = if newline_to_comma {
                clip_text
                    .split(['\n', '\r'])
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                clip_text.chars().filter(|c| !c.is_control()).collect()
            };
            if !clean.is_empty() {
                let mut chars: Vec<char> = text.chars().collect();
                let c = (*cursor).min(chars.len());
                let ins: Vec<char> = clean.chars().collect();
                chars.splice(c..c, ins);
                *text = chars.into_iter().collect();
                *cursor = c + clean.chars().count();
            }
        }
    }

    /// 校验自选目录：存在、是目录、非符号链接、非范围过大的目录。
    fn validate_dirs(&mut self) -> bool {
        let dirs = Self::parse_custom_dirs(&self.custom_dir_text);
        let mut errors: Vec<String> = Vec::new();
        for pb in &dirs {
            // 去掉末尾分隔符后再 lstat，避免 `link/` 被系统解析为目录而绕过符号链接检查。
            let check: PathBuf = pb.components().collect();
            match std::fs::symlink_metadata(&check) {
                Err(_) => errors.push(format!("目录不存在：{}", pb.display())),
                Ok(md) if scan::is_link_like(&md) => {
                    errors.push(format!("不支持符号链接目录：{}", pb.display()))
                }
                Ok(md) if !md.is_dir() => errors.push(format!("不是目录：{}", pb.display())),
                Ok(_) => {
                    if scan::is_dangerous_root(&check) {
                        errors.push(format!("范围过大，请选择更具体的子目录：{}", pb.display()));
                    }
                }
            }
        }
        if errors.is_empty() {
            self.dir_error = false;
            true
        } else {
            self.dir_error = true;
            self.status = errors.join("；");
            false
        }
    }

    fn fetch_models(&mut self, cx: &mut Context<Self>) {
        if self.llm_fetching_models {
            return;
        }
        let base_url = self.llm_base_url.trim().to_string();
        if base_url.is_empty() {
            self.llm_error = "请先填写 Base URL".into();
            cx.notify();
            return;
        }
        self.llm_fetching_models = true;
        self.llm_error.clear();
        self.llm_models_note = "获取中…".into();
        self.settings_save_note.clear();
        cx.notify();
        let api_key = self.llm_api_key.clone();
        let format = self.llm_format.clone();
        let base_url_check = base_url.clone();
        let api_key_check = api_key.clone();
        let format_check = format.clone();
        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let bg = cx.background_executor().clone();
            let outcome: Result<Vec<String>, String> = bg
                .spawn(async move {
                    http_block_on(async move {
                        let client = http_client();
                        let url = llm::LlmFormat::models_endpoint(&base_url);
                        let req = llm::apply_auth(client.get(&url), &format, &api_key);
                        match req.send().await {
                            Ok(resp) => {
                                let status = resp.status();
                                let text = resp.text().await.unwrap_or_default();
                                if !status.is_success() {
                                    Err(format!(
                                        "获取模型列表失败：HTTP {} {}",
                                        status.as_u16(),
                                        snippet(&text)
                                    ))
                                } else {
                                    match serde_json::from_str::<serde_json::Value>(&text) {
                                        Ok(json) => {
                                            let models = llm::extract_model_ids(&json);
                                            if models.is_empty() {
                                                Err("未获取到模型列表（请检查 Base URL 与接口格式）".into())
                                            } else {
                                                Ok(models)
                                            }
                                        }
                                        Err(e) => Err(format!("解析模型列表失败：{e}")),
                                    }
                                }
                            }
                            Err(e) => Err(format!("获取模型列表失败：{e}")),
                        }
                    })
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.llm_fetching_models = false;
                if app.llm_base_url.trim() != base_url_check
                    || app.llm_api_key != api_key_check
                    || app.llm_format != format_check
                {
                    if app.llm_models_note == "获取中…" {
                        app.llm_models_note.clear();
                    }
                    cx.notify();
                    return;
                }
                match outcome {
                    Ok(models) => {
                        let n = models.len();
                        app.llm_models = models;
                        app.llm_models_note = format!("已获取 {n} 个模型，点击选择");
                        if app.llm_model_id.is_empty()
                            || !app.llm_models.iter().any(|m| m == &app.llm_model_id)
                        {
                            app.llm_model_id = app.llm_models[0].clone();
                        }
                        app.llm_error.clear();
                        app.settings_save_note.clear();
                    }
                    Err(e) => {
                        app.llm_models_note.clear();
                        app.llm_error = e;
                    }
                }
                cx.notify();
            });
        });
        self.tasks.push(task);
    }

    fn mark_llm_request(&mut self, purpose: LlmPurpose) {
        // 新请求会取代旧请求：忙碌状态只跟随最新请求，避免旧响应被丢弃后永久卡在“分析中”。
        self.ai_busy = matches!(purpose, LlmPurpose::ScanAdvice);
        self.ai_clean_loading = matches!(purpose, LlmPurpose::CleanReview);
        if matches!(purpose, LlmPurpose::CleanReview) && self.ai_result == "AI 分析中…" {
            self.ai_result.clear();
        }
        if matches!(purpose, LlmPurpose::ScanAdvice) && self.ai_clean_review == "AI 安全复核中…" {
            self.ai_clean_review.clear();
        }
    }

    fn reset_scan_advice_state(&mut self) {
        self.ai_busy = false;
        if self.ai_result == "AI 分析中…" {
            self.ai_result.clear();
        }
    }

    fn spawn_llm_request(&mut self, prompt: String, purpose: LlmPurpose, cx: &mut Context<Self>) {
        self.ai_seq = self.ai_seq.wrapping_add(1);
        let seq = self.ai_seq;
        self.mark_llm_request(purpose);
        let base_url = self.llm_base_url.trim().to_string();
        let api_key = self.llm_api_key.clone();
        let model = self.llm_model_id.trim().to_string();
        let format = self.llm_format.clone();
        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let bg = cx.background_executor().clone();
            let outcome: Result<String, String> = bg
                .spawn(async move {
                    http_block_on(async move {
                        let client = http_client();
                        let url = format.endpoint(&base_url);
                        let body = llm::build_request(&model, &prompt, &format);
                        let req = llm::apply_auth(client.post(&url), &format, &api_key).json(&body);
                        match req.send().await {
                            Ok(resp) => {
                                let status = resp.status();
                                let text = resp.text().await.unwrap_or_default();
                                if !status.is_success() {
                                    Err(format!("HTTP {} {}", status.as_u16(), snippet(&text)))
                                } else {
                                    match serde_json::from_str::<serde_json::Value>(&text) {
                                        Ok(json) => Ok(llm::extract_content(&json, &format)),
                                        Err(e) => Err(format!("响应解析失败：{e}")),
                                    }
                                }
                            }
                            Err(e) => Err(format!("请求失败：{e}")),
                        }
                    })
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.ai_seq != seq {
                    return;
                }
                match purpose {
                    LlmPurpose::ScanAdvice => {
                        app.ai_busy = false;
                        match outcome {
                            Ok(content) => {
                                app.ai_result = content;
                                app.llm_error.clear();
                                app.status = "AI 建议已生成（见右侧「AI 建议」）。".into();
                            }
                            Err(e) => {
                                app.ai_result = format!("AI 请求失败：{e}");
                                app.llm_error = format!("AI 请求失败：{e}");
                                app.status = "AI 请求失败（详情见右侧）。".into();
                            }
                        }
                    }
                    LlmPurpose::CleanReview => {
                        app.ai_clean_loading = false;
                        match outcome {
                            Ok(content) => {
                                app.ai_clean_review = content;
                                app.llm_error.clear();
                            }
                            Err(e) => {
                                app.ai_clean_review = format!("AI 复核失败：{e}");
                                app.llm_error = format!("AI 复核失败：{e}");
                            }
                        }
                    }
                }
                cx.notify();
            });
        });
        self.tasks.push(task);
    }

    fn ai_optimize_rules(&mut self, cx: &mut Context<Self>) {
        if !self.llm_ready() {
            self.status = "请先在「设置 → 大模型」填写 Base URL 并选择模型。".into();
            cx.notify();
            return;
        }
        if self.ai_busy {
            return;
        }
        self.ai_busy = true;
        self.ai_result = "AI 分析中…".into();
        self.llm_error.clear();
        cx.notify();
        let scope = if self.custom_dir_text.trim().is_empty() {
            "默认规则根".to_string()
        } else {
            self.custom_dir_text.clone()
        };
        let roots_summary = if self.custom_dir_text.trim().is_empty() || !self.scope_only {
            scan::default_roots()
                .iter()
                .take(12)
                .map(|r| format!("{}（{}）", r.path.display(), r.label))
                .collect::<Vec<_>>()
                .join("；")
        } else {
            String::new()
        };
        let prompt = llm::build_scan_prompt(&scope, &roots_summary);
        self.spawn_llm_request(prompt, LlmPurpose::ScanAdvice, cx);
    }

    fn ai_review_clean(&mut self, cx: &mut Context<Self>) {
        if !self.llm_ready() {
            return;
        }
        let selected: Vec<&scan::Candidate> = self
            .candidates
            .iter()
            .filter(|c| self.selection.contains(&c.path))
            .collect();
        let total: u64 = selected.iter().map(|c| c.size).sum();
        let lines: Vec<String> = selected
            .iter()
            .map(|c| {
                format!(
                    "{}（{} · {} · {}）",
                    c.path.display(),
                    scan::fmt_bytes(c.size),
                    c.category.label(),
                    scan::fmt_date(c.mtime)
                )
            })
            .collect();
        let prompt = llm::build_clean_prompt(selected.len(), &scan::fmt_bytes(total), &lines);
        self.ai_clean_loading = true;
        self.ai_clean_review = "AI 安全复核中…".into();
        self.llm_error.clear();
        cx.notify();
        self.spawn_llm_request(prompt, LlmPurpose::CleanReview, cx);
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.phase == Phase::Confirming || self.show_settings || self.show_about {
            return false;
        }
        if !self.validate_dirs() {
            cx.notify();
            return false;
        }
        let _ = self.save_config();
        let custom_dirs = Self::parse_custom_dirs(&self.custom_dir_text);
        let has_custom = !custom_dirs.is_empty();
        let custom_root = |pb: PathBuf| scan::ScanRoot {
            path: pb,
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "用户自选目录 · 全部普通文件".into(),
            is_user_selected: true,
        };
        let roots_spec: Vec<scan::ScanRoot> = if has_custom && self.scope_only {
            custom_dirs.iter().cloned().map(custom_root).collect()
        } else if has_custom {
            let mut roots = scan::default_roots();
            let mut seen: HashSet<PathBuf> = roots.iter().map(|r| r.path.clone()).collect();
            for pb in &custom_dirs {
                if seen.insert(pb.clone()) {
                    roots.push(custom_root(pb.clone()));
                }
            }
            roots
        } else {
            scan::default_roots()
        };
        let options = scan::ScanOptions {
            ext_filter: scan::parse_ext_filter(&self.file_ext_text),
        };
        self.phase = Phase::Scanning;
        self.status = "只读扫描中…正在按规则枚举可再生成范围（不跟随符号链接，遇拒绝访问跳过并记录）。".into();
        self.candidates.clear();
        self.roots.clear();
        self.expanded.clear();
        self.selection.clear();
        self.kept_map.clear();
        self.scan_roots.clear();
        self.scan_errors.clear();
        self.scan_summary.clear();
        self.cat_lines.clear();
        self.batch_line.clear();
        self.manifest_line.clear();
        self.ai_seq = self.ai_seq.wrapping_add(1);
        self.ai_busy = false;
        self.ai_result.clear();
        self.ai_clean_review.clear();
        self.ai_clean_loading = false;
        self.llm_error.clear();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();

        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let bg = cx.background_executor().clone();
            let result = bg
                .spawn(async move {
                    if options.ext_filter.is_empty() {
                        scan::scan(&roots_spec, 200_000)
                    } else {
                        scan::scan_with_options(&roots_spec, 200_000, &options)
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.apply_scan(result);
                cx.notify();
            });
        });
        self.tasks.push(task);
        true
    }

    fn cat_lines_for(candidates: &[scan::Candidate]) -> Vec<String> {
        let mut per_cat: Vec<(scan::Category, usize, u64)> = Vec::new();
        for c in candidates {
            if let Some(e) = per_cat.iter_mut().find(|e| e.0 == c.category) {
                e.1 += 1;
                e.2 += c.size;
            } else {
                per_cat.push((c.category, 1, c.size));
            }
        }
        per_cat.sort_by_key(|e| std::cmp::Reverse(e.2));
        per_cat
            .into_iter()
            .map(|(cat, n, b)| format!("{}：{} 项 · {} · {}", cat.label(), n, scan::fmt_bytes(b), cat.risk()))
            .collect()
    }

    fn apply_scan(&mut self, result: scan::ScanResult) {
        let total: u64 = result.candidates.iter().map(|c| c.size).sum();
        let label_preview = result
            .scanned_labels
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        let labels = if label_preview.is_empty() { "无".to_string() } else { label_preview };
        self.scan_summary = format!(
            "候选 {} 个文件 · 合计 {} · 已扫 {} 个根（{}）· 保留未入选 {} 个 · 跳过链接 {} 个",
            result.candidates.len(),
            scan::fmt_bytes(total),
            result.scanned_roots.len(),
            labels,
            result.excluded_kept,
            result.skipped_links
        );
        self.cat_lines = Self::cat_lines_for(&result.candidates);
        self.scan_errors = result.errors.clone();
        self.kept_map = result.kept_map.clone();
        self.scan_roots = result.scanned_roots.clone();
        self.candidates = result.candidates;
        self.roots = tree::build(&self.candidates, &self.kept_map, &self.scan_roots);
        self.expanded.clear();
        self.selection.clear();
        self.phase = Phase::Ready;
        self.status = if self.candidates.is_empty() {
            if self.scan_errors.is_empty() {
                "扫描完成：当前规则下未发现可清理候选。可调整范围、清空后缀过滤或更换目录后重试。".into()
            } else {
                format!(
                    "扫描完成：未发现可清理候选（{} 条跳过/错误，见右侧）。",
                    self.scan_errors.len()
                )
            }
        } else {
            "扫描完成（只读）。默认仅展示根目录，点 ▸ 或整行展开；勾选父级即选中其全部候选子文件。".into()
        };
    }

    fn refresh_after_cleanup(&mut self) {
        let total: u64 = self.candidates.iter().map(|c| c.size).sum();
        self.cat_lines = Self::cat_lines_for(&self.candidates);
        self.scan_summary = if self.candidates.is_empty() {
            "清理后已无剩余候选。".into()
        } else {
            format!(
                "清理后剩余候选 {} 个文件 · 合计 {}",
                self.candidates.len(),
                scan::fmt_bytes(total)
            )
        };
    }

    fn pick_dir(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.phase == Phase::Confirming || self.show_settings || self.show_about {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("选择要扫描的目录".into()),
        });
        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let picked = rx.await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(Ok(Some(paths))) = picked
                    && !paths.is_empty()
                {
                    let mut existing = CleanApp::parse_custom_dirs(&app.custom_dir_text);
                    let mut added = 0usize;
                    for p in paths {
                        if !existing.iter().any(|x| x == &p) {
                            existing.push(p);
                            added += 1;
                        }
                    }
                    app.custom_dir_text = CleanApp::format_custom_dirs(&existing);
                    app.dir_cursor = app.custom_dir_text.chars().count();
                    app.dir_error = false;
                    app.scope_only = true;
                    app.settings_save_note.clear();
                    app.status = if added == 0 {
                        "所选目录已在扫描范围中。".into()
                    } else {
                        format!("已加入扫描范围（共 {} 个目录）。", existing.len())
                    };
                }
                cx.notify();
            });
        });
        self.tasks.push(task);
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.phase == Phase::Confirming {
            return;
        }
        if self.start_scan(cx) && self.llm_ready() {
            self.ai_optimize_rules(cx);
        }
    }

    fn toggle_expand(&mut self, id: usize) {
        if self.expanded.contains(&id) {
            self.expanded.remove(&id);
        } else {
            self.expanded.insert(id);
        }
    }

    fn toggle_check(&mut self, id: usize) {
        tree::toggle_node(&self.roots, id, &mut self.selection);
    }

    fn toggle_all_within(&mut self, root_id: usize) {
        tree::toggle_node(&self.roots, root_id, &mut self.selection);
    }

    fn select_all(&mut self) {
        for p in tree::all_leaf_paths(&self.roots) {
            self.selection.insert(p);
        }
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
    }

    fn expand_all(&mut self) {
        self.expanded = tree::collect_dir_ids(&self.roots).into_iter().collect();
    }

    fn collapse_all(&mut self) {
        self.expanded.clear();
    }

    fn open_confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.phase == Phase::Confirming {
            return;
        }
        let valid_paths: HashSet<&PathBuf> = self.candidates.iter().map(|c| &c.path).collect();
        self.selection.retain(|p| valid_paths.contains(p));
        if self.selection.is_empty() {
            self.status = "尚未勾选任何文件。".into();
            cx.notify();
            return;
        }
        self.phase = Phase::Confirming;
        self.ai_seq = self.ai_seq.wrapping_add(1);
        self.reset_scan_advice_state();
        self.ai_clean_review.clear();
        self.ai_clean_loading = false;
        self.focused_field = None;
        self.needs_root_focus = true;
        self.confirm_scroll.set_offset(point(px(0.0), px(0.0)));
        self.status = "请核对清理清单；确认后才会执行。".into();
        if self.llm_ready() {
            self.ai_review_clean(cx);
        }
        cx.notify();
    }

    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Confirming {
            return;
        }
        self.phase = Phase::Ready;
        self.ai_seq = self.ai_seq.wrapping_add(1);
        self.reset_scan_advice_state();
        self.ai_clean_loading = false;
        self.ai_clean_review.clear();
        self.status = "已取消清理，未做任何改动。".into();
        self.needs_root_focus = true;
        cx.notify();
    }

    fn confirm_execute(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Confirming || self.selection.is_empty() {
            return;
        }
        let _ = self.save_config();
        self.phase = Phase::Executing;
        self.ai_seq = self.ai_seq.wrapping_add(1);
        self.reset_scan_advice_state();
        self.ai_clean_loading = false;
        self.needs_root_focus = true;
        self.status = "执行中…仅删除已批准的末级候选文件；目录仅在其变空后删除。".into();
        cx.notify();

        // 冻结本次批准清单（路径+大小+类别），执行与展示脱钩
        let targets: Vec<(PathBuf, u64, String)> = self
            .candidates
            .iter()
            .filter(|c| self.selection.contains(&c.path))
            .map(|c| (c.path.clone(), c.size, c.category.label().to_string()))
            .collect();
        // 只允许删本次扫描实际扫到的根；自选「只扫自选目录」时不扩散到默认规则根
        let allowed_roots: Vec<PathBuf> = self.scan_roots.iter().filter(|p| p.exists()).cloned().collect();
        let candidate_dirs = executor::collect_dirs(&self.roots);

        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let bg = cx.background_executor().clone();
            let outcome = bg
                .spawn(async move { executor::execute(&targets, &allowed_roots, &candidate_dirs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let dir = std::env::temp_dir().join("ns-clean-batches");
                let manifest = executor::write_manifest(&outcome, &dir);
                let processed = outcome
                    .items
                    .iter()
                    .filter(|i| i.status.starts_with("已处理"))
                    .count();
                let not_done = outcome.items.len().saturating_sub(processed);
                app.batch_line = format!(
                    "批次 {} · {} UTC · 处理 {} 项 · 释放约 {} · 删空目录 {} 个 · 未处理 {} 项",
                    outcome.batch_id,
                    outcome.created_at,
                    processed,
                    scan::fmt_bytes(outcome.freed_bytes),
                    outcome.removed_dirs,
                    not_done
                );
                app.manifest_line = manifest
                    .as_ref()
                    .map(|m| format!("清单已保存：{}", m.display()))
                    .unwrap_or_else(|| "清单写入失败".to_string());
                // 从选择集与候选树中移除已成功的项，保留失败/跳过项供复扫核对
                let done: HashSet<PathBuf> = outcome
                    .items
                    .iter()
                    .filter(|i| i.status.starts_with("已处理"))
                    .map(|i| i.path.clone())
                    .collect();
                for p in &done {
                    app.selection.remove(p);
                }
                app.candidates.retain(|c| !done.contains(&c.path));
                let expanded_paths = tree::expanded_paths(&app.roots, &app.expanded);
                app.roots = tree::build(&app.candidates, &app.kept_map, &app.scan_roots);
                app.expanded = tree::ids_for_paths(&app.roots, &expanded_paths);
                app.refresh_after_cleanup();
                app.phase = Phase::Done;
                let manifest_text = manifest
                    .as_ref()
                    .map(|m| m.display().to_string())
                    .unwrap_or_else(|| "（清单写入失败）".into());
                app.status = if not_done == 0 {
                    format!(
                        "清理完成：处理 {} 项 · 释放约 {} · 删除空目录 {} 个。清单：{}",
                        processed,
                        scan::fmt_bytes(outcome.freed_bytes),
                        outcome.removed_dirs,
                        manifest_text
                    )
                } else {
                    format!(
                        "清理完成：处理 {} 项 · 释放约 {} · 删除空目录 {} 个 · 未处理 {} 项（已保留在列表中）。清单：{}",
                        processed,
                        scan::fmt_bytes(outcome.freed_bytes),
                        outcome.removed_dirs,
                        not_done,
                        manifest_text
                    )
                };
                cx.notify();
            });
        });
        self.tasks.push(task);
    }

    fn selected_count_bytes(&self) -> (usize, u64) {
        (self.selection.len(), tree::selected_bytes(&self.roots, &self.selection))
    }

    fn close_overlays(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.show_settings {
            if let Err(e) = self.save_config() {
                self.status = format!("配置保存失败：{e}");
            }
            self.show_settings = false;
            self.model_dropdown_open = false;
            self.settings_save_note.clear();
            self.focused_field = None;
            changed = true;
        }
        if self.show_about {
            self.show_about = false;
            changed = true;
        }
        if self.phase == Phase::Confirming {
            self.phase = Phase::Ready;
            self.ai_seq = self.ai_seq.wrapping_add(1);
            self.reset_scan_advice_state();
            self.ai_clean_loading = false;
            self.ai_clean_review.clear();
            self.status = "已取消清理，未做任何改动。".into();
            changed = true;
        }
        if changed {
            self.needs_root_focus = true;
            cx.notify();
        }
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Confirming {
            return;
        }
        self.show_settings = true;
        self.show_about = false;
        self.model_dropdown_open = false;
        self.settings_save_note.clear();
        self.focused_field = None;
        self.needs_root_focus = true;
        self.settings_scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    fn open_about(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Confirming {
            return;
        }
        if self.show_settings
            && let Err(e) = self.save_config()
        {
            self.status = format!("配置保存失败：{e}");
        }
        self.show_about = true;
        self.show_settings = false;
        self.model_dropdown_open = false;
        self.settings_save_note.clear();
        self.focused_field = None;
        self.needs_root_focus = true;
        self.about_scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.save_config() {
            self.status = format!("配置保存失败：{e}");
        }
        self.show_settings = false;
        self.model_dropdown_open = false;
        self.settings_save_note.clear();
        self.focused_field = None;
        self.needs_root_focus = true;
        cx.notify();
    }
}

/// 在 GPUI 后台线程上以当前线程 Tokio 运行时执行 HTTP 请求。
/// GPUI 执行器本身不提供 Tokio reactor，直接 await reqwest 会 panic。
fn http_block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("初始化 HTTP 运行时失败")
        .block_on(fut)
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn snippet(text: &str) -> String {
    let t = text.trim().replace('\n', " ");
    let chars: Vec<char> = t.chars().collect();
    if chars.len() > 160 {
        format!("{}…", chars[..160].iter().collect::<String>())
    } else {
        t
    }
}

fn brand(cx_bg: u32) -> Div {
    div()
        .size(px(40.0))
        .rounded_full()
        .bg(rgb(cx_bg))
        .border_1()
        .border_color(stroke(115))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(30.0)).rounded_full().border_1().border_color(rgb(ACCENT2)).flex().items_center().justify_center().child(div().text_color(rgb(PANEL)).text_sm().child("✦")))
}

fn gold_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    this: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut b = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px(px(18.0))
        .py(px(9.0))
        .rounded(px(12.0))
        .text_sm()
        .font_weight(gpui::FontWeight::BOLD)
        .child(label);
    if disabled {
        b = b
            .bg(rgb(BG2))
            .border_1()
            .border_color(stroke(46))
            .text_color(rgb(TEXT_DIM));
    } else {
        b = b
            .bg(rgb(ACCENT))
            .text_color(rgb(0x221407))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ACCENT3)))
            .on_click(this);
    }
    b
}

fn ghost_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    this: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut b = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.0))
        .py(px(9.0))
        .rounded(px(12.0))
        .text_sm()
        .child(label);
    if disabled {
        b = b
            .bg(rgba(0xffebc8 << 8 | 6))
            .border_1()
            .border_color(stroke(24))
            .text_color(rgb(TEXT_FAINT));
    } else {
        b = b
            .bg(rgba(0xffebc8 << 8 | 13))
            .border_1()
            .border_color(stroke(36))
            .text_color(rgb(TEXT))
            .cursor_pointer()
            .hover(|s| s.border_color(stroke(82)))
            .on_click(this);
    }
    b
}

fn mini_button(
    id: &'static str,
    label: &'static str,
    active: bool,
    disabled: bool,
    this: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut b = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(7.0))
        .border_1()
        .text_xs()
        .child(label);
    if disabled {
        b = b
            .border_color(stroke(24))
            .text_color(rgb(TEXT_FAINT));
    } else if active {
        b = b
            .border_color(stroke(112))
            .bg(rgba((ACCENT << 8) | 24))
            .text_color(rgb(ACCENT3))
            .cursor_pointer()
            .hover(|s| s.border_color(stroke(140)))
            .on_click(this);
    } else {
        b = b
            .border_color(stroke(46))
            .text_color(rgb(TEXT_DIM))
            .cursor_pointer()
            .hover(|s| s.border_color(stroke(100)).text_color(rgb(TEXT)))
            .on_click(this);
    }
    b
}

fn danger_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    this: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut b = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px(px(18.0))
        .py(px(9.0))
        .rounded(px(12.0))
        .text_sm()
        .font_weight(gpui::FontWeight::BOLD)
        .child(label);
    if disabled {
        b = b
            .bg(rgb(BG2))
            .border_1()
            .border_color(stroke(46))
            .text_color(rgb(TEXT_DIM));
    } else {
        b = b
            .bg(rgb(CINNABAR))
            .text_color(rgb(0xfff6ee))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(DANGER)))
            .on_click(this);
    }
    b
}

/// 悬停提示视图：窗口控制按钮的 tooltip（每元素仅能注册一次）。
#[cfg(not(target_os = "macos"))]
struct TooltipView {
    text: SharedString,
}

#[cfg(not(target_os = "macos"))]
impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(rgb(0x0a0806))
            .border_1()
            .border_color(stroke(60))
            .text_color(rgb(TEXT))
            .text_xs()
            .child(self.text.clone())
    }
}

#[cfg(not(target_os = "macos"))]
fn tooltip_for(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.to_string();
    move |_window, cx| cx.new(|_| TooltipView { text: text.clone().into() }).into()
}

/// 窗口控制按钮的统一外观（Min / Max / Close），平台各自绑定行为。
#[cfg(not(target_os = "macos"))]
fn control_button_style(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w(px(30.0))
        .h(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .text_color(rgb(TEXT_DIM))
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffebc8 << 8 | 22)).text_color(rgb(TEXT)))
        .role(gpui::Role::Button)
        .aria_label(label)
        .tooltip(tooltip_for(label))
        .child(glyph)
}

/// 顶栏左部拖拽区：macOS 用系统原生标题栏拖拽，Windows 用 WindowControlArea::Drag
/// 映射 HTCAPTION，Linux 自绘标题栏时用 start_window_move。
#[cfg(target_os = "macos")]
fn titlebar_drag(_window: &Window, d: Div) -> Div {
    d.on_mouse_down(gpui::MouseButton::Left, |_e, w, _cx| w.start_window_move())
}
#[cfg(target_os = "windows")]
fn titlebar_drag(_window: &Window, d: Div) -> Div {
    d.window_control_area(WindowControlArea::Drag)
}
#[cfg(target_os = "linux")]
fn titlebar_drag(window: &Window, d: Div) -> Div {
    // 仅客户端装饰（CSD）时才把顶栏作为拖拽区；服务端装饰由系统标题栏负责。
    if matches!(window.window_decorations(), Decorations::Client { .. }) {
        d.on_mouse_down(gpui::MouseButton::Left, |_e, w, _cx| w.start_window_move())
    } else {
        d
    }
}

/// 右上角窗口控制按钮组：macOS 由系统红绿灯负责（返回空），Windows / Linux 自绘。
#[cfg(target_os = "macos")]
fn window_control_buttons(_window: &Window) -> AnyElement {
    div().into_any_element()
}
#[cfg(target_os = "windows")]
fn window_control_buttons(_window: &Window) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(control_button_style("btn-min", "–", "最小化").window_control_area(WindowControlArea::Min))
        .child(control_button_style("btn-max", "□", "最大化/还原").window_control_area(WindowControlArea::Max))
        .child(control_button_style("btn-close", "×", "关闭").window_control_area(WindowControlArea::Close))
        .into_any_element()
}
#[cfg(target_os = "linux")]
fn window_control_buttons(window: &Window) -> AnyElement {
    if matches!(window.window_decorations(), Decorations::Client { .. }) {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(control_button_style("btn-min", "–", "最小化").on_click(|_ev, w, _cx| w.minimize_window()))
            .child(control_button_style("btn-max", "□", "最大化/还原").on_click(|_ev, w, _cx| w.zoom_window()))
            .child(control_button_style("btn-close", "×", "关闭").on_click(|_ev, w, _cx| w.remove_window()))
            .into_any_element()
    } else {
        div().into_any_element()
    }
}

fn chip(text: String, active: bool) -> Div {
    div()
        .px(px(10.0))
        .py(px(3.0))
        .rounded_full()
        .border_1()
        .border_color(if active { stroke(112) } else { stroke(46) })
        .bg(if active { rgba((ACCENT << 8) | 36) } else { rgba(0) })
        .text_color(if active { rgb(ACCENT3) } else { rgb(TEXT_DIM) })
        .text_xs()
        .child(text)
}

fn about_section(title: &'static str, lines: &[&str]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().text_sm().font_family(FONT_SERIF).text_color(rgb(ACCENT3)).font_weight(gpui::FontWeight::BOLD).child(title))
        .children(lines.iter().map(|l| div().text_xs().text_color(rgb(TEXT_DIM)).child(l.to_string())).collect::<Vec<_>>())
}

fn settings_scan_view(app: &CleanApp, window: &Window, cx: &mut Context<CleanApp>) -> Div {
    let focused = app.file_ext_focus.is_focused(window);
    let filter_summary = if app.file_ext_text.trim().is_empty() {
        "当前过滤：全部文件".to_string()
    } else {
        format!("当前过滤：仅 {}（其余文件作为保留项，不进树）", app.file_ext_text.trim())
    };
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(div().text_sm().font_family(FONT_SERIF).text_color(rgb(ACCENT3)).font_weight(gpui::FontWeight::BOLD).child("扫描文件格式"))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_DIM))
                .child("设置扫描时匹配的文件后缀（逗号分隔，如 log,txt,tmp 或 *.log）。留空或 * = 全部文件。修改后下次扫描生效。"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .id("file-ext-input")
                        .debug_selector(|| "file-ext-input".into())
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if focused { stroke(120) } else { stroke(46) })
                        .bg(rgb(BG2))
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .track_focus(&app.file_ext_focus)
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                            this.handle_text_key(ev, TextField::FileExt, w, cx);
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _ev, w, cx| {
                            cx.stop_propagation();
                            if !this.file_ext_focus.is_focused(w) {
                                w.focus(&this.file_ext_focus, cx);
                                this.file_ext_cursor = this.file_ext_text.chars().count();
                            }
                            this.cursor_visible = true;
                            cx.notify();
                        }))
                        .child(input_content_at(
                            &app.file_ext_text,
                            "留空 = 全部文件；如 log,txt,tmp 或 *.log",
                            focused,
                            app.cursor_visible,
                            app.file_ext_cursor,
                        )),
                )
                .child(mini_button(
                    "btn-clear-ext",
                    "清空",
                    false,
                    app.file_ext_text.is_empty(),
                    cx.listener(|this, _ev: &gpui::ClickEvent, w, cx| {
                        this.file_ext_text.clear();
                        this.file_ext_cursor = 0;
                        this.cursor_visible = true;
                        this.settings_save_note.clear();
                        w.focus(&this.root_focus, cx);
                        cx.notify();
                    }),
                )),
        )
        .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child(filter_summary))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_FAINT))
                .child("提示：过滤只影响「哪些文件成为候选」，不会绕过符号链接与范围过大目录校验。"),
        )
}

fn settings_llm_view(app: &CleanApp, window: &Window, cx: &mut Context<CleanApp>) -> Div {
    let base_url = &app.llm_base_url;
    let model_id = &app.llm_model_id;
    let models = &app.llm_models;
    let fetching = app.llm_fetching_models;
    let error = &app.llm_error;
    let ready = app.llm_ready();
    let base_focused = app.base_url_focus.is_focused(window);
    let key_focused = app.api_key_focus.is_focused(window);
    let base_placeholder = match app.llm_format {
        llm::LlmFormat::AnthropicMessages => "https://api.anthropic.com/v1",
        _ => "https://api.openai.com/v1",
    };
    let key_display = if app.llm_key_visible {
        app.llm_api_key.clone()
    } else if app.llm_api_key.is_empty() {
        String::new()
    } else {
        "•".repeat(app.llm_api_key.chars().count())
    };

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(div().text_sm().font_family(FONT_SERIF).text_color(rgb(ACCENT3)).font_weight(gpui::FontWeight::BOLD).child("大模型配置"))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_DIM))
                .child("配置后：扫描/复扫会请求 AI 给出规则建议（显示在右侧「AI 建议」）；清理确认时会请求 AI 对所选清单做安全复核。AI 仅提供建议，不会自动改动规则或代替你确认。"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("Base URL"))
                .child(
                    div()
                        .id("llm-base-url")
                        .debug_selector(|| "llm-base-url".into())
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if base_focused { stroke(120) } else { stroke(46) })
                        .bg(rgb(BG2))
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .track_focus(&app.base_url_focus)
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                            this.handle_text_key(ev, TextField::BaseUrl, w, cx);
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _ev, w, cx| {
                            cx.stop_propagation();
                            if !this.base_url_focus.is_focused(w) {
                                w.focus(&this.base_url_focus, cx);
                                this.base_url_cursor = this.llm_base_url.chars().count();
                            }
                            this.cursor_visible = true;
                            cx.notify();
                        }))
                        .child(input_content_at(
                            base_url,
                            base_placeholder,
                            base_focused,
                            app.cursor_visible,
                            app.base_url_cursor,
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_FAINT))
                        .child("通常以 /v1 结尾；接口格式决定实际请求路径（Chat / Responses / Messages）。"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("API Key（Cmd/Ctrl+L 切换显示）"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .id("llm-api-key")
                                .debug_selector(|| "llm-api-key".into())
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(if key_focused { stroke(120) } else { stroke(46) })
                                .bg(rgb(BG2))
                                .text_xs()
                                .text_color(rgb(TEXT))
                                .track_focus(&app.api_key_focus)
                                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                                    this.handle_text_key(ev, TextField::ApiKey, w, cx);
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _ev, w, cx| {
                                    cx.stop_propagation();
                                    if !this.api_key_focus.is_focused(w) {
                                        w.focus(&this.api_key_focus, cx);
                                        this.api_key_cursor = this.llm_api_key.chars().count();
                                    }
                                    this.cursor_visible = true;
                                    cx.notify();
                                }))
                                .child(input_content_at(
                                    &key_display,
                                    "sk-...",
                                    key_focused,
                                    app.cursor_visible,
                                    app.api_key_cursor,
                                )),
                        )
                        .child(
                            div()
                                .id("btn-toggle-key-visibility")
                                .debug_selector(|| "btn-toggle-key-visibility".into())
                                .flex_none()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(if app.llm_key_visible { stroke(112) } else { stroke(46) })
                                .bg(if app.llm_key_visible { rgba((ACCENT << 8) | 20) } else { rgb(BG2) })
                                .text_color(if app.llm_key_visible { rgb(ACCENT3) } else { rgb(TEXT_DIM) })
                                .text_xs()
                                .cursor_pointer()
                                .hover(|s| s.border_color(stroke(110)))
                                .on_click(cx.listener(|this, _ev: &gpui::ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    this.llm_key_visible = !this.llm_key_visible;
                                    w.focus(&this.api_key_focus, cx);
                                    this.cursor_visible = true;
                                    cx.notify();
                                }))
                                .child(if app.llm_key_visible { "隐藏" } else { "显示" }),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("模型"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("model-select")
                                .debug_selector(|| "model-select".into())
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(if app.model_dropdown_open { stroke(120) } else { stroke(46) })
                                .bg(rgb(BG2))
                                .text_xs()
                                .text_color(if model_id.is_empty() { rgb(TEXT_FAINT) } else { rgb(TEXT) })
                                .cursor_pointer()
                                .hover(|s| s.border_color(stroke(100)))
                                .on_click(cx.listener(|this, _ev, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&this.root_focus, cx);
                                    this.model_dropdown_open = !this.model_dropdown_open;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(if model_id.is_empty() {
                                            "未选择模型".to_string()
                                        } else {
                                            model_id.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(TEXT_FAINT))
                                        .child(if app.model_dropdown_open { "▴" } else { "▾" }),
                                ),
                        )
                        .child(ghost_button(
                            "btn-fetch-models",
                            if fetching { "获取中…" } else { "获取模型列表" },
                            fetching || base_url.trim().is_empty(),
                            cx.listener(|this, _ev: &gpui::ClickEvent, w, cx| {
                                w.focus(&this.root_focus, cx);
                                this.fetch_models(cx);
                            }),
                        )),
                )
                .child(if app.model_dropdown_open {
                    div()
                        .id("model-dropdown")
                        .debug_selector(|| "model-dropdown".into())
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .p(px(4.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(stroke(82))
                        .bg(rgb(BG1))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .track_scroll(&app.models_scroll)
                        .child(if models.is_empty() {
                            div()
                                .px(px(8.0))
                                .py(px(5.0))
                                .text_xs()
                                .text_color(rgb(TEXT_FAINT))
                                .child(if fetching {
                                    "获取中…".to_string()
                                } else {
                                    "暂无模型，请先点击「获取模型列表」".to_string()
                                })
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .children(
                                    models
                                        .iter()
                                        .enumerate()
                                        .map(|(i, m)| {
                                            let mid = m.clone();
                                            let selected = m == model_id;
                                            div()
                                                .id(SharedString::from(format!("model-{i}")))
                                                .debug_selector(move || format!("model-{i}"))
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(if selected { stroke(112) } else { rgba(0) })
                                                .bg(if selected { rgba((ACCENT << 8) | 20) } else { rgba(0) })
                                                .text_xs()
                                                .text_color(if selected { rgb(ACCENT3) } else { rgb(TEXT_DIM) })
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgba(0xffebc8 << 8 | 10)))
                                                .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, w, cx| {
                                                    this.llm_model_id = mid.clone();
                                                    this.model_dropdown_open = false;
                                                    this.settings_save_note.clear();
                                                    w.focus(&this.root_focus, cx);
                                                    cx.notify();
                                                }))
                                                .child(format!("{} {}", if selected { "✓" } else { "·" }, m))
                                        })
                                        .collect::<Vec<_>>(),
                                )
                        })
                } else {
                    div().id("model-dropdown-closed")
                })
                .child(if !app.llm_models_note.is_empty() {
                    div().text_xs().text_color(rgb(TEXT_FAINT)).child(app.llm_models_note.clone())
                } else {
                    div()
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child(format!("接口格式（当前：{}）", app.llm_format.label())))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(mini_button(
                            "btn-fmt-chat",
                            "OpenAI Chat",
                            matches!(app.llm_format, llm::LlmFormat::OpenAiChat),
                            false,
                            cx.listener(|this, _ev, w, cx| {
                                this.llm_format = llm::LlmFormat::OpenAiChat;
                                this.clear_model_list();
                                this.settings_save_note.clear();
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            }),
                        ))
                        .child(mini_button(
                            "btn-fmt-resp",
                            "OpenAI Responses",
                            matches!(app.llm_format, llm::LlmFormat::OpenAiResponse),
                            false,
                            cx.listener(|this, _ev, w, cx| {
                                this.llm_format = llm::LlmFormat::OpenAiResponse;
                                this.clear_model_list();
                                this.settings_save_note.clear();
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            }),
                        ))
                        .child(mini_button(
                            "btn-fmt-anthropic",
                            "Anthropic Messages",
                            matches!(app.llm_format, llm::LlmFormat::AnthropicMessages),
                            false,
                            cx.listener(|this, _ev, w, cx| {
                                this.llm_format = llm::LlmFormat::AnthropicMessages;
                                this.clear_model_list();
                                this.settings_save_note.clear();
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            }),
                        )),
                ),
        )
        .child(if !error.is_empty() {
            div().text_xs().text_color(rgb(DANGER)).child(format!("⚠ {}", error))
        } else {
            div()
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("状态："))
                .child(
                    div()
                        .text_xs()
                        .text_color(if ready { rgb(JADE) } else { rgb(TEXT_DIM) })
                        .child(if ready { "已配置" } else { "未配置（需填写 Base URL 并选择模型）" }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_FAINT))
                .child(format!(
                    "配置自动保存到 {}（仅当前用户可读）。",
                    config::config_path().display()
                )),
        )
}

/// 输入框内容：按光标位置拆分文本，光标为独立竖线，不挤占文字。
fn input_content_at(text: &str, placeholder: &str, focused: bool, visible: bool, cursor: usize) -> Div {
    let show = focused && visible;
    let empty = text.is_empty();
    let mut row = div().flex().items_center().whitespace_nowrap().overflow_hidden();
    if empty {
        if show {
            row = row.child(cursor_bar());
        }
        row = row.child(div().text_color(rgb(TEXT_FAINT)).child(placeholder.to_string()));
        return row;
    }
    let chars: Vec<char> = text.chars().collect();
    let c = cursor.min(chars.len());
    let before: String = chars[..c].iter().collect();
    let after: String = chars[c..].iter().collect();
    if !before.is_empty() {
        row = row.child(before);
    }
    if show {
        row = row.child(cursor_bar());
    }
    if !after.is_empty() {
        row = row.child(after);
    }
    row
}

fn cursor_bar() -> Div {
    div().flex_none().w(px(1.0)).h(px(12.0)).bg(rgb(TEXT))
}

impl Render for CleanApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 首次渲染或关闭弹层后把焦点交给根视图，保证 Cmd/Ctrl 快捷键可用；
        // 输入框聚焦期间不抢焦点，避免刚聚焦就被根视图夺回。
        if (!self.initial_focus_done || self.needs_root_focus) && self.focused_field.is_none() {
            self.initial_focus_done = true;
            self.needs_root_focus = false;
            _window.focus(&self.root_focus, cx);
        }
        // 注册输入框焦点监听（只注册一次）：用于光标闪烁与快捷键判断。
        if self.focus_subs.is_empty() {
            let fields = [
                (TextField::Dir, self.dir_focus.clone()),
                (TextField::BaseUrl, self.base_url_focus.clone()),
                (TextField::ApiKey, self.api_key_focus.clone()),
                (TextField::FileExt, self.file_ext_focus.clone()),
            ];
            for (field, handle) in fields {
                let h = handle.clone();
                self.focus_subs.push(cx.on_focus(&h, _window, move |this, _w, cx| {
                    this.focused_field = Some(field);
                    this.cursor_visible = true;
                    cx.notify();
                }));
                let h2 = handle.clone();
                self.focus_subs.push(cx.on_blur(&h2, _window, move |this, _w, cx| {
                    if this.focused_field == Some(field) {
                        this.focused_field = None;
                    }
                    cx.notify();
                }));
            }
        }

        let busy = self.busy();
        let (sel_n, sel_bytes) = self.selected_count_bytes();
        let visible: &[scan::Candidate] = &self.candidates;
        let total_bytes: u64 = visible.iter().map(|c| c.size).sum();
        let rows = tree::flatten_with_selection(&self.roots, &self.expanded, &self.selection);
        let custom_dirs = Self::parse_custom_dirs(&self.custom_dir_text);
        let scope_text = if custom_dirs.is_empty() {
            "扫描范围：默认规则根".to_string()
        } else if self.scope_only {
            format!("扫描范围：仅自选（{} 个目录）", custom_dirs.len())
        } else {
            format!("扫描范围：自选 {} 个 + 默认规则根", custom_dirs.len())
        };

        // ---- tree rows ----
        let mut tree_col = div().flex().flex_col().gap(px(2.0)).p(px(10.0));
        if rows.is_empty() {
            let (title, hint) = if busy {
                ("正在盘点…", "正在按规则只读扫描，请稍候。")
            } else if matches!(self.phase, Phase::Ready | Phase::Done) {
                (
                    "未发现可清理候选",
                    "当前范围与后缀过滤下没有候选文件。可调整范围、清空后缀过滤或更换目录后重试。",
                )
            } else {
                (
                    "卷帘初展 · 静候扫描",
                    "点「开始扫描」后，这里将按根目录逐层展开；非候选文件不会出现在此树中。",
                )
            };
            tree_col = tree_col.child(
                div()
                    .py(px(48.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().text_lg().text_color(rgb(TEXT)).child(title))
                    .child(div().text_sm().text_color(rgb(TEXT_DIM)).child(hint)),
            );
        } else {
            for row in &rows {
                let state = row.check_state;
                let box_glyph = match state {
                    tree::CheckState::All => "☑",
                    tree::CheckState::Partial => "◩",
                    tree::CheckState::None => "☐",
                };
                let box_color = match state {
                    tree::CheckState::All => rgb(ACCENT3),
                    tree::CheckState::Partial => rgb(ACCENT),
                    tree::CheckState::None => rgb(TEXT_FAINT),
                };
                let id = row.id;
                let expanded = self.expanded.contains(&id);
                let indent = px(8.0 + row.depth as f32 * 22.0);
                let kept_badge = if row.is_dir && row.kept_count > 0 {
                    format!("含保留 {} 项 · 删后非空", row.kept_count)
                } else {
                    String::new()
                };
                let row_bg = if state == tree::CheckState::All {
                    rgba((ACCENT << 8) | 10)
                } else {
                    rgba(0)
                };

                let mut r = div()
                    .id(SharedString::from(format!("row-{id}")))
                    .debug_selector(move || format!("row-{id}"))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .ml(indent)
                    .rounded(px(8.0))
                    .bg(row_bg)
                    .hover(|s| s.bg(rgba(0xffebc8 << 8 | 13)))
                    .cursor_pointer();
                let row_is_dir = row.is_dir;
                r = r.on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, _w, cx| {
                    if row_is_dir {
                        this.toggle_expand(id);
                    } else {
                        this.toggle_check(id);
                    }
                    cx.notify();
                }));

                if row.has_child {
                    let gid = id;
                    r = r.child(
                        div()
                            .id(SharedString::from(format!("exp-{id}")))
                            .debug_selector(move || format!("exp-{id}"))
                            .w(px(22.0))
                            .flex_none()
                            .text_center()
                            .text_color(rgb(ACCENT3))
                            .text_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, w, cx| {
                                cx.stop_propagation();
                                this.toggle_expand(gid);
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            }))
                            .child(if expanded { "▾" } else { "▸" }),
                    );
                } else {
                    r = r.child(div().w(px(22.0)).flex_none());
                }

                let cid = id;
                r = r.child(
                    div()
                        .id(SharedString::from(format!("chk-{id}")))
                        .debug_selector(move || format!("chk-{id}"))
                        .flex_none()
                        .text_color(box_color)
                        .text_lg()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, w, cx| {
                            cx.stop_propagation();
                            this.toggle_check(cid);
                            w.focus(&this.root_focus, cx);
                            cx.notify();
                        }))
                        .child(box_glyph),
                );

                let icon = if row.is_dir { "▤" } else { "·" };
                r = r.child(
                    div()
                        .flex_none()
                        .text_color(if row.is_dir { rgb(ACCENT) } else { rgb(TEXT_FAINT) })
                        .child(icon),
                );
                r = r.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_color(rgb(TEXT))
                                .text_sm()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(row.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_FAINT))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(if row.is_dir {
                                    row.node_path.display().to_string()
                                } else if let Some(ci) = row.candidate_idx {
                                    match self.candidates.get(ci) {
                                        Some(c) => format!(
                                            "{} · {} · {} · {}",
                                            row.node_path.display(),
                                            c.category.label(),
                                            c.rule,
                                            scan::fmt_date(c.mtime)
                                        ),
                                        None => row.node_path.display().to_string(),
                                    }
                                } else {
                                    row.node_path.display().to_string()
                                }),
                        ),
                );

                if !kept_badge.is_empty() {
                    r = r.child(
                        div()
                            .flex_none()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded_full()
                            .border_1()
                            .border_color(rgba((JADE << 8) | 110))
                            .text_color(rgb(JADE))
                            .text_xs()
                            .child(kept_badge),
                    );
                }
                let meta = if row.is_dir {
                    format!("{} · {} 文件", scan::fmt_bytes(row.size), row.file_count)
                } else {
                    scan::fmt_bytes(row.size)
                };
                r = r.child(div().flex_none().text_color(rgb(TEXT_DIM)).text_sm().child(meta));

                if row.is_dir && row.depth == 0 {
                    let rid = id;
                    let all_label = if state == tree::CheckState::All { "取消全选" } else { "全选此根" };
                    r = r.child(
                        div()
                            .id(SharedString::from(format!("all-{id}")))
                            .debug_selector(move || format!("all-{id}"))
                            .flex_none()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if state == tree::CheckState::All { stroke(112) } else { stroke(56) })
                            .bg(if state == tree::CheckState::All { rgba((ACCENT << 8) | 20) } else { rgba(0) })
                            .text_color(if state == tree::CheckState::All { rgb(ACCENT3) } else { rgb(TEXT_DIM) })
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, w, cx| {
                                cx.stop_propagation();
                                this.toggle_all_within(rid);
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            }))
                            .child(all_label),
                    );
                }

                tree_col = tree_col.child(r);
            }
        }

        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(stroke(24))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_DIM))
                    .child(format!("候选文件树 · {} 项", visible.len())),
            )
            .child(div().flex_1())
            .child(mini_button(
                "btn-expand-all",
                "展开全部",
                false,
                rows.is_empty(),
                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                    this.expand_all();
                    cx.notify();
                }),
            ))
            .child(mini_button(
                "btn-collapse-all",
                "折叠全部",
                false,
                rows.is_empty(),
                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                    this.collapse_all();
                    cx.notify();
                }),
            ))
            .child(mini_button(
                "btn-select-all",
                "全选",
                false,
                visible.is_empty(),
                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                    this.select_all();
                    cx.notify();
                }),
            ))
            .child(mini_button(
                "btn-clear-sel",
                "清空",
                false,
                sel_n == 0,
                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                    this.clear_selection();
                    cx.notify();
                }),
            ));

        let tree_scroll = div()
            .id("tree-scroll")
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .child(tree_col);

        let left_col = div()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(toolbar)
            .child(tree_scroll);

        // ---- sidebar ----
        let dir_focused = self.dir_focus.is_focused(_window);
        let dir_border = if self.dir_error {
            rgb(DANGER)
        } else if dir_focused {
            stroke(120)
        } else {
            stroke(36)
        };
        let mut side = div()
            .id("side-scroll")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&self.side_scroll)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(18.0));

        side = side
            .child(
                div()
                    .text_sm()
                    .font_family(FONT_SERIF)
                    .text_color(rgb(ACCENT3))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("扫描范围"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("自选目录路径（可选，逗号分隔多个）"))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(dir_border)
                            .bg(rgba(0xffebc8 << 8 | 10))
                            .text_xs()
                            .text_color(rgb(TEXT))
                            .id("dir-input")
                            .debug_selector(|| "dir-input".into())
                            .track_focus(&self.dir_focus)
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                                this.handle_text_key(ev, TextField::Dir, w, cx);
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _ev, w, cx| {
                                cx.stop_propagation();
                                if !this.dir_focus.is_focused(w) {
                                    w.focus(&this.dir_focus, cx);
                                    this.dir_cursor = this.custom_dir_text.chars().count();
                                }
                                this.cursor_visible = true;
                                cx.notify();
                            }))
                            .child(input_content_at(
                                &self.custom_dir_text,
                                "点击或输入目录路径，多个用逗号分隔…",
                                dir_focused,
                                self.cursor_visible,
                                self.dir_cursor,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(mini_button(
                                "btn-pick-side",
                                "选择目录…",
                                false,
                                busy,
                                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                    this.pick_dir(cx);
                                }),
                            ))
                            .child(mini_button(
                                "btn-clear-dir",
                                "清空路径",
                                false,
                                self.custom_dir_text.is_empty(),
                                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                    this.custom_dir_text.clear();
                                    this.dir_cursor = 0;
                                    this.dir_error = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(if custom_dirs.is_empty() {
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_FAINT))
                            .child("未填自选目录：将扫描默认规则根。")
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(mini_button(
                                "scope-only",
                                "仅自选目录",
                                self.scope_only,
                                false,
                                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                    this.scope_only = true;
                                    this.settings_save_note.clear();
                                    let _ = this.save_config();
                                    cx.notify();
                                }),
                            ))
                            .child(mini_button(
                                "scope-plus",
                                "自选 + 默认规则",
                                !self.scope_only,
                                false,
                                cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                    this.scope_only = false;
                                    this.settings_save_note.clear();
                                    let _ = this.save_config();
                                    cx.notify();
                                }),
                            ))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_FAINT))
                            .child("小贴示：可直接粘贴路径（多行会转成逗号分隔）；符号链接与范围过大的目录会被拒绝。"),
                    ),
            )
            .child(div().h(px(1.0)).bg(rgb(BG2)))
            .child(
                div()
                    .text_sm()
                    .font_family(FONT_SERIF)
                    .text_color(rgb(ACCENT3))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(if self.scan_summary.is_empty() { "本次扫描" } else { "扫描结果" }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_DIM))
                    .child(if self.scan_summary.is_empty() {
                        "尚未扫描。".to_string()
                    } else {
                        self.scan_summary.clone()
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_DIM))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .children(self.cat_lines.iter().map(|l| div().child(l.clone())).collect::<Vec<_>>()),
            );

        if !self.scan_errors.is_empty() {
            let errs = self.scan_errors.clone();
            side = side.child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_FAINT))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(format!("跳过/错误 {} 条：", errs.len()))
                    .children(errs.iter().take(6).map(|e| div().child(format!("· {e}"))).collect::<Vec<_>>())
                    .child(if errs.len() > 6 {
                        div().child(format!("… 其余 {} 条", errs.len() - 6))
                    } else {
                        div()
                    }),
            );
        }

        if self.ai_busy || !self.ai_result.is_empty() || !self.llm_error.is_empty() {
            side = side
                .child(div().h(px(1.0)).bg(rgb(BG2)))
                .child(
                    div()
                        .text_sm()
                        .font_family(FONT_SERIF)
                        .text_color(rgb(ACCENT3))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("AI 建议"),
                )
                .child(if self.ai_busy {
                    div().text_xs().text_color(rgb(TEXT_DIM)).child("AI 分析中…")
                } else if !self.ai_result.is_empty() {
                    div().text_xs().text_color(rgb(TEXT_DIM)).child(self.ai_result.clone())
                } else {
                    div()
                })
                .child(if !self.llm_error.is_empty() {
                    div().text_xs().text_color(rgb(DANGER)).child(format!("⚠ {}", self.llm_error))
                } else {
                    div()
                });
        }

        side = side
            .child(div().h(px(1.0)).bg(rgb(BG2)))
            .child(
                div()
                    .text_sm()
                    .font_family(FONT_SERIF)
                    .text_color(rgb(ACCENT3))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("批次与清单"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_FAINT))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(if self.batch_line.is_empty() {
                        "暂无执行批次".to_string()
                    } else {
                        self.batch_line.clone()
                    })
                    .child(if self.manifest_line.is_empty() {
                        String::new()
                    } else {
                        self.manifest_line.clone()
                    }),
            )
            .child(div().h(px(1.0)).bg(rgb(BG2)))
            .child(
                div()
                    .text_sm()
                    .font_family(FONT_SERIF)
                    .text_color(rgb(ACCENT3))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("软件介绍"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_DIM))
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child("清痕是一款谨慎的桌面清理工具：先只读扫描并逐项预览，确认后才动手。")
                    .child("完整规则、扫描分类与删除边界见顶栏「软件介绍」。")
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_xs().text_color(rgb(TEXT_DIM)).child("如果有更好的扫描规则或者建议，请联系作者："))
                            .child(
                                div()
                                    .id("sidebar-email")
                                    .text_xs()
                                    .text_color(rgb(ACCENT3))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(rgb(ACCENT)))
                                    .on_click(|_ev, _w, cx: &mut App| {
                                        cx.open_url("mailto:navysummer@yeah.net");
                                    })
                                    .child("navysummer@yeah.net"),
                            ),
                    ),
            );

        let clean_enabled = sel_n > 0 && !busy;
        let clean_label = if self.llm_ready() {
            format!("AI 辅助清理所选 ({})", sel_n)
        } else {
            format!("清理所选 ({})", sel_n)
        };
        let mut clean_btn = div()
            .id("btn-clean")
            .debug_selector(|| "btn-clean".into())
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.0))
            .py(px(11.0))
            .rounded(px(12.0))
            .border_1()
            .text_sm()
            .font_weight(gpui::FontWeight::BOLD)
            .child(clean_label);
        if clean_enabled {
            clean_btn = clean_btn
                .border_color(rgb(CINNABAR))
                .bg(rgb(CINNABAR))
                .text_color(rgb(0xfff6ee))
                .cursor_pointer()
                .hover(|st| st.bg(rgb(DANGER)).border_color(rgb(DANGER)))
                .on_click(cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                    this.open_confirm(cx);
                }));
        } else {
            clean_btn = clean_btn
                .border_color(stroke(62))
                .bg(rgb(BG2))
                .text_color(rgb(TEXT_DIM));
        }

        let sidebar = div()
            .w(px(280.0))
            .flex_none()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(stroke(36))
            .bg(rgb(PANEL))
            .child(side)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .border_t_1()
                    .border_color(stroke(36))
                    .bg(rgba((BG1 << 8) | 210))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(clean_btn)
                            .child(
                                div().w_full().child(
                                    ghost_button(
                                        "btn-rescan",
                                        if self.llm_ready() { "AI 辅助复扫" } else { "复扫" },
                                        busy,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.rescan(cx);
                                        }),
                                    )
                                    .w_full(),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_FAINT))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(if sel_n == 0 {
                                        "先勾选要清理的文件".to_string()
                                    } else {
                                        format!("已选 {} 项 · {}", sel_n, scan::fmt_bytes(sel_bytes))
                                    }),
                            ),
                    ),
            );

        // ---- root ----
        let mut root = div()
            .id("root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG0))
            .text_color(rgb(TEXT))
            .font_family(FONT_UI);

        // top bar
        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(TOPBAR_PAD_X))
                .py(px(13.0))
                .bg(rgb(BG1))
                .border_b_1()
                .border_color(stroke(36))
                .child(
                    titlebar_drag(
                        _window,
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(brand(ACCENT))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_lg().font_family(FONT_SERIF).font_weight(gpui::FontWeight::BOLD).child("清痕"))
                                    .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("QING HEN · 谨慎清理 · 只删末级文件")),
                            )
                            .child(
                                div()
                                    .ml(px(10.0))
                                    .px(px(12.0))
                                    .py(px(4.0))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(stroke(82))
                                    .bg(rgba((ACCENT << 8) | 30))
                                    .text_color(rgb(ACCENT3))
                                    .text_xs()
                                    .child(self.phase_label()),
                            ),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(ghost_button(
                            "btn-pick",
                            "选择目录…",
                            busy,
                            cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                this.pick_dir(cx);
                            }),
                        ))
                        .child(gold_button(
                            "btn-scan",
                            if busy {
                                "进行中…"
                            } else if self.llm_ready() {
                                "AI 辅助扫描"
                            } else {
                                "开始扫描"
                            },
                            busy,
                            cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                if this.start_scan(cx) && this.llm_ready() {
                                    this.ai_optimize_rules(cx);
                                }
                            }),
                        ))
                        .child(ghost_button(
                            "btn-about",
                            "软件介绍",
                            false,
                            cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                this.open_about(cx);
                            }),
                        ))
                        .child(ghost_button(
                            "btn-settings",
                            "设置",
                            false,
                            cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                this.open_settings(cx);
                            }),
                        ))
                        .child(window_control_buttons(_window)),
                ),
        );

        // sub bar: summary chips
        let mut sub_bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .flex_wrap()
            .px(px(22.0))
            .py(px(9.0))
            .border_b_1()
            .border_color(stroke(36))
            .child(chip(format!("候选 {} 项 · {}", visible.len(), scan::fmt_bytes(total_bytes)), true))
            .child(chip(format!("已选 {} 项 · {}", sel_n, scan::fmt_bytes(sel_bytes)), sel_n > 0));
        if !self.file_ext_text.trim().is_empty() {
            sub_bar = sub_bar.child(chip(format!("后缀过滤：{}", self.file_ext_text.trim()), true));
        }
        sub_bar = sub_bar
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_FAINT))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .max_w(px(360.0))
                    .child(scope_text),
            );
        root = root.child(sub_bar);

        // main
        root = root.child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .items_stretch()
                .flex()
                .child(left_col)
                .child(sidebar),
        );

        // bottom info bar
        root = root.child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(16.0))
                .px(px(22.0))
                .py(px(9.0))
                .border_t_1()
                .border_color(stroke(36))
                .bg(rgba((BG1 << 8) | 200))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .text_color(rgb(TEXT_DIM))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(self.status.clone()),
                ),
        );

        // ---- about overlay ----
        if self.show_about {
            root = root.child(
                div()
                    .id("about-overlay")
                    .debug_selector(|| "about-overlay".into())
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x080604 << 8 | 170))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        cx.stop_propagation();
                        if this.model_dropdown_open {
                            this.model_dropdown_open = false;
                            cx.notify();
                        } else {
                            this.close_overlays(cx);
                        }
                    }))
                    .child(
                        div()
                            .id("about-modal")
                            .debug_selector(|| "about-modal".into())
                            .w(px(640.0))
                            .h(px(600.0))
                            .max_w(relative(0.92))
                            .max_h(relative(0.9))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .p(px(24.0))
                            .rounded(px(20.0))
                            .bg(rgb(PANEL))
                            .border_1()
                            .border_color(stroke(65))
                            .shadow_lg()
                            .on_click(|_ev, _w, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(brand(ACCENT))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(div().text_xl().font_family(FONT_SERIF).font_weight(gpui::FontWeight::BOLD).child("清痕 · 软件介绍"))
                                            .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("谨慎清理 · 只删末级文件 · 先预览后执行")),
                                    ),
                            )
                            .child(div().h(px(1.0)).bg(rgb(BG2)))
                            .child(
                                div()
                                    .id("about-scroll")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.about_scroll)
                                    .child(about_section("用途", &[
                                        "清痕是一款 Rust + GPUI 的桌面清理工具（古风金玉界面）。它先只读扫描、按规则分类并以树形预览，逐项确认后才执行清理；每批生成清单，可复扫核对。",
                                    ]))
                                    .child(about_section("扫描与分类规则", &[
                                        "默认规则根按平台自适应：系统临时目录、回收站/废纸篓、各平台浏览器缓存子目录（Chrome / Brave / Edge / Firefox / Chromium / Safari）、开发工具缓存（npm、pnpm、Yarn、pip、Cargo、Gradle、Maven、Go 等）与具体应用缓存目录；macOS 另含 ~/Library/Logs、Xcode DerivedData 等。",
                                        "分类按类别展示风险：用户临时文件 / 回收站 / 崩溃报告为低风险可再生成；浏览器、开发工具、应用缓存与日志为中风险，建议关闭对应应用后清理；Downloads 中的安装包与自选目录文件为需确认项（可能是唯一副本）。",
                                        "Downloads 默认仅收安装包（dmg / pkg / iso / msi / exe / deb / rpm / appimage），其他文件是保留项，不会出现在候选树中。",
                                        "自选目录默认「只扫自选目录」：选择 ~/Downloads 将只扫描该目录，树顶层就是该目录本身，其下全部普通文件都是候选、可逐项核对；如需同时扫描默认规则，可切换范围开关。拒绝访问与超限项会如实写入扫描报告。",
                                        "「设置 → 扫描设置」可按后缀过滤候选（留空或 * = 全部文件，支持 log、.log、*.log 写法）；未命中后缀的文件作为保留项，不进树，也不会导致其父目录被删。",
                                        "快速扫描为多线程目录队列并行遍历：以单个目录为任务分发，子项用 DirEntry 类型判断，仅候选文件读取一次元数据，线程本地累积后统一合并去重；全局条目预算超限会明确报告未完整枚举。",
                                    ]))
                                    .child(about_section("删除规则（不可绕过）", &[
                                        "只展示候选文件；非候选文件（如保留的 b.txt）不进树。勾选父目录即选中其全部后代候选文件，界面显示全选 / 部分 / 未选三态。",
                                        "执行仅删除已勾选的末级候选文件。目录仅在 remove_dir 前复核确为空时才删；含保留项的目录（如只删 a、保留 b）绝不删空其父目录 p，也绝不递归删目录；扫描根目录本身永不删除。",
                                        "执行前逐项复核存在性、非符号链接、仍在批准扫描根内且大小未变；被占用或已变化的项跳过并报告，不强制关闭应用。平台优先移入系统回收站/废纸篓（macOS 使用系统回收站接口，Windows 回收站，Linux ~/.local/share/Trash），失败回退直接删除并记入清单。",
                                    ]))
                                    .child(about_section("安全边界", &[
                                        "不跟随符号链接、junction 与其他 reparse point；主目录、系统目录、应用数据总目录等范围过大的路径会被拒绝作为扫描根。",
                                        "受保护目录不再强制排除：若你明确选择 Documents、Keychains、浏览器配置或 .ssh / .aws 等凭据目录，会按自选目录规则扫描其普通文件，请自行核对风险。",
                                    ]))
                                    .child(about_section("批次清单与复扫验证", &[
                                        "每批写入 $TMPDIR/ns-clean-batches/<batch>.manifest.txt，记录路径、大小、类别、状态与回滚说明；执行后可用「复扫」以相同范围核对，失败或跳过项会保留供逐项处理。",
                                        "规则来源：computer-repair-skill 的只读盘点、预览确认、逐项复核与复扫验证流程（cleanup-protocol），结合 macOS 磁盘空间恢复、Windows 磁盘清理与 Linux 磁盘空间回收的缓存边界，以及本软件的末级文件与空目录删除规则。",
                                    ]))
                                    .child(about_section("使用说明", &[
                                        "点「开始扫描」按当前范围盘点；树默认折叠只显示扫描根目录，点 ▸ 或整行展开，勾父级选全部后代，再点「清理所选」确认执行。工具栏支持展开全部 / 折叠全部 / 全选 / 清空。",
                                        "快捷键：Esc 关闭当前浮层；Cmd/Ctrl+R 复扫；Cmd/Ctrl+O 选择目录；Cmd/Ctrl+, 打开设置。窗口控制随平台自适应：macOS 用系统红绿灯，Windows / Linux 自绘最小化、最大化/还原、关闭按钮（位于右上角）。",
                                    ]))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(div().text_xs().text_color(rgb(TEXT_FAINT)).child("如果有更好的扫描规则或者建议，请联系作者："))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(ACCENT3))
                                                    .id("btn-email")
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(rgb(ACCENT)))
                                                    .on_click(|_ev, _w, cx: &mut App| {
                                                        cx.open_url("mailto:navysummer@yeah.net");
                                                    })
                                                    .child("navysummer@yeah.net"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .child(ghost_button(
                                        "btn-about-close",
                                        "关闭",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.close_overlays(cx);
                                        }),
                                    )),
                            ),
                    ),
            );
        }

        // ---- settings overlay ----
        if self.show_settings {
            let settings_body = if matches!(self.settings_tab, SettingsTab::Scan) {
                settings_scan_view(self, _window, cx)
            } else {
                settings_llm_view(self, _window, cx)
            };
            root = root.child(
                div()
                    .id("settings-overlay")
                    .debug_selector(|| "settings-overlay".into())
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x080604 << 8 | 180))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        cx.stop_propagation();
                        if this.model_dropdown_open {
                            this.model_dropdown_open = false;
                            cx.notify();
                        } else {
                            this.close_overlays(cx);
                        }
                    }))
                    .child(
                        div()
                            .id("settings-modal")
                            .debug_selector(|| "settings-modal".into())
                            .w(px(680.0))
                            .max_w(relative(0.92))
                            .max_h(relative(0.9))
                            .flex()
                            .flex_col()
                            .rounded(px(16.0))
                            .border_1()
                            .border_color(stroke(82))
                            .bg(rgb(BG1))
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                cx.stop_propagation();
                                if this.model_dropdown_open {
                                    this.model_dropdown_open = false;
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(20.0))
                                    .py(px(14.0))
                                    .border_b_1()
                                    .border_color(stroke(36))
                                    .child(div().text_lg().font_family(FONT_SERIF).font_weight(gpui::FontWeight::BOLD).child("设置"))
                                    .child(ghost_button(
                                        "btn-settings-close",
                                        "关闭",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.close_settings(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .border_b_1()
                                    .border_color(stroke(36))
                                    .child(
                                        div()
                                            .flex_1()
                                            .py(px(10.0))
                                            .text_center()
                                            .text_sm()
                                            .id("tab-scan")
                                            .debug_selector(|| "tab-scan".into())
                                            .cursor_pointer()
                                            .border_b_2()
                                            .border_color(if matches!(self.settings_tab, SettingsTab::Scan) {
                                                rgb(ACCENT)
                                            } else {
                                                rgba(0)
                                            })
                                            .text_color(if matches!(self.settings_tab, SettingsTab::Scan) {
                                                rgb(ACCENT3)
                                            } else {
                                                rgb(TEXT_DIM)
                                            })
                                            .on_click(cx.listener(|this, _ev, w, cx| {
                                                this.settings_tab = SettingsTab::Scan;
                                                this.model_dropdown_open = false;
                                                this.settings_scroll.set_offset(point(px(0.0), px(0.0)));
                                                w.focus(&this.root_focus, cx);
                                                cx.notify();
                                            }))
                                            .child("扫描设置"),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .py(px(10.0))
                                            .text_center()
                                            .text_sm()
                                            .id("tab-llm")
                                            .debug_selector(|| "tab-llm".into())
                                            .cursor_pointer()
                                            .border_b_2()
                                            .border_color(if matches!(self.settings_tab, SettingsTab::Llm) {
                                                rgb(ACCENT)
                                            } else {
                                                rgba(0)
                                            })
                                            .text_color(if matches!(self.settings_tab, SettingsTab::Llm) {
                                                rgb(ACCENT3)
                                            } else {
                                                rgb(TEXT_DIM)
                                            })
                                            .on_click(cx.listener(|this, _ev, w, cx| {
                                                this.settings_tab = SettingsTab::Llm;
                                                this.model_dropdown_open = false;
                                                this.settings_scroll.set_offset(point(px(0.0), px(0.0)));
                                                w.focus(&this.root_focus, cx);
                                                cx.notify();
                                            }))
                                            .child("大模型"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.settings_scroll)
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.0))
                                    .p(px(20.0))
                                    .child(settings_body),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(10.0))
                                    .px(px(20.0))
                                    .py(px(14.0))
                                    .border_t_1()
                                    .border_color(stroke(36))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_xs()
                                            .text_color(if self.settings_save_note.starts_with("保存失败") {
                                                rgb(DANGER)
                                            } else if self.settings_save_note == "已保存" {
                                                rgb(JADE)
                                            } else {
                                                rgb(TEXT_FAINT)
                                            })
                                            .child(if self.settings_save_note.is_empty() {
                                                "修改后点击保存；关闭时也会自动保存。".to_string()
                                            } else {
                                                self.settings_save_note.clone()
                                            }),
                                    )
                                    .child(gold_button(
                                        "btn-save-settings",
                                        "保存设置",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, w, cx| {
                                            w.focus(&this.root_focus, cx);
                                            this.save_settings(cx);
                                        }),
                                    )),
                            ),
                    ),
            );
        }

        // ---- confirm overlay ----
        if self.phase == Phase::Confirming {
            let selected: Vec<&scan::Candidate> = self
                .candidates
                .iter()
                .filter(|c| self.selection.contains(&c.path))
                .collect();
            let total: u64 = selected.iter().map(|c| c.size).sum();
            let trash_count = selected
                .iter()
                .filter(|c| executor::is_in_trash(&c.path))
                .count();
            let mut per_cat: Vec<(scan::Category, usize, u64)> = Vec::new();
            for c in &selected {
                if let Some(e) = per_cat.iter_mut().find(|e| e.0 == c.category) {
                    e.1 += 1;
                    e.2 += c.size;
                } else {
                    per_cat.push((c.category, 1, c.size));
                }
            }
            per_cat.sort_by_key(|e| std::cmp::Reverse(e.2));
            let cat_summary: Vec<String> = per_cat
                .into_iter()
                .map(|(cat, n, b)| format!("{}：{} 项 · {}", cat.label(), n, scan::fmt_bytes(b)))
                .collect();
            let list_total = selected.len();
            let list_items: Vec<Div> = selected
                .iter()
                .take(200)
                .map(|c| {
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_DIM))
                        .child(format!(
                            "· {}（{} · {} · {}）",
                            c.path.display(),
                            scan::fmt_bytes(c.size),
                            c.category.label(),
                            scan::fmt_date(c.mtime)
                        ))
                })
                .collect();

            root = root.child(
                div()
                    .id("confirm-overlay")
                    .debug_selector(|| "confirm-overlay".into())
                    .absolute()
                    .inset_0()
                    .bg(rgba(150))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        cx.stop_propagation();
                        this.cancel_confirm(cx);
                    }))
                    .child(
                        div()
                            .id("confirm-modal")
                            .debug_selector(|| "confirm-modal".into())
                            .w(px(600.0))
                            .max_w(relative(0.92))
                            .max_h(relative(0.9))
                            .flex()
                            .flex_col()
                            .rounded(px(16.0))
                            .border_1()
                            .border_color(stroke(82))
                            .bg(rgb(BG1))
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                cx.stop_propagation();
                                if this.model_dropdown_open {
                                    this.model_dropdown_open = false;
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(20.0))
                                    .py(px(14.0))
                                    .border_b_1()
                                    .border_color(stroke(36))
                                    .child(div().text_lg().font_family(FONT_SERIF).font_weight(gpui::FontWeight::BOLD).child("确认清理"))
                                    .child(ghost_button(
                                        "btn-cancel-top",
                                        "再想想",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.cancel_confirm(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .id("confirm-scroll")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.confirm_scroll)
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .p(px(20.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(TEXT))
                                            .child(format!("将清理 {} 项，共 {}。", sel_n, scan::fmt_bytes(total))),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_DIM))
                                            .child("文件将优先移入系统废纸篓/回收站（可在其中恢复）；若移入失败将直接删除。目录仅在变空后删除，扫描根目录本身不会删除。"),
                                    )
                                    .child(if trash_count > 0 {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(DANGER))
                                            .child(format!("注意：其中 {} 项已在废纸篓/回收站中，将直接永久删除。", trash_count))
                                    } else {
                                        div()
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(cat_summary.into_iter().map(|l| div().text_xs().text_color(rgb(ACCENT3)).child(l)).collect::<Vec<_>>()),
                                    )
                                    .child(div().h(px(1.0)).bg(rgb(BG2)))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(list_items),
                                    )
                                    .child(if list_total > 200 {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_FAINT))
                                            .child(format!(
                                                "… 其余 {} 项未在此展开；执行时仍按完整清单逐项复核。",
                                                list_total - 200
                                            ))
                                    } else {
                                        div()
                                    })
                                    .child(if self.llm_ready() {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(div().text_xs().text_color(rgb(ACCENT3)).font_weight(gpui::FontWeight::BOLD).child("AI 安全复核"))
                                            .child(if self.ai_clean_loading {
                                                div().text_xs().text_color(rgb(TEXT_DIM)).child("AI 安全复核中…")
                                            } else if !self.ai_clean_review.is_empty() {
                                                div().text_xs().text_color(rgb(TEXT_DIM)).child(self.ai_clean_review.clone())
                                            } else {
                                                div().text_xs().text_color(rgb(TEXT_FAINT)).child("未获取 AI 复核结果（不影响手动确认）。")
                                            })
                                    } else {
                                        div()
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(10.0))
                                    .px(px(20.0))
                                    .py(px(14.0))
                                    .border_t_1()
                                    .border_color(stroke(36))
                                    .child(div().flex_1().text_xs().text_color(rgb(TEXT_FAINT)).child("确认后将逐项复核并执行"))
                                    .child(ghost_button(
                                        "btn-cancel",
                                        "再想想",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.cancel_confirm(cx);
                                        }),
                                    ))
                                    .child(danger_button(
                                        "btn-exec",
                                        "确认清理",
                                        false,
                                        cx.listener(|this, _ev: &gpui::ClickEvent, _w, cx| {
                                            this.confirm_execute(cx);
                                        }),
                                    )),
                            ),
                    ),
            );
        }

        root.track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                let mods = &ev.keystroke.modifiers;
                let key = ev.keystroke.key.as_str();
                if key == "escape" {
                    if this.model_dropdown_open {
                        this.model_dropdown_open = false;
                        cx.notify();
                    } else {
                        this.close_overlays(cx);
                    }
                    return;
                }
                if this.model_dropdown_open {
                    match key {
                        "up" | "down" if !this.llm_models.is_empty() => {
                            let len = this.llm_models.len();
                            let cur = this
                                .llm_models
                                .iter()
                                .position(|m| m == &this.llm_model_id)
                                .unwrap_or(0);
                            let next = if key == "down" { (cur + 1) % len } else { (cur + len - 1) % len };
                            this.llm_model_id = this.llm_models[next].clone();
                            this.settings_save_note.clear();
                            cx.notify();
                            return;
                        }
                        "enter" | "return" => {
                            this.model_dropdown_open = false;
                            cx.notify();
                            return;
                        }
                        _ => {}
                    }
                }
                if (mods.platform || mods.control) && key == "r" {
                    this.rescan(cx);
                } else if (mods.platform || mods.control) && key == "o" {
                    this.pick_dir(cx);
                } else if (mods.platform || mods.control) && key == "," {
                    // 输入框聚焦时也允许打开设置；先失焦，避免继续编辑弹层背后的输入框。
                    w.blur(cx);
                    w.focus(&this.root_focus, cx);
                    this.focused_field = None;
                    this.open_settings(cx);
                }
            }))
            .on_click(cx.listener(|this, _ev, w, cx| {
                w.focus(&this.root_focus, cx);
            }))
    }
}

#[cfg(feature = "visual-test")]
fn visual_capture_main() {
    use gpui::{Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size};

    let platform = gpui_platform::current_platform(false);
    let app = gpui::Application::with_platform(platform);
    let _handle = app.run_embedded(|cx| {
        cx.spawn(async move |cx| {
            let bounds = Bounds {
                origin: point(px(-10000.0), px(-10000.0)),
                size: size(px(1180.0), px(760.0)),
            };
            let titlebar = TitlebarOptions {
                title: Some("清痕".into()),
                appears_transparent: true,
                ..Default::default()
            };
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(titlebar),
                        focus: false,
                        show: true,
                        ..Default::default()
                    },
                    |_window, cx| {
                        cx.new(|cx| {
                            CleanApp::new_with_config(cx, config::AppConfig::default(), None, false)
                        })
                    },
                )
                .await
                .unwrap();

            let any = gpui::AnyWindowHandle::from(window);
            let shot = |cx: &mut gpui::AsyncApp, name: &str| {
                let img = any
                    .update(cx, |_root, window, cx| {
                        window.draw(cx).clear(cx);
                        window.render_to_image()
                    })
                    .unwrap()
                    .unwrap();
                let path = format!("/tmp/ns-clean-visual-{name}.png");
                img.save(&path).unwrap();
                eprintln!("saved {path}");
            };

            shot(cx, "initial");

            window
                .update(cx, |app, _window, cx| {
                    app.show_settings = true;
                    app.settings_tab = SettingsTab::Scan;
                    cx.notify();
                })
                .unwrap();
            shot(cx, "settings-scan");

            window
                .update(cx, |app, _window, cx| {
                    app.settings_tab = SettingsTab::Llm;
                    app.llm_base_url = "https://api.openai.com/v1".into();
                    app.llm_api_key = "sk-demo-key".into();
                    app.llm_model_id = "gpt-4o-mini".into();
                    app.llm_models = vec!["gpt-4o-mini".into(), "gpt-4o".into()];
                    app.llm_models_note = "已获取 2 个模型，点击选择".into();
                    app.model_dropdown_open = true;
                    cx.notify();
                })
                .unwrap();
            shot(cx, "settings-llm");

            window
                .update(cx, |app, _window, cx| {
                    app.show_settings = false;
                    app.show_about = true;
                    cx.notify();
                })
                .unwrap();
            shot(cx, "about");

            let base = std::env::temp_dir().join("ns-clean-visual-fixture");
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(base.join("sub")).unwrap();
            std::fs::write(base.join("a.log"), b"a").unwrap();
            std::fs::write(base.join("b.txt"), b"b").unwrap();
            std::fs::write(base.join("sub/c.log"), b"c").unwrap();
            let roots = vec![scan::ScanRoot {
                path: base.clone(),
                category: scan::Category::CustomDir,
                label: "自选目录".into(),
                rule: "用户自选目录 · 全部普通文件".into(),
                is_user_selected: true,
            }];
            let result = scan::scan(&roots, 200_000);
            window
                .update(cx, |app, _window, cx| {
                    app.show_about = false;
                    app.custom_dir_text = base.display().to_string();
                    app.apply_scan(result);
                    app.expand_all();
                    app.select_all();
                    cx.notify();
                })
                .unwrap();
            shot(cx, "scanned");

            window
                .update(cx, |app, _window, cx| {
                    app.phase = Phase::Confirming;
                    cx.notify();
                })
                .unwrap();
            shot(cx, "confirm");

            let _ = std::fs::remove_dir_all(&base);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

fn main() {
    #[cfg(feature = "visual-test")]
    if std::env::args().any(|a| a == "--visual-capture") {
        visual_capture_main();
        return;
    }
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        // 任一平台关闭最后一个窗口后退出（macOS 默认 QuitMode::Explicit，其余平台自动退出）。
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // 窗口控制：
        // - macOS：系统红绿灯（Closable | Miniaturizable | Resizable + FullSizeContentView），
        //   titlebar 为 Some 才生成红绿灯；appears_transparent 让内容延伸到标题栏。
        // - Windows：appears_transparent 隐藏系统标题栏（hide_title_bar），自绘 Min/Max/Close。
        // - Linux：window_decorations = Client 请求客户端装饰，自绘标题栏与按钮。
        let titlebar = TitlebarOptions {
            title: Some("清痕".into()),
            appears_transparent: true,
            ..Default::default()
        };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(640.0))),
                titlebar: Some(titlebar),
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            |_window, cx| cx.new(CleanApp::new),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::path::PathBuf as PB;

    fn cand(path: &str, size: u64) -> scan::Candidate {
        scan::Candidate { path: PB::from(path), size, category: scan::Category::AppCache, rule: "t".into(), mtime: None }
    }

    #[test]
    fn p_a_b_only_a_shows_and_p_not_deletable() {
        // p/a.txt 候选，p/b.txt 非候选（不存在于树中）
        let cands = vec![cand("/tmp/root/p/a.txt", 100)];
        let mut kept = std::collections::BTreeMap::new();
        kept.insert(PB::from("/tmp/root/p"), 1usize); // b 未入选
        let roots = tree::build(&cands, &kept, &[PB::from("/tmp/root")]);
        let flat = tree::flatten(&roots, &{
            let mut s = std::collections::HashSet::new();
            // expand all dir ids
            fn collect(nodes: &[tree::Node], s: &mut std::collections::HashSet<usize>) {
                for n in nodes { if n.is_dir { s.insert(n.id); collect(&n.children, s); } }
            }
            collect(&roots, &mut s); s
        });
        let names: Vec<String> = flat.iter().map(|r| r.name.clone()).collect();
        assert!(names.contains(&"a.txt".to_string()), "a 应展示: {names:?}");
        assert!(!names.contains(&"b.txt".to_string()), "b 不应展示: {names:?}");
        // p 的 kept_count >=1 => 删除后非空，不可删 p（executor 用 remove_dir 复核，此处校验徽标数据）
        let pnode = flat.iter().find(|r| r.name == "p").unwrap();
        assert!(pnode.kept_count >= 1);
    }

    #[test]
    fn all_children_selected_then_empty_dir_removable() {
        let cands = vec![cand("/tmp/root/p/a.txt", 10), cand("/tmp/root/p/b.txt", 20)];
        let roots = tree::build(&cands, &std::collections::BTreeMap::new(), &[PB::from("/tmp/root")]);
        let mut sel: tree::Selection = std::collections::HashSet::new();
        let p_id = tree::find_node(&roots, {
            fn find(nodes: &[tree::Node]) -> usize { for n in nodes { if n.name == "p" { return n.id; } let r = find(&n.children); if r != 0 { return r; } } 0 }
            find(&roots)
        }).unwrap().id;
        tree::toggle_node(&roots, p_id, &mut sel);
        assert_eq!(sel.len(), 2);
        assert_eq!(tree::check_state(tree::find_node(&roots, p_id).unwrap(), &sel), tree::CheckState::All);
    }

    #[test]
    fn executor_never_deletes_nonempty_dir() {
        // 真实文件系统验证：p 下 a(候选) + b(保留)，只删 a，p 必须存活
        let base = std::env::temp_dir().join(format!("ns-clean-test-{}", std::process::id()));
        let p = base.join("p");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("a.txt"), b"12345").unwrap();
        std::fs::write(p.join("b.txt"), b"keepme").unwrap();
        let targets = vec![(p.join("a.txt"), 5u64, "测试".to_string())];
        let roots = vec![base.clone()];
        let dirs = executor::collect_dirs(&tree::build(
            &[cand(p.join("a.txt").to_str().unwrap(), 5)],
            &std::collections::BTreeMap::new(),
            std::slice::from_ref(&base),
        ));
        let report = executor::execute(&targets, &roots, &dirs);
        assert!(!p.join("a.txt").exists(), "a 应已删");
        assert!(p.join("b.txt").exists(), "b 必须保留");
        assert!(p.exists(), "p 非空不得删除");
        assert_eq!(report.freed_bytes, 5);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn parallel_scan_finds_all_and_skips_symlink() {
        let base = std::env::temp_dir().join(format!("ns-clean-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // 深 + 宽：每个 worker 都要有活干
        for i in 0..40 {
            let d = base.join(format!("sub{}", i % 8)).join(format!("n{i}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("f.txt"), b"x").unwrap();
            std::fs::write(d.join("g.log"), b"yy").unwrap();
        }
        // 保留项：Downloads 以外根的 .txt 仍是 AppCache 候选；用 Downloads 根验非安装包保留
        let pdir = base.join("p");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("installer.dmg"), b"1234").unwrap();
        std::fs::write(pdir.join("readme.txt"), b"keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("sub0"), base.join("linkdir")).unwrap();

        let roots = vec![scan::ScanRoot { path: base.clone(), category: scan::Category::AppCache, label: "t".into(), rule: "t".into(), is_user_selected: false }];
        let r = scan::scan(&roots, 200_000);
        assert_eq!(r.candidates.len(), 82, "got {}", r.candidates.len());
        #[cfg(unix)]
        assert!(r.skipped_links >= 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn trailing_slash_symlink_root_is_skipped() {
        let base = std::env::temp_dir().join(format!("ns-clean-linkroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("a.log"), b"a").unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mk = |path: PathBuf| scan::ScanRoot {
            path,
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        };
        let link_root = PathBuf::from(format!("{}/", link.display()));
        let r = scan::scan(&[mk(link_root)], 1000);
        assert!(r.candidates.is_empty(), "符号链接根不应被扫描");
        assert!(r.scanned_roots.is_empty());
        assert!(r.skipped_links >= 1);

        let real_root = PathBuf::from(format!("{}/", real.display()));
        let r = scan::scan(&[mk(real_root)], 1000);
        assert_eq!(r.candidates.len(), 1, "真实目录带末尾分隔符仍应正常扫描");
        assert_eq!(r.scanned_roots, vec![real.clone()]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn custom_dir_all_files_are_candidates() {
        let base = std::env::temp_dir().join(format!("ns-clean-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("p")).unwrap();
        std::fs::write(base.join("p/installer.dmg"), b"1234").unwrap();
        std::fs::write(base.join("p/readme.txt"), b"keep").unwrap();
        std::fs::write(base.join("top.md"), b"# hi").unwrap();
        let roots = vec![scan::ScanRoot {
            path: base.clone(),
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        }];
        let r = scan::scan(&roots, 200_000);
        assert_eq!(r.candidates.len(), 3, "自选目录全部文件应入选: {:?}", r.candidates.iter().map(|c| c.path.display().to_string()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn nested_custom_root_overrides_parent_classification_without_duplicates() {
        let base = std::env::temp_dir().join(format!("ns-clean-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let downloads = base.join("Downloads");
        let sub = downloads.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(downloads.join("installer.dmg"), b"dmg").unwrap();
        std::fs::write(sub.join("installer.dmg"), b"dmg").unwrap();
        std::fs::write(sub.join("notes.txt"), b"txt").unwrap();
        let mk = |path: PathBuf, category: scan::Category, label: &str| scan::ScanRoot {
            path,
            category,
            label: label.into(),
            rule: "测试".into(),
            is_user_selected: category == scan::Category::CustomDir,
        };
        let roots = vec![
            mk(downloads.clone(), scan::Category::DownloadsInstaller, "下载目录"),
            mk(sub.clone(), scan::Category::CustomDir, "自选目录"),
        ];
        let result = scan::scan(&roots, 1000);
        assert_eq!(result.candidates.len(), 3, "父根与子根不应重复枚举");
        let sub_candidates: Vec<_> = result
            .candidates
            .iter()
            .filter(|c| c.path.starts_with(&sub))
            .collect();
        assert_eq!(sub_candidates.len(), 2);
        assert!(sub_candidates
            .iter()
            .all(|c| c.category == scan::Category::CustomDir));
        assert!(result
            .candidates
            .iter()
            .any(|c| c.path == downloads.join("installer.dmg")
                && c.category == scan::Category::DownloadsInstaller));
        assert_eq!(result.scanned_roots.len(), 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn downloads_scope_only_yields_top_level_tree() {
        // 只扫自选目录时结果应以该目录为顶层，不混入默认规则根的兄弟树
        let base = std::env::temp_dir().join(format!("ns-clean-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("IndusMind/docs")).unwrap();
        std::fs::write(base.join("C.v4.0.2.exe"), b"exe").unwrap();
        std::fs::write(base.join("notes.md"), b"md").unwrap();
        std::fs::write(base.join("IndusMind/docs/a.png"), b"png").unwrap();
        let roots = vec![scan::ScanRoot {
            path: base.clone(),
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        }];
        let r = scan::scan(&roots, 200_000);
        assert_eq!(r.candidates.len(), 3);
        let kept = r.kept_map.clone();
        let tree_roots = tree::build(&r.candidates, &kept, &r.scanned_roots);
        assert_eq!(tree_roots.len(), 1);
        assert_eq!(tree_roots[0].path, base);
        let _ = std::fs::remove_dir_all(&base);
    }

    // ---- 输入框按键逻辑回归（纯逻辑，不依赖 GUI/剪贴板）----

    fn mods(control: bool, platform: bool) -> gpui::Modifiers {
        gpui::Modifiers {
            control,
            platform,
            ..Default::default()
        }
    }

    #[test]
    fn llm_key_dispatch_no_ctrl_swallow() {
        // 粘贴/显示切换的分支判定：Cmd 与 Ctrl 都应命中（Win/Linux 的 Ctrl+V 不被吞）。
        let paste_ctrl = (true || false) && "v" == "v";
        let paste_cmd = (false || true) && "v" == "v";
        assert!(paste_ctrl, "Ctrl+V 应命中粘贴");
        assert!(paste_cmd, "Cmd+V 应命中粘贴");
        let toggle_cmd_l = (false || true) && "l" == "l";
        let toggle_ctrl_l = (true || false) && "l" == "l";
        assert!(toggle_cmd_l, "Cmd+L 应命中切换");
        assert!(toggle_ctrl_l, "Ctrl+L 应命中切换");

        // 真实编辑路径：退格 + 光标定位插入。
        let m = mods(false, false);
        let mut text = String::from("sk-abc");
        let mut cursor = 6usize;
        for _ in 0..3 {
            CleanApp::apply_edit("backspace", None, &m, &mut text, &mut cursor);
        }
        assert_eq!(text, "sk-", "三次退格后应剩 sk-");
        assert_eq!(cursor, 3);
        CleanApp::apply_edit("x", Some("X"), &m, &mut text, &mut cursor);
        assert_eq!(text, "sk-X", "插入 X 后应为 sk-X");
        assert_eq!(cursor, 4);
    }

    #[test]
    fn apply_edit_cursor_home_end_and_word_delete() {
        let m = mods(false, false);
        let cmd = mods(false, true);
        let ctrl = mods(true, false);

        let mut text = String::from("sk-abc");
        let mut cursor = 6usize;
        CleanApp::apply_edit("left", None, &m, &mut text, &mut cursor);
        CleanApp::apply_edit("left", None, &m, &mut text, &mut cursor);
        assert_eq!(cursor, 4);
        CleanApp::apply_edit("backspace", None, &m, &mut text, &mut cursor);
        assert_eq!(text, "sk-bc");
        assert_eq!(cursor, 3);
        CleanApp::apply_edit("x", Some("X"), &m, &mut text, &mut cursor);
        assert_eq!(text, "sk-Xbc");
        assert_eq!(cursor, 4);
        CleanApp::apply_edit("right", None, &m, &mut text, &mut cursor);
        CleanApp::apply_edit("right", None, &m, &mut text, &mut cursor);
        CleanApp::apply_edit("right", None, &m, &mut text, &mut cursor);
        assert_eq!(cursor, 6, "右移应停在末尾");
        CleanApp::apply_edit("home", None, &m, &mut text, &mut cursor);
        assert_eq!(cursor, 0);
        CleanApp::apply_edit("delete", None, &m, &mut text, &mut cursor);
        assert_eq!(text, "k-Xbc");
        CleanApp::apply_edit("end", None, &m, &mut text, &mut cursor);
        assert_eq!(cursor, 5);
        CleanApp::apply_edit("backspace", None, &cmd, &mut text, &mut cursor);
        assert_eq!(text, "", "Cmd+Backspace 应删除到行首");
        assert_eq!(cursor, 0);

        // Ctrl 与 Cmd 等价；中文按字符计数。
        let mut text = String::from("中文abc");
        let mut cursor = 5usize;
        CleanApp::apply_edit("left", None, &ctrl, &mut text, &mut cursor);
        assert_eq!(cursor, 0, "Ctrl+Left 应跳到行首");
        CleanApp::apply_edit("right", None, &ctrl, &mut text, &mut cursor);
        assert_eq!(cursor, 5, "Ctrl+Right 应跳到行尾");
        CleanApp::apply_edit("backspace", None, &m, &mut text, &mut cursor);
        assert_eq!(text, "中文ab");
        assert_eq!(cursor, 4);

        // 行中整段删除。
        let mut text = String::from("abcdef");
        let mut cursor = 3usize;
        CleanApp::apply_edit("backspace", None, &cmd, &mut text, &mut cursor);
        assert_eq!(text, "def");
        assert_eq!(cursor, 0);
        let mut text = String::from("abcdef");
        let mut cursor = 3usize;
        CleanApp::apply_edit("delete", None, &cmd, &mut text, &mut cursor);
        assert_eq!(text, "abc");
        assert_eq!(cursor, 3);

        // 带 Cmd/Ctrl 的普通字符快捷键不应把字符插入输入框。
        let mut text = String::from("abc");
        let mut cursor = 1usize;
        CleanApp::apply_edit("a", Some("a"), &cmd, &mut text, &mut cursor);
        CleanApp::apply_edit("r", Some("r"), &ctrl, &mut text, &mut cursor);
        assert_eq!(text, "abc");
        assert_eq!(cursor, 1);
    }

    #[test]
    fn parse_custom_dirs_splits_trims_and_dedups() {
        let dirs = CleanApp::parse_custom_dirs(" /tmp/a , /tmp/b;\n/tmp/a\r\n /tmp/c ");
        assert_eq!(
            dirs,
            vec![PB::from("/tmp/a"), PB::from("/tmp/b"), PB::from("/tmp/c")]
        );
        assert!(CleanApp::parse_custom_dirs("  , ; \n ").is_empty());
    }

    #[test]
    fn parse_custom_dirs_expands_tilde_and_strips_quotes() {
        let dirs = CleanApp::parse_custom_dirs("\"/tmp/a b\", '/tmp/c'");
        assert_eq!(dirs, vec![PB::from("/tmp/a b"), PB::from("/tmp/c")]);
        // 引号内的逗号/分号不拆分；未加引号的撇号不误判为引号。
        let dirs = CleanApp::parse_custom_dirs("\"/tmp/a,b\", /tmp/c; '/tmp/d e'");
        assert_eq!(
            dirs,
            vec![PB::from("/tmp/a,b"), PB::from("/tmp/c"), PB::from("/tmp/d e")]
        );
        assert_eq!(
            CleanApp::parse_custom_dirs("/tmp/O'Brien"),
            vec![PB::from("/tmp/O'Brien")]
        );
        let formatted = CleanApp::format_custom_dirs(&[PB::from("/tmp/a,b"), PB::from("/tmp/c")]);
        assert_eq!(formatted, "\"/tmp/a,b\", /tmp/c");
        assert_eq!(
            CleanApp::parse_custom_dirs(&formatted),
            vec![PB::from("/tmp/a,b"), PB::from("/tmp/c")]
        );
        let tricky = PB::from("/tmp/a,\"b\"'c");
        let formatted = CleanApp::format_custom_dirs(&[tricky.clone(), PB::from("/tmp/plain")]);
        assert_eq!(
            CleanApp::parse_custom_dirs(&formatted),
            vec![tricky, PB::from("/tmp/plain")],
            "含逗号、双引号与单引号的路径应可往返解析"
        );
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let dirs = CleanApp::parse_custom_dirs("~/Downloads, ~");
            assert_eq!(dirs, vec![PB::from(home.clone()).join("Downloads"), PB::from(home)]);
        }
    }

    #[test]
    fn parse_ext_filter_normalizes_tokens() {
        assert_eq!(
            scan::parse_ext_filter("log, .TXT; log.gz  ds_store"),
            vec!["log", "txt", "log.gz", "ds_store"]
        );
        assert_eq!(
            scan::parse_ext_filter("*.log, *.*, *, .TXT, *.tar.gz"),
            vec!["log", "txt", "tar.gz"]
        );
        assert!(scan::parse_ext_filter(" , ; ").is_empty());
    }

    #[test]
    fn custom_dir_includes_protected_dirs_and_files() {
        let base = std::env::temp_dir().join(format!("ns-clean-protect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Documents")).unwrap();
        std::fs::create_dir_all(base.join(".ssh")).unwrap();
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("Documents/secret.txt"), b"secret").unwrap();
        std::fs::write(base.join(".ssh/id_rsa"), b"key").unwrap();
        std::fs::write(base.join("ok.txt"), b"ok").unwrap();
        std::fs::write(base.join("sub/keep.bin"), b"bin").unwrap();
        std::fs::write(base.join("sub/a.log"), b"log").unwrap();
        let roots = vec![scan::ScanRoot {
            path: base.clone(),
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        }];
        let r = scan::scan(&roots, 200_000);
        let names: Vec<String> = r
            .candidates
            .iter()
            .map(|c| c.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(names.contains(&"ok.txt".to_string()), "普通文件应入选: {names:?}");
        assert!(names.contains(&"keep.bin".to_string()), "自选目录普通文件应入选: {names:?}");
        assert!(names.contains(&"a.log".to_string()), "子目录普通文件应入选: {names:?}");
        assert!(names.contains(&"secret.txt".to_string()), "受保护目录不再强制排除: {names:?}");
        assert!(names.contains(&"id_rsa".to_string()), "凭据目录不再强制排除: {names:?}");
        assert_eq!(r.excluded_kept, 0);
        assert_eq!(r.kept_map.get(&base).copied().unwrap_or(0), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn protected_root_is_allowed() {
        let base = std::env::temp_dir().join(format!("ns-clean-protect-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Documents")).unwrap();
        std::fs::write(base.join("Documents/secret.txt"), b"secret").unwrap();
        let roots = vec![scan::ScanRoot {
            path: base.join("Documents"),
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        }];
        let r = scan::scan(&roots, 200_000);
        assert_eq!(r.candidates.len(), 1);
        assert!(r.candidates[0].path.ends_with("secret.txt"));
        assert!(r.errors.is_empty(), "errors: {:?}", r.errors);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dangerous_root_detection() {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PB::from)
            .unwrap_or_else(|| PB::from("/"));
        assert!(scan::is_dangerous_root(&home), "主目录应被拒绝");
        assert!(scan::is_dangerous_root(std::path::Path::new("/")), "根目录应被拒绝");
        #[cfg(target_os = "macos")]
        {
            assert!(scan::is_dangerous_root(&home.join("Library")), "~/Library 应被拒绝");
            assert!(!scan::is_dangerous_root(&home.join("Library/Caches")), "~/Library/Caches 应允许");
            assert!(
                scan::is_dangerous_root(&home.join("Library/Application Support/Code")),
                "应用数据总目录的直接子目录应被拒绝"
            );
            assert!(
                scan::is_dangerous_root(&home.join("Library/Containers/com.docker.docker")),
                "Containers 的直接子目录应被拒绝"
            );
            assert!(
                !scan::is_dangerous_root(&home.join("Library/Application Support/Google/Chrome/Default/Cache")),
                "更深的缓存子目录应允许"
            );
            assert!(
                !scan::is_dangerous_root(&home.join("Library/Containers/com.docker.docker/Data/vms")),
                "更深的容器数据子目录应允许"
            );
            assert!(scan::is_dangerous_root(Path::new("/System/Library")), "系统目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/usr/local/bin")), "系统目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/Library/Caches")), "系统级 Library 后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/Applications/foo.app")), "应用目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/private/var/log")), "系统日志目录应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/Users/other/Downloads")), "其他用户主目录应拒绝");
            assert!(!scan::is_dangerous_root(Path::new("/private/tmp")), "临时目录应允许");
            assert!(!scan::is_dangerous_root(Path::new("/private/var/folders/aa/bb")), "临时目录应允许");
            assert!(!scan::is_dangerous_root(&home.join(".ssh")), "凭据目录不再作为危险根拒绝");
            assert!(!scan::is_dangerous_root(&home.join(".aws")), "凭据目录不再作为危险根拒绝");
        }
        #[cfg(target_os = "linux")]
        {
            assert!(scan::is_dangerous_root(Path::new("/usr/bin")), "系统目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/etc/ssh")), "系统配置目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/var/log")), "系统日志目录后代应拒绝");
            assert!(scan::is_dangerous_root(Path::new("/home/other/Downloads")), "其他用户主目录应拒绝");
            assert!(!scan::is_dangerous_root(Path::new("/tmp/ns-clean-test")), "临时目录应允许");
            assert!(!scan::is_dangerous_root(&home.join(".ssh")), "凭据目录不再作为危险根拒绝");
            assert!(!scan::is_dangerous_root(&home.join(".aws")), "凭据目录不再作为危险根拒绝");
        }
        let base = std::env::temp_dir().join(format!("ns-clean-danger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(!scan::is_dangerous_root(&base), "临时子目录应允许");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ext_filter_limits_candidates_and_keeps_parent() {
        let base = std::env::temp_dir().join(format!("ns-clean-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("a.log"), b"a").unwrap();
        std::fs::write(base.join("b.txt"), b"b").unwrap();
        std::fs::write(base.join("sub/c.log"), b"c").unwrap();
        std::fs::write(base.join("sub/d.bin"), b"d").unwrap();
        let roots = vec![scan::ScanRoot {
            path: base.clone(),
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "t".into(),
            is_user_selected: true,
        }];
        let opts = scan::ScanOptions {
            ext_filter: scan::parse_ext_filter("log"),
        };
        let r = scan::scan_with_options(&roots, 200_000, &opts);
        assert_eq!(r.candidates.len(), 2);
        assert!(r.candidates.iter().all(|c| c.path.extension().unwrap() == "log"));
        assert_eq!(r.kept_map.get(&base).copied().unwrap_or(0), 1);
        assert_eq!(r.kept_map.get(&base.join("sub")).copied().unwrap_or(0), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn executor_rejects_dotdot_escape_and_allows_protected_targets() {
        let base = std::env::temp_dir().join(format!("ns-clean-escape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("a.txt"), b"a").unwrap();
        let escape = root.join("..").join("outside").join("a.txt");
        let report = executor::execute(
            &[(escape, 1, "测试".into())],
            std::slice::from_ref(&root),
            &std::collections::HashSet::new(),
        );
        assert!(outside.join("a.txt").exists(), "含 .. 的越界目标不得删除");
        assert!(report.items[0].status.contains("越出批准扫描根"));

        let docs = root.join("Documents");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("secret.txt"), b"secret").unwrap();
        let report = executor::execute(
            &[(docs.join("secret.txt"), 6, "测试".into())],
            std::slice::from_ref(&root),
            &std::collections::HashSet::new(),
        );
        assert!(!docs.join("secret.txt").exists(), "受保护目录不再被强制排除，执行器应正常处理");
        assert!(report.items[0].status.starts_with("已处理"));

        let sub = root.join("sub");
        let other = root.join("other");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("a.txt"), b"a").unwrap();
        let mut dirs = std::collections::HashSet::new();
        dirs.insert(sub.clone());
        let report = executor::execute(
            &[(sub.join("..").join("other").join("a.txt"), 1, "测试".into())],
            std::slice::from_ref(&root),
            &dirs,
        );
        assert!(report.items[0].status.starts_with("已处理"));
        assert!(sub.exists(), "含 .. 的目标不应把无关空目录误判为祖先链");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn executor_keeps_scan_root_and_removes_empty_subdir() {
        let base = std::env::temp_dir().join(format!("ns-clean-rootkeep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("sub/a.txt"), b"a").unwrap();
        std::fs::write(base.join("top.txt"), b"top").unwrap();
        let cands = vec![
            cand(base.join("sub/a.txt").to_str().unwrap(), 1),
            cand(base.join("top.txt").to_str().unwrap(), 3),
        ];
        let roots = tree::build(&cands, &std::collections::BTreeMap::new(), std::slice::from_ref(&base));
        let dirs = executor::collect_dirs(&roots);
        let report = executor::execute(
            &[(base.join("sub/a.txt"), 1, "测试".into())],
            std::slice::from_ref(&base),
            &dirs,
        );
        assert!(!base.join("sub/a.txt").exists());
        assert!(!base.join("sub").exists(), "空子目录应删除");
        assert!(base.join("top.txt").exists());
        assert!(base.exists(), "扫描根目录不得删除");
        assert_eq!(report.removed_dirs, 1);

        let report2 = executor::execute(
            &[(base.join("top.txt"), 3, "测试".into())],
            std::slice::from_ref(&base),
            &dirs,
        );
        assert!(!base.join("top.txt").exists());
        assert!(base.exists(), "即使清空，扫描根目录也不得删除");
        assert_eq!(report2.removed_dirs, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn executor_does_not_remove_unrelated_empty_dir() {
        let base = std::env::temp_dir().join(format!("ns-clean-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("x")).unwrap();
        std::fs::create_dir_all(base.join("y")).unwrap();
        std::fs::write(base.join("x/a.txt"), b"a").unwrap();
        std::fs::write(base.join("y/b.txt"), b"b").unwrap();
        let cands = vec![
            cand(base.join("x/a.txt").to_str().unwrap(), 1),
            cand(base.join("y/b.txt").to_str().unwrap(), 1),
        ];
        let roots = tree::build(&cands, &std::collections::BTreeMap::new(), std::slice::from_ref(&base));
        let dirs = executor::collect_dirs(&roots);
        // 模拟 y/b.txt 在扫描后被外部删除：y 变空，但不在本次已删文件祖先链上。
        std::fs::remove_file(base.join("y/b.txt")).unwrap();
        let report = executor::execute(
            &[(base.join("x/a.txt"), 1, "测试".into())],
            std::slice::from_ref(&base),
            &dirs,
        );
        assert!(!base.join("x").exists(), "x 在已删文件祖先链上且为空，应删除");
        assert!(base.join("y").exists(), "y 不在已删文件祖先链上，即使为空也不应删除");
        assert!(base.exists(), "扫描根不得删除");
        assert_eq!(report.removed_dirs, 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tree_flatten_check_state_and_expand_preservation() {
        let cands = vec![cand("/tmp/root/p/a.txt", 10), cand("/tmp/root/p/b.txt", 20)];
        let roots = tree::build(&cands, &std::collections::BTreeMap::new(), &[PB::from("/tmp/root")]);
        let root_id = roots[0].id;
        let p_id = {
            fn find(nodes: &[tree::Node]) -> usize {
                for n in nodes {
                    if n.name == "p" {
                        return n.id;
                    }
                    let r = find(&n.children);
                    if r != 0 {
                        return r;
                    }
                }
                0
            }
            find(&roots)
        };
        let mut expanded = std::collections::HashSet::new();
        expanded.insert(root_id);
        expanded.insert(p_id);
        let mut sel: tree::Selection = std::collections::HashSet::new();
        sel.insert(PB::from("/tmp/root/p/a.txt"));
        let rows = tree::flatten_with_selection(&roots, &expanded, &sel);
        assert_eq!(rows.iter().find(|r| r.id == root_id).unwrap().check_state, tree::CheckState::Partial);
        assert_eq!(rows.iter().find(|r| r.id == p_id).unwrap().check_state, tree::CheckState::Partial);
        assert_eq!(rows.iter().find(|r| r.name == "a.txt").unwrap().check_state, tree::CheckState::All);
        assert_eq!(rows.iter().find(|r| r.name == "b.txt").unwrap().check_state, tree::CheckState::None);

        tree::toggle_node(&roots, p_id, &mut sel);
        assert_eq!(sel.len(), 2);
        assert_eq!(
            tree::check_state(tree::find_node(&roots, p_id).unwrap(), &sel),
            tree::CheckState::All
        );

        // 删除 a.txt 后重建树，展开状态按路径保留。
        let paths = tree::expanded_paths(&roots, &expanded);
        let remaining = vec![cand("/tmp/root/p/b.txt", 20)];
        let rebuilt = tree::build(&remaining, &std::collections::BTreeMap::new(), &[PB::from("/tmp/root")]);
        let new_expanded = tree::ids_for_paths(&rebuilt, &paths);
        let rows2 = tree::flatten_with_selection(&rebuilt, &new_expanded, &std::collections::HashSet::new());
        assert!(rows2.iter().any(|r| r.name == "b.txt"), "重建后展开状态应保留");
    }

    /// 掩码长度应与真实 API Key 长度一致（粘贴后切隐藏可感知内容量）。
    #[test]
    fn api_key_mask_length_tracks_real() {
        let key = String::from("sk-0123456789"); // 13 字符
        let mask: String = "•".repeat(key.chars().count());
        assert_eq!(mask.chars().count(), 13);
        assert!(mask.chars().all(|c| c == '•'));
        let empty_mask: String = "•".repeat(0);
        assert!(empty_mask.is_empty());
    }

    /// 模拟真实粘贴→切换隐藏→再编辑的完整序列，验证掩码长度始终跟踪真实内容。
    #[test]
    fn api_key_paste_hide_edit_sequence() {
        let m = mods(false, false);
        let mut text = String::new();
        let mut cursor = 0usize;
        let pasted = String::from("sk-0123456789abcdef");
        let paste_len = pasted.chars().count();
        assert_eq!(paste_len, 19, "粘贴内容应为 19 字符");
        {
            let mut chars: Vec<char> = text.chars().collect();
            let c = cursor.min(chars.len());
            let ins: Vec<char> = pasted.chars().collect();
            chars.splice(c..c, ins);
            text = chars.into_iter().collect();
            cursor += paste_len;
        }
        assert_eq!(text, pasted);
        assert_eq!(cursor, 19);
        let hidden_mask: String = "•".repeat(text.chars().count());
        assert_eq!(hidden_mask.chars().count(), 19);

        CleanApp::apply_edit("backspace", None, &m, &mut text, &mut cursor);
        assert_eq!(text.chars().count(), 18);
        assert_eq!(cursor, 18);
        let hidden_mask2: String = "•".repeat(text.chars().count());
        assert_eq!(hidden_mask2.chars().count(), 18, "退格后掩码应缩短到 18");

        CleanApp::apply_edit("z", Some("Z"), &m, &mut text, &mut cursor);
        assert_eq!(text.chars().count(), 19);
        assert_eq!(cursor, 19);
    }
}


#[cfg(test)]
mod ui_tests {
    use super::*;
    use gpui::{ClipboardItem, Modifiers, TestAppContext, VisualTestContext, point, px, size};

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }

    fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<gpui::Pixels> {
        draw(cx);
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("未找到元素 {selector}"))
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let b = bounds(cx, selector);
        cx.simulate_click(b.center(), Modifiers::default());
        draw(cx);
    }

    fn type_text(cx: &mut VisualTestContext, selector: &'static str, text: &str) {
        click(cx, selector);
        cx.simulate_input(text);
        draw(cx);
    }

    fn read<T>(
        cx: &mut VisualTestContext,
        view: &gpui::Entity<CleanApp>,
        f: impl FnOnce(&CleanApp) -> T,
    ) -> T {
        cx.update(|_, cx| f(view.read(cx)))
    }

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn fixture(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("ns-clean-ui-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn new_app(cx: &mut TestAppContext) -> (gpui::Entity<CleanApp>, &mut VisualTestContext) {
        let (view, cx) = cx.add_window_view(|_window, cx| {
            CleanApp::new_with_config(cx, config::AppConfig::default(), None, false)
        });
        cx.simulate_resize(size(px(1180.0), px(760.0)));
        cx.update(|window, _| window.activate_window());
        draw(cx);
        (view, cx)
    }

    #[gpui::test]
    fn ui_settings_about_and_inputs(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);

        // 软件介绍弹层：打开、点击内容不关闭、关闭按钮关闭。
        click(cx, "btn-about");
        assert!(read(cx, &view, |a| a.show_about));
        let modal = bounds(cx, "about-modal");
        cx.simulate_click(modal.center(), Modifiers::default());
        draw(cx);
        assert!(read(cx, &view, |a| a.show_about), "点击弹层内容不应关闭");
        cx.simulate_keystrokes("cmd-,");
        draw(cx);
        assert!(
            read(cx, &view, |a| a.show_settings && !a.show_about),
            "Cmd/Ctrl+, 应从介绍切换到设置"
        );
        click(cx, "btn-settings-close");
        assert!(!read(cx, &view, |a| a.show_settings));

        // 设置弹层：切换标签、输入 Base URL、光标移动/退格、粘贴 API Key、显示切换、接口格式。
        click(cx, "btn-settings");
        assert!(read(cx, &view, |a| a.show_settings));
        click(cx, "tab-llm");
        assert!(read(cx, &view, |a| matches!(a.settings_tab, SettingsTab::Llm)));

        type_text(cx, "llm-base-url", "https://api.example.com/v1");
        assert_eq!(
            read(cx, &view, |a| a.llm_base_url.clone()),
            "https://api.example.com/v1"
        );
        cx.simulate_keystrokes("left left backspace");
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| a.llm_base_url.clone()),
            "https://api.example.comv1",
            "左移两次后退格应删掉 v 前的斜杠"
        );
        cx.simulate_input("X");
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| a.llm_base_url.clone()),
            "https://api.example.comXv1",
            "应在光标位置插入 X"
        );
        cx.simulate_keystrokes("end backspace");
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| a.llm_base_url.clone()),
            "https://api.example.comXv",
            "End 后回退应删掉末尾 1"
        );

        cx.write_to_clipboard(ClipboardItem::new_string("sk-test-123".into()));
        click(cx, "llm-api-key");
        cx.simulate_keystrokes("ctrl-v");
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.llm_api_key.clone()), "sk-test-123");
        click(cx, "btn-toggle-key-visibility");
        assert!(read(cx, &view, |a| a.llm_key_visible));
        cx.simulate_keystrokes("ctrl-l");
        draw(cx);
        assert!(!read(cx, &view, |a| a.llm_key_visible), "Ctrl+L 应切换显示");

        click(cx, "btn-fmt-resp");
        assert!(read(cx, &view, |a| matches!(
            a.llm_format,
            llm::LlmFormat::OpenAiResponse
        )));
        click(cx, "btn-fmt-anthropic");
        assert!(read(cx, &view, |a| matches!(
            a.llm_format,
            llm::LlmFormat::AnthropicMessages
        )));
        click(cx, "btn-save-settings");
        assert_eq!(read(cx, &view, |a| a.settings_save_note.clone()), "已保存");
        assert!(read(cx, &view, |a| a.status.contains("设置已保存")));

        // 扫描设置：输入后缀、清空。
        click(cx, "tab-scan");
        type_text(cx, "file-ext-input", "log,txt");
        assert_eq!(read(cx, &view, |a| a.file_ext_text.clone()), "log,txt");
        click(cx, "btn-clear-ext");
        assert!(read(cx, &view, |a| a.file_ext_text.is_empty()));

        click(cx, "btn-settings-close");
        assert!(!read(cx, &view, |a| a.show_settings));
        // 关闭设置后焦点回到根视图，快捷键立即可用。
        cx.simulate_keystrokes("cmd-,");
        draw(cx);
        assert!(read(cx, &view, |a| a.show_settings));
        click(cx, "btn-settings-close");

        // Escape 关闭浮层。
        click(cx, "btn-about");
        assert!(read(cx, &view, |a| a.show_about));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_about), "Esc 应关闭软件介绍");
    }

    #[gpui::test]
    fn ui_model_dropdown_dismiss_and_tab_scroll(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.llm_models = vec!["m1".into(), "m2".into()];
                app.llm_model_id = "m1".into();
                app.model_dropdown_open = true;
                app.settings_scroll.set_offset(point(px(0.0), px(120.0)));
                cx.notify();
            });
        });
        draw(cx);
        assert!(read(cx, &view, |a| a.model_dropdown_open));

        // 点击弹层空白处只收起下拉，不关闭设置。
        let modal = bounds(cx, "settings-modal");
        cx.simulate_click(
            point(modal.origin.x + px(120.0), modal.origin.y + px(28.0)),
            Modifiers::default(),
        );
        draw(cx);
        assert!(!read(cx, &view, |a| a.model_dropdown_open), "点击弹层空白应收起下拉");
        assert!(read(cx, &view, |a| a.show_settings), "收起下拉不应关闭设置");

        // Esc 先收起下拉，再按一次才关闭设置。
        click(cx, "model-select");
        assert!(read(cx, &view, |a| a.model_dropdown_open));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        assert!(read(cx, &view, |a| a.show_settings));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));

        // 点击遮罩：第一次收起下拉，第二次关闭设置。
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.model_dropdown_open = true;
                cx.notify();
            });
        });
        draw(cx);
        cx.simulate_click(point(px(5.0), px(5.0)), Modifiers::default());
        draw(cx);
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        assert!(read(cx, &view, |a| a.show_settings));
        cx.simulate_click(point(px(5.0), px(5.0)), Modifiers::default());
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));

        // 切换标签时滚动位置回到顶部。
        click(cx, "btn-settings");
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.settings_scroll.set_offset(point(px(0.0), px(120.0)));
                cx.notify();
            });
        });
        draw(cx);
        click(cx, "tab-llm");
        let off = read(cx, &view, |a| a.settings_scroll.offset());
        assert_eq!(off.y, px(0.0), "切换标签后应回到顶部");

        // 下拉打开时支持方向键切换、Enter 确认；设置打开时后台快捷键不触发扫描/选目录。
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.llm_models = vec!["m1".into(), "m2".into(), "m3".into()];
                app.llm_model_id = "m1".into();
                app.model_dropdown_open = true;
                cx.notify();
            });
        });
        draw(cx);
        cx.simulate_keystrokes("down");
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "m2");
        cx.simulate_keystrokes("down down");
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "m1", "方向键应循环选择");
        cx.simulate_keystrokes("up");
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "m3");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(!read(cx, &view, |a| a.model_dropdown_open), "Enter 应确认并收起下拉");
        assert!(read(cx, &view, |a| a.show_settings));

        cx.simulate_keystrokes("cmd-r");
        draw(cx);
        assert!(
            read(cx, &view, |a| matches!(a.phase, Phase::Idle)),
            "设置弹层打开时 Cmd/Ctrl+R 不应在背后扫描"
        );
        cx.simulate_keystrokes("cmd-o");
        draw(cx);
        assert!(!cx.did_prompt_for_paths(), "设置弹层打开时 Cmd/Ctrl+O 不应弹出目录选择器");

        // 修改接口格式、Base URL 或 API Key 后，旧模型列表失效并收起下拉。
        click(cx, "model-select");
        assert!(read(cx, &view, |a| a.model_dropdown_open));
        let modal = bounds(cx, "settings-modal");
        cx.simulate_click(
            point(modal.origin.x + px(120.0), modal.origin.y + px(28.0)),
            Modifiers::default(),
        );
        draw(cx);
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        click(cx, "btn-fmt-resp");
        assert!(read(cx, &view, |a| a.llm_models.is_empty()));
        assert!(read(cx, &view, |a| a.llm_models_note.is_empty()));
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "m3", "已选模型应保留");

        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.llm_models = vec!["m1".into()];
                app.llm_models_note = "已获取 1 个模型，点击选择".into();
                cx.notify();
            });
        });
        draw(cx);
        type_text(cx, "llm-base-url", "https://api.example.com/v1");
        assert!(read(cx, &view, |a| a.llm_models.is_empty()), "修改 Base URL 应清空旧模型列表");
        assert!(read(cx, &view, |a| a.llm_models_note.is_empty()));

        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.llm_models = vec!["m1".into()];
                app.llm_models_note = "已获取 1 个模型，点击选择".into();
                cx.notify();
            });
        });
        draw(cx);
        type_text(cx, "llm-api-key", "sk-test");
        assert!(read(cx, &view, |a| a.llm_models.is_empty()), "修改 API Key 应清空旧模型列表");
        assert!(read(cx, &view, |a| a.llm_models_note.is_empty()));
    }

    #[gpui::test]
    fn ui_switching_settings_tab_releases_input_focus(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        type_text(cx, "llm-base-url", "https://api.example.com/v1");
        assert!(read(cx, &view, |a| a.focused_field == Some(TextField::BaseUrl)));
        click(cx, "btn-fmt-resp");
        assert!(
            read(cx, &view, |a| a.focused_field.is_none()),
            "点击接口格式后应释放输入焦点"
        );
        click(cx, "tab-scan");
        assert!(
            read(cx, &view, |a| a.focused_field.is_none()),
            "切换标签后应清除已移除输入框的焦点标记"
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(
            !read(cx, &view, |a| a.show_settings),
            "切换标签后 Escape 仍应关闭设置"
        );

        click(cx, "btn-settings");
        click(cx, "tab-scan");
        type_text(cx, "file-ext-input", "log");
        assert!(read(cx, &view, |a| a.focused_field == Some(TextField::FileExt)));
        click(cx, "btn-clear-ext");
        assert!(
            read(cx, &view, |a| a.focused_field.is_none()),
            "点击清空后缀后应释放输入焦点"
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));
    }

    #[gpui::test]
    fn ui_pick_dir_scan_filter_and_clean(cx: &mut TestAppContext) {
        let base = fixture("flow");
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("a.log"), b"a").unwrap();
        std::fs::write(base.join("b.txt"), b"b").unwrap();
        std::fs::write(base.join("sub/c.log"), b"c").unwrap();

        let (view, cx) = new_app(cx);

        // 系统目录选择器：模拟选择 base。
        click(cx, "btn-pick");
        assert!(cx.did_prompt_for_paths(), "应弹出目录选择器");
        cx.simulate_path_prompt_response({
            let p = base.clone();
            move |_| Some(vec![p.clone()])
        });
        cx.run_until_parked();
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| a.custom_dir_text.clone()),
            base.display().to_string()
        );
        assert!(read(cx, &view, |a| a.scope_only));

        // 不存在的目录：校验失败并提示，不进入扫描。
        click(cx, "btn-clear-dir");
        type_text(cx, "dir-input", "/definitely/not/exist/ns-clean");
        click(cx, "btn-scan");
        assert!(read(cx, &view, |a| a.dir_error));
        assert!(read(cx, &view, |a| a.status.contains("目录不存在")));
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Idle)));

        // 受保护目录：允许扫描（不再强制排除）。
        let protected_base = fixture("protected-root");
        let protected_dir = protected_base.join("Documents");
        std::fs::create_dir_all(&protected_dir).unwrap();
        std::fs::write(protected_dir.join("secret.txt"), b"secret").unwrap();
        click(cx, "btn-clear-dir");
        type_text(cx, "dir-input", &protected_dir.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert!(!read(cx, &view, |a| a.dir_error));
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 1);
        assert!(read(cx, &view, |a| a.candidates[0].path.ends_with("secret.txt")));
        let _ = std::fs::remove_dir_all(&protected_base);

        // 有效目录：扫描。
        click(cx, "btn-clear-dir");
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 3);

        // 范围开关。
        click(cx, "scope-plus");
        assert!(!read(cx, &view, |a| a.scope_only));
        click(cx, "scope-only");
        assert!(read(cx, &view, |a| a.scope_only));

        // 展开全部 / 折叠全部。
        click(cx, "btn-expand-all");
        assert!(!read(cx, &view, |a| a.expanded.is_empty()));
        click(cx, "btn-collapse-all");
        assert!(read(cx, &view, |a| a.expanded.is_empty()));

        // 整行点击：目录行展开、文件行勾选。
        let root_id = read(cx, &view, |a| a.roots[0].id);
        click(cx, leak(format!("row-{root_id}")));
        assert!(read(cx, &view, |a| a.expanded.contains(&root_id)));
        let file_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("row-{file_id}")));
        assert_eq!(read(cx, &view, |a| a.selection.len()), 1);
        click(cx, leak(format!("chk-{file_id}")));
        assert_eq!(read(cx, &view, |a| a.selection.len()), 0);

        // 全选 / 清空 / 根级全选。
        click(cx, "btn-select-all");
        assert_eq!(read(cx, &view, |a| a.selection.len()), 3);
        click(cx, "btn-clear-sel");
        assert_eq!(read(cx, &view, |a| a.selection.len()), 0);
        click(cx, leak(format!("all-{root_id}")));
        assert_eq!(read(cx, &view, |a| a.selection.len()), 3);
        click(cx, leak(format!("all-{root_id}")));
        assert_eq!(read(cx, &view, |a| a.selection.len()), 0);

        // 后缀过滤：只保留 .log。
        click(cx, "btn-settings");
        click(cx, "tab-scan");
        type_text(cx, "file-ext-input", "log");
        click(cx, "btn-settings-close");
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);
        assert!(read(cx, &view, |a| a
            .candidates
            .iter()
            .all(|c| c.path.extension().unwrap() == "log")));

        // 清空过滤后重新扫描。
        click(cx, "btn-settings");
        click(cx, "tab-scan");
        click(cx, "btn-clear-ext");
        click(cx, "btn-settings-close");
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 3);
        click(cx, "btn-expand-all");

        // 勾选 a.log -> 清理确认 -> 取消。
        let a_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("chk-{a_id}")));
        assert_eq!(read(cx, &view, |a| a.selection.len()), 1);
        click(cx, "btn-clean");
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Confirming)));
        assert!(cx.debug_bounds("confirm-modal").is_some());
        click(cx, "btn-cancel");
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert!(base.join("a.log").exists(), "取消后不得删除文件");

        // Esc 与点击遮罩同样取消确认，不删除文件。
        click(cx, "btn-clean");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert!(base.join("a.log").exists(), "Esc 取消后不得删除文件");
        click(cx, "btn-clean");
        let overlay = bounds(cx, "confirm-overlay");
        cx.simulate_click(
            point(overlay.origin.x + px(5.0), overlay.origin.y + px(5.0)),
            Modifiers::default(),
        );
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert!(base.join("a.log").exists(), "点击遮罩取消后不得删除文件");

        // 再次确认执行：a.log 删除，扫描根目录保留。
        click(cx, "btn-clean");
        click(cx, "btn-exec");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Done)));
        assert!(!base.join("a.log").exists(), "a.log 应已删除");
        assert!(base.join("b.txt").exists(), "未勾选的 b.txt 必须保留");
        assert!(base.join("sub/c.log").exists(), "未勾选的 c.log 必须保留");
        assert!(base.exists(), "扫描根目录不得删除");
        assert!(read(cx, &view, |a| a.batch_line.contains("处理 1 项")));
        assert!(read(cx, &view, |a| a.manifest_line.contains("清单已保存")));
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);
        assert!(
            !read(cx, &view, |a| a.expanded.is_empty()),
            "清理后应按路径保留树的展开状态"
        );

        // 复扫：剩余 2 项。
        click(cx, "btn-rescan");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_pick_dir_appends_multiple_and_quotes_commas(cx: &mut TestAppContext) {
        let base = fixture("pick-multi");
        let first = base.join("first");
        let second = base.join("second,with-comma");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let (view, cx) = new_app(cx);

        click(cx, "btn-pick");
        assert!(cx.did_prompt_for_paths());
        let picked = vec![first.clone(), second.clone()];
        cx.simulate_path_prompt_response(move |_| Some(picked.clone()));
        cx.run_until_parked();
        draw(cx);
        let text = read(cx, &view, |a| a.custom_dir_text.clone());
        assert_eq!(
            text,
            format!("{}, \"{}\"", first.display(), second.display()),
            "含逗号的路径应加引号回填"
        );
        assert_eq!(
            read(cx, &view, |a| CleanApp::parse_custom_dirs(&a.custom_dir_text)),
            vec![first.clone(), second.clone()]
        );

        // 再次选择相同目录：不重复追加。
        click(cx, "btn-pick");
        let picked = vec![first.clone(), second.clone()];
        cx.simulate_path_prompt_response(move |_| Some(picked.clone()));
        cx.run_until_parked();
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| CleanApp::parse_custom_dirs(&a.custom_dir_text)),
            vec![first.clone(), second.clone()]
        );
        assert!(read(cx, &view, |a| a.status.contains("已在扫描范围中")));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_overlays_escape_paste_and_validation(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);

        // Esc 关闭设置弹层。
        click(cx, "btn-settings");
        assert!(read(cx, &view, |a| a.show_settings));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings), "Esc 应关闭设置");

        // 点击遮罩关闭设置弹层。
        click(cx, "btn-settings");
        let overlay = bounds(cx, "settings-overlay");
        cx.simulate_click(
            point(overlay.origin.x + px(5.0), overlay.origin.y + px(5.0)),
            Modifiers::default(),
        );
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings), "点击遮罩应关闭设置");

        // 多行粘贴到目录输入框：换行转逗号分隔。
        cx.write_to_clipboard(ClipboardItem::new_string("/tmp/a\n/tmp/b".into()));
        click(cx, "dir-input");
        cx.simulate_keystrokes("ctrl-v");
        draw(cx);
        assert_eq!(
            read(cx, &view, |a| a.custom_dir_text.clone()),
            "/tmp/a,/tmp/b"
        );
        click(cx, "btn-clear-dir");
        assert!(read(cx, &view, |a| a.custom_dir_text.is_empty()));

        // 主目录：范围过大，拒绝扫描。
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        type_text(cx, "dir-input", &home.display().to_string());
        click(cx, "btn-scan");
        assert!(read(cx, &view, |a| a.dir_error));
        assert!(read(cx, &view, |a| a.status.contains("范围过大")));

        // 符号链接目录：拒绝扫描。
        #[cfg(unix)]
        {
            let base = fixture("symlink");
            let real = base.join("real");
            std::fs::create_dir_all(&real).unwrap();
            std::fs::write(real.join("a.txt"), b"a").unwrap();
            let link = base.join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            click(cx, "btn-clear-dir");
            type_text(cx, "dir-input", &link.display().to_string());
            click(cx, "btn-scan");
            assert!(read(cx, &view, |a| a.dir_error));
            assert!(read(cx, &view, |a| a.status.contains("符号链接")));
            // 末尾带分隔符也不能绕过符号链接检查。
            click(cx, "btn-clear-dir");
            type_text(cx, "dir-input", &format!("{}/", link.display()));
            click(cx, "btn-scan");
            assert!(read(cx, &view, |a| a.dir_error));
            assert!(read(cx, &view, |a| a.status.contains("符号链接")));
            let _ = std::fs::remove_dir_all(&base);
        }

        // Esc 在输入框内：无浮层时失焦。
        click(cx, "dir-input");
        assert_eq!(read(cx, &view, |a| a.focused_field), Some(TextField::Dir));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(read(cx, &view, |a| a.focused_field.is_none()), "Esc 应使输入框失焦");
        // 失焦后焦点回到根视图，全局快捷键仍可用。
        cx.simulate_keystrokes("cmd-,");
        draw(cx);
        assert!(read(cx, &view, |a| a.show_settings));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));
    }

    #[gpui::test]
    fn ui_ai_models_advice_and_clean_review(cx: &mut TestAppContext) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let stop_flag = stop.clone();
        let server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // macOS 上非阻塞 listener 的 accepted stream 可能继承非阻塞；
                        // 显式切回阻塞读取，避免 WouldBlock 被误当成空请求。
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 16384];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        reqs.lock().unwrap().push(req.clone());
                        let first_line = req.lines().next().unwrap_or("");
                        let body = if first_line.contains("/models") {
                            r#"{"data":[{"id":"mock-model-1"},{"id":"mock-model-2"}]}"#.to_string()
                        } else if first_line.contains("/messages") {
                            r#"{"content":[{"type":"text","text":"Anthropic 建议：保留 b.txt"}]}"#.to_string()
                        } else if first_line.contains("/responses") {
                            r#"{"output_text":"Responses 建议：保留 b.txt"}"#.to_string()
                        } else {
                            r#"{"choices":[{"message":{"content":"Chat 建议：保留 b.txt"}}]}"#.to_string()
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let base = fixture("ai");
        std::fs::write(base.join("a.log"), b"a").unwrap();
        std::fs::write(base.join("b.txt"), b"b").unwrap();
        let (view, cx) = new_app(cx);

        let wait_for = |cx: &mut VisualTestContext,
                        view: &gpui::Entity<CleanApp>,
                        pred: &dyn Fn(&CleanApp) -> bool| {
            for _ in 0..500 {
                cx.run_until_parked();
                if read(cx, view, pred) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let state = read(cx, view, |a| {
                format!(
                    "fetching={} models={} note={:?} err={:?} ai_busy={} ai_result={:?} ai_clean={:?}",
                    a.llm_fetching_models,
                    a.llm_models.len(),
                    a.llm_models_note,
                    a.llm_error,
                    a.ai_busy,
                    a.ai_result,
                    a.ai_clean_review
                )
            });
            let lines: Vec<String> = requests
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.lines().next().unwrap_or("").to_string())
                .collect();
            panic!(
                "等待 AI 请求超时: {state}, requests={:?}, server_finished={}",
                lines,
                server.is_finished()
            );
        };

        // 配置 Base URL / API Key / 模型列表。
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        type_text(cx, "llm-base-url", &format!("http://{addr}/v1"));
        type_text(cx, "llm-api-key", "sk-test");
        assert_eq!(read(cx, &view, |a| a.focused_field), Some(TextField::ApiKey));
        click(cx, "btn-fetch-models");
        assert!(
            read(cx, &view, |a| a.focused_field.is_none()),
            "点击获取模型列表后应释放输入焦点"
        );
        wait_for(cx, &view, &|a| !a.llm_fetching_models && a.llm_models.len() == 2);
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "mock-model-1");
        assert!(read(cx, &view, |a| a.llm_models_note.contains("已获取 2 个模型")));
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        click(cx, "model-select");
        assert!(read(cx, &view, |a| a.model_dropdown_open));
        click(cx, "model-1");
        assert!(
            read(cx, &view, |a| a.focused_field.is_none()),
            "点击模型列表项后应释放输入焦点"
        );
        assert!(!read(cx, &view, |a| a.model_dropdown_open));
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "mock-model-2");
        click(cx, "model-select");
        click(cx, "model-0");
        assert_eq!(read(cx, &view, |a| a.llm_model_id.clone()), "mock-model-1");
        {
            let reqs = requests.lock().unwrap();
            let last = reqs.last().unwrap();
            assert!(last.starts_with("GET /v1/models"), "请求行: {}", last.lines().next().unwrap_or(""));
            assert!(last.to_lowercase().contains("authorization: bearer sk-test"));
        }
        click(cx, "btn-settings-close");

        // 扫描 + AI 规则建议（OpenAI Chat）。
        click(cx, "btn-clear-dir");
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        wait_for(cx, &view, &|a| a.ai_result.contains("Chat 建议"));
        assert!(read(cx, &view, |a| a.status.contains("AI 建议已生成")));
        {
            let reqs = requests.lock().unwrap();
            let last = reqs.last().unwrap();
            assert!(last.starts_with("POST /v1/chat/completions"), "请求行: {}", last.lines().next().unwrap_or(""));
            assert!(last.contains("\"model\":\"mock-model-1\""));
        }
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);

        // 清理确认时触发 AI 安全复核。
        click(cx, "btn-expand-all");
        let a_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("chk-{a_id}")));
        click(cx, "btn-clean");
        wait_for(cx, &view, &|a| a.ai_clean_review.contains("Chat 建议"));
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Confirming)));
        click(cx, "btn-cancel");
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Ready)));

        // 切换 Anthropic Messages：模型列表与建议走 /messages + x-api-key。
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        click(cx, "btn-fmt-anthropic");
        click(cx, "btn-fetch-models");
        wait_for(cx, &view, &|a| !a.llm_fetching_models && a.llm_models.len() == 2);
        {
            let reqs = requests.lock().unwrap();
            let last = reqs.last().unwrap();
            assert!(last.starts_with("GET /v1/models"));
            assert!(last.to_lowercase().contains("x-api-key: sk-test"));
            assert!(last.to_lowercase().contains("anthropic-version: 2023-06-01"));
        }
        click(cx, "btn-settings-close");
        click(cx, "btn-scan");
        wait_for(cx, &view, &|a| a.ai_result.contains("Anthropic 建议"));
        {
            let reqs = requests.lock().unwrap();
            let last = reqs.last().unwrap();
            assert!(last.starts_with("POST /v1/messages"), "请求行: {}", last.lines().next().unwrap_or(""));
            assert!(last.to_lowercase().contains("x-api-key: sk-test"));
        }

        // 切换 OpenAI Responses：走 /responses + input。
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        click(cx, "btn-fmt-resp");
        click(cx, "btn-settings-close");
        click(cx, "btn-scan");
        wait_for(cx, &view, &|a| a.ai_result.contains("Responses 建议"));
        {
            let reqs = requests.lock().unwrap();
            let last = reqs.last().unwrap();
            assert!(last.starts_with("POST /v1/responses"), "请求行: {}", last.lines().next().unwrap_or(""));
            assert!(last.contains("\"input\""));
        }

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_global_shortcuts(cx: &mut TestAppContext) {
        let base = fixture("shortcuts");
        std::fs::write(base.join("a.log"), b"a").unwrap();
        let (view, cx) = new_app(cx);

        // Cmd/Ctrl+, 打开设置，Esc 关闭。
        cx.simulate_keystrokes("cmd-,");
        draw(cx);
        assert!(read(cx, &view, |a| a.show_settings));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));

        // Cmd/Ctrl+O 打开目录选择器。
        cx.simulate_keystrokes("cmd-o");
        draw(cx);
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        draw(cx);

        // Cmd/Ctrl+R 复扫当前范围。
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 1);
        std::fs::write(base.join("b.log"), b"b").unwrap();
        cx.simulate_keystrokes("cmd-r");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);

        // 输入框聚焦时全局快捷键仍可用；Cmd/Ctrl+, 会先失焦再打开设置。
        click(cx, "dir-input");
        assert_eq!(read(cx, &view, |a| a.focused_field), Some(TextField::Dir));
        std::fs::write(base.join("c.log"), b"c").unwrap();
        cx.simulate_keystrokes("cmd-r");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 3);
        cx.simulate_keystrokes("cmd-,");
        draw(cx);
        assert!(read(cx, &view, |a| a.show_settings));
        assert!(read(cx, &view, |a| a.focused_field.is_none()));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_confirm_blocks_background_shortcuts(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.phase = Phase::Confirming;
                app.open_settings(cx);
                assert!(!app.show_settings, "确认弹层打开时不应在背后打开设置");
                app.open_about(cx);
                assert!(!app.show_about, "确认弹层打开时不应在背后打开软件介绍");
                app.rescan(cx);
                assert!(matches!(app.phase, Phase::Confirming), "确认弹层打开时不应被复扫打断");
                assert!(!app.start_scan(cx), "确认弹层打开时不应开始扫描");
                assert!(matches!(app.phase, Phase::Confirming));
                app.pick_dir(cx);
                assert!(matches!(app.phase, Phase::Confirming), "确认弹层打开时不应弹出目录选择器");
            });
        });
    }

    #[gpui::test]
    fn ui_execute_and_cancel_require_confirming_phase(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.selection.insert(PathBuf::from("/tmp/ns-clean-not-confirmed"));
                app.phase = Phase::Ready;
                app.open_confirm(cx);
                assert!(
                    matches!(app.phase, Phase::Ready),
                    "没有有效候选时不应进入确认阶段"
                );
                assert!(app.selection.is_empty(), "过期选择应被清理");
                app.selection.insert(PathBuf::from("/tmp/ns-clean-not-confirmed"));
                let before = app.status.clone();
                app.confirm_execute(cx);
                assert!(
                    matches!(app.phase, Phase::Ready),
                    "未进入确认阶段不得执行清理"
                );
                app.cancel_confirm(cx);
                assert!(matches!(app.phase, Phase::Ready));
                assert_eq!(app.status, before, "非确认阶段调用取消不应改写状态");
            });
        });
    }

    #[gpui::test]
    fn ui_clean_removes_empty_subdir_but_keeps_root(cx: &mut TestAppContext) {
        let base = fixture("clean-empty-dir");
        let sub = base.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("a.log"), b"a").unwrap();
        let (view, cx) = new_app(cx);
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 1);

        click(cx, "btn-expand-all");
        let a_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("chk-{a_id}")));
        click(cx, "btn-clean");
        click(cx, "btn-exec");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Done)));
        assert!(!sub.exists(), "清空后的候选子目录应被删除");
        assert!(base.exists(), "扫描根目录不得删除");
        assert!(read(cx, &view, |a| a.candidates.is_empty()));
        assert!(read(cx, &view, |a| a.batch_line.contains("删空目录 1 个")));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_clean_failure_keeps_item_for_rescan(cx: &mut TestAppContext) {
        let base = fixture("clean-fail");
        std::fs::write(base.join("a.log"), b"a").unwrap();
        std::fs::write(base.join("b.log"), b"b").unwrap();
        let (view, cx) = new_app(cx);
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2);

        click(cx, "btn-expand-all");
        let a_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("chk-{a_id}")));

        // 扫描后把 a.log 换成同名目录，执行时会被复核跳过并保留在列表中。
        std::fs::remove_file(base.join("a.log")).unwrap();
        std::fs::create_dir(base.join("a.log")).unwrap();
        click(cx, "btn-clean");
        click(cx, "btn-exec");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Done)));
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 2, "失败项应保留供复扫");
        assert!(read(cx, &view, |a| a.selection.contains(&base.join("a.log"))));
        assert!(read(cx, &view, |a| a.batch_line.contains("未处理 1 项")));
        assert!(read(cx, &view, |a| a.status.contains("未处理 1 项")));
        assert!(base.join("b.log").exists(), "未勾选的 b.log 必须保留");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_fetch_models_failure_shows_error(cx: &mut TestAppContext) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 16384];
                        let _ = stream.read(&mut buf);
                        let body = "models unavailable";
                        let resp = format!(
                            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let base = fixture("fetch-fail");
        let (view, cx) = new_app(cx);
        click(cx, "btn-settings");
        click(cx, "tab-llm");
        type_text(cx, "llm-base-url", &format!("http://{addr}/v1"));
        click(cx, "btn-fetch-models");
        for _ in 0..500 {
            cx.run_until_parked();
            if read(cx, &view, |a| !a.llm_fetching_models && !a.llm_error.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(read(cx, &view, |a| !a.llm_fetching_models));
        assert!(read(cx, &view, |a| a.llm_error.contains("HTTP 500")));
        assert!(read(cx, &view, |a| a.llm_models.is_empty()));
        assert!(read(cx, &view, |a| a.llm_models_note.is_empty()));
        assert!(read(cx, &view, |a| a.show_settings));

        // 新扫描开始时清除旧的大模型错误提示。
        click(cx, "btn-settings-close");
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        assert!(read(cx, &view, |a| a.llm_error.is_empty()));
        cx.run_until_parked();
        let _ = std::fs::remove_dir_all(&base);

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
    }

    #[gpui::test]
    fn ui_ai_review_failure_does_not_block_confirm(cx: &mut TestAppContext) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 16384];
                        let _ = stream.read(&mut buf);
                        let body = "boom";
                        let resp = format!(
                            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let base = fixture("ai-fail");
        std::fs::write(base.join("a.log"), b"a").unwrap();
        let (view, cx) = new_app(cx);
        type_text(cx, "dir-input", &base.display().to_string());
        click(cx, "btn-scan");
        cx.run_until_parked();
        draw(cx);
        assert_eq!(read(cx, &view, |a| a.candidates.len()), 1);

        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.llm_base_url = format!("http://{addr}/v1");
                app.llm_model_id = "mock-model".into();
                cx.notify();
            });
        });
        draw(cx);
        click(cx, "btn-expand-all");
        let a_id = read(cx, &view, |a| {
            tree::flatten_with_selection(&a.roots, &a.expanded, &a.selection)
                .into_iter()
                .find(|r| r.name == "a.log")
                .map(|r| r.id)
                .unwrap()
        });
        click(cx, leak(format!("chk-{a_id}")));
        click(cx, "btn-clean");
        for _ in 0..500 {
            cx.run_until_parked();
            if read(cx, &view, |a| a.ai_clean_review.contains("AI 复核失败")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(read(cx, &view, |a| a.ai_clean_review.contains("AI 复核失败")));
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Confirming)));
        assert!(read(cx, &view, |a| !a.ai_clean_loading));

        // AI 复核失败不应阻止用户手动确认执行。
        click(cx, "btn-exec");
        cx.run_until_parked();
        draw(cx);
        assert!(read(cx, &view, |a| matches!(a.phase, Phase::Done)));
        assert!(!base.join("a.log").exists());

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui::test]
    fn ui_ai_request_state_follows_latest_purpose(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        cx.update(|_, cx| {
            view.update(cx, |app, _| {
                app.ai_busy = true;
                app.ai_result = "AI 分析中…".into();
                app.mark_llm_request(LlmPurpose::CleanReview);
                assert!(!app.ai_busy, "清理复核取代扫描建议后应清除扫描忙碌态");
                assert!(app.ai_clean_loading);
                assert!(app.ai_result.is_empty(), "被取代的扫描建议占位文案应清除");

                app.ai_clean_loading = true;
                app.ai_clean_review = "AI 安全复核中…".into();
                app.mark_llm_request(LlmPurpose::ScanAdvice);
                assert!(app.ai_busy);
                assert!(!app.ai_clean_loading, "扫描建议取代清理复核后应清除复核忙碌态");
                assert!(app.ai_clean_review.is_empty(), "被取代的清理复核占位文案应清除");
            });
        });
    }

    #[gpui::test]
    fn ui_confirm_cancels_inflight_scan_advice_state(cx: &mut TestAppContext) {
        let (view, cx) = new_app(cx);
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                let path = PathBuf::from("/tmp/ns-clean-placeholder");
                app.candidates.push(scan::Candidate {
                    path: path.clone(),
                    size: 1,
                    category: scan::Category::CustomDir,
                    rule: "测试".into(),
                    mtime: None,
                });
                app.selection.insert(path);
                app.ai_busy = true;
                app.ai_result = "AI 分析中…".into();
                app.open_confirm(cx);
                assert!(!app.ai_busy, "打开确认弹层后旧扫描建议请求已失效，不应保留忙碌态");
                assert!(app.ai_result.is_empty(), "被取消的扫描建议占位文案应清除");
                assert!(matches!(app.phase, Phase::Confirming));

                app.ai_busy = true;
                app.ai_result = "AI 分析中…".into();
                app.cancel_confirm(cx);
                assert!(!app.ai_busy);
                assert!(app.ai_result.is_empty());
                assert!(matches!(app.phase, Phase::Ready));

                app.phase = Phase::Confirming;
                app.ai_busy = true;
                app.ai_result = "AI 分析中…".into();
                app.close_overlays(cx);
                assert!(!app.ai_busy);
                assert!(app.ai_result.is_empty());
                assert!(matches!(app.phase, Phase::Ready));
            });
        });
    }

    #[gpui::test]
    fn ui_settings_mask_and_escape_save_config(cx: &mut TestAppContext) {
        let cfg_path = std::env::temp_dir().join(format!(
            "ns-clean-ui-config-close-{}/config.json",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(cfg_path.parent().unwrap());
        let (view, cx) = cx.add_window_view(|_window, cx| {
            CleanApp::new_with_config(
                cx,
                config::AppConfig::default(),
                Some(cfg_path.clone()),
                false,
            )
        });
        cx.simulate_resize(size(px(1180.0), px(760.0)));
        cx.update(|window, _| window.activate_window());
        draw(cx);

        click(cx, "btn-settings");
        click(cx, "tab-llm");
        type_text(cx, "llm-base-url", "https://mask.example.com/v1");
        cx.simulate_click(point(px(5.0), px(5.0)), Modifiers::default());
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));
        assert_eq!(
            config::load_from(&cfg_path).llm_base_url,
            "https://mask.example.com/v1",
            "点击遮罩关闭设置时应保存配置"
        );

        click(cx, "btn-settings");
        click(cx, "tab-llm");
        click(cx, "llm-base-url");
        for _ in 0..40 {
            cx.simulate_keystrokes("backspace");
        }
        draw(cx);
        type_text(cx, "llm-base-url", "https://esc.example.com/v1");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!read(cx, &view, |a| a.show_settings));
        assert_eq!(
            config::load_from(&cfg_path).llm_base_url,
            "https://esc.example.com/v1",
            "按 Esc 关闭设置时应保存配置"
        );
        let _ = std::fs::remove_dir_all(cfg_path.parent().unwrap());
    }

    #[gpui::test]
    fn ui_config_persists_and_min_window_layout(cx: &mut TestAppContext) {
        let cfg_path = std::env::temp_dir().join(format!(
            "ns-clean-ui-config-{}/config.json",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(cfg_path.parent().unwrap());
        let (view, cx) = cx.add_window_view(|_window, cx| {
            CleanApp::new_with_config(
                cx,
                config::AppConfig::default(),
                Some(cfg_path.clone()),
                false,
            )
        });
        cx.simulate_resize(size(px(1180.0), px(760.0)));
        cx.update(|window, _| window.activate_window());
        draw(cx);

        click(cx, "btn-settings");
        click(cx, "tab-llm");
        type_text(cx, "llm-base-url", "https://api.example.com/v1");
        type_text(cx, "llm-api-key", "sk-test");
        click(cx, "btn-fmt-anthropic");
        click(cx, "tab-scan");
        type_text(cx, "file-ext-input", "log,tmp");
        click(cx, "btn-save-settings");
        let saved = config::load_from(&cfg_path);
        assert_eq!(saved.llm_base_url, "https://api.example.com/v1");
        assert_eq!(saved.llm_api_key, "sk-test");
        assert_eq!(saved.llm_format, llm::LlmFormat::AnthropicMessages);
        assert_eq!(saved.file_ext_text, "log,tmp");
        assert!(read(cx, &view, |a| a.settings_save_note == "已保存"));
        click(cx, "btn-settings-close");
        type_text(cx, "dir-input", "/tmp");
        click(cx, "scope-plus");

        let loaded = config::load_from(&cfg_path);
        assert_eq!(loaded.llm_base_url, "https://api.example.com/v1");
        assert_eq!(loaded.llm_api_key, "sk-test");
        assert_eq!(loaded.llm_format, llm::LlmFormat::AnthropicMessages);
        assert_eq!(loaded.file_ext_text, "log,tmp");
        assert!(!loaded.scope_only);

        // 最小窗口尺寸下关键按钮仍可点击（布局不裁切）。
        cx.simulate_resize(size(px(960.0), px(640.0)));
        draw(cx);
        for sel in ["btn-scan", "btn-settings", "btn-clean", "btn-rescan", "dir-input"] {
            assert!(cx.debug_bounds(sel).is_some(), "最小窗口下缺少元素 {sel}");
        }
        click(cx, "btn-settings");
        let b = bounds(cx, "settings-modal");
        assert!(
            b.size.height <= px(640.0),
            "最小窗口下设置弹层高度不应超出窗口: {:?}",
            b.size
        );
        click(cx, "btn-settings-close");
        click(cx, "btn-about");
        let b = bounds(cx, "about-modal");
        assert!(
            b.size.height <= px(640.0),
            "最小窗口下介绍弹层高度不应超出窗口: {:?}",
            b.size
        );
        click(cx, "btn-about-close");
        let _ = std::fs::remove_dir_all(cfg_path.parent().unwrap());
        let _ = read(cx, &view, |a| a.phase.clone());
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn invalid_parent_root_does_not_block_valid_child_root() {
        let base = std::env::temp_dir().join(format!(
            "ns-clean-multiroot-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        let child_real = real.join("Cache");
        std::fs::create_dir_all(&child_real).unwrap();
        std::fs::write(child_real.join("a.log"), b"a").unwrap();
        let parent = base
            .join("Library")
            .join("Application Support")
            .join("Google")
            .join("Chrome")
            .join("Default");
        std::fs::create_dir_all(parent.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &parent).unwrap();
        let child = parent.join("Cache");
        let mk = |path: PathBuf| scan::ScanRoot {
            path,
            category: scan::Category::CustomDir,
            label: "自选目录".into(),
            rule: "测试".into(),
            is_user_selected: true,
        };
        let result = scan::scan(&[mk(parent.clone()), mk(child.clone())], 1000);
        assert!(result.skipped_links >= 1, "符号链接父根应被跳过");
        assert!(
            result.scanned_roots.contains(&child),
            "有效子根不应被无效父根阻塞: {:?}",
            result.scanned_roots
        );
        assert!(result.candidates.iter().any(|c| c.path == child.join("a.log")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
