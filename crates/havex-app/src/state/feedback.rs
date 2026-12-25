use std::collections::VecDeque;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use havex_io::IoError;

use super::{AppError, AppState};

/// Hard cap on session-only Feedback Console entries (oldest evicted first).
pub const FEEDBACK_MAX_ENTRIES: usize = 5_000;

/// Severity / category level of a Feedback Console entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackLevel {
    Info,
    Result,
    Warn,
    Error,
}

impl FeedbackLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Result => "RESULT",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// Single session-only entry in the Feedback Console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackEntry {
    pub timestamp: String,
    pub level: FeedbackLevel,
    pub message: String,
}

/// Session-only state for the `Feedback` console dock panel.
#[derive(Debug, Clone)]
pub struct FeedbackConsoleState {
    entries: VecDeque<FeedbackEntry>,
    pub show_info: bool,
    pub show_result: bool,
    pub show_warn: bool,
    pub show_error: bool,
    pub auto_scroll: bool,
    pub has_unread_error: bool,
    pub is_tab_active: bool,
    pub(crate) scroll_to_bottom_pending: bool,
    last_observed_error: Option<String>,
    last_observed_status: String,
    version: u64,
    cached_display_version: u64,
    cached_display_filter_mask: u8,
    cached_display_text: String,
    cached_display_spans: Vec<(usize, FeedbackLevel)>,
}

impl Default for FeedbackConsoleState {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl FeedbackConsoleState {
    pub fn new(initial_status: String) -> Self {
        Self {
            entries: VecDeque::new(),
            show_info: true,
            show_result: true,
            show_warn: true,
            show_error: true,
            auto_scroll: true,
            has_unread_error: false,
            is_tab_active: false,
            scroll_to_bottom_pending: false,
            last_observed_error: None,
            last_observed_status: initial_status,
            version: 0,
            cached_display_version: u64::MAX,
            cached_display_filter_mask: u8::MAX,
            cached_display_text: String::new(),
            cached_display_spans: Vec::new(),
        }
    }

    pub fn entries(&self) -> &VecDeque<FeedbackEntry> {
        &self.entries
    }

    pub fn is_level_visible(&self, level: FeedbackLevel) -> bool {
        match level {
            FeedbackLevel::Info => self.show_info,
            FeedbackLevel::Result => self.show_result,
            FeedbackLevel::Warn => self.show_warn,
            FeedbackLevel::Error => self.show_error,
        }
    }

    pub fn push(&mut self, level: FeedbackLevel, message: impl Into<String>) {
        let entry = FeedbackEntry {
            timestamp: format_now_hms(),
            level,
            message: message.into(),
        };
        if self.entries.len() >= FEEDBACK_MAX_ENTRIES {
            let excess = self.entries.len() + 1 - FEEDBACK_MAX_ENTRIES;
            for _ in 0..excess {
                let _ = self.entries.pop_front();
            }
        }
        self.entries.push_back(entry);
        self.version = self.version.wrapping_add(1);
        self.scroll_to_bottom_pending = true;
        if level == FeedbackLevel::Error && !self.is_tab_active {
            self.has_unread_error = true;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.version = self.version.wrapping_add(1);
        self.has_unread_error = false;
        self.scroll_to_bottom_pending = false;
    }

    fn filter_mask(&self) -> u8 {
        u8::from(self.show_info)
            | (u8::from(self.show_result) << 1)
            | (u8::from(self.show_warn) << 2)
            | (u8::from(self.show_error) << 3)
    }

    /// Cached visible console text and per-entry `(byte_len, FeedbackLevel)` spans for selectable display.
    pub fn visible_display_buffer(&mut self) -> (&str, &[(usize, FeedbackLevel)]) {
        let mask = self.filter_mask();
        if self.cached_display_version != self.version || self.cached_display_filter_mask != mask {
            self.cached_display_text.clear();
            self.cached_display_spans.clear();
            for entry in &self.entries {
                if !self.is_level_visible(entry.level) {
                    continue;
                }
                let start = self.cached_display_text.len();
                if !self.cached_display_text.is_empty() {
                    self.cached_display_text.push('\n');
                }
                use std::fmt::Write as _;
                let _ = write!(
                    self.cached_display_text,
                    "[{}] [{:<6}] {}",
                    entry.timestamp,
                    entry.level.label(),
                    entry.message
                );
                let byte_len = self.cached_display_text.len() - start;
                self.cached_display_spans.push((byte_len, entry.level));
            }
            self.cached_display_version = self.version;
            self.cached_display_filter_mask = mask;
        }
        (&self.cached_display_text, &self.cached_display_spans)
    }

    /// Format all currently visible (filtered) entries as copy-ready plain text.
    pub fn format_filtered_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            if !self.is_level_visible(entry.level) {
                continue;
            }
            append_formatted_entry(&mut out, entry);
        }
        out
    }

