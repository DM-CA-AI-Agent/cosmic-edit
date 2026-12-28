// SPDX-License-Identifier: GPL-3.0-only

//! The window: tabs, menus, the find bar and the questions asked before losing work.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use cosmic_files_gpui::{
    DialogKind,
    chooser::{self, ChooserSettings},
};
use cosmic_gpui::{
    Button, ButtonKind, CosmicTheme, MenuEntry, MenuState, TextInput, TextInputEvent, caption,
    card, context_menu, header_bar, icon_button, menu_bar, resize_edges, rgba, title4,
    window_frame,
};
use cosmic_text::{Action as TextAction, Edit, FontSystem, Motion, Selection, SwashCache};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    Action, App, ClipboardItem, ClipboardKind, Context, Entity, FocusHandle, Focusable, KeyBinding,
    Pixels, Point, RenderImage, SharedString, Subscription, Task, Window, actions, div, prelude::*,
    px,
};
use notify_debouncer_full::{
    DebounceEventResult, Debouncer, RecommendedCache, new_debouncer,
    notify::{EventKind, RecommendedWatcher, RecursiveMode},
};

use crate::{
    config::{AppTheme, Config, ConfigState},
    document::{self, Document},
    drawer::Drawer,
    git_panel::{Changes, Diff},
    project::Tree,
    project_search::ProjectSearch,
    text::{label, tab_width_label, text},
    view::Layout,
};

const CONTEXT: &str = "Editor";
const DIALOG: &str = "EditorDialog";
/// Around the whole window, where the file commands are bound.
const WINDOW: &str = "EditorWindow";

actions!(
    editor,
    [
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        PageUp,
        PageDown,
        WordLeft,
        WordRight,
        BufferStart,
        BufferEnd,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectHome,
        SelectEnd,
        SelectPageUp,
        SelectPageDown,
        SelectWordLeft,
        SelectWordRight,
        SelectBufferStart,
        SelectBufferEnd,
        Enter,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Indent,
        Unindent,
        Escape,
        SelectAll,
        Cut,
        Copy,
        Paste,
        Undo,
        Redo,
        NewFile,
        NewWindow,
        OpenFile,
        OpenProject,
        ToggleSidebar,
        ToggleSettings,
        ToggleStatistics,
        SearchProjects,
        ShowChanges,
        ShowAbout,
        Save,
        SaveAs,
        Revert,
        CloseFile,
        NextTab,
        PreviousTab,
        Quit,
        Find,
        FindReplace,
        FindNext,
        FindPrevious,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleWrap,
        ToggleNumbers,
        ToggleHighlight,
        ToggleIndent,
        ToggleVim,
        ToggleCase,
        ToggleRegex,
        ToggleWrapAround,
        ThemeSystem,
        ThemeDark,
        ThemeLight,
        Dismiss,
        FocusNext,
        FocusPrevious,
    ]
);

/// Opens something that was open before.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = editor, no_json)]
pub struct OpenRecent {
    path: PathBuf,
}

/// Shows the tab at a place counted from the left.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = editor, no_json)]
pub struct ActivateTab {
    index: usize,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = editor, no_json)]
pub struct SetTabWidth {
    width: u16,
}

/// A tab being dragged along the tab bar, and what it looks like on the way.
#[derive(Clone)]
struct DraggedTab {
    id: u64,
    title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = CosmicTheme::get(cx);
        div()
            .px(px(12.0))
            .py(px(4.0))
            .rounded(px(8.0))
            .bg(rgba(theme.primary(false).base))
            .child(self.title.clone())
    }
}

/// Moves the item at `from` to `to`, shifting the ones between towards the gap.
fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from < items.len() && to < items.len() {
        let item = items.remove(from);
        items.insert(to, item);
    }
}

/// How many characters of a path a menu has room for.
const SHOWN_PATH: usize = 30;

/// A path as a menu shows it. Folders are dropped from the front of a long one,
/// so that the name at the end is always there.
fn short_path(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    if shown.chars().count() <= SHOWN_PATH {
        return shown;
    }
    let mut kept = String::new();
    for part in shown.rsplit('/') {
        let longer = if kept.is_empty() {
            part.to_owned()
        } else {
            format!("{part}/{kept}")
        };
        if !kept.is_empty() && longer.chars().count() > SHOWN_PATH - 2 {
            break;
        }
        kept = longer;
    }
    format!("\u{2026}/{kept}")
}

fn recent_entries(paths: &VecDeque<PathBuf>) -> Vec<MenuEntry> {
    let home = dirs::home_dir();
    paths
        .iter()
        .map(|path| {
            MenuEntry::new(
                short_path(path, home.as_deref()),
                OpenRecent { path: path.clone() },
            )
        })
        .collect()
}

