// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings › Shortcuts' editor (DESIGN.md § Shortcut editor): the commands
//! a key can be given, the keys each has now (the defaults with keymap.json
//! on top), and every change as an edit to keymap.json's entries, so the
//! file stays the one place keys are kept.

use crate::actions::*;
use crate::keymap::{UserBinding, full_name};
use gpui::{Action, Keystroke};
use std::sync::LazyLock;

/// A command in the editor's list.
#[derive(Debug, Clone)]
pub struct Cmd {
    pub group: &'static str,
    pub label: &'static str,
    /// "kitab::NextPage".
    pub action: &'static str,
    /// Where its keys work: its default keys' context ("Reader"), or
    /// "Workspace" (everywhere) for one with no default key.
    pub context: String,
}

impl Cmd {
    /// "Reading", "Find field", or "" for everywhere.
    pub fn where_short(&self) -> &'static str {
        context_name(Some(&self.context))
    }
}

/// How a context reads in the editor.
pub fn context_name(context: Option<&str>) -> &'static str {
    match context {
        Some(READER) => "Reading",
        Some(FIND_BAR) => "Find field",
        _ => "",
    }
}

/// One key as bound: the keys ("ctrl-g", or "ctrl-k ctrl-s"), where, and
/// the action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    pub keys: String,
    pub context: Option<String>,
    pub action: String,
}