    /// Format all session entries regardless of current UI level filters (used by `Save Log…`).
    pub fn format_all_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            append_formatted_entry(&mut out, entry);
        }
        out
    }
}

fn append_formatted_entry(out: &mut String, entry: &FeedbackEntry) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push('[');
    out.push_str(&entry.timestamp);
    out.push_str("] [");
    out.push_str(entry.level.label());
    out.push_str("] ");
    out.push_str(&entry.message);
}

fn format_now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day_secs = secs % 86_400;
    let h = day_secs / 3_600;
    let m = (day_secs % 3_600) / 60;
    let s = day_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

impl AppState {
    /// Append an entry to the session-only Feedback Console.
    pub fn log_feedback(&mut self, level: FeedbackLevel, message: impl Into<String>) {
        self.feedback.push(level, message);
    }

    /// Append an `INFO` entry to the Feedback Console.
    pub fn log_info(&mut self, message: impl Into<String>) {
        self.feedback.push(FeedbackLevel::Info, message);
    }

    /// Append a `RESULT` entry to the Feedback Console.
    pub fn log_result(&mut self, message: impl Into<String>) {
        self.feedback.push(FeedbackLevel::Result, message);
    }

    /// Append a `WARN` entry to the Feedback Console.
    pub fn log_warn(&mut self, message: impl Into<String>) {
        self.feedback.push(FeedbackLevel::Warn, message);
    }

    /// Append an `ERROR` entry to the Feedback Console.
    pub fn log_error(&mut self, message: impl Into<String>) {
        self.feedback.push(FeedbackLevel::Error, message);
    }

    /// Clear all entries and unread error indicator in the Feedback Console.
    pub fn clear_feedback(&mut self) {
        self.feedback.clear();
    }

    /// Read-only access to the Feedback Console ring buffer.
    pub fn feedback_entries(&self) -> &VecDeque<FeedbackEntry> {
        self.feedback.entries()
    }

    /// Write all session Feedback Console entries to a UTF-8 `.txt` log file.
    /// Returns the number of entries written.
    pub fn save_feedback_log(&self, path: &Path) -> Result<usize, AppError> {
        let count = self.feedback.entries().len();
        let mut content = self.feedback.format_all_text();
        if !content.is_empty() {
            content.push('\n');
        }
        std::fs::write(path, content).map_err(IoError::from)?;
        Ok(count)
    }

    /// Centralized once-per-frame hook that mirrors changes to `last_error` (`ERROR`) and
    /// `status_message` (`INFO`) into the Feedback Console without duplicating consecutive
    /// identical values.
    pub fn sync_feedback_from_status(&mut self) {
        if self.last_error != self.feedback.last_observed_error {
            let next_err = self.last_error.clone();
            self.feedback.last_observed_error = next_err.clone();
            if let Some(msg) = next_err {
                if !msg.is_empty() {
                    self.feedback.push(FeedbackLevel::Error, msg);
                }
            }
        }

        if self.status_message != self.feedback.last_observed_status {
            let next_status = self.status_message.clone();
            self.feedback.last_observed_status = next_status.clone();
            if !next_status.is_empty() {
                self.feedback.push(FeedbackLevel::Info, next_status);
            }
        }
    }
}