pub fn bind_keys(cx: &mut App) {
    let editor = Some(CONTEXT);
    macro_rules! keys {
        ($($key:literal => $action:ident),* $(,)?) => {
            cx.bind_keys([$(KeyBinding::new($key, $action, editor)),*])
        };
    }
    keys!(
        "left" => Left, "right" => Right, "up" => Up, "down" => Down,
        "home" => Home, "end" => End, "pageup" => PageUp, "pagedown" => PageDown,
        "ctrl-left" => WordLeft, "ctrl-right" => WordRight,
        "ctrl-home" => BufferStart, "ctrl-end" => BufferEnd,
        "shift-left" => SelectLeft, "shift-right" => SelectRight,
        "shift-up" => SelectUp, "shift-down" => SelectDown,
        "shift-home" => SelectHome, "shift-end" => SelectEnd,
        "shift-pageup" => SelectPageUp, "shift-pagedown" => SelectPageDown,
        "ctrl-shift-left" => SelectWordLeft, "ctrl-shift-right" => SelectWordRight,
        "ctrl-shift-home" => SelectBufferStart, "ctrl-shift-end" => SelectBufferEnd,
        "enter" => Enter, "shift-enter" => Enter,
        "backspace" => Backspace, "shift-backspace" => Backspace, "delete" => Delete,
        "ctrl-backspace" => DeleteWordLeft, "ctrl-delete" => DeleteWordRight,
        "tab" => Indent, "shift-tab" => Unindent, "escape" => Escape,
    );
    // These work from the find bar too.
    let anywhere = Some(WINDOW);
    macro_rules! commands {
        ($($key:literal => $action:ident),* $(,)?) => {
            cx.bind_keys([$(KeyBinding::new($key, $action, anywhere)),*])
        };
    }
    commands!(
        "ctrl-t" => NewFile, "ctrl-n" => NewWindow, "ctrl-o" => OpenFile,
        "ctrl-shift-o" => OpenProject, "ctrl-shift-g" => ShowChanges,
        "ctrl-," => ToggleSettings, "ctrl-s" => Save, "ctrl-shift-s" => SaveAs,
        "ctrl-w" => CloseFile, "ctrl-q" => Quit,
        "ctrl-tab" => NextTab, "ctrl-shift-tab" => PreviousTab,
        "ctrl-f" => Find, "ctrl-h" => FindReplace, "f3" => FindNext, "shift-f3" => FindPrevious,
        "ctrl-=" => ZoomIn, "ctrl-+" => ZoomIn, "ctrl--" => ZoomOut, "ctrl-0" => ZoomReset,
        "alt-z" => ToggleWrap, "ctrl-shift-f" => SearchProjects,
    );
    let numbers = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9",
    ];
    cx.bind_keys(
        numbers
            .into_iter()
            .enumerate()
            .map(|(index, key)| KeyBinding::new(key, ActivateTab { index }, anywhere)),
    );
    cx.bind_keys([
        KeyBinding::new("shift-insert", Paste, editor),
        KeyBinding::new("ctrl-insert", Copy, editor),
        KeyBinding::new("shift-delete", Cut, editor),
        KeyBinding::new("ctrl-a", SelectAll, editor),
        KeyBinding::new("ctrl-x", Cut, editor),
        KeyBinding::new("ctrl-c", Copy, editor),
        KeyBinding::new("ctrl-v", Paste, editor),
        KeyBinding::new("ctrl-z", Undo, editor),
        KeyBinding::new("ctrl-shift-z", Redo, editor),
        KeyBinding::new("ctrl-y", Redo, editor),
        KeyBinding::new("escape", Dismiss, Some(DIALOG)),
        KeyBinding::new("tab", FocusNext, Some(DIALOG)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(DIALOG)),
    ]);
}

pub struct Tab {
    pub document: Document,
    /// Tells tabs apart after others have closed.
    id: u64,
    /// The last picture of the text and the size it was drawn for.
    pub image: Option<Arc<RenderImage>>,
    pub drawn: Option<(u32, u32)>,
}

struct Search {
    find: Entity<TextInput>,
    replace: Option<Entity<TextInput>>,
    _subscriptions: Vec<Subscription>,
}

/// Asked before unsaved work would be lost.
enum Question {
    Close { tab: u64 },
    Quit,
}

pub struct Editor {
    pub(crate) config: Config,
    pub(crate) fonts: FontSystem,
    pub(crate) swash: SwashCache,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    pub(crate) zoom: i8,
    pub(crate) layout: Layout,
    /// Images no longer shown, to be released when next there is a window at hand.
    pub(crate) discarded: Vec<Arc<RenderImage>>,
    pub(crate) focus: FocusHandle,
    pub(crate) preedit: String,
    pub(crate) dragging: bool,
    pub(crate) drag_position: Point<Pixels>,
    /// Runs while a selection is held past the top or bottom of the text.
    pub(crate) auto_scroll: Option<Task<()>>,
    dialog_focus: FocusHandle,
    next_id: u64,
    search: Option<Search>,
    question: Option<Question>,
    pub(crate) error: Option<SharedString>,
    menu: Entity<MenuState>,
    context: Entity<MenuState>,
    pub(crate) drawer: Option<Drawer>,
    pub(crate) project_search: Option<ProjectSearch>,
    pub(crate) changes: Changes,
    pub(crate) diff: Option<Diff>,
    /// Filled the first time the settings are shown.
    pub(crate) fixed_width: Vec<String>,
    pub(crate) recent: ConfigState,
    pub(crate) tree: Tree,
    /// Whether the projects are shown, when there are any.
    pub(crate) sidebar: bool,
    watcher: Option<Debouncer<RecommendedWatcher, RecommendedCache>>,
    _watching: Option<Task<()>>,
}

