//! How the task page labels a card's notes and attached files.

use crate::tasks::store::Artifact;
use std::path::Path;

/// What the popup should render for an artifact. Path/kind hints determine
/// whether we inline an image, an excerpt of a text/log file, or just a card
/// that links to an external resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardKind {
    Image,
    Video,
    Text,
    Diff,
    Url,
    Fallback,
}

pub(crate) fn classify_artifact(a: &Artifact) -> CardKind {
    let kind = a.kind.to_ascii_lowercase();
    let path = &a.path;
    if path.starts_with("http://") || path.starts_with("https://") || kind == "url" {
        return CardKind::Url;
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match kind.as_str() {
        "screenshot" | "image" | "photo" => return CardKind::Image,
        "video" => return CardKind::Video,
        "diff" | "patch" => return CardKind::Diff,
        "log" | "build" | "test" | "text" | "output" | "note" => return CardKind::Text,
        _ => {}
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => CardKind::Image,
        "mp4" | "mov" | "webm" | "mkv" => CardKind::Video,
        "diff" | "patch" => CardKind::Diff,
        "log" | "txt" | "md" | "json" | "yaml" | "yml" => CardKind::Text,
        _ => CardKind::Fallback,
    }
}

/// An attachment's kind for the task page's table: a Nerd Font icon and a
/// word. Notes get their own word, since a typed note and a text file mean
/// different things on a card.
pub(crate) fn kind_label(a: &Artifact) -> (&'static str, &'static str) {
    if a.kind == "note" {
        return ("󰎞", "note");
    }
    match classify_artifact(a) {
        CardKind::Image => ("󰋩", "image"),
        CardKind::Video => ("󰕧", "video"),
        CardKind::Text => ("󰈙", "text"),
        CardKind::Diff => ("±", "diff"),
        CardKind::Url => ("󰌹", "link"),
        CardKind::Fallback => ("󰈔", "file"),
    }
}

/// What the attachment is called: its caption, else the original file's
/// name, else the stored copy's name without the timestamp hal gave it.
pub(crate) fn display_name(a: &Artifact) -> String {
    if let Some(c) = a.caption.as_deref().filter(|c| !c.trim().is_empty()) {
        return c.trim().to_string();
    }
    if classify_artifact(a) == CardKind::Url {
        return a.path.clone();
    }
    let base = |p: &str| {
        Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    };
    if let Some(name) = base(&a.original).filter(|_| a.original.contains(['/', '\\', '.'])) {
        return name;
    }
    let stored = base(&a.path).unwrap_or_else(|| a.path.clone());
    match stored.split_once('-') {
        Some((ts, rest)) if !rest.is_empty() && ts.chars().all(|c| c.is_ascii_digit()) => {
            rest.to_string()
        }
        _ => stored,
    }
}

/// Who added it: an agent writes through `hal board note` (`cli`), you
/// through the board.
pub(crate) fn added_by(a: &Artifact) -> &'static str {
    match a.original.as_str() {
        "cli" => "agent",
        _ => "you",
    }
}

/// The stored copy's size (`812 B`, `4.1 KB`), the host for a link, or
/// empty when the file is gone.
pub(crate) fn size_label(a: &Artifact) -> String {
    if classify_artifact(a) == CardKind::Url {
        return a
            .path
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default()
            .to_string();
    }
    match std::fs::metadata(&a.path) {
        Ok(m) => human_bytes(m.len()),
        Err(_) => String::new(),
    }
}

fn human_bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{} B", n),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(kind: &str, path: &str, original: &str, caption: Option<&str>) -> Artifact {
        Artifact {
            kind: kind.into(),
            path: path.into(),
            original: original.into(),
            caption: caption.map(Into::into),
            added_at: 0,
        }
    }

    #[test]
    fn names_drop_the_timestamp_and_prefer_what_you_typed() {
        let note = art("note", "/s/1764400112-note.md", "typed", None);
        assert_eq!(display_name(&note), "note.md");
        let captioned = art("note", "/s/1-note.md", "cli", Some("PR: x#42"));
        assert_eq!(display_name(&captioned), "PR: x#42");
        let file = art("file", "/s/17-shot.png", "/home/me/shot.png", None);
        assert_eq!(display_name(&file), "shot.png");
        let url = art(
            "url",
            "https://ci.example/run/9",
            "https://ci.example/run/9",
            None,
        );
        assert_eq!(display_name(&url), "https://ci.example/run/9");
    }

    #[test]
    fn kinds_and_origins_read_at_a_glance() {
        assert_eq!(
            kind_label(&art("note", "/s/1-note.md", "cli", None)),
            ("󰎞", "note")
        );
        assert_eq!(
            kind_label(&art("file", "/s/a.png", "a.png", None)),
            ("󰋩", "image")
        );
        assert_eq!(kind_label(&art("url", "https://x.y/z", "", None)).1, "link");
        assert_eq!(added_by(&art("note", "", "cli", None)), "agent");
        assert_eq!(added_by(&art("note", "", "clipboard", None)), "you");
        assert_eq!(size_label(&art("url", "https://x.y/z", "", None)), "x.y");
        assert_eq!(human_bytes(812), "812 B");
        assert_eq!(human_bytes(4200), "4.1 KB");
    }
}
