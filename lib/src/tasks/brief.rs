//! The brief an agent gets for a card: the name, the whole description, and
//! where the card's files are. Both the board's `s` spawn and `hal://task`
//! links open with it, so an agent starts with the plan instead of a
//! pointer to it.

use super::store::{task_md_file, Artifact, TaskState};

/// Past this many bytes the description is not quoted: the brief names
/// `task.md` and the agent reads it there.
pub const INLINE_BUDGET: usize = 16 * 1024;

/// The card as an agent's opening text:
///
/// ```text
/// # Rate limiter
///
/// <description>
///
/// Task file: ~/.hal/tasks/tk-…/task.md
/// Attachments:
/// - note · repro steps · /…/1764400112-note.md
/// - url · https://ci.example/run/9
/// ```
///
/// The heading appears only when the card has a name of its own; a card
/// whose name is its first line would repeat it.
pub fn brief(card: &TaskState) -> String {
    let md = task_md_file(&card.task_id).map(|p| p.display().to_string());
    let mut out = String::new();
    if let Some(title) = card
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        out.push_str(&format!("# {}\n\n", title));
    }
    let description = card.prompt.trim();
    match (description.len() > INLINE_BUDGET, md.as_deref()) {
        (true, Some(path)) => out.push_str(&format!(
            "The description is {} KB: read it in {}.",
            description.len() / 1024,
            path
        )),
        _ => out.push_str(description),
    }
    if let Some(path) = md.as_deref() {
        out.push_str(&format!("\n\nTask file: {}", path));
    }
    if !card.artifacts.is_empty() {
        out.push_str("\nAttachments:");
        for a in &card.artifacts {
            out.push_str(&format!("\n- {}", attachment_line(a)));
        }
    }
    out
}

/// `kind · caption · path`, the caption left out when there is none and the
/// path alone for a URL.
fn attachment_line(a: &Artifact) -> String {
    let caption = a.caption.as_deref().filter(|c| !c.is_empty());
    match caption {
        Some(c) if a.path != c => format!("{} · {} · {}", a.kind, c, a.path),
        _ => format!("{} · {}", a.kind, a.path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(prompt: &str) -> TaskState {
        let mut t = TaskState::new(prompt.into());
        t.task_id = "tk-1".into();
        t
    }

    #[test]
    fn the_brief_quotes_the_description_and_lists_the_files() {
        let mut t = card("# Plan\n\n- token bucket");
        t.title = Some("Rate limiter".into());
        t.artifacts.push(Artifact {
            kind: "note".into(),
            path: "/s/1-note.md".into(),
            original: "typed".into(),
            caption: Some("repro".into()),
            added_at: 1,
        });
        t.artifacts.push(Artifact {
            kind: "url".into(),
            path: "https://ci/9".into(),
            original: "https://ci/9".into(),
            caption: None,
            added_at: 2,
        });
        let b = brief(&t);
        assert!(
            b.starts_with("# Rate limiter\n\n# Plan\n\n- token bucket"),
            "{b}"
        );
        let md = task_md_file("tk-1").unwrap().display().to_string();
        assert!(b.contains(&format!("Task file: {}", md)), "{b}");
        assert!(b.contains("\n- note · repro · /s/1-note.md"), "{b}");
        assert!(b.ends_with("\n- url · https://ci/9"), "{b}");
    }

    #[test]
    fn a_card_named_by_its_first_line_gets_no_heading() {
        let b = brief(&card("fix the parser"));
        assert!(b.starts_with("fix the parser"), "{b}");
    }

    #[test]
    fn a_huge_description_is_pointed_at() {
        let b = brief(&card(&"x".repeat(INLINE_BUDGET + 1)));
        assert!(b.starts_with("The description is 16 KB: read it in"), "{b}");
        assert!(!b.contains("xxx"), "{b}");
    }
}