impl Editor {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let menu = cx.new(|_| MenuState::default());
        let context = cx.new(|_| MenuState::default());
        cx.observe(&menu, |_, _, cx| cx.notify()).detach();
        cx.observe(&context, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<CosmicTheme>(|this, cx| this.reconfigure(cx))
            .detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_quit(window, cx))
                .unwrap_or(true)
        });

        let (changes, mut changed) = mpsc::unbounded::<Vec<PathBuf>>();
        let watcher = new_debouncer(
            Duration::from_millis(250),
            None,
            move |events: DebounceEventResult| {
                let paths: Vec<PathBuf> = events
                    .into_iter()
                    .flatten()
                    .filter(|event| !matches!(event.kind, EventKind::Access(_)))
                    .flat_map(|event| event.event.paths)
                    .collect();
                if !paths.is_empty() {
                    // It fails only once the window has gone.
                    let _ = changes.unbounded_send(paths);
                }
            },
        )
        .inspect_err(|error| log::warn!("cannot watch files: {error}"))
        .ok();
        let watching = cx.spawn(async move |this, cx| {
            while let Some(paths) = changed.next().await {
                if this
                    .update(cx, |this, cx| this.changed_on_disk(&paths, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        let mut this = Self {
            config: Config::load(),
            fonts: FontSystem::new(),
            swash: SwashCache::new(),
            tabs: Vec::new(),
            active: 0,
            zoom: 0,
            layout: Layout::default(),
            discarded: Vec::new(),
            focus: cx.focus_handle(),
            preedit: String::new(),
            dragging: false,
            drag_position: Point::default(),
            auto_scroll: None,
            dialog_focus: cx.focus_handle(),
            next_id: 0,
            search: None,
            question: None,
            error: None,
            menu,
            context,
            drawer: None,
            project_search: None,
            changes: Changes::default(),
            diff: None,
            fixed_width: Vec::new(),
            recent: ConfigState::load(),
            tree: Tree::default(),
            sidebar: true,
            watcher,
            _watching: Some(watching),
        };
        this.apply_font();
        for path in paths {
            this.open_path(&path, cx);
        }
        if this.tabs.is_empty() {
            this.new_tab(cx);
        }
        window.focus(&this.focus, cx);
        this.update_title(window);
        this
    }

    fn dark(cx: &App) -> bool {
        CosmicTheme::get(cx).is_dark
    }

    fn blank(&mut self, cx: &mut Context<Self>) -> Tab {
        self.next_id += 1;
        Tab {
            document: Document::new(&self.config, Self::dark(cx), &mut self.fonts),
            id: self.next_id,
            image: None,
            drawn: None,
        }
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.diff = None;
        let tab = self.blank(cx);
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        cx.notify();
    }

    /// Opens `path` in a tab, or goes to the tab that already has it.
    pub(crate) fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.open_project(path, cx);
            return;
        }
        self.diff = None;
        let same = std::fs::canonicalize(path)
            .or_else(|_| std::path::absolute(path))
            .ok();
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.document.path.is_some() && tab.document.path == same)
        {
            self.active = index;
            cx.notify();
            return;
        }
        let mut tab = self.blank(cx);
        if let Err(error) = tab.document.open(path, &mut self.fonts) {
            self.error = Some(format!("{}: {error}", path.display()).into());
            cx.notify();
            return;
        }
        if let Some(opened) = &tab.document.path {
            self.watch(opened);
            self.recent = ConfigState::remember_file(opened.clone());
        }
        // An untouched empty tab makes way for the file.
        let replaces = self.tabs.get(self.active).is_some_and(|current| {
            current.document.path.is_none()
                && !current.document.changed()
                && current.document.text().is_empty()
        });
        if replaces {
            self.discard_image(self.active);
            self.tabs[self.active] = tab;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        cx.notify();
    }

    fn discard_image(&mut self, index: usize) {
        if let Some(image) = self.tabs[index].image.take() {
            self.discarded.push(image);
        }
    }

    /// Watches the folder, since editors often replace a file rather than write it.
    fn watch(&mut self, path: &Path) {
        if let (Some(watcher), Some(folder)) = (&mut self.watcher, path.parent())
            && let Err(error) = watcher.watch(folder, RecursiveMode::NonRecursive)
        {
            log::warn!("cannot watch {}: {error}", folder.display());
        }
    }

    /// Watches the folders whose contents the sidebar shows.
    pub(crate) fn watch_project(&mut self) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        for folder in self.tree.open_folders() {
            if let Err(error) = watcher.watch(folder, RecursiveMode::NonRecursive) {
                log::warn!("cannot watch {}: {error}", folder.display());
            }
        }
    }

    fn changed_on_disk(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let listed = self.tree.open_folders().any(|folder| {
            paths
                .iter()
                .any(|path| path == folder || path.parent() == Some(folder))
        });
        if listed {
            self.tree.refresh();
            cx.notify();
        }
        if self.drawer == Some(Drawer::Git) {
            self.read_changes(cx);
        }
        for path in paths {
            self.reload(path, cx);
        }
    }

    /// Unsaved edits are never overwritten by what is on disk.
    fn reload(&mut self, path: &Path, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if tab.document.path.as_deref() != Some(path) || tab.document.changed() {
                continue;
            }
            match std::fs::read_to_string(path) {
                Ok(content) => {
                    tab.document.reload(&content, &mut self.fonts);
                    tab.document.editor.set_redraw(true);
                    cx.notify();
                }
                Err(error) => log::info!("cannot reload {}: {error}", path.display()),
            }
        }
    }

    /// Makes the chosen font the one that "monospace" stands for.
    fn apply_font(&mut self) {
        self.fonts
            .db_mut()
            .set_monospace_family(&self.config.font_name);
    }

    fn reconfigure(&mut self, cx: &mut Context<Self>) {
        self.apply_font();
        let dark = Self::dark(cx);
        for tab in &mut self.tabs {
            tab.document.configure(&self.config, dark, &mut self.fonts);
            tab.drawn = None;
        }
        cx.notify();
    }

    pub(crate) fn set(&mut self, change: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        self.config = Config::update(change);
        self.reconfigure(cx);
    }

    pub(crate) fn set_theme(&mut self, theme: AppTheme, cx: &mut Context<Self>) {
        crate::follow_theme(theme, cx);
        self.set(|config| config.app_theme = theme, cx);
    }

    pub(crate) fn update_title(&self, window: &mut Window) {
        window.set_window_title(&self.tab_title(self.active));
    }

    fn tab_title(&self, index: usize) -> SharedString {
        let document = &self.tabs[index].document;
        let name = document
            .title()
            .map_or_else(|| text("new-document"), SharedString::from);
        if document.changed() {
            format!("\u{2022} {name}").into()
        } else {
            name
        }
    }

    fn go_to_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.diff = None;
        self.active = index;
        self.tabs[index].drawn = None;
        window.focus(&self.focus, cx);
        self.update_title(window);
        cx.notify();
    }

    /// Starts another copy of the editor.
    fn new_window(&mut self, cx: &mut Context<Self>) {
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn()) {
            Ok(mut child) => {
                // Waited for, so that it does not linger once it is closed.
                std::thread::spawn(move || child.wait());
            }
            Err(error) => {
                log::error!("cannot open a new window: {error}");
                self.error = Some(error.to_string().into());
                cx.notify();
            }
        }
    }

    fn reorder_tab(&mut self, dragged: u64, onto: u64, cx: &mut Context<Self>) {
        let place = |id| self.tabs.iter().position(|tab| tab.id == id);
        let (Some(from), Some(to)) = (place(dragged), place(onto)) else {
            return;
        };
        let shown = self.tabs[self.active].id;
        move_item(&mut self.tabs, from, to);
        if let Some(active) = self.tabs.iter().position(|tab| tab.id == shown) {
            self.active = active;
        }
        cx.notify();
    }

    /// Does one thing to the text.
    pub(crate) fn act(&mut self, action: TextAction, cx: &mut Context<Self>) {
        let editor = &mut self.tabs[self.active].document.editor;
        let mut editor = editor.borrow_with(&mut self.fonts);
        editor.action(action);
        editor.set_redraw(true);
        cx.notify();
    }

    pub(crate) fn type_text(&mut self, typed: &str, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        // One at a time, so that auto-indent and the vi parser see each.
        for character in typed.chars().filter(|c| !c.is_control()) {
            self.act(TextAction::Insert(character), cx);
        }
    }

    pub(crate) fn begin_selection(&mut self) {
        let editor = &mut self.tabs[self.active].document.editor;
        if editor.selection() == Selection::None {
            let cursor = editor.cursor();
            editor.set_selection(Selection::Normal(cursor));
        }
    }

    fn move_cursor(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        if extend {
            self.begin_selection();
        } else {
            self.tabs[self.active]
                .document
                .editor
                .set_selection(Selection::None);
        }
        self.act(TextAction::Motion(motion), cx);
    }

    fn delete_word(&mut self, towards: Motion, then: TextAction, cx: &mut Context<Self>) {
        if self.tabs[self.active].document.editor.selection() == Selection::None {
            self.begin_selection();
            self.act(TextAction::Motion(towards), cx);
        }
        self.act(then, cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let editor = &mut self.tabs[self.active].document.editor;
        editor.set_selection(Selection::Normal(cosmic_text::Cursor::new(0, 0)));
        self.act(TextAction::Motion(Motion::BufferEnd), cx);
    }

    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let editor = &mut self.tabs[self.active].document.editor;
        let Some(selected) = editor.copy_selection() else {
            return;
        };
        cx.write_clipboard(ClipboardKind::Standard, ClipboardItem::new_string(selected));
        if cut {
            editor.start_change();
            editor.delete_selection();
            editor.finish_change();
            editor.set_redraw(true);
        }
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = cx
            .read_clipboard(ClipboardKind::Standard)
            .and_then(|item| item.text())
        else {
            return;
        };
        let editor = &mut self.tabs[self.active].document.editor;
        editor.start_change();
        editor.delete_selection();
        editor.insert_string(&clip, None);
        editor.finish_change();
        editor.set_redraw(true);
        cx.notify();
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let editor = &mut self.tabs[self.active].document.editor;
        if redo {
            editor.redo();
        } else {
            editor.undo();
        }
        editor.set_redraw(true);
        cx.notify();
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        let mut settings = ChooserSettings::new(DialogKind::OpenMultipleFiles);
        settings.folder = self.folder();
        let answer = chooser::open(settings, cx);
        cx.spawn(async move |this, cx| {
            // It fails when the chooser is cancelled.
            let Ok(selection) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for path in &selection.paths {
                    this.open_path(path, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn folder(&self) -> Option<PathBuf> {
        let path = self.tabs[self.active].document.path.as_ref()?;
        path.parent().map(Path::to_path_buf)
    }

    /// Saves a tab, asking where if it has no file yet. `then` runs once it is saved.
    fn save(
        &mut self,
        id: u64,
        ask: bool,
        then: fn(&mut Self, u64, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let current = tab.document.path.clone();
        let chosen = if ask || current.is_none() {
            let filename = current.as_deref().and_then(Path::file_name).map_or_else(
                || format!("{}.txt", text("new-document")),
                |name| name.to_string_lossy().into_owned(),
            );
            let mut settings = ChooserSettings::new(DialogKind::SaveFile { filename });
            settings.folder = self.folder();
            Err(chooser::open(settings, cx))
        } else {
            Ok(current)
        };
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen {
                Ok(path) => path,
                Err(answer) => answer
                    .await
                    .ok()
                    .and_then(|selection| selection.paths.into_iter().next()),
            };
            let Some(path) = path else {
                return;
            };
            let Ok(Some(content)) = this.update(cx, |this, _| {
                let tab = this.tabs.iter().find(|tab| tab.id == id)?;
                Some(tab.document.text())
            }) else {
                return;
            };
            let (target, written) = (path.clone(), content.clone());
            // Writing may wait on a password prompt.
            let result = cx
                .background_executor()
                .spawn(async move { document::save(&target, &written) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(()) => this.saved(id, path, &content, cx),
                    Err(error) => {
                        this.error = Some(format!("{}: {error}", path.display()).into());
                        cx.notify();
                        return;
                    }
                }
                this.update_title(window);
                then(this, id, window, cx);
            });
        })
        .detach();
    }

    fn saved(&mut self, id: u64, path: PathBuf, content: &str, cx: &mut Context<Self>) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        let renamed = {
            let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
                return;
            };
            // Typing may have gone on while it was written.
            if tab.document.text() == content {
                tab.document.editor.save_point();
            }
            let renamed = tab.document.path.as_ref() != Some(&path);
            tab.document.path = Some(path.clone());
            renamed
        };
        if renamed {
            self.watch(&path);
            self.error = None;
        }
        cx.notify();
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        let Some(path) = tab.document.path.clone() else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                tab.document.reload(&content, &mut self.fonts);
                tab.document.editor.set_changed(false);
                tab.document.editor.set_redraw(true);
            }
            Err(error) => self.error = Some(format!("{}: {error}", path.display()).into()),
        }
        cx.notify();
    }

    /// Closes a tab, asking first if it has unsaved changes.
    fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        if self.tabs[index].document.changed() {
            self.go_to_tab(index, window, cx);
            self.question = Some(Question::Close { tab: id });
            window.focus(&self.dialog_focus, cx);
            cx.notify();
        } else {
            self.remove(id, window, cx);
        }
    }

    fn remove(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.discard_image(index);
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.new_tab(cx);
        }
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.go_to_tab(self.active, window, cx);
    }

    /// Whether the window may close now. If not, asks.
    fn may_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tabs.iter().any(|tab| tab.document.changed()) {
            return true;
        }
        self.question = Some(Question::Quit);
        window.focus(&self.dialog_focus, cx);
        cx.notify();
        false
    }

    fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_quit(window, cx) {
            window.remove_window();
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.question = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.question.take() {
            Some(Question::Close { tab }) => self.remove(tab, window, cx),
            Some(Question::Quit) => window.remove_window(),
            None => {}
        }
    }

    fn save_and_go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.question.take() {
            Some(Question::Close { tab }) => {
                self.save(tab, false, Self::remove, window, cx);
            }
            Some(Question::Quit) => self.save_all_and_quit(window, cx),
            None => {}
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Saves the changed tabs one after another, then closes the window.
    fn save_all_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.tabs.iter().position(|tab| tab.document.changed());
        let Some(index) = next else {
            window.remove_window();
            return;
        };
        self.go_to_tab(index, window, cx);
        let id = self.tabs[index].id;
        self.save(
            id,
            false,
            |this, _, window, cx| this.save_all_and_quit(window, cx),
            window,
            cx,
        );
    }

    fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self
            .search
            .as_ref()
            .map(|search| search.find.read(cx).text().to_owned());
        // A selection on one line is what is most likely wanted.
        let selected = self.tabs[self.active]
            .document
            .editor
            .copy_selection()
            .filter(|selected| !selected.contains('\n'));
        let initial = selected.or(previous).unwrap_or_default();
        let find = cx.new(|cx| {
            let mut input = TextInput::new(text("find-placeholder"), cx).keep_text_on_escape();
            input.set_text(&initial, cx);
            input
        });
        let replace = replace.then(|| {
            cx.new(|cx| TextInput::new(text("replace-placeholder"), cx).keep_text_on_escape())
        });
        let mut subscriptions = vec![cx.subscribe(&find, |this, _, event, cx| {
            if matches!(event, TextInputEvent::Submitted) {
                this.find_next(true, cx);
            }
        })];
        if let Some(replace) = &replace {
            subscriptions.push(cx.subscribe(replace, |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submitted) {
                    this.replace(false, cx);
                }
            }));
        }
        window.focus(&find.focus_handle(cx), cx);
        self.search = Some(Search {
            find,
            replace,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn pattern(&mut self, cx: &mut Context<Self>) -> Option<regex::Regex> {
        let typed = self.search.as_ref()?.find.read(cx).text().to_owned();
        if typed.is_empty() {
            return None;
        }
        match self.config.find_regex(&typed) {
            Ok(pattern) => {
                self.error = None;
                Some(pattern)
            }
            Err(error) => {
                self.error = Some(error.to_string().into());
                cx.notify();
                None
            }
        }
    }

    fn find_next(&mut self, forwards: bool, cx: &mut Context<Self>) {
        let Some(pattern) = self.pattern(cx) else {
            return;
        };
        let wrap = self.config.find_wrap_around;
        let document = &mut self.tabs[self.active].document;
        document.search(&pattern, forwards, wrap);
        document.editor.set_redraw(true);
        cx.notify();
    }

    fn replace(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(pattern) = self.pattern(cx) else {
            return;
        };
        let Some(with) = self
            .search
            .as_ref()
            .and_then(|search| search.replace.as_ref())
            .map(|input| input.read(cx).text().to_owned())
        else {
            return;
        };
        let wrap = self.config.find_wrap_around;
        let document = &mut self.tabs[self.active].document;
        if all {
            // From the top and without wrapping, so a replacement is never replaced.
            document.editor.set_cursor(cosmic_text::Cursor::new(0, 0));
            while document.replace(&pattern, &with, false) {}
        } else {
            document.replace(&pattern, &with, wrap);
        }
        document.editor.set_redraw(true);
        cx.notify();
    }

    fn zoom_by(&mut self, by: i8, cx: &mut Context<Self>) {
        self.zoom = if by == 0 {
            0
        } else {
            self.zoom.saturating_add(by).clamp(-10, 40)
        };
        for tab in &mut self.tabs {
            tab.drawn = None;
        }
        cx.notify();
    }

    pub(crate) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.context
            .update(cx, |menu, cx| menu.open_at(position, window, cx));
        cx.notify();
    }

    fn edit_entries() -> Vec<MenuEntry> {
        vec![
            MenuEntry::new(label("undo"), Undo),
            MenuEntry::new(label("redo"), Redo),
            MenuEntry::Divider,
            MenuEntry::new(label("cut"), Cut),
            MenuEntry::new(label("copy"), Copy),
            MenuEntry::new(label("paste"), Paste),
            MenuEntry::new(label("select-all"), SelectAll),
        ]
    }

    fn menus(&self) -> Vec<(SharedString, Vec<MenuEntry>)> {
        let config = &self.config;
        let file = vec![
            MenuEntry::new(label("new-file"), NewFile),
            MenuEntry::new(label("new-window"), NewWindow),
            MenuEntry::new(label("open-file"), OpenFile),
            MenuEntry::new(label("menu-open-project"), OpenProject),
            MenuEntry::submenu(
                label("open-recent-file"),
                recent_entries(&self.recent.recent_files),
            ),
            MenuEntry::submenu(
                label("open-recent-project"),
                recent_entries(&self.recent.recent_projects),
            ),
            MenuEntry::Divider,
            MenuEntry::new(label("save"), Save),
            MenuEntry::new(label("save-as"), SaveAs),
            MenuEntry::new(label("revert-all-changes"), Revert),
            MenuEntry::new(label("menu-document-statistics"), ToggleStatistics),
            MenuEntry::Divider,
            MenuEntry::new(label("close-file"), CloseFile),
            MenuEntry::new(label("quit"), Quit),
        ];
        let mut edit = Self::edit_entries();
        edit.extend([
            MenuEntry::Divider,
            MenuEntry::new(label("find"), Find),
            MenuEntry::new(label("replace"), FindReplace),
            MenuEntry::new(label("project-search"), SearchProjects),
            MenuEntry::new(label("case-sensitive"), ToggleCase).checked(config.find_case_sensitive),
            MenuEntry::new(label("use-regex"), ToggleRegex).checked(config.find_use_regex),
            MenuEntry::new(label("wrap-around"), ToggleWrapAround).checked(config.find_wrap_around),
        ]);
        let view = vec![
            MenuEntry::new(label("zoom-in"), ZoomIn),
            MenuEntry::new(label("default-size"), ZoomReset),
            MenuEntry::new(label("zoom-out"), ZoomOut),
            MenuEntry::Divider,
            MenuEntry::new(label("word-wrap"), ToggleWrap).checked(config.word_wrap),
            MenuEntry::new(label("show-line-numbers"), ToggleNumbers).checked(config.line_numbers),
            MenuEntry::new(label("highlight-current-line"), ToggleHighlight)
                .checked(config.highlight_current_line),
            MenuEntry::new(label("automatic-indentation"), ToggleIndent)
                .checked(config.auto_indent),
            MenuEntry::new(label("enable-vim-bindings"), ToggleVim).checked(config.vim_bindings),
            MenuEntry::submenu(label("indentation"), tab_width_entries(config.tab_width)),
            MenuEntry::Divider,
            MenuEntry::new(label("match-desktop"), ThemeSystem)
                .checked(config.app_theme == AppTheme::System),
            MenuEntry::new(label("dark"), ThemeDark).checked(config.app_theme == AppTheme::Dark),
            MenuEntry::new(label("light"), ThemeLight).checked(config.app_theme == AppTheme::Light),
            MenuEntry::Divider,
            MenuEntry::new(label("git-management"), ShowChanges),
            MenuEntry::new(label("menu-settings"), ToggleSettings),
            MenuEntry::new(label("menu-about"), ShowAbout),
        ];
        vec![
            (label("file"), file),
            (label("edit"), edit),
            (label("view"), view),
        ]
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = CosmicTheme::get(cx);
        let active = rgba(theme.primary(false).base);
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| {
                let id = self.tabs[index].id;
                div()
                    .id(("tab", id as usize))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .when(index == self.active, |tab| tab.bg(active))
                    .child(self.tab_title(index))
                    .on_drag(
                        DraggedTab {
                            id,
                            title: self.tab_title(index),
                        },
                        |tab, _, _, cx| cx.new(|_| tab.clone()),
                    )
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(active))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.reorder_tab(dragged.id, id, cx);
                    }))
                    .child(
                        icon_button(("close", id as usize), "window-close-symbolic", "×", cx)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(id, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(index) = this.tabs.iter().position(|tab| tab.id == id) {
                            this.go_to_tab(index, window, cx);
                        }
                    }))
            })
            .collect();
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(4.0))
            .overflow_x_scroll()
            .children(tabs)
    }

    fn find_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let search = self.search.as_ref()?;
        // The buttons come after both fields.
        let button = |id: &'static str, label: SharedString| Button::new(id, label).tab_index(1);
        let find = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().child(search.find.clone()))
            .child(
                button("previous", text("find-previous"))
                    .on_click(cx.listener(|this, _, _, cx| this.find_next(false, cx))),
            )
            .child(
                button("next", text("find-next"))
                    .on_click(cx.listener(|this, _, _, cx| this.find_next(true, cx))),
            )
            .child(
                icon_button("close-find", "window-close-symbolic", "×", cx)
                    .tab_index(1)
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        let replace = search.replace.as_ref().map(|input| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().child(input.clone()))
                .child(
                    button("replace", text("replace"))
                        .on_click(cx.listener(|this, _, _, cx| this.replace(false, cx))),
                )
                .child(
                    button("replace-all", text("replace-all"))
                        .on_click(cx.listener(|this, _, _, cx| this.replace(true, cx))),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.0))
                .p(px(8.0))
                .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.close_find(window, cx)))
                .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
                .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
                .key_context(DIALOG)
                .child(find)
                .children(replace),
        )
    }

    fn prompt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let question = self.question.as_ref()?;
        let save = match question {
            Question::Close { .. } => text("save"),
            Question::Quit => text("save-all"),
        };
        let buttons = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(
                Button::new("discard", text("discard"))
                    .kind(ButtonKind::Destructive)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
            )
            .child(
                Button::new("cancel", text("cancel"))
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
            )
            .child(
                Button::new("keep", save)
                    .kind(ButtonKind::Suggested)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, window, cx| this.save_and_go_on(window, cx))),
            );
        let theme = CosmicTheme::get(cx);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(theme.background(false).base).opacity(0.6))
                .occlude()
                .key_context(DIALOG)
                .track_focus(&self.dialog_focus)
                .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
                .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
                .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
                .child(
                    card(cx)
                        .w(px(420.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(title4(text("prompt-save-changes-title")))
                        .child(text("prompt-unsaved-changes"))
                        .child(buttons),
                ),
        )
    }

    /// The commands. None of them act while a question is open.
    fn commands(&self, div: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        macro_rules! on {
            ($div:expr, $action:ty, $run:expr) => {
                $div.on_action(cx.listener(|this, _: &$action, window, cx| {
                    if this.question.is_none() {
                        let run: fn(&mut Editor, &mut Window, &mut Context<Editor>) = $run;
                        run(this, window, cx);
                        this.update_title(window);
                    }
                }))
            };
        }
        let div = on!(div, NewFile, |e, window, cx| {
            e.new_tab(cx);
            window.focus(&e.focus, cx);
        });
        let div = on!(div, NewWindow, |e, _, cx| e.new_window(cx));
        let div = div.on_action(cx.listener(|this, action: &ActivateTab, window, cx| {
            if this.question.is_none() && action.index < this.tabs.len() {
                this.go_to_tab(action.index, window, cx);
            }
        }));
        let div = div.on_action(cx.listener(|this, action: &SetTabWidth, _, cx| {
            let width = action.width;
            this.set(|c| c.tab_width = width, cx);
        }));
        let div = on!(div, OpenFile, |e, _, cx| e.choose_files(cx));
        let div = on!(div, OpenProject, |e, _, cx| e.choose_project(cx));
        let div = on!(div, ToggleSidebar, |e, _, cx| {
            e.sidebar = !e.sidebar;
            cx.notify();
        });
        let div = on!(div, ToggleSettings, |e, _, cx| e
            .toggle_drawer(Drawer::Settings, cx));
        let div = on!(div, ToggleStatistics, |e, _, cx| e
            .toggle_drawer(Drawer::Statistics, cx));
        let div = div.on_action(cx.listener(|this, action: &OpenRecent, window, cx| {
            if this.question.is_none() {
                this.open_path(&action.path, cx);
                window.focus(&this.focus, cx);
                this.update_title(window);
            }
        }));
        let div = on!(div, SearchProjects, |e, window, cx| e
            .open_project_search(window, cx));
        let div = on!(div, ShowChanges, |e, _, cx| e.open_changes(cx));
        let div = on!(div, ShowAbout, |e, _, cx| e
            .toggle_drawer(Drawer::About, cx));
        let div = on!(div, Save, |e, window, cx| {
            let id = e.tabs[e.active].id;
            e.save(id, false, |_, _, _, _| {}, window, cx);
        });
        let div = on!(div, SaveAs, |e, window, cx| {
            let id = e.tabs[e.active].id;
            e.save(id, true, |_, _, _, _| {}, window, cx);
        });
        let div = on!(div, Revert, |e, _, cx| e.revert(cx));
        let div = on!(div, CloseFile, |e, window, cx| {
            e.close(e.tabs[e.active].id, window, cx)
        });
        let div = on!(div, NextTab, |e, window, cx| {
            e.go_to_tab((e.active + 1) % e.tabs.len(), window, cx)
        });
        let div = on!(div, PreviousTab, |e, window, cx| {
            e.go_to_tab((e.active + e.tabs.len() - 1) % e.tabs.len(), window, cx)
        });
        let div = on!(div, Quit, |e, window, cx| e.quit(window, cx));
        let div = on!(div, Find, |e, window, cx| e.open_find(false, window, cx));
        let div = on!(div, FindReplace, |e, window, cx| e
            .open_find(true, window, cx));
        let div = on!(div, FindNext, |e, _, cx| e.find_next(true, cx));
        let div = on!(div, FindPrevious, |e, _, cx| e.find_next(false, cx));
        let div = on!(div, ZoomIn, |e, _, cx| e.zoom_by(1, cx));
        let div = on!(div, ZoomOut, |e, _, cx| e.zoom_by(-1, cx));
        let div = on!(div, ZoomReset, |e, _, cx| e.zoom_by(0, cx));
        let div = on!(div, ToggleWrap, |e, _, cx| {
            e.set(|c| c.word_wrap = !c.word_wrap, cx)
        });
        let div = on!(div, ToggleNumbers, |e, _, cx| {
            e.set(|c| c.line_numbers = !c.line_numbers, cx)
        });
        let div = on!(div, ToggleHighlight, |e, _, cx| {
            e.set(|c| c.highlight_current_line = !c.highlight_current_line, cx)
        });
        let div = on!(div, ToggleIndent, |e, _, cx| {
            e.set(|c| c.auto_indent = !c.auto_indent, cx)
        });
        let div = on!(div, ToggleVim, |e, _, cx| {
            e.set(|c| c.vim_bindings = !c.vim_bindings, cx)
        });
        let div = on!(div, ToggleCase, |e, _, cx| {
            e.set(|c| c.find_case_sensitive = !c.find_case_sensitive, cx)
        });
        let div = on!(div, ToggleRegex, |e, _, cx| {
            e.set(|c| c.find_use_regex = !c.find_use_regex, cx)
        });
        let div = on!(div, ToggleWrapAround, |e, _, cx| {
            e.set(|c| c.find_wrap_around = !c.find_wrap_around, cx)
        });
        let div = on!(div, ThemeSystem, |e, _, cx| e
            .set_theme(AppTheme::System, cx));
        let div = on!(div, ThemeDark, |e, _, cx| e.set_theme(AppTheme::Dark, cx));
        on!(div, ThemeLight, |e, _, cx| e.set_theme(AppTheme::Light, cx))
    }

    /// The keys that edit, which only mean anything with the text focused.
    fn editing(&self, div: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        macro_rules! on {
            ($div:expr, $action:ty, $run:expr) => {
                $div.on_action(cx.listener(|this, _: &$action, window, cx| {
                    let run: fn(&mut Editor, &mut Context<Editor>) = $run;
                    run(this, cx);
                    this.update_title(window);
                }))
            };
        }
        macro_rules! moves {
            ($div:expr, $($plain:ident / $select:ident = $motion:expr),* $(,)?) => {{
                let mut div = $div;
                $(
                    div = on!(div, $plain, |e, cx| e.move_cursor($motion, false, cx));
                    div = on!(div, $select, |e, cx| e.move_cursor($motion, true, cx));
                )*
                div
            }};
        }
        let div = moves!(
            div,
            Left / SelectLeft = Motion::Left,
            Right / SelectRight = Motion::Right,
            Up / SelectUp = Motion::Up,
            Down / SelectDown = Motion::Down,
            Home / SelectHome = Motion::Home,
            End / SelectEnd = Motion::End,
            PageUp / SelectPageUp = Motion::PageUp,
            PageDown / SelectPageDown = Motion::PageDown,
            WordLeft / SelectWordLeft = Motion::LeftWord,
            WordRight / SelectWordRight = Motion::RightWord,
            BufferStart / SelectBufferStart = Motion::BufferStart,
            BufferEnd / SelectBufferEnd = Motion::BufferEnd,
        );
        let div = on!(div, Enter, |e, cx| e.act(TextAction::Enter, cx));
        let div = on!(div, Backspace, |e, cx| e.act(TextAction::Backspace, cx));
        let div = on!(div, Delete, |e, cx| e.act(TextAction::Delete, cx));
        let div = on!(div, DeleteWordLeft, |e, cx| {
            e.delete_word(Motion::LeftWord, TextAction::Backspace, cx)
        });
        let div = on!(div, DeleteWordRight, |e, cx| {
            e.delete_word(Motion::RightWord, TextAction::Delete, cx)
        });
        let div = on!(div, Indent, |e, cx| e.act(TextAction::Indent, cx));
        let div = on!(div, Unindent, |e, cx| e.act(TextAction::Unindent, cx));
        let div = on!(div, Escape, |e, cx| e.act(TextAction::Escape, cx));
        let div = on!(div, SelectAll, |e, cx| e.select_all(cx));
        let div = on!(div, Cut, |e, cx| e.copy(true, cx));
        let div = on!(div, Copy, |e, cx| e.copy(false, cx));
        let div = on!(div, Paste, |e, cx| e.paste(cx));
        let div = on!(div, Undo, |e, cx| e.history(false, cx));
        on!(div, Redo, |e, cx| e.history(true, cx))
    }

    /// Line, column and, with Vim bindings, the mode.
    fn status(&self) -> SharedString {
        let editor = &self.tabs[self.active].document.editor;
        let cursor = editor.cursor();
        let column = editor.with_buffer(|buffer| {
            buffer.lines.get(cursor.line).map_or(0, |line| {
                line.text()[..cursor.index.min(line.text().len())]
                    .chars()
                    .count()
            })
        });
        let position = format!("{}:{}", cursor.line + 1, column + 1);
        if self.config.vim_bindings {
            format!("{:?}  {position}", editor.parser().mode).into()
        } else {
            position.into()
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar_button = (!self.tree.rows().is_empty()).then(|| {
            icon_button("sidebar", "navbar-open-symbolic", "\u{2630}", cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.sidebar = !this.sidebar;
                    cx.notify();
                },
            ))
        });
        let tools = div().flex().gap(px(4.0)).children(sidebar_button).child(
            icon_button("search", "system-search-symbolic", "\u{1f50d}", cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_find(false, window, cx))),
        );
        let menus = menu_bar(&self.menu, self.menus(), window, cx);

        let area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus);
        let area = match self.diff_view(cx) {
            // The text is not there to be typed into while a diff covers it.
            Some(diff) => area.child(diff),
            None => self.editing(area, cx).child(self.text_area(cx)),
        };

        let status = div()
            .flex()
            .flex_none()
            .justify_between()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(2.0))
            .child(caption(self.error.clone().unwrap_or_default()))
            .child(caption(self.status()));

        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .key_context(WINDOW);
        let body = self
            .commands(body, cx)
            .child(header_bar(
                self.tab_title(self.active),
                menus,
                tools,
                window,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.sidebar(cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(self.tab_bar(cx))
                            .child(area)
                            .children(self.find_bar(cx))
                            .child(status),
                    )
                    .children(self.drawer(cx)),
            );

        window_frame(cx)
            .child(body)
            .children(context_menu(
                &self.context,
                Self::edit_entries(),
                window,
                cx,
            ))
            .children(self.prompt(cx))
            .children(resize_edges(window))
    }
}

