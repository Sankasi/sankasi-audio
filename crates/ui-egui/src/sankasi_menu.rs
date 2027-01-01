//! Sankasi OS: the whole menu goes to the desktop's top bar (craft_menu::sankasi), the window draws no menu row.
//! The rows are `menus::tree()` — the same hierarchy the in-window bar draws — with the app menu in front.
//! Each pass the model is rebuilt from the current state (enabled, checked, live labels, shortcuts) and
//! written to the top bar only when it changed. A chosen row comes back as a command and runs through
//! `menus::invoke_menu`, exactly as the in-window row did.

use std::collections::HashMap;
use std::sync::Mutex;

use craft_menu::{
    desktop_layout, Chord, CommandRef, Gate, Item, ItemKind, LayoutOptions, Menu, MenuBar,
    MenuRole, Node, Target,
};
use craft_ui::contract::Tracked;

use crate::menus::{self, MenuNode};
use crate::SoundApp;

const APP_ID: &str = "sankasi-audio";

/// Command id -> menu path, refreshed on every build: `take_clicks` reports only the command, and
/// `invoke_menu` needs the path for its parameters (rulers, solo modes, AudioSuite processes...).
static PATHS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn leaf(
    app: &SoundApp,
    node: &MenuNode,
    aliases: &[(&str, &str)],
    paths: &mut HashMap<String, String>,
) -> Node {
    let Some(id) = menus::command_for_path(&node.path, aliases) else {
        // A leaf with no command of its own: kept, disabled, as the in-window bar keeps it.
        let mut item = Item::new(
            CommandRef::new(format!("menu:{}", node.path)),
            crate::localization::text(&node.label).to_string(),
        );
        item.enabled = false;
        return Node::Item(item);
    };
    let (enabled, checked) = menus::item_state(app, &node.path, Some(&id));
    let label = menus::live_label(app, Some(&id))
        .unwrap_or_else(|| crate::localization::text(&node.label).to_string());
    let shortcut = menus::shortcut_for(&id).and_then(|s| {
        s.split(", ")
            .next()
            .and_then(|first| Chord::parse(first).ok())
    });
    let mut item = Item::new(CommandRef::new(id.clone()), label);
    item.enabled = enabled;
    item.shortcut = shortcut;
    if checked {
        item.kind = ItemKind::Check(true);
    }
    paths.insert(id, node.path.clone());
    Node::Item(item)
}

/// Leaves that name an upstream service, account or start page rather than something this app
/// does. They have no command of their own, so they would sit in the top bar disabled; Sankasi
/// has none of them, so they are left out of the top bar (the in-window bar, drawn outside a
/// Sankasi session, keeps the full tree).
const UPSTREAM_SERVICE_LABELS: &[&str] = &[
    "Sign In",
    "Splice",
    "SoundFlow",
    "Dashboard...",
    "Start Collaboration...",
    "Project...",
    "Sketch...",
    "Find Talent",
    "Messages",
    "Sketch to Front",
];

fn ours(node: &MenuNode) -> bool {
    !UPSTREAM_SERVICE_LABELS.contains(&node.label.as_str())
}

fn convert(
    app: &SoundApp,
    node: &MenuNode,
    aliases: &[(&str, &str)],
    paths: &mut HashMap<String, String>,
) -> Option<Node> {
    if !ours(node) {
        return None;
    }
    if node.children.is_empty() {
        return Some(leaf(app, node, aliases, paths));
    }
    let children: Vec<Node> = node
        .children
        .iter()
        .filter_map(|c| convert(app, c, aliases, paths))
        .collect();
    if children.is_empty() {
        return None;
    }
    Some(Node::submenu(crate::localization::text(&node.label).to_string(), children))
}