/// Keys written the one way GPUI writes them ("shift-ctrl-k" is "ctrl-shift-k").
pub fn norm(keys: &str) -> String {
    keys.split_whitespace()
        .map(|k| Keystroke::parse(k).map_or_else(|_| k.to_string(), |k| k.unparse()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Commands people reach by key but don't look for in the palette.
/// Makes a command's action.
type MakeAction = fn() -> Box<dyn Action>;

const EXTRA: &[(&str, &str, MakeAction)] = &[
    ("Go", "Page right", || Box::new(PageRight)),
    ("Go", "Page left", || Box::new(PageLeft)),
    ("Go", "Scroll down", || Box::new(ScrollDown)),
    ("Go", "Scroll up", || Box::new(ScrollUp)),
    ("Go", "Screen down", || Box::new(ScreenDown)),
    ("Go", "Screen up", || Box::new(ScreenUp)),
    ("File", "Go to tab 1", || Box::new(SelectTab1)),
    ("File", "Go to tab 2", || Box::new(SelectTab2)),
    ("File", "Go to tab 3", || Box::new(SelectTab3)),
    ("File", "Go to tab 4", || Box::new(SelectTab4)),
    ("File", "Go to tab 5", || Box::new(SelectTab5)),
    ("File", "Go to tab 6", || Box::new(SelectTab6)),
    ("File", "Go to tab 7", || Box::new(SelectTab7)),
    ("File", "Go to tab 8", || Box::new(SelectTab8)),
    ("File", "Go to the last tab", || Box::new(SelectLastTab)),
    (
        "File",
        if cfg!(windows) {
            "Move to Recycle Bin (press twice)"
        } else {
            "Move to Trash (press twice)"
        },
        || Box::new(MoveToTrash),
    ),
    ("Find", "Match case", || Box::new(ToggleMatchCase)),
    ("Find", "Whole word", || Box::new(ToggleWholeWord)),
    ("Select", "Copy", || Box::new(Copy)),
    ("Select", "Select all", || Box::new(SelectAll)),
    ("Select", "Cut", || Box::new(Cut)),
    ("Select", "Paste", || Box::new(Paste)),
    ("Kitab", "Command palette", || Box::new(CommandPalette)),
];

/// The default keys, read once.
pub static DEFAULTS: LazyLock<Vec<Bound>> = LazyLock::new(|| {
    default_bindings()
        .iter()
        .map(|b| Bound {
            keys: b
                .keystrokes()
                .iter()
                .map(|k| k.inner().unparse())
                .collect::<Vec<_>>()
                .join(" "),
            context: b.predicate().map(|p| p.to_string()),
            action: b.action().name().to_string(),
        })
        .collect()
});

/// Every command in the editor, in the palette's order and groups, then the
/// keys-only ones in theirs.
pub static COMMANDS: LazyLock<Vec<Cmd>> = LazyLock::new(|| commands(&DEFAULTS));

fn commands(defaults: &[Bound]) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = Vec::new();
    let palette = crate::palette::COMMANDS
        .iter()
        .map(|c| (c.group, c.label.trim_end_matches('…'), (c.action)()));
    let extra = EXTRA.iter().map(|(g, l, a)| (*g, *l, a()));
    for (group, label, action) in palette.chain(extra) {
        let name = action.name();
        if out.iter().any(|c| c.action == name) {
            continue;
        }
        let context = defaults
            .iter()
            .find(|d| d.action == name)
            .and_then(|d| d.context.clone())
            .unwrap_or_else(|| WORKSPACE.to_string());
        out.push(Cmd {
            group,
            label,
            action: name,
            context,
        });
    }
    // One group's commands together, groups in the order they first came.
    let mut groups: Vec<&str> = Vec::new();
    for c in &out {
        if !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    out.sort_by_key(|c| groups.iter().position(|g| *g == c.group));
    out
}

/// The command for an action, if the editor lists it.
pub fn command(action: &str) -> Option<&'static Cmd> {
    COMMANDS.iter().find(|c| c.action == action)
}

fn same_slot(a_keys: &str, a_ctx: Option<&str>, b_keys: &str, b_ctx: Option<&str>) -> bool {
    norm(a_keys) == norm(b_keys) && a_ctx == b_ctx
}

/// The keys in force: the defaults, then keymap.json (a later one for the
/// same keys and context wins; null takes the key away).
pub fn effective(defaults: &[Bound], user: &[UserBinding]) -> Vec<Bound> {
    let mut slots: Vec<(String, Option<String>, Option<String>)> = defaults
        .iter()
        .map(|d| (norm(&d.keys), d.context.clone(), Some(d.action.clone())))
        .collect();
    for u in user {
        let keys = norm(&u.keys);
        let action = u.action.as_deref().map(full_name);
        match slots
            .iter_mut()
            .find(|(k, c, _)| *k == keys && c.as_deref() == u.context.as_deref())
        {
            Some(slot) => slot.2 = action,
            None => slots.push((keys, u.context.clone(), action)),
        }
    }
    slots
        .into_iter()
        .filter_map(|(keys, context, action)| {
            action.map(|action| Bound {
                keys,
                context,
                action,
            })
        })
        .collect()
}

/// An action's keys in force.
pub fn keys_of(effective: &[Bound], action: &str) -> Vec<Bound> {
    effective
        .iter()
        .filter(|b| b.action == action)
        .cloned()
        .collect()
}

/// The keys to show beside an action: keymap.json's last for it when it
/// gave one, else the first default still its own. `None` when another
/// action has taken them all (GitHub #219).
pub fn badge(effective: &[Bound], user: &[UserBinding], action: &str) -> Option<String> {
    let mine = keys_of(effective, action);
    let theirs = user
        .iter()
        .rev()
        .filter(|u| u.action.as_deref().is_some_and(|a| full_name(a) == action))
        .map(|u| norm(&u.keys))
        .find(|k| mine.iter().any(|b| b.keys == *k));
    theirs.or_else(|| mine.first().map(|b| b.keys.clone()))
}

/// Whether keymap.json changed an action's keys.
pub fn is_changed(defaults: &[Bound], effective: &[Bound], action: &str) -> bool {
    let mut now: Vec<_> = keys_of(effective, action)
        .into_iter()
        .map(|b| (b.keys, b.context))
        .collect();
    let mut was: Vec<_> = keys_of(defaults, action)
        .into_iter()
        .map(|b| (b.keys, b.context))
        .collect();
    now.sort();
    was.sort();
    now != was
}

/// Contexts whose keys can meet: everywhere meets everything, and the find
/// field sits on a page.
fn overlap(a: Option<&str>, b: Option<&str>) -> bool {
    let wide = |c: Option<&str>| matches!(c, None | Some(WORKSPACE));
    let page = |c: Option<&str>| matches!(c, Some(READER) | Some(FIND_BAR));
    a == b || wide(a) || wide(b) || (page(a) && page(b))
}

/// The listed commands already on `keys` where `context` is, other than
/// `action` itself.
pub fn clashes(effective: &[Bound], keys: &str, context: Option<&str>, action: &str) -> Vec<Bound> {
    let keys = norm(keys);
    effective
        .iter()
        .filter(|b| {
            b.keys == keys
                && b.action != action
                && overlap(b.context.as_deref(), context)
                && command(&b.action).is_some()
        })
        .cloned()
        .collect()
}

fn has_default(defaults: &[Bound], keys: &str, context: Option<&str>) -> Option<String> {
    defaults
        .iter()
        .find(|d| same_slot(&d.keys, d.context.as_deref(), keys, context))
        .map(|d| d.action.clone())
}

/// Take `keys` away from `action`.
pub fn remove_key(
    defaults: &[Bound],
    user: &mut Vec<UserBinding>,
    keys: &str,
    context: Option<&str>,
) {
    user.retain(|u| !same_slot(&u.keys, u.context.as_deref(), keys, context));
    if has_default(defaults, keys, context).is_some() {
        user.push(UserBinding {
            keys: norm(keys),
            action: None,
            context: context.map(str::to_string),
        });
    }
}

/// Give `keys` to `action` (what had them there before loses them).
pub fn add_key(
    defaults: &[Bound],
    user: &mut Vec<UserBinding>,
    keys: &str,
    context: Option<&str>,
    action: &str,
) {
    user.retain(|u| !same_slot(&u.keys, u.context.as_deref(), keys, context));
    if has_default(defaults, keys, context).as_deref() != Some(action) {
        user.push(UserBinding {
            keys: norm(keys),
            action: Some(short_name(action).to_string()),
            context: context.map(str::to_string),
        });
    }
}

/// Swap: the commands in `clashes` lose `keys`, then `action` gets them.
pub fn take_key(
    defaults: &[Bound],
    user: &mut Vec<UserBinding>,
    clashes: &[Bound],
    keys: &str,
    context: Option<&str>,
    action: &str,
) {
    for c in clashes {
        remove_key(defaults, user, &c.keys, c.context.as_deref());
    }
    add_key(defaults, user, keys, context, action);
}

/// Back to the default keys: keymap.json's keys for `action` go, and its
/// default keys come back where nothing else has taken them.
pub fn reset(defaults: &[Bound], user: &mut Vec<UserBinding>, action: &str) {
    user.retain(|u| u.action.as_deref().map(full_name).as_deref() != Some(action));
    for d in defaults.iter().filter(|d| d.action == action) {
        user.retain(|u| {
            !(u.action.is_none()
                && same_slot(&u.keys, u.context.as_deref(), &d.keys, d.context.as_deref()))
        });
    }
}

/// "kitab::NextPage" → "NextPage", as people write it in keymap.json.
pub fn short_name(action: &str) -> &str {
    action.strip_prefix("kitab::").unwrap_or(action)
}

/// Keys as people read them: "ctrl-k ctrl-s" → "Ctrl+K Ctrl+S".
pub fn pretty(keys: &str) -> String {
    keys.split_whitespace()
        .map(crate::shortcuts::pretty)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(keys: &str, ctx: &str, action: &str) -> Bound {
        Bound {
            keys: keys.into(),
            context: Some(ctx.into()),
            action: format!("kitab::{action}"),
        }
    }

    fn defaults() -> Vec<Bound> {
        vec![
            b("ctrl-g", READER, "GoToPage"),
            b("shift-alt-r", WORKSPACE, "ShowInFolder"),
            b("n", READER, "NextPage"),
            b("right", READER, "PageRight"),
        ]
    }

    /// GitHub #219: N given to Previous page is no longer shown for Next.
    #[test]
    fn a_key_taken_by_another_command_isnt_shown() {
        let d = vec![
            Bound {
                keys: "n".into(),
                context: Some("Reader".into()),
                action: "kitab::NextPage".into(),
            },
            Bound {
                keys: "p".into(),
                context: Some("Reader".into()),
                action: "kitab::PrevPage".into(),
            },
        ];
        let user = vec![UserBinding {
            keys: "n".into(),
            action: Some("PrevPage".into()),
            context: Some("Reader".into()),
        }];
        let now = effective(&d, &user);
        assert_eq!(badge(&now, &user, "kitab::NextPage"), None);
        assert_eq!(badge(&now, &user, "kitab::PrevPage").as_deref(), Some("n"));
        assert_eq!(badge(&d, &[], "kitab::NextPage").as_deref(), Some("n"));
    }

    #[test]
    fn every_command_is_listed_once_and_has_a_name() {
        let list = &*COMMANDS;
        assert!(list.len() > 60, "only {} commands", list.len());
        for c in list {
            assert!(c.action.starts_with("kitab::"), "{}", c.action);
            assert_eq!(list.iter().filter(|o| o.action == c.action).count(), 1);
        }
        let go = command("kitab::GoToPage").expect("listed");
        assert_eq!(go.where_short(), "Reading");
        // No default key: it can be given one everywhere.
        assert_eq!(
            command("kitab::OpenGuide").expect("listed").context,
            WORKSPACE
        );
    }

    #[test]
    fn every_default_names_a_real_context() {
        assert!(DEFAULTS.len() > 80);
        assert!(
            DEFAULTS
                .iter()
                .any(|d| d.keys == "ctrl-g" || d.keys == "cmd-g")
        );
    }

    #[test]
    fn a_new_key_and_its_clash_then_swap() {
        let d = defaults();
        let mut user = Vec::new();
        let now = effective(&d, &user);
        let c = clashes(&now, "ctrl-g", Some(WORKSPACE), "kitab::ShowInFolder");
        assert_eq!(c, [b("ctrl-g", READER, "GoToPage")]);
        take_key(
            &d,
            &mut user,
            &c,
            "ctrl-g",
            Some(WORKSPACE),
            "kitab::ShowInFolder",
        );
        let now = effective(&d, &user);
        assert!(keys_of(&now, "kitab::GoToPage").is_empty());
        assert_eq!(keys_of(&now, "kitab::ShowInFolder").len(), 2);
        assert!(is_changed(&d, &now, "kitab::GoToPage"));
        // Reset gives Go to page its key back.
        reset(&d, &mut user, "kitab::ShowInFolder");
        reset(&d, &mut user, "kitab::GoToPage");
        assert!(user.is_empty(), "{user:?}");
        assert_eq!(effective(&d, &user), effective(&d, &[]));
    }

    #[test]
    fn removing_a_default_writes_null_and_adding_it_back_clears_it() {
        let d = defaults();
        let mut user = Vec::new();
        remove_key(&d, &mut user, "n", Some(READER));
        assert_eq!(user[0].action, None);
        assert!(keys_of(&effective(&d, &user), "kitab::NextPage").is_empty());
        add_key(&d, &mut user, "n", Some(READER), "kitab::NextPage");
        assert!(user.is_empty());
    }

    #[test]
    fn keys_written_in_another_order_are_the_same_keys() {
        assert_eq!(norm("shift-ctrl-k"), norm("ctrl-shift-k"));
        let d = defaults();
        let user = vec![UserBinding {
            keys: "alt-shift-r".into(),
            action: None,
            context: Some(WORKSPACE.into()),
        }];
        assert!(keys_of(&effective(&d, &user), "kitab::ShowInFolder").is_empty());
    }

    #[test]
    fn keys_on_other_fields_are_no_clash() {
        let d = vec![b("enter", PROMPT, "SubmitPassword")];
        assert!(clashes(&d, "enter", Some(READER), "kitab::NextPage").is_empty());
    }
}