fn tab_width_entries(current: u16) -> Vec<MenuEntry> {
    (1..=8)
        .map(|width| {
            let label = tab_width_label(width);
            MenuEntry::new(label, SetTabWidth { width }).checked(width == current)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_keeps_its_end() {
        let home = Path::new("/home/me");
        let shown = |path: &str| short_path(Path::new(path), Some(home));
        assert_eq!(shown("/home/me/notes.txt"), "~/notes.txt");
        assert_eq!(
            shown("/home/me/work/a-rather-long-project/src/main.rs"),
            "\u{2026}/src/main.rs"
        );
        let name = "a-single-name-longer-than-the-menu-has-room-for.txt";
        assert_eq!(shown(&format!("/x/{name}")), format!("\u{2026}/{name}"));
    }

    #[test]
    fn a_dragged_tab_takes_the_place_it_is_dropped_on() {
        let moved = |from, to| {
            let mut tabs = vec!['a', 'b', 'c', 'd'];
            move_item(&mut tabs, from, to);
            String::from_iter(tabs)
        };
        assert_eq!(moved(0, 2), "bcad");
        assert_eq!(moved(3, 1), "adbc");
        assert_eq!(moved(1, 1), "abcd");
        assert_eq!(moved(4, 0), "abcd");
    }
}