fn app_menu(app: &SoundApp, paths: &mut HashMap<String, String>) -> Menu {
    let mut children: Vec<Node> = Vec::new();
    for (label, id) in [
        ("About Audio", "window.about"),
        ("Preferences...", "setup.preferences"),
        ("Session Info", "window.session_info"),
        ("Session Audio Health", "window.audio_health"),
    ] {
        let (enabled, _) = menus::item_state(app, &format!("Audio > {label}"), Some(id));
        let mut item = Item::new(
            CommandRef::new(id.to_string()),
            crate::localization::text(label).to_string(),
        );
        item.enabled = enabled;
        paths.insert(id.to_string(), format!("Audio > {label}"));
        children.push(Node::Item(item));
    }
    children.push(Node::Separator);
    let mut quit = Item::new(
        CommandRef::new("app.quit"),
        crate::localization::text("Quit").to_string(),
    );
    quit.shortcut = Chord::parse("Cmd+Q").ok();
    paths.insert("app.quit".to_string(), "Audio > Quit".to_string());
    children.push(Node::Item(quit));
    let mut menu = Menu::new("Audio", children);
    menu.role = MenuRole::App;
    menu
}

fn build(app: &SoundApp) -> MenuBar {
    let aliases = menus::ui_aliases();
    let mut paths = HashMap::new();
    let mut menus: Vec<Menu> = Vec::new();
    menus.push(app_menu(app, &mut paths));
    for root in menus::tree() {
        let children: Vec<Node> = root
            .children
            .iter()
            .filter_map(|c| convert(app, c, &aliases, &mut paths))
            .collect();
        if children.is_empty() {
            continue;
        }
        let mut menu = Menu::new(crate::localization::text(&root.label).to_string(), children);
        match root.label.as_str() {
            "File" => menu.role = MenuRole::File,
            "Edit" => menu.role = MenuRole::Edit,
            "View" => menu.role = MenuRole::View,
            "Window" => menu.role = MenuRole::Window,
            "Help" => menu.role = MenuRole::Help,
            _ => {}
        }
        menus.push(menu);
    }
    if let Ok(mut guard) = PATHS.lock() {
        *guard = Some(paths);
    }
    MenuBar::new(menus)
}

/// Once per pass, before the in-window bar would draw: keeps the top bar's menu current and runs the rows chosen in it.
pub(crate) fn sync(app: &mut SoundApp, ctx: &egui::Context) {
    if !craft_menu::sankasi::in_sankasi_session() {
        return;
    }
    let mut fresh = Tracked::new(build(app));
    if *fresh != *app.sankasi_bar {
        let built = (*fresh).clone();
        app.sankasi_bar.edit(|current| *current = built);
    }
    if app.native_menu.is_none() {
        if let Some(menu) = craft_menu::sankasi::install(ctx, &app.sankasi_bar, APP_ID) {
            app.native_menu = Some(menu);
            app.native_menu_bar = true;
        }
    }
    if let Some(native) = app.native_menu.as_mut() {
        native.poll(ctx);
        native.set_gate(Gate::default());
        let revision = app.sankasi_bar.revision();
        let bar = &app.sankasi_bar;
        native.sync_with(&(revision.source, revision.count), || {
            desktop_layout(bar, Target::Linux, &LayoutOptions::new("Audio"))
        });
        for command in native.take_clicks(ctx) {
            let path = PATHS
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|m| m.get(&command.id).cloned()))
                .unwrap_or_default();
            menus::invoke_menu(app, &command.id, &path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept_labels(node: &MenuNode, out: &mut Vec<String>) {
        if ours(node) {
            out.push(node.label.clone());
            for child in &node.children {
                kept_labels(child, out);
            }
        }
    }

    /// The top bar keeps no upstream service, account or start-page leaf: every such leaf in the
    /// tree is dropped, and the Collaboration submenu (all of whose leaves are upstream) goes too.
    #[test]
    fn top_bar_drops_upstream_service_leaves() {
        let mut kept = Vec::new();
        for root in menus::tree() {
            for child in &root.children {
                kept_labels(child, &mut kept);
            }
        }
        for label in UPSTREAM_SERVICE_LABELS {
            assert!(!kept.iter().any(|k| k == label), "top bar still shows upstream {label}");
        }
        assert!(!kept.iter().any(|k| k == "Collaboration"), "empty Collaboration submenu kept");
        // The filter drops leaves, not the menus around them.
        assert!(kept.iter().any(|k| k == "Save Session"), "real rows were dropped with the upstream ones");
    }
}
